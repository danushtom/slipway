//! What people can do with their own data: see it all, take it with them, and have it
//! deleted. Also what they agree to.

use std::collections::HashMap;

use axum::{
    Json,
    extract::State,
    http::{StatusCode, header::SET_COOKIE},
    response::{IntoResponse, Response},
};
use chrono::Utc;
use futures_util::{TryStreamExt, stream};
use mongodb::bson::{Bson, DateTime, Document, doc, oid::ObjectId, to_bson};
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio_util::{compat::FuturesAsyncReadCompatExt, io::ReaderStream};

use super::{Body, Path, events::Reach, iso};
use crate::{
    AppState, ai,
    auth::{self, SessionUser},
    db::Db,
    error::{ApiError, ApiResult, bad},
    leaving::{self, consequences},
    legal::Legal,
    mail,
    models::{Activity, Attachment, Comment, Org, Project, Pull, PullComment, User},
    sheet::{Archive, Table, file_name, line},
};

/// Copies of all their data that someone can ask for in 15 minutes. Each looks through a lot.
const COPIES: u32 = 5;
const ATTEMPTS: u32 = 10;

/// The terms, the privacy policy and who is behind them. Open to everyone.
pub async fn legal(State(state): State<AppState>) -> ApiResult<Json<Legal>> {
    let legal = state.legal.as_ref();
    let legal = legal.ok_or(ApiError::NotFound(
        "Whoever runs this server has not published any terms.",
    ))?;
    Ok(Json((**legal).clone()))
}

/// Ends emails to the address that the link was sent to. Mail programs call this themselves
/// when someone uses their button, so it does not take a sign-in.
pub async fn stop_mail(
    State(state): State<AppState>,
    Path(token): Path<String>,
) -> ApiResult<StatusCode> {
    mail::stop(&state, &token).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
pub struct Yes {
    /// The date of the terms that were shown.
    date: String,
}

pub async fn agree(
    State(state): State<AppState>,
    SessionUser(user): SessionUser,
    Body(yes): Body<Yes>,
) -> ApiResult<StatusCode> {
    if let Some(legal) = &state.legal {
        let agreed = to_bson(&legal.agree(Some(&yes.date))?)?;
        let set = doc! { "$set": { "agreed": agreed } };
        state
            .db
            .users()
            .update_one(doc! { "_id": user.id }, set)
            .await?;
    }
    Ok(StatusCode::NO_CONTENT)
}

/// What would happen to someone's organisations if they deleted their account.
#[derive(Serialize)]
pub struct Leaving {
    /// Names of those that would be deleted with it, as nobody else is there.
    deleted: Vec<String>,
    /// Names of those that need another owner first.
    stuck: Vec<String>,
}

pub async fn leaving(
    State(state): State<AppState>,
    SessionUser(user): SessionUser,
) -> ApiResult<Json<Leaving>> {
    let all = consequences(&state.db, user.id).await?;
    let names = |orgs: Vec<Org>| orgs.into_iter().map(|org| org.name).collect();
    Ok(Json(Leaving {
        deleted: names(all.alone),
        stuck: names(all.stuck),
    }))
}

#[derive(Deserialize)]
pub struct Farewell {
    /// Their email address, to make sure that they mean it.
    email: String,
    /// Needed from those who have one.
    #[serde(default)]
    password: String,
}

/// Deletes the account of whoever is signed in.
pub async fn delete(
    State(state): State<AppState>,
    SessionUser(user): SessionUser,
    Body(input): Body<Farewell>,
) -> ApiResult<Response> {
    let attempts = format!("password {}", user.id);
    state.limiter.hit(&attempts, ATTEMPTS)?;
    if input.email.trim().to_lowercase() != user.email {
        return Err(bad("That is not the email address of this account."));
    }
    if !user.password_hash.is_empty() && state.passwords {
        let hash = Some(user.password_hash.clone());
        if input.password.chars().count() > 256
            || !auth::verify_password(input.password, hash).await?
        {
            return Err(bad("Your password is not right."));
        }
    }
    let rest = leaving::delete_account(&state, &user).await?;
    let cookie = auth::no_session(&state);
    tokio::spawn(async move { rest.finish(&state).await });
    Ok((StatusCode::NO_CONTENT, [(SET_COOKIE, cookie)]).into_response())
}

fn moment(at: DateTime) -> String {
    iso(at)
        .chars()
        .take(16)
        .collect::<String>()
        .replace('T', " ")
}

/// Everything about the person who asks, as files that other programs can read. What they
/// wrote is in it where they can still see it: the rest belongs to organisations that they
/// have left.
pub async fn export(
    State(state): State<AppState>,
    SessionUser(user): SessionUser,
) -> ApiResult<Response> {
    state.limiter.hit(&format!("copy {}", user.id), COPIES)?;
    let name = format!("My Slipway data {}.zip", Utc::now().format("%Y-%m-%d"));
    Ok(Archive::download(&name, |archive| async move {
        let db = &state.db;
        let reach = Reach::load(db, user.id).await?;
        let account = account(db, &user).await?;
        let text = serde_json::to_string_pretty(&account)
            .map_err(|e| ApiError::Internal(e.to_string()))?;
        archive.add("account.json".into(), once(text)).await?;
        if let Some(photo) = db.photos().find_one(doc! { "_id": user.id }).await? {
            let ending = photo.content_type.rsplit('/').next().unwrap_or("image");
            let name = format!("photo.{}", file_name(ending));
            archive.add(name, once(photo.data.bytes)).await?;
        }
        let tables = [
            ("comments.csv", comments(db, &user, &reach).await?),
            ("changes.csv", changes(db, &user, &reach).await?),
            ("pull requests.csv", pulls(db, &user, &reach).await?),
            ("review comments.csv", remarks(db, &user, &reach).await?),
            ("notifications.csv", news(db, &user).await?),
        ];
        for (name, table) in tables {
            archive.add_table(name, table).await?;
        }
        add_files(&archive, db, &user, &reach).await?;
        let theirs = doc! { "user_id": user.id };
        let chats = db.kept::<ai::chat::Chat>(ai::CHATS).find(theirs).await?;
        let chats: Vec<ai::chat::Chat> = chats.try_collect().await?;
        if !chats.is_empty() {
            let chats: Vec<_> = chats.iter().map(ai::chat::Chat::copy).collect();
            let text = serde_json::to_string_pretty(&chats)
                .map_err(|e| ApiError::Internal(e.to_string()))?;
            archive.add("assistant.json".into(), once(text)).await?;
        }
        Ok(archive)
    }))
}

fn once<T>(contents: T) -> impl futures_util::Stream<Item = Result<T, ApiError>> {
    stream::iter([Ok(contents)])
}

async fn account(db: &Db, user: &User) -> ApiResult<serde_json::Value> {
    let theirs = doc! { "user_id": user.id };
    let member = doc! { "members.user_id": user.id };
    let orgs: Vec<Org> = db.orgs().find(member.clone()).await?.try_collect().await?;
    let projects = db.projects().find(member).await?;
    let projects: Vec<Project> = projects.try_collect().await?;
    let tokens: Vec<_> = db
        .tokens()
        .find(theirs.clone())
        .await?
        .try_collect()
        .await?;
    let apps = db.connections().find(theirs.clone()).await?;
    let apps: Vec<_> = apps.try_collect().await?;
    let sessions = db.sessions().find(theirs).await?;
    let sessions: Vec<_> = sessions.try_collect().await?;
    let queries = db.queries().find(doc! { "owner_id": user.id }).await?;
    let queries: Vec<_> = queries.try_collect().await?;

    let places: Vec<_> = orgs
        .iter()
        .filter_map(|org| {
            let me = org.members.iter().find(|m| m.user_id == user.id)?;
            let projects = projects.iter().filter(|p| p.org_id == org.id);
            let projects = projects.filter_map(|p| {
                let me = p.members.iter().find(|m| m.user_id == user.id)?;
                Some(json!({ "key": p.key, "name": p.name, "role": me.role }))
            });
            Some(json!({
                "name": org.name, "address": org.slug, "role": me.role, "position": me.position,
                "projects": projects.collect::<Vec<_>>(),
            }))
        })
        .collect();
    let tokens = tokens.iter().map(|t| {
        json!({
            "name": t.name, "can_write": t.can_write, "created_at": iso(t.created_at),
            "last_used_at": t.last_used_at.map(iso), "expires_at": t.expires_at.map(iso),
        })
    });
    let apps = apps.iter().map(|a| {
        json!({
            "name": a.name, "can_write": a.can_write, "created_at": iso(a.created_at),
            "last_used_at": a.last_used_at.map(iso), "expires_at": iso(a.expires_at),
        })
    });
    let sessions = sessions
        .iter()
        .map(|s| json!({ "ends_at": iso(s.expires_at) }));
    let queries = queries
        .iter()
        .map(|q| json!({ "name": q.name, "shared": q.shared }));
    let agreed = user.agreed.as_ref();
    let agreed = agreed.map(|yes| json!({ "terms_from": yes.date, "at": iso(yes.at) }));
    Ok(json!({
        "name": user.name,
        "email": user.email,
        "email_confirmed": user.verified,
        "wants_emails": user.mail_me,
        "has_password": !user.password_hash.is_empty(),
        "single_sign_on": user.sso,
        "created_at": iso(user.created_at),
        "agreed_to": agreed,
        "organisations": places,
        "access_tokens": tokens.collect::<Vec<_>>(),
        "connected_apps": apps.collect::<Vec<_>>(),
        "sessions": sessions.collect::<Vec<_>>(),
        "saved_queries": queries.collect::<Vec<_>>(),
    }))
}

/// Adds the work item to records that only know its id, and drops those of projects that are
/// out of reach.
fn with_item(filter: Document, reach: &Reach) -> [Document; 5] {
    let within: Vec<ObjectId> = reach.projects.keys().copied().collect();
    [
        doc! { "$match": filter },
        doc! { "$sort": { "_id": 1 } },
        doc! { "$lookup": {
            "from": "work_items", "localField": "item_id", "foreignField": "_id", "as": "item",
            "pipeline": [{ "$project": { "project_id": 1, "number": 1 } }],
        } },
        doc! { "$unwind": "$item" },
        doc! { "$match": { "item.project_id": { "$in": within } } },
    ]
}

/// "acme/WEB-12" for a record from `with_item`.
fn item_of(row: &Document, places: &HashMap<ObjectId, String>) -> String {
    let find = || {
        let item = row.get_document("item").ok()?;
        let place = places.get(&item.get_object_id("project_id").ok()?)?;
        Some(format!("{place}-{}", item.get_i64("number").ok()?))
    };
    find().unwrap_or_default()
}

fn unreadable(error: mongodb::bson::de::Error) -> ApiError {
    ApiError::Internal(error.to_string())
}

async fn comments(db: &Db, user: &User, reach: &Reach) -> ApiResult<Table> {
    let steps = with_item(doc! { "author_id": user.id }, reach);
    let found = db.comments().aggregate(steps).await?;
    let places = reach.projects.clone();
    let lines = found.map_err(ApiError::from).and_then(move |row| {
        let item = item_of(&row, &places);
        let comment = mongodb::bson::from_document::<Comment>(row).map_err(unreadable);
        std::future::ready(comment.map(|c| line([item, moment(c.created_at), c.body])))
    });
    Ok(Table::new(["Item", "At (UTC)", "Comment"], lines))
}

async fn changes(db: &Db, user: &User, reach: &Reach) -> ApiResult<Table> {
    let steps = with_item(doc! { "actor_id": user.id }, reach);
    let found = db.activity().aggregate(steps).await?;
    let places = reach.projects.clone();
    let lines = found.map_err(ApiError::from).and_then(move |row| {
        let item = item_of(&row, &places);
        let entry = mongodb::bson::from_document::<Activity>(row).map_err(unreadable);
        std::future::ready(entry.map(|entry| {
            let at = moment(entry.at);
            if entry.changes.is_empty() {
                return line([&*item, &*at, "created", "", ""]);
            }
            let lines = entry.changes.into_iter().map(|c| {
                let (from, to) = (c.from.unwrap_or_default(), c.to.unwrap_or_default());
                line([&*item, &*at, &*c.field, &*from, &*to])
            });
            lines.collect()
        }))
    });
    Ok(Table::new(
        ["Item", "At (UTC)", "What", "From", "To"],
        lines,
    ))
}

async fn pulls(db: &Db, user: &User, reach: &Reach) -> ApiResult<Table> {
    let within: Vec<ObjectId> = reach.projects.keys().copied().collect();
    let filter = doc! { "author_id": user.id, "project_id": { "$in": within } };
    let found = db.pulls().find(filter).sort(doc! { "_id": 1 }).await?;
    let places = reach.projects.clone();
    let lines = found.map_err(ApiError::from).map_ok(move |pull: Pull| {
        let place = places.get(&pull.project_id).cloned().unwrap_or_default();
        line([
            format!("{place}/{}", pull.repo),
            pull.number.to_string(),
            moment(pull.created_at),
            pull.title,
            pull.description,
        ])
    });
    let head = ["Repository", "Number", "At (UTC)", "Title", "Description"];
    Ok(Table::new(head, lines))
}

async fn remarks(db: &Db, user: &User, reach: &Reach) -> ApiResult<Table> {
    let within: Vec<ObjectId> = reach.projects.keys().copied().collect();
    let filter = doc! { "author_id": user.id, "project_id": { "$in": within } };
    let found = db
        .pull_comments()
        .find(filter)
        .sort(doc! { "_id": 1 })
        .await?;
    let places = reach.projects.clone();
    let lines = found.map_err(ApiError::from).map_ok(move |c: PullComment| {
        let project = places.get(&c.project_id).cloned().unwrap_or_default();
        let place = c.place.map(|p| format!("{}:{}", p.path, p.line));
        line([
            project,
            moment(c.created_at),
            place.unwrap_or_default(),
            c.body,
        ])
    });
    Ok(Table::new(
        ["Project", "At (UTC)", "Place", "Comment"],
        lines,
    ))
}

async fn news(db: &Db, user: &User) -> ApiResult<Table> {
    let found = db
        .notifications()
        .find(doc! { "user_id": user.id })
        .sort(doc! { "_id": 1 })
        .await?;
    let lines = found
        .map_err(ApiError::from)
        .map_ok(|n: crate::models::Notification| {
            let reason = to_bson(&n.reason).ok();
            let reason = reason.as_ref().and_then(Bson::as_str).unwrap_or_default();
            line([
                moment(n.created_at),
                n.path,
                n.title,
                reason.to_owned(),
                n.actor_name,
            ])
        });
    let head = ["At (UTC)", "Project", "About", "Reason", "By"];
    Ok(Table::new(head, lines))
}

/// The files they added to items.
async fn add_files(archive: &Archive, db: &Db, user: &User, reach: &Reach) -> ApiResult<()> {
    let within: Vec<ObjectId> = reach.projects.keys().copied().collect();
    let filter = doc! { "uploaded_by": user.id, "project_id": { "$in": within } };
    let files = db
        .attachments()
        .find(filter)
        .sort(doc! { "_id": 1 })
        .await?;
    let files: Vec<Attachment> = files.try_collect().await?;
    for (at, file) in files.into_iter().enumerate() {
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
        // Numbered, as two can have the same name.
        let name = format!("files/{} {}", at + 1, file_name(&file.name));
        archive.add(name, contents).await?;
    }
    Ok(())
}
