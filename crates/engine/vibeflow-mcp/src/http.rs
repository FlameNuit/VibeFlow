//! Remote server: Streamable HTTP (one POST per message, JSON or SSE answer), or the older
//! HTTP+SSE transport (answers on a permanent GET stream).

use crate::{McpError, Pending, check_url};
use futures::StreamExt;
use reqwest::header::{ACCEPT, CONTENT_TYPE, HeaderMap, HeaderName, HeaderValue};
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::oneshot;

const SESSION: &str = "mcp-session-id";
const VERSION: &str = "mcp-protocol-version";

#[derive(Default)]
struct State {
    session: Option<HeaderValue>,
    version: Option<HeaderValue>,
    /// Address of the messages with the older transport.
    endpoint: Option<String>,
    stream: Option<tokio::task::JoinHandle<()>>,
}

pub(crate) struct Http {
    client: reqwest::Client,
    url: String,
    headers: HeaderMap,
    pending: Arc<Pending>,
    state: Mutex<State>,
}

/// Cuts an SSE body into events `(event, data)`.
#[derive(Default)]
pub(crate) struct SseParser {
    buf: Vec<u8>,
    event: String,
    data: String,
}

impl SseParser {
    pub(crate) fn push(&mut self, chunk: &[u8]) -> Vec<(String, String)> {
        self.buf.extend_from_slice(chunk);
        let mut out = vec![];
        while let Some(i) = self.buf.iter().position(|b| *b == b'\n') {
            let line: Vec<u8> = self.buf.drain(..=i).collect();
            let line = String::from_utf8_lossy(&line);
            let line = line.trim_end_matches(['\r', '\n']);
            if line.is_empty() {
                let (event, data) = (
                    std::mem::take(&mut self.event),
                    std::mem::take(&mut self.data),
                );
                if !data.is_empty() {
                    out.push((event, data));
                }
            } else if let Some(d) = line.strip_prefix("data:") {
                if !self.data.is_empty() {
                    self.data.push('\n');
                }
                self.data.push_str(d.strip_prefix(' ').unwrap_or(d));
            } else if let Some(e) = line.strip_prefix("event:") {
                self.event = e.trim().into();
            }
        }
        out
    }
}

/// Error of a connection, with its deepest cause: reqwest only says « error sending request ».
fn network(e: reqwest::Error) -> McpError {
    let e = e.without_url();
    let mut cause: &dyn std::error::Error = &e;
    while let Some(c) = cause.source() {
        cause = c;
    }
    McpError::Connect(cause.to_string())
}

impl Http {
    pub(crate) fn new(
        url: &str,
        headers: &BTreeMap<String, String>,
        pending: Arc<Pending>,
    ) -> Result<Self, McpError> {
        let mut map = HeaderMap::new();
        for (k, v) in headers {
            let name = HeaderName::try_from(k.as_str())
                .map_err(|_| McpError::Config(format!("invalid header name {k}")))?;
            let mut value = HeaderValue::from_str(v)
                .map_err(|_| McpError::Config(format!("invalid value for the header {k}")))?;
            value.set_sensitive(true);
            map.insert(name, value);
        }
        // A redirection could send the secret headers to another host.
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(10))
            .build()
            .map_err(network)?;
        Ok(Self {
            client,
            url: check_url(url)?,
            headers: map,
            pending,
            state: Mutex::default(),
        })
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub(crate) fn set_version(&self, v: &str) {
        self.state().version = HeaderValue::from_str(v).ok();
    }

    fn post(&self, msg: &Value) -> reqwest::RequestBuilder {
        let s = self.state();
        let mut h = self.headers.clone();
        h.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
        h.insert(
            ACCEPT,
            HeaderValue::from_static("application/json, text/event-stream"),
        );
        if let Some(v) = &s.session {
            h.insert(SESSION, v.clone());
        }
        if let Some(v) = &s.version {
            h.insert(VERSION, v.clone());
        }
        let url = s.endpoint.as_deref().unwrap_or(&self.url);
        self.client.post(url).headers(h).body(msg.to_string())
    }

    /// Sends a message and reads its answers, which go through `pending`.
    pub(crate) async fn send(&self, msg: &Value) -> Result<(), McpError> {
        let req = self.post(msg);
        let r = req.send().await.map_err(network)?;
        let status = r.status();
        if !status.is_success() {
            let body = r.text().await.unwrap_or_default();
            let short: String = body.trim().chars().take(300).collect();
            return Err(McpError::Connect(format!("HTTP {status} {short}")));
        }
        if let Some(id) = r.headers().get(SESSION) {
            self.state().session = Some(id.clone());
        }
        let sse = r
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v.starts_with("text/event-stream"));
        if sse {
            let mut p = SseParser::default();
            let mut body = r.bytes_stream();
            while let Some(chunk) = body.next().await {
                for (_, data) in p.push(&chunk.map_err(network)?) {
                    if let Ok(m) = serde_json::from_str(&data) {
                        self.receive(m);
                    }
                }
            }
        } else {
            let body = r.bytes().await.map_err(network)?;
            // Notifications, and every message of the older transport, have no JSON answer.
            if let Ok(m) = serde_json::from_slice(&body) {
                self.receive(m);
            }
        }
        // With the older transport, the answer comes on the other stream.
        if self.state().endpoint.is_none() {
            self.pending.forget(&msg["id"]);
        }
        Ok(())
    }

    fn receive(&self, msg: Value) {
        if let Some(reply) = self.pending.receive(msg) {
            let req = self.post(&reply);
            tokio::spawn(async move {
                let _ = req.send().await;
            });
        }
    }

    /// Opens the stream of the older transport and waits for the address of the messages.
    pub(crate) async fn open_sse(&self) -> Result<(), McpError> {
        let r = self
            .client
            .get(&self.url)
            .headers(self.headers.clone())
            .header(ACCEPT, "text/event-stream")
            .send()
            .await
            .map_err(network)?;
        if !r.status().is_success() {
            return Err(McpError::Connect(format!("HTTP {}", r.status())));
        }
        let (tx, rx) = oneshot::channel();
        let pending = self.pending.clone();
        let task = tokio::spawn(async move {
            let mut tx = Some(tx);
            let mut p = SseParser::default();
            let mut body = r.bytes_stream();
            while let Some(Ok(chunk)) = body.next().await {
                for (event, data) in p.push(&chunk) {
                    if event == "endpoint" {
                        if let Some(tx) = tx.take() {
                            let _ = tx.send(data);
                        }
                    } else if let Ok(m) = serde_json::from_str(&data) {
                        pending.receive(m);
                    }
                }
            }
            pending.close();
        });
        self.state().stream = Some(task);
        let path = rx.await.map_err(|_| McpError::Closed(String::new()))?;
        let base = reqwest::Url::parse(&self.url).map_err(|e| McpError::Config(e.to_string()))?;
        let endpoint = base
            .join(&path)
            .map_err(|e| McpError::Protocol(e.to_string()))?;
        // The secret headers are only sent to the configured host.
        if endpoint.origin() != base.origin() {
            return Err(McpError::Protocol(
                "The MCP server gave the address of another host".into(),
            ));
        }
        self.state().endpoint = Some(endpoint.into());
        Ok(())
    }
}

impl Drop for Http {
    fn drop(&mut self) {
        let (session, stream) = {
            let mut s = self.state();
            (s.session.take(), s.stream.take())
        };
        if let Some(t) = stream {
            t.abort();
        }
        if let (Some(id), Ok(rt)) = (session, tokio::runtime::Handle::try_current()) {
            let req = self
                .client
                .delete(&self.url)
                .headers(self.headers.clone())
                .header(SESSION, id)
                .timeout(Duration::from_secs(5));
            rt.spawn(async move {
                let _ = req.send().await;
            });
        }
    }
}
