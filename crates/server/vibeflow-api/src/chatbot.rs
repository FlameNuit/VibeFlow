//! ChatBot (`FONCTIONNALITES/29_CHATBOT.md`): sessions, executions, project spaces, monitoring.

use crate::auth::User;
use crate::cluster::Exclusive;
use crate::crud::{Qs, owned, paging};
use crate::error::{ApiError, ApiResult};
use crate::flows::upload_caps;
use crate::live::LiveRun;
use crate::marketplace::DEFAULT_FLOW;
use crate::predict::{self, Prediction, run_prediction};
use crate::services::credential_data;
use crate::state::{AppState, obj};
use crate::storage::{IMAGE_TYPES, check_image, image_type};
use crate::uploads;
use axum::Json;
use axum::extract::{Multipart, Path, Query as Params, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use base64::Engine;
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use vibeflow_db::{Cond, Query, json_col, now_db, schema, str_col};
use vibeflow_flow_model::FlowData;
use vibeflow_llm::{ProviderKind, provider_for};
use vibeflow_node_api::events::StreamEvent;
use vibeflow_node_api::runtime::{CancellationToken, EventSink};

pub const USE: &str = "chatbot:use";
pub const VIEW: &str = "chatbot:view,chatbot:use";

type Row = Map<String, Value>;

// ------------------------------------------------------------------ workflows

pub async fn agentflows(State(s): State<AppState>, user: User) -> ApiResult {
    user.need(VIEW)?;
    let rows =
        s.db.find(
            &schema::CHAT_FLOW,
            &Query::new()
                .eq("workspaceId", user.ws())
                .eq("type", "AGENTFLOW")
                .order("name", false),
        )
        .await?;
    let out: Vec<Value> = rows
        .iter()
        .filter_map(|r| {
            let flow = FlowData::parse(str_col(r, "flowData")).ok()?;
            let start = flow.start_node()?;
            let kind = Some(start.input_str("startInputType")).filter(|k| !k.is_empty()).unwrap_or_else(|| "chatInput".into());
            // Flows started by a webhook or a schedule are not conversations.
            if !matches!(kind.as_str(), "chatInput" | "formInput") {
                return None;
            }
            let form = (kind == "formInput").then(|| {
                json!({"title": start.input_str("formTitle"), "description": start.input_str("formDescription"), "inputTypes": start.data.inputs.get("formInputTypes")})
            });
            let config = json_col(r, "chatbotConfig");
            let starters = config.as_ref().map(|c| c["starterPrompts"].clone());
            let follow_ups = config.is_some_and(|c| c["followUpPrompts"]["status"] == true);
            Some(json!({"id": r["id"], "name": r["name"], "startInputType": kind, "form": form, "uploads": upload_caps(r), "starterPrompts": starters, "followUpPrompts": follow_ups, "isDefault": str_col(r, "name") == DEFAULT_FLOW, "folderId": r["folderId"]}))
        })
        .collect();
    Ok(Json(json!(out)))
}

// ------------------------------------------------------------------ project spaces

async fn space(s: &AppState, user: &User, id: &str) -> Result<Row, ApiError> {
    let q = Query::new()
        .eq("id", id)
        .eq("user_id", user.0.id.as_str())
        .eq("workspace_id", user.ws());
    s.db.find_one(&schema::PROJECT_SPACE, &q)
        .await?
        .ok_or_else(|| ApiError::not_found("Workspace not found"))
}

fn space_out(r: &Row) -> Value {
    json!({"id": r["id"], "name": r["name"], "localPath": r["local_path"], "createdDate": r["created_date"], "available": std::path::Path::new(str_col(r, "local_path")).is_dir()})
}

pub async fn spaces(State(s): State<AppState>, user: User) -> ApiResult {
    user.need(VIEW)?;
    let rows =
        s.db.find(
            &schema::PROJECT_SPACE,
            &Query::new()
                .eq("user_id", user.0.id.as_str())
                .eq("workspace_id", user.ws())
                .order("name", false),
        )
        .await?;
    Ok(Json(json!(rows.iter().map(space_out).collect::<Vec<_>>())))
}

async fn space_fields(
    s: &AppState,
    user: &User,
    b: &Value,
    current: Option<&str>,
) -> Result<Row, ApiError> {
    let mut row = Map::new();
    if let Some(n) = b.get("name") {
        let name = n.as_str().unwrap_or("").trim();
        if name.is_empty() {
            return Err(ApiError::bad_request("name is required"));
        }
        let same =
            s.db.find(
                &schema::PROJECT_SPACE,
                &Query::new()
                    .eq("user_id", user.0.id.as_str())
                    .eq("name", name),
            )
            .await?;
        if same.iter().any(|r| Some(str_col(r, "id")) != current) {
            return Err(ApiError::new(
                409,
                "A workspace with this name already exists",
            ));
        }
        row.insert("name".into(), json!(name));
    }
    if let Some(p) = b.get("localPath") {
        let path = PathBuf::from(p.as_str().unwrap_or("").trim());
        if !path.is_absolute() {
            return Err(ApiError::bad_request("The local path must be absolute"));
        }
        std::fs::create_dir_all(&path)
            .map_err(|e| ApiError::bad_request(format!("Unable to use this directory: {e}")))?;
        row.insert("local_path".into(), json!(path.to_string_lossy()));
    }
    Ok(row)
}

pub async fn space_create(
    State(s): State<AppState>,
    user: User,
    Json(b): Json<Value>,
) -> ApiResult<Response> {
    user.need("chatbot:manage-spaces")?;
    let mut row = space_fields(&s, &user, &b, None).await?;
    if !row.contains_key("name") || !row.contains_key("local_path") {
        return Err(ApiError::bad_request("name and localPath are required"));
    }
    row.extend(obj([
        ("user_id", json!(user.0.id)),
        ("workspace_id", json!(user.ws())),
    ]));
    let r = s.db.insert(&schema::PROJECT_SPACE, row).await?;
    Ok((StatusCode::CREATED, Json(space_out(&r))).into_response())
}

pub async fn space_update(
    State(s): State<AppState>,
    user: User,
    Path(id): Path<String>,
    Json(b): Json<Value>,
) -> ApiResult {
    user.need("chatbot:manage-spaces")?;
    space(&s, &user, &id).await?;
    let row = space_fields(&s, &user, &b, Some(&id)).await?;
    Ok(Json(space_out(
        &s.db
            .update(&schema::PROJECT_SPACE, &id, row)
            .await?
            .unwrap_or_default(),
    )))
}

/// The sessions and the directory are kept.
pub async fn space_delete(
    State(s): State<AppState>,
    user: User,
    Path(id): Path<String>,
) -> ApiResult<StatusCode> {
    user.need("chatbot:manage-spaces")?;
    space(&s, &user, &id).await?;
    s.db.update_where(
        &schema::CHATBOT_SESSION,
        &Query::new().eq("project_space_id", id.as_str()),
        obj([("project_space_id", Value::Null)]),
    )
    .await?;
    s.db.delete(&schema::PROJECT_SPACE, &id).await?;
    Ok(StatusCode::NO_CONTENT)
}

// ------------------------------------------------------------------ sessions

fn mine(user: &User) -> Query {
    Query::new()
        .eq("user_id", user.0.id.as_str())
        .eq("workspace_id", user.ws())
}

pub async fn session(s: &AppState, user: &User, id: &str) -> Result<Row, ApiError> {
    s.db.find_one(&schema::CHATBOT_SESSION, &mine(user).eq("id", id))
        .await?
        .ok_or_else(|| ApiError::not_found("Session not found"))
}

/// Folder in which the agents of a session work, and its name.
pub async fn session_root(
    s: &AppState,
    user: &User,
    session: &Row,
) -> Result<(PathBuf, String), ApiError> {
    if let Some(p) = session["project_space_id"].as_str().filter(|p| !p.is_empty()) {
        let row = space(s, user, p).await?;
        let path = PathBuf::from(str_col(&row, "local_path"));
        return Ok((path, str_col(&row, "name").to_string()));
    }
    let root = s.tool_env.default_root.clone();
    tokio::fs::create_dir_all(&root)
        .await
        .map_err(ApiError::internal)?;
    Ok((root, String::new()))
}

/// Execution that runs in a session, on this server or on another one.
async fn active_of(s: &AppState, sid: &str) -> Option<String> {
    let here = {
        let m = s.chat_active.lock().unwrap_or_else(|p| p.into_inner());
        m.get(sid).cloned()
    };
    match &s.queue {
        Some(q) if here.is_none() => {
            let r = q.holder(&turn_of(sid)).await;
            r.inspect_err(|e| tracing::warn!("{e}")).ok().flatten()
        }
        _ => here,
    }
}

/// Name of the turn of a session: one execution at a time.
fn turn_of(sid: &str) -> String {
    format!("chat:{sid}")
}

async fn session_out(s: &AppState, r: &Row) -> Value {
    let active = active_of(s, str_col(r, "id")).await;
    let server = s.tool_env.browsers.policy(str_col(r, "id")).recent_server();
    json!({
        "id": r["id"], "title": r["title"], "projectSpaceId": r["project_space_id"], "defaultAgentflowId": r["default_agentflow_id"],
        "createdDate": r["created_date"], "lastActivityDate": r["last_activity_date"], "activeExecutionId": active,
        "tasks": crate::companions::tasks_of(r),
        "localServer": server.map(|x| json!({"port": x.port, "url": x.url, "id": x.id})),
    })
}

pub async fn sessions(State(s): State<AppState>, user: User, Params(q): Qs) -> ApiResult {
    user.need(VIEW)?;
    let (page, limit) = paging(&q)?;
    let mut query = mine(&user).order("last_activity_date", true).eq_opt(
        "project_space_id",
        q.get("projectSpaceId").filter(|v| !v.is_empty()).cloned(),
    );
    if let Some(ids) = q.get("ids") {
        // Tabs of the page.
        let ids = ids.split(',').take(100).map(|i| json!(i)).collect();
        query = query.cond(Cond::In("id", ids));
    }
    if let Some(term) = q.get("q").map(|t| t.trim()).filter(|t| !t.is_empty()) {
        // Sessions whose title or messages contain the text.
        let all = s.db.find(&schema::CHATBOT_SESSION, &query).await?;
        let ids: Vec<Value> = all.iter().map(|r| r["id"].clone()).collect();
        let hits =
            s.db.find(
                &schema::CHATBOT_MESSAGE,
                &Query::new()
                    .cond(Cond::In("session_id", ids))
                    .cond(Cond::Like("content", term.to_string())),
            )
            .await?;
        let found: Vec<Value> = all
            .iter()
            .filter(|r| {
                str_col(r, "title")
                    .to_lowercase()
                    .contains(&term.to_lowercase())
                    || hits.iter().any(|h| h["session_id"] == r["id"])
            })
            .map(|r| r["id"].clone())
            .collect();
        query = query.cond(Cond::In("id", found));
    }
    let total = s.db.count(&schema::CHATBOT_SESSION, &query).await?;
    let rows =
        s.db.find(
            &schema::CHATBOT_SESSION,
            &query.page(page.or(Some(1)), limit.filter(|l| *l > 0).or(Some(100))),
        )
        .await?;
    let mut data = vec![];
    for r in &rows {
        data.push(session_out(&s, r).await);
    }
    Ok(Json(json!({"data": data, "total": total})))
}

const NEW_TITLE: &str = "New session";

pub async fn session_create(
    State(s): State<AppState>,
    user: User,
    Json(b): Json<Value>,
) -> ApiResult<Response> {
    user.need(USE)?;
    let name = b["name"].as_str().map(str::trim).filter(|n| !n.is_empty());
    if let Some(p) = b["projectSpaceId"].as_str() {
        space(&s, &user, p).await?;
    }
    // Chosen flow, flow of the previous session, then the default agentflow.
    let mut flow = b["defaultAgentflowId"].as_str().map(str::to_string);
    if flow.is_none()
        && let Some(prev) =
            s.db.find_one(
                &schema::CHATBOT_SESSION,
                &mine(&user).order("last_activity_date", true),
            )
            .await?
    {
        flow = Some(str_col(&prev, "default_agentflow_id").to_string());
    }
    let exists = match &flow {
        Some(f) => {
            s.db.count(
                &schema::CHAT_FLOW,
                &Query::new()
                    .eq("id", f.as_str())
                    .eq("workspaceId", user.ws()),
            )
            .await?
                > 0
        }
        None => false,
    };
    if !exists {
        flow =
            s.db.find_one(
                &schema::CHAT_FLOW,
                &Query::new()
                    .eq("workspaceId", user.ws())
                    .eq("name", DEFAULT_FLOW),
            )
            .await?
            .map(|f| str_col(&f, "id").to_string());
    }
    let row = obj([
        ("title", json!(name.unwrap_or(NEW_TITLE))),
        ("title_is_generated", json!(name.is_none())),
        ("user_id", json!(user.0.id)),
        ("workspace_id", json!(user.ws())),
        ("project_space_id", b["projectSpaceId"].clone()),
        ("default_agentflow_id", json!(flow)),
        ("context_policy", json!("{\"mode\":\"workflow\"}")),
        ("last_activity_date", json!(now_db())),
    ]);
    let r = s.db.insert(&schema::CHATBOT_SESSION, row).await?;
    Ok((StatusCode::CREATED, Json(session_out(&s, &r).await)).into_response())
}

pub async fn session_get(
    State(s): State<AppState>,
    user: User,
    Path(id): Path<String>,
) -> ApiResult {
    user.need(VIEW)?;
    let r = session(&s, &user, &id).await?;
    Ok(Json(session_out(&s, &r).await))
}

pub async fn session_update(
    State(s): State<AppState>,
    user: User,
    Path(id): Path<String>,
    Json(b): Json<Value>,
) -> ApiResult {
    user.need(USE)?;
    session(&s, &user, &id).await?;
    let mut row = Map::new();
    if let Some(n) = b.get("name") {
        let n = n
            .as_str()
            .map(str::trim)
            .filter(|n| !n.is_empty())
            .ok_or_else(|| ApiError::bad_request("name is required"))?;
        row.extend(obj([
            ("title", json!(n)),
            ("title_is_generated", json!(false)),
        ]));
    }
    // The list belongs to the agent: the person can only remove it.
    if b.get("tasks").is_some_and(Value::is_null) {
        row.insert("tasks".into(), Value::Null);
    }
    if let Some(p) = b.get("projectSpaceId") {
        if let Some(p) = p.as_str() {
            space(&s, &user, p).await?;
        }
        row.insert("project_space_id".into(), p.clone());
    }
    if let Some(f) = b["defaultAgentflowId"].as_str() {
        owned(&s, &schema::CHAT_FLOW, &user, f, "Agentflow").await?;
        row.insert("default_agentflow_id".into(), json!(f));
    }
    let r = s.db.update(&schema::CHATBOT_SESSION, &id, row).await?;
    Ok(Json(session_out(&s, &r.unwrap_or_default()).await))
}

fn attachment_dir(s: &AppState, session_id: &str) -> PathBuf {
    s.cfg.blob_storage_path.join("chatbot").join(session_id)
}

pub async fn session_delete(
    State(s): State<AppState>,
    user: User,
    Path(id): Path<String>,
) -> ApiResult<StatusCode> {
    user.need(USE)?;
    session(&s, &user, &id).await?;
    remove_session(&s, &id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Deletes a session with its messages and its files.
pub async fn remove_session(s: &AppState, id: &str) -> Result<(), ApiError> {
    predict::abort_run(s, "", id);
    s.tool_env.browsers.forget(id).await;
    let messages: Vec<Value> =
        s.db.find(&schema::CHATBOT_MESSAGE, &Query::new().eq("session_id", id))
            .await?
            .iter()
            .map(|m| m["id"].clone())
            .collect();
    s.db.delete_where(
        &schema::WORKFLOW_EXECUTION_LINK,
        &Query::new().cond(Cond::In("message_id", messages)),
    )
    .await?;
    s.db.delete_where(&schema::CHATBOT_MESSAGE, &Query::new().eq("session_id", id))
        .await?;
    s.db.delete_where(
        &schema::CHAT_MESSAGE,
        &Query::new().eq("sessionId", id).eq("chatType", "CHATBOT"),
    )
    .await?;
    // The memory of the other branches keeps the session as its chat.
    s.db.delete_where(
        &schema::CHAT_MESSAGE,
        &Query::new().eq("chatId", id).eq("chatType", "CHATBOT"),
    )
    .await?;
    s.db.delete(&schema::CHATBOT_SESSION, id).await?;
    // `id` comes from the database row: it cannot leave the storage folder.
    let dir = attachment_dir(s, id);
    if dir.is_dir() {
        std::fs::remove_dir_all(dir)?;
    }
    Ok(())
}

// ------------------------------------------------------------------ messages

fn message_out(r: &Row, links: &HashMap<String, Row>) -> Value {
    let link = links.get(str_col(r, "id"));
    json!({
        "id": r["id"], "sessionId": r["session_id"], "branchId": r["branch_id"], "parentMessageId": r["parent_message_id"], "role": r["role"], "content": r["content"],
        "attachments": json_col(r, "attachments").unwrap_or_else(|| json!([])), "agentflowId": r["agentflow_id"], "chatMessageId": r["chat_message_id"],
        "version": r["version"], "status": r["status"], "createdDate": r["created_date"],
        "extra": json_col(r, "transcription"),
        "executionId": link.map(|l| l["execution_id"].clone()), "durationMs": link.map(|l| l["duration_ms"].clone()),
        "usage": link.and_then(|l| json_col(l, "usage")), "error": link.map(|l| l["error"].clone()),
    })
}

// ------------------------------------------------------------------ branches

/// Branch of a message; the main branch carries the id of the session.
fn branch_of<'a>(r: &'a Row, sid: &'a str) -> &'a str {
    Some(str_col(r, "branch_id"))
        .filter(|b| !b.is_empty())
        .unwrap_or(sid)
}

/// First question of a branch made by « Retry as New Branch »: it points at the
/// question it replays. The questions of the main branch have no parent.
fn forks(r: &Row) -> bool {
    str_col(r, "role") == "user" && !str_col(r, "parent_message_id").is_empty()
}

/// Messages read in a branch: those that came before the replayed question, then
/// its own. `rows` are the messages of the session, oldest first.
fn branch_path<'a>(rows: &'a [Row], branch: &str, sid: &str) -> Vec<&'a Row> {
    fn walk<'a>(rows: &'a [Row], branch: &str, sid: &str, depth: u8) -> Vec<&'a Row> {
        let own: Vec<&Row> = rows
            .iter()
            .filter(|r| branch_of(r, sid) == branch)
            .collect();
        let anchor = own
            .first()
            .filter(|r| forks(r))
            .and_then(|r| {
                let parent = str_col(r, "parent_message_id");
                rows.iter().find(|a| str_col(a, "id") == parent)
            })
            .filter(|a| depth < 64 && branch != sid && branch_of(a, sid) != branch);
        let Some(anchor) = anchor else { return own };
        let mut path = walk(rows, branch_of(anchor, sid), sid, depth + 1);
        let cut = path
            .iter()
            .position(|r| r["id"] == anchor["id"])
            .unwrap_or(path.len());
        path.truncate(cut);
        path.extend(own);
        path
    }
    walk(rows, branch, sid, 0)
}

/// Versions of a question: the original first, then the branches that replay it.
fn alternatives<'a>(rows: &'a [Row], m: &Row) -> Vec<&'a Row> {
    let anchor = if forks(m) {
        str_col(m, "parent_message_id")
    } else {
        str_col(m, "id")
    };
    rows.iter()
        .filter(|r| {
            str_col(r, "id") == anchor || (forks(r) && str_col(r, "parent_message_id") == anchor)
        })
        .collect()
}

async fn session_messages(s: &AppState, sid: &str) -> Result<Vec<Row>, ApiError> {
    Ok(s.db
        .find(
            &schema::CHATBOT_MESSAGE,
            &Query::new()
                .eq("session_id", sid)
                .order("created_date", false),
        )
        .await?)
}

/// Branch asked by the client, or the one of the last message.
fn chosen_branch(rows: &[Row], sid: &str, asked: Option<&str>) -> Result<String, ApiError> {
    match asked.filter(|b| !b.is_empty()) {
        Some(b) if b == sid || rows.iter().any(|r| branch_of(r, sid) == b) => Ok(b.to_string()),
        Some(_) => Err(ApiError::not_found("Branch not found")),
        None => Ok(rows.last().map_or(sid, |r| branch_of(r, sid)).to_string()),
    }
}

pub async fn messages(
    State(s): State<AppState>,
    user: User,
    Path(id): Path<String>,
    Params(q): Qs,
) -> ApiResult {
    user.need(VIEW)?;
    session(&s, &user, &id).await?;
    let limit = q
        .get("limit")
        .and_then(|l| l.parse::<usize>().ok())
        .unwrap_or(30)
        .clamp(1, 100);
    let all = session_messages(&s, &id).await?;
    let branch = chosen_branch(&all, &id, q.get("branchId").map(String::as_str))?;
    let mut rows = branch_path(&all, &branch, &id);
    if let Some(i) = q
        .get("before")
        .and_then(|b| rows.iter().position(|r| str_col(r, "id") == b))
    {
        rows.truncate(i);
    }
    let skip = rows.len().saturating_sub(limit);
    let rows = rows.split_off(skip);
    // An answer is linked to its execution through `reply:<message id>` (see `finish`).
    let ids: Vec<Value> = rows.iter().map(|r| r["id"].clone()).collect();
    let links: HashMap<String, Row> =
        s.db.find(
            &schema::WORKFLOW_EXECUTION_LINK,
            &Query::new().cond(Cond::In("override_config", ids)),
        )
        .await?
        .into_iter()
        .map(|l| (str_col(&l, "override_config").to_string(), l))
        .collect();
    let data: Vec<Value> = rows
        .iter()
        .map(|r| {
            let mut v = message_out(r, &links);
            v["branchId"] = json!(branch_of(r, &id));
            let alt = alternatives(&all, r);
            if str_col(r, "role") == "user" && alt.len() > 1 {
                let index = alt.iter().position(|a| a["id"] == r["id"]).unwrap_or(0);
                let ids: Vec<&str> = alt.iter().map(|a| branch_of(a, &id)).collect();
                v["branches"] = json!({"index": index, "ids": ids});
            }
            v
        })
        .collect();
    Ok(Json(
        json!({"data": data, "hasMore": skip > 0, "branchId": branch}),
    ))
}

/// Relays the events to the clients and follows the state of the answer.
struct ChatSink {
    live: Arc<LiveRun>,
    text: Mutex<String>,
}

fn status_event(status: &str, extra: Value) -> StreamEvent {
    let mut v = json!({"status": status});
    if let (Some(o), Value::Object(e)) = (v.as_object_mut(), extra) {
        o.extend(e);
    }
    StreamEvent::new("chatbotStatus", v)
}

impl EventSink for ChatSink {
    fn emit(&self, _: &str, event: StreamEvent) {
        if event.event == "token" {
            let mut t = self.text.lock().unwrap_or_else(|p| p.into_inner());
            if t.is_empty() {
                self.live.push(&status_event("STREAMING", Value::Null));
            }
            t.push_str(event.data.as_str().unwrap_or(""));
        }
        self.live.push(&event);
    }
}

struct Draft {
    session: Row,
    /// Existing user message when the request is a retry.
    message: Option<Row>,
    /// Branch of the conversation (the id of the session for the main one).
    branch: String,
    /// Question replayed by a new branch, and the memory the branch starts with.
    fork: Option<(String, Vec<Row>)>,
    flow_id: String,
    text: String,
    attachments: Vec<Value>,
    form: Option<Row>,
    human_input: Option<Value>,
}

/// Creates the message and its execution, then runs the flow in the background.
async fn launch(s: &AppState, user: &User, d: Draft) -> ApiResult<Response> {
    let sid = str_col(&d.session, "id").to_string();
    let flow =
        s.db.find_one(
            &schema::CHAT_FLOW,
            &Query::new()
                .eq("id", d.flow_id.as_str())
                .eq("workspaceId", user.ws())
                .eq("type", "AGENTFLOW"),
        )
        .await?;
    let flow =
        flow.ok_or_else(|| ApiError::not_found("Workflow unavailable. Select another workflow."))?;
    let caps = upload_caps(&flow);
    let (text, image) = (
        caps["isFullFileUploadAllowed"] == true,
        caps["isImageUploadAllowed"] == true,
    );
    let refused = |a: &&Value| {
        let name = a["name"].as_str().unwrap_or("");
        if is_image(a) {
            !image
        } else {
            !text || uploads::check_type(&flow, name).is_err()
        }
    };
    if let Some(a) = d.attachments.iter().find(refused) {
        return Err(ApiError::bad_request(if text || image {
            format!(
                "File type not supported by this workflow: {}",
                a["name"].as_str().unwrap_or("")
            )
        } else {
            "This workflow does not accept attachments".into()
        }));
    }
    let mut p = Prediction::new(&d.flow_id);
    p.human_input = d
        .human_input
        .as_ref()
        .map(|h| serde_json::from_value(h.clone()))
        .transpose()
        .map_err(|e| ApiError::bad_request(format!("Invalid humanInput: {e}")))?;
    for a in &d.attachments {
        let id = a["id"].as_str().unwrap_or("");
        if let Ok(raw) = std::fs::read(attachment_dir(s, &sid).join(id)) {
            let data = format!(
                "data:{};base64,{}",
                a["mime"].as_str().unwrap_or("text/plain"),
                base64::engine::general_purpose::STANDARD.encode(raw)
            );
            let kind = if is_image(a) { "file" } else { "file:full" };
            let mut u = json!({"name": a["name"], "mime": a["mime"], "type": kind, "data": data});
            // Text of a document, extracted when it was received.
            let text = attachment_dir(s, &sid).join(format!("{id}.text"));
            if let Ok(t) = std::fs::read_to_string(text) {
                u["text"] = json!(t);
            }
            p.uploads.push(u);
        }
    }
    if let Some(sp) = d.session["project_space_id"].as_str() {
        p.project_dir = Some(PathBuf::from(str_col(
            &space(s, user, sp).await?,
            "local_path",
        )));
    }

    let link_id = vibeflow_core::new_id();
    let Some(turn) = s.try_exclusive(&turn_of(&sid), &link_id).await? else {
        return Err(ApiError::new(
            409,
            "An execution is already running in this session",
        ));
    };
    s.chat_active
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(sid.clone(), link_id.clone());
    let guard = ActiveGuard {
        s: s.clone(),
        sid: sid.clone(),
        turn: Some(turn),
    };

    let message_id = match &d.message {
        Some(m) => str_col(m, "id").to_string(),
        None => {
            let row = obj([
                ("session_id", json!(sid)),
                ("branch_id", json!(d.branch)),
                (
                    "parent_message_id",
                    d.fork.as_ref().map(|f| json!(f.0)).unwrap_or(Value::Null),
                ),
                ("role", json!("user")),
                ("content", json!(d.text)),
                (
                    "attachments",
                    json!(Value::Array(d.attachments.clone()).to_string()),
                ),
                (
                    "transcription",
                    d.form
                        .as_ref()
                        .map(|f| json!(json!({"form": f}).to_string()))
                        .unwrap_or(Value::Null),
                ),
                ("agentflow_id", json!(d.flow_id)),
                ("version", json!(1)),
                ("status", json!("QUEUED")),
            ]);
            str_col(&s.db.insert(&schema::CHATBOT_MESSAGE, row).await?, "id").to_string()
        }
    };
    // The workflow of a new branch remembers the turns that came before it.
    for row in d.fork.into_iter().flat_map(|f| f.1) {
        s.db.insert(&schema::CHAT_MESSAGE, row).await?;
    }
    s.db.insert(
        &schema::WORKFLOW_EXECUTION_LINK,
        obj([
            ("id", json!(link_id)),
            ("message_id", json!(message_id)),
            ("agentflow_id", json!(d.flow_id)),
            ("status", json!("QUEUED")),
        ]),
    )
    .await?;
    let mut changes = obj([
        ("last_activity_date", json!(now_db())),
        ("default_agentflow_id", json!(d.flow_id)),
    ]);
    if d.session["title_is_generated"] == true && str_col(&d.session, "title") == NEW_TITLE {
        let source = if d.text.trim().is_empty() {
            str_col(&flow, "name")
        } else {
            d.text.trim()
        };
        let title: String = source
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .chars()
            .take(60)
            .collect();
        changes.insert("title".into(), json!(title));
    }
    s.db.update(&schema::CHATBOT_SESSION, &sid, changes).await?;

    s.own("link", &link_id).await;
    let live = Arc::new(match &s.queue {
        Some(q) => LiveRun::shared(q.clone(), journal_of(&link_id)),
        None => LiveRun::default(),
    });
    {
        let mut m = s.live.lock().unwrap_or_else(|e| e.into_inner());
        // Finished logs stay readable for ten minutes.
        m.retain(|_, r| {
            r.finished_at
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .is_none_or(|t| t.elapsed() < Duration::from_secs(600))
        });
        m.insert(link_id.clone(), live.clone());
    }
    let sink = Arc::new(ChatSink {
        live: live.clone(),
        text: Mutex::default(),
    });
    if p.human_input.is_none() {
        p.question = Some(d.text.clone()).filter(|t| !t.is_empty() || d.form.is_none());
        p.form = d.form.clone();
    }
    // The files of every branch stay with the session; the memory follows the branch.
    p.chat_id = sid.clone();
    p.session_id = d.branch.clone();
    p.streaming = true;
    p.internal = true;
    p.chat_type = "CHATBOT".into();
    p.cancel = CancellationToken::new();
    p.sink = sink.clone();

    let response = json!({"userMessageId": message_id, "executionId": link_id, "streamUrl": format!("/api/v1/chatbot/executions/{link_id}/stream")});
    let (s, flow_id, branch) = (s.clone(), d.flow_id.clone(), d.branch.clone());
    tokio::spawn(async move {
        let started = std::time::Instant::now();
        let _ =
            s.db.update(
                &schema::WORKFLOW_EXECUTION_LINK,
                &link_id,
                obj([("status", json!("RUNNING"))]),
            )
            .await;
        live.push(&status_event("RUNNING", Value::Null));
        let result = run_prediction(&s, p).await;
        let partial = sink.text.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let done = finish(
            &s,
            &sid,
            &branch,
            &message_id,
            &flow_id,
            &link_id,
            result,
            partial,
            &live,
            started.elapsed(),
        )
        .await;
        s.disown("link", &link_id).await;
        // Free the session before the clients learn that the run is over.
        guard.release().await;
        match done {
            Ok(e) => live.push(&e),
            Err(e) => {
                tracing::error!("ChatBot execution {link_id} not saved: {e}");
                live.push(&status_event("FAILED", json!({"error": e.message})));
            }
        }
        live.finish();
    });
    Ok((StatusCode::CREATED, Json(response)).into_response())
}

/// Name of the events of an execution, for the other servers.
fn journal_of(link_id: &str) -> String {
    format!("chatbot:{link_id}")
}

struct ActiveGuard {
    s: AppState,
    sid: String,
    turn: Option<Exclusive>,
}

impl ActiveGuard {
    async fn release(mut self) {
        let turn = self.turn.take();
        drop(self);
        if let Some(t) = turn {
            t.release().await;
        }
    }
}

impl Drop for ActiveGuard {
    fn drop(&mut self) {
        self.s
            .chat_active
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(&self.sid);
    }
}

#[allow(clippy::too_many_arguments)]
async fn finish(
    s: &AppState,
    sid: &str,
    branch: &str,
    message_id: &str,
    flow_id: &str,
    link_id: &str,
    result: ApiResult<Value>,
    partial: String,
    live: &LiveRun,
    elapsed: Duration,
) -> Result<StreamEvent, ApiError> {
    let (status, role, content, error, v) = match result {
        Ok(v) => {
            let waiting = v.get("action").is_some_and(|a| !a.is_null());
            (
                if waiting {
                    "WAITING_INPUT"
                } else {
                    "COMPLETED"
                },
                "assistant",
                v["text"].as_str().unwrap_or("").to_string(),
                None,
                v,
            )
        }
        Err(e) if e.status == 499 => ("CANCELLED", "assistant", partial, None, Value::Null),
        Err(e) => (
            "FAILED",
            "system",
            "The workflow failed.".to_string(),
            Some(e.message),
            Value::Null,
        ),
    };
    // The session may have been deleted during the run.
    if s.db.get(&schema::CHATBOT_SESSION, sid).await?.is_none() {
        return Ok(status_event(status, Value::Null));
    }
    let version = 1 + s
        .db
        .count(
            &schema::CHATBOT_MESSAGE,
            &Query::new().eq("parent_message_id", message_id),
        )
        .await?;
    let extra = json!({"action": v["action"], "usedTools": v["usedTools"], "sourceDocuments": v["sourceDocuments"], "artifacts": v["artifacts"], "followUpPrompts": v["followUpPrompts"]});
    let row = obj([
        ("session_id", json!(sid)),
        ("branch_id", json!(branch)),
        ("parent_message_id", json!(message_id)),
        ("role", json!(role)),
        ("content", json!(content)),
        ("transcription", json!(extra.to_string())),
        ("agentflow_id", json!(flow_id)),
        ("chat_message_id", v["chatMessageId"].clone()),
        ("version", json!(version)),
        ("status", json!(status)),
    ]);
    let reply = s.db.insert(&schema::CHATBOT_MESSAGE, row).await?;
    s.db.update(
        &schema::CHATBOT_MESSAGE,
        message_id,
        obj([("status", json!(status))]),
    )
    .await?;
    let usage = live.usage.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let link = obj([
        ("status", json!(status)),
        ("execution_id", v["executionId"].clone()),
        ("end_time", json!(now_db())),
        ("duration_ms", json!(elapsed.as_millis() as u64)),
        ("error", json!(error)),
        (
            "usage",
            usage.map(|u| json!(u.to_string())).unwrap_or(Value::Null),
        ),
        // Identifier of the answer produced by this execution.
        ("override_config", reply["id"].clone()),
    ]);
    let link =
        s.db.update(&schema::WORKFLOW_EXECUTION_LINK, link_id, link)
            .await?
            .unwrap_or_default();
    let reply = message_out(
        &reply,
        &HashMap::from([(str_col(&reply, "id").to_string(), link)]),
    );
    Ok(status_event(status, json!({"message": reply})))
}

pub async fn send(
    State(s): State<AppState>,
    user: User,
    Path(id): Path<String>,
    Json(b): Json<Value>,
) -> ApiResult<Response> {
    user.need(USE)?;
    let session = session(&s, &user, &id).await?;
    let text = b["text"].as_str().unwrap_or("").to_string();
    let mut attachments = vec![];
    for a in b["attachmentIds"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        let meta = attachment_meta(&s, &id, a)
            .ok_or_else(|| ApiError::bad_request("Attachment not found"))?;
        attachments.push(meta);
    }
    let form = b["formInputs"]
        .as_object()
        .cloned()
        .filter(|f| !f.is_empty());
    let human_input = b.get("humanInput").filter(|h| h.is_object()).cloned();
    if text.trim().is_empty() && attachments.is_empty() && form.is_none() && human_input.is_none() {
        return Err(ApiError::bad_request("text is required"));
    }
    let flow_id = b["agentflowId"]
        .as_str()
        .map(str::to_string)
        .unwrap_or_else(|| str_col(&session, "default_agentflow_id").to_string());
    let all = session_messages(&s, &id).await?;
    let branch = chosen_branch(&all, &id, b["branchId"].as_str())?;
    launch(
        &s,
        &user,
        Draft {
            session,
            message: None,
            branch,
            fork: None,
            flow_id,
            text,
            attachments,
            form,
            human_input,
        },
    )
    .await
}

/// Memory of the turns in `before`, copied to a new branch in the same order.
async fn branch_memory(s: &AppState, before: &[&Row], branch: &str) -> Result<Vec<Row>, ApiError> {
    let mut out = vec![];
    let mut seen: Vec<String> = vec![];
    for r in before {
        let id = str_col(r, "chat_message_id");
        if str_col(r, "role") == "user" || id.is_empty() {
            continue;
        }
        let Some(c) = s.db.get(&schema::CHAT_MESSAGE, id).await? else {
            continue;
        };
        let exec = str_col(&c, "executionId").to_string();
        if exec.is_empty() || seen.contains(&exec) {
            continue;
        }
        let rows =
            s.db.find(
                &schema::CHAT_MESSAGE,
                &Query::new()
                    .eq("sessionId", str_col(&c, "sessionId"))
                    .eq("executionId", exec.as_str())
                    .order("createdDate", false),
            )
            .await?;
        seen.push(exec);
        for mut row in rows {
            row.remove("id");
            row.insert("sessionId".into(), json!(branch));
            out.push(row);
        }
    }
    Ok(out)
}

/// Runs a question again with its original workflow. `retry` keeps the previous
/// answers as versions; `branch` starts a new branch from the turns before it.
pub async fn retry(
    State(s): State<AppState>,
    user: User,
    Path(id): Path<String>,
    Json(b): Json<Value>,
) -> ApiResult<Response> {
    user.need(USE)?;
    let mode = b["mode"].as_str().unwrap_or("retry");
    if !matches!(mode, "retry" | "branch") {
        return Err(ApiError::bad_request("Unknown retry mode"));
    }
    let m =
        s.db.get(&schema::CHATBOT_MESSAGE, &id)
            .await?
            .filter(|m| str_col(m, "role") == "user")
            .ok_or_else(|| ApiError::not_found("Message not found"))?;
    let sid = str_col(&m, "session_id").to_string();
    let session = session(&s, &user, &sid).await?;
    let form = json_col(&m, "transcription").and_then(|t| t["form"].as_object().cloned());
    let attachments = json_col(&m, "attachments")
        .and_then(|a| a.as_array().cloned())
        .unwrap_or_default();
    let (flow_id, text) = (
        str_col(&m, "agentflow_id").to_string(),
        str_col(&m, "content").to_string(),
    );
    let branch = branch_of(&m, &sid).to_string();
    if mode == "branch" {
        let all = session_messages(&s, &sid).await?;
        let anchor = if forks(&m) {
            str_col(&m, "parent_message_id")
        } else {
            str_col(&m, "id")
        };
        let a = all
            .iter()
            .find(|r| str_col(r, "id") == anchor)
            .ok_or_else(|| ApiError::not_found("Message not found"))?;
        let mut before = branch_path(&all, branch_of(a, &sid), &sid);
        if let Some(i) = before.iter().position(|r| r["id"] == a["id"]) {
            before.truncate(i);
        }
        let branch = vibeflow_core::new_id();
        let memory = branch_memory(&s, &before, &branch).await?;
        let fork = Some((anchor.to_string(), memory));
        return launch(
            &s,
            &user,
            Draft {
                session,
                message: None,
                branch,
                fork,
                flow_id,
                text,
                attachments,
                form,
                human_input: None,
            },
        )
        .await;
    }
    // The memory of the workflow keeps only the last version of this turn.
    let replies =
        s.db.find(
            &schema::CHATBOT_MESSAGE,
            &Query::new().eq("parent_message_id", id.as_str()),
        )
        .await?;
    for r in replies
        .iter()
        .filter(|r| str_col(r, "role") != "user" && !str_col(r, "chat_message_id").is_empty())
    {
        if let Some(c) =
            s.db.get(&schema::CHAT_MESSAGE, str_col(r, "chat_message_id"))
                .await?
            && !str_col(&c, "executionId").is_empty()
        {
            s.db.delete_where(
                &schema::CHAT_MESSAGE,
                &Query::new()
                    .eq("sessionId", branch.as_str())
                    .eq("executionId", str_col(&c, "executionId")),
            )
            .await?;
        }
    }
    launch(
        &s,
        &user,
        Draft {
            session,
            branch,
            fork: None,
            flow_id,
            text,
            attachments,
            form,
            human_input: None,
            message: Some(m),
        },
    )
    .await
}

/// Session of an execution, checked against the caller.
async fn execution_session(
    s: &AppState,
    user: &User,
    link_id: &str,
) -> Result<(Row, Row), ApiError> {
    let missing = || ApiError::not_found("Execution not found");
    let link =
        s.db.get(&schema::WORKFLOW_EXECUTION_LINK, link_id)
            .await?
            .ok_or_else(missing)?;
    let m =
        s.db.get(&schema::CHATBOT_MESSAGE, str_col(&link, "message_id"))
            .await?
            .ok_or_else(missing)?;
    Ok((session(s, user, str_col(&m, "session_id")).await?, link))
}

pub async fn stream(
    State(s): State<AppState>,
    user: User,
    Path(id): Path<String>,
) -> ApiResult<Response> {
    user.need(VIEW)?;
    let (_, link) = execution_session(&s, &user, &id).await?;
    let live = s
        .live
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .get(&id)
        .cloned();
    let open = |status: &str| matches!(status, "QUEUED" | "RUNNING");
    Ok(match (live, &s.queue) {
        (Some(l), _) => l.response(),
        // Started by another server.
        (None, Some(q)) if open(str_col(&link, "status")) => {
            let (db, id2) = (s.db.clone(), id.clone());
            let over = move || {
                let (db, id) = (db.clone(), id2.clone());
                async move {
                    let r = db.get(&schema::WORKFLOW_EXECUTION_LINK, &id).await;
                    r.is_ok_and(|r| !r.is_some_and(|r| open(str_col(&r, "status"))))
                }
            };
            LiveRun::follow(q.clone(), journal_of(&id), over)
                .await
                .response()
        }
        _ => {
            // Finished long ago: only its final state is sent.
            let l = Arc::new(LiveRun::default());
            l.push(&status_event(str_col(&link, "status"), Value::Null));
            l.finish();
            l.response()
        }
    })
}

/// Cancels a run started by this server. `None`: it was started by another one.
async fn cancel_here(s: &AppState, sid: &str, id: &str) -> Option<bool> {
    let live = {
        let m = s.live.lock().unwrap_or_else(|p| p.into_inner());
        m.get(id).cloned()?
    };
    live.push(&status_event("CANCELLING", Value::Null));
    // The run may not be registered yet when Stop follows Send immediately.
    for _ in 0..20 {
        if predict::abort_here(s, "", sid) {
            return Some(true);
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    Some(false)
}

/// Another server asks for the cancellation of a run.
pub fn cancel_asked(s: &AppState, sid: &str, id: &str) {
    let (s, sid, id) = (s.clone(), sid.to_string(), id.to_string());
    tokio::spawn(async move { cancel_here(&s, &sid, &id).await });
}

pub async fn cancel(State(s): State<AppState>, user: User, Path(id): Path<String>) -> ApiResult {
    user.need(USE)?;
    let (session, link) = execution_session(&s, &user, &id).await?;
    let sid = str_col(&session, "id");
    if active_of(&s, sid).await.as_ref() != Some(&id) {
        return Ok(Json(json!({"status": link["status"]})));
    }
    let done = cancel_here(&s, sid, &id).await.unwrap_or_else(|| {
        s.tell("abort-chat", json!({"session": sid, "execution": id}));
        true
    });
    let status = if done { "CANCELLING" } else { "NOT_SUPPORTED" };
    Ok(Json(json!({"status": status})))
}

// ------------------------------------------------------------------ attachments

const MAX_ATTACHMENT: usize = uploads::MAX_FILE_MB * 1024 * 1024;

/// The type was checked when the file was received.
fn is_image(a: &Value) -> bool {
    a["mime"].as_str().is_some_and(|m| IMAGE_TYPES.contains(&m))
}

fn attachment_meta(s: &AppState, sid: &str, id: &str) -> Option<Value> {
    if id.is_empty() || !id.chars().all(|c| c.is_ascii_hexdigit() || c == '-') {
        return None;
    }
    serde_json::from_slice(&std::fs::read(attachment_dir(s, sid).join(format!("{id}.json"))).ok()?)
        .ok()
}

pub async fn attach(
    State(s): State<AppState>,
    user: User,
    Path(id): Path<String>,
    mut form: Multipart,
) -> ApiResult {
    user.need(USE)?;
    session(&s, &user, &id).await?;
    let bad = |e: axum::extract::multipart::MultipartError| {
        ApiError::bad_request(format!("Invalid upload: {e}"))
    };
    let dir = attachment_dir(&s, &id);
    std::fs::create_dir_all(&dir)?;
    let mut out = vec![];
    while let Some(f) = form.next_field().await.map_err(bad)? {
        let Some(mut name) = f
            .file_name()
            .map(|n| n.rsplit(['/', '\\']).next().unwrap_or(n).to_string())
        else {
            continue;
        };
        let mut mime = f.content_type().unwrap_or("text/plain").to_string();
        let data = f.bytes().await.map_err(bad)?;
        if data.len() > MAX_ATTACHMENT {
            return Err(ApiError::new(
                413,
                format!(
                    "{name} exceeds the maximum size of {} MB",
                    MAX_ATTACHMENT / 1024 / 1024
                ),
            ));
        }
        if image_type(&data).is_some() || IMAGE_TYPES.contains(&mime.as_str()) {
            let (n, kind) = check_image(&name, &mime, &data)?;
            (name, mime) = (n, kind.into());
        }
        let aid = vibeflow_core::new_id();
        if !IMAGE_TYPES.contains(&mime.as_str()) {
            let read = uploads::read(&name, data.to_vec()).await?;
            // The pages of a scanned document are read again when the message is sent.
            if uploads::is_document(&name) && read.pages.is_empty() {
                std::fs::write(dir.join(format!("{aid}.text")), read.text)?;
            }
        }
        let meta = json!({"id": aid, "name": name, "mime": mime, "size": data.len()});
        std::fs::write(dir.join(&aid), &data)?;
        std::fs::write(dir.join(format!("{aid}.json")), meta.to_string())?;
        out.push(meta);
    }
    Ok(Json(json!(out)))
}

/// `GET /chatbot/sessions/:id/attachments/:attachment`: file of a message, for its owner only.
/// An image is displayed, anything else is downloaded.
pub async fn attachment(
    State(s): State<AppState>,
    user: User,
    Path((id, aid)): Path<(String, String)>,
) -> ApiResult<Response> {
    user.need(VIEW)?;
    session(&s, &user, &id).await?;
    let missing = || ApiError::not_found("Attachment not found");
    let meta = attachment_meta(&s, &id, &aid).ok_or_else(missing)?;
    let data = tokio::fs::read(attachment_dir(&s, &id).join(&aid))
        .await
        .map_err(|_| missing())?;
    let (kind, mode) = if is_image(&meta) {
        (meta["mime"].as_str().unwrap_or(""), "inline")
    } else {
        ("application/octet-stream", "attachment")
    };
    let name = urlencoding::encode(meta["name"].as_str().unwrap_or("file")).into_owned();
    Ok((
        [
            (header::CONTENT_TYPE, kind.to_string()),
            (
                header::CONTENT_DISPOSITION,
                format!("{mode}; filename*=UTF-8''{name}"),
            ),
            (header::CACHE_CONTROL, "private, max-age=3600".into()),
        ],
        data,
    )
        .into_response())
}

// ------------------------------------------------------------------ speech to text

/// Agentflow of the workspace that the ChatBot may run.
async fn chat_flow(s: &AppState, user: &User, id: &str) -> Result<Row, ApiError> {
    s.db.find_one(
        &schema::CHAT_FLOW,
        &Query::new()
            .eq("id", id)
            .eq("workspaceId", user.ws())
            .eq("type", "AGENTFLOW"),
    )
    .await?
    .ok_or_else(|| ApiError::not_found("Workflow unavailable. Select another workflow."))
}

/// Engines that can transcribe for a workflow: the Speech to Text provider turned on in its settings.
pub async fn stt_engines(State(s): State<AppState>, user: User, Params(q): Qs) -> ApiResult {
    user.need(VIEW)?;
    let Some(id) = q.get("agentflowId").filter(|i| !i.is_empty()) else {
        return Ok(Json(json!([])));
    };
    let flow = chat_flow(&s, &user, id).await?;
    Ok(Json(match crate::stt::of_flow(&flow) {
        Some((key, _)) => json!([{"id": key, "label": crate::stt::label(key), "local": false}]),
        None => json!([]),
    }))
}

/// `POST /chatbot/transcribe`: multipart `audio`, `agentflowId`, `language?`; the text goes into the message
/// field, where the user reads it again before sending.
pub async fn transcribe(State(s): State<AppState>, user: User, mut form: Multipart) -> ApiResult {
    user.need(USE)?;
    let bad = |e: axum::extract::multipart::MultipartError| {
        ApiError::bad_request(format!("Invalid upload: {e}"))
    };
    let (mut audio, mut flow_id, mut language) = (None, String::new(), String::new());
    while let Some(f) = form.next_field().await.map_err(bad)? {
        match f.name().unwrap_or("") {
            "audio" => {
                let name = f
                    .file_name()
                    .unwrap_or("audio.webm")
                    .rsplit(['/', '\\'])
                    .next()
                    .unwrap_or("audio.webm")
                    .to_string();
                let mime = crate::stt::base_mime(f.content_type().unwrap_or("audio/webm"));
                let bytes = f.bytes().await.map_err(bad)?.to_vec();
                audio = Some(crate::stt::Audio { name, mime, bytes });
            }
            "agentflowId" => flow_id = f.text().await.map_err(bad)?,
            "language" => language = f.text().await.map_err(bad)?,
            _ => {}
        }
    }
    let audio = audio.ok_or_else(|| ApiError::bad_request("audio is required"))?;
    if audio.bytes.is_empty() {
        return Err(ApiError::bad_request("The recording is empty"));
    }
    if !audio.mime.starts_with("audio/") {
        return Err(ApiError::bad_request(format!(
            "{} is not a recording",
            audio.name
        )));
    }
    let flow = chat_flow(&s, &user, flow_id.trim()).await?;
    let (key, mut settings) = crate::stt::of_flow(&flow)
        .ok_or_else(|| ApiError::bad_request("No speech-to-text engine configured"))?;
    if !language.trim().is_empty() {
        settings["language"] = json!(language.trim());
    }
    let started = std::time::Instant::now();
    let ws = str_col(&flow, "workspaceId").to_string();
    let text = crate::stt::transcribe(&s, &ws, key, &settings, &audio, &CancellationToken::new())
        .await
        .map_err(|e| ApiError::new(502, format!("Transcription failed: {e}")))?;
    Ok(Json(
        json!({"text": text, "engine": key, "durationMs": started.elapsed().as_millis() as u64}),
    ))
}

// ------------------------------------------------------------------ monitoring

/// Chat model of a flow: `(node name, configuration)`.
fn flow_model(flow: &Row) -> Option<(String, Row)> {
    let f = FlowData::parse(str_col(flow, "flowData")).ok()?;
    f.nodes.iter().find_map(|n| {
        let key = ["agentModel", "llmModel"]
            .into_iter()
            .find(|k| !n.input_str(k).is_empty())?;
        Some((
            n.input_str(key),
            n.data
                .inputs
                .get(&format!("{key}Config"))
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default(),
        ))
    })
}

fn na(reason: &str) -> Value {
    json!({"value": null, "reason": reason})
}

/// Account balance, only for the providers that publish it.
async fn balance(s: &AppState, user: &User, model: &str, cfg: &Row) -> Value {
    match provider_for(model) {
        Some(ProviderKind::Ollama | ProviderKind::Mock) => return na("Local model"),
        Some(_) if matches!(model, "chatOpenRouter" | "chatDeepseek") => {}
        _ => return na("Provider does not expose a balance API"),
    }
    let Some(cred) = ["FLOWISE_CREDENTIAL_ID", "credential"]
        .iter()
        .find_map(|k| cfg.get(*k).and_then(Value::as_str))
        .filter(|c| !c.is_empty())
    else {
        return na("No credential");
    };
    let Ok(data) = credential_data(s, user.ws(), cred).await else {
        return na("Credential unavailable");
    };
    let (url, field) = if model == "chatOpenRouter" {
        ("https://openrouter.ai/api/v1/credits", "openRouterApiKey")
    } else {
        ("https://api.deepseek.com/user/balance", "deepseekApiKey")
    };
    let key = data.get(field).and_then(Value::as_str).unwrap_or("");
    let call = async {
        vibeflow_llm::http_client()
            .get(url)
            .bearer_auth(key)
            .timeout(Duration::from_secs(5))
            .send()
            .await?
            .error_for_status()?
            .json::<Value>()
            .await
    };
    match call.await {
        Ok(v) if model == "chatOpenRouter" => match (
            v["data"]["total_credits"].as_f64(),
            v["data"]["total_usage"].as_f64(),
        ) {
            (Some(c), Some(u)) => json!({"value": c - u, "currency": "USD"}),
            _ => na("Unexpected answer from the provider"),
        },
        Ok(v) => {
            json!({"value": v["balance_infos"][0]["total_balance"].as_str().and_then(|b| b.parse::<f64>().ok()), "currency": v["balance_infos"][0]["currency"]})
        }
        Err(e) => na(&format!("Balance unavailable: {}", e.without_url())),
    }
}

/// Measured values, or `null` with the reason: nothing is estimated.
pub async fn monitoring(State(s): State<AppState>, user: User, Params(q): Qs) -> ApiResult {
    user.need(VIEW)?;
    let state = s.clone();
    // The first measure of Windows can take several seconds.
    let (cpu, used, total) = tokio::task::spawn_blocking(move || {
        let mut sys = state.system.lock().unwrap_or_else(|p| p.into_inner());
        sys.refresh_cpu_usage();
        sys.refresh_memory();
        (
            sys.global_cpu_usage(),
            sys.used_memory(),
            sys.total_memory(),
        )
    })
    .await
    .map_err(|e| ApiError::internal(e.to_string()))?;
    let mut out = json!({
        "cpu": cpu, "memory": {"used": used, "total": total, "percent": if total > 0 { used as f64 * 100.0 / total as f64 } else { 0.0 }},
        "contextMax": na("No session"), "contextUsed": na("No session"), "balance": na("No session"), "history": [],
    });
    let Some(sid) = q.get("sessionId").filter(|v| !v.is_empty()) else {
        return Ok(Json(out));
    };
    let sess = session(&s, &user, sid).await?;
    let ids: Vec<Value> =
        s.db.find(
            &schema::CHATBOT_MESSAGE,
            &Query::new()
                .eq("session_id", sid.as_str())
                .eq("role", "user"),
        )
        .await?
        .iter()
        .map(|m| m["id"].clone())
        .collect();
    let links =
        s.db.find(
            &schema::WORKFLOW_EXECUTION_LINK,
            &Query::new()
                .cond(Cond::In("message_id", ids))
                .order("start_time", false),
        )
        .await?;
    let tokens = |l: &Row| {
        json_col(l, "usage").and_then(|u| {
            ["input_tokens", "inputTokens", "prompt_tokens"]
                .iter()
                .find_map(|k| u[*k].as_u64())
        })
    };
    let history: Vec<u64> = links.iter().filter_map(tokens).collect();
    out["contextUsed"] = history
        .last()
        .map(|n| json!({"value": n}))
        .unwrap_or_else(|| na("The provider has not returned any usage"));
    out["history"] = json!(history);
    let flow_id = links
        .last()
        .map(|l| str_col(l, "agentflow_id"))
        .unwrap_or(str_col(&sess, "default_agentflow_id"));
    let flow =
        s.db.find_one(
            &schema::CHAT_FLOW,
            &Query::new().eq("id", flow_id).eq("workspaceId", user.ws()),
        )
        .await?;
    let Some((model, cfg)) = flow.as_ref().and_then(flow_model) else {
        out["contextMax"] = na("No chat model in this workflow");
        out["balance"] = na("No chat model in this workflow");
        return Ok(Json(out));
    };
    let name = vibeflow_llm::providers::model_of(&cfg);
    out["model"] = json!({"provider": model, "name": name});
    out["contextMax"] = if model == "chatOllama" {
        let base = Some(vibeflow_llm::cfg_str(&cfg, "baseUrl"))
            .filter(|b| !b.is_empty())
            .unwrap_or_else(|| "http://localhost:11434".into());
        let max = tokio::time::timeout(
            Duration::from_secs(3),
            vibeflow_llm::ollama::context_length(&base, &name),
        )
        .await
        .ok()
        .flatten();
        let configured = vibeflow_llm::cfg_f64(&cfg, "numCtx").map(|v| v as u64);
        match max.into_iter().chain(configured).min() {
            Some(m) => json!({"value": m}),
            None => na("Unknown for this model"),
        }
    } else {
        na("Unknown for this model")
    };
    out["balance"] = balance(&s, &user, &model, &cfg).await;
    Ok(Json(out))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: &str, role: &str, branch: &str, parent: &str) -> Row {
        let parent = if parent.is_empty() {
            Value::Null
        } else {
            json!(parent)
        };
        obj([
            ("id", json!(id)),
            ("role", json!(role)),
            ("branch_id", json!(branch)),
            ("parent_message_id", parent),
        ])
    }

    fn ids(rows: Vec<&Row>) -> Vec<&str> {
        rows.into_iter().map(|r| str_col(r, "id")).collect()
    }

    #[test]
    fn a_branch_reads_the_turns_before_the_replayed_question() {
        // Main: q1 a1 q2 a2 q3 a3. Branch b replays q2, branch c replays q3 of b,
        // branch d replays b's own question again.
        let rows = vec![
            row("q1", "user", "s", ""),
            row("a1", "assistant", "s", "q1"),
            row("q2", "user", "s", ""),
            row("a2", "assistant", "s", "q2"),
            row("q3", "user", "s", ""),
            row("a3", "assistant", "s", "q3"),
            row("b1", "user", "b", "q2"),
            row("b1a", "assistant", "b", "b1"),
            row("b2", "user", "b", ""),
            row("b2a", "assistant", "b", "b2"),
            row("c1", "user", "c", "b2"),
            row("c1a", "assistant", "c", "c1"),
            row("d1", "user", "d", "q2"),
        ];
        let path = |b: &str| ids(branch_path(&rows, b, "s"));
        assert_eq!(path("s"), ["q1", "a1", "q2", "a2", "q3", "a3"]);
        assert_eq!(path("b"), ["q1", "a1", "b1", "b1a", "b2", "b2a"]);
        assert_eq!(path("c"), ["q1", "a1", "b1", "b1a", "c1", "c1a"]);
        assert_eq!(path("d"), ["q1", "a1", "d1"]);
        // The versions of a question are shown on the original and on its branches.
        assert_eq!(ids(alternatives(&rows, &rows[2])), ["q2", "b1", "d1"]);
        assert_eq!(ids(alternatives(&rows, &rows[12])), ["q2", "b1", "d1"]);
        assert_eq!(ids(alternatives(&rows, &rows[8])), ["b2", "c1"]);
        assert_eq!(ids(alternatives(&rows, &rows[0])), ["q1"]);
        // Messages written before branches existed have no branch.
        let mut old = rows[0].clone();
        old.remove("branch_id");
        assert_eq!(branch_of(&old, "s"), "s");
    }

    #[test]
    fn the_last_message_chooses_the_branch() {
        let rows = vec![row("q1", "user", "s", ""), row("b1", "user", "b", "q1")];
        assert_eq!(chosen_branch(&rows, "s", None).unwrap(), "b");
        assert_eq!(chosen_branch(&rows, "s", Some("")).unwrap(), "b");
        assert_eq!(chosen_branch(&rows, "s", Some("s")).unwrap(), "s");
        assert_eq!(chosen_branch(&[], "s", None).unwrap(), "s");
        assert_eq!(
            chosen_branch(&rows, "s", Some("x")).unwrap_err().status,
            404
        );
    }
}
