use std::time::Duration;

use argon2::password_hash::rand_core::{OsRng, RngCore};
use futures_util::{AsyncWriteExt, TryStreamExt};
use mongodb::{
    Client, ClientSession, Collection, Database, IndexModel,
    bson::{Bson, DateTime, Document, doc, oid::ObjectId},
    change_stream::{ChangeStream, event::ChangeStreamEvent},
    error::{
        Error as MongoError, ErrorKind, TRANSIENT_TRANSACTION_ERROR,
        UNKNOWN_TRANSACTION_COMMIT_RESULT, WriteFailure,
    },
    gridfs::GridFsBucket,
    options::{ClientOptions, GridFsBucketOptions, IndexOptions, ReturnDocument},
};

use crate::{
    ai,
    error::{ApiError, ApiResult},
    git::Git,
    hosted::BuildTime,
    live::Event,
    models::{
        AccessToken, Activity, AppClient, AppCode, Attachment, Comment, Connection,
        ConnectionToken, Dashboard, Delivery, Environment, Hook, Invitation, Kept, MailToken,
        Notification, Org, Package, PageVersion, Photo, Project, Pull, PullComment, Repo, Run,
        RunJob, Runner, SavedQuery, Secret, Session, Sprint, SsoState, TestCase, TestRun, User,
        WikiPage, WorkItem,
    },
    store::give_back,
};

pub const ORGS: &str = "orgs";
pub const INVITATIONS: &str = "invitations";
pub const PROJECTS: &str = "projects";
pub const PURGES: &str = "purges";
pub const ITEMS: &str = "work_items";
pub const ACTIVITY: &str = "activity";
pub const COMMENTS: &str = "comments";
pub const SPRINTS: &str = "sprints";
pub const SPRINT_LOG: &str = "sprint_log";
pub const ATTACHMENTS: &str = "attachments";
pub const NOTIFICATIONS: &str = "notifications";
pub const EVENTS: &str = "events";
pub const QUERIES: &str = "queries";
pub const DASHBOARDS: &str = "dashboards";
pub const REPOS: &str = "repos";
pub const CODE_LINKS: &str = "code_links";
pub const PULLS: &str = "pulls";
pub const PULL_COMMENTS: &str = "pull_comments";
pub const RUNS: &str = "runs";
pub const JOBS: &str = "jobs";
pub const LOGS: &str = "logs";
pub const RUNNERS: &str = "runners";
pub const BUILD_TIME: &str = "build_time";
pub const ENVIRONMENTS: &str = "environments";
pub const SECRETS: &str = "secrets";
pub const AUDIT: &str = "audit";
pub const HOOKS: &str = "hooks";
pub const DELIVERIES: &str = "deliveries";
pub const TOKENS: &str = "tokens";
pub const MAIL_TOKENS: &str = "mail_tokens";
pub const APP_CLIENTS: &str = "app_clients";
pub const CONNECTIONS: &str = "connections";
pub const CONNECTION_TOKENS: &str = "connection_tokens";
pub const PAGES: &str = "pages";
pub const PAGE_VERSIONS: &str = "page_versions";
pub const TEST_CASES: &str = "test_cases";
pub const TEST_RUNS: &str = "test_runs";
pub const PACKAGES: &str = "packages";
/// Records of stored files that are not attached to an item.
pub const KEPT: &str = "kept";
pub const USERS: &str = "users";
pub const SESSIONS: &str = "sessions";
pub const PHOTOS: &str = "photos";
/// People who deleted their account, until their name is out of what others keep.
pub const PARTINGS: &str = "partings";
/// Addresses that want no more emails, as hashes.
pub const MAIL_STOPS: &str = "mail_stops";

const TXN_ATTEMPTS: u32 = 12;
const DAY: Duration = Duration::from_secs(60 * 60 * 24);

pub type EventStream = ChangeStream<ChangeStreamEvent<Event>>;

#[derive(Clone)]
pub struct Db {
    client: Client,
    db: Database,
}

/// One write inside a transaction. The `One` variants must match a document; if they do
/// not, someone else changed it first and the whole transaction is rolled back.
pub enum Op {
    Insert(&'static str, Document),
    UpdateOne(&'static str, Document, Document),
    UpdateMany(&'static str, Document, Document),
    DeleteOne(&'static str, Document),
    DeleteMany(&'static str, Document),
}

enum TxnError {
    Mongo(MongoError),
    Stale,
}

impl From<MongoError> for TxnError {
    fn from(e: MongoError) -> Self {
        Self::Mongo(e)
    }
}

impl Db {
    pub async fn connect(uri: &str, name: &str) -> Result<Self, MongoError> {
        let mut options = ClientOptions::parse(uri).await?;
        options.app_name = Some("slipway".into());
        // Fail within seconds, rather than 30, when MongoDB is not running.
        options
            .server_selection_timeout
            .get_or_insert(Duration::from_secs(5));
        let client = Client::with_options(options)?;
        let db = Self {
            db: client.database(name),
            client,
        };
        db.ensure_indexes().await?;
        Ok(db)
    }
    /// Records that only one part of the app knows.
    pub fn kept<T: Send + Sync>(&self, name: &str) -> Collection<T> {
        self.db.collection(name)
    }

    pub fn users(&self) -> Collection<User> {
        self.db.collection(USERS)
    }
    pub fn photos(&self) -> Collection<Photo> {
        self.db.collection(PHOTOS)
    }
    pub fn sessions(&self) -> Collection<Session> {
        self.db.collection(SESSIONS)
    }
    pub fn orgs(&self) -> Collection<Org> {
        self.db.collection(ORGS)
    }
    pub fn invitations(&self) -> Collection<Invitation> {
        self.db.collection(INVITATIONS)
    }
    pub fn projects(&self) -> Collection<Project> {
        self.db.collection(PROJECTS)
    }
    pub fn items(&self) -> Collection<WorkItem> {
        self.db.collection(ITEMS)
    }
    pub fn sprints(&self) -> Collection<Sprint> {
        self.db.collection(SPRINTS)
    }
    pub fn comments(&self) -> Collection<Comment> {
        self.db.collection(COMMENTS)
    }
    /// Records of one kind as they are stored, for adding them up.
    pub fn records(&self, name: &str) -> Collection<Document> {
        self.raw(name)
    }
    pub fn activity(&self) -> Collection<Activity> {
        self.db.collection(ACTIVITY)
    }

    pub fn attachments(&self) -> Collection<Attachment> {
        self.db.collection(ATTACHMENTS)
    }
    pub fn queries(&self) -> Collection<SavedQuery> {
        self.db.collection(QUERIES)
    }
    pub fn dashboards(&self) -> Collection<Dashboard> {
        self.db.collection(DASHBOARDS)
    }
    pub fn tokens(&self) -> Collection<AccessToken> {
        self.db.collection(TOKENS)
    }
    pub fn repos(&self) -> Collection<Repo> {
        self.db.collection(REPOS)
    }
    pub fn pulls(&self) -> Collection<Pull> {
        self.db.collection(PULLS)
    }
    pub fn pull_comments(&self) -> Collection<PullComment> {
        self.db.collection(PULL_COMMENTS)
    }
    pub fn audit(&self) -> Collection<Document> {
        self.raw(AUDIT)
    }
    pub fn hooks(&self) -> Collection<Hook> {
        self.db.collection(HOOKS)
    }
    pub fn deliveries(&self) -> Collection<Delivery> {
        self.db.collection(DELIVERIES)
    }
    pub fn mail_tokens(&self) -> Collection<MailToken> {
        self.db.collection(MAIL_TOKENS)
    }
    pub fn app_clients(&self) -> Collection<AppClient> {
        self.db.collection(APP_CLIENTS)
    }
    pub fn app_codes(&self) -> Collection<AppCode> {
        self.db.collection("app_codes")
    }
    pub fn connections(&self) -> Collection<Connection> {
        self.db.collection(CONNECTIONS)
    }
    pub fn connection_tokens(&self) -> Collection<ConnectionToken> {
        self.db.collection(CONNECTION_TOKENS)
    }
    pub fn sso_states(&self) -> Collection<SsoState> {
        self.db.collection("sso_states")
    }
    pub fn pages(&self) -> Collection<WikiPage> {
        self.db.collection(PAGES)
    }
    pub fn page_versions(&self) -> Collection<PageVersion> {
        self.db.collection(PAGE_VERSIONS)
    }
    pub fn test_cases(&self) -> Collection<TestCase> {
        self.db.collection(TEST_CASES)
    }
    pub fn test_runs(&self) -> Collection<TestRun> {
        self.db.collection(TEST_RUNS)
    }
    pub fn packages(&self) -> Collection<Package> {
        self.db.collection(PACKAGES)
    }
    pub fn runs(&self) -> Collection<Run> {
        self.db.collection(RUNS)
    }
    pub fn jobs(&self) -> Collection<RunJob> {
        self.db.collection(JOBS)
    }
    pub fn logs(&self) -> Collection<Document> {
        self.raw(LOGS)
    }
    pub fn build_time(&self) -> Collection<BuildTime> {
        self.db.collection(BUILD_TIME)
    }

    pub fn runners(&self) -> Collection<Runner> {
        self.db.collection(RUNNERS)
    }
    pub fn environments(&self) -> Collection<Environment> {
        self.db.collection(ENVIRONMENTS)
    }
    pub fn secrets(&self) -> Collection<Secret> {
        self.db.collection(SECRETS)
    }
    pub fn kept_files(&self) -> Collection<Kept> {
        self.db.collection(KEPT)
    }
    pub fn code_links(&self) -> Collection<Document> {
        self.raw(CODE_LINKS)
    }
    /// Every version of the terms and the privacy policy that was shown here.
    pub fn legal_texts(&self) -> Collection<Document> {
        self.raw("legal_texts")
    }
    pub fn partings(&self) -> Collection<Document> {
        self.raw(PARTINGS)
    }
    pub fn mail_stops(&self) -> Collection<Document> {
        self.raw(MAIL_STOPS)
    }
    pub fn sprint_log(&self) -> Collection<Document> {
        self.raw(SPRINT_LOG)
    }
    pub fn notifications(&self) -> Collection<Notification> {
        self.db.collection(NOTIFICATIONS)
    }

    /// Contents of attached files.
    pub fn files(&self) -> GridFsBucket {
        let options = GridFsBucketOptions::builder()
            .bucket_name("files".to_owned())
            .build();
        self.db.gridfs_bucket(options)
    }

    /// Notes about changes, as they are written.
    pub async fn watch_events(&self) -> Result<EventStream, MongoError> {
        self.db
            .collection::<Event>(EVENTS)
            .watch()
            .pipeline([doc! { "$match": { "operationType": "insert" } }])
            .await
    }

    pub async fn ping(&self) -> Result<(), MongoError> {
        self.db.run_command(doc! { "ping": 1 }).await.map(drop)
    }

    // The next four are only for the tests, on databases of their own.

    pub async fn stored_files(&self) -> Result<u64, MongoError> {
        self.raw("files.files").count_documents(doc! {}).await
    }

    pub async fn set_storage(&self, slug: &str, bytes: i64) -> Result<(), MongoError> {
        let update = doc! { "$set": { "storage_bytes": bytes } };
        self.orgs()
            .update_one(doc! { "slug": slug }, update)
            .await
            .map(drop)
    }

    pub async fn add_stray_file(&self) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let mut file = self
            .files()
            .open_upload_stream("stray")
            .id(ObjectId::new().into())
            .await?;
        file.write_all(b"left behind").await?;
        file.close().await?;
        Ok(())
    }

    pub async fn drop_database(&self) -> Result<(), MongoError> {
        self.db.drop().await
    }

    async fn ensure_indexes(&self) -> Result<(), MongoError> {
        let unique = |keys: Document| {
            IndexModel::builder()
                .keys(keys)
                .options(IndexOptions::builder().unique(true).build())
                .build()
        };
        let plain = |keys: Document| IndexModel::builder().keys(keys).build();
        let expire_at_time = IndexModel::builder()
            .keys(doc! { "expires_at": 1 })
            .options(IndexOptions::builder().expire_after(Duration::ZERO).build())
            .build();

        self.users()
            .create_index(unique(doc! { "email": 1 }))
            .await?;
        for (name, indexes) in ai::indexes() {
            self.records(name).create_indexes(indexes).await?;
        }
        self.sessions().create_index(expire_at_time.clone()).await?;
        self.invitations()
            .create_indexes([expire_at_time, plain(doc! { "org_id": 1, "email": 1 })])
            .await?;
        self.orgs()
            .create_indexes([
                unique(doc! { "slug": 1 }),
                plain(doc! { "members.user_id": 1 }),
            ])
            .await?;
        self.projects()
            .create_indexes([
                unique(doc! { "org_id": 1, "key": 1 }),
                plain(doc! { "members.user_id": 1 }),
            ])
            .await?;
        self.items()
            .create_indexes([
                unique(doc! { "project_id": 1, "number": 1 }),
                plain(doc! { "project_id": 1, "rank": 1, "number": 1 }),
                plain(doc! { "project_id": 1, "state": 1, "rank": 1, "number": 1 }),
                plain(doc! { "project_id": 1, "sprint_id": 1, "rank": 1, "number": 1 }),
                plain(doc! { "project_id": 1, "parent": 1, "rank": 1, "number": 1 }),
            ])
            .await?;
        self.sprints()
            .create_index(plain(doc! { "project_id": 1, "start": 1 }))
            .await?;
        self.comments()
            .create_index(plain(doc! { "item_id": 1, "_id": -1 }))
            .await?;
        self.activity()
            .create_index(plain(doc! { "item_id": 1, "_id": -1 }))
            .await?;
        self.attachments()
            .create_index(plain(doc! { "item_id": 1, "_id": 1 }))
            .await?;
        let expire_after = |keys: Document, time: Duration| {
            let options = IndexOptions::builder().expire_after(time).build();
            IndexModel::builder().keys(keys).options(options).build()
        };
        self.notifications()
            .create_indexes([
                plain(doc! { "user_id": 1, "_id": -1 }),
                plain(doc! { "user_id": 1, "read": 1 }),
                plain(doc! { "project_id": 1, "number": 1 }),
                expire_after(doc! { "created_at": 1 }, 90 * DAY),
            ])
            .await?;
        self.items()
            .create_index(
                IndexModel::builder()
                    .keys(doc! { "project_id": 1, "source": 1 })
                    .options(
                        IndexOptions::builder()
                            .unique(true)
                            .partial_filter_expression(doc! { "source": { "$type": "string" } })
                            .build(),
                    )
                    .build(),
            )
            .await?;
        self.tokens()
            .create_indexes([
                plain(doc! { "user_id": 1 }),
                expire_after(doc! { "expires_at": 1 }, Duration::ZERO),
            ])
            .await?;
        self.repos()
            .create_index(unique(doc! { "project_id": 1, "name": 1 }))
            .await?;
        self.audit()
            .create_indexes([
                plain(doc! { "org_id": 1, "_id": -1 }),
                expire_after(doc! { "at": 1 }, DAY * 730),
            ])
            .await?;
        self.hooks()
            .create_index(plain(doc! { "project_id": 1 }))
            .await?;
        self.deliveries()
            .create_indexes([
                plain(doc! { "status": 1, "next_at": 1 }),
                plain(doc! { "hook_id": 1, "at": -1 }),
                plain(doc! { "project_id": 1 }),
                expire_after(doc! { "at": 1 }, DAY * 14),
            ])
            .await?;
        self.mail_tokens()
            .create_index(expire_after(doc! { "expires_at": 1 }, Duration::ZERO))
            .await?;
        self.sso_states()
            .create_index(expire_after(doc! { "expires_at": 1 }, Duration::ZERO))
            .await?;
        let expires = || expire_after(doc! { "expires_at": 1 }, Duration::ZERO);
        self.app_clients().create_index(expires()).await?;
        self.app_codes().create_index(expires()).await?;
        self.connections()
            .create_indexes([expires(), plain(doc! { "user_id": 1 })])
            .await?;
        self.connection_tokens()
            .create_indexes([expires(), plain(doc! { "connection_id": 1 })])
            .await?;
        self.users()
            .create_index(
                IndexModel::builder()
                    .keys(doc! { "sso": 1 })
                    .options(
                        IndexOptions::builder()
                            .unique(true)
                            .partial_filter_expression(doc! { "sso": { "$type": "string" } })
                            .build(),
                    )
                    .build(),
            )
            .await?;
        self.pages()
            .create_index(plain(doc! { "project_id": 1, "position": 1 }))
            .await?;
        self.page_versions()
            .create_indexes([
                unique(doc! { "page_id": 1, "rev": -1 }),
                plain(doc! { "project_id": 1 }),
            ])
            .await?;
        self.test_cases()
            .create_indexes([
                unique(doc! { "project_id": 1, "number": -1 }),
                plain(doc! { "project_id": 1, "area": 1 }),
                plain(doc! { "project_id": 1, "items": 1 }),
            ])
            .await?;
        self.test_runs()
            .create_index(unique(doc! { "project_id": 1, "number": -1 }))
            .await?;
        self.packages()
            .create_index(unique(doc! { "project_id": 1, "name": 1, "version": 1 }))
            .await?;
        self.runs()
            .create_indexes([
                unique(doc! { "project_id": 1, "number": 1 }),
                plain(doc! { "repo_id": 1, "sha": 1 }),
            ])
            .await?;
        self.jobs()
            .create_indexes([
                plain(doc! { "run_id": 1, "position": 1 }),
                plain(doc! { "status": 1, "org_id": 1, "queued_at": 1 }),
                plain(doc! { "project_id": 1, "environment": 1, "started_at": -1 }),
                plain(doc! { "token": 1 }),
                plain(doc! { "payer": 1, "status": 1 }),
            ])
            .await?;
        self.logs()
            .create_indexes([
                plain(doc! { "job_id": 1, "_id": 1 }),
                plain(doc! { "project_id": 1 }),
                expire_after(doc! { "at": 1 }, DAY * 180),
            ])
            .await?;
        self.runners()
            .create_indexes([unique(doc! { "token": 1 }), plain(doc! { "org_id": 1 })])
            .await?;
        self.build_time()
            .create_index(unique(doc! { "payer": 1, "month": 1 }))
            .await?;
        self.environments()
            .create_index(unique(doc! { "project_id": 1, "name": 1 }))
            .await?;
        self.secrets()
            .create_index(unique(
                doc! { "project_id": 1, "environment": 1, "name": 1 },
            ))
            .await?;
        self.kept_files()
            .create_indexes([
                plain(doc! { "run_id": 1 }),
                plain(doc! { "project_id": 1, "kept_for": 1, "package": 1, "version": 1 }),
                plain(doc! { "expires_at": 1 }),
            ])
            .await?;
        self.pulls()
            .create_indexes([
                unique(doc! { "repo_id": 1, "number": 1 }),
                plain(doc! { "repo_id": 1, "status": 1, "number": -1 }),
                plain(doc! { "project_id": 1, "items": 1 }),
            ])
            .await?;
        self.pull_comments()
            .create_indexes([
                plain(doc! { "pull_id": 1, "_id": 1 }),
                plain(doc! { "project_id": 1 }),
                plain(doc! { "repo_id": 1 }),
            ])
            .await?;
        self.code_links()
            .create_indexes([
                plain(doc! { "project_id": 1, "number": 1, "at": -1 }),
                plain(doc! { "repo_id": 1 }),
            ])
            .await?;
        self.queries()
            .create_index(plain(doc! { "project_id": 1, "name": 1 }))
            .await?;
        self.dashboards()
            .create_index(plain(doc! { "project_id": 1 }))
            .await?;
        // Events only need to live long enough to be passed on.
        self.raw(EVENTS)
            .create_index(expire_after(doc! { "at": 1 }, DAY))
            .await?;
        self.raw(SPRINT_LOG)
            .create_index(plain(doc! { "project_id": 1, "sprint_id": 1, "at": 1 }))
            .await?;
        Ok(())
    }

    /// Hands out the next pull request number of a repository.
    pub async fn next_pull(&self, repo_id: ObjectId) -> ApiResult<i64> {
        let repo = self
            .repos()
            .find_one_and_update(doc! { "_id": repo_id }, doc! { "$inc": { "last_pull": 1 } })
            .return_document(ReturnDocument::After)
            .await?
            .ok_or(ApiError::NotFound("Repository not found."))?;
        Ok(repo.last_pull)
    }

    /// Hands out the next pipeline run number of a project.
    pub async fn next_run(&self, project_id: ObjectId) -> ApiResult<i64> {
        self.count_up(format!("{project_id}:runs").into()).await
    }

    /// As `next_numbers`, for test cases.
    pub async fn next_tests(&self, project_id: ObjectId, count: usize) -> ApiResult<i64> {
        let count = count as i64;
        let counter = format!("{project_id}:tests").into();
        Ok(self.count_by(counter, count).await? - count + 1)
    }

    pub async fn next_test_run(&self, project_id: ObjectId) -> ApiResult<i64> {
        self.count_up(format!("{project_id}:test-runs").into())
            .await
    }

    /// Hands out as many work item numbers as asked for, in a row, and returns the first. The
    /// increment is atomic, so numbers never repeat.
    pub async fn next_numbers(&self, project_id: ObjectId, count: usize) -> ApiResult<i64> {
        let count = count as i64;
        Ok(self.count_by(project_id.into(), count).await? - count + 1)
    }

    async fn count_up(&self, counter: Bson) -> ApiResult<i64> {
        self.count_by(counter, 1).await
    }

    async fn count_by(&self, counter: Bson, by: i64) -> ApiResult<i64> {
        self.db
            .collection::<Document>("counters")
            .find_one_and_update(doc! { "_id": counter }, doc! { "$inc": { "last": by } })
            .upsert(true)
            .return_document(ReturnDocument::After)
            .await?
            .and_then(|d| d.get_i64("last").ok())
            .ok_or_else(|| ApiError::Internal("counter returned no number".into()))
    }

    /// Deletes everything inside a project that is already gone, a batch at a time.
    pub async fn purge_project(&self, git: &Git, id: ObjectId) -> ApiResult<()> {
        let repos: Vec<Repo> = self
            .repos()
            .find(doc! { "project_id": id })
            .await?
            .try_collect()
            .await?;
        for repo in repos {
            // As for files below, the space is given back together with the record.
            self.write_all(&[
                Op::DeleteMany(REPOS, doc! { "_id": repo.id }),
                Op::UpdateMany(
                    ORGS,
                    doc! { "_id": repo.org_id },
                    doc! { "$inc": { "storage_bytes": -repo.size } },
                ),
            ])
            .await?;
            git.delete(repo.id).await;
        }
        loop {
            let kept = self
                .kept_files()
                .find(doc! { "project_id": id })
                .limit(200)
                .await?;
            let kept: Vec<Kept> = kept.try_collect().await?;
            let Some(org_id) = kept.first().map(|file| file.org_id) else {
                break;
            };
            let gone: Vec<ObjectId> = kept.iter().map(|file| file.id).collect();
            self.write_all(&[
                Op::DeleteMany(KEPT, doc! { "_id": { "$in": &gone } }),
                give_back(org_id, kept.iter().map(|file| file.size).sum()),
            ])
            .await?;
            self.delete_files(&gone).await;
        }
        loop {
            let batch: Vec<Document> = self
                .raw(ITEMS)
                .find(doc! { "project_id": id })
                .projection(doc! { "_id": 1 })
                .limit(1000)
                .await?
                .try_collect()
                .await?;
            if batch.is_empty() {
                break;
            }
            let ids: Vec<ObjectId> = batch
                .iter()
                .filter_map(|d| d.get_object_id("_id").ok())
                .collect();
            let inside = doc! { "item_id": { "$in": &ids } };
            let files: Vec<Attachment> = self
                .attachments()
                .find(inside.clone())
                .await?
                .try_collect()
                .await?;
            if let Some(org_id) = files.first().map(|file| file.org_id) {
                // The space is given back together with the records, so never twice.
                let size: i64 = files.iter().map(|file| file.size).sum();
                let gone: Vec<ObjectId> = files.iter().map(|file| file.id).collect();
                self.write_all(&[
                    Op::DeleteMany(ATTACHMENTS, doc! { "_id": { "$in": &gone } }),
                    Op::UpdateMany(
                        ORGS,
                        doc! { "_id": org_id },
                        doc! { "$inc": { "storage_bytes": -size } },
                    ),
                ])
                .await?;
                self.delete_files(&gone).await;
            }
            self.raw(COMMENTS).delete_many(inside.clone()).await?;
            self.raw(ACTIVITY).delete_many(inside).await?;
            self.raw(ITEMS)
                .delete_many(doc! { "_id": { "$in": ids } })
                .await?;
        }
        for name in [
            SPRINTS,
            SPRINT_LOG,
            NOTIFICATIONS,
            QUERIES,
            DASHBOARDS,
            CODE_LINKS,
            PULLS,
            PULL_COMMENTS,
            RUNS,
            JOBS,
            LOGS,
            ENVIRONMENTS,
            SECRETS,
            PAGES,
            PAGE_VERSIONS,
            TEST_CASES,
            TEST_RUNS,
            PACKAGES,
            HOOKS,
            DELIVERIES,
        ] {
            self.raw(name)
                .delete_many(doc! { "project_id": id })
                .await?;
        }
        let kinds = ["runs", "tests", "test-runs"].map(|kind| format!("{id}:{kind}"));
        let mut counters = vec![Bson::from(id)];
        counters.extend(kinds.into_iter().map(Bson::from));
        let counters = doc! { "_id": { "$in": counters } };
        self.raw("counters").delete_many(counters).await?;
        self.raw(PURGES).delete_one(doc! { "_id": id }).await?;
        Ok(())
    }

    /// Deletes the contents of files whose records are already gone. A failure is only
    /// logged: `clean_up` finds what was left behind.
    pub async fn delete_files(&self, ids: &[ObjectId]) {
        for id in ids {
            if let Err(error) = self.files().delete(Bson::ObjectId(*id)).await {
                tracing::warn!(%error, "could not delete the contents of a file");
            }
        }
    }

    /// Changes all that fit, outside of any transaction. For work that can be done again.
    pub async fn change_many(
        &self,
        name: &str,
        filter: Document,
        update: Document,
    ) -> ApiResult<()> {
        self.raw(name).update_many(filter, update).await?;
        Ok(())
    }

    /// Replaces a person's name where it stands inside of other records of a project: in the
    /// history of items and in the results of test runs.
    pub async fn rename_inside(&self, project: ObjectId, from: &str, to: &str) -> ApiResult<()> {
        let mut after = ObjectId::from_bytes([0; 12]);
        loop {
            let filter = doc! { "project_id": project, "_id": { "$gt": after } };
            let items = self
                .raw(ITEMS)
                .find(filter)
                .sort(doc! { "_id": 1 })
                .projection(doc! { "_id": 1 })
                .limit(1000)
                .await?;
            let items: Vec<Document> = items.try_collect().await?;
            let ids = items.iter().filter_map(|d| d.get_object_id("_id").ok());
            let ids: Vec<ObjectId> = ids.collect();
            let Some(last) = ids.last() else { break };
            after = *last;
            for side in ["from", "to"] {
                let named = doc! { "field": "assignee", side: from };
                self.raw(ACTIVITY)
                    .update_many(
                        doc! { "item_id": { "$in": &ids }, "changes": { "$elemMatch": named } },
                        doc! { "$set": { format!("changes.$[one].{side}"): to } },
                    )
                    .array_filters([doc! { "one.field": "assignee", format!("one.{side}"): from }])
                    .await?;
            }
        }
        self.raw(TEST_RUNS)
            .update_many(
                doc! { "project_id": project, "results.by_name": from },
                doc! { "$set": { "results.$[one].by_name": to } },
            )
            .array_filters([doc! { "one.by_name": from }])
            .await?;
        Ok(())
    }

    pub async fn parting_done(&self, id: ObjectId) -> ApiResult<()> {
        self.raw(PARTINGS).delete_one(doc! { "_id": id }).await?;
        Ok(())
    }

    /// Finishes what a stopped server left undone: deleted projects and accounts, workflow
    /// changes that have not reached every item, and stored files that no item refers to.
    pub async fn clean_up(&self, git: &Git) -> ApiResult<()> {
        let left: Vec<Document> = self.raw(PURGES).find(doc! {}).await?.try_collect().await?;
        for id in left.iter().filter_map(|d| d.get_object_id("_id").ok()) {
            self.purge_project(git, id).await?;
        }
        let gone: Vec<Document> = self
            .raw(PARTINGS)
            .find(doc! {})
            .await?
            .try_collect()
            .await?;
        for parting in &gone {
            crate::leaving::forget(self, parting).await?;
        }
        let unsettled: Vec<Project> = self
            .projects()
            .find(doc! { "settling": { "$ne": null } })
            .await?
            .try_collect()
            .await?;
        for project in unsettled {
            if let Some(plan) = &project.settling {
                crate::workflow::settle(self, project.id, plan).await?;
            }
        }
        self.sweep_repos(git, DAY).await?;
        self.sweep_files(DAY).await
    }

    /// Puts aside repository folders without a record, unless they are younger than `age` and
    /// may still be getting one.
    pub async fn sweep_repos(&self, git: &Git, age: Duration) -> ApiResult<()> {
        let stored = git
            .stored()
            .await
            .map_err(|e| ApiError::Internal(e.to_string()))?;
        let before = DateTime::now().timestamp_millis() - age.as_millis() as i64;
        for id in stored {
            let old = id.timestamp().timestamp_millis() <= before;
            if old && self.repos().find_one(doc! { "_id": id }).await?.is_none() {
                tracing::warn!(%id, "put aside a repository folder without a record");
                git.put_aside(id)
                    .await
                    .map_err(|e| ApiError::Internal(e.to_string()))?;
            }
        }
        git.empty_trash()
            .await
            .map_err(|e| ApiError::Internal(e.to_string()))
    }

    /// Deletes stored files without a record. Newer ones than `age` are left alone, as they
    /// may be uploads that are still under way.
    pub async fn sweep_files(&self, age: Duration) -> ApiResult<()> {
        let before = DateTime::now().timestamp_millis() - age.as_millis() as i64;
        let orphans: Vec<Document> = self
            .raw("files.files")
            .aggregate([
                doc! { "$match": { "uploadDate": { "$lte": DateTime::from_millis(before) } } },
                doc! { "$lookup": {
                    "from": ATTACHMENTS, "localField": "_id", "foreignField": "_id", "as": "record",
                } },
                doc! { "$match": { "record": [] } },
                doc! { "$lookup": {
                    "from": KEPT, "localField": "_id", "foreignField": "_id", "as": "record",
                } },
                doc! { "$match": { "record": [] } },
                doc! { "$project": { "_id": 1 } },
            ])
            .await?
            .try_collect()
            .await?;
        let ids: Vec<ObjectId> = orphans
            .iter()
            .filter_map(|d| d.get_object_id("_id").ok())
            .collect();
        self.delete_files(&ids).await;
        Ok(())
    }

    /// Applies every write or none of them.
    pub async fn write_all(&self, ops: &[Op]) -> ApiResult<()> {
        let mut session = self.client.start_session().await?;
        let mut attempt = 1;
        loop {
            session.start_transaction().await?;
            let result = match self.apply(&mut session, ops).await {
                Ok(()) => commit(&mut session).await.map_err(TxnError::Mongo),
                Err(e) => {
                    // The server also discards unfinished transactions, so this is best effort.
                    let _ = session.abort_transaction().await;
                    Err(e)
                }
            };
            match result {
                Ok(()) => return Ok(()),
                Err(TxnError::Stale) => return Err(stale()),
                Err(TxnError::Mongo(e))
                    if e.contains_label(TRANSIENT_TRANSACTION_ERROR) && attempt < TXN_ATTEMPTS =>
                {
                    // Two changes met. Waiting a little, and not equally long, lets one by.
                    let wait = attempt * 4 + OsRng.next_u32() % 12;
                    tokio::time::sleep(Duration::from_millis(wait.into())).await;
                    attempt += 1;
                }
                Err(TxnError::Mongo(e)) => return Err(e.into()),
            }
        }
    }

    async fn apply(&self, session: &mut ClientSession, ops: &[Op]) -> Result<(), TxnError> {
        for op in ops {
            let hit = match op {
                Op::Insert(name, document) => {
                    self.raw(name)
                        .insert_one(document)
                        .session(&mut *session)
                        .await?;
                    true
                }
                Op::UpdateOne(name, filter, update) => {
                    let result = self
                        .raw(name)
                        .update_one(filter.clone(), update.clone())
                        .session(&mut *session)
                        .await?;
                    result.matched_count == 1
                }
                Op::UpdateMany(name, filter, update) => {
                    self.raw(name)
                        .update_many(filter.clone(), update.clone())
                        .session(&mut *session)
                        .await?;
                    true
                }
                Op::DeleteOne(name, filter) => {
                    let result = self
                        .raw(name)
                        .delete_one(filter.clone())
                        .session(&mut *session)
                        .await?;
                    result.deleted_count == 1
                }
                Op::DeleteMany(name, filter) => {
                    self.raw(name)
                        .delete_many(filter.clone())
                        .session(&mut *session)
                        .await?;
                    true
                }
            };
            if !hit {
                return Err(TxnError::Stale);
            }
        }
        Ok(())
    }

    fn raw(&self, name: &str) -> Collection<Document> {
        self.db.collection(name)
    }
}

async fn commit(session: &mut ClientSession) -> Result<(), MongoError> {
    let mut attempt = 1;
    loop {
        match session.commit_transaction().await {
            Err(e)
                if e.contains_label(UNKNOWN_TRANSACTION_COMMIT_RESULT)
                    && attempt < TXN_ATTEMPTS =>
            {
                attempt += 1;
            }
            result => return result,
        }
    }
}

pub fn stale() -> ApiError {
    ApiError::Conflict(
        "Someone else changed this first. Check the latest version, then try again.".into(),
    )
}

pub fn is_duplicate_key(e: &MongoError) -> bool {
    matches!(&*e.kind, ErrorKind::Write(WriteFailure::WriteError(w)) if w.code == 11000)
}
