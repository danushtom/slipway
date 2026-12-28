//! Items that are probably about the same thing, so that nobody reports a bug twice. Plain
//! comparison of titles, so it is there without AI and at once.

use std::collections::BTreeSet;

use axum::{Json, extract::State};
use futures_util::TryStreamExt;
use mongodb::bson::doc;
use serde::{Deserialize, Serialize};

use super::{Path, Query, escape_regex};
use crate::{
    AppState,
    auth::{CurrentUser, project_for},
    error::ApiResult,
    models::{Category, Kind, Role, WorkItem},
};

/// How many are shown.
const SHOWN: usize = 5;
/// Among how many of the latest that share a word it looks.
const LOOKED_AT: i64 = 400;

/// Words that many titles have, whatever they are about.
const COMMON: [&str; 26] = [
    "with", "when", "that", "this", "from", "into", "have", "does", "doesn", "should", "could",
    "would", "cannot", "after", "before", "page", "make", "allow", "able", "user", "users",
    "about", "more", "than", "then", "there",
];

#[derive(Deserialize)]
pub struct Wanted {
    title: String,
}

#[derive(Serialize)]
pub struct Similar {
    number: i64,
    #[serde(rename = "type")]
    kind: Kind,
    title: String,
    state: String,
    category: Category,
    priority: i32,
    points: Option<f64>,
    assignee_id: Option<String>,
    tags: Vec<String>,
}

/// The words that say what a title is about, without their endings, so that "crashes" and
/// "crash" are the same.
fn stems(title: &str) -> BTreeSet<String> {
    let words = title.split(|c: char| !c.is_alphanumeric());
    words
        .map(str::to_lowercase)
        .filter(|word| word.chars().count() >= 3 && !COMMON.contains(&word.as_str()))
        .map(|word| {
            let ends = ["ing", "ies", "ed", "es", "s", "e"];
            let stem = ends.iter().find_map(|end| word.strip_suffix(end));
            match stem.filter(|stem| stem.chars().count() >= 4) {
                Some(stem) => stem.to_owned(),
                None => word,
            }
        })
        .collect()
}

/// How much two titles have in common, from 0 to 1. One word is not enough, unless there are no
/// more.
fn likeness(a: &BTreeSet<String>, b: &BTreeSet<String>) -> f64 {
    let common = a.intersection(b).count();
    let (shorter, longer) = (a.len().min(b.len()), a.len().max(b.len()));
    if common == 0 || (common == 1 && longer > 2) {
        return 0.0;
    }
    // Mostly what the shorter one has, and a little how alike they are as a whole.
    0.8 * common as f64 / shorter as f64 + 0.2 * common as f64 / longer as f64
}

pub async fn list(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key)): Path<(String, String)>,
    Query(wanted): Query<Wanted>,
) -> ApiResult<Json<Vec<Similar>>> {
    let db = &state.db;
    let project = project_for(db, &user, &org, &key, Role::Viewer).await?;
    let title: String = wanted.title.chars().take(300).collect();
    let mine = stems(&title);
    if mine.is_empty() {
        return Ok(Json(Vec::new()));
    }
    let any: Vec<String> = mine.iter().map(|stem| escape_regex(stem)).collect();
    let pattern = doc! { "$regex": any.join("|"), "$options": "i" };
    let found: Vec<WorkItem> = db
        .items()
        .find(doc! { "project_id": project.id, "title": pattern })
        .projection(doc! { "description": 0 })
        .sort(doc! { "number": -1 })
        .limit(LOOKED_AT)
        .await?
        .try_collect()
        .await?;
    let mut found: Vec<(f64, WorkItem)> = found
        .into_iter()
        .map(|item| (likeness(&mine, &stems(&item.title)), item))
        .filter(|(alike, _)| *alike >= 0.5)
        .collect();
    // Of those that are equally alike, the ones that are still open come first.
    found.sort_by(|(a, one), (b, other)| {
        let done = |item: &WorkItem| item.category == Category::Done;
        b.total_cmp(a).then(done(one).cmp(&done(other)))
    });
    let similar = found.into_iter().take(SHOWN).map(|(_, item)| Similar {
        number: item.number,
        kind: item.kind,
        title: item.title,
        state: item.state,
        category: item.category,
        priority: item.priority,
        points: item.points,
        assignee_id: item.assignee_id.map(|id| id.to_hex()),
        tags: item.tags,
    });
    Ok(Json(similar.collect()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn titles_about_the_same_thing_are_alike() {
        let alike = |a: &str, b: &str| likeness(&stems(a), &stems(b));
        assert!(alike("Login crashes on Safari", "Crash at login with Safari 18") > 0.7);
        assert!(alike("Export invoices as PDF", "Exporting an invoice to pdf") > 0.7);
        assert!(alike("Search", "Search is slow") > 0.5);
        assert_eq!(
            alike("Login crashes on Safari", "Safari icon is blurry"),
            0.0
        );
        assert_eq!(alike("The user should be able to", "Search is slow"), 0.0);
    }
}
