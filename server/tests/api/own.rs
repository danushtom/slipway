//! What the law gives people a right to: knowing who runs the server and on what terms,
//! taking their data with them, and being forgotten. Also what keeps strangers out after a
//! new password, and out of other people's mailboxes.

use slipway::legal::{self, Legal, Operator};

use super::*;

fn operator() -> Operator {
    Operator {
        name: "Example Tools Ltd".into(),
        address: "1 Quay Street, Porttown".into(),
        email: "hello@example.com".into(),
        country: "Portland".into(),
        backups: "14".into(),
        date: "2026-12-25".into(),
        ..Operator::default()
    }
}

async fn eventually<F, Fut>(what: &str, check: F)
where
    F: Fn() -> Fut,
    Fut: Future<Output = bool>,
{
    // Long, as this computer may be busy with all the other tests.
    for _ in 0..1500 {
        if check().await {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("never happened: {what}");
}

#[tokio::test]
async fn terms_are_shown_and_agreed_to() {
    with_config(
        |config| {
            config.operator = Some(operator());
            config.smtp_url = Some("test:".into());
        },
        |guest| async move {
            let (_, settings) = guest.get("/settings").await;
            assert_eq!(settings["legal"]["name"], "Example Tools Ltd");
            assert_eq!(settings["legal"]["date"], "2026-12-25");
            // Anyone can read them, and every blank is filled in.
            let (status, texts) = guest.get("/legal").await;
            assert_eq!(status, StatusCode::OK);
            for name in ["terms", "privacy", "processing"] {
                let text = texts[name].as_str().unwrap();
                assert!(text.contains("Example Tools Ltd"), "{name}");
                assert!(!text.contains("{{") && !text.contains("}}"), "{name}");
                assert!(!text.contains("\n?"), "{name}");
            }
            let privacy = texts["privacy"].as_str().unwrap();
            assert!(privacy.contains("Links for signing in, invitations"));
            assert!(!privacy.contains("there is a second one"));

            let with = |agreed: Value| json!({ "name": "Ada", "email": "ada@example.com", "password": PASSWORD, "agreed": agreed });
            for wrong in [Value::Null, json!("2020-01-01")] {
                let (status, answer) = guest.post("/auth/signup", with(wrong)).await;
                assert_eq!(status, StatusCode::BAD_REQUEST, "{answer}");
            }
            let (status, ada) = guest.post("/auth/signup", with(json!("2026-12-25"))).await;
            assert_eq!((status, &ada["agreed"]), (StatusCode::CREATED, &json!("2026-12-25")));
            let stored = guest.db.users().find_one(doc! {}).await.unwrap().unwrap();
            let yes = stored.agreed.unwrap();

            // The text itself is kept, once per version, to show later what it said.
            let legal = guest.state.legal.clone().unwrap();
            for _ in 0..2 {
                legal.keep(&guest.db).await.unwrap();
            }
            let texts = guest.db.legal_texts();
            assert_eq!(texts.count_documents(doc! {}).await.unwrap(), 1);
            assert!(texts.find_one(doc! { "_id": &yes.text }).await.unwrap().is_some());
        },
    )
    .await;
}

#[tokio::test]
async fn new_terms_ask_again() {
    with_config(
        |config| config.operator = Some(operator()),
        |guest| async move {
            // As someone from before, or from single sign-on.
            let ada = guest.db.clone();
            let body = json!({ "name": "Ada", "email": "ada@example.com", "password": PASSWORD, "agreed": "2026-12-25" });
            let request = Request::post("/api/auth/signup")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(body.to_string()))
                .unwrap();
            let response = guest.app.clone().oneshot(request).await.unwrap();
            let cookie = response.headers()[header::SET_COOKIE].to_str().unwrap();
            let cookie = cookie.split(';').next().map(str::to_owned);
            let me = Client { cookie, ..guest.clone() };
            ada.users()
                .update_one(doc! {}, doc! { "$unset": { "agreed": 1 } })
                .await
                .unwrap();
            assert_eq!(me.get("/me").await.1["agreed"], Value::Null);
            let (status, _) = me.post("/me/agree", json!({ "date": "1999-01-01" })).await;
            assert_eq!(status, StatusCode::BAD_REQUEST);
            let (status, _) = me.post("/me/agree", json!({ "date": "2026-12-25" })).await;
            assert_eq!(status, StatusCode::NO_CONTENT);
            assert_eq!(me.get("/me").await.1["agreed"], "2026-12-25");
        },
    )
    .await;
}

#[test]
fn public_servers_have_to_say_who_runs_them() {
    let config = |url: &str, open: bool, operator: Option<Operator>| Config {
        mongo_uri: String::new(),
        db_name: String::new(),
        addr: String::new(),
        web_dir: "".into(),
        data_dir: "".into(),
        base_url: url.into(),
        smtp_url: None,
        mail_from: String::new(),
        open_sign_up: open,
        passwords: true,
        sso: None,
        rate_limit: 1,
        private_hooks: false,
        secret_key: None,
        behind_proxy: true,
        secure_cookie: true,
        plan_changes: false,
        operator,
        ai: None,
    };
    let public = "https://slipway.example.com";
    assert!(legal::check(&config(public, true, None)).is_err());
    assert!(legal::check(&config(public, false, None)).is_ok());
    assert!(legal::check(&config(public, true, Some(operator()))).is_ok());
    assert!(legal::check(&config("http://127.0.0.1:4000", true, None)).is_ok());
    // Half of it is not enough.
    let half = Operator {
        address: String::new(),
        country: " ".into(),
        ..operator()
    };
    let error = Legal::new(&config(public, true, Some(half))).unwrap_err();
    assert_eq!(
        error,
        "Also set SLIPWAY_LEGAL_ADDRESS, SLIPWAY_LEGAL_COUNTRY."
    );
}

#[tokio::test]
async fn accounts_can_be_deleted() {
    with_app(|guest| async move {
        let ada = ada_with_project(&guest).await;
        let bob = guest.sign_up("Bob").await;
        ada.bring_in(&bob, "acme", "member").await;
        let bob_id = bob.id().await;
        ada.post(
            "/orgs/acme/projects/WEB/members",
            json!({ "user_id": bob_id, "role": "member" }),
        )
        .await;
        let number = ada.item(json!({ "type": "task", "title": "Paint" })).await;
        ada.edit(number, json!({ "assignee_id": bob_id })).await;
        let comments = format!("/orgs/acme/projects/WEB/items/{number}/comments");
        bob.post(&comments, json!({ "body": "On it" })).await;
        bob.attach(number, "plan.txt", b"plan").await;
        bob.post(
            "/orgs/acme/projects/WEB/pages",
            json!({ "title": "Colours", "body": "Teal" }),
        )
        .await;
        // A place of his own, which nobody else could ever open again.
        bob.create_org("solo").await;
        bob.create_project("solo", "own").await;
        let (_, token) = bob
            .post("/me/tokens", json!({ "name": "Git", "can_write": true }))
            .await;
        let token = token["token"].as_str().unwrap().to_owned();
        let with_token = |token: String| {
            let request = Request::get("/api/me")
                .header(header::AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())
                .unwrap();
            guest.app.clone().oneshot(request)
        };
        assert_eq!(with_token(token.clone()).await.unwrap().status(), 200);

        // Others still need Ada.
        let (_, leaving) = ada.get("/me/leaving").await;
        assert_eq!(leaving, json!({ "deleted": [], "stuck": ["acme"] }));
        let goodbye = |email: &str, password: &str| json!({ "email": email, "password": password });
        let (status, answer) = ada
            .post("/me/delete", goodbye("ada@example.com", PASSWORD))
            .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(
            answer["error"].as_str().unwrap().contains("acme"),
            "{answer}"
        );

        let (_, leaving) = bob.get("/me/leaving").await;
        assert_eq!(leaving, json!({ "deleted": ["solo"], "stuck": [] }));
        for (email, password) in [
            ("bob@example.com", "not this"),
            ("ada@example.com", PASSWORD),
        ] {
            let (status, _) = bob.post("/me/delete", goodbye(email, password)).await;
            assert_eq!(status, StatusCode::BAD_REQUEST);
        }
        let (status, _) = bob
            .post("/me/delete", goodbye("Bob@example.com", PASSWORD))
            .await;
        assert_eq!(status, StatusCode::NO_CONTENT);

        // No way in is left.
        assert_eq!(bob.get("/me").await.0, StatusCode::UNAUTHORIZED);
        assert_eq!(with_token(token).await.unwrap().status(), 401);
        let (status, _) = guest
            .post("/auth/login", goodbye("bob@example.com", PASSWORD))
            .await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);

        // His work is still there for the others, but his name is not.
        let item = format!("/orgs/acme/projects/WEB/items/{number}");
        assert_eq!(ada.get(&item).await.1["assignee_id"], Value::Null);
        eventually("the name is gone", || async {
            guest.db.partings().count_documents(doc! {}).await.unwrap() == 0
        })
        .await;
        let everything = [
            comments,
            format!("{item}/activity"),
            format!("{item}/attachments"),
            "/orgs/acme/projects/WEB/pages".into(),
            "/orgs/acme".into(),
            "/orgs/acme/projects/WEB".into(),
        ];
        let mut seen = String::new();
        for path in &everything {
            let (status, answer) = ada.get(path).await;
            assert_eq!(status, StatusCode::OK, "{path}");
            seen.push_str(&answer.to_string());
        }
        assert!(
            seen.contains("On it") && seen.contains("plan.txt"),
            "{seen}"
        );
        assert!(seen.contains("Deleted account"));
        assert!(!seen.contains("Bob"), "{seen}");
        // What was his alone is gone, and its address is free.
        let projects = guest.db.projects();
        assert_eq!(
            projects
                .count_documents(doc! { "key": "OWN" })
                .await
                .unwrap(),
            0
        );
        ada.create_org("solo").await;

        // Someone new with the same address starts with nothing.
        let again = guest.sign_up("Bob").await;
        assert_eq!(again.get("/orgs").await.1, json!([]));
    })
    .await;
}

#[tokio::test]
async fn people_can_take_their_data_with_them() {
    with_app(|guest| async move {
        let ada = ada_with_project(&guest).await;
        let bob = guest.sign_up("Bob").await;
        ada.bring_in(&bob, "acme", "member").await;
        let bob_id = bob.id().await;
        ada.post(
            "/orgs/acme/projects/WEB/members",
            json!({ "user_id": bob_id, "role": "member" }),
        )
        .await;
        let number = ada.item(json!({ "type": "task", "title": "Paint" })).await;
        let comments = format!("/orgs/acme/projects/WEB/items/{number}/comments");
        ada.post(&comments, json!({ "body": "Adas own words" }))
            .await;
        bob.post(&comments, json!({ "body": "=Bobs words, really" }))
            .await;
        bob.attach(number, "plan.txt", b"the plan").await;

        let copy = async || {
            let response = bob.raw(Method::GET, "/me/export", vec![]).await;
            assert_eq!(response.status(), StatusCode::OK);
            let bytes = response.into_body().collect().await.unwrap().to_bytes();
            let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes.to_vec())).unwrap();
            let mut files = std::collections::BTreeMap::new();
            for at in 0..zip.len() {
                let mut file = zip.by_index(at).unwrap();
                let name = file.name().unwrap().into_owned();
                let mut text = String::new();
                std::io::Read::read_to_string(&mut file, &mut text).unwrap();
                files.insert(name, text);
            }
            files
        };
        let files = copy().await;
        let account: Value = serde_json::from_str(&files["account.json"]).unwrap();
        assert_eq!(account["email"], "bob@example.com");
        assert_eq!(account["organisations"][0]["projects"][0]["key"], "WEB");
        assert!(!files["account.json"].contains("argon2"));
        assert!(files["comments.csv"].contains("acme/WEB-1"));
        // Nothing that a spreadsheet would run, and nothing of others.
        assert!(files["comments.csv"].contains("'=Bobs words, really"));
        assert!(!files["comments.csv"].contains("Adas"));
        assert_eq!(files["files/1 plan.txt"], "the plan");

        // What someone wrote in a company they left stays with the company.
        ada.delete(&format!("/orgs/acme/members/{bob_id}")).await;
        let files = copy().await;
        assert!(!files["comments.csv"].contains("Bobs"));
        assert!(!files.contains_key("files/1 plan.txt"));

        // An access token is not enough for a copy of everything, or for the end.
        let (_, token) = bob
            .post("/me/tokens", json!({ "name": "Git", "can_write": true }))
            .await;
        for (method, path) in [(Method::GET, "/me/export"), (Method::POST, "/me/delete")] {
            let request = Request::builder()
                .method(method)
                .uri(format!("/api{path}"))
                .header(
                    header::AUTHORIZATION,
                    format!("Bearer {}", token["token"].as_str().unwrap()),
                )
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({ "email": "bob@example.com" }).to_string(),
                ))
                .unwrap();
            let response = guest.app.clone().oneshot(request).await.unwrap();
            assert_eq!(response.status(), StatusCode::UNAUTHORIZED, "{path}");
        }
    })
    .await;
}

#[tokio::test]
async fn a_new_password_closes_every_way_in() {
    with_config(
        |config| config.smtp_url = Some("test:".into()),
        |guest| async move {
            let ada = guest.sign_up("Ada").await;
            let make = async |who: &Client| {
                let body = json!({ "name": "Left behind", "can_write": true });
                let (status, _) = who.post("/me/tokens", body).await;
                assert_eq!(status, StatusCode::CREATED);
            };
            let left = async || guest.db.tokens().count_documents(doc! {}).await.unwrap();
            make(&ada).await;
            let change = |current: &str, new: &str, everything: bool| json!({ "current": current, "new": new, "everything": everything });
            let (first, second) = ("the second password", "the third password");
            ada.post("/me/password", change(PASSWORD, first, false)).await;
            assert_eq!(left().await, 1);
            ada.post("/me/password", change(first, second, true)).await;
            assert_eq!(left().await, 0);

            make(&ada).await;
            guest
                .post("/auth/forgot", json!({ "email": "ada@example.com" }))
                .await;
            let token = secret_in(&letters(&guest, 2).await);
            let body = json!({ "token": token, "password": "the fourth password" });
            assert_eq!(guest.post("/auth/reset", body).await.0, StatusCode::OK);
            assert_eq!(left().await, 0);
        },
    )
    .await;
}

#[tokio::test]
async fn strangers_are_not_bothered() {
    with_config(
        |config| {
            config.smtp_url = Some("test:".into());
            config.operator = None;
        },
        |guest| async move {
            let ada = guest.sign_up("Ada").await;
            let confirm = secret_in(&letters(&guest, 1).await);
            ada.create_org("acme").await;
            let invite = async |email: &str| {
                let body = json!({ "email": email, "role": "member" });
                let (status, made) = ada.post("/orgs/acme/invitations", body).await;
                assert_eq!(status, StatusCode::CREATED);
                made["mailed"].as_bool().unwrap()
            };
            // Nobody knows yet whether Ada is who she says.
            assert!(!invite("cy@example.com").await);
            letters(&guest, 1).await;
            guest
                .post("/auth/confirm", json!({ "token": confirm }))
                .await;
            assert!(invite("cy@example.com").await);
            let letter = letters(&guest, 2).await;
            assert!(letter.text.contains("No more of these emails"));
            let stop = letter.stop.unwrap();
            let stop = stop.strip_prefix("http://slipway.test/api").unwrap();

            // As a mail program does it: no cookie, and a form that nobody reads.
            let request = Request::post(format!("/api{stop}"))
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .body(Body::from("List-Unsubscribe=One-Click"))
                .unwrap();
            let response = guest.app.clone().oneshot(request).await.unwrap();
            assert_eq!(response.status(), StatusCode::NO_CONTENT);
            assert!(!invite("cy@example.com").await);
            letters(&guest, 2).await;
            for wrong in ["zz", "00", &"ab".repeat(60)] {
                let (status, _) = guest.post(&format!("/mail/stop/{wrong}"), json!({})).await;
                assert_eq!(status, StatusCode::BAD_REQUEST);
            }

            // It holds for an account with that address too, until its owner wants them again.
            let cy = guest.sign_up("Cy").await;
            letters(&guest, 3).await;
            guest.post(stop, json!({})).await;
            assert_eq!(cy.get("/me").await.1["mail_me"], false);
            cy.patch("/me", json!({ "mail_me": true })).await;
            assert_eq!(
                guest
                    .db
                    .mail_stops()
                    .count_documents(doc! {})
                    .await
                    .unwrap(),
                0
            );

            // One address gets only so many.
            let mut sent = 0;
            for _ in 0..6 {
                sent += u32::from(invite("dee@example.com").await);
            }
            assert_eq!(sent, 3);
        },
    )
    .await;
}
