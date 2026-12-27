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
    /// Whether they showed that the email address is theirs.
    #[serde(default)]
    pub verified: bool,
    /// Whether they want news by email.
    #[serde(default = "yes")]
    pub mail_me: bool,
    /// Who they are to the single sign-on service, once they have used it.
    #[serde(default)]
    pub sso: Option<String>,
    /// The terms they agreed to. Absent where the server has none, or did not then.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agreed: Option<Agreement>,
    pub created_at: DateTime,
    /// Who works through the API in their name. Never stored.
    #[serde(skip)]
    pub via: crate::ai::door::Via,
}

/// Someone's yes to the terms, to be able to show it later.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Agreement {
    /// The day the terms are from, which also names their version.
    pub date: String,
    /// Identifies the exact text, which is kept in `legal_texts`.
    pub text: String,
    pub at: DateTime,
}

fn yes() -> bool {
    true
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
    /// What they do there, such as "Developer". It has no effect on what they may do.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub position: String,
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
    /// Keeps its pipelines off the build machines of this server.
    #[serde(default)]
    pub own_machines_only: bool,
    #[serde(default = "crate::ai::settings_at_first")]
    pub ai: crate::ai::settings::Settings,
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
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub position: String,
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

    /// For the middle of a sentence.
    pub fn called(self) -> &'static str {
        match self {
            Self::Epic => "an epic",
            Self::Feature => "a feature",
            Self::Story => "a story",
            Self::Bug => "a bug",
            Self::Task => "a task",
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
    /// What it was called in the tool it was imported from.
    #[serde(default)]
    pub source: Option<String>,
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
    /// Items made and finished, week by week.
    Flow,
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
    /// The comment it was sent with, if any.
    #[serde(default)]
    pub comment_id: Option<ObjectId>,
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
    /// Asked to review a pull request.
    Review,
    Approved,
    /// A reviewer waits for changes.
    Waiting,
    Merged,
    Closed,
    /// A pipeline run did.
    Failed,
    /// A job waits to be let go to an environment.
    Approval,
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
    /// What it is about, when that is not a work item: a name to show, and where it is
    /// within the project's pages.
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub link: Option<String>,
    pub actor_id: ObjectId,
    pub actor_name: String,
    pub read: bool,
    pub created_at: DateTime,
}

/// Lets Git and other programs act as a person.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AccessToken {
    /// SHA-256 of the token, as for sessions.
    #[serde(rename = "_id")]
    pub id: String,
    pub user_id: ObjectId,
    pub name: String,
    /// Without this it can only read.
    pub can_write: bool,
    pub created_at: DateTime,
    pub last_used_at: Option<DateTime>,
    pub expires_at: Option<DateTime>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Repo {
    /// Also the name of its folder.
    #[serde(rename = "_id")]
    pub id: ObjectId,
    pub org_id: ObjectId,
    pub project_id: ObjectId,
    pub name: String,
    pub description: String,
    pub default_branch: String,
    /// Bytes it takes up, as counted towards the organisation's storage.
    pub size: i64,
    /// Number of the newest pull request.
    #[serde(default)]
    pub last_pull: i64,
    #[serde(default)]
    pub rules: Vec<BranchRule>,
    pub created_at: DateTime,
}

/// Protects branches: changes to them then go through a pull request.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BranchRule {
    /// A branch, or all in a folder, such as "release/*".
    pub branch: String,
    /// Reviewers who must approve.
    pub approvals: i32,
    pub needs_item: bool,
    pub needs_resolved: bool,
    /// New commits take back all votes.
    pub reset_on_push: bool,
    /// The pipeline has to pass.
    #[serde(default)]
    pub needs_run: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PullStatus {
    Open,
    Merged,
    Closed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Vote {
    Approved,
    /// Waits for changes.
    Waiting,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Reviewer {
    pub user_id: ObjectId,
    pub vote: Option<Vote>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Pull {
    #[serde(rename = "_id")]
    pub id: ObjectId,
    pub project_id: ObjectId,
    pub repo_id: ObjectId,
    pub repo: String,
    /// Counts up within the repository.
    pub number: i64,
    pub title: String,
    pub description: String,
    pub source: String,
    pub target: String,
    pub status: PullStatus,
    pub draft: bool,
    pub author_id: ObjectId,
    pub author_name: String,
    pub reviewers: Vec<Reviewer>,
    /// Numbers of the work items it belongs to.
    pub items: Vec<i64>,
    pub comment_count: i64,
    /// Newest commit of the source branch.
    pub head: String,
    /// The commit it started from, once it is closed. Worked out while it is open.
    pub base: Option<String>,
    pub merge_sha: Option<String>,
    pub closed_by: Option<String>,
    pub closed_at: Option<DateTime>,
    pub created_at: DateTime,
    pub updated_at: DateTime,
}

/// A line of code in a pull request.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Place {
    pub path: String,
    /// Whether the line is in the old version of the file.
    pub old: bool,
    pub line: i64,
    /// What the line says, to notice when it is no longer the same.
    pub text: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PullComment {
    #[serde(rename = "_id")]
    pub id: ObjectId,
    pub project_id: ObjectId,
    pub repo_id: ObjectId,
    pub pull_id: ObjectId,
    /// The comment it answers.
    pub parent: Option<ObjectId>,
    pub author_id: ObjectId,
    pub author_name: String,
    pub body: String,
    pub mentions: Vec<ObjectId>,
    pub place: Option<Place>,
    pub resolved: bool,
    pub created_at: DateTime,
}

impl User {
    /// Stands in where the server itself has something to say. Never stored.
    pub fn system(name: &str) -> Self {
        Self {
            id: ObjectId::new(),
            name: name.into(),
            email: String::new(),
            password_hash: String::new(),
            photo: None,
            verified: false,
            mail_me: false,
            sso: None,
            agreed: None,
            via: Default::default(),
            created_at: DateTime::now(),
        }
    }
}

/// How a run, a job or a step stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Progress {
    /// For the jobs it needs.
    Waiting,
    /// For someone to let it go to its environment.
    Approval,
    /// For a runner.
    Queued,
    Running,
    Passed,
    Failed,
    Canceled,
    Skipped,
}

impl Progress {
    pub fn is_finished(self) -> bool {
        matches!(
            self,
            Self::Passed | Self::Failed | Self::Canceled | Self::Skipped
        )
    }
}

/// What set a run off.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Trigger {
    Push,
    Pull,
    Manual,
}

/// One time that a pipeline is carried out.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Run {
    #[serde(rename = "_id")]
    pub id: ObjectId,
    pub org_id: ObjectId,
    pub project_id: ObjectId,
    pub repo_id: ObjectId,
    pub repo: String,
    /// Counts up within the project.
    pub number: i64,
    pub name: String,
    /// What its commit is called.
    pub title: String,
    pub branch: String,
    pub sha: String,
    pub trigger: Trigger,
    pub pull: Option<i64>,
    pub status: Progress,
    /// What is wrong with the pipeline file, when it cannot be carried out.
    pub error: Option<String>,
    pub started_by: ObjectId,
    pub started_by_name: String,
    pub created_at: DateTime,
    pub finished_at: Option<DateTime>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct StepState {
    pub name: String,
    pub status: Progress,
    pub started_at: Option<DateTime>,
    pub finished_at: Option<DateTime>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RunJob {
    #[serde(rename = "_id")]
    pub id: ObjectId,
    pub org_id: ObjectId,
    pub project_id: ObjectId,
    pub run_id: ObjectId,
    /// Number of the run.
    pub run: i64,
    /// Where it comes in the file.
    pub position: i32,
    pub key: String,
    pub needs: Vec<String>,
    pub environment: Option<String>,
    pub runs_on: Option<String>,
    pub spec: crate::pipeline::JobSpec,
    pub steps: Vec<StepState>,
    pub status: Progress,
    pub error: Option<String>,
    pub approved_by: Option<String>,
    pub runner_id: Option<ObjectId>,
    pub runner: Option<String>,
    /// On whom its time is counted, while and after a build machine of this server does it.
    #[serde(default)]
    pub payer: Option<ObjectId>,
    /// SHA-256 of the password the runner clones with. Gone as soon as the job ends.
    pub token: Option<String>,
    pub log_bytes: i64,
    pub queued_at: Option<DateTime>,
    /// When the runner last reported.
    pub heard_at: Option<DateTime>,
    pub started_at: Option<DateTime>,
    pub finished_at: Option<DateTime>,
}

/// A program on some computer that carries out jobs: for one organisation, or for all of them
/// if it is a build machine of this server.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Runner {
    #[serde(rename = "_id")]
    pub id: ObjectId,
    pub org_id: Option<ObjectId>,
    pub name: String,
    /// SHA-256 of its token.
    pub token: String,
    pub labels: Vec<String>,
    pub version: String,
    pub created_at: DateTime,
    pub seen_at: Option<DateTime>,
}

/// A place that jobs deliver to, such as "production".
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Environment {
    #[serde(rename = "_id")]
    pub id: ObjectId,
    pub project_id: ObjectId,
    pub name: String,
    pub approvers: Vec<ObjectId>,
    pub branches: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Secret {
    #[serde(rename = "_id")]
    pub id: ObjectId,
    pub project_id: ObjectId,
    pub name: String,
    pub environment: Option<String>,
    /// Encrypted; see `vault.rs`.
    pub value: Binary,
    pub updated_at: DateTime,
    pub updated_by: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum KeptFor {
    Artifact,
    Package,
}

/// A stored file that is not attached to a work item. Its contents have the same id.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Kept {
    #[serde(rename = "_id")]
    pub id: ObjectId,
    pub org_id: ObjectId,
    pub project_id: ObjectId,
    pub kept_for: KeptFor,
    /// For artifacts: where it came from.
    pub run_id: Option<ObjectId>,
    pub job: Option<String>,
    /// For packages: what it belongs to.
    pub package: Option<String>,
    pub version: Option<String>,
    pub name: String,
    pub size: i64,
    pub sha256: String,
    pub added_by: String,
    pub created_at: DateTime,
    pub expires_at: Option<DateTime>,
}

/// A page of the wiki.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct WikiPage {
    #[serde(rename = "_id")]
    pub id: ObjectId,
    pub project_id: ObjectId,
    pub title: String,
    pub body: String,
    pub parent: Option<ObjectId>,
    /// Pages with the same parent are shown in this order.
    pub position: f64,
    pub rev: i64,
    pub updated_at: DateTime,
    pub updated_by_name: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PageVersion {
    #[serde(rename = "_id")]
    pub id: ObjectId,
    pub project_id: ObjectId,
    pub page_id: ObjectId,
    pub rev: i64,
    pub title: String,
    pub body: String,
    pub by_name: String,
    pub at: DateTime,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TestStep {
    pub action: String,
    #[serde(default)]
    pub expected: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TestCase {
    #[serde(rename = "_id")]
    pub id: ObjectId,
    pub project_id: ObjectId,
    pub number: i64,
    pub title: String,
    /// The part of the product it is about. Empty when nobody said.
    pub area: String,
    pub steps: Vec<TestStep>,
    /// Numbers of the work items it checks.
    pub items: Vec<i64>,
    pub rev: i64,
    pub updated_at: DateTime,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Outcome {
    Passed,
    Failed,
    /// Could not be tried because of something else.
    Blocked,
    Skipped,
}

/// One case in a test run, as it was when the run began.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TestResult {
    pub case_id: ObjectId,
    pub number: i64,
    pub title: String,
    pub area: String,
    pub steps: Vec<TestStep>,
    pub outcome: Option<Outcome>,
    pub note: String,
    pub bug: Option<i64>,
    pub by_name: Option<String>,
    pub at: Option<DateTime>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TestRun {
    #[serde(rename = "_id")]
    pub id: ObjectId,
    pub project_id: ObjectId,
    pub number: i64,
    pub name: String,
    pub open: bool,
    pub created_by_name: String,
    pub created_at: DateTime,
    pub results: Vec<TestResult>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PackageKind {
    Npm,
    /// Any files.
    Files,
}

/// One version of a package. Its files are in `kept`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Package {
    #[serde(rename = "_id")]
    pub id: ObjectId,
    pub project_id: ObjectId,
    pub kind: PackageKind,
    pub name: String,
    pub version: String,
    pub description: String,
    /// What npm keeps about the version, as JSON.
    pub about: Option<String>,
    /// Names such as "latest" that stand for this version.
    pub tags: Vec<String>,
    pub added_by: String,
    pub created_at: DateTime,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Purpose {
    /// Setting a new password.
    Reset,
    /// Showing that an address is theirs.
    Confirm,
}

/// Behind a link that was sent by email.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MailToken {
    /// SHA-256 of the token in the link, as for sessions.
    #[serde(rename = "_id")]
    pub id: String,
    pub user_id: ObjectId,
    /// Where it was sent. Worth nothing once they have another address.
    pub email: String,
    pub purpose: Purpose,
    pub expires_at: DateTime,
}

/// An AI app that announced itself.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AppClient {
    #[serde(rename = "_id")]
    pub id: String,
    pub name: String,
    /// Where people can be sent back to.
    pub redirect_uris: Vec<String>,
    pub created_at: DateTime,
    /// Until someone connects it, it is forgotten after a while.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<DateTime>,
}

/// Someone's yes to an app, which the app then turns into tokens.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AppCode {
    /// SHA-256 of the code.
    #[serde(rename = "_id")]
    pub id: String,
    pub user_id: ObjectId,
    pub client_id: String,
    pub client_name: String,
    pub redirect_uri: String,
    /// The app has to know what this is the hash of.
    pub challenge: String,
    pub can_write: bool,
    /// The connection that comes of it.
    pub connection_id: ObjectId,
    pub used: bool,
    pub expires_at: DateTime,
}

/// An AI app that acts for someone.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Connection {
    #[serde(rename = "_id")]
    pub id: ObjectId,
    pub user_id: ObjectId,
    pub client_id: String,
    pub name: String,
    /// Without this it can only read.
    pub can_write: bool,
    pub created_at: DateTime,
    pub last_used_at: Option<DateTime>,
    /// Moves on for as long as the app is in use.
    pub expires_at: DateTime,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ConnectionToken {
    /// SHA-256 of the token.
    #[serde(rename = "_id")]
    pub id: String,
    pub connection_id: ObjectId,
    /// Whether it only gets new tokens, or is the one to work with.
    pub renews: bool,
    pub used_at: Option<DateTime>,
    pub expires_at: DateTime,
}

/// A single sign-on that has begun and is not finished.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SsoState {
    #[serde(rename = "_id")]
    pub id: String,
    pub verifier: String,
    pub nonce: String,
    /// Page to go to afterwards.
    pub next: String,
    pub expires_at: DateTime,
}

/// An address that is told about changes in a project.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Hook {
    #[serde(rename = "_id")]
    pub id: ObjectId,
    pub project_id: ObjectId,
    pub url: String,
    /// Signs what is sent. Encrypted; see `vault.rs`.
    pub secret: Binary,
    pub events: Vec<String>,
    pub active: bool,
    pub created_at: DateTime,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DeliveryStatus {
    Waiting,
    Sent,
    /// Given up after several tries.
    Failed,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Delivery {
    #[serde(rename = "_id")]
    pub id: String,
    pub hook_id: ObjectId,
    pub project_id: ObjectId,
    pub event: String,
    pub body: String,
    pub status: DeliveryStatus,
    pub tries: i32,
    pub next_at: DateTime,
    /// What came back last.
    pub answer: Option<String>,
    pub at: DateTime,
}
