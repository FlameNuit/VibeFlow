//! Document stores (`FONCTIONNALITES/11_DOCUMENT_STORES.md`): loaders, chunks, vector index and
//! search. The index skips what did not change, like a record manager.
//!
//! Version 1 stores work as in the original product. Version 2 stores are hybrid
//! (`RAG_HYBRIDE_GRAPHE_CONNAISSANCES.md`): see the submodules.

mod external;
mod graph;
mod hybrid;
mod jobs;
pub(crate) mod pipeline;

pub use external::test as vector_test;
pub use graph::{engines, node, search, stats, subgraph, test_connection};
pub use hybrid::test as rag_test;
pub use jobs::{
    close_interrupted, control, control_asked, events, get as job_get, list as job_list, open_jobs,
    run_job,
};

use crate::auth::User;
use crate::cluster::Exclusive;
use crate::crud::{Qs, deleted, list, paging, required, strip_protected};
use crate::error::{ApiError, ApiResult};
use crate::predict::workspace_variables;
use crate::services::{HostServices, credential_data};
use crate::state::{AppState, obj};
use crate::workspaces::{CREDENTIAL, with_shared};
use axum::Json;
use axum::extract::{FromRequest, Multipart, Path, Query as Params, Request, State};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use futures::FutureExt;
use jobs::Job;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;
use vibeflow_db::{Cond, Query, json_col, now_db, schema, str_col};
use vibeflow_llm::embeddings::create_embeddings;
use vibeflow_node_api::Document;
use vibeflow_node_api::runtime::{CancellationToken, RuntimeServices};
use vibeflow_rag::{RagError, SourceFile, file_field};
use vibeflow_vectorstores::Point;

const VIEW: &str = "documentStores:view";
pub const PROCESS: &str = "documentStores:preview-process";
const CONFIG: &str = "documentStores:upsert-config";
const EDIT: &str = "documentStores:create,documentStores:update";
const PAGE: i64 = 50;
/// Texts sent in one request to the embedding model.
const BATCH: usize = 32;
const STORED: &str = "FILE-STORAGE::";

type Row = Map<String, Value>;

impl From<RagError> for ApiError {
    fn from(e: RagError) -> Self {
        Self::bad_request(e.to_string())
    }
}

fn text<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or("")
}

// ------------------------------------------------------------------ work in progress

/// Stores and loaders handled by this process. A status written before a crash is not trusted.
/// What this process keeps in memory about the document stores.
#[derive(Default)]
pub struct InMemory {
    /// Stores and loaders processed here.
    running: Mutex<HashSet<String>>,
    /// Those processed by other processes, as read with the last row of their store.
    elsewhere: Mutex<HashSet<String>>,
    jobs: jobs::Active,
    /// Indexes of the last searched stores.
    indexes: Mutex<HashMap<String, Arc<Vec<Vector>>>>,
    graphs: graph::Graphs,
}

fn guard<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn is_running(s: &AppState, id: &str) -> bool {
    guard(&s.docs.running).contains(id) || guard(&s.docs.elsewhere).contains(id)
}

fn lock_of(id: &str) -> String {
    format!("documents:{id}")
}

/// Reads which of these stores, and of their loaders, are processed by the other processes.
async fn look_elsewhere(s: &AppState, rows: &[Row]) -> Result<(), ApiError> {
    let Some(q) = &s.queue else { return Ok(()) };
    let ids: Vec<String> = rows
        .iter()
        .flat_map(|r| {
            let l = loaders(r);
            let l: Vec<String> = l.iter().map(|l| text(l, "id").to_string()).collect();
            l.into_iter().chain([str_col(r, "id").to_string()])
        })
        .collect();
    let names: Vec<String> = ids.iter().map(|i| lock_of(i)).collect();
    let held = q.held(&names).await;
    let held = held.map_err(crate::cluster::unavailable)?;
    let here = guard(&s.docs.running).clone();
    let mut m = guard(&s.docs.elsewhere);
    for (id, held) in ids.into_iter().zip(held) {
        if held && !here.contains(&id) {
            m.insert(id);
        } else {
            m.remove(&id);
        }
    }
    Ok(())
}

struct Running {
    s: AppState,
    id: String,
    turn: Option<Exclusive>,
}

impl Running {
    async fn start(s: &AppState, id: &str) -> Result<Self, ApiError> {
        let turn = s
            .try_exclusive(&lock_of(id), "")
            .await?
            .ok_or_else(|| ApiError::new(409, "Already being processed: wait for the end"))?;
        guard(&s.docs.running).insert(id.to_string());
        Ok(Self {
            s: s.clone(),
            id: id.to_string(),
            turn: Some(turn),
        })
    }

    /// The other processes see the end before what follows.
    async fn end(mut self) {
        let turn = self.turn.take();
        drop(self);
        if let Some(t) = turn {
            t.release().await;
        }
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        guard(&self.s.docs.running).remove(&self.id);
    }
}

/// Continues when the browser leaves the page.
async fn detached<T: Send + 'static>(
    f: impl Future<Output = Result<T, ApiError>> + Send + 'static,
) -> Result<T, ApiError> {
    tokio::spawn(f)
        .await
        .unwrap_or_else(|e| Err(ApiError::internal(e)))
}

// ------------------------------------------------------------------ stores

fn loaders(row: &Row) -> Vec<Value> {
    json_col(row, "loaders")
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default()
}

/// Status, number of chunks and of characters, loaders as shown to the user.
fn state_of(s: &AppState, row: &Row) -> (&'static str, i64, i64, Vec<Value>) {
    let mut all = loaders(row);
    for l in &mut all {
        if is_running(s, text(l, "id")) {
            l["status"] = json!("SYNCING");
        } else if text(l, "status") == "SYNCING" {
            l["status"] = json!("STALE");
        }
    }
    let sum = |k: &str| all.iter().filter_map(|l| l[k].as_i64()).sum();
    let status = if is_running(s, str_col(row, "id")) {
        "UPSERTING"
    } else if all.is_empty() {
        "EMPTY"
    } else if str_col(row, "status") == "STALE" || all.iter().any(|l| text(l, "status") != "SYNC") {
        "STALE"
    } else if str_col(row, "status") == "UPSERTED" {
        "UPSERTED"
    } else {
        "SYNC"
    };
    (status, sum("totalChunks"), sum("totalChars"), all)
}

/// Two indexes, versions of the sources and fixed splitter.
fn is_hybrid(row: &Row) -> bool {
    row["pipelineVersion"].as_i64().unwrap_or(1) >= 2
}

/// The indexes of a hybrid store do not match its sources any more.
async fn set_stale(s: &AppState, store: &str) -> Result<(), ApiError> {
    mark_stale(&s.db, store).await
}

async fn mark_stale(db: &vibeflow_db::Db, store: &str) -> Result<(), ApiError> {
    let Some(row) = db.get(&schema::DOCUMENT_STORE, store).await? else {
        return Ok(());
    };
    if is_hybrid(&row) {
        let mut up = obj([("status", json!("STALE"))]);
        if str_col(&row, "kgStatus") == "BUILDING" {
            up.insert("kgStatus".into(), json!("STALE"));
        }
        db.update(&schema::DOCUMENT_STORE, store, up).await?;
    }
    Ok(())
}

/// Flows of the workspace: `(id, name, flowData)`.
async fn flows(s: &AppState, ws: &str) -> Result<Vec<Row>, ApiError> {
    Ok(s.db
        .find(&schema::CHAT_FLOW, &Query::new().eq("workspaceId", ws))
        .await?)
}

fn store_out(s: &AppState, mut row: Row, flows: &[Row]) -> Value {
    let (status, chunks, chars, loaders) = state_of(s, &row);
    let id = str_col(&row, "id").to_string();
    let used: Vec<Value> = flows
        .iter()
        .filter(|f| str_col(f, "flowData").contains(&id))
        .map(|f| json!({"id": f["id"], "name": f["name"]}))
        .collect();
    for k in [
        "vectorStoreConfig",
        "embeddingConfig",
        "recordManagerConfig",
        "kgConfig",
        "retrievalConfig",
    ] {
        let v = json_col(&row, k).unwrap_or(Value::Null);
        row.insert(k.into(), v);
    }
    row.extend(obj([
        ("status", json!(status)),
        ("totalChunks", json!(chunks)),
        ("totalChars", json!(chars)),
        ("loaders", json!(loaders)),
        ("whereUsed", json!(used)),
    ]));
    Value::Object(row)
}

async fn store(s: &AppState, ws: &str, id: &str) -> Result<Row, ApiError> {
    let q = Query::new().eq("id", id).eq("workspaceId", ws);
    let row = s.db.find_one(&schema::DOCUMENT_STORE, &q).await?;
    let row = row.ok_or_else(|| ApiError::not_found(format!("Document store {id} not found")))?;
    look_elsewhere(s, std::slice::from_ref(&row)).await?;
    Ok(row)
}

async fn out(s: &AppState, ws: &str, id: &str) -> ApiResult {
    let row = store(s, ws, id).await?;
    Ok(Json(store_out(s, row, &flows(s, ws).await?)))
}

pub async fn stores(State(s): State<AppState>, user: User, Params(q): Qs) -> ApiResult {
    user.need(VIEW)?;
    let flows = flows(&s, user.ws()).await?;
    let query = Query::new()
        .eq("workspaceId", user.ws())
        .order("updatedDate", true);
    if s.queue.is_some() {
        look_elsewhere(&s, &s.db.find(&schema::DOCUMENT_STORE, &query).await?).await?;
    }
    list(&s, &schema::DOCUMENT_STORE, query, paging(&q)?, |r| {
        store_out(&s, r, &flows)
    })
    .await
}

async fn new_store(s: &AppState, ws: &str, b: &Map<String, Value>) -> Result<Row, ApiError> {
    // `pipelineVersion: 1` keeps the original behaviour: own splitter, vector search only.
    let version = match b.get("pipelineVersion").and_then(Value::as_i64) {
        Some(1) => 1,
        None | Some(2) => 2,
        Some(_) => return Err(ApiError::bad_request("pipelineVersion must be 1 or 2")),
    };
    let row = obj([
        ("pipelineVersion", json!(version)),
        (
            "kgEngine",
            json!(if version == 1 { "none" } else { "redb" }),
        ),
        ("name", json!(required(b, "name")?)),
        (
            "description",
            b.get("description").cloned().unwrap_or(Value::Null),
        ),
        ("loaders", json!("[]")),
        ("whereUsed", json!("[]")),
        ("status", json!("EMPTY")),
        ("workspaceId", json!(ws)),
    ]);
    Ok(s.db.insert(&schema::DOCUMENT_STORE, row).await?)
}

pub async fn store_create(
    State(s): State<AppState>,
    user: User,
    Json(b): Json<Map<String, Value>>,
) -> ApiResult {
    user.need("documentStores:create")?;
    let row = new_store(&s, user.ws(), &b).await?;
    Ok(Json(store_out(&s, row, &[])))
}

pub async fn store_get(State(s): State<AppState>, user: User, Path(id): Path<String>) -> ApiResult {
    user.need("documentStores:view,documentStores:update,documentStores:delete")?;
    out(&s, user.ws(), &id).await
}

pub async fn store_update(
    State(s): State<AppState>,
    user: User,
    Path(id): Path<String>,
    Json(b): Json<Map<String, Value>>,
) -> ApiResult {
    user.need(EDIT)?;
    store(&s, user.ws(), &id).await?;
    let mut changes = strip_protected(b);
    changes.retain(|k, _| k == "name" || k == "description");
    if changes.contains_key("name") {
        required(&changes, "name")?;
    }
    s.db.update(&schema::DOCUMENT_STORE, &id, changes).await?;
    out(&s, user.ws(), &id).await
}

pub async fn store_delete(
    State(s): State<AppState>,
    user: User,
    Path(id): Path<String>,
) -> ApiResult {
    user.need("documentStores:delete")?;
    let row = store(&s, user.ws(), &id).await?;
    Ok(deleted(remove_store(&s, user.ws(), &row).await?))
}

/// Refused while the store is being processed.
pub async fn idle(s: &AppState, row: &Row) -> Result<(), ApiError> {
    let turn = jobs::reserve(s, str_col(row, "id")).await?;
    look_elsewhere(s, std::slice::from_ref(row)).await?;
    let run = all_idle(s, row).await;
    if let Ok(run) = run {
        run.end().await;
        turn.release().await;
        return Ok(());
    }
    run.map(|_| ())
}

/// Deletes a store with its chunks, its vectors, its graph and its files.
pub async fn remove_store(s: &AppState, ws: &str, row: &Row) -> Result<u64, ApiError> {
    let id = str_col(row, "id").to_string();
    let _turn = jobs::reserve(s, &id).await?;
    let _all = all_idle(s, row).await?;
    if is_hybrid(row) {
        graph::forget_store(s, ws, row).await;
        pipeline::forget_store(s, row).await?;
    }
    let q = Query::new().eq("storeId", id.as_str());
    // A database that does not answer does not prevent the deletion.
    if let Some(w) = external::leave(s, ws, row).await? {
        tracing::warn!("store {id} deleted: {w}");
    }
    s.db.delete_where(&schema::DOCUMENT_STORE_FILE_CHUNK, &q)
        .await?;
    s.db.delete_where(
        &schema::UPSERT_HISTORY,
        &Query::new().eq("chatflowid", id.as_str()),
    )
    .await?;
    remove_files(&files_dir(s, &id));
    forget(s, &id);
    Ok(s.db.delete(&schema::DOCUMENT_STORE, &id).await?)
}

/// Reserves the store; refused while one of its loaders is being processed.
async fn all_idle(s: &AppState, row: &Row) -> Result<Running, ApiError> {
    if loaders(row).iter().any(|l| is_running(s, text(l, "id"))) {
        return Err(ApiError::new(
            409,
            "A loader is being processed: wait for the end",
        ));
    }
    Running::start(s, str_col(row, "id")).await
}

// ------------------------------------------------------------------ files of the loaders

/// `store` and `loader` are identifiers made by this server, never texts of a request.
fn files_dir(s: &AppState, store: &str) -> PathBuf {
    s.cfg.blob_storage_path.join("docustore").join(store)
}

fn remove_files(dir: &std::path::Path) {
    if dir.is_dir()
        && let Err(e) = std::fs::remove_dir_all(dir)
    {
        tracing::warn!("files not deleted: {e}");
    }
}

/// Name that is valid on every system and stays in its folder.
fn file_name(name: &str) -> String {
    let n: String = name
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("")
        .chars()
        .map(|c| {
            if c.is_control() || "<>:\"|?*".contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect();
    let n = n.trim().trim_end_matches('.');
    if n.is_empty() {
        "file".into()
    } else {
        n.chars()
            .rev()
            .take(150)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect()
    }
}

fn data_url(name: &str, mime: &str, data: &[u8]) -> String {
    format!("data:{mime};base64,{},filename:{name}", BASE64.encode(data))
}

/// Values of a file field: one text, a list, or the JSON text of a list.
fn file_values(v: &Value) -> Vec<String> {
    match v {
        Value::Array(a) => a
            .iter()
            .filter_map(|x| x.as_str().map(str::to_string))
            .collect(),
        Value::String(t) if t.starts_with('[') => serde_json::from_str(t).unwrap_or_default(),
        Value::String(t) if !t.is_empty() => vec![t.clone()],
        _ => vec![],
    }
}

/// `data:<mime>;base64,<data>,filename:<name>`
fn uploads(v: &Value) -> Result<Vec<(String, SourceFile)>, ApiError> {
    let mut names = HashSet::new();
    file_values(v)
        .iter()
        .filter_map(|t| t.strip_prefix("data:"))
        .map(|t| {
            let bad = || ApiError::bad_request("Invalid file");
            let (head, rest) = t.split_once(',').ok_or_else(bad)?;
            let (data, name) = rest.split_once(",filename:").unwrap_or((rest, "file"));
            let mut name = file_name(name);
            while !names.insert(name.to_lowercase()) {
                name.insert(0, '_');
            }
            let mime = head.split(';').next().unwrap_or("").to_string();
            let data = BASE64.decode(data).map_err(|_| bad())?;
            Ok((mime, SourceFile { name, data }))
        })
        .collect()
}

/// Files already stored for this loader.
fn stored(config: &Map<String, Value>, field: &str) -> Vec<String> {
    config
        .get(field)
        .and_then(Value::as_str)
        .and_then(|t| t.strip_prefix(STORED))
        .map(|t| file_values(&json!(t)))
        .unwrap_or_default()
}

// ------------------------------------------------------------------ loaders

/// Changes the loaders, one change at a time; the index must then be updated, hence the status.
async fn edit_loaders(
    s: &AppState,
    store: &str,
    f: impl FnOnce(&mut Vec<Value>),
) -> Result<(), ApiError> {
    let one = s.exclusive(&format!("loaders:{store}")).await?;
    let row =
        s.db.get(&schema::DOCUMENT_STORE, store)
            .await?
            .ok_or_else(|| ApiError::not_found(format!("Document store {store} not found")))?;
    let mut all = loaders(&row);
    f(&mut all);
    let changes = obj([
        ("loaders", json!(json!(all).to_string())),
        ("status", json!("SYNC")),
    ]);
    s.db.update(&schema::DOCUMENT_STORE, store, changes).await?;
    one.release().await;
    Ok(())
}

fn find_loader(row: &Row, id: &str) -> Option<Value> {
    loaders(row).into_iter().find(|l| text(l, "id") == id)
}

fn object(v: &Value) -> Map<String, Value> {
    match v {
        Value::Object(m) => m.clone(),
        Value::String(t) => serde_json::from_str(t).unwrap_or_default(),
        _ => Map::new(),
    }
}

/// Source files of a loader: those of the request, else those of the storage.
async fn source_files(
    s: &AppState,
    store: &str,
    loader: &str,
    kind: &str,
    config: &Map<String, Value>,
) -> Result<Vec<SourceFile>, ApiError> {
    let Some(field) = file_field(kind) else {
        return Ok(vec![]);
    };
    let sent = uploads(config.get(field).unwrap_or(&Value::Null))?;
    if !sent.is_empty() {
        return Ok(sent.into_iter().map(|f| f.1).collect());
    }
    let dir = files_dir(s, store).join(loader);
    let mut out = vec![];
    for name in stored(config, field) {
        let name = file_name(&name);
        let data = tokio::fs::read(dir.join(&name))
            .await
            .map_err(|_| ApiError::bad_request(format!("The file {name} is missing")))?;
        out.push(SourceFile { name, data });
    }
    Ok(out)
}

/// What a loader reads: its files, and the decrypted credential, which leaves the configuration.
async fn loader_input(
    s: &AppState,
    ws: &str,
    store: &str,
    loader: &str,
    kind: &str,
    config: &mut Map<String, Value>,
) -> Result<(Vec<SourceFile>, Map<String, Value>), ApiError> {
    let secret = take_credential(s, ws, config).await?;
    if kind == vibeflow_rag::FUNCTION {
        return Ok((vec![run_function(s, ws, config).await?], secret));
    }
    Ok((source_files(s, store, loader, kind, config).await?, secret))
}

/// Runs the function of a « Custom Document Loader »: its result, as JSON, takes the place of a file.
async fn run_function(
    s: &AppState,
    ws: &str,
    config: &Map<String, Value>,
) -> Result<SourceFile, ApiError> {
    let code = config
        .get("javascriptFunction")
        .and_then(Value::as_str)
        .filter(|c| !c.trim().is_empty())
        .ok_or_else(|| ApiError::bad_request("The function has no code"))?;
    let mut sandbox = Map::new();
    for (k, v) in object(config.get("functionInputVariables").unwrap_or(&Value::Null)) {
        sandbox.insert(format!("${}", k.trim_start_matches('$')), v);
    }
    let vars = workspace_variables(s, ws).await?;
    sandbox.insert("$vars".into(), Value::Object(vars));
    let services = HostServices {
        state: s.clone(),
        workspace_id: ws.into(),
        project_dir: None,
        cancel: CancellationToken::new(),
        depth: 0,
    };
    let v = services
        .run_javascript(code, sandbox)
        .await
        .map_err(|e| ApiError::bad_request(e.to_string()))?;
    Ok(SourceFile {
        name: "result.json".into(),
        data: v.to_string().into_bytes(),
    })
}

async fn chunks_of(
    s: &AppState,
    ws: &str,
    store: &str,
    loader: &Value,
) -> Result<(usize, Vec<Document>), ApiError> {
    let (kind, mut config) = (text(loader, "loaderId"), object(&loader["loaderConfig"]));
    let (files, secret) = loader_input(s, ws, store, text(loader, "id"), kind, &mut config).await?;
    let docs = vibeflow_rag::load(kind, &config, &secret, files).await?;
    let (splitter, conf) = (
        text(loader, "splitterId").to_string(),
        object(&loader["splitterConfig"]),
    );
    let n = docs.len();
    // Long texts take time: the other requests go on.
    let chunks = tokio::task::spawn_blocking(move || vibeflow_rag::split(docs, &splitter, &conf))
        .await
        .map_err(ApiError::internal)??;
    Ok((n, chunks))
}

/// Writes the loader (and its files) without reading its source.
async fn save_loader(s: &AppState, store: &Row, b: &Value) -> Result<Value, ApiError> {
    let store_id = str_col(store, "id");
    let kind = text(b, "loaderId");
    let node = s
        .node(kind)
        .filter(|n| n.category == "Document Loaders")
        .ok_or_else(|| ApiError::bad_request("Loader not configured"))?;
    let old = Some(text(b, "id"))
        .filter(|i| !i.is_empty())
        .map(|i| {
            find_loader(store, i)
                .ok_or_else(|| ApiError::not_found(format!("Document loader {i} not found")))
        })
        .transpose()?;
    let id = old
        .as_ref()
        .map_or_else(vibeflow_core::new_id, |l| text(l, "id").to_string());
    if is_running(s, &id) {
        return Err(ApiError::new(
            409,
            "Already being processed: wait for the end",
        ));
    }
    let mut config = object(&b["loaderConfig"]);
    let mut files = old
        .as_ref()
        .map(|l| l["files"].clone())
        .unwrap_or_else(|| json!([]));
    let mut source = vibeflow_rag::source_of(kind, &config);
    if let Some(field) = file_field(kind) {
        let sent = uploads(config.get(field).unwrap_or(&Value::Null))?;
        if !sent.is_empty() {
            let dir = files_dir(s, store_id).join(&id);
            remove_files(&dir);
            std::fs::create_dir_all(&dir)?;
            let mut list = vec![];
            for (mime, f) in &sent {
                std::fs::write(dir.join(&f.name), &f.data)?;
                list.push(json!({"id": vibeflow_core::new_id(), "name": f.name, "mimePrefix": mime, "size": f.data.len(), "status": "NEW", "uploaded": now_db()}));
            }
            files = json!(list);
            let names: Vec<&str> = sent.iter().map(|f| f.1.name.as_str()).collect();
            config.insert(field.into(), json!(format!("{STORED}{}", json!(names))));
        }
        let names = stored(&config, field);
        if names.is_empty() {
            return Err(ApiError::bad_request("No file to load"));
        }
        source = names.join(", ");
    }
    let label = |v: &str, default: &str| {
        if v.trim().is_empty() {
            default.to_string()
        } else {
            v.to_string()
        }
    };
    let hybrid = is_hybrid(store);
    // The splitter of a hybrid store cannot be chosen.
    let (splitter, splitter_config) = if hybrid {
        (
            "markdownTextSplitter",
            obj([
                ("chunkSize", json!(pipeline::CHUNK_SIZE)),
                ("chunkOverlap", json!(pipeline::CHUNK_OVERLAP)),
            ]),
        )
    } else {
        (text(b, "splitterId"), object(&b["splitterConfig"]))
    };
    let mut loader = json!({
        "id": id, "storeId": store_id,
        "loaderId": kind, "loaderName": label(text(b, "loaderName"), &node.label), "loaderConfig": config,
        "splitterId": splitter,
        "splitterName": s.node(splitter).map(|n| n.label.clone()).unwrap_or_default(),
        "splitterConfig": splitter_config,
        "files": files, "source": source, "status": "SYNCING",
        "totalChunks": old.as_ref().map_or(json!(0), |l| l["totalChunks"].clone()),
        "totalChars": old.as_ref().map_or(json!(0), |l| l["totalChars"].clone()),
    });
    if hybrid {
        let mut set = b.clone();
        for k in [
            "processingMode",
            "processingModel",
            "pagesNumberMax",
            "usePageImages",
        ] {
            if let (true, Some(old)) = (b[k].is_null(), &old) {
                set[k] = old[k].clone();
            }
        }
        let set = pipeline::settings(&set)?;
        loader["processingMode"] = json!(set.mode);
        loader["processingModel"] = if set.mode == "none" {
            Value::Null
        } else {
            set.model
        };
        loader["pagesNumberMax"] = json!(set.pages_max);
        loader["usePageImages"] = json!(set.page_images);
        if let Some(o) = &old {
            for k in ["nodes", "relations", "graph"] {
                loader[k] = o[k].clone();
            }
        }
    }
    let saved = loader.clone();
    edit_loaders(s, store_id, move |all| {
        match all.iter_mut().find(|l| l["id"] == saved["id"]) {
            Some(l) => *l = saved,
            None => all.push(saved),
        }
    })
    .await?;
    Ok(loader)
}

/// Chunks of a version 1 loader.
async fn process_plain(
    s: &AppState,
    ws: &str,
    store_id: &str,
    loader: &Value,
) -> Result<(usize, usize), ApiError> {
    let id = text(loader, "id");
    let (_, chunks) = chunks_of(s, ws, store_id, loader).await?;
    s.db.delete_where(
        &schema::DOCUMENT_STORE_FILE_CHUNK,
        &Query::new().eq("docId", id),
    )
    .await?;
    let mut chars = 0;
    for (i, c) in chunks.iter().enumerate() {
        chars += c.page_content.chars().count();
        let row = obj([
            ("docId", json!(id)),
            ("storeId", json!(store_id)),
            ("chunkNo", json!(i + 1)),
            ("pageContent", json!(c.page_content)),
            ("metadata", json!(json!(c.metadata).to_string())),
        ]);
        s.db.insert(&schema::DOCUMENT_STORE_FILE_CHUNK, row).await?;
    }
    Ok((chunks.len(), chars))
}

/// Number of steps of the jobs.
fn process_steps(row: &Row) -> usize {
    if is_hybrid(row) { pipeline::STEPS } else { 1 }
}

fn index_steps(row: &Row) -> usize {
    match (is_hybrid(row), str_col(row, "kgEngine")) {
        (false, _) => 1,
        (true, "none") => 3,
        _ => 4,
    }
}

/// Treatment of a job. In queue mode it travels as JSON to a worker.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub enum Work {
    Process {
        loader: String,
    },
    /// The loader, then its indexes. `reindex`: everything after the models is done again.
    Replay {
        loader: String,
        reindex: bool,
    },
    Index {
        only: Option<String>,
        warnings: Vec<String>,
    },
    Graph {
        only: Option<String>,
    },
    Sync {
        loaders: Vec<String>,
    },
}

async fn perform(
    s: &AppState,
    ws: &str,
    id: &str,
    work: Work,
    job: &Job,
) -> Result<Value, ApiError> {
    match work {
        Work::Process { loader } => {
            process(s, ws, id, &loader, false, job).boxed().await?;
            Ok(json!({}))
        }
        Work::Replay { loader, reindex } => {
            process(s, ws, id, &loader, reindex, job).boxed().await?;
            if reindex {
                forget_vectors(s, ws, id, &loader).await?;
            }
            index_store(s, ws, id, Some(loader), job).boxed().await
        }
        Work::Index { only, warnings } => {
            warnings.into_iter().for_each(|w| job.warn(w));
            index_store(s, ws, id, only, job).boxed().await
        }
        Work::Graph { only } => {
            let row = store(s, ws, id).await?;
            let run = all_idle(s, &row).await?;
            let only = only.as_deref();
            let r = async {
                graph::build(s, ws, id, only, job).boxed().await?;
                graph::validate(s, ws, id, only, job).boxed().await
            }
            .await;
            forget(s, id);
            run.end().await;
            let status = if r?.1 == 0 { "UPSERTED" } else { "STALE" };
            let up = obj([("status", json!(status))]);
            s.db.update(&schema::DOCUMENT_STORE, id, up).await?;
            Ok(json!({}))
        }
        Work::Sync { loaders } => {
            for l in loaders {
                process(s, ws, id, &l, false, job).boxed().await?;
            }
            index_store(s, ws, id, None, job).boxed().await
        }
    }
}

/// Reads the source and replaces the chunks of the loader. With `reindex`, a hybrid store uses
/// its saved Markdown files.
async fn process(
    s: &AppState,
    ws: &str,
    store_id: &str,
    id: &str,
    reindex: bool,
    job: &Job,
) -> Result<(), ApiError> {
    let run = Running::start(s, id).await?;
    let r = process_alone(s, ws, store_id, id, reindex, job).await;
    run.end().await;
    r
}

async fn process_alone(
    s: &AppState,
    ws: &str,
    store_id: &str,
    id: &str,
    reindex: bool,
    job: &Job,
) -> Result<(), ApiError> {
    let row =
        s.db.get(&schema::DOCUMENT_STORE, store_id)
            .await?
            .unwrap_or_default();
    let loader = find_loader(&row, id)
        .ok_or_else(|| ApiError::not_found(format!("Document loader {id} not found")))?;
    let done = if is_hybrid(&row) {
        pipeline::process(s, ws, &row, id, reindex, job).await
    } else {
        job.step("Reading the source", 1).await?;
        let r = process_plain(s, ws, store_id, &loader).await;
        job.advance(1);
        r
    };
    let key = id.to_string();
    let (changes, result) = match done {
        Ok((n, chars)) => (
            json!({"status": "SYNC", "totalChunks": n, "totalChars": chars, "error": null}),
            Ok(()),
        ),
        Err(e) => (json!({"status": "STALE", "error": e.message}), Err(e)),
    };
    edit_loaders(s, store_id, move |all| {
        if let (Some(l), Some(c)) = (
            all.iter_mut()
                .find(|l| text(l, "id") == key)
                .and_then(Value::as_object_mut),
            changes.as_object(),
        ) {
            l.extend(c.clone());
        }
    })
    .await?;
    result
}

pub async fn loader_preview(
    State(s): State<AppState>,
    user: User,
    Json(b): Json<Value>,
) -> ApiResult {
    user.need(PROCESS)?;
    let row = store(&s, user.ws(), text(&b, "storeId")).await?;
    let max = b["previewChunkCount"].as_u64().unwrap_or(20) as usize;
    let id = str_col(&row, "id").to_string();
    // The files of a saved loader are read from its own folder.
    let mut loader = b;
    if find_loader(&row, text(&loader, "id")).is_none() {
        loader["id"] = json!("");
    }
    let r = match s.sends_to() {
        Some(q) => {
            let data = json!({"ws": user.ws(), "store": id, "loader": loader, "max": max});
            crate::cluster::preview_elsewhere(q, data).await
        }
        None => preview(&s, user.ws(), &id, &loader, max).await,
    };
    r.map(Json)
}

/// First chunks of a loader, without saving anything.
pub async fn preview(
    s: &AppState,
    ws: &str,
    id: &str,
    loader: &Value,
    max: usize,
) -> Result<Value, ApiError> {
    let row = store(s, ws, id).await?;
    if is_hybrid(&row) {
        return pipeline::preview(s, ws, id, loader, max.max(1)).await;
    }
    let (s, ws, id, loader) = (s.clone(), ws.to_string(), id.to_string(), loader.clone());
    let (docs, chunks) = detached(async move { chunks_of(&s, &ws, &id, &loader).await }).await?;
    let total = chunks.len();
    let chunks: Vec<Document> = chunks.into_iter().take(max.max(1)).collect();
    Ok(
        json!({"chunks": chunks, "totalDocuments": docs, "totalChunks": total, "previewChunkCount": max}),
    )
}

pub async fn loader_save(State(s): State<AppState>, user: User, Json(b): Json<Value>) -> ApiResult {
    user.need(PROCESS)?;
    let row = store(&s, user.ws(), text(&b, "storeId")).await?;
    Ok(Json(save_loader(&s, &row, &b).await?))
}

pub async fn loader_process(
    State(s): State<AppState>,
    user: User,
    Path(id): Path<String>,
    Json(b): Json<Value>,
) -> ApiResult {
    user.need(PROCESS)?;
    let row = store(&s, user.ws(), text(&b, "storeId")).await?;
    let sid = str_col(&row, "id").to_string();
    let started = jobs::start(
        &s,
        (user.ws(), &sid, Some(&id), &user.0.id),
        ("process", process_steps(&row)),
        Work::Process { loader: id.clone() },
    )
    .await?;
    let at_once = b["async"] == true;
    let r = started.answer(at_once).await?;
    if at_once {
        return Ok(Json(r));
    }
    out(&s, user.ws(), &sid).await
}

/// `POST /document-store/source/:storeId/:sourceId/{sync,reindex}`: replays the missing steps of
/// a loader, or everything after the models, in the two indexes.
pub async fn source_replay(
    State(s): State<AppState>,
    user: User,
    Path((store_id, source, action)): Path<(String, String, String)>,
) -> ApiResult {
    user.need(CONFIG)?;
    let reindex = match action.as_str() {
        "sync" => false,
        "reindex" => true,
        _ => return Err(ApiError::not_found("Unknown action")),
    };
    let row = store(&s, user.ws(), &store_id).await?;
    let loader = loader_of(&s, &row, &source).await?;
    let started = jobs::start(
        &s,
        (user.ws(), &store_id, Some(&loader), &user.0.id),
        (&action, process_steps(&row) + index_steps(&row)),
        Work::Replay {
            loader: loader.clone(),
            reindex,
        },
    )
    .await?;
    Ok(Json(started.answer(true).await?))
}

/// The vectors and the entities of a loader will be computed again.
async fn forget_vectors(
    s: &AppState,
    ws: &str,
    store_id: &str,
    loader: &str,
) -> Result<(), ApiError> {
    let row = store(s, ws, store_id).await?;
    let q = Query::new().eq("storeId", store_id).eq("docId", loader);
    external::delete(s, ws, &row, &q).await?;
    let up = obj([("graphHash", Value::Null)]);
    s.db.update_where(&schema::DOCUMENT_STORE_FILE_CHUNK, &q, up)
        .await?;
    Ok(())
}

/// Loader named by its own identifier, or by the one of a source it reads.
async fn loader_of(s: &AppState, row: &Row, id: &str) -> Result<String, ApiError> {
    if find_loader(row, id).is_some() {
        return Ok(id.into());
    }
    let q = Query::new()
        .eq("storeId", str_col(row, "id"))
        .eq("sourceId", id);
    s.db.find_one(&schema::DOCUMENT_STORE_SOURCE, &q)
        .await?
        .map(|r| str_col(&r, "loaderId").to_string())
        .ok_or_else(|| ApiError::not_found(format!("Source {id} not found")))
}

/// `DELETE /document-store/source/:storeId/:sourceId`
pub async fn source_delete(
    State(s): State<AppState>,
    user: User,
    Path((store_id, source)): Path<(String, String)>,
) -> ApiResult {
    let row = store(&s, user.ws(), &store_id).await?;
    let loader = loader_of(&s, &row, &source).await?;
    if loader != source
        && pipeline::loader_sources(&s, &store_id, &loader)
            .await?
            .len()
            > 1
    {
        return Err(ApiError::bad_request(
            "This source is one of those of a loader: change the loader instead",
        ));
    }
    loader_delete(State(s), user, Path((store_id, loader))).await
}

pub async fn loader_delete(
    State(s): State<AppState>,
    user: User,
    Path((store_id, id)): Path<(String, String)>,
) -> ApiResult {
    user.need("documentStores:delete-loader")?;
    let row = store(&s, user.ws(), &store_id).await?;
    let loader = find_loader(&row, &id)
        .ok_or_else(|| ApiError::not_found(format!("Document loader {id} not found")))?;
    let _turn = jobs::reserve(&s, &store_id).await?;
    let run = Running::start(&s, &id).await?;
    let mut complete = true;
    if is_hybrid(&row) {
        let q = Query::new()
            .eq("storeId", store_id.as_str())
            .eq("docId", id.as_str());
        let chunks: Vec<String> =
            s.db.find(&schema::DOCUMENT_STORE_VECTOR, &q)
                .await?
                .iter()
                .map(|v| str_col(v, "chunkId").to_string())
                .collect();
        keyword_write(&s, &store_id, chunks, vec![]).await?;
        pipeline::forget_loader(&s, &store_id, &id).await?;
        // A graph server that does not answer does not prevent the deletion.
        if let Err(e) = graph::forget_loader(&s, user.ws(), &row, &id).await {
            tracing::warn!(
                "the graph of {store_id} keeps a deleted source: {}",
                e.message
            );
            complete = false;
        }
    }
    let q = Query::new()
        .eq("storeId", store_id.as_str())
        .eq("docId", id.as_str());
    s.db.delete_where(&schema::DOCUMENT_STORE_FILE_CHUNK, &q)
        .await?;
    complete &= external::delete_or_keep(&s, user.ws(), &row, &q).await?;
    remove_files(&files_dir(&s, str_col(&row, "id")).join(text(&loader, "id")));
    let old = str_col(&row, "status");
    edit_loaders(&s, &store_id, |all| all.retain(|l| text(l, "id") != id)).await?;
    if !complete {
        set_stale(&s, &store_id).await?;
    } else if old == "UPSERTED" || old == "STALE" {
        // Its vectors are gone too: the index still matches the chunks.
        let up = obj([("status", json!(old))]);
        s.db.update(&schema::DOCUMENT_STORE, &store_id, up).await?;
    }
    forget(&s, &store_id);
    run.end().await;
    out(&s, user.ws(), &store_id).await
}

// ------------------------------------------------------------------ chunks

/// `fileId` is a loader, or `all`.
/// `?chunk=<id>`: the page that holds this chunk of the loader.
pub async fn chunks(
    State(s): State<AppState>,
    user: User,
    Path((store_id, file, page)): Path<(String, String, i64)>,
    axum::extract::Query(ask): crate::crud::Qs,
) -> ApiResult {
    user.need(VIEW)?;
    let row = store(&s, user.ws(), &store_id).await?;
    let (_, mut count, mut chars, all) = state_of(&s, &row);
    let mut q = Query::new().eq("storeId", store_id.as_str());
    let mut loader = Value::Null;
    if file != "all" {
        loader = all
            .into_iter()
            .find(|l| text(l, "id") == file)
            .ok_or_else(|| ApiError::not_found(format!("Document loader {file} not found")))?;
        count = loader["totalChunks"].as_i64().unwrap_or(0);
        chars = loader["totalChars"].as_i64().unwrap_or(0);
        q = q.eq("docId", file.as_str());
    }
    let mut page = page.max(1);
    if let Some(id) = ask.get("chunk").filter(|_| file != "all") {
        let no = chunk(&s, &store_id, &file, id).await?["chunkNo"]
            .as_i64()
            .unwrap_or(1);
        let before = q.clone().cond(Cond::Lte("chunkNo", json!(no - 1)));
        page =
            s.db.count(&schema::DOCUMENT_STORE_FILE_CHUNK, &before)
                .await?
                / PAGE
                + 1;
    }
    let q = q
        .order("docId", false)
        .order("chunkNo", false)
        .page(Some(page), Some(PAGE));
    let rows: Vec<Value> =
        s.db.find(&schema::DOCUMENT_STORE_FILE_CHUNK, &q)
            .await?
            .into_iter()
            .map(chunk_out)
            .collect();
    Ok(Json(
        json!({"chunks": rows, "count": count, "characters": chars, "currentPage": page, "file": loader, "docId": file, "storeName": row["name"], "description": row["description"]}),
    ))
}

fn chunk_out(mut c: Row) -> Value {
    let m = json_col(&c, "metadata").unwrap_or_else(|| json!({}));
    c.insert("metadata".into(), m);
    Value::Object(c)
}

async fn chunk(s: &AppState, store: &str, loader: &str, id: &str) -> Result<Row, ApiError> {
    let q = Query::new()
        .eq("id", id)
        .eq("docId", loader)
        .eq("storeId", store);
    s.db.find_one(&schema::DOCUMENT_STORE_FILE_CHUNK, &q)
        .await?
        .ok_or_else(|| ApiError::not_found(format!("Chunk {id} not found")))
}

/// The totals of the loader follow its chunks.
async fn recount(s: &AppState, store: &str, loader: &str) -> Result<(), ApiError> {
    let q = Query::new().eq("docId", loader);
    let rows = s.db.find(&schema::DOCUMENT_STORE_FILE_CHUNK, &q).await?;
    let chars: usize = rows
        .iter()
        .map(|r| str_col(r, "pageContent").chars().count())
        .sum();
    edit_loaders(s, store, |all| {
        if let Some(l) = all.iter_mut().find(|l| text(l, "id") == loader) {
            l["totalChunks"] = json!(rows.len());
            l["totalChars"] = json!(chars);
        }
    })
    .await
}

/// Metadata written by the ingestion of the hybrid stores.
const SYSTEM_KEYS: &[&str] = &[
    "document_store_id",
    "loader_id",
    "source_id",
    "document_version",
    "segment_id",
    "chunk_index",
    "pages",
    "section_path",
    "processing_mode",
];

pub async fn chunk_update(
    State(s): State<AppState>,
    user: User,
    Path((store_id, loader, id)): Path<(String, String, String)>,
    Json(b): Json<Value>,
) -> ApiResult {
    user.need("documentStores:update")?;
    let row = store(&s, user.ws(), &store_id).await?;
    let _turn = jobs::reserve(&s, &store_id).await?;
    let old = chunk(&s, &store_id, &loader, &id).await?;
    let content = text(&b, "pageContent");
    if content.trim().is_empty() {
        return Err(ApiError::bad_request("The chunk cannot be empty"));
    }
    let mut changes = obj([("pageContent", json!(content))]);
    if let Some(m) = b["metadata"].as_object() {
        let mut m = m.clone();
        if is_hybrid(&row) {
            // The provenance of the results is made of these keys.
            let old = json_col(&old, "metadata").unwrap_or_default();
            for k in SYSTEM_KEYS {
                m.insert((*k).into(), old[*k].clone());
            }
        }
        changes.insert("metadata".into(), json!(json!(m).to_string()));
    }
    let row =
        s.db.update(&schema::DOCUMENT_STORE_FILE_CHUNK, &id, changes)
            .await?
            .unwrap_or_default();
    recount(&s, &store_id, &loader).await?;
    Ok(Json(chunk_out(row)))
}

pub async fn chunk_delete(
    State(s): State<AppState>,
    user: User,
    Path((store_id, loader, id)): Path<(String, String, String)>,
) -> ApiResult {
    user.need("documentStores:update,documentStores:delete")?;
    store(&s, user.ws(), &store_id).await?;
    let _turn = jobs::reserve(&s, &store_id).await?;
    chunk(&s, &store_id, &loader, &id).await?;
    let n = s.db.delete(&schema::DOCUMENT_STORE_FILE_CHUNK, &id).await?;
    recount(&s, &store_id, &loader).await?;
    Ok(deleted(n))
}

// ------------------------------------------------------------------ vector index

struct Vector {
    id: String,
    doc: Document,
    loader: String,
    chunk: String,
    /// Empty when an external database has it.
    values: Vec<f32>,
    model: String,
}

/// The indexes of a store have changed: every process reads them again.
fn forget(s: &AppState, store: &str) {
    guard(&s.docs.indexes).remove(store);
    s.tell("forget", json!({"store": store}));
}

/// Changes made by the other processes may have been missed.
pub fn forget_everything(s: &AppState) {
    guard(&s.docs.indexes).clear();
    s.docs.graphs.clear();
}

/// Another process has changed the indexes of a store.
pub fn forget_here(s: &AppState, store: &str) {
    guard(&s.docs.indexes).remove(store);
    s.docs.graphs.forget(store);
}

fn encode(v: &[f32]) -> String {
    BASE64.encode(v.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>())
}

fn decode(t: &str) -> Vec<f32> {
    BASE64
        .decode(t)
        .unwrap_or_default()
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| f32::from_le_bytes(*b))
        .collect()
}

fn component(row: &Row, col: &str) -> Option<(String, Map<String, Value>)> {
    let v = json_col(row, col)?;
    Some((v["name"].as_str()?.to_string(), object(&v["config"])))
        .filter(|(name, _)| !name.is_empty())
}

const CREDENTIAL_KEYS: [&str; 2] = ["credential", "FLOWISE_CREDENTIAL_ID"];

/// Takes the credential out of a configuration, and reads it.
async fn take_credential(
    s: &AppState,
    ws: &str,
    config: &mut Map<String, Value>,
) -> Result<Map<String, Value>, ApiError> {
    let id = CREDENTIAL_KEYS
        .iter()
        .filter_map(|k| config.remove(*k))
        .filter_map(|v| v.as_str().map(str::to_string))
        .find(|v| !v.is_empty());
    match id {
        Some(c) => credential_data(s, ws, &c)
            .await
            .map_err(|e| ApiError::bad_request(e.to_string())),
        None => Ok(Map::new()),
    }
}

/// Embedding model chosen by the user, with the credential of its configuration.
pub(crate) async fn embeddings(
    s: &AppState,
    ws: &str,
    name: &str,
    mut config: Map<String, Value>,
) -> Result<Box<dyn vibeflow_llm::embeddings::Embeddings>, ApiError> {
    let credential = take_credential(s, ws, &mut config).await?;
    create_embeddings(name, &config, &credential).map_err(|e| ApiError::bad_request(e.to_string()))
}

struct Embedder {
    model: Box<dyn vibeflow_llm::embeddings::Embeddings>,
    /// Identity of the model and of the collection: the vectors of two models cannot be
    /// compared, and those of another collection are not in this one.
    id: String,
}

async fn embedder(s: &AppState, ws: &str, row: &Row) -> Result<Embedder, ApiError> {
    let id = str_col(row, "id");
    let (name, mut config) = component(row, "embeddingConfig")
        .ok_or_else(|| ApiError::internal(format!("Embedding for {id} is not configured")))?;
    let model = embeddings(s, ws, &name, config.clone()).await?;
    for k in CREDENTIAL_KEYS {
        config.remove(k);
    }
    let mut id = hex::encode(Sha256::digest(format!("{name}{}", json!(config))));
    id.push_str(&external::place(row));
    Ok(Embedder { model, id })
}

impl Embedder {
    async fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, ApiError> {
        let v = self
            .model
            .embed(texts)
            .await
            .map_err(|e| ApiError::bad_request(format!("Embedding generation failed: {e}")))?;
        if v.len() != texts.len() || v.iter().any(Vec::is_empty) {
            return Err(ApiError::bad_request(
                "Embedding generation failed: the model returned no vector",
            ));
        }
        Ok(v)
    }
}

async fn keyword_write(
    s: &AppState,
    store: &str,
    removed: Vec<String>,
    added: Vec<(String, String)>,
) -> Result<(), ApiError> {
    let dir = graph::keyword_dir(s, store);
    if added.is_empty() && !vibeflow_rag::keyword::exists(&dir) {
        return Ok(());
    }
    tokio::task::spawn_blocking(move || vibeflow_rag::keyword::write(&dir, &removed, &added))
        .await
        .map_err(ApiError::internal)??;
    Ok(())
}

/// Makes every index of a store match its chunks.
async fn index_store(
    s: &AppState,
    ws: &str,
    id: &str,
    loader: Option<String>,
    job: &Job,
) -> Result<Value, ApiError> {
    let row = store(s, ws, id).await?;
    let run = all_idle(s, &row).await?;
    let r = index_alone(s, ws, id, row, loader, job).await;
    // Even after a failure: a part of the indexes may be written.
    forget(s, id);
    run.end().await;
    r
}

async fn index_alone(
    s: &AppState,
    ws: &str,
    id: &str,
    row: Row,
    loader: Option<String>,
    job: &Job,
) -> Result<Value, ApiError> {
    if !is_hybrid(&row) {
        return upsert(s, ws, id, loader, job).await;
    }
    let of_store = Query::new().eq("storeId", id);
    let vectors = async || s.db.find(&schema::DOCUMENT_STORE_VECTOR, &of_store).await;
    let before: HashSet<String> = vectors()
        .await?
        .iter()
        .map(|v| str_col(v, "chunkId").to_string())
        .collect();
    let mut result = upsert(s, ws, id, loader.clone(), job).await?;

    job.step("Updating the keyword index", 1).await?;
    let now = vectors().await?;
    let chunks =
        s.db.find(&schema::DOCUMENT_STORE_FILE_CHUNK, &of_store)
            .await?;
    let links: HashMap<&str, &str> = chunks
        .iter()
        .map(|c| (str_col(c, "id"), str_col(c, "vectorId")))
        .collect();
    for v in &now {
        let chunk = str_col(v, "chunkId");
        if links.get(chunk).is_some_and(|x| *x != str_col(v, "id")) {
            let up = obj([("vectorId", v["id"].clone())]);
            s.db.update(&schema::DOCUMENT_STORE_FILE_CHUNK, chunk, up)
                .await?;
        }
    }
    let kept: HashSet<&str> = now.iter().map(|v| str_col(v, "chunkId")).collect();
    let removed = before
        .into_iter()
        .filter(|c| !kept.contains(c.as_str()))
        .collect();
    let all = !vibeflow_rag::keyword::exists(&graph::keyword_dir(s, id));
    let added = now
        .iter()
        .filter(|v| all || loader.as_deref().is_none_or(|l| l == str_col(v, "docId")))
        .map(|v| {
            (
                str_col(v, "chunkId").to_string(),
                str_col(v, "pageContent").to_string(),
            )
        })
        .collect();
    keyword_write(s, id, removed, added).await?;
    job.advance(1);

    if str_col(&row, "kgEngine") != "none" {
        graph::build(s, ws, id, loader.as_deref(), job).await?;
    }
    let (mine, all) = graph::validate(s, ws, id, loader.as_deref(), job).await?;
    let status = if all == 0 { "UPSERTED" } else { "STALE" };
    let up = obj([("status", json!(status))]);
    s.db.update(&schema::DOCUMENT_STORE, id, up).await?;
    result["differences"] = json!(mine);
    Ok(result)
}

/// Makes the vectors match the chunks: only the new or changed ones are sent to the model.
async fn upsert(
    s: &AppState,
    ws: &str,
    id: &str,
    loader: Option<String>,
    job: &Job,
) -> Result<Value, ApiError> {
    let row = store(s, ws, id).await?;
    if component(&row, "vectorStoreConfig").is_none() {
        return Err(ApiError::internal(format!(
            "Vector Store for {id} is not configured"
        )));
    }
    let embedder = embedder(s, ws, &row).await?;
    let of_store = Query::new().eq("storeId", id);
    let external = external::open(s, ws, &row).await?;
    let mut known = s.db.find(&schema::DOCUMENT_STORE_VECTOR, &of_store).await?;
    let mut lost = false;
    if let Some(c) = &external
        && !known.is_empty()
        && !c.exists().await.map_err(external::failed)?
    {
        job.warn("The collection of this store no longer exists: every vector is written again");
        s.db.delete_where(&schema::DOCUMENT_STORE_VECTOR, &of_store)
            .await?;
        known.clear();
        lost = true;
    }
    // After a change of model, the vectors of the other loaders are useless.
    let same = |v: &Row| external::is_left(v) || str_col(v, "model") == embedder.id;
    let loader = loader.filter(|_| !lost && known.iter().all(same));
    let mut q = of_store.order("docId", false).order("chunkNo", false);
    if let Some(l) = &loader {
        q = q.eq("docId", l.as_str());
    }
    let chunks = s.db.find(&schema::DOCUMENT_STORE_FILE_CHUNK, &q).await?;
    if chunks.is_empty() {
        return Err(ApiError::bad_request(
            "There is no chunk to upsert: process a document loader first",
        ));
    }
    let key = |c: &Row| {
        let parts = [
            &embedder.id,
            str_col(c, "docId"),
            str_col(c, "pageContent"),
            str_col(c, "metadata"),
        ];
        hex::encode(Sha256::digest(json!(parts).to_string()))
    };
    let present: HashSet<&str> = known.iter().map(|v| str_col(v, "hash")).collect();
    let (mut wanted, mut new) = (HashSet::new(), vec![]);
    for c in &chunks {
        let k = key(c);
        if wanted.insert(k.clone()) && !present.contains(k.as_str()) {
            new.push((k, c));
        }
    }
    job.step("Computing the embeddings", new.len()).await?;
    for (i, batch) in new.chunks(BATCH).enumerate() {
        job.check().await?;
        let texts: Vec<String> = batch
            .iter()
            .map(|(_, c)| str_col(c, "pageContent").to_string())
            .collect();
        let vectors = job.until_cancelled(embedder.embed(&texts)).await??;
        if let Some(x) = &external {
            if i == 0 {
                x.prepare(vectors[0].len())
                    .await
                    .map_err(external::failed)?;
            }
            let points: Vec<Point> = batch
                .iter()
                .zip(&vectors)
                .map(|((hash, c), v)| Point {
                    id: external::point_id(id, hash),
                    store: id.into(),
                    vector: v.clone(),
                    content: str_col(c, "pageContent").into(),
                    metadata: json_col(c, "metadata")
                        .map(|m| object(&m))
                        .unwrap_or_default(),
                })
                .collect();
            x.write(&points).await.map_err(external::failed)?;
        }
        for ((hash, c), v) in batch.iter().zip(vectors) {
            let kept = match external {
                Some(_) => String::new(),
                None => encode(&v),
            };
            let row = obj([
                ("id", json!(external::point_id(id, hash))),
                ("storeId", json!(id)),
                ("docId", c["docId"].clone()),
                ("chunkId", c["id"].clone()),
                ("hash", json!(hash)),
                ("model", json!(embedder.id)),
                ("embedding", json!(kept)),
                ("pageContent", c["pageContent"].clone()),
                ("metadata", c["metadata"].clone()),
            ]);
            s.db.insert(&schema::DOCUMENT_STORE_VECTOR, row).await?;
        }
        job.advance(batch.len());
    }
    let old: Vec<Value> = known
        .iter()
        .filter(|v| {
            let of = str_col(v, "docId");
            external::is_left(v) || loader.as_deref().is_none_or(|l| of == l)
        })
        .filter(|v| !wanted.contains(str_col(v, "hash")))
        .map(|v| v["id"].clone())
        .collect();
    external::delete_ids(s, external.as_ref(), &old).await?;
    let result = json!({"numAdded": new.len(), "numUpdated": 0, "numSkipped": chunks.len() - new.len(), "numDeleted": old.len(), "totalKeys": chunks.len()});
    s.db.insert(
        &schema::UPSERT_HISTORY,
        obj([
            ("chatflowid", json!(id)),
            ("result", json!(result.to_string())),
            (
                "flowData",
                json!(json!({"embedding": json_col(&row, "embeddingConfig"), "vectorStore": json_col(&row, "vectorStoreConfig")}).to_string()),
            ),
            ("date", json!(now_db())),
        ]),
    )
    .await?;
    s.db.update(
        &schema::DOCUMENT_STORE,
        id,
        obj([("status", json!("UPSERTED"))]),
    )
    .await?;
    Ok(result)
}

async fn index(s: &AppState, id: &str) -> Result<Arc<Vec<Vector>>, ApiError> {
    let cached = guard(&s.docs.indexes).get(id).cloned();
    if let Some(v) = cached {
        return Ok(v);
    }
    let rows =
        s.db.find(
            &schema::DOCUMENT_STORE_VECTOR,
            &Query::new().eq("storeId", id),
        )
        .await?;
    let all: Vec<Vector> = rows
        .iter()
        .filter(|r| !external::is_left(r))
        .map(|r| Vector {
            id: str_col(r, "id").into(),
            doc: Document {
                page_content: str_col(r, "pageContent").into(),
                metadata: json_col(r, "metadata")
                    .map(|m| object(&m))
                    .unwrap_or_default(),
            },
            loader: str_col(r, "docId").into(),
            chunk: str_col(r, "chunkId").into(),
            values: decode(str_col(r, "embedding")),
            model: str_col(r, "model").into(),
        })
        .collect();
    let all = Arc::new(all);
    if !is_running(s, id) {
        let mut m = guard(&s.docs.indexes);
        if m.len() >= 8 {
            m.clear();
        }
        m.insert(id.into(), all.clone());
    }
    Ok(all)
}

/// Closest chunks with their score and identifier. `Top K` of the store comes before `k`.
async fn closest(
    s: &AppState,
    ws: &str,
    id: &str,
    query: &str,
    k: usize,
) -> Result<Vec<(f32, String, Document)>, ApiError> {
    let row = store(s, ws, id).await?;
    let (_, config) = component(&row, "vectorStoreConfig")
        .ok_or_else(|| ApiError::internal(format!("Vector Store for {id} is not configured")))?;
    let embedder = embedder(s, ws, &row).await?;
    let all = index(s, id).await?;
    if all.is_empty() {
        return Err(ApiError::bad_request(format!(
            "The document store {} is empty: upsert it first",
            str_col(&row, "name")
        )));
    }
    if all.iter().any(|v| v.model != embedder.id) {
        return Err(ApiError::bad_request(
            "The embedding model or the vector store has changed since the last upsert: upsert the document store again",
        ));
    }
    let number = |k: &str| match &config.get(k) {
        Some(Value::String(t)) => t.trim().parse::<f64>().ok(),
        Some(v) => v.as_f64(),
        None => None,
    };
    let k = number("topK")
        .filter(|n| *n >= 1.0)
        .map_or(k, |n| n as usize);
    let min = number("minScore").unwrap_or(-1.0) as f32;
    let texts = [query.to_string()];
    let q = embedder.embed(&texts).await?;
    let found = external::nearest(s, ws, &row, &all, &q, &texts, k).await?;
    Ok(found
        .into_iter()
        .flatten()
        .filter(|(_, score)| *score >= min)
        .map(|(i, score)| (score, all[i].chunk.clone(), all[i].doc.clone()))
        .collect())
}

/// Search made by a node.
pub async fn retrieve(
    s: &AppState,
    ws: &str,
    id: &str,
    query: &str,
    k: usize,
) -> Result<Vec<Document>, ApiError> {
    let row = store(s, ws, id).await?;
    if is_hybrid(&row) {
        return hybrid::retrieve(s, ws, &row, query).await;
    }
    let found = closest(s, ws, id, query, k).await?;
    Ok(found.into_iter().map(|f| f.2).collect())
}

/// `listStores`: stores that can be searched, even when their last changes are not indexed yet.
pub async fn options(s: &AppState, user: &User) -> Result<Vec<Value>, ApiError> {
    let q = Query::new()
        .eq("workspaceId", user.ws())
        .order("name", false);
    let mut out = vec![];
    for r in s.db.find(&schema::DOCUMENT_STORE, &q).await? {
        let (id, name) = (str_col(&r, "id"), str_col(&r, "name"));
        let vectors = Query::new().eq("storeId", id);
        if s.db.count(&schema::DOCUMENT_STORE_VECTOR, &vectors).await? > 0 {
            out.push(json!({"label": name, "name": format!("{id}:{name}"), "description": r["description"]}));
        }
    }
    Ok(out)
}

/// Writes the components given in the request. Returns what could not be cleaned.
async fn save_config(
    s: &AppState,
    ws: &str,
    store: &Row,
    b: &Value,
) -> Result<Vec<String>, ApiError> {
    let mut changes = Map::new();
    let mut turn = None;
    let mut warnings = vec![];
    for (name, config, col, category) in [
        (
            "embeddingName",
            "embeddingConfig",
            "embeddingConfig",
            "Embeddings",
        ),
        (
            "vectorStoreName",
            "vectorStoreConfig",
            "vectorStoreConfig",
            "Vector Stores",
        ),
    ] {
        let n = text(b, name);
        if n.is_empty() {
            continue;
        }
        if s.node(n).is_none_or(|x| x.category != category) {
            return Err(ApiError::bad_request(format!("Unknown component {n}")));
        }
        let v = json!({"name": n, "config": object(&b[config])});
        if category == "Vector Stores" && n != external::LOCAL {
            // Refuses at once what could never work.
            external::connect(s, ws, n, object(&b[config])).await?;
        }
        if json_col(store, col).as_ref() != Some(&v) {
            changes.insert(col.into(), json!(v.to_string()));
        }
    }
    let given = |k: &str| !b[k].is_null();
    if given("kgEngine") || given("kgConfig") || given("retrievalConfig") {
        if !is_hybrid(store) {
            return Err(ApiError::bad_request(
                "This store only has the vector search",
            ));
        }
        for k in ["kgConfig", "retrievalConfig"] {
            let v = json!(object(&b[k]));
            if given(k) && json_col(store, k).as_ref() != Some(&v) {
                changes.insert(k.into(), json!(v.to_string()));
            }
        }
        let old = graph::Config::of(store);
        let name = match text(b, "kgEngine") {
            "" => str_col(store, "kgEngine"),
            n => n,
        };
        let config = if given("kgConfig") {
            object(&b["kgConfig"])
        } else {
            old.raw.clone()
        };
        let moved = name != str_col(store, "kgEngine")
            || config.get("credential") != old.raw.get("credential");
        if moved {
            if name != "none" {
                graph::check_engine(s, ws, name, &config).await?;
            }
            let id = str_col(store, "id");
            turn = Some(jobs::reserve(s, id).await?);
            if old.engine.is_some() {
                graph::delete(s, ws, store).await;
            }
            changes.insert("kgEngine".into(), json!(name));
            changes.insert("kgStatus".into(), Value::Null);
            edit_loaders(s, id, |all| {
                for l in all {
                    for k in ["nodes", "relations", "graph"] {
                        l[k] = Value::Null;
                    }
                }
            })
            .await?;
        }
    }
    if changes.is_empty() {
        return Ok(warnings);
    }
    if let Some(c) = changes.get("vectorStoreConfig") {
        let mut next = store.clone();
        next.insert("vectorStoreConfig".into(), c.clone());
        if external::place(store) != external::place(&next) {
            let id = str_col(store, "id");
            if turn.is_none() {
                turn = Some(jobs::reserve(s, id).await?);
            }
            warnings.extend(external::leave(s, ws, store).await?);
            forget(s, id);
            changes.insert("status".into(), json!("SYNC"));
        }
    }
    if changes.contains_key("embeddingConfig") {
        changes.insert("status".into(), json!("SYNC"));
    }
    s.db.update(&schema::DOCUMENT_STORE, str_col(store, "id"), changes)
        .await?;
    if let Some(t) = turn {
        t.release().await;
    }
    Ok(warnings)
}

pub async fn vector_save(State(s): State<AppState>, user: User, Json(b): Json<Value>) -> ApiResult {
    user.need(CONFIG)?;
    let row = store(&s, user.ws(), text(&b, "storeId")).await?;
    let warnings = save_config(&s, user.ws(), &row, &b).await?;
    let Json(mut r) = out(&s, user.ws(), str_col(&row, "id")).await?;
    r["warnings"] = json!(warnings);
    Ok(Json(r))
}

pub async fn vector_insert(
    State(s): State<AppState>,
    user: User,
    Json(b): Json<Value>,
) -> ApiResult {
    user.need(CONFIG)?;
    let row = store(&s, user.ws(), text(&b, "storeId")).await?;
    let warnings = save_config(&s, user.ws(), &row, &b).await?;
    let id = str_col(&row, "id").to_string();
    let loader = Some(text(&b, "docId").to_string()).filter(|d| !d.is_empty());
    let at_once = b["async"] == true;
    let started = jobs::start(
        &s,
        (user.ws(), &id, loader.as_deref(), &user.0.id),
        ("upsert", index_steps(&row)),
        Work::Index {
            only: loader.clone(),
            warnings,
        },
    )
    .await?;
    Ok(Json(started.answer(at_once).await?))
}

/// `POST /document-store/graph/:storeId/build` `{sourceId}`
pub async fn graph_build(
    State(s): State<AppState>,
    user: User,
    Path(id): Path<String>,
    Json(b): Json<Value>,
) -> ApiResult {
    user.need(CONFIG)?;
    let row = store(&s, user.ws(), &id).await?;
    if graph::Config::of(&row).engine.is_none() {
        return Err(ApiError::bad_request("This store has no knowledge graph"));
    }
    let only = match text(&b, "sourceId") {
        "" => None,
        x => Some(loader_of(&s, &row, x).await?),
    };
    let started = jobs::start(
        &s,
        (user.ws(), &id, only.as_deref(), &user.0.id),
        ("graph", 2),
        Work::Graph { only: only.clone() },
    )
    .await?;
    Ok(Json(started.answer(true).await?))
}

pub async fn vector_delete(
    State(s): State<AppState>,
    user: User,
    Path(id): Path<String>,
) -> ApiResult {
    user.need(CONFIG)?;
    let row = store(&s, user.ws(), &id).await?;
    let _turn = jobs::reserve(&s, &id).await?;
    let run = all_idle(&s, &row).await?;
    // First: nothing is deleted when the external database does not answer.
    let q = Query::new().eq("storeId", id.as_str());
    let n = external::delete(&s, user.ws(), &row, &q).await?;
    if is_hybrid(&row) {
        // The two indexes are deleted together.
        graph::forget_store(&s, user.ws(), &row).await;
        edit_loaders(&s, &id, |all| {
            for l in all {
                for k in ["nodes", "relations", "graph"] {
                    l[k] = Value::Null;
                }
            }
        })
        .await?;
        let up = obj([("kgStatus", Value::Null)]);
        s.db.update(&schema::DOCUMENT_STORE, &id, up).await?;
    }
    s.db.update(
        &schema::DOCUMENT_STORE,
        &id,
        obj([("status", json!("SYNC"))]),
    )
    .await?;
    forget(&s, &id);
    run.end().await;
    Ok(deleted(n))
}

pub async fn vector_query(
    State(s): State<AppState>,
    user: User,
    Json(b): Json<Value>,
) -> ApiResult {
    user.need(VIEW)?;
    let (id, query) = (text(&b, "storeId"), text(&b, "query"));
    if query.trim().is_empty() {
        return Err(ApiError::bad_request("query is required"));
    }
    let started = Instant::now();
    let row = store(&s, user.ws(), id).await?;
    if is_hybrid(&row) && text(&b, "mode") != "vector" {
        let cancel = CancellationToken::new();
        let _guard = cancel.clone().drop_guard();
        let a = hybrid::search(&s, user.ws(), &row, query, &hybrid::over(&b), &cancel).await?;
        let numbers = chunk_numbers(&s, a.results.iter().map(|r| text(r, "id"))).await?;
        let docs: Vec<Value> = a
            .results
            .into_iter()
            .map(|mut r| {
                r["chunkNo"] = json!(numbers.get(text(&r, "id")));
                r
            })
            .collect();
        let took = started.elapsed().as_millis() as u64;
        return Ok(Json(
            json!({"timeTaken": took, "mode": "hybrid", "docs": docs, "context": a.context.text, "warnings": a.warnings}),
        ));
    }
    let found = closest(&s, user.ws(), id, query, 4).await?;
    let took = started.elapsed().as_millis() as u64;
    let numbers = chunk_numbers(&s, found.iter().map(|f| f.1.as_str())).await?;
    let docs: Vec<Value> = found
        .into_iter()
        .map(|(score, chunk, d)| {
            let no = numbers.get(&chunk);
            json!({"pageContent": d.page_content, "metadata": d.metadata, "id": chunk, "chunkNo": no, "score": score})
        })
        .collect();
    Ok(Json(json!({"timeTaken": took, "docs": docs})))
}

/// Place of the chunks in their loader.
async fn chunk_numbers<'a>(
    s: &AppState,
    ids: impl Iterator<Item = &'a str>,
) -> Result<HashMap<String, Value>, ApiError> {
    let ids: Vec<Value> = ids.map(|i| json!(i)).collect();
    let q = Query::new().cond(Cond::In("id", ids));
    let rows = s.db.find(&schema::DOCUMENT_STORE_FILE_CHUNK, &q).await?;
    Ok(rows
        .iter()
        .map(|r| (str_col(r, "id").to_string(), r["chunkNo"].clone()))
        .collect())
}

pub async fn history(State(s): State<AppState>, user: User, Path(id): Path<String>) -> ApiResult {
    user.need(VIEW)?;
    store(&s, user.ws(), &id).await?;
    let q = Query::new()
        .eq("chatflowid", id.as_str())
        .order("date", true)
        .limit(200);
    let rows: Vec<Value> =
        s.db.find(&schema::UPSERT_HISTORY, &q)
            .await?
            .into_iter()
            .map(|r| json!({"id": r["id"], "date": r["date"], "result": json_col(&r, "result"), "flowData": json_col(&r, "flowData")}))
            .collect();
    Ok(Json(json!(rows)))
}

/// Chat models with a credential in the workspace, and the local servers that answer.
pub(crate) async fn chat_models(
    s: &AppState,
    user: &User,
    images: bool,
) -> Result<Vec<Value>, ApiError> {
    let known: HashSet<String> = with_shared(s, &schema::CREDENTIAL, CREDENTIAL, user.ws(), |q| q)
        .await?
        .iter()
        .map(|c| str_col(c, "credentialName").to_string())
        .collect();
    let mut out = vec![];
    for n in s
        .nodes
        .iter()
        .filter(|n| n.category == "Chat Models" && n.supported)
        .filter(|n| !images || vibeflow_llm::reads_images(&n.name))
    {
        let has = n
            .inputs
            .iter()
            .chain(&n.credential)
            .filter_map(|c| c.credential_names.as_ref())
            .any(|names| names.iter().any(|x| known.contains(x)));
        // The other local servers are reached through their address: it cannot be guessed.
        let usable = has || (n.name == "chatOllama" && ollama_answers().await);
        if usable {
            out.push(json!(n));
        }
    }
    Ok(out)
}

async fn ollama_answers() -> bool {
    vibeflow_llm::http_client()
        .get("http://localhost:11434/api/tags")
        .timeout(std::time::Duration::from_millis(1500))
        .send()
        .await
        .is_ok_and(|r| r.status().is_success())
}

/// Components of a category of the catalogue.
pub async fn components(
    State(s): State<AppState>,
    user: User,
    Path(kind): Path<String>,
    Params(q): Qs,
) -> ApiResult {
    let category = match kind.as_str() {
        "loaders" => {
            user.need("documentStores:add-loader")?;
            "Document Loaders"
        }
        "embeddings" => {
            user.need(CONFIG)?;
            "Embeddings"
        }
        "vectorstore" => {
            user.need(CONFIG)?;
            "Vector Stores"
        }
        // Models that can really be called: see `chat_models`.
        "chatmodels" => {
            user.need(PROCESS)?;
            // `?images=true`: only the models that can read the pages drawn of a PDF.
            let images = q.get("images").is_some_and(|v| v == "true");
            return Ok(Json(json!(chat_models(&s, &user, images).await?)));
        }
        // The local index keeps its own records.
        "recordmanager" => {
            user.need(CONFIG)?;
            "Record Manager"
        }
        _ => return Err(ApiError::not_found("Unknown component type")),
    };
    let nodes: Vec<_> = s.nodes.iter().filter(|n| n.category == category).collect();
    Ok(Json(json!(nodes)))
}

// ------------------------------------------------------------------ ingestion by API

/// Fields of a JSON or multipart request; the files are added under `files`.
async fn body(s: &AppState, req: Request) -> Result<(Value, Vec<String>), ApiError> {
    let multipart = req
        .headers()
        .get(axum::http::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|t| t.starts_with("multipart/form-data"));
    if !multipart {
        let data = axum::body::Bytes::from_request(req, s)
            .await
            .map_err(|e| ApiError::bad_request(e.to_string()))?;
        if data.is_empty() {
            return Ok((json!({}), vec![]));
        }
        return serde_json::from_slice(&data)
            .map(|v| (v, vec![]))
            .map_err(|e| ApiError::bad_request(format!("Invalid JSON: {e}")));
    }
    let bad = |e: &dyn std::fmt::Display| ApiError::bad_request(format!("Invalid upload: {e}"));
    let mut form = Multipart::from_request(req, s).await.map_err(|e| bad(&e))?;
    let (mut fields, mut files) = (Map::new(), vec![]);
    while let Some(f) = form.next_field().await.map_err(|e| bad(&e))? {
        let key = f.name().unwrap_or("").to_string();
        match f.file_name().map(str::to_string) {
            Some(name) => {
                let mime = f.content_type().unwrap_or("text/plain").to_string();
                files.push(data_url(
                    &name,
                    &mime,
                    &f.bytes().await.map_err(|e| bad(&e))?,
                ));
            }
            None => {
                let t = f.text().await.map_err(|e| bad(&e))?;
                fields.insert(key, json!(t));
            }
        }
    }
    Ok((Value::Object(fields), files))
}

/// Adds or replays one loader, then updates the index.
async fn ingest(
    s: &AppState,
    (ws, by): (&str, &str),
    id: &str,
    b: &Value,
    files: Vec<String>,
) -> Result<Value, ApiError> {
    let on = |k: &str| b[k] == true || b[k] == "true";
    let mut row = store(s, ws, id).await?;
    let metadata = match &b["metadata"] {
        Value::Null => Map::new(),
        Value::Object(m) => m.clone(),
        Value::String(t) if t.trim().is_empty() => Map::new(),
        Value::String(t) => {
            serde_json::from_str(t).map_err(|_| ApiError::bad_request("Error: Invalid metadata"))?
        }
        _ => return Err(ApiError::bad_request("Error: Invalid metadata")),
    };
    let doc = text(b, "docId");
    let base = match doc {
        "" => Value::Null,
        d => find_loader(&row, d)
            .ok_or_else(|| ApiError::not_found(format!("Document loader {d} not found")))?,
    };
    // `{name, config}` of the request over the saved component.
    let merged = |k: &str, name: &str, config: &Value| {
        let new = object(&b[k]);
        let chosen = new.get("name").and_then(Value::as_str).unwrap_or(name);
        let mut c = if chosen == name {
            object(config)
        } else {
            Map::new()
        };
        c.extend(object(new.get("config").unwrap_or(&Value::Null)));
        (chosen.to_string(), c)
    };
    let (loader, mut config) = merged("loader", text(&base, "loaderId"), &base["loaderConfig"]);
    if loader.is_empty() {
        return Err(ApiError::internal("Loader not configured"));
    }
    let (splitter, splitter_config) = merged(
        "splitter",
        text(&base, "splitterId"),
        &base["splitterConfig"],
    );
    if !files.is_empty() {
        let field = file_field(&loader).ok_or_else(|| {
            ApiError::bad_request(format!("The loader {loader} does not accept files"))
        })?;
        config.insert(field.into(), json!(files));
    }
    if !metadata.is_empty() {
        let mut m = object(config.get("metadata").unwrap_or(&Value::Null));
        m.extend(metadata);
        config.insert("metadata".into(), json!(m));
    }
    let component_of = |k: &str, col: &str| {
        let (n, c) = component(&row, col).unwrap_or_default();
        merged(k, &n, &json!(c))
    };
    let (vs, vs_config) = component_of("vectorStore", "vectorStoreConfig");
    let (emb, emb_config) = component_of("embedding", "embeddingConfig");
    if vs.is_empty() {
        return Err(ApiError::internal("Vector store not configured"));
    }
    if emb.is_empty() {
        return Err(ApiError::internal("Embedding not configured"));
    }
    if on("createNewDocStore") {
        let name = object(&b["docStore"]);
        row = new_store(s, ws, &name).await?;
    }
    let id = str_col(&row, "id").to_string();
    save_config(
        s,
        ws,
        &row,
        &json!({"embeddingName": emb, "embeddingConfig": emb_config, "vectorStoreName": vs, "vectorStoreConfig": vs_config}),
    )
    .await?;
    let replace = !on("createNewDocStore") && on("replaceExisting") && !doc.is_empty();
    if !replace && files_are_stored(&loader, &config) {
        // The new loader gets its own copy of the files.
        let copies = source_files(s, text(&base, "storeId"), doc, &loader, &config).await?;
        let field = file_field(&loader).unwrap_or_default();
        let list: Vec<String> = copies
            .iter()
            .map(|f| data_url(&f.name, "application/octet-stream", &f.data))
            .collect();
        config.insert(field.into(), json!(list));
    }
    let name = match text(b, "loaderName") {
        "" => text(&base, "loaderName"),
        n => n,
    };
    let mut body = json!({"id": if replace { doc } else { "" }, "loaderId": loader, "loaderName": name, "loaderConfig": config, "splitterId": splitter, "splitterConfig": splitter_config});
    for k in [
        "processingMode",
        "processingModel",
        "pagesNumberMax",
        "usePageImages",
    ] {
        body[k] = if b[k].is_null() {
            base[k].clone()
        } else {
            b[k].clone()
        };
    }
    let saved = save_loader(s, &row, &body).await?;
    let doc = text(&saved, "id").to_string();
    let started = jobs::start(
        s,
        (ws, &id, Some(&doc), by),
        ("upsert", process_steps(&row) + index_steps(&row)),
        Work::Replay {
            loader: doc.clone(),
            reindex: false,
        },
    )
    .await?;
    let mut r = started.answer(false).await?;
    r["docId"] = json!(doc);
    r["storeId"] = json!(id);
    Ok(r)
}

fn files_are_stored(loader: &str, config: &Map<String, Value>) -> bool {
    file_field(loader).is_some_and(|f| !stored(config, f).is_empty())
}

pub async fn api_upsert(
    State(s): State<AppState>,
    user: User,
    Path(id): Path<String>,
    req: Request,
) -> ApiResult {
    let (b, files) = body(&s, req).await?;
    let (ws, by) = (user.ws().to_string(), user.0.id.clone());
    let r = detached(async move { ingest(&s, (&ws, &by), &id, &b, files).await }).await?;
    Ok(Json(r))
}

/// Replays the loaders, or the given items, then updates the index.
pub async fn api_refresh(
    State(s): State<AppState>,
    user: User,
    Path(id): Path<String>,
    req: Request,
) -> ApiResult {
    let (b, _) = body(&s, req).await?;
    let row = store(&s, user.ws(), &id).await?;
    let (ws, by) = (user.ws().to_string(), user.0.id.clone());
    let r = detached(async move {
        if let Some(items) = b["items"].as_array().filter(|a| !a.is_empty()) {
            let mut out = vec![];
            for i in items {
                out.push(ingest(&s, (&ws, &by), &id, i, vec![]).await?);
            }
            return Ok(json!(out));
        }
        let all = loaders(&row);
        let steps = all.len() * process_steps(&row) + index_steps(&row);
        let loaders = all.iter().map(|l| text(l, "id").to_string()).collect();
        let started = jobs::start(
            &s,
            (&ws, &id, None, &by),
            ("sync", steps),
            Work::Sync { loaders },
        )
        .await?;
        started.answer(false).await
    })
    .await?;
    Ok(Json(r))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_names_stay_in_their_folder() {
        assert_eq!(file_name("../../etc/pass:wd"), "pass_wd");
        assert_eq!(file_name("C:\\a\\b.txt"), "b.txt");
        assert_eq!(file_name(".."), "file");
        assert_eq!(file_name(&"é".repeat(400)).chars().count(), 150);
    }

    #[test]
    fn uploaded_files() {
        let a = data_url("a.txt", "text/plain", b"hello");
        let list = json!(json!([a, a]).to_string());
        let f = uploads(&list).unwrap_or_default();
        let names: Vec<&str> = f.iter().map(|f| f.1.name.as_str()).collect();
        assert_eq!(names, ["a.txt", "_a.txt"]);
        assert_eq!(f[0].1.data, b"hello");
        assert!(uploads(&json!("data:x;base64,***,filename:a")).is_err());
    }

    #[test]
    fn vectors_are_kept_exactly() {
        let v = vec![0.1, -2.5, f32::MIN_POSITIVE];
        assert_eq!(decode(&encode(&v)), v);
    }
}
