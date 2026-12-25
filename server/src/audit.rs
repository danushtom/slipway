//! A record of who changed what about an organisation: its people, access and settings.

use mongodb::bson::{DateTime, doc, oid::ObjectId};

use crate::{
    db::{AUDIT, Op},
    models::User,
};

/// An entry, to be written together with the change itself, so neither exists alone.
pub fn note(org_id: ObjectId, user: &User, action: &str, target: impl Into<String>) -> Op {
    Op::Insert(
        AUDIT,
        doc! {
            "_id": ObjectId::new(),
            "org_id": org_id,
            "at": DateTime::now(),
            "actor_id": user.id,
            "actor_name": &user.name,
            "action": action,
            "target": target.into(),
        },
    )
}
