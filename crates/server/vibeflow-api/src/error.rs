//! Error responses (`API_REST.md` §2).

use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde_json::{Value, json};

#[derive(Debug)]
pub struct ApiError {
    pub status: u16,
    pub message: String,
    /// Replaces the standard body (authentication errors have their own format).
    pub body: Option<Value>,
}

pub type ApiResult<T = Json<Value>> = Result<T, ApiError>;

impl ApiError {
    pub fn new(status: u16, message: impl Into<String>) -> Self {
        Self {
            status,
            message: message.into(),
            body: None,
        }
    }
    pub fn bad_request(m: impl Into<String>) -> Self {
        Self::new(400, m)
    }
    pub fn not_found(m: impl Into<String>) -> Self {
        Self::new(404, m)
    }
    pub fn internal(m: impl std::fmt::Display) -> Self {
        Self::new(500, m.to_string())
    }
    pub fn with_body(status: u16, body: Value) -> Self {
        Self {
            status,
            message: body
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            body: Some(body),
        }
    }
    pub fn unauthorized() -> Self {
        Self::with_body(401, json!({"error": "Unauthorized Access"}))
    }
    pub fn forbidden() -> Self {
        Self::with_body(403, json!({"message": "Forbidden"}))
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let status = StatusCode::from_u16(self.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
        let body = self.body.unwrap_or_else(|| {
            if self.status >= 500 {
                tracing::error!(status = self.status, "{}", self.message);
            }
            json!({"statusCode": self.status, "success": false, "message": self.message, "stack": {}})
        });
        (status, Json(body)).into_response()
    }
}

impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl From<vibeflow_db::DbError> for ApiError {
    fn from(e: vibeflow_db::DbError) -> Self {
        let d: vibeflow_core::DomainError = e.into();
        d.into()
    }
}

impl From<vibeflow_core::DomainError> for ApiError {
    fn from(e: vibeflow_core::DomainError) -> Self {
        ApiError::new(e.status_code(), e.to_string())
    }
}

impl From<std::io::Error> for ApiError {
    fn from(e: std::io::Error) -> Self {
        ApiError::internal(e)
    }
}
