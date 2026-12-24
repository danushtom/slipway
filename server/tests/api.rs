//! End-to-end API tests. They need a local MongoDB replica set. Each test gets a database
//! of its own, named `slipway_test_…`, which is dropped afterwards.

use std::future::Future;

use axum::{
    Router,
    body::Body,
    http::{Method, Request, StatusCode, header},
};
use http_body_util::BodyExt;
use mongodb::bson::oid::ObjectId;
use serde_json::{Value, json};
use slipway::{app, config::Config, db::Db, live::Hub};
use std::{sync::Arc, time::Duration};
use tower::ServiceExt;

const PASSWORD: &str = "correct horse battery";

#[derive(Clone)]
struct Client {
    app: Router,
    db: Db,
    hub: Arc<Hub>,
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
    let config = Config {
        mongo_uri: std::env::var("SLIPWAY_MONGO_URI")
            .unwrap_or_else(|_| "mongodb://127.0.0.1:27017".into()),
        db_name: format!("slipway_test_{}", ObjectId::new().to_hex()),
        addr: String::new(),
        web_dir: "does-not-exist".into(),
        plan_changes: true,
        secure_cookie: false,
    };
    let db = Db::connect(&config.mongo_uri, &config.db_name)
        .await
        .expect("MongoDB is running");
    let hub = Arc::<Hub>::default();
    let client = Client {
        app: app(db.clone(), &config, hub.clone()),
        db: db.clone(),
        hub,
        cookie: None,
    };
    // Run in a task so the database is dropped even when an assertion fails.
    let result = tokio::spawn(test(client)).await;
    db.drop_database().await.unwrap();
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
                { "field": "state", "from": "todo", "to": "doing" },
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
        assert_eq!(page["items"][1]["detail"], "done");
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
