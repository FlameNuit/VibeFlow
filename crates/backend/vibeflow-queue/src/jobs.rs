//! Jobs: asked by a server, done by a worker.

use crate::{Queue, QueueName, Reply, Result, new_id, now_ms};
use futures::future::BoxFuture;
use redis::aio::MultiplexedConnection;
use redis::{AsyncConnectionConfig, Cmd};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{Semaphore, mpsc};
use tokio_util::sync::CancellationToken;

/// Life of a result that nobody has come to read.
const RESULT_LIFE: Duration = Duration::from_secs(600);
/// The state of a job is read again when nothing has been received for this time.
const LOOK: Duration = Duration::from_secs(3);
const STOPPED: &str = "The worker stopped during the job";

/// Job to do. `label` and `workspace` are shown on the page of the queues; `data` never is.
pub struct NewJob {
    /// Identifier chosen by the caller, when it already has one.
    pub id: Option<String>,
    pub queue: QueueName,
    pub kind: String,
    pub label: String,
    pub workspace: String,
    pub data: Value,
}

/// Sends the events of a job to the server that asked for it, in their order.
#[derive(Clone)]
pub struct Emitter(mpsc::UnboundedSender<Value>);

impl Emitter {
    pub fn emit(&self, v: Value) {
        let _ = self.0.send(v);
    }
}

pub struct Job {
    pub id: String,
    pub kind: String,
    pub data: Value,
    pub cancel: CancellationToken,
    pub events: Emitter,
}

/// Does the jobs. The error is any JSON value: it is given as it is to the caller.
pub trait Handler: Send + Sync + 'static {
    fn run(&self, job: Job) -> BoxFuture<'static, std::result::Result<Value, Value>>;
}

/// Forgets the caller of a job when it goes away.
struct Waiting<'a>(&'a Queue, String);

impl Drop for Waiting<'_> {
    fn drop(&mut self) {
        self.0.local().waiting.remove(&self.1);
    }
}

impl Queue {
    /// Adds a job without waiting for it.
    pub async fn submit(&self, job: NewJob) -> Result<String> {
        let id = job.id.clone().unwrap_or_else(new_id);
        self.add(&id, job, "").await
    }

    /// Whether a job waits or runs.
    pub async fn pending(&self, id: &str) -> Result<bool> {
        let mut c = redis::cmd("HGET");
        c.arg(self.key(format!("job:{id}"))).arg("state");
        let state = self.run::<Option<String>>(&c).await?;
        Ok(matches!(state.as_deref(), Some("waiting" | "active")))
    }

    async fn add(&self, id: &str, job: NewJob, reply: &str) -> Result<String> {
        let mut p = redis::pipe();
        p.atomic();
        p.cmd("SET")
            .arg(self.key(format!("data:{id}")))
            .arg(job.data.to_string())
            .ignore();
        p.cmd("HSET")
            .arg(self.key(format!("job:{id}")))
            .arg("queue")
            .arg(job.queue.as_str())
            .arg("kind")
            .arg(job.kind)
            .arg("label")
            .arg(job.label)
            .arg("workspace")
            .arg(job.workspace)
            .arg("state")
            .arg("waiting")
            .arg("reply")
            .arg(reply)
            .arg("createdAt")
            .arg(now_ms())
            .ignore();
        p.cmd("LPUSH")
            .arg(self.list(job.queue, "wait"))
            .arg(id)
            .ignore();
        self.all::<()>(&p).await?;
        Ok(id.into())
    }

    /// Adds a job and waits for its result. The events are given to `on_event` in their order.
    pub async fn call(
        &self,
        job: NewJob,
        cancel: &CancellationToken,
        on_event: &(dyn Fn(Value) + Send + Sync),
    ) -> Result<std::result::Result<Value, Value>> {
        let id = job.id.clone().unwrap_or_else(new_id);
        let (tx, mut rx) = mpsc::unbounded_channel();
        self.local().waiting.insert(id.clone(), tx);
        let _waiting = Waiting(self, id.clone());
        let queue = job.queue;
        self.add(&id, job, &self.id).await?;
        let mut asked = false;
        loop {
            let look = tokio::select! {
                biased;
                r = rx.recv() => match r {
                    Some(Reply::Event(e)) => {
                        on_event(e);
                        false
                    }
                    _ => true,
                },
                () = cancel.cancelled(), if !asked => {
                    asked = true;
                    self.cancel(queue, &id).await?;
                    true
                }
                () = tokio::time::sleep(LOOK) => true,
            };
            if !look {
                continue;
            }
            match self.outcome(&id).await {
                Ok(None) => {}
                Ok(Some(r)) => {
                    // Events received before the result.
                    while let Ok(r) = rx.try_recv() {
                        if let Reply::Event(e) = r {
                            on_event(e);
                        }
                    }
                    return Ok(r);
                }
                // A short outage of Redis does not lose the job.
                Err(e) => {
                    tracing::warn!("state of the job {id} not read: {e}");
                    tokio::time::sleep(Duration::from_secs(1)).await;
                }
            }
        }
    }

    /// Result of a job, once it is over.
    async fn outcome(&self, id: &str) -> Result<Option<std::result::Result<Value, Value>>> {
        if self.pending(id).await? {
            return Ok(None);
        }
        let Some(v) = self.take(&format!("result:{id}")).await? else {
            let e = json!({"status": 500, "message": "The job was lost by Redis"});
            return Ok(Some(Err(e)));
        };
        let mut v: Value = serde_json::from_str(&v).unwrap_or(Value::Null);
        Ok(Some(match v["ok"] == true {
            true => Ok(v["value"].take()),
            false => Err(v["value"].take()),
        }))
    }

    /// Cancels a job: removed when it has not started (`true`), otherwise stopped by its worker.
    pub async fn cancel(&self, queue: QueueName, id: &str) -> Result<bool> {
        // For a worker that takes the job at this very moment.
        self.put(&format!("cancel:{id}"), "1", RESULT_LIFE).await?;
        let mut c = redis::cmd("LREM");
        c.arg(self.list(queue, "wait")).arg(0).arg(id);
        if self.run::<i64>(&c).await? > 0 {
            let e = json!({"status": 499, "message": "Aborted"});
            self.finish(queue, &self.id, id, "cancelled", &Err(e))
                .await?;
            return Ok(true);
        }
        self.publish("all", json!({"topic": "cancel", "job": id}))
            .await?;
        Ok(false)
    }

    /// Writes the end of a job and tells it to the caller.
    async fn finish(
        &self,
        queue: QueueName,
        member: &str,
        id: &str,
        state: &str,
        r: &std::result::Result<Value, Value>,
    ) -> Result<()> {
        let (ok, value) = match r {
            Ok(v) => (true, v),
            Err(v) => (false, v),
        };
        let error = match ok {
            true => String::new(),
            false => value["message"].as_str().unwrap_or("").to_string(),
        };
        let key = self.key(format!("job:{id}"));
        let reply = self
            .run::<Option<String>>(redis::cmd("HGET").arg(&key).arg("reply"))
            .await?
            .unwrap_or_default();
        let done = self.list(queue, "done");
        let mut p = redis::pipe();
        p.atomic();
        p.cmd("LREM")
            .arg(self.list(queue, format!("taken:{member}")))
            .arg(0)
            .arg(id)
            .ignore();
        p.cmd("HSET")
            .arg(&key)
            .arg("state")
            .arg(state)
            .arg("finishedAt")
            .arg(now_ms())
            .arg("error")
            .arg(error)
            .ignore();
        p.cmd("DEL").arg(self.key(format!("data:{id}"))).ignore();
        if !reply.is_empty() {
            p.cmd("SET")
                .arg(self.key(format!("result:{id}")))
                .arg(json!({"ok": ok, "value": value}).to_string())
                .arg("PX")
                .arg(RESULT_LIFE.as_millis() as u64)
                .ignore();
        }
        // Never twice in the list, even when this is done again after an outage.
        p.cmd("LREM").arg(&done).arg(0).arg(id).ignore();
        p.cmd("LPUSH").arg(&done).arg(id).ignore();
        if let Some(s) = self.cfg.keep_age {
            p.cmd("EXPIRE").arg(&key).arg(s.max(60)).ignore();
        }
        self.all::<()>(&p).await?;
        if !reply.is_empty() {
            self.publish(&format!("to:{reply}"), json!({"topic": "done", "job": id}))
                .await?;
        }
        self.trim(&done).await
    }

    /// Forgets the oldest finished jobs.
    async fn trim(&self, done: &str) -> Result<()> {
        let mut n = self.run::<u64>(redis::cmd("LLEN").arg(done)).await?;
        loop {
            let last = self
                .run::<Option<String>>(redis::cmd("LINDEX").arg(done).arg(-1))
                .await?;
            let Some(last) = last else { return Ok(()) };
            let key = self.key(format!("job:{last}"));
            let gone = self.run::<i64>(redis::cmd("EXISTS").arg(&key)).await? == 0;
            if !gone && self.cfg.keep_count.is_none_or(|k| n <= k) {
                return Ok(());
            }
            let mut p = redis::pipe();
            p.atomic();
            p.cmd("LREM").arg(done).arg(-1).arg(&last).ignore();
            p.cmd("DEL").arg(&key).ignore();
            self.all::<()>(&p).await?;
            n = n.saturating_sub(1);
        }
    }

    /// Job left by a process that has stopped: given back when it had not started, else failed.
    pub(crate) async fn abandoned(&self, q: QueueName, member: &str, id: &str) -> Result<()> {
        let mut c = redis::cmd("HGET");
        c.arg(self.key(format!("job:{id}"))).arg("state");
        if self.run::<Option<String>>(&c).await?.as_deref() == Some("waiting") {
            let mut p = redis::pipe();
            p.atomic();
            p.cmd("LREM")
                .arg(self.list(q, format!("taken:{member}")))
                .arg(0)
                .arg(id)
                .ignore();
            p.cmd("RPUSH").arg(self.list(q, "wait")).arg(id).ignore();
            return self.all::<()>(&p).await;
        }
        let e = json!({"status": 500, "message": STOPPED});
        self.finish(q, member, id, "failed", &Err(e)).await
    }

    // -------------------------------------------------------------- worker

    /// Does the jobs of a queue until `stop`, then waits for those that have started: 30 seconds,
    /// after which they are cancelled.
    pub async fn work(
        self: Arc<Self>,
        queue: QueueName,
        handler: Arc<dyn Handler>,
        stop: CancellationToken,
        patience: Duration,
    ) {
        let places = Arc::new(Semaphore::new(self.cfg.concurrency));
        let mut tasks = tokio::task::JoinSet::new();
        let mut con: Option<MultiplexedConnection> = None;
        let mine = self.list(queue, format!("taken:{}", self.id));
        while !stop.is_cancelled() {
            while tasks.try_join_next().is_some() {}
            let place = tokio::select! {
                () = stop.cancelled() => break,
                p = places.clone().acquire_owned() => p,
            };
            let Ok(place) = place else { break };
            let ids = match self.next(queue, &mine, &mut con).await {
                Ok(ids) => ids,
                Err(e) => {
                    tracing::warn!("no job received from {}: {e}", queue.as_str());
                    con = None;
                    tokio::time::sleep(Duration::from_millis(500)).await;
                    continue;
                }
            };
            let mut place = Some(place);
            for id in ids {
                let token = CancellationToken::new();
                self.local().running.insert(id.clone(), token.clone());
                let (me, h, p) = (self.clone(), handler.clone(), place.take());
                tasks.spawn(async move {
                    me.execute(queue, &id, h, token).await;
                    me.local().running.remove(&id);
                    drop(p);
                });
            }
        }
        let all = async { while tasks.join_next().await.is_some() {} };
        if tokio::time::timeout(patience, all).await.is_err() {
            tracing::warn!("{}: the jobs still running are cancelled", queue.as_str());
            for c in self.local().running.values() {
                c.cancel();
            }
            let all = async { while tasks.join_next().await.is_some() {} };
            let _ = tokio::time::timeout(Duration::from_secs(5), all).await;
        }
    }

    /// Next job. After a new connection: also those that were received by nobody because the
    /// answer of Redis was lost.
    async fn next(
        &self,
        queue: QueueName,
        mine: &str,
        con: &mut Option<MultiplexedConnection>,
    ) -> Result<Vec<String>> {
        if con.is_none() {
            // A connection of its own: the wait blocks it.
            let config = AsyncConnectionConfig::new()
                .set_connection_timeout(Some(Duration::from_secs(5)))
                .set_response_timeout(Some(Duration::from_secs(10)));
            *con = Some(
                self.client
                    .get_multiplexed_async_connection_with_config(&config)
                    .await?,
            );
            let mut c = redis::cmd("LRANGE");
            c.arg(mine).arg(0).arg(-1);
            let mut lost: Vec<String> = self.run(&c).await?;
            lost.retain(|id| !self.local().running.contains_key(id));
            if !lost.is_empty() {
                return Ok(lost);
            }
        }
        let Some(con) = con else { return Ok(vec![]) };
        let mut c: Cmd = redis::cmd("BLMOVE");
        c.arg(self.list(queue, "wait"))
            .arg(mine)
            .arg("RIGHT")
            .arg("LEFT")
            .arg(1);
        let id: Option<String> = c.query_async(con).await?;
        Ok(id.into_iter().collect())
    }

    async fn execute(
        self: &Arc<Self>,
        queue: QueueName,
        id: &str,
        handler: Arc<dyn Handler>,
        cancel: CancellationToken,
    ) {
        let r = match self.begin(id).await {
            Ok(Some((kind, data, reply))) => {
                let (tx, rx) = mpsc::unbounded_channel();
                let over = CancellationToken::new();
                let relay = self.clone().relay(id.to_string(), reply, rx, over.clone());
                let sender = tokio::spawn(relay);
                if matches!(self.cancelled(id).await, Ok(true)) {
                    cancel.cancel();
                }
                let job = Job {
                    id: id.into(),
                    kind,
                    data,
                    cancel,
                    events: Emitter(tx),
                };
                let r = tokio::spawn(handler.run(job)).await.unwrap_or_else(|e| {
                    tracing::error!("job {id}: {e}");
                    Err(json!({"status": 500, "message": "The job has stopped on an error"}))
                });
                // The last events leave before the result.
                over.cancel();
                let _ = sender.await;
                r
            }
            Ok(None) => Err(json!({"status": 500, "message": "The job has no content"})),
            // Never started: given back.
            Err(e) => {
                tracing::warn!("job {id} not started: {e}");
                if let Err(e) = self.abandoned(queue, &self.id, id).await {
                    tracing::warn!("job {id} not given back: {e}");
                }
                return;
            }
        };
        let state = match &r {
            Ok(_) => "completed",
            Err(e) if e["status"] == 499 => "cancelled",
            Err(_) => "failed",
        };
        // The caller waits for this result: an outage of Redis does not lose it.
        for i in 0..20u64 {
            match self.finish(queue, &self.id, id, state, &r).await {
                Ok(()) => return,
                Err(e) => tracing::warn!("end of the job {id} not written: {e}"),
            }
            tokio::time::sleep(Duration::from_millis(200 * (i + 1))).await;
        }
    }

    async fn cancelled(&self, id: &str) -> Result<bool> {
        let mut c = redis::cmd("EXISTS");
        c.arg(self.key(format!("cancel:{id}")));
        Ok(self.run::<i64>(&c).await? > 0)
    }

    /// Marks a job as started and reads it: kind, content, process to answer.
    async fn begin(&self, id: &str) -> Result<Option<(String, Value, String)>> {
        let key = self.key(format!("job:{id}"));
        let mut p = redis::pipe();
        p.cmd("HGET").arg(&key).arg("kind");
        p.cmd("HGET").arg(&key).arg("reply");
        p.cmd("GET").arg(self.key(format!("data:{id}")));
        let (kind, reply, data): (Option<String>, Option<String>, Option<String>) =
            self.all(&p).await?;
        let mut c = redis::cmd("HSET");
        c.arg(&key)
            .arg("state")
            .arg("active")
            .arg("worker")
            .arg(&self.id)
            .arg("startedAt")
            .arg(now_ms());
        self.run::<i64>(&c).await?;
        let data = data.and_then(|d| serde_json::from_str(&d).ok());
        Ok(kind
            .zip(data)
            .map(|(k, d)| (k, d, reply.unwrap_or_default())))
    }

    /// Publishes the events of a job, several at once when they come faster than Redis.
    async fn relay(
        self: Arc<Self>,
        id: String,
        to: String,
        mut rx: mpsc::UnboundedReceiver<Value>,
        over: CancellationToken,
    ) {
        let channel = self.key(format!("to:{to}"));
        let mut batch = vec![];
        loop {
            let n = tokio::select! {
                biased;
                n = rx.recv_many(&mut batch, 256) => n,
                // Something may still hold the sender: the job is over all the same.
                () = over.cancelled(), if !rx.is_closed() => {
                    rx.close();
                    continue;
                }
            };
            if n == 0 {
                return;
            }
            if to.is_empty() {
                batch.clear();
                continue;
            }
            let mut p = redis::pipe();
            for e in batch.drain(..) {
                let m = json!({"topic": "event", "job": id, "data": e});
                p.cmd("PUBLISH").arg(&channel).arg(m.to_string()).ignore();
            }
            if let Err(e) = self.all::<()>(&p).await {
                tracing::warn!("events of the job {id} not sent: {e}");
            }
        }
    }

    // -------------------------------------------------------------- page of the queues

    /// State of the queues: counts, processes and last jobs (never their content).
    pub async fn overview(&self, limit: usize) -> Result<Value> {
        let members = self.alive().await?;
        let mut queues = vec![];
        let mut jobs = vec![];
        for q in QueueName::ALL {
            let mut p = redis::pipe();
            p.cmd("LLEN").arg(self.list(q, "wait"));
            p.cmd("LLEN").arg(self.list(q, "done"));
            p.cmd("LRANGE").arg(self.list(q, "wait")).arg(-30).arg(-1);
            p.cmd("LRANGE")
                .arg(self.list(q, "done"))
                .arg(0)
                .arg(limit.saturating_sub(1));
            let (waiting, done, next, last): (u64, u64, Vec<String>, Vec<String>) =
                self.all(&p).await?;
            let mut ids = vec![];
            for (m, _) in &members {
                let mut c = redis::cmd("LRANGE");
                c.arg(self.list(q, format!("taken:{m}"))).arg(0).arg(-1);
                ids.extend(self.run::<Vec<String>>(&c).await?);
            }
            queues.push(json!({
                "name": format!("{}-{}", self.cfg.name, q.as_str()),
                "waiting": waiting, "active": ids.len(), "finished": done,
            }));
            ids.truncate(limit);
            for id in ids.iter().chain(&next).chain(&last) {
                let mut c = redis::cmd("HGETALL");
                c.arg(self.key(format!("job:{id}")));
                let h: HashMap<String, String> = self.run(&c).await?;
                if h.is_empty() {
                    continue;
                }
                let t = |k: &str| h.get(k).cloned().unwrap_or_default();
                let n = |k: &str| h.get(k).and_then(|v| v.parse::<u64>().ok());
                jobs.push(json!({
                    "id": id, "queue": t("queue"), "kind": t("kind"), "label": t("label"),
                    "workspace": t("workspace"), "state": t("state"), "worker": t("worker"),
                    "error": t("error"), "createdAt": n("createdAt"), "startedAt": n("startedAt"),
                    "finishedAt": n("finishedAt"),
                }));
            }
        }
        let mut seen = std::collections::HashSet::new();
        jobs.retain(|j| seen.insert(j["id"].to_string()));
        jobs.sort_by_key(|j| std::cmp::Reverse(j["createdAt"].as_u64()));
        let members: Vec<Value> = members
            .into_iter()
            .map(|(id, mut m)| {
                m["id"] = json!(id);
                m
            })
            .collect();
        Ok(json!({"queues": queues, "members": members, "jobs": jobs}))
    }
}
