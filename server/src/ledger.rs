//! A running record of how much work each sprint holds and how much of it is done. Burndown
//! charts are added up from it, so they are exact for every past day.

use mongodb::bson::{DateTime, doc, oid::ObjectId};

use crate::{
    db::{Op, SPRINT_LOG},
    models::{Category, WorkItem},
};

/// What one item adds to its sprint.
#[derive(Clone, Copy, PartialEq)]
struct Share {
    sprint_id: ObjectId,
    items: i64,
    points: f64,
    done_items: i64,
    done_points: f64,
}

impl Share {
    fn of(item: &WorkItem) -> Option<Self> {
        let points = item.points.unwrap_or(0.0);
        let done = item.category == Category::Done;
        Some(Self {
            sprint_id: item.sprint_id?,
            items: 1,
            points,
            done_items: i64::from(done),
            done_points: if done { points } else { 0.0 },
        })
    }

    fn minus(self, other: Self) -> Self {
        Self {
            sprint_id: self.sprint_id,
            items: self.items - other.items,
            points: self.points - other.points,
            done_items: self.done_items - other.done_items,
            done_points: self.done_points - other.done_points,
        }
    }

    fn removed(self) -> Self {
        self.minus(self).minus(self)
    }

    fn entry(self, project_id: ObjectId) -> Op {
        Op::Insert(
            SPRINT_LOG,
            doc! {
                "_id": ObjectId::new(),
                "project_id": project_id,
                "sprint_id": self.sprint_id,
                "at": DateTime::now(),
                "items": self.items,
                "points": self.points,
                "done_items": self.done_items,
                "done_points": self.done_points,
            },
        )
    }
}

/// Entries for an item that was created (`before` is none), changed, or deleted (`after` is
/// none). Usually empty: most changes do not touch a sprint's totals.
pub fn record(before: Option<&WorkItem>, after: Option<&WorkItem>) -> Vec<Op> {
    let Some(project_id) = before.or(after).map(|item| item.project_id) else {
        return vec![];
    };
    let shares = match (before.and_then(Share::of), after.and_then(Share::of)) {
        (before, after) if before == after => vec![],
        (Some(before), Some(after)) if before.sprint_id == after.sprint_id => {
            vec![after.minus(before)]
        }
        (before, after) => before
            .map(Share::removed)
            .into_iter()
            .chain(after)
            .collect(),
    };
    shares
        .into_iter()
        .map(|share| share.entry(project_id))
        .collect()
}
