//! A project's own columns and fields.
//!
//! Items keep the id of their state and also its category, so that "is it done?" can be
//! answered without looking at the project. When a workflow changes, `settle` brings the
//! items in line with it.

use std::{
    collections::{HashMap, HashSet},
    time::Duration,
};

use futures_util::TryStreamExt;
use mongodb::bson::{Bson, DateTime, Document, doc, oid::ObjectId, to_document};
use serde_json::Value;

use crate::{
    db::{ACTIVITY, Db, ITEMS, Op, PROJECTS},
    error::{ApiError, ApiResult, bad},
    ledger, live,
    models::{
        Activity, Category, Change, FieldDef, FieldKind, FieldOption, Kind, Project, Settling,
        StateDef, WorkItem,
    },
};

pub const MAX_STATES: usize = 12;
pub const MAX_FIELDS: usize = 30;
const MAX_OPTIONS: usize = 50;
const COLORS: [&str; 7] = ["grey", "blue", "amber", "violet", "teal", "green", "red"];

fn state(id: &str, name: &str, category: Category, icon: &str, color: &str) -> StateDef {
    StateDef {
        id: id.into(),
        name: name.into(),
        category,
        icon: icon.into(),
        color: color.into(),
        limit: None,
        next: vec![],
    }
}

/// What a new project starts with.
pub fn default_states() -> Vec<StateDef> {
    vec![
        state("todo", "To do", Category::Todo, "circle-dashed", "grey"),
        state("doing", "In progress", Category::Active, "hammer", "blue"),
        state("review", "In review", Category::Active, "eye", "amber"),
        state("done", "Done", Category::Done, "circle-check", "green"),
    ]
}

/// Monday to Friday.
pub fn default_work_days() -> Vec<u8> {
    vec![1, 2, 3, 4, 5]
}

impl Project {
    pub fn state(&self, id: &str) -> ApiResult<&StateDef> {
        self.states
            .iter()
            .find(|s| s.id == id)
            .ok_or_else(|| bad("That state does not exist in this project."))
    }

    /// The state an item moves to, if the workflow allows that move.
    pub fn moved_to(&self, from: &str, to: &str) -> ApiResult<&StateDef> {
        let target = self.state(to)?;
        // An item whose own state is unknown may always move, or it would be stuck.
        if let Ok(current) = self.state(from)
            && from != to
            && !current.next.is_empty()
            && !current.next.iter().any(|id| id == to)
        {
            return Err(bad(format!(
                "This project's workflow does not allow moving from {} to {}.",
                current.name, target.name
            )));
        }
        Ok(target)
    }
}

fn new_id() -> String {
    ObjectId::new().to_hex()
}

fn name(value: &str, label: &str, max: usize) -> ApiResult<String> {
    let value = value.trim();
    if value.is_empty() || value.chars().count() > max {
        return Err(bad(format!("{label} must be 1 to {max} characters.")));
    }
    Ok(value.to_owned())
}

fn no_repeats<'a>(names: impl Iterator<Item = &'a str>, label: &str) -> ApiResult<()> {
    let mut seen = HashSet::new();
    for name in names {
        if !seen.insert(name.to_lowercase()) {
            return Err(bad(format!("There are two {label} called {name}.")));
        }
    }
    Ok(())
}

/// Checks a new set of states against the current one. States the project does not have yet
/// come with a made-up id, which is replaced everywhere it is used.
pub fn check_states(
    current: &[StateDef],
    mut states: Vec<StateDef>,
    moved: &mut HashMap<String, String>,
) -> ApiResult<Vec<StateDef>> {
    if !(2..=MAX_STATES).contains(&states.len()) {
        return Err(bad(format!("A workflow has 2 to {MAX_STATES} states.")));
    }
    let mut ids = HashMap::new();
    for state in &states {
        let known = current.iter().any(|s| s.id == state.id);
        let id = if known { state.id.clone() } else { new_id() };
        if ids.insert(state.id.clone(), id).is_some() {
            return Err(bad("Two states have the same id."));
        }
    }
    for state in &mut states {
        state.id = ids[&state.id].clone();
        state.name = name(&state.name, "A state's name", 30)?;
        let icon = !state.icon.is_empty() && state.icon.len() <= 30;
        if !icon
            || !state
                .icon
                .chars()
                .all(|c| c.is_ascii_lowercase() || c == '-')
        {
            return Err(bad("That icon is not known."));
        }
        if !COLORS.contains(&state.color.as_str()) {
            return Err(bad("That colour is not known."));
        }
        if state.limit.is_some_and(|limit| !(1..=999).contains(&limit)) {
            return Err(bad("A limit must be from 1 to 999."));
        }
        let next: Option<Vec<String>> = state.next.iter().map(|id| ids.get(id).cloned()).collect();
        state.next = next.ok_or_else(|| bad("A move leads to a state that does not exist."))?;
        state.next.retain(|id| *id != state.id);
    }
    no_repeats(states.iter().map(|s| s.name.as_str()), "states")?;
    for (category, what) in [
        (Category::Todo, "not started"),
        (Category::Done, "finished"),
    ] {
        if !states.iter().any(|s| s.category == category) {
            return Err(bad(format!(
                "A workflow needs a state for work that is {what}."
            )));
        }
    }
    moved.retain(|from, _| current.iter().any(|s| s.id == *from) && !ids.contains_key(from));
    for to in moved.values_mut() {
        *to = ids
            .get(to)
            .cloned()
            .ok_or_else(|| bad("Choose where the items should go."))?;
    }
    Ok(states)
}

/// Checks a new set of fields. New ones, and new options, come with made-up ids.
pub fn check_fields(current: &[FieldDef], mut fields: Vec<FieldDef>) -> ApiResult<Vec<FieldDef>> {
    if fields.len() > MAX_FIELDS {
        return Err(bad(format!(
            "A project can have at most {MAX_FIELDS} fields."
        )));
    }
    let mut ids = HashSet::new();
    for field in &mut fields {
        let known = current.iter().find(|f| f.id == field.id);
        if known.is_some_and(|f| f.kind != field.kind) {
            return Err(bad(
                "The kind of a field can't change. Add a new field instead.",
            ));
        }
        if known.is_none() {
            field.id = new_id();
        }
        if !ids.insert(field.id.clone()) {
            return Err(bad("Two fields have the same id."));
        }
        field.name = name(&field.name, "A field's name", 40)?;
        if field.kind != FieldKind::Choice {
            field.options.clear();
            continue;
        }
        if !(1..=MAX_OPTIONS).contains(&field.options.len()) {
            return Err(bad(format!(
                "{} needs 1 to {MAX_OPTIONS} options.",
                field.name
            )));
        }
        let old: &[FieldOption] = known.map_or(&[], |f| &f.options);
        for option in &mut field.options {
            option.name = name(&option.name, "An option", 60)?;
            if !old.iter().any(|o| o.id == option.id) {
                option.id = new_id();
            }
        }
        no_repeats(field.options.iter().map(|o| o.name.as_str()), "options")?;
    }
    no_repeats(fields.iter().map(|f| f.name.as_str()), "fields")?;
    Ok(fields)
}

/// Turns what someone entered for a field into what is stored. `None` clears it.
pub fn field_value(field: &FieldDef, kind: Kind, value: &Value) -> ApiResult<Option<Bson>> {
    if value.is_null() || value.as_str().is_some_and(|text| text.trim().is_empty()) {
        return Ok(None);
    }
    if !field.types.is_empty() && !field.types.contains(&kind) {
        return Err(bad(format!(
            "{} is not used for a {}.",
            field.name,
            kind.as_str()
        )));
    }
    let wrong = |what: &str| bad(format!("{} must be {what}.", field.name));
    let value = match field.kind {
        FieldKind::Text => {
            let text = value.as_str().ok_or_else(|| wrong("text"))?.trim();
            if text.chars().count() > 500 {
                return Err(wrong("at most 500 characters"));
            }
            Bson::String(text.to_owned())
        }
        FieldKind::Number => {
            let number = value.as_f64().filter(|n| n.abs() <= 1e12);
            Bson::Double(number.ok_or_else(|| wrong("a number"))?)
        }
        FieldKind::Date => {
            let date = value
                .as_str()
                .and_then(|d| d.parse::<chrono::NaiveDate>().ok());
            Bson::String(
                date.ok_or_else(|| wrong("a date"))?
                    .format("%Y-%m-%d")
                    .to_string(),
            )
        }
        FieldKind::Choice => {
            let id = value
                .as_str()
                .filter(|id| field.options.iter().any(|o| o.id == *id));
            Bson::String(id.ok_or_else(|| wrong("one of its options"))?.to_owned())
        }
    };
    Ok(Some(value))
}

/// A field's value the way people read it, for the history.
pub fn show_value(field: &FieldDef, value: Option<&Bson>) -> Option<String> {
    match value? {
        Bson::Double(number) => Some(number.to_string()),
        Bson::String(text) if field.kind == FieldKind::Choice => field
            .options
            .iter()
            .find(|o| o.id == *text)
            .map(|o| o.name.clone()),
        Bson::String(text) => Some(text.clone()),
        _ => None,
    }
}

/// Brings items in line with their project's states: the ones in a removed state move to its
/// replacement, and categories that changed are updated, also in the sprints' history.
pub async fn settle(db: &Db, project_id: ObjectId, plan: &Settling) -> ApiResult<()> {
    loop {
        let filter = doc! { "_id": project_id };
        let Some(project) = db.projects().find_one(filter.clone()).await? else {
            return Ok(());
        };
        let fitting: Vec<Document> = project
            .states
            .iter()
            .map(|s| doc! { "state": &s.id, "category": s.category.as_str() })
            .collect();
        let batch: Vec<WorkItem> = db
            .items()
            .find(doc! { "project_id": project_id, "$nor": fitting })
            .limit(100)
            .await?
            .try_collect()
            .await?;
        if batch.is_empty() {
            // Unless the workflow has changed again since.
            let same = doc! { "_id": project_id, "rev": project.rev };
            db.projects()
                .update_one(same, doc! { "$unset": { "settling": "" } })
                .await?;
            return Ok(());
        }
        let mut ops = vec![live::items_changed(project_id)];
        for old in &batch {
            ops.extend(realign(&project, old, plan)?);
        }
        match db.write_all(&ops).await {
            // Someone changed one of these items just now; look again.
            Ok(()) | Err(ApiError::Conflict(_)) => {}
            Err(error) => return Err(error),
        }
    }
}

fn realign(project: &Project, old: &WorkItem, plan: &Settling) -> ApiResult<Vec<Op>> {
    let target = project
        .state(&old.state)
        .or_else(|_| project.state(plan.moved.get(&old.state).map_or("", String::as_str)))
        .unwrap_or(&project.states[0]);
    let mut item = old.clone();
    item.category = target.category;
    let mut set = doc! { "category": target.category.as_str() };
    let mut ops = Vec::new();
    if item.state != target.id {
        item.state = target.id.clone();
        item.rev += 1;
        set.insert("state", &item.state);
        set.insert("rev", item.rev);
        let from = plan.names.get(&old.state).cloned();
        let entry = Activity {
            id: ObjectId::new(),
            item_id: item.id,
            actor_id: plan.actor_id,
            actor_name: plan.actor_name.clone(),
            at: DateTime::now(),
            changes: vec![Change {
                field: "state".into(),
                from,
                to: Some(target.name.clone()),
            }],
        };
        ops.push(Op::Insert(ACTIVITY, to_document(&entry)?));
    }
    let filter = doc! { "_id": old.id, "rev": old.rev, "state": &old.state };
    ops.push(Op::UpdateOne(ITEMS, filter, doc! { "$set": set }));
    ops.extend(ledger::record(Some(old), Some(&item)));
    Ok(ops)
}

/// Settles now, and once more shortly after: a change to an item that was already under way
/// may still have been checked against the old workflow.
pub async fn settle_soon(db: Db, project_id: ObjectId, plan: Settling) -> ApiResult<()> {
    let task = tokio::spawn(async move {
        let first = settle(&db, project_id, &plan).await;
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(5)).await;
            if let Err(error) = settle(&db, project_id, &plan).await {
                tracing::error!(
                    ?error,
                    "a workflow change will be finished at the next start"
                );
            }
        });
        first
    });
    task.await.map_err(|e| ApiError::Internal(e.to_string()))?
}

/// Upgrades a database from before projects had workflows of their own.
pub async fn upgrade(db: &Db) -> ApiResult<()> {
    let before = db
        .projects()
        .clone_with_type::<Document>()
        .find(doc! { "states": { "$exists": false } })
        .projection(doc! { "_id": 1 })
        .await?
        .try_collect::<Vec<Document>>()
        .await?;
    for project in before {
        let id = project
            .get_object_id("_id")
            .map_err(|e| ApiError::Internal(e.to_string()))?;
        // Items first: a project counts as upgraded only once they are done.
        for state in default_states() {
            let filter = doc! {
                "project_id": id, "state": &state.id, "category": { "$exists": false },
            };
            let set = doc! { "$set": { "category": state.category.as_str(), "fields": {} } };
            db.write_all(&[Op::UpdateMany(ITEMS, filter, set)]).await?;
        }
        let states: Vec<Document> = default_states()
            .iter()
            .map(to_document)
            .collect::<Result<_, _>>()?;
        let set = doc! {
            "states": states,
            "fields": [],
            "rev": 1_i64,
            "work_days": default_work_days().into_iter().map(i32::from).collect::<Vec<_>>(),
        };
        db.write_all(&[Op::UpdateOne(
            PROJECTS,
            doc! { "_id": id },
            doc! { "$set": set },
        )])
        .await?;
    }
    Ok(())
}
