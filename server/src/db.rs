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
    error::{ApiError, ApiResult},
    live::Event,
    models::{
        Activity, Attachment, Comment, Dashboard, Invitation, Notification, Org, Photo, Project,
        SavedQuery, Session, Sprint, User, WorkItem,
    },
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
pub const USERS: &str = "users";
pub const SESSIONS: &str = "sessions";
pub const PHOTOS: &str = "photos";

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

    /// Hands out the next work item number. The increment is atomic, so numbers never repeat.
    pub async fn next_number(&self, project_id: ObjectId) -> ApiResult<i64> {
        self.db
            .collection::<Document>("counters")
            .find_one_and_update(
                doc! { "_id": project_id },
                doc! { "$inc": { "last": 1_i64 } },
            )
            .upsert(true)
            .return_document(ReturnDocument::After)
            .await?
            .and_then(|d| d.get_i64("last").ok())
            .ok_or_else(|| ApiError::Internal("counter returned no number".into()))
    }

    /// Deletes everything inside a project that is already gone, a batch at a time.
    pub async fn purge_project(&self, id: ObjectId) -> ApiResult<()> {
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
        for name in [SPRINTS, SPRINT_LOG, NOTIFICATIONS, QUERIES, DASHBOARDS] {
            self.raw(name)
                .delete_many(doc! { "project_id": id })
                .await?;
        }
        self.raw("counters").delete_one(doc! { "_id": id }).await?;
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

    /// Finishes what a stopped server left undone: deleted projects that still have
    /// contents, workflow changes that have not reached every item, and stored files that no
    /// item refers to.
    pub async fn clean_up(&self) -> ApiResult<()> {
        let left: Vec<Document> = self.raw(PURGES).find(doc! {}).await?.try_collect().await?;
        for id in left.iter().filter_map(|d| d.get_object_id("_id").ok()) {
            self.purge_project(id).await?;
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
        self.sweep_files(DAY).await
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
