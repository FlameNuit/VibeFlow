//! Authentication gateway (`API_REST.md` §3) and account routes (`AUTHENTIFICATION_AUTORISATION.md`).

use crate::error::{ApiError, ApiResult};
use crate::state::{AppState, obj};
use axum::Json;
use axum::extract::{FromRequestParts, Path, Request, State};
use axum::http::header::{AUTHORIZATION, COOKIE, HOST, ORIGIN, SET_COOKIE};
use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderValue, Method};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use serde_json::{Map, Value, json};
use std::time::{Duration, Instant};
use vibeflow_auth::{
    AssignedWorkspace, LoggedInUser, REFRESH_COOKIE, ROLE_MEMBER, ROLE_OWNER,
    ROLE_PERSONAL_WORKSPACE, SESSION_COOKIE, TOKEN_COOKIE, TokenError, activity,
};
use vibeflow_config::DeploymentMode;
use vibeflow_db::{Query, json_col, schema, str_col};

/// Public prefixes (`WHITELIST_URLS`), restricted to the routes that exist in this build.
const WHITELIST: &[&str] = &[
    "/api/v1/chatflows/apikey/",
    "/api/v1/verify/apikey/",
    "/api/v1/node-icon/",
    "/api/v1/components-credentials-icon/",
    "/api/v1/user/test",
    "/api/v1/public-chatflows",
    "/api/v1/public-chatbotConfig",
    "/api/v1/public-executions",
    "/api/v1/prediction/",
    "/api/v1/webhook/",
    "/api/v1/mcp/",
    "/api/v1/chatmessage/abort",
    "/api/v1/chatflows-streaming",
    "/api/v1/chatflows-uploads",
    "/api/v1/text-to-speech/generate",
    "/api/v1/text-to-speech/abort",
    "/api/v1/feedback",
    "/api/v1/leads",
    "/api/v1/ping",
    "/api/v1/version",
    "/api/v1/settings",
    "/api/v1/auth/resolve",
    "/api/v1/auth/login",
    "/api/v1/auth/refreshToken",
    "/api/v1/account/logout",
    "/api/v1/account/register",
    "/api/v1/account/verify",
    "/api/v1/account/resend-verification",
    "/api/v1/account/forgot-password",
    "/api/v1/account/reset-password",
    "/api/v1/account/confirm-email-change",
    "/api/v1/auth/sso-success",
    "/api/v1/loginmethod/default",
    "/api/v1/azure/",
    "/api/v1/google/",
    "/api/v1/auth0/",
    "/api/v1/github/",
    "/api/v1/oauth2-credential/callback",
    "/api/v1/get-upload-file",
    "/api/v1/attachments/",
    "/api/v1/openai-assistants-file/download",
];

/// Routes that an API key can never reach.
const API_KEY_BLACKLIST: &[&str] = &[
    "/api/v1/account/",
    "/api/v1/workspace",
    "/api/v1/user",
    "/api/v1/role",
    "/api/v1/organization",
    "/api/v1/loginmethod",
    "/api/v1/files",
    "/api/v1/nvidia-nim",
];

/// The authenticated caller.
#[derive(Clone)]
pub struct User(pub LoggedInUser);

impl User {
    /// Requires at least one of the permissions of the comma-separated list.
    pub fn need(&self, csv: &str) -> Result<(), ApiError> {
        if self.0.has_permission(csv) {
            Ok(())
        } else {
            Err(ApiError::forbidden())
        }
    }
    pub fn ws(&self) -> &str {
        &self.0.active_workspace_id
    }
}

impl<S: Send + Sync> FromRequestParts<S> for User {
    type Rejection = ApiError;
    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, ApiError> {
        parts
            .extensions
            .get::<User>()
            .cloned()
            .ok_or_else(ApiError::unauthorized)
    }
}

/// The caller when a public route is called with a valid session.
pub struct MaybeUser(pub Option<User>);

impl FromRequestParts<AppState> for MaybeUser {
    type Rejection = std::convert::Infallible;
    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        if is_internal(&parts.headers) {
            return Ok(MaybeUser(session_user(state, &parts.headers).await.ok()));
        }
        Ok(MaybeUser(None))
    }
}

fn is_internal(h: &HeaderMap) -> bool {
    h.get("x-request-from").is_some_and(|v| v == "internal")
}

/// File of a ChatBot message or of its workspace. Pictures and links cannot send the header of the interface: the session
/// is enough to read, and the route only gives a file to its owner.
fn is_attachment(method: &Method, path: &str) -> bool {
    method == Method::GET
        && path
            .strip_prefix("/api/v1/chatbot/sessions/")
            .and_then(|p| p.split_once('/'))
            .is_some_and(|(_, rest)| {
                rest.starts_with("attachments/") || matches!(rest, "files/page" | "files/raw")
            })
}

pub fn cookie(h: &HeaderMap, name: &str) -> Option<String> {
    h.get_all(COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .find_map(|p| {
            let (k, v) = p.trim().split_once('=')?;
            (k == name).then(|| v.to_string())
        })
}

pub fn bearer(h: &HeaderMap) -> Option<&str> {
    h.get(AUTHORIZATION)?
        .to_str()
        .ok()?
        .strip_prefix("Bearer ")
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn host_name(host: &str) -> &str {
    if let Some(rest) = host.strip_prefix('[') {
        return rest.split(']').next().unwrap_or(rest);
    }
    host.rsplit_once(':').map(|(h, _)| h).unwrap_or(host)
}

fn authority(url: &str) -> &str {
    url.split_once("://")
        .map(|(_, r)| r)
        .unwrap_or(url)
        .split('/')
        .next()
        .unwrap_or("")
}

/// In local mode only loopback hosts are served: a web page that rebinds its own DNS name
/// to 127.0.0.1 cannot reach the API.
fn host_allowed(state: &AppState, h: &HeaderMap) -> bool {
    if state.cfg.deployment_mode != DeploymentMode::Local {
        return true;
    }
    let Some(host) = h.get(HOST).and_then(|v| v.to_str().ok()) else {
        return true;
    };
    matches!(host_name(host), "localhost" | "127.0.0.1" | "::1")
        || state
            .cfg
            .app_url
            .as_deref()
            .is_some_and(|u| authority(u) == host)
}

/// Whether the request comes from a page of this server.
pub fn own_page(state: &AppState, h: &HeaderMap, origin: &str) -> bool {
    let same = h
        .get(HOST)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|host| authority(origin) == host);
    same || state
        .cfg
        .app_url
        .as_deref()
        .is_some_and(|u| u.trim_end_matches('/') == origin)
}

/// Session routes only accept same-origin requests or explicitly listed origins (`*` is ignored).
fn session_origin_allowed(state: &AppState, h: &HeaderMap) -> bool {
    let Some(origin) = h.get(ORIGIN).and_then(|v| v.to_str().ok()) else {
        return true;
    };
    own_page(state, h, origin)
        || state
            .cfg
            .cors_origins
            .iter()
            .any(|o| o != "*" && o == origin)
}

pub async fn gateway(State(state): State<AppState>, mut req: Request, next: Next) -> Response {
    if !host_allowed(&state, req.headers()) {
        return ApiError::new(
            403,
            "Host not allowed. Set APP_URL to the public address of this server.",
        )
        .into_response();
    }
    let path = req.uri().path().to_string();
    if !path.to_ascii_lowercase().contains("/api/v1") {
        return next.run(req).await;
    }
    if !path.starts_with("/api/v1") {
        return ApiError::unauthorized().into_response();
    }
    let session_route = [
        "/api/v1/auth/login",
        "/api/v1/auth/refreshToken",
        "/api/v1/account/",
    ]
    .iter()
    .any(|p| path.starts_with(p));
    if session_route && !session_origin_allowed(&state, req.headers()) {
        return ApiError::forbidden().into_response();
    }
    if WHITELIST.iter().any(|w| path.starts_with(w)) {
        return next.run(req).await;
    }
    let user = if is_internal(req.headers()) || is_attachment(req.method(), &path) {
        session_user(&state, req.headers()).await
    } else if API_KEY_BLACKLIST.iter().any(|b| path.starts_with(b)) {
        Err(ApiError::unauthorized())
    } else {
        match bearer(req.headers()) {
            Some(key) => api_key_user(&state, key).await,
            None => Err(ApiError::unauthorized()),
        }
    };
    match user {
        Ok(u) => {
            req.extensions_mut().insert(u);
            next.run(req).await
        }
        Err(e) => e.into_response(),
    }
}

/// JWT in the `token` cookie plus a server session of the same user.
async fn session_user(state: &AppState, h: &HeaderMap) -> Result<User, ApiError> {
    let invalid = || ApiError::with_body(401, json!({"message": "Invalid or Missing token"}));
    let token = cookie(h, TOKEN_COOKIE).ok_or_else(|| {
        // The browser drops the access cookie at its expiry: the refresh cookie still allows a retry.
        if cookie(h, REFRESH_COOKIE).is_some() {
            ApiError::with_body(401, json!({"message": "Token Expired", "retry": true}))
        } else {
            invalid()
        }
    })?;
    let (_, uid, ws) = state.tokens.verify_access(&token).map_err(|e| match e {
        TokenError::Expired if cookie(h, REFRESH_COOKIE).is_some() => {
            ApiError::with_body(401, json!({"message": "Token Expired", "retry": true}))
        }
        _ => invalid(),
    })?;
    if session_owner(state, h).await?.as_deref() != Some(uid.as_str()) {
        return Err(invalid());
    }
    // A membership that was withdrawn, or an account that was disabled, ends the session.
    load_user(state, &uid, Some(&ws))
        .await
        .map(User)
        .map_err(|e| if e.status == 403 { invalid() } else { e })
}

/// User id of the server session, when it exists and has not expired.
pub async fn session_owner(state: &AppState, h: &HeaderMap) -> Result<Option<String>, ApiError> {
    let Some(sid) = cookie(h, SESSION_COOKIE) else {
        return Ok(None);
    };
    let row = state.db.get(&schema::LOGIN_SESSIONS, &sid).await?;
    Ok(row
        .filter(|r| {
            r.get("expire").and_then(Value::as_i64).unwrap_or(0)
                > chrono::Utc::now().timestamp_millis()
        })
        .and_then(|r| json_col(&r, "sess"))
        .and_then(|s| s["userId"].as_str().map(str::to_string)))
}

pub async fn find_api_key(
    state: &AppState,
    key: &str,
) -> Result<Option<Map<String, Value>>, ApiError> {
    let Some(row) = state
        .db
        .find_one(&schema::APIKEY, &Query::new().eq("apiKey", key))
        .await?
    else {
        return Ok(None);
    };
    let (stored, presented) = (str_col(&row, "apiSecret").to_string(), key.to_string());
    let ok =
        tokio::task::spawn_blocking(move || vibeflow_crypto::verify_api_key(&stored, &presented))
            .await
            .map_err(ApiError::internal)?;
    Ok(ok.then_some(row))
}

async fn api_key_user(state: &AppState, key: &str) -> Result<User, ApiError> {
    let row = find_api_key(state, key)
        .await?
        .ok_or_else(ApiError::unauthorized)?;
    let ws = state
        .db
        .get(&schema::WORKSPACE, str_col(&row, "workspaceId"))
        .await?
        .ok_or_else(ApiError::unauthorized)?;
    let permissions = json_col(&row, "permissions")
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default();
    Ok(User(LoggedInUser {
        id: format!("apikey:{}", str_col(&row, "id")),
        name: str_col(&row, "keyName").into(),
        active_organization_id: str_col(&ws, "organizationId").into(),
        active_workspace_id: str_col(&ws, "id").into(),
        active_workspace: str_col(&ws, "name").into(),
        permissions,
        is_api_key_validated: true,
        ..Default::default()
    }))
}

/// Permissions that a role really gives.
pub fn role_permissions(role: &Map<String, Value>) -> Vec<String> {
    let mut l: Vec<String> = json_col(role, "permissions")
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default();
    if matches!(str_col(role, "name"), ROLE_MEMBER | ROLE_PERSONAL_WORKSPACE) {
        l.retain(|p| !vibeflow_core::permissions::is_administrative(p));
    }
    l
}

/// Builds the principal from the database: role or membership changes apply immediately.
pub async fn load_user(
    state: &AppState,
    user_id: &str,
    workspace_id: Option<&str>,
) -> Result<LoggedInUser, ApiError> {
    let db = &state.db;
    let user = db
        .get(&schema::USER, user_id)
        .await?
        .filter(|u| str_col(u, "status") == "active")
        .ok_or_else(ApiError::unauthorized)?;
    let mut memberships = db
        .find(&schema::WORKSPACE_USER, &Query::new().eq("userId", user_id))
        .await?;
    // Without a wanted workspace, the last one that was used.
    memberships.sort_by(|a, b| str_col(b, "lastLogin").cmp(str_col(a, "lastLogin")));
    let organizations = db
        .find(
            &schema::ORGANIZATION_USER,
            &Query::new().eq("userId", user_id),
        )
        .await?;
    let disabled = |org: &str| {
        organizations
            .iter()
            .any(|o| str_col(o, "organizationId") == org && str_col(o, "status") == "disable")
    };
    let mut assigned = vec![];
    let mut active: Option<(AssignedWorkspace, Map<String, Value>)> = None;
    for m in memberships
        .iter()
        .filter(|m| str_col(m, "status") != "disable")
    {
        let (Some(ws), Some(role)) = (
            db.get(&schema::WORKSPACE, str_col(m, "workspaceId"))
                .await?,
            db.get(&schema::ROLE, str_col(m, "roleId")).await?,
        ) else {
            continue;
        };
        if disabled(str_col(&ws, "organizationId")) {
            continue;
        }
        let a = AssignedWorkspace {
            id: str_col(&ws, "id").into(),
            name: str_col(&ws, "name").into(),
            role: str_col(&role, "name").into(),
            organization_id: str_col(&ws, "organizationId").into(),
        };
        if workspace_id.map_or(active.is_none(), |w| w == a.id) {
            active = Some((a.clone(), role));
        }
        assigned.push(a);
    }
    let (ws, role) = active.ok_or_else(|| ApiError::new(403, "No assigned workspace"))?;
    let org_user = organizations
        .iter()
        .find(|o| str_col(o, "organizationId") == ws.organization_id);
    let is_admin = match org_user {
        Some(o) => db
            .get(&schema::ROLE, str_col(o, "roleId"))
            .await?
            .is_some_and(|r| str_col(&r, "name") == ROLE_OWNER),
        None => false,
    };
    Ok(LoggedInUser {
        id: user_id.into(),
        email: str_col(&user, "email").into(),
        name: str_col(&user, "name").into(),
        role_id: str_col(&role, "id").into(),
        active_organization_id: ws.organization_id.clone(),
        is_organization_admin: is_admin,
        active_workspace_id: ws.id.clone(),
        active_workspace: ws.name.clone(),
        assigned_workspaces: assigned,
        permissions: role_permissions(&role),
        status: Some("active".into()),
        ..Default::default()
    })
}

// ------------------------------------------------------------------ cookies

pub fn set_cookie(h: &mut HeaderMap, state: &AppState, name: &str, value: &str, max_age_s: i64) {
    let secure = if state.cfg.secure_cookies {
        "; Secure"
    } else {
        ""
    };
    if let Ok(v) = HeaderValue::from_str(&format!(
        "{name}={value}; Path=/; HttpOnly; SameSite=Lax; Max-Age={max_age_s}{secure}"
    )) {
        h.append(SET_COOKIE, v);
    }
}

/// Access and refresh cookies for the active workspace of the user.
pub fn access_cookies(state: &AppState, u: &LoggedInUser) -> HeaderMap {
    let (t, mut h) = (&state.tokens, HeaderMap::new());
    let access = t.access_token(&u.id, &u.email, &u.active_workspace_id);
    let refresh = t.refresh_token(&u.id, &u.email, &u.active_workspace_id);
    set_cookie(&mut h, state, TOKEN_COOKIE, &access, t.access_minutes * 60);
    set_cookie(
        &mut h,
        state,
        REFRESH_COOKIE,
        &refresh,
        t.refresh_minutes * 60,
    );
    h
}

/// Notes that somebody entered the active workspace: the invitation is accepted.
pub async fn entered(s: &AppState, u: &LoggedInUser) -> Result<(), ApiError> {
    s.db.update_where(
        &schema::WORKSPACE_USER,
        &Query::new()
            .eq("userId", u.id.as_str())
            .eq("workspaceId", u.active_workspace_id.as_str()),
        obj([
            ("lastLogin", json!(vibeflow_db::now_db())),
            ("status", json!("active")),
        ]),
    )
    .await?;
    s.db.update_where(
        &schema::ORGANIZATION_USER,
        &Query::new()
            .eq("userId", u.id.as_str())
            .eq("organizationId", u.active_organization_id.as_str())
            .eq("status", "invited"),
        obj([("status", json!("active"))]),
    )
    .await?;
    Ok(())
}

pub async fn open_session(state: &AppState, u: &LoggedInUser) -> Result<HeaderMap, ApiError> {
    let sid = vibeflow_crypto::random_token(48);
    let refresh_s = state.tokens.refresh_minutes * 60;
    let now = chrono::Utc::now().timestamp_millis();
    // Expired sessions are purged at each login.
    state
        .db
        .delete_where(
            &schema::LOGIN_SESSIONS,
            &Query::new().cond(vibeflow_db::Cond::Lte("expire", json!(now))),
        )
        .await?;
    state
        .db
        .insert(
            &schema::LOGIN_SESSIONS,
            obj([
                ("sid", json!(sid)),
                ("sess", json!({"userId": u.id})),
                ("expire", json!(now + refresh_s * 1000)),
            ]),
        )
        .await?;
    let mut h = access_cookies(state, u);
    set_cookie(&mut h, state, SESSION_COOKIE, &sid, refresh_s);
    Ok(h)
}

// ------------------------------------------------------------------ handlers

async fn has_account(state: &AppState) -> Result<bool, ApiError> {
    Ok(state
        .db
        .count(&schema::WORKSPACE_USER, &Query::new())
        .await?
        > 0)
}

pub async fn resolve(State(s): State<AppState>) -> ApiResult {
    let url = if has_account(&s).await? {
        "/signin"
    } else {
        "/organization-setup"
    };
    Ok(Json(json!({"redirectUrl": url})))
}

/// First account: creates the organization, its roles, the default workspace and the owner.
pub async fn register(State(s): State<AppState>, Json(body): Json<Value>) -> ApiResult<Response> {
    if !crate::account::field(&body, "tempToken").is_empty() {
        return crate::team::accept(&s, &body).await;
    }
    let _guard = s.exclusive("accounts").await?;
    if has_account(&s).await? {
        return Err(ApiError::bad_request(
            "Registration is closed: an organization already exists",
        ));
    }
    let u = body.get("user").unwrap_or(&body);
    let get = |k: &str| {
        u.get(k)
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string()
    };
    let (name, email) = (get("name"), get("email").to_lowercase());
    let password = u
        .get("credential")
        .or(u.get("password"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    if name.is_empty() {
        return Err(ApiError::bad_request("Name is required"));
    }
    if !vibeflow_auth::is_valid_email(&email) {
        return Err(ApiError::bad_request("Invalid email address"));
    }
    vibeflow_auth::validate_password(&password).map_err(ApiError::bad_request)?;
    let rounds = s.cfg.password_salt_hash_rounds;
    let hash =
        tokio::task::spawn_blocking(move || vibeflow_crypto::hash_password(&password, rounds))
            .await
            .map_err(ApiError::internal)?
            .map_err(ApiError::internal)?;

    let db = &s.db;
    // Leftovers of a registration interrupted before the membership was written.
    db.delete_where(&schema::USER, &Query::new().eq("email", email.as_str()))
        .await?;
    let uid = vibeflow_core::new_id();
    let by = || [("createdBy", json!(uid)), ("updatedBy", json!(uid))];
    let with_author = |mut m: Map<String, Value>| {
        m.extend(obj(by()));
        m
    };
    db.insert(
        &schema::USER,
        with_author(obj([
            ("id", json!(uid)),
            ("name", json!(name)),
            ("email", json!(email)),
            ("credential", json!(hash)),
            ("status", json!("active")),
        ])),
    )
    .await?;
    let org_name = body
        .pointer("/organization/name")
        .and_then(Value::as_str)
        .filter(|n| !n.trim().is_empty())
        .unwrap_or("Default Organization");
    let org = db
        .insert(
            &schema::ORGANIZATION,
            with_author(obj([("name", json!(org_name))])),
        )
        .await?;
    let org_id = str_col(&org, "id").to_string();
    let all = vibeflow_core::permissions::all_keys();
    let member: Vec<&str> = all
        .iter()
        .copied()
        .filter(|p| p.ends_with(":view") && !vibeflow_core::permissions::is_administrative(p))
        .collect();
    let mut owner_role = String::new();
    for (role, description, permissions) in [
        (
            ROLE_OWNER,
            "Has full control over the organization.",
            json!(all),
        ),
        (
            ROLE_MEMBER,
            "Has limited control over the organization.",
            json!(member),
        ),
        (
            ROLE_PERSONAL_WORKSPACE,
            "Has full control over the personal workspace",
            json!(all),
        ),
    ] {
        let r = db
            .insert(
                &schema::ROLE,
                with_author(obj([
                    ("organizationId", json!(org_id)),
                    ("name", json!(role)),
                    ("description", json!(description)),
                    ("permissions", permissions),
                ])),
            )
            .await?;
        if role == ROLE_OWNER {
            owner_role = str_col(&r, "id").into();
        }
    }
    db.insert(
        &schema::ORGANIZATION_USER,
        with_author(obj([
            ("organizationId", json!(org_id)),
            ("userId", json!(uid)),
            ("roleId", json!(owner_role)),
            ("status", json!("active")),
        ])),
    )
    .await?;
    let ws = db
        .insert(
            &schema::WORKSPACE,
            with_author(obj([
                ("name", json!("Default Workspace")),
                ("organizationId", json!(org_id)),
            ])),
        )
        .await?;
    let ws_id = str_col(&ws, "id").to_string();
    crate::marketplace::seed_default_flow(&s, &ws_id).await?;
    if let Err(e) = crate::skills::restore_native(&s, &ws_id).await {
        tracing::warn!("native skills not installed: {e}");
    }
    db.insert(
        &schema::WORKSPACE_USER,
        with_author(obj([
            ("workspaceId", json!(ws_id)),
            ("userId", json!(uid)),
            ("roleId", json!(owner_role)),
            ("status", json!("active")),
            ("lastLogin", json!(vibeflow_db::now_db())),
        ])),
    )
    .await?;

    let user = load_user(&s, &uid, None).await?;
    let headers = open_session(&s, &user).await?;
    Ok((axum::http::StatusCode::CREATED, headers, Json(json!(user))).into_response())
}

const PASSWORD_MODE: &str = "Email/Password";
const MAX_FAILURES: u32 = 10;
const FAILURE_WINDOW: Duration = Duration::from_secs(15 * 60);

fn failures(email: &str) -> String {
    let hash = vibeflow_crypto::sha256_hex(email.as_bytes());
    format!("failures:{hash}")
}

/// Counts a failure, or any other limited attempt.
pub async fn add_failure(s: &AppState, email: &str) {
    if let Some(q) = &s.queue {
        match q.hit(&failures(email), FAILURE_WINDOW).await {
            Ok(_) => return,
            Err(e) => tracing::warn!("attempt not shared: {e}"),
        }
    }
    let mut m = s.login_failures.lock().unwrap_or_else(|p| p.into_inner());
    let e = m.entry(email.into()).or_insert((0, Instant::now()));
    *e = (e.0 + 1, Instant::now());
}

pub async fn clear_failures(s: &AppState, email: &str) {
    if let Some(q) = &s.queue
        && let Err(e) = q.forget(&failures(email)).await
    {
        tracing::warn!("attempts not cleared: {e}");
    }
    s.login_failures
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .remove(email);
}

pub async fn too_many_failures(s: &AppState, email: &str) -> bool {
    if let Some(q) = &s.queue {
        match q.count(&failures(email)).await {
            Ok(n) => return n >= u64::from(MAX_FAILURES),
            Err(e) => tracing::warn!("attempts not read: {e}"),
        }
    }
    let mut m = s.login_failures.lock().unwrap_or_else(|p| p.into_inner());
    m.retain(|_, (_, t)| t.elapsed() < FAILURE_WINDOW);
    m.get(email).is_some_and(|(n, _)| *n >= MAX_FAILURES)
}

pub async fn log_activity(s: &AppState, email: &str, code: i64, mode: &str, message: &str) {
    let row = obj([
        ("username", json!(email)),
        ("activityCode", json!(code)),
        ("loginMode", json!(mode)),
        ("message", json!(message)),
    ]);
    if let Err(e) = s.db.insert(&schema::LOGIN_ACTIVITY, row).await {
        tracing::warn!("login activity not recorded: {e}");
    }
}

pub async fn login(State(s): State<AppState>, Json(body): Json<Value>) -> ApiResult<Response> {
    let email = body["email"].as_str().unwrap_or("").trim().to_lowercase();
    let password = body["password"].as_str().unwrap_or("").to_string();
    if too_many_failures(&s, &email).await {
        return Err(ApiError::new(
            429,
            "Too many failed sign-in attempts. Try again in 15 minutes.",
        ));
    }
    let user =
        s.db.find_one(&schema::USER, &Query::new().eq("email", email.as_str()))
            .await?;
    // An unknown address costs the same time as a wrong password.
    let hash = user
        .as_ref()
        .map(|u| str_col(u, "credential").to_string())
        .unwrap_or_default();
    let rounds = s.cfg.password_salt_hash_rounds;
    let ok = tokio::task::spawn_blocking(move || {
        if hash.is_empty() {
            let _ = vibeflow_crypto::hash_password(&password, rounds);
            return false;
        }
        vibeflow_crypto::verify_password(&password, &hash)
    })
    .await
    .map_err(ApiError::internal)?;
    let Some(user) = user.filter(|_| ok) else {
        add_failure(&s, &email).await;
        log_activity(
            &s,
            &email,
            activity::INCORRECT_CREDENTIAL,
            PASSWORD_MODE,
            "Incorrect Email or Password",
        )
        .await;
        return Err(ApiError::new(401, "Incorrect Email or Password"));
    };
    if str_col(&user, "status") == "unverified" {
        let m = "User Email Unverified";
        log_activity(&s, &email, activity::REGISTRATION_PENDING, PASSWORD_MODE, m).await;
        return Err(ApiError::new(401, m));
    }
    if str_col(&user, "status") != "active" {
        log_activity(
            &s,
            &email,
            activity::USER_DISABLED,
            PASSWORD_MODE,
            "User is not active",
        )
        .await;
        return Err(ApiError::new(401, "Incorrect Email or Password"));
    }
    clear_failures(&s, &email).await;
    let u = match load_user(&s, str_col(&user, "id"), None).await {
        Ok(u) => u,
        // Removed from every workspace, or disabled by an administrator.
        Err(e) if e.status == 403 => {
            let code = activity::NO_ASSIGNED_WORKSPACE;
            log_activity(&s, &email, code, PASSWORD_MODE, &e.message).await;
            return Err(ApiError::new(401, e.message));
        }
        Err(e) => return Err(e),
    };
    entered(&s, &u).await?;
    log_activity(
        &s,
        &email,
        activity::LOGIN_SUCCESS,
        PASSWORD_MODE,
        "Login Success",
    )
    .await;
    let headers = open_session(&s, &u).await?;
    Ok((headers, Json(json!(u))).into_response())
}

pub async fn refresh(State(s): State<AppState>, h: HeaderMap) -> ApiResult<Response> {
    let expired = || ApiError::with_body(401, json!({"message": "Refresh Token Expired"}));
    let token = cookie(&h, REFRESH_COOKIE).ok_or_else(expired)?;
    let (_, uid, ws) = s.tokens.verify_refresh(&token).map_err(|_| expired())?;
    if session_owner(&s, &h).await?.as_deref() != Some(uid.as_str()) {
        return Err(expired());
    }
    let u = match load_user(&s, &uid, Some(&ws)).await {
        Err(e) if e.status == 403 => return Err(expired()),
        r => r?,
    };
    let mut headers = HeaderMap::new();
    set_cookie(
        &mut headers,
        &s,
        TOKEN_COOKIE,
        &s.tokens
            .access_token(&u.id, &u.email, &u.active_workspace_id),
        s.tokens.access_minutes * 60,
    );
    Ok((headers, Json(json!(u))).into_response())
}

pub async fn logout(State(s): State<AppState>, h: HeaderMap) -> ApiResult<Response> {
    if let Some(sid) = cookie(&h, SESSION_COOKIE) {
        if let Some(uid) = session_owner(&s, &h).await?
            && let Some(u) = s.db.get(&schema::USER, &uid).await?
        {
            log_activity(
                &s,
                str_col(&u, "email"),
                activity::LOGOUT_SUCCESS,
                PASSWORD_MODE,
                "Logout Success",
            )
            .await;
        }
        s.db.delete(&schema::LOGIN_SESSIONS, &sid).await?;
    }
    let mut headers = HeaderMap::new();
    for c in [TOKEN_COOKIE, REFRESH_COOKIE, SESSION_COOKIE] {
        set_cookie(&mut headers, &s, c, "", 0);
    }
    Ok((
        headers,
        Json(json!({"message": "logged_out", "redirectTo": "/signin"})),
    )
        .into_response())
}

pub async fn me(user: User) -> Json<Value> {
    Json(json!(user.0))
}

/// Updates the caller's own name, address and password.
pub async fn update_me(
    State(s): State<AppState>,
    user: User,
    h: HeaderMap,
    Json(body): Json<Value>,
) -> ApiResult {
    let row =
        s.db.get(&schema::USER, &user.0.id)
            .await?
            .ok_or_else(ApiError::unauthorized)?;
    let mut changes = Map::new();
    if let Some(n) = body["name"]
        .as_str()
        .map(str::trim)
        .filter(|n| !n.is_empty())
    {
        changes.insert("name".into(), json!(n));
    }
    if let Some(new) = body["newPassword"].as_str().filter(|p| !p.is_empty()) {
        vibeflow_auth::validate_password(new).map_err(ApiError::bad_request)?;
        let (old, hash, new, rounds) = (
            body["oldPassword"].as_str().unwrap_or("").to_string(),
            str_col(&row, "credential").to_string(),
            new.to_string(),
            s.cfg.password_salt_hash_rounds,
        );
        let hashed = tokio::task::spawn_blocking(move || {
            vibeflow_crypto::verify_password(&old, &hash)
                .then(|| vibeflow_crypto::hash_password(&new, rounds))
        })
        .await
        .map_err(ApiError::internal)?;
        let hashed = hashed
            .ok_or_else(|| ApiError::bad_request("Old password is incorrect"))?
            .map_err(ApiError::internal)?;
        changes.insert("credential".into(), json!(hashed));
        // The other sessions of the account are closed.
        let current = cookie(&h, SESSION_COOKIE).unwrap_or_default();
        close_sessions(&s.db, &user.0.id, Some(&current)).await?;
    }
    if !changes.is_empty() {
        s.db.update(&schema::USER, &user.0.id, changes).await?;
    }
    let new_email = body["email"]
        .as_str()
        .map(|e| e.trim().to_lowercase())
        .filter(|e| *e != str_col(&row, "email").to_lowercase());
    let pending = match &new_email {
        Some(e) => crate::account::change_email(&s, &row, e).await?,
        None => false,
    };
    let mut out = json!(load_user(&s, &user.0.id, Some(user.ws())).await?);
    if pending {
        out["emailChangePending"] = json!(true);
        out["pendingEmail"] = json!(new_email);
    }
    Ok(Json(out))
}

/// Closes the sessions of an account, except `keep`.
pub async fn close_sessions(
    db: &vibeflow_db::Db,
    user_id: &str,
    keep: Option<&str>,
) -> Result<(), ApiError> {
    for r in db.find(&schema::LOGIN_SESSIONS, &Query::new()).await? {
        if keep != Some(str_col(&r, "sid"))
            && json_col(&r, "sess").is_some_and(|v| v["userId"] == user_id)
        {
            db.delete(&schema::LOGIN_SESSIONS, str_col(&r, "sid"))
                .await?;
        }
    }
    Ok(())
}

/// Changes a password and closes the sessions of the account (command line).
pub async fn set_password(
    db: &vibeflow_db::Db,
    user_id: &str,
    password: &str,
    rounds: u32,
) -> Result<(), ApiError> {
    vibeflow_auth::validate_password(password).map_err(ApiError::bad_request)?;
    let hash = vibeflow_crypto::hash_password(password, rounds).map_err(ApiError::internal)?;
    db.update(&schema::USER, user_id, obj([("credential", json!(hash))]))
        .await?;
    close_sessions(db, user_id, None).await
}

/// Permission catalogue used when creating an API key.
pub async fn permissions(_: User, Path(kind): Path<String>) -> Json<Value> {
    let cats: Map<String, Value> = vibeflow_core::permissions::CATALOGUE
        .iter()
        .filter(|c| {
            !kind.eq_ignore_ascii_case("API_KEY") || !matches!(c.category, "workspace" | "admin")
        })
        .map(|c| {
            (
                c.category.to_string(),
                json!(
                    c.permissions
                        .iter()
                        .map(|p| json!({"key": p.key, "value": p.value, "administrative": vibeflow_core::permissions::is_administrative(p.key) || matches!(p.key, "workspace:export" | "workspace:import")}))
                        .collect::<Vec<_>>()
                ),
            )
        })
        .collect();
    Json(Value::Object(cats))
}
