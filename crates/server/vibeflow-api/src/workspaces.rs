//! Workspaces, their members and the items that they share (`FONCTIONNALITES/18`), written from
//! the specifications only.

use crate::auth::{User, access_cookies, entered, load_user, role_permissions};
use crate::crud::{Qs, deleted, owned};
use crate::error::{ApiError, ApiResult};
use crate::state::{AppState, obj};
use crate::team::{Row, general_role, grantable_role, is_owner, within};
use axum::Json;
use axum::extract::{Path, Query as Params, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde_json::{Map, Value, json};
use std::collections::HashSet;
use vibeflow_auth::{LoggedInUser, ROLE_OWNER, ROLE_PERSONAL_WORKSPACE};
use vibeflow_db::{Cond, Query, schema, str_col};

const DEFAULT: &str = "Default Workspace";
const PERSONAL: &str = "Personal Workspace";

pub fn is_personal(workspace: &Row) -> bool {
    str_col(workspace, "name") == PERSONAL
}

/// Workspace of the organization where the caller has one of the permissions, with the rights of
/// the caller in it. The personal workspaces are not administered.
pub async fn acting(
    s: &AppState,
    user: &User,
    id: &str,
    permissions: &str,
) -> Result<(Row, LoggedInUser), ApiError> {
    let missing = || ApiError::not_found("Workspace Not Found");
    let ws =
        s.db.get(&schema::WORKSPACE, id)
            .await?
            .filter(|w| w["organizationId"] == user.0.active_organization_id && !is_personal(w))
            .ok_or_else(missing)?;
    if user.0.is_organization_admin {
        return Ok((ws, user.0.clone()));
    }
    let actor = load_user(s, &user.0.id, Some(id))
        .await
        .map_err(|_| missing())?;
    let actor = User(actor);
    actor.need(permissions)?;
    Ok((ws, actor.0))
}

pub async fn join(
    s: &AppState,
    ws: &str,
    user_id: &str,
    role: &str,
    status: &str,
    by: &str,
) -> Result<(), ApiError> {
    s.db.insert(
        &schema::WORKSPACE_USER,
        obj([
            ("workspaceId", json!(ws)),
            ("userId", json!(user_id)),
            ("roleId", json!(role)),
            ("status", json!(status)),
            ("createdBy", json!(by)),
            ("updatedBy", json!(by)),
        ]),
    )
    .await?;
    Ok(())
}

/// Creates a workspace with the agentflow and the skills that every workspace has.
async fn make(
    s: &AppState,
    org: &str,
    name: &str,
    description: &str,
    by: &str,
) -> Result<Row, ApiError> {
    let row =
        s.db.insert(
            &schema::WORKSPACE,
            obj([
                ("name", json!(name)),
                ("description", json!(description)),
                ("organizationId", json!(org)),
                ("createdBy", json!(by)),
                ("updatedBy", json!(by)),
            ]),
        )
        .await?;
    let id = str_col(&row, "id");
    crate::marketplace::seed_default_flow(s, id).await?;
    if let Err(e) = crate::skills::restore_native(s, id).await {
        tracing::warn!("native skills not installed: {e}");
    }
    Ok(row)
}

/// Personal workspace of an account, unless it already has one.
pub async fn give_personal(
    s: &AppState,
    org: &str,
    user_id: &str,
    by: &str,
) -> Result<(), ApiError> {
    let role = general_role(s, org, ROLE_PERSONAL_WORKSPACE).await?;
    let role = str_col(&role, "id");
    let q = Query::new().eq("userId", user_id).eq("roleId", role);
    if s.db.count(&schema::WORKSPACE_USER, &q).await? > 0 {
        return Ok(());
    }
    let ws = make(s, org, PERSONAL, "", by).await?;
    join(s, str_col(&ws, "id"), user_id, role, "invited", by).await
}

// ------------------------------------------------------------------ workspaces

/// People of a workspace who are neither the owner of the organization nor the caller.
async fn others(s: &AppState, org: &str, ws: &str, me: &str) -> Result<usize, ApiError> {
    let mut n = 0;
    for m in
        s.db.find(&schema::WORKSPACE_USER, &Query::new().eq("workspaceId", ws))
            .await?
    {
        let id = str_col(&m, "userId");
        n += usize::from(id != me && !is_owner(s, org, id).await?);
    }
    Ok(n)
}

/// `GET /workspace`: all of them for the owner, else those where the caller may read the members.
pub async fn list(State(s): State<AppState>, user: User) -> ApiResult {
    user.need("workspace:view")?;
    let org = user.0.active_organization_id.as_str();
    let q = Query::new()
        .eq("organizationId", org)
        .order("createdDate", false);
    let mut out = vec![];
    for mut w in s.db.find(&schema::WORKSPACE, &q).await? {
        let id = str_col(&w, "id").to_string();
        if acting(&s, &user, &id, "workspace:view").await.is_err() {
            continue;
        }
        let members = Query::new().eq("workspaceId", id.as_str());
        let count = s.db.count(&schema::WORKSPACE_USER, &members).await?;
        let default = str_col(&w, "name") == DEFAULT;
        let removable = !default && others(&s, org, &id, &user.0.id).await? == 0;
        w.extend(obj([
            ("userCount", json!(count)),
            ("isOrgDefault", json!(default)),
            ("canDelete", json!(removable && id != user.ws())),
        ]));
        out.push(Value::Object(w));
    }
    Ok(Json(json!(out)))
}

/// Name that a workspace may receive; `id` is the workspace that is being renamed.
async fn new_name(s: &AppState, org: &str, name: &str, id: &str) -> Result<String, ApiError> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 100 {
        return Err(ApiError::bad_request("Invalid Workspace Name"));
    }
    if [DEFAULT, PERSONAL]
        .iter()
        .any(|r| r.eq_ignore_ascii_case(name))
    {
        return Err(ApiError::bad_request(
            "Workspace name cannot be Default Workspace or Personal Workspace - this is a reserved name",
        ));
    }
    let q = Query::new().eq("organizationId", org);
    let used = s.db.find(&schema::WORKSPACE, &q).await?.iter().any(|w| {
        str_col(w, "id") != id && str_col(w, "name").to_lowercase() == name.to_lowercase()
    });
    if used {
        return Err(ApiError::bad_request(format!(
            "The workspace {name} already exists"
        )));
    }
    Ok(name.into())
}

fn description(b: &Value) -> String {
    let t = b["description"].as_str().unwrap_or("").trim();
    t.chars().take(1000).collect()
}

pub async fn create(
    State(s): State<AppState>,
    user: User,
    Json(b): Json<Value>,
) -> ApiResult<Response> {
    user.need("workspace:create")?;
    let org = user.0.active_organization_id.as_str();
    let me = user.0.id.as_str();
    let name = new_name(&s, org, b["name"].as_str().unwrap_or(""), "").await?;
    let ws = make(&s, org, &name, &description(&b), me).await?;
    let id = str_col(&ws, "id");
    // The owner of the organization is a member of every workspace.
    let owner = general_role(&s, org, ROLE_OWNER).await?;
    let owner = str_col(&owner, "id");
    let q = Query::new().eq("organizationId", org).eq("roleId", owner);
    for o in s.db.find(&schema::ORGANIZATION_USER, &q).await? {
        join(&s, id, str_col(&o, "userId"), owner, "active", me).await?;
    }
    // Somebody else keeps the role of the workspace from which the new one was made.
    if !user.0.is_organization_admin {
        join(&s, id, me, &user.0.role_id, "active", me).await?;
    }
    Ok((StatusCode::CREATED, Json(Value::Object(ws))).into_response())
}

pub async fn update(State(s): State<AppState>, user: User, Json(b): Json<Value>) -> ApiResult {
    let id = b["id"].as_str().unwrap_or("");
    let (ws, _) = acting(&s, &user, id, "workspace:update").await?;
    let mut c = obj([("updatedBy", json!(user.0.id))]);
    if let Some(name) = b["name"]
        .as_str()
        .filter(|n| n.trim() != str_col(&ws, "name"))
    {
        if str_col(&ws, "name") == DEFAULT {
            return Err(ApiError::bad_request(
                "The Default Workspace cannot be renamed",
            ));
        }
        let org = &user.0.active_organization_id;
        c.insert("name".into(), json!(new_name(&s, org, name, id).await?));
    }
    if b.get("description").is_some() {
        c.insert("description".into(), json!(description(&b)));
    }
    Ok(Json(json!(s.db.update(&schema::WORKSPACE, id, c).await?)))
}

pub async fn delete(State(s): State<AppState>, user: User, Path(id): Path<String>) -> ApiResult {
    let (ws, _) = acting(&s, &user, &id, "workspace:delete").await?;
    let refuse = |m: &str| Err(ApiError::new(409, m));
    if str_col(&ws, "name") == DEFAULT {
        return refuse("The Default Workspace cannot be deleted");
    }
    if id == user.ws() {
        return refuse("Switch to another workspace before deleting this one");
    }
    if others(&s, &user.0.active_organization_id, &id, &user.0.id).await? > 0 {
        return refuse("Remove the other users from the workspace first");
    }
    Ok(deleted(purge(&s, &id).await?))
}

/// Deletes a workspace, everything that it contains and its files. Can be started again after a
/// failure: the workspace itself is deleted last.
pub async fn purge(s: &AppState, id: &str) -> Result<u64, ApiError> {
    let of = || Query::new().eq("workspaceId", id);
    let stores = s.db.find(&schema::DOCUMENT_STORE, &of()).await?;
    for r in &stores {
        // Refused before anything is deleted.
        crate::docstore::idle(s, r).await?;
    }
    for r in &stores {
        crate::docstore::remove_store(s, id, r).await?;
    }
    let q = Query::new().eq("workspace_id", id);
    for r in s.db.find(&schema::CHATBOT_SESSION, &q).await? {
        crate::chatbot::remove_session(s, str_col(&r, "id")).await?;
    }
    for r in s.db.find(&schema::CHAT_FLOW, &of()).await? {
        crate::flows::remove_flow(s, &r).await?;
    }
    for t in [&schema::CREDENTIAL, &schema::CUSTOM_TEMPLATE] {
        for r in s.db.find(t, &of()).await? {
            unshare(s, str_col(&r, "id")).await?;
        }
    }
    for (parent, child, key) in [
        (&schema::DATASET, &schema::DATASET_ROW, "datasetId"),
        (&schema::EVALUATION, &schema::EVALUATION_RUN, "evaluationId"),
    ] {
        for r in s.db.find(parent, &of()).await? {
            s.db.delete_where(child, &Query::new().eq(key, str_col(&r, "id")))
                .await?;
        }
    }
    for t in schema::ALL_TABLES {
        for col in ["workspaceId", "workspace_id"] {
            if t.kind(col).is_some() {
                s.db.delete_where(t, &Query::new().eq(col, id)).await?;
            }
        }
    }
    // The identifier comes from the database; it is still checked before a folder is deleted.
    if !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        for dir in [s.skills_dir().join(id), s.notes_dir(id)] {
            if let Err(e) = tokio::fs::remove_dir_all(&dir).await
                && e.kind() != std::io::ErrorKind::NotFound
            {
                tracing::warn!("{} not removed: {e}", dir.display());
            }
        }
    }
    Ok(s.db.delete(&schema::WORKSPACE, id).await?)
}

/// `POST /workspace/switch?id=`: new session tokens for another workspace of the caller.
pub async fn switch(State(s): State<AppState>, user: User, Params(q): Qs) -> ApiResult<Response> {
    let id = q.get("id").map(String::as_str).unwrap_or("");
    let u = load_user(&s, &user.0.id, Some(id))
        .await
        .map_err(|_| ApiError::not_found("Workspace Not Found"))?;
    entered(&s, &u).await?;
    Ok((access_cookies(&s, &u), Json(json!(u))).into_response())
}

// ------------------------------------------------------------------ members

/// `GET /workspaceuser?workspaceId=`
pub async fn members(State(s): State<AppState>, user: User, Params(q): Qs) -> ApiResult {
    let id = q.get("workspaceId").map(String::as_str).unwrap_or("");
    let (ws, actor) = acting(&s, &user, id, "workspace:view,workspace:add-user").await?;
    let org = actor.active_organization_id.as_str();
    let mut out = vec![];
    let query = Query::new()
        .eq("workspaceId", id)
        .order("createdDate", false);
    for m in s.db.find(&schema::WORKSPACE_USER, &query).await? {
        let uid = str_col(&m, "userId");
        let Some(u) = s.db.get(&schema::USER, uid).await? else {
            continue;
        };
        let role =
            s.db.get(&schema::ROLE, str_col(&m, "roleId"))
                .await?
                .unwrap_or_default();
        let q = Query::new().eq("organizationId", org).eq("userId", uid);
        let disabled =
            s.db.find_one(&schema::ORGANIZATION_USER, &q)
                .await?
                .is_some_and(|o| str_col(&o, "status") == "disable");
        let owner = is_owner(&s, org, uid).await?;
        out.push(json!({
            "workspaceId": id, "userId": uid, "roleId": m["roleId"], "lastLogin": vibeflow_db::date_to_json(str_col(&m, "lastLogin")),
            "status": if disabled { json!("disable") } else if str_col(&u, "status") == "invited" { json!("invited") } else { m["status"].clone() },
            "user": {"id": uid, "name": u["name"], "email": u["email"]},
            "role": {"id": role["id"], "name": role["name"]}, "isOrgOwner": owner,
            // What the caller may change.
            "editable": !owner && uid != user.0.id && within(&actor, &role),
        }));
    }
    Ok(Json(json!({
        "workspace": {"id": id, "name": ws["name"], "description": ws["description"]},
        "permissions": {"add": actor.has_permission("workspace:add-user"), "remove": actor.has_permission("workspace:unlink-user")},
        "members": out,
    })))
}

/// Member whose role the caller may change or withdraw.
async fn editable(
    s: &AppState,
    user: &User,
    ws: &str,
    id: &str,
    permission: &str,
) -> Result<LoggedInUser, ApiError> {
    let (_, actor) = acting(s, user, ws, permission).await?;
    let q = Query::new().eq("workspaceId", ws).eq("userId", id);
    let m =
        s.db.find_one(&schema::WORKSPACE_USER, &q)
            .await?
            .ok_or_else(|| ApiError::not_found("Workspace User Not Found"))?;
    if is_owner(s, &actor.active_organization_id, id).await? {
        return Err(ApiError::bad_request(
            "Organization owner cannot be removed from workspace.",
        ));
    }
    if id == user.0.id {
        return Err(ApiError::bad_request(
            "You cannot change your own membership",
        ));
    }
    let role =
        s.db.get(&schema::ROLE, str_col(&m, "roleId"))
            .await?
            .unwrap_or_default();
    if !within(&actor, &role) {
        return Err(ApiError::new(
            403,
            "This user has permissions that you do not have",
        ));
    }
    Ok(actor)
}

pub async fn member_update(
    State(s): State<AppState>,
    user: User,
    Json(b): Json<Value>,
) -> ApiResult {
    let get = |k: &str| b[k].as_str().unwrap_or("");
    let (ws, id) = (get("workspaceId"), get("userId"));
    let actor = editable(&s, &user, ws, id, "workspace:add-user").await?;
    let role = grantable_role(&s, &actor, get("roleId")).await?;
    s.db.update_where(
        &schema::WORKSPACE_USER,
        &Query::new().eq("workspaceId", ws).eq("userId", id),
        obj([
            ("roleId", role["id"].clone()),
            ("updatedBy", json!(user.0.id)),
        ]),
    )
    .await?;
    Ok(Json(
        json!({"workspaceId": ws, "userId": id, "roleId": role["id"], "permissions": role_permissions(&role)}),
    ))
}

pub async fn member_remove(State(s): State<AppState>, user: User, Params(q): Qs) -> ApiResult {
    let get = |k: &str| q.get(k).map(String::as_str).unwrap_or("");
    let (ws, id) = (get("workspaceId"), get("userId"));
    editable(&s, &user, ws, id, "workspace:unlink-user").await?;
    Ok(deleted(
        s.db.delete_where(
            &schema::WORKSPACE_USER,
            &Query::new().eq("workspaceId", ws).eq("userId", id),
        )
        .await?,
    ))
}

// ------------------------------------------------------------------ shared items

pub const CREDENTIAL: &str = "credential";
pub const TEMPLATE: &str = "custom_template";

/// Items that other workspaces share with this one.
pub async fn shared_with(s: &AppState, ws: &str, kind: &str) -> Result<Vec<Value>, ApiError> {
    let q = Query::new().eq("workspaceId", ws).eq("itemType", kind);
    let rows = s.db.find(&schema::WORKSPACE_SHARED, &q).await?;
    Ok(rows.iter().map(|r| r["sharedItemId"].clone()).collect())
}

pub async fn is_shared_with(
    s: &AppState,
    ws: &str,
    kind: &str,
    id: &str,
) -> Result<bool, ApiError> {
    Ok(shared_with(s, ws, kind).await?.iter().any(|x| x == id))
}

/// Rows of the workspace, then those that are shared with it (marked `shared`).
pub async fn with_shared(
    s: &AppState,
    t: &'static schema::Table,
    kind: &str,
    ws: &str,
    filter: impl Fn(Query) -> Query,
) -> Result<Vec<Row>, ApiError> {
    let mut rows =
        s.db.find(t, &filter(Query::new().eq("workspaceId", ws)))
            .await?;
    let ids = shared_with(s, ws, kind).await?;
    if !ids.is_empty() {
        let q = filter(Query::new().cond(Cond::In("id", ids)));
        for mut r in s.db.find(t, &q).await? {
            if r["workspaceId"] != ws {
                r.insert("shared".into(), json!(true));
                rows.push(r);
            }
        }
    }
    Ok(rows)
}

/// Forgets the sharing of an item that is deleted.
pub async fn unshare(s: &AppState, item: &str) -> Result<(), ApiError> {
    let q = Query::new().eq("sharedItemId", item);
    s.db.delete_where(&schema::WORKSPACE_SHARED, &q).await?;
    Ok(())
}

/// Checks the item and returns the workspaces to which the caller may share it.
async fn targets(s: &AppState, user: &User, item: &str, kind: &str) -> Result<Vec<Row>, ApiError> {
    let (table, permission) = match kind {
        CREDENTIAL => (&schema::CREDENTIAL, "credentials:share,workspace:create"),
        TEMPLATE => (
            &schema::CUSTOM_TEMPLATE,
            "templates:custom-share,workspace:create",
        ),
        _ => {
            user.need("workspace:create,credentials:share,templates:custom-share")?;
            return Err(ApiError::bad_request("Invalid item type"));
        }
    };
    user.need(permission)?;
    owned(s, table, user, item, "Item").await?;
    let mine: HashSet<&str> = user
        .0
        .assigned_workspaces
        .iter()
        .map(|w| w.id.as_str())
        .collect();
    let q = Query::new()
        .eq("organizationId", user.0.active_organization_id.as_str())
        .order("name", false);
    let mut l = s.db.find(&schema::WORKSPACE, &q).await?;
    l.retain(|w| {
        let id = str_col(w, "id");
        id != user.ws() && !is_personal(w) && (user.0.is_organization_admin || mine.contains(id))
    });
    Ok(l)
}

/// `GET /workspace/shared/:id?itemType=`
pub async fn shared(
    State(s): State<AppState>,
    user: User,
    Path(id): Path<String>,
    Params(q): Qs,
) -> ApiResult {
    let kind = q.get("itemType").map(String::as_str).unwrap_or("");
    let l = targets(&s, &user, &id, kind).await?;
    let q = Query::new().eq("sharedItemId", id.as_str());
    let now = s.db.find(&schema::WORKSPACE_SHARED, &q).await?;
    let out: Vec<Value> = l
        .iter()
        .map(|w| {
            let on = now.iter().any(|r| r["workspaceId"] == w["id"]);
            json!({"workspaceId": w["id"], "workspaceName": w["name"], "shared": on})
        })
        .collect();
    Ok(Json(json!(out)))
}

/// Replaces the sharing of the item in the workspaces that the caller can see.
pub async fn share(
    State(s): State<AppState>,
    user: User,
    Path(id): Path<String>,
    Json(b): Json<Map<String, Value>>,
) -> ApiResult {
    let kind = str_col(&b, "itemType");
    let l = targets(&s, &user, &id, kind).await?;
    let wanted = b
        .get("workspaceIds")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if wanted.iter().any(|x| !l.iter().any(|w| w["id"] == *x)) {
        return Err(ApiError::not_found("Workspace Not Found"));
    }
    for w in &l {
        let ws = str_col(w, "id");
        let q = Query::new()
            .eq("sharedItemId", id.as_str())
            .eq("workspaceId", ws);
        s.db.delete_where(&schema::WORKSPACE_SHARED, &q).await?;
        if wanted.iter().any(|x| x == ws) {
            s.db.insert(
                &schema::WORKSPACE_SHARED,
                obj([
                    ("workspaceId", json!(ws)),
                    ("sharedItemId", json!(id)),
                    ("itemType", json!(kind)),
                ]),
            )
            .await?;
        }
    }
    Ok(Json(json!({"shared": wanted.len()})))
}
