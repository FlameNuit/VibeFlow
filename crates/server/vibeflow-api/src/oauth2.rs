//! OAuth2 authorization of the credentials (`FONCTIONNALITES/08` §7.2).
//!
//! Differences with the original, all for safety: the `state` is a random one-time value (not the
//! credential id), PKCE is used, and the refresh route requires a session on the workspace.

use crate::auth::User;
use crate::crud::{Qs, decrypt, owned};
use crate::error::{ApiError, ApiResult};
use crate::state::{AppState, Inner, obj};
use axum::Json;
use axum::extract::{Path, Query as Params, State};
use axum::http::header::{CONTENT_SECURITY_POLICY, HOST};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{Html, IntoResponse, Response};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use reqwest::Url;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::time::Duration;
use vibeflow_config::{AppConfig, DeploymentMode};
use vibeflow_db::{schema, str_col};

/// Providers accepted by default, subdomains included.
const ALLOWED_DOMAINS: &[&str] = &[
    "login.microsoftonline.com",
    "oauth2.googleapis.com",
    "accounts.google.com",
    "github.com",
    "login.salesforce.com",
    "test.salesforce.com",
    "oauth2.hubapi.com",
    "api.hubapi.com",
    "oauth.pipedrive.com",
    "app.clickup.com",
    "api.clickup.com",
    "login.xero.com",
    "identity.xero.com",
    "oauth2.sky.blackbaud.com",
    "app.asana.com",
    "todoist.com",
    "api.todoist.com",
    "slack.com",
    "oauth.pocketsmith.com",
    "api.notion.com",
    "api.dropboxapi.com",
    "api.box.com",
    "zoom.us",
    "auth.atlassian.com",
    "login.zoho.com",
];

/// Fields of the token response that are kept.
const TOKEN_FIELDS: &[&str] = &[
    "access_token",
    "refresh_token",
    "token_type",
    "expires_in",
    "scope",
    "id_token",
    "granted_scope",
];

const STATE_LIFE: Duration = Duration::from_secs(10 * 60);

fn text(m: &Map<String, Value>, k: &str) -> String {
    m.get(k)
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string()
}

/// Address of this server as the browser sees it, without a final slash.
pub fn public_url(s: &Inner, h: &HeaderMap) -> String {
    if let Some(u) = &s.cfg.app_url {
        return u.trim_end_matches('/').to_string();
    }
    let proto = h
        .get("x-forwarded-proto")
        .and_then(|v| v.to_str().ok())
        .filter(|p| *p == "https")
        .unwrap_or("http");
    match h.get(HOST).and_then(|v| v.to_str().ok()) {
        Some(host) => format!("{proto}://{host}"),
        None => s.cfg.local_url(),
    }
}

fn check_url(cfg: &AppConfig, url: &str) -> Result<Url, ApiError> {
    let u = Url::parse(url)
        .ok()
        .filter(|u| matches!(u.scheme(), "http" | "https") && u.host_str().is_some())
        .ok_or_else(|| ApiError::bad_request(format!("Invalid OAuth2 URL: {url}")))?;
    if !cfg.oauth2_security_check {
        return Ok(u);
    }
    if u.scheme() != "https" {
        return Err(ApiError::bad_request(format!(
            "OAuth2 URL must use HTTPS: {url}"
        )));
    }
    let host = u.host_str().unwrap_or("").to_lowercase();
    let within = |d: &str| {
        let d = d.trim().to_lowercase();
        host == d || host.ends_with(&format!(".{d}"))
    };
    let ok = if cfg.oauth2_allowed_domains.is_empty() {
        ALLOWED_DOMAINS.iter().any(|d| within(d))
    } else {
        cfg.oauth2_allowed_domains.iter().any(|d| within(d))
    };
    if ok {
        Ok(u)
    } else {
        Err(ApiError::bad_request(format!(
            "OAuth2 URL domain \"{host}\" is not in the allowed list."
        )))
    }
}

/// PKCE: `(verifier, challenge)`.
pub fn pkce() -> (String, String) {
    let v = vibeflow_crypto::generate_api_key();
    let c = URL_SAFE_NO_PAD.encode(Sha256::digest(v.as_bytes()));
    (v, c)
}

/// Redirections are never followed: they would carry the secret to another server.
pub fn client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(30))
        .user_agent("VibeFlow")
        .build()
        .map_err(|e| e.to_string())
}

/// Slack may give the token of the person beside the one of the application.
fn prefer_user_token(data: &mut Map<String, Value>) {
    if let Some(Value::Object(user)) = data.remove("authed_user")
        && !text(&user, "access_token").is_empty()
    {
        for k in TOKEN_FIELDS {
            data.remove(*k);
        }
        data.extend(user);
    }
}

/// Posts a form to a token endpoint.
pub async fn token_request(url: &str, form: &[(&str, &str)]) -> Result<Map<String, Value>, String> {
    let r = client()?
        .post(url)
        .header("accept", "application/json")
        .form(form)
        .send()
        .await
        .map_err(|e| {
            format!(
                "The authorization server cannot be reached: {}",
                e.without_url()
            )
        })?;
    let status = r.status();
    let body = r.text().await.unwrap_or_default();
    let mut data = serde_json::from_str::<Map<String, Value>>(&body).unwrap_or_default();
    prefer_user_token(&mut data);
    // Some providers answer 200 with an error.
    if let Some(e) = data.get("error").filter(|e| !e.is_null()) {
        let d = text(&data, "error_description");
        let code = e
            .as_str()
            .map(str::to_string)
            .unwrap_or_else(|| e.to_string());
        return Err(if d.is_empty() {
            code
        } else {
            format!("{code}: {d}")
        });
    }
    if !status.is_success() {
        return Err(format!("The authorization server answered {status}"));
    }
    if text(&data, "access_token").is_empty() {
        return Err("The authorization server returned no access token".into());
    }
    Ok(data)
}

/// Token fields to store, with the expiry date.
fn token_fields(data: &Map<String, Value>) -> Map<String, Value> {
    let mut out: Map<String, Value> = data
        .iter()
        .filter(|(k, v)| TOKEN_FIELDS.contains(&k.as_str()) && !v.is_null())
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    let seconds = out.get("expires_in").and_then(|v| {
        v.as_i64()
            .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
    });
    if let Some(n) = seconds {
        let at = chrono::Utc::now() + chrono::Duration::seconds(n.clamp(0, 10 * 365 * 86_400));
        out.insert(
            "expires_at".into(),
            json!(at.to_rfc3339_opts(chrono::SecondsFormat::Millis, true)),
        );
    }
    out
}

async fn save(
    s: &Inner,
    id: &str,
    mut data: Map<String, Value>,
    tokens: &Map<String, Value>,
) -> Result<Map<String, Value>, ApiError> {
    data.remove("expires_at");
    data.extend(tokens.clone());
    let enc = vibeflow_crypto::encrypt_credential_data(
        &Value::Object(data.clone()),
        &s.secrets.encryption_key,
    );
    s.db.update(
        &schema::CREDENTIAL,
        id,
        obj([("encryptedData", json!(enc))]),
    )
    .await?;
    Ok(data)
}

/// `POST /oauth2-credential/authorize/:id`
pub async fn authorize(
    State(s): State<AppState>,
    user: User,
    h: HeaderMap,
    Path(id): Path<String>,
) -> ApiResult {
    user.need("credentials:create,credentials:update")?;
    let row = owned(&s, &schema::CREDENTIAL, &user, &id, "Credential").await?;
    let data = decrypt(&s, &row)?;
    let address = text(&data, "authorizationUrl");
    if address.is_empty() {
        return Err(ApiError::bad_request(
            "No authorizationUrl specified in credential data",
        ));
    }
    let mut url = check_url(&s.cfg, &address)?;
    let client = text(&data, "clientId");
    if client.is_empty() {
        return Err(ApiError::bad_request(
            "Missing required OAuth configuration: clientId",
        ));
    }
    let redirect = Some(text(&data, "redirect_uri"))
        .filter(|r| !r.is_empty())
        .unwrap_or_else(|| format!("{}/api/v1/oauth2-credential/callback", public_url(&s, &h)));
    let (verifier, challenge) = pkce();
    let state = s.transient_put(
        json!({"kind": "credential", "credential": id, "user": user.0.id, "verifier": verifier, "redirect": redirect}),
        STATE_LIFE,
    )
    .await?;
    let mut params = vec![
        ("response_type".to_string(), "code".to_string()),
        ("client_id".into(), client),
        ("state".into(), state),
        ("redirect_uri".into(), redirect.clone()),
        ("code_challenge".into(), challenge),
        ("code_challenge_method".into(), "S256".into()),
    ];
    let scope = text(&data, "scope");
    if !scope.is_empty() {
        params.push(("scope".into(), scope));
    }
    // `access_type=offline&prompt=consent`
    let extra = text(&data, "additionalParameters");
    for (k, v) in extra
        .trim_start_matches(['?', '&'])
        .split('&')
        .filter_map(|p| p.split_once('='))
    {
        if !params.iter().any(|(n, _)| n == k) {
            let v = urlencoding::decode(v)
                .map(|v| v.to_string())
                .unwrap_or_else(|_| v.into());
            params.push((k.into(), v));
        }
    }
    url.query_pairs_mut().extend_pairs(params);
    Ok(Json(json!({
        "success": true,
        "message": "Authorization URL generated successfully",
        "credentialId": id,
        "authorizationUrl": url.to_string(),
        "redirectUri": redirect,
    })))
}

fn escape(t: &str) -> String {
    t.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

/// Result page of the popup window; `message` is sent to the window that opened it.
fn page(status: u16, title: &str, detail: &str, message: Value) -> Response {
    let nonce = vibeflow_crypto::random_token(24);
    // `<` is escaped: a value can never close the script element.
    let message = message.to_string().replace('<', "\\u003c");
    let (t, d) = (escape(title), escape(detail));
    let close = if status == 200 {
        "setTimeout(()=>window.close(),1500)"
    } else {
        ""
    };
    let html = format!(
        "<!DOCTYPE html><html lang=\"en\"><head><meta charset=\"utf-8\"><title>{t}</title>\
         <style>body{{font:16px system-ui,sans-serif;display:grid;place-items:center;min-height:90vh;text-align:center}}</style></head>\
         <body><main><h1>{t}</h1><p>{d}</p><p>You can close this window.</p></main>\
         <script nonce=\"{nonce}\">if(window.opener){{window.opener.postMessage({message},window.location.origin);\
         {close}}}</script></body></html>"
    );
    let csp = format!(
        "default-src 'none'; style-src 'unsafe-inline'; script-src 'nonce-{nonce}'; frame-ancestors 'none'"
    );
    (
        StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
        [(CONTENT_SECURITY_POLICY, csp)],
        Html(html),
    )
        .into_response()
}

fn failure(status: u16, detail: &str) -> Response {
    page(
        status,
        "OAuth2 Authorization Error",
        detail,
        json!({"type": "OAUTH2_ERROR", "success": false, "message": detail}),
    )
}

/// `GET /oauth2-credential/callback`: the provider sends the browser back here.
pub async fn callback(State(s): State<AppState>, h: HeaderMap, Params(q): Qs) -> Response {
    let get = |k: &str| q.get(k).map(String::as_str).unwrap_or("");
    if !get("error").is_empty() {
        let d = match get("error_description") {
            "" => get("error").to_string(),
            d => format!("{}: {d}", get("error")),
        };
        return failure(400, &d);
    }
    if get("code").is_empty() || get("state").is_empty() {
        return failure(400, "Missing required parameters");
    }
    let Some(state) = s
        .transient_take(get("state"))
        .await
        .filter(|v| v["kind"] == "credential")
    else {
        return failure(404, "Credential not found for the provided state");
    };
    // A link prepared by somebody else must not connect this person's account to their credential.
    // The browser opened by the desktop application has no session: there the state alone protects.
    let allowed = match crate::auth::session_owner(&s, &h).await {
        Ok(Some(o)) => state["user"] == o.as_str(),
        _ => s.cfg.deployment_mode == DeploymentMode::Local,
    };
    if !allowed {
        return failure(403, "This authorization was started by another session");
    }
    let id = state["credential"].as_str().unwrap_or("");
    match finish(&s, id, &state, get("code")).await {
        Ok(()) => page(
            200,
            "OAuth2 Authorization Success",
            "The account is connected.",
            json!({"type": "OAUTH2_SUCCESS", "success": true, "credentialId": id, "message": "OAuth2 authorization completed successfully"}),
        ),
        Err(e) => failure(e.status, &e.message),
    }
}

async fn finish(s: &AppState, id: &str, state: &Value, code: &str) -> Result<(), ApiError> {
    let row =
        s.db.get(&schema::CREDENTIAL, id)
            .await?
            .ok_or_else(|| ApiError::not_found("Credential not found for the provided state"))?;
    let data = decrypt(s, &row)?;
    let url = text(&data, "accessTokenUrl");
    if url.is_empty() {
        return Err(ApiError::bad_request(
            "No Access Token URL specified in credential data",
        ));
    }
    check_url(&s.cfg, &url)?;
    let (client, secret) = (text(&data, "clientId"), text(&data, "clientSecret"));
    let tokens = token_request(
        &url,
        &[
            ("grant_type", "authorization_code"),
            ("code", code),
            ("client_id", &client),
            ("client_secret", &secret),
            ("redirect_uri", state["redirect"].as_str().unwrap_or("")),
            ("code_verifier", state["verifier"].as_str().unwrap_or("")),
        ],
    )
    .await
    .map_err(ApiError::bad_request)?;
    save(s, id, data, &token_fields(&tokens)).await?;
    Ok(())
}

/// New access token from the refresh token; returns the updated data of the credential.
async fn renew(
    s: &Inner,
    id: &str,
    data: Map<String, Value>,
) -> Result<Map<String, Value>, ApiError> {
    let (client, secret, refresh, url, scope) = (
        text(&data, "clientId"),
        text(&data, "clientSecret"),
        text(&data, "refresh_token"),
        text(&data, "accessTokenUrl"),
        text(&data, "scope"),
    );
    if client.is_empty() || secret.is_empty() || refresh.is_empty() {
        return Err(ApiError::bad_request(
            "Missing required OAuth configuration: clientId, clientSecret, or refresh_token",
        ));
    }
    if url.is_empty() {
        return Err(ApiError::bad_request(
            "No Access Token URL specified in credential data",
        ));
    }
    check_url(&s.cfg, &url)?;
    let mut form = vec![
        ("grant_type", "refresh_token"),
        ("client_id", client.as_str()),
        ("client_secret", &secret),
        ("refresh_token", &refresh),
    ];
    if !scope.is_empty() {
        form.push(("scope", &scope));
    }
    let tokens = token_request(&url, &form)
        .await
        .map_err(ApiError::bad_request)?;
    save(s, id, data, &token_fields(&tokens)).await
}

/// `POST /oauth2-credential/refresh/:id`
pub async fn refresh(State(s): State<AppState>, user: User, Path(id): Path<String>) -> ApiResult {
    user.need("credentials:create,credentials:update")?;
    let row = owned(&s, &schema::CREDENTIAL, &user, &id, "Credential").await?;
    let data = renew(&s, &id, decrypt(&s, &row)?).await?;
    Ok(Json(json!({
        "success": true,
        "message": "OAuth2 token refreshed successfully",
        "credentialId": id,
        "tokenInfo": {
            "token_type": data.get("token_type"),
            "expires_in": data.get("expires_in"),
            "expires_at": data.get("expires_at"),
        },
    })))
}

/// Renews a token that expires within a minute before a node uses the credential.
pub async fn fresh(s: &Inner, id: &str, data: Map<String, Value>) -> Map<String, Value> {
    let old = chrono::DateTime::parse_from_rfc3339(&text(&data, "expires_at"))
        .is_ok_and(|d| d < chrono::Utc::now() + chrono::Duration::seconds(60));
    if !old || text(&data, "refresh_token").is_empty() {
        return data;
    }
    match renew(s, id, data.clone()).await {
        Ok(d) => d,
        Err(e) => {
            tracing::warn!("OAuth2 token of credential {id} not renewed: {e}");
            data
        }
    }
}

/// What the dialog shows about an OAuth2 credential: no token value.
pub fn status(row: &Map<String, Value>, data: &Map<String, Value>) -> Option<Value> {
    str_col(row, "credentialName").contains("OAuth2").then(|| {
        json!({
            "authorized": !text(data, "access_token").is_empty(),
            "expiresAt": data.get("expires_at"),
            "renewable": !text(data, "refresh_token").is_empty(),
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn cfg(pairs: &[(&str, &str)]) -> AppConfig {
        let m: HashMap<String, String> = pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        AppConfig::from_source(&m).unwrap()
    }

    #[test]
    fn only_known_https_domains() {
        let c = cfg(&[]);
        assert!(check_url(&c, "https://accounts.google.com/o/oauth2/v2/auth").is_ok());
        assert!(check_url(&c, "https://eu.slack.com/x").is_ok());
        let m = |u: &str| check_url(&c, u).unwrap_err().message;
        assert!(m("http://accounts.google.com/x").starts_with("OAuth2 URL must use HTTPS"));
        assert_eq!(
            m("https://evilslack.com/x"),
            "OAuth2 URL domain \"evilslack.com\" is not in the allowed list."
        );
        assert!(check_url(&c, "file:///etc/passwd").is_err());
        let own = cfg(&[("OAUTH2_ALLOWED_TOKEN_DOMAINS", "idp.example.org")]);
        assert!(check_url(&own, "https://idp.example.org/t").is_ok());
        assert!(check_url(&own, "https://slack.com/t").is_err());
        let off = cfg(&[("OAUTH2_SECURITY_CHECK", "false")]);
        assert!(check_url(&off, "http://127.0.0.1:1/x").is_ok());
    }

    #[test]
    fn slack_gives_the_token_of_the_person() {
        let lift = |v: Value| {
            let mut m = v.as_object().cloned().unwrap();
            prefer_user_token(&mut m);
            m
        };
        let m = lift(
            json!({"access_token": "bot", "refresh_token": "bot-r", "authed_user": {"id": "U1", "access_token": "person"}}),
        );
        assert_eq!(m["access_token"], "person");
        assert!(!m.contains_key("refresh_token"));
        let m = lift(json!({"access_token": "person", "authed_user": {"id": "U1"}}));
        assert_eq!(m["access_token"], "person");
    }

    #[test]
    fn only_listed_token_fields_are_kept() {
        let t = token_fields(&obj([
            ("access_token", json!("a")),
            ("expires_in", json!("3600")),
            ("clientSecret", json!("overwritten")),
        ]));
        assert!(t.contains_key("expires_at") && !t.contains_key("clientSecret"));
    }

    #[test]
    fn values_of_the_result_page_are_escaped() {
        assert_eq!(
            escape("<a href=\"x\">'"),
            "&lt;a href=&quot;x&quot;&gt;&#39;"
        );
    }
}
