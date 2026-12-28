//! The assistant, the help inside pages, and what stands out.

use super::{
    pretend::{Pretend, news, said},
    *,
};
use slipway::ai::claude::Access;

impl Client {
    async fn allow(&self, org: &str, on: bool, off: &[&str], apps: bool) {
        let body = json!({ "on": on, "off": off, "apps": apps });
        let (status, answer) = self.put(&format!("/orgs/{org}/ai"), body).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
    }

    async fn stream(&self, path: &str, body: Value) -> Vec<Value> {
        let answer = self.raw_json(&format!("/orgs/acme/ai{path}"), &body).await;
        let news = news(answer.as_bytes());
        assert!(!news.is_empty(), "{answer}");
        news
    }

    async fn ask_ai(&self, question: &str) -> Vec<Value> {
        let body = json!({ "chat": null, "text": question, "page": "/o/acme" });
        self.stream("/ask", body).await
    }

    async fn refused(&self, path: &str, body: Value, status: StatusCode) -> String {
        let (got, answer) = self.post(&format!("/orgs/acme/ai{path}"), body).await;
        assert_eq!(got, status, "{path}: {answer}");
        answer["error"].as_str().unwrap_or_default().to_owned()
    }

    async fn decide(&self, heard: &[Value], yes: bool) -> Vec<Value> {
        let find = |kind: &str| {
            heard
                .iter()
                .find(|one| one["type"] == kind)
                .unwrap()
                .clone()
        };
        let (chat, want) = (
            find("chat")["id"].clone(),
            find("wants")["want"]["id"].clone(),
        );
        let yes = if yes { json!([want]) } else { json!([]) };
        let path = format!("/chats/{}/decide", chat.as_str().unwrap());
        self.stream(&path, json!({ "yes": yes })).await
    }
}

fn results(claude: &Pretend) -> Vec<(bool, String)> {
    let all = claude.last();
    all.iter()
        .map(|one| {
            (
                one["is_error"] == true,
                one["content"].as_str().unwrap_or_default().to_owned(),
            )
        })
        .collect()
}

async fn with_ai<F, Fut>(test: F)
where
    F: FnOnce(Client, Pretend) -> Fut,
    Fut: Future<Output = ()> + Send + 'static,
{
    let (pretend, address) = Pretend::start().await;
    let access = Access {
        key: "sk-test".into(),
        model: "claude-opus-5-6".into(),
        url: Some(address),
    };
    with_config(
        |config| config.ai = Some(access),
        |guest| test(guest, pretend),
    )
    .await;
}

#[tokio::test]
async fn new_items_find_their_like_and_their_fields() {
    with_ai(|guest, claude| async move {
        let ada = ada_with_project(&guest).await;
        let old = json!({ "type": "bug", "title": "Login crashes on Safari", "tags": ["login"], "points": 3 });
        ada.item(old).await;
        ada.item(json!({ "type": "story", "title": "Export the invoices" })).await;
        let similar = "/orgs/acme/projects/WEB/items/similar?title=";
        let (_, found) = ada.get(&format!("{similar}Crash%20at%20login")).await;
        assert_eq!((&found[0]["number"], &found[1]), (&json!(1), &Value::Null), "{found}");
        assert_eq!(ada.get(&format!("{similar}the")).await.1, json!([]));
        let eve = guest.sign_up("Eve").await;
        assert_eq!(eve.get(&format!("{similar}login")).await.0, StatusCode::NOT_FOUND);

        ada.allow("acme", true, &["notes"], true).await;
        let fields = r#"{ "type": "bug", "priority": 1, "points": 3, "assignee": "", "tags": ["login"], "why": "As WEB-1" }"#;
        claude.says(fields);
        let about = json!({ "project": "WEB", "title": "Crash at login", "text": "" });
        let heard = ada.stream("/draft", json!({ "kind": "fields", "about": about })).await;
        assert_eq!(heard[0]["fields"]["priority"], 1);
        let sent = claude.last()[0]["text"].to_string();
        assert!(sent.contains("Login crashes on Safari") && sent.contains("Ada"), "{sent}");

        claude.says(r#"{ "match": "all", "conditions": [], "sort_by": "", "descending": false, "missing": "" }"#);
        let query = json!({ "kind": "query", "note": "open bugs", "about": { "project": "WEB" } });
        ada.stream("/draft", query).await;
        let asked = claude.asked().last().unwrap().to_string();
        assert!(asked.contains("open bugs") && asked.contains("@current"), "{asked}");

        // A part that is off stays off, and nothing comes of nothing.
        let notes = |text: &str| json!({ "kind": "notes", "about": { "project": "WEB", "text": text } });
        ada.refused("/draft", notes("Fix it"), StatusCode::FORBIDDEN).await;
        ada.refused("/draft", notes(" "), StatusCode::BAD_REQUEST).await;
        ada.allow("acme", true, &[], true).await;
        claude.says(r#"{ "items": [{ "type": "task", "title": "Fix it", "description": "", "assignee": "", "why": "Fix it" }] }"#);
        let heard = ada.stream("/draft", notes("Ada: fix it by Friday")).await;
        assert_eq!(heard[0]["fields"]["items"][0]["title"], "Fix it");
    })
    .await;
}

#[tokio::test]
async fn an_answer_can_be_stopped_and_the_conversation_goes_on() {
    with_ai(|guest, claude| async move {
        let ada = ada_with_project(&guest).await;
        ada.allow("acme", true, &[], true).await;
        claude.stalls("One, two, three and so on");
        let request = Request::post("/api/orgs/acme/ai/ask")
            .header(header::COOKIE, ada.cookie.clone().unwrap())
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(json!({ "text": "Count for me" }).to_string()))
            .unwrap();
        let answer = ada.app.clone().oneshot(request).await.unwrap();
        let (mut body, mut heard) = (answer.into_body(), Vec::new());
        while !said(&news(&heard)).contains("three") {
            let frame = body.frame().await.expect("it goes on").unwrap();
            heard.extend_from_slice(&frame.into_data().unwrap());
        }
        drop(body);
        let chat = news(&heard)[0]["id"].as_str().unwrap().to_owned();
        let path = format!("/orgs/acme/ai/chats/{chat}");
        let shown = loop {
            let (_, found) = ada.get(&path).await;
            if found["busy"] == false {
                break found["shown"].clone();
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        };
        assert!(
            shown[1]["text"]
                .as_str()
                .unwrap()
                .starts_with("One, two, three")
        );
        claude.says("Four.");
        let next = json!({ "chat": chat, "text": "And then?", "page": "/o/acme" });
        assert_eq!(said(&ada.stream("/ask", next).await), "Four.");
    })
    .await;
}

#[tokio::test]
async fn the_assistant_stays_in_its_organisation() {
    with_ai(|guest, claude| async move {
        let ada = ada_with_project(&guest).await;
        ada.item(json!({ "type": "bug", "title": "Search is slow" }))
            .await;
        ada.create_org("other").await;
        ada.create_project("other", "SECRET").await;
        let made = ada
            .post(
                "/orgs/other/projects/SECRET/items",
                json!({ "type": "task", "title": "Buy the island" }),
            )
            .await;
        assert_eq!(made.0, StatusCode::CREATED);
        ada.refused("/ask", json!({ "text": "Hello" }), StatusCode::FORBIDDEN)
            .await;
        ada.allow("acme", true, &[], true).await;

        claude.uses(&[
            ("list_projects", json!({})),
            ("find_items", json!({ "project": "WEB" })),
            ("find_items", json!({ "project": "other/SECRET" })),
            ("get_item", json!({ "item": "SECRET-1" })),
        ]);
        claude.says("One bug: [WEB-1](/o/acme/p/WEB/backlog?item=1).");
        assert!(said(&ada.ask_ai("What is there?").await).contains("WEB-1"));
        let seen = results(&claude);
        assert_eq!(
            seen.iter().map(|one| one.0).collect::<Vec<_>>(),
            [false, false, true, true],
            "{seen:?}"
        );
        assert!(seen[1].1.contains("Search is slow"), "{seen:?}");
        assert!(
            !seen
                .iter()
                .any(|one| one.1.contains("Buy the island") || one.1.contains("\"SECRET\"")),
            "{seen:?}"
        );
        // What reaches any address at all is not offered.
        claude.uses(&[("read_api", json!({ "path": "/orgs/other" }))]);
        claude.says("No.");
        ada.ask_ai("Then read it directly").await;
        assert!(results(&claude)[0].0, "{:?}", results(&claude));
    })
    .await;
}

#[tokio::test]
async fn items_are_made_only_after_a_yes() {
    with_ai(|guest, claude| async move {
        let ada = ada_with_project(&guest).await;
        let (bob, eve) = (guest.sign_up("Bob").await, guest.sign_up("Eve").await);
        ada.bring_in(&bob, "acme", "member").await;
        ada.allow("acme", true, &[], true).await;
        let make = json!({ "project": "WEB", "items": [{ "type": "bug", "title": "Search is slow" }], "in_words": "Adds a bug." });
        for (yes, there) in [(false, 0), (true, 1)] {
            claude.uses(&[("create_items", make.clone())]);
            let heard = ada.ask_ai("Write a bug").await;
            let want = heard.iter().find(|one| one["type"] == "wants").unwrap()["want"].clone();
            assert!(want["says"] == "Adds a bug." && want["lines"].to_string().contains("Search is slow"), "{want}");
            assert!(ada.order("").await.is_empty());
            claude.says("Well.");
            ada.decide(&heard, yes).await;
            assert_eq!(ada.order("").await.len(), there);
        }
        // Bob is in the organisation, but not in the project.
        claude.uses(&[("find_items", json!({ "project": "WEB" }))]);
        claude.says("I can't see it.");
        bob.ask_ai("What is there?").await;
        assert!(results(&claude)[0].0);
        assert_eq!(bob.put("/orgs/acme/ai", json!({ "on": false, "off": [], "apps": false })).await.0, StatusCode::FORBIDDEN);
        // Everyone has their own conversations, and strangers have none.
        assert_eq!(ada.get("/orgs/acme/ai/chats").await.1.as_array().unwrap().len(), 2);
        assert_eq!(bob.get("/orgs/acme/ai/chats").await.1.as_array().unwrap().len(), 1);
        for path in ["ai", "ai/chats", "watch"] {
            assert_eq!(eve.get(&format!("/orgs/acme/{path}")).await.0, StatusCode::NOT_FOUND);
        }
    })
    .await;
}

#[tokio::test]
async fn help_in_pages_knows_what_it_is_about() {
    with_ai(|guest, claude| async move {
        let ada = ada_with_project(&guest).await;
        let bob = guest.sign_up("Bob").await;
        ada.bring_in(&bob, "acme", "member").await;
        ada.allow("acme", true, &["docs"], true).await;
        let number = ada.item(json!({ "type": "story", "title": "Pay by card", "description": "Cards of all kinds" })).await;
        let sent = || json!(claude.last()).to_string();

        claude.says("### Why");
        ada.stream("/draft", json!({ "kind": "item", "about": { "project": "WEB", "type": "bug", "title": "Search is slow" } })).await;
        assert!(sent().contains("Search is slow") && sent().contains("how to make it happen"), "{}", sent());
        claude.says("About cards.");
        let summary = json!({ "kind": "summary", "about": { "item": format!("WEB-{number}") } });
        ada.stream("/draft", summary.clone()).await;
        assert!(sent().contains("Cards of all kinds"), "{}", sent());
        claude.says(&json!({ "steps": [{ "action": "Pay", "expected": "It works" }] }).to_string());
        let heard = ada.stream("/draft", json!({ "kind": "steps", "about": { "project": "WEB", "title": "Paying", "items": [number] } })).await;
        assert_eq!(heard.iter().find(|one| one["type"] == "fields").unwrap()["fields"]["steps"][0]["action"], "Pay");
        assert!(sent().contains("Cards of all kinds"), "{}", sent());

        // Turned off, nothing to go by, and someone who can't open the project.
        ada.refused("/draft", json!({ "kind": "page", "about": { "project": "WEB", "title": "Setup" } }), StatusCode::FORBIDDEN).await;
        ada.refused("/draft", json!({ "kind": "item", "about": { "project": "WEB" } }), StatusCode::BAD_REQUEST).await;
        bob.refused("/draft", summary, StatusCode::BAD_REQUEST).await;
        bob.refused("/draft", json!({ "kind": "item", "about": { "project": "WEB", "title": "Mine" } }), StatusCode::BAD_REQUEST).await;
    })
    .await;
}

#[tokio::test]
async fn items_are_split_and_what_is_done_becomes_release_notes() {
    with_ai(|guest, claude| async move {
        let ada = ada_with_project(&guest).await;
        let eve = guest.sign_up("Eve").await;
        ada.allow("acme", true, &[], true).await;
        let sent = || json!(claude.last()).to_string();
        let story = ada.item(json!({ "type": "story", "title": "Pay by card", "description": "Cards of all kinds" })).await;
        ada.item(json!({ "type": "task", "title": "Choose a provider", "parent": story })).await;
        let split = |kinds: Value| json!({ "kind": "split", "about": { "item": format!("WEB-{story}"), "kinds": kinds } });
        let made = json!({ "items": [{ "type": "task", "title": "Add a form for the card", "why": "To type it in" }], "ask": [] });
        claude.says(&made.to_string());
        let heard = ada.stream("/draft", split(json!(["task", "nonsense"]))).await;
        assert_eq!(heard.iter().find(|one| one["type"] == "fields").unwrap()["fields"], made);
        assert!(sent().contains("Choose a provider"), "what is there already is known: {}", sent());
        let shape = claude.asked().last().unwrap()["output_config"].to_string();
        assert!(shape.contains(r#""enum":["task"]"#), "{shape}");
        // It only suggests.
        assert_eq!(ada.page("/orgs/acme/projects/WEB/items").await.len(), 2);
        ada.refused("/draft", split(json!([])), StatusCode::BAD_REQUEST).await;
        eve.refused("/draft", split(json!(["task"])), StatusCode::NOT_FOUND).await;

        let (status, sprint) = ada.post("/orgs/acme/projects/WEB/sprints", json!({ "name": "Week 1", "start": "2026-12-21", "end": "2027-01-03", "goal": "" })).await;
        assert_eq!(status, StatusCode::CREATED, "{sprint}");
        let notes = json!({ "kind": "release", "about": { "project": "WEB", "sprint": "Week 1" } });
        ada.refused("/draft", notes.clone(), StatusCode::BAD_REQUEST).await;
        let done = ada.item(json!({ "type": "story", "title": "Search by colour", "sprint_id": sprint["id"] })).await;
        ada.item(json!({ "type": "story", "title": "Half a thing", "sprint_id": sprint["id"] })).await;
        let states = ada.get("/orgs/acme/projects/WEB").await.1["states"].clone();
        let last = states.as_array().unwrap().iter().find(|one| one["category"] == "done").unwrap()["id"].clone();
        let (status, answer) = ada.patch(&format!("/orgs/acme/projects/WEB/items/{done}"), json!({ "rev": 1, "state": last })).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        claude.says("## New");
        ada.stream("/draft", notes).await;
        assert!(sent().contains("Search by colour") && !sent().contains("Half a thing"), "{}", sent());
    })
    .await;
}

#[tokio::test]
async fn a_failed_run_is_explained_from_its_log() {
    with_ai(|guest, claude| async move {
        let ada = ada_with_project(&guest).await;
        ada.allow("acme", true, &[], true).await;
        let (status, repo) = ada.post("/orgs/acme/projects/WEB/repos", json!({ "name": "shop", "description": "", "readme": false })).await;
        assert_eq!(status, StatusCode::CREATED, "{repo}");
        let runner = TestRunner::new(&guest, &ada, "Box").await;
        let work = Work::new(&guest, &ada, "shop").await;
        work.commit("main", &[(".slipway.yml", "jobs: { test: { steps: [make] } }"), ("sum.txt", "one plus one is three\n")], "Count").await;
        work.push("main").await;
        let job = runner.claim(&[]).await;
        let report = format!("jobs/{}/report", job["id"].as_str().unwrap());
        runner.post(&report, json!({ "step": 0, "status": "running" })).await;
        runner.post(&report, json!({ "step": 0, "text": "expected 2, got 3\n" })).await;
        let run = ada.page("/orgs/acme/projects/WEB/runs").await[0].clone();
        let why = json!({ "kind": "run", "about": { "project": "WEB", "number": run["number"], "repo": "shop", "sha": run["sha"] } });
        ada.refused("/draft", why.clone(), StatusCode::BAD_REQUEST).await;
        runner.post(&report, json!({ "step": 0, "status": "failed" })).await;
        runner.finish(&job, false).await;
        claude.says("It adds up wrongly.");
        ada.stream("/draft", why.clone()).await;
        let sent = json!(claude.last()).to_string();
        assert!(sent.contains("expected 2, got 3") && sent.contains("one plus one is three"), "{sent}");
        let bob = guest.sign_up("Bob").await;
        ada.bring_in(&bob, "acme", "member").await;
        bob.refused("/draft", why, StatusCode::BAD_REQUEST).await;
    })
    .await;
}

#[tokio::test]
async fn reviewers_get_the_changes_explained() {
    with_ai(|guest, claude| async move {
        let ada = ada_with_project(&guest).await;
        ada.allow("acme", true, &[], true).await;
        let (status, repo) = ada.post("/orgs/acme/projects/WEB/repos", json!({ "name": "shop", "description": "", "readme": false })).await;
        assert_eq!(status, StatusCode::CREATED, "{repo}");
        let work = Work::new(&guest, &ada, "shop").await;
        work.commit("main", &[("a.txt", "one\n")], "Begin").await;
        work.push("main").await;
        work.commit("faster", &[("a.txt", "one\ntwo\n")], "Go faster").await;
        work.push("faster").await;
        claude.says("It adds a line.");
        let about = json!({ "project": "WEB", "repo": "shop", "source": "faster", "target": "main" });
        ada.stream("/draft", json!({ "kind": "pull_text", "about": about })).await;
        assert!(json!(claude.last()).to_string().contains("two"), "{:?}", claude.last());
        let (status, pull) = ada.post("/orgs/acme/projects/WEB/repos/shop/pulls", json!({ "title": "Faster", "description": "", "source": "faster", "target": "main", "reviewers": [], "items": [], "draft": false })).await;
        assert_eq!(status, StatusCode::CREATED, "{pull}");
        claude.says("Look at a.txt:2.");
        ada.stream("/draft", json!({ "kind": "pull", "about": { "project": "WEB", "repo": "shop", "number": pull["number"] } })).await;
        let sent = json!(claude.last()).to_string();
        assert!(sent.contains("Faster") && sent.contains("two"), "{sent}");
    })
    .await;
}

#[tokio::test]
async fn an_admin_can_close_the_door_for_ai_apps() {
    with_app(|guest| async move {
        let ada = ada_with_project(&guest).await;
        let token = ada.post("/me/tokens", json!({ "name": "AI", "can_write": false })).await.1["token"].as_str().unwrap().to_owned();
        let look = async || {
            let body = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": "get_project", "arguments": { "project": "acme/WEB" } } });
            let request = Request::post("/mcp").header(header::CONTENT_TYPE, "application/json").header(header::AUTHORIZATION, format!("Bearer {token}"));
            let response = guest.app.clone().oneshot(request.body(Body::from(body.to_string())).unwrap()).await.unwrap();
            let bytes = response.into_body().collect().await.unwrap().to_bytes();
            serde_json::from_slice::<Value>(&bytes).unwrap()["result"].clone()
        };
        // It was open before there was a switch, and stays so until someone turns it off.
        assert_eq!(look().await["isError"], false);
        ada.allow("acme", false, &[], false).await;
        let closed = look().await;
        assert!(closed["isError"] == true && closed.to_string().contains("not allowed here"), "{closed}");
        // Without a key there is no assistant, and the page says so.
        let (_, state) = ada.get("/orgs/acme/ai").await;
        assert_eq!((&state["ready"], &state["on"]), (&json!(false), &json!(false)));
    })
    .await;
}
