//! Tools for projects, work items and sprints.

use std::collections::{BTreeMap, HashMap};

use axum::http::Method;
use base64::{Engine, prelude::BASE64_STANDARD};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::{
    Reply,
    context::{Answer, Context, Trouble, part},
    names::{Priority, Project, today},
};
use crate::sheet;

/// Items in one call, as many as the API takes at once.
const MAX_ITEMS: usize = 100;
const MAX_ROWS: usize = 2000;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Nothing {}

pub async fn list_projects(context: &Context, _: Nothing) -> Answer<Reply> {
    let me: Value = context.get("/me").await?;
    let orgs = context
        .projects()
        .await?
        .into_iter()
        .map(|(org, projects)| {
            let slug = org["slug"].as_str().unwrap_or_default();
            let projects = projects.iter().map(|project| {
                let key = project["key"].as_str().unwrap_or_default();
                json!({
                    "key": key,
                    "name": project["name"],
                    "description": project["description"],
                    "your_role": project["role"],
                    "url": format!("{}/o/{slug}/p/{key}", context.base_url),
                })
            });
            json!({
                "organisation": slug,
                "name": org["name"],
                "your_role": org["role"],
                "projects": projects.collect::<Vec<_>>(),
            })
        });
    let orgs: Vec<Value> = orgs.collect();
    Ok(json!({
        "you": { "name": me["name"], "email": me["email"] },
        "can_write": context.can_write(),
        "today": today(),
        "organisations": orgs,
    })
    .into())
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WhichProject {
    /// Key of the project, such as "WEB", or "acme/WEB" when two organisations have one. Can
    /// be left out when there is only one project.
    project: Option<String>,
}

pub async fn get_project(context: &Context, args: WhichProject) -> Answer<Reply> {
    let place = context.place(args.project.as_deref()).await?;
    let project = context.project(place).await?;
    let place = &project.place;
    let progress: Vec<Value> = context.get(&place.at("/sprints/progress")).await?;
    let repos: Vec<Value> = context.get(&place.at("/repos")).await?;
    let queries: Vec<Value> = context.get(&place.at("/queries")).await?;
    let about = &project.about;
    let state_name = |id: &String| project.state(id).ok().map(|s| s.name.clone());
    let states = about.states.iter().map(|state| {
        json!({
            "name": state.name,
            "means": state.category,
            // Only when the workflow does not allow every move.
            "can_move_to": state.next.iter().filter_map(state_name).collect::<Vec<_>>(),
        })
    });
    let members = about.members.iter();
    let members = members.map(
        |p| json!({ "name": p.name, "email": p.email, "position": p.position, "role": p.role }),
    );
    let fields = about.fields.iter().map(|field| {
        json!({
            "name": field.name,
            "kind": field.kind,
            "options": field.options.iter().map(|o| o.name.as_str()).collect::<Vec<_>>(),
            "only_for": field.types,
        })
    });
    let today = today();
    let sprints = project.sprints.iter().map(|sprint| {
        let sums = progress
            .iter()
            .find(|p| p["sprint_id"] == sprint.id.as_str());
        json!({
            "name": sprint.name,
            "start": sprint.start,
            "end": sprint.end,
            "goal": sprint.goal,
            "current": (sprint.start <= today && sprint.end >= today).then_some(true),
            "items": sums.map(|p| &p["total"]),
            "items_done": sums.map(|p| &p["done"]),
        })
    });
    let names = |list: &[Value]| list.iter().map(|v| v["name"].clone()).collect::<Vec<_>>();
    Ok(json!({
        "project": format!("{}/{}", place.org, place.key),
        "name": about.name,
        "description": about.description,
        "your_role": about.role,
        "url": place.link(context, "board"),
        "today": today,
        "types": "epic > feature > story or bug > task: each goes under one further left",
        "states": states.collect::<Vec<_>>(),
        "members": members.collect::<Vec<_>>(),
        "sprints": sprints.collect::<Vec<_>>(),
        "own_fields": fields.collect::<Vec<_>>(),
        "saved_queries": names(&queries),
        "repositories": names(&repos),
    })
    .into())
}

// ---- Finding ----

#[derive(Clone, Copy, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Epic,
    Feature,
    Story,
    Bug,
    Task,
}

#[derive(Clone, Copy, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Stage {
    /// Not begun.
    Todo,
    /// Being worked on.
    Active,
    Done,
}

#[derive(Clone, Copy, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Order {
    /// What comes first in the backlog.
    Backlog,
    Title,
    Priority,
    Points,
    Created,
    Updated,
    Number,
}

#[derive(Default, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Filters {
    /// Key of the project, if there are several.
    project: Option<String>,
    /// Words the title contains.
    text: Option<String>,
    /// Any of these types.
    types: Vec<Kind>,
    /// Any of these states, by name.
    states: Vec<String>,
    /// Any of these stages, whatever the project calls its states. ["todo", "active"] finds
    /// all open work.
    stages: Vec<Stage>,
    /// A name or email address, "me", or "none" for items nobody has.
    assignee: Option<String>,
    /// A name, "current", "next", or "none" for items in no sprint.
    sprint: Option<String>,
    /// Key of an item, for those right under it, or "none" for those under nothing.
    parent: Option<String>,
    /// Any of these tags.
    tags: Vec<String>,
    /// Any of these priorities.
    priorities: Vec<Priority>,
    /// Own fields of the project and the value each must have.
    fields: BTreeMap<String, Value>,
    /// Only items that changed in the last so many days.
    updated_within_days: Option<i64>,
    /// Only items made in the last so many days.
    created_within_days: Option<i64>,
    /// Name of a saved query to start from. The other filters narrow it down.
    query: Option<String>,
    /// What to sort by. The backlog's order if left out.
    sort: Option<Order>,
    /// Highest or newest first.
    descending: bool,
    /// How many items to return, up to 100. 50 if left out. Not used by export_csv.
    limit: Option<u32>,
    /// "next" from the answer before.
    after: Option<String>,
}

fn is_none(name: &str) -> bool {
    name.trim().eq_ignore_ascii_case("none")
}

/// The filters as a query, with names turned into what the API goes by.
async fn definition(context: &Context, project: &Project, filters: &Filters) -> Answer<Value> {
    let mut conditions = Vec::new();
    let mut need = |field: &str, test: &str, values: Vec<Value>| {
        conditions.push(json!({ "field": field, "test": test, "values": values }));
    };
    if let Some(text) = filters
        .text
        .as_deref()
        .filter(|text| !text.trim().is_empty())
    {
        match project.number(text) {
            Ok(number) if text.contains('-') => need("number", "is", vec![number.into()]),
            _ => need("title", "contains", vec![text.trim().into()]),
        }
    }
    let list = |values: &[Kind]| values.iter().map(|v| json!(v)).collect::<Vec<_>>();
    if !filters.types.is_empty() {
        need("type", "is", list(&filters.types));
    }
    if !filters.states.is_empty() {
        let ids = filters
            .states
            .iter()
            .map(|s| Ok(project.state(s)?.id.clone().into()));
        need("state", "is", ids.collect::<Answer<_>>()?);
    }
    if !filters.stages.is_empty() {
        need(
            "category",
            "is",
            filters.stages.iter().map(|s| json!(s)).collect(),
        );
    }
    if let Some(name) = &filters.assignee {
        let id = match is_none(name) {
            true => Value::Null,
            false => project.person(name)?.id.clone().into(),
        };
        need("assignee", "is", vec![id]);
    }
    if let Some(name) = &filters.sprint {
        let id = match is_none(name) {
            true => Value::Null,
            false => project.sprint(name)?.id.clone().into(),
        };
        need("sprint", "is", vec![id]);
    }
    match &filters.parent {
        Some(key) if is_none(key) => need("parent", "empty", vec![]),
        Some(key) => need("parent", "is", vec![project.number(key)?.into()]),
        None => {}
    }
    if !filters.tags.is_empty() {
        need(
            "tags",
            "is",
            filters.tags.iter().map(|t| json!(t)).collect(),
        );
    }
    if !filters.priorities.is_empty() {
        let numbers = filters.priorities.iter().map(|p| p.number().into());
        need("priority", "is", numbers.collect());
    }
    for (field, days) in [
        ("updated", filters.updated_within_days),
        ("created", filters.created_within_days),
    ] {
        if let Some(days) = days {
            need(field, "within", vec![days.into()]);
        }
    }
    for (id, value) in project.fields(filters.fields.clone())? {
        match value {
            Value::Null => need(&format!("field:{id}"), "empty", vec![]),
            value => need(&format!("field:{id}"), "is", vec![value]),
        }
    }
    let mut definition = json!({ "match": "all", "conditions": conditions });
    if let Some(name) = &filters.query {
        let saved: Vec<Value> = context.get(&project.place.at("/queries")).await?;
        let is = |q: &&Value| {
            q["name"]
                .as_str()
                .is_some_and(|n| n.eq_ignore_ascii_case(name))
        };
        let query = saved.iter().find(is).ok_or_else(|| {
            let names: Vec<&str> = saved.iter().filter_map(|q| q["name"].as_str()).collect();
            Trouble(format!(
                "There is no saved query {name}. There is: {}.",
                names.join(", ")
            ))
        })?;
        let mut whole = query["definition"].clone();
        let old = whole["conditions"].as_array_mut();
        if !conditions.is_empty() {
            let old = old.ok_or("The saved query can't be read.")?;
            if old.len() > 1 && query["definition"]["match"] == "any" {
                return Err("This query finds items that meet any of its conditions, so it can't be narrowed down. Use it without other filters.".into());
            }
            old.append(&mut conditions);
            whole["match"] = "all".into();
        }
        definition = whole;
    }
    if let Some(order) = filters.sort {
        let field = match order {
            Order::Backlog => json!("rank"),
            order => json!(order),
        };
        definition["sort"] = json!({ "field": field, "descending": filters.descending });
    }
    Ok(definition)
}

pub async fn find_items(context: &Context, filters: Filters) -> Answer<Reply> {
    let place = context.place(filters.project.as_deref()).await?;
    let project = context.project(place).await?;
    let body = json!({
        "definition": definition(context, &project, &filters).await?,
        "today": today(),
        "limit": filters.limit.unwrap_or(50).clamp(1, 100),
        "after": filters.after,
    });
    let found: Value = context
        .send(Method::POST, &project.place.at("/search"), &body)
        .await?;
    let items = found["items"].as_array().into_iter().flatten();
    let items: Vec<Value> = items.map(|item| project.show(item)).collect();
    let mut answer = json!({
        "total": found["total"],
        "points": found["points"],
        "items": items,
        "next": found["next"],
    });
    if found["total"] == 0 {
        answer["note"] = "Nothing fits these filters.".into();
    }
    Ok(answer.into())
}

pub async fn export_csv(context: &Context, filters: Filters) -> Answer<Reply> {
    let place = context.place(filters.project.as_deref()).await?;
    let project = context.project(place).await?;
    let body = json!({
        "definition": definition(context, &project, &filters).await?,
        "today": today(),
    });
    let body = serde_json::to_vec(&body).map_err(|e| Trouble(e.to_string()))?;
    let path = project.place.at("/search/export");
    let table = context
        .raw(Method::POST, &path, "application/json", body.into())
        .await?;
    let table = String::from_utf8_lossy(&table);
    Ok(Reply::text(table.trim_start_matches('\u{feff}')))
}

// ---- One item ----

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WhichItem {
    /// Key of the item, such as "WEB-12".
    item: String,
}

pub async fn get_item(context: &Context, args: WhichItem) -> Answer<Reply> {
    let (place, number) = context.item(&args.item, None).await?;
    let project = context.project(place).await?;
    let at = |rest: &str| project.place.at(&format!("/items/{number}{rest}"));
    let item: Value = context.get(&at("")).await?;
    let comments: Value = context.get(&at("/comments?limit=50")).await?;
    let history: Value = context.get(&at("/activity?limit=20")).await?;
    let files: Vec<Value> = context.get(&at("/attachments")).await?;
    let code: Value = context.get(&at("/code")).await?;
    let under = project
        .place
        .at(&format!("/items?parent={number}&limit=100"));
    let under: Value = context.get(&under).await?;

    let mut answer = project.show(&item);
    answer["url"] = project
        .place
        .link(context, &format!("backlog?item={number}"))
        .into();
    // Sent along with a new description, so that nobody's work is written over.
    answer["rev"] = item["rev"].clone();
    answer["created"] = item["created_at"].clone();
    answer["description"] = item["description"].clone();
    if let Some(parent) = item["parent_item"]["title"].as_str() {
        answer["parent"] = json!({ "key": answer["parent"], "title": parent });
    }
    let list = |value: &Value| value["items"].as_array().cloned().unwrap_or_default();
    let short = |item: &Value| {
        let shown = project.show(item);
        json!({ "key": shown["key"], "type": shown["type"], "title": shown["title"], "state": shown["state"], "assignee": shown["assignee"] })
    };
    answer["items_under_it"] = list(&under).iter().map(short).collect();
    let mut all = list(&comments);
    all.sort_by(|a, b| a["created_at"].as_str().cmp(&b["created_at"].as_str()));
    let comment = |c: &Value| {
        let names = c["attachments"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|f| f["name"].clone());
        json!({ "by": c["author_name"], "at": c["created_at"], "text": c["body"], "files": names.collect::<Vec<_>>() })
    };
    answer["comments"] = all.iter().map(comment).collect();
    if !comments["next"].is_null() {
        answer["comments_note"] = "These are the newest 50. There are earlier ones.".into();
    }
    let file = |f: &Value| json!({ "name": f["name"], "bytes": f["size"], "picture": f["is_image"].as_bool().filter(|is| *is) });
    answer["files"] = files.iter().map(file).collect();
    answer["commits"] = code["commits"].clone();
    answer["pull_requests"] = code["pulls"].clone();
    let entry = |a: &Value| {
        let changes = a["changes"].as_array().into_iter().flatten().map(|change| {
            let word = |name: &str| change[name].as_str().unwrap_or("nothing").to_owned();
            match change["from"].is_null() && change["to"].is_null() {
                true => word("field"),
                false => format!("{}: {} -> {}", word("field"), word("from"), word("to")),
            }
        });
        let changes: Vec<String> = changes.collect();
        let what = if changes.is_empty() {
            "created it".into()
        } else {
            changes.join("; ")
        };
        format!(
            "{} {}: {what}",
            a["at"].as_str().unwrap_or_default(),
            a["actor_name"].as_str().unwrap_or_default()
        )
    };
    answer["history"] = list(&history).iter().map(entry).collect();
    Ok(answer.into())
}

pub async fn delete_item(context: &Context, args: WhichItem) -> Answer<Reply> {
    let (place, number) = context.item(&args.item, None).await?;
    let path = place.at(&format!("/items/{number}"));
    let item: Value = context.get(&path).await?;
    context
        .send::<Value>(Method::DELETE, &path, &Value::Null)
        .await?;
    let title = item["title"].as_str().unwrap_or_default();
    Ok(Reply::text(format!(
        "Deleted {}-{number}, {title}.",
        place.key
    )))
}

// ---- Making and changing ----

/// What items can hold, for a new one and for one that changes.
macro_rules! item_input {
    ($(#[$about:meta])* $name:ident { $($own:tt)* }) => {
        $(#[$about])*
        #[derive(Deserialize, JsonSchema)]
        #[serde(deny_unknown_fields)]
        pub struct $name {
            $($own)*
            /// Name of a state. The first one for a new item.
            state: Option<String>,
            priority: Option<Priority>,
            /// A rough size, from 0 to 1000.
            points: Option<f64>,
            /// A member of the project by name or email address, "me", or "none".
            assignee: Option<String>,
            /// Name of a sprint, "current", "next", or "none".
            sprint: Option<String>,
            /// Key of the item it goes under, "#1" for the first item of this call, or "none".
            parent: Option<String>,
            /// All its tags. They take the place of the ones it has.
            tags: Option<Vec<String>>,
            /// Own fields of the project by name, with their values. null empties one.
            #[serde(default)]
            fields: BTreeMap<String, Value>,
        }

        impl $name {
            /// As the API takes them. Only what was given is in there.
            fn values(&self, project: &Project) -> Answer<Map<String, Value>> {
                let mut values = Map::new();
                let mut set = |name: &str, value: Value| values.insert(name.into(), value);
                if let Some(kind) = self.kind() {
                    set("type", json!(kind));
                }
                if let Some(title) = self.title() {
                    set("title", title.into());
                }
                if let Some(text) = &self.description {
                    set("description", text.as_str().into());
                    set("mentions", json!(project.mentions(text)));
                }
                if let Some(name) = &self.state {
                    set("state", project.state(name)?.id.as_str().into());
                }
                if let Some(priority) = self.priority {
                    set("priority", priority.number().into());
                }
                if let Some(points) = self.points {
                    set("points", points.into());
                }
                if let Some(name) = &self.assignee {
                    set("assignee_id", match is_none(name) {
                        true => Value::Null,
                        false => project.person(name)?.id.as_str().into(),
                    });
                }
                if let Some(name) = &self.sprint {
                    set("sprint_id", match is_none(name) {
                        true => Value::Null,
                        false => project.sprint(name)?.id.as_str().into(),
                    });
                }
                if let Some(key) = &self.parent {
                    match key.trim().strip_prefix('#') {
                        Some(at) => {
                            let at = at.parse::<usize>().ok().and_then(|at| at.checked_sub(1));
                            let wrong = || Trouble(format!("{key} is not a place in this call. The first is #1."));
                            set("parent_at", at.ok_or_else(wrong)?.into());
                        }
                        None if is_none(key) => { set("parent", Value::Null); }
                        None => { set("parent", project.number(key)?.into()); }
                    }
                }
                if let Some(tags) = &self.tags {
                    set("tags", json!(tags));
                }
                if !self.fields.is_empty() {
                    set("fields", project.fields(self.fields.clone())?.into());
                }
                Ok(values)
            }
        }
    };
}

item_input! {
    NewItem {
        #[serde(rename = "type")]
        kind: Kind,
        title: String,
        /// What it is about, in Markdown. "@Full Name" tells a member about it.
        description: Option<String>,
    }
}

impl NewItem {
    fn kind(&self) -> Option<Kind> {
        Some(self.kind)
    }

    fn title(&self) -> Option<&str> {
        Some(&self.title)
    }
}

#[derive(Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Emptied {
    Points,
    Description,
}

item_input! {
    ItemChange {
        /// Key of the item to change, such as "WEB-12".
        item: String,
        #[serde(rename = "type")]
        kind: Option<Kind>,
        title: Option<String>,
        /// The whole new description, in Markdown. It takes the place of the one there is, so
        /// send the item's rev along.
        description: Option<String>,
        /// The rev that get_item gave. If somebody changed the item since, nothing is saved.
        rev: Option<i64>,
        /// What to empty. The others have "none" for that.
        #[serde(default)]
        clear: Vec<Emptied>,
    }
}

impl ItemChange {
    fn kind(&self) -> Option<Kind> {
        self.kind
    }

    fn title(&self) -> Option<&str> {
        self.title.as_deref()
    }
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CreateItems {
    /// Key of the project, if there are several.
    project: Option<String>,
    items: Vec<NewItem>,
    /// Changes nothing, and says what would happen.
    #[serde(default)]
    preview: bool,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdateItems {
    /// All in the same project.
    items: Vec<ItemChange>,
    /// Changes nothing, and says what would happen.
    #[serde(default)]
    preview: bool,
}

/// Says what happened to each item of a batch.
fn outcomes(context: &Context, project: &Project, titles: &[&str], done: &Value) -> Vec<Value> {
    let lines = done
        .as_array()
        .into_iter()
        .flatten()
        .zip(titles)
        .map(|(done, title)| {
            let number = done["number"].as_i64();
            let changes = done["changes"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|c| json!({ "field": c["field"], "from": c["from"], "to": c["to"] }));
            json!({
                "key": number.map(|n| project.key(n)),
                "title": title,
                "outcome": done["outcome"],
                "problem": done["problem"],
                "changes": changes.collect::<Vec<_>>(),
                "url": number.map(|n| project.place.link(context, &format!("backlog?item={n}"))),
            })
        });
    lines.collect()
}

fn check_count(count: usize) -> Answer<()> {
    match count {
        1..=MAX_ITEMS => Ok(()),
        _ => Err(Trouble(format!(
            "Send from 1 to {MAX_ITEMS} items at a time."
        ))),
    }
}

pub async fn create_items(context: &Context, args: CreateItems) -> Answer<Reply> {
    check_count(args.items.len())?;
    let place = context.place(args.project.as_deref()).await?;
    let project = context.project(place).await?;
    let mut items = Vec::new();
    for (at, item) in args.items.iter().enumerate() {
        let mut values = item
            .values(&project)
            .map_err(|Trouble(reason)| Trouble(format!("Item {}: {reason}", at + 1)))?;
        values.insert("label".into(), format!("Item {}", at + 1).into());
        items.push(values);
    }
    let body = json!({ "items": items, "preview": args.preview });
    let path = project.place.at("/items/batch");
    let done: Value = context.send(Method::POST, &path, &body).await?;
    let titles: Vec<&str> = args.items.iter().map(|item| item.title.as_str()).collect();
    let items = outcomes(context, &project, &titles, &done);
    Ok(json!({ "preview": args.preview.then_some(true), "items": items }).into())
}

pub async fn update_items(context: &Context, args: UpdateItems) -> Answer<Reply> {
    check_count(args.items.len())?;
    let (place, _) = context.item(&args.items[0].item, None).await?;
    let project = context.project(place).await?;
    let mut items = Vec::new();
    for item in &args.items {
        let number = project.number(&item.item)?;
        let explain = |Trouble(reason)| Trouble(format!("{}: {reason}", item.item));
        let mut values = item.values(&project).map_err(explain)?;
        for what in &item.clear {
            match what {
                Emptied::Points => values.insert("points".into(), Value::Null),
                Emptied::Description => values.insert("description".into(), "".into()),
            };
        }
        if values.contains_key("description") && item.rev.is_none() {
            return Err(explain(
                "Read the item first, and send its rev along with the new description. \
                 Otherwise what others wrote could be lost."
                    .into(),
            ));
        }
        values.insert("number".into(), number.into());
        values.insert("rev".into(), json!(item.rev));
        items.push(values);
    }
    let body = json!({ "items": items, "preview": args.preview });
    let path = project.place.at("/items/batch");
    let done: Value = context.send(Method::POST, &path, &body).await?;
    let titles: Vec<&str> = args
        .items
        .iter()
        .map(|i| i.title.as_deref().unwrap_or_default())
        .collect();
    let items = outcomes(context, &project, &titles, &done);
    Ok(json!({ "preview": args.preview.then_some(true), "items": items }).into())
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Comment {
    /// Key of the item, such as "WEB-12".
    item: String,
    /// The comment, in Markdown.
    text: String,
}

pub async fn comment(context: &Context, args: Comment) -> Answer<Reply> {
    let (place, number) = context.item(&args.item, None).await?;
    let project = context.project(place).await?;
    let body = json!({ "body": args.text, "mentions": project.mentions(&args.text) });
    let path = project.place.at(&format!("/items/{number}/comments"));
    context.send::<Value>(Method::POST, &path, &body).await?;
    Ok(Reply::text(format!(
        "Commented on {}.",
        project.key(number)
    )))
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Reorder {
    /// Key of the item to move.
    item: String,
    /// Key of the item it goes right before.
    before: Option<String>,
    /// Key of the item it goes right after. Without either of them it goes to the end.
    after: Option<String>,
}

pub async fn reorder_item(context: &Context, args: Reorder) -> Answer<Reply> {
    let (place, number) = context.item(&args.item, None).await?;
    let project = context.project(place).await?;
    let path = project.place.at(&format!("/items/{number}"));
    let item: Value = context.get(&path).await?;
    let beside = |key: &Option<String>| key.as_deref().map(|key| project.number(key)).transpose();
    let body = json!({ "state": item["state"], "before": beside(&args.before)?, "after": beside(&args.after)? });
    context
        .send::<Value>(Method::POST, &format!("{path}/move"), &body)
        .await?;
    Ok(Reply::text(format!("Moved {}.", project.key(number))))
}

// ---- Files ----

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WhichFile {
    /// Key of the item, such as "WEB-12".
    item: String,
    /// Name of the file, as get_item lists it.
    file: String,
}

pub async fn read_file(context: &Context, args: WhichFile) -> Answer<Reply> {
    const MAX_PICTURE: usize = 3 * 1024 * 1024;
    const MAX_TEXT: usize = 100_000;
    let (place, number) = context.item(&args.item, None).await?;
    let files: Vec<Value> = context
        .get(&place.at(&format!("/items/{number}/attachments")))
        .await?;
    let file = files
        .iter()
        .find(|file| file["name"] == args.file.as_str())
        .ok_or_else(|| {
            let names: Vec<&str> = files.iter().filter_map(|f| f["name"].as_str()).collect();
            Trouble(format!(
                "There is no file {}. There is: {}.",
                args.file,
                names.join(", ")
            ))
        })?;
    let id = file["id"].as_str().unwrap_or_default();
    let path = place.at(&format!("/attachments/{id}"));
    let bytes = context
        .raw(Method::GET, &path, "", Default::default())
        .await?;
    if file["is_image"] == true {
        if bytes.len() > MAX_PICTURE {
            return Err("This picture is too large to look at here.".into());
        }
        let kind = match &bytes[..] {
            [0x89, b'P', b'N', b'G', ..] => "image/png",
            [0xff, 0xd8, ..] => "image/jpeg",
            [b'G', b'I', b'F', ..] => "image/gif",
            _ => "image/webp",
        };
        let data = BASE64_STANDARD.encode(&bytes);
        return Ok(Reply(vec![
            json!({ "type": "image", "data": data, "mimeType": kind }),
        ]));
    }
    let text = std::str::from_utf8(&bytes)
        .map_err(|_| Trouble("This file is neither a text nor a picture.".into()))?;
    if text.len() > MAX_TEXT {
        let start: String = text.chars().take(MAX_TEXT).collect();
        return Ok(Reply::text(format!(
            "{start}\n\n[The file goes on. It has {} bytes.]",
            bytes.len()
        )));
    }
    Ok(Reply::text(text))
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AttachText {
    /// Key of the item, such as "WEB-12".
    item: String,
    /// Name of the file, with its ending, such as "crash.log".
    name: String,
    /// What is in it.
    text: String,
}

pub async fn attach_text(context: &Context, args: AttachText) -> Answer<Reply> {
    let (place, number) = context.item(&args.item, None).await?;
    let path = place.at(&format!(
        "/items/{number}/attachments?name={}",
        part(&args.name)
    ));
    context
        .raw(Method::POST, &path, "text/plain", args.text.into())
        .await?;
    Ok(Reply::text(format!(
        "Attached {} to {}-{number}.",
        args.name, place.key
    )))
}

// ---- Tables ----

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ImportCsv {
    /// Key of the project, if there are several.
    project: Option<String>,
    /// The table, with its columns named in the first row. Up to 2000 rows.
    csv: String,
    /// Changes nothing, and says what would happen.
    #[serde(default)]
    preview: bool,
    /// Tells people about what is assigned to them. Off if left out, as a long table would
    /// flood them.
    #[serde(default)]
    notify: bool,
}

/// What a column of a table is about.
enum Column<'a> {
    Key,
    Type,
    Title,
    State,
    Priority,
    Points,
    Assignee,
    Sprint,
    Parent,
    Tags,
    Description,
    Own(&'a str),
    /// Dates come out with an export, but can't be changed.
    Ignored,
}

fn column<'a>(project: &'a Project, name: &'a str) -> Answer<Column<'a>> {
    let plain = name.trim().to_lowercase();
    Ok(match plain.as_str() {
        "key" => Column::Key,
        "type" => Column::Type,
        "title" => Column::Title,
        "state" | "status" => Column::State,
        "priority" => Column::Priority,
        "points" => Column::Points,
        "assignee" => Column::Assignee,
        "sprint" => Column::Sprint,
        "parent" => Column::Parent,
        "tags" => Column::Tags,
        "description" => Column::Description,
        "created (utc)" | "updated (utc)" | "" => Column::Ignored,
        _ => {
            let own = name.trim().trim_end_matches(" (own field)");
            Column::Own(&project.field(own)?.name)
        }
    })
}

/// A row of a table, as the API takes items.
fn row_values(
    project: &Project,
    columns: &[Column<'_>],
    cells: &[String],
    places: &HashMap<String, usize>,
) -> Answer<Map<String, Value>> {
    let mut values = Map::new();
    let mut own = BTreeMap::new();
    let find = |wanted: fn(&Column<'_>) -> bool| {
        let at = columns.iter().position(wanted)?;
        cells
            .get(at)
            .map(|cell| cell.trim())
            .filter(|cell| !cell.is_empty())
    };
    let changes = find(|c| matches!(c, Column::Key));
    if let Some(key) = changes {
        values.insert("number".into(), project.number(key)?.into());
    }
    for (at, column) in columns.iter().enumerate() {
        let cell = cells.get(at).map_or("", |cell| cell.trim());
        let mut set = |name: &str, value: Value| {
            values.insert(name.into(), value);
        };
        match (column, cell) {
            (Column::Key | Column::Ignored, _) => {}
            // These can't be empty, so an empty cell leaves them as they are.
            (Column::Type | Column::Title | Column::State | Column::Priority, "") => {}
            (Column::Type, cell) => set("type", cell.to_lowercase().into()),
            (Column::Title, cell) => set("title", cell.into()),
            (Column::State, cell) => set("state", project.state(cell)?.id.as_str().into()),
            (Column::Priority, cell) => {
                let number = Priority::read(cell);
                let wrong = || {
                    Trouble(format!(
                        "{cell} is not a priority. It can be urgent, high, normal or low."
                    ))
                };
                set("priority", number.ok_or_else(wrong)?.into());
            }
            (Column::Points, "") => set("points", Value::Null),
            (Column::Points, cell) => {
                let points: Result<f64, _> = cell.parse();
                let points =
                    points.map_err(|_| Trouble(format!("Points must be a number, not {cell}.")))?;
                set("points", points.into());
            }
            (Column::Assignee, "") => set("assignee_id", Value::Null),
            (Column::Assignee, cell) => {
                set("assignee_id", project.person(cell)?.id.as_str().into())
            }
            (Column::Sprint, "") => set("sprint_id", Value::Null),
            (Column::Sprint, cell) => set("sprint_id", project.sprint(cell)?.id.as_str().into()),
            (Column::Parent, "") => set("parent", Value::Null),
            (Column::Parent, cell) => match places.get(&cell.to_lowercase()) {
                // By title, another row of the same table.
                Some(place) => set("parent_at", (*place).into()),
                None => set("parent", project.number(cell)?.into()),
            },
            (Column::Tags, cell) => {
                let comma = if cell.contains(';') { ';' } else { ',' };
                let tags = cell
                    .split(comma)
                    .map(str::trim)
                    .filter(|tag| !tag.is_empty());
                set("tags", tags.collect::<Vec<_>>().into());
            }
            (Column::Description, cell) => set("description", cell.into()),
            (Column::Own(name), cell) => {
                own.insert((*name).to_owned(), Value::from(cell));
            }
        }
    }
    if !own.is_empty() {
        values.insert("fields".into(), project.fields(own)?.into());
    }
    if changes.is_none() && !values.contains_key("type") {
        values.insert("type".into(), "task".into());
    }
    Ok(values)
}

pub async fn import_csv(context: &Context, args: ImportCsv) -> Answer<Reply> {
    let place = context.place(args.project.as_deref()).await?;
    let project = context.project(place).await?;
    let (head, rows) = sheet::read(&args.csv).map_err(|_| {
        Trouble::from("The table can't be read. It needs a row that names the columns, and at least one more.")
    })?;
    if rows.len() > MAX_ROWS {
        return Err(Trouble(format!(
            "A table can have at most {MAX_ROWS} rows here."
        )));
    }
    let columns = head
        .iter()
        .map(|name| column(&project, name))
        .collect::<Answer<Vec<_>>>()?;
    let title_at = columns.iter().position(|c| matches!(c, Column::Title));
    let title = |row: &[String]| {
        title_at
            .and_then(|at| row.get(at))
            .map_or("", |t| t.trim())
            .to_owned()
    };

    // Rows go in in batches, in order. One can go under a row above it by naming its title;
    // if that was in a batch before, by the number it got.
    let (mut done, mut problems) = (Vec::new(), Vec::new());
    let mut numbers: HashMap<String, i64> = HashMap::new();
    for (batch, rows) in rows.chunks(MAX_ITEMS).enumerate() {
        let places = rows
            .iter()
            .enumerate()
            .map(|(at, row)| (title(row).to_lowercase(), at));
        let places: HashMap<String, usize> =
            places.filter(|(title, _)| !title.is_empty()).collect();
        let mut items = Vec::new();
        for (at, row) in rows.iter().enumerate() {
            let label = format!("Row {}", batch * MAX_ITEMS + at + 2);
            let mut row = row.clone();
            if let Some(cell) = columns
                .iter()
                .position(|c| matches!(c, Column::Parent))
                .and_then(|at| row.get_mut(at))
                && !places.contains_key(&cell.trim().to_lowercase())
                && let Some(number) = numbers.get(&cell.trim().to_lowercase())
            {
                *cell = project.key(*number);
            }
            match row_values(&project, &columns, &row, &places) {
                Ok(mut values) => {
                    values.insert("label".into(), label.into());
                    items.push(values);
                }
                Err(Trouble(reason)) => problems.push(format!("{label}: {reason}")),
            }
        }
        if !problems.is_empty() {
            // The places would be off, and all has to be right anyway.
            continue;
        }
        let body = json!({ "items": items, "preview": args.preview, "quiet": !args.notify });
        let path = project.place.at("/items/batch");
        let answer = context.send::<Value>(Method::POST, &path, &body).await;
        let answer = answer.map_err(|Trouble(reason)| match done.len() {
            0 => Trouble(reason),
            count => Trouble(format!(
                "The first {count} rows are in. Then this went wrong: {reason}"
            )),
        })?;
        let titles: Vec<String> = rows.iter().map(|row| title(row)).collect();
        for (title, result) in titles.iter().zip(answer.as_array().into_iter().flatten()) {
            if let Some(number) = result["number"].as_i64() {
                numbers.insert(title.to_lowercase(), number);
            }
        }
        let titles: Vec<&str> = titles.iter().map(String::as_str).collect();
        done.extend(outcomes(context, &project, &titles, &answer));
    }
    if !problems.is_empty() {
        let more = problems.len().saturating_sub(20);
        problems.truncate(20);
        let more = if more > 0 {
            format!(" And {more} more.")
        } else {
            String::new()
        };
        return Err(Trouble(format!(
            "{} rows are in. {}{more}",
            done.len(),
            problems.join(" ")
        )));
    }
    let count = |outcome: &str| done.iter().filter(|d| d["outcome"] == outcome).count();
    let counts = json!({ "created": count("created"), "changed": count("changed"), "same": count("same"), "wrong": count("wrong") });
    // Rows that stay as they are would only take up room.
    let mut told: Vec<Value> = done
        .into_iter()
        .filter(|d| d["outcome"] != "same")
        .collect();
    for line in &mut told {
        if let Some(line) = line.as_object_mut() {
            line.remove("url");
        }
    }
    told.truncate(200);
    Ok(json!({ "preview": args.preview.then_some(true), "counts": counts, "rows": told }).into())
}

// ---- Sprints ----

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SaveSprint {
    /// Key of the project, if there are several.
    project: Option<String>,
    /// Name of the sprint. One that is there is changed, otherwise a new one is made.
    name: String,
    /// A new name for a sprint that is there.
    rename: Option<String>,
    /// First day, such as "2026-01-31". A new sprint needs it.
    start: Option<String>,
    /// Last day. A new sprint needs it.
    end: Option<String>,
    /// What the team wants to reach.
    goal: Option<String>,
}

pub async fn save_sprint(context: &Context, args: SaveSprint) -> Answer<Reply> {
    let place = context.place(args.project.as_deref()).await?;
    let project = context.project(place).await?;
    let old = project.sprint(&args.name).ok();
    let day = |given: Option<String>, old: Option<&String>| {
        given
            .or_else(|| old.cloned())
            .ok_or("A new sprint needs a first and a last day.")
    };
    let body = json!({
        "name": args.rename.as_deref().or(old.map(|s| s.name.as_str())).unwrap_or(&args.name),
        "start": day(args.start, old.map(|s| &s.start))?,
        "end": day(args.end, old.map(|s| &s.end))?,
        "goal": args.goal.as_deref().or(old.map(|s| s.goal.as_str())),
    });
    let mut body = body;
    if body["goal"].is_null() {
        body["goal"] = "".into();
    }
    let sprint: Value = match old {
        Some(old) => {
            let path = project.place.at(&format!("/sprints/{}", old.id));
            context.send(Method::PATCH, &path, &body).await?
        }
        None => {
            context
                .send(Method::POST, &project.place.at("/sprints"), &body)
                .await?
        }
    };
    let what = if old.is_some() { "changed" } else { "created" };
    Ok(json!({ "outcome": what, "name": sprint["name"], "start": sprint["start"], "end": sprint["end"], "goal": sprint["goal"] }).into())
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WhichSprint {
    /// Key of the project, if there are several.
    project: Option<String>,
    /// Name of the sprint, "current" or "next". The current one if left out.
    sprint: Option<String>,
}

pub async fn sprint_report(context: &Context, args: WhichSprint) -> Answer<Reply> {
    let place = context.place(args.project.as_deref()).await?;
    let project = context.project(place).await?;
    let sprint = project.sprint(args.sprint.as_deref().unwrap_or("current"))?;
    let at = |rest: &str| project.place.at(&format!("/sprints/{}{rest}", sprint.id));
    let days: Vec<Value> = context.get(&at("/burndown?tz=UTC")).await?;
    let plan: Value = context.get(&at("/capacity")).await?;
    let before = project
        .place
        .at(&format!("/sprints/velocity?today={}&tz=UTC", today()));
    let before: Vec<Value> = context.get(&before).await?;

    let (mut items, mut done_items, mut points, mut done_points) = (0, 0, 0.0, 0.0);
    let days = days.iter().map(|day| {
        items += day["items"].as_i64().unwrap_or(0);
        done_items += day["done_items"].as_i64().unwrap_or(0);
        points += day["points"].as_f64().unwrap_or(0.0);
        done_points += day["done_points"].as_f64().unwrap_or(0.0);
        json!({ "day": day["day"], "items_left": items - done_items, "points_left": points - done_points })
    });
    let days: Vec<Value> = days.collect();
    let people = plan["load"].as_array().into_iter().flatten().map(|load| {
        let capacity = plan["people"].as_array().into_iter().flatten();
        let capacity = capacity.filter(|p| p["user_id"] == load["user_id"]);
        json!({
            "name": project.person_name(&load["user_id"]).unwrap_or("nobody yet"),
            "items": load["items"],
            "points": load["points"],
            "points_done": load["done_points"],
            "points_a_day": capacity.map(|p| p["per_day"].clone()).next(),
        })
    });
    let people: Vec<Value> = people.collect();
    let before = before
        .iter()
        .filter(|s| s["sprint_id"] != sprint.id.as_str());
    let before = before.map(|s| json!({
        "name": s["name"], "end": s["end"], "points_planned": s["planned_points"], "points_done": s["done_points"],
        "items_planned": s["planned_items"], "items_done": s["done_items"],
    }));
    Ok(json!({
        "sprint": sprint.name, "start": sprint.start, "end": sprint.end, "goal": sprint.goal, "today": today(),
        "items": items, "items_done": done_items, "points": points, "points_done": done_points,
        "people": people,
        "by_day": days,
        "sprints_before": before.collect::<Vec<_>>(),
    })
    .into())
}
