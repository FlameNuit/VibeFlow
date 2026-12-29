//! Long treatments of the document stores: one at a time for each store, followed, paused and
//! cancelled by the user (`RAG_HYBRIDE_GRAPHE_CONNAISSANCES.md` §13).

use super::{Row, VIEW, Work, store, text};
use crate::auth::User;
use crate::cluster::{Exclusive, unavailable};
use crate::crud::Qs;
use crate::error::{ApiError, ApiResult};
use crate::state::{AppState, obj};
use axum::Json;
use axum::body::Body;
use axum::extract::{Path, Query as Params, State};
use axum::http::{HeaderValue, header};
use axum::response::Response;
use bytes::Bytes;
use futures::FutureExt;
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::panic::AssertUnwindSafe;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use tokio::sync::watch;
use vibeflow_db::{Cond, Query, json_col, now_db, schema, str_col};
use vibeflow_node_api::runtime::CancellationToken;
use vibeflow_queue::{Queue, QueueName};

/// Permission of the people who start a treatment: they also control it.
const CONTROL: &str = "documentStores:preview-process,documentStores:upsert-config";
const CANCELLED: u16 = 499;
/// A job shows at most this number of warnings; the others are counted.
const WARNINGS: usize = 100;

struct Progress {
    status: &'static str,
    step: String,
    index: usize,
    done: usize,
    total: usize,
    warnings: Vec<Value>,
    more_warnings: usize,
    /// Numbers added to the result.
    notes: Map<String, Value>,
    row: Row,
}

pub struct Job {
    s: AppState,
    pub id: String,
    steps: usize,
    progress: Mutex<Progress>,
    /// Counts the changes, for those who watch.
    changed: watch::Sender<u64>,
    paused: watch::Sender<bool>,
    pub cancel: CancellationToken,
    /// The states are saved one after the other.
    saving: tokio::sync::Mutex<()>,
}

/// Jobs done by this process.
#[derive(Default)]
pub struct Active(Mutex<HashMap<String, Arc<Job>>>);

const OPEN: [&str; 4] = ["QUEUED", "RUNNING", "PAUSED", "CANCELLING"];

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Name of the turns of a store.
fn queue(store: &str) -> String {
    format!("document-jobs:{store}")
}

/// Reserves a store for an immediate change; refused while a job uses it.
pub async fn reserve(s: &AppState, store: &str) -> Result<Exclusive, ApiError> {
    let turn = s.try_exclusive(&queue(store), "").await?;
    // In queue mode, a job may still wait for a worker.
    let waiting = match s.queue {
        Some(_) if turn.is_some() => {
            let q = open().eq("storeId", store);
            s.db.count(&schema::RAG_JOB, &q).await? > 0
        }
        _ => false,
    };
    turn.filter(|_| !waiting).ok_or_else(|| {
        ApiError::new(
            409,
            "Already being processed: wait for the end, or cancel the job",
        )
    })
}

fn open() -> Query {
    Query::new().cond(Cond::In("status", OPEN.map(Value::from).to_vec()))
}

/// Code of the messages of §14.
fn code(message: &str) -> &'static str {
    [
        ("Graph engine unavailable", "GRAPH_ENGINE_UNAVAILABLE"),
        ("Embedding generation failed", "EMBEDDING_FAILED"),
        ("Vector store error", "VECTOR_STORE_FAILED"),
        ("Summary model unavailable", "SUMMARY_MODEL_UNAVAILABLE"),
        ("Graph indexing partially failed", "GRAPH_PARTIAL"),
        ("No vision model configured", "VISION_MODEL_MISSING"),
        ("Keyword index missing", "KEYWORD_INDEX_MISSING"),
        ("Reranker unavailable", "RERANKER_UNAVAILABLE"),
        (
            "Vector store and graph are out of sync",
            "INCONSISTENT_INDEXES",
        ),
        ("Segment", "SEGMENT_FAILED"),
    ]
    .iter()
    .find(|c| message.starts_with(c.0))
    .map_or("", |c| c.1)
}

pub fn cancelled() -> ApiError {
    ApiError::new(CANCELLED, "Cancelled")
}

pub fn is_cancelled(e: &ApiError) -> bool {
    e.status == CANCELLED
}

impl Job {
    fn touch(&self) {
        self.changed.send_modify(|n| *n += 1);
    }

    /// Nothing changes any more after the end: an order may arrive just after it.
    async fn status(&self, status: &'static str, more: Map<String, Value>) {
        let _turn = self.saving.lock().await;
        let mut changes = more;
        {
            let mut p = lock(&self.progress);
            if p.row.get("endedAt").is_some_and(|v| !v.is_null()) {
                return;
            }
            p.status = status;
            changes.insert("status".into(), json!(status));
            let row = p.out(self.steps);
            for k in ["progress", "warnings"] {
                changes.insert(k.into(), json!(row[k].to_string()));
            }
            p.row.extend(changes.clone());
        }
        if let Err(e) = self.s.db.update(&schema::RAG_JOB, &self.id, changes).await {
            tracing::warn!("job {} not saved: {e}", self.id);
        }
        self.touch();
    }

    /// Starts the next step, which holds `total` items. Stops here when the job is cancelled.
    pub async fn step(&self, name: &str, total: usize) -> Result<(), ApiError> {
        {
            let mut p = lock(&self.progress);
            p.step = name.into();
            p.index += 1;
            p.done = 0;
            p.total = total;
        }
        self.touch();
        self.check().await
    }

    pub fn advance(&self, n: usize) {
        lock(&self.progress).done += n;
        self.touch();
    }

    /// Number of items of the current step, when it is known after its start.
    pub fn total(&self, n: usize) {
        lock(&self.progress).total = n;
        self.touch();
    }

    pub fn note(&self, key: &str, v: Value) {
        lock(&self.progress).notes.insert(key.into(), v);
    }

    pub fn warn(&self, message: impl Into<String>) {
        let m = message.into();
        tracing::warn!("job {}: {m}", self.id);
        let mut p = lock(&self.progress);
        if p.warnings.len() < WARNINGS {
            p.warnings.push(json!({"code": code(&m), "message": m}));
        } else {
            p.more_warnings += 1;
        }
    }

    /// Between two batches: waits while the job is paused, and stops it when it is cancelled.
    pub async fn check(&self) -> Result<(), ApiError> {
        let mut paused = self.paused.subscribe();
        if *paused.borrow_and_update() && !self.cancel.is_cancelled() {
            self.status("PAUSED", Map::new()).await;
            let resumed = tokio::select! {
                () = self.cancel.cancelled() => false,
                r = paused.wait_for(|p| !p) => r.is_ok(),
            };
            if resumed {
                self.status("RUNNING", Map::new()).await;
            }
        }
        if self.cancel.is_cancelled() {
            Err(cancelled())
        } else {
            Ok(())
        }
    }

    /// Gives up the waiting of `f` when the job is cancelled.
    pub async fn until_cancelled<T>(&self, f: impl Future<Output = T>) -> Result<T, ApiError> {
        tokio::select! {
            biased;
            () = self.cancel.cancelled() => Err(cancelled()),
            v = f => Ok(v),
        }
    }

    fn out(&self) -> Value {
        lock(&self.progress).out(self.steps)
    }
}

impl Progress {
    fn out(&self, steps: usize) -> Value {
        let mut warnings = self.warnings.clone();
        if self.more_warnings > 0 {
            warnings.push(
                json!({"code": "", "message": format!("{} more warnings", self.more_warnings)}),
            );
        }
        let part = match self.total {
            0 => 0.0,
            t => self.done.min(t) as f64 / t as f64,
        };
        let over = matches!(self.status, "COMPLETED" | "COMPLETED_WITH_WARNINGS");
        let percent = if over {
            100
        } else {
            ((self.index.saturating_sub(1) as f64 + part) / steps.max(1) as f64 * 100.0) as u64
        };
        let mut row = self.row.clone();
        row.extend(obj([
            ("status", json!(self.status)),
            (
                "progress",
                json!({"step": self.step, "stepIndex": self.index, "stepCount": steps, "done": self.done, "total": self.total, "percent": percent.min(100)}),
            ),
            ("warnings", json!(warnings)),
        ]));
        row_out(row)
    }
}

/// Row of the table as shown to the user.
fn row_out(mut row: Row) -> Value {
    for k in ["progress", "warnings", "error", "result"] {
        if row.get(k).is_some_and(Value::is_string) {
            let v = json_col(&row, k).unwrap_or(Value::Null);
            row.insert(k.into(), v);
        }
    }
    Value::Object(row)
}

/// Started job with its outcome.
pub struct Started {
    first: Value,
    done: tokio::task::JoinHandle<Result<Value, ApiError>>,
}

impl Started {
    /// The job itself, or its result once it is finished.
    pub async fn answer(self, at_once: bool) -> Result<Value, ApiError> {
        if at_once {
            return Ok(self.first);
        }
        self.done
            .await
            .unwrap_or_else(|e| Err(ApiError::internal(e)))
    }
}

/// Queues a treatment of a store. It continues when the browser leaves the page.
pub async fn start(
    s: &AppState,
    (ws, store, source, by): (&str, &str, Option<&str>, &str),
    (kind, steps): (&str, usize),
    work: Work,
) -> Result<Started, ApiError> {
    let row = obj([
        ("storeId", json!(store)),
        ("sourceId", json!(source)),
        ("kind", json!(kind)),
        ("status", json!("QUEUED")),
        ("createdBy", json!(by)),
    ]);
    let row = s.db.insert(&schema::RAG_JOB, row).await?;
    if let Some(q) = s.sends_to().cloned() {
        let first = row_out(row.clone());
        let id = str_col(&row, "id").to_string();
        let data = json!({"ws": ws, "store": store, "steps": steps, "work": work});
        let (s, kind) = (s.clone(), kind.to_string());
        let done = tokio::spawn(async move {
            let r = crate::cluster::index_elsewhere(&q, &id, &kind, data).await;
            // The worker that disappears, or a job never given to one, leaves it open.
            if r.is_err()
                && let Err(e) = close_interrupted(&s.db, Some(&id)).await
            {
                tracing::warn!("job {id} not closed: {e}");
            }
            r
        });
        return Ok(Started { first, done });
    }
    let job = Job::new(s, row, steps, CancellationToken::new());
    let first = job.out();
    let (ws, store) = (ws.to_string(), store.to_string());
    let done = tokio::spawn(async move { job.run(&ws, &store, work).await });
    Ok(Started { first, done })
}

/// Job received by a worker.
pub async fn run_job(
    s: &AppState,
    id: &str,
    mut data: Value,
    cancel: CancellationToken,
) -> Result<Value, ApiError> {
    let row = s.db.get(&schema::RAG_JOB, id).await?;
    let row = row
        .filter(|r| str_col(r, "status") == "QUEUED")
        .ok_or_else(|| ApiError::new(409, "This job is finished"))?;
    let work = serde_json::from_value(data["work"].take()).map_err(ApiError::internal)?;
    let steps = data["steps"].as_u64().unwrap_or(1) as usize;
    let job = Job::new(s, row, steps, cancel);
    let r = job.run(text(&data, "ws"), text(&data, "store"), work);
    r.boxed().await
}

/// Name of the last state of a job, for the other processes.
fn state_name(id: &str) -> String {
    format!("document-job:{id}")
}

const STATE_LIFE: Duration = Duration::from_secs(300);

/// Shows the progress of a job to the other processes, until its end.
async fn show(job: Arc<Job>, q: Arc<Queue>) {
    let mut rx = job.changed.subscribe();
    let name = state_name(&job.id);
    loop {
        let v = job.out();
        let r = match v["endedAt"].is_null() {
            true => q.put(&name, &v.to_string(), STATE_LIFE).await,
            false => return drop(q.forget(&name).await),
        };
        if let Err(e) = r {
            tracing::warn!("progress of the job {} not shared: {e}", job.id);
        }
        // Many small changes make one.
        tokio::time::sleep(Duration::from_millis(250)).await;
        let _ = tokio::time::timeout(STATE_LIFE / 5, rx.changed()).await;
    }
}

impl Job {
    fn new(s: &AppState, row: Row, steps: usize, cancel: CancellationToken) -> Arc<Self> {
        let id = str_col(&row, "id").to_string();
        let job = Arc::new(Job {
            s: s.clone(),
            id: id.clone(),
            steps,
            progress: Mutex::new(Progress {
                status: "QUEUED",
                step: String::new(),
                index: 0,
                done: 0,
                total: 0,
                warnings: vec![],
                more_warnings: 0,
                notes: Map::new(),
                row,
            }),
            changed: watch::Sender::new(0),
            paused: watch::Sender::new(false),
            cancel,
            saving: tokio::sync::Mutex::new(()),
        });
        lock(&s.docs.jobs.0).insert(id, job.clone());
        if let Some(q) = &s.queue {
            tokio::spawn(show(job.clone(), q.clone()));
        }
        job
    }

    async fn run(self: &Arc<Self>, ws: &str, store: &str, work: Work) -> Result<Value, ApiError> {
        self.s.own("documents", &self.id).await;
        let turn = queue(store);
        let turn = self.until_cancelled(self.s.exclusive(&turn)).await;
        let result = match turn.and_then(|t| t) {
            Err(e) => Err(e),
            Ok(turn) => {
                self.status("RUNNING", obj([("startedAt", json!(now_db()))]))
                    .await;
                let f = super::perform(&self.s, ws, store, work, self);
                let r = AssertUnwindSafe(f).catch_unwind().await;
                let mut r = r.unwrap_or_else(|_| Err(ApiError::internal("The job has stopped")));
                if let Ok(Value::Object(m)) = &mut r {
                    m.extend(std::mem::take(&mut lock(&self.progress).notes));
                }
                if r.is_err()
                    && let Err(e) = super::set_stale(&self.s, store).await
                {
                    tracing::warn!("state of the store {store} not saved: {}", e.message);
                }
                turn.release().await;
                r
            }
        };
        let warned = !lock(&self.progress).warnings.is_empty();
        let mut end = obj([("endedAt", json!(now_db()))]);
        let status = match &result {
            Ok(v) => {
                end.insert("result".into(), json!(v.to_string()));
                if warned {
                    "COMPLETED_WITH_WARNINGS"
                } else {
                    "COMPLETED"
                }
            }
            Err(e) if is_cancelled(e) => "CANCELLED",
            Err(e) => {
                let v = json!({"code": code(&e.message), "message": e.message});
                end.insert("error".into(), json!(v.to_string()));
                "FAILED"
            }
        };
        self.status(status, end).await;
        lock(&self.s.docs.jobs.0).remove(&self.id);
        self.s.disown("documents", &self.id).await;
        result
    }
}

// ------------------------------------------------------------------ routes

fn active(s: &AppState, id: &str) -> Option<Arc<Job>> {
    lock(&s.docs.jobs.0).get(id).cloned()
}

/// State of a job that another process does. `None` when it has not started.
async fn elsewhere(s: &AppState, row: &Row) -> Option<Value> {
    let q = s.queue.as_ref().filter(|_| row["endedAt"].is_null())?;
    let v = q.peek(&state_name(str_col(row, "id"))).await;
    let v = v.inspect_err(|e| tracing::warn!("{e}")).ok()??;
    serde_json::from_str(&v).ok()
}

/// Job as shown to the user, whatever the process that does it.
async fn shown(s: &AppState, row: Row) -> Value {
    match active(s, str_col(&row, "id")) {
        Some(j) => j.out(),
        None => match elsewhere(s, &row).await {
            Some(v) => v,
            None => row_out(row),
        },
    }
}

/// Job of a store that the user can open.
async fn find(s: &AppState, user: &User, id: &str) -> Result<Row, ApiError> {
    let missing = || ApiError::not_found(format!("Job {id} not found"));
    let row = s.db.get(&schema::RAG_JOB, id).await?.ok_or_else(missing)?;
    store(s, user.ws(), str_col(&row, "storeId"))
        .await
        .map_err(|_| missing())?;
    Ok(row)
}

/// `GET /document-store/jobs?storeId`: the last ones, newest first.
pub async fn list(State(s): State<AppState>, user: User, Params(q): Qs) -> ApiResult {
    user.need(VIEW)?;
    let id = q.get("storeId").map(String::as_str).unwrap_or("");
    store(&s, user.ws(), id).await?;
    let q = Query::new()
        .eq("storeId", id)
        .order("createdDate", true)
        .limit(50);
    let rows = s.db.find(&schema::RAG_JOB, &q).await?;
    let mut out = vec![];
    for r in rows {
        out.push(shown(&s, r).await);
    }
    Ok(Json(json!(out)))
}

pub async fn get(State(s): State<AppState>, user: User, Path(id): Path<String>) -> ApiResult {
    user.need(VIEW)?;
    let row = find(&s, &user, &id).await?;
    Ok(Json(shown(&s, row).await))
}

/// `POST /document-store/jobs/:id/{cancel,pause,resume}`
pub async fn control(
    State(s): State<AppState>,
    user: User,
    Path((id, action)): Path<(String, String)>,
) -> ApiResult {
    user.need(CONTROL)?;
    let row = find(&s, &user, &id).await?;
    if !["cancel", "pause", "resume"].contains(&action.as_str()) {
        return Err(ApiError::not_found("Unknown action"));
    }
    if let Some(job) = active(&s, &id) {
        return Ok(Json(control_here(&job, &action).await));
    }
    let q = s.queue.as_ref().filter(|_| row["endedAt"].is_null());
    let q = q.ok_or_else(|| ApiError::new(409, "This job is finished"))?;
    let state = elsewhere(&s, &row).await;
    if action == "cancel" {
        let gone = q.cancel(QueueName::Upsertion, &id).await;
        if gone.map_err(unavailable)? {
            let up = obj([("status", json!("CANCELLED")), ("endedAt", json!(now_db()))]);
            let row = s.db.update(&schema::RAG_JOB, &id, up).await?;
            return Ok(Json(row_out(row.unwrap_or_default())));
        }
    } else if state.is_none() {
        return Err(ApiError::new(409, "This job has not started yet"));
    }
    s.tell("document-job", json!({"id": id, "action": action}));
    let mut v = state.unwrap_or_else(|| row_out(row));
    if action == "cancel" {
        v["status"] = json!("CANCELLING");
    }
    Ok(Json(v))
}

/// Another process gives an order to a job.
pub fn control_asked(s: &AppState, id: &str, action: &str) {
    if let Some(job) = active(s, id) {
        let action = action.to_string();
        tokio::spawn(async move { control_here(&job, &action).await });
    }
}

async fn control_here(job: &Job, action: &str) -> Value {
    match action {
        "cancel" => {
            job.status("CANCELLING", Map::new()).await;
            job.cancel.cancel();
        }
        "pause" => {
            job.paused.send_replace(true);
        }
        "resume" => {
            job.paused.send_replace(false);
        }
        _ => {}
    }
    job.out()
}

/// `GET /document-store/jobs/:id/events`: the job after each change, until its end.
pub async fn events(
    State(s): State<AppState>,
    user: User,
    Path(id): Path<String>,
) -> ApiResult<Response> {
    user.need(VIEW)?;
    let row = find(&s, &user, &id).await?;
    let line = |v: &Value| {
        let e = json!({"event": "job", "data": v});
        Bytes::from(format!("event: job\ndata: {e}\n\n"))
    };
    let body = match active(&s, &id) {
        None if s.queue.is_some() && row["endedAt"].is_null() => followed(s.clone(), id, line),
        None => Body::from(line(&row_out(row))),
        Some(job) => {
            let mut rx = job.changed.subscribe();
            rx.mark_changed();
            Body::from_stream(futures::stream::unfold(
                Some((job, rx)),
                move |state| async move {
                    let (job, mut rx) = state?;
                    let next = tokio::time::timeout(Duration::from_secs(30), rx.changed()).await;
                    let chunk = match next {
                        Err(_) => Bytes::from_static(b":heartbeat\n\n"),
                        Ok(Err(_)) => return None,
                        Ok(Ok(())) => {
                            let v = job.out();
                            if !v["endedAt"].is_null() {
                                return Some((Ok::<_, std::io::Error>(line(&v)), None));
                            }
                            // Many small changes make one event.
                            tokio::time::sleep(Duration::from_millis(100)).await;
                            rx.borrow_and_update();
                            let v = job.out();
                            let over = !v["endedAt"].is_null();
                            let state = (!over).then_some((job, rx));
                            return Some((Ok(line(&v)), state));
                        }
                    };
                    Some((Ok(chunk), Some((job, rx))))
                },
            ))
        }
    };
    let mut r = Response::new(body);
    let h = r.headers_mut();
    h.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/event-stream"),
    );
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    h.insert("x-accel-buffering", HeaderValue::from_static("no"));
    Ok(r)
}

/// The same events for a job that another process does.
fn followed(
    s: AppState,
    id: String,
    line: impl Fn(&Value) -> Bytes + Send + Sync + 'static,
) -> Body {
    let first = (Value::Null, 0);
    Body::from_stream(futures::stream::unfold(
        Some((s, id, line, first)),
        |state| async move {
            let (s, id, line, (mut last, mut quiet)) = state?;
            loop {
                let row = s.db.get(&schema::RAG_JOB, &id).await.ok()??;
                let v = shown(&s, row).await;
                if v != last {
                    let chunk = line(&v);
                    let over = !v["endedAt"].is_null();
                    last = v;
                    let state = (!over).then_some((s, id, line, (last, 0)));
                    return Some((Ok::<_, std::io::Error>(chunk), state));
                }
                quiet += 1;
                tokio::time::sleep(Duration::from_millis(300)).await;
                if quiet >= 100 {
                    let state = Some((s, id, line, (last, 0)));
                    return Some((Ok(Bytes::from_static(b":heartbeat\n\n")), state));
                }
            }
        },
    ))
}

/// Jobs that are not finished.
pub async fn open_jobs(db: &vibeflow_db::Db) -> Result<Vec<String>, String> {
    let rows = db.find(&schema::RAG_JOB, &open()).await;
    let rows = rows.map_err(|e| e.to_string())?;
    Ok(rows.iter().map(|r| str_col(r, "id").to_string()).collect())
}

/// Jobs interrupted by a stop of the server will never finish. `only`: this one, else all of them.
pub async fn close_interrupted(db: &vibeflow_db::Db, only: Option<&str>) -> Result<(), String> {
    let q = open().eq_opt("id", only.map(String::from));
    let rows = db
        .find(&schema::RAG_JOB, &q)
        .await
        .map_err(|e| e.to_string())?;
    if rows.is_empty() {
        return Ok(());
    }
    let error = json!({"code": "", "message": "Interrupted by a stop of the server"});
    let changes = obj([
        ("status", json!("FAILED")),
        ("error", json!(error.to_string())),
        ("endedAt", json!(now_db())),
    ]);
    db.update_where(&schema::RAG_JOB, &q, changes)
        .await
        .map_err(|e| e.to_string())?;
    for id in rows.iter().map(|r| text_of(r, "storeId")) {
        super::mark_stale(db, &id)
            .await
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn text_of(r: &Row, k: &str) -> String {
    text(&json!(r), k).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use vibeflow_config::AppConfig;

    /// In queue mode the order to cancel arrives by two ways: one may come after the end.
    #[tokio::test]
    async fn an_order_that_comes_after_the_end_changes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().to_string_lossy().to_string();
        let keys = ["DATABASE_PATH", "SECRETKEY_PATH", "BLOB_STORAGE_PATH"];
        let vars: HashMap<_, _> = keys.map(|k| (k.to_string(), p.clone())).into();
        let cfg = AppConfig::from_source(&vars).unwrap();
        let s = crate::state::Inner::open(cfg).await.unwrap();
        let row = obj([
            ("storeId", json!("s")),
            ("kind", json!("process")),
            ("status", json!("QUEUED")),
        ]);
        let row = s.db.insert(&schema::RAG_JOB, row).await.unwrap();
        let job = Job::new(&s, row, 1, CancellationToken::new());
        job.status("RUNNING", Map::new()).await;
        let end = obj([("endedAt", json!(now_db()))]);
        let late = async {
            tokio::task::yield_now().await;
            control_here(&job, "cancel").await
        };
        let ((), shown) = tokio::join!(job.status("CANCELLED", end), late);
        assert_eq!(shown["status"], "CANCELLED");
        let row = s.db.get(&schema::RAG_JOB, &job.id).await.unwrap().unwrap();
        assert_eq!(row["status"], "CANCELLED");
        assert!(!row["endedAt"].is_null());
    }
}
