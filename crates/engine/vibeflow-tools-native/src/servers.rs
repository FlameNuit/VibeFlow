//! MCP servers that run inside the program (`OUTILS_NATIFS_MCP_SKILLS.md` §2.4): Brave Search,
//! PostgreSQL, Sequential Thinking, Playwright, Chrome DevTools and Serena. Same tools as the original servers, without Node.js.

use crate::browsing::{self, DEVTOOLS, PLAYWRIGHT};
use crate::serena::{self, SERENA};
use crate::{ToolEnv, arg_bool, arg_str, arg_u64, brave, truncate};
use futures::StreamExt;
use serde_json::{Map, Value, json};
use sqlx::postgres::{PgConnectOptions, PgConnection};
use sqlx::{Connection, Executor, Row};
use std::collections::BTreeMap;
use std::str::FromStr;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use vibeflow_node_api::NodeError;
use vibeflow_node_api::runtime::{Tool, ToolCallContext};

pub const BRAVE: &str = "braveSearchMCP";
pub const POSTGRES: &str = "postgreSQLMCP";
pub const THINKING: &str = "sequentialThinkingMCP";

/// Every action of a built-in server; `None` for the other nodes.
pub fn server_catalog(
    node: &str,
    secret: &Map<String, Value>,
    env: &ToolEnv,
) -> Option<Vec<Arc<dyn Tool>>> {
    Some(match node {
        BRAVE => brave::TOOLS
            .iter()
            .map(|t| Arc::new(brave::BraveTool::new(t, secret, env)) as Arc<dyn Tool>)
            .collect(),
        POSTGRES => vec![Arc::new(QueryTool {
            url: secret
                .get("postgresUrl")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .into(),
            max: env.max_output,
        })],
        THINKING => vec![Arc::new(ThinkingTool::default())],
        PLAYWRIGHT | DEVTOOLS => browsing::tools(node, env),
        // This server has no secret: the folder chosen on the node comes in its place.
        SERENA => {
            let project = secret.get("projectPath").and_then(Value::as_str);
            serena::tools(project.unwrap_or(""), env)
        }
        _ => return None,
    })
}

/// An action of a built-in server, named `<server>__<action>` like those of the other servers.
struct Action {
    server: &'static str,
    tool: Arc<dyn Tool>,
}

#[async_trait::async_trait]
impl Tool for Action {
    fn name(&self) -> String {
        format!("{}__{}", self.server, self.tool.name())
    }
    fn description(&self) -> String {
        self.tool.description()
    }
    fn schema(&self) -> Value {
        self.tool.schema()
    }
    async fn call(&self, args: Value, ctx: &ToolCallContext) -> Result<String, NodeError> {
        self.tool.call(args, ctx).await
    }
}

/// Chosen actions of a built-in server.
pub fn server_tools(
    node: &str,
    actions: &[String],
    secret: &Map<String, Value>,
    env: &ToolEnv,
) -> Option<Result<Vec<Arc<dyn Tool>>, NodeError>> {
    let all = server_catalog(node, secret, env)?;
    let server = [BRAVE, POSTGRES, THINKING, PLAYWRIGHT, DEVTOOLS, SERENA]
        .into_iter()
        .find(|n| *n == node)?
        .trim_end_matches("MCP");
    let action = |a: &String| match all.iter().find(|t| &t.name() == a) {
        Some(t) => Ok(Arc::new(Action {
            server,
            tool: t.clone(),
        }) as Arc<dyn Tool>),
        None => Err(NodeError::Message(format!(
            "The MCP server {server} has no action named {a}"
        ))),
    };
    // The programs replaced in version 2.0 had a few more actions, such as the installation of their
    // browser: a flow that chose them still works.
    if [PLAYWRIGHT, DEVTOOLS, SERENA].contains(&node) {
        let known: Vec<_> = actions.iter().filter_map(|a| action(a).ok()).collect();
        if !known.is_empty() {
            return Some(Ok(known));
        }
    }
    Some(actions.iter().map(action).collect())
}

// ------------------------------------------------------------------ PostgreSQL

const QUERY_TIMEOUT_MS: u32 = 60_000;

struct QueryTool {
    url: String,
    max: usize,
}

/// First word of a query, after its comments and parentheses.
fn first_word(sql: &str) -> String {
    let mut s = sql;
    loop {
        s = s.trim_start_matches(|c: char| c.is_whitespace() || c == '(');
        if let Some(r) = s.strip_prefix("--") {
            s = r.split_once('\n').map_or("", |x| x.1);
        } else if let Some(mut r) = s.strip_prefix("/*") {
            // Comments of PostgreSQL may contain others.
            let mut depth = 1;
            while depth > 0 {
                match (r.find("/*"), r.find("*/")) {
                    (Some(a), Some(b)) if a < b => {
                        depth += 1;
                        r = &r[a + 2..];
                    }
                    (_, Some(b)) => {
                        depth -= 1;
                        r = &r[b + 2..];
                    }
                    _ => return String::new(),
                }
            }
            s = r;
        } else {
            break;
        }
    }
    s.chars()
        .take_while(char::is_ascii_alphabetic)
        .collect::<String>()
        .to_lowercase()
}

impl QueryTool {
    fn error(&self, e: sqlx::Error) -> NodeError {
        NodeError::Message(match e {
            sqlx::Error::Database(d) => format!("query: {}", d.message()),
            e => format!("query: the PostgreSQL database cannot be reached: {e}"),
        })
    }

    async fn run(&self, sql: &str) -> Result<String, NodeError> {
        let sql = sql
            .trim()
            .trim_end_matches(|c: char| c == ';' || c.is_whitespace());
        // Only reading statements: in a read-only transaction, COPY could still start a program and
        // DO could call any function.
        let sql = match first_word(sql).as_str() {
            "" => return Err(NodeError::Message("query: sql is required".into())),
            // The database writes each row in JSON, whatever the types of its columns.
            "select" | "with" | "values" | "table" => {
                format!("SELECT row_to_json(vf_row)::text FROM (\n{sql}\n) AS vf_row")
            }
            "show" | "explain" => sql.to_string(),
            w => {
                return Err(NodeError::Message(format!(
                    "query: {} is refused: this tool only reads (SELECT, WITH, VALUES, TABLE, SHOW, EXPLAIN)",
                    w.to_uppercase()
                )));
            }
        };
        // The address holds a password: it is not repeated.
        let options = PgConnectOptions::from_str(&self.url).map_err(|_| {
            NodeError::Message(
                "query: the Postgres URL of the credential is not valid (postgresql://user:password@host:5432/database)".into(),
            )
        })?;
        let options = options.application_name("vibeflow");
        let connect = PgConnection::connect_with(&options);
        let mut db = tokio::time::timeout(Duration::from_secs(15), connect)
            .await
            .map_err(|_| {
                NodeError::Message("query: the PostgreSQL database does not answer in time".into())
            })?
            .map_err(|e| self.error(e))?;
        // Once a first query has run, the transaction can no longer be opened to writing.
        db.execute(
            format!("BEGIN TRANSACTION READ ONLY; SET LOCAL statement_timeout = {QUERY_TIMEOUT_MS}; SELECT 1")
                .as_str(),
        )
        .await
        .map_err(|e| self.error(e))?;
        let mut rows = vec![];
        let mut size = 0;
        let mut cut = false;
        {
            // A prepared query holds a single statement: nothing can follow it to end the transaction.
            let mut found = sqlx::query(&sql).persistent(false).fetch(&mut db);
            while let Some(row) = found.next().await {
                let row = row.map_err(|e| self.error(e))?;
                let text: String = row
                    .try_get_unchecked::<Option<String>, _>(0)
                    .map_err(|e| self.error(e))?
                    .unwrap_or_default();
                size += text.len();
                if size > self.max {
                    cut = true;
                    break;
                }
                rows.push(text);
            }
        }
        if !cut {
            // The connection is dropped without waiting when the end of a long answer is not read.
            let _ = db.close().await;
        }
        let rows: Vec<String> = if sql.starts_with("SELECT row_to_json") {
            rows
        } else {
            rows.iter().map(|r| json!(r).to_string()).collect()
        };
        let mut out = if rows.is_empty() {
            "[]".to_string()
        } else {
            format!("[\n  {}\n]", rows.join(",\n  "))
        };
        if cut {
            out.push_str(&format!(
                "\n[truncated after {} rows: choose fewer columns, or add WHERE or LIMIT]",
                rows.len()
            ));
        }
        Ok(out)
    }
}

#[async_trait::async_trait]
impl Tool for QueryTool {
    fn name(&self) -> String {
        "query".into()
    }
    fn description(&self) -> String {
        "Runs one read-only SQL query on a PostgreSQL database and gives its rows in JSON. The tables and their columns are listed in information_schema.columns".into()
    }
    fn schema(&self) -> Value {
        json!({"type": "object", "properties": {"sql": {"type": "string", "description": "SQL query, a single statement"}}, "required": ["sql"]})
    }
    async fn call(&self, args: Value, ctx: &ToolCallContext) -> Result<String, NodeError> {
        let sql = args
            .as_str()
            .map_or_else(|| arg_str(&args, "sql"), str::to_string);
        tokio::select! {
            _ = ctx.cancel.cancelled() => Err(NodeError::Aborted),
            r = self.run(&sql) => r,
        }
    }
}

// ------------------------------------------------------------------ Sequential Thinking

/// Thoughts kept in memory.
const MAX_THOUGHTS: usize = 1000;

/// Keeps count of the thoughts of one agent, during one run.
#[derive(Default)]
struct ThinkingTool(Mutex<Vec<Option<String>>>);

#[async_trait::async_trait]
impl Tool for ThinkingTool {
    fn name(&self) -> String {
        "sequentialthinking".into()
    }
    fn description(&self) -> String {
        "Helps to solve a difficult problem step by step. Write one thought per call. A thought may continue the reasoning, correct an earlier one, open another branch, or state and check a hypothesis. \
         Start with an estimate of the number of thoughts and change it when needed. Set nextThoughtNeeded to false only when the answer is satisfactory, then give the answer."
            .into()
    }
    fn schema(&self) -> Value {
        let number = |d: &str| json!({"type": "integer", "minimum": 1, "description": d});
        json!({"type": "object", "properties": {
            "thought": {"type": "string", "description": "The current step of the reasoning"},
            "nextThoughtNeeded": {"type": "boolean", "description": "Whether another thought is needed"},
            "thoughtNumber": number("Number of this thought, from 1"),
            "totalThoughts": number("Estimated number of thoughts, which may change"),
            "isRevision": {"type": "boolean", "description": "Whether this thought corrects an earlier one"},
            "revisesThought": number("Number of the corrected thought"),
            "branchFromThought": number("Number of the thought where the branch starts"),
            "branchId": {"type": "string", "description": "Name of the branch"},
            "needsMoreThoughts": {"type": "boolean", "description": "Whether more thoughts than expected are needed"},
        }, "required": ["thought", "nextThoughtNeeded", "thoughtNumber", "totalThoughts"]})
    }
    async fn call(&self, args: Value, _: &ToolCallContext) -> Result<String, NodeError> {
        let fail = |m: &str| NodeError::Message(format!("sequentialthinking: {m}"));
        if arg_str(&args, "thought").trim().is_empty() {
            return Err(fail("thought is required"));
        }
        let number = |k: &str| {
            arg_u64(&args, k)
                .filter(|n| *n > 0)
                .ok_or_else(|| fail(&format!("{k} must be a number from 1")))
        };
        if args["nextThoughtNeeded"].is_null() {
            return Err(fail("nextThoughtNeeded is required"));
        }
        let (n, total) = (number("thoughtNumber")?, number("totalThoughts")?);
        let branch = arg_u64(&args, "branchFromThought")
            .map(|_| arg_str(&args, "branchId"))
            .filter(|b| !b.is_empty());
        let mut history = self.0.lock().unwrap_or_else(|p| p.into_inner());
        if history.len() == MAX_THOUGHTS {
            history.remove(0);
        }
        history.push(branch);
        // Names in the order of their first thought.
        let mut branches: Vec<&String> = vec![];
        for b in history.iter().flatten() {
            if !branches.contains(&b) {
                branches.push(b);
            }
        }
        let out = json!({
            "thoughtNumber": n,
            "totalThoughts": total.max(n),
            "nextThoughtNeeded": arg_bool(&args, "nextThoughtNeeded", false),
            "branches": branches,
            "thoughtHistoryLength": history.len(),
        });
        serde_json::to_string_pretty(&out).map_err(|e| fail(&e.to_string()))
    }
}

/// Address and headers of a hosted server, for [`hosted_server`].
pub type Hosted = (String, BTreeMap<String, String>);

pub const GITHUB: &str = "githubMCP";
pub const BROWSERLESS: &str = "browserlessMCP";
pub const TERADATA: &str = "teradataMCP";
pub const PIPEDREAM: &str = "pipedreamMCP";
pub const GITHUB_MCP: &str = "https://api.githubcopilot.com/mcp/";
pub const BROWSERLESS_MCP: &str = "https://mcp.browserless.io/mcp";
pub const PIPEDREAM_MCP: &str = "https://remote.mcp.pipedream.net/v3";
pub const PIPEDREAM_API: &str = "https://api.pipedream.com";

/// Server of a service, reached with the credential of the node; `None` for the other nodes.
pub async fn hosted_server(
    node: &str,
    config: &Map<String, Value>,
    secret: &Map<String, Value>,
    env: &ToolEnv,
) -> Option<Result<Hosted, NodeError>> {
    let text = |m: &Map<String, Value>, k: &str| {
        m.get(k)
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string()
    };
    let fail = |m: &str| Some(Err(NodeError::Message(m.into())));
    let bearer = |url: String, token: &str| {
        let auth = ("Authorization".to_string(), format!("Bearer {token}"));
        Some(Ok((url, BTreeMap::from([auth]))))
    };
    match node {
        GITHUB => {
            let token = text(secret, "accessToken");
            if token.is_empty() {
                return fail("GitHub: the credential has no access token");
            }
            let company = text(config, "githubEnterpriseUrl");
            if company.is_empty() {
                return bearer(env.github_mcp.clone(), &token);
            }
            // https://octocorp.ghe.com -> https://copilot-api.octocorp.ghe.com/mcp
            match reqwest::Url::parse(&company) {
                Ok(u) if u.scheme() == "https" && u.domain().is_some() => {
                    let host = u.domain().unwrap_or_default();
                    let host = host.strip_prefix("copilot-api.").unwrap_or(host);
                    let port = u.port().map(|p| format!(":{p}")).unwrap_or_default();
                    bearer(format!("https://copilot-api.{host}{port}/mcp"), &token)
                }
                _ => fail("GitHub Enterprise URL must look like https://octocorp.ghe.com"),
            }
        }
        BROWSERLESS => match text(secret, "browserlessApiToken") {
            t if t.is_empty() => fail("Browserless: the credential has no API token"),
            t => bearer(env.browserless_mcp.clone(), &t),
        },
        TERADATA => {
            let url = text(config, "mcpUrl");
            if url.is_empty() {
                return fail("Teradata: the MCP Server URL is empty");
            }
            let token = match text(config, "bearerToken") {
                t if t.is_empty() => text(secret, "token"),
                t => t,
            };
            if !token.is_empty() {
                return bearer(url, &token);
            }
            let (user, password) = (text(secret, "tdUsername"), text(secret, "tdPassword"));
            // The server may also run without authentication.
            let mut headers = BTreeMap::new();
            if !user.is_empty() {
                use base64::Engine;
                let pair =
                    base64::engine::general_purpose::STANDARD.encode(format!("{user}:{password}"));
                headers.insert("Authorization".into(), format!("Basic {pair}"));
            }
            Some(Ok((url, headers)))
        }
        PIPEDREAM => Some(pipedream(config, secret, env).await),
        _ => None,
    }
}

/// Text of a rich field, without its tags.
fn without_tags(s: &str) -> String {
    let mut inside = false;
    s.chars()
        .filter(|c| {
            match c {
                '<' => inside = true,
                '>' if inside => {
                    inside = false;
                    return false;
                }
                _ => {}
            }
            !inside
        })
        .collect::<String>()
        .trim()
        .into()
}

async fn pipedream(
    config: &Map<String, Value>,
    secret: &Map<String, Value>,
    env: &ToolEnv,
) -> Result<Hosted, NodeError> {
    let fail = |m: String| NodeError::Message(format!("Pipedream: {m}"));
    let text = |m: &Map<String, Value>, k: &str| {
        without_tags(m.get(k).and_then(Value::as_str).unwrap_or(""))
    };
    let or = |v: String, default: &str| if v.is_empty() { default.into() } else { v };
    let apps: Vec<String> = text(config, "appSlug")
        .split(',')
        .map(|a| a.trim().to_string())
        .collect();
    let slug = |a: &String| {
        !a.is_empty()
            && a.len() <= 100
            && a.chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
    };
    if !apps.iter().all(slug) {
        return Err(fail(
            "App Slug is required, in lowercase letters, digits, - and _, for example slack".into(),
        ));
    }
    let user = text(config, "externalUserId");
    if user.contains("{{") {
        return Err(fail(format!(
            "the variable of User ID has no value: {user}"
        )));
    }
    let allowed = |c: char| c.is_ascii_alphanumeric() || "._@+-".contains(c);
    if user.is_empty() || user.len() > 250 || !user.chars().all(allowed) {
        return Err(fail(
            "User ID is required, with letters, digits and . _ @ + - only".into(),
        ));
    }
    let field = |k: &str, label: &str| match secret.get(k).and_then(Value::as_str).map(str::trim) {
        Some(v) if !v.is_empty() => Ok(v.to_string()),
        _ => Err(fail(format!("the credential has no {label}"))),
    };
    let project = field("projectId", "Project ID")?;
    let mut ask = json!({
        "grant_type": "client_credentials",
        "client_id": field("clientId", "Client ID")?,
        "client_secret": field("clientSecret", "Client Secret")?,
    });
    if let Ok(scope) = field("oauthScopes", "") {
        ask["scope"] = json!(scope);
    }
    let unreachable = |e: reqwest::Error| fail(format!("cannot be reached: {}", e.without_url()));
    let r = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(unreachable)?
        .post(format!(
            "{}/v1/oauth/token",
            env.pipedream_api.trim_end_matches('/')
        ))
        .json(&ask)
        .send()
        .await
        .map_err(unreachable)?;
    let status = r.status();
    let body: Value = r.json().await.unwrap_or_default();
    let token = match body["access_token"].as_str() {
        Some(t) if status.is_success() => t,
        _ => {
            let why = ["error_description", "error"]
                .iter()
                .find_map(|k| body[*k].as_str())
                .unwrap_or("");
            return Err(fail(format!(
                "the Client ID or the Client Secret is refused ({status}). {}",
                truncate(why.into(), 200)
            )));
        }
    };
    Ok((
        env.pipedream_mcp.clone(),
        [
            ("Authorization", format!("Bearer {token}")),
            ("x-pd-project-id", project),
            (
                "x-pd-environment",
                or(text(config, "environment"), "development"),
            ),
            ("x-pd-external-user-id", user),
            ("x-pd-app-slug", apps.join(",")),
            ("x-pd-tool-mode", or(text(config, "toolMode"), "tools-only")),
        ]
        .map(|(k, v)| (k.to_string(), v))
        .into(),
    ))
}
