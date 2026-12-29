//! Model Context Protocol client (`OUTILS_NATIFS_MCP_SKILLS.md` §2.4): connection to a server over
//! stdio, Streamable HTTP or the older HTTP+SSE transport, `tools/list` and `tools/call`.

mod http;
mod stdio;
#[cfg(test)]
mod tests;

pub use stdio::find_program;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::oneshot;
use vibeflow_node_api::NodeError;
use vibeflow_node_api::runtime::{CancellationToken, Tool, ToolCallContext};

/// Latest protocol revision this client was written for; the server may answer an older one.
pub const PROTOCOL_VERSION: &str = "2025-06-18";
const MAX_PAGES: usize = 50;

#[derive(Debug, thiserror::Error)]
pub enum McpError {
    #[error("Invalid MCP server configuration: {0}")]
    Config(String),
    #[error("Unable to connect to MCP server: {0}")]
    Connect(String),
    #[error("MCP server handshake exceeded {0}ms")]
    Timeout(u128),
    #[error("MCP server error {code}: {message}")]
    Rpc { code: i64, message: String },
    #[error("The MCP server closed the connection{0}")]
    Closed(String),
    #[error("{0}")]
    Protocol(String),
    #[error("Aborted")]
    Aborted,
}

impl From<McpError> for NodeError {
    fn from(e: McpError) -> Self {
        match e {
            McpError::Aborted => NodeError::Aborted,
            e => NodeError::Message(e.to_string()),
        }
    }
}

// ------------------------------------------------------------------ configuration

#[derive(Debug, Clone, PartialEq)]
pub enum ServerConfig {
    Stdio {
        command: String,
        args: Vec<String>,
        env: BTreeMap<String, String>,
        cwd: Option<String>,
    },
    Http {
        url: String,
        headers: BTreeMap<String, String>,
    },
}

impl ServerConfig {
    /// `{"command", "args", "env", "cwd"}` or `{"url", "headers"}`; the usual wrapper
    /// `{"mcpServers": {"name": {…}}}` of other clients is accepted when it holds one server.
    pub fn parse(v: &Value) -> Result<Self, McpError> {
        let bad = |m: &str| McpError::Config(m.into());
        let parsed;
        let v = match v {
            Value::String(s) => {
                parsed = serde_json::from_str::<Value>(s)
                    .map_err(|e| McpError::Config(e.to_string()))?;
                &parsed
            }
            v => v,
        };
        let o = v
            .as_object()
            .ok_or_else(|| bad("a JSON object is expected"))?;
        if let Some(servers) = o.get("mcpServers").and_then(Value::as_object) {
            let mut all = servers.values();
            return match (all.next(), all.next()) {
                (Some(one), None) => Self::parse(one),
                _ => Err(bad("`mcpServers` must hold exactly one server")),
            };
        }
        let strings = |k: &str| -> Result<BTreeMap<String, String>, McpError> {
            match o.get(k) {
                None | Some(Value::Null) => Ok(BTreeMap::new()),
                Some(Value::Object(m)) => {
                    Ok(m.iter().map(|(k, v)| (k.clone(), plain(v))).collect())
                }
                _ => Err(McpError::Config(format!("`{k}` must be an object"))),
            }
        };
        if let Some(command) = o.get("command").and_then(Value::as_str).map(str::trim) {
            if command.is_empty() {
                return Err(bad("`command` is empty"));
            }
            let args = match o.get("args") {
                None | Some(Value::Null) => vec![],
                Some(Value::Array(a)) => a.iter().map(plain).collect(),
                _ => return Err(bad("`args` must be an array")),
            };
            return Ok(Self::Stdio {
                command: command.into(),
                args,
                env: strings("env")?,
                cwd: o.get("cwd").and_then(Value::as_str).map(str::to_string),
            });
        }
        let url = o
            .get("url")
            .and_then(Value::as_str)
            .map(str::trim)
            .ok_or_else(|| bad("`command` or `url` is required"))?;
        Ok(Self::Http {
            url: check_url(url)?,
            headers: strings("headers")?,
        })
    }
}

pub fn check_url(url: &str) -> Result<String, McpError> {
    match reqwest::Url::parse(url) {
        Ok(u) if matches!(u.scheme(), "http" | "https") && u.host().is_some() => Ok(url.into()),
        _ => Err(McpError::Config(format!(
            "Invalid Server URL: \"{url}\" is not a valid URL"
        ))),
    }
}

fn plain(v: &Value) -> String {
    v.as_str().map_or_else(|| v.to_string(), str::to_string)
}

// ------------------------------------------------------------------ messages

/// Requests that wait for their answer, by id.
#[derive(Default)]
pub(crate) struct Pending(Mutex<HashMap<u64, oneshot::Sender<Value>>>);

impl Pending {
    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<u64, oneshot::Sender<Value>>> {
        self.0.lock().unwrap_or_else(|p| p.into_inner())
    }
    fn wait(&self, id: u64) -> oneshot::Receiver<Value> {
        let (tx, rx) = oneshot::channel();
        self.lock().insert(id, tx);
        rx
    }
    /// A request that was not answered fails.
    pub(crate) fn forget(&self, id: &Value) {
        if let Some(i) = id.as_u64() {
            self.lock().remove(&i);
        }
    }
    /// The waiting requests fail: their senders are dropped.
    pub(crate) fn close(&self) {
        self.lock().clear();
    }
    /// Gives an answer to its request. Returns what must be sent back when the message is a
    /// request of the server (this client offers no capability besides `ping`).
    pub(crate) fn receive(&self, msg: Value) -> Option<Value> {
        if let Value::Array(batch) = msg {
            let replies: Vec<Value> = batch.into_iter().filter_map(|m| self.receive(m)).collect();
            return (!replies.is_empty()).then_some(Value::Array(replies));
        }
        let id = msg.get("id").cloned().filter(|i| !i.is_null())?;
        if let Some(method) = msg.get("method").and_then(Value::as_str) {
            return Some(if method == "ping" {
                json!({"jsonrpc": "2.0", "id": id, "result": {}})
            } else {
                json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32601, "message": "Method not found"}})
            });
        }
        if let Some(tx) = id.as_u64().and_then(|i| self.lock().remove(&i)) {
            let _ = tx.send(msg);
        }
        None
    }
}

enum Transport {
    Stdio(stdio::Stdio),
    Http(http::Http),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpTool {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub input_schema: Value,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub annotations: Value,
}

/// An open connection. The process or the HTTP session ends when it is dropped.
pub struct Client {
    transport: Transport,
    pending: Arc<Pending>,
    next_id: AtomicU64,
}

impl Client {
    /// Connects and performs the handshake within `timeout`.
    pub async fn connect(cfg: &ServerConfig, timeout: Duration) -> Result<Self, McpError> {
        tokio::time::timeout(timeout, Self::open(cfg))
            .await
            .unwrap_or_else(|_| Err(McpError::Timeout(timeout.as_millis())))
    }

    async fn open(cfg: &ServerConfig) -> Result<Self, McpError> {
        let pending = Arc::new(Pending::default());
        let transport = match cfg {
            ServerConfig::Stdio {
                command,
                args,
                env,
                cwd,
            } => Transport::Stdio(stdio::Stdio::spawn(
                command,
                args,
                env,
                cwd.as_deref(),
                pending.clone(),
            )?),
            ServerConfig::Http { url, headers } => {
                Transport::Http(http::Http::new(url, headers, pending.clone())?)
            }
        };
        let me = Self {
            transport,
            pending,
            next_id: AtomicU64::new(1),
        };
        let init = json!({
            "protocolVersion": PROTOCOL_VERSION,
            "capabilities": {},
            "clientInfo": {"name": "vibeflow", "version": env!("CARGO_PKG_VERSION")},
        });
        let r = match (me.request("initialize", init.clone()).await, &me.transport) {
            // A server older than Streamable HTTP refuses the POST: its SSE stream is tried.
            (Err(McpError::Connect(first)), Transport::Http(h)) => {
                if h.open_sse().await.is_err() {
                    return Err(McpError::Connect(first));
                }
                me.request("initialize", init).await?
            }
            (r, _) => r?,
        };
        if let Transport::Http(h) = &me.transport {
            h.set_version(r["protocolVersion"].as_str().unwrap_or(PROTOCOL_VERSION));
        }
        me.send(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}))
            .await?;
        Ok(me)
    }

    async fn send(&self, msg: &Value) -> Result<(), McpError> {
        match &self.transport {
            Transport::Stdio(t) => t.send(msg).await,
            Transport::Http(t) => t.send(msg).await,
        }
    }

    async fn request(&self, method: &str, params: Value) -> Result<Value, McpError> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let mut rx = self.pending.wait(id);
        let msg = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        // The answer may come while the HTTP request is still open.
        let answer = tokio::select! {
            biased;
            a = &mut rx => a,
            s = self.send(&msg) => {
                if let Err(e) = s {
                    self.pending.forget(&json!(id));
                    return Err(e);
                }
                rx.await
            }
        };
        let Ok(mut answer) = answer else {
            return Err(McpError::Closed(match &self.transport {
                Transport::Stdio(t) => t.diagnostic().await,
                Transport::Http(_) => String::new(),
            }));
        };
        if let Some(e) = answer.get("error") {
            return Err(McpError::Rpc {
                code: e["code"].as_i64().unwrap_or(0),
                message: e["message"].as_str().unwrap_or("unknown error").into(),
            });
        }
        Ok(answer["result"].take())
    }

    pub async fn list_tools(&self) -> Result<Vec<McpTool>, McpError> {
        let mut out = vec![];
        let mut cursor = Value::Null;
        for _ in 0..MAX_PAGES {
            let params = if cursor.is_null() {
                json!({})
            } else {
                json!({"cursor": cursor})
            };
            let mut r = self.request("tools/list", params).await?;
            let page: Vec<McpTool> = serde_json::from_value(r["tools"].take())
                .map_err(|e| McpError::Protocol(format!("Invalid tools/list answer: {e}")))?;
            out.extend(page);
            cursor = r["nextCursor"].take();
            if cursor.as_str().is_none_or(str::is_empty) {
                break;
            }
        }
        Ok(out)
    }

    /// Calls a tool; an answer flagged `isError` becomes an error.
    pub async fn call_tool(
        &self,
        name: &str,
        args: Value,
        cancel: &CancellationToken,
    ) -> Result<String, McpError> {
        let args = if args.is_object() { args } else { json!({}) };
        let r = tokio::select! {
            _ = cancel.cancelled() => return Err(McpError::Aborted),
            r = self.request("tools/call", json!({"name": name, "arguments": args})) => r?,
        };
        let text = content_text(&r);
        if r["isError"] == true {
            return Err(McpError::Protocol(text));
        }
        Ok(text)
    }
}

/// Text given to the model. Binary contents are only named.
fn content_text(r: &Value) -> String {
    let parts: Vec<String> = r["content"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|c| match c["type"].as_str().unwrap_or("") {
            "text" => c["text"].as_str().unwrap_or("").to_string(),
            "resource" => match c["resource"]["text"].as_str() {
                Some(t) => t.to_string(),
                None => format!("[resource {}]", plain(&c["resource"]["uri"])),
            },
            "resource_link" => format!("[resource {}]", plain(&c["uri"])),
            kind => format!("[{kind} {}]", plain(&c["mimeType"])),
        })
        .collect();
    if parts.is_empty() && !r["structuredContent"].is_null() {
        return r["structuredContent"].to_string();
    }
    parts.join("\n")
}

// ------------------------------------------------------------------ agent tools

/// An action of a connected server, named `<server>__<action>`.
pub struct ServerTool {
    client: Arc<Client>,
    server: String,
    tool: McpTool,
    max_output: usize,
}

#[async_trait::async_trait]
impl Tool for ServerTool {
    fn name(&self) -> String {
        format!("{}__{}", self.server, self.tool.name)
    }
    fn description(&self) -> String {
        self.tool.description.clone()
    }
    fn schema(&self) -> Value {
        if self.tool.input_schema.is_object() {
            self.tool.input_schema.clone()
        } else {
            json!({"type": "object", "properties": Map::new()})
        }
    }
    async fn call(&self, args: Value, ctx: &ToolCallContext) -> Result<String, NodeError> {
        let out = self
            .client
            .call_tool(&self.tool.name, args, &ctx.cancel)
            .await?;
        let n = out.chars().count();
        if n <= self.max_output {
            return Ok(out);
        }
        let kept: String = out.chars().take(self.max_output).collect();
        Ok(format!(
            "{kept}\n[truncated: {} more characters]",
            n - self.max_output
        ))
    }
}

/// Connects to a server and returns the chosen actions (every action when `actions` is empty).
/// The tools share one connection, closed with the last of them.
pub async fn server_tools(
    server: &str,
    cfg: &ServerConfig,
    actions: &[String],
    timeout: Duration,
    max_output: usize,
) -> Result<Vec<Arc<dyn Tool>>, McpError> {
    let client = Arc::new(Client::connect(cfg, timeout).await?);
    let all = client.list_tools().await?;
    if let Some(missing) = actions.iter().find(|a| !all.iter().any(|t| &t.name == *a)) {
        return Err(McpError::Protocol(format!(
            "The MCP server {server} has no action named {missing}"
        )));
    }
    Ok(all
        .into_iter()
        .filter(|t| actions.is_empty() || actions.contains(&t.name))
        .map(|tool| {
            Arc::new(ServerTool {
                client: client.clone(),
                server: server.into(),
                tool,
                max_output,
            }) as Arc<dyn Tool>
        })
        .collect())
}
