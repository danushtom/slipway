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
    /// Minutes a month on the build machines of this server, where it has some. Never without a
    /// limit: every one of them costs money. A minute costs about 0.11 cents on a machine that
    /// is well used (see docs/DEPLOY.md).
    pub build_minutes: i64,
    /// Jobs on those machines at the same time.
    pub builds_at_once: i64,
    /// Answers of the AI in a month for each person. Everyone shares them.
    pub answers: i64,
}

impl Plan {
    pub const ALL: [Self; 3] = [Self::Free, Self::Team, Self::Business];

    pub fn limits(self) -> Limits {
        match self {
            Self::Free => Limits {
                people: Some(5),
                projects: Some(3),
                storage: Some(500 * MB),
                build_minutes: 100,
                builds_at_once: 1,
                answers: 5,
            },
            Self::Team => Limits {
                people: Some(50),
                projects: Some(50),
                storage: Some(20 * 1024 * MB),
                build_minutes: 1000,
                builds_at_once: 3,
                answers: 20,
            },
            Self::Business => Limits {
                people: None,
                projects: None,
                // Far more than a team needs. Without any limit, one customer could cost more than they pay.
                storage: Some(1024 * 1024 * MB),
                build_minutes: 3000,
                builds_at_once: 6,
                answers: 40,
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

/// "500 MB", "20 GB" or "1 TB".
pub fn megabytes(bytes: i64) -> String {
    let mb = bytes / MB;
    if mb >= 1024 * 1024 {
        format!("{} TB", mb / (1024 * 1024))
    } else if mb >= 1024 {
        format!("{} GB", mb / 1024)
    } else {
        format!("{mb} MB")
    }
}
