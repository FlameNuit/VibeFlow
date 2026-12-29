//! Knowledge graph of a store: construction, consistency and visualisation
//! (`RAG_HYBRIDE_GRAPHE_CONNAISSANCES.md` §8, §9.3).

use super::jobs::{self, Job};
use super::pipeline::{ask, digest, loader_sources};
use super::{CONFIG, Row, VIEW, edit_loaders, loaders, object, remove_files, store, text};
use crate::auth::User;
use crate::cluster::Exclusive;
use crate::crud::Qs;
use crate::error::{ApiError, ApiResult};
use crate::services::{chat_model, credential_data};
use crate::state::{AppState, obj};
use crate::workspaces::{CREDENTIAL, with_shared};
use axum::Json;
use axum::extract::{Path, Query as Params, State};
use futures::{FutureExt, StreamExt};
use serde_json::{Map, Value, json};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use tokio::sync::RwLock;
use vibeflow_db::{Query, json_col, schema, str_col};
use vibeflow_kg::{
    Connection, Engine, Extraction, Filter, Graph, Node, PROMPT_VERSION, Provenance, Relation,
    Storage, kind, relation, short_hash,
};
use vibeflow_llm::{ChatMessage, ChatModel};

/// Chunks read between two writings.
const BATCH: usize = 20;
const FIRST_PAGE: usize = 300;
const MAX_PAGE: usize = 2000;
const SAME_NAME: f32 = 0.92;

pub struct Config {
    pub engine: Option<Engine>,
    pub raw: Map<String, Value>,
}

impl Config {
    pub fn of(row: &Row) -> Self {
        Self {
            engine: Engine::parse(str_col(row, "kgEngine")),
            raw: json_col(row, "kgConfig")
                .map(|v| object(&v))
                .unwrap_or_default(),
        }
    }
    fn get(&self, k: &str) -> &Value {
        self.raw.get(k).unwrap_or(&Value::Null)
    }
    fn min_confidence(&self) -> f32 {
        let v = self.get("minConfidence");
        v.as_f64()
            .or_else(|| v.as_str()?.trim().parse().ok())
            .unwrap_or(0.5)
            .clamp(0.0, 1.0) as f32
    }
    fn list(&self, k: &str) -> Vec<String> {
        let items: Vec<String> = match self.get(k) {
            Value::Array(a) => a
                .iter()
                .filter_map(|v| v.as_str().map(String::from))
                .collect(),
            Value::String(t) => t.split(',').map(String::from).collect(),
            _ => vec![],
        };
        items
            .iter()
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty())
            .collect()
    }
    fn types(&self) -> Vec<String> {
        match self.list("entityTypes") {
            l if l.is_empty() => vibeflow_kg::ENTITY_TYPES
                .iter()
                .map(|t| t.to_string())
                .collect(),
            l => l,
        }
    }
    fn semantic(&self) -> bool {
        matches!(self.get("semanticMerge"), Value::Bool(true))
    }
    fn model(&self) -> Option<&Value> {
        Some(self.get("model")).filter(|m| !text(m, "name").is_empty())
    }
    fn credential(&self) -> &str {
        self.get("credential").as_str().unwrap_or("")
    }
}

fn unavailable(e: impl std::fmt::Display) -> ApiError {
    ApiError::bad_request(format!("Graph engine unavailable: {e}"))
}

// ------------------------------------------------------------------ open graphs

pub struct Open {
    /// Engine and credential.
    key: String,
    engine: Engine,
    /// `None` in queue mode for an embedded engine: its file accepts one opening only, so each
    /// process opens it for the time of a reading or of a writing.
    storage: Option<Box<dyn Storage>>,
    pub graph: RwLock<Graph>,
}

/// Graphs in memory.
#[derive(Default)]
pub struct Graphs {
    open: Mutex<HashMap<String, Arc<Open>>>,
    opening: tokio::sync::Mutex<()>,
}

impl Graphs {
    fn opened(&self) -> std::sync::MutexGuard<'_, HashMap<String, Arc<Open>>> {
        self.open.lock().unwrap_or_else(PoisonError::into_inner)
    }
    pub fn forget(&self, store: &str) {
        self.opened().remove(store);
    }
    pub fn clear(&self) {
        self.opened().clear();
    }
}

/// Opens the file of a graph that several processes use, each in its turn.
async fn share(
    s: &AppState,
    engine: Engine,
    id: &str,
) -> Result<(Box<dyn Storage>, Exclusive), ApiError> {
    let turn = s.exclusive(&format!("graph:{id}")).await?;
    let x = vibeflow_kg::open(engine, id, &index_dir(s, id), None).await;
    Ok((x.map_err(unavailable)?, turn))
}

/// Folder of the indexes of a store. The identifier is made by this server.
pub fn index_dir(s: &AppState, store: &str) -> PathBuf {
    s.cfg.rag_index_path.join(store)
}

pub fn keyword_dir(s: &AppState, store: &str) -> PathBuf {
    index_dir(s, store).join("bm25")
}

async fn connection(s: &AppState, ws: &str, credential: &str) -> Result<Connection, ApiError> {
    if credential.is_empty() {
        return Err(unavailable("choose a Neo4j credential"));
    }
    let c = credential_data(s, ws, credential)
        .await
        .map_err(unavailable)?;
    let get = |k: &str| c.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    Ok(Connection {
        url: get("url"),
        user: get("username"),
        password: get("password"),
    })
}

/// Graph of a store, read from its engine the first time.
pub async fn open(s: &AppState, ws: &str, row: &Row) -> Result<Arc<Open>, ApiError> {
    let cfg = Config::of(row);
    let id = str_col(row, "id");
    let engine = cfg
        .engine
        .ok_or_else(|| ApiError::bad_request("This store has no knowledge graph"))?;
    let key = format!("{}:{}", engine.id(), cfg.credential());
    let graphs = &s.docs.graphs;
    let _one = graphs.opening.lock().await;
    if let Some(o) = graphs.opened().get(id).filter(|o| o.key == key) {
        return Ok(o.clone());
    }
    let server = match engine {
        Engine::Neo4j => Some(connection(s, ws, cfg.credential()).await?),
        _ => None,
    };
    let ((nodes, relations), storage) = if s.queue.is_some() && server.is_none() {
        let (x, turn) = share(s, engine, id).await?;
        let r = x.load().await;
        drop(x);
        turn.release().await;
        (r.map_err(unavailable)?, None)
    } else {
        let x = vibeflow_kg::open(engine, id, &index_dir(s, id), server.as_ref())
            .await
            .map_err(unavailable)?;
        (x.load().await.map_err(unavailable)?, Some(x))
    };
    let o = Arc::new(Open {
        key,
        engine,
        storage,
        graph: RwLock::new(Graph::load(nodes, relations)),
    });
    let mut m = graphs.opened();
    if m.len() >= 8 {
        // Those in use stay open until the end of their request.
        m.retain(|_, o| Arc::strong_count(o) > 1);
    }
    m.insert(id.into(), o.clone());
    Ok(o)
}

/// Graph of a store that is about to change: read again when another process may have changed it.
async fn open_to_write(s: &AppState, ws: &str, row: &Row) -> Result<Arc<Open>, ApiError> {
    if s.queue.is_some() {
        s.docs.graphs.forget(str_col(row, "id"));
    }
    open(s, ws, row).await
}

impl Open {
    async fn save(&self, s: &AppState, store: &str, g: &mut Graph) -> Result<(), ApiError> {
        if g.changes().is_empty() {
            return Ok(());
        }
        let written = match &self.storage {
            Some(x) => x.write(g, g.changes()).await,
            None => {
                let (x, turn) = share(s, self.engine, store).await?;
                let r = x.write(g, g.changes()).await;
                drop(x);
                turn.release().await;
                r
            }
        };
        match written {
            Ok(()) => {
                g.written();
                Ok(())
            }
            Err(e) => {
                // The memory does not match the engine any more: it is read again next time.
                s.docs.graphs.forget(store);
                Err(unavailable(e))
            }
        }
    }
}

/// Deletes the graph of a store. A server that does not answer does not prevent the deletion.
pub async fn delete(s: &AppState, ws: &str, row: &Row) {
    let id = str_col(row, "id");
    let cfg = Config::of(row);
    if cfg.engine == Some(Engine::Neo4j) {
        let done = async {
            let o = open(s, ws, row).await?;
            match &o.storage {
                Some(x) => x.clear().await.map_err(unavailable),
                None => Ok(()),
            }
        };
        if let Err(e) = done.await {
            tracing::warn!("graph of the store {id} not deleted from the server: {e}");
        }
    }
    s.docs.graphs.forget(id);
    // Refused only when Redis does not answer: the files are then deleted without waiting.
    let _turn = s.exclusive(&format!("graph:{id}")).await.ok();
    for f in ["graph.redb", "graph.grafeo"] {
        let path = index_dir(s, id).join(f);
        // Windows keeps a file until its last reader has closed it.
        for _ in 0..20 {
            if !path.exists() {
                break;
            }
            let r = if path.is_dir() {
                std::fs::remove_dir_all(&path)
            } else {
                std::fs::remove_file(&path)
            };
            if r.is_ok() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
    }
}

/// Deletes every index of a store.
pub async fn forget_store(s: &AppState, ws: &str, row: &Row) {
    delete(s, ws, row).await;
    remove_files(&index_dir(s, str_col(row, "id")));
}

/// Removes the contribution of a loader.
pub async fn forget_loader(
    s: &AppState,
    ws: &str,
    row: &Row,
    loader: &str,
) -> Result<(), ApiError> {
    if Config::of(row).engine.is_none() || str_col(row, "kgStatus").is_empty() {
        return Ok(());
    }
    let o = open_to_write(s, ws, row).await?;
    let mut g = o.graph.write().await;
    g.forget(|p| p.source_id == loader);
    o.save(s, str_col(row, "id"), &mut g).await
}

// ------------------------------------------------------------------ construction

/// Origin of a node of the structure.
fn origin(loader: &str, source: &str, version: i64, segment: &str) -> Provenance {
    Provenance {
        document_id: source.into(),
        document_version: version as u32,
        source_id: loader.into(),
        segment_id: segment.into(),
        ..Default::default()
    }
}

fn of_chunk(c: &Row) -> Provenance {
    let m = json_col(c, "metadata").unwrap_or_default();
    Provenance {
        chunk_id: Some(str_col(c, "id").into()),
        ..origin(
            str_col(c, "docId"),
            text(&m, "source_id"),
            c["documentVersion"].as_i64().unwrap_or(1),
            str_col(c, "segmentId"),
        )
    }
}

fn chunk_node(store: &str, chunk: &str) -> String {
    format!("{store}:chunk:{chunk}")
}

/// Documents, segments, chunks, summaries and categories: no model is needed.
async fn structure(
    s: &AppState,
    sid: &str,
    loader: &Value,
    chunks: &[&Row],
    keys: &[String],
    g: &mut Graph,
) -> Result<(), ApiError> {
    let lid = text(loader, "id");
    for src in loader_sources(s, sid, lid).await? {
        let source = str_col(&src, "sourceId");
        let version = src["currentVersion"].as_i64().unwrap_or(1);
        let doc = format!("{sid}:doc:{source}");
        let from = origin(lid, source, version, "");
        let uri = str_col(&src, "uri");
        let title = uri.rsplit(['/', '\\']).find(|t| !t.is_empty());
        let mut n = Node::new(
            doc.clone(),
            kind::DOCUMENT,
            title.unwrap_or(uri),
            from.clone(),
        );
        n.props = obj([
            ("uri", json!(uri)),
            ("version", json!(version)),
            ("loader", loader["loaderName"].clone()),
        ]);
        g.upsert_node(n);
        let q = Query::new()
            .eq("storeId", sid)
            .eq("sourceId", source)
            .eq("version", version)
            .order("segmentIndex", false);
        let mut previous: Option<String> = None;
        let mut last_chunk: Option<String> = None;
        for seg in s.db.find(&schema::DOCUMENT_STORE_SEGMENT, &q).await? {
            let seg_id = str_col(&seg, "id");
            let mine: Vec<&&Row> = chunks
                .iter()
                .filter(|c| str_col(c, "segmentId") == seg_id)
                .collect();
            if mine.is_empty() {
                continue;
            }
            let from = origin(lid, source, version, seg_id);
            let id = format!("{sid}:seg:{source}:{version}:{}", seg["segmentIndex"]);
            let pages = format!("Pages {}-{}", seg["pageStart"], seg["pageEnd"]);
            let section = str_col(&seg, "sectionPath");
            let name = if section.is_empty() {
                pages.clone()
            } else {
                section.to_string()
            };
            let mut n = Node::new(id.clone(), kind::SEGMENT, name, from.clone());
            n.props = obj([("pages", json!(pages)), ("section", json!(section))]);
            g.upsert_node(n);
            g.upsert_relation(Relation::new(
                &doc,
                relation::CONTAINS,
                "",
                &id,
                from.clone(),
            ));
            if let Some(p) = previous.replace(id.clone()) {
                g.upsert_relation(Relation::new(&p, relation::NEXT, "", &id, from.clone()));
            }
            if str_col(&src, "processingMode") == "summary" {
                let md = super::pipeline::work_dir(s, sid).join(str_col(&seg, "mdPath"));
                let t = tokio::fs::read_to_string(md).await.unwrap_or_default();
                let sum = format!("{sid}:sum:{seg_id}");
                let mut n = Node::new(
                    sum.clone(),
                    kind::SUMMARY,
                    format!("Summary: {pages}"),
                    from.clone(),
                );
                n.props = obj([("text", json!(t))]);
                g.upsert_node(n);
                g.upsert_relation(Relation::new(
                    &sum,
                    relation::SUMMARIZES,
                    "",
                    &id,
                    from.clone(),
                ));
            }
            for c in mine {
                let from = of_chunk(c);
                let cid = chunk_node(sid, str_col(c, "id"));
                let name = format!("Chunk {}", c["chunkNo"]);
                let mut n = Node::new(cid.clone(), kind::CHUNK, name, from.clone());
                let extract: String = str_col(c, "pageContent").chars().take(200).collect();
                n.props = obj([
                    ("index", c["chunkNo"].clone()),
                    ("extract", json!(extract)),
                    ("vectorId", c["vectorId"].clone()),
                    ("chunkId", c["id"].clone()),
                ]);
                g.upsert_node(n);
                g.upsert_relation(Relation::new(
                    &id,
                    relation::HAS_CHUNK,
                    "",
                    &cid,
                    from.clone(),
                ));
                if let Some(p) = last_chunk.replace(cid.clone()) {
                    g.upsert_relation(Relation::new(&p, relation::NEXT, "", &cid, from));
                }
            }
        }
        let meta = chunks
            .iter()
            .filter_map(|c| json_col(c, "metadata"))
            .find(|m| text(m, "source_id") == source)
            .unwrap_or_default();
        for k in keys {
            let name = match &meta[k] {
                Value::String(t) if !t.trim().is_empty() => t.trim().to_string(),
                v @ (Value::Number(_) | Value::Bool(_)) => v.to_string(),
                _ => continue,
            };
            let id = format!(
                "{sid}:cat:{}",
                short_hash(&[&vibeflow_kg::normalize(&name)])
            );
            g.upsert_node(Node::new(id.clone(), kind::CATEGORY, name, from.clone()));
            let r = Relation::new(&doc, relation::IN_CATEGORY, k, &id, from.clone());
            g.upsert_relation(r);
        }
    }
    Ok(())
}

/// Extraction of a chunk; a wrong answer is asked again once.
async fn extract(
    model: &dyn ChatModel,
    t: &str,
    types: &[String],
    job: &Job,
) -> Result<Extraction, ApiError> {
    let mut messages = vec![
        ChatMessage::system(vibeflow_kg::prompt(types)),
        ChatMessage::user(t),
    ];
    for _ in 0..2 {
        let schema = Some(vibeflow_kg::schema());
        let answer = ask(model, messages.clone(), schema, &job.cancel).await?;
        let found = vibeflow_llm::extract_json(&answer).and_then(|v| Extraction::parse(&v, types));
        if let Some(e) = found {
            return Ok(e);
        }
        messages.push(ChatMessage::assistant(answer));
        messages.push(ChatMessage::user("This answer is refused: answer with one JSON object that holds the lists entities, relations, concepts and references."));
    }
    Err(ApiError::bad_request(
        "the model did not return the expected JSON object",
    ))
}

async fn all_chunks(s: &AppState, sid: &str) -> Result<Vec<Row>, ApiError> {
    let q = Query::new()
        .eq("storeId", sid)
        .order("docId", false)
        .order("chunkNo", false);
    Ok(s.db.find(&schema::DOCUMENT_STORE_FILE_CHUNK, &q).await?)
}

async fn set_status(s: &AppState, sid: &str, status: &str) -> Result<(), ApiError> {
    let up = obj([("kgStatus", json!(status))]);
    s.db.update(&schema::DOCUMENT_STORE, sid, up).await?;
    Ok(())
}

/// Creates or completes the graph, for one loader or for all.
pub async fn build(
    s: &AppState,
    ws: &str,
    sid: &str,
    only: Option<&str>,
    job: &Job,
) -> Result<(), ApiError> {
    job.step("Building the graph", 0).await?;
    let row = store(s, ws, sid).await?;
    let r = build_steps(s, ws, &row, only, job).await;
    let status = match &r {
        Ok(0) => "BUILT",
        Ok(_) => "PARTIAL",
        Err(e) if jobs::is_cancelled(e) => "STALE",
        Err(_) => "FAILED",
    };
    set_status(s, sid, status).await?;
    r.map(|_| ())
}

/// Returns the number of chunks that could not be read.
async fn build_steps(
    s: &AppState,
    ws: &str,
    row: &Row,
    only: Option<&str>,
    job: &Job,
) -> Result<usize, ApiError> {
    let sid = str_col(row, "id");
    let cfg = Config::of(row);
    let o = job.until_cancelled(open_to_write(s, ws, row)).await??;
    set_status(s, sid, "BUILDING").await?;
    let all = loaders(row);
    let scope: Vec<&Value> = all
        .iter()
        .filter(|l| only.is_none_or(|id| text(l, "id") == id))
        .collect();
    let rows = all_chunks(s, sid).await?;
    let chunks: Vec<&Row> = rows
        .iter()
        .filter(|c| scope.iter().any(|l| text(l, "id") == str_col(c, "docId")))
        .collect();

    let types = cfg.types();
    let (model, extractor) = match cfg.model() {
        None => (None, String::new()),
        Some(m) => {
            let model = chat_model(s, ws, m)
                .await
                .map_err(|e| ApiError::bad_request(format!("Extraction model unavailable: {e}")))?;
            let x = format!("{}@{PROMPT_VERSION}", model.model_name());
            (Some(model), x)
        }
    };
    if model.is_none() {
        job.warn("No extraction model is chosen: the graph holds the documents and their chunks, without entities");
    }
    let key = |c: &Row| {
        digest(&[
            &extractor,
            &json!(types).to_string(),
            &format!("{} {}", cfg.min_confidence(), cfg.semantic()),
            str_col(c, "pageContent"),
        ])
    };

    // What is gone or has changed leaves the graph first.
    let todo: Vec<&Row> = {
        let mut g = o.graph.write().await;
        let known: HashSet<&str> = rows.iter().map(|c| str_col(c, "id")).collect();
        let mut versions: HashMap<String, i64> = HashMap::new();
        for l in &scope {
            for src in loader_sources(s, sid, text(l, "id")).await? {
                let v = src["currentVersion"].as_i64().unwrap_or(1);
                versions.insert(str_col(&src, "sourceId").into(), v);
            }
        }
        let todo: Vec<&Row> = chunks
            .iter()
            .copied()
            .filter(|c| {
                g.node(&chunk_node(sid, str_col(c, "id"))).is_none()
                    || str_col(c, "graphHash") != key(c)
            })
            .collect();
        let again: HashSet<&str> = todo.iter().map(|c| str_col(c, "id")).collect();
        let loaders: HashSet<&str> = all.iter().map(|l| text(l, "id")).collect();
        let mine: HashSet<&str> = scope.iter().map(|l| text(l, "id")).collect();
        g.forget(|p| {
            if !loaders.contains(p.source_id.as_str()) {
                return true;
            }
            mine.contains(p.source_id.as_str())
                && (versions.get(&p.document_id) != Some(&i64::from(p.document_version))
                    || p.chunk_id
                        .as_deref()
                        .is_some_and(|c| !known.contains(c) || again.contains(c)))
        });
        let keys = cfg.list("categoryKeys");
        for l in &scope {
            structure(s, sid, l, &chunks, &keys, &mut g).await?;
        }
        o.save(s, sid, &mut g).await?;
        todo
    };

    let mut failed: HashMap<&str, usize> = HashMap::new();
    let mut weak = 0;
    if let Some(model) = &model {
        job.total(todo.len());
        let embedder = if cfg.semantic() {
            Some(super::embedder(s, ws, row).await?)
        } else {
            None
        };
        let mut reasons: Vec<String> = vec![];
        for batch in todo.chunks(BATCH) {
            job.check().await?;
            // Boxed: the compiler cannot prove that a stream of closures may change thread.
            let mut reads = Vec::with_capacity(batch.len());
            for &c in batch {
                let (model, types) = (model.as_ref(), &types);
                reads.push(
                    async move {
                        let r = extract(model, str_col(c, "pageContent"), types, job).await;
                        job.advance(1);
                        (c, r)
                    }
                    .boxed(),
                );
            }
            let found: Vec<_> = futures::stream::iter(reads)
                .buffered(s.cfg.rag_segment_concurrency)
                .collect()
                .await;
            let mut vectors: HashMap<String, Vec<f32>> = HashMap::new();
            if let Some(e) = &embedder {
                let mut names: Vec<String> = found
                    .iter()
                    .filter_map(|(_, r)| r.as_ref().ok())
                    .flat_map(Extraction::names)
                    .collect();
                names.sort();
                names.dedup();
                for part in names.chunks(super::BATCH) {
                    let v = job.until_cancelled(e.embed(part)).await??;
                    vectors.extend(part.iter().cloned().zip(v));
                }
            }
            let mut g = o.graph.write().await;
            let mut done = vec![];
            for (c, r) in found {
                match r {
                    Err(e) if jobs::is_cancelled(&e) => {}
                    Err(e) => {
                        *failed.entry(str_col(c, "docId")).or_default() += 1;
                        reasons.push(format!("chunk {}: {}", c["chunkNo"], e.message));
                    }
                    Ok(x) => {
                        let from = vibeflow_kg::Source {
                            store: sid,
                            chunk_node: &chunk_node(sid, str_col(c, "id")),
                            from: of_chunk(c),
                            extractor: &extractor,
                            min_confidence: cfg.min_confidence(),
                        };
                        let v = embedder.as_ref().map(|_| (&vectors, SAME_NAME));
                        weak += x.apply(&mut g, &from, v);
                        done.push(c);
                    }
                }
            }
            o.save(s, sid, &mut g).await?;
            drop(g);
            for c in done {
                let up = obj([("graphHash", json!(key(c)))]);
                s.db.update(&schema::DOCUMENT_STORE_FILE_CHUNK, str_col(c, "id"), up)
                    .await?;
            }
        }
        job.check().await?;
        if weak > 0 {
            job.note("ignoredRelations", json!(weak));
        }
        let n: usize = failed.values().sum();
        if n > 0 {
            reasons.truncate(20);
            job.warn(format!(
                "Graph indexing partially failed: {n} chunks ({})",
                reasons.join("; ")
            ));
        }
    }
    let g = o.graph.read().await;
    let numbers: Vec<(String, Value)> = scope
        .iter()
        .map(|l| {
            let id = text(l, "id");
            let st = g.stats(Some(id));
            let warnings = failed.get(id).copied().unwrap_or(0);
            let status = if warnings > 0 { "PARTIAL" } else { "BUILT" };
            (id.to_string(), json!({"nodes": st.nodes, "relations": st.relations, "graph": {"status": status, "warnings": warnings}}))
        })
        .collect();
    drop(g);
    edit_loaders(s, sid, |all| {
        for (id, v) in numbers {
            let l = all.iter_mut().find(|l| text(l, "id") == id);
            if let (Some(l), Some(v)) = (l.and_then(Value::as_object_mut), v.as_object()) {
                l.extend(v.clone());
            }
        }
    })
    .await?;
    Ok(failed.values().sum())
}

/// Differences between the chunks, the vectors and the graph, `(of the loader, of the store)`.
/// Those of the loader are reported.
pub async fn validate(
    s: &AppState,
    ws: &str,
    sid: &str,
    only: Option<&str>,
    job: &Job,
) -> Result<(usize, usize), ApiError> {
    job.step("Checking the indexes", 1).await?;
    let row = store(s, ws, sid).await?;
    type Ids = HashSet<(String, String)>;
    let chunks: Ids = all_chunks(s, sid)
        .await?
        .iter()
        .map(|c| (str_col(c, "docId").into(), str_col(c, "id").into()))
        .collect();
    let q = Query::new().eq("storeId", sid);
    let vectors: Ids =
        s.db.find(&schema::DOCUMENT_STORE_VECTOR, &q)
            .await?
            .iter()
            .map(|v| (str_col(v, "docId").into(), str_col(v, "chunkId").into()))
            .collect();
    let mut wrong: Vec<(String, String)> = chunks.symmetric_difference(&vectors).cloned().collect();
    if Config::of(&row).engine.is_some() {
        let o = open(s, ws, &row).await?;
        let g = o.graph.read().await;
        let nodes: Ids = g
            .nodes()
            .filter(|n| n.kind == kind::CHUNK)
            .filter_map(|n| {
                let chunk = n.props.get("chunkId")?.as_str()?;
                Some((n.provenance.first()?.source_id.clone(), chunk.to_string()))
            })
            .collect();
        wrong.extend(chunks.symmetric_difference(&nodes).cloned());
    }
    job.advance(1);
    let mine = wrong
        .iter()
        .filter(|w| only.is_none_or(|l| w.0 == l))
        .count();
    if mine > 0 {
        job.warn(format!(
            "Vector store and graph are out of sync ({mine} differences): synchronise the sources"
        ));
    }
    Ok((mine, wrong.len()))
}

// ------------------------------------------------------------------ routes

/// Neo4j credentials of the workspace, each one tried.
async fn servers(s: &AppState, ws: &str) -> Result<Vec<Value>, ApiError> {
    let rows = with_shared(s, &schema::CREDENTIAL, CREDENTIAL, ws, |q| {
        q.eq("credentialName", "neo4jApi").order("name", false)
    })
    .await?;
    Ok(futures::future::join_all(rows.iter().map(async |r| {
        let state = test(s, ws, Engine::Neo4j, str_col(r, "id")).await;
        let reason = state.err().map(|e| e.message);
        json!({"id": r["id"], "name": r["name"], "available": reason.is_none(), "reason": reason})
    }))
    .await)
}

/// Really connects to the engine.
async fn test(s: &AppState, ws: &str, engine: Engine, credential: &str) -> Result<(), ApiError> {
    let dir = s
        .cfg
        .rag_index_path
        .join(format!("test-{}", vibeflow_core::new_id()));
    let server = match engine {
        Engine::Neo4j => Some(connection(s, ws, credential).await?),
        _ => None,
    };
    let r = async {
        let x = vibeflow_kg::open(engine, "test", &dir, server.as_ref()).await?;
        x.health().await
    }
    .await;
    if dir.exists() {
        remove_files(&dir);
    }
    r.map_err(unavailable)
}

/// `GET /document-store/graph-engines`
pub async fn engines(State(s): State<AppState>, user: User) -> ApiResult {
    user.need(VIEW)?;
    let mut out = vec![];
    for e in Engine::ALL {
        let mut servers_of = vec![];
        let reason = if e == Engine::Neo4j {
            servers_of = servers(&s, user.ws()).await?;
            match servers_of.first() {
                None => Some("no Neo4j credential in this workspace".to_string()),
                Some(_) if servers_of.iter().any(|x| x["available"] == true) => None,
                Some(x) => Some(text(x, "reason").replace("Graph engine unavailable: ", "")),
            }
        } else {
            let r = test(&s, user.ws(), e, "").await;
            r.err()
                .map(|e| e.message.replace("Graph engine unavailable: ", ""))
        };
        out.push(json!({"name": e.id(), "label": e.label(), "available": reason.is_none(), "reason": reason, "credentials": servers_of}));
    }
    Ok(Json(
        json!({"engines": out, "entityTypes": vibeflow_kg::ENTITY_TYPES}),
    ))
}

/// Refuses an engine that cannot be used.
pub async fn check_engine(
    s: &AppState,
    ws: &str,
    name: &str,
    config: &Map<String, Value>,
) -> Result<(), ApiError> {
    let engine = Engine::parse(name)
        .ok_or_else(|| ApiError::bad_request(format!("Unknown graph engine {name}")))?;
    let credential = config
        .get("credential")
        .and_then(Value::as_str)
        .unwrap_or("");
    test(s, ws, engine, credential).await
}

/// `POST /document-store/graph/:storeId/test` `{engine, credential}`
pub async fn test_connection(
    State(s): State<AppState>,
    user: User,
    Path(id): Path<String>,
    Json(b): Json<Value>,
) -> ApiResult {
    user.need(CONFIG)?;
    store(&s, user.ws(), &id).await?;
    check_engine(&s, user.ws(), text(&b, "engine"), &object(&b)).await?;
    Ok(Json(json!({"available": true})))
}

async fn opened_for(s: &AppState, user: &User, id: &str) -> Result<Arc<Open>, ApiError> {
    user.need(VIEW)?;
    let row = store(s, user.ws(), id).await?;
    open(s, user.ws(), &row).await
}

fn filter(q: &HashMap<String, String>) -> Filter {
    let get = |k: &str| q.get(k).filter(|v| !v.is_empty());
    let list = |k: &str| -> Vec<String> {
        get(k)
            .map(|v| v.split(',').map(String::from).collect())
            .unwrap_or_default()
    };
    Filter {
        kinds: list("types"),
        relations: list("relations"),
        min_confidence: get("minConfidence")
            .and_then(|v| v.parse().ok())
            .unwrap_or(0.0),
        source: get("sourceId").cloned(),
    }
}

/// `GET /document-store/graph/:storeId/subgraph`
/// `?limit&cursor&types&relations&minConfidence&sourceId`, or `?around=<node>`.
pub async fn subgraph(
    State(s): State<AppState>,
    user: User,
    Path(id): Path<String>,
    Params(q): Qs,
) -> ApiResult {
    let o = opened_for(&s, &user, &id).await?;
    let g = o.graph.read().await;
    let number = |k: &str| q.get(k).and_then(|v| v.parse::<usize>().ok());
    let limit = number("limit").unwrap_or(FIRST_PAGE).clamp(1, MAX_PAGE);
    if let Some(n) = q.get("around") {
        let depth = number("depth").unwrap_or(1).min(3);
        let part = g.neighbours(&[n], depth, limit);
        return Ok(Json(
            json!({"nodes": part.nodes, "relations": part.relations, "total": part.total, "nextCursor": null}),
        ));
    }
    let offset = number("cursor").unwrap_or(0);
    let part = g.page(&filter(&q), offset, limit);
    let next = offset + part.nodes.len();
    let next = (next < part.total).then(|| next.to_string());
    Ok(Json(
        json!({"nodes": part.nodes, "relations": part.relations, "total": part.total, "nextCursor": next}),
    ))
}

/// `GET /document-store/graph/:storeId/node/:nodeId`
pub async fn node(
    State(s): State<AppState>,
    user: User,
    Path((id, node)): Path<(String, String)>,
) -> ApiResult {
    let o = opened_for(&s, &user, &id).await?;
    let g = o.graph.read().await;
    let n = g
        .node(&node)
        .ok_or_else(|| ApiError::not_found(format!("Node {node} not found")))?;
    let mut n = n.clone();
    n.embedding = None;
    let name = |id: &str| g.node(id).map(|n| n.name.clone());
    let relations: Vec<Value> = g
        .relations_of(&node)
        .into_iter()
        .map(|r| {
            let mut v = json!(r);
            v["fromName"] = json!(name(&r.from));
            v["toName"] = json!(name(&r.to));
            v
        })
        .collect();
    Ok(Json(json!({"node": n, "relations": relations})))
}

/// `GET /document-store/graph/:storeId/search?q`
pub async fn search(
    State(s): State<AppState>,
    user: User,
    Path(id): Path<String>,
    Params(q): Qs,
) -> ApiResult {
    let o = opened_for(&s, &user, &id).await?;
    let g = o.graph.read().await;
    let hits = g.search(q.get("q").map(String::as_str).unwrap_or(""), &[], 20);
    let out: Vec<Value> = hits
        .iter()
        .filter_map(|h| {
            let n = g.node(&h.id)?;
            Some(json!({"id": n.id, "name": n.name, "kind": n.kind, "type": n.entity_type(), "score": h.score}))
        })
        .collect();
    Ok(Json(json!(out)))
}

/// `GET /document-store/graph/:storeId/stats?sourceId`
pub async fn stats(
    State(s): State<AppState>,
    user: User,
    Path(id): Path<String>,
    Params(q): Qs,
) -> ApiResult {
    let o = opened_for(&s, &user, &id).await?;
    let g = o.graph.read().await;
    let source = q
        .get("sourceId")
        .map(String::as_str)
        .filter(|v| !v.is_empty());
    Ok(Json(json!(g.stats(source))))
}
