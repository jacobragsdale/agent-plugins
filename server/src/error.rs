use axum::{
    http::{header, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde::Serialize;
use serde_json::{json, Value};
pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, thiserror::Error)]
#[error("{status} {title}")]
pub struct Error {
    pub status: u16,
    pub title: String,
    extra: Value,
}
impl Error {
    pub fn new(status: u16, title: impl Into<String>) -> Self {
        Self {
            status,
            title: title.into(),
            extra: json!({}),
        }
    }
    pub fn not_found(what: &str) -> Self {
        Self::new(
            404,
            format!("{what} was not found, or you do not have access to it."),
        )
    }
    pub fn invalid(message: impl Into<String>) -> Self {
        Self::new(422, message)
    }
    pub fn forbidden(message: impl Into<String>) -> Self {
        Self::new(403, message)
    }
    pub fn conflict(message: impl Into<String>) -> Self {
        Self::new(409, message)
    }
    pub fn internal(message: impl Into<String>) -> Self {
        Self::new(500, message)
    }
    pub fn with(mut self, key: &str, value: impl Serialize) -> Self {
        self.extra[key] = json!(value);
        self
    }
    pub fn detail(self, text: impl Into<String>) -> Self {
        self.with("detail", text.into())
    }
}
impl IntoResponse for Error {
    fn into_response(self) -> Response {
        let status = StatusCode::from_u16(self.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
        let mut body = self.extra;
        body["title"] = json!(self.title);
        body["status"] = json!(self.status);
        if let Some(items) = body.get_mut("errors").and_then(Value::as_array_mut) {
            for item in items
                .iter_mut()
                .filter(|v| v.is_object() && v.get("pointer").is_none())
            {
                let path = item["path"].as_str().unwrap_or_default().trim();
                let message = item["message"].as_str().unwrap_or_default();
                let field = matches!(
                    path,
                    "account"
                        | "bundle"
                        | "changelog"
                        | "description"
                        | "displayName"
                        | "group"
                        | "id"
                        | "message"
                        | "name"
                        | "namespace"
                        | "note"
                        | "packageId"
                        | "reason"
                        | "replacedBy"
                        | "role"
                        | "subject"
                        | "tags"
                        | "version"
                        | "visibility"
                );
                let detail = if field || path.is_empty() {
                    message.to_owned()
                } else {
                    format!("{path}: {message}")
                };
                item["pointer"] = if field {
                    json!(format!("#/{path}"))
                } else {
                    json!("#")
                };
                item["detail"] = json!(detail);
            }
        }
        (
            status,
            [(header::CONTENT_TYPE, "application/problem+json")],
            Json(body),
        )
            .into_response()
    }
}
impl From<sqlx::Error> for Error {
    fn from(e: sqlx::Error) -> Self {
        if let Some(err) = e.as_database_error() {
            if err.is_unique_violation() {
                return Self::conflict("That entry already exists.");
            }
            tracing::error!(code=?err.code(),"Database rejected statement");
        } else if matches!(
            e,
            sqlx::Error::Io(_) | sqlx::Error::PoolTimedOut | sqlx::Error::PoolClosed
        ) {
            return Self::new(
                503,
                "The marketplace database is unavailable. Try again in a few minutes.",
            );
        } else {
            tracing::error!(kind=?std::mem::discriminant(&e),"Database operation failed");
        }
        Self::internal("Database operation failed.")
    }
}
impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        tracing::error!(kind=?e.kind(),"Filesystem operation failed");
        Self::internal("Filesystem operation failed.")
    }
}
impl From<serde_json::Error> for Error {
    fn from(_: serde_json::Error) -> Self {
        Self::new(400, "Invalid JSON document.")
    }
}
impl From<reqwest::Error> for Error {
    fn from(_: reqwest::Error) -> Self {
        Self::new(503, "The upstream service is unavailable.")
    }
}
