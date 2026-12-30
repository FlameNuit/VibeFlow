//! Folders and subfolders that classify the workflows of a workspace.

use crate::auth::User;
use crate::crud::{owned, required};
use crate::error::{ApiError, ApiResult};
use crate::state::{AppState, obj};
use crate::storage::image_type;
use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Map, Value, json};
use vibeflow_db::{Query, schema, str_col};

/// Those who see the flows, in AgentFlow or in the ChatBot, see their folders.
const VIEW: &str = "agentflows:view,chatflows:view,chatbot:view,chatbot:use";
const EDIT: &str = "agentflows:create,agentflows:update";
const MAX_ICON: usize = 256 * 1024;
const MAX_SIDE: u32 = 1024;
const MAX_DEPTH: usize = 12;

type Row = Map<String, Value>;

fn out(r: &Row) -> Value {
    json!({"id": r["id"], "name": r["name"], "parentId": r["parentId"], "icon": r["icon"], "updatedDate": r["updatedDate"]})
}

async fn all(s: &AppState, ws: &str) -> Result<Vec<Row>, ApiError> {
    let q = Query::new().eq("workspaceId", ws).order("name", false);
    Ok(s.db.find(&schema::WORKFLOW_FOLDER, &q).await?)
}

/// A PNG picture given as `data:image/png;base64,…`.
pub fn icon(v: &Value) -> Result<Value, ApiError> {
    let Some(t) = v.as_str().filter(|t| !t.is_empty()) else {
        return Ok(Value::Null);
    };
    let bad = || ApiError::bad_request("The icon must be a PNG picture");
    let data = t.strip_prefix("data:image/png;base64,").ok_or_else(bad)?;
    let data = STANDARD.decode(data).map_err(|_| bad())?;
    if image_type(&data) != Some("image/png") || data.get(12..16) != Some(b"IHDR") {
        return Err(bad());
    }
    let side = |at: usize| {
        let b = data.get(at..at + 4).and_then(|b| b.try_into().ok());
        b.map_or(0, u32::from_be_bytes)
    };
    let (w, h) = (side(16), side(20));
    if data.len() > MAX_ICON || w == 0 || h == 0 || w > MAX_SIDE || h > MAX_SIDE {
        return Err(ApiError::bad_request(
            "The icon must be a PNG picture of at most 256 KB and 1024 × 1024 pixels",
        ));
    }
    Ok(json!(t))
}

/// Checks a parent: it exists, and the folder does not end up inside itself.
fn parent(rows: &[Row], id: Option<&str>, v: &Value) -> Result<Value, ApiError> {
    let Some(p) = v.as_str().filter(|p| !p.is_empty()) else {
        return Ok(Value::Null);
    };
    let find = |id: &str| rows.iter().find(|r| str_col(r, "id") == id);
    let mut at = Some(find(p).ok_or_else(|| ApiError::not_found("Folder not found"))?);
    let mut depth = 1;
    while let Some(r) = at {
        if Some(str_col(r, "id")) == id {
            return Err(ApiError::bad_request("A folder cannot go into itself"));
        }
        depth += 1;
        if depth > MAX_DEPTH {
            return Err(ApiError::bad_request("Too many levels of folders"));
        }
        at = r["parentId"].as_str().and_then(find);
    }
    Ok(json!(p))
}

/// Two folders of the same place do not have the same name.
fn free(rows: &[Row], id: Option<&str>, parent: &Value, name: &str) -> Result<(), ApiError> {
    let taken = rows.iter().any(|r| {
        Some(str_col(r, "id")) != id
            && r["parentId"].as_str().unwrap_or("") == parent.as_str().unwrap_or("")
            && str_col(r, "name").to_lowercase() == name.to_lowercase()
    });
    if taken {
        return Err(ApiError::new(
            409,
            format!("There is already a folder named {name} here"),
        ));
    }
    Ok(())
}

/// Folder asked for a flow: `null` puts it back at the root.
pub async fn check_folder(s: &AppState, ws: &str, v: &Value) -> Result<Value, ApiError> {
    let Some(id) = v.as_str().filter(|p| !p.is_empty()) else {
        return Ok(Value::Null);
    };
    let q = Query::new().eq("id", id).eq("workspaceId", ws);
    if s.db.count(&schema::WORKFLOW_FOLDER, &q).await? == 0 {
        return Err(ApiError::not_found("Folder not found"));
    }
    Ok(json!(id))
}

pub async fn list(State(s): State<AppState>, user: User) -> ApiResult {
    user.need(VIEW)?;
    let rows = all(&s, user.ws()).await?;
    Ok(Json(rows.iter().map(out).collect()))
}

pub async fn create(State(s): State<AppState>, user: User, Json(b): Json<Row>) -> ApiResult {
    user.need(EDIT)?;
    let name = required(&b, "name")?;
    let rows = all(&s, user.ws()).await?;
    let parent = parent(&rows, None, b.get("parentId").unwrap_or(&Value::Null))?;
    free(&rows, None, &parent, &name)?;
    let row = obj([
        ("name", json!(name)),
        ("parentId", parent),
        ("icon", icon(b.get("icon").unwrap_or(&Value::Null))?),
        ("workspaceId", json!(user.ws())),
    ]);
    let r = s.db.insert(&schema::WORKFLOW_FOLDER, row).await?;
    Ok(Json(out(&r)))
}

pub async fn update(
    State(s): State<AppState>,
    user: User,
    Path(id): Path<String>,
    Json(b): Json<Row>,
) -> ApiResult {
    user.need(EDIT)?;
    let before = owned(&s, &schema::WORKFLOW_FOLDER, &user, &id, "Folder").await?;
    let rows = all(&s, user.ws()).await?;
    let mut row = Row::new();
    if b.contains_key("name") {
        row.insert("name".into(), json!(required(&b, "name")?));
    }
    if let Some(p) = b.get("parentId") {
        row.insert("parentId".into(), parent(&rows, Some(&id), p)?);
    }
    if let Some(i) = b.get("icon") {
        row.insert("icon".into(), icon(i)?);
    }
    let get = |k: &str| row.get(k).unwrap_or(&before[k]).clone();
    free(&rows, Some(&id), &get("parentId"), get("name").as_str().unwrap_or(""))?;
    let r = s.db.update(&schema::WORKFLOW_FOLDER, &id, row).await?;
    Ok(Json(out(&r.unwrap_or(before))))
}

/// Deletes a folder. What it contains goes up one level: no workflow is ever deleted with it.
pub async fn delete(
    State(s): State<AppState>,
    user: User,
    Path(id): Path<String>,
) -> ApiResult<StatusCode> {
    user.need(EDIT)?;
    let folder = owned(&s, &schema::WORKFLOW_FOLDER, &user, &id, "Folder").await?;
    let up = folder["parentId"].clone();
    let rows = all(&s, user.ws()).await?;
    let near = |r: &&Row| r["parentId"].as_str().unwrap_or("") == up.as_str().unwrap_or("");
    let mut names: Vec<String> = rows
        .iter()
        .filter(near)
        .filter(|r| r["id"] != json!(id))
        .map(|r| str_col(r, "name").to_lowercase())
        .collect();
    for child in rows.iter().filter(|r| r["parentId"] == json!(id)) {
        let own = str_col(child, "name");
        let mut name = own.to_string();
        let mut n = 2;
        while names.contains(&name.to_lowercase()) {
            name = format!("{own} ({n})");
            n += 1;
        }
        names.push(name.to_lowercase());
        let change = obj([("parentId", up.clone()), ("name", json!(name))]);
        s.db.update(&schema::WORKFLOW_FOLDER, str_col(child, "id"), change)
            .await?;
    }
    let inside = Query::new().eq("folderId", id.as_str()).eq("workspaceId", user.ws());
    s.db.update_where(&schema::CHAT_FLOW, &inside, obj([("folderId", up)]))
        .await?;
    s.db.delete(&schema::WORKFLOW_FOLDER, &id).await?;
    Ok(StatusCode::NO_CONTENT)
}
