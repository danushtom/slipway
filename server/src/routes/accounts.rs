use axum::{
    Json,
    extract::State,
    http::{Extensions, HeaderMap, StatusCode, header::SET_COOKIE},
    response::IntoResponse,
};
use futures_util::TryStreamExt;
use mongodb::bson::{DateTime, doc, oid::ObjectId, to_bson};
use serde::{Deserialize, Serialize};

use super::{Body, text};
use crate::{
    AppState,
    auth::{self, CurrentUser, SessionUser},
    db::{
        CONNECTION_TOKENS, CONNECTIONS, Db, MAIL_TOKENS, Op, SESSIONS, TOKENS, USERS,
        is_duplicate_key,
    },
    error::{ApiError, ApiResult, bad},
    limiter::source,
    mail,
    models::{Purpose, User},
};

// Attempts allowed in 15 minutes.
const SIGN_INS_PER_ACCOUNT: u32 = 10;
const SIGN_INS_PER_SOURCE: u32 = 100;
const SIGN_UPS_PER_SOURCE: u32 = 20;

#[derive(Serialize)]
pub struct UserView {
    id: String,
    photo: Option<String>,
    name: String,
    email: String,
    /// Whether they showed that the address is theirs.
    verified: bool,
    mail_me: bool,
    /// Without one they sign in through another service.
    has_password: bool,
    /// Which terms they agreed to, by their date.
    agreed: Option<String>,
}

impl From<User> for UserView {
    fn from(user: User) -> Self {
        Self {
            id: user.id.to_hex(),
            photo: user.photo_url(),
            name: user.name,
            email: user.email,
            verified: user.verified,
            mail_me: user.mail_me,
            has_password: !user.password_hash.is_empty(),
            agreed: user.agreed.map(|yes| yes.date),
        }
    }
}

#[derive(Deserialize)]
pub struct SignUp {
    name: String,
    email: String,
    password: String,
    /// Token of the invitation they come with, if any.
    invitation: Option<String>,
    /// The date of the terms they were shown and agreed to.
    agreed: Option<String>,
}

#[derive(Deserialize)]
pub struct SignIn {
    email: String,
    password: String,
}

#[derive(Deserialize)]
pub struct ProfilePatch {
    name: Option<String>,
    mail_me: Option<bool>,
}

#[derive(Deserialize)]
pub struct Address {
    email: String,
}

#[derive(Deserialize)]
pub struct NewPassword {
    token: String,
    password: String,
}

#[derive(Deserialize)]
pub struct Proof {
    token: String,
}

/// What the sign-in page has to know.
#[derive(Serialize)]
pub struct Settings {
    /// Whether anyone can make an account. Otherwise it takes an invitation.
    open_sign_up: bool,
    passwords: bool,
    /// Name of the other service they can sign in with.
    sso: Option<String>,
    /// Whether the server can send email.
    mail: bool,
    /// Address that AI apps connect to.
    mcp: String,
    /// Who runs the server, where they said so. Their terms are at `/legal`.
    legal: Option<Operator>,
}

#[derive(Serialize)]
pub struct Operator {
    name: String,
    address: String,
    email: String,
    officer: String,
    /// The day the terms are from. People have to agree again when it changes.
    date: String,
}

pub async fn settings(State(state): State<AppState>) -> ApiResult<Json<Settings>> {
    Ok(Json(Settings {
        open_sign_up: state.open_sign_up || is_first(&state).await?,
        passwords: state.passwords,
        sso: state.sso.as_ref().map(|sso| sso.name.clone()),
        mail: state.mail.is_on(),
        mcp: format!("{}/mcp", state.mail.base),
        legal: state.legal.as_ref().map(|legal| Operator {
            name: legal.name.clone(),
            address: legal.address.clone(),
            email: legal.email.clone(),
            officer: legal.officer.clone(),
            date: legal.date.clone(),
        }),
    }))
}

/// Whoever sets up a server has to be able to get in.
async fn is_first(state: &AppState) -> ApiResult<bool> {
    Ok(state.db.users().find_one(doc! {}).await?.is_none())
}

/// Whether someone new is welcome: always, or only with an invitation to their address.
/// Whoever holds its link shows the token. Single sign-on vouches for the address instead.
pub async fn may_sign_up(state: &AppState, email: &str, token: Option<&str>) -> ApiResult<()> {
    if state.open_sign_up || is_first(state).await? {
        return Ok(());
    }
    let mut filter = doc! { "email": email, "expires_at": { "$gt": DateTime::now() } };
    if let Some(token) = token {
        filter.insert("_id", auth::digest(token));
    }
    match state.db.invitations().find_one(filter).await? {
        Some(_) => Ok(()),
        None => Err(ApiError::Forbidden(
            "Making an account here takes an invitation. Open the link you were sent, and use \
             the email address it was sent to.",
        )),
    }
}

const NO_PASSWORDS: ApiError = ApiError::Forbidden("Passwords are switched off on this server.");

#[derive(Deserialize)]
pub struct PasswordChange {
    current: String,
    new: String,
    /// Whether access tokens and connected AI apps stop working too.
    #[serde(default)]
    everything: bool,
}

fn check_new_password(password: &str) -> ApiResult<()> {
    // The upper limit stops very long passwords from tying up the hashing threads.
    if (10..=256).contains(&password.chars().count()) {
        Ok(())
    } else {
        Err(bad("Password must be between 10 and 256 characters."))
    }
}

pub async fn sign_up(
    State(state): State<AppState>,
    extensions: Extensions,
    Body(input): Body<SignUp>,
) -> ApiResult<impl IntoResponse> {
    let name = text(&input.name, "Name", 1, 80)?;
    let email = text(&input.email, "Email", 3, 254)?.to_lowercase();
    if !email
        .split_once('@')
        .is_some_and(|(user, host)| !user.is_empty() && !host.is_empty())
    {
        return Err(bad("Enter a valid email address."));
    }
    check_new_password(&input.password)?;
    if !state.passwords {
        return Err(NO_PASSWORDS);
    }
    let legal = state.legal.as_ref();
    let agreed = legal.map(|legal| legal.agree(input.agreed.as_deref()));
    let agreed = agreed.transpose()?;
    state.limiter.hit(
        &format!("sign-up {}", source(&extensions)),
        SIGN_UPS_PER_SOURCE,
    )?;

    may_sign_up(
        &state,
        &email,
        Some(input.invitation.as_deref().unwrap_or_default()),
    )
    .await?;

    let user = User {
        id: ObjectId::new(),
        email,
        name,
        password_hash: auth::hash_password(input.password).await?,
        photo: None,
        verified: false,
        mail_me: true,
        sso: None,
        agreed,
        via: Default::default(),
        created_at: DateTime::now(),
    };
    state.db.users().insert_one(&user).await.map_err(|e| {
        if is_duplicate_key(&e) {
            ApiError::Conflict("An account with that email already exists.".into())
        } else {
            e.into()
        }
    })?;
    if state.mail.is_on() {
        mail::send_confirmation(&state, &user).await?;
    }
    let cookie = auth::start_session(&state, user.id).await?;
    Ok((
        StatusCode::CREATED,
        [(SET_COOKIE, cookie)],
        Json(UserView::from(user)),
    ))
}

pub async fn sign_in(
    State(state): State<AppState>,
    extensions: Extensions,
    Body(input): Body<SignIn>,
) -> ApiResult<impl IntoResponse> {
    const WRONG: ApiError = ApiError::Unauthorized("That email and password do not match.");
    let email = input.email.trim().to_lowercase();
    if input.password.chars().count() > 256 || email.len() > 254 {
        return Err(WRONG);
    }
    // Counted per account and source together, so a stranger cannot lock someone out of
    // their own account from elsewhere.
    let source = source(&extensions);
    let account = format!("sign-in {source} {email}");
    state
        .limiter
        .hit(&format!("sign-in {source}"), SIGN_INS_PER_SOURCE)?;
    state.limiter.hit(&account, SIGN_INS_PER_ACCOUNT)?;

    if !state.passwords {
        return Err(NO_PASSWORDS);
    }
    let user = state.db.users().find_one(doc! { "email": email }).await?;
    let hash = user.as_ref().map(|u| u.password_hash.clone());
    let matches = auth::verify_password(input.password, hash).await?;
    let user = user.filter(|_| matches).ok_or(WRONG)?;
    state.limiter.clear(&account);
    let cookie = auth::start_session(&state, user.id).await?;
    Ok(([(SET_COOKIE, cookie)], Json(UserView::from(user))))
}

pub async fn sign_out(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> ApiResult<impl IntoResponse> {
    let cookie = auth::end_session(&state, &headers).await?;
    Ok((StatusCode::NO_CONTENT, [(SET_COOKIE, cookie)]))
}

pub async fn me(CurrentUser(user): CurrentUser) -> Json<UserView> {
    Json(user.into())
}

pub async fn update(
    State(state): State<AppState>,
    CurrentUser(mut user): CurrentUser,
    Body(input): Body<ProfilePatch>,
) -> ApiResult<Json<UserView>> {
    if let Some(name) = input.name {
        user.name = text(&name, "Name", 1, 80)?;
    }
    user.mail_me = input.mail_me.unwrap_or(user.mail_me);
    if input.mail_me == Some(true) {
        mail::resume(&state, &user.email).await?;
    }
    let update = doc! { "$set": { "name": &user.name, "mail_me": user.mail_me } };
    state
        .db
        .users()
        .update_one(doc! { "_id": user.id }, update)
        .await?;
    Ok(Json(user.into()))
}

/// Sends a link for a new password. Says the same whether or not there is such an account,
/// so that nobody can find out who has one.
pub async fn forgot_password(
    State(state): State<AppState>,
    extensions: Extensions,
    Body(input): Body<Address>,
) -> ApiResult<StatusCode> {
    if !state.mail.is_on() {
        return Err(bad(
            "This server can't send email. Ask whoever runs it for a new password.",
        ));
    }
    if !state.passwords {
        return Err(NO_PASSWORDS);
    }
    let email = input.email.trim().to_lowercase();
    state.limiter.hit(
        &format!("forgot {}", source(&extensions)),
        SIGN_UPS_PER_SOURCE,
    )?;
    // Quietly, as a refusal would tell that someone else asked before.
    let often = state.limiter.hit(&format!("forgot {email}"), 3).is_err();
    // In the background, so that the time it takes tells nothing either.
    tokio::spawn(async move {
        let user = match state.db.users().find_one(doc! { "email": email }).await {
            Ok(Some(user)) if !often => user,
            _ => return,
        };
        if let Err(error) = mail::send_reset(&state, &user).await {
            tracing::error!(?error, "could not send a link for a new password");
        }
    });
    Ok(StatusCode::NO_CONTENT)
}

/// Uses up a link from an email, and returns whose it is.
async fn use_token(state: &AppState, token: &str, purpose: Purpose) -> ApiResult<User> {
    let gone = || bad("This link does not work any more. Ask for a new one.");
    let filter = doc! {
        "_id": auth::digest(token),
        "purpose": to_bson(&purpose)?,
        "expires_at": { "$gt": DateTime::now() },
    };
    let used = state
        .db
        .mail_tokens()
        .find_one_and_delete(filter)
        .await?
        .ok_or_else(gone)?;
    let filter = doc! { "_id": used.user_id, "email": used.email };
    state.db.users().find_one(filter).await?.ok_or_else(gone)
}

/// Ends all access tokens and connected AI apps of someone.
async fn close_other_ways(db: &Db, user_id: ObjectId) -> ApiResult<[Op; 3]> {
    let theirs = doc! { "user_id": user_id };
    let connections = db.connections().find(theirs.clone()).await?;
    let connections: Vec<ObjectId> = connections.map_ok(|c| c.id).try_collect().await?;
    let tokens = doc! { "connection_id": { "$in": connections } };
    Ok([
        Op::DeleteMany(TOKENS, theirs.clone()),
        Op::DeleteMany(CONNECTIONS, theirs),
        Op::DeleteMany(CONNECTION_TOKENS, tokens),
    ])
}

/// Sets a new password, signs everyone out who was in the account, and the person in. Tokens
/// and connected apps end as well: whoever was in the account may have made some.
pub async fn reset_password(
    State(state): State<AppState>,
    extensions: Extensions,
    Body(input): Body<NewPassword>,
) -> ApiResult<impl IntoResponse> {
    state.limiter.hit(
        &format!("reset {}", source(&extensions)),
        SIGN_INS_PER_SOURCE,
    )?;
    check_new_password(&input.password)?;
    let hash = auth::hash_password(input.password).await?;
    let mut user = use_token(&state, &input.token, Purpose::Reset).await?;
    let set = doc! { "$set": { "password_hash": &hash, "verified": true } };
    let mut ops = vec![
        Op::UpdateOne(USERS, doc! { "_id": user.id }, set),
        Op::DeleteMany(SESSIONS, doc! { "user_id": user.id }),
        // Other links that are still out there.
        Op::DeleteMany(MAIL_TOKENS, doc! { "user_id": user.id, "purpose": "reset" }),
    ];
    ops.extend(close_other_ways(&state.db, user.id).await?);
    state.db.write_all(&ops).await?;
    (user.password_hash, user.verified) = (hash, true);
    let cookie = auth::start_session(&state, user.id).await?;
    Ok(([(SET_COOKIE, cookie)], Json(UserView::from(user))))
}

pub async fn confirm(
    State(state): State<AppState>,
    extensions: Extensions,
    Body(input): Body<Proof>,
) -> ApiResult<StatusCode> {
    state.limiter.hit(
        &format!("reset {}", source(&extensions)),
        SIGN_INS_PER_SOURCE,
    )?;
    let user = use_token(&state, &input.token, Purpose::Confirm).await?;
    let set = doc! { "$set": { "verified": true } };
    state
        .db
        .users()
        .update_one(doc! { "_id": user.id }, set)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn send_confirmation(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
) -> ApiResult<StatusCode> {
    if user.verified || !state.mail.is_on() {
        return Err(bad("There is nothing to confirm."));
    }
    state.limiter.hit(&format!("confirm {}", user.id), 3)?;
    mail::send_confirmation(&state, &user).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Changes the password and signs the person out everywhere except here.
pub async fn change_password(
    State(state): State<AppState>,
    SessionUser(user): SessionUser,
    headers: HeaderMap,
    Body(input): Body<PasswordChange>,
) -> ApiResult<StatusCode> {
    check_new_password(&input.new)?;
    let attempts = format!("password {}", user.id);
    state.limiter.hit(&attempts, SIGN_INS_PER_ACCOUNT)?;
    if input.current.chars().count() > 256
        || !auth::verify_password(input.current, Some(user.password_hash)).await?
    {
        return Err(bad("Your current password is not right."));
    }
    state.limiter.clear(&attempts);
    let hash = auth::hash_password(input.new).await?;
    let others = doc! { "user_id": user.id, "_id": { "$ne": auth::session_id(&headers) } };
    let set = doc! { "$set": { "password_hash": hash } };
    let mut ops = vec![
        Op::UpdateOne(USERS, doc! { "_id": user.id }, set),
        Op::DeleteMany(SESSIONS, others),
    ];
    if input.everything {
        ops.extend(close_other_ways(&state.db, user.id).await?);
    }
    state.db.write_all(&ops).await?;
    Ok(StatusCode::NO_CONTENT)
}
