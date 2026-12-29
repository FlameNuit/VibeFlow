//! In-memory event log of an execution, readable by any number of SSE clients.
//!
//! A client that connects late (or again after a page reload) first receives the events already
//! emitted, then the following ones.

use axum::body::Body;
use axum::http::{HeaderValue, header};
use axum::response::Response;
use bytes::Bytes;
use serde_json::{Map, Value, json};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};
use tokio::sync::watch;
use vibeflow_node_api::events::StreamEvent;
use vibeflow_node_api::runtime::EventSink;
use vibeflow_queue::Queue;

pub struct LiveRun {
    events: Mutex<Vec<Bytes>>,
    /// `(number of events, finished)`
    progress: watch::Sender<(usize, bool)>,
    pub finished_at: Mutex<Option<Instant>>,
    /// Copy for the other servers (`MODE=queue`); `None` is the end.
    mirror: Option<UnboundedSender<Option<Bytes>>>,
    /// Last `usageMetadata` and any event of interest to the owner of the run.
    pub usage: Mutex<Option<Value>>,
}

impl Default for LiveRun {
    fn default() -> Self {
        Self {
            events: Mutex::default(),
            progress: watch::channel((0, false)).0,
            finished_at: Mutex::default(),
            usage: Mutex::default(),
            mirror: None,
        }
    }
}

/// Life of a journal: during the run, then after its end.
const DURING: Duration = Duration::from_secs(24 * 3600);
const AFTER: Duration = Duration::from_secs(600);

impl LiveRun {
    /// Run that the other servers can follow too, under this name.
    pub fn shared(q: Arc<Queue>, name: String) -> Self {
        let (tx, mut rx) = unbounded_channel::<Option<Bytes>>();
        tokio::spawn(async move {
            let mut batch = vec![];
            while rx.recv_many(&mut batch, 200).await > 0 {
                let end = batch.iter().any(Option::is_none);
                let lines: Vec<String> = (batch.drain(..).flatten())
                    .map(|b| String::from_utf8_lossy(&b).to_string())
                    .collect();
                let v = json!({"lines": lines, "end": end});
                let life = if end { AFTER } else { DURING };
                if let Err(e) = q.journal_add(&name, &v, life).await {
                    tracing::warn!("events of {name} not shared: {e}");
                }
                if end {
                    return;
                }
            }
        });
        Self {
            mirror: Some(tx),
            ..Self::default()
        }
    }

    /// Run followed from another server. `over` tells whether it has ended without a last event.
    pub async fn follow<F>(
        q: Arc<Queue>,
        name: String,
        over: impl Fn() -> F + Send + 'static,
    ) -> Arc<Self>
    where
        F: Future<Output = bool> + Send,
    {
        let run = Arc::new(Self::default());
        let weak = Arc::downgrade(&run);
        tokio::spawn(async move {
            let (mut last, mut quiet) = (String::new(), 0);
            // Until the client goes away.
            while let Some(run) = weak.upgrade() {
                let read = q.journal_read(&name, &mut last).await;
                let read = read
                    .inspect_err(|e| tracing::warn!("{e}"))
                    .unwrap_or_default();
                quiet = if read.is_empty() { quiet + 1 } else { 0 };
                for v in read {
                    for l in v["lines"].as_array().into_iter().flatten() {
                        run.add(Bytes::from(l.as_str().unwrap_or("").to_string()));
                    }
                    if v["end"] == true {
                        return run.close();
                    }
                }
                // The server that started it may have stopped.
                if quiet >= 50 {
                    quiet = 0;
                    if over().await {
                        return run.finish();
                    }
                }
                drop(run);
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        });
        run
    }

    fn add(&self, b: Bytes) {
        if let Some(m) = &self.mirror {
            let _ = m.send(Some(b.clone()));
        }
        let n = {
            let mut ev = self.events.lock().unwrap_or_else(|p| p.into_inner());
            ev.push(b);
            ev.len()
        };
        self.progress.send_modify(|p| p.0 = n);
    }

    fn close(&self) {
        if let Some(m) = &self.mirror {
            let _ = m.send(None);
        }
        *self.finished_at.lock().unwrap_or_else(|p| p.into_inner()) = Some(Instant::now());
        self.progress.send_modify(|p| p.1 = true);
    }

    pub fn push(&self, e: &StreamEvent) {
        if e.event == "usageMetadata" {
            *self.usage.lock().unwrap_or_else(|p| p.into_inner()) = Some(e.data.clone());
        }
        self.add(Bytes::from(e.to_sse()));
    }

    /// Emits `end` and closes the stream of every client.
    pub fn finish(&self) {
        self.push(&StreamEvent::end());
        self.close();
    }

    pub fn metadata(&self, m: Map<String, Value>) {
        self.push(&StreamEvent::metadata(Value::Object(m)));
    }

    /// SSE response that follows this run until it finishes.
    pub fn response(self: &Arc<Self>) -> Response {
        let run = self.clone();
        let rx = self.progress.subscribe();
        let stream = futures::stream::unfold((run, rx, 0usize), |(run, mut rx, sent)| async move {
            loop {
                let (n, done) = *rx.borrow_and_update();
                if n > sent {
                    let chunk: Vec<u8> = run.events.lock().unwrap_or_else(|p| p.into_inner())
                        [sent..n]
                        .iter()
                        .flat_map(|b| b.to_vec())
                        .collect();
                    return Some((Ok::<_, std::io::Error>(Bytes::from(chunk)), (run, rx, n)));
                }
                if done {
                    return None;
                }
                match tokio::time::timeout(Duration::from_secs(30), rx.changed()).await {
                    Ok(Ok(())) => {}
                    Ok(Err(_)) => return None,
                    Err(_) => {
                        return Some((Ok(Bytes::from_static(b":heartbeat\n\n")), (run, rx, sent)));
                    }
                }
            }
        });
        let mut r = Response::new(Body::from_stream(stream));
        let h = r.headers_mut();
        h.insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("text/event-stream"),
        );
        h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
        h.insert("x-accel-buffering", HeaderValue::from_static("no"));
        r
    }
}

impl EventSink for LiveRun {
    fn emit(&self, _: &str, event: StreamEvent) {
        self.push(&event);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn late_client_gets_everything_once() {
        let run = Arc::new(LiveRun::default());
        run.push(&StreamEvent::token("a"));
        let resp = run.response();
        let writer = run.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(20)).await;
            writer.push(&StreamEvent::token("b"));
            writer.finish();
        });
        let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap();
        let text = String::from_utf8(body.to_vec()).unwrap();
        assert_eq!(text.matches("\"event\":\"token\"").count(), 2);
        assert!(
            text.ends_with("message:\ndata:{\"event\":\"end\",\"data\":\"[DONE]\"}\n\n"),
            "{text}"
        );
    }
}
