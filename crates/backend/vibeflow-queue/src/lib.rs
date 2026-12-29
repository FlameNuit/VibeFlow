//! Queue mode: several servers and workers share jobs, events, locks and counters through Redis.
//!
//! A job waits in a list; a worker moves it to its own list, does it, then publishes its result to
//! the process that asked for it. Every process tells regularly that it is alive: when one stops
//! without a word, another one closes what it was doing. A job that has started is never done
//! twice: an agent may already have sent a message or written a file.
//!
//! Redis 6.2 or later, without any script or module.

mod jobs;
mod shared;
#[cfg(feature = "testing")]
pub mod testing;
#[cfg(all(test, feature = "testing"))]
mod tests;

pub use jobs::{Emitter, Handler, Job, NewJob};
pub use shared::Lock;

use base64::Engine;
use futures::{FutureExt, StreamExt};
use redis::aio::{ConnectionManager, ConnectionManagerConfig};
use redis::{Client, Cmd, ConnectionAddr, IntoConnectionInfo, Pipeline, RedisConnectionInfo};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use vibeflow_config::QueueConfig;

#[derive(Debug, thiserror::Error)]
#[error("Redis: {0}")]
pub struct QueueError(pub String);

pub type Result<T> = std::result::Result<T, QueueError>;

impl From<redis::RedisError> for QueueError {
    fn from(e: redis::RedisError) -> Self {
        // Neither the address nor the password are in these texts.
        Self(e.to_string())
    }
}

/// Time without news after which a process is considered as stopped.
const LEASE: Duration = Duration::from_secs(15);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum QueueName {
    Prediction,
    Upsertion,
    Schedule,
}

impl QueueName {
    pub const ALL: [QueueName; 3] = [Self::Prediction, Self::Upsertion, Self::Schedule];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Prediction => "prediction",
            Self::Upsertion => "upsertion",
            Self::Schedule => "schedule",
        }
    }
}

/// Topic of the message that a process sends to itself after a cut of the subscription.
pub const RECONNECTED: &str = "reconnected";

/// Message of another process, or of this one, that the application must handle.
#[derive(Debug, Clone)]
pub struct Message {
    pub topic: String,
    pub data: Value,
}

/// What a stopped process leaves behind it.
#[derive(Debug, Clone)]
pub struct Dead {
    pub member: String,
    /// Things registered with [`Queue::own`]: `(kind, id)`.
    pub owned: Vec<(String, String)>,
}

enum Reply {
    Event(Value),
    /// The job is over, or the connection has been lost: its state must be read.
    Look,
}

#[derive(Default)]
struct Local {
    waiting: HashMap<String, mpsc::UnboundedSender<Reply>>,
    running: HashMap<String, CancellationToken>,
}

pub struct Queue {
    pub cfg: QueueConfig,
    /// Identifier of this process.
    pub id: String,
    client: Client,
    con: ConnectionManager,
    lease: Duration,
    info: String,
    local: Mutex<Local>,
    joined: AtomicBool,
    /// Since when the heartbeats of this process are all received.
    steady: Mutex<Option<Instant>>,
    stop: CancellationToken,
}

fn now_ms() -> u64 {
    let d = SystemTime::now().duration_since(UNIX_EPOCH);
    d.map_or(0, |d| d.as_millis() as u64)
}

fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

fn pem(name: &str, v: &str) -> Result<Vec<u8>> {
    base64::engine::general_purpose::STANDARD
        .decode(v.split_whitespace().collect::<String>())
        .map_err(|_| QueueError(format!("{name} is not valid base64")))
}

fn client(cfg: &QueueConfig) -> Result<Client> {
    let info = match &cfg.url {
        // The text of the error could hold the password.
        Some(u) => u
            .expose()
            .into_connection_info()
            .map_err(|_| QueueError("the address in REDIS_URL is not valid".into()))?,
        None => {
            let (host, port) = (cfg.host.clone(), cfg.port);
            let addr = match cfg.tls {
                false => ConnectionAddr::Tcp(host, port),
                true => ConnectionAddr::TcpTls {
                    host,
                    port,
                    insecure: false,
                    tls_params: None,
                },
            };
            let mut r = RedisConnectionInfo::default();
            if let Some(u) = &cfg.user {
                r = r.set_username(u);
            }
            if let Some(p) = &cfg.password {
                r = r.set_password(p.expose());
            }
            addr.into_connection_info()?.set_redis_settings(r)
        }
    };
    if !matches!(info.addr(), ConnectionAddr::TcpTls { .. }) {
        return Ok(Client::open(info)?);
    }
    let client_tls = match (&cfg.cert, &cfg.key) {
        (Some(c), Some(k)) => Some(redis::ClientTlsConfig {
            client_cert: pem("REDIS_CERT", c)?,
            client_key: pem("REDIS_KEY", k.expose())?,
        }),
        (None, None) => None,
        _ => return Err(QueueError("REDIS_CERT and REDIS_KEY go together".into())),
    };
    let root_cert = cfg.ca.as_ref().map(|c| pem("REDIS_CA", c)).transpose()?;
    Ok(Client::build_with_tls(
        info,
        redis::TlsCertificates {
            client_tls,
            root_cert,
        },
    )?)
}

impl Queue {
    /// Connects to Redis and declares this process. `role`: `server` or `worker`.
    pub async fn connect(
        cfg: &QueueConfig,
        role: &str,
    ) -> Result<(Arc<Self>, mpsc::UnboundedReceiver<Message>)> {
        Self::connect_with(cfg, role, LEASE).await
    }

    pub async fn connect_with(
        cfg: &QueueConfig,
        role: &str,
        lease: Duration,
    ) -> Result<(Arc<Self>, mpsc::UnboundedReceiver<Message>)> {
        let client = client(cfg)?;
        let config = ConnectionManagerConfig::new()
            .set_connection_timeout(Some(Duration::from_secs(5)))
            .set_response_timeout(Some(Duration::from_secs(20)))
            .set_max_delay(Duration::from_secs(2));
        let first = client.get_connection_manager_with_config(config);
        let con = tokio::time::timeout(Duration::from_secs(15), first)
            .await
            .map_err(|_| QueueError("no answer".into()))??;
        let host = std::env::var("COMPUTERNAME").or_else(|_| std::env::var("HOSTNAME"));
        let info = json!({
            "role": role, "host": host.unwrap_or_default(), "pid": std::process::id(),
            "startedAt": now_ms(), "concurrency": cfg.concurrency,
        });
        let queue = Arc::new(Self {
            cfg: cfg.clone(),
            id: new_id(),
            client,
            con,
            lease,
            info: info.to_string(),
            local: Mutex::default(),
            joined: AtomicBool::new(false),
            steady: Mutex::default(),
            stop: CancellationToken::new(),
        });
        queue.beat().await?;
        let (tx, rx) = mpsc::unbounded_channel();
        let (ready, started) = tokio::sync::oneshot::channel();
        tokio::spawn(queue.clone().listen(tx, ready));
        tokio::time::timeout(Duration::from_secs(15), started)
            .await
            .ok()
            .and_then(|r| r.ok())
            .ok_or_else(|| QueueError("the subscription has failed".into()))?;
        tokio::spawn(queue.clone().beats());
        Ok((queue, rx))
    }

    fn key(&self, rest: impl std::fmt::Display) -> String {
        format!("{}:{rest}", self.cfg.name)
    }

    fn list(&self, q: QueueName, rest: impl std::fmt::Display) -> String {
        format!("{}-{}:{rest}", self.cfg.name, q.as_str())
    }

    fn local(&self) -> MutexGuard<'_, Local> {
        self.local.lock().unwrap_or_else(PoisonError::into_inner)
    }

    // Boxed: the types of these futures are huge, and they would be part of those of every caller.
    async fn run<T: redis::FromRedisValue + Send>(&self, c: &Cmd) -> Result<T> {
        let mut con = self.con.clone();
        Ok(c.query_async(&mut con).boxed().await?)
    }

    async fn all<T: redis::FromRedisValue + Send>(&self, p: &Pipeline) -> Result<T> {
        let mut con = self.con.clone();
        Ok(p.query_async(&mut con).boxed().await?)
    }

    // -------------------------------------------------------------- messages

    /// Sends a message to every process, this one included.
    pub async fn broadcast(&self, topic: &str, data: Value) -> Result<()> {
        self.publish("all", json!({"topic": topic, "data": data}))
            .await
    }

    /// Sends a message to one process.
    pub async fn send(&self, member: &str, topic: &str, data: Value) -> Result<()> {
        self.publish(
            &format!("to:{member}"),
            json!({"topic": topic, "data": data}),
        )
        .await
    }

    async fn publish(&self, channel: &str, v: Value) -> Result<()> {
        let mut c = redis::cmd("PUBLISH");
        c.arg(self.key(channel)).arg(v.to_string());
        self.run::<i64>(&c).await.map(|_| ())
    }

    async fn listen(
        self: Arc<Self>,
        out: mpsc::UnboundedSender<Message>,
        ready: tokio::sync::oneshot::Sender<()>,
    ) {
        let mut ready = Some(ready);
        while !self.stop.is_cancelled() {
            let r = tokio::select! {
                () = self.stop.cancelled() => return,
                r = self.subscribed(&out, &mut ready) => r,
            };
            if let Err(e) = r {
                tracing::warn!("subscription to Redis lost: {e}");
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
    }

    async fn subscribed(
        &self,
        out: &mpsc::UnboundedSender<Message>,
        ready: &mut Option<tokio::sync::oneshot::Sender<()>>,
    ) -> Result<()> {
        let (mut sink, mut stream) = self.client.get_async_pubsub().await?.split();
        let mine = format!("to:{}", self.id);
        sink.subscribe(&[self.key("all"), self.key(mine)]).await?;
        if let Some(r) = ready.take() {
            let _ = r.send(());
        } else {
            // Messages were lost: the caches of this process may be wrong.
            let _ = out.send(Message {
                topic: RECONNECTED.into(),
                data: Value::Null,
            });
        }
        // A result may have been published while nobody was listening.
        for tx in self.local().waiting.values() {
            let _ = tx.send(Reply::Look);
        }
        let mut ping = tokio::time::interval(Duration::from_secs(10));
        loop {
            tokio::select! {
                m = stream.next() => match m {
                    Some(m) => self.received(m.get_payload_bytes(), out),
                    None => return Err(QueueError("connection closed".into())),
                },
                // A connection that no longer answers is replaced.
                _ = ping.tick() => {
                    let p = sink.ping::<redis::Value>();
                    let r = tokio::time::timeout(Duration::from_secs(10), p).await;
                    r.map_err(|_| QueueError("no answer".into()))??;
                }
            }
        }
    }

    fn received(&self, m: &[u8], out: &mpsc::UnboundedSender<Message>) {
        let Ok(mut m) = serde_json::from_slice::<Value>(m) else {
            return;
        };
        let job = |m: &Value| m["job"].as_str().unwrap_or("").to_string();
        match m["topic"].as_str().unwrap_or("") {
            "event" => {
                let id = job(&m);
                if let Some(tx) = self.local().waiting.get(&id) {
                    let _ = tx.send(Reply::Event(m["data"].take()));
                }
            }
            "done" => {
                if let Some(tx) = self.local().waiting.get(&job(&m)) {
                    let _ = tx.send(Reply::Look);
                }
            }
            "cancel" => {
                if let Some(c) = self.local().running.get(&job(&m)) {
                    c.cancel();
                }
            }
            t => {
                let topic = t.to_string();
                let data = m["data"].take();
                let _ = out.send(Message { topic, data });
            }
        }
    }

    // -------------------------------------------------------------- life of the processes

    /// Tells that this process is alive. A process that was considered as stopped gives up its
    /// jobs: they have been closed.
    async fn beat(&self) -> Result<()> {
        let mut p = redis::pipe();
        p.atomic();
        p.cmd("SET")
            .arg(self.key(format!("alive:{}", self.id)))
            .arg(1)
            .arg("PX")
            .arg(self.lease.as_millis() as u64)
            .ignore();
        p.cmd("HSETNX")
            .arg(self.key("members"))
            .arg(&self.id)
            .arg(&self.info);
        let (new,): (i64,) = self.all(&p).await?;
        if self.joined.swap(true, Ordering::SeqCst) && new == 1 {
            tracing::warn!("this process was considered as stopped: its jobs are abandoned");
            for c in self.local().running.values() {
                c.cancel();
            }
        }
        Ok(())
    }

    async fn beats(self: Arc<Self>) {
        let mut tick = tokio::time::interval(self.lease / 5);
        loop {
            tokio::select! {
                () = self.stop.cancelled() => return,
                _ = tick.tick() => {}
            }
            let ok = match self.beat().await {
                Ok(()) => true,
                Err(e) => {
                    tracing::warn!("{e}");
                    false
                }
            };
            let mut s = self.steady.lock().unwrap_or_else(PoisonError::into_inner);
            *s = match (ok, *s) {
                (false, _) => None,
                (true, None) => Some(Instant::now()),
                (true, since) => since,
            };
        }
    }

    /// Processes that give news.
    pub async fn alive(&self) -> Result<Vec<(String, Value)>> {
        let mut out = vec![];
        for (id, info) in self.members().await? {
            let mut c = redis::cmd("EXISTS");
            c.arg(self.key(format!("alive:{id}")));
            if self.run::<i64>(&c).await? > 0 {
                out.push((id, serde_json::from_str(&info).unwrap_or(Value::Null)));
            }
        }
        Ok(out)
    }

    async fn members(&self) -> Result<HashMap<String, String>> {
        let mut c = redis::cmd("HGETALL");
        c.arg(self.key("members"));
        self.run(&c).await
    }

    /// Waits until this process has left.
    pub async fn stopped(&self) {
        self.stop.cancelled().await;
    }

    /// Whether no other process is running.
    pub async fn alone(&self) -> Result<bool> {
        Ok(self.alive().await?.iter().all(|(id, _)| *id == self.id))
    }

    /// Looks for the processes that have stopped without a word, and closes their jobs. The
    /// caller handles what they owned, then calls [`Queue::bury`].
    ///
    /// Nothing is done after an outage of Redis until the others have had time to come back.
    pub async fn dead(&self) -> Result<Vec<Dead>> {
        let steady = *self.steady.lock().unwrap_or_else(PoisonError::into_inner);
        if steady.is_none_or(|t| t.elapsed() < self.lease) {
            return Ok(vec![]);
        }
        self.dead_now().await
    }

    /// Same thing, when this process starts.
    pub async fn dead_now(&self) -> Result<Vec<Dead>> {
        let mut out = vec![];
        for id in self.members().await?.into_keys() {
            if id == self.id {
                continue;
            }
            let mut c = redis::cmd("EXISTS");
            c.arg(self.key(format!("alive:{id}")));
            if self.run::<i64>(&c).await? > 0 {
                continue;
            }
            // Only one process does it.
            if self
                .once(&format!("closing:{id}"), Duration::from_secs(60))
                .await?
            {
                out.push(self.close(&id).await?);
            }
        }
        Ok(out)
    }

    async fn close(&self, member: &str) -> Result<Dead> {
        for q in QueueName::ALL {
            let mut c = redis::cmd("LRANGE");
            c.arg(self.list(q, format!("taken:{member}")))
                .arg(0)
                .arg(-1);
            for job in self.run::<Vec<String>>(&c).await? {
                self.abandoned(q, member, &job).await?;
            }
        }
        let mut c = redis::cmd("SMEMBERS");
        c.arg(self.key(format!("held:{member}")));
        for l in self.run::<Vec<String>>(&c).await? {
            if let Some((token, name)) = l.split_once('|') {
                self.unlock(member, name, token).await?;
            }
        }
        let mut c = redis::cmd("SMEMBERS");
        c.arg(self.key(format!("owned:{member}")));
        let owned = self.run::<Vec<String>>(&c).await?;
        Ok(Dead {
            member: member.into(),
            owned: owned
                .iter()
                .filter_map(|o| o.split_once('|'))
                .map(|(k, id)| (k.to_string(), id.to_string()))
                .collect(),
        })
    }

    /// Forgets a stopped process.
    pub async fn bury(&self, member: &str) -> Result<()> {
        let mut p = redis::pipe();
        p.atomic();
        p.cmd("HDEL").arg(self.key("members")).arg(member).ignore();
        for k in ["alive", "held", "owned"] {
            p.cmd("DEL").arg(self.key(format!("{k}:{member}"))).ignore();
        }
        self.all::<()>(&p).await
    }

    /// Leaves properly: what this process still held is given back or closed. Returns what it
    /// owned, for the caller to close.
    pub async fn leave(&self) -> Vec<Dead> {
        self.stop.cancel();
        let r = async {
            let d = self.close(&self.id).await?;
            self.bury(&self.id).await?;
            Ok::<_, QueueError>(vec![d])
        };
        r.await
            .inspect_err(|e| tracing::warn!("{e}"))
            .unwrap_or_default()
    }
}
