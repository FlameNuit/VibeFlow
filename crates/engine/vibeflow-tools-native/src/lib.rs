//! Native agent tools (`OUTILS_NATIFS_MCP_SKILLS.md` §3, §5 lot 1).
//!
//! Working directory: the ChatBot project space when present, else the node's `workspaceRoot`
//! configuration, else `NATIVE_TOOLS_DEFAULT_ROOT` (`<data_dir>/workspaces/default`).
//! Write, Edit and Delete stay inside that root (unless `NATIVE_FILE_TOOLS_SCOPE=unrestricted`);
//! Read, Ls, Grep, Bash and Git are not restricted (E5).

mod account;
mod aws;
mod brave;
mod browsing;
mod code_interpreter;
mod composio;
mod files;
mod gmail;
mod google_calendar;
mod google_docs;
mod google_drive;
mod google_sheets;
mod jira;
mod local_server;
mod misc;
mod openapi;
mod outlook;
mod process;
mod serena;
mod servers;
mod slack;
mod stripe;
mod symbols;
mod teams;
mod web;

use serde_json::{Map, Value};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use vibeflow_node_api::NodeError;
use vibeflow_node_api::runtime::{Tool, ToolCallContext};

pub use account::GRAPH_API;
pub use aws::{DYNAMODB, SNS, aws_choices};
pub use brave::BRAVE_API;
pub use browsing::{DEVTOOLS, PLAYWRIGHT, browser_companions};
pub use code_interpreter::{CODE_INTERPRETER, E2B_API};
pub use composio::{COMPOSIO, COMPOSIO_API, composio_choices, composio_tools};
pub use files::{DeleteTool, EditTool, GrepTool, LsTool, ReadTool, WriteTool};
pub use gmail::{GMAIL, GMAIL_API};
pub use google_calendar::GOOGLE_CALENDAR;
pub use google_docs::GOOGLE_DOCS;
pub use google_drive::GOOGLE_DRIVE;
pub use google_sheets::GOOGLE_SHEETS;
pub use jira::JIRA;
pub use misc::{CalculatorTool, CurrentDateTimeTool, RequestTool, evaluate_expression};
pub use openapi::{
    Document as OpenApiDocument, OPENAPI, Toolkit as OpenApiToolkit, chosen_endpoints,
};
pub use outlook::OUTLOOK;
pub use process::{BashTool, GitTool};
pub use serena::SERENA;
pub use servers::{
    BROWSERLESS_MCP, GITHUB_MCP, PIPEDREAM_API, PIPEDREAM_MCP, TERADATA, THINKING, hosted_server,
    server_catalog, server_tools,
};
pub use slack::{SLACK_API, SLACK_TOOLS, slack_tools};
pub use stripe::{STRIPE, STRIPE_API};
pub use teams::TEAMS;
pub use web::{SERVICE_TOOLS, ServiceTool, json_path};

/// Settings shared by the native tools.
#[derive(Debug, Clone)]
pub struct ToolEnv {
    pub default_root: PathBuf,
    pub max_output: usize,
    pub unrestricted_write: bool,
    /// Addresses of the services, without a final slash.
    pub gmail_api: String,
    pub slack_api: String,
    /// Microsoft Graph: Outlook and Teams.
    pub graph_api: String,
    /// Calendar, Drive, Docs and Sheets; `None`: the address of each service.
    pub google_api: Option<String>,
    pub stripe_api: String,
    pub brave_api: String,
    /// One address for DynamoDB and SNS (LocalStack); `None`: those of AWS.
    pub aws_api: Option<String>,
    pub composio_api: String,
    pub e2b_api: String,
    /// One address for every E2B sandbox; `None`: the address of each sandbox.
    pub e2b_sandbox: Option<String>,
    /// Hosted MCP servers.
    pub github_mcp: String,
    pub browserless_mcp: String,
    pub pipedream_mcp: String,
    pub pipedream_api: String,
    /// Integrated browser, shared with the side panel of the ChatBot.
    pub browsers: vibeflow_browser::Hub,
}

impl ToolEnv {
    pub fn new(default_root: PathBuf) -> Self {
        let max_output = std::env::var("NATIVE_TOOLS_MAX_OUTPUT")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(100_000);
        let unrestricted_write =
            std::env::var("NATIVE_FILE_TOOLS_SCOPE").is_ok_and(|v| v == "unrestricted");
        Self {
            default_root,
            max_output,
            unrestricted_write,
            gmail_api: GMAIL_API.into(),
            slack_api: SLACK_API.into(),
            graph_api: GRAPH_API.into(),
            google_api: None,
            stripe_api: STRIPE_API.into(),
            brave_api: BRAVE_API.into(),
            aws_api: None,
            composio_api: COMPOSIO_API.into(),
            e2b_api: E2B_API.into(),
            e2b_sandbox: None,
            github_mcp: GITHUB_MCP.into(),
            browserless_mcp: BROWSERLESS_MCP.into(),
            pipedream_mcp: PIPEDREAM_MCP.into(),
            pipedream_api: PIPEDREAM_API.into(),
            browsers: vibeflow_browser::Hub::default(),
        }
    }
}

/// Native tool node names (category `Tools`) and the function names given to the model.
pub const NATIVE_TOOLS: &[(&str, &str, &str)] = &[
    ("readTool", "read", "Read"),
    ("writeTool", "write", "Write"),
    ("editTool", "edit", "Edit"),
    ("deleteTool", "delete", "Delete"),
    ("lsTool", "ls", "Ls"),
    ("grepTool", "grep", "Grep"),
    ("bashTool", "bash", "Bash"),
    ("gitTool", "git", "Git"),
    ("calculator", "calculator", "Calculator"),
    ("currentDateTime", "current_date_time", "CurrentDateTime"),
    ("requestsGet", "requests_get", "Requests Get"),
    ("requestsPost", "requests_post", "Requests Post"),
    ("requestsPut", "requests_put", "Requests Put"),
    ("requestsDelete", "requests_delete", "Requests Delete"),
];

/// Node of a connected account, Gmail excepted.
fn account(node_name: &str) -> Option<&'static account::Service> {
    Some(match node_name {
        OUTLOOK => &outlook::SERVICE,
        TEAMS => &teams::SERVICE,
        GOOGLE_CALENDAR => &google_calendar::SERVICE,
        GOOGLE_DRIVE => &google_drive::SERVICE,
        GOOGLE_DOCS => &google_docs::SERVICE,
        GOOGLE_SHEETS => &google_sheets::SERVICE,
        JIRA => &jira::SERVICE,
        STRIPE => &stripe::SERVICE,
        _ => return None,
    })
}

/// Tools of a node that gives one function per chosen action (Gmail, Outlook, Google Drive...);
/// `None` for the other nodes.
pub fn action_tools(
    node_name: &str,
    env: &Arc<ToolEnv>,
    config: &Map<String, Value>,
    secret: &Map<String, Value>,
) -> Option<Result<Vec<Arc<dyn Tool>>, NodeError>> {
    if node_name == GMAIL {
        return Some(gmail::gmail_tools(config, secret, env));
    }
    account(node_name).map(|s| account::tools(s, config, secret, env))
}

/// Every function of such a node, to show their schemas.
pub fn action_catalog(node_name: &str, env: &Arc<ToolEnv>) -> Option<Vec<Arc<dyn Tool>>> {
    if node_name == GMAIL {
        return Some(gmail::gmail_catalog(env));
    }
    account(node_name).map(|s| account::catalog(s, env))
}

/// Instantiates a tool node by name with its configuration (`agentSelectedToolConfig`).
pub fn create_tool(
    node_name: &str,
    env: &Arc<ToolEnv>,
    config: &Map<String, Value>,
) -> Option<Arc<dyn Tool>> {
    create_tool_with_secret(node_name, env, config, &Map::new())
}

/// Same as [`create_tool`], with the decrypted data of the credential chosen in the configuration
/// (search services, WolframAlpha).
pub fn create_tool_with_secret(
    node_name: &str,
    env: &Arc<ToolEnv>,
    config: &Map<String, Value>,
    secret: &Map<String, Value>,
) -> Option<Arc<dyn Tool>> {
    if let Some(t) = ServiceTool::new(node_name, config, secret, env.max_output) {
        return Some(Arc::new(match node_name {
            "braveSearchAPI" => t.with_base(&env.brave_api),
            _ => t,
        }));
    }
    if let Some(t) = aws::tool(node_name, env, config, secret) {
        return Some(t);
    }
    if node_name == CODE_INTERPRETER {
        let t = code_interpreter::CodeInterpreter::new(config, secret, env);
        return Some(Arc::new(t));
    }
    let root = config
        .get("workspaceRoot")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from);
    let base = Base {
        env: env.clone(),
        configured_root: root,
    };
    Some(match node_name {
        "readTool" => Arc::new(ReadTool(base)),
        "writeTool" => Arc::new(WriteTool(base)),
        "editTool" => Arc::new(EditTool(base)),
        "deleteTool" => Arc::new(DeleteTool(base)),
        "lsTool" => Arc::new(LsTool(base)),
        "grepTool" => Arc::new(GrepTool(base)),
        "bashTool" => Arc::new(BashTool(base)),
        "gitTool" => Arc::new(GitTool(base)),
        "calculator" => Arc::new(CalculatorTool),
        "currentDateTime" => Arc::new(CurrentDateTimeTool {
            timezone: config
                .get("timezone")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
        }),
        "requestsGet" | "requestsPost" | "requestsPut" | "requestsDelete" => {
            Arc::new(RequestTool::from_config(node_name, config))
        }
        _ => return None,
    })
}

/// Common state: settings and the node-level root.
#[derive(Clone)]
pub struct Base {
    pub env: Arc<ToolEnv>,
    pub configured_root: Option<PathBuf>,
}

impl Base {
    pub fn root(&self, ctx: &ToolCallContext) -> PathBuf {
        let r = ctx
            .project_dir
            .clone()
            .or_else(|| self.configured_root.clone())
            .unwrap_or_else(|| self.env.default_root.clone());
        let _ = std::fs::create_dir_all(&r);
        r
    }

    pub fn resolve(&self, ctx: &ToolCallContext, p: &str) -> PathBuf {
        let p = p.trim();
        let path = Path::new(if p.is_empty() { "." } else { p });
        if path.is_absolute() {
            path.to_path_buf()
        } else {
            self.root(ctx).join(path)
        }
    }

    /// Resolves a path for a write operation and checks that it stays inside the root.
    pub fn resolve_write(&self, ctx: &ToolCallContext, p: &str) -> Result<PathBuf, NodeError> {
        if p.trim().is_empty() {
            // The root itself is never written, moved nor deleted.
            return Err(NodeError::Message("path is required".into()));
        }
        let target = normalize(&self.resolve(ctx, p));
        if self.env.unrestricted_write {
            return Ok(target);
        }
        let root = normalize(&canonical_or_self(&self.root(ctx)));
        let checked = canonical_existing_prefix(&target);
        if !checked.starts_with(&root) {
            return Err(NodeError::Message("Path outside the workspace".into()));
        }
        Ok(target)
    }

    pub fn truncate(&self, s: String) -> String {
        truncate(s, self.env.max_output)
    }
}

pub fn truncate(s: String, max: usize) -> String {
    let n = s.chars().count();
    if n <= max {
        return s;
    }
    let kept: String = s.chars().take(max).collect();
    format!("{kept}\n[truncated: {} more characters]", n - max)
}

/// Lexical normalization (`a/./b/../c` → `a/c`).
pub fn normalize(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    strip_verbatim(out)
}

fn strip_verbatim(p: PathBuf) -> PathBuf {
    let s = p.to_string_lossy();
    if let Some(rest) = s.strip_prefix(r"\\?\") {
        PathBuf::from(rest)
    } else {
        p
    }
}

fn canonical_or_self(p: &Path) -> PathBuf {
    std::fs::canonicalize(p)
        .map(strip_verbatim)
        .unwrap_or_else(|_| p.to_path_buf())
}

/// Canonicalizes the longest existing prefix (follows symlinks) and appends the rest.
fn canonical_existing_prefix(p: &Path) -> PathBuf {
    let mut existing = p.to_path_buf();
    let mut rest = Vec::new();
    while !existing.exists() {
        match existing.file_name() {
            Some(n) => rest.push(n.to_os_string()),
            None => break,
        }
        if !existing.pop() {
            break;
        }
    }
    let mut out = normalize(&canonical_or_self(&existing));
    for r in rest.into_iter().rev() {
        out.push(r);
    }
    out
}

pub(crate) fn arg_str(args: &Value, k: &str) -> String {
    match args.get(k) {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Null) | None => String::new(),
        Some(v) => v.to_string(),
    }
}

pub(crate) fn arg_bool(args: &Value, k: &str, d: bool) -> bool {
    match args.get(k) {
        Some(Value::Bool(b)) => *b,
        Some(Value::String(s)) => s == "true",
        _ => d,
    }
}

pub(crate) fn arg_u64(args: &Value, k: &str) -> Option<u64> {
    match args.get(k) {
        Some(Value::Number(n)) => n.as_u64().or_else(|| n.as_f64().map(|f| f.max(0.0) as u64)),
        Some(Value::String(s)) => s.trim().parse().ok(),
        _ => None,
    }
}

/// `paths` may be an array or a single string.
pub(crate) fn arg_list(args: &Value, k: &str) -> Vec<String> {
    match args.get(k) {
        Some(Value::Array(a)) => a
            .iter()
            .map(|v| {
                v.as_str()
                    .map(str::to_string)
                    .unwrap_or_else(|| v.to_string())
            })
            .collect(),
        Some(Value::String(s)) if !s.is_empty() => vec![s.clone()],
        _ => vec![],
    }
}

#[cfg(test)]
mod google_tests;
#[cfg(test)]
mod graph_tests;
#[cfg(test)]
mod mail_tests;
#[cfg(test)]
mod openapi_tests;
#[cfg(test)]
mod server_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod web_tests;
#[cfg(test)]
mod work_tests;
