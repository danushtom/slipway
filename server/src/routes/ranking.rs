//! Order of work items. Each has a `rank`, lowest first, with ties broken by number. Moving
//! an item gives it a rank between its new neighbours, so only that one document changes.

use futures_util::TryStreamExt;
use mongodb::bson::{doc, oid::ObjectId};

use super::items::find;
use crate::{
    db::{Db, ITEMS},
    error::{ApiError, ApiResult},
    models::WorkItem,
};

/// Gap left between neighbours, so there is room to drop items in between.
pub const STEP: f64 = 1024.0;
/// Below this gap the project is spread out again, well before floating point runs out.
const MIN_GAP: f64 = 1e-6;

#[derive(Clone, Copy)]
pub enum Place {
    Before(i64),
    After(i64),
    Last,
}

pub async fn last(db: &Db, project_id: ObjectId) -> ApiResult<f64> {
    let last = db
        .items()
        .find_one(doc! { "project_id": project_id })
        .sort(doc! { "rank": -1, "number": -1 })
        .await?;
    Ok(last.map_or(0.0, |item| item.rank) + STEP)
}

/// The rank that puts item `moving` in the given place.
pub async fn rank_for(db: &Db, project_id: ObjectId, moving: i64, place: Place) -> ApiResult<f64> {
    if let Some(rank) = between(db, project_id, moving, place).await? {
        return Ok(rank);
    }
    spread_out(db, project_id).await?;
    between(db, project_id, moving, place)
        .await?
        .ok_or_else(|| ApiError::Internal("no gap after spreading ranks out".into()))
}

/// `None` means the neighbours are too close together to fit anything in between.
async fn between(
    db: &Db,
    project_id: ObjectId,
    moving: i64,
    place: Place,
) -> ApiResult<Option<f64>> {
    let (low, high) = match place {
        Place::Last => return last(db, project_id).await.map(Some),
        Place::Before(number) => {
            let next = find(db, project_id, number).await?;
            let previous = neighbour(db, &next, moving, "$lt", -1).await?;
            (previous.unwrap_or(next.rank - 2.0 * STEP), next.rank)
        }
        Place::After(number) => {
            let previous = find(db, project_id, number).await?;
            let next = neighbour(db, &previous, moving, "$gt", 1).await?;
            (previous.rank, next.unwrap_or(previous.rank + 2.0 * STEP))
        }
    };
    Ok((high - low >= MIN_GAP).then_some((low + high) / 2.0))
}

/// Rank of the closest item on one side of `item`, leaving out the one being moved.
async fn neighbour(
    db: &Db,
    item: &WorkItem,
    moving: i64,
    side: &str,
    direction: i32,
) -> ApiResult<Option<f64>> {
    let found = db
        .items()
        .find_one(doc! {
            "project_id": item.project_id,
            "number": { "$ne": moving },
            "$or": [
                { "rank": { side: item.rank } },
                { "rank": item.rank, "number": { side: item.number } },
            ],
        })
        .sort(doc! { "rank": direction, "number": direction })
        .await?;
    Ok(found.map(|item| item.rank))
}

/// Spaces a project's items evenly again, keeping their order. Rarely needed: it takes about
/// 30 drops in a row into the same gap. MongoDB does all the work in one command.
async fn spread_out(db: &Db, project_id: ObjectId) -> ApiResult<()> {
    db.items()
        .aggregate([
            doc! { "$match": { "project_id": project_id } },
            doc! { "$setWindowFields": {
                "sortBy": { "rank": 1, "number": 1 },
                "output": { "position": {
                    "$sum": 1, "window": { "documents": ["unbounded", "current"] },
                } },
            } },
            doc! { "$project": { "rank": { "$multiply": ["$position", STEP] } } },
            doc! { "$merge": {
                "into": ITEMS, "on": "_id", "whenMatched": "merge", "whenNotMatched": "discard",
            } },
        ])
        .await?
        .try_next()
        .await?;
    Ok(())
}
