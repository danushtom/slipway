//! AI apps: the protocol they speak, what they can do, and how they get in.

use super::*;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as BASE64URL};
use sha2::{Digest, Sha256};

const CURRENT: &str = "2026-07-28";

struct Said {
    status: StatusCode,
    challenge: String,
    body: Value,
}

/// An AI app that has a token.
struct App {
    router: Router,
    token: String,
}

impl App {
    fn new(guest: &Client, token: &str) -> Self {
        Self {
            router: guest.app.clone(),
            token: token.into(),
        }
    }

    /// One that uses an access token its owner made.
    async fn of(who: &Client, can_write: bool) -> Self {
        let body = json!({ "name": "AI", "can_write": can_write });
        let (_, token) = who.post("/me/tokens", body).await;
        Self::new(who, token["token"].as_str().unwrap())
    }

    async fn say(&self, headers: &[(&str, &str)], body: &Value) -> Said {
        let mut request = Request::post("/mcp")
            .header(header::CONTENT_TYPE, "application/json")
            .header(header::ACCEPT, "application/json, text/event-stream");
        if !self.token.is_empty() {
            request = request.header(header::AUTHORIZATION, format!("Bearer {}", self.token));
        }
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        let request = request.body(Body::from(body.to_string())).unwrap();
        let response = self.router.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let challenge = response.headers().get(header::WWW_AUTHENTICATE);
        let challenge = challenge.map_or("", |c| c.to_str().unwrap()).to_owned();
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        Said {
            status,
            challenge,
            body: serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        }
    }

    /// A request in the version without sessions.
    async fn ask(&self, method: &str, mut params: Value) -> Said {
        params["_meta"] = json!({
            "io.modelcontextprotocol/protocolVersion": CURRENT,
            "io.modelcontextprotocol/clientInfo": { "name": "test", "version": "1" },
            "io.modelcontextprotocol/clientCapabilities": {},
        });
        let name = params["name"].as_str().unwrap_or_default().to_owned();
        let headers = [
            ("MCP-Protocol-Version", CURRENT),
            ("Mcp-Method", method),
            ("Mcp-Name", name.as_str()),
        ];
        let headers = if name.is_empty() {
            &headers[..2]
        } else {
            &headers[..]
        };
        let body = json!({ "jsonrpc": "2.0", "id": 7, "method": method, "params": params });
        self.say(headers, &body).await
    }

    /// Uses a tool. Gives what it said, and whether that is an error.
    async fn try_tool(&self, name: &str, args: Value) -> (String, bool) {
        let said = self
            .ask("tools/call", json!({ "name": name, "arguments": args }))
            .await;
        let result = &said.body["result"];
        let text = result["content"][0]["text"].as_str();
        let text = text.unwrap_or_else(|| panic!("{name}: {} {}", said.status, said.body));
        (text.to_owned(), result["isError"] == true)
    }

    async fn tool(&self, name: &str, args: Value) -> Value {
        let (text, failed) = self.try_tool(name, args).await;
        assert!(!failed, "{name}: {text}");
        serde_json::from_str(&text).unwrap_or(Value::String(text))
    }

    /// Uses a tool that should not work, and gives the reason.
    async fn fails(&self, name: &str, args: Value) -> String {
        let (text, failed) = self.try_tool(name, args).await;
        assert!(failed, "{name}: {text}");
        text
    }

    async fn tools(&self) -> Vec<String> {
        let said = self.ask("tools/list", json!({})).await;
        let tools = said.body["result"]["tools"].as_array().unwrap().clone();
        tools
            .iter()
            .map(|t| t["name"].as_str().unwrap().to_owned())
            .collect()
    }
}

#[tokio::test]
async fn ai_apps_speak_old_and_new() {
    with_app(|guest| async move {
        let ada = ada_with_project(&guest).await;
        let app = App::of(&ada, true).await;

        // The version without sessions.
        let said = app.ask("server/discover", json!({})).await;
        let result = &said.body["result"];
        assert_eq!((said.status, &said.body["id"]), (StatusCode::OK, &json!(7)));
        assert_eq!(result["supportedVersions"][0], CURRENT);
        assert_eq!((&result["resultType"], &result["cacheScope"]), (&json!("complete"), &json!("public")));
        assert_eq!(result["_meta"]["io.modelcontextprotocol/serverInfo"]["name"], "slipway");
        let said = app.ask("tools/list", json!({})).await;
        assert_eq!(said.body["result"]["cacheScope"], "private");
        assert_eq!(app.tools().await, app.tools().await);
        let said = app.ask("prompts/list", json!({})).await;
        assert_eq!((said.status, &said.body["error"]["code"]), (StatusCode::NOT_FOUND, &json!(-32601)));
        let said = app.ask("tools/call", json!({ "name": "nope" })).await;
        assert_eq!(said.body["error"]["code"], -32602);

        // What goes wrong in between is noticed.
        let meta = json!({ "io.modelcontextprotocol/protocolVersion": "2031-01-01" });
        let body = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": { "_meta": meta } });
        let said = app.say(&[("MCP-Protocol-Version", "2031-01-01"), ("Mcp-Method", "tools/list")], &body).await;
        assert_eq!((said.status, &said.body["error"]["code"]), (StatusCode::BAD_REQUEST, &json!(-32022)));
        assert_eq!(said.body["error"]["data"]["supported"][0], CURRENT);
        let said = app.say(&[("Mcp-Method", "tools/list")], &body).await;
        assert_eq!((said.status, &said.body["error"]["code"]), (StatusCode::BAD_REQUEST, &json!(-32020)));

        // The versions before it, which begin with a greeting.
        let hello = json!({ "jsonrpc": "2.0", "id": "a", "method": "initialize", "params": {
            "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "old", "version": "1" },
        } });
        let said = app.say(&[], &hello).await;
        assert_eq!((said.status, &said.body["id"]), (StatusCode::OK, &json!("a")));
        assert_eq!(said.body["result"]["protocolVersion"], "2025-06-18");
        assert_eq!(said.body["result"]["serverInfo"]["name"], "slipway");
        let old = [("MCP-Protocol-Version", "2025-06-18")];
        let ready = json!({ "jsonrpc": "2.0", "method": "notifications/initialized" });
        let said = app.say(&old, &ready).await;
        assert_eq!((said.status, said.body), (StatusCode::ACCEPTED, Value::Null));
        let call = json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": { "name": "list_projects" } });
        let said = app.say(&old, &call).await;
        assert!(said.body["result"]["content"][0]["text"].as_str().unwrap().contains("ada@example.com"));
        assert!(said.body["result"].get("resultType").is_none());
        let several = json!([{ "jsonrpc": "2.0", "id": 1, "method": "ping" }, ready, { "jsonrpc": "2.0", "id": 2, "method": "nope" }]);
        let said = app.say(&[], &several).await;
        assert_eq!((said.body[0]["result"].clone(), said.body[1]["error"]["code"].clone()), (json!({}), json!(-32601)));
        assert_eq!(app.say(&[], &json!("hi")).await.status, StatusCode::BAD_REQUEST);

        // Nothing without a token, and the way in is pointed out.
        for wrong in ["", "nonsense", "slipway_00", "slipmcp_00"] {
            let said = App::new(&guest, wrong).say(&[], &hello).await;
            assert_eq!(said.status, StatusCode::UNAUTHORIZED, "{wrong}");
            assert!(said.challenge.contains("resource_metadata=\"http://slipway.test/.well-known/oauth-protected-resource/mcp\""));
        }
        // A browser's session is not enough: a web page could use it.
        let request = Request::post("/mcp").header(header::COOKIE, ada.cookie.clone().unwrap()).body(Body::from(hello.to_string()));
        let response = guest.app.clone().oneshot(request.unwrap()).await.unwrap();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
        for method in [Method::GET, Method::DELETE] {
            let request = Request::builder().method(method).uri("/mcp").body(Body::empty()).unwrap();
            let response = guest.app.clone().oneshot(request).await.unwrap();
            assert_eq!(response.status(), StatusCode::METHOD_NOT_ALLOWED);
        }
        let said = app.say(&[("Origin", "https://evil.example"), ("Host", "slipway.test")], &hello).await;
        assert_eq!(said.status, StatusCode::FORBIDDEN);
    })
    .await;
}

#[tokio::test]
async fn ai_apps_work_on_items() {
    with_app(|guest| async move {
        let ada = ada_with_project(&guest).await;
        let bob = guest.sign_up("Bob").await;
        ada.bring_in(&bob, "acme", "member").await;
        let base = "/orgs/acme/projects/WEB";
        ada.post(&format!("{base}/members"), json!({ "user_id": bob.id().await, "role": "member" })).await;
        let fields = json!({ "rev": 1, "fields": [
            { "id": "", "name": "Customer", "kind": "text" },
            { "id": "", "name": "Size", "kind": "choice", "options": [{ "id": "", "name": "Large" }] },
        ] });
        ada.send(Method::PUT, &format!("{base}/fields"), Some(fields)).await;
        let app = App::of(&ada, true).await;

        let (from, to) = (today(-3), today(10));
        let sprint = json!({ "name": "S1", "start": from, "end": to, "goal": "Go" });
        assert_eq!(app.tool("save_sprint", sprint).await["outcome"], "created");
        assert_eq!(app.tool("save_sprint", json!({ "name": "s1", "goal": "Sell" })).await["outcome"], "changed");
        let about = app.tool("get_project", json!({ "project": "web" })).await;
        assert_eq!((&about["project"], &about["sprints"][0]["goal"]), (&json!("acme/WEB"), &json!("Sell")));
        assert_eq!(about["sprints"][0]["current"], true);
        assert_eq!(about["own_fields"][1]["options"], json!(["Large"]));

        // A small tree in one go, by names.
        let made = app.tool("create_items", json!({ "items": [
            { "type": "epic", "title": "Payments" },
            { "type": "story", "title": "By card", "parent": "#1", "assignee": "bob", "sprint": "current", "points": 3, "priority": "high",
              "tags": ["money"], "fields": { "customer": "Acme", "Size": "large" }, "description": "Ask @Bob." },
            { "type": "task", "title": "Form", "parent": "#2", "assignee": "me" },
        ] })).await;
        let keys: Vec<&str> = made["items"].as_array().unwrap().iter().map(|i| i["key"].as_str().unwrap()).collect();
        assert_eq!(keys, ["WEB-1", "WEB-2", "WEB-3"]);
        assert_eq!(made["items"][1]["url"], "http://slipway.test/o/acme/p/WEB/backlog?item=2");
        // Bob hears of it as if Ada had done it by hand.
        assert_eq!(bob.unread().await, ["mentioned 2"]);

        let found = app.tool("find_items", json!({ "assignee": "Bob", "stages": ["todo", "active"], "sprint": "current" })).await;
        assert_eq!(found["total"], 1);
        let item = &found["items"][0];
        assert_eq!((&item["key"], &item["priority"], &item["parent"]), (&json!("WEB-2"), &json!("high"), &json!("WEB-1")));
        assert_eq!(item["fields"], json!({ "Customer": "Acme", "Size": "Large" }));
        for (filter, expected) in [
            (json!({ "parent": "WEB-1" }), vec!["WEB-2"]),
            (json!({ "parent": "none" }), vec!["WEB-1"]),
            (json!({ "text": "WEB-3" }), vec!["WEB-3"]),
            (json!({ "text": "card" }), vec!["WEB-2"]),
            (json!({ "tags": ["money"], "types": ["story", "bug"] }), vec!["WEB-2"]),
            (json!({ "fields": { "Size": "Large" } }), vec!["WEB-2"]),
            (json!({ "assignee": "none", "updated_within_days": 1 }), vec!["WEB-1"]),
            (json!({ "sprint": "none", "sort": "number", "descending": true }), vec!["WEB-3", "WEB-1"]),
            (json!({ "priorities": ["urgent"] }), vec![]),
        ] {
            let found = app.tool("find_items", filter.clone()).await;
            let keys: Vec<&str> = found["items"].as_array().into_iter().flatten().map(|i| i["key"].as_str().unwrap()).collect();
            assert_eq!(keys, expected, "{filter}");
        }
        // A saved query, narrowed down.
        let query = json!({ "name": "Open", "shared": true, "definition": { "match": "any", "conditions": [{ "field": "category", "test": "is_not", "values": ["done"] }] } });
        ada.post(&format!("{base}/queries"), query).await;
        assert_eq!(app.tool("find_items", json!({ "query": "open", "types": ["epic"] })).await["total"], 1);

        // Changing: only what is named, with what others wrote kept safe.
        let changed = app.tool("update_items", json!({ "items": [{ "item": "WEB-2", "state": "Done", "assignee": "none", "clear": ["points"] }] })).await;
        assert_eq!(changed["items"][0]["outcome"], "changed");
        assert_eq!(changed["items"][0]["changes"].as_array().unwrap().len(), 3);
        let reason = app.fails("update_items", json!({ "items": [{ "item": "WEB-2", "description": "New" }] })).await;
        assert!(reason.contains("send its rev along"), "{reason}");
        app.tool("comment", json!({ "item": "web-2", "text": "Done, @Bob" })).await;
        app.tool("attach_text", json!({ "item": "WEB-2", "name": "log.txt", "text": "all well" })).await;
        let item = app.tool("get_item", json!({ "item": "acme/WEB-2" })).await;
        assert_eq!((&item["state"], &item["description"], item.get("points")), (&json!("Done"), &json!("Ask @Bob."), None));
        assert_eq!((&item["comments"][0]["text"], &item["files"][0]["name"]), (&json!("Done, @Bob"), &json!("log.txt")));
        assert_eq!(item["items_under_it"][0]["key"], "WEB-3");
        assert!(item["history"][0].as_str().unwrap().contains("attachment: nothing -> log.txt"), "{item}");
        let rewrite = |rev: &Value| json!({ "items": [{ "item": "WEB-2", "description": "New", "rev": rev }] });
        app.tool("update_items", rewrite(&item["rev"])).await;
        app.fails("update_items", rewrite(&item["rev"])).await;
        assert_eq!(app.tool("read_file", json!({ "item": "WEB-2", "file": "log.txt" })).await, "all well");
        let picture = [&[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a][..], &[0; 20]].concat();
        ada.attach(2, "shot.png", &picture).await;
        let said = app.ask("tools/call", json!({ "name": "read_file", "arguments": { "item": "WEB-2", "file": "shot.png" } })).await;
        assert_eq!(said.body["result"]["content"][0]["mimeType"], "image/png", "{}", said.body);

        // Mistakes are explained in a way that helps to put them right.
        for (tool, args, hint) in [
            ("create_items", json!({ "items": [{ "type": "task", "title": "x", "assignee": "Zoe" }] }), "There is: Ada, Bob"),
            ("create_items", json!({ "items": [{ "type": "task", "title": "x", "asignee": "Bob" }] }), "unknown field `asignee`"),
            ("create_items", json!({ "items": [{ "type": "epic", "title": "x", "parent": "WEB-3" }] }), "An epic can't sit under a task"),
            ("update_items", json!({ "items": [{ "item": "WEB-1", "state": "Later" }] }), "To do"),
            ("get_item", json!({ "item": "WEB-99" }), "not found"),
            ("get_item", json!({ "item": "NOPE-1" }), "There is no project NOPE"),
            ("find_items", json!({ "fields": { "Size": "Tiny" } }), "There is: Large"),
        ] {
            let reason = app.fails(tool, args).await;
            assert!(reason.contains(hint), "{reason}");
        }
        assert_eq!(ada.order("").await.len(), 3);

        // A table there and back.
        let table = app.tool("export_csv", json!({ "sort": "number" })).await;
        let table = table.as_str().unwrap();
        assert!(table.starts_with("Key,Type,Title"), "{table}");
        let same = app.tool("import_csv", json!({ "csv": table, "preview": true })).await;
        assert_eq!(same["counts"], json!({ "created": 0, "changed": 0, "same": 3, "wrong": 0 }), "{same}");
        let csv = "Title,Type,Parent,Points,Assignee\nRefunds,Story,WEB-1,2.5,Bob\nButton,Task,Refunds,,\n";
        let done = app.tool("import_csv", json!({ "csv": csv })).await;
        assert_eq!(done["counts"]["created"], 2);
        assert_eq!(ada.get(&format!("{base}/items/5")).await.1["parent"], 4);
        let reason = app.fails("import_csv", json!({ "csv": "Title,Mood\nA,good\n" })).await;
        assert!(reason.contains("There is no field called Mood"), "{reason}");

        app.tool("reorder_item", json!({ "item": "WEB-5", "before": "WEB-1" })).await;
        assert_eq!(ada.order("").await[0], 5);
        app.tool("delete_item", json!({ "item": "WEB-5" })).await;
        let report = app.tool("sprint_report", json!({})).await;
        assert_eq!((&report["items"], &report["items_done"], &report["people"][0]["name"]), (&json!(1), &json!(1), &json!("nobody yet")));
    })
    .await;
}

#[tokio::test]
async fn ai_apps_know_code_docs_and_tests() {
    with_app(|guest| async move {
        let ada = ada_with_project(&guest).await;
        let app = App::of(&ada, true).await;
        let made = app.tool("change_api", json!({ "method": "POST", "path": "/orgs/acme/projects/WEB/repos", "body": { "name": "site", "readme": true } })).await;
        assert_eq!(made["name"], "site");
        app.tool("create_items", json!({ "items": [{ "type": "bug", "title": "Late" }] })).await;
        app.tool("save_branch", json!({ "name": "WEB-1-late", "from": "main" })).await;
        let work = Work::new(&guest, &ada, "site").await;
        work.git(&["switch", "-q", "WEB-1-late"]).await;
        work.commit("WEB-1-late", &[("src/time.txt", "one\ntwo\nthree\n")], "Tell the time, WEB-1").await;
        work.git(&["push", "-q", "origin", "WEB-1-late"]).await;

        let code = app.tool("list_code", json!({})).await;
        assert_eq!(code["repositories"][0]["git"], "http://slipway.test/git/acme/WEB/site.git");
        assert_eq!(app.tool("list_code", json!({ "repo": "site" })).await["branches"].as_array().unwrap().len(), 2);
        let commits = app.tool("list_code", json!({ "repo": "site", "commits": true, "version": "WEB-1-late" })).await;
        let sha = commits["commits"][0]["sha"].as_str().unwrap();
        let folder = app.tool("read_code", json!({ "version": "WEB-1-late" })).await;
        assert!(folder["entries"].as_array().unwrap().contains(&json!("src/")), "{folder}");
        let text = app.tool("read_code", json!({ "version": "WEB-1-late", "path": "src/time.txt", "from_line": 2, "lines": 1 })).await;
        assert_eq!(text, "src/time.txt, lines 2 to 2 of 3\n\ntwo");
        let diff = app.tool("read_changes", json!({ "commit": sha })).await;
        assert!(diff.as_str().unwrap().contains("=== src/time.txt (added, +3 -0)\n@@ -0 +1 @@\n+one"), "{diff}");

        let pull = json!({ "title": "Tell the time", "source": "WEB-1-late", "target": "main", "items": ["WEB-1"], "description": "Now." });
        assert_eq!(app.tool("create_pull_request", pull).await["number"], 1);
        let note = json!({ "number": 1, "text": "Why two?", "file": "src/time.txt", "line": 2 });
        let note = app.tool("comment_on_pull_request", note).await;
        app.tool("comment_on_pull_request", json!({ "number": 1, "text": "Because.", "answers": note["id"] })).await;
        app.fails("comment_on_pull_request", json!({ "number": 1, "text": "x", "file": "src/time.txt", "line": 9 })).await;
        let pull = app.tool("get_pull_request", json!({ "number": 1 })).await;
        assert_eq!((&pull["comments"][0]["line"], &pull["comments"][0]["code"]), (&json!("src/time.txt:2"), &json!("two")));
        assert_eq!(pull["items"], json!(["WEB-1"]));
        let item = app.tool("get_item", json!({ "item": "WEB-1" })).await;
        assert_eq!((&item["pull_requests"][0]["number"], &item["commits"][0]["sha"]), (&json!(1), &json!(sha)));
        let merge = |head: &Value| json!({ "number": 1, "head": head, "way": "merge", "finish_items": true });
        app.fails("merge_pull_request", merge(&json!("0000000000000000000000000000000000000000"))).await;
        assert_eq!(app.tool("merge_pull_request", merge(&pull["head"])).await["status"], "merged");
        assert_eq!(app.tool("get_item", json!({ "item": "WEB-1" })).await["state"], "Done");
        assert_eq!(app.tool("list_pull_requests", json!({ "status": "open" })).await.get("pull_requests"), None);
        assert_eq!(app.tool("list_runs", json!({})).await, json!({}));

        // Pages by title, with every version kept and nothing written over unseen.
        app.tool("write_page", json!({ "title": "Guides", "text": "All of them" })).await;
        app.tool("write_page", json!({ "title": "Time", "text": "One", "under": "Guides" })).await;
        let page = app.tool("read_docs", json!({ "page": "guides / time" })).await;
        assert_eq!((&page["text"], &page["rev"]), (&json!("One"), &json!(1)));
        app.fails("write_page", json!({ "page": "Time", "text": "Two" })).await;
        assert_eq!(app.tool("write_page", json!({ "page": "Time", "text": "Two", "rev": 1 })).await["rev"], 2);
        app.fails("write_page", json!({ "page": "Time", "text": "Three", "rev": 1 })).await;
        app.tool("write_page", json!({ "page": "Time", "append": "More" })).await;
        assert_eq!(app.tool("read_docs", json!({ "page": "Time" })).await["text"], "Two\n\nMore");
        assert_eq!(app.tool("read_docs", json!({})).await["pages"], json!(["Guides", "Guides / Time"]));
        assert_eq!(app.tool("read_docs", json!({ "search": "more" })).await["pages"][0]["title"], "Time");
        app.tool("delete_page", json!({ "page": "Time" })).await;

        let cases = json!({ "test_cases": [
            { "title": "Clock", "area": "Home", "steps": [{ "action": "Look", "expected": "It is right" }], "checks": ["WEB-1"] }, { "title": "Alarm" },
        ] });
        assert_eq!(app.tool("save_tests", cases).await["test_cases"][1]["number"], 2);
        assert_eq!(app.tool("list_tests", json!({ "item": "WEB-1" })).await["test_cases"][0]["checks"], json!(["WEB-1"]));
        let run = app.tool("record_tests", json!({ "start": "Release", "results": [{ "number": 1, "outcome": "failed", "note": "Late", "bug": "WEB-1" }] })).await;
        assert_eq!((&run["tally"]["failed"], &run["not_done_yet"][0]["title"]), (&json!(1), &json!("Alarm")));
        app.tool("record_tests", json!({ "run": 1, "results": [{ "number": 2, "outcome": "passed" }], "close": true })).await;
        let run = app.tool("list_test_runs", json!({ "run": 1 })).await;
        assert_eq!((&run["open"], &run["results"][1]["bug"]), (&json!(false), &json!("WEB-1")), "{run}");

        assert!(app.tool("list_notifications", json!({})).await.is_object());
        let org = app.tool("read_api", json!({ "path": "/orgs/acme" })).await;
        assert_eq!(org["members"][0]["name"], "Ada");
        // The account itself stays out of reach, and so do streams that never end.
        for path in ["/me/tokens", "/me/connections", "/events", "/auth/sso/start"] {
            app.fails("read_api", json!({ "path": path })).await;
        }
        app.fails("change_api", json!({ "method": "POST", "path": "/me/tokens", "body": { "name": "x", "can_write": true } })).await;
    })
    .await;
}

#[tokio::test]
async fn ai_apps_can_do_no_more_than_their_person() {
    with_app(|guest| async move {
        let ada = ada_with_project(&guest).await;
        let (vic, eve) = (guest.sign_up("Vic").await, guest.sign_up("Eve").await);
        ada.bring_in(&vic, "acme", "member").await;
        ada.post(
            "/orgs/acme/projects/WEB/members",
            json!({ "user_id": vic.id().await, "role": "viewer" }),
        )
        .await;
        ada.item(json!({ "type": "task", "title": "Secret" })).await;

        // Someone who may only look.
        let app = App::of(&vic, true).await;
        assert_eq!(app.tool("find_items", json!({})).await["total"], 1);
        let reason = app
            .fails("comment", json!({ "item": "WEB-1", "text": "Hi" }))
            .await;
        assert!(reason.contains("does not allow"), "{reason}");
        app.fails("read_api", json!({ "path": "/orgs/acme/audit" }))
            .await;
        // Someone from outside, who does not even learn that it exists.
        let app = App::of(&eve, true).await;
        let reason = app.fails("get_item", json!({ "item": "acme/WEB-1" })).await;
        assert_eq!(reason, "Organisation not found.");
        assert!(
            app.fails("get_item", json!({ "item": "WEB-1" }))
                .await
                .contains("There is no project WEB")
        );

        // A token that only reads shows only what reads, and can still search.
        let app = App::of(&ada, false).await;
        let tools = app.tools().await;
        assert!(tools.contains(&"find_items".into()) && !tools.contains(&"create_items".into()));
        assert_eq!(
            app.tool("find_items", json!({ "text": "Secret" })).await["total"],
            1
        );
        app.tool("export_csv", json!({})).await;
        let said = app
            .ask(
                "tools/call",
                json!({ "name": "delete_item", "arguments": { "item": "WEB-1" } }),
            )
            .await;
        assert_eq!(said.status, StatusCode::FORBIDDEN);
        assert!(
            said.challenge.contains("insufficient_scope"),
            "{}",
            said.challenge
        );
        assert_eq!(ada.order("").await, [1]);
    })
    .await;
}

// ---- Getting in ----

const VERIFIER: &str = "a-verifier-that-is-long-enough-to-be-hard-to-guess";

struct Asking {
    client_id: String,
    redirect_uri: String,
}

impl Asking {
    fn request(&self, change: Value) -> Value {
        let challenge = BASE64URL.encode(Sha256::digest(VERIFIER));
        let mut request = json!({
            "client_id": self.client_id, "redirect_uri": self.redirect_uri, "response_type": "code", "code_challenge": challenge,
            "code_challenge_method": "S256", "scope": "read write offline_access", "state": "xyz", "resource": "http://slipway.test/mcp",
        });
        request
            .as_object_mut()
            .unwrap()
            .extend(change.as_object().unwrap().clone());
        request
    }

    /// The person says yes. Gives the code.
    async fn allow(&self, who: &Client, can_write: bool) -> String {
        let body =
            json!({ "request": self.request(json!({})), "allow": true, "can_write": can_write });
        let (status, onward) = who.post("/oauth/decide", body).await;
        assert_eq!(status, StatusCode::OK, "{onward}");
        let to = reqwest::Url::parse(onward["to"].as_str().unwrap()).unwrap();
        let part = |name: &str| {
            to.query_pairs()
                .find(|(n, _)| n == name)
                .unwrap()
                .1
                .into_owned()
        };
        assert_eq!(
            (part("state"), part("iss")),
            ("xyz".into(), "http://slipway.test".into())
        );
        assert!(to.as_str().starts_with(&self.redirect_uri));
        part("code")
    }

    async fn token(&self, guest: &Client, with: &[(&str, &str)]) -> (StatusCode, Value) {
        let mut form = vec![("client_id", self.client_id.as_str())];
        form.extend(with);
        let form: Vec<String> = form
            .iter()
            .map(|(name, value)| format!("{name}={}", slipway::store::percent_encode(value)))
            .collect();
        let request = Request::post("/api/oauth/token")
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded");
        let response = guest
            .app
            .clone()
            .oneshot(request.body(Body::from(form.join("&"))).unwrap())
            .await
            .unwrap();
        let status = response.status();
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        (status, serde_json::from_slice(&bytes).unwrap())
    }

    async fn first(&self, guest: &Client, code: &str, verifier: &str) -> (StatusCode, Value) {
        let form = [
            ("grant_type", "authorization_code"),
            ("code", code),
            ("code_verifier", verifier),
            ("redirect_uri", &self.redirect_uri),
        ];
        self.token(guest, &form).await
    }

    async fn renew(&self, guest: &Client, token: &Value) -> (StatusCode, Value) {
        self.token(
            guest,
            &[
                ("grant_type", "refresh_token"),
                ("refresh_token", token.as_str().unwrap()),
            ],
        )
        .await
    }
}

#[tokio::test]
async fn people_connect_ai_apps() {
    with_app(|guest| async move {
        let ada = ada_with_project(&guest).await;
        let about = |path: &str| {
            let request = Request::get(path).body(Body::empty()).unwrap();
            let app = guest.app.clone();
            async move {
                let response = app.oneshot(request).await.unwrap();
                let status = response.status();
                let bytes = response.into_body().collect().await.unwrap().to_bytes();
                (status, serde_json::from_slice::<Value>(&bytes).unwrap_or_default())
            }
        };
        let (_, resource) = about("/.well-known/oauth-protected-resource/mcp").await;
        assert_eq!((&resource["resource"], &resource["authorization_servers"][0]), (&json!("http://slipway.test/mcp"), &json!("http://slipway.test")));
        let (_, server) = about("/.well-known/oauth-authorization-server").await;
        assert_eq!((&server["issuer"], &server["code_challenge_methods_supported"]), (&json!("http://slipway.test"), &json!(["S256"])));
        assert_eq!(about("/.well-known/openid-configuration").await.0, StatusCode::NOT_FOUND);

        // The app says who it is, and the person sees that.
        let (status, client) = guest.post("/oauth/register", json!({ "client_name": "Helper", "redirect_uris": ["http://localhost/callback"] })).await;
        assert_eq!(status, StatusCode::CREATED, "{client}");
        let app = Asking { client_id: client["client_id"].as_str().unwrap().into(), redirect_uri: "http://localhost:4321/callback".into() };
        assert_eq!(guest.post("/oauth/ask", app.request(json!({}))).await.0, StatusCode::UNAUTHORIZED);
        let (_, question) = ada.post("/oauth/ask", app.request(json!({}))).await;
        assert_eq!(question, json!({ "app": "Helper", "goes_to": "localhost", "own_computer": true, "wants_write": true }));
        assert_eq!(guest.post("/oauth/register", json!({ "redirect_uris": ["javascript:alert(1)"] })).await.1["error"], "invalid_redirect_uri");
        for wrong in [
            json!({ "redirect_uri": "http://localhost:4321/other" }), json!({ "redirect_uri": "https://evil.example/callback" }), json!({ "client_id": "nobody" }),
            json!({ "code_challenge_method": "plain" }), json!({ "code_challenge": "" }), json!({ "response_type": "token" }), json!({ "resource": "https://other.example/mcp" }),
        ] {
            assert_eq!(ada.post("/oauth/ask", app.request(wrong.clone())).await.0, StatusCode::BAD_REQUEST, "{wrong}");
        }
        // An access token can't let further apps in.
        let token = App::of(&ada, true).await.token;
        let request = Request::post("/api/oauth/decide").header(header::AUTHORIZATION, format!("Bearer {token}")).header(header::CONTENT_TYPE, "application/json");
        let body = json!({ "request": app.request(json!({})), "allow": true, "can_write": true }).to_string();
        let response = guest.app.clone().oneshot(request.body(Body::from(body)).unwrap()).await.unwrap();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
        let no = json!({ "request": app.request(json!({})), "allow": false, "can_write": true });
        assert!(ada.post("/oauth/decide", no).await.1["to"].as_str().unwrap().contains("error=access_denied"));

        // The code works once, and only for whoever began.
        let code = app.allow(&ada, true).await;
        assert_eq!(app.first(&guest, &code, "a-guess-that-is-long-enough-to-pass-the-first-look").await.1["error"], "invalid_grant");
        assert_eq!(app.first(&guest, &code, VERIFIER).await.1["error"], "invalid_grant");
        let code = app.allow(&ada, true).await;
        let (status, tokens) = app.first(&guest, &code, VERIFIER).await;
        assert_eq!((status, &tokens["scope"], &tokens["expires_in"]), (StatusCode::OK, &json!("read write"), &json!(3600)));
        let ai = App::new(&guest, tokens["access_token"].as_str().unwrap());
        ai.tool("create_items", json!({ "items": [{ "type": "task", "title": "From afar" }] })).await;
        // Its tokens are for the MCP server alone, and the one that renews is not for work.
        for (path, token) in [("/api/me", &tokens["access_token"]), ("/mcp", &tokens["refresh_token"])] {
            let method = if path == "/mcp" { Method::POST } else { Method::GET };
            let request = Request::builder().method(method).uri(path).header(header::AUTHORIZATION, format!("Bearer {}", token.as_str().unwrap()));
            let response = guest.app.clone().oneshot(request.body(Body::from("{}")).unwrap()).await.unwrap();
            assert_eq!(response.status(), StatusCode::UNAUTHORIZED, "{path}");
        }

        // Renewing gives new ones. An answer that got lost can be asked for again at once.
        let (_, next) = app.renew(&guest, &tokens["refresh_token"]).await;
        assert_eq!(app.renew(&guest, &tokens["refresh_token"]).await.0, StatusCode::OK);
        assert_eq!(app.renew(&guest, &tokens["access_token"]).await.0, StatusCode::BAD_REQUEST);
        App::new(&guest, next["access_token"].as_str().unwrap()).tool("list_projects", json!({})).await;
        let (_, connections) = ada.get("/me/connections").await;
        assert_eq!((connections.as_array().unwrap().len(), &connections[0]["name"]), (1, &json!("Helper")));
        assert!(connections[0]["last_used_at"].is_string());
        // Much later the old one is a copy that somebody took, and ends the connection.
        let earlier = mongodb::bson::DateTime::from_millis(mongodb::bson::DateTime::now().timestamp_millis() - 120_000);
        let tokens_ = ada.db.connection_tokens();
        tokens_.update_many(doc! { "used_at": { "$ne": null } }, doc! { "$set": { "used_at": earlier } }).await.unwrap();
        assert_eq!(app.renew(&guest, &tokens["refresh_token"]).await.1["error"], "invalid_grant");
        assert_eq!(app.renew(&guest, &next["refresh_token"]).await.1["error"], "invalid_grant");
        assert_eq!(ada.get("/me/connections").await.1, json!([]));
        assert_eq!(ai.ask("tools/list", json!({})).await.status, StatusCode::UNAUTHORIZED);

        // A code that is used twice takes back what came of it.
        let code = app.allow(&ada, true).await;
        assert_eq!(app.first(&guest, &code, VERIFIER).await.0, StatusCode::OK);
        assert_eq!(app.first(&guest, &code, VERIFIER).await.0, StatusCode::BAD_REQUEST);
        assert_eq!(ada.get("/me/connections").await.1, json!([]));

        // Reading only, when the person says so. And away with it.
        let code = app.allow(&ada, false).await;
        let (_, tokens) = app.first(&guest, &code, VERIFIER).await;
        assert_eq!(tokens["scope"], "read");
        let ai = App::new(&guest, tokens["access_token"].as_str().unwrap());
        assert!(!ai.tools().await.contains(&"create_items".into()));
        let bob = guest.sign_up("Bob").await;
        let id = ada.get("/me/connections").await.1[0]["id"].as_str().unwrap().to_owned();
        bob.delete(&format!("/me/connections/{id}")).await;
        assert_eq!(ai.ask("tools/list", json!({})).await.status, StatusCode::OK);
        assert_eq!(ada.delete(&format!("/me/connections/{id}")).await.0, StatusCode::NO_CONTENT);
        assert_eq!(ai.ask("tools/list", json!({})).await.status, StatusCode::UNAUTHORIZED);
        assert_eq!(app.renew(&guest, &tokens["refresh_token"]).await.0, StatusCode::BAD_REQUEST);
    })
    .await;
}

/// A web server that says who an app is, at two addresses. One of them lies.
async fn describing() -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let about = json!({ "client_id": format!("{base}/app.json"), "client_name": "Robot", "redirect_uris": ["https://robot.example/back"] });
    let say = move || async move { axum::Json(about) };
    let router = Router::new()
        .route("/app.json", axum::routing::get(say.clone()))
        .route("/lie.json", axum::routing::get(say));
    tokio::spawn(axum::serve(listener, router).into_future());
    base
}

#[tokio::test]
async fn ai_apps_can_describe_themselves() {
    let base = describing().await;
    let other = base.clone();
    with_config(
        |config| config.private_hooks = true,
        |guest| async move {
            let ada = guest.sign_up("Ada").await;
            let app = |path: &str| Asking { client_id: format!("{base}{path}"), redirect_uri: "https://robot.example/back".into() };
            let (status, question) = ada.post("/oauth/ask", app("/app.json").request(json!({ "scope": "read" }))).await;
            assert_eq!(status, StatusCode::OK, "{question}");
            assert_eq!(question, json!({ "app": "Robot", "goes_to": "robot.example", "own_computer": false, "wants_write": false }));
            assert_eq!(ada.post("/oauth/ask", app("/lie.json").request(json!({}))).await.0, StatusCode::BAD_REQUEST);
            let elsewhere = json!({ "redirect_uri": "https://evil.example/back" });
            assert_eq!(ada.post("/oauth/ask", app("/app.json").request(elsewhere)).await.0, StatusCode::BAD_REQUEST);
            let code = app("/app.json").allow(&ada, true).await;
            assert_eq!(app("/app.json").first(&guest, &code, VERIFIER).await.0, StatusCode::OK);
        },
    )
    .await;
    // The server is not to be led into its own network, nor to trust a plain connection.
    with_app(|guest| async move {
        let ada = guest.sign_up("Ada").await;
        for id in [
            format!("{other}/lie.json"),
            "https://127.0.0.1/app.json".into(),
            "http://example.com/app.json".into(),
            "https://localhost/x".into(),
        ] {
            let app = Asking {
                client_id: id.clone(),
                redirect_uri: "https://robot.example/back".into(),
            };
            assert_eq!(
                ada.post("/oauth/ask", app.request(json!({}))).await.0,
                StatusCode::BAD_REQUEST,
                "{id}"
            );
        }
    })
    .await;
}
