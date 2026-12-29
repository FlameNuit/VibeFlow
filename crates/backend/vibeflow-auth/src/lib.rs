//! Authentication primitives (`AUTHENTIFICATION_AUTORISATION.md`), clean-room implementation:
//! JWT HS256 tokens carried in the `token` / `refreshToken` cookies, encrypted `meta`
//! (`"<userId>:<workspaceId>"`), the `LoggedInUser` shape returned to the UI, the password
//! policy and permission checks.

use jsonwebtoken::{Algorithm, DecodingKey, EncodingKey, Header, Validation};
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const TOKEN_COOKIE: &str = "token";
pub const REFRESH_COOKIE: &str = "refreshToken";
pub const SESSION_COOKIE: &str = "connect.sid";

pub const ROLE_OWNER: &str = "owner";
pub const ROLE_MEMBER: &str = "member";
pub const ROLE_PERSONAL_WORKSPACE: &str = "personal workspace";

/// Login activity codes (`login_activity.activityCode`).
pub mod activity {
    pub const LOGIN_SUCCESS: i64 = 0;
    pub const LOGOUT_SUCCESS: i64 = 1;
    pub const UNKNOWN_USER: i64 = -1;
    pub const INCORRECT_CREDENTIAL: i64 = -2;
    pub const USER_DISABLED: i64 = -3;
    pub const NO_ASSIGNED_WORKSPACE: i64 = -4;
    pub const INVALID_LOGIN_MODE: i64 = -5;
    pub const REGISTRATION_PENDING: i64 = -6;
    pub const UNKNOWN_ERROR: i64 = -99;
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AssignedWorkspace {
    pub id: String,
    pub name: String,
    pub role: String,
    pub organization_id: String,
}

/// The authenticated principal (`LoggedInUser`), sent to the UI after login (no secrets).
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LoggedInUser {
    pub id: String,
    pub email: String,
    pub name: String,
    pub role_id: String,
    pub active_organization_id: String,
    #[serde(default)]
    pub active_organization_subscription_id: String,
    #[serde(default)]
    pub active_organization_customer_id: String,
    #[serde(default)]
    pub active_organization_product_id: String,
    pub is_organization_admin: bool,
    pub active_workspace_id: String,
    pub active_workspace: String,
    pub assigned_workspaces: Vec<AssignedWorkspace>,
    pub permissions: Vec<String>,
    #[serde(default)]
    pub features: serde_json::Map<String, Value>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub is_api_key_validated: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
}

impl LoggedInUser {
    /// Organization admins bypass permission checks; others need at least one listed permission.
    pub fn has_permission(&self, csv: &str) -> bool {
        self.is_organization_admin || vibeflow_core::permissions::has_any(&self.permissions, csv)
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Claims {
    pub id: String,
    pub username: String,
    pub meta: String,
    pub iss: String,
    pub aud: String,
    pub nbf: i64,
    pub iat: i64,
    pub exp: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TokenError {
    #[error("Token Expired")]
    Expired,
    #[error("Invalid or Missing token")]
    Invalid,
}

#[derive(Clone)]
pub struct TokenConfig {
    pub auth_secret: String,
    pub refresh_secret: String,
    pub token_hash_secret: String,
    pub issuer: String,
    pub audience: String,
    pub access_minutes: i64,
    pub refresh_minutes: i64,
}

impl TokenConfig {
    fn sign(
        &self,
        user_id: &str,
        username: &str,
        workspace_id: &str,
        secret: &str,
        minutes: i64,
    ) -> String {
        let now = chrono::Utc::now().timestamp();
        let claims = Claims {
            id: user_id.into(),
            username: username.into(),
            meta: vibeflow_crypto::encrypt_token(
                &format!("{user_id}:{workspace_id}"),
                &self.token_hash_secret,
            ),
            iss: self.issuer.clone(),
            aud: self.audience.clone(),
            nbf: 0,
            iat: now,
            exp: now + minutes * 60,
        };
        jsonwebtoken::encode(
            &Header::new(Algorithm::HS256),
            &claims,
            &EncodingKey::from_secret(secret.as_bytes()),
        )
        .unwrap_or_default()
    }

    pub fn access_token(&self, user_id: &str, username: &str, workspace_id: &str) -> String {
        self.sign(
            user_id,
            username,
            workspace_id,
            &self.auth_secret,
            self.access_minutes,
        )
    }

    pub fn refresh_token(&self, user_id: &str, username: &str, workspace_id: &str) -> String {
        self.sign(
            user_id,
            username,
            workspace_id,
            &self.refresh_secret,
            self.refresh_minutes,
        )
    }

    fn verify(&self, token: &str, secret: &str) -> Result<(Claims, String, String), TokenError> {
        let mut v = Validation::new(Algorithm::HS256);
        v.set_issuer(&[&self.issuer]);
        v.set_audience(&[&self.audience]);
        v.leeway = 0;
        let data =
            jsonwebtoken::decode::<Claims>(token, &DecodingKey::from_secret(secret.as_bytes()), &v)
                .map_err(|e| match e.kind() {
                    jsonwebtoken::errors::ErrorKind::ExpiredSignature => TokenError::Expired,
                    _ => TokenError::Invalid,
                })?;
        let meta = vibeflow_crypto::decrypt_token(&data.claims.meta, &self.token_hash_secret)
            .ok_or(TokenError::Invalid)?;
        let (uid, ws) = meta.split_once(':').ok_or(TokenError::Invalid)?;
        if uid != data.claims.id {
            return Err(TokenError::Invalid);
        }
        let (uid, ws) = (uid.to_string(), ws.to_string());
        Ok((data.claims, uid, ws))
    }

    /// Returns `(claims, userId, workspaceId)`.
    pub fn verify_access(&self, token: &str) -> Result<(Claims, String, String), TokenError> {
        self.verify(token, &self.auth_secret)
    }

    pub fn verify_refresh(&self, token: &str) -> Result<(Claims, String, String), TokenError> {
        self.verify(token, &self.refresh_secret)
    }
}

/// Password policy: 8–128 characters with lower, upper, digit and special character.
/// Returns the list of unmet rules.
pub fn password_policy_errors(p: &str) -> Vec<&'static str> {
    let mut errs = Vec::new();
    let n = p.chars().count();
    if n < 8 {
        errs.push("Password must be at least 8 characters long");
    }
    if n > 128 {
        errs.push("Password must be at most 128 characters long");
    }
    if !p.chars().any(|c| c.is_lowercase()) {
        errs.push("Password must contain at least one lowercase letter");
    }
    if !p.chars().any(|c| c.is_uppercase()) {
        errs.push("Password must contain at least one uppercase letter");
    }
    if !p.chars().any(|c| c.is_ascii_digit()) {
        errs.push("Password must contain at least one digit");
    }
    if !p
        .chars()
        .any(|c| !c.is_alphanumeric() && !c.is_whitespace())
    {
        errs.push("Password must contain at least one special character");
    }
    errs
}

pub fn validate_password(p: &str) -> Result<(), String> {
    let e = password_policy_errors(p);
    if e.is_empty() {
        Ok(())
    } else {
        Err(format!("Invalid Password: {}", e.join(", ")))
    }
}

/// Simple e-mail syntax check (`local@domain.tld`).
pub fn is_valid_email(e: &str) -> bool {
    let Some((local, domain)) = e.split_once('@') else {
        return false;
    };
    !local.is_empty()
        && domain.contains('.')
        && !domain.starts_with('.')
        && !domain.ends_with('.')
        && !e.contains(char::is_whitespace)
}

/// Removes secret fields from a user row before returning it (`generateSafeCopy`).
pub fn safe_user_copy(mut row: serde_json::Map<String, Value>) -> serde_json::Map<String, Value> {
    for k in [
        "credential",
        "tempToken",
        "tokenExpiry",
        "workspaceIds",
        "ssoToken",
        "ssoRefreshToken",
    ] {
        row.remove(k);
    }
    row
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg() -> TokenConfig {
        TokenConfig {
            auth_secret: "a".into(),
            refresh_secret: "r".into(),
            token_hash_secret: "h".into(),
            issuer: "VibeFlow".into(),
            audience: "VibeFlow".into(),
            access_minutes: 60,
            refresh_minutes: 120,
        }
    }

    #[test]
    fn tokens_roundtrip() {
        let c = cfg();
        let t = c.access_token("u1", "a@b.c", "w1");
        let (claims, u, w) = c.verify_access(&t).unwrap();
        assert_eq!(
            (claims.username.as_str(), u.as_str(), w.as_str()),
            ("a@b.c", "u1", "w1")
        );
        assert_eq!(c.verify_refresh(&t).unwrap_err(), TokenError::Invalid);
        let r = c.refresh_token("u1", "a@b.c", "w1");
        assert!(c.verify_refresh(&r).is_ok());
    }

    #[test]
    fn expired_token() {
        let mut c = cfg();
        c.access_minutes = -5;
        let t = c.access_token("u1", "x", "w");
        assert_eq!(c.verify_access(&t).unwrap_err(), TokenError::Expired);
    }

    #[test]
    fn password_policy() {
        assert_eq!(password_policy_errors("abc").len(), 4);
        assert!(validate_password("Passw0rd!").is_ok());
        assert!(
            validate_password("abc")
                .unwrap_err()
                .starts_with("Invalid Password:")
        );
        assert!(is_valid_email("a@b.co"));
        assert!(!is_valid_email("a@b"));
    }

    #[test]
    fn permissions() {
        let u = LoggedInUser {
            permissions: vec!["agentflows:view".into()],
            ..Default::default()
        };
        assert!(u.has_permission("agentflows:view,agentflows:update"));
        assert!(!u.has_permission("agentflows:delete"));
        let admin = LoggedInUser {
            is_organization_admin: true,
            ..Default::default()
        };
        assert!(admin.has_permission("anything"));
    }
}
