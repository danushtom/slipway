//! Subscription plans and what each one allows. This is the only place to change them.
//!
//! The limits are starting values, not a pricing decision. No payment provider is connected
//! yet, so changing plan costs nothing; see `SLIPWAY_PLAN_CHANGES` in the README.

use serde::{Deserialize, Serialize};

const MB: i64 = 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Plan {
    Free,
    Team,
    Business,
}

/// `None` means there is no limit.
#[derive(Clone, Copy, Debug, Serialize)]
pub struct Limits {
    pub people: Option<i64>,
    pub projects: Option<i64>,
    /// Bytes of attached files.
    pub storage: Option<i64>,
}

impl Plan {
    pub const ALL: [Self; 3] = [Self::Free, Self::Team, Self::Business];

    pub fn limits(self) -> Limits {
        match self {
            Self::Free => Limits {
                people: Some(5),
                projects: Some(3),
                storage: Some(500 * MB),
            },
            Self::Team => Limits {
                people: Some(50),
                projects: Some(50),
                storage: Some(20 * 1024 * MB),
            },
            Self::Business => Limits {
                people: None,
                projects: None,
                storage: None,
            },
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Free => "free",
            Self::Team => "team",
            Self::Business => "business",
        }
    }
}

/// Whether `count` things leave room for one more.
pub fn has_room(limit: Option<i64>, count: i64) -> bool {
    limit.is_none_or(|limit| count < limit)
}

/// "500 MB" or "20 GB".
pub fn megabytes(bytes: i64) -> String {
    let mb = bytes / MB;
    if mb >= 1024 {
        format!("{} GB", mb / 1024)
    } else {
        format!("{mb} MB")
    }
}
