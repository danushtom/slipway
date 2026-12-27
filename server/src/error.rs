use axum::{
    Json,
    extract::rejection::{JsonRejection, PathRejection, QueryRejection},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde_json::json;

pub type ApiResult<T> = Result<T, ApiError>;

#[derive(Debug)]
pub enum ApiError {
    BadRequest(String),
    Unauthorized(&'static str),
    Forbidden(&'static str),
    NotFound(&'static str),
    Conflict(String),
    MethodNotAllowed,
    TooManyAttempts,
    /// The organisation's plan does not stretch to this.
    PlanLimit(String),
    /// Something this server needs for it is missing, or does not answer.
    Unavailable(&'static str),
    Internal(String),
}

pub fn bad(message: impl Into<String>) -> ApiError {
    ApiError::BadRequest(message.into())
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let (status, message) = match self {
            Self::BadRequest(m) => (StatusCode::BAD_REQUEST, m),
            Self::Unauthorized(m) => (StatusCode::UNAUTHORIZED, m.into()),
            Self::Forbidden(m) => (StatusCode::FORBIDDEN, m.into()),
            Self::NotFound(m) => (StatusCode::NOT_FOUND, m.into()),
            Self::Conflict(m) => (StatusCode::CONFLICT, m),
            Self::PlanLimit(m) => (StatusCode::PAYMENT_REQUIRED, m),
            Self::Unavailable(m) => (StatusCode::SERVICE_UNAVAILABLE, m.into()),
            Self::MethodNotAllowed => (
                StatusCode::METHOD_NOT_ALLOWED,
                "This address does not support that.".into(),
            ),
            Self::TooManyAttempts => (
                StatusCode::TOO_MANY_REQUESTS,
                "Too many attempts. Wait 15 minutes, then try again.".into(),
            ),
            Self::Internal(detail) => {
                // The detail goes to the log only; it can name hosts and collections.
                tracing::error!(%detail, "request failed");
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "Something went wrong on the server.".into(),
                )
            }
        };
        // Lets the interface offer the plans page without reading the message.
        let code = (status == StatusCode::PAYMENT_REQUIRED).then_some("plan_limit");
        (status, Json(json!({ "error": message, "code": code }))).into_response()
    }
}

impl From<mongodb::error::Error> for ApiError {
    fn from(e: mongodb::error::Error) -> Self {
        if crate::db::is_duplicate_key(&e) {
            return Self::Conflict("That already exists.".into());
        }
        Self::Internal(e.to_string())
    }
}

impl From<mongodb::bson::ser::Error> for ApiError {
    fn from(e: mongodb::bson::ser::Error) -> Self {
        Self::Internal(e.to_string())
    }
}

impl From<JsonRejection> for ApiError {
    fn from(e: JsonRejection) -> Self {
        Self::BadRequest(e.body_text())
    }
}

impl From<PathRejection> for ApiError {
    fn from(e: PathRejection) -> Self {
        Self::BadRequest(e.body_text())
    }
}

impl From<QueryRejection> for ApiError {
    fn from(e: QueryRejection) -> Self {
        Self::BadRequest(e.body_text())
    }
}
