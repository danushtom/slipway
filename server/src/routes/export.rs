//! Takes work out of Slipway, as tables for a spreadsheet and as Markdown files. What a
//! table holds can be changed there and brought back in.

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use axum::{extract::State, response::Response};
use chrono::{TimeZone, Utc};
use futures_util::{TryStreamExt, stream};
use mongodb::bson::{Bson, DateTime, Document, doc, oid::ObjectId};
use tokio_util::{compat::FuturesAsyncReadCompatExt, io::ReaderStream};

use super::{Body, Path, Query, items, queries, zone_error};
use crate::{
    AppState, audit as log,
    auth::{CurrentUser, org_for, project_for},
    db::Db,
    error::{ApiError, ApiResult},
    models::{
        Attachment, Comment, Org, OrgRole, Outcome, Project, Role, Sprint, TestCase, TestRun, User,
        WikiPage, WorkItem,
    },
    query::order,
    sheet::{Archive, Table, file_name, line},
    workflow::show_value,
};

type ProjectAddress = Path<(String, String)>;

/// Columns of work items around the project's own fields.
pub const BEFORE: [&str; 10] = [
    "Key", "Type", "Title", "State", "Priority", "Points", "Assignee", "Sprint", "Parent", "Tags",
];
pub const AFTER: [&str; 3] = ["Description", "Created (UTC)", "Updated (UTC)"];
pub const CASE: [&str; 7] = [
    "Number", "Title", "Area", "Checks", "Step", "Action", "Expected",
];

/// A moment as spreadsheets understand it.
fn moment(at: DateTime) -> String {
    let at = Utc.timestamp_millis_opt(at.timestamp_millis()).single();
    at.unwrap_or_default().format("%Y-%m-%d %H:%M").to_string()
}

fn capital(word: &str) -> String {
    let mut letters = word.chars();
    let first = letters.next().map(|c| c.to_ascii_uppercase());
    first.into_iter().chain(letters).collect()
}

/// The name of a file that is made today.
fn dated(name: &str, ending: &str) -> String {
    format!("{name} {}.{ending}", Utc::now().format("%Y-%m-%d"))
}

/// People as "Name <email>", since two can have the same name.
async fn people(db: &Db, ids: Vec<ObjectId>) -> ApiResult<HashMap<ObjectId, String>> {
    let filter = doc! { "_id": { "$in": ids } };
    let users: Vec<User> = db.users().find(filter).await?.try_collect().await?;
    let shown = users
        .into_iter()
        .map(|u| (u.id, format!("{} <{}>", u.name, u.email)));
    Ok(shown.collect())
}

async fn sprints_of(db: &Db, project: &Project) -> ApiResult<Vec<Sprint>> {
    let order = doc! { "start": 1, "_id": 1 };
    let filter = doc! { "project_id": project.id };
    Ok(db
        .sprints()
        .find(filter)
        .sort(order)
        .await?
        .try_collect()
        .await?)
}

/// Work items that fit a filter, with names in place of ids.
pub async fn item_table(
    db: &Db,
    project: &Project,
    filter: Document,
    order: Document,
) -> ApiResult<Table> {
    let members = project.members.iter().map(|m| m.user_id).collect();
    let people = people(db, members).await?;
    let sprints = sprints_of(db, project).await?.into_iter();
    let sprints: HashMap<ObjectId, String> = sprints.map(|s| (s.id, s.name)).collect();
    let project = Arc::new(project.clone());
    let own = project.fields.iter().map(|field| {
        // A field of one's own can have the same name as one that everybody has.
        let taken = |name: &&str| name.eq_ignore_ascii_case(&field.name);
        match BEFORE.iter().chain(&AFTER).any(taken) {
            true => format!("{} (own field)", field.name),
            false => field.name.clone(),
        }
    });
    let words = |some: &[&str]| some.iter().map(|&s| s.to_owned()).collect::<Vec<_>>();
    let head: Vec<String> = words(&BEFORE)
        .into_iter()
        .chain(own)
        .chain(words(&AFTER))
        .collect();

    let found = db
        .items()
        .find(filter)
        .sort(order)
        .await
        .map_err(zone_error)?;
    let rows = found.map_err(ApiError::from).map_ok(move |item: WorkItem| {
        let key = |number: i64| format!("{}-{number}", project.key);
        let mut cells = vec![
            key(item.number),
            capital(item.kind.as_str()),
            item.title.clone(),
            project
                .state(&item.state)
                .map(|s| s.name.clone())
                .unwrap_or_default(),
            item.priority.to_string(),
            item.points.map(|p| p.to_string()).unwrap_or_default(),
            item.assignee_id
                .and_then(|id| people.get(&id).cloned())
                .unwrap_or_default(),
            item.sprint_id
                .and_then(|id| sprints.get(&id).cloned())
                .unwrap_or_default(),
            item.parent.map(key).unwrap_or_default(),
            item.tags.join("; "),
        ];
        let own = project.fields.iter();
        cells.extend(own.map(|f| show_value(f, item.fields.get(&f.id)).unwrap_or_default()));
        cells.extend([
            item.description,
            moment(item.created_at),
            moment(item.updated_at),
        ]);
        line(cells)
    });
    Ok(Table::new(head, rows))
}

fn by_rank() -> Document {
    doc! { "rank": 1, "number": 1 }
}

pub async fn items(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key)): ProjectAddress,
    Query(filters): Query<items::Filters>,
) -> ApiResult<Response> {
    let project = project_for(&state.db, &user, &org, &key, Role::Viewer).await?;
    let filter = items::to_filter(&project, &filters)?;
    let table = item_table(&state.db, &project, filter, by_rank()).await?;
    Ok(table.download(&dated(&format!("{} items", project.key), "csv")))
}

/// What a query finds, in its order.
pub async fn found(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key)): ProjectAddress,
    Body(input): Body<queries::Run>,
) -> ApiResult<Response> {
    let db = &state.db;
    let project = project_for(db, &user, &org, &key, Role::Viewer).await?;
    let now = queries::now(db, &project, &user, input.clock).await?;
    let filter = input.definition.filter(&project, &now)?;
    let (path, direction) = input.definition.sort_path(&project)?;
    let order = order(&path, direction);
    let table = item_table(db, &project, filter, order).await?;
    Ok(table.download(&dated(&format!("{} items", project.key), "csv")))
}

async fn sprint_table(db: &Db, project: &Project) -> ApiResult<Table> {
    let done = doc! { "$cond": [{ "$eq": ["$category", "done"] }, 1_i64, 0_i64] };
    let some = doc! { "$ifNull": ["$points", 0.0] };
    let done_points = doc! { "$cond": [{ "$eq": ["$category", "done"] }, &some, 0.0] };
    let steps = [
        doc! { "$match": { "project_id": project.id, "sprint_id": { "$ne": null } } },
        doc! { "$group": {
            "_id": "$sprint_id", "items": { "$sum": 1_i64 }, "done": { "$sum": done },
            "points": { "$sum": some }, "done_points": { "$sum": done_points },
        } },
    ];
    let rows: Vec<Document> = db.items().aggregate(steps).await?.try_collect().await?;
    let sums: HashMap<ObjectId, Document> = rows
        .into_iter()
        .filter_map(|row| Some((row.get_object_id("_id").ok()?, row)))
        .collect();
    let lines = sprints_of(db, project)
        .await?
        .into_iter()
        .map(move |sprint| {
            let sum = |name: &str| {
                let value = sums.get(&sprint.id).and_then(|row| row.get(name));
                match value {
                    Some(Bson::Double(points)) => points.to_string(),
                    Some(Bson::Int64(count)) => count.to_string(),
                    _ => "0".into(),
                }
            };
            let sums = ["items", "done", "points", "done_points"].map(sum);
            let about = [sprint.name, sprint.start, sprint.end, sprint.goal];
            Ok(line(about.into_iter().chain(sums)))
        });
    let lines: Vec<_> = lines.collect();
    let head = [
        "Name",
        "First day",
        "Last day",
        "Goal",
        "Items",
        "Items done",
        "Points",
        "Points done",
    ];
    Ok(Table::new(head, stream::iter(lines)))
}

pub async fn sprints(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key)): ProjectAddress,
) -> ApiResult<Response> {
    let project = project_for(&state.db, &user, &org, &key, Role::Viewer).await?;
    let table = sprint_table(&state.db, &project).await?;
    Ok(table.download(&dated(&format!("{} sprints", project.key), "csv")))
}

/// Test cases, with a line for each step. Only the first says which case it is.
pub async fn case_table(db: &Db, project: &Project) -> ApiResult<Table> {
    let filter = doc! { "project_id": project.id };
    let found = db
        .test_cases()
        .find(filter)
        .sort(doc! { "number": 1 })
        .await?;
    let key = project.key.clone();
    let lines = found.map_err(ApiError::from).map_ok(move |case: TestCase| {
        let items: Vec<String> = case.items.iter().map(|n| format!("{key}-{n}")).collect();
        let about = [
            case.number.to_string(),
            case.title,
            case.area,
            items.join("; "),
        ];
        if case.steps.is_empty() {
            return line(about.into_iter().chain(["", "", ""].map(String::from)));
        }
        let steps = case.steps.into_iter().enumerate().map(|(at, step)| {
            let about = if at == 0 {
                about.clone()
            } else {
                Default::default()
            };
            let step = [(at + 1).to_string(), step.action, step.expected];
            line(about.into_iter().chain(step))
        });
        steps.collect()
    });
    Ok(Table::new(CASE, lines))
}

pub async fn cases(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key)): ProjectAddress,
) -> ApiResult<Response> {
    let project = project_for(&state.db, &user, &org, &key, Role::Viewer).await?;
    let table = case_table(&state.db, &project).await?;
    Ok(table.download(&dated(&format!("{} test cases", project.key), "csv")))
}

fn result_table(project: &Project, run: TestRun) -> Table {
    let lines = run.results.into_iter().map(|result| {
        let outcome = match result.outcome {
            Some(Outcome::Passed) => "Passed",
            Some(Outcome::Failed) => "Failed",
            Some(Outcome::Blocked) => "Blocked",
            Some(Outcome::Skipped) => "Skipped",
            None => "",
        };
        let bug = result.bug.map(|n| format!("{}-{n}", project.key));
        Ok(line([
            result.number.to_string(),
            result.title,
            result.area,
            outcome.into(),
            result.note,
            bug.unwrap_or_default(),
            result.by_name.unwrap_or_default(),
            result.at.map(moment).unwrap_or_default(),
        ]))
    });
    let head = [
        "Number", "Title", "Area", "Result", "Note", "Bug", "By", "At (UTC)",
    ];
    Table::new(head, stream::iter(lines.collect::<Vec<_>>()))
}

pub async fn results(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key, number)): Path<(String, String, i64)>,
) -> ApiResult<Response> {
    let project = project_for(&state.db, &user, &org, &key, Role::Viewer).await?;
    let filter = doc! { "project_id": project.id, "number": number };
    let run = state.db.test_runs().find_one(filter).await?;
    let run = run.ok_or(ApiError::NotFound("Test run not found."))?;
    let name = file_name(&format!("{} {}.csv", project.key, run.name));
    Ok(result_table(&project, run).download(&name))
}

/// Where each page goes in a folder of files: under the pages above it, in the same order as
/// in the app.
fn page_paths(pages: &[(ObjectId, String, Option<ObjectId>)]) -> HashMap<ObjectId, String> {
    let known: HashSet<ObjectId> = pages.iter().map(|(id, ..)| *id).collect();
    let mut paths: HashMap<ObjectId, String> = HashMap::new();
    let mut taken = HashSet::new();
    let mut left: Vec<_> = pages.iter().collect();
    while !left.is_empty() {
        let before = left.len();
        left.retain(|(id, title, parent)| {
            let folder = match parent.filter(|id| known.contains(id)) {
                None => String::new(),
                Some(parent) => match paths.get(&parent) {
                    Some(path) => format!("{path}/"),
                    None => return true,
                },
            };
            let name = file_name(title);
            let path = (1..)
                .map(|n| match n {
                    1 => format!("{folder}{name}"),
                    n => format!("{folder}{name} ({n})"),
                })
                // Some systems don't tell capitals apart.
                .find(|path| taken.insert(path.to_lowercase()));
            paths.insert(*id, path.unwrap_or_default());
            false
        });
        if left.len() == before {
            break;
        }
    }
    paths
}

/// Puts the pages in as Markdown files.
async fn add_pages(archive: &Archive, db: &Db, project: &Project, folder: &str) -> ApiResult<()> {
    let filter = doc! { "project_id": project.id };
    let order = doc! { "position": 1, "_id": 1 };
    let few = doc! { "_id": 1, "title": 1, "parent": 1 };
    let all = db.pages().clone_with_type::<Document>();
    let all = all
        .find(filter.clone())
        .projection(few)
        .sort(order.clone())
        .await?;
    let all: Vec<Document> = all.try_collect().await?;
    let all: Vec<_> = all
        .iter()
        .filter_map(|page| {
            let title = page.get_str("title").ok()?.to_owned();
            Some((
                page.get_object_id("_id").ok()?,
                title,
                page.get_object_id("parent").ok(),
            ))
        })
        .collect();
    let paths = page_paths(&all);
    let mut pages = db.pages().find(filter).sort(order).await?;
    while let Some(page) = pages.try_next().await? {
        let page: WikiPage = page;
        // One that was made a moment ago may not have been counted in.
        let Some(path) = paths.get(&page.id) else {
            continue;
        };
        let name = path.rsplit('/').next().unwrap_or_default();
        let body = if name == page.title {
            page.body
        } else {
            // Not every title can be the name of a file, so the page says it as well.
            let title = serde_json::to_string(&page.title).unwrap_or_default();
            format!("---\ntitle: {title}\n---\n\n{}", page.body)
        };
        let contents = stream::iter([Ok::<_, ApiError>(body)]);
        archive.add(format!("{folder}{path}.md"), contents).await?;
    }
    Ok(())
}

pub async fn pages(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key)): ProjectAddress,
) -> ApiResult<Response> {
    let project = project_for(&state.db, &user, &org, &key, Role::Viewer).await?;
    let name = dated(&format!("{} docs", project.key), "zip");
    Ok(Archive::download(&name, |archive| async move {
        add_pages(&archive, &state.db, &project, "").await?;
        Ok(archive)
    }))
}

async fn comment_table(db: &Db, project: &Project) -> ApiResult<Table> {
    let steps = [
        doc! { "$match": { "project_id": project.id } },
        doc! { "$sort": { "number": 1 } },
        doc! { "$project": { "number": 1 } },
        doc! { "$lookup": {
            "from": "comments", "localField": "_id", "foreignField": "item_id", "as": "comments",
            "pipeline": [{ "$sort": { "created_at": 1, "_id": 1 } }],
        } },
        doc! { "$unwind": "$comments" },
        doc! { "$replaceWith": { "$mergeObjects": ["$comments", { "number": "$number" }] } },
    ];
    let found = db.items().aggregate(steps).await?;
    let key = project.key.clone();
    let lines = found
        .map_err(ApiError::from)
        .and_then(move |row: Document| {
            let number = row.get_i64("number").unwrap_or_default();
            let comment = mongodb::bson::from_document::<Comment>(row);
            let line = comment.map(|c| {
                let item = format!("{key}-{number}");
                line([item, c.author_name, moment(c.created_at), c.body])
            });
            std::future::ready(line.map_err(|e| ApiError::Internal(e.to_string())))
        });
    Ok(Table::new(["Item", "By", "At (UTC)", "Comment"], lines))
}

async fn add_files(archive: &Archive, db: &Db, project: &Project) -> ApiResult<()> {
    let with_files = doc! { "project_id": project.id, "attachment_count": { "$gt": 0 } };
    let few = doc! { "description": 0 };
    let items = db.items().find(with_files).projection(few).await?;
    let items: Vec<WorkItem> = items.try_collect().await?;
    let numbers: HashMap<ObjectId, i64> = items.iter().map(|i| (i.id, i.number)).collect();
    let (all, oldest) = (doc! { "project_id": project.id }, doc! { "_id": 1 });
    let files = db.attachments().find(all).sort(oldest).await?;
    let files: Vec<Attachment> = files.try_collect().await?;
    let mut taken = HashSet::new();
    for file in files {
        let Some(number) = numbers.get(&file.item_id) else {
            continue;
        };
        let folder = format!("files/{}-{number}", project.key);
        let name = file_name(&file.name);
        let path = (1..)
            .map(|n| match n {
                1 => format!("{folder}/{name}"),
                n => format!("{folder}/({n}) {name}"),
            })
            .find(|path| taken.insert(path.to_lowercase()));
        // Deleted since the list was read.
        let Ok(contents) = db
            .files()
            .open_download_stream(Bson::ObjectId(file.id))
            .await
        else {
            continue;
        };
        let contents = ReaderStream::with_capacity(contents.compat(), 64 * 1024)
            .map_err(|e| ApiError::Internal(e.to_string()));
        archive.add(path.unwrap_or_default(), contents).await?;
    }
    Ok(())
}

/// All of a project in one file: tables, pages and attached files. Repositories are not in
/// it, as Git takes those out whole.
pub async fn everything(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key)): ProjectAddress,
) -> ApiResult<Response> {
    let project = project_for(&state.db, &user, &org, &key, Role::Admin).await?;
    let note = log::note(project.org_id, &user, "project.exported", &project.key);
    state.db.write_all(&[note]).await?;
    let name = dated(&project.key, "zip");
    Ok(Archive::download(&name, |archive| async move {
        let db = &state.db;
        let all = doc! { "project_id": project.id };
        let items = item_table(db, &project, all.clone(), by_rank()).await?;
        archive.add_table("items.csv", items).await?;
        archive
            .add_table("comments.csv", comment_table(db, &project).await?)
            .await?;
        archive
            .add_table("sprints.csv", sprint_table(db, &project).await?)
            .await?;
        archive
            .add_table("test cases.csv", case_table(db, &project).await?)
            .await?;
        let mut runs = db.test_runs().find(all).sort(doc! { "number": 1 }).await?;
        while let Some(run) = runs.try_next().await? {
            let run: TestRun = run;
            let name = format!("test runs/{} {}.csv", run.number, file_name(&run.name));
            archive
                .add_table(&name, result_table(&project, run))
                .await?;
        }
        add_pages(&archive, db, &project, "docs/").await?;
        add_files(&archive, db, &project).await?;
        Ok(archive)
    }))
}

pub async fn audit(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(org): Path<String>,
) -> ApiResult<Response> {
    let org = org_for(&state.db, &user, &org, OrgRole::Admin).await?;
    let filter = doc! { "org_id": org.id };
    let rows = state
        .db
        .audit()
        .find(filter)
        .sort(doc! { "_id": -1 })
        .await?;
    let lines = rows.map_err(ApiError::from).map_ok(|row: Document| {
        let at = row
            .get_datetime("at")
            .map(|at| moment(*at))
            .unwrap_or_default();
        let words = ["actor_name", "action", "target"];
        let words = words.map(|name| row.get_str(name).unwrap_or_default().to_owned());
        line([at].into_iter().chain(words))
    });
    let table = Table::new(["At (UTC)", "Who", "What", "To what"], lines);
    Ok(table.download(&dated(&format!("{} audit log", org.slug), "csv")))
}

/// Who is in an organisation, and what they can open.
pub async fn members(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(org): Path<String>,
) -> ApiResult<Response> {
    let db = &state.db;
    let org: Org = org_for(db, &user, &org, OrgRole::Admin).await?;
    let ids: Vec<ObjectId> = org.members.iter().map(|m| m.user_id).collect();
    let mut users: Vec<User> = db
        .users()
        .find(doc! { "_id": { "$in": ids } })
        .await?
        .try_collect()
        .await?;
    users.sort_by_key(|u| u.name.to_lowercase());
    let (all, by_key) = (doc! { "org_id": org.id }, doc! { "key": 1 });
    let projects = db.projects().find(all).sort(by_key).await?;
    let projects: Vec<Project> = projects.try_collect().await?;
    let lines = users.into_iter().filter_map(|person| {
        let (role, all) = match org.role_of(person.id)? {
            OrgRole::Owner => ("Owner", true),
            OrgRole::Admin => ("Admin", true),
            OrgRole::Member => ("Member", false),
        };
        let theirs = projects.iter().filter_map(|project| {
            let member = project.members.iter().find(|m| m.user_id == person.id)?;
            let role = match member.role {
                Role::Viewer => "viewer",
                Role::Member => "member",
                Role::Admin => "admin",
            };
            Some(format!("{} ({role})", project.key))
        });
        let theirs = match all {
            true => "All (admin)".into(),
            false => theirs.collect::<Vec<_>>().join("; "),
        };
        let position = org.members.iter().find(|m| m.user_id == person.id)?;
        let position = position.position.clone();
        Some(Ok(line([
            person.name,
            person.email,
            position,
            role.into(),
            theirs,
        ])))
    });
    let lines = stream::iter(lines.collect::<Vec<_>>());
    let table = Table::new(["Name", "Email", "Position", "Role", "Projects"], lines);
    Ok(table.download(&dated(&format!("{} members", org.slug), "csv")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages_go_under_the_pages_above_them() {
        let ids: Vec<ObjectId> = (0..5).map(|_| ObjectId::new()).collect();
        let page = |at: usize, title: &str, parent: Option<usize>| {
            (ids[at], title.to_owned(), parent.map(|p| ids[p]))
        };
        // Children can come before their parents, and names can clash.
        let paths = page_paths(&[
            page(0, "Steps", Some(1)),
            page(1, "How/to", None),
            page(2, "how-to", None),
            page(3, "Steps", Some(2)),
            (ids[4], "Lost".into(), Some(ObjectId::new())),
        ]);
        let all: Vec<&str> = ids.iter().map(|id| paths[id].as_str()).collect();
        assert_eq!(
            all,
            [
                "How-to/Steps",
                "How-to",
                "how-to (2)",
                "how-to (2)/Steps",
                "Lost"
            ]
        );
    }
}
