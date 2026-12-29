//! Roles, users of the organization and invitations (`FONCTIONNALITES/16`, `17`), written from
//! the specifications only.
//!
//! The owner of the organization may do everything. The other people only act in their own
//! workspaces, and never give, change or withdraw more permissions than they have themselves.

use crate::account;
use crate::auth::{User, close_sessions, entered, load_user, open_session, role_permissions};
use crate::crud::{Qs, deleted};
use crate::error::{ApiError, ApiResult};
use crate::state::{AppState, obj};
use crate::workspaces::{self, acting};
use axum::Json;
use axum::extract::{Query as Params, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use vibeflow_auth::{LoggedInUser, ROLE_MEMBER, ROLE_OWNER, ROLE_PERSONAL_WORKSPACE, activity};
use vibeflow_db::{Query, json_col, schema, str_col};

pub type Row = Map<String, Value>;

const TOO_MUCH: &str = "This role gives permissions that you do not have";
/// Who may read the list of the people and of the roles.
const READ: &str = "users:manage,roles:manage,workspace:add-user,workspace:view";

// ------------------------------------------------------------------ roles

/// Roles made by the system: neither listed nor changed.
fn is_general(name: &str) -> bool {
    [ROLE_OWNER, ROLE_MEMBER, ROLE_PERSONAL_WORKSPACE]
        .iter()
        .any(|g| g.eq_ignore_ascii_case(name.trim()))
}

/// Roles of the organization, the general ones included.
async fn roles(s: &AppState, org: &str) -> Result<Vec<Row>, ApiError> {
    let q = Query::new().order("name", false);
    let mut l = s.db.find(&schema::ROLE, &q).await?;
    // The general roles of an original database belong to no organization.
    l.retain(|r| matches!(str_col(r, "organizationId"), "" | "null") || r["organizationId"] == org);
    Ok(l)
}

pub async fn general_role(s: &AppState, org: &str, name: &str) -> Result<Row, ApiError> {
    roles(s, org)
        .await?
        .into_iter()
        .find(|r| str_col(r, "name") == name)
        .ok_or_else(|| ApiError::internal(format!("The role {name} does not exist")))
}

/// Role that the caller may give: never the owner, never more than the caller has.
pub async fn grantable_role(s: &AppState, actor: &LoggedInUser, id: &str) -> Result<Row, ApiError> {
    let role = roles(s, &actor.active_organization_id)
        .await?
        .into_iter()
        .find(|r| str_col(r, "id") == id)
        .ok_or_else(|| ApiError::not_found("Role Not Found"))?;
    if matches!(str_col(&role, "name"), ROLE_OWNER | ROLE_PERSONAL_WORKSPACE) {
        return Err(ApiError::bad_request("Invalid Role Id"));
    }
    if within(actor, &role) {
        Ok(role)
    } else {
        Err(ApiError::new(403, TOO_MUCH))
    }
}

/// `true` when the caller has every permission of the role.
pub fn within(actor: &LoggedInUser, role: &Row) -> bool {
    actor.is_organization_admin
        || role_permissions(role)
            .iter()
            .all(|p| actor.permissions.contains(p))
}

struct RoleUse {
    role: String,
    user: Value,
    workspace: String,
}

/// Who has which role, and where. The personal workspaces are private: they are left out.
async fn uses(s: &AppState, org: &str) -> Result<Vec<RoleUse>, ApiError> {
    let all = Query::new();
    let names = |l: Vec<Row>| -> HashMap<String, Row> {
        l.into_iter()
            .map(|r| (str_col(&r, "id").to_string(), r))
            .collect()
    };
    let users = names(s.db.find(&schema::USER, &all).await?);
    let spaces = names(
        s.db.find(
            &schema::WORKSPACE,
            &Query::new().eq("organizationId", org).order("name", false),
        )
        .await?,
    );
    Ok(s.db
        .find(&schema::WORKSPACE_USER, &all)
        .await?
        .into_iter()
        .filter_map(|m| {
            let w = spaces.get(str_col(&m, "workspaceId"))?;
            let u = users.get(str_col(&m, "userId"))?;
            (!workspaces::is_personal(w)).then(|| RoleUse {
                role: str_col(&m, "roleId").into(),
                user: json!({"id": u["id"], "name": u["name"], "email": u["email"]}),
                workspace: str_col(w, "name").into(),
            })
        })
        .collect())
}

/// `GET /role`: custom roles. `?assignable=true` gives the roles that the caller may give.
pub async fn role_list(State(s): State<AppState>, user: User, Params(q): Qs) -> ApiResult {
    user.need(READ)?;
    let org = &user.0.active_organization_id;
    let assignable = q.get("assignable").is_some_and(|v| v == "true");
    let uses = uses(&s, org).await?;
    let out: Vec<Value> = roles(&s, org)
        .await?
        .into_iter()
        .filter(|r| {
            let name = str_col(r, "name");
            if assignable {
                !matches!(name, ROLE_OWNER | ROLE_PERSONAL_WORKSPACE) && within(&user.0, r)
            } else {
                !is_general(name)
            }
        })
        .map(|mut r| {
            let users: Vec<Value> = uses
                .iter()
                .filter(|u| u.role == str_col(&r, "id"))
                .map(|u| json!({"user": u.user, "workspace": u.workspace}))
                .collect();
            r.insert("userCount".into(), json!(users.len()));
            r.insert("assignedUsers".into(), json!(users));
            let count = role_permissions(&r).len();
            r.insert("permissionCount".into(), json!(count));
            Value::Object(r)
        })
        .collect();
    Ok(Json(json!(out)))
}

/// Permissions of the request; `kept` are those that the role already has.
fn wanted(actor: &LoggedInUser, b: &Value, kept: &[String]) -> Result<Vec<String>, ApiError> {
    let invalid = || ApiError::bad_request("Invalid Role Permissions");
    let list: Vec<String> = match &b["permissions"] {
        Value::String(t) => serde_json::from_str(t).map_err(|_| invalid())?,
        v => serde_json::from_value(v.clone()).map_err(|_| invalid())?,
    };
    let known = vibeflow_core::permissions::all_keys();
    if list.is_empty()
        || list
            .iter()
            .any(|p| !known.contains(&p.as_str()) && !kept.contains(p))
    {
        return Err(invalid());
    }
    if !actor.is_organization_admin && list.iter().any(|p| !actor.permissions.contains(p)) {
        return Err(ApiError::new(403, TOO_MUCH));
    }
    let mut out: Vec<String> = vec![];
    for p in list {
        if !out.contains(&p) {
            out.push(p);
        }
    }
    Ok(out)
}

fn short(b: &Value, k: &str, max: usize) -> String {
    let t = b[k].as_str().unwrap_or("").trim();
    t.chars().take(max).collect()
}

pub async fn role_create(
    State(s): State<AppState>,
    user: User,
    Json(b): Json<Value>,
) -> ApiResult<Response> {
    user.need("roles:manage")?;
    let org = &user.0.active_organization_id;
    let name = b["name"].as_str().unwrap_or("").trim();
    if name.is_empty() || name.chars().count() > 100 {
        return Err(ApiError::bad_request("Invalid Role Name"));
    }
    if name.contains(char::is_whitespace) {
        return Err(ApiError::bad_request("Role Name cannot contain spaces."));
    }
    let same = |r: &Row| str_col(r, "name").to_lowercase() == name.to_lowercase();
    if is_general(name) || roles(&s, org).await?.iter().any(same) {
        return Err(ApiError::bad_request(format!(
            "The role {name} already exists"
        )));
    }
    let permissions = wanted(&user.0, &b, &[])?;
    let row =
        s.db.insert(
            &schema::ROLE,
            obj([
                ("organizationId", json!(org)),
                ("name", json!(name)),
                ("description", json!(short(&b, "description", 1000))),
                ("permissions", json!(permissions)),
                ("createdBy", json!(user.0.id)),
                ("updatedBy", json!(user.0.id)),
            ]),
        )
        .await?;
    Ok((StatusCode::CREATED, Json(Value::Object(row))).into_response())
}

/// Custom role that the caller may change.
async fn own_role(s: &AppState, user: &User, id: &str) -> Result<Row, ApiError> {
    user.need("roles:manage")?;
    let role = roles(s, &user.0.active_organization_id)
        .await?
        .into_iter()
        .find(|r| str_col(r, "id") == id && !is_general(str_col(r, "name")))
        .ok_or_else(|| ApiError::not_found("Role Not Found"))?;
    if within(&user.0, &role) {
        Ok(role)
    } else {
        Err(ApiError::new(403, TOO_MUCH))
    }
}

/// The name of a role never changes. The new permissions apply to the next request of its users.
pub async fn role_update(State(s): State<AppState>, user: User, Json(b): Json<Value>) -> ApiResult {
    let id = b["id"].as_str().unwrap_or("");
    let role = own_role(&s, &user, id).await?;
    let mut c = obj([("updatedBy", json!(user.0.id))]);
    if b.get("permissions").is_some() {
        let kept: Vec<String> = json_col(&role, "permissions")
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_default();
        c.insert("permissions".into(), json!(wanted(&user.0, &b, &kept)?));
    }
    if b.get("description").is_some() {
        c.insert("description".into(), json!(short(&b, "description", 1000)));
    }
    Ok(Json(json!(s.db.update(&schema::ROLE, id, c).await?)))
}

/// Refused while somebody has the role (the original silently removes these people).
pub async fn role_delete(State(s): State<AppState>, user: User, Params(q): Qs) -> ApiResult {
    let id = q.get("id").map(String::as_str).unwrap_or("");
    own_role(&s, &user, id).await?;
    let used = Query::new().eq("roleId", id);
    if s.db.count(&schema::WORKSPACE_USER, &used).await? > 0
        || s.db.count(&schema::ORGANIZATION_USER, &used).await? > 0
    {
        return Err(ApiError::new(
            409,
            "Remove users with the role from Workspace first",
        ));
    }
    Ok(deleted(s.db.delete(&schema::ROLE, id).await?))
}

// ------------------------------------------------------------------ users

fn org_member(org: &str, user_id: &str) -> Query {
    Query::new().eq("organizationId", org).eq("userId", user_id)
}

pub async fn is_owner(s: &AppState, org: &str, user_id: &str) -> Result<bool, ApiError> {
    let Some(m) =
        s.db.find_one(&schema::ORGANIZATION_USER, &org_member(org, user_id))
            .await?
    else {
        return Ok(false);
    };
    Ok(s.db
        .get(&schema::ROLE, str_col(&m, "roleId"))
        .await?
        .is_some_and(|r| str_col(&r, "name") == ROLE_OWNER))
}

/// Roles of a person in the shared workspaces of the organization.
async fn roles_of(s: &AppState, org: &str, user_id: &str) -> Result<Vec<Row>, ApiError> {
    let all = roles(s, org).await?;
    Ok(s.db
        .find(&schema::WORKSPACE_USER, &Query::new().eq("userId", user_id))
        .await?
        .iter()
        .filter_map(|m| all.iter().find(|r| r["id"] == m["roleId"]).cloned())
        .filter(|r| str_col(r, "name") != ROLE_PERSONAL_WORKSPACE)
        .collect())
}

/// The caller may act on the account: it has no permission that the caller does not have.
async fn covers(s: &AppState, actor: &LoggedInUser, user_id: &str) -> Result<bool, ApiError> {
    Ok(actor.is_organization_admin
        || roles_of(s, &actor.active_organization_id, user_id)
            .await?
            .iter()
            .all(|r| within(actor, r)))
}

/// `GET /organizationuser`: people of the organization with their workspaces.
pub async fn user_list(State(s): State<AppState>, user: User) -> ApiResult {
    user.need(READ)?;
    let org = &user.0.active_organization_id;
    let all = roles(&s, org).await?;
    let role_name = |id: &str| {
        all.iter()
            .find(|r| str_col(r, "id") == id)
            .map(|r| str_col(r, "name").to_string())
            .unwrap_or_default()
    };
    let spaces =
        s.db.find(
            &schema::WORKSPACE,
            &Query::new().eq("organizationId", org.as_str()),
        )
        .await?;
    let members = s.db.find(&schema::WORKSPACE_USER, &Query::new()).await?;
    let q = Query::new()
        .eq("organizationId", org.as_str())
        .order("createdDate", false);
    let mut out = vec![];
    for m in s.db.find(&schema::ORGANIZATION_USER, &q).await? {
        let id = str_col(&m, "userId");
        let Some(u) = s.db.get(&schema::USER, id).await? else {
            continue;
        };
        let mut last = "";
        let mut personal = false;
        let mut assigned = vec![];
        for x in members.iter().filter(|x| str_col(x, "userId") == id) {
            last = last.max(str_col(x, "lastLogin"));
            let Some(w) = spaces.iter().find(|w| w["id"] == x["workspaceId"]) else {
                continue;
            };
            if workspaces::is_personal(w) {
                personal = true;
            } else {
                assigned.push(json!({"workspaceId": w["id"], "workspace": w["name"], "role": role_name(str_col(x, "roleId"))}));
            }
        }
        // An account that was never opened stays « invited », whatever its membership says.
        let invited = str_col(&u, "status") == "invited" && str_col(&m, "status") != "disable";
        out.push(json!({
            "userId": id, "organizationId": org, "roleId": m["roleId"],
            "status": if invited { json!("invited") } else { m["status"].clone() },
            "isOrgOwner": role_name(str_col(&m, "roleId")) == ROLE_OWNER,
            "user": {"id": id, "name": u["name"], "email": u["email"], "status": u["status"]},
            "lastLogin": vibeflow_db::date_to_json(last), "roleCount": assigned.len(), "assignedRoles": assigned, "hasPersonalWorkspace": personal,
        }));
    }
    Ok(Json(json!(out)))
}

/// Member of the organization that the caller may disable or remove.
async fn target(s: &AppState, user: &User, id: &str) -> Result<Row, ApiError> {
    user.need("users:manage")?;
    let org = &user.0.active_organization_id;
    let m =
        s.db.find_one(&schema::ORGANIZATION_USER, &org_member(org, id))
            .await?
            .ok_or_else(|| ApiError::not_found("Organization User Not Found"))?;
    if is_owner(s, org, id).await? {
        return Err(ApiError::bad_request(
            "The organization owner can neither be disabled nor removed",
        ));
    }
    if id == user.0.id {
        return Err(ApiError::bad_request(
            "You cannot disable or remove your own account",
        ));
    }
    if !covers(s, &user.0, id).await? {
        return Err(ApiError::new(
            403,
            "This user has permissions that you do not have",
        ));
    }
    Ok(m)
}

pub async fn user_status(State(s): State<AppState>, user: User, Json(b): Json<Value>) -> ApiResult {
    let id = b["userId"].as_str().unwrap_or("");
    target(&s, &user, id).await?;
    // The interface of the original sends `inactive`, which its server refuses.
    let status = match b["status"].as_str().unwrap_or("") {
        "active" => "active",
        "disable" | "inactive" => "disable",
        _ => return Err(ApiError::bad_request("Invalid Organization User Status")),
    };
    s.db.update_where(
        &schema::ORGANIZATION_USER,
        &org_member(&user.0.active_organization_id, id),
        obj([("status", json!(status)), ("updatedBy", json!(user.0.id))]),
    )
    .await?;
    if status == "disable" {
        close_sessions(&s.db, id, None).await?;
    }
    Ok(Json(json!({"userId": id, "status": status})))
}

/// Removes somebody from the organization. The personal workspace is kept, as in the original;
/// an account that was never opened disappears completely.
pub async fn user_remove(State(s): State<AppState>, user: User, Params(q): Qs) -> ApiResult {
    let id = q.get("userId").map(String::as_str).unwrap_or("");
    target(&s, &user, id).await?;
    let org = &user.0.active_organization_id;
    let account = s.db.get(&schema::USER, id).await?.unwrap_or_default();
    let never_opened = str_col(&account, "status") == "invited";
    for m in
        s.db.find(&schema::WORKSPACE_USER, &Query::new().eq("userId", id))
            .await?
    {
        let ws = str_col(&m, "workspaceId");
        let row = s.db.get(&schema::WORKSPACE, ws).await?.unwrap_or_default();
        if workspaces::is_personal(&row) {
            if never_opened {
                workspaces::purge(&s, ws).await?;
            }
            continue;
        }
        s.db.delete_where(
            &schema::WORKSPACE_USER,
            &Query::new().eq("userId", id).eq("workspaceId", ws),
        )
        .await?;
    }
    let n =
        s.db.delete_where(&schema::ORGANIZATION_USER, &org_member(org, id))
            .await?;
    close_sessions(&s.db, id, None).await?;
    if never_opened {
        s.db.delete(&schema::USER, id).await?;
    }
    Ok(deleted(n))
}

// ------------------------------------------------------------------ invitations

/// `POST /account/invite {user: {email}, workspace: {id}, role: {id}, personalWorkspace}`.
/// Without a mail server, the link of the invitation is given to the caller.
pub async fn invite(State(s): State<AppState>, user: User, Json(b): Json<Value>) -> ApiResult {
    let _guard = s.exclusive("accounts").await?;
    let email = b["user"]["email"]
        .as_str()
        .unwrap_or("")
        .trim()
        .to_lowercase();
    let (ws, actor) = acting(
        &s,
        &user,
        b["workspace"]["id"].as_str().unwrap_or(""),
        "workspace:add-user,users:manage",
    )
    .await?;
    if !vibeflow_auth::is_valid_email(&email) || email.len() > 255 {
        return Err(ApiError::bad_request("Invalid email address"));
    }
    let role = grantable_role(&s, &actor, b["role"]["id"].as_str().unwrap_or("")).await?;
    account::link_base(&s.cfg)?;
    let org = actor.active_organization_id.as_str();
    let by = json!(user.0.id);
    let ws_id = str_col(&ws, "id");
    let mine = |id: &str| Query::new().eq("userId", id).eq("workspaceId", ws_id);

    let found =
        s.db.find_one(&schema::USER, &Query::new().eq("email", email.as_str()))
            .await?;
    let invited = found
        .as_ref()
        .is_none_or(|u| str_col(u, "status") == "invited");
    let id = match &found {
        Some(u) => str_col(u, "id").to_string(),
        None => vibeflow_core::new_id(),
    };
    let organization =
        s.db.find_one(&schema::ORGANIZATION_USER, &org_member(org, &id))
            .await?;
    if organization
        .as_ref()
        .is_some_and(|m| str_col(m, "status") == "disable")
    {
        return Err(ApiError::bad_request(format!(
            "{email} is inactive: activate this user first"
        )));
    }
    let member =
        s.db.find_one(&schema::WORKSPACE_USER, &mine(&id))
            .await?
            .is_some();
    if member && !invited {
        return Err(ApiError::bad_request(format!(
            "{email} is already a member of this workspace"
        )));
    }
    let by_mail = s.cfg.smtp.is_some();
    // The link opens the account with all its roles, and a second invitation replaces the role:
    // neither is for somebody who has less.
    if found.is_some() && invited && (member || !by_mail) && !covers(&s, &actor, &id).await? {
        return Err(ApiError::new(
            403,
            "This user has permissions that you do not have",
        ));
    }

    if found.is_none() {
        s.db.insert(
            &schema::USER,
            obj([
                ("id", json!(id)),
                ("name", json!(email.chars().take(100).collect::<String>())),
                ("email", json!(email)),
                ("status", json!("invited")),
                ("createdBy", by.clone()),
                ("updatedBy", by.clone()),
            ]),
        )
        .await?;
    }
    if organization.is_none() {
        let general = general_role(&s, org, ROLE_MEMBER).await?;
        s.db.insert(
            &schema::ORGANIZATION_USER,
            obj([
                ("organizationId", json!(org)),
                ("userId", json!(id)),
                ("roleId", general["id"].clone()),
                ("status", json!(if invited { "invited" } else { "active" })),
                ("createdBy", by.clone()),
                ("updatedBy", by.clone()),
            ]),
        )
        .await?;
    }
    if member {
        let c = obj([("roleId", role["id"].clone()), ("updatedBy", by.clone())]);
        s.db.update_where(&schema::WORKSPACE_USER, &mine(&id), c)
            .await?;
    } else {
        workspaces::join(&s, ws_id, &id, str_col(&role, "id"), "invited", &user.0.id).await?;
    }
    if b["personalWorkspace"] == true {
        workspaces::give_personal(&s, org, &id, &user.0.id).await?;
    }

    let name = str_col(&ws, "name");
    let link = if invited {
        let hours = s.cfg.invite_token_expiry_hours;
        let token = account::new_token(&s, &id, "", hours * 60).await?;
        let link = account::link(&s.cfg, "/register", &token)?;
        account::send_link(
            &s,
            &email,
            "Invitation to VibeFlow",
            &format!(
                "{} invites you to the workspace \"{name}\" of VibeFlow.\nOpen this link within {hours} hours to create your account:",
                user.0.name
            ),
            &link,
        );
        Some(link).filter(|_| !by_mail)
    } else {
        account::send_link(
            &s,
            &email,
            "New workspace in VibeFlow",
            &format!(
                "{} added you to the workspace \"{name}\" of VibeFlow:",
                user.0.name
            ),
            &format!("{}/signin", account::link_base(&s.cfg)?),
        );
        None
    };
    Ok(Json(json!({
        "user": {"id": id, "email": email, "status": if invited { "invited" } else { "active" }},
        "workspace": {"id": ws_id, "name": name}, "role": {"id": role["id"], "name": role["name"]},
        "inviteLink": link, "emailSent": by_mail,
    })))
}

/// Opens an invited account (`POST /account/register` with `tempToken`).
pub async fn accept(s: &AppState, b: &Value) -> ApiResult<Response> {
    let _guard = s.exclusive("accounts").await?;
    let field = |k: &str| account::field(b, k);
    let account = account::by_token(s, field("tempToken")).await?;
    if str_col(&account, "status") != "invited" {
        return Err(ApiError::bad_request("Invalid Temporary Token"));
    }
    if !str_col(&account, "email").eq_ignore_ascii_case(field("email")) {
        return Err(ApiError::bad_request(
            "This invitation was sent to another email address",
        ));
    }
    let name = field("name");
    if name.is_empty() || name.chars().count() > 100 {
        return Err(ApiError::bad_request("Name is required"));
    }
    // Spaces count in a password: the field is not trimmed.
    let password = b["user"]["credential"]
        .as_str()
        .or(b["user"]["password"].as_str())
        .unwrap_or("")
        .to_string();
    vibeflow_auth::validate_password(&password).map_err(ApiError::bad_request)?;
    let rounds = s.cfg.password_salt_hash_rounds;
    let hash =
        tokio::task::spawn_blocking(move || vibeflow_crypto::hash_password(&password, rounds))
            .await
            .map_err(ApiError::internal)?
            .map_err(ApiError::internal)?;
    let id = str_col(&account, "id");
    if s.db
        .count(
            &schema::ORGANIZATION_USER,
            &Query::new().eq("userId", id).eq("status", "disable"),
        )
        .await?
        > 0
    {
        return Err(ApiError::bad_request("This invitation was withdrawn"));
    }
    s.db.update(
        &schema::USER,
        id,
        obj([
            ("name", json!(name)),
            ("credential", json!(hash)),
            ("status", json!("active")),
            ("tempToken", Value::Null),
            ("tokenExpiry", Value::Null),
        ]),
    )
    .await?;
    let u = load_user(s, id, None).await?;
    entered(s, &u).await?;
    crate::auth::log_activity(
        s,
        &u.email,
        activity::LOGIN_SUCCESS,
        "Email/Password",
        "Invitation accepted",
    )
    .await;
    let headers = open_session(s, &u).await?;
    Ok((StatusCode::CREATED, headers, Json(json!(u))).into_response())
}
