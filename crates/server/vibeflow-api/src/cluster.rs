//! Queue mode (`MODE=queue`): several servers and workers for one application.
//!
//! The servers answer the requests and send the executions to the workers through Redis; what a
//! single process keeps in memory (locks, counters, one-time values) is then shared. Without
//! `MODE=queue`, everything here stays in the memory of the process.

use crate::auth::User;
use crate::error::{ApiError, ApiResult};
use crate::predict::{self, Prediction};
use crate::state::{AppState, Inner, obj};
use axum::Json;
use axum::extract::State;
use chrono::DateTime;
use futures::FutureExt;
use futures::future::BoxFuture;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::OwnedMutexGuard;
use tokio::sync::mpsc::UnboundedReceiver;
use vibeflow_db::{Cond, Db, Query, schema, str_col};
use vibeflow_node_api::events::StreamEvent;
use vibeflow_node_api::runtime::{CancellationToken, EventSink, NullSink};
use vibeflow_queue::{Dead, Emitter, Handler, Job, Lock, Message, NewJob, Queue, QueueName};

const PREDICT: &str = "prediction";
const GENERATE: &str = "agentflow-generation";
const PREVIEW: &str = "chunk-preview";
/// Treatments of the document stores: the kind of their job is shown after it.
const DOCUMENTS: &str = "documents";

/// Time given to the jobs of a worker that stops.
const PATIENCE: Duration = Duration::from_secs(30);

pub fn unavailable(e: vibeflow_queue::QueueError) -> ApiError {
    ApiError::new(503, e.to_string())
}

// ------------------------------------------------------------------ locks and values

/// Something that one request at a time may do, among all the processes.
pub struct Exclusive {
    _here: OwnedMutexGuard<()>,
    there: Option<Lock>,
}

impl Exclusive {
    /// Frees it before going on; dropping it does it a moment later.
    pub async fn release(mut self) {
        if let Some(l) = self.there.take() {
            l.release().await;
        }
    }
}

impl Inner {
    fn gate(&self, name: &str) -> Arc<tokio::sync::Mutex<()>> {
        let mut m = self.gates.lock().unwrap_or_else(|p| p.into_inner());
        if m.len() > 1000 {
            m.retain(|_, g| Arc::strong_count(g) > 1);
        }
        m.entry(name.into()).or_default().clone()
    }

    /// Waits for its turn.
    pub async fn exclusive(&self, name: &str) -> Result<Exclusive, ApiError> {
        let here = self.gate(name).lock_owned().await;
        let there = match &self.queue {
            Some(q) => Some(q.lock(name).await.map_err(unavailable)?),
            None => None,
        };
        Ok(Exclusive { _here: here, there })
    }

    /// `None` when it is taken.
    pub async fn try_exclusive(
        &self,
        name: &str,
        note: &str,
    ) -> Result<Option<Exclusive>, ApiError> {
        let Ok(here) = self.gate(name).try_lock_owned() else {
            return Ok(None);
        };
        let Some(q) = &self.queue else {
            return Ok(Some(Exclusive {
                _here: here,
                there: None,
            }));
        };
        // A lock that was just dropped is free after a moment.
        for i in 0..4 {
            if i > 0 {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            if let Some(l) = q.try_lock(name, note).await.map_err(unavailable)? {
                return Ok(Some(Exclusive {
                    _here: here,
                    there: Some(l),
                }));
            }
        }
        Ok(None)
    }

    /// Keeps a value for a limited time and returns the random key that gives it back once.
    pub async fn transient_put(&self, value: Value, ttl: Duration) -> Result<String, ApiError> {
        let key = vibeflow_crypto::random_token(40);
        if let Some(q) = &self.queue {
            // Neither the key nor the value can be read in Redis.
            let v = vibeflow_crypto::aes_encrypt_cryptojs(
                &value.to_string(),
                &self.secrets.encryption_key,
            );
            q.put(&transient(&key), &v, ttl)
                .await
                .map_err(unavailable)?;
            return Ok(key);
        }
        let mut m = self.transient.lock().unwrap_or_else(|p| p.into_inner());
        let now = Instant::now();
        m.retain(|_, (end, _)| *end > now);
        m.insert(key.clone(), (now + ttl, value));
        Ok(key)
    }

    pub async fn transient_take(&self, key: &str) -> Option<Value> {
        if let Some(q) = &self.queue {
            let v = q.take(&transient(key)).await;
            let v = v.inspect_err(|e| tracing::warn!("{e}")).ok()??;
            let v = vibeflow_crypto::aes_decrypt_cryptojs(&v, &self.secrets.encryption_key).ok()?;
            return serde_json::from_str(&v).ok();
        }
        let mut m = self.transient.lock().unwrap_or_else(|p| p.into_inner());
        m.remove(key)
            .filter(|(end, _)| *end > Instant::now())
            .map(|(_, v)| v)
    }

    /// Tells something to the other processes.
    pub fn tell(&self, topic: &'static str, data: Value) {
        if let Some(q) = self.queue.clone() {
            tokio::spawn(async move {
                if let Err(e) = q.broadcast(topic, data).await {
                    tracing::warn!("{topic} not sent to the other processes: {e}");
                }
            });
        }
    }

    /// Something of the database to close if this process stops suddenly.
    pub async fn own(&self, kind: &str, id: &str) {
        if let Some(q) = &self.queue
            && let Err(e) = q.own(kind, id).await
        {
            tracing::warn!("{kind} {id} not registered: {e}");
        }
    }

    pub async fn disown(&self, kind: &str, id: &str) {
        if let Some(q) = &self.queue
            && let Err(e) = q.disown(kind, id).await
        {
            tracing::warn!("{kind} {id} still registered: {e}");
        }
    }

    /// Queue to which this process sends its jobs; a worker does them itself.
    pub fn sends_to(&self) -> Option<&Arc<Queue>> {
        self.queue.as_ref().filter(|_| !self.worker)
    }
}

fn transient(key: &str) -> String {
    let hash = vibeflow_crypto::sha256_hex(key.as_bytes());
    format!("transient:{hash}")
}

// ------------------------------------------------------------------ asking

fn error_out(e: &ApiError) -> Value {
    json!({"status": e.status, "message": e.message, "body": e.body})
}

fn error_in(mut v: Value) -> ApiError {
    ApiError {
        status: v["status"].as_u64().unwrap_or(500) as u16,
        message: v["message"].as_str().unwrap_or("").into(),
        body: Some(v["body"].take()).filter(|b| !b.is_null()),
    }
}

/// Runs a flow on a worker; its events and its result come back here.
pub async fn run_elsewhere(s: &AppState, q: &Queue, p: Prediction) -> ApiResult<Value> {
    let queue = match p.chat_type.as_str() {
        "SCHEDULED" => QueueName::Schedule,
        _ => QueueName::Prediction,
    };
    let _running = predict::register(s, &p);
    let mut data = serde_json::to_value(&p).map_err(ApiError::internal)?;
    data["listening"] = json!(p.sink.listening());
    let job = NewJob {
        id: None,
        queue,
        kind: PREDICT.into(),
        label: p.flow_id.clone(),
        workspace: String::new(),
        data,
    };
    let sink = p.sink.clone();
    let on_event = move |e: Value| {
        if let Ok((chat, event)) = serde_json::from_value::<(String, StreamEvent)>(e) {
            sink.emit(&chat, event);
        }
    };
    let r = q.call(job, &p.cancel, &on_event).await;
    r.map_err(unavailable)?.map_err(error_in)
}

/// Does a treatment of a document store on a worker, under the identifier of its job.
pub async fn index_elsewhere(q: &Queue, id: &str, kind: &str, data: Value) -> ApiResult<Value> {
    let text = |k: &str| data[k].as_str().unwrap_or("").to_string();
    let job = NewJob {
        id: Some(id.into()),
        queue: QueueName::Upsertion,
        kind: format!("{DOCUMENTS}: {kind}"),
        label: text("store"),
        workspace: text("ws"),
        data,
    };
    let r = q.call(job, &CancellationToken::new(), &|_| {}).await;
    r.map_err(unavailable)?.map_err(error_in)
}

/// Does something else on a worker. Given up when the caller goes away.
async fn elsewhere(q: &Arc<Queue>, queue: QueueName, kind: &str, data: Value) -> ApiResult<Value> {
    let label = match data["store"].as_str() {
        Some(s) => s.to_string(),
        None => String::new(),
    };
    let job = NewJob {
        id: None,
        queue,
        kind: kind.into(),
        label,
        workspace: data["ws"].as_str().unwrap_or("").into(),
        data,
    };
    let cancel = CancellationToken::new();
    let _guard = cancel.clone().drop_guard();
    let q = q.clone();
    // Spawned: the job is cancelled even when the request is dropped.
    let r = tokio::spawn(async move { q.call(job, &cancel, &|_| {}).await });
    let r = r.await.map_err(ApiError::internal)?;
    r.map_err(unavailable)?.map_err(error_in)
}

pub async fn preview_elsewhere(q: &Arc<Queue>, data: Value) -> ApiResult<Value> {
    elsewhere(q, QueueName::Upsertion, PREVIEW, data).await
}

pub async fn generate_elsewhere(q: &Arc<Queue>, data: Value) -> ApiResult<Value> {
    elsewhere(q, QueueName::Prediction, GENERATE, data).await
}

// ------------------------------------------------------------------ worker

struct Relay(Emitter);

impl EventSink for Relay {
    fn emit(&self, chat_id: &str, event: StreamEvent) {
        self.0.emit(json!([chat_id, event]));
    }
}

struct Hands(AppState);

impl Handler for Hands {
    fn run(&self, job: Job) -> BoxFuture<'static, Result<Value, Value>> {
        let s = self.0.clone();
        async move { perform(&s, job).await.map_err(|e| error_out(&e)) }.boxed()
    }
}

async fn perform(s: &AppState, mut job: Job) -> ApiResult<Value> {
    let text = |k: &str| job.data[k].as_str().unwrap_or("").to_string();
    match job.kind.as_str() {
        PREDICT => {
            let listening = job.data["listening"] == true;
            let mut p: Prediction = serde_json::from_value(job.data).map_err(ApiError::internal)?;
            p.cancel = job.cancel;
            p.sink = match listening {
                true => Arc::new(Relay(job.events)),
                false => Arc::new(NullSink),
            };
            predict::predict(s, p).boxed().await
        }
        GENERATE => {
            let ws = text("ws");
            let r = crate::generator::run(s, &ws, &job.data["body"]).boxed();
            stopped_by(&job.cancel, r).await
        }
        PREVIEW => {
            let max = job.data["max"].as_u64().unwrap_or(20) as usize;
            let (ws, store, loader) = (text("ws"), text("store"), job.data["loader"].take());
            let r = crate::docstore::preview(s, &ws, &store, &loader, max).boxed();
            stopped_by(&job.cancel, r).await
        }
        k if k.starts_with(DOCUMENTS) => {
            crate::docstore::run_job(s, &job.id, job.data, job.cancel).await
        }
        k => Err(ApiError::internal(format!("Unknown job: {k}"))),
    }
}

async fn stopped_by(
    cancel: &CancellationToken,
    f: impl Future<Output = ApiResult<Value>>,
) -> ApiResult<Value> {
    tokio::select! {
        () = cancel.cancelled() => Err(ApiError::new(499, "Aborted")),
        r = f => r,
    }
}

/// Does the jobs of every queue until `stop`.
pub async fn work(s: &AppState, stop: CancellationToken) {
    let Some(q) = &s.queue else { return };
    let hands = Arc::new(Hands(s.clone()));
    let all = QueueName::ALL.map(|n| {
        let w = q.clone().work(n, hands.clone(), stop.clone(), PATIENCE);
        tokio::spawn(w)
    });
    for t in all {
        if let Err(e) = t.await {
            tracing::error!("queue stopped: {e}");
        }
    }
}

// ------------------------------------------------------------------ life of the processes

/// Joins the others. Refused when this process does not have the same key as them: it could not
/// read the credentials.
pub async fn join(
    cfg: &vibeflow_config::QueueConfig,
    role: &str,
) -> Result<(Arc<Queue>, UnboundedReceiver<Message>), String> {
    Queue::connect(cfg, role).await.map_err(|e| {
        let e = e.to_string();
        let e = e.trim_end_matches('.');
        format!("MODE=queue: {e}. Check REDIS_URL, or REDIS_HOST and the other REDIS_* settings")
    })
}

pub async fn check_key(q: &Queue, encryption_key: &str) -> Result<(), String> {
    let mark = vibeflow_crypto::sha256_hex(format!("vibeflow-queue:{encryption_key}").as_bytes());
    if q.agree("key", &mark).await.map_err(|e| e.to_string())? {
        return Ok(());
    }
    q.leave().await;
    Err(
        "MODE=queue: this process does not have the encryption key of the others. Give them the same data folder, or the same FLOWISE_SECRETKEY_OVERWRITE"
            .into(),
    )
}

/// Closes what a stopped process was doing.
pub async fn close(db: &Db, q: &Queue, dead: Vec<Dead>) -> Result<(), String> {
    for d in dead {
        if d.member != q.id {
            tracing::warn!("a process has stopped without a word: {}", d.member);
        }
        for (kind, id) in &d.owned {
            let row = |state: &str, v: &str| obj([(state, json!(v))]);
            let r = match kind.as_str() {
                "execution" => {
                    let q = Query::new().eq("id", id.as_str()).eq("state", "INPROGRESS");
                    db.update_where(&schema::EXECUTION, &q, row("state", "TERMINATED"))
                        .await
                        .map(|_| ())
                        .map_err(|e| e.to_string())
                }
                "link" => {
                    let open = vec!["QUEUED".into(), "RUNNING".into()];
                    let q = Query::new()
                        .eq("id", id.as_str())
                        .cond(Cond::In("status", open));
                    let t = &schema::WORKFLOW_EXECUTION_LINK;
                    db.update_where(t, &q, row("status", "CANCELLED"))
                        .await
                        .map(|_| ())
                        .map_err(|e| e.to_string())
                }
                "documents" => crate::docstore::close_interrupted(db, Some(id.as_str())).await,
                "evaluation" => crate::evaluations::close_interrupted(db, Some(id.as_str())).await,
                _ => Ok(()),
            };
            if let Err(e) = r {
                tracing::warn!("{kind} {id} not closed: {e}");
            }
        }
        q.bury(&d.member).await.map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Tells the others that this process stops.
pub async fn leave(s: &AppState) {
    if let Some(q) = &s.queue {
        let mine = q.leave().await;
        if let Err(e) = close(&s.db, q, mine).await {
            tracing::warn!("{e}");
        }
    }
}

/// Listens to the other processes and closes the work of those that stop.
pub fn attend(s: &AppState, mut inbox: UnboundedReceiver<Message>) {
    let Some(q) = s.queue.clone() else { return };
    let state = s.clone();
    tokio::spawn(async move {
        while let Some(m) = inbox.recv().await {
            received(&state, m);
        }
    });
    let db = s.db.clone();
    let mut warned = false;
    let server = !s.worker;
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(5));
        loop {
            tokio::select! {
                () = q.stopped() => return,
                _ = tick.tick() => {}
            }
            match q.dead().await {
                Ok(d) => {
                    if let Err(e) = close(&db, &q, d).await {
                        tracing::warn!("{e}");
                    }
                }
                Err(e) => tracing::warn!("{e}"),
            }
            if server && let Ok(all) = q.alive().await {
                let none = !all.iter().any(|(_, m)| m["role"] == "worker");
                if none && !warned {
                    tracing::warn!(
                        "MODE=queue, but no worker is running: the executions wait. Start one with: vibeflow worker"
                    );
                }
                warned = none;
            }
        }
    });
}

fn received(s: &AppState, m: Message) {
    let text = |k: &str| m.data[k].as_str().unwrap_or("").to_string();
    match m.topic.as_str() {
        "abort" => {
            predict::abort_here(s, &text("flow"), &text("chat"));
        }
        "abort-chat" => crate::chatbot::cancel_asked(s, &text("session"), &text("execution")),
        "hush" => {
            crate::tts::hush(s, &text("pool"));
        }
        vibeflow_queue::RECONNECTED => crate::docstore::forget_everything(s),
        "forget" => crate::docstore::forget_here(s, &text("store")),
        "document-job" => crate::docstore::control_asked(s, &text("id"), &text("action")),
        "observe" => crate::listener::observed(s, &text("listener"), text("event")),
        t => tracing::debug!("unknown message: {t}"),
    }
}

// ------------------------------------------------------------------ page of the queues

/// `GET /admin/queues`: with `ENABLE_BULLMQ_DASHBOARD=true`, for the administrators.
pub async fn queues(State(s): State<AppState>, user: User) -> ApiResult {
    if !user.0.is_organization_admin || user.0.is_api_key_validated {
        return Err(ApiError::forbidden());
    }
    let q = s.queue.as_ref().filter(|q| q.cfg.dashboard);
    let q = q.ok_or_else(|| ApiError::not_found("Not Found"))?;
    // The page asks every few seconds.
    let (n, _) = q
        .hit(&format!("queues:{}", user.0.id), Duration::from_secs(60))
        .await
        .map_err(unavailable)?;
    if n > 120 {
        return Err(ApiError::new(429, "Too many requests"));
    }
    let mut o = q.overview(50).await.map_err(unavailable)?;
    for list in ["jobs", "members"] {
        for v in o[list].as_array_mut().into_iter().flatten() {
            for k in ["createdAt", "startedAt", "finishedAt"] {
                let t = v[k].as_i64().and_then(DateTime::from_timestamp_millis);
                if let Some(t) = t {
                    v[k] = json!(t.to_rfc3339());
                }
            }
        }
    }
    // Redis gives them in any order: the lines would move at every refresh.
    if let Some(members) = o["members"].as_array_mut() {
        members
            .sort_by_cached_key(|m| ["role", "host", "startedAt", "pid"].map(|k| m[k].to_string()));
    }
    // Names of the flows and of the stores.
    let jobs = o["jobs"].as_array().cloned().unwrap_or_default();
    let ids: Vec<Value> = jobs.iter().map(|j| j["label"].clone()).collect();
    let mut names = HashMap::new();
    for t in [&schema::CHAT_FLOW, &schema::DOCUMENT_STORE] {
        let q = Query::new().cond(Cond::In("id", ids.clone()));
        for r in s.db.find(t, &q).await? {
            names.insert(str_col(&r, "id").to_string(), r["name"].clone());
        }
    }
    for j in o["jobs"].as_array_mut().into_iter().flatten() {
        let name = names.get(j["label"].as_str().unwrap_or(""));
        j["name"] = name.cloned().unwrap_or(Value::Null);
    }
    Ok(Json(o))
}
