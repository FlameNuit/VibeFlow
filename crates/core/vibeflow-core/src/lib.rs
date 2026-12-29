//! # vibeflow-core
//!
//! Shared, dependency-light domain types used by the server **and** the WASM front-end:
//! identifiers, the enumerations stored as text in the database, the RBAC permission
//! catalogue and a few protocol constants.
//!
//! Specification: `ARCHITECTURE_TECHNIQUE/BACKEND_RUST.md` §3, `PERSISTANCE_BASE_DONNEES.md` §5,
//! `AUTHENTIFICATION_AUTORISATION.md` §8.

pub mod enums;
pub mod permissions;

pub use enums::*;

use serde::{Deserialize, Serialize};

/// Sentinel used to redact `password` fields of credentials (shared with the UI).
/// `CHIFFREMENT_SECRETS.md` §3 — the value is part of the wire contract.
pub const REDACTED_CREDENTIAL_VALUE: &str = "_FLOWISE_BLANK_07167752-1a71-43b1-bf8f-4f32252165db";

/// Product name shown in the UI and the API.
pub const PRODUCT_NAME: &str = "VibeFlow";

/// Version of the VibeFlow server (reported by `GET /api/v1/version`).
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Generates a new random UUID v4 string (database primary keys).
pub fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

/// Current UTC time.
pub fn now() -> chrono::DateTime<chrono::Utc> {
    chrono::Utc::now()
}

/// Paginated response `{data, total}` (`API_REST.md` §1).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Paginated<T> {
    pub data: Vec<T>,
    pub total: i64,
}

/// Domain errors raised by services; mapped to HTTP status codes by `vibeflow-api`.
#[derive(Debug, thiserror::Error)]
pub enum DomainError {
    #[error("{0}")]
    BadRequest(String),
    #[error("Unauthorized Access")]
    Unauthorized,
    #[error("Forbidden")]
    Forbidden,
    #[error("{0}")]
    NotFound(String),
    #[error("{0}")]
    PreconditionFailed(String),
    #[error("{message}")]
    RateLimited { message: String, retry_after: u64 },
    #[error("{0}")]
    Internal(String),
}

impl DomainError {
    pub fn status_code(&self) -> u16 {
        match self {
            DomainError::BadRequest(_) => 400,
            DomainError::Unauthorized => 401,
            DomainError::Forbidden => 403,
            DomainError::NotFound(_) => 404,
            DomainError::PreconditionFailed(_) => 412,
            DomainError::RateLimited { .. } => 429,
            DomainError::Internal(_) => 500,
        }
    }
}

/// Returns `true` when the string is a valid UUID (any version).
pub fn is_uuid(s: &str) -> bool {
    uuid::Uuid::parse_str(s).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_uuids() {
        let id = new_id();
        assert!(is_uuid(&id));
        assert_eq!(id.len(), 36);
    }

    #[test]
    fn status_codes() {
        assert_eq!(DomainError::NotFound("x".into()).status_code(), 404);
        assert_eq!(
            DomainError::PreconditionFailed("x".into()).status_code(),
            412
        );
    }
}
