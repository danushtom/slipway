//! Invitations to an organisation. They go out by email where the server can send it. Whoever
//! invites someone gets the private link too, to pass on in another way.

use axum::{Json, extract::State, http::StatusCode};
use futures_util::TryStreamExt;
use mongodb::bson::{DateTime, doc, to_document};
use serde::{Deserialize, Serialize};

use super::{
    Body, Path, iso,
    orgs::{MAX_POSITION, add_member, check_room},
    text,
};
use crate::{
    AppState, audit,
    auth::{CurrentUser, digest, new_token, org_for},
    db::{INVITATIONS, Op},
    error::{ApiError, ApiResult, bad},
    mail,
    models::{Invitation, Org, OrgMember, OrgRole},
};

/// Emails with invitations someone can cause in 15 minutes, and that one address can get.
const INVITATIONS_PER_USER: u32 = 50;
const INVITATIONS_PER_ADDRESS: u32 = 3;
const VALID_FOR_MS: i64 = 7 * 24 * 60 * 60 * 1000;
const GONE: ApiError = ApiError::NotFound("This invitation is no longer valid. Ask for a new one.");

#[derive(Serialize)]
pub struct InvitationView {
    /// The stored hash. It identifies the invitation but cannot be used to accept it.
    id: String,
    email: String,
    role: OrgRole,
    position: String,
    invited_by: String,
    expires_at: String,
}

impl From<&Invitation> for InvitationView {
    fn from(i: &Invitation) -> Self {
        Self {
            id: i.id.clone(),
            email: i.email.clone(),
            role: i.role,
            position: i.position.clone(),
            invited_by: i.invited_by.clone(),
            expires_at: iso(i.expires_at),
        }
    }
}

#[derive(Serialize)]
pub struct NewInvitationView {
    #[serde(flatten)]
    invitation: InvitationView,
    /// Shown this once: only its hash is stored.
    token: String,
    /// Whether it went out by email. If not, someone has to pass on the link.
    mailed: bool,
}

/// What the holder of a link sees before signing in.
#[derive(Serialize)]
pub struct InvitationPreview {
    org_name: String,
    email: String,
    invited_by: String,
}

#[derive(Serialize)]
pub struct Joined {
    slug: String,
}

#[derive(Deserialize)]
pub struct NewInvitation {
    email: String,
    role: OrgRole,
    #[serde(default)]
    position: String,
}

pub async fn list(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(slug): Path<String>,
) -> ApiResult<Json<Vec<InvitationView>>> {
    let org = org_for(&state.db, &user, &slug, OrgRole::Admin).await?;
    Ok(Json(
        pending(&state, &org)
            .await?
            .iter()
            .map(Into::into)
            .collect(),
    ))
}

/// Invites someone, replacing any earlier invitation to the same address.
pub async fn create(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(slug): Path<String>,
    Body(input): Body<NewInvitation>,
) -> ApiResult<(StatusCode, Json<NewInvitationView>)> {
    let db = &state.db;
    let org = org_for(db, &user, &slug, OrgRole::Admin).await?;
    if input.role == OrgRole::Owner {
        return Err(bad(
            "Invite them as admin or member. An owner can promote them later.",
        ));
    }
    let email = text(&input.email, "Email", 3, 254)?.to_lowercase();
    if !email.contains('@') {
        return Err(bad("Enter a valid email address."));
    }
    let known = db.users().find_one(doc! { "email": &email }).await?;
    if known.is_some_and(|u| org.role_of(u.id).is_some()) {
        return Err(ApiError::Conflict(
            "They are already in this organisation.".into(),
        ));
    }
    let others = pending(&state, &org)
        .await?
        .iter()
        .filter(|i| i.email != email)
        .count();
    check_room(
        org.plan.limits().people,
        (org.members.len() + others) as i64,
    )?;

    let token = new_token();
    let now = DateTime::now();
    let invitation = Invitation {
        id: digest(&token),
        org_id: org.id,
        email,
        role: input.role,
        position: text(&input.position, "Position", 0, MAX_POSITION)?,
        invited_by: user.name.clone(),
        expires_at: DateTime::from_millis(now.timestamp_millis() + VALID_FOR_MS),
    };
    db.write_all(&[
        Op::DeleteMany(
            INVITATIONS,
            doc! { "org_id": org.id, "email": &invitation.email },
        ),
        Op::Insert(INVITATIONS, to_document(&invitation)?),
        audit::note(org.id, &user, "member.invited", &invitation.email),
    ])
    .await?;
    // Only for people who showed who they are. Otherwise anyone could make an account to send
    // emails to strangers from this server.
    let mut mailed = state.mail.is_on() && user.verified;
    if mailed {
        let to = &invitation.email;
        let limiter = &state.limiter;
        limiter.hit(&format!("invite {}", user.id), INVITATIONS_PER_USER)?;
        let often = limiter.hit(&format!("invited {to}"), INVITATIONS_PER_ADDRESS);
        mailed = often.is_ok()
            && mail::send_invitation(&state, to, &user.name, &org.name, &token).await?;
    }
    let view = NewInvitationView {
        invitation: (&invitation).into(),
        token,
        mailed,
    };
    Ok((StatusCode::CREATED, Json(view)))
}

pub async fn revoke(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((slug, id)): Path<(String, String)>,
) -> ApiResult<StatusCode> {
    let org = org_for(&state.db, &user, &slug, OrgRole::Admin).await?;
    state
        .db
        .write_all(&[
            Op::DeleteOne(INVITATIONS, doc! { "_id": id, "org_id": org.id }),
            audit::note(org.id, &user, "member.uninvited", ""),
        ])
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Open to anyone with the link, so they know what they are signing up for.
pub async fn preview(
    State(state): State<AppState>,
    Path(token): Path<String>,
) -> ApiResult<Json<InvitationPreview>> {
    let (invitation, org) = find(&state, &token).await?;
    Ok(Json(InvitationPreview {
        org_name: org.name,
        email: invitation.email,
        invited_by: invitation.invited_by,
    }))
}

pub async fn accept(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(token): Path<String>,
) -> ApiResult<Json<Joined>> {
    let (invitation, org) = find(&state, &token).await?;
    if invitation.email != user.email {
        return Err(ApiError::Forbidden(
            "This invitation is for a different email address. Sign in with that one.",
        ));
    }
    let used = Op::DeleteOne(INVITATIONS, doc! { "_id": &invitation.id });
    if org.role_of(user.id).is_some() {
        state.db.write_all(&[used]).await?;
    } else {
        let member = OrgMember {
            user_id: user.id,
            role: invitation.role,
            position: invitation.position,
        };
        let joined = audit::note(org.id, &user, "member.joined", &user.email);
        add_member(&state.db, &org, member, vec![used, joined]).await?;
    }
    Ok(Json(Joined { slug: org.slug }))
}

async fn pending(state: &AppState, org: &Org) -> ApiResult<Vec<Invitation>> {
    Ok(state
        .db
        .invitations()
        .find(doc! { "org_id": org.id, "expires_at": { "$gt": DateTime::now() } })
        .sort(doc! { "expires_at": -1 })
        .await?
        .try_collect()
        .await?)
}

async fn find(state: &AppState, token: &str) -> ApiResult<(Invitation, Org)> {
    let filter = doc! { "_id": digest(token), "expires_at": { "$gt": DateTime::now() } };
    let invitation = state.db.invitations().find_one(filter).await?.ok_or(GONE)?;
    let org = state
        .db
        .orgs()
        .find_one(doc! { "_id": invitation.org_id })
        .await?
        .ok_or(GONE)?;
    Ok((invitation, org))
}
