//! Account routes that use e-mails: verification, forgotten password, change of address
//! (`FONCTIONNALITES/28` §7.3, `21` §7.1). Written from the specifications only.
//!
//! The database holds the SHA-256 of a token, never the token itself. The answers of the public
//! routes do not reveal whether an address has an account (difference with the original).

use crate::auth::{add_failure, clear_failures, close_sessions, set_password, too_many_failures};
use crate::error::{ApiError, ApiResult};
use crate::state::{AppState, obj};
use axum::Json;
use axum::extract::State;
use lettre::message::Mailbox;
use lettre::transport::smtp::authentication::Credentials;
use lettre::transport::smtp::client::{Tls, TlsParameters};
use lettre::{AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor};
use serde_json::{Map, Value, json};
use std::time::Duration;
use vibeflow_config::{AppConfig, DeploymentMode, SmtpConfig};
use vibeflow_db::{Query, schema, str_col};

const NO_SMTP: &str = "Email (SMTP) is not configured on this server";
const CHANGE: &str = "email-change:";

// ------------------------------------------------------------------ sending

fn transport(c: &SmtpConfig) -> Result<AsyncSmtpTransport<Tokio1Executor>, String> {
    let tls = TlsParameters::builder(c.host.clone())
        .dangerous_accept_invalid_certs(c.allow_unauthorized_certs)
        .build()
        .map_err(|e| e.to_string())?;
    let local = matches!(c.host.as_str(), "localhost" | "127.0.0.1" | "::1");
    let tls = if c.secure {
        Tls::Wrapper(tls)
    } else if c.user.is_some() && !local {
        // A password never travels in clear text on the network.
        Tls::Required(tls)
    } else {
        Tls::Opportunistic(tls)
    };
    let mut b = AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous(&c.host)
        .port(c.port)
        .tls(tls)
        .timeout(Some(Duration::from_secs(20)));
    if let Some(u) = &c.user {
        let p = c
            .password
            .as_ref()
            .map(|p| p.expose().to_string())
            .unwrap_or_default();
        b = b.credentials(Credentials::new(u.clone(), p));
    }
    Ok(b.build())
}

async fn deliver(c: &SmtpConfig, to: &str, subject: &str, text: String) -> Result<(), String> {
    let from: Mailbox = c
        .sender_email
        .parse()
        .map_err(|e| format!("SENDER_EMAIL: {e}"))?;
    let to: Mailbox = to.parse().map_err(|e| format!("recipient: {e}"))?;
    let m = Message::builder()
        .from(from)
        .to(to)
        .subject(subject)
        .body(text)
        .map_err(|e| e.to_string())?;
    transport(c)?
        .send(m)
        .await
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// Address written in the messages. The Host header is never used: it is chosen by the caller.
pub fn link_base(cfg: &AppConfig) -> Result<String, ApiError> {
    match &cfg.app_url {
        Some(u) => Ok(u.trim_end_matches('/').to_string()),
        None if cfg.deployment_mode == DeploymentMode::Local => Ok(cfg.local_url()),
        None => Err(ApiError::bad_request(
            "APP_URL must be set to the public address of this server to send e-mails",
        )),
    }
}

/// Checks the configuration before anything is said about the account.
fn mail_ready(s: &AppState) -> Result<(), ApiError> {
    if s.cfg.smtp.is_none() {
        return Err(ApiError::bad_request(NO_SMTP));
    }
    link_base(&s.cfg).map(|_| ())
}

pub fn link(cfg: &AppConfig, path: &str, token: &str) -> Result<String, ApiError> {
    Ok(format!("{}{path}?token={token}", link_base(cfg)?))
}

/// Sends in the background: the duration of the answer says nothing about the account.
fn send(s: &AppState, to: &str, subject: &'static str, intro: &str, path: &str, token: &str) {
    if let Ok(link) = link(&s.cfg, path, token) {
        send_link(s, to, subject, intro, &link);
    }
}

/// Does nothing without a mail server.
pub fn send_link(s: &AppState, to: &str, subject: &'static str, intro: &str, link: &str) {
    let Some(c) = s.cfg.smtp.clone() else {
        return;
    };
    let text = format!(
        "{intro}\n\n{link}\n\nIf you did not ask for this message, you can ignore it.\n\nVibeFlow\n"
    );
    let to = to.to_string();
    tokio::spawn(async move {
        if let Err(e) = deliver(&c, &to, subject, text).await {
            tracing::error!("e-mail \"{subject}\" not sent: {e}");
        }
    });
}

// ------------------------------------------------------------------ tokens

/// Stores a new token for an account; `keep` is prefixed to the stored value.
pub async fn new_token(
    s: &AppState,
    user_id: &str,
    keep: &str,
    minutes: i64,
) -> Result<String, ApiError> {
    let token = vibeflow_crypto::random_token(64);
    let end = chrono::Utc::now() + chrono::Duration::minutes(minutes);
    let stored = format!("{keep}{}", vibeflow_crypto::sha256_hex(token.as_bytes()));
    s.db.update(
        &schema::USER,
        user_id,
        obj([
            ("tempToken", json!(stored)),
            (
                "tokenExpiry",
                json!(end.to_rfc3339_opts(chrono::SecondsFormat::Millis, true)),
            ),
        ]),
    )
    .await?;
    Ok(token)
}

fn expired(user: &Map<String, Value>) -> bool {
    chrono::DateTime::parse_from_rfc3339(str_col(user, "tokenExpiry"))
        .map_or(true, |d| d < chrono::Utc::now())
}

/// Account of a verification or reset token.
pub async fn by_token(s: &AppState, token: &str) -> Result<Map<String, Value>, ApiError> {
    let invalid = || ApiError::bad_request("Invalid Temporary Token");
    if token.is_empty() {
        return Err(invalid());
    }
    let hash = vibeflow_crypto::sha256_hex(token.as_bytes());
    let user =
        s.db.find_one(&schema::USER, &Query::new().eq("tempToken", hash))
            .await?
            .ok_or_else(invalid)?;
    if expired(&user) {
        return Err(ApiError::bad_request("Expired Temporary Token"));
    }
    Ok(user)
}

async fn by_email(s: &AppState, email: &str) -> Result<Option<Map<String, Value>>, ApiError> {
    Ok(s.db
        .find_one(
            &schema::USER,
            &Query::new().eq("email", email.trim().to_lowercase()),
        )
        .await?)
}

fn cleared() -> [(&'static str, Value); 2] {
    [("tempToken", Value::Null), ("tokenExpiry", Value::Null)]
}

/// `{user: {...}}` or the fields at the root.
pub fn field<'a>(b: &'a Value, k: &str) -> &'a str {
    b["user"][k].as_str().or(b[k].as_str()).unwrap_or("").trim()
}

/// At most ten requests for an address in fifteen minutes.
async fn throttle(s: &AppState, kind: &str, email: &str) -> Result<(), ApiError> {
    let key = format!("{kind}:{}", email.to_lowercase());
    if too_many_failures(s, &key).await {
        return Err(ApiError::new(
            429,
            "Too many requests for this address. Try again in 15 minutes.",
        ));
    }
    add_failure(s, &key).await;
    Ok(())
}

// ------------------------------------------------------------------ routes

pub async fn verify(State(s): State<AppState>, Json(b): Json<Value>) -> ApiResult {
    let user = by_token(&s, field(&b, "tempToken")).await?;
    if str_col(&user, "status") != "unverified" {
        return Err(ApiError::bad_request("Invalid Temporary Token"));
    }
    let mut c = obj(cleared());
    c.insert("status".into(), json!("active"));
    s.db.update(&schema::USER, str_col(&user, "id"), c).await?;
    Ok(Json(json!({"message": "success"})))
}

pub async fn resend_verification(State(s): State<AppState>, Json(b): Json<Value>) -> ApiResult {
    mail_ready(&s)?;
    let email = field(&b, "email");
    throttle(&s, "verify", email).await?;
    if let Some(u) = by_email(&s, email)
        .await?
        .filter(|u| str_col(u, "status") == "unverified")
    {
        let token = new_token(
            &s,
            str_col(&u, "id"),
            "",
            s.cfg.invite_token_expiry_hours * 60,
        )
        .await?;
        send(
            &s,
            str_col(&u, "email"),
            "Verify your e-mail address",
            "Open this link to verify your e-mail address:",
            "/verify",
            &token,
        );
    }
    Ok(Json(json!({"message": "success"})))
}

pub async fn forgot_password(State(s): State<AppState>, Json(b): Json<Value>) -> ApiResult {
    mail_ready(&s)?;
    let email = field(&b, "email");
    if !vibeflow_auth::is_valid_email(email) {
        return Err(ApiError::bad_request("Invalid email address"));
    }
    throttle(&s, "forgot", email).await?;
    if let Some(u) = by_email(&s, email)
        .await?
        .filter(|u| matches!(str_col(u, "status"), "active" | "unverified"))
    {
        let minutes = s.cfg.password_reset_token_expiry_minutes;
        let token = new_token(&s, str_col(&u, "id"), "", minutes).await?;
        send(
            &s,
            str_col(&u, "email"),
            "Reset your password",
            &format!("Open this link within {minutes} minutes to choose a new password:"),
            "/reset-password",
            &token,
        );
    }
    Ok(Json(json!({"message": "success"})))
}

pub async fn reset_password(State(s): State<AppState>, Json(b): Json<Value>) -> ApiResult {
    let user = by_token(&s, field(&b, "tempToken")).await?;
    // The token of an invitation only opens the invited account.
    if str_col(&user, "status") == "invited"
        || !str_col(&user, "email").eq_ignore_ascii_case(field(&b, "email"))
    {
        return Err(ApiError::bad_request("Invalid Temporary Token"));
    }
    let password = b["user"]["password"]
        .as_str()
        .or(b["password"].as_str())
        .unwrap_or("");
    let id = str_col(&user, "id");
    set_password(&s.db, id, password, s.cfg.password_salt_hash_rounds).await?;
    let mut c = obj(cleared());
    c.insert("status".into(), json!("active"));
    s.db.update(&schema::USER, id, c).await?;
    clear_failures(&s, str_col(&user, "email")).await;
    Ok(Json(json!({"message": "success"})))
}

/// Changes the address of an account, or sends the confirmation link to the current one.
/// Returns `true` when the change waits for the confirmation.
pub async fn change_email(
    s: &AppState,
    user: &Map<String, Value>,
    new: &str,
) -> Result<bool, ApiError> {
    let new = new.trim().to_lowercase();
    if !vibeflow_auth::is_valid_email(&new) {
        return Err(ApiError::bad_request("Invalid email address"));
    }
    if by_email(s, &new).await?.is_some() {
        return Err(ApiError::bad_request("User Email Already Exists"));
    }
    let id = str_col(user, "id");
    if s.cfg.smtp.is_none() {
        s.db.update(&schema::USER, id, obj([("email", json!(new))]))
            .await?;
        return Ok(false);
    }
    mail_ready(s)?;
    let token = new_token(
        s,
        id,
        &format!("{CHANGE}{new}:"),
        s.cfg.invite_token_expiry_hours * 60,
    )
    .await?;
    send(
        s,
        str_col(user, "email"),
        "Confirm your new e-mail address",
        &format!("Open this link to change the e-mail address of your account to {new}:"),
        "/confirm-email-change",
        &token,
    );
    Ok(true)
}

pub async fn confirm_email_change(State(s): State<AppState>, Json(b): Json<Value>) -> ApiResult {
    let invalid = || ApiError::bad_request("Invalid Temporary Token");
    let token = field(&b, "tempToken");
    if token.is_empty() {
        return Err(invalid());
    }
    // The stored value is `email-change:<address>:<hash>`.
    let hash = vibeflow_crypto::sha256_hex(token.as_bytes());
    let users = s.db.find(&schema::USER, &Query::new()).await?;
    let (user, new) = users
        .iter()
        .find_map(|u| {
            let (email, h) = str_col(u, "tempToken")
                .strip_prefix(CHANGE)?
                .rsplit_once(':')?;
            (h == hash).then(|| (u, email.to_string()))
        })
        .ok_or_else(invalid)?;
    if expired(user) {
        return Err(ApiError::bad_request("Expired Temporary Token"));
    }
    if by_email(&s, &new).await?.is_some() {
        return Err(ApiError::bad_request("User Email Already Exists"));
    }
    let id = str_col(user, "id");
    let mut c = obj(cleared());
    c.insert("email".into(), json!(new));
    s.db.update(&schema::USER, id, c).await?;
    // The person signs in again with the new address.
    close_sessions(&s.db, id, None).await?;
    Ok(Json(json!({"message": "success"})))
}
