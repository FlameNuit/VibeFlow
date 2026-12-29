//! Endpoints of the original API that the screens of VibeFlow do not call: programs written for
//! the original use them (`API_REST.md` §8).

use crate::auth::{User, find_api_key};
use crate::crud::{Qs, missing_id, owned, required};
use crate::error::{ApiError, ApiResult};
use crate::predict::workspace_variables;
use crate::services::HostServices;
use crate::state::{AppState, obj};
use crate::{docstore, flows, sso, team, workspaces};
use axum::Json;
use axum::extract::{Path, Query as Params, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde_json::{Map, Value, json};
use vibeflow_auth::ROLE_MEMBER;
use vibeflow_db::{Cond, Query, json_col, schema, str_col};
use vibeflow_flow_model::agentflow::node_color;
use vibeflow_flow_model::icons::{icon_path, node_icon};
use vibeflow_llm::ChatMessage;
use vibeflow_node_api::runtime::{CancellationToken, RuntimeServices};

type Row = Map<String, Value>;

/// Route called without its identifier: the permission, then 412.
pub async fn without_id(user: User, permissions: &str) -> ApiError {
    if permissions.is_empty() || user.need(permissions).is_ok() {
        missing_id().await
    } else {
        ApiError::forbidden()
    }
}

// ------------------------------------------------------------------ icons

/// The marks of the vendors are not shipped: the icons are generic.
fn svg(name: &str, color: &str) -> Response {
    let picture = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 40 40"><rect width="40" height="40" rx="10" fill="{color}"/><path transform="translate(8 8)" d="{}" fill="none" stroke="#fff" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/></svg>"##,
        icon_path(name)
    );
    let headers = [
        (header::CONTENT_TYPE, "image/svg+xml"),
        (header::CACHE_CONTROL, "public, max-age=86400"),
    ];
    (headers, picture).into_response()
}

pub async fn node_picture(
    State(s): State<AppState>,
    Path(name): Path<String>,
) -> ApiResult<Response> {
    match s.node(&name) {
        Some(n) => Ok(svg(node_icon(&n.name), node_color(&n.name))),
        None => Err(ApiError::not_found(format!("Node {name} not found"))),
    }
}

pub async fn credential_picture(
    State(s): State<AppState>,
    Path(name): Path<String>,
) -> ApiResult<Response> {
    if s.credentials.iter().any(|c| c.name == name) {
        Ok(svg("key", "#607d8b"))
    } else {
        Err(ApiError::not_found(format!("Credential {name} not found")))
    }
}

// ------------------------------------------------------------------ messages

/// `POST /chatmessage[/:id]`: adds a message to a conversation, without running the agentflow.
pub async fn message_create(
    State(s): State<AppState>,
    user: User,
    id: Option<Path<String>>,
    Json(b): Json<Row>,
) -> ApiResult {
    user.need("agentflows:create,agentflows:update,chatflows:create,chatflows:update")?;
    let flow = match id {
        Some(Path(id)) => id,
        None => required(&b, "chatflowid")?,
    };
    owned(&s, &schema::CHAT_FLOW, &user, &flow, "Chatflow").await?;
    let role = required(&b, "role")?;
    if !matches!(role.as_str(), "userMessage" | "apiMessage") {
        return Err(ApiError::bad_request("Invalid role"));
    }
    let text = |k: &str| b.get(k).and_then(Value::as_str).filter(|v| !v.is_empty());
    let chat = text("chatId").map_or_else(vibeflow_core::new_id, str::to_string);
    let kind = text("chatType").unwrap_or("INTERNAL");
    if !matches!(kind, "INTERNAL" | "EXTERNAL") {
        return Err(ApiError::bad_request("Invalid chatType"));
    }
    let mut row = obj([
        ("role", json!(role)),
        ("content", json!(text("content").unwrap_or(""))),
        ("chatflowid", json!(flow)),
        ("chatType", json!(kind)),
        ("sessionId", json!(text("sessionId").unwrap_or(&chat))),
        ("chatId", json!(chat)),
    ]);
    // `fileUploads` is left out: it designates stored files, that only an upload creates.
    for k in [
        "sourceDocuments",
        "usedTools",
        "artifacts",
        "fileAnnotations",
        "agentReasoning",
        "action",
        "memoryType",
        "leadEmail",
        "followUpPrompts",
        "createdDate",
    ] {
        if let Some(v) = b.get(k).filter(|v| !v.is_null()) {
            row.insert(k.into(), v.clone());
        }
    }
    let row = s.db.insert(&schema::CHAT_MESSAGE, row).await?;
    Ok(Json(Value::Object(row)))
}

// ------------------------------------------------------------------ nodes and tools

/// `POST /node-config`: parameters of one node, given as the `data` of a flow, that a call may change.
pub async fn node_config(State(s): State<AppState>, _: User, Json(b): Json<Value>) -> ApiResult {
    let name = b["name"].as_str().unwrap_or("");
    let node = s
        .node(name)
        .ok_or_else(|| ApiError::not_found(format!("Node {name} not found")))?;
    let label = b["label"].as_str().unwrap_or(&node.label);
    let id = b["id"].as_str().map_or(format!("{name}_0"), str::to_string);
    let inputs = b["inputs"].as_object().cloned().unwrap_or_default();
    Ok(Json(json!(flows::node_parameters(
        label,
        &id,
        &node.inputs,
        &inputs
    ))))
}

/// `POST /node-custom-function` `{javascriptFunction, …values}`: the values are read as `$name`.
pub async fn custom_function(
    State(s): State<AppState>,
    user: User,
    Json(b): Json<Row>,
) -> ApiResult {
    user.need("chatflows:create,chatflows:update,agentflows:create,agentflows:update")?;
    let code = required(&b, "javascriptFunction")?;
    let given = match b.get("functionInputVariables") {
        Some(Value::Object(m)) => m.clone(),
        Some(Value::String(t)) => serde_json::from_str(t)
            .map_err(|e| ApiError::bad_request(format!("Invalid functionInputVariables: {e}")))?,
        _ => Map::new(),
    };
    let mut sandbox = Map::new();
    for (k, v) in b.iter().chain(&given) {
        if !matches!(k.as_str(), "javascriptFunction" | "functionInputVariables") {
            sandbox.insert(format!("${}", k.trim_start_matches('$')), v.clone());
        }
    }
    let vars = if user.need("variables:view").is_ok() {
        workspace_variables(&s, user.ws()).await?
    } else {
        Map::new()
    };
    sandbox.insert("$vars".into(), Value::Object(vars));
    let services = HostServices {
        state: s.clone(),
        workspace_id: user.ws().into(),
        project_dir: None,
        cancel: CancellationToken::new(),
        depth: 0,
    };
    let result = services.run_javascript(&code, sandbox).await;
    let failed = |e| ApiError::new(500, format!("Error running custom function: {e}"));
    Ok(Json(result.map_err(failed)?))
}

/// `GET /fetch-links?url&relativeLinksMethod&limit`: pages that a web loader would read.
pub async fn links(_: User, Params(q): Qs) -> ApiResult {
    let get = |k: &str| {
        q.get(k)
            .filter(|v| !v.is_empty())
            .ok_or_else(|| ApiError::new(412, format!("{k} not provided")))
    };
    let (url, method, limit) = (get("url")?, get("relativeLinksMethod")?, get("limit")?);
    let limit = limit
        .parse()
        .map_err(|_| ApiError::bad_request("limit must be a positive number"))?;
    if !matches!(method.as_str(), "webCrawl" | "scrapeXMLSitemap") {
        return Err(ApiError::bad_request("Invalid relativeLinksMethod"));
    }
    let links = vibeflow_rag::links(url, method, limit).await?;
    Ok(Json(json!({"status": "OK", "links": links})))
}

// ------------------------------------------------------------------ document stores

/// `GET /document-store/store-configs/:id/:loaderId`: parameters that `overrideConfig` can change
/// when documents are sent by the API.
pub async fn store_configs(
    State(s): State<AppState>,
    user: User,
    Path((id, loader)): Path<(String, String)>,
) -> ApiResult {
    user.need("documentStores:view")?;
    let store = owned(&s, &schema::DOCUMENT_STORE, &user, &id, "Document store").await?;
    let loaders = json_col(&store, "loaders").unwrap_or_default();
    let loader = (loaders.as_array().into_iter().flatten())
        .find(|l| l["id"] == loader)
        .ok_or_else(|| ApiError::not_found(format!("Document loader {loader} not found")))?;
    let object = |v: &Value| match v {
        Value::Object(m) => m.clone(),
        Value::String(t) => serde_json::from_str(t).unwrap_or_default(),
        _ => Map::new(),
    };
    let mut parts = vec![
        (loader["loaderId"].clone(), object(&loader["loaderConfig"])),
        (
            loader["splitterId"].clone(),
            object(&loader["splitterConfig"]),
        ),
    ];
    for k in ["vectorStoreConfig", "embeddingConfig"] {
        let c = json_col(&store, k).unwrap_or_default();
        parts.push((c["name"].clone(), object(&c["config"])));
    }
    let mut out = vec![];
    for (name, config) in parts {
        let Some(n) = name.as_str().and_then(|n| s.node(n)) else {
            continue;
        };
        let node = format!("{}_0", n.name);
        for p in n.inputs.iter().filter(|p| p.param_type == "file") {
            let kind = p.extra.get("fileType").cloned().unwrap_or(json!("file"));
            out.push(json!({"node": n.label, "nodeId": node, "label": p.label, "name": "files", "type": kind}));
        }
        out.extend(flows::node_parameters(&n.label, &node, &n.inputs, &config));
    }
    Ok(Json(json!(out)))
}

/// `POST /document-store/generate-tool-desc/:id` `{selectedChatModel: {name, inputs}}`
pub async fn tool_description(
    State(s): State<AppState>,
    user: User,
    Path(id): Path<String>,
    Json(b): Json<Value>,
) -> ApiResult {
    user.need("documentStores:view")?;
    owned(&s, &schema::DOCUMENT_STORE, &user, &id, "Document store").await?;
    let first = Query::new()
        .eq("storeId", id.as_str())
        .order("chunkNo", false)
        .limit(4);
    let chunks =
        s.db.find(&schema::DOCUMENT_STORE_FILE_CHUNK, &first)
            .await?;
    if chunks.is_empty() {
        return Err(ApiError::not_found(format!(
            "The document store {id} has no chunk"
        )));
    }
    let chosen = &b["selectedChatModel"];
    if chosen["name"].as_str().unwrap_or("").is_empty() {
        return Err(ApiError::bad_request("selectedChatModel is required"));
    }
    let mut config = chosen["inputs"]
        .as_object()
        .or_else(|| chosen["config"].as_object())
        .cloned()
        .unwrap_or_default();
    if let Some(c) = chosen["credential"].as_str().filter(|c| !c.is_empty()) {
        config.insert("credential".into(), json!(c));
    }
    let model = json!({"name": chosen["name"], "config": config});
    let model = crate::services::chat_model(&s, user.ws(), &model)
        .await
        .map_err(ApiError::bad_request)?;
    let texts: Vec<&str> = chunks.iter().map(|c| str_col(c, "pageContent")).collect();
    let messages = vec![
        ChatMessage::system(
            "An assistant can search a collection of documents with a tool. From the extracts below, write the description of this tool: one or two sentences that say what the documents are about and when to search them. Answer with the description only.",
        ),
        ChatMessage::user(texts.join("\n")),
    ];
    let cancel = CancellationToken::new();
    let content = docstore::pipeline::ask(model.as_ref(), messages, None, &cancel).await?;
    Ok(Json(json!({"content": content.trim()})))
}

/// `PATCH /upsert-history` `{ids}`: removes entries of the stores of the workspace.
pub async fn history_delete(
    State(s): State<AppState>,
    user: User,
    Json(b): Json<Value>,
) -> ApiResult {
    user.need("documentStores:upsert-config")?;
    let ids: Vec<Value> = (b["ids"].as_array().into_iter().flatten())
        .filter(|i| i.as_str().is_some_and(|i| !i.is_empty()))
        .cloned()
        .collect();
    if ids.is_empty() {
        return Err(ApiError::bad_request("ids are required"));
    }
    let mine = Query::new().eq("workspaceId", user.ws());
    let stores = s.db.find(&schema::DOCUMENT_STORE, &mine).await?;
    let stores: Vec<Value> = stores.iter().map(|r| r["id"].clone()).collect();
    if stores.is_empty() {
        return Ok(crate::crud::deleted(0));
    }
    let q = Query::new()
        .cond(Cond::In("id", ids))
        .cond(Cond::In("chatflowid", stores));
    let n = s.db.delete_where(&schema::UPSERT_HISTORY, &q).await?;
    Ok(crate::crud::deleted(n))
}

// ------------------------------------------------------------------ keys and log

/// `GET /verify/apikey/:apikey`: public, as in the original. It only confirms a key already known.
pub async fn verify_key(
    State(s): State<AppState>,
    Path(key): Path<String>,
) -> ApiResult<&'static str> {
    match find_api_key(&s, &key).await? {
        Some(_) => Ok("OK"),
        None => Err(ApiError::unauthorized()),
    }
}

/// `POST /audit/login-activity` `{startDate?, endDate?, activityCodes?, pageNo}`
pub async fn login_activity(
    State(s): State<AppState>,
    user: User,
    Json(b): Json<Value>,
) -> ApiResult {
    const SIZE: i64 = 10;
    user.need("loginActivity:view")?;
    let day = |k: &str| -> Result<Option<chrono::NaiveDate>, ApiError> {
        let Some(t) = b[k].as_str().filter(|t| !t.is_empty()) else {
            return Ok(None);
        };
        t.get(..10)
            .and_then(|d| d.parse().ok())
            .map(Some)
            .ok_or_else(|| ApiError::bad_request(format!("Invalid {k}")))
    };
    let today = chrono::Utc::now().date_naive();
    let from = day("startDate")?.unwrap_or(today - chrono::Months::new(1));
    let to = day("endDate")?.unwrap_or(today);
    let mut q = Query::new()
        .cond(Cond::Gte(
            "attemptedDateTime",
            json!(format!("{from}T00:00:00.000Z")),
        ))
        .cond(Cond::Lte(
            "attemptedDateTime",
            json!(format!("{to}T23:59:59.999Z")),
        ))
        .order("attemptedDateTime", true);
    let codes = b["activityCodes"].as_array().cloned().unwrap_or_default();
    if !codes.is_empty() {
        q = q.cond(Cond::In("activityCode", codes));
    }
    let page = b["pageNo"].as_i64().unwrap_or(1).max(1);
    let count = s.db.count(&schema::LOGIN_ACTIVITY, &q).await?;
    let rows = q.page(Some(page), Some(SIZE));
    let rows = s.db.find(&schema::LOGIN_ACTIVITY, &rows).await?;
    Ok(Json(
        json!({"data": rows, "count": count, "currentPage": page, "pageSize": SIZE}),
    ))
}

// ------------------------------------------------------------------ account and organization

fn public_user(u: &Row) -> Value {
    json!({"id": u["id"], "name": u["name"], "email": u["email"], "status": u["status"], "createdDate": u["createdDate"], "updatedDate": u["updatedDate"]})
}

/// `GET /user?id=|email=`: the caller, or somebody else for those who manage the users.
pub async fn user_get(State(s): State<AppState>, user: User, Params(q): Qs) -> ApiResult {
    let q = match (q.get("id"), q.get("email")) {
        (Some(id), _) => Query::new().eq("id", id.as_str()),
        (None, Some(e)) => Query::new().eq("email", e.trim().to_lowercase()),
        _ => Query::new().eq("id", user.0.id.as_str()),
    };
    let found = s.db.find_one(&schema::USER, &q).await?;
    if found.as_ref().is_none_or(|u| u["id"] != user.0.id) {
        user.need("users:manage")?;
    }
    let u = found.ok_or_else(|| ApiError::not_found("User Not Found"))?;
    Ok(Json(public_user(&u)))
}

/// `PUT /user`: everybody changes their own profile only (RG-21-1).
pub async fn user_update(
    s: State<AppState>,
    user: User,
    h: HeaderMap,
    Json(b): Json<Value>,
) -> ApiResult {
    if b["id"] != user.0.id {
        return Err(ApiError::forbidden());
    }
    let given = |k: &str| b[k].as_str().is_some_and(|v| !v.is_empty());
    if given("newPassword") && b["newPassword"] != b["confirmPassword"] {
        return Err(ApiError::bad_request("Passwords do not match"));
    }
    crate::auth::update_me(s, user, h, Json(b)).await
}

/// `POST /user` `{name, email, credential}`: an account that belongs to nothing yet.
pub async fn user_create(
    State(s): State<AppState>,
    user: User,
    Json(b): Json<Row>,
) -> ApiResult<Response> {
    user.need("users:manage")?;
    let email = required(&b, "email")?.to_lowercase();
    if !vibeflow_auth::is_valid_email(&email) || email.len() > 255 {
        return Err(ApiError::bad_request("Invalid email address"));
    }
    let name = required(&b, "name")?;
    if name.chars().count() > 100 {
        return Err(ApiError::bad_request("Name is too long"));
    }
    let password = str_col(&b, "credential").to_string();
    vibeflow_auth::validate_password(&password).map_err(ApiError::bad_request)?;
    let _guard = s.exclusive("accounts").await?;
    let same = Query::new().eq("email", email.as_str());
    if s.db.count(&schema::USER, &same).await? > 0 {
        return Err(ApiError::bad_request("User Email Already Exists"));
    }
    let rounds = s.cfg.password_salt_hash_rounds;
    let hash =
        tokio::task::spawn_blocking(move || vibeflow_crypto::hash_password(&password, rounds))
            .await
            .map_err(ApiError::internal)?
            .map_err(ApiError::internal)?;
    let row = obj([
        ("name", json!(name)),
        ("email", json!(email)),
        ("credential", json!(hash)),
        ("status", json!("active")),
        ("createdBy", json!(user.0.id)),
        ("updatedBy", json!(user.0.id)),
    ]);
    let row = s.db.insert(&schema::USER, row).await?;
    Ok((StatusCode::CREATED, Json(public_user(&row))).into_response())
}

fn public_organization(o: &Row) -> Value {
    json!({"id": o["id"], "name": o["name"], "createdDate": o["createdDate"], "updatedDate": o["updatedDate"]})
}

async fn organization(s: &AppState, user: &User) -> Result<Row, ApiError> {
    let id = &user.0.active_organization_id;
    let found = s.db.get(&schema::ORGANIZATION, id).await?;
    found.ok_or_else(|| ApiError::not_found("Organization Not Found"))
}

/// `GET /organization?id=`: that of the caller, the only one.
pub async fn organization_get(State(s): State<AppState>, user: User, Params(q): Qs) -> ApiResult {
    let o = organization(&s, &user).await?;
    if q.get("id").is_some_and(|id| o["id"] != *id) {
        return Err(ApiError::not_found("Organization Not Found"));
    }
    Ok(Json(public_organization(&o)))
}

pub async fn organization_update(
    State(s): State<AppState>,
    user: User,
    Json(b): Json<Row>,
) -> ApiResult {
    if !user.0.is_organization_admin {
        return Err(ApiError::forbidden());
    }
    let o = organization(&s, &user).await?;
    if b.get("id").is_some_and(|id| *id != o["id"]) {
        return Err(ApiError::not_found("Organization Not Found"));
    }
    let name = required(&b, "name")?;
    if name.chars().count() > 100 {
        return Err(ApiError::bad_request("Name is too long"));
    }
    let new = obj([("name", json!(name)), ("updatedBy", json!(user.0.id))]);
    s.db.update(&schema::ORGANIZATION, str_col(&o, "id"), new)
        .await?;
    Ok(Json(public_organization(&organization(&s, &user).await?)))
}

/// `GET /organization/get-current-usage`: executions since the first day of the month and size of
/// the stored files, in MB. This edition has no quota: the limits are -1.
pub async fn usage(State(s): State<AppState>, user: User) -> ApiResult {
    fn size(dir: &std::path::Path) -> u64 {
        let l = std::fs::read_dir(dir).into_iter().flatten().flatten();
        l.map(|e| match e.metadata() {
            Ok(m) if m.is_dir() => size(&e.path()),
            Ok(m) => m.len(),
            Err(_) => 0,
        })
        .sum()
    }
    let org = &user.0.active_organization_id;
    let mine = Query::new().eq("organizationId", org.as_str());
    let spaces = s.db.find(&schema::WORKSPACE, &mine).await?;
    let ids = spaces.iter().map(|w| w["id"].clone()).collect();
    let month = chrono::Utc::now().format("%Y-%m-01T00:00:00.000Z");
    let q = Query::new()
        .cond(Cond::In("workspaceId", ids))
        .cond(Cond::Gte("createdDate", json!(month.to_string())));
    let runs = s.db.count(&schema::EXECUTION, &q).await?;
    let dir = s.cfg.blob_storage_path.join(org);
    let bytes = tokio::task::spawn_blocking(move || size(&dir))
        .await
        .map_err(ApiError::internal)?;
    let mb = (bytes as f64 / 1_048_576.0 * 100.0).round() / 100.0;
    Ok(Json(json!({
        "predictions": {"usage": runs, "limit": -1},
        "storage": {"usage": mb, "limit": -1},
    })))
}

/// `POST /organizationuser` `{userId}`: adds an existing account to the organization.
pub async fn organization_user_create(
    State(s): State<AppState>,
    user: User,
    Json(b): Json<Row>,
) -> ApiResult<Response> {
    user.need("users:manage")?;
    let org = user.0.active_organization_id.as_str();
    if b.get("organizationId").is_some_and(|o| o != org) {
        return Err(ApiError::not_found("Organization Not Found"));
    }
    let id = required(&b, "userId")?;
    if s.db.get(&schema::USER, &id).await?.is_none() {
        return Err(ApiError::not_found("User Not Found"));
    }
    let known = Query::new()
        .eq("organizationId", org)
        .eq("userId", id.as_str());
    if s.db.count(&schema::ORGANIZATION_USER, &known).await? > 0 {
        return Err(ApiError::bad_request("Organization User Already Exists"));
    }
    let role = team::general_role(&s, org, ROLE_MEMBER).await?;
    let row = obj([
        ("organizationId", json!(org)),
        ("userId", json!(id)),
        ("roleId", role["id"].clone()),
        ("status", json!("active")),
        ("createdBy", json!(user.0.id)),
        ("updatedBy", json!(user.0.id)),
    ]);
    let row = s.db.insert(&schema::ORGANIZATION_USER, row).await?;
    Ok((StatusCode::CREATED, Json(row)).into_response())
}

/// `POST /workspaceuser` `{workspaceId, userId, roleId}`: adds a member of the organization.
pub async fn workspace_user_create(
    State(s): State<AppState>,
    user: User,
    Json(b): Json<Row>,
) -> ApiResult<Response> {
    user.need("workspace:add-user")?;
    let (ws, id) = (required(&b, "workspaceId")?, required(&b, "userId")?);
    let (_, actor) = workspaces::acting(&s, &user, &ws, "workspace:add-user").await?;
    let role = team::grantable_role(&s, &actor, str_col(&b, "roleId")).await?;
    let member = Query::new()
        .eq("organizationId", actor.active_organization_id.as_str())
        .eq("userId", id.as_str());
    let member = s.db.find_one(&schema::ORGANIZATION_USER, &member).await?;
    let member = member.ok_or_else(|| ApiError::not_found("Organization User Not Found"))?;
    if str_col(&member, "status") == "disable" {
        return Err(ApiError::bad_request("This user is inactive"));
    }
    let known = Query::new()
        .eq("workspaceId", ws.as_str())
        .eq("userId", id.as_str());
    if s.db.count(&schema::WORKSPACE_USER, &known).await? > 0 {
        return Err(ApiError::bad_request("Workspace User Already Exists"));
    }
    let role = str_col(&role, "id");
    workspaces::join(&s, &ws, &id, role, "invited", &user.0.id).await?;
    let row = json!({"workspaceId": ws, "userId": id, "roleId": role, "status": "invited"});
    Ok((StatusCode::CREATED, Json(row)).into_response())
}

/// `POST /loginmethod`: the same body as the update, that creates what is missing.
pub async fn login_method_create(
    s: State<AppState>,
    user: User,
    b: Json<Value>,
) -> ApiResult<Response> {
    Ok((StatusCode::CREATED, sso::save(s, user, b).await?).into_response())
}
