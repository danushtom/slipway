//! The build machines of a server, which any organisation may use.

use super::*;
use mongodb::bson::DateTime;
use slipway::{hosted, models::Runner};

/// A build machine of the server itself, as `slipway add-build-machine` makes one.
async fn shared_machine(guest: &Client, name: &str) -> TestRunner {
    let token = format!("slipway_runner_{}", slipway::auth::new_token());
    let runner = Runner {
        id: ObjectId::new(),
        org_id: None,
        name: name.into(),
        token: slipway::auth::digest(&token),
        labels: vec![],
        version: String::new(),
        created_at: DateTime::now(),
        seen_at: None,
    };
    guest.state.db.runners().insert_one(runner).await.unwrap();
    TestRunner {
        app: guest.app.clone(),
        token,
    }
}

#[tokio::test]
async fn build_machines() {
    with_app(|guest| async move {
        const ONE: &str = "jobs: { build: { steps: [ls], secrets: [KEY], timeout: 90 } }";
        const LABEL: &str = "jobs: { build: { steps: [ls], runs_on: big } }";
        let state = guest.state.clone();
        let offers = async || hosted::next(&state, &[]).await.unwrap().len();
        // Somebody with an organisation, a project, a secret and a pipeline that runs.
        let start = async |who: &Client, org: &str, secret: &str| {
            if who.get(&format!("/orgs/{org}")).await.0 != StatusCode::OK {
                who.post("/orgs", json!({ "name": org, "slug": org })).await;
            }
            let project = json!({ "name": "Site", "key": "WEB" });
            who.post(&format!("/orgs/{org}/projects"), project).await;
            let base = format!("/orgs/{org}/projects/WEB");
            who.post(&format!("{base}/repos"), json!({ "name": "site" }))
                .await;
            let secret = json!({ "name": "KEY", "value": secret });
            who.post(&format!("{base}/secrets"), secret).await;
            let work = Work::in_org(&guest, who, org, "site").await;
            work.commit("main", &[(".slipway.yml", ONE)], "Start").await;
            work.push("main").await;
            (base, work)
        };
        let about = async |who: &Client, org: &str| {
            who.get(&format!("/orgs/{org}")).await.1["build_machines"].clone()
        };
        let waits_for = async |who: &Client, base: &str| {
            let run = who.get(&format!("{base}/runs/1")).await.1;
            run["jobs"][0]["waits_for"]
                .as_str()
                .unwrap_or_default()
                .to_owned()
        };
        // As if the runner had last been heard some minutes ago.
        let pass = async |job: &Value, minutes: i64| {
            let id = ObjectId::parse_str(job["id"].as_str().unwrap()).unwrap();
            let then = DateTime::from_millis(DateTime::now().timestamp_millis() - minutes * 60_000);
            let set = doc! { "$set": { "heard_at": then } };
            state
                .db
                .jobs()
                .update_one(doc! { "_id": id }, set)
                .await
                .unwrap();
        };

        let ada = guest.sign_up("Ada").await;
        let (acme, work) = start(&ada, "acme", "ada's secret").await;
        // Without any such machine there is nothing to see of it.
        assert!(about(&ada, "acme").await.is_null());
        assert_eq!(waits_for(&ada, &acme).await, "");
        let machine = shared_machine(&guest, "alpha").await;
        assert_eq!(
            about(&ada, "acme").await,
            json!({ "enabled": true, "used_minutes": 0 })
        );
        assert!(waits_for(&ada, &acme).await.contains("can be reached"));
        let now = doc! { "$set": { "seen_at": DateTime::now() } };
        state
            .db
            .runners()
            .update_many(doc! { "name": "alpha" }, now)
            .await
            .unwrap();
        assert!(waits_for(&ada, &acme).await.contains("in a moment"));

        // It works for everyone, and each job gets what belongs to it and nothing else.
        let eve = guest.sign_up("Eve").await;
        let (theirs, _) = start(&eve, "evil", "eve's secret").await;
        let first = machine.claim(&[]).await;
        let second = machine.claim(&[]).await;
        assert_eq!(first["secrets"], json!({ "KEY": "ada's secret" }));
        assert_eq!(second["secrets"], json!({ "KEY": "eve's secret" }));
        assert!(first["repo"].as_str().unwrap().contains("/acme/"));
        // Nobody keeps a machine for longer than an hour.
        assert_eq!(first["timeout_minutes"], 60);
        // One machine does not get into the jobs of another.
        let other = shared_machine(&guest, "beta").await;
        assert_eq!(other.finish(&first, true).await, StatusCode::CONFLICT);

        // The free plan has one at a time. Others are not kept waiting by that.
        work.commit("main", &[("a.txt", "a")], "Next").await;
        work.push("main").await;
        assert_eq!(offers().await, 0);
        let run = ada.get(&format!("{acme}/runs/2")).await.1;
        assert!(
            run["jobs"][0]["waits_for"]
                .as_str()
                .unwrap()
                .contains("one job at a time")
        );

        // Real time counts, each time the runner reports and once at the end.
        let report = format!("jobs/{}/report", first["id"].as_str().unwrap());
        pass(&first, 10).await;
        assert_eq!(
            machine.post(&report, json!({})).await,
            StatusCode::NO_CONTENT
        );
        assert_eq!(
            machine.post(&report, json!({})).await,
            StatusCode::NO_CONTENT
        );
        pass(&first, 5).await;
        assert_eq!(machine.finish(&first, true).await, StatusCode::NO_CONTENT);
        assert_eq!(about(&ada, "acme").await["used_minutes"], 16);
        assert_eq!(about(&eve, "evil").await["used_minutes"], 0);

        // Deleting the project does not bring minutes back, and a second free organisation
        // of the same person shares them.
        assert_eq!(ada.delete(&acme).await.0, StatusCode::NO_CONTENT);
        let (more, _) = start(&ada, "acme-two", "x").await;
        assert_eq!(about(&ada, "acme-two").await["used_minutes"], 16);
        let third = machine.claim(&[]).await;
        pass(&third, 90).await;
        let report = format!("jobs/{}/report", third["id"].as_str().unwrap());
        machine.post(&report, json!({})).await;
        let run = ada.get(&format!("{more}/runs/1")).await.1;
        assert_eq!(run["status"], "failed");
        assert!(
            run["jobs"][0]["error"]
                .as_str()
                .unwrap()
                .contains("used up"),
            "{run}"
        );
        assert_eq!(machine.post(&report, json!({})).await, StatusCode::CONFLICT);
        ada.post(&format!("{more}/runs"), json!({ "repo": "site" }))
            .await;
        assert_eq!(offers().await, 0);

        // More minutes on a larger plan, which are the organisation's own.
        ada.put("/orgs/acme-two/plan", json!({ "plan": "team" }))
            .await;
        assert_eq!(about(&ada, "acme-two").await["used_minutes"], 0);

        // Whoever has a runner of their own that is there and suits, uses that.
        machine.finish(&second, true).await;
        eve.post(&format!("{theirs}/runs"), json!({ "repo": "site" }))
            .await;
        let before = offers().await;
        assert!(before > 0);
        let made = eve
            .post("/orgs/evil/runners", json!({ "name": "mine" }))
            .await
            .1;
        let own = TestRunner {
            app: guest.app.clone(),
            token: made["token"].as_str().unwrap().into(),
        };
        assert_eq!(offers().await, before, "it has never been there");
        let mine = own.claim(&[]).await;
        own.finish(&mine, true).await;
        assert_eq!(
            about(&eve, "evil").await["used_minutes"],
            1,
            "their own is not counted"
        );
        eve.post(&format!("{theirs}/runs"), json!({ "repo": "site" }))
            .await;
        assert_eq!(offers().await, before - 1);
        let gone = doc! { "$set": { "seen_at": DateTime::from_millis(0) } };
        state
            .db
            .runners()
            .update_many(doc! { "name": "mine" }, gone)
            .await
            .unwrap();
        assert_eq!(offers().await, before);

        // An organisation can keep its code on its own machines. That is for its admins to say.
        let off = json!({ "enabled": false });
        assert_eq!(
            ada.put("/orgs/evil/build-machines", off.clone()).await.0,
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            eve.put("/orgs/evil/build-machines", off).await.0,
            StatusCode::OK
        );
        assert_eq!(offers().await, before - 1);

        // Shared machines are no business of any organisation.
        assert_eq!(
            eve.get("/orgs/evil/runners")
                .await
                .1
                .as_array()
                .unwrap()
                .len(),
            1
        );
        let shared = state
            .db
            .runners()
            .find_one(doc! { "name": "alpha" })
            .await
            .unwrap()
            .unwrap();
        eve.delete(&format!("/orgs/evil/runners/{}", shared.id.to_hex()))
            .await;
        assert!(
            state
                .db
                .runners()
                .find_one(doc! { "name": "alpha" })
                .await
                .unwrap()
                .is_some()
        );

        // A label nobody has is said to be missing.
        eve.put("/orgs/evil/build-machines", json!({ "enabled": true }))
            .await;
        let work = Work::in_org(&guest, &eve, "evil", "site").await;
        work.git(&["pull", "origin", "main"]).await;
        work.commit("main", &[(".slipway.yml", LABEL)], "Label")
            .await;
        work.push("main").await;
        let run = eve.page(&format!("{theirs}/runs")).await[0]["number"].clone();
        let run = eve.get(&format!("{theirs}/runs/{run}")).await.1;
        assert!(
            run["jobs"][0]["waits_for"]
                .as_str()
                .unwrap()
                .contains("label big"),
            "{run}"
        );
    })
    .await;
}
