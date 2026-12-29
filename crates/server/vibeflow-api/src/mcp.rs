//! MCP (`FONCTIONNALITES/07` §7.2, §7.3; `OUTILS_NATIFS_MCP_SKILLS.md` §2, §4): servers of the
//! workspace, actions offered to the agents, and agentflows published as MCP servers.

use crate::auth::{User, bearer};
use crate::crud::{Qs, deleted, list, owned, paging, required};
use crate::error::{ApiError, ApiResult};
use crate::limits::{Caller, refused};
use crate::predict::{Prediction, run_prediction, workspace_variables};
use crate::state::{AppState, obj};
use axum::Json;
use axum::body::Bytes;
use axum::extract::{Path, Query as Params, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde_json::{Map, Value, json};
use std::path::{Path as FsPath, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use subtle::ConstantTimeEq;
use vibeflow_core::REDACTED_CREDENTIAL_VALUE;
use vibeflow_db::{Query, json_col, schema, str_col};
use vibeflow_flow_model::FlowData;
use vibeflow_mcp::{Client, McpError, McpTool, ServerConfig, find_program};
use vibeflow_node_api::NodeError;
use vibeflow_node_api::runtime::{Tool, ToolSelection};

type Row = Map<String, Value>;

/// Category of the catalogue.
pub const CATEGORY: &str = "MCP Servers";
const VIEW: &str = "tools:view";
const EDIT: &str = "tools:create,tools:update";
const FLOW_EDIT: &str = "agentflows:config,agentflows:update,chatflows:config,chatflows:update";
const MASK: &str = "<REDACTED>";
const VERSIONS: [&str; 3] = [vibeflow_mcp::PROTOCOL_VERSION, "2025-03-26", "2024-11-05"];

fn env_number(name: &str, default: usize) -> usize {
    std::env::var(name)
        .ok()
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or(default)
}

fn handshake_timeout() -> Duration {
    Duration::from_millis(env_number("CUSTOM_MCP_AUTHORIZE_TIMEOUT_MS", 15_000).max(1_000) as u64)
}

/// A server started with `npx` or `uvx` may have to be downloaded first.
fn start_timeout(cfg: &ServerConfig) -> Duration {
    match cfg {
        ServerConfig::Stdio { .. } => {
            Duration::from_millis(env_number("MCP_START_TIMEOUT_MS", 120_000).max(1_000) as u64)
        }
        ServerConfig::Http { .. } => handshake_timeout(),
    }
}

// ------------------------------------------------------------------ servers of the agent node

struct Native {
    name: &'static str,
    label: &'static str,
    program: &'static str,
    /// Oldest accepted major version of Node.js.
    node: Option<u32>,
    install: &'static str,
}

const NATIVE: [Native; 3] = [
    Native {
        name: "serenaMCP",
        label: "Serena",
        program: "uvx",
        node: None,
        install: "Install uv: https://docs.astral.sh/uv/",
    },
    Native {
        name: "playwrightMCP",
        label: "Playwright",
        program: "npx",
        node: Some(18),
        install: "Install Node.js 18 or later (https://nodejs.org), then run: npx playwright install",
    },
    Native {
        name: "chromeDevToolsMCP",
        label: "Chrome DevTools",
        program: "npx",
        node: Some(20),
        install: "Install Node.js 20 or later (https://nodejs.org) and Google Chrome",
    },
];

async fn node_major() -> Option<u32> {
    let mut c = tokio::process::Command::new(find_program("node")?);
    c.arg("--version").kill_on_drop(true);
    #[cfg(windows)]
    c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    let out = tokio::time::timeout(Duration::from_secs(10), c.output())
        .await
        .ok()?
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    text.trim()
        .trim_start_matches('v')
        .split('.')
        .next()?
        .parse()
        .ok()
}

/// `GET /mcp-servers/native`: the native servers whose prerequisites are installed.
pub async fn native(user: User) -> ApiResult {
    user.need(VIEW)?;
    let node = node_major().await;
    let rows: Vec<Value> = NATIVE
        .iter()
        .map(|n| {
            let missing = match n.node {
                Some(min) if node.is_none_or(|v| v < min) => {
                    Some(format!("Unavailable: Node.js {min}+ not found"))
                }
                _ if find_program(n.program).is_none() => {
                    Some(format!("Unavailable: {} not found", n.program))
                }
                _ => None,
            };
            json!({"name": n.name, "label": n.label, "available": missing.is_none(), "reason": missing, "install": n.install})
        })
        .collect();
    Ok(Json(json!(rows)))
}

fn native_config(name: &str, config: &Map<String, Value>, project: &FsPath) -> Option<Value> {
    let pin = |env: &str| {
        std::env::var(env)
            .ok()
            .filter(|v| !v.trim().is_empty())
            .unwrap_or_else(|| "latest".into())
    };
    let on = |k: &str| config.get(k).is_some_and(|v| v == true || v == "true");
    let text = |k: &str| {
        config
            .get(k)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
    };
    Some(match name {
        "serenaMCP" => {
            let mut from = "git+https://github.com/oraios/serena".to_string();
            if let Ok(r) = std::env::var("SERENA_REF")
                && !r.trim().is_empty()
            {
                from = format!("{from}@{}", r.trim());
            }
            let root = text("projectPath").map_or_else(|| project.to_path_buf(), PathBuf::from);
            json!({"command": "uvx", "args": ["--from", from, "serena", "start-mcp-server", "--project", root]})
        }
        "playwrightMCP" => {
            let mut args = vec![
                "-y".to_string(),
                format!("@playwright/mcp@{}", pin("PLAYWRIGHT_MCP_VERSION")),
            ];
            if on("headless") {
                args.push("--headless".into());
            }
            if let Some(b) = text("browser") {
                args.extend(["--browser".into(), b.into()]);
            }
            json!({"command": "npx", "args": args})
        }
        "chromeDevToolsMCP" => {
            let mut args = vec![
                "-y".to_string(),
                format!("chrome-devtools-mcp@{}", pin("CHROME_DEVTOOLS_MCP_VERSION")),
            ];
            for k in ["headless", "isolated"] {
                if on(k) {
                    args.push(format!("--{k}"));
                }
            }
            json!({"command": "npx", "args": args})
        }
        _ => return None,
    })
}

/// Name prefix of the actions, and how to reach the server.
async fn resolve(
    s: &AppState,
    ws: &str,
    name: &str,
    config: &Map<String, Value>,
    project: &FsPath,
) -> Result<(String, ServerConfig), NodeError> {
    let fail = |m: String| NodeError::Message(m);
    if name == "customMcpServerTool" {
        let id = config
            .get("mcpServerId")
            .and_then(Value::as_str)
            .unwrap_or("");
        if id.is_empty() {
            return Err(fail("Custom MCP Server: no server selected".into()));
        }
        let q = Query::new().eq("id", id).eq("workspaceId", ws);
        let row =
            s.db.find_one(&schema::CUSTOM_MCP_SERVER, &q)
                .await
                .map_err(|e| fail(e.to_string()))?
                .ok_or_else(|| fail(format!("MCP server {id} not found")))?;
        if str_col(&row, "status") != "AUTHORIZED" {
            return Err(fail(format!(
                "The MCP server {} is not authorized",
                str_col(&row, "name")
            )));
        }
        let cfg = remote(s, &row).map_err(|e| fail(e.message))?;
        return Ok((str_col(&row, "name").into(), cfg));
    }
    let raw = match native_config(name, config, project) {
        Some(v) => v,
        None => {
            let v = config.get("mcpServerConfig").cloned().unwrap_or_default();
            if v.is_null() || v.as_str().is_some_and(|t| t.trim().is_empty()) {
                return Err(fail("Custom MCP: the server configuration is empty".into()));
            }
            v
        }
    };
    let server = if name == "customMCP" { "mcp" } else { name };
    Ok((
        server.trim_end_matches("MCP").into(),
        ServerConfig::parse(&raw)?,
    ))
}

const SLACK: &str = "slackMCP";
const SLACK_MCP: &str = "https://mcp.slack.com/mcp";

enum Server {
    /// Tools of this program, with the secret of the credential.
    Inside(Row),
    /// Prefix of the actions, and how to reach the server.
    Outside(String, ServerConfig),
}

/// The kind of the credential decides how Slack is reached.
fn slack_server(secret: Row) -> Result<Server, NodeError> {
    let text = |k: &str| {
        secret
            .get(k)
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string()
    };
    if !text("botToken").is_empty() {
        return Ok(Server::Inside(secret));
    }
    let token = text("access_token");
    if token.is_empty() {
        return Err(NodeError::Message(
            "Slack: the credential has no token. Give a bot token, or authenticate the Slack account.".into(),
        ));
    }
    let auth = ("Authorization".to_string(), format!("Bearer {token}"));
    Ok(Server::Outside(
        "slack".into(),
        ServerConfig::Http {
            url: SLACK_MCP.into(),
            headers: [auth].into(),
        },
    ))
}

/// Finds a server from its node.
async fn locate(
    s: &AppState,
    ws: &str,
    name: &str,
    config: &Row,
    project: &FsPath,
) -> Result<Server, NodeError> {
    let needs_credential = s.node(name).is_some_and(|n| {
        let mut all = n.inputs.iter();
        all.any(|i| i.param_type == "credential" && i.optional != Some(json!(true)))
    });
    let id = ["FLOWISE_CREDENTIAL_ID", "credential"]
        .iter()
        .find_map(|k| config.get(*k).and_then(Value::as_str))
        .filter(|id| !id.is_empty());
    let secret = match id {
        Some(id) => crate::services::credential_data(s, ws, id).await?,
        None if needs_credential => {
            return Err(NodeError::Message(format!(
                "{}: connect a credential",
                name.trim_end_matches("MCP")
            )));
        }
        None => Map::new(),
    };
    if name == SLACK {
        return slack_server(secret);
    }
    if vibeflow_tools_native::server_catalog(name, &secret, &s.tool_env).is_some() {
        return Ok(Server::Inside(secret));
    }
    if let Some(r) = vibeflow_tools_native::hosted_server(name, config, &secret, &s.tool_env).await
    {
        let (url, headers) = r?;
        let cfg = ServerConfig::Http {
            url: vibeflow_mcp::check_url(&url)?,
            headers,
        };
        return Ok(Server::Outside(name.trim_end_matches("MCP").into(), cfg));
    }
    let (server, cfg) = resolve(s, ws, name, config, project).await?;
    Ok(Server::Outside(server, cfg))
}

/// Chosen actions: a list, or its JSON text (format of the original nodes).
fn actions(config: &Map<String, Value>) -> Vec<String> {
    let v = config.get("mcpActions").cloned().unwrap_or_default();
    let v = match &v {
        Value::String(t) => serde_json::from_str(t).unwrap_or_default(),
        _ => v,
    };
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|a| a.as_str().map(str::to_string))
        .collect()
}

/// Tools of a server selected on an agent node.
pub async fn agent_tools(
    s: &AppState,
    ws: &str,
    sel: &ToolSelection,
    project: &FsPath,
) -> Result<Vec<Arc<dyn Tool>>, NodeError> {
    let chosen = actions(&sel.config);
    let found = locate(s, ws, &sel.name, &sel.config, project).await?;
    if chosen.is_empty() {
        return Err(NodeError::Message(format!(
            "The MCP server {} has no selected action",
            match &found {
                Server::Inside(_) => sel.name.trim_end_matches("MCP"),
                Server::Outside(server, _) => server,
            }
        )));
    }
    let (server, cfg) = match found {
        Server::Inside(secret) => {
            let env = &s.tool_env;
            return vibeflow_tools_native::server_tools(&sel.name, &chosen, &secret, env)
                .unwrap_or_else(|| vibeflow_tools_native::slack_tools(&chosen, &secret, env));
        }
        Server::Outside(server, cfg) => (server, cfg),
    };
    Ok(vibeflow_mcp::server_tools(
        &server,
        &cfg,
        &chosen,
        start_timeout(&cfg),
        s.tool_env.max_output,
    )
    .await?)
}

async fn discover(cfg: &ServerConfig, limit: Duration) -> Result<Vec<McpTool>, McpError> {
    tokio::time::timeout(limit, async {
        Client::connect(cfg, limit).await?.list_tools().await
    })
    .await
    .unwrap_or_else(|_| Err(McpError::Timeout(limit.as_millis())))
}

/// `listActions`: connects to the server described by the inputs of the node.
pub async fn list_actions(
    s: &AppState,
    user: &User,
    name: &str,
    inputs: &Map<String, Value>,
) -> Result<Vec<Value>, ApiError> {
    // The command of the configuration runs on this computer.
    user.need("agentflows:create,agentflows:update")?;
    let mut inputs = inputs.clone();
    // During a run, the engine has already replaced the variables.
    let vars = workspace_variables(s, user.ws()).await?;
    for (k, v) in &vars {
        let v = v.as_str().map_or_else(|| v.to_string(), str::to_string);
        let quoted = json!(v).to_string();
        for (field, v) in [
            ("mcpServerConfig", &quoted[1..quoted.len() - 1]),
            ("externalUserId", v.as_str()),
        ] {
            if let Some(Value::String(t)) = inputs.get_mut(field) {
                *t = t.replace(&format!("{{{{$vars.{k}}}}}"), v);
            }
        }
    }
    if let Some(Value::String(t)) = inputs.get_mut("externalUserId")
        && t.contains("{{$flow.")
    {
        // Only known during a run: the actions are the same for every user.
        *t = "vibeflow_preview_user".into();
    }
    let bad = |e: NodeError| ApiError::bad_request(e.to_string());
    let root = &s.tool_env.default_root;
    let option =
        |name: &str, about: &str| json!({"label": name, "name": name, "description": about});
    let cfg = match locate(s, user.ws(), name, &inputs, root)
        .await
        .map_err(bad)?
    {
        Server::Inside(secret) => {
            let all = vibeflow_tools_native::server_catalog(name, &secret, &s.tool_env);
            return Ok(match all {
                Some(all) => all
                    .iter()
                    .map(|t| option(&t.name(), &t.description()))
                    .collect(),
                None => vibeflow_tools_native::SLACK_TOOLS
                    .iter()
                    .map(|t| option(t.0, t.1))
                    .collect(),
            });
        }
        Server::Outside(_, cfg) => cfg,
    };
    let tools = discover(&cfg, start_timeout(&cfg))
        .await
        .map_err(|e| bad(e.into()))?;
    Ok(tools
        .iter()
        .map(|t| option(&t.name, &t.description))
        .collect())
}

/// `listServers`: authorized servers of the workspace.
pub async fn list_servers(s: &AppState, user: &User) -> Result<Vec<Value>, ApiError> {
    let q = Query::new()
        .eq("workspaceId", user.ws())
        .eq("status", "AUTHORIZED")
        .order("name", false);
    Ok(s.db
        .find(&schema::CUSTOM_MCP_SERVER, &q)
        .await?
        .iter()
        .map(|r| json!({"label": str_col(r, "name"), "name": str_col(r, "id"), "description": format!("{} tools", r["toolCount"])}))
        .collect())
}

// ------------------------------------------------------------------ servers of the workspace

/// The path of an address may hold a token.
fn mask_url(url: &str) -> String {
    match reqwest::Url::parse(url) {
        Ok(u) if u.path().len() > 1 || u.query().is_some() || !u.username().is_empty() => {
            format!("{}/{MASK}", u.origin().ascii_serialization())
        }
        _ => url.into(),
    }
}

fn headers_of(s: &AppState, row: &Row) -> Result<Map<String, Value>, ApiError> {
    let enc = str_col(row, "authConfig");
    if enc.is_empty() {
        return Ok(Map::new());
    }
    let data = vibeflow_crypto::decrypt_credential_data(enc, &s.secrets.encryption_key)
        .map_err(|e| ApiError::internal(format!("Headers cannot be decrypted: {e}")))?;
    Ok(data
        .get("headers")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default())
}

fn remote(s: &AppState, row: &Row) -> Result<ServerConfig, ApiError> {
    let headers = headers_of(s, row)?;
    ServerConfig::parse(&json!({"url": str_col(row, "serverUrl"), "headers": headers}))
        .map_err(|e| ApiError::bad_request(e.to_string()))
}

/// What the browser receives: neither the full address nor the values of the headers.
fn server_out(s: &AppState, mut row: Row, with_tools: bool) -> Value {
    let headers: Map<String, Value> = headers_of(s, &row)
        .unwrap_or_default()
        .into_iter()
        .map(|(k, _)| (k, json!(REDACTED_CREDENTIAL_VALUE)))
        .collect();
    let tools = json_col(&row, "tools");
    let url = mask_url(str_col(&row, "serverUrl"));
    row.insert("serverUrl".into(), json!(url));
    row.insert("authConfig".into(), json!({"headers": headers}));
    row.remove("tools");
    if with_tools {
        row.insert("tools".into(), tools.unwrap_or_else(|| json!([])));
    }
    Value::Object(row)
}

/// Columns written by a creation or an update.
fn server_fields(s: &AppState, b: &Map<String, Value>, old: Option<&Row>) -> Result<Row, ApiError> {
    let mut row = Map::new();
    if old.is_none() || b.contains_key("name") {
        let name = required(b, "name")?;
        if name.chars().count() > 40 {
            return Err(ApiError::bad_request("name is limited to 40 characters"));
        }
        row.insert("name".into(), json!(name));
    }
    if old.is_none() || b.contains_key("serverUrl") {
        let url = required(b, "serverUrl")?;
        let kept = old.is_some_and(|o| mask_url(str_col(o, "serverUrl")) == url);
        if !kept {
            if url.contains(MASK) {
                return Err(ApiError::bad_request(
                    "Server URL still contains the masked placeholder: enter the complete URL",
                ));
            }
            let url = vibeflow_mcp::check_url(&url).map_err(|_| {
                ApiError::bad_request(format!("Invalid Server URL: \"{url}\" is not a valid URL"))
            })?;
            row.insert("serverUrl".into(), json!(url));
        }
    }
    for k in ["iconSrc", "color"] {
        if let Some(v) = b.get(k) {
            row.insert(k.into(), v.clone());
        }
    }
    let kind = b.get("authType").and_then(Value::as_str);
    if kind == Some("CUSTOM_HEADERS") {
        let before = match old {
            Some(o) => headers_of(s, o)?,
            None => Map::new(),
        };
        let mut headers = Map::new();
        for (k, v) in b
            .get("authConfig")
            .and_then(|c| c["headers"].as_object())
            .into_iter()
            .flatten()
        {
            let k = k.trim();
            if k.is_empty() {
                continue;
            }
            let v = if v.as_str() == Some(REDACTED_CREDENTIAL_VALUE) {
                before.get(k).cloned().ok_or_else(|| {
                    ApiError::bad_request(format!("The value of the header {k} is required"))
                })?
            } else {
                v.clone()
            };
            headers.insert(k.into(), v);
        }
        if headers.is_empty() {
            return Err(ApiError::bad_request("At least one header is required"));
        }
        let data = json!({"headers": headers});
        row.insert(
            "authConfig".into(),
            json!(vibeflow_crypto::encrypt_credential_data(
                &data,
                &s.secrets.encryption_key
            )),
        );
        row.insert("authType".into(), json!("CUSTOM_HEADERS"));
    } else if kind.is_some() || old.is_none() {
        row.insert("authType".into(), json!("NONE"));
        row.insert("authConfig".into(), Value::Null);
    }
    // A changed server must be authorized again.
    row.extend(obj([
        ("status", json!("PENDING")),
        ("tools", Value::Null),
        ("toolCount", json!(0)),
    ]));
    Ok(row)
}

pub async fn servers(State(s): State<AppState>, user: User, Params(q): Qs) -> ApiResult {
    user.need(VIEW)?;
    let query = Query::new()
        .eq("workspaceId", user.ws())
        .order("updatedDate", true);
    list(&s, &schema::CUSTOM_MCP_SERVER, query, paging(&q)?, |r| {
        server_out(&s, r, false)
    })
    .await
}

pub async fn server_create(
    State(s): State<AppState>,
    user: User,
    Json(b): Json<Map<String, Value>>,
) -> ApiResult {
    user.need("tools:create")?;
    let mut row = server_fields(&s, &b, None)?;
    row.insert("workspaceId".into(), json!(user.ws()));
    let row = s.db.insert(&schema::CUSTOM_MCP_SERVER, row).await?;
    Ok(Json(server_out(&s, row, true)))
}

pub async fn server_get(
    State(s): State<AppState>,
    user: User,
    Path(id): Path<String>,
) -> ApiResult {
    user.need(VIEW)?;
    let row = owned(&s, &schema::CUSTOM_MCP_SERVER, &user, &id, "MCP server").await?;
    Ok(Json(server_out(&s, row, true)))
}

pub async fn server_tools(
    State(s): State<AppState>,
    user: User,
    Path(id): Path<String>,
) -> ApiResult {
    user.need(VIEW)?;
    let row = owned(&s, &schema::CUSTOM_MCP_SERVER, &user, &id, "MCP server").await?;
    Ok(Json(json_col(&row, "tools").unwrap_or_else(|| json!([]))))
}

pub async fn server_update(
    State(s): State<AppState>,
    user: User,
    Path(id): Path<String>,
    Json(b): Json<Map<String, Value>>,
) -> ApiResult {
    user.need(EDIT)?;
    let old = owned(&s, &schema::CUSTOM_MCP_SERVER, &user, &id, "MCP server").await?;
    let changes = server_fields(&s, &b, Some(&old))?;
    let row =
        s.db.update(&schema::CUSTOM_MCP_SERVER, &id, changes)
            .await?
            .unwrap_or_default();
    Ok(Json(server_out(&s, row, true)))
}

pub async fn server_delete(
    State(s): State<AppState>,
    user: User,
    Path(id): Path<String>,
) -> ApiResult {
    user.need("tools:delete")?;
    owned(&s, &schema::CUSTOM_MCP_SERVER, &user, &id, "MCP server").await?;
    Ok(deleted(s.db.delete(&schema::CUSTOM_MCP_SERVER, &id).await?))
}

/// Connects to the server and stores the tools it declares.
pub async fn server_authorize(
    State(s): State<AppState>,
    user: User,
    Path(id): Path<String>,
) -> ApiResult {
    user.need(EDIT)?;
    let row = owned(&s, &schema::CUSTOM_MCP_SERVER, &user, &id, "MCP server").await?;
    let cfg = remote(&s, &row)?;
    let max = env_number("CUSTOM_MCP_TOOLS_MAX_BYTES", 512 * 1024);
    let found = match discover(&cfg, handshake_timeout()).await {
        Ok(tools) => {
            let text = json!(tools).to_string();
            if text.len() > max {
                Err(format!(
                    "MCP server returned a tools payload larger than the allowed limit ({max} bytes)"
                ))
            } else {
                Ok((text, tools.len()))
            }
        }
        Err(e) => Err(e.to_string()),
    };
    let changes = match &found {
        Ok((tools, n)) => obj([
            ("tools", json!(tools)),
            ("toolCount", json!(n)),
            ("status", json!("AUTHORIZED")),
        ]),
        Err(_) => obj([
            ("tools", Value::Null),
            ("toolCount", json!(0)),
            ("status", json!("ERROR")),
        ]),
    };
    let row =
        s.db.update(&schema::CUSTOM_MCP_SERVER, &id, changes)
            .await?
            .unwrap_or_default();
    found.map_err(ApiError::bad_request)?;
    Ok(Json(server_out(&s, row, true)))
}

// ------------------------------------------------------------------ flow published as a server

fn flow_config(flow: &Row) -> Option<Value> {
    json_col(flow, "mcpServerConfig").filter(Value::is_object)
}

fn check_tool_name(name: &str) -> Result<(), ApiError> {
    let ok = (1..=64).contains(&name.len())
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'));
    if ok {
        Ok(())
    } else {
        Err(ApiError::bad_request(
            "toolName must hold 1 to 64 characters among letters, digits, _ and -",
        ))
    }
}

async fn save_config(s: &AppState, id: &str, c: &Value) -> ApiResult {
    s.db.update(
        &schema::CHAT_FLOW,
        id,
        obj([("mcpServerConfig", json!(c.to_string()))]),
    )
    .await?;
    Ok(Json(c.clone()))
}

async fn editable(s: &AppState, user: &User, id: &str) -> Result<Row, ApiError> {
    user.need(FLOW_EDIT)?;
    owned(s, &schema::CHAT_FLOW, user, id, "Chatflow").await
}

pub async fn publication(
    State(s): State<AppState>,
    user: User,
    Path(id): Path<String>,
) -> ApiResult {
    let flow = editable(&s, &user, &id).await?;
    Ok(Json(flow_config(&flow).unwrap_or_else(
        || json!({"enabled": false, "token": "", "description": "", "toolName": ""}),
    )))
}

/// `POST` publishes the flow, `PUT` changes its name or description.
pub async fn publish(
    State(s): State<AppState>,
    user: User,
    Path(id): Path<String>,
    Json(b): Json<Value>,
) -> ApiResult {
    let flow = editable(&s, &user, &id).await?;
    let mut c = flow_config(&flow).unwrap_or_else(|| json!({"description": ""}));
    if let Some(n) = b["toolName"].as_str() {
        check_tool_name(n)?;
        c["toolName"] = json!(n);
    } else if c["toolName"].as_str().is_none_or(str::is_empty) {
        c["toolName"] = json!(tool_name(str_col(&flow, "name")));
    }
    if let Some(d) = b["description"].as_str() {
        c["description"] = json!(d);
    }
    if c["token"].as_str().is_none_or(str::is_empty) {
        c["token"] = json!(vibeflow_crypto::random_token(32));
    }
    c["enabled"] = json!(true);
    save_config(&s, &id, &c).await
}

/// The configuration and the token are kept.
pub async fn unpublish(State(s): State<AppState>, user: User, Path(id): Path<String>) -> ApiResult {
    let flow = editable(&s, &user, &id).await?;
    let mut c = flow_config(&flow).ok_or_else(|| ApiError::not_found("MCP server not found"))?;
    c["enabled"] = json!(false);
    save_config(&s, &id, &c).await
}

pub async fn new_token(State(s): State<AppState>, user: User, Path(id): Path<String>) -> ApiResult {
    let flow = editable(&s, &user, &id).await?;
    let mut c = flow_config(&flow).ok_or_else(|| ApiError::not_found("MCP server not found"))?;
    c["token"] = json!(vibeflow_crypto::random_token(32));
    save_config(&s, &id, &c).await
}

/// `My Flow (v2)` → `my_flow_v2`
fn tool_name(flow: &str) -> String {
    let mut out = String::new();
    for c in flow.to_lowercase().chars() {
        if c.is_ascii_alphanumeric() || c == '-' {
            out.push(c);
        } else if !out.ends_with('_') {
            out.push('_');
        }
    }
    out.truncate(64);
    let out = out.trim_matches('_');
    if out.is_empty() { "flow" } else { out }.to_string()
}

/// Arguments of the tool: the question, or the fields of the form of the Start node.
fn input_schema(flow: &Row) -> Value {
    let question = json!({"type": "object", "properties": {"question": {"type": "string", "description": "Question or message sent to the agentflow"}}, "required": ["question"]});
    let Ok(data) = serde_json::from_str::<FlowData>(str_col(flow, "flowData")) else {
        return question;
    };
    let Some(start) = data.start_node() else {
        return question;
    };
    let inputs = &start.data.inputs;
    if inputs.get("startInputType").and_then(Value::as_str) != Some("formInput") {
        return question;
    }
    let mut props = Map::new();
    for f in inputs
        .get("formInputTypes")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let Some(name) = f["name"].as_str().filter(|n| !n.is_empty()) else {
            continue;
        };
        let mut p = match f["type"].as_str().unwrap_or("") {
            "number" => json!({"type": "number"}),
            "boolean" => json!({"type": "boolean"}),
            "options" => {
                let options: Vec<&Value> = f["addOptions"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|o| &o["option"])
                    .collect();
                json!({"type": "string", "enum": options})
            }
            _ => json!({"type": "string"}),
        };
        p["description"] = f["label"].clone();
        props.insert(name.into(), p);
    }
    json!({"type": "object", "properties": {"form": {"type": "object", "properties": props}}, "required": ["form"]})
}

fn rpc_error(status: u16, id: &Value, code: i64, message: &str) -> Response {
    let body = json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}});
    (
        StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_REQUEST),
        Json(body),
    )
        .into_response()
}

/// Browsers are refused unless `MCP_CORS_ORIGINS` names them.
fn origin_allowed(h: &HeaderMap) -> bool {
    let Some(origin) = h.get(header::ORIGIN).and_then(|v| v.to_str().ok()) else {
        return true;
    };
    std::env::var("MCP_CORS_ORIGINS").is_ok_and(|l| {
        l.split(',')
            .map(str::trim)
            .any(|o| o == "*" || o.eq_ignore_ascii_case(origin))
    })
}

/// `POST /mcp/:id`: stateless Streamable HTTP server with one tool, the agentflow.
pub async fn endpoint(
    State(s): State<AppState>,
    Path(id): Path<String>,
    h: HeaderMap,
    caller: Caller,
    body: Bytes,
) -> ApiResult<Response> {
    let none = Value::Null;
    if !origin_allowed(&h) {
        return Ok(rpc_error(403, &none, -32001, "Origin not allowed"));
    }
    let Some(token) = bearer(&h) else {
        return Ok(rpc_error(
            401,
            &none,
            -32001,
            "Unauthorized: missing or invalid Authorization header. Use Bearer <token>.",
        ));
    };
    let flow = s.db.get(&schema::CHAT_FLOW, &id).await?;
    let Some((flow, cfg)) = flow.and_then(|f| {
        let c = flow_config(&f).filter(|c| c["enabled"] == true)?;
        Some((f, c))
    }) else {
        return Ok(rpc_error(404, &none, -32001, "MCP server not found"));
    };
    if let Some(r) = refused(&s, &flow, &caller).await {
        return Ok(r);
    }
    let expected = cfg["token"].as_str().unwrap_or("");
    if expected.is_empty() || !bool::from(expected.as_bytes().ct_eq(token.as_bytes())) {
        return Ok(rpc_error(401, &none, -32001, "Invalid token"));
    }
    if body.len() > 1024 * 1024 {
        return Ok(rpc_error(413, &none, -32600, "Request larger than 1 MB"));
    }
    let Ok(msg) = serde_json::from_slice::<Value>(&body) else {
        return Ok(rpc_error(400, &none, -32700, "Parse error"));
    };
    let rpc = msg["id"].clone();
    if rpc.is_null() {
        // Notification.
        return Ok(StatusCode::ACCEPTED.into_response());
    }
    let name = cfg["toolName"].as_str().unwrap_or("flow").to_string();
    let result = match msg["method"].as_str().unwrap_or("") {
        "initialize" => {
            let asked = msg["params"]["protocolVersion"].as_str().unwrap_or("");
            let version = VERSIONS
                .iter()
                .find(|v| **v == asked)
                .unwrap_or(&VERSIONS[0]);
            json!({
                "protocolVersion": version,
                "capabilities": {"tools": {}},
                "serverInfo": {"name": format!("vibeflow-{name}"), "version": env!("CARGO_PKG_VERSION")},
            })
        }
        "ping" => json!({}),
        "tools/list" => {
            let description = cfg["description"]
                .as_str()
                .filter(|d| !d.trim().is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| format!("Execute the \"{}\" flow", str_col(&flow, "name")));
            json!({"tools": [{"name": name, "description": description, "inputSchema": input_schema(&flow)}]})
        }
        "tools/call" if msg["params"]["name"].as_str() != Some(name.as_str()) => {
            return Ok(rpc_error(200, &rpc, -32602, "Unknown tool"));
        }
        "tools/call" => call_flow(&s, &id, &msg["params"]["arguments"]).await,
        _ => return Ok(rpc_error(200, &rpc, -32601, "Method not found")),
    };
    Ok(Json(json!({"jsonrpc": "2.0", "id": rpc, "result": result})).into_response())
}

async fn call_flow(s: &AppState, id: &str, args: &Value) -> Value {
    let mut p = Prediction::new(id);
    p.chat_type = "MCP".into();
    p.form = args["form"].as_object().cloned().filter(|f| !f.is_empty());
    if p.form.is_none() {
        p.question = Some(args["question"].as_str().unwrap_or("").into());
    }
    let state = s.clone();
    // Spawned: a client that disconnects does not leave the execution unfinished.
    let r = tokio::spawn(async move { run_prediction(&state, p).await }).await;
    let (text, error) = match r {
        Ok(Ok(v)) => (
            v["text"]
                .as_str()
                .map_or_else(|| v.to_string(), str::to_string),
            false,
        ),
        Ok(Err(e)) => (e.message, true),
        Err(e) => (e.to_string(), true),
    };
    json!({"content": [{"type": "text", "text": text}], "isError": error})
}

/// `GET` and `DELETE`: this server keeps no session.
pub async fn endpoint_other() -> Response {
    rpc_error(405, &Value::Null, -32000, "Method not allowed.")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_credential_chooses_the_slack_server() {
        assert!(matches!(
            slack_server(obj([("botToken", json!("xoxb"))])),
            Ok(Server::Inside(_))
        ));
        let Ok(Server::Outside(_, ServerConfig::Http { url, headers })) =
            slack_server(obj([("access_token", json!("xoxp"))]))
        else {
            panic!("the server of Slack is expected");
        };
        assert_eq!(url, "https://mcp.slack.com/mcp");
        assert_eq!(headers["Authorization"], "Bearer xoxp");
        let e = slack_server(obj([("clientId", json!("c"))])).err().unwrap();
        assert!(e.to_string().contains("no token"), "{e}");
    }

    #[test]
    fn names_and_masks() {
        assert_eq!(tool_name("My Flow (v2)"), "my_flow_v2");
        assert_eq!(tool_name("été"), "t");
        assert_eq!(tool_name("!!"), "flow");
        assert!(check_tool_name("a b").is_err() && check_tool_name("").is_err());
        assert_eq!(
            mask_url("https://x.io/s3cret/mcp"),
            format!("https://x.io/{MASK}")
        );
        assert_eq!(
            mask_url("https://x.io/?key=1"),
            format!("https://x.io/{MASK}")
        );
        assert_eq!(mask_url("https://x.io"), "https://x.io");
    }

    #[test]
    fn native_servers_are_commands() {
        let c = json!({"headless": true, "browser": "firefox"});
        let v = native_config(
            "playwrightMCP",
            c.as_object().expect("object"),
            FsPath::new("."),
        );
        let Ok(ServerConfig::Stdio { command, args, .. }) =
            ServerConfig::parse(&v.unwrap_or_default())
        else {
            panic!("not a command")
        };
        assert_eq!(command, "npx");
        assert!(args.contains(&"--headless".into()) && args.ends_with(&["firefox".into()]));
    }

    #[test]
    fn actions_as_list_or_text() {
        let c = |v: Value| obj([("mcpActions", v)]);
        assert_eq!(actions(&c(json!(["a", "b"]))), ["a", "b"]);
        assert_eq!(actions(&c(json!("[\"a\"]"))), ["a"]);
        assert!(actions(&c(json!(""))).is_empty());
    }
}
