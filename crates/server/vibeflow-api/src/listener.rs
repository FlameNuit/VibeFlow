//! Live observation of the webhook executions (`FONCTIONNALITES/27` §7.7).

use crate::auth::User;
use crate::crud::owned;
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;
use axum::Json;
use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::{HeaderValue, header};
use axum::response::Response;
use bytes::Bytes;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use vibeflow_db::{schema, str_col};
use vibeflow_flow_model::FlowData;
use vibeflow_node_api::events::StreamEvent;
use vibeflow_node_api::runtime::EventSink;

/// Life of a listener whose stream is never opened.
const UNCLAIMED: Duration = Duration::from_secs(120);
const EDIT: &str = "agentflows:create,agentflows:update,chatflows:create,chatflows:update";

pub struct Listener {
    flow: String,
    tx: UnboundedSender<Bytes>,
    /// Taken by the stream route.
    rx: Option<UnboundedReceiver<Bytes>>,
    created: Instant,
}

pub type Listeners = Mutex<HashMap<String, Listener>>;

/// Listeners of a flow, for the other servers: identifier, and server that holds the stream.
fn table(flow: &str) -> String {
    format!("listeners:{flow}")
}

/// Life of these lines without news; renewed while the stream is open.
const TABLE: Duration = Duration::from_secs(600);

async fn publish(s: &AppState, flow: &str, key: &str) {
    if let Some(q) = &s.queue
        && let Err(e) = q.table_set(&table(flow), key, &q.id, TABLE).await
    {
        tracing::warn!("listener not shared: {e}");
    }
}

fn withdraw(s: &AppState, flow: &str, key: &str) {
    if let Some(q) = s.queue.clone() {
        let (t, key) = (table(flow), key.to_string());
        tokio::spawn(async move {
            if let Err(e) = q.table_remove(&t, &key).await {
                tracing::warn!("listener still shared: {e}");
            }
        });
    }
}

fn with<T>(s: &AppState, f: impl FnOnce(&mut HashMap<String, Listener>) -> T) -> T {
    f(&mut s.listeners.lock().unwrap_or_else(|p| p.into_inner()))
}

async fn webhook_flow(s: &AppState, user: &User, id: &str) -> Result<(), ApiError> {
    user.need(EDIT)?;
    let flow = owned(s, &schema::CHAT_FLOW, user, id, "Chatflow").await?;
    let ok = FlowData::parse(str_col(&flow, "flowData")).is_ok_and(|f| {
        f.start_node()
            .is_some_and(|n| n.input_str("startInputType") == "webhookTrigger")
    });
    if ok {
        Ok(())
    } else {
        Err(ApiError::bad_request(format!(
            "Agentflow {id} is not configured as a webhook trigger"
        )))
    }
}

/// `POST /webhook-listener/:id/register`
pub async fn register(State(s): State<AppState>, user: User, Path(id): Path<String>) -> ApiResult {
    webhook_flow(&s, &user, &id).await?;
    let key = vibeflow_core::new_id();
    publish(&s, &id, &key).await;
    add(&s, id, &key);
    Ok(Json(json!({"listenerId": key})))
}

fn add(s: &AppState, flow: String, key: &str) {
    let (tx, rx) = unbounded_channel();
    let listener = Listener {
        flow,
        tx,
        rx: Some(rx),
        created: Instant::now(),
    };
    with(s, |m| {
        m.retain(|_, l| l.rx.is_none() || l.created.elapsed() < UNCLAIMED);
        m.insert(key.to_string(), listener);
    });
}

/// Forgets the listener when the client goes away.
struct Guard(AppState, String, String);

impl Drop for Guard {
    fn drop(&mut self) {
        with(&self.0, |m| m.remove(&self.1));
        withdraw(&self.0, &self.2, &self.1);
    }
}

/// Listener registered by another server: its stream is opened here, so it moves here.
async fn adopt(s: &AppState, flow: &str, key: &str) -> Result<(), ApiError> {
    let Some(q) = &s.queue else { return Ok(()) };
    let known = q.table(&table(flow)).await;
    let known = known.map_err(crate::cluster::unavailable)?;
    if known.iter().any(|(k, m)| k == key && *m != q.id) {
        add(s, flow.into(), key);
        publish(s, flow, key).await;
    }
    Ok(())
}

/// `GET /webhook-listener/:id/stream/:listenerId`
pub async fn stream(
    State(s): State<AppState>,
    user: User,
    Path((id, key)): Path<(String, String)>,
) -> ApiResult<Response> {
    webhook_flow(&s, &user, &id).await?;
    adopt(&s, &id, &key).await?;
    let rx = with(&s, |m| {
        m.get_mut(&key)
            .filter(|l| l.flow == id)
            .and_then(|l| l.rx.take())
    })
    .ok_or_else(|| ApiError::not_found(format!("Listener {key} not found")))?;
    let ready = StreamEvent::new(
        "listenerReady",
        json!({"listenerId": key, "replicaId": s.queue.as_ref().map_or("single", |q| q.id.as_str())}),
    );
    let first = Some(Bytes::from(ready.to_sse()));
    let events = futures::stream::unfold(
        (rx, first, Guard(s, key, id)),
        |(mut rx, first, guard)| async move {
            let next = match first {
                Some(b) => b,
                None => match tokio::time::timeout(Duration::from_secs(30), rx.recv()).await {
                    Ok(b) => b?,
                    Err(_) => {
                        publish(&guard.0, &guard.2, &guard.1).await;
                        Bytes::from_static(b":heartbeat\n\n")
                    }
                },
            };
            Some((Ok::<_, std::io::Error>(next), (rx, None, guard)))
        },
    );
    let mut r = Response::new(Body::from_stream(events));
    let h = r.headers_mut();
    h.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/event-stream"),
    );
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    h.insert("x-accel-buffering", HeaderValue::from_static("no"));
    Ok(r)
}

/// `DELETE /webhook-listener/:id/listener/:listenerId`
pub async fn remove(
    State(s): State<AppState>,
    user: User,
    Path((id, key)): Path<(String, String)>,
) -> ApiResult {
    user.need(EDIT)?;
    owned(&s, &schema::CHAT_FLOW, &user, &id, "Chatflow").await?;
    with(&s, |m| {
        if m.get(&key).is_some_and(|l| l.flow == id) {
            m.remove(&key);
        }
    });
    withdraw(&s, &id, &key);
    Ok(Json(json!({"success": true})))
}

/// The people who watch a flow: they receive a copy of the events of its executions.
#[derive(Clone)]
pub struct Observers(Arc<Vec<UnboundedSender<Bytes>>>);

struct Fan {
    main: Arc<dyn EventSink>,
    observers: Observers,
}

impl EventSink for Fan {
    fn emit(&self, chat_id: &str, event: StreamEvent) {
        self.observers.send(&event);
        self.main.emit(chat_id, event);
    }
}

pub async fn observers(s: &AppState, flow: &str) -> Option<Observers> {
    let mut l: Vec<_> = with(s, |m| {
        m.values()
            .filter(|l| l.flow == flow)
            .map(|l| l.tx.clone())
            .collect()
    });
    if let Some(q) = &s.queue {
        let all = q.table(&table(flow)).await;
        let all = all
            .inspect_err(|e| tracing::warn!("{e}"))
            .unwrap_or_default();
        for (key, member) in all.into_iter().filter(|(_, m)| *m != q.id) {
            // Watched on another server: the events are sent there, in their order.
            let (tx, mut rx) = unbounded_channel::<Bytes>();
            let q = q.clone();
            tokio::spawn(async move {
                while let Some(b) = rx.recv().await {
                    let v = json!({"listener": key, "event": String::from_utf8_lossy(&b)});
                    if let Err(e) = q.send(&member, "observe", v).await {
                        tracing::warn!("event not sent to a listener: {e}");
                    }
                }
            });
            l.push(tx);
        }
    }
    (!l.is_empty()).then(|| Observers(Arc::new(l)))
}

/// Event of an execution started by another server.
pub fn observed(s: &AppState, key: &str, event: String) {
    with(s, |m| {
        if let Some(l) = m.get(key) {
            let _ = l.tx.send(Bytes::from(event));
        }
    });
}

impl Observers {
    fn send(&self, e: &StreamEvent) {
        let b = Bytes::from(e.to_sse());
        for tx in self.0.iter() {
            let _ = tx.send(b.clone());
        }
    }

    pub fn wrap(&self, main: Arc<dyn EventSink>) -> Arc<dyn EventSink> {
        Arc::new(Fan {
            main,
            observers: self.clone(),
        })
    }

    /// Outcome of the execution; the listeners stay connected for the next one.
    pub fn end(&self, chat_id: &str, r: &ApiResult<Value>) {
        match r {
            Ok(v) => self.send(&StreamEvent::metadata(
                json!({"chatId": chat_id, "executionId": v["executionId"], "status": v["status"], "text": v["text"]}),
            )),
            Err(e) if e.status == 499 => self.send(&StreamEvent::abort()),
            Err(e) => self.send(&StreamEvent::error(&e.message)),
        }
        self.send(&StreamEvent::new(
            "executionEnd",
            json!({"chatId": chat_id}),
        ));
    }
}
