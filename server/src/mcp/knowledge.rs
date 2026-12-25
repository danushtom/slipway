//! Tools for docs, tests, notifications, and for everything that has no tool of its own.

use axum::http::Method;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{
    Reply,
    context::{Answer, Context, Trouble, part},
    names::Place,
};

// ---- Docs ----

/// A page with the titles of those above it, such as "Guides / Mooring".
fn full_title(pages: &[Value], page: &Value) -> String {
    let mut titles = vec![page["title"].as_str().unwrap_or_default()];
    let mut parent = &page["parent"];
    while let Some(above) = pages
        .iter()
        .find(|p| !parent.is_null() && p["id"] == *parent)
    {
        titles.push(above["title"].as_str().unwrap_or_default());
        parent = &above["parent"];
        if titles.len() > 50 {
            break;
        }
    }
    titles.reverse();
    titles.join(" / ")
}

/// Finds a page by its title, by its title with those above it, or by its id.
fn page_id(pages: &[Value], wanted: &str) -> Answer<String> {
    let wanted = wanted.trim();
    let same = |text: &str| text.to_lowercase() == wanted.to_lowercase();
    let is = |page: &&Value| page["id"] == wanted || same(&full_title(pages, page));
    let id = |page: &Value| page["id"].as_str().unwrap_or_default().to_owned();
    if let Some(page) = pages.iter().find(is) {
        return Ok(id(page));
    }
    let titled = |page: &&Value| page["title"].as_str().is_some_and(same);
    let found: Vec<&Value> = pages.iter().filter(titled).collect();
    let list = |pages_: &[&Value]| {
        let titles = pages_.iter().take(50).map(|page| full_title(pages, page));
        titles.collect::<Vec<_>>().join("; ")
    };
    match found[..] {
        [page] => Ok(id(page)),
        [] => Err(Trouble(match pages.is_empty() {
            true => "This project has no pages yet.".into(),
            false => format!(
                "There is no page {wanted}. There is: {}.",
                list(&pages.iter().collect::<Vec<_>>())
            ),
        })),
        _ => Err(Trouble(format!(
            "Several pages are called {wanted}. Say which: {}.",
            list(&found)
        ))),
    }
}

async fn all_pages(context: &Context, place: &Place) -> Answer<Vec<Value>> {
    context.get(&place.at("/pages")).await
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReadDocs {
    /// Key of the project, if there are several.
    project: Option<String>,
    /// Title of the page to read, such as "Mooring" or "Guides / Mooring".
    page: Option<String>,
    /// Finds pages that say this.
    search: Option<String>,
}

pub async fn read_docs(context: &Context, args: ReadDocs) -> Answer<Reply> {
    let place = context.place(args.project.as_deref()).await?;
    if let Some(words) = args
        .search
        .as_deref()
        .filter(|words| !words.trim().is_empty())
    {
        let found: Vec<Value> = context
            .get(&place.at(&format!("/pages/search?q={}", part(words))))
            .await?;
        let found: Vec<Value> = found
            .iter()
            .map(|hit| json!({ "id": hit["id"], "title": hit["title"], "part": hit["part"] }))
            .collect();
        return Ok(
            json!({ "pages": found, "note": found.is_empty().then_some("No page says that.") })
                .into(),
        );
    }
    let pages = all_pages(context, &place).await?;
    let Some(wanted) = &args.page else {
        let titles: Vec<String> = pages.iter().map(|page| full_title(&pages, page)).collect();
        return Ok(json!({ "pages": titles, "note": titles.is_empty().then_some("There are no pages yet.") }).into());
    };
    let id = page_id(&pages, wanted)?;
    let page: Value = context.get(&place.at(&format!("/pages/{id}"))).await?;
    Ok(json!({
        "title": full_title(&pages, &page), "rev": page["rev"], "changed": page["updated_at"], "changed_by": page["updated_by_name"],
        "url": place.link(context, &format!("docs/{id}")), "text": page["body"],
    })
    .into())
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WritePage {
    /// Key of the project, if there are several.
    project: Option<String>,
    /// Title of a page that is there, to change it. Leave it out for a new page.
    page: Option<String>,
    /// Title of the new page, or a new title.
    title: Option<String>,
    /// The whole text in Markdown. For a page that is there, send its rev along.
    text: Option<String>,
    /// Text to add at the end of a page that is there.
    append: Option<String>,
    /// The rev that read_docs gave. If somebody changed the page since, nothing is saved.
    rev: Option<i64>,
    /// Title of the page it goes under, or "none" for the top level.
    under: Option<String>,
}

pub async fn write_page(context: &Context, args: WritePage) -> Answer<Reply> {
    let place = context.place(args.project.as_deref()).await?;
    let project = context.project(place).await?;
    let place = &project.place;
    let pages = all_pages(context, place).await?;
    let under = match args.under.as_deref() {
        Some(name) if name.trim().eq_ignore_ascii_case("none") => Some(Value::Null),
        Some(name) => Some(page_id(&pages, name)?.into()),
        None => None,
    };
    let page: Value = match &args.page {
        None => {
            let title = args.title.as_deref().ok_or("A new page needs a title.")?;
            let text = args.text.or(args.append).unwrap_or_default();
            let body = json!({ "title": title, "body": text, "parent": under, "mentions": project.mentions(&text) });
            context
                .send(Method::POST, &place.at("/pages"), &body)
                .await?
        }
        Some(wanted) => {
            let path = place.at(&format!("/pages/{}", page_id(&pages, wanted)?));
            let mut body = json!({});
            if let Some(title) = &args.title {
                body["title"] = title.as_str().into();
            }
            if let Some(under) = under {
                body["parent"] = under;
            }
            let old: Value = context.get(&path).await?;
            body["rev"] = json!(args.rev.or(old["rev"].as_i64()));
            match (args.text, args.append) {
                (Some(_), Some(_)) => return Err("Give either text or append, not both.".into()),
                (Some(_), None) if args.rev.is_none() => {
                    return Err("Read the page first, and send its rev along with the new text. Otherwise what others wrote could be lost.".into());
                }
                (Some(text), None) => body["body"] = text.into(),
                (None, Some(more)) => {
                    let old = old["body"].as_str().unwrap_or_default();
                    body["body"] = format!("{old}\n\n{more}").trim().into();
                }
                (None, None) => {}
            }
            if let Some(text) = body["body"].as_str() {
                body["mentions"] = json!(project.mentions(text));
            }
            context.send(Method::PATCH, &path, &body).await?
        }
    };
    let id = page["id"].as_str().unwrap_or_default();
    Ok(json!({ "title": page["title"], "rev": page["rev"], "url": place.link(context, &format!("docs/{id}")) }).into())
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WhichPage {
    /// Key of the project, if there are several.
    project: Option<String>,
    /// Title of the page, such as "Mooring" or "Guides / Mooring".
    page: String,
}

pub async fn delete_page(context: &Context, args: WhichPage) -> Answer<Reply> {
    let place = context.place(args.project.as_deref()).await?;
    let id = page_id(&all_pages(context, &place).await?, &args.page)?;
    context
        .send::<Value>(
            Method::DELETE,
            &place.at(&format!("/pages/{id}")),
            &Value::Null,
        )
        .await?;
    Ok(Reply::text(format!("Deleted the page {}.", args.page)))
}

// ---- Tests ----

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ListTests {
    /// Key of the project, if there are several.
    project: Option<String>,
    /// Words the title contains.
    text: Option<String>,
    /// Only those of this area.
    area: Option<String>,
    /// Key of a work item, for the tests that check it.
    item: Option<String>,
    /// "next" from the answer before.
    after: Option<String>,
}

pub async fn list_tests(context: &Context, args: ListTests) -> Answer<Reply> {
    let place = context.place(args.project.as_deref()).await?;
    let project = context.project(place).await?;
    let item = args
        .item
        .as_deref()
        .map(|key| project.number(key))
        .transpose()?;
    let mut path = project.place.at("/tests?");
    for (name, value) in [
        ("q", args.text),
        ("area", args.area),
        ("item", item.map(|n| n.to_string())),
        ("after", args.after),
    ] {
        if let Some(value) = value {
            path.push_str(&format!("{name}={}&", part(&value)));
        }
    }
    let page: Value = context.get(path.trim_end_matches(['?', '&'])).await?;
    let cases = page["items"].as_array().into_iter().flatten().map(|case| {
        let items = case["items"].as_array().into_iter().flatten().filter_map(Value::as_i64);
        json!({
            "number": case["number"], "title": case["title"], "area": case["area"], "steps": case["steps"],
            "checks": items.map(|n| project.key(n)).collect::<Vec<_>>(),
        })
    });
    let cases: Vec<Value> = cases.collect();
    let areas: Vec<String> = context.get(&project.place.at("/tests/areas")).await?;
    Ok(json!({ "test_cases": cases, "next": page["next"], "areas": areas }).into())
}

#[derive(Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Step {
    /// What to do.
    action: String,
    /// What should happen then.
    #[serde(default)]
    expected: String,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TestCase {
    /// Number of a test case that is there, to change it.
    number: Option<i64>,
    /// A new test case needs one.
    title: Option<String>,
    /// The part of the product it is about.
    area: Option<String>,
    /// All its steps. They take the place of the ones it has.
    steps: Option<Vec<Step>>,
    /// Keys of all work items it checks. They take the place of the ones it has.
    checks: Option<Vec<String>>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SaveTests {
    /// Key of the project, if there are several.
    project: Option<String>,
    test_cases: Vec<TestCase>,
}

pub async fn save_tests(context: &Context, args: SaveTests) -> Answer<Reply> {
    let place = context.place(args.project.as_deref()).await?;
    let project = context.project(place).await?;
    let mut cases = Vec::new();
    for case in &args.test_cases {
        let items = case.checks.as_ref().map(|keys| {
            keys.iter()
                .map(|key| project.number(key))
                .collect::<Answer<Vec<_>>>()
        });
        cases.push(json!({
            "number": case.number, "title": case.title, "area": case.area, "steps": case.steps, "items": items.transpose()?,
        }));
    }
    let path = project.place.at("/tests/batch");
    let done: Vec<Value> = context
        .send(Method::POST, &path, &json!({ "cases": cases }))
        .await?;
    let done = done.iter().zip(&args.test_cases);
    let done: Vec<Value> = done.map(|(done, case)| json!({ "number": done["number"], "title": case.title, "outcome": done["outcome"] })).collect();
    Ok(json!({ "test_cases": done }).into())
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ListTestRuns {
    /// Key of the project, if there are several.
    project: Option<String>,
    /// Number of one run, for its cases and results.
    run: Option<i64>,
    /// "next" from the answer before.
    after: Option<String>,
}

pub async fn list_test_runs(context: &Context, args: ListTestRuns) -> Answer<Reply> {
    let place = context.place(args.project.as_deref()).await?;
    let show = |run: &Value| json!({ "number": run["number"], "name": run["name"], "open": run["open"], "started_by": run["created_by_name"], "created": run["created_at"], "tally": run["tally"] });
    if let Some(number) = args.run {
        let run: Value = context
            .get(&place.at(&format!("/test-runs/{number}")))
            .await?;
        let mut answer = show(&run);
        let results = run["results"].as_array().into_iter().flatten().map(|r| {
            let bug = r["bug"].as_i64().map(|n| format!("{}-{n}", place.key));
            json!({ "number": r["number"], "title": r["title"], "area": r["area"], "steps": r["steps"], "outcome": r["outcome"], "note": r["note"], "bug": bug, "by": r["by_name"], "at": r["at"] })
        });
        answer["results"] = results.collect();
        return Ok(answer.into());
    }
    let after = args
        .after
        .map(|after| format!("?after={}", part(&after)))
        .unwrap_or_default();
    let page: Value = context
        .get(&place.at(&format!("/test-runs{after}")))
        .await?;
    let runs: Vec<Value> = page["items"]
        .as_array()
        .into_iter()
        .flatten()
        .map(show)
        .collect();
    Ok(json!({ "test_runs": runs, "next": page["next"] }).into())
}

#[derive(Clone, Copy, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Outcome {
    Passed,
    Failed,
    /// Could not be tried because of something else.
    Blocked,
    Skipped,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TestResult {
    /// Number of the test case.
    number: i64,
    outcome: Outcome,
    /// What was seen.
    note: Option<String>,
    /// Key of the bug that was reported for it.
    bug: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RecordTests {
    /// Key of the project, if there are several.
    project: Option<String>,
    /// Name for a new test run, which this starts.
    start: Option<String>,
    /// Areas the new run goes through. All of them if left out.
    #[serde(default)]
    areas: Vec<String>,
    /// Number of the run that is there, to write down results in.
    run: Option<i64>,
    #[serde(default)]
    results: Vec<TestResult>,
    /// true closes the run, false opens it again.
    close: Option<bool>,
}

pub async fn record_tests(context: &Context, args: RecordTests) -> Answer<Reply> {
    let place = context.place(args.project.as_deref()).await?;
    let project = context.project(place).await?;
    let place = &project.place;
    let run: Value = match (&args.start, args.run) {
        (Some(name), None) => {
            let body = json!({ "name": name, "areas": args.areas });
            context
                .send(Method::POST, &place.at("/test-runs"), &body)
                .await?
        }
        (None, Some(number)) => {
            context
                .get(&place.at(&format!("/test-runs/{number}")))
                .await?
        }
        _ => return Err("Give either start, for a new run, or the number of a run.".into()),
    };
    let at = place.at(&format!("/test-runs/{}", run["number"]));
    let set = async |open: bool| {
        context
            .send::<Value>(Method::PATCH, &at, &json!({ "open": open }))
            .await
    };
    if args.close == Some(false) {
        set(true).await?;
    }
    for (count, result) in args.results.iter().enumerate() {
        let explain = |Trouble(reason)| {
            Trouble(format!(
                "Test {}: {reason} The {count} before it are written down.",
                result.number
            ))
        };
        let cases = run["results"].as_array().into_iter().flatten();
        let case = cases
            .filter(|r| r["number"] == result.number)
            .find_map(|r| r["case_id"].as_str());
        let case = case.ok_or_else(|| explain("It is not in this run.".into()))?;
        let bug = result
            .bug
            .as_deref()
            .map(|key| project.number(key))
            .transpose()
            .map_err(explain)?;
        let body = json!({ "outcome": result.outcome, "note": result.note.as_deref().unwrap_or_default(), "bug": bug });
        context
            .send::<Value>(Method::PUT, &format!("{at}/results/{case}"), &body)
            .await
            .map_err(explain)?;
    }
    if args.close == Some(true) {
        set(false).await?;
    }
    let run: Value = context.get(&at).await?;
    let cases = run["results"].as_array().into_iter().flatten();
    let left = cases
        .filter(|r| r["outcome"].is_null())
        .map(|r| json!({ "number": r["number"], "title": r["title"] }));
    let left: Vec<Value> = left.collect();
    Ok(json!({ "run": run["number"], "name": run["name"], "open": run["open"], "tally": run["tally"], "not_done_yet": left }).into())
}

// ---- Notifications ----

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ListNotifications {
    /// Only those that were not read yet.
    #[serde(default)]
    unread: bool,
}

pub async fn list_notifications(context: &Context, args: ListNotifications) -> Answer<Reply> {
    let page: Value = context.get("/notifications?limit=50").await?;
    let all = page["items"].as_array().into_iter().flatten();
    let some = all.filter(|n| !args.unread || n["read"] == false).map(|n| {
        let path = n["path"].as_str().unwrap_or_default();
        let key = path.rsplit('/').next().unwrap_or_default();
        let about = match n["number"].as_i64() {
            Some(number) if number > 0 => json!(format!("{key}-{number}")),
            _ => n["label"].clone(),
        };
        json!({ "id": n["id"], "about": about, "title": n["title"], "reason": n["reason"], "detail": n["detail"], "by": n["actor_name"], "at": n["created_at"], "read": n["read"] })
    });
    let some: Vec<Value> = some.collect();
    Ok(json!({ "unread": page["unread"], "notifications": some }).into())
}

// ---- Everything else ----

/// What tools must not reach: streams that never end, and what belongs to other programs.
fn check_path(path: &str) -> Answer<()> {
    let plain = path.split('?').next().unwrap_or_default();
    let closed = ["/events", "/auth", "/runner", "/invitations"];
    let is_closed = |start: &str| plain == start || plain.starts_with(&format!("{start}/"));
    if !path.starts_with('/') || closed.into_iter().any(is_closed) {
        return Err(Trouble(format!(
            "{path} can't be used from here. An address looks like /orgs/acme/projects/WEB/packages."
        )));
    }
    Ok(())
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReadApi {
    /// The address, such as "/orgs/acme/projects/WEB/packages".
    path: String,
}

pub async fn read_api(context: &Context, args: ReadApi) -> Answer<Reply> {
    const MAX: usize = 100_000;
    check_path(&args.path)?;
    let bytes = context
        .raw(
            Method::GET,
            &args.path,
            "application/json",
            Default::default(),
        )
        .await?;
    let mut text = String::from_utf8(bytes.to_vec())
        .map_err(|_| Trouble("The answer is not a text.".into()))?;
    if text.len() > MAX {
        text = text.chars().take(MAX).collect::<String>() + "\n\n[There is more.]";
    }
    Ok(Reply::text(text))
}

#[derive(Clone, Copy, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "UPPERCASE")]
pub enum Verb {
    Post,
    Put,
    Patch,
    Delete,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ChangeApi {
    method: Verb,
    /// The address, such as "/orgs/acme/invitations".
    path: String,
    /// What to send, as JSON.
    #[serde(default)]
    body: Value,
}

pub async fn change_api(context: &Context, args: ChangeApi) -> Answer<Reply> {
    check_path(&args.path)?;
    let method = match args.method {
        Verb::Post => Method::POST,
        Verb::Put => Method::PUT,
        Verb::Patch => Method::PATCH,
        Verb::Delete => Method::DELETE,
    };
    let answer: Value = context.send(method, &args.path, &args.body).await?;
    Ok(match answer {
        Value::Null => Reply::text("Done."),
        answer => answer.into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages_are_found_by_title() {
        let page = |id: &str, title: &str, parent: Option<&str>| json!({ "id": id, "title": title, "parent": parent });
        let pages = [
            page("a", "Guides", None),
            page("b", "Mooring", Some("a")),
            page("c", "Old", None),
            page("d", "Mooring", Some("c")),
        ];
        assert_eq!(page_id(&pages, "guides").unwrap(), "a");
        assert_eq!(page_id(&pages, "Old / Mooring").unwrap(), "d");
        assert_eq!(page_id(&pages, "b").unwrap(), "b");
        assert!(
            page_id(&pages, "Mooring")
                .unwrap_err()
                .0
                .contains("Guides / Mooring; Old / Mooring")
        );
        assert!(
            page_id(&pages, "x")
                .unwrap_err()
                .0
                .contains("There is no page x")
        );
    }

    #[test]
    fn some_addresses_are_closed() {
        for path in [
            "/events",
            "/events?x",
            "/auth/logout",
            "/runner/claim",
            "orgs",
            "/invitations/abc/accept",
        ] {
            assert!(check_path(path).is_err(), "{path}");
        }
        assert!(check_path("/orgs/acme/invitations").is_ok());
    }
}
