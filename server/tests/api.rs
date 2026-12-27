//! End-to-end API tests. They need a local MongoDB replica set. Each test gets a database
//! of its own, named `slipway_test_…`, which is dropped afterwards.

use std::future::Future;

use axum::{
    Router,
    body::Body,
    http::{Method, Request, StatusCode, header},
};
use http_body_util::BodyExt;
use mongodb::bson::{Document, doc, oid::ObjectId};
use serde_json::{Value, json};
use slipway::{
    AppState, app,
    config::{Config, SsoConfig},
    db::Db,
    git::Git,
    hooks,
    live::Hub,
    mail, runs,
};
use std::{sync::Arc, time::Duration};
use tower::{Layer, ServiceExt};

#[path = "api/ai.rs"]
mod ai;
#[path = "api/assistant.rs"]
mod assistant;
#[path = "api/machines.rs"]
mod machines;
#[path = "api/own.rs"]
mod own;
#[path = "api/pretend.rs"]
mod pretend;

const PASSWORD: &str = "correct horse battery";

#[derive(Clone)]
struct Client {
    app: Router,
    db: Db,
    hub: Arc<Hub>,
    git: Arc<Git>,
    state: AppState,
    cookie: Option<String>,
}

impl Client {
    async fn send(&self, method: Method, path: &str, body: Option<Value>) -> (StatusCode, Value) {
        let mut request = Request::builder().method(method).uri(format!("/api{path}"));
        if let Some(cookie) = &self.cookie {
            request = request.header(header::COOKIE, cookie);
        }
        let request = match body {
            Some(body) => request
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(body.to_string())),
            None => request.body(Body::empty()),
        };
        let response = self.app.clone().oneshot(request.unwrap()).await.unwrap();
        let status = response.status();
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }

    async fn get(&self, path: &str) -> (StatusCode, Value) {
        self.send(Method::GET, path, None).await
    }
    async fn post(&self, path: &str, body: Value) -> (StatusCode, Value) {
        self.send(Method::POST, path, Some(body)).await
    }
    async fn patch(&self, path: &str, body: Value) -> (StatusCode, Value) {
        self.send(Method::PATCH, path, Some(body)).await
    }
    async fn delete(&self, path: &str) -> (StatusCode, Value) {
        self.send(Method::DELETE, path, None).await
    }

    /// Signs up a new person and returns a client that acts as them.
    async fn sign_up(&self, name: &str) -> Client {
        let email = format!("{}@example.com", name.to_lowercase());
        let body = json!({ "name": name, "email": email, "password": PASSWORD });
        let request = Request::post("/api/auth/signup")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string()))
            .unwrap();
        let response = self.app.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::CREATED);
        let cookie = response.headers()[header::SET_COOKIE].to_str().unwrap();
        assert!(cookie.contains("HttpOnly") && cookie.contains("SameSite=Lax"));
        let cookie = cookie.split(';').next().unwrap().to_owned();
        Client {
            app: self.app.clone(),
            db: self.db.clone(),
            hub: self.hub.clone(),
            git: self.git.clone(),
            state: self.state.clone(),
            cookie: Some(cookie),
        }
    }

    /// Sends raw bytes and returns the whole response.
    async fn raw(&self, method: Method, path: &str, body: Vec<u8>) -> axum::response::Response {
        let request = Request::builder()
            .method(method)
            .uri(format!("/api{path}"))
            .header(header::COOKIE, self.cookie.clone().unwrap_or_default())
            .body(Body::from(body))
            .unwrap();
        self.app.clone().oneshot(request).await.unwrap()
    }

    /// Sends JSON and returns the answer as text.
    async fn raw_json(&self, path: &str, body: &Value) -> String {
        let request = Request::post(format!("/api{path}"))
            .header(header::COOKIE, self.cookie.clone().unwrap_or_default())
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string()))
            .unwrap();
        let response = self.app.clone().oneshot(request).await.unwrap();
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        String::from_utf8(bytes.to_vec()).unwrap()
    }

    async fn attach(&self, number: i64, name: &str, bytes: &[u8]) -> (StatusCode, Value) {
        let path = format!("/orgs/acme/projects/WEB/items/{number}/attachments?name={name}");
        let response = self.raw(Method::POST, &path, bytes.to_vec()).await;
        let status = response.status();
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }

    /// Connects to live updates.
    async fn listen(&self) -> Listener {
        let response = self.raw(Method::GET, "/events", vec![]).await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.headers()[header::CONTENT_TYPE],
            "text/event-stream"
        );
        Listener(response.into_body())
    }

    /// Unread notifications as "reason number", newest first.
    async fn unread(&self) -> Vec<String> {
        let (_, page) = self.get("/notifications").await;
        let items = page["items"].as_array().unwrap();
        let unread: Vec<String> = items
            .iter()
            .filter(|n| n["read"] == false)
            .map(|n| format!("{} {}", n["reason"].as_str().unwrap(), n["number"]))
            .collect();
        assert_eq!(page["unread"], unread.len());
        unread
    }

    async fn put(&self, path: &str, body: Value) -> (StatusCode, Value) {
        self.send(Method::PUT, path, Some(body)).await
    }

    /// Changes an item of WEB, whatever its revision, and returns the reply.
    async fn edit(&self, number: i64, mut body: Value) -> (StatusCode, Value) {
        let path = format!("/orgs/acme/projects/WEB/items/{number}");
        body["rev"] = self.get(&path).await.1["rev"].clone();
        self.patch(&path, body).await
    }

    /// Numbers of the items a query finds, page by page.
    async fn search(&self, definition: Value, limit: u32) -> Vec<i64> {
        let (mut found, mut after) = (Vec::new(), Value::Null);
        loop {
            let body = json!({
                "definition": definition, "today": today(0), "tz": "UTC",
                "after": after, "limit": limit,
            });
            let (status, page) = self.post("/orgs/acme/projects/WEB/search", body).await;
            assert_eq!(status, StatusCode::OK, "{page}");
            found.extend(
                page["items"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|i| i["number"].as_i64().unwrap()),
            );
            after = page["next"].clone();
            if after.is_null() {
                return found;
            }
        }
    }

    async fn create_org(&self, slug: &str) {
        let (status, org) = self
            .post("/orgs", json!({ "name": slug, "slug": slug }))
            .await;
        assert_eq!(status, StatusCode::CREATED, "{org}");
    }

    async fn create_project(&self, org: &str, key: &str) {
        let body = json!({ "key": key, "name": "Website" });
        let (status, project) = self.post(&format!("/orgs/{org}/projects"), body).await;
        assert_eq!(status, StatusCode::CREATED, "{project}");
    }

    async fn id(&self) -> String {
        self.get("/me").await.1["id"].as_str().unwrap().to_owned()
    }

    async fn plan(&self, org: &str, plan: &str) -> StatusCode {
        self.send(
            Method::PUT,
            &format!("/orgs/{org}/plan"),
            Some(json!({ "plan": plan })),
        )
        .await
        .0
    }

    /// Invites someone who then accepts.
    async fn bring_in(&self, other: &Client, org: &str, role: &str) {
        let email = other.get("/me").await.1["email"].clone();
        let body = json!({ "email": email, "role": role });
        let (status, invitation) = self.post(&format!("/orgs/{org}/invitations"), body).await;
        assert_eq!(status, StatusCode::CREATED, "{invitation}");
        let token = invitation["token"].as_str().unwrap();
        let (status, joined) = other
            .post(&format!("/invitations/{token}/accept"), json!({}))
            .await;
        assert_eq!(
            (status, &joined["slug"]),
            (StatusCode::OK, &json!(org)),
            "{joined}"
        );
    }

    async fn item(&self, body: Value) -> i64 {
        let (status, item) = self.post("/orgs/acme/projects/WEB/items", body).await;
        assert_eq!(status, StatusCode::CREATED, "{item}");
        item["number"].as_i64().unwrap()
    }

    /// Items of one page of a list, such as an item's history.
    async fn page(&self, path: &str) -> Vec<Value> {
        let (status, page) = self.get(path).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        page["items"].as_array().unwrap().clone()
    }

    /// Item numbers in list order.
    async fn order(&self, query: &str) -> Vec<i64> {
        let (status, page) = self
            .get(&format!("/orgs/acme/projects/WEB/items{query}"))
            .await;
        assert_eq!(status, StatusCode::OK, "{page}");
        let items = page["items"].as_array().unwrap();
        items
            .iter()
            .map(|i| i["number"].as_i64().unwrap())
            .collect()
    }
}

/// A day relative to today, as YYYY-MM-DD in UTC.
fn today(offset: i64) -> String {
    let day = chrono::Utc::now().date_naive() + chrono::Duration::days(offset);
    day.format("%Y-%m-%d").to_string()
}

struct Listener(Body);

impl Listener {
    /// The next note, or nothing if none comes within the time given.
    async fn next(&mut self, millis: u64) -> Option<Value> {
        let wait = Duration::from_millis(millis);
        loop {
            let frame = tokio::time::timeout(wait, self.0.frame())
                .await
                .ok()??
                .unwrap();
            let bytes = frame.into_data().unwrap();
            let text = std::str::from_utf8(&bytes).unwrap();
            // Lines without data only keep the connection open.
            if let Some(data) = text.lines().find_map(|line| line.strip_prefix("data: ")) {
                return Some(serde_json::from_str(data).unwrap());
            }
        }
    }

    /// Waits for a note about this topic, skipping others.
    async fn wait_for(&mut self, topic: &str) -> Value {
        loop {
            let note = self
                .next(5000)
                .await
                .unwrap_or_else(|| panic!("no note about {topic}"));
            if note["topic"] == topic {
                return note;
            }
        }
    }
}

async fn with_app<F, Fut>(test: F)
where
    F: FnOnce(Client) -> Fut,
    Fut: Future<Output = ()> + Send + 'static,
{
    with_config(|_| {}, test).await;
}

/// As `with_app`, on a server that is set up differently.
async fn with_config<F, Fut>(change: impl FnOnce(&mut Config), test: F)
where
    F: FnOnce(Client) -> Fut,
    Fut: Future<Output = ()> + Send + 'static,
{
    let mut config = Config {
        mongo_uri: std::env::var("SLIPWAY_MONGO_URI")
            .unwrap_or_else(|_| "mongodb://127.0.0.1:27017".into()),
        db_name: format!("slipway_test_{}", ObjectId::new().to_hex()),
        addr: String::new(),
        web_dir: "does-not-exist".into(),
        data_dir: std::env::temp_dir().join(format!("slipway-test-{}", ObjectId::new())),
        plan_changes: true,
        behind_proxy: false,
        secret_key: None,
        base_url: "http://slipway.test".into(),
        smtp_url: None,
        mail_from: String::new(),
        open_sign_up: true,
        passwords: true,
        sso: None,
        private_hooks: false,
        rate_limit: 10_000,
        secure_cookie: false,
        operator: None,
        ai: None,
    };
    change(&mut config);
    let db = Db::connect(&config.mongo_uri, &config.db_name)
        .await
        .expect("MongoDB is running");
    let state = AppState::new(db.clone(), &config).unwrap();
    let client = Client {
        app: app(state.clone(), &config),
        db: db.clone(),
        hub: state.hub.clone(),
        git: state.git.clone(),
        state,
        cookie: None,
    };
    // Run in a task so the database is dropped even when an assertion fails.
    let result = tokio::spawn(test(client)).await;
    db.drop_database().await.unwrap();
    let _ = std::fs::remove_dir_all(&config.data_dir);
    if let Err(e) = result {
        std::panic::resume_unwind(e.into_panic());
    }
}

/// Signs up Ada, who creates the organisation acme and the project WEB in it.
async fn ada_with_project(guest: &Client) -> Client {
    let ada = guest.sign_up("Ada").await;
    ada.create_org("acme").await;
    ada.create_project("acme", "web").await;
    ada
}

#[tokio::test]
async fn accounts_and_sessions() {
    with_app(|guest| async move {
        assert_eq!(guest.get("/me").await.0, StatusCode::UNAUTHORIZED);
        let ada = guest.sign_up("Ada").await;
        let (status, me) = ada.get("/me").await;
        assert_eq!((status, &me["name"]), (StatusCode::OK, &json!("Ada")));
        assert!(me.get("password_hash").is_none());

        let again = json!({ "name": "X", "email": "ADA@example.com", "password": PASSWORD });
        assert_eq!(
            guest.post("/auth/signup", again).await.0,
            StatusCode::CONFLICT
        );
        let short = json!({ "name": "X", "email": "x@example.com", "password": "short" });
        assert_eq!(
            guest.post("/auth/signup", short).await.0,
            StatusCode::BAD_REQUEST
        );

        let login = |email: &str, password: &str| json!({ "email": email, "password": password });
        let good = guest
            .post("/auth/login", login("Ada@example.com", PASSWORD))
            .await;
        assert_eq!(good.0, StatusCode::OK);
        let wrong = guest
            .post("/auth/login", login("ada@example.com", "wrong password"))
            .await;
        let unknown = guest
            .post("/auth/login", login("no@example.com", "wrong password"))
            .await;
        assert_eq!(wrong.0, StatusCode::UNAUTHORIZED);
        assert_eq!(
            wrong, unknown,
            "the reply must not reveal which emails have accounts"
        );

        assert_eq!(
            ada.send(Method::POST, "/auth/logout", None).await.0,
            StatusCode::NO_CONTENT
        );
        assert_eq!(ada.get("/me").await.0, StatusCode::UNAUTHORIZED);
    })
    .await;
}

#[tokio::test]
async fn writes_from_other_websites_are_blocked() {
    with_app(|guest| async move {
        let ada = guest.sign_up("Ada").await;
        for (origin, expected) in [
            ("https://evil.example", StatusCode::FORBIDDEN),
            ("http://slipway.test", StatusCode::CREATED),
        ] {
            let request = Request::post("/api/orgs")
                .header(header::HOST, "slipway.test")
                .header(header::ORIGIN, origin)
                .header(header::COOKIE, ada.cookie.as_ref().unwrap())
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({ "slug": "acme", "name": "Acme" }).to_string(),
                ))
                .unwrap();
            assert_eq!(
                ada.app.clone().oneshot(request).await.unwrap().status(),
                expected
            );
        }
    })
    .await;
}

#[tokio::test]
async fn project_roles_and_membership() {
    with_app(|guest| async move {
        let ada = ada_with_project(&guest).await;
        let bob = guest.sign_up("Bob").await;
        let bob_id = bob.id().await;
        let add = json!({ "user_id": bob_id, "role": "viewer" });
        let people = "/orgs/acme/projects/WEB/members";

        // Only people from the organisation can be added.
        assert_eq!(
            ada.post(people, add.clone()).await.0,
            StatusCode::BAD_REQUEST
        );
        ada.bring_in(&bob, "acme", "member").await;

        // Being in the organisation does not open its projects.
        assert_eq!(
            bob.get("/orgs/acme/projects").await,
            (StatusCode::OK, json!([]))
        );
        assert_eq!(
            bob.get("/orgs/acme/projects/WEB").await.0,
            StatusCode::NOT_FOUND
        );
        assert_eq!(ada.post(people, add.clone()).await.0, StatusCode::OK);
        assert_eq!(ada.post(people, add).await.0, StatusCode::CONFLICT);

        // Viewers read but do not write.
        let items = "/orgs/acme/projects/WEB/items";
        let task = json!({ "type": "task", "title": "Try", "assignee_id": bob_id });
        assert_eq!(bob.get(items).await.0, StatusCode::OK);
        assert_eq!(bob.post(items, task.clone()).await.0, StatusCode::FORBIDDEN);

        // Members write but do not manage people, nor delete the project.
        let bob_path = format!("{people}/{bob_id}");
        let member = json!({ "role": "member" });
        assert_eq!(ada.patch(&bob_path, member).await.0, StatusCode::OK);
        let number = bob.item(task).await;
        assert_eq!(
            bob.patch(&bob_path, json!({ "role": "admin" })).await.0,
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            bob.delete("/orgs/acme/projects/WEB").await.0,
            StatusCode::FORBIDDEN
        );

        // The owner of the organisation keeps access without being listed in the project.
        let ada_path = format!("{people}/{}", ada.id().await);
        assert_eq!(ada.delete(&ada_path).await.0, StatusCode::OK);
        assert_eq!(ada.get("/orgs/acme/projects/WEB").await.1["role"], "admin");

        // Removing someone unassigns their work and ends their access.
        assert_eq!(ada.delete(&bob_path).await.0, StatusCode::OK);
        assert_eq!(
            bob.get("/orgs/acme/projects/WEB").await.0,
            StatusCode::NOT_FOUND
        );
        let (_, item) = ada.get(&format!("{items}/{number}")).await;
        assert_eq!(item["assignee_id"], Value::Null);
    })
    .await;
}

#[tokio::test]
async fn editing_records_history_and_detects_conflicts() {
    with_app(|guest| async move {
        let ada = ada_with_project(&guest).await;
        let number = ada
            .item(json!({ "type": "story", "title": " Sign in ", "tags": ["UI", "ui", "Auth"] }))
            .await;
        let path = format!("/orgs/acme/projects/WEB/items/{number}");
        let (_, item) = ada.get(&path).await;
        assert_eq!(item["title"], "Sign in");
        assert_eq!(item["tags"], json!(["auth", "ui"]));
        assert_eq!((&item["rev"], &item["state"]), (&json!(1), &json!("todo")));

        let edit = json!({ "rev": 1, "title": "Log in", "state": "doing", "points": 3 });
        let (status, item) = ada.patch(&path, edit).await;
        assert_eq!(status, StatusCode::OK, "{item}");
        assert_eq!((&item["rev"], &item["points"]), (&json!(2), &json!(3.0)));
        let latest = &ada.page(&format!("{path}/activity")).await[0];
        assert_eq!(latest["actor_name"], "Ada");
        assert_eq!(
            latest["changes"],
            json!([
                { "field": "title", "from": "Sign in", "to": "Log in" },
                { "field": "state", "from": "To do", "to": "In progress" },
                { "field": "points", "from": null, "to": "3" },
            ])
        );

        // An edit based on the old revision is refused and changes nothing.
        let late = json!({ "rev": 1, "title": "Overwrite" });
        assert_eq!(ada.patch(&path, late).await.0, StatusCode::CONFLICT);

        // null clears a value, an absent field keeps it, and a no-op adds no history.
        let (_, item) = ada.patch(&path, json!({ "rev": 2, "points": null })).await;
        assert_eq!(
            (&item["points"], &item["title"]),
            (&Value::Null, &json!("Log in"))
        );
        let (_, item) = ada
            .patch(&path, json!({ "rev": 3, "title": "Log in" }))
            .await;
        assert_eq!(item["rev"], 3);
        assert_eq!(ada.page(&format!("{path}/activity")).await.len(), 3);

        for invalid in [
            json!({ "rev": 3, "title": "  " }),
            json!({ "rev": 3, "priority": 9 }),
            json!({ "rev": 3, "points": -1 }),
            json!({ "rev": 3, "state": "paused" }),
            json!({ "rev": 3, "assignee_id": ObjectId::new().to_hex() }),
        ] {
            let (status, body) = ada.patch(&path, invalid.clone()).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{invalid}");
            assert!(body["error"].is_string());
        }
    })
    .await;
}

#[tokio::test]
async fn simultaneous_edits_and_creates_stay_consistent() {
    with_app(|guest| async move {
        let ada = ada_with_project(&guest).await;
        let new = |i: usize| {
            let ada = ada.clone();
            tokio::spawn(async move {
                ada.item(json!({ "type": "task", "title": format!("Task {i}") }))
                    .await
            })
        };
        let mut numbers = Vec::new();
        for task in (0..20).map(new).collect::<Vec<_>>() {
            numbers.push(task.await.unwrap());
        }
        numbers.sort();
        assert_eq!(numbers, (1..=20).collect::<Vec<_>>());

        // Ten edits from the same revision: exactly one wins, and history shows only that one.
        let edit = |i: usize| {
            let ada = ada.clone();
            let body = json!({ "rev": 1, "title": format!("Edit {i}") });
            tokio::spawn(async move { ada.patch("/orgs/acme/projects/WEB/items/1", body).await.0 })
        };
        let mut won = 0;
        for task in (0..10).map(edit).collect::<Vec<_>>() {
            match task.await.unwrap() {
                StatusCode::OK => won += 1,
                status => assert_eq!(status, StatusCode::CONFLICT),
            }
        }
        let (_, item) = ada.get("/orgs/acme/projects/WEB/items/1").await;
        assert_eq!((won, &item["rev"]), (1, &json!(2)));
        assert_eq!(
            ada.page("/orgs/acme/projects/WEB/items/1/activity")
                .await
                .len(),
            2
        );
    })
    .await;
}

#[tokio::test]
async fn hierarchy_rules() {
    with_app(|guest| async move {
        let ada = ada_with_project(&guest).await;
        let epic = ada.item(json!({ "type": "epic", "title": "Launch" })).await;
        let story = ada
            .item(json!({ "type": "story", "title": "Page", "parent": epic }))
            .await;
        let task = ada
            .item(json!({ "type": "task", "title": "Copy", "parent": story }))
            .await;

        let under_task = json!({ "type": "story", "title": "No", "parent": task });
        assert_eq!(
            ada.post("/orgs/acme/projects/WEB/items", under_task)
                .await
                .0,
            StatusCode::BAD_REQUEST
        );
        let missing = json!({ "type": "task", "title": "No", "parent": 999 });
        assert_eq!(
            ada.post("/orgs/acme/projects/WEB/items", missing).await.0,
            StatusCode::BAD_REQUEST
        );

        // A loop, and a type change that would leave a child above its parent.
        let epic_path = format!("/orgs/acme/projects/WEB/items/{epic}");
        let story_path = format!("/orgs/acme/projects/WEB/items/{story}");
        let looped = json!({ "rev": 1, "parent": story });
        assert_eq!(
            ada.patch(&epic_path, looped).await.0,
            StatusCode::BAD_REQUEST
        );
        let demoted = json!({ "rev": 1, "type": "task" });
        assert_eq!(
            ada.patch(&story_path, demoted).await.0,
            StatusCode::BAD_REQUEST
        );

        let (_, item) = ada.get(&epic_path).await;
        assert_eq!(item["parent_item"], Value::Null);
        assert_eq!(
            ada.get(&story_path).await.1["parent_item"]["title"],
            "Launch"
        );
        assert_eq!(ada.order(&format!("?parent={epic}")).await, [story]);
        assert_eq!(ada.order("?parent=none").await, [epic]);
        assert_eq!(
            ada.page("/orgs/acme/projects/WEB/items?parent=none").await[0]["child_count"],
            1
        );

        // Deleting a parent keeps the children.
        assert_eq!(ada.delete(&epic_path).await.0, StatusCode::NO_CONTENT);
        assert_eq!(ada.get(&epic_path).await.0, StatusCode::NOT_FOUND);
        assert_eq!(ada.get(&story_path).await.1["parent"], Value::Null);
    })
    .await;
}

#[tokio::test]
async fn ordering_survives_many_moves() {
    with_app(|guest| async move {
        let ada = ada_with_project(&guest).await;
        for title in ["A", "B", "C", "D"] {
            ada.item(json!({ "type": "task", "title": title })).await;
        }
        assert_eq!(ada.order("").await, [1, 2, 3, 4]);

        let place = |number: i64, state: &str, before: Option<i64>| {
            let path = format!("/orgs/acme/projects/WEB/items/{number}/move");
            let body = json!({ "state": state, "before": before });
            let ada = ada.clone();
            async move { ada.post(&path, body).await }
        };
        // Order alone keeps the revision; a new column is a real change.
        let (_, item) = place(4, "todo", Some(1)).await;
        assert_eq!(item["rev"], 1);
        assert_eq!(ada.order("").await, [4, 1, 2, 3]);
        let (_, item) = place(1, "doing", None).await;
        assert_eq!((&item["rev"], &item["state"]), (&json!(2), &json!("doing")));
        assert_eq!(ada.order("").await, [4, 2, 3, 1]);

        // Keep dropping into the same gap until ranks run out and get renumbered.
        for round in 0..80 {
            let (moved, other) = if round % 2 == 0 { (4, 2) } else { (2, 4) };
            assert_eq!(place(moved, "todo", Some(3)).await.0, StatusCode::OK);
            assert_eq!(ada.order("").await, [other, moved, 3, 1], "round {round}");
        }
        // After an item, which also works at the very end.
        for (after, expected) in [(3, [2, 3, 4, 1]), (1, [2, 3, 1, 4])] {
            let body = json!({ "state": "todo", "after": after });
            assert_eq!(
                ada.post("/orgs/acme/projects/WEB/items/4/move", body)
                    .await
                    .0,
                StatusCode::OK
            );
            assert_eq!(ada.order("").await, expected);
        }
        let both = json!({ "state": "todo", "before": 1, "after": 2 });
        let (status, _) = ada.post("/orgs/acme/projects/WEB/items/4/move", both).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(place(1, "todo", Some(1)).await.0, StatusCode::BAD_REQUEST);
        assert_eq!(place(1, "todo", Some(99)).await.0, StatusCode::NOT_FOUND);
    })
    .await;
}

#[tokio::test]
async fn sprints_search_and_comments() {
    with_app(|guest| async move {
        let ada = ada_with_project(&guest).await;
        let backwards = json!({ "name": "S", "start": "2027-01-15", "end": "2027-01-04" });
        assert_eq!(
            ada.post("/orgs/acme/projects/WEB/sprints", backwards)
                .await
                .0,
            StatusCode::BAD_REQUEST
        );
        let sprint = json!({ "name": "Sprint 1", "start": "2027-01-04", "end": "2027-01-15" });
        let (status, sprint) = ada.post("/orgs/acme/projects/WEB/sprints", sprint).await;
        assert_eq!(status, StatusCode::CREATED);
        let id = sprint["id"].as_str().unwrap();

        let planned = json!({ "type": "bug", "title": "Crash (100%)", "sprint_id": id });
        let planned = ada.item(planned).await;
        let loose = ada
            .item(json!({ "type": "task", "title": "Tidy", "tags": ["Ops"] }))
            .await;

        assert_eq!(ada.order("?type=bug,task").await, [planned, loose]);
        assert_eq!(ada.order(&format!("?sprint={id}")).await, [planned]);
        assert_eq!(ada.order("?sprint=none").await, [loose]);
        assert_eq!(ada.order("?type=bug").await, [planned]);
        assert_eq!(ada.order("?tag=ops").await, [loose]);
        assert_eq!(ada.order("?assignee=none&limit=1").await, [planned]);
        // Search text is taken literally, not as a pattern.
        assert_eq!(ada.order("?q=crash%20(100%25)").await, [planned]);
        assert_eq!(ada.order("?q=.*").await, Vec::<i64>::new());
        assert_eq!(ada.order("?q=WEB-2").await, [loose]);

        let path = format!("/orgs/acme/projects/WEB/items/{planned}");
        let blank = ada
            .post(&format!("{path}/comments"), json!({ "body": "  " }))
            .await;
        assert_eq!(blank.0, StatusCode::BAD_REQUEST);
        let comment = ada
            .post(&format!("{path}/comments"), json!({ "body": "Seen it" }))
            .await;
        assert_eq!(comment.0, StatusCode::CREATED);
        for n in 1..=4 {
            let body = json!({ "body": format!("Note {n}") });
            assert_eq!(
                ada.post(&format!("{path}/comments"), body).await.0,
                StatusCode::CREATED
            );
        }
        // Newest first, two at a time, with nothing skipped or repeated.
        let (mut seen, mut after) = (Vec::new(), String::new());
        loop {
            let (_, page) = ada.get(&format!("{path}/comments?limit=2{after}")).await;
            for comment in page["items"].as_array().unwrap() {
                seen.push(comment["body"].as_str().unwrap().to_owned());
            }
            let Some(next) = page["next"].as_str() else {
                break;
            };
            after = format!("&after={next}");
        }
        assert_eq!(seen, ["Note 4", "Note 3", "Note 2", "Note 1", "Seen it"]);

        let (_, progress) = ada.get("/orgs/acme/projects/WEB/sprints/progress").await;
        assert_eq!(
            progress,
            json!([{ "sprint_id": id, "total": 1, "done": 0 }])
        );

        // Deleting a sprint returns its work to the backlog.
        let sprint_path = format!("/orgs/acme/projects/WEB/sprints/{id}");
        assert_eq!(ada.delete(&sprint_path).await.0, StatusCode::NO_CONTENT);
        assert_eq!(ada.order("?sprint=none").await, [planned, loose]);
    })
    .await;
}

#[tokio::test]
async fn profile_photos() {
    with_app(|guest| async move {
        let ada = ada_with_project(&guest).await;
        let bob = guest.sign_up("Bob").await;
        let send = |who: &Client, method: Method, path: &str, body: Vec<u8>| {
            let request = Request::builder()
                .method(method)
                .uri(path)
                .header(header::COOKIE, who.cookie.clone().unwrap_or_default())
                // A false claim on purpose: the server must go by the content.
                .header(header::CONTENT_TYPE, "image/svg+xml")
                .body(Body::from(body))
                .unwrap();
            let app = who.app.clone();
            async move { app.oneshot(request).await.unwrap() }
        };
        let put = |body: Vec<u8>| send(&ada, Method::PUT, "/api/me/photo", body);
        let png = b"\x89PNG\r\n\x1a\nfirst".to_vec();
        let jpeg = b"\xff\xd8\xffsecond".to_vec();

        assert_eq!(ada.get("/me").await.1["photo"], Value::Null);
        assert_eq!(
            put(b"<svg onload=alert(1)>".to_vec()).await.status(),
            StatusCode::BAD_REQUEST
        );
        let mut huge = png.clone();
        huge.resize(1024 * 1024 + 1, 0);
        assert_eq!(put(huge).await.status(), StatusCode::BAD_REQUEST);

        assert_eq!(put(png.clone()).await.status(), StatusCode::OK);
        let first = ada.get("/me").await.1["photo"].as_str().unwrap().to_owned();
        let response = send(&ada, Method::GET, &first, vec![]).await;
        assert_eq!(response.headers()[header::CONTENT_TYPE], "image/png");
        assert_eq!(
            response.headers()[header::X_CONTENT_TYPE_OPTIONS],
            "nosniff"
        );
        assert_eq!(
            response.into_body().collect().await.unwrap().to_bytes(),
            png
        );

        // Only people in an organisation with Ada can see her photo.
        assert_eq!(
            send(&guest, Method::GET, &first, vec![]).await.status(),
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            send(&bob, Method::GET, &first, vec![]).await.status(),
            StatusCode::NOT_FOUND
        );
        ada.bring_in(&bob, "acme", "admin").await;
        assert_eq!(
            send(&bob, Method::GET, &first, vec![]).await.status(),
            StatusCode::OK
        );

        // Replacing a photo changes its address, and project members see the new one.
        assert_eq!(put(jpeg).await.status(), StatusCode::OK);
        let (_, project) = bob.get("/orgs/acme/projects/WEB").await;
        let second = project["members"][0]["photo"].as_str().unwrap().to_owned();
        assert_ne!(first, second);
        let response = send(&bob, Method::GET, &second, vec![]).await;
        assert_eq!(response.headers()[header::CONTENT_TYPE], "image/jpeg");

        assert_eq!(ada.delete("/me/photo").await.1["photo"], Value::Null);
        assert_eq!(
            send(&ada, Method::GET, &second, vec![]).await.status(),
            StatusCode::NOT_FOUND
        );
    })
    .await;
}

#[tokio::test]
async fn item_pages_follow_on_exactly() {
    with_app(|guest| async move {
        let ada = ada_with_project(&guest).await;
        for n in 1..=7 {
            let points = if n <= 3 { json!(n) } else { Value::Null };
            ada.item(json!({ "type": "task", "title": format!("T{n}"), "points": points }))
                .await;
        }
        ada.post(
            "/orgs/acme/projects/WEB/items/7/move",
            json!({ "state": "todo", "before": 1 }),
        )
        .await;

        let (_, first) = ada.get("/orgs/acme/projects/WEB/items?limit=3").await;
        assert_eq!(
            (&first["total"], &first["points"]),
            (&json!(7), &json!(6.0))
        );
        let (mut seen, mut page) = (Vec::new(), first);
        loop {
            for item in page["items"].as_array().unwrap() {
                seen.push(item["number"].as_i64().unwrap());
            }
            let Some(next) = page["next"].as_str().map(str::to_owned) else {
                break;
            };
            page = ada
                .get(&format!(
                    "/orgs/acme/projects/WEB/items?limit=3&after={next}"
                ))
                .await
                .1;
            assert!(page.get("total").is_none());
        }
        assert_eq!(seen, [7, 1, 2, 3, 4, 5, 6]);

        for bad in [
            "after=nonsense",
            "after=NaN_1",
            "parent=x",
            "state=paused",
            "limit=-1",
        ] {
            let (status, body) = ada
                .get(&format!("/orgs/acme/projects/WEB/items?{bad}"))
                .await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{bad}");
            assert!(body["error"].is_string(), "{bad}");
        }
        assert!(ada.get("/orgs/acme/projects/WEB/items/abc").await.1["error"].is_string());
    })
    .await;
}

#[tokio::test]
async fn guessing_passwords_is_limited() {
    with_app(|guest| async move {
        guest.sign_up("Ada").await;
        guest.sign_up("Bob").await;
        let login = |name: &str, password: &str| {
            let body = json!({ "email": format!("{name}@example.com"), "password": password });
            let guest = guest.clone();
            async move { guest.post("/auth/login", body).await.0 }
        };
        for _ in 0..10 {
            assert_eq!(
                login("ada", "wrong password").await,
                StatusCode::UNAUTHORIZED
            );
        }
        assert_eq!(login("ada", PASSWORD).await, StatusCode::TOO_MANY_REQUESTS);
        // Other accounts still work, and signing in resets the count.
        for _ in 0..12 {
            assert_eq!(login("bob", PASSWORD).await, StatusCode::OK);
        }
    })
    .await;
}

#[tokio::test]
async fn name_and_password_changes() {
    with_app(|guest| async move {
        let ada = guest.sign_up("Ada").await;
        assert_eq!(
            ada.patch("/me", json!({ "name": " Ada L " })).await.1["name"],
            "Ada L"
        );
        assert_eq!(
            ada.patch("/me", json!({ "name": "" })).await.0,
            StatusCode::BAD_REQUEST
        );

        // A second browser, signed in to the same account.
        let request = Request::post("/api/auth/login")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                json!({ "email": "ada@example.com", "password": PASSWORD }).to_string(),
            ))
            .unwrap();
        let response = guest.app.clone().oneshot(request).await.unwrap();
        let cookie = response.headers()[header::SET_COOKIE].to_str().unwrap();
        let cookie = cookie.split(';').next().map(str::to_owned);
        let other = Client {
            app: guest.app.clone(),
            db: guest.db.clone(),
            hub: guest.hub.clone(),
            git: guest.git.clone(),
            state: guest.state.clone(),
            cookie,
        };
        assert_eq!(other.get("/me").await.0, StatusCode::OK);

        let change = |current: &str, new: &str| json!({ "current": current, "new": new });
        let new = "an even better password";
        assert_eq!(
            ada.post("/me/password", change("nope", new)).await.0,
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            ada.post("/me/password", change(PASSWORD, "x")).await.0,
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            ada.post("/me/password", change(PASSWORD, new)).await.0,
            StatusCode::NO_CONTENT
        );
        assert_eq!(ada.get("/me").await.0, StatusCode::OK);
        assert_eq!(other.get("/me").await.0, StatusCode::UNAUTHORIZED);
        for (password, expected) in [(PASSWORD, StatusCode::UNAUTHORIZED), (new, StatusCode::OK)] {
            let body = json!({ "email": "ada@example.com", "password": password });
            assert_eq!(guest.post("/auth/login", body).await.0, expected);
        }
    })
    .await;
}

#[tokio::test]
async fn standard_responses() {
    with_app(|guest| async move {
        assert_eq!(
            guest.get("/health").await,
            (StatusCode::OK, json!({ "status": "ok" }))
        );
        assert_eq!(
            guest.delete("/health").await.0,
            StatusCode::METHOD_NOT_ALLOWED
        );
        for (path, status) in [("/api/me", 401), ("/assets/missing.js", 404)] {
            let request = Request::get(path).body(Body::empty()).unwrap();
            let response = guest.app.clone().oneshot(request).await.unwrap();
            assert_eq!(response.status(), status);
            let headers = response.headers();
            let policy = headers[header::CONTENT_SECURITY_POLICY].to_str().unwrap();
            assert!(policy.contains("frame-ancestors 'none'"));
            assert_eq!(headers[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
            assert!(
                !headers[header::CACHE_CONTROL]
                    .to_str()
                    .unwrap()
                    .contains("immutable")
            );
        }
    })
    .await;
}

#[tokio::test]
async fn organisations_cannot_reach_each_other() {
    with_app(|guest| async move {
        let ada = ada_with_project(&guest).await;
        let eve = guest.sign_up("Eve").await;
        eve.create_org("evil").await;
        // The same key in another organisation is a different project.
        eve.create_project("evil", "WEB").await;
        let taken = json!({ "name": "Copy", "slug": "ACME" });
        assert_eq!(eve.post("/orgs", taken).await.0, StatusCode::CONFLICT);

        let number = ada.item(json!({ "type": "task", "title": "Secret" })).await;
        let sprint = json!({ "name": "S", "start": "2027-01-04", "end": "2027-01-15" });
        let sprint = ada.post("/orgs/acme/projects/WEB/sprints", sprint).await.1;
        let sprint_id = sprint["id"].as_str().unwrap();
        let (ada_id, eve_id) = (ada.id().await, eve.id().await);
        let invite = json!({ "email": "new@example.com", "role": "member" });
        let invitation = ada.post("/orgs/acme/invitations", invite.clone()).await.1;
        let invitation_id = invitation["id"].as_str().unwrap();

        // Every address under acme, by every method: Eve must not learn that any exists.
        let project = "/orgs/acme/projects/WEB";
        let item = format!("{project}/items/{number}");
        let task = json!({ "type": "task", "title": "X" });
        let attempts = [
            (Method::GET, "/orgs/acme".to_owned(), None),
            (
                Method::PATCH,
                "/orgs/acme".into(),
                Some(json!({ "name": "X" })),
            ),
            (Method::DELETE, "/orgs/acme".into(), None),
            (
                Method::PUT,
                "/orgs/acme/plan".into(),
                Some(json!({ "plan": "team" })),
            ),
            (
                Method::PATCH,
                format!("/orgs/acme/members/{ada_id}"),
                Some(json!({ "role": "member" })),
            ),
            (Method::DELETE, format!("/orgs/acme/members/{ada_id}"), None),
            (Method::DELETE, format!("/orgs/acme/members/{eve_id}"), None),
            (Method::GET, "/orgs/acme/invitations".into(), None),
            (Method::POST, "/orgs/acme/invitations".into(), Some(invite)),
            (
                Method::DELETE,
                format!("/orgs/acme/invitations/{invitation_id}"),
                None,
            ),
            (Method::GET, "/orgs/acme/projects".into(), None),
            (
                Method::POST,
                "/orgs/acme/projects".into(),
                Some(json!({ "key": "AB", "name": "X" })),
            ),
            (Method::GET, project.into(), None),
            (Method::PATCH, project.into(), Some(json!({ "name": "X" }))),
            (Method::DELETE, project.into(), None),
            (
                Method::POST,
                format!("{project}/members"),
                Some(json!({ "user_id": eve_id, "role": "admin" })),
            ),
            (
                Method::PATCH,
                format!("{project}/members/{ada_id}"),
                Some(json!({ "role": "viewer" })),
            ),
            (Method::DELETE, format!("{project}/members/{ada_id}"), None),
            (Method::GET, format!("{project}/sprints"), None),
            (Method::GET, format!("{project}/sprints/progress"), None),
            (
                Method::POST,
                format!("{project}/sprints"),
                Some(sprint.clone()),
            ),
            (
                Method::PATCH,
                format!("{project}/sprints/{sprint_id}"),
                Some(sprint.clone()),
            ),
            (
                Method::DELETE,
                format!("{project}/sprints/{sprint_id}"),
                None,
            ),
            (Method::GET, format!("{project}/items"), None),
            (Method::POST, format!("{project}/items"), Some(task.clone())),
            (Method::GET, item.clone(), None),
            (
                Method::PATCH,
                item.clone(),
                Some(json!({ "rev": 1, "title": "X" })),
            ),
            (Method::DELETE, item.clone(), None),
            (
                Method::POST,
                format!("{item}/move"),
                Some(json!({ "state": "done" })),
            ),
            (Method::GET, format!("{item}/comments"), None),
            (
                Method::POST,
                format!("{item}/comments"),
                Some(json!({ "body": "X" })),
            ),
            (Method::GET, format!("{item}/activity"), None),
            (Method::GET, format!("{item}/attachments"), None),
            (Method::POST, format!("{item}/attachments?name=x"), None),
            (Method::PUT, format!("{item}/follow"), None),
            (Method::DELETE, format!("{item}/follow"), None),
            (
                Method::GET,
                format!("{project}/attachments/{sprint_id}"),
                None,
            ),
            (
                Method::DELETE,
                format!("{project}/attachments/{sprint_id}"),
                None,
            ),
            (
                Method::GET,
                format!("{project}/sprints/{sprint_id}/burndown"),
                None,
            ),
            (
                Method::GET,
                format!("{project}/sprints/{sprint_id}/capacity"),
                None,
            ),
            (
                Method::PUT,
                format!("{project}/sprints/{sprint_id}/capacity"),
                Some(json!({ "people": [] })),
            ),
            (
                Method::GET,
                format!("{project}/sprints/velocity?today=2027-01-04"),
                None,
            ),
            (
                Method::PUT,
                format!("{project}/states"),
                Some(json!({ "rev": 1, "states": [] })),
            ),
            (
                Method::PUT,
                format!("{project}/fields"),
                Some(json!({ "rev": 1, "fields": [] })),
            ),
            (Method::GET, format!("{project}/queries"), None),
            (
                Method::POST,
                format!("{project}/queries"),
                Some(json!({ "name": "Q", "definition": {} })),
            ),
            (
                Method::PUT,
                format!("{project}/queries/{sprint_id}"),
                Some(json!({ "name": "Q", "definition": {} })),
            ),
            (
                Method::DELETE,
                format!("{project}/queries/{sprint_id}"),
                None,
            ),
            (
                Method::POST,
                format!("{project}/search"),
                Some(json!({ "definition": {}, "today": "2027-01-04" })),
            ),
            (
                Method::POST,
                format!("{project}/breakdown"),
                Some(json!({ "definition": {}, "today": "2027-01-04", "by": "state" })),
            ),
            (Method::GET, format!("{project}/dashboards"), None),
            (Method::GET, format!("{project}/repos"), None),
            (
                Method::POST,
                format!("{project}/repos"),
                Some(json!({ "name": "x" })),
            ),
            (Method::GET, format!("{project}/repos/x"), None),
            (Method::PATCH, format!("{project}/repos/x"), Some(json!({}))),
            (Method::DELETE, format!("{project}/repos/x"), None),
            (Method::GET, format!("{project}/repos/x/versions"), None),
            (Method::GET, format!("{project}/repos/x/tree"), None),
            (Method::GET, format!("{project}/repos/x/file?path=a"), None),
            (Method::GET, format!("{project}/repos/x/raw?path=a"), None),
            (Method::GET, format!("{project}/repos/x/commits"), None),
            (Method::GET, format!("{item}/code"), None),
            (Method::GET, format!("{project}/runs"), None),
            (
                Method::POST,
                format!("{project}/runs"),
                Some(json!({ "repo": "x" })),
            ),
            (Method::GET, format!("{project}/runs/1"), None),
            (Method::POST, format!("{project}/runs/1/again"), None),
            (Method::POST, format!("{project}/runs/1/stop"), None),
            (Method::GET, format!("{project}/runs/1/jobs/a/log"), None),
            (
                Method::POST,
                format!("{project}/runs/1/jobs/a/decision"),
                Some(json!({ "approve": true })),
            ),
            (
                Method::GET,
                format!("{project}/runs/1/artifacts/000000000000000000000000"),
                None,
            ),
            (Method::GET, format!("{project}/environments"), None),
            (
                Method::PUT,
                format!("{project}/environments/x"),
                Some(json!({})),
            ),
            (Method::DELETE, format!("{project}/environments/x"), None),
            (Method::GET, format!("{project}/secrets"), None),
            (
                Method::POST,
                format!("{project}/secrets"),
                Some(json!({ "name": "A", "value": "a" })),
            ),
            (Method::DELETE, format!("{project}/secrets/A"), None),
            (Method::GET, format!("{project}/pages"), None),
            (
                Method::POST,
                format!("{project}/pages"),
                Some(json!({ "title": "a" })),
            ),
            (Method::GET, format!("{project}/pages/search?q=a"), None),
            (
                Method::GET,
                format!("{project}/pages/000000000000000000000000"),
                None,
            ),
            (
                Method::PATCH,
                format!("{project}/pages/000000000000000000000000"),
                Some(json!({})),
            ),
            (
                Method::DELETE,
                format!("{project}/pages/000000000000000000000000"),
                None,
            ),
            (
                Method::GET,
                format!("{project}/pages/000000000000000000000000/versions"),
                None,
            ),
            (
                Method::GET,
                format!("{project}/pages/000000000000000000000000/versions/1"),
                None,
            ),
            (Method::GET, format!("{project}/tests"), None),
            (
                Method::POST,
                format!("{project}/tests"),
                Some(json!({ "title": "a" })),
            ),
            (Method::GET, format!("{project}/tests/areas"), None),
            (
                Method::PUT,
                format!("{project}/tests/1"),
                Some(json!({ "title": "a" })),
            ),
            (Method::DELETE, format!("{project}/tests/1"), None),
            (Method::GET, format!("{project}/test-runs"), None),
            (
                Method::POST,
                format!("{project}/test-runs"),
                Some(json!({ "name": "a" })),
            ),
            (Method::GET, format!("{project}/test-runs/1"), None),
            (
                Method::PATCH,
                format!("{project}/test-runs/1"),
                Some(json!({ "open": false })),
            ),
            (Method::DELETE, format!("{project}/test-runs/1"), None),
            (
                Method::PUT,
                format!("{project}/test-runs/1/results/000000000000000000000000"),
                Some(json!({})),
            ),
            (Method::GET, format!("{project}/packages"), None),
            (
                Method::DELETE,
                format!("{project}/packages?name=a&version=1"),
                None,
            ),
            (Method::GET, format!("{project}/npm/a"), None),
            (Method::PUT, format!("{project}/npm/a"), Some(json!({}))),
            (Method::GET, format!("{project}/npm/a/-/a-1.tgz"), None),
            (Method::GET, format!("{project}/files/a/1/a.txt"), None),
            (
                Method::PUT,
                format!("{project}/files/a/1/a.txt"),
                Some(json!({})),
            ),
            (Method::GET, "/orgs/acme/audit".into(), None),
            (
                Method::POST,
                format!("{project}/items/batch"),
                Some(json!({ "items": [] })),
            ),
            (
                Method::POST,
                format!("{project}/tests/batch"),
                Some(json!({ "cases": [] })),
            ),
            (Method::GET, format!("{project}/items/export"), None),
            (
                Method::POST,
                format!("{project}/search/export"),
                Some(json!({ "definition": {}, "today": "2026-01-01" })),
            ),
            (Method::GET, format!("{project}/sprints/export"), None),
            (Method::GET, format!("{project}/tests/export"), None),
            (Method::GET, format!("{project}/test-runs/1/export"), None),
            (Method::GET, format!("{project}/pages/export"), None),
            (Method::GET, format!("{project}/export"), None),
            (Method::GET, "/orgs/acme/audit/export".into(), None),
            (Method::GET, "/orgs/acme/members/export".into(), None),
            (Method::GET, format!("{project}/hooks"), None),
            (
                Method::POST,
                format!("{project}/hooks"),
                Some(json!({ "url": "https://example.com", "events": ["item"] })),
            ),
            (
                Method::PUT,
                format!("{project}/hooks/000000000000000000000000"),
                Some(json!({ "url": "https://example.com", "events": ["item"] })),
            ),
            (
                Method::DELETE,
                format!("{project}/hooks/000000000000000000000000"),
                None,
            ),
            (
                Method::POST,
                format!("{project}/hooks/000000000000000000000000/ping"),
                None,
            ),
            (
                Method::POST,
                format!("{project}/hooks/000000000000000000000000/deliveries/a/again"),
                None,
            ),
            (Method::GET, "/orgs/acme/runners".into(), None),
            (
                Method::POST,
                "/orgs/acme/runners".into(),
                Some(json!({ "name": "a" })),
            ),
            (
                Method::DELETE,
                "/orgs/acme/runners/000000000000000000000000".into(),
                None,
            ),
            (
                Method::POST,
                format!("{project}/repos/x/branches"),
                Some(json!({ "name": "a", "from": "b" })),
            ),
            (
                Method::DELETE,
                format!("{project}/repos/x/branches?name=a"),
                None,
            ),
            (
                Method::GET,
                format!("{project}/repos/x/compare?source=a&target=b"),
                None,
            ),
            (Method::GET, format!("{project}/repos/x/commits/abc"), None),
            (Method::GET, format!("{project}/repos/x/pulls"), None),
            (
                Method::POST,
                format!("{project}/repos/x/pulls"),
                Some(json!({ "title": "a", "source": "a", "target": "b" })),
            ),
            (Method::GET, format!("{project}/repos/x/pulls/1"), None),
            (
                Method::PATCH,
                format!("{project}/repos/x/pulls/1"),
                Some(json!({})),
            ),
            (
                Method::GET,
                format!("{project}/repos/x/pulls/1/files"),
                None,
            ),
            (
                Method::GET,
                format!("{project}/repos/x/pulls/1/commits"),
                None,
            ),
            (
                Method::POST,
                format!("{project}/repos/x/pulls/1/vote"),
                Some(json!({})),
            ),
            (
                Method::POST,
                format!("{project}/repos/x/pulls/1/merge"),
                Some(json!({ "head": "a", "way": "merge" })),
            ),
            (
                Method::GET,
                format!("{project}/repos/x/pulls/1/comments"),
                None,
            ),
            (
                Method::POST,
                format!("{project}/repos/x/pulls/1/comments"),
                Some(json!({ "body": "a" })),
            ),
            (
                Method::PATCH,
                format!("{project}/repos/x/pulls/1/comments/a"),
                Some(json!({ "resolved": true })),
            ),
            (
                Method::DELETE,
                format!("{project}/repos/x/pulls/1/comments/a"),
                None,
            ),
            (
                Method::POST,
                format!("{project}/dashboards"),
                Some(json!({ "name": "D" })),
            ),
            (
                Method::PUT,
                format!("{project}/dashboards/{sprint_id}"),
                Some(json!({ "name": "D" })),
            ),
            (
                Method::DELETE,
                format!("{project}/dashboards/{sprint_id}"),
                None,
            ),
        ];
        for (method, path, body) in attempts {
            let (status, reply) = eve.send(method.clone(), &path, body).await;
            assert_eq!(status, StatusCode::NOT_FOUND, "{method} {path}: {reply}");
        }

        // Ids from acme do not work inside Eve's own project either.
        let own = "/orgs/evil/projects/WEB";
        assert_eq!(
            eve.get(&format!("{own}/items/{number}")).await.0,
            StatusCode::NOT_FOUND
        );
        for body in [
            json!({ "type": "task", "title": "X", "sprint_id": sprint_id }),
            json!({ "type": "task", "title": "X", "assignee_id": ada_id }),
            json!({ "type": "task", "title": "X", "parent": number }),
        ] {
            assert_eq!(
                eve.post(&format!("{own}/items"), body).await.0,
                StatusCode::BAD_REQUEST
            );
        }
        let stolen = eve.delete(&format!("{own}/sprints/{sprint_id}")).await;
        assert_eq!(stolen.0, StatusCode::NOT_FOUND);
        eve.delete(&format!("/orgs/evil/invitations/{invitation_id}"))
            .await;

        // Nothing of Ada's changed.
        assert_eq!(ada.get(&item).await.1["title"], "Secret");
        assert_eq!(
            ada.get("/orgs/acme/invitations")
                .await
                .1
                .as_array()
                .unwrap()
                .len(),
            1
        );
        assert_eq!(ada.get("/orgs").await.1.as_array().unwrap().len(), 1);
    })
    .await;
}

#[tokio::test]
async fn invitations() {
    with_app(|guest| async move {
        let ada = ada_with_project(&guest).await;
        let bob = guest.sign_up("Bob").await;
        let eve = guest.sign_up("Eve").await;
        let path = "/orgs/acme/invitations";
        let invite = |role: &str| json!({ "email": " BOB@example.com ", "role": role });

        assert_eq!(
            ada.post(path, invite("owner")).await.0,
            StatusCode::BAD_REQUEST
        );
        let first = ada.post(path, invite("member")).await.1["token"]
            .as_str()
            .unwrap()
            .to_owned();
        let (_, second) = ada.post(path, invite("admin")).await;
        let token = second["token"].as_str().unwrap();

        // A new invitation replaces the old one, and the list never shows the secret.
        let accept = |token: &str| format!("/invitations/{token}/accept");
        assert_eq!(
            bob.post(&accept(&first), json!({})).await.0,
            StatusCode::NOT_FOUND
        );
        let (_, listed) = ada.get(path).await;
        assert_eq!(listed.as_array().unwrap().len(), 1);
        assert!(!listed.to_string().contains(token));

        // The link shows who it is from before signing in, but works only for that address.
        let (status, preview) = guest.get(&format!("/invitations/{token}")).await;
        assert_eq!(
            (status, &preview["org_name"]),
            (StatusCode::OK, &json!("acme"))
        );
        assert_eq!(
            guest.post(&accept(token), json!({})).await.0,
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            eve.post(&accept(token), json!({})).await.0,
            StatusCode::FORBIDDEN
        );
        assert_eq!(bob.post(&accept(token), json!({})).await.0, StatusCode::OK);
        assert_eq!(bob.get("/orgs/acme").await.1["role"], "admin");

        // It works once, and a withdrawn one not at all.
        assert_eq!(
            bob.post(&accept(token), json!({})).await.0,
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            ada.post(path, invite("member")).await.0,
            StatusCode::CONFLICT
        );
        let for_eve = json!({ "email": "eve@example.com", "role": "member" });
        let (_, third) = ada.post(path, for_eve).await;
        let (id, token) = (
            third["id"].as_str().unwrap(),
            third["token"].as_str().unwrap(),
        );
        assert_eq!(
            bob.delete(&format!("{path}/{id}")).await.0,
            StatusCode::NO_CONTENT
        );
        assert_eq!(
            eve.post(&accept(token), json!({})).await.0,
            StatusCode::NOT_FOUND
        );
    })
    .await;
}

#[tokio::test]
async fn organisation_roles() {
    with_app(|guest| async move {
        let ada = ada_with_project(&guest).await;
        let (bob, cy) = (guest.sign_up("Bob").await, guest.sign_up("Cy").await);
        ada.bring_in(&bob, "acme", "admin").await;
        bob.bring_in(&cy, "acme", "member").await;
        let person = |id: String| format!("/orgs/acme/members/{id}");
        let (ada_path, bob_path, cy_path) = (
            person(ada.id().await),
            person(bob.id().await),
            person(cy.id().await),
        );
        let role = |role: &str| json!({ "role": role });

        // Members see who is there but manage nothing.
        assert_eq!(
            cy.get("/orgs/acme").await.1["members"]
                .as_array()
                .unwrap()
                .len(),
            3
        );
        assert_eq!(
            cy.get("/orgs/acme/invitations").await.0,
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            cy.patch(&cy_path, role("admin")).await.0,
            StatusCode::FORBIDDEN
        );
        assert_eq!(cy.delete(&bob_path).await.0, StatusCode::FORBIDDEN);
        let project = json!({ "key": "CY", "name": "Mine" });
        assert_eq!(
            cy.post("/orgs/acme/projects", project).await.0,
            StatusCode::FORBIDDEN
        );

        // Admins open every project, but cannot touch owners, the plan or the organisation.
        assert_eq!(bob.get("/orgs/acme/projects/WEB").await.1["role"], "admin");
        assert_eq!(
            bob.patch(&bob_path, role("owner")).await.0,
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            bob.patch(&ada_path, role("member")).await.0,
            StatusCode::FORBIDDEN
        );
        assert_eq!(bob.delete(&ada_path).await.0, StatusCode::FORBIDDEN);
        assert_eq!(bob.plan("acme", "team").await, StatusCode::FORBIDDEN);
        assert_eq!(bob.delete("/orgs/acme").await.0, StatusCode::FORBIDDEN);

        // There is always an owner.
        assert_eq!(
            ada.patch(&ada_path, role("admin")).await.0,
            StatusCode::BAD_REQUEST
        );
        assert_eq!(ada.delete(&ada_path).await.0, StatusCode::BAD_REQUEST);

        // Leaving ends access to projects and unassigns work there.
        let add = json!({ "user_id": cy.id().await, "role": "member" });
        assert_eq!(
            ada.post("/orgs/acme/projects/WEB/members", add).await.0,
            StatusCode::OK
        );
        let task = json!({ "type": "task", "title": "T", "assignee_id": cy.id().await });
        let number = cy.item(task).await;
        assert_eq!(cy.delete(&cy_path).await.0, StatusCode::NO_CONTENT);
        assert_eq!(cy.get("/orgs/acme").await.0, StatusCode::NOT_FOUND);
        assert_eq!(
            cy.get("/orgs/acme/projects/WEB/items").await.0,
            StatusCode::NOT_FOUND
        );
        let (_, item) = ada
            .get(&format!("/orgs/acme/projects/WEB/items/{number}"))
            .await;
        assert_eq!(item["assignee_id"], Value::Null);
        let (_, project) = ada.get("/orgs/acme/projects/WEB").await;
        assert_eq!(project["members"].as_array().unwrap().len(), 1);

        // Handing over: a second owner lets the first one go.
        assert_eq!(ada.patch(&bob_path, role("owner")).await.0, StatusCode::OK);
        assert_eq!(ada.delete(&ada_path).await.0, StatusCode::NO_CONTENT);
        assert_eq!(bob.get("/orgs/acme").await.1["role"], "owner");
    })
    .await;
}

#[tokio::test]
async fn plan_limits_hold_when_many_act_at_once() {
    with_app(|guest| async move {
        let ada = guest.sign_up("Ada").await;
        ada.create_org("acme").await;

        // The free plan has room for three projects, however many are tried together.
        let create = |n: usize| {
            let ada = ada.clone();
            let body = json!({ "key": format!("P{n}"), "name": "P" });
            tokio::spawn(async move { ada.post("/orgs/acme/projects", body).await.0 })
        };
        let mut made = 0;
        for task in (0..8).map(create).collect::<Vec<_>>() {
            match task.await.unwrap() {
                StatusCode::CREATED => made += 1,
                status => assert!(
                    [StatusCode::PAYMENT_REQUIRED, StatusCode::CONFLICT].contains(&status),
                    "{status}"
                ),
            }
        }
        // Some may have lost a race rather than hit the limit, so top it up.
        for n in 10..13 {
            let body = json!({ "key": format!("P{n}"), "name": "P" });
            made +=
                usize::from(ada.post("/orgs/acme/projects", body).await.0 == StatusCode::CREATED);
        }
        let count = ada
            .get("/orgs/acme/projects")
            .await
            .1
            .as_array()
            .unwrap()
            .len();
        assert_eq!((made, count), (3, 3));
        assert_eq!(ada.get("/orgs/acme").await.1["project_count"], 3);
        let more = json!({ "key": "MORE", "name": "P" });
        let (status, reply) = ada.post("/orgs/acme/projects", more.clone()).await;
        assert_eq!(
            (status, &reply["code"]),
            (StatusCode::PAYMENT_REQUIRED, &json!("plan_limit"))
        );

        // Five people at most, and open invitations count.
        let invite = |n: usize| json!({ "email": format!("p{n}@example.com"), "role": "member" });
        for n in 1..=4 {
            let (status, _) = ada.post("/orgs/acme/invitations", invite(n)).await;
            assert_eq!(status, StatusCode::CREATED);
        }
        let (status, _) = ada.post("/orgs/acme/invitations", invite(5)).await;
        assert_eq!(status, StatusCode::PAYMENT_REQUIRED);
        // Sending one again takes no extra place.
        let (status, _) = ada.post("/orgs/acme/invitations", invite(4)).await;
        assert_eq!(status, StatusCode::CREATED);

        // A bigger plan makes room. A smaller one is refused until things fit again.
        assert_eq!(ada.plan("acme", "team").await, StatusCode::OK);
        assert_eq!(
            ada.post("/orgs/acme/projects", more).await.0,
            StatusCode::CREATED
        );
        assert_eq!(ada.plan("acme", "free").await, StatusCode::BAD_REQUEST);
        assert_eq!(
            ada.delete("/orgs/acme/projects/MORE").await.0,
            StatusCode::NO_CONTENT
        );
        assert_eq!(ada.plan("acme", "free").await, StatusCode::OK);
        assert_eq!(ada.plan("acme", "gold").await, StatusCode::BAD_REQUEST);
    })
    .await;
}

#[tokio::test]
async fn the_last_place_goes_to_one_person() {
    with_app(|guest| async move {
        let ada = guest.sign_up("Ada").await;
        ada.create_org("acme").await;
        assert_eq!(ada.plan("acme", "team").await, StatusCode::OK);
        // Seven open invitations on a plan with room, then a switch to the plan for five.
        let mut waiting = Vec::new();
        for n in 1..=7 {
            let person = guest.sign_up(&format!("P{n}")).await;
            let body = json!({ "email": format!("p{n}@example.com"), "role": "member" });
            let (_, invitation) = ada.post("/orgs/acme/invitations", body).await;
            waiting.push((person, invitation["token"].as_str().unwrap().to_owned()));
        }
        assert_eq!(ada.plan("acme", "free").await, StatusCode::OK);
        for _ in 0..4 {
            let tasks: Vec<_> = waiting
                .iter()
                .cloned()
                .map(|(person, token)| {
                    let path = format!("/invitations/{token}/accept");
                    tokio::spawn(async move { person.post(&path, json!({})).await.0 })
                })
                .collect();
            for task in tasks {
                task.await.unwrap();
            }
        }
        let (_, org) = ada.get("/orgs/acme").await;
        assert_eq!(org["members"].as_array().unwrap().len(), 5);
    })
    .await;
}

#[tokio::test]
async fn deleting_projects_and_organisations() {
    with_app(|guest| async move {
        let ada = ada_with_project(&guest).await;
        let number = ada.item(json!({ "type": "task", "title": "T" })).await;
        let comments = format!("/orgs/acme/projects/WEB/items/{number}/comments");
        assert_eq!(
            ada.post(&comments, json!({ "body": "Hi" })).await.0,
            StatusCode::CREATED
        );

        assert_eq!(ada.delete("/orgs/acme").await.0, StatusCode::BAD_REQUEST);
        assert_eq!(
            ada.delete("/orgs/acme/projects/WEB").await.0,
            StatusCode::NO_CONTENT
        );
        assert_eq!(
            ada.get("/orgs/acme/projects/WEB").await.0,
            StatusCode::NOT_FOUND
        );

        // The key is free again, and the new project starts empty at number 1.
        ada.create_project("acme", "WEB").await;
        assert_eq!(ada.order("").await, Vec::<i64>::new());
        assert_eq!(ada.item(json!({ "type": "task", "title": "New" })).await, 1);

        assert_eq!(
            ada.delete("/orgs/acme/projects/WEB").await.0,
            StatusCode::NO_CONTENT
        );
        assert_eq!(ada.delete("/orgs/acme").await.0, StatusCode::NO_CONTENT);
        assert_eq!(ada.get("/orgs").await.1, json!([]));
        ada.create_org("acme").await;
    })
    .await;
}

#[tokio::test]
async fn live_updates_reach_only_those_with_access() {
    with_app(|guest| async move {
        let ada = ada_with_project(&guest).await;
        let (bob, eve) = (guest.sign_up("Bob").await, guest.sign_up("Eve").await);
        eve.create_org("evil").await;
        ada.bring_in(&bob, "acme", "member").await;
        assert_eq!(
            guest.raw(Method::GET, "/events", vec![]).await.status(),
            401
        );
        let (mut for_ada, mut for_bob, mut for_eve) =
            (ada.listen().await, bob.listen().await, eve.listen().await);

        // Bob is in the organisation but not in the project, so he hears nothing of it.
        let number = ada.item(json!({ "type": "task", "title": "Quiet" })).await;
        let note = for_ada.wait_for("item").await;
        assert_eq!(
            (&note["project"], &note["number"]),
            (&json!("acme/WEB"), &json!(number))
        );
        assert!(
            !note.to_string().contains("Quiet"),
            "notes must not carry contents"
        );
        assert_eq!(for_bob.next(300).await, None);

        // Being added opens the stream at once, without connecting again.
        let add = json!({ "user_id": bob.id().await, "role": "member" });
        ada.post("/orgs/acme/projects/WEB/members", add).await;
        assert_eq!(for_bob.wait_for("project").await["project"], "acme/WEB");
        let path = format!("/orgs/acme/projects/WEB/items/{number}");
        ada.patch(&path, json!({ "rev": 1, "title": "Loud" })).await;
        assert_eq!(for_bob.wait_for("item").await["number"], number);
        ada.post(&format!("{path}/comments"), json!({ "body": "Hi" }))
            .await;
        for_bob.wait_for("comment").await;
        ada.delete(&path).await;
        for_bob.wait_for("item").await;

        // Being removed is the last thing he hears.
        ada.delete(&format!("/orgs/acme/members/{}", bob.id().await))
            .await;
        for_bob.wait_for("org").await;
        ada.item(json!({ "type": "task", "title": "After" })).await;
        while let Some(note) = for_bob.next(300).await {
            assert_ne!(note["topic"], "item");
        }
        // Eve, in another organisation, heard nothing at any point.
        assert_eq!(for_eve.next(100).await, None);

        // A stopping server ends the connections instead of waiting for them.
        guest.hub.close();
        let ended = async { while for_eve.0.frame().await.is_some() {} };
        tokio::time::timeout(Duration::from_secs(2), ended)
            .await
            .expect("the stream ends");
    })
    .await;
}

#[tokio::test]
async fn notifications_go_to_the_right_people() {
    with_app(|guest| async move {
        let ada = ada_with_project(&guest).await;
        let (bob, cy) = (guest.sign_up("Bob").await, guest.sign_up("Cy").await);
        ada.bring_in(&bob, "acme", "member").await;
        ada.bring_in(&cy, "acme", "member").await;
        let (bob_id, cy_id) = (bob.id().await, cy.id().await);
        let add = json!({ "user_id": bob_id, "role": "member" });
        ada.post("/orgs/acme/projects/WEB/members", add).await;

        // Assigning tells the assignee, but nobody hears about their own doing.
        let task = json!({ "type": "task", "title": "Paint", "assignee_id": bob_id });
        let number = ada.item(task).await;
        let mine = json!({ "type": "task", "title": "Own", "assignee_id": ada.id().await });
        ada.item(mine).await;
        assert_eq!(bob.unread().await, [format!("assigned {number}")]);
        assert_eq!(ada.unread().await, Vec::<String>::new());

        // Moves and comments tell followers: the creator and the assignee.
        let path = format!("/orgs/acme/projects/WEB/items/{number}");
        bob.post(&format!("{path}/move"), json!({ "state": "done" }))
            .await;
        let comments = format!("{path}/comments");
        bob.post(&comments, json!({ "body": "Finished" })).await;
        assert_eq!(
            ada.unread().await,
            [format!("commented {number}"), format!("moved {number}")]
        );
        let (_, page) = ada.get("/notifications").await;
        assert_eq!(page["items"][0]["detail"], "Finished");
        assert_eq!(page["items"][1]["detail"], "Done");
        assert_eq!(page["items"][0]["path"], "acme/WEB");

        // A mention counts only if the name is in the text and the person has access. Cy is
        // not in the project, so must not learn about it.
        let mention = |body: &str| json!({ "body": body, "mentions": [bob_id, cy_id] });
        ada.post(&comments, mention("Thanks @Bob, and @Cy")).await;
        assert_eq!(bob.unread().await[0], format!("mentioned {number}"));
        assert_eq!(cy.unread().await, Vec::<String>::new());
        ada.post(&comments, mention("No names here")).await;
        assert_eq!(bob.unread().await[0], format!("commented {number}"));

        // Reading one, then all.
        let id = bob.get("/notifications").await.1["items"][0]["id"].clone();
        let read = |body: Value| {
            let bob = bob.clone();
            async move { bob.post("/notifications/read", body).await.0 }
        };
        let before = bob.unread().await.len();
        assert_eq!(read(json!({ "ids": [id] })).await, StatusCode::NO_CONTENT);
        assert_eq!(bob.unread().await.len(), before - 1);
        // Someone else's notification stays as it is.
        let theirs = ada.get("/notifications").await.1["items"][0]["id"].clone();
        read(json!({ "ids": [theirs] })).await;
        assert_eq!(ada.unread().await.len(), 2);
        read(json!({})).await;
        assert_eq!(bob.unread().await, Vec::<String>::new());

        // Unfollowing stops comments; losing access removes what was there.
        assert_eq!(bob.get(&path).await.1["following"], true);
        assert_eq!(
            bob.delete(&format!("{path}/follow")).await.0,
            StatusCode::NO_CONTENT
        );
        ada.post(&comments, json!({ "body": "Anyone?" })).await;
        assert_eq!(bob.unread().await, Vec::<String>::new());
        ada.post(&comments, mention("@Bob?")).await;
        assert_eq!(bob.unread().await.len(), 1);
        ada.delete(&format!("/orgs/acme/projects/WEB/members/{bob_id}"))
            .await;
        assert_eq!(bob.get("/notifications").await.1["items"], json!([]));
    })
    .await;
}

#[tokio::test]
async fn burndown_adds_up_every_change() {
    with_app(|guest| async move {
        let ada = ada_with_project(&guest).await;
        let base = "/orgs/acme/projects/WEB";
        let mut sprints = Vec::new();
        for name in ["One", "Two"] {
            let body = json!({ "name": name, "start": "2027-01-04", "end": "2027-01-15" });
            let (_, sprint) = ada.post(&format!("{base}/sprints"), body).await;
            sprints.push(sprint["id"].as_str().unwrap().to_owned());
        }
        let totals = |sprint: usize| {
            let (ada, id) = (ada.clone(), sprints[sprint].clone());
            async move {
                let path = format!("{base}/sprints/{id}/burndown?tz=Pacific/Auckland");
                let (status, days) = ada.get(&path).await;
                assert_eq!(status, StatusCode::OK, "{days}");
                let days = days.as_array().unwrap().clone();
                ["items", "points", "done_items", "done_points"]
                    .map(|name| days.iter().map(|d| d[name].as_f64().unwrap()).sum::<f64>())
            }
        };
        let (one, two) = (sprints[0].clone(), sprints[1].clone());
        let new = |points: i32| {
            json!({ "type": "task", "title": "T", "points": points, "sprint_id": one })
        };
        let (a, b) = (ada.item(new(5)).await, ada.item(new(3)).await);
        ada.item(json!({ "type": "task", "title": "Backlog", "points": 8 })).await;
        assert_eq!(totals(0).await, [2.0, 8.0, 0.0, 0.0]);

        // Finish one, change its estimate, reopen it.
        let edit = |number: i64, body: Value| {
            let ada = ada.clone();
            async move {
                let path = format!("{base}/items/{number}");
                let rev = ada.get(&path).await.1["rev"].clone();
                let mut body = body;
                body["rev"] = rev;
                assert_eq!(ada.patch(&path, body).await.0, StatusCode::OK);
            }
        };
        ada.post(&format!("{base}/items/{a}/move"), json!({ "state": "done" })).await;
        assert_eq!(totals(0).await, [2.0, 8.0, 1.0, 5.0]);
        edit(a, json!({ "points": 2 })).await;
        assert_eq!(totals(0).await, [2.0, 5.0, 1.0, 2.0]);
        edit(a, json!({ "state": "doing", "title": "Renamed" })).await;
        assert_eq!(totals(0).await, [2.0, 5.0, 0.0, 0.0]);

        // Move one to the other sprint, delete the other.
        edit(a, json!({ "sprint_id": two })).await;
        assert_eq!(totals(0).await, [1.0, 3.0, 0.0, 0.0]);
        assert_eq!(totals(1).await, [1.0, 2.0, 0.0, 0.0]);
        ada.delete(&format!("{base}/items/{b}")).await;
        assert_eq!(totals(0).await, [0.0; 4]);

        let bad = format!("{base}/sprints/{one}/burndown?tz=Mars/Base");
        assert_eq!(ada.get(&bad).await.0, StatusCode::BAD_REQUEST);
    })
    .await;
}

#[tokio::test]
async fn the_overview_adds_up_what_someone_can_open() {
    with_app(|guest| async move {
        let ada = ada_with_project(&guest).await;
        ada.create_project("acme", "sec").await;
        let ben = guest.sign_up("Ben").await;
        ada.bring_in(&ben, "acme", "member").await;
        let body = json!({ "user_id": ben.id().await, "role": "member" });
        assert!(
            ada.post("/orgs/acme/projects/WEB/members", body)
                .await
                .0
                .is_success()
        );
        let mine = ben.id().await;
        let a = ada
            .item(json!({ "type": "bug", "title": "A", "assignee_id": mine }))
            .await;
        ada.item(json!({ "type": "task", "title": "B" })).await;
        ada.item(json!({ "type": "task", "title": "Born finished", "state": "done" }))
            .await;
        let secret = json!({ "type": "task", "title": "Secret" });
        ada.post("/orgs/acme/projects/SEC/items", secret).await;
        let today = chrono::Utc::now().date_naive();
        let path = format!("/orgs/acme/overview?today={today}&tz=UTC");
        let page = ada.get(&path).await.1;
        assert_eq!(page["projects"].as_array().unwrap().len(), 2);
        let last = |page: &Value| page["weeks"].as_array().unwrap().last().unwrap().clone();
        assert_eq!(
            (&last(&page)["created"], &last(&page)["finished"]),
            (&json!(4), &json!(1))
        );
        // Ben sees the project that he is in, and hears nothing of the other.
        let page = ben.get(&path).await.1;
        assert!(
            !page.to_string().contains("SEC") && !page.to_string().contains("Secret"),
            "{page}"
        );
        assert_eq!(
            (
                &page["mine"]["count"],
                &page["mine"]["items"][0]["number"],
                &page["people"][0]["project"]
            ),
            (&json!(1), &json!(a), &json!("WEB"))
        );
        assert_eq!(
            (
                &page["projects"][0]["all"],
                &page["projects"][0]["done"],
                &page["projects"][0]["bugs"]
            ),
            (&json!(3), &json!(1), &json!(1))
        );
        // Finishing something moves it, and opening it again takes it back.
        let moved = |state: &'static str| {
            ada.post(
                format!("/orgs/acme/projects/WEB/items/{a}/move").leak(),
                json!({ "state": state }),
            )
        };
        moved("done").await;
        let flow = format!("/orgs/acme/projects/WEB/flow?today={today}&tz=Asia/Kolkata");
        let weeks = ben.get(&flow).await.1;
        assert_eq!(weeks[11]["finished"], 2, "{weeks}");
        moved("doing").await;
        assert_eq!(ben.get(&flow).await.1[11]["finished"], 1);
        assert_eq!(
            ben.get(&format!("/orgs/acme/projects/SEC/flow?today={today}"))
                .await
                .0,
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            ben.get(&format!("/orgs/acme/overview?today={today}&tz=Mars/Base"))
                .await
                .0,
            StatusCode::BAD_REQUEST
        );
        assert_eq!(guest.get(&path).await.0, StatusCode::UNAUTHORIZED);
        let eve = guest.sign_up("Eve").await;
        assert_eq!(eve.get(&path).await.0, StatusCode::NOT_FOUND);
    })
    .await;
}

#[tokio::test]
async fn attachments() {
    with_app(|guest| async move {
        let ada = ada_with_project(&guest).await;
        let bob = guest.sign_up("Bob").await;
        ada.bring_in(&bob, "acme", "member").await;
        let number = ada.item(json!({ "type": "task", "title": "T" })).await;
        let item = format!("/orgs/acme/projects/WEB/items/{number}");
        let stored = || async {
            ada.get("/orgs/acme").await.1["storage_bytes"]
                .as_i64()
                .unwrap()
        };

        // Larger than one GridFS piece, so that streaming in and out is really tested.
        let page: Vec<u8> = b"<script>alert(1)</script>".repeat(30_000);
        let (status, file) = ada
            .attach(number, "..%2F..%2Fr%C3%A9sum%C3%A9.html", &page)
            .await;
        assert_eq!(status, StatusCode::CREATED, "{file}");
        assert_eq!(
            (&file["name"], &file["is_image"]),
            (&json!("résumé.html"), &json!(false))
        );
        let picture = b"\x89PNG\r\n\x1a\n----".to_vec();
        let (_, image) = ada.attach(number, "a.png", &picture).await;
        assert_eq!(image["is_image"], true);
        assert_eq!(stored().await, (page.len() + picture.len()) as i64);
        assert_eq!(ada.get(&item).await.1["attachment_count"], 2);
        assert_eq!(
            ada.attach(number, "empty", b"").await.0,
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            ada.attach(number, "..", b"x").await.0,
            StatusCode::BAD_REQUEST
        );

        // A web page is always saved, never opened in the app's own address.
        let link = |file: &Value| {
            format!(
                "/orgs/acme/projects/WEB/attachments/{}",
                file["id"].as_str().unwrap()
            )
        };
        let response = ada.raw(Method::GET, &link(&file), vec![]).await;
        let headers = response.headers().clone();
        assert_eq!(headers[header::CONTENT_TYPE], "application/octet-stream");
        assert_eq!(
            headers[header::CONTENT_DISPOSITION],
            "attachment; filename*=UTF-8''r%C3%A9sum%C3%A9.html"
        );
        assert_eq!(headers[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
        assert_eq!(
            response.into_body().collect().await.unwrap().to_bytes(),
            page
        );
        let response = ada.raw(Method::GET, &link(&image), vec![]).await;
        assert_eq!(response.headers()[header::CONTENT_TYPE], "image/png");

        // Being in the organisation is not enough to reach a project's files.
        for (method, path) in [
            (Method::GET, link(&file)),
            (Method::DELETE, link(&file)),
            (Method::GET, format!("{item}/attachments")),
            (Method::POST, format!("{item}/attachments?name=x")),
        ] {
            let status = bob.raw(method, &path, b"x".to_vec()).await.status();
            assert_eq!(status, StatusCode::NOT_FOUND, "{path}");
        }

        // Deleting gives the space back, and nothing is left in storage.
        assert_eq!(ada.delete(&link(&image)).await.0, StatusCode::NO_CONTENT);
        assert_eq!(
            ada.raw(Method::GET, &link(&image), vec![]).await.status(),
            404
        );
        assert_eq!(stored().await, page.len() as i64);
        assert_eq!(ada.delete(&item).await.0, StatusCode::NO_CONTENT);
        assert_eq!(stored().await, 0);
        let number = ada.item(json!({ "type": "task", "title": "T" })).await;
        ada.attach(number, "b.txt", b"hello").await;
        assert_eq!(stored().await, 5);
        ada.delete("/orgs/acme/projects/WEB").await;
        assert_eq!(stored().await, 0);
        assert_eq!(guest.db.stored_files().await.unwrap(), 0);
    })
    .await;
}

#[tokio::test]
async fn storage_limits_and_stray_files() {
    with_app(|guest| async move {
        let ada = ada_with_project(&guest).await;
        let number = ada.item(json!({ "type": "task", "title": "T" })).await;
        let too_big = vec![1_u8; 25 * 1024 * 1024 + 1];
        assert_eq!(
            ada.attach(number, "big", &too_big).await.0,
            StatusCode::BAD_REQUEST
        );
        assert_eq!(guest.db.stored_files().await.unwrap(), 0);

        // Leave room for exactly two of these, then send six at once.
        let file = vec![1_u8; 1000];
        guest
            .db
            .set_storage("acme", 500 * 1024 * 1024 - 2500)
            .await
            .unwrap();
        let tasks: Vec<_> = (0..6)
            .map(|n| {
                let (ada, file) = (ada.clone(), file.clone());
                tokio::spawn(async move { ada.attach(number, &format!("f{n}"), &file).await.0 })
            })
            .collect();
        let mut made = 0;
        for task in tasks {
            match task.await.unwrap() {
                StatusCode::CREATED => made += 1,
                status => assert!(
                    [StatusCode::PAYMENT_REQUIRED, StatusCode::CONFLICT].contains(&status),
                    "{status}"
                ),
            }
        }
        assert_eq!((made, guest.db.stored_files().await.unwrap()), (2, 2));
        let (status, reply) = ada.attach(number, "one-more", &file).await;
        assert_eq!(
            (status, &reply["code"]),
            (StatusCode::PAYMENT_REQUIRED, &json!("plan_limit"))
        );

        // Contents without a record, as a crash could leave behind, are swept up. Files that
        // belong to an item stay.
        guest.db.add_stray_file().await.unwrap();
        assert_eq!(guest.db.stored_files().await.unwrap(), 3);
        guest.db.sweep_files(Duration::from_secs(60)).await.unwrap();
        assert_eq!(
            guest.db.stored_files().await.unwrap(),
            3,
            "may still be uploading"
        );
        guest.db.sweep_files(Duration::ZERO).await.unwrap();
        assert_eq!(guest.db.stored_files().await.unwrap(), 2);
    })
    .await;
}

#[tokio::test]
async fn custom_workflows() {
    with_app(|guest| async move {
        let ada = ada_with_project(&guest).await;
        let base = "/orgs/acme/projects/WEB";
        let sprint = json!({ "name": "S", "start": today(0), "end": today(9) });
        let (_, sprint) = ada.post(&format!("{base}/sprints"), sprint).await;
        let sprint = sprint["id"].as_str().unwrap().to_owned();
        let new = |state: &str| {
            json!({ "type": "task", "title": "T", "state": state, "points": 2, "sprint_id": sprint })
        };
        let (a, b) = (ada.item(new("review")).await, ada.item(new("doing")).await);
        ada.item(new("todo")).await;
        let done = || async {
            let (_, days) = ada.get(&format!("{base}/sprints/{sprint}/burndown")).await;
            let sum = |name: &str| -> f64 {
                days.as_array().unwrap().iter().map(|d| d[name].as_f64().unwrap()).sum()
            };
            let (_, progress) = ada.get(&format!("{base}/sprints/progress")).await;
            // The history and the items themselves must always tell the same story.
            assert_eq!(progress[0]["done"].as_f64().unwrap(), sum("done_items"));
            assert_eq!(progress[0]["total"].as_f64().unwrap(), sum("items"));
            sum("done_points")
        };
        assert_eq!(done().await, 0.0);

        let project = || async { ada.get(base).await.1 };
        let states = project().await["states"].clone();
        assert_eq!(states[0]["name"], "To do");
        let save = |rev: i64, states: Value, moved: Value| {
            let ada = ada.clone();
            let body = json!({ "rev": rev, "states": states, "moved": moved });
            async move { ada.put(&format!("{base}/states"), body).await }
        };

        // Things a workflow cannot be.
        let mut no_end = states.clone();
        no_end[3]["category"] = json!("active");
        let mut twins = states.clone();
        twins[1]["name"] = json!("to DO");
        let mut nowhere = states.clone();
        nowhere[0]["next"] = json!(["missing"]);
        let mut one = states.clone();
        one.as_array_mut().unwrap().truncate(1);
        for wrong in [no_end, twins, nowhere, one, json!([])] {
            assert_eq!(save(1, wrong, json!({})).await.0, StatusCode::BAD_REQUEST);
        }
        assert_eq!(save(7, states.clone(), json!({})).await.0, StatusCode::CONFLICT);

        // "In review" now counts as finished, so what is in it is done, also in the chart.
        let mut second = states.clone();
        second[2]["category"] = json!("done");
        second[2]["name"] = json!("Shipped");
        assert_eq!(save(1, second.clone(), json!({})).await.0, StatusCode::OK);
        assert_eq!(done().await, 2.0);
        assert_eq!(ada.get(&format!("{base}/items/{a}")).await.1["rev"], 1);

        // A new state replaces "In progress". Its items need somewhere to go.
        let mut third = second.clone();
        third[1] = json!({
            "id": "new-1", "name": "Building", "category": "active", "icon": "hammer",
            "color": "blue", "limit": 3, "next": ["review"],
        });
        let (status, reply) = save(2, third.clone(), json!({})).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(reply["error"].as_str().unwrap().contains("In progress"), "{reply}");
        let (status, saved) = save(2, third, json!({ "doing": "new-1" })).await;
        assert_eq!(status, StatusCode::OK, "{saved}");
        let building = saved["states"][1]["id"].as_str().unwrap().to_owned();
        assert_ne!(building, "new-1");
        let (_, item) = ada.get(&format!("{base}/items/{b}")).await;
        assert_eq!((&item["state"], &item["rev"]), (&json!(building), &json!(2)));
        let history = ada.page(&format!("{base}/items/{b}/activity")).await;
        assert_eq!(
            history[0]["changes"],
            json!([{ "field": "state", "from": "In progress", "to": "Building" }])
        );

        // From there items may only go to "Shipped", by moving and by editing alike.
        let (status, reply) = ada.edit(b, json!({ "state": "todo" })).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{reply}");
        let move_to = |state: &str| {
            let (ada, body) = (ada.clone(), json!({ "state": state }));
            async move { ada.post(&format!("{base}/items/{b}/move"), body).await.0 }
        };
        assert_eq!(move_to("done").await, StatusCode::BAD_REQUEST);
        assert_eq!(move_to("doing").await, StatusCode::BAD_REQUEST);
        assert_eq!(move_to("review").await, StatusCode::OK);
        assert_eq!(done().await, 4.0);

        // New items start in the first state.
        let plain = ada.item(json!({ "type": "task", "title": "Plain" })).await;
        assert_eq!(ada.get(&format!("{base}/items/{plain}")).await.1["state"], "todo");
    })
    .await;
}

#[tokio::test]
async fn removing_a_state_moves_many_items() {
    with_app(|guest| async move {
        let ada = ada_with_project(&guest).await;
        let base = "/orgs/acme/projects/WEB";
        let sprint = json!({ "name": "S", "start": today(0), "end": today(9) });
        let sprint = ada.post(&format!("{base}/sprints"), sprint).await.1["id"].clone();
        // More than one batch, while other items keep being created and moved.
        for start in (0..120).step_by(20) {
            let made = (start..start + 20).map(|n| {
                let ada = ada.clone();
                let body = json!({
                    "type": "task", "title": format!("T{n}"), "state": "review",
                    "points": 1, "sprint_id": sprint,
                });
                tokio::spawn(async move { ada.item(body).await })
            });
            for task in made.collect::<Vec<_>>() {
                task.await.unwrap();
            }
        }
        let mut states = ada.get(base).await.1["states"].clone();
        states.as_array_mut().unwrap().remove(2);
        let busy = {
            let ada = ada.clone();
            tokio::spawn(async move {
                for n in 1..=15 {
                    ada.post(
                        &format!("{base}/items/{n}/move"),
                        json!({ "state": "doing" }),
                    )
                    .await;
                }
            })
        };
        let body = json!({ "rev": 1, "states": states, "moved": { "review": "done" } });
        let (status, reply) = ada.put(&format!("{base}/states"), body).await;
        assert_eq!(status, StatusCode::OK, "{reply}");
        busy.await.unwrap();

        let count = |state: &'static str| {
            let ada = ada.clone();
            async move {
                ada.get(&format!("{base}/items?state={state}")).await.1["total"]
                    .as_i64()
                    .unwrap()
            }
        };
        let (doing, done) = (count("doing").await, count("done").await);
        assert_eq!(doing + done, 120);
        let (_, progress) = ada.get(&format!("{base}/sprints/progress")).await;
        assert_eq!(progress[0]["done"], done);
        let id = sprint.as_str().unwrap();
        let (_, days) = ada.get(&format!("{base}/sprints/{id}/burndown")).await;
        let logged: i64 = days
            .as_array()
            .unwrap()
            .iter()
            .map(|d| d["done_items"].as_i64().unwrap())
            .sum();
        assert_eq!(logged, done);
    })
    .await;
}

#[tokio::test]
async fn custom_fields() {
    with_app(|guest| async move {
        let ada = ada_with_project(&guest).await;
        let base = "/orgs/acme/projects/WEB";
        let set = |rev: i64, fields: Value| {
            let ada = ada.clone();
            async move {
                let body = json!({ "rev": rev, "fields": fields });
                ada.put(&format!("{base}/fields"), body).await
            }
        };
        let choice = |options: Value| json!([{ "id": "new-1", "name": "S", "kind": "choice", "options": options }]);
        for wrong in [
            choice(json!([])),
            choice(json!([{ "id": "new-2", "name": "A" }, { "id": "new-3", "name": "a" }])),
            json!([{ "id": "new-1", "name": " ", "kind": "text" }]),
            json!([{ "id": "x", "name": "A", "kind": "text" }, { "id": "y", "name": "a", "kind": "date" }]),
        ] {
            assert_eq!(set(1, wrong).await.0, StatusCode::BAD_REQUEST);
        }
        let (status, project) = set(1, json!([
            { "id": "new-1", "name": "Severity", "kind": "choice", "types": ["bug"], "on_card": true,
              "options": [{ "id": "new-2", "name": "Low" }, { "id": "new-3", "name": "High" }] },
            { "id": "new-4", "name": "Due", "kind": "date" },
            { "id": "new-5", "name": "Cost", "kind": "number" },
            { "id": "new-6", "name": "Customer", "kind": "text" },
        ])).await;
        assert_eq!(status, StatusCode::OK, "{project}");
        let fields = project["fields"].clone();
        let id = |n: usize| fields[n]["id"].as_str().unwrap().to_owned();
        let (severity, due, cost, customer) = (id(0), id(1), id(2), id(3));
        let high = fields[0]["options"][1]["id"].clone();

        let bug = ada
            .item(json!({ "type": "bug", "title": "B", "fields": { &severity: high, &cost: 12.5 } }))
            .await;
        let path = format!("{base}/items/{bug}");
        assert_eq!(ada.get(&path).await.1["fields"], json!({ &severity: high, &cost: 12.5 }));

        // Only the fields named in an edit change, and null clears one.
        let change = json!({ "fields": { &due: "2027-02-01", &cost: null, &customer: " Ann " } });
        let (status, item) = ada.edit(bug, change).await;
        assert_eq!(status, StatusCode::OK, "{item}");
        let expected = json!({ &severity: high, &due: "2027-02-01", &customer: "Ann" });
        assert_eq!(item["fields"], expected);
        let history = ada.page(&format!("{path}/activity")).await;
        assert_eq!(
            history[0]["changes"],
            json!([
                { "field": "Due", "from": null, "to": "2027-02-01" },
                { "field": "Cost", "from": "12.5", "to": null },
                { "field": "Customer", "from": null, "to": "Ann" },
            ])
        );

        for wrong in [
            json!({ &severity: "Extreme" }),
            json!({ &due: "2027-02-30" }),
            json!({ &cost: "lots" }),
            json!({ &customer: "x".repeat(501) }),
            json!({ "missing": 1 }),
            json!({ "$where": "1" }),
        ] {
            let (status, _) = ada.edit(bug, json!({ "fields": wrong })).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{wrong}");
        }
        let task = json!({ "type": "task", "title": "T", "fields": { &severity: high } });
        assert_eq!(ada.post(&format!("{base}/items"), task).await.0, StatusCode::BAD_REQUEST);

        // A field can be renamed, but not turned into another kind.
        let mut renamed = fields.clone();
        renamed[0]["name"] = json!("Impact");
        renamed[0]["options"][1]["name"] = json!("Severe");
        assert_eq!(set(2, renamed.clone()).await.0, StatusCode::OK);
        assert_eq!(ada.get(&path).await.1["fields"][&severity], high);
        renamed[1]["kind"] = json!("text");
        assert_eq!(set(3, renamed.clone()).await.0, StatusCode::BAD_REQUEST);

        // Removing one removes its values, and leaves the others.
        renamed[1]["kind"] = json!("date");
        renamed.as_array_mut().unwrap().remove(0);
        assert_eq!(set(3, renamed).await.0, StatusCode::OK);
        let left = json!({ &due: "2027-02-01", &customer: "Ann" });
        assert_eq!(ada.get(&path).await.1["fields"], left);
    })
    .await;
}

#[tokio::test]
async fn old_databases_are_upgraded() {
    with_app(|guest| async move {
        let ada = ada_with_project(&guest).await;
        for state in ["todo", "doing", "review", "done"] {
            ada.item(json!({ "type": "task", "title": state, "state": state })).await;
        }
        // Takes away what the first version did not have.
        let raw = |name: &'static str| match name {
            "projects" => guest.db.projects().clone_with_type::<Document>(),
            _ => guest.db.items().clone_with_type::<Document>(),
        };
        let old = doc! { "$unset": { "states": "", "fields": "", "work_days": "", "rev": "" } };
        raw("projects").update_many(doc! {}, old).await.unwrap();
        let old = doc! { "$unset": { "category": "", "fields": "" } };
        raw("items").update_many(doc! {}, old).await.unwrap();

        // Twice, as a second start must change nothing.
        for _ in 0..2 {
            slipway::workflow::upgrade(&guest.db).await.unwrap();
            let (status, project) = ada.get("/orgs/acme/projects/WEB").await;
            assert_eq!(status, StatusCode::OK, "{project}");
            assert_eq!(project["states"].as_array().unwrap().len(), 4);
            assert_eq!((&project["rev"], &project["work_days"]), (&json!(1), &json!([1, 2, 3, 4, 5])));
            assert_eq!(ada.order("?state=done").await, [4]);
            let finished = json!({ "conditions": [{ "field": "category", "test": "is", "values": ["done"] }] });
            assert_eq!(ada.search(finished, 50).await, [4]);
            let open = json!({ "conditions": [{ "field": "category", "test": "is_not", "values": ["done"] }] });
            assert_eq!(ada.search(open, 50).await, [1, 2, 3]);
        }
    })
    .await;
}

#[tokio::test]
async fn searching_with_conditions() {
    with_app(|guest| async move {
        let ada = ada_with_project(&guest).await;
        let base = "/orgs/acme/projects/WEB";
        let fields = json!([{ "id": "new-1", "name": "Due", "kind": "date" }, { "id": "new-2", "name": "Cost", "kind": "number" }]);
        let (_, project) = ada.put(&format!("{base}/fields"), json!({ "rev": 1, "fields": fields })).await;
        let due = project["fields"][0]["id"].as_str().unwrap().to_owned();
        let cost = project["fields"][1]["id"].as_str().unwrap().to_owned();
        let sprint = json!({ "name": "Now", "start": today(-1), "end": today(1) });
        let sprint = ada.post(&format!("{base}/sprints"), sprint).await.1["id"].clone();
        let me = ada.id().await;
        ada.item(json!({ "type": "bug", "title": "Login (50%) fails", "priority": 1, "points": 3, "tags": ["Web"], "assignee_id": me, "fields": { &due: today(2), &cost: 5 } })).await;
        ada.item(json!({ "type": "task", "title": "Write docs", "points": 1, "sprint_id": sprint, "fields": { &due: today(-3), &cost: 1 } })).await;
        ada.item(json!({ "type": "story", "title": "login page", "priority": 2, "state": "done", "fields": { &cost: 5 } })).await;
        ada.item(json!({ "type": "task", "title": "Paint", "tags": ["home", "web"] })).await;

        let c = |field: &str, test: &str, values: Value| json!({ "field": field, "test": test, "values": values });
        let due_field = format!("field:{due}");
        let cost_field = format!("field:{cost}");
        for (condition, expected) in [
            (c("title", "contains", json!(["LOGIN"])), vec![1, 3]),
            (c("title", "contains", json!(["(50%)"])), vec![1]),
            (c("title", "contains", json!([".*"])), vec![]),
            (c("title", "is", json!(["paint"])), vec![4]),
            (c("title", "not_contains", json!(["login"])), vec![2, 4]),
            (c("type", "is", json!(["bug", "story"])), vec![1, 3]),
            (c("state", "is_not", json!(["done"])), vec![1, 2, 4]),
            (c("priority", "max", json!([2])), vec![1, 3]),
            (c("points", "min", json!([2])), vec![1]),
            (c("points", "empty", json!([])), vec![3, 4]),
            (c("points", "is", json!([1, 3])), vec![1, 2]),
            (c("assignee", "is", json!(["@me"])), vec![1]),
            (c("assignee", "is", json!([null])), vec![2, 3, 4]),
            (c("assignee", "is_not", json!(["@me"])), vec![2, 3, 4]),
            (c("sprint", "is", json!(["@current"])), vec![2]),
            (c("sprint", "empty", json!([])), vec![1, 3, 4]),
            (c("tags", "is", json!(["WEB"])), vec![1, 4]),
            (c("tags", "empty", json!([])), vec![2, 3]),
            (c("tags", "not_empty", json!([])), vec![1, 4]),
            (c("created", "within", json!([1])), vec![1, 2, 3, 4]),
            (c("created", "max", json!([today(-1)])), vec![]),
            (c("created", "is", json!(["@today"])), vec![1, 2, 3, 4]),
            (c(&due_field, "within", json!([7])), vec![1]),
            (c(&due_field, "max", json!(["@today"])), vec![2]),
            (c(&due_field, "empty", json!([])), vec![3, 4]),
            (c(&cost_field, "is", json!([5])), vec![1, 3]),
        ] {
            let found = ada.search(json!({ "conditions": [condition] }), 50).await;
            assert_eq!(found, expected, "{condition}");
        }
        let two = json!([c("type", "is", json!(["task"])), c("tags", "is", json!(["web"]))]);
        assert_eq!(ada.search(json!({ "match": "all", "conditions": two }), 50).await, [4]);
        assert_eq!(ada.search(json!({ "match": "any", "conditions": two }), 50).await, [1, 2, 4]);

        // Every order, one item to a page, so that each step crosses equal and empty values.
        for (field, up, down) in [
            ("rank", [1, 2, 3, 4], [4, 3, 2, 1]),
            ("priority", [1, 3, 2, 4], [2, 4, 3, 1]),
            ("points", [3, 4, 2, 1], [1, 2, 3, 4]),
            ("created", [1, 2, 3, 4], [4, 3, 2, 1]),
            (cost_field.as_str(), [4, 2, 1, 3], [1, 3, 2, 4]),
            (due_field.as_str(), [3, 4, 2, 1], [1, 2, 3, 4]),
        ] {
            for (descending, expected) in [(false, up), (true, down)] {
                let sort = json!({ "field": field, "descending": descending });
                for limit in [1, 2, 50] {
                    let found = ada.search(json!({ "sort": sort }), limit).await;
                    assert_eq!(found, expected, "{field} descending={descending} by {limit}");
                }
            }
        }

        // Nothing a caller sends can become an operator or reach another project.
        let run = |body: Value| {
            let ada = ada.clone();
            async move { ada.post(&format!("{base}/search"), body).await.0 }
        };
        let when = today(0);
        for definition in [
            json!({ "conditions": [c("project_id", "is", json!(["x"]))] }),
            json!({ "conditions": [c("$where", "is", json!(["1"]))] }),
            json!({ "conditions": [c("field:title", "is", json!(["1"]))] }),
            json!({ "conditions": [c("state", "is", json!([{ "$ne": null }]))] }),
            json!({ "conditions": [c("points", "contains", json!([1]))] }),
            json!({ "conditions": [c("points", "is", json!([]))] }),
            json!({ "conditions": [c("created", "min", json!(["soon"]))] }),
            json!({ "sort": { "field": "assignee" } }),
        ] {
            let status = run(json!({ "definition": definition, "today": when })).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{definition}");
        }
        for after in ["nonsense", "[{\"$gt\":1},1]", "[[1],1]"] {
            let status = run(json!({ "definition": {}, "today": when, "after": after })).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{after}");
        }
        let created = json!({ "conditions": [c("created", "is", json!(["@today"]))] });
        let status = run(json!({ "definition": created, "today": when, "tz": "Mars/Base" })).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);

        // Counting by a field.
        let by = |by: &str| {
            let (ada, body) = (ada.clone(), json!({ "definition": {}, "today": when, "by": by }));
            async move { ada.post(&format!("{base}/breakdown"), body).await }
        };
        let (_, groups) = by("type").await;
        assert_eq!(groups[0], json!({ "value": "task", "items": 2, "points": 1.0 }));
        let (_, groups) = by("assignee").await;
        assert_eq!(groups[0], json!({ "value": null, "items": 3, "points": 1.0 }));
        assert_eq!(groups[1]["value"], me);
        let (_, groups) = by("tags").await;
        assert_eq!(groups[0], json!({ "value": null, "items": 2, "points": 1.0 }));
        assert_eq!(by("title").await.0, StatusCode::BAD_REQUEST);
    })
    .await;
}

#[tokio::test]
async fn saved_queries_and_dashboards() {
    with_app(|guest| async move {
        let ada = ada_with_project(&guest).await;
        let base = "/orgs/acme/projects/WEB";
        let (bob, cy) = (guest.sign_up("Bob").await, guest.sign_up("Cy").await);
        for (person, role) in [(&bob, "member"), (&cy, "viewer")] {
            ada.bring_in(person, "acme", "member").await;
            let add = json!({ "user_id": person.id().await, "role": role });
            ada.post(&format!("{base}/members"), add).await;
        }
        let queries = format!("{base}/queries");
        let body = |name: &str, shared: bool| json!({ "name": name, "shared": shared, "definition": { "conditions": [] } });
        let (status, private) = bob.post(&queries, body("Mine", false)).await;
        assert_eq!(status, StatusCode::CREATED, "{private}");
        let (_, shared) = bob.post(&queries, body("Ours", true)).await;
        let path = |query: &Value| format!("{queries}/{}", query["id"].as_str().unwrap());

        // Others see only what is shared; an admin may tidy that up, others may not.
        let names = |who: &Client| {
            let who = who.clone();
            let queries = queries.clone();
            async move {
                let (_, all) = who.get(&queries).await;
                all.as_array().unwrap().iter().map(|q| q["name"].as_str().unwrap().to_owned()).collect::<Vec<_>>()
            }
        };
        assert_eq!(names(&bob).await, ["Mine", "Ours"]);
        assert_eq!(names(&cy).await, ["Ours"]);
        assert_eq!(cy.put(&path(&shared), body("X", true)).await.0, StatusCode::FORBIDDEN);
        assert_eq!(ada.put(&path(&private), body("X", true)).await.0, StatusCode::NOT_FOUND);
        assert_eq!(ada.put(&path(&shared), body("Everyone's", true)).await.0, StatusCode::OK);
        // Viewers may keep their own, but not share.
        assert_eq!(cy.post(&queries, body("Cy's", true)).await.0, StatusCode::FORBIDDEN);
        assert_eq!(cy.post(&queries, body("Cy's", false)).await.0, StatusCode::CREATED);
        let wrong = json!({ "name": "Bad", "definition": { "conditions": [{ "field": "no", "test": "is", "values": [1] }] } });
        assert_eq!(bob.post(&queries, wrong).await.0, StatusCode::BAD_REQUEST);

        let dashboards = format!("{base}/dashboards");
        let widget = json!({ "id": "new-1", "kind": "breakdown", "title": "By state", "by": "state", "query_id": shared["id"] });
        let (status, board) = bob.post(&dashboards, json!({ "name": "Team", "widgets": [widget] })).await;
        assert_eq!(status, StatusCode::CREATED, "{board}");
        assert_eq!(cy.get(&dashboards).await.1[0]["name"], "Team");
        assert_eq!(cy.post(&dashboards, json!({ "name": "Cy" })).await.0, StatusCode::FORBIDDEN);
        let one = format!("{dashboards}/{}", board["id"].as_str().unwrap());
        let change = |rev: i64, name: &str| json!({ "name": name, "rev": rev, "widgets": board["widgets"] });
        let (status, second) = ada.put(&one, change(1, "Crew")).await;
        assert_eq!((status, &second["rev"]), (StatusCode::OK, &json!(2)));
        assert_eq!(second["widgets"][0]["id"], board["widgets"][0]["id"]);
        assert_eq!(bob.put(&one, change(1, "Late")).await.0, StatusCode::CONFLICT);
        let no_field = json!({ "name": "X", "rev": 2, "widgets": [{ "id": "", "kind": "breakdown", "title": "T" }] });
        assert_eq!(bob.put(&one, no_field).await.0, StatusCode::BAD_REQUEST);
        assert_eq!(bob.delete(&one).await.0, StatusCode::NO_CONTENT);
        assert_eq!(ada.get(&dashboards).await.1, json!([]));
    })
    .await;
}

#[tokio::test]
async fn capacity_and_velocity() {
    with_app(|guest| async move {
        let ada = ada_with_project(&guest).await;
        let base = "/orgs/acme/projects/WEB";
        let me = ada.id().await;
        let mut ids: Vec<String> = Vec::new();
        for (name, start, end) in [("Past", -20, -10), ("Now", 0, 9), ("Next", 10, 19)] {
            let body = json!({ "name": name, "start": today(start), "end": today(end) });
            ids.push(ada.post(&format!("{base}/sprints"), body).await.1["id"].as_str().unwrap().to_owned());
        }
        let new = |points: i32, sprint: &str, who: Value| {
            json!({ "type": "task", "title": "T", "points": points, "sprint_id": sprint, "assignee_id": who })
        };
        let a = ada.item(new(5, &ids[1], json!(me))).await;
        ada.item(new(3, &ids[1], Value::Null)).await;
        ada.item(new(8, &ids[0], Value::Null)).await;
        ada.edit(a, json!({ "state": "done" })).await;

        let path = format!("{base}/sprints/{}/capacity", ids[1]);
        let person = |id: &str, per_day: f64| json!({ "people": [{ "user_id": id, "per_day": per_day, "days_off": [today(3), today(3)] }] });
        assert_eq!(ada.put(&path, person(&me, 101.0)).await.0, StatusCode::BAD_REQUEST);
        let stranger = guest.sign_up("Eve").await.id().await;
        assert_eq!(ada.put(&path, person(&stranger, 1.0)).await.0, StatusCode::BAD_REQUEST);
        let (status, page) = ada.put(&path, person(&me, 1.5)).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        assert_eq!(page["people"], json!([{ "user_id": me, "per_day": 1.5, "days_off": [today(3)] }]));
        let load = page["load"].as_array().unwrap();
        let mine = load.iter().find(|l| l["user_id"] == json!(me)).unwrap();
        assert_eq!((&mine["points"], &mine["done_points"]), (&json!(5.0), &json!(5.0)));
        let open = load.iter().find(|l| l["user_id"].is_null()).unwrap();
        assert_eq!((&open["points"], &open["done_points"]), (&json!(3.0), &json!(0.0)));

        // Editing the sprint itself leaves its capacity alone.
        let edit = json!({ "name": "Renamed", "start": today(0), "end": today(9) });
        assert_eq!(ada.patch(&format!("{base}/sprints/{}", ids[1]), edit).await.0, StatusCode::OK);
        assert_eq!(ada.get(&path).await.1["people"][0]["per_day"], 1.5);

        // Work added to a sprint after it ended was neither planned nor done in it, and a
        // sprint still to come is left out.
        let (_, sprints) = ada.get(&format!("{base}/sprints/velocity?today={}", today(0))).await;
        let rows: Vec<_> = sprints
            .as_array()
            .unwrap()
            .iter()
            .map(|s| (s["name"].as_str().unwrap(), s["planned_points"].as_f64().unwrap(), s["done_points"].as_f64().unwrap()))
            .collect();
        assert_eq!(rows, [("Past", 0.0, 0.0), ("Renamed", 8.0, 5.0)]);

        let week = ada.patch(base, json!({ "work_days": [7, 1, 1] })).await;
        assert_eq!(week.1["work_days"], json!([1, 7]));
        assert_eq!(ada.patch(base, json!({ "work_days": [] })).await.0, StatusCode::BAD_REQUEST);
        assert_eq!(ada.patch(base, json!({ "work_days": [8] })).await.0, StatusCode::BAD_REQUEST);
    })
    .await;
}

#[tokio::test]
async fn files_and_mentions_in_comments_and_descriptions() {
    with_app(|guest| async move {
        let ada = ada_with_project(&guest).await;
        let base = "/orgs/acme/projects/WEB";
        let (bob, cy) = (guest.sign_up("Bob").await, guest.sign_up("Cy").await);
        for person in [&bob, &cy] {
            ada.bring_in(person, "acme", "member").await;
        }
        let (bob_id, cy_id) = (bob.id().await, cy.id().await);
        let add = json!({ "user_id": bob_id, "role": "member" });
        ada.post(&format!("{base}/members"), add).await;

        let number = ada.item(json!({ "type": "task", "title": "T" })).await;
        let comments = format!("{base}/items/{number}/comments");
        let (_, one) = ada.attach(number, "one.txt", b"1").await;
        let (_, two) = ada.attach(number, "two.txt", b"2").await;
        let (_, theirs) = bob.attach(number, "bob.txt", b"3").await;
        let with = |body: &str, files: &[&Value]| {
            let ids: Vec<&Value> = files.iter().map(|file| &file["id"]).collect();
            json!({ "body": body, "attachments": ids })
        };

        // Files alone are enough, but nothing at all is not.
        assert_eq!(
            ada.post(&comments, with("", &[])).await.0,
            StatusCode::BAD_REQUEST
        );
        let (status, comment) = ada.post(&comments, with("", &[&one])).await;
        assert_eq!(status, StatusCode::CREATED, "{comment}");
        assert_eq!(comment["attachments"][0]["name"], "one.txt");
        // Not a file of someone else, nor one that is in a comment already, nor one that
        // does not exist. When one is refused, the comment is not posted either.
        for files in [
            &[&theirs][..],
            &[&one],
            &[&two, &one],
            &[&json!({ "id": bob_id })],
        ] {
            let (status, _) = ada.post(&comments, with("x", files)).await;
            assert_eq!(status, StatusCode::BAD_REQUEST);
        }
        ada.post(&comments, with("Second", &[&two])).await;
        let page = bob.page(&comments).await;
        assert_eq!(page.len(), 2);
        assert_eq!(page[0]["attachments"][0]["name"], "two.txt");
        assert_eq!(page[1]["attachments"][0]["name"], "one.txt");
        // They are among the item's files too, and say where they came from.
        let (_, files) = bob.get(&format!("{base}/items/{number}/attachments")).await;
        assert_eq!(files.as_array().unwrap().len(), 3);
        assert_eq!(files[0]["comment_id"], page[1]["id"]);
        let gone = format!("{base}/attachments/{}", one["id"].as_str().unwrap());
        assert_eq!(ada.delete(&gone).await.0, StatusCode::NO_CONTENT);
        assert_eq!(bob.page(&comments).await[1]["attachments"], json!([]));

        // Naming someone in a description tells them once, and only if they have access.
        bob.post("/notifications/read", json!({})).await;
        let text = "Please check this, @Bob and @Cy";
        let new = json!({
            "type": "task", "title": "New", "description": text, "mentions": [bob_id, cy_id],
        });
        let second = ada.item(new).await;
        assert_eq!(bob.unread().await, [format!("mentioned {second}")]);
        assert_eq!(cy.unread().await, Vec::<String>::new());
        let path = format!("{base}/items/{second}");
        assert_eq!(bob.get(&path).await.1["following"], true);
        let again = json!({ "description": format!("{text}!"), "mentions": [bob_id] });
        ada.edit(second, again).await;
        assert_eq!(bob.unread().await.len(), 1);
        // On an item that had no names before, an edit does tell them.
        let edit = json!({ "description": "Hello @Bob", "mentions": [bob_id], "state": "doing" });
        ada.edit(number, edit).await;
        assert_eq!(bob.unread().await[0], format!("mentioned {number}"));
        assert_eq!(bob.unread().await.len(), 2);
        let (_, page) = bob.get("/notifications").await;
        assert!(
            page["items"][0]["detail"]
                .as_str()
                .unwrap()
                .contains("@Bob")
        );
    })
    .await;
}

/// Runs Git the way someone's own computer would, but without that computer's settings.
async fn git(folder: &std::path::Path, args: &[&str]) -> (bool, String) {
    let output = tokio::process::Command::new("git")
        .current_dir(folder)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_TERMINAL_PROMPT", "0")
        .args(["-c", "user.name=Ada", "-c", "user.email=ada@example.com"])
        .args(args)
        .output()
        .await
        .unwrap();
    let text = [output.stdout, output.stderr].concat();
    (
        output.status.success(),
        String::from_utf8_lossy(&text).into_owned(),
    )
}

#[tokio::test]
async fn git_hosting() {
    with_app(|guest| async move {
        let ada = ada_with_project(&guest).await;
        let eve = guest.sign_up("Eve").await;
        let base = "/orgs/acme/projects/WEB";
        let token = |who: &Client, can_write: bool| {
            let who = who.clone();
            async move {
                let body = json!({ "name": "Laptop", "can_write": can_write, "days": 30 });
                let (status, made) = who.post("/me/tokens", body).await;
                assert_eq!(status, StatusCode::CREATED, "{made}");
                made["token"].as_str().unwrap().to_owned()
            }
        };
        let (write, read) = (token(&ada, true).await, token(&ada, false).await);
        let outsider = token(&eve, true).await;

        for name in ["", "-x", "a b", "x.git", "../x", "a/b"] {
            let (status, _) = ada
                .post(&format!("{base}/repos"), json!({ "name": name }))
                .await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{name}");
        }
        let (status, repo) = ada
            .post(&format!("{base}/repos"), json!({ "name": "Site" }))
            .await;
        assert_eq!(status, StatusCode::CREATED, "{repo}");
        assert_eq!(
            ada.post(&format!("{base}/repos"), json!({ "name": "site" }))
                .await
                .0,
            StatusCode::CONFLICT
        );

        // A real server and the real Git, as on someone's own computer.
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(axum::serve(listener, guest.app.clone()).into_future());
        let url = |token: &str| format!("http://ada:{token}@{address}/git/acme/web/site.git");
        let folder = std::env::temp_dir().join(format!("slipway-test-work-{}", ObjectId::new()));
        std::fs::create_dir_all(&folder).unwrap();

        let number = ada.item(json!({ "type": "task", "title": "T" })).await;
        let work = folder.join("work");
        std::fs::create_dir_all(work.join("src")).unwrap();
        std::fs::write(work.join("README.md"), "# Site\n").unwrap();
        std::fs::write(work.join("src").join("app.js"), "let a = 1;\nlet b = 2;\n").unwrap();
        assert!(git(&work, &["init", "-q", "-b", "trunk"]).await.0);
        git(&work, &["add", "."]).await;
        let message = format!("Start the site for WEB-{number}");
        assert!(git(&work, &["commit", "-q", "-m", &message]).await.0);

        // Only a valid token of someone with access, allowed to write, can push.
        for bad in [
            format!("http://{address}/git/acme/web/site.git"),
            url("slipway_wrong"),
            url(&outsider),
            url(&read),
        ] {
            let (ok, text) = git(&work, &["push", "-q", &bad, "trunk"]).await;
            assert!(!ok, "{bad}: {text}");
        }
        let (ok, text) = git(&work, &["push", "-q", &url(&write), "trunk"]).await;
        assert!(ok, "{text}");

        // The first branch became the default one, and the commit is linked to its item.
        let repo = format!("{base}/repos/site");
        assert_eq!(ada.get(&repo).await.1["default_branch"], "trunk");
        let (_, tree) = ada.get(&format!("{repo}/tree")).await;
        let names: Vec<_> = tree["entries"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["name"].as_str().unwrap())
            .collect();
        assert_eq!(names, ["src", "README.md"]);
        assert_eq!(tree["last_commit"]["subject"], message);
        let (_, code) = ada.get(&format!("{base}/items/{number}/code")).await;
        let links = &code["commits"];
        assert_eq!(
            (&links[0]["title"], &links[0]["repo"]),
            (&json!(message), &json!("site"))
        );
        assert!(
            ada.get("/orgs/acme").await.1["storage_bytes"]
                .as_i64()
                .unwrap()
                > 0
        );

        // A second commit on another branch, a tag, and a rename.
        git(&work, &["switch", "-q", "-c", "feature/x"]).await;
        std::fs::write(work.join("src").join("app.js"), "let a = 1;\nlet b = 3;\n").unwrap();
        git(&work, &["mv", "README.md", "ABOUT.md"]).await;
        git(&work, &["commit", "-q", "-am", "Change things"]).await;
        git(&work, &["tag", "v1"]).await;
        let (ok, text) = git(&work, &["push", "-q", &url(&write), "feature/x", "v1"]).await;
        assert!(ok, "{text}");
        let (_, versions) = ada.get(&format!("{repo}/versions")).await;
        assert_eq!(versions["branches"].as_array().unwrap().len(), 2);
        assert_eq!(versions["tags"][0]["name"], "v1");
        let (_, file) = ada
            .get(&format!("{repo}/file?version=feature/x&path=src/app.js"))
            .await;
        assert_eq!(file["text"], "let a = 1;\nlet b = 3;\n");
        let (_, commits) = ada.get(&format!("{repo}/commits?version=v1")).await;
        assert_eq!(commits["items"].as_array().unwrap().len(), 2);
        let sha = commits["items"][0]["sha"].as_str().unwrap();
        let (_, commit) = ada.get(&format!("{repo}/commits/{sha}")).await;
        let files = commit["files"].as_array().unwrap();
        assert_eq!(files[0]["old_path"], "README.md");
        assert_eq!(
            files[1]["hunks"][0]["lines"],
            json!([" let a = 1;", "-let b = 2;", "+let b = 3;"])
        );
        // The first commit is compared with nothing.
        let first = commits["items"][1]["sha"].as_str().unwrap();
        let (_, commit) = ada.get(&format!("{repo}/commits/{first}")).await;
        assert_eq!(commit["files"][0]["status"], "added");

        for wrong in [
            "tree?version=--help",
            "tree?version=missing",
            "tree?path=../..",
            "file?path=src",
            "file?path=nope",
            "commits/HEAD",
            "commits?after=x",
            "commits?version=trunk..v1",
        ] {
            let status = ada.get(&format!("{repo}/{wrong}")).await.0;
            assert!([400, 404].contains(&status.as_u16()), "{wrong}: {status}");
        }

        // Reading back with a token that can only read.
        let copy = folder.join("copy");
        let (ok, text) = git(
            &folder,
            &["clone", "-q", "-b", "feature/x", &url(&read), "copy"],
        )
        .await;
        assert!(ok, "{text}");
        assert!(copy.join("ABOUT.md").exists());
        assert!(
            !git(&folder, &["clone", "-q", &url(&outsider), "stolen"])
                .await
                .0
        );

        // Nothing but branches and tags, and nothing more once storage is full.
        let (ok, text) = git(&work, &["push", &url(&write), "HEAD:refs/secret/x"]).await;
        assert!(!ok && text.contains("only branches and tags"), "{text}");
        guest
            .db
            .set_storage("acme", 500 * 1024 * 1024)
            .await
            .unwrap();
        git(&work, &["commit", "-q", "--allow-empty", "-m", "More"]).await;
        let (ok, text) = git(&work, &["push", &url(&write), "feature/x"]).await;
        assert!(!ok && text.contains("plan is used up"), "{text}");

        // Tokens work for the rest of the API too, but not for the account itself.
        let with = |token: &str, method: Method, path: &str| {
            let request = Request::builder()
                .method(method)
                .uri(format!("/api{path}"))
                .header(header::AUTHORIZATION, format!("Bearer {token}"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from("{}"))
                .unwrap();
            let app = guest.app.clone();
            async move { app.oneshot(request).await.unwrap().status() }
        };
        assert_eq!(with(&read, Method::GET, &repo).await, 200);
        assert_eq!(with(&read, Method::DELETE, &repo).await, 403);
        assert_eq!(with(&write, Method::GET, "/me/tokens").await, 401);
        assert_eq!(with(&write, Method::POST, "/me/password").await, 401);
        assert_eq!(with(&outsider, Method::GET, &repo).await, 404);
        assert_eq!(with("slipway_nope", Method::GET, &repo).await, 401);
        let (_, tokens) = ada.get("/me/tokens").await;
        assert!(!tokens.to_string().contains(&write));
        assert!(
            tokens
                .as_array()
                .unwrap()
                .iter()
                .all(|t| t["last_used_at"].is_string())
        );
        for token in tokens.as_array().unwrap() {
            ada.delete(&format!("/me/tokens/{}", token["id"].as_str().unwrap()))
                .await;
        }
        assert_eq!(with(&write, Method::GET, &repo).await, 401);

        // Deleting the project deletes its repositories from the disk as well.
        assert_eq!(guest.git.stored().await.unwrap().len(), 1);
        assert_eq!(ada.delete(base).await.0, StatusCode::NO_CONTENT);
        assert_eq!(guest.git.stored().await.unwrap().len(), 0);
        let _ = std::fs::remove_dir_all(&folder);
    })
    .await;
}

/// A folder of its own with a repository in it, and what it takes to push from there.
struct Work {
    folder: std::path::PathBuf,
    remote: String,
}

impl Work {
    /// Clones a repository of acme/WEB that `who` can write to.
    async fn new(guest: &Client, who: &Client, repo: &str) -> Self {
        Self::in_org(guest, who, "acme", repo).await
    }

    async fn in_org(guest: &Client, who: &Client, org: &str, repo: &str) -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(axum::serve(listener, guest.app.clone()).into_future());
        let body = json!({ "name": "Work", "can_write": true });
        let (_, token) = who.post("/me/tokens", body).await;
        let token = token["token"].as_str().unwrap();
        let folder = std::env::temp_dir().join(format!("slipway-test-work-{}", ObjectId::new()));
        std::fs::create_dir_all(&folder).unwrap();
        let remote = format!("http://x:{token}@{address}/git/{org}/WEB/{repo}");
        let work = Self { folder, remote };
        work.git(&["clone", "-q", &work.remote, "."]).await;
        work
    }

    async fn git(&self, args: &[&str]) -> String {
        let (ok, text) = git(&self.folder, args).await;
        assert!(ok, "git {args:?}: {text}");
        text
    }

    /// Writes files and commits them to a branch, which is made if it is not there yet.
    async fn commit(&self, branch: &str, files: &[(&str, &str)], message: &str) {
        if !git(&self.folder, &["switch", "-q", branch]).await.0 {
            self.git(&["switch", "-q", "-c", branch]).await;
        }
        for (name, text) in files {
            let path = self.folder.join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        self.git(&["add", "."]).await;
        self.git(&["commit", "-q", "-m", message]).await;
    }

    async fn push(&self, branch: &str) {
        self.git(&["push", "-q", "origin", branch]).await;
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

#[tokio::test]
async fn pull_requests() {
    with_app(|guest| async move {
        let ada = ada_with_project(&guest).await;
        let (bob, cy) = (guest.sign_up("Bob").await, guest.sign_up("Cy").await);
        for person in [&bob, &cy] {
            ada.bring_in(person, "acme", "member").await;
            let add = json!({ "user_id": person.id().await, "role": "member" });
            ada.post("/orgs/acme/projects/WEB/members", add).await;
        }
        let (bob_id, ada_id) = (bob.id().await, ada.id().await);
        let base = "/orgs/acme/projects/WEB";
        ada.post(&format!("{base}/repos"), json!({ "name": "site", "readme": true })).await;
        let repo = format!("{base}/repos/site");
        let (_, commits) = ada.get(&format!("{repo}/commits")).await;
        assert_eq!(commits["items"][0]["author_name"], "Ada");

        let number = ada.item(json!({ "type": "task", "title": "Greet" })).await;
        let work = Work::new(&guest, &ada, "site").await;
        work.commit("main", &[("a.txt", "one\ntwo\nthree\n")], "Add a").await;
        work.push("main").await;
        let branch = format!("web-{number}-greet");
        work.commit(&branch, &[("a.txt", "one\n2\nthree\n")], "Say 2").await;
        work.push(&branch).await;

        // Comparing, then asking for a review.
        let between = format!("{repo}/compare?source={branch}&target=main");
        let (_, compared) = ada.get(&between).await;
        assert_eq!(compared["commits"].as_array().unwrap().len(), 1);
        assert_eq!(compared["files"][0]["hunks"][0]["lines"], json!([" one", "-two", "+2", " three"]));
        let pulls = format!("{repo}/pulls");
        let new = |change: Value| {
            let mut new = json!({ "title": "Say 2", "source": branch, "target": "main" });
            new.as_object_mut().unwrap().extend(change.as_object().unwrap().clone());
            new
        };
        for wrong in [json!({ "target": branch }), json!({ "reviewers": [ada_id] }), json!({ "source": "main", "target": branch })] {
            assert_eq!(ada.post(&pulls, new(wrong)).await.0, StatusCode::BAD_REQUEST);
        }
        assert_eq!(ada.post(&pulls, new(json!({ "source": "nope" }))).await.0, StatusCode::NOT_FOUND);
        bob.post("/notifications/read", json!({})).await;
        let (status, pull) = ada.post(&pulls, new(json!({ "reviewers": [bob_id], "draft": true }))).await;
        assert_eq!(status, StatusCode::CREATED, "{pull}");
        assert_eq!((&pull["number"], &pull["items"]), (&json!(1), &json!([number])));
        assert_eq!(ada.post(&pulls, new(json!({}))).await.0, StatusCode::CONFLICT);
        let (_, told) = bob.get("/notifications").await;
        assert_eq!(told["items"][0]["reason"], "review");
        assert_eq!(told["items"][0]["link"], "code/site/pulls/1");
        let (_, code) = ada.get(&format!("{base}/items/{number}/code")).await;
        assert_eq!(code["pulls"][0]["status"], "open");

        let one = format!("{pulls}/1");
        let head = pull["head"].as_str().unwrap().to_owned();
        let merge = |head: &str, way: &str| json!({ "head": head, "way": way, "delete_source": true, "finish_items": true });
        // A draft is not merged.
        assert_eq!(ada.post(&format!("{one}/merge"), merge(&head, "merge")).await.0, StatusCode::BAD_REQUEST);
        assert_eq!(ada.patch(&one, json!({ "draft": false })).await.0, StatusCode::OK);

        // A rule closes the branch to pushes and says what a merge needs.
        let rule = json!({ "branch": "main", "approvals": 1, "needs_item": true, "needs_resolved": true, "reset_on_push": true });
        assert_eq!(bob.patch(&repo, json!({ "rules": [rule] })).await.0, StatusCode::FORBIDDEN);
        for wrong in [json!([rule, rule]), json!([{ "branch": "*", "approvals": 1, "needs_item": false, "needs_resolved": false, "reset_on_push": false }])] {
            assert_eq!(ada.patch(&repo, json!({ "rules": wrong })).await.0, StatusCode::BAD_REQUEST);
        }
        assert_eq!(ada.patch(&repo, json!({ "rules": [rule] })).await.0, StatusCode::OK);
        work.commit("main", &[("b.txt", "b\n")], "Straight to main").await;
        let (ok, text) = git(&work.folder, &["push", "origin", "main"]).await;
        assert!(!ok && text.contains("protected"), "{text}");
        work.git(&["reset", "-q", "--hard", "origin/main"]).await;

        // Comments on lines, answers, and settling them.
        let place = json!({ "path": "a.txt", "old": false, "line": 2, "text": "2" });
        let say = json!({ "body": "Why, @Ada?", "mentions": [ada_id], "place": place });
        let (status, comment) = bob.post(&format!("{one}/comments"), say).await;
        assert_eq!(status, StatusCode::CREATED, "{comment}");
        let id = comment["id"].as_str().unwrap();
        let answer = json!({ "body": "Because.", "parent": id });
        let (_, answer) = ada.post(&format!("{one}/comments"), answer).await;
        let nested = json!({ "body": "x", "parent": answer["id"] });
        assert_eq!(ada.post(&format!("{one}/comments"), nested).await.0, StatusCode::NOT_FOUND);
        assert_eq!(bob.delete(&format!("{one}/comments/{id}")).await.0, StatusCode::BAD_REQUEST);
        let theirs = format!("{one}/comments/{}", answer["id"].as_str().unwrap());
        assert_eq!(cy.delete(&theirs).await.0, StatusCode::FORBIDDEN);

        // The author's vote does not count, and nothing merges before all is well.
        assert_eq!(ada.post(&format!("{one}/vote"), json!({ "vote": "approved" })).await.0, StatusCode::BAD_REQUEST);
        assert_eq!(bob.post(&format!("{one}/vote"), json!({ "vote": "approved" })).await.0, StatusCode::OK);
        let (_, refused) = ada.post(&format!("{one}/merge"), merge(&head, "merge")).await;
        assert!(refused["error"].as_str().unwrap().contains("comments resolved"), "{refused}");
        ada.patch(&format!("{one}/comments/{id}"), json!({ "resolved": true })).await;

        // New commits take the approval back, and have to be seen before merging.
        work.commit(&branch, &[("c.txt", "c\n")], "Add c").await;
        work.push(&branch).await;
        assert_eq!(ada.post(&format!("{one}/merge"), merge(&head, "merge")).await.0, StatusCode::CONFLICT);
        let (_, pull) = ada.get(&one).await;
        assert_eq!(pull["reviewers"][0]["vote"], Value::Null);
        let head = pull["head"].as_str().unwrap().to_owned();
        assert_eq!(ada.post(&format!("{one}/merge"), merge(&head, "merge")).await.0, StatusCode::BAD_REQUEST);
        cy.post(&format!("{one}/vote"), json!({ "vote": "waiting" })).await;
        bob.post(&format!("{one}/vote"), json!({ "vote": "approved" })).await;
        assert_eq!(ada.post(&format!("{one}/merge"), merge(&head, "merge")).await.0, StatusCode::BAD_REQUEST);
        cy.post(&format!("{one}/vote"), json!({ "vote": null })).await;
        // Two people press the button at once: it is merged once.
        let button = format!("{one}/merge");
        let (first, second) = tokio::join!(
            ada.post(&button, merge(&head, "merge")),
            bob.post(&button, merge(&head, "merge")),
        );
        let done = [first.0, second.0].iter().filter(|s| **s == StatusCode::OK).count();
        assert!(done >= 1, "{first:?} {second:?}");
        let (_, commits) = ada.get(&format!("{repo}/commits")).await;
        assert_eq!(commits["items"].as_array().unwrap().len(), 5);
        assert_eq!(commits["items"][0]["parents"].as_array().unwrap().len(), 2);
        let (_, pull) = ada.get(&one).await;
        assert_eq!((&pull["status"], &pull["source_exists"]), (&json!("merged"), &json!(false)));
        assert_eq!(ada.get(&format!("{base}/items/{number}")).await.1["state"], "done");
        // It still shows what it changed, although its branch is gone.
        let (_, files) = ada.get(&format!("{one}/files")).await;
        assert_eq!(files["files"].as_array().unwrap().len(), 2);
        assert_eq!(ada.get(&format!("{one}/commits")).await.1.as_array().unwrap().len(), 2);
        assert_eq!(ada.patch(&one, json!({ "status": "open" })).await.0, StatusCode::BAD_REQUEST);
        assert_eq!(bob.post(&format!("{one}/vote"), json!({ "vote": "approved" })).await.0, StatusCode::CONFLICT);

        // Changes that do not fit together are named, and not merged.
        ada.patch(&repo, json!({ "rules": [] })).await;
        work.git(&["switch", "-q", "main"]).await;
        work.git(&["pull", "-q"]).await;
        for (branch, text) in [("left", "one\nleft\nthree\n"), ("right", "one\nright\nthree\n")] {
            work.git(&["switch", "-q", "main"]).await;
            work.commit(branch, &[("a.txt", text)], branch).await;
            work.push(branch).await;
        }
        let open = |source: &str| json!({ "title": source, "source": source, "target": "main" });
        let (_, left) = ada.post(&pulls, open("left")).await;
        let (_, right) = ada.post(&pulls, open("right")).await;
        let at = |pull: &Value| format!("{pulls}/{}", pull["number"]);
        let (status, merged) = ada.post(&format!("{}/merge", at(&left)), merge(left["head"].as_str().unwrap(), "squash")).await;
        assert_eq!(status, StatusCode::OK, "{merged}");
        let (_, stuck) = ada.get(&at(&right)).await;
        assert_eq!(stuck["conflicts"], json!(["a.txt"]));
        let (status, _) = ada.post(&format!("{}/merge", at(&right)), merge(right["head"].as_str().unwrap(), "merge")).await;
        assert_eq!(status, StatusCode::CONFLICT);

        // Closing and opening again. Merging by hand is noticed.
        assert_eq!(ada.patch(&at(&right), json!({ "status": "closed" })).await.1["status"], "closed");
        assert_eq!(ada.patch(&at(&right), json!({ "status": "open" })).await.1["status"], "open");
        work.git(&["switch", "-q", "main"]).await;
        work.git(&["pull", "-q"]).await;
        work.git(&["merge", "-q", "-X", "theirs", "origin/right"]).await;
        work.push("main").await;
        let (_, noticed) = ada.get(&at(&right)).await;
        assert_eq!(noticed["status"], "merged");
        assert_eq!(ada.get(&format!("{}/files", at(&right))).await.1["files"][0]["path"], "a.txt");
        let (_, open) = ada.get(&format!("{pulls}?status=open")).await;
        assert_eq!(open["items"], json!([]));

        // Branches from the browser.
        let branches = format!("{repo}/branches");
        assert_eq!(bob.post(&branches, json!({ "name": "new/one", "from": "main" })).await.0, StatusCode::CREATED);
        assert_eq!(bob.post(&branches, json!({ "name": "new/one", "from": "main" })).await.0, StatusCode::CONFLICT);
        assert_eq!(bob.post(&branches, json!({ "name": "-x", "from": "main" })).await.0, StatusCode::BAD_REQUEST);
        assert_eq!(bob.delete(&format!("{branches}?name=new/one")).await.0, StatusCode::NO_CONTENT);
        assert_eq!(ada.delete(&format!("{branches}?name=main")).await.0, StatusCode::BAD_REQUEST);
        // What is kept for pull requests stays hidden.
        assert!(!work.git(&["ls-remote", "origin"]).await.contains("refs/pulls"));
    })
    .await;
}

const PIPELINE: &str = "
name: Build
on: { push: [main], pull_request: [main] }
variables: { MODE: test }
jobs:
  test:
    steps: [./test.sh, ./more.sh]
    artifacts: out/
  report:
    needs: test
    runs_on: big
    steps: [./report.sh]
  deploy:
    needs: [test]
    only: main
    environment: live
    secrets: [KEY]
    steps: [./deploy.sh]
";

/// Speaks to the server the way a runner does.
struct TestRunner {
    app: axum::Router,
    token: String,
}

impl TestRunner {
    async fn new(guest: &Client, admin: &Client, name: &str) -> Self {
        let (status, made) = admin
            .post("/orgs/acme/runners", json!({ "name": name }))
            .await;
        assert_eq!(status, StatusCode::CREATED, "{made}");
        Self {
            app: guest.app.clone(),
            token: made["token"].as_str().unwrap().into(),
        }
    }

    async fn send(&self, method: Method, path: &str, body: Body) -> (StatusCode, Vec<u8>) {
        let request = Request::builder()
            .method(method)
            .uri(format!("/api/runner/{path}"))
            .header(header::AUTHORIZATION, format!("Bearer {}", self.token))
            .header(header::CONTENT_TYPE, "application/json")
            .body(body)
            .unwrap();
        let response = self.app.clone().oneshot(request).await.unwrap();
        let status = response.status();
        (
            status,
            response
                .into_body()
                .collect()
                .await
                .unwrap()
                .to_bytes()
                .to_vec(),
        )
    }

    async fn post(&self, path: &str, body: Value) -> StatusCode {
        self.send(Method::POST, path, Body::from(body.to_string()))
            .await
            .0
    }

    /// Takes a job that is there already.
    async fn claim(&self, labels: &[&str]) -> Value {
        let body = Body::from(json!({ "labels": labels }).to_string());
        let (status, bytes) = self.send(Method::POST, "claim", body).await;
        assert_eq!(status, StatusCode::OK);
        serde_json::from_slice(&bytes).unwrap()
    }

    async fn finish(&self, job: &Value, passed: bool) -> StatusCode {
        let path = format!("jobs/{}/finish", job["id"].as_str().unwrap());
        self.post(&path, json!({ "passed": passed })).await
    }
}

#[tokio::test]
async fn pipelines() {
    with_app(|guest| async move {
        let ada = ada_with_project(&guest).await;
        let bob = guest.sign_up("Bob").await;
        ada.bring_in(&bob, "acme", "member").await;
        let base = "/orgs/acme/projects/WEB";
        let bob_id = bob.id().await;
        ada.post(&format!("{base}/members"), json!({ "user_id": bob_id, "role": "member" })).await;
        ada.post(&format!("{base}/repos"), json!({ "name": "site" })).await;
        let work = Work::new(&guest, &ada, "site").await;

        // No pipeline file, no run. A file with a mistake says what is wrong.
        work.commit("main", &[("a.txt", "a")], "Start").await;
        work.push("main").await;
        assert_eq!(ada.page(&format!("{base}/runs")).await.len(), 0);
        work.commit("main", &[(".slipway.yml", "jobs: { a: { steps: [] } }")], "Broken").await;
        work.push("main").await;
        let runs = ada.page(&format!("{base}/runs")).await;
        assert_eq!((&runs[0]["status"], &runs[0]["number"]), (&json!("failed"), &json!(1)));
        assert!(runs[0]["error"].as_str().unwrap().contains("job a"));

        // Environments, secrets and runners are for admins, and secrets are never shown.
        for (path, body) in [
            ("environments/live", json!({ "approvers": [bob_id], "branches": ["main"] })),
        ] {
            assert_eq!(bob.put(&format!("{base}/{path}"), body.clone()).await.0, StatusCode::FORBIDDEN);
            assert_eq!(ada.put(&format!("{base}/{path}"), body).await.0, StatusCode::NO_CONTENT);
        }
        let secrets = format!("{base}/secrets");
        let secret = |value: &str, environment: Value| json!({ "name": "KEY", "value": value, "environment": environment });
        assert_eq!(bob.post(&secrets, secret("x", Value::Null)).await.0, StatusCode::FORBIDDEN);
        assert_eq!(ada.post(&secrets, secret("x", json!("nowhere"))).await.0, StatusCode::NOT_FOUND);
        assert_eq!(ada.post(&secrets, json!({ "name": "A-B", "value": "x" })).await.0, StatusCode::BAD_REQUEST);
        ada.post(&secrets, secret("for-all", Value::Null)).await;
        ada.post(&secrets, secret("only-live", json!("live"))).await;
        let (_, listed) = ada.get(&secrets).await;
        assert_eq!(listed.as_array().unwrap().len(), 2);
        assert!(!listed.to_string().contains("only-live"));
        assert_eq!(bob.post("/orgs/acme/runners", json!({ "name": "x" })).await.0, StatusCode::FORBIDDEN);
        let runner = TestRunner::new(&guest, &ada, "Box").await;
        let other = TestRunner::new(&guest, &ada, "Other").await;
        let wrong = TestRunner { app: guest.app.clone(), token: "slipway_runner_nope".into() };
        assert_eq!(wrong.post("claim", json!({})).await, StatusCode::UNAUTHORIZED);

        // A push to main runs everything in order.
        work.commit("main", &[(".slipway.yml", PIPELINE)], "Add a pipeline").await;
        work.push("main").await;
        let run = format!("{base}/runs/2");
        let states = |run: &Value| -> Vec<String> {
            run["jobs"].as_array().unwrap().iter().map(|j| j["status"].as_str().unwrap().into()).collect()
        };
        let (_, seen) = bob.get(&run).await;
        assert_eq!(states(&seen), ["queued", "waiting", "waiting"]);
        // It waits for work, and takes it as soon as there is some.
        let job = runner.claim(&[]).await;
        assert_eq!(job["steps"][0]["run"], "./test.sh");
        assert_eq!(job["variables"]["MODE"], "test");
        assert_eq!(job["variables"]["SLIPWAY_BRANCH"], "main");
        assert_eq!(job["secrets"], json!({}));

        // The job's password opens its repository, to read and only while it runs.
        let host = work.remote.split('@').nth(1).unwrap();
        let clone = |job: &Value, repo: &str| {
            let place = host.replace("site", repo);
            format!("http://job:{}@{place}", job["token"].as_str().unwrap())
        };
        let (ok, text) = git(&work.folder, &["ls-remote", &clone(&job, "site")]).await;
        assert!(ok, "{text}");
        assert!(!git(&work.folder, &["ls-remote", &clone(&job, "else")]).await.0);
        assert!(!git(&work.folder, &["push", &clone(&job, "site"), "main:other"]).await.0);

        let id = job["id"].as_str().unwrap();
        let report = format!("jobs/{id}/report");
        assert_eq!(other.post(&report, json!({ "step": 0, "text": "x" })).await, StatusCode::CONFLICT);
        assert_eq!(runner.post(&report, json!({ "step": 9 })).await, StatusCode::BAD_REQUEST);
        runner.post(&report, json!({ "step": 0, "status": "running" })).await;
        runner.post(&report, json!({ "step": 0, "text": "hello\n" })).await;
        runner.post(&report, json!({ "step": 0, "status": "passed" })).await;
        let kept = runner.send(Method::PUT, &format!("jobs/{id}/artifacts?name=out/"), Body::from("packed")).await;
        assert_eq!(kept.0, StatusCode::CREATED);
        assert_eq!(runner.finish(&job, true).await, StatusCode::NO_CONTENT);
        assert!(!git(&work.folder, &["ls-remote", &clone(&job, "site")]).await.0);
        let log = bob.page(&format!("{run}/jobs/test/log")).await;
        assert_eq!((&log[0]["text"], &log[0]["step"]), (&json!("hello\n"), &json!(0)));
        let (_, seen) = bob.get(&run).await;
        assert_eq!(states(&seen), ["passed", "queued", "approval"]);
        assert_eq!(seen["jobs"][0]["steps"][1]["status"], "skipped");
        assert_eq!(seen["artifacts"][0]["name"], "out.tar.gz");
        let artifact = format!("{run}/artifacts/{}", seen["artifacts"][0]["id"].as_str().unwrap());
        assert_eq!(bob.get(&artifact).await.0, StatusCode::OK);

        // Only a runner with the label takes the second one, and it gets the artifact.
        let (_, told) = bob.get("/notifications").await;
        assert_eq!((&told["items"][0]["reason"], &told["items"][0]["link"]), (&json!("approval"), &json!("pipelines/2")));
        let job = runner.claim(&["big"]).await;
        assert_eq!(job["steps"][0]["run"], "./report.sh");
        let input = format!("jobs/{}/artifacts/{}", job["id"].as_str().unwrap(), job["inputs"][0]["id"].as_str().unwrap());
        assert_eq!(runner.send(Method::GET, &input, Body::empty()).await.1, b"packed");
        assert_eq!(other.send(Method::GET, &input, Body::empty()).await.0, StatusCode::CONFLICT);
        runner.finish(&job, true).await;

        // Going live takes a yes from someone named for it.
        let decision = format!("{run}/jobs/deploy/decision");
        assert_eq!(ada.post(&decision, json!({ "approve": true })).await.0, StatusCode::FORBIDDEN);
        assert_eq!(bob.post(&decision, json!({ "approve": true })).await.0, StatusCode::OK);
        assert_eq!(bob.post(&decision, json!({ "approve": true })).await.0, StatusCode::BAD_REQUEST);
        let job = runner.claim(&[]).await;
        assert_eq!(job["secrets"], json!({ "KEY": "only-live" }));
        assert_eq!(bob.get(&run).await.1["status"], "running");
        runner.finish(&job, true).await;
        let (_, seen) = bob.get(&run).await;
        assert_eq!((&seen["status"], &seen["jobs"][2]["approved_by"]), (&json!("passed"), &json!("Bob")));
        let (_, places) = bob.get(&format!("{base}/environments")).await;
        assert_eq!(places[0]["deployments"][0]["run"], 2);

        // A pull request runs without going live, and has to pass where the rule says so.
        let rule = json!({ "branch": "main", "approvals": 0, "needs_item": false, "needs_resolved": false, "reset_on_push": false, "needs_run": true });
        ada.patch(&format!("{base}/repos/site"), json!({ "rules": [rule] })).await;
        work.commit("change", &[("b.txt", "b")], "Change").await;
        work.push("change").await;
        assert_eq!(ada.page(&format!("{base}/runs")).await.len(), 2);
        let new = json!({ "title": "Change", "source": "change", "target": "main" });
        let (_, pull) = ada.post(&format!("{base}/repos/site/pulls"), new).await;
        assert_eq!(pull["checks"], json!([{ "label": "Pipeline is not finished", "ok": false }]));
        let run = format!("{base}/runs/3");
        let (_, seen) = ada.get(&run).await;
        assert_eq!((&seen["trigger"], &seen["pull"]), (&json!("pull"), &json!(1)));
        assert_eq!(states(&seen), ["queued", "waiting", "skipped"]);
        // One failure ends it, and is told to whoever caused it.
        let job = runner.claim(&[]).await;
        runner.finish(&job, false).await;
        let (_, seen) = ada.get(&run).await;
        assert_eq!((states(&seen), &seen["status"]), (vec!["failed".into(), "skipped".into(), "skipped".into()], &json!("failed")));
        assert_eq!(ada.get("/notifications").await.1["items"][0]["reason"], "failed");

        // Again, and stopped half-way: the runner is told to give up.
        assert_eq!(bob.post(&format!("{run}/again"), json!({})).await.0, StatusCode::CREATED);
        let job = runner.claim(&[]).await;
        let (_, seen) = bob.post(&format!("{base}/runs/4/stop"), json!({})).await;
        assert_eq!(seen["status"], "canceled");
        assert_eq!(runner.finish(&job, true).await, StatusCode::CONFLICT);

        // A runner that goes silent does not hold things up for ever.
        ada.post(&format!("{base}/runs"), json!({ "repo": "site", "branch": "change" })).await;
        runner.claim(&[]).await;
        runs::sweep(&guest.state, Duration::from_secs(60)).await.unwrap();
        assert_eq!(ada.get(&format!("{base}/runs/5")).await.1["status"], "running");
        runs::sweep(&guest.state, Duration::ZERO).await.unwrap();
        let (_, seen) = ada.get(&format!("{base}/runs/5")).await;
        assert_eq!((&seen["status"], &seen["jobs"][0]["error"]), (&json!("failed"), &json!("The runner stopped answering.")));

        // Nothing is left behind.
        assert_eq!(ada.delete(base).await.0, StatusCode::NO_CONTENT);
        assert_eq!(guest.db.stored_files().await.unwrap(), 0);
        assert_eq!(ada.get("/orgs/acme").await.1["storage_bytes"], 0);
    })
    .await;
}

#[tokio::test]
async fn wiki_pages() {
    with_app(|guest| async move {
        let ada = ada_with_project(&guest).await;
        let bob = guest.sign_up("Bob").await;
        ada.bring_in(&bob, "acme", "member").await;
        let base = "/orgs/acme/projects/WEB";
        let bob_id = bob.id().await;
        ada.post(&format!("{base}/members"), json!({ "user_id": bob_id, "role": "viewer" })).await;
        let pages = format!("{base}/pages");
        assert_eq!(bob.post(&pages, json!({ "title": "X" })).await.0, StatusCode::FORBIDDEN);
        let mut ids: Vec<String> = Vec::new();
        for (title, parent) in [("Home", None), ("Guide", Some(0)), ("Start", Some(1)), ("Other", None)] {
            let parent: Option<String> = parent.map(|at: usize| ids[at].clone());
            let new = json!({ "title": title, "parent": parent, "body": format!("About {title}, @Bob"), "mentions": [bob_id] });
            let (status, page) = ada.post(&pages, new).await;
            assert_eq!(status, StatusCode::CREATED, "{page}");
            ids.push(page["id"].as_str().unwrap().to_owned());
        }
        assert_eq!(bob.get("/notifications").await.1["items"][0]["link"], format!("docs/{}", ids[3]));
        let order = async || -> Vec<String> {
            let (_, all) = bob.get(&pages).await;
            all.as_array().unwrap().iter().map(|p| p["title"].as_str().unwrap().into()).collect()
        };
        assert_eq!(order().await, ["Home", "Guide", "Start", "Other"]);

        // Changes to the text make versions, and two people cannot overwrite each other.
        let home = format!("{pages}/{}", ids[0]);
        let change = |rev: i64, body: &str| json!({ "rev": rev, "body": body });
        assert_eq!(ada.patch(&home, change(1, "Second text")).await.1["rev"], 2);
        assert_eq!(ada.patch(&home, change(1, "Lost")).await.0, StatusCode::CONFLICT);
        assert_eq!(ada.patch(&home, json!({ "body": "No version" })).await.0, StatusCode::CONFLICT);
        let (_, versions) = bob.get(&format!("{home}/versions")).await;
        assert_eq!(versions.as_array().unwrap().len(), 2);
        let (_, first) = bob.get(&format!("{home}/versions/1")).await;
        assert_eq!(first["body"], "About Home, @Bob");

        // Moving, but not into itself or anything below it.
        let guide = format!("{pages}/{}", ids[1]);
        for parent in [&ids[1], &ids[2]] {
            assert_eq!(ada.patch(&guide, json!({ "parent": parent })).await.0, StatusCode::BAD_REQUEST);
        }
        ada.patch(&format!("{pages}/{}", ids[3]), json!({ "parent": null, "before": ids[0] })).await;
        assert_eq!(order().await, ["Other", "Home", "Guide", "Start"]);
        ada.patch(&format!("{pages}/{}", ids[3]), json!({ "parent": ids[0], "before": ids[2] })).await;
        assert_eq!(order().await, ["Home", "Guide", "Other", "Start"]);

        let (_, hits) = bob.get(&format!("{pages}/search?q=about")).await;
        assert_eq!(hits.as_array().unwrap().len(), 3);
        let (_, hits) = bob.get(&format!("{pages}/search?q=GUIDE")).await;
        assert_eq!((&hits[0]["title"], &hits[0]["part"]), (&json!("Guide"), &json!("About Guide, @Bob")));
        // What was below a deleted page moves up.
        assert_eq!(ada.delete(&guide).await.0, StatusCode::NO_CONTENT);
        let (_, all) = bob.get(&pages).await;
        assert_eq!((&all[2]["title"], &all[2]["parent"]), (&json!("Start"), &json!(ids[0])));
    })
    .await;
}

#[tokio::test]
async fn test_cases_and_runs() {
    with_app(|guest| async move {
        let ada = ada_with_project(&guest).await;
        let base = "/orgs/acme/projects/WEB";
        let (tests, runs) = (format!("{base}/tests"), format!("{base}/test-runs"));
        assert_eq!(
            ada.post(&runs, json!({ "name": "R" })).await.0,
            StatusCode::BAD_REQUEST
        );
        let steps = json!([{ "action": "Open it", "expected": "It opens" }]);
        for (title, area) in [
            ("Sign in", "Accounts"),
            ("Sign out", "Accounts"),
            ("Pay", "Shop"),
        ] {
            let new = json!({ "title": title, "area": area, "steps": steps, "items": [3, 1, 3] });
            let (status, case) = ada.post(&tests, new).await;
            assert_eq!(
                (status, &case["items"]),
                (StatusCode::CREATED, &json!([1, 3])),
                "{case}"
            );
        }
        assert_eq!(
            ada.post(&tests, json!({ "title": "X", "steps": [{ "action": "" }] }))
                .await
                .0,
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            ada.get(&format!("{tests}/areas")).await.1,
            json!(["Accounts", "Shop"])
        );
        assert_eq!(ada.page(&format!("{tests}?q=sign")).await.len(), 2);
        assert_eq!(
            ada.page(&format!("{tests}?item=3&area=Shop")).await.len(),
            1
        );

        let (status, run) = ada
            .post(
                &runs,
                json!({ "name": "Before release", "areas": ["Accounts"] }),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{run}");
        assert_eq!(run["results"].as_array().unwrap().len(), 2);
        let one = format!("{runs}/1");
        let result = |at: usize| {
            format!(
                "{one}/results/{}",
                run["results"][at]["case_id"].as_str().unwrap()
            )
        };
        // Two people at once, each on their own case.
        let (first, second) = (result(0), result(1));
        let (a, b) = tokio::join!(
            ada.put(&first, json!({ "outcome": "passed" })),
            ada.put(
                &second,
                json!({ "outcome": "failed", "note": "Nothing happens", "bug": 7 })
            ),
        );
        assert_eq!((a.0, b.0), (StatusCode::NO_CONTENT, StatusCode::NO_CONTENT));
        // Later changes to a case leave the run as it was.
        let change = json!({ "title": "Changed", "rev": 1 });
        assert_eq!(
            ada.put(&format!("{tests}/1"), change.clone()).await.0,
            StatusCode::OK
        );
        assert_eq!(
            ada.put(&format!("{tests}/1"), change).await.0,
            StatusCode::CONFLICT
        );
        assert_eq!(
            ada.delete(&format!("{tests}/2")).await.0,
            StatusCode::NO_CONTENT
        );
        let (_, seen) = ada.get(&one).await;
        assert_eq!(seen["results"][0]["title"], "Sign in");
        assert_eq!(
            (
                &seen["tally"]["passed"],
                &seen["tally"]["failed"],
                &seen["results"][1]["bug"]
            ),
            (&json!(1), &json!(1), &json!(7))
        );
        ada.patch(&one, json!({ "open": false })).await;
        assert_eq!(
            ada.put(&first, json!({ "outcome": null })).await.0,
            StatusCode::BAD_REQUEST
        );
        assert_eq!(ada.page(&runs).await[0]["open"], false);
    })
    .await;
}

#[tokio::test]
async fn package_feeds() {
    with_app(|guest| async move {
        let ada = ada_with_project(&guest).await;
        let base = "/orgs/acme/projects/WEB";
        let publish = |version: &str, data: &str, integrity: &str| {
            use base64::Engine;
            json!({
                "name": "@acme/ui",
                "dist-tags": { "latest": version },
                "versions": { version: {
                    "name": "@acme/ui", "version": version, "description": "Buttons",
                    "dist": { "integrity": integrity, "tarball": "http://elsewhere/x.tgz" },
                } },
                "_attachments": { "x.tgz": { "data": base64::engine::general_purpose::STANDARD.encode(data) } },
            })
        };
        let npm = format!("{base}/npm/@acme%2fui");
        assert_eq!(ada.get(&npm).await.0, StatusCode::NOT_FOUND);
        assert_eq!(ada.put(&npm, publish("1.0.0", "one", "sha512-wrong")).await.0, StatusCode::BAD_REQUEST);
        assert_eq!(ada.put(&npm, json!({ "name": "x" })).await.0, StatusCode::BAD_REQUEST);
        assert_eq!(ada.put(&format!("{base}/npm/other"), publish("1.0.0", "one", "")).await.0, StatusCode::BAD_REQUEST);
        for (version, data) in [("1.0.0", "one"), ("1.1.0", "two")] {
            let (status, answer) = ada.put(&npm, publish(version, data, "")).await;
            assert_eq!(status, StatusCode::CREATED, "{answer}");
        }
        // A version never changes once it is out.
        assert_eq!(ada.put(&npm, publish("1.0.0", "changed", "")).await.0, StatusCode::FORBIDDEN);
        let (_, about) = ada.get(&npm).await;
        assert_eq!(about["dist-tags"], json!({ "latest": "1.1.0" }));
        let tarball = about["versions"]["1.0.0"]["dist"]["tarball"].as_str().unwrap();
        assert!(tarball.ends_with("/api/orgs/acme/projects/WEB/npm/@acme%2fui/-/ui-1.0.0.tgz"), "{tarball}");
        let path = tarball.split("/api").nth(1).unwrap();
        assert_eq!(ada.get(path).await.0, StatusCode::OK);

        let file = format!("{base}/files/tool/2.0/tool.exe");
        assert_eq!(ada.put(&file, json!("contents")).await.0, StatusCode::CREATED);
        assert_eq!(ada.put(&file, json!("other")).await.0, StatusCode::CONFLICT);
        assert_eq!(ada.put(&format!("{base}/files/tool/2.0/notes.txt"), json!("x")).await.0, StatusCode::CREATED);
        assert_eq!(ada.put(&format!("{base}/files/tool/..%2f/x"), json!("x")).await.0, StatusCode::BAD_REQUEST);
        assert_eq!(ada.get(&file).await.0, StatusCode::OK);
        let (_, all) = ada.get(&format!("{base}/packages")).await;
        assert_eq!((&all[0]["name"], &all[0]["versions"][0]["version"]), (&json!("@acme/ui"), &json!("1.1.0")));
        assert_eq!(all[1]["versions"][0]["files"].as_array().unwrap().len(), 2);

        // Deleting the newest one gives its tag back to the one before.
        let gone = format!("{base}/packages?name=@acme%2fui&version=1.1.0");
        assert_eq!(ada.delete(&gone).await.0, StatusCode::NO_CONTENT);
        assert_eq!(ada.get(&npm).await.1["dist-tags"]["latest"], "1.0.0");
        ada.delete(&format!("{base}/packages?name=@acme%2fui&version=1.0.0")).await;
        ada.delete(&format!("{base}/packages?name=tool&version=2.0")).await;
        assert_eq!(ada.get("/orgs/acme").await.1["storage_bytes"], 0);
        assert_eq!(guest.db.stored_files().await.unwrap(), 0);
    })
    .await;
}

/// Waits until this many emails were sent, and returns the last one.
async fn letters(guest: &Client, count: usize) -> mail::Letter {
    for _ in 0..100 {
        let kept = guest.state.mail.kept();
        if kept.len() >= count {
            assert_eq!(kept.len(), count);
            return kept.last().unwrap().clone();
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!(
        "only {} emails: {:?}",
        guest.state.mail.kept().len(),
        guest.state.mail.kept()
    );
}

/// The secret at the end of the link in an email.
fn secret_in(letter: &mail::Letter) -> String {
    let link = letter
        .text
        .lines()
        .find(|line| line.starts_with("http://slipway.test/"))
        .unwrap();
    link.rsplit('/').next().unwrap().to_owned()
}

#[tokio::test]
async fn emails() {
    with_config(
        |config| config.smtp_url = Some("test:".into()),
        |guest| async move {
            let ada = guest.sign_up("Ada").await;
            let confirm = letters(&guest, 1).await;
            assert_eq!(
                (confirm.to.as_str(), confirm.subject.as_str()),
                ("ada@example.com", "Confirm your email address")
            );
            assert_eq!(ada.get("/me").await.1["verified"], false);
            let token = secret_in(&confirm);
            // A link does only what it was sent for, and only once.
            let new = |token: &str| json!({ "token": token, "password": "a whole new password" });
            assert_eq!(
                guest.post("/auth/reset", new(&token)).await.0,
                StatusCode::BAD_REQUEST
            );
            assert_eq!(
                guest
                    .post("/auth/confirm", json!({ "token": token }))
                    .await
                    .0,
                StatusCode::NO_CONTENT
            );
            assert_eq!(
                guest
                    .post("/auth/confirm", json!({ "token": token }))
                    .await
                    .0,
                StatusCode::BAD_REQUEST
            );
            assert_eq!(ada.get("/me").await.1["verified"], true);

            // Asking for a new password tells nobody who has an account.
            for email in ["nobody@example.com", "Ada@example.com"] {
                let (status, body) = guest.post("/auth/forgot", json!({ "email": email })).await;
                assert_eq!((status, body), (StatusCode::NO_CONTENT, Value::Null));
            }
            let token = secret_in(&letters(&guest, 2).await);
            assert_eq!(
                guest
                    .post(
                        "/auth/reset",
                        json!({ "token": token, "password": "short" })
                    )
                    .await
                    .0,
                StatusCode::BAD_REQUEST
            );
            assert_eq!(
                guest.post("/auth/reset", new(&token)).await.0,
                StatusCode::OK
            );
            assert_eq!(ada.get("/me").await.0, StatusCode::UNAUTHORIZED);
            assert_eq!(
                guest.post("/auth/reset", new(&token)).await.0,
                StatusCode::BAD_REQUEST
            );
            let sign_in =
                |password: &str| json!({ "email": "ada@example.com", "password": password });
            assert_eq!(
                guest.post("/auth/login", sign_in(PASSWORD)).await.0,
                StatusCode::UNAUTHORIZED
            );
            assert_eq!(
                guest
                    .post("/auth/login", sign_in("a whole new password"))
                    .await
                    .0,
                StatusCode::OK
            );
            // Nobody's mailbox can be flooded.
            for _ in 0..6 {
                guest
                    .post("/auth/forgot", json!({ "email": "ada@example.com" }))
                    .await;
            }
            letters(&guest, 4).await;

            // Invitations, and news for people who are not looking.
            let bob = guest.sign_up("Bob").await;
            let token = secret_in(&letters(&guest, 5).await);
            guest.post("/auth/confirm", json!({ "token": token })).await;
            bob.create_org("acme").await;
            bob.create_project("acme", "web").await;
            bob.post(
                "/orgs/acme/invitations",
                json!({ "email": "cy@example.com", "role": "member" }),
            )
            .await;
            let invitation = letters(&guest, 6).await;
            assert_eq!(invitation.subject, "Bob invited you to acme");
            let cy = guest.sign_up("Cy").await;
            let confirm = secret_in(&letters(&guest, 7).await);
            assert_eq!(
                cy.post(
                    &format!("/invitations/{}/accept", secret_in(&invitation)),
                    json!({})
                )
                .await
                .0,
                StatusCode::OK
            );
            let cy_id = cy.id().await;
            bob.post(
                "/orgs/acme/projects/WEB/members",
                json!({ "user_id": cy_id, "role": "member" }),
            )
            .await;
            let assign =
                |title: &str| json!({ "type": "task", "title": title, "assignee_id": cy_id });
            // Not to an address that nobody confirmed.
            bob.item(assign("One")).await;
            mail::send_news(&guest.state, Duration::ZERO).await.unwrap();
            guest
                .post("/auth/confirm", json!({ "token": confirm }))
                .await;
            bob.item(assign("Two")).await;
            mail::send_news(&guest.state, Duration::from_secs(60))
                .await
                .unwrap();
            letters(&guest, 7).await;
            mail::send_news(&guest.state, Duration::ZERO).await.unwrap();
            let news = letters(&guest, 8).await;
            assert_eq!(
                (news.to.as_str(), news.subject.as_str()),
                ("cy@example.com", "Bob assigned this to you: WEB-2 Two")
            );
            assert!(
                news.text
                    .contains("http://slipway.test/o/acme/p/WEB/board?item=2"),
                "{}",
                news.text
            );
            // Once, not again, and not to those who don't want it.
            cy.patch("/me", json!({ "mail_me": false })).await;
            bob.item(assign("Three")).await;
            for _ in 0..2 {
                mail::send_news(&guest.state, Duration::ZERO).await.unwrap();
            }
            letters(&guest, 8).await;
        },
    )
    .await;
}

#[tokio::test]
async fn closed_sign_up() {
    with_config(|config| config.open_sign_up = false, |guest| async move {
        // Whoever comes first sets the server up.
        assert_eq!(guest.get("/settings").await.1["open_sign_up"], true);
        let ada = guest.sign_up("Ada").await;
        assert_eq!(guest.get("/settings").await.1["open_sign_up"], false);
        ada.create_org("acme").await;
        let new = |email: &str, invitation: Value| json!({ "name": "Bob", "email": email, "password": PASSWORD, "invitation": invitation });
        assert_eq!(guest.post("/auth/signup", new("bob@example.com", Value::Null)).await.0, StatusCode::FORBIDDEN);
        let invite = json!({ "email": "bob@example.com", "role": "member" });
        let (_, made) = ada.post("/orgs/acme/invitations", invite).await;
        // Knowing that someone was invited is not enough, and nor is a link meant for them.
        assert_eq!(guest.post("/auth/signup", new("bob@example.com", Value::Null)).await.0, StatusCode::FORBIDDEN);
        assert_eq!(guest.post("/auth/signup", new("eve@example.com", made["token"].clone())).await.0, StatusCode::FORBIDDEN);
        assert_eq!(guest.post("/auth/signup", new("bob@example.com", made["token"].clone())).await.0, StatusCode::CREATED);
        assert_eq!(guest.post("/auth/forgot", json!({ "email": "bob@example.com" })).await.0, StatusCode::BAD_REQUEST);
    })
    .await;
}

/// A single sign-on service that says whatever the test wants.
#[derive(Clone, Default)]
struct Service {
    claims: Arc<std::sync::Mutex<Value>>,
}

impl Service {
    async fn start() -> (Self, String) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let issuer = format!("http://{}", listener.local_addr().unwrap());
        let service = Self::default();
        let (about, claims) = (issuer.clone(), service.claims.clone());
        let discovery = move || async move {
            axum::Json(
                json!({ "issuer": about, "authorization_endpoint": format!("{about}/authorize"), "token_endpoint": format!("{about}/token") }),
            )
        };
        let token = move |form: String| async move {
            use base64::Engine;
            assert!(
                form.contains("client_secret=hush") && form.contains("code_verifier="),
                "{form}"
            );
            let claims = claims.lock().unwrap().to_string();
            let claims = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(claims);
            axum::Json(json!({ "id_token": format!("e30.{claims}.sig") }))
        };
        let router = axum::Router::new()
            .route(
                "/.well-known/openid-configuration",
                axum::routing::get(discovery),
            )
            .route("/token", axum::routing::post(token));
        tokio::spawn(axum::serve(listener, router).into_future());
        (service, issuer)
    }

    /// Goes through a sign-in in a browser of its own. Returns where it ends and the session.
    async fn sign_in(&self, guest: &Client, change: Value) -> (String, Option<String>) {
        let begun = guest.visit("/auth/sso/start?next=/o/acme", None).await;
        let to = begun.headers()[header::LOCATION]
            .to_str()
            .unwrap()
            .to_owned();
        let cookie = begun.headers()[header::SET_COOKIE]
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_owned();
        let part = |name: &str| {
            to.split(&format!("{name}="))
                .nth(1)
                .unwrap()
                .split('&')
                .next()
                .unwrap()
                .to_owned()
        };
        let issuer = to.split("/authorize").next().unwrap();
        let mut claims = json!({
            "iss": issuer, "aud": "slipway", "exp": 4_000_000_000_i64, "nonce": part("nonce"),
            "sub": "42", "email": "Ada@example.com", "email_verified": true, "name": "Ada L",
        });
        claims
            .as_object_mut()
            .unwrap()
            .extend(change.as_object().unwrap().clone());
        *self.claims.lock().unwrap() = claims;
        let back = format!("/auth/sso/callback?code=abc&state={}", part("state"));
        // Without the cookie of the browser that began it, nothing happens.
        let other = guest.visit(&back, None).await;
        assert_eq!(other.headers()[header::LOCATION], "/?sso=refused");
        let done = guest.visit(&back, Some(&cookie)).await;
        let session = done
            .headers()
            .get_all(header::SET_COOKIE)
            .iter()
            .filter_map(|v| v.to_str().ok());
        let session = session
            .filter_map(|v| v.split(';').next())
            .find(|v| v.starts_with("slipway_session="));
        (
            done.headers()[header::LOCATION].to_str().unwrap().into(),
            session.map(str::to_owned),
        )
    }
}

impl Client {
    async fn visit(&self, path: &str, cookie: Option<&str>) -> axum::response::Response {
        let mut request = Request::builder().uri(format!("/api{path}"));
        if let Some(cookie) = cookie {
            request = request.header(header::COOKIE, cookie);
        }
        self.app
            .clone()
            .oneshot(request.body(Body::empty()).unwrap())
            .await
            .unwrap()
    }

    fn with_cookie(&self, cookie: &str) -> Self {
        Self {
            cookie: Some(cookie.to_owned()),
            ..self.clone()
        }
    }
}

#[tokio::test]
async fn single_sign_on() {
    let (service, issuer) = Service::start().await;
    let sso = SsoConfig {
        name: "Example".into(),
        issuer,
        client_id: "slipway".into(),
        client_secret: "hush".into(),
        trust_email: false,
    };
    with_config(
        |config| config.sso = Some(sso),
        |guest| async move {
            assert_eq!(guest.get("/settings").await.1["sso"], "Example");
            // Someone made an account with an address that is not theirs, and waits.
            let squatter = guest.sign_up("Ada").await;
            for wrong in [
                json!({ "aud": "other" }),
                json!({ "exp": 1 }),
                json!({ "nonce": "x" }),
                json!({ "iss": "http://elsewhere" }),
                json!({ "email_verified": false }),
                json!({ "email": null }),
            ] {
                let (to, session) = service.sign_in(&guest, wrong.clone()).await;
                assert_eq!((to.as_str(), session), ("/?sso=refused", None), "{wrong}");
            }
            let (to, session) = service.sign_in(&guest, json!({})).await;
            assert_eq!(to, "/o/acme");
            let ada = guest.with_cookie(&session.unwrap());
            let (_, me) = ada.get("/me").await;
            assert_eq!(
                (&me["email"], &me["verified"], &me["has_password"]),
                (&json!("ada@example.com"), &json!(true), &json!(false))
            );
            // The real owner has the account now, and the other one is out for good.
            assert_eq!(squatter.get("/me").await.0, StatusCode::UNAUTHORIZED);
            let old = json!({ "email": "ada@example.com", "password": PASSWORD });
            assert_eq!(
                guest.post("/auth/login", old).await.0,
                StatusCode::UNAUTHORIZED
            );
            // Known by who they are from now on, whatever their address becomes.
            let (_, session) = service
                .sign_in(&guest, json!({ "email": "new@example.com" }))
                .await;
            let (_, again) = guest.with_cookie(&session.unwrap()).get("/me").await;
            assert_eq!(again["id"], me["id"]);
            // Someone new gets an account.
            let (_, session) = service
                .sign_in(
                    &guest,
                    json!({ "sub": "43", "email": "bob@example.com", "name": "Bob" }),
                )
                .await;
            assert_eq!(
                guest.with_cookie(&session.unwrap()).get("/me").await.1["name"],
                "Bob"
            );
            // Never on to another website.
            let elsewhere = guest
                .visit("/auth/sso/start?next=//evil.example", None)
                .await;
            assert_eq!(elsewhere.status(), StatusCode::SEE_OTHER);
        },
    )
    .await;
}

#[tokio::test]
async fn webhooks_and_audit_log() {
    // Somewhere for the calls to arrive.
    let (sender, mut calls) =
        tokio::sync::mpsc::unbounded_channel::<(axum::http::HeaderMap, String)>();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}/hook", listener.local_addr().unwrap());
    let refuse = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let refusing = refuse.clone();
    let receive = move |headers: axum::http::HeaderMap, body: String| async move {
        sender.send((headers, body)).unwrap();
        if refusing.load(std::sync::atomic::Ordering::Relaxed) {
            StatusCode::BAD_GATEWAY
        } else {
            StatusCode::OK
        }
    };
    let router = axum::Router::new().route("/hook", axum::routing::post(receive));
    tokio::spawn(axum::serve(listener, router).into_future());

    with_config(
        |config| config.private_hooks = true,
        |guest| async move {
            let ada = ada_with_project(&guest).await;
            let bob = guest.sign_up("Bob").await;
            ada.bring_in(&bob, "acme", "member").await;
            let base = "/orgs/acme/projects/WEB";
            let hooks = format!("{base}/hooks");
            ada.post(
                &format!("{base}/members"),
                json!({ "user_id": bob.id().await, "role": "member" }),
            )
            .await;
            let new = json!({ "url": address, "events": ["item"] });
            assert_eq!(bob.post(&hooks, new.clone()).await.0, StatusCode::FORBIDDEN);
            for wrong in [
                json!({ "url": "nonsense", "events": ["item"] }),
                json!({ "url": address, "events": [] }),
                json!({ "url": address, "events": ["x"] }),
            ] {
                assert_eq!(ada.post(&hooks, wrong).await.0, StatusCode::BAD_REQUEST);
            }
            let (status, hook) = ada.post(&hooks, new).await;
            assert_eq!(status, StatusCode::CREATED, "{hook}");
            tokio::spawn(hooks::listen(guest.state.clone()));
            // Gives the listener time to connect to the database's news.
            tokio::time::sleep(Duration::from_millis(500)).await;

            ada.item(json!({ "type": "task", "title": "T" })).await;
            ada.post(
                &format!("{base}/sprints"),
                json!({ "name": "S", "start": "2030-01-01", "end": "2030-01-02" }),
            )
            .await;
            let deliver = async || {
                for _ in 0..100 {
                    if hooks::deliver_next(&guest.state).await.unwrap() {
                        return;
                    }
                    tokio::time::sleep(Duration::from_millis(30)).await;
                }
                panic!("nothing to deliver");
            };
            deliver().await;
            let (headers, body) = calls.recv().await.unwrap();
            let sent: Value = serde_json::from_str(&body).unwrap();
            assert_eq!(
                (&sent["event"], &sent["number"], &sent["project"]),
                (&json!("item"), &json!(1), &json!("WEB"))
            );
            // Signed, so the receiver can tell that it is genuine.
            use hmac::Mac;
            let mut mac = hmac::Hmac::<sha2::Sha256>::new_from_slice(
                hook["secret"].as_str().unwrap().as_bytes(),
            )
            .unwrap();
            mac.update(body.as_bytes());
            let signature = format!("sha256={}", hex::encode(mac.finalize().into_bytes()));
            assert_eq!(headers["x-slipway-signature"], signature);

            // What fails is tried again later, or at once when someone asks.
            refuse.store(true, std::sync::atomic::Ordering::Relaxed);
            let one = format!("{hooks}/{}", hook["id"].as_str().unwrap());
            ada.post(&format!("{one}/ping"), json!({})).await;
            deliver().await;
            calls.recv().await.unwrap();
            assert!(!hooks::deliver_next(&guest.state).await.unwrap());
            let (_, seen) = ada.get(&hooks).await;
            let last = &seen[0]["deliveries"][0];
            assert_eq!(
                (&last["status"], &last["answer"]),
                (&json!("waiting"), &json!("502 Bad Gateway"))
            );
            assert_eq!(seen[0]["deliveries"][1]["status"], "sent");
            refuse.store(false, std::sync::atomic::Ordering::Relaxed);
            let again = format!("{one}/deliveries/{}/again", last["id"].as_str().unwrap());
            assert_eq!(ada.post(&again, json!({})).await.0, StatusCode::ACCEPTED);
            deliver().await;
            assert_eq!(
                ada.get(&hooks).await.1[0]["deliveries"][0]["status"],
                "sent"
            );
            assert!(!seen.to_string().contains(hook["secret"].as_str().unwrap()));

            // The audit log has all of it, for admins only.
            ada.delete(&one).await;
            assert_eq!(bob.get("/orgs/acme/audit").await.0, StatusCode::FORBIDDEN);
            let log = ada.page("/orgs/acme/audit").await;
            let actions: Vec<_> = log.iter().map(|e| e["action"].as_str().unwrap()).collect();
            assert_eq!(
                actions,
                [
                    "hook.removed",
                    "hook.added",
                    "project.access",
                    "member.joined",
                    "member.invited",
                    "project.created"
                ]
            );
            assert_eq!(log[2]["target"], "Bob in WEB as member");
        },
    )
    .await;
}

#[tokio::test]
async fn webhooks_stay_out_of_the_servers_own_network() {
    with_app(|guest| async move {
        let ada = ada_with_project(&guest).await;
        let hooks = "/orgs/acme/projects/WEB/hooks";
        for url in [
            "http://127.0.0.1:27017/",
            "http://169.254.169.254/latest",
            "http://[::1]/",
            "http://localhost/",
        ] {
            assert_eq!(
                ada.post(hooks, json!({ "url": url, "events": ["item"] }))
                    .await
                    .0,
                StatusCode::BAD_REQUEST,
                "{url}"
            );
        }
        // A name that leads there is only found out when it is called.
        let named = json!({ "url": "http://localhost./", "events": ["item"] });
        let (status, hook) = ada.post(hooks, named).await;
        assert_eq!(status, StatusCode::CREATED, "{hook}");
        ada.post(
            &format!("{hooks}/{}/ping", hook["id"].as_str().unwrap()),
            json!({}),
        )
        .await;
        assert!(hooks::deliver_next(&guest.state).await.unwrap());
        let answer = ada.get(hooks).await.1[0]["deliveries"][0]["answer"].to_string();
        assert!(answer.contains("not on the internet"), "{answer}");
    })
    .await;
}

#[tokio::test]
async fn importing_items() {
    with_app(|guest| async move {
        let ada = ada_with_project(&guest).await;
        let bob = guest.sign_up("Bob").await;
        ada.bring_in(&bob, "acme", "member").await;
        let base = "/orgs/acme/projects/WEB";
        let bob_id = bob.id().await;
        ada.post(&format!("{base}/members"), json!({ "user_id": bob_id, "role": "member" })).await;
        let import = format!("{base}/items/batch");
        let item = |source: &str, change: Value| {
            let mut item = json!({ "source": source, "type": "story", "title": source, "state": "todo" });
            item.as_object_mut().unwrap().extend(change.as_object().unwrap().clone());
            item
        };
        let first = json!({ "quiet": true, "items": [item("jira:A-1", json!({
            "type": "epic", "state": "done", "created_at": "2024-03-01T10:00:00Z", "assignee_id": bob_id, "points": 5, "tags": ["old"],
            "comments": [{ "author": "Kim", "at": "2024-03-02T10:00:00Z", "body": "Hi" }, { "author": "", "body": " " }],
        }))] });
        assert_eq!(bob.post(&import, first.clone()).await.0, StatusCode::BAD_REQUEST);
        let (status, done) = ada.post(&import, first).await;
        assert_eq!((status, &done), (StatusCode::OK, &json!([{ "number": 1, "outcome": "created", "changes": [] }])));
        let (_, epic) = ada.get(&format!("{base}/items/1")).await;
        assert_eq!((&epic["state"], &epic["created_at"]), (&json!("done"), &json!("2024-03-01T10:00:00Z")));
        let comments = ada.page(&format!("{base}/items/1/comments")).await;
        assert_eq!((comments.len(), &comments[0]["author_name"]), (1, &json!("Kim")));
        // Nobody is flooded with news about old work.
        assert_eq!(bob.unread().await, Vec::<String>::new());

        // One mistake, and nothing of the batch is kept.
        for wrong in [json!({ "state": "nope" }), json!({ "title": "" }), json!({ "parent": 99 }), json!({ "type": "epic", "parent": 1 })] {
            let batch = json!({ "items": [item("jira:A-2", json!({})), item("jira:A-3", wrong)] });
            let (status, error) = ada.post(&import, batch).await;
            assert_eq!(status, StatusCode::BAD_REQUEST);
            assert!(error["error"].as_str().unwrap().starts_with("jira:A-3: "), "{error}");
        }
        assert_eq!(ada.page(&format!("{base}/items")).await.len(), 1);
        // Doing it again brings only what is missing.
        let batch = json!({ "items": [item("jira:A-1", json!({ "title": "Changed" })), item("jira:A-2", json!({ "parent": 1 })), item("jira:A-2", json!({}))] });
        let (_, done) = ada.post(&import, batch).await;
        let outcomes: Vec<_> = done.as_array().unwrap().iter().map(|d| (d["outcome"].as_str().unwrap(), d["number"].as_i64().unwrap())).collect();
        assert_eq!(outcomes, [("known", 1), ("created", 2), ("known", 2)]);
        assert_eq!(ada.get(&format!("{base}/items/1")).await.1["title"], "jira:A-1");
        assert_eq!(ada.page(&format!("{base}/items?parent=1")).await.len(), 1);
        // Unless it is asked to bring the ones that are here up to date.
        let batch = json!({ "update_known": true, "items": [{ "source": "jira:A-1", "title": "Changed" }] });
        assert_eq!(ada.post(&import, batch).await.1[0]["outcome"], "changed");
        assert_eq!(ada.get(&format!("{base}/items/1")).await.1["title"], "Changed");
    })
    .await;
}

#[tokio::test]
async fn people_have_positions() {
    with_app(|guest| async move {
        let ada = ada_with_project(&guest).await;
        let (bob, cat) = (guest.sign_up("Bob").await, guest.sign_up("Cat").await);
        ada.bring_in(&cat, "acme", "member").await;
        // It can come with the invitation.
        let body = json!({ "email": "bob@example.com", "role": "member", "position": " DevOps " });
        let (_, invitation) = ada.post("/orgs/acme/invitations", body).await;
        assert_eq!(
            ada.get("/orgs/acme/invitations").await.1[0]["position"],
            "DevOps"
        );
        let accept = format!(
            "/invitations/{}/accept",
            invitation["token"].as_str().unwrap()
        );
        assert_eq!(bob.post(&accept, json!({})).await.0, StatusCode::OK);
        let position = async |name: &str| {
            let (_, org) = ada.get("/orgs/acme").await;
            let member = org["members"]
                .as_array()
                .unwrap()
                .iter()
                .find(|m| m["name"] == name)
                .unwrap()
                .clone();
            member["position"].as_str().unwrap().to_owned()
        };
        assert_eq!(position("Bob").await, "DevOps");
        assert_eq!(position("Ada").await, "");

        // People say what they are themselves, and admins for everyone.
        let at = |id: &str| format!("/orgs/acme/members/{id}");
        let (bobs, cats) = (at(&bob.id().await), at(&cat.id().await));
        assert_eq!(
            bob.patch(&bobs, json!({ "position": "Developer" })).await.0,
            StatusCode::OK
        );
        assert_eq!(
            bob.patch(&cats, json!({ "position": "Intern" })).await.0,
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            bob.patch(&bobs, json!({ "role": "admin", "position": "Boss" }))
                .await
                .0,
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            ada.patch(&cats, json!({ "position": "Tester" })).await.0,
            StatusCode::OK
        );
        assert_eq!(
            ada.patch(&cats, json!({ "position": "x".repeat(61) }))
                .await
                .0,
            StatusCode::BAD_REQUEST
        );
        // A new role leaves it alone, and emptying it works more than once.
        assert_eq!(
            ada.patch(&cats, json!({ "role": "admin" })).await.0,
            StatusCode::OK
        );
        assert_eq!(
            (position("Bob").await, position("Cat").await),
            ("Developer".into(), "Tester".into())
        );
        for _ in 0..2 {
            assert_eq!(
                cat.patch(&cats, json!({ "position": "" })).await.0,
                StatusCode::OK
            );
        }
        assert_eq!(position("Cat").await, "");
        ada.post(
            "/orgs/acme/projects/WEB/members",
            json!({ "user_id": bob.id().await, "role": "member" }),
        )
        .await;
        let (_, project) = bob.get("/orgs/acme/projects/WEB").await;
        assert_eq!(project["members"][1]["position"], "Developer");
        assert_eq!(
            ada.table("/orgs/acme/members/export").await.1[1][..3],
            ["Bob", "bob@example.com", "Developer"]
        );
    })
    .await;
}

#[tokio::test]
async fn many_items_at_once() {
    with_app(|guest| async move {
        let ada = ada_with_project(&guest).await;
        let (bob, viewer) = (guest.sign_up("Bob").await, guest.sign_up("Vic").await);
        ada.bring_in(&bob, "acme", "member").await;
        ada.bring_in(&viewer, "acme", "member").await;
        let base = "/orgs/acme/projects/WEB";
        let bob_id = bob.id().await;
        ada.post(&format!("{base}/members"), json!({ "user_id": bob_id, "role": "member" })).await;
        ada.post(&format!("{base}/members"), json!({ "user_id": viewer.id().await, "role": "viewer" })).await;
        let batch = format!("{base}/items/batch");
        let outcomes = |done: &Value| -> Vec<String> {
            done.as_array().unwrap().iter().map(|d| d["outcome"].as_str().unwrap().to_owned()).collect()
        };

        // A preview says what is wrong with each, and leaves everything as it was.
        let tree = json!([
            { "type": "epic", "title": "Pay" },
            { "type": "story", "title": "By card", "parent_at": 0, "assignee_id": bob_id },
            { "type": "task", "title": "Form", "parent_at": 1 },
        ]);
        assert_eq!(viewer.post(&batch, json!({ "items": tree })).await.0, StatusCode::FORBIDDEN);
        let (_, seen) = bob.post(&batch, json!({ "preview": true, "items": tree })).await;
        assert_eq!(outcomes(&seen), ["created"; 3]);
        assert_eq!((&seen[0]["number"], ada.order("").await.len()), (&Value::Null, 0));

        // The tree is made as it is described, with numbers in order and none wasted.
        let (status, done) = ada.post(&batch, json!({ "items": tree })).await;
        assert_eq!(status, StatusCode::OK, "{done}");
        let numbers: Vec<i64> = done.as_array().unwrap().iter().map(|d| d["number"].as_i64().unwrap()).collect();
        assert_eq!((numbers, ada.order("").await), (vec![1, 2, 3], vec![1, 2, 3]));
        assert_eq!(ada.get(&format!("{base}/items/3")).await.1["parent"], 2);
        assert_eq!(bob.unread().await, ["assigned 2"]);

        // Changing: only what is different counts, and it goes into the history.
        let change = json!([
            { "number": 1, "title": "Pay", "points": null },
            { "number": 2, "state": "done", "tags": ["Web"], "parent": 1 },
            { "number": 99, "title": "x" },
            { "number": 3, "priority": 9, "label": "Row 5" },
            { "number": 3, "title": "Twice" },
            { "type": "task", "title": "Lost", "parent_at": 2 },
        ]);
        let (_, seen) = bob.post(&batch, json!({ "preview": true, "items": change })).await;
        assert_eq!(outcomes(&seen), ["same", "changed", "wrong", "wrong", "wrong", "wrong"]);
        assert_eq!(seen[1]["changes"], json!([
            { "field": "state", "from": "To do", "to": "Done" }, { "field": "tags", "from": null, "to": "web" },
        ]));
        let (status, error) = bob.post(&batch, json!({ "items": change })).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(error["error"].as_str().unwrap().contains("Row 5: Priority must be from 1 to 4."), "{error}");
        assert_eq!(ada.get(&format!("{base}/items/2")).await.1["state"], "todo");
        let quiet = json!({ "quiet": true, "items": [change[0], change[1]] });
        assert_eq!(outcomes(&bob.post(&batch, quiet).await.1), ["same", "changed"]);
        let (_, item) = ada.get(&format!("{base}/items/2")).await;
        assert_eq!((&item["state"], &item["rev"], &item["tags"]), (&json!("done"), &json!(2), &json!(["web"])));
        assert_eq!(ada.get(&format!("{base}/items/1")).await.1["rev"], 1);
        assert_eq!(ada.page(&format!("{base}/items/2/activity")).await.len(), 2);
        assert_eq!(ada.unread().await, Vec::<String>::new());
        let (_, log) = ada.get("/orgs/acme/audit").await;
        assert_eq!((&log["items"][0]["action"], &log["items"][0]["target"]), (&json!("project.imported"), &json!("1 changed in WEB")));

        // Together these would put a story under a task, whichever comes first.
        for order in [[0, 1], [1, 0]] {
            let both = json!([{ "number": 1, "type": "task" }, { "type": "story", "title": "New", "parent": 1 }]);
            let items: Vec<&Value> = order.iter().map(|at| &both[*at]).collect();
            let (status, error) = ada.post(&batch, json!({ "items": items })).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{error}");
        }
        let swap = json!([{ "number": 2, "type": "epic", "parent": null }, { "number": 1, "type": "feature", "parent": 2 }]);
        let (status, done) = ada.post(&batch, json!({ "items": swap })).await;
        assert_eq!(status, StatusCode::OK, "{done}");
        // An old version is not written over.
        let stale = json!({ "items": [{ "number": 1, "rev": 1, "title": "Old" }] });
        assert_eq!(ada.post(&batch, stale).await.0, StatusCode::BAD_REQUEST);
        let old = json!({ "items": [{ "type": "bug", "title": "Old", "created_at": "2020-01-01T00:00:00Z" }] });
        assert_eq!(bob.post(&batch, old).await.0, StatusCode::BAD_REQUEST);
    })
    .await;
}

impl Client {
    /// A download, with its name and its bytes. Asks as browsers do, which can have answers
    /// compressed.
    async fn save(&self, path: &str) -> (String, Vec<u8>) {
        let request = Request::get(format!("/api{path}"))
            .header(header::COOKIE, self.cookie.clone().unwrap_or_default())
            .header(header::ACCEPT_ENCODING, "gzip");
        let response = tower_http::decompression::DecompressionLayer::new()
            .layer(self.app.clone())
            .oneshot(request.body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK, "{path}");
        let name = response.headers()[header::CONTENT_DISPOSITION]
            .to_str()
            .unwrap()
            .to_owned();
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        (name, bytes.to_vec())
    }

    async fn table(&self, path: &str) -> (Vec<String>, Vec<Vec<String>>) {
        let text = String::from_utf8(self.save(path).await.1).unwrap();
        slipway::sheet::read(&text).unwrap()
    }
}

#[tokio::test]
async fn work_can_be_taken_out_again() {
    with_app(|guest| async move {
        let ada = ada_with_project(&guest).await;
        let base = "/orgs/acme/projects/WEB";
        let ada_id = ada.id().await;
        let fields = json!({ "rev": 1, "fields": [
            { "id": "", "name": "Customer", "kind": "text" }, { "id": "", "name": "Title", "kind": "number" },
            { "id": "", "name": "Size", "kind": "choice", "options": [{ "id": "", "name": "Large" }] },
        ] });
        let (status, project) = ada.send(Method::PUT, &format!("{base}/fields"), Some(fields)).await;
        assert_eq!(status, StatusCode::OK, "{project}");
        let field = |at: usize| project["fields"][at]["id"].as_str().unwrap().to_owned();
        let size = project["fields"][2]["options"][0]["id"].clone();
        let sprint = json!({ "name": "S1", "start": "2026-01-01", "end": "2026-01-14", "goal": "Go" });
        let (_, sprint) = ada.post(&format!("{base}/sprints"), sprint).await;
        let epic = ada.item(json!({ "type": "epic", "title": "=HYPERLINK(\"x\")" })).await;
        let story = ada.item(json!({
            "type": "story", "title": "A, \"b\"", "description": "- one\n- two", "parent": epic, "points": 2.5, "tags": ["x", "y"],
            "assignee_id": ada_id, "sprint_id": sprint["id"], "fields": { field(0): "Acme", field(1): -4, field(2): size },
        })).await;

        let (name, bytes) = ada.save(&format!("{base}/items/export")).await;
        assert!(name.starts_with("attachment;") && name.contains("WEB%20items%20"), "{name}");
        // Excel needs the mark, and must not run what somebody typed.
        assert!(bytes.starts_with("\u{feff}Key,Type,Title".as_bytes()));
        assert!(String::from_utf8_lossy(&bytes).contains("\"'=HYPERLINK"));
        let (head, rows) = ada.table(&format!("{base}/items/export")).await;
        assert_eq!(head[10..15], ["Customer", "Title (own field)", "Size", "Description", "Created (UTC)"]);
        assert_eq!(rows[0][..3], ["WEB-1", "Epic", "=HYPERLINK(\"x\")"]);
        assert_eq!(rows[1][..14], [
            "WEB-2", "Story", "A, \"b\"", "To do", "3", "2.5", "Ada <ada@example.com>", "S1", "WEB-1", "x; y", "Acme", "-4", "Large", "- one\n- two",
        ]);
        assert_eq!(ada.table(&format!("{base}/items/export?type=epic")).await.1.len(), 1);
        let query = json!({
            "definition": { "conditions": [{ "field": "points", "test": "min", "values": [1] }], "sort": { "field": "title" } },
            "today": "2026-01-02",
        });
        let found = ada.raw_json(&format!("{base}/search/export"), &query).await;
        assert_eq!(slipway::sheet::read(&found).unwrap().1.len(), 1);

        assert_eq!(ada.table(&format!("{base}/sprints/export")).await.1, [["S1", "2026-01-01", "2026-01-14", "Go", "1", "0", "2.5", "0"]]);
        assert_eq!(ada.table("/orgs/acme/members/export").await.1, [["Ada", "ada@example.com", "", "Owner", "All (admin)"]]);

        // Test cases: a line for each step, and back in through a batch.
        let steps = json!([{ "action": "Open", "expected": "It opens" }, { "action": "Close", "expected": "" }]);
        let cases = json!([{ "title": "Door", "area": "House", "steps": steps, "items": [story] }, { "title": "Bell" }]);
        let batch = format!("{base}/tests/batch");
        let (_, seen) = ada.post(&batch, json!({ "preview": true, "cases": cases })).await;
        assert_eq!((&seen[0]["outcome"], &seen[0]["number"]), (&json!("created"), &Value::Null));
        let (_, done) = ada.post(&batch, json!({ "cases": cases })).await;
        assert_eq!((&done[0]["number"], &done[1]["number"]), (&json!(1), &json!(2)));
        let change = json!({ "cases": [{ "number": 1, "title": "Front door" }, { "number": 2, "title": "Bell" }] });
        let (_, done) = ada.post(&batch, change).await;
        assert_eq!((&done[0]["outcome"], &done[1]["outcome"]), (&json!("changed"), &json!("same")));
        for wrong in [json!([{ "number": 9, "title": "x" }]), json!([{ "area": "x" }]), json!([{ "number": 1 }, { "number": 1 }])] {
            assert_eq!(ada.post(&batch, json!({ "cases": wrong })).await.0, StatusCode::BAD_REQUEST);
        }
        let (_, rows) = ada.table(&format!("{base}/tests/export")).await;
        assert_eq!(rows, [
            ["1", "Front door", "House", "WEB-2", "1", "Open", "It opens"], ["", "", "", "", "2", "Close", ""], ["2", "Bell", "", "", "", "", ""],
        ]);
        let (_, run) = ada.post(&format!("{base}/test-runs"), json!({ "name": "Release: 1" })).await;
        let result = format!("{base}/test-runs/1/results/{}", run["results"][0]["case_id"].as_str().unwrap());
        ada.send(Method::PUT, &result, Some(json!({ "outcome": "failed", "note": "Stuck", "bug": story }))).await;
        let (_, rows) = ada.table(&format!("{base}/test-runs/1/export")).await;
        assert!(rows.iter().any(|row| row[3..7] == ["Failed", "Stuck", "WEB-2", "Ada"]), "{rows:?}");

        // Everything in one file, with pages in folders and attached files as they were.
        let (_, home) = ada.post(&format!("{base}/pages"), json!({ "title": "How/to", "body": "Hi" })).await;
        ada.post(&format!("{base}/pages"), json!({ "title": "Steps", "body": "1. Go", "parent": home["id"] })).await;
        ada.post(&format!("{base}/items/{story}/comments"), json!({ "body": "Nice" })).await;
        let picture: Vec<u8> = (0..700_000_u32).map(|n| (n % 251) as u8).collect();
        ada.attach(story, "a.bin", &picture).await;
        ada.attach(story, "a.bin", b"other").await;
        let (name, bytes) = ada.save(&format!("{base}/export")).await;
        assert!(name.contains("WEB%20") && name.ends_with(".zip"), "{name}");
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
        let names: Vec<String> = zip.file_names().map(|name| name.unwrap().into_owned()).collect();
        assert_eq!(names, [
            "items.csv", "comments.csv", "sprints.csv", "test cases.csv", "test runs/1 Release- 1.csv", "docs/How-to.md", "docs/How-to/Steps.md",
            "files/WEB-2/a.bin", "files/WEB-2/(2) a.bin",
        ]);
        let mut contents = |name: &str| {
            let mut bytes = Vec::new();
            std::io::Read::read_to_end(&mut zip.by_name(name).unwrap(), &mut bytes).unwrap();
            bytes
        };
        assert_eq!(contents("docs/How-to.md"), b"---\ntitle: \"How/to\"\n---\n\nHi");
        assert_eq!(contents("docs/How-to/Steps.md"), b"1. Go");
        assert_eq!(contents("files/WEB-2/a.bin"), picture);
        assert!(String::from_utf8(contents("comments.csv")).unwrap().contains("WEB-2,Ada,"));
        let (_, rows) = ada.table("/orgs/acme/audit/export").await;
        assert_eq!(rows[0][1..], ["Ada", "project.exported", "WEB"]);

        // Members can take out what they see, but not everything at once.
        let bob = guest.sign_up("Bob").await;
        ada.bring_in(&bob, "acme", "member").await;
        ada.post(&format!("{base}/members"), json!({ "user_id": bob.id().await, "role": "viewer" })).await;
        assert_eq!(bob.table(&format!("{base}/items/export")).await.1.len(), 2);
        assert_eq!(bob.get(&format!("{base}/export")).await.0, StatusCode::FORBIDDEN);
        assert_eq!(bob.get("/orgs/acme/members/export").await.0, StatusCode::FORBIDDEN);
    })
    .await;
}

#[tokio::test]
async fn nobody_can_take_up_the_whole_server() {
    with_config(
        |config| config.rate_limit = 5,
        |guest| async move {
            let (ada, bob) = (guest.sign_up("Ada").await, guest.sign_up("Bob").await);
            for _ in 0..5 {
                assert_eq!(ada.get("/me").await.0, StatusCode::OK);
            }
            assert_eq!(ada.get("/me").await.0, StatusCode::TOO_MANY_REQUESTS);
            assert_eq!(bob.get("/me").await.0, StatusCode::OK);
        },
    )
    .await;
}
