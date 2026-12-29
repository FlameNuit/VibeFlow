//! Sign-in with Microsoft, Google, Auth0 or GitHub (`FONCTIONNALITES/15` and `28`).
//! Written from the specifications only.
//!
//! An account is never created by this way: the address given by the provider must belong to an
//! existing account of the organization.

use crate::auth::{User, cookie, load_user, log_activity, open_session, set_cookie};
use crate::crud::Qs;
use crate::error::{ApiError, ApiResult};
use crate::oauth2::{client, pkce, public_url, token_request};
use crate::state::{AppState, obj};
use axum::Json;
use axum::extract::{Query as Params, State};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Redirect, Response};
use serde_json::{Map, Value, json};
use std::time::Duration;
use vibeflow_auth::{LoggedInUser, activity};
use vibeflow_db::{Query, schema, str_col};

pub const PROVIDERS: &[&str] = &["azure", "google", "auth0", "github"];
/// The stored secret is shown to the browser as this text.
const PLACEHOLDER: &str = "********";
const STATE_COOKIE: &str = "ssoState";
const MANAGE: &str = "sso:manage";

fn label(p: &str) -> &'static str {
    match p {
        "azure" => "Microsoft",
        "google" => "Google",
        "auth0" => "Auth0",
        _ => "Github",
    }
}

#[derive(Clone, Default)]
struct Config {
    tenant: String,
    domain: String,
    id: String,
    secret: String,
}

impl Config {
    fn read(v: &Value) -> Self {
        let t = |k: &str| v[k].as_str().unwrap_or("").trim().to_string();
        Self {
            tenant: t("tenantID"),
            domain: t("domain"),
            id: t("clientID"),
            secret: t("clientSecret"),
        }
    }

    /// Messages of the empty or unusable fields.
    fn problems(&self, p: &str) -> Vec<String> {
        let name = if p == "azure" { "Azure" } else { label(p) };
        let mut out = vec![];
        if p == "azure" {
            if self.tenant.is_empty() {
                out.push("Azure TenantID cannot be left blank!".into());
            } else if matches!(
                self.tenant.to_lowercase().as_str(),
                "common" | "organizations" | "consumers"
            ) || !self
                .tenant
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.'))
            {
                // With a shared tenant anybody could present the address of somebody else.
                out.push("Azure TenantID must be the identifier of your own tenant".into());
            }
        }
        if p == "auth0" {
            if self.domain.is_empty() {
                out.push("Auth0 Domain cannot be left blank!".into());
            } else if reqwest::Url::parse(&self.base()).is_err()
                || self.domain.contains(['/', '@', '?', '#'])
            {
                out.push("Auth0 Domain must be a host name".into());
            }
        }
        if self.id.is_empty() {
            out.push(format!("{name} ClientID cannot be left blank!"));
        }
        if self.secret.is_empty() {
            out.push(format!("{name} Client Secret cannot be left blank!"));
        }
        out
    }

    /// Address of the Auth0 tenant; a server of this machine is reached without TLS.
    fn base(&self) -> String {
        let local = ["127.0.0.1", "localhost"]
            .iter()
            .any(|h| self.domain == *h || self.domain.starts_with(&format!("{h}:")));
        format!("{}://{}", if local { "http" } else { "https" }, self.domain)
    }

    /// `(authorization address, token address, scope)`
    fn endpoints(&self, p: &str) -> (String, String, &'static str) {
        match p {
            "azure" => {
                let b = format!(
                    "https://login.microsoftonline.com/{}/oauth2/v2.0",
                    self.tenant
                );
                (
                    format!("{b}/authorize"),
                    format!("{b}/token"),
                    "openid profile email User.Read",
                )
            }
            "google" => (
                "https://accounts.google.com/o/oauth2/v2/auth".into(),
                "https://oauth2.googleapis.com/token".into(),
                "openid profile email",
            ),
            "auth0" => {
                let b = self.base();
                (
                    format!("{b}/authorize"),
                    format!("{b}/oauth/token"),
                    "openid profile email",
                )
            }
            _ => (
                "https://github.com/login/oauth/authorize".into(),
                "https://github.com/login/oauth/access_token".into(),
                "user:email",
            ),
        }
    }

    /// Address of the person, only when the provider guarantees it.
    async fn email(&self, p: &str, token: &str) -> Result<String, String> {
        let url = match p {
            "azure" => "https://graph.microsoft.com/v1.0/me".to_string(),
            "google" => "https://openidconnect.googleapis.com/v1/userinfo".into(),
            "auth0" => format!("{}/userinfo", self.base()),
            _ => "https://api.github.com/user/emails".into(),
        };
        let r = client()?
            .get(url)
            .bearer_auth(token)
            .header("accept", "application/json")
            .send()
            .await
            .map_err(|e| e.without_url().to_string())?;
        if !r.status().is_success() {
            return Err(format!("the profile request answered {}", r.status()));
        }
        profile_email(p, &r.json().await.map_err(|e| e.to_string())?)
    }
}

fn profile_email(p: &str, v: &Value) -> Result<String, String> {
    let found = match p {
        "azure" => v["mail"].as_str().or(v["userPrincipalName"].as_str()),
        "github" => v.as_array().into_iter().flatten().find_map(|e| {
            (e["primary"] == true && e["verified"] == true)
                .then(|| e["email"].as_str())
                .flatten()
        }),
        _ => v["email"]
            .as_str()
            .filter(|_| v["email_verified"] == true || v["email_verified"] == "true"),
    };
    found
        .filter(|e| vibeflow_auth::is_valid_email(e))
        .map(str::to_lowercase)
        .ok_or_else(|| "the provider gives no verified e-mail address".into())
}

fn callback_url(s: &AppState, h: &HeaderMap, p: &str) -> String {
    format!("{}/api/v1/{p}/callback", public_url(s, h))
}

fn decrypt(s: &AppState, row: &Map<String, Value>) -> Value {
    vibeflow_crypto::decrypt_credential_data(str_col(row, "config"), &s.secrets.encryption_key)
        .map(Value::Object)
        .unwrap_or(Value::Null)
}

async fn enabled(s: &AppState, p: &str) -> Result<Config, ApiError> {
    let row =
        s.db.find_one(
            &schema::LOGIN_METHOD,
            &Query::new().eq("name", p).eq("status", "enable"),
        )
        .await?
        .ok_or_else(|| ApiError::not_found(format!("{} sign-in is not enabled", label(p))))?;
    Ok(Config::read(&decrypt(s, &row)))
}

// ------------------------------------------------------------------ settings

/// `GET /loginmethod/default`: names of the enabled providers, for the sign-in page.
pub async fn available(State(s): State<AppState>) -> ApiResult {
    let rows =
        s.db.find(
            &schema::LOGIN_METHOD,
            &Query::new().eq("status", "enable").order("name", false),
        )
        .await?;
    let names: Vec<&str> = rows
        .iter()
        .map(|r| str_col(r, "name"))
        .filter(|n| PROVIDERS.contains(n))
        .collect();
    Ok(Json(json!({"providers": names})))
}

async fn rows(s: &AppState, user: &User) -> Result<Vec<Map<String, Value>>, ApiError> {
    Ok(s.db
        .find(
            &schema::LOGIN_METHOD,
            &Query::new().eq("organizationId", user.0.active_organization_id.as_str()),
        )
        .await?)
}

pub async fn index(State(s): State<AppState>, user: User, h: HeaderMap) -> ApiResult {
    user.need(MANAGE)?;
    let providers: Vec<Value> = rows(&s, &user)
        .await?
        .iter()
        .map(|r| {
            let mut c = decrypt(&s, r);
            if let Some(o) = c.as_object_mut() {
                o.remove("clientSecret");
            }
            json!({"name": r["name"], "status": r["status"], "config": c})
        })
        .collect();
    let callbacks: Vec<Value> = PROVIDERS
        .iter()
        .map(|p| json!({"providerName": p, "callbackURL": callback_url(&s, &h, p)}))
        .collect();
    Ok(Json(
        json!({"providers": providers, "callbacks": callbacks}),
    ))
}

/// Configuration sent by the page; an untouched secret is read from the database.
fn merged(s: &AppState, stored: Option<&Map<String, Value>>, sent: &Value) -> Config {
    let mut c = Config::read(sent);
    if c.secret.is_empty() || c.secret == PLACEHOLDER {
        c.secret = stored
            .map(|r| Config::read(&decrypt(s, r)).secret)
            .unwrap_or_default();
    }
    c
}

fn provider_name(v: &Value) -> Result<&str, ApiError> {
    v["providerName"]
        .as_str()
        .filter(|p| PROVIDERS.contains(p))
        .ok_or_else(|| ApiError::bad_request("Invalid Login Method Name"))
}

pub async fn save(State(s): State<AppState>, user: User, Json(b): Json<Value>) -> ApiResult {
    user.need(MANAGE)?;
    let stored = rows(&s, &user).await?;
    let mut changes = vec![];
    let mut problems = vec![];
    for v in b["providers"].as_array().into_iter().flatten() {
        let p = provider_name(v)?;
        let status = v["status"]
            .as_str()
            .filter(|x| matches!(*x, "enable" | "disable"))
            .ok_or_else(|| ApiError::bad_request("Invalid Login Method Status"))?;
        let old = stored.iter().find(|r| str_col(r, "name") == p);
        let c = merged(&s, old, &v["config"]);
        if status == "enable" {
            problems.extend(c.problems(p));
        }
        let data = json!({"tenantID": c.tenant, "domain": c.domain, "clientID": c.id, "clientSecret": c.secret});
        changes.push((
            old.map(|r| str_col(r, "id").to_string()),
            obj([
                ("organizationId", json!(user.0.active_organization_id)),
                ("name", json!(p)),
                ("status", json!(status)),
                (
                    "config",
                    json!(vibeflow_crypto::encrypt_credential_data(
                        &data,
                        &s.secrets.encryption_key
                    )),
                ),
                ("updatedBy", json!(user.0.id)),
            ]),
        ));
    }
    if !problems.is_empty() {
        return Err(ApiError::bad_request(problems.join(" ")));
    }
    for (id, mut row) in changes {
        match id {
            Some(id) => {
                s.db.update(&schema::LOGIN_METHOD, &id, row).await?;
            }
            None => {
                row.insert("createdBy".into(), json!(user.0.id));
                s.db.insert(&schema::LOGIN_METHOD, row).await?;
            }
        }
    }
    Ok(Json(json!({"status": "OK"})))
}

/// `POST /loginmethod/test`: asks the provider whether it accepts the identifier and the secret.
pub async fn test(
    State(s): State<AppState>,
    user: User,
    h: HeaderMap,
    Json(b): Json<Value>,
) -> ApiResult {
    user.need(MANAGE)?;
    let p = provider_name(&b)?;
    let stored = rows(&s, &user).await?;
    let c = merged(
        &s,
        stored.iter().find(|r| str_col(r, "name") == p),
        &b["config"],
    );
    let problems = c.problems(p);
    if !problems.is_empty() {
        return Ok(Json(json!({"error": problems.join(" ")})));
    }
    let (_, url, _) = c.endpoints(p);
    let redirect = callback_url(&s, &h, p);
    let mut form = vec![
        ("client_id", c.id.as_str()),
        ("client_secret", c.secret.as_str()),
    ];
    if p == "azure" {
        form.extend([
            ("grant_type", "client_credentials"),
            ("scope", "https://graph.microsoft.com/.default"),
        ]);
    } else {
        // A wrong code is refused after the identifier and the secret have been accepted.
        form.extend([
            ("grant_type", "authorization_code"),
            ("code", "vibeflow-configuration-test"),
            ("redirect_uri", redirect.as_str()),
        ]);
    }
    let valid = match token_request(&url, &form).await {
        Ok(_) => Ok(()),
        Err(e) if e.starts_with("invalid_grant") || e.starts_with("bad_verification_code") => {
            Ok(())
        }
        Err(e) => Err(e),
    };
    Ok(Json(match valid {
        Ok(()) => json!({"message": "Configuration is valid"}),
        Err(e) if p == "azure" => {
            json!({"error": format!("Microsoft Configuration test failed. Please check your credentials and Tenant ID. ({e})")})
        }
        Err(e) => json!({"error": e}),
    }))
}

// ------------------------------------------------------------------ sign-in

/// `GET /<provider>/login`
pub async fn login(s: AppState, h: HeaderMap, p: &'static str) -> ApiResult<Response> {
    let c = enabled(&s, p).await?;
    let (url, _, scope) = c.endpoints(p);
    let redirect = callback_url(&s, &h, p);
    let (verifier, challenge) = pkce();
    let state = s
        .transient_put(
            json!({"kind": "sso", "provider": p, "verifier": verifier, "redirect": redirect}),
            Duration::from_secs(600),
        )
        .await?;
    let mut url = reqwest::Url::parse(&url).map_err(ApiError::internal)?;
    url.query_pairs_mut().extend_pairs([
        ("response_type", "code"),
        ("client_id", c.id.as_str()),
        ("redirect_uri", &redirect),
        ("scope", scope),
        ("state", &state),
        ("code_challenge", &challenge),
        ("code_challenge_method", "S256"),
    ]);
    // The answer is only accepted by the browser that started the sign-in.
    let mut headers = HeaderMap::new();
    set_cookie(&mut headers, &s, STATE_COOKIE, &state, 600);
    Ok((headers, Redirect::to(url.as_str())).into_response())
}

/// `GET /<provider>/callback`
pub async fn callback(
    s: AppState,
    h: HeaderMap,
    Params(q): Qs,
    p: &'static str,
) -> ApiResult<Response> {
    match accept(&s, &h, &q, p).await {
        Ok(user) => {
            let mut headers = open_session(&s, &user).await?;
            set_cookie(&mut headers, &s, STATE_COOKIE, "", 0);
            let token = s
                .transient_put(
                    json!({"kind": "sso-user", "user": user}),
                    Duration::from_secs(120),
                )
                .await?;
            Ok((
                headers,
                Redirect::to(&format!("/sso-success?token={token}")),
            )
                .into_response())
        }
        Err(e) => {
            tracing::warn!("{p} sign-in refused: {e}");
            let m = urlencoding::encode(&e).to_string();
            Ok(Redirect::to(&format!("/signin?error={m}")).into_response())
        }
    }
}

async fn accept(
    s: &AppState,
    h: &HeaderMap,
    q: &std::collections::HashMap<String, String>,
    p: &'static str,
) -> Result<LoggedInUser, String> {
    let get = |k: &str| q.get(k).map(String::as_str).unwrap_or("");
    let state = s
        .transient_take(get("state"))
        .await
        .filter(|v| v["kind"] == "sso" && v["provider"] == p)
        .filter(|_| cookie(h, STATE_COOKIE).as_deref() == Some(get("state")))
        .ok_or("This sign-in has expired. Try again.")?;
    if get("code").is_empty() {
        return Err(match get("error_description") {
            "" => format!("{} refused the sign-in", label(p)),
            d => d.to_string(),
        });
    }
    let c = enabled(s, p).await.map_err(|e| e.message)?;
    let (_, url, _) = c.endpoints(p);
    let tokens = token_request(
        &url,
        &[
            ("grant_type", "authorization_code"),
            ("code", get("code")),
            ("client_id", &c.id),
            ("client_secret", &c.secret),
            ("redirect_uri", state["redirect"].as_str().unwrap_or("")),
            ("code_verifier", state["verifier"].as_str().unwrap_or("")),
        ],
    )
    .await?;
    let email = c
        .email(p, str_col(&tokens, "access_token"))
        .await
        .map_err(|e| format!("{}: {e}", label(p)))?;
    let user =
        s.db.find_one(&schema::USER, &Query::new().eq("email", email.as_str()))
            .await
            .map_err(|e| e.to_string())?;
    let refuse = |code: i64, m: &'static str| {
        let email = email.clone();
        async move {
            log_activity(s, &email, code, p, m).await;
            Err::<LoggedInUser, _>(m.to_string())
        }
    };
    let Some(user) = user else {
        return refuse(activity::UNKNOWN_USER, "User Not Found").await;
    };
    let id = str_col(&user, "id");
    match str_col(&user, "status") {
        "active" => {}
        "invited" => {
            // The link of the invitation ends here: it could still choose a password.
            let c = obj([
                ("status", json!("active")),
                ("tempToken", Value::Null),
                ("tokenExpiry", Value::Null),
            ]);
            s.db.update(&schema::USER, id, c)
                .await
                .map_err(|e| e.to_string())?;
        }
        _ => return refuse(activity::USER_DISABLED, "User is not active").await,
    }
    let u = match load_user(s, id, None).await {
        Ok(u) => u,
        Err(_) => return refuse(activity::NO_ASSIGNED_WORKSPACE, "No assigned workspace").await,
    };
    crate::auth::entered(s, &u).await.map_err(|e| e.message)?;
    log_activity(s, &email, activity::LOGIN_SUCCESS, p, "Login Success").await;
    Ok(u)
}

/// `GET /auth/sso-success?token=`: gives the profile once, to the browser that signed in.
pub async fn success(State(s): State<AppState>, Params(q): Qs) -> ApiResult {
    s.transient_take(q.get("token").map(String::as_str).unwrap_or(""))
        .await
        .filter(|v| v["kind"] == "sso-user")
        .map(|v| Json(v["user"].clone()))
        .ok_or_else(ApiError::unauthorized)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_verified_addresses() {
        assert_eq!(
            profile_email(
                "google",
                &json!({"email": "A@x.org", "email_verified": true})
            )
            .unwrap(),
            "a@x.org"
        );
        assert!(profile_email("auth0", &json!({"email": "a@x.org"})).is_err());
        let g = json!([{"email": "old@x.org", "primary": false, "verified": true}, {"email": "a@x.org", "primary": true, "verified": true}]);
        assert_eq!(profile_email("github", &g).unwrap(), "a@x.org");
        assert_eq!(
            profile_email(
                "azure",
                &json!({"mail": null, "userPrincipalName": "a@x.org"})
            )
            .unwrap(),
            "a@x.org"
        );
    }

    #[test]
    fn shared_tenants_and_bad_domains_are_refused() {
        let mut c = Config {
            tenant: "common".into(),
            domain: "x.eu.auth0.com".into(),
            id: "i".into(),
            secret: "s".into(),
        };
        assert_eq!(c.problems("azure").len(), 1);
        assert!(c.problems("auth0").is_empty());
        assert_eq!(c.endpoints("auth0").0, "https://x.eu.auth0.com/authorize");
        c.domain = "x.auth0.com@evil.org".into();
        assert_eq!(c.problems("auth0").len(), 1);
        assert_eq!(Config::default().problems("github").len(), 2);
    }
}
