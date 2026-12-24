use std::collections::HashMap;

use mongodb::bson::{Binary, DateTime, Document, oid::ObjectId};
use serde::{Deserialize, Serialize};

use crate::{plans::Plan, query::Definition};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct User {
    #[serde(rename = "_id")]
    pub id: ObjectId,
    pub email: String,
    pub name: String,
    pub password_hash: String,
    /// Version of the profile photo, or none. Absent on accounts made before photos existed.
    #[serde(default)]
    pub photo: Option<String>,
    pub created_at: DateTime,
}

impl User {
    /// Address of the profile photo. It changes with every upload.
    pub fn photo_url(&self) -> Option<String> {
        self.photo
            .as_ref()
            .map(|version| format!("/api/users/{}/photo?v={version}", self.id))
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Photo {
    #[serde(rename = "_id")]
    pub user_id: ObjectId,
    pub content_type: String,
    pub data: Binary,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Session {
    /// SHA-256 of the cookie value, so a leaked database does not leak usable sessions.
    #[serde(rename = "_id")]
    pub id: String,
    pub user_id: ObjectId,
    pub expires_at: DateTime,
}

/// Ordered from least to most access, so `role >= Role::Member` reads naturally.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    Viewer,
    Member,
    Admin,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Member {
    pub user_id: ObjectId,
    pub role: Role,
}

/// Role in an organisation, ordered from least to most access. Admins and owners can open
/// and manage every project in it; members see the projects they were added to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OrgRole {
    Member,
    Admin,
    Owner,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct OrgMember {
    pub user_id: ObjectId,
    pub role: OrgRole,
}

/// A customer. Every project belongs to exactly one, and nothing is shared between them.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Org {
    #[serde(rename = "_id")]
    pub id: ObjectId,
    /// Its part of the web address.
    pub slug: String,
    pub name: String,
    pub plan: Plan,
    pub members: Vec<OrgMember>,
    /// Kept here so that a plan's limit can be checked in the same write.
    pub project_count: i64,
    /// Bytes of attached files, for the same reason.
    #[serde(default)]
    pub storage_bytes: i64,
    pub created_at: DateTime,
}

impl Org {
    pub fn role_of(&self, user_id: ObjectId) -> Option<OrgRole> {
        self.members
            .iter()
            .find(|m| m.user_id == user_id)
            .map(|m| m.role)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Invitation {
    /// SHA-256 of the token in the link, as for sessions.
    #[serde(rename = "_id")]
    pub id: String,
    pub org_id: ObjectId,
    pub email: String,
    pub role: OrgRole,
    /// Name of whoever sent it.
    pub invited_by: String,
    pub expires_at: DateTime,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Project {
    #[serde(rename = "_id")]
    pub id: ObjectId,
    pub org_id: ObjectId,
    pub key: String,
    pub name: String,
    pub description: String,
    pub members: Vec<Member>,
    pub states: Vec<StateDef>,
    pub fields: Vec<FieldDef>,
    /// Days the team works, 1 being Monday.
    pub work_days: Vec<u8>,
    /// Goes up when states or fields change.
    pub rev: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settling: Option<Settling>,
    pub created_at: DateTime,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Epic,
    Feature,
    Story,
    Bug,
    Task,
}

impl Kind {
    /// Depth in the hierarchy. A parent must be strictly shallower than its child, which
    /// also makes parent loops impossible.
    pub fn level(self) -> u8 {
        match self {
            Self::Epic => 0,
            Self::Feature => 1,
            Self::Story | Self::Bug => 2,
            Self::Task => 3,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Epic => "epic",
            Self::Feature => "feature",
            Self::Story => "story",
            Self::Bug => "bug",
            Self::Task => "task",
        }
    }
}

/// What a state means, whatever the project calls it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Category {
    #[default]
    Todo,
    Active,
    Done,
}

impl Category {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Todo => "todo",
            Self::Active => "active",
            Self::Done => "done",
        }
    }
}

/// A state items can be in, and a column on the board.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct StateDef {
    pub id: String,
    pub name: String,
    pub category: Category,
    pub icon: String,
    pub color: String,
    /// How many items the column should hold at most. A reminder, not a barrier.
    pub limit: Option<i64>,
    /// States an item can move to from here. Empty means all of them.
    #[serde(default)]
    pub next: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FieldKind {
    Text,
    Number,
    Date,
    Choice,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FieldOption {
    pub id: String,
    pub name: String,
}

/// A field a project adds to its items.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FieldDef {
    pub id: String,
    pub name: String,
    pub kind: FieldKind,
    #[serde(default)]
    pub options: Vec<FieldOption>,
    /// Item types that have the field. Empty means all of them.
    #[serde(default)]
    pub types: Vec<Kind>,
    /// Whether cards on the board show it.
    #[serde(default)]
    pub on_card: bool,
}

/// A workflow change that items are still being brought in line with.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Settling {
    pub moved: HashMap<String, String>,
    /// Names of the states before the change, for the items' history.
    pub names: HashMap<String, String>,
    pub actor_id: ObjectId,
    pub actor_name: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct WorkItem {
    #[serde(rename = "_id")]
    pub id: ObjectId,
    pub project_id: ObjectId,
    pub number: i64,
    #[serde(rename = "type")]
    pub kind: Kind,
    pub title: String,
    /// Left out of list queries, hence the default.
    #[serde(default)]
    pub description: String,
    /// Id of a state of the project.
    pub state: String,
    /// What that state means. Always kept in step with it.
    pub category: Category,
    /// Values of the project's own fields, by field id.
    #[serde(default)]
    pub fields: Document,
    /// 1 is most urgent, 4 is least.
    pub priority: i32,
    pub points: Option<f64>,
    pub assignee_id: Option<ObjectId>,
    /// Number of the parent item in the same project.
    pub parent: Option<i64>,
    pub sprint_id: Option<ObjectId>,
    pub tags: Vec<String>,
    /// Position within the project; lower comes first.
    pub rank: f64,
    /// Goes up on every content change. Edits must name the revision they started from.
    pub rev: i64,
    /// People who are told about comments and moves.
    #[serde(default)]
    pub followers: Vec<ObjectId>,
    #[serde(default)]
    pub attachment_count: i64,
    pub created_at: DateTime,
    pub updated_at: DateTime,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Sprint {
    #[serde(rename = "_id")]
    pub id: ObjectId,
    pub project_id: ObjectId,
    pub name: String,
    pub goal: String,
    /// ISO dates (YYYY-MM-DD) stored as text: they sort correctly and carry no time zone.
    pub start: String,
    pub end: String,
    #[serde(default)]
    pub capacity: Vec<Capacity>,
}

/// How much one person can do in a sprint.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Capacity {
    pub user_id: ObjectId,
    pub per_day: f64,
    /// ISO dates, like a sprint's own.
    pub days_off: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SavedQuery {
    #[serde(rename = "_id")]
    pub id: ObjectId,
    pub project_id: ObjectId,
    pub owner_id: ObjectId,
    pub owner_name: String,
    pub name: String,
    /// Whether everyone in the project sees it, or only its owner.
    pub shared: bool,
    pub definition: Definition,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WidgetKind {
    Count,
    Breakdown,
    List,
    Burndown,
    Velocity,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Measure {
    #[default]
    Items,
    Points,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Widget {
    pub id: String,
    pub kind: WidgetKind,
    pub title: String,
    /// Takes up two places in a row instead of one.
    #[serde(default)]
    pub wide: bool,
    /// Items to look at. Without one, all that are not done.
    pub query_id: Option<String>,
    /// For a breakdown: the field to count by.
    pub by: Option<String>,
    #[serde(default)]
    pub measure: Measure,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Dashboard {
    #[serde(rename = "_id")]
    pub id: ObjectId,
    pub project_id: ObjectId,
    pub name: String,
    pub widgets: Vec<Widget>,
    pub rev: i64,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Comment {
    #[serde(rename = "_id")]
    pub id: ObjectId,
    pub item_id: ObjectId,
    pub author_id: ObjectId,
    /// Copied in so the discussion still reads properly after someone leaves the project.
    pub author_name: String,
    pub body: String,
    #[serde(default)]
    pub mentions: Vec<ObjectId>,
    pub created_at: DateTime,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Change {
    pub field: String,
    pub from: Option<String>,
    pub to: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Activity {
    #[serde(rename = "_id")]
    pub id: ObjectId,
    pub item_id: ObjectId,
    pub actor_id: ObjectId,
    pub actor_name: String,
    pub at: DateTime,
    /// Empty for the entry that records creation.
    pub changes: Vec<Change>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Attachment {
    /// Also the id of its contents in GridFS.
    #[serde(rename = "_id")]
    pub id: ObjectId,
    pub org_id: ObjectId,
    pub project_id: ObjectId,
    pub item_id: ObjectId,
    pub name: String,
    pub content_type: String,
    pub size: i64,
    pub uploaded_by: ObjectId,
    pub uploaded_by_name: String,
    pub created_at: DateTime,
}

/// Why someone is told about something.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Reason {
    Assigned,
    Mentioned,
    Commented,
    Moved,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Notification {
    #[serde(rename = "_id")]
    pub id: ObjectId,
    pub user_id: ObjectId,
    pub org_id: ObjectId,
    pub project_id: ObjectId,
    /// Organisation and project key, such as "acme/WEB". Neither can change later.
    pub path: String,
    pub number: i64,
    pub title: String,
    pub reason: Reason,
    /// The comment, or the state an item moved to.
    pub detail: Option<String>,
    pub actor_id: ObjectId,
    pub actor_name: String,
    pub read: bool,
    pub created_at: DateTime,
}
