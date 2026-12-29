//! Composio: the actions of the applications connected to a Composio account.
//!
//! The service knows the applications, keeps their authorizations and runs their actions (API v3.1:
//! `/toolkits`, `/connected_accounts`, `/tools`, `/tools/execute`). One function is given to the agent
//! per action chosen on the node, with the arguments that the service describes.

use crate::gmail::names;
use crate::{ToolEnv, truncate};
use async_trait::async_trait;
use reqwest::{Client, Method, Url};
use serde_json::{Map, Value, json};
use std::sync::Arc;
use std::time::Duration;
use vibeflow_node_api::NodeError;
use vibeflow_node_api::runtime::{Tool, ToolCallContext};

pub const COMPOSIO: &str = "composio";
pub const COMPOSIO_API: &str = "https://backend.composio.dev";

/// Value of the account field for an application without authentication.
const NO_ACCOUNT: &str = "No connection needed";
const PAGE: &str = "1000";
const MAX_PAGES: usize = 10;
/// Actions asked at once: their names are in the address.
const CHUNK: usize = 50;

/// A choice of a list: label, value, description.
pub type Choice = (String, String, String);

struct Api {
    http: Client,
    base: Url,
    key: String,
}

fn text<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or("").trim()
}

fn setting(config: &Map<String, Value>, k: &str) -> String {
    let v = config.get(k).and_then(Value::as_str).unwrap_or("");
    v.trim().to_string()
}

impl Api {
    fn new(secret: &Map<String, Value>, env: &ToolEnv) -> Result<Self, String> {
        let key = setting(secret, "composioApi");
        if key.is_empty() {
            return Err("connect a Composio credential with an API key".into());
        }
        let http = Client::builder()
            .timeout(Duration::from_secs(120))
            .connect_timeout(Duration::from_secs(20))
            // The key is never sent to another address.
            .redirect(reqwest::redirect::Policy::none())
            .user_agent(concat!("VibeFlow/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(|e| e.to_string())?;
        let base = Url::parse(env.composio_api.trim_end_matches('/'))
            .map_err(|_| "the address of the service is not valid")?;
        Ok(Self { http, base, key })
    }

    /// `path` is made of separate parts: an identifier cannot lead to another address.
    async fn send(
        &self,
        method: Method,
        path: &[&str],
        query: &[(&str, &str)],
        body: Option<&Value>,
    ) -> Result<Value, String> {
        if path.iter().any(|p| matches!(*p, "" | "." | "..")) {
            return Err("an identifier is not valid".into());
        }
        let mut url = self.base.clone();
        url.path_segments_mut()
            .map_err(|()| "the address of the service is not valid")?
            .pop_if_empty()
            .extend(["api", "v3.1"])
            .extend(path);
        let mut req = self
            .http
            .request(method, url)
            .header("x-api-key", &self.key);
        if !query.is_empty() {
            req = req.query(query);
        }
        if let Some(b) = body {
            req = req.json(b);
        }
        let unreachable =
            |e: reqwest::Error| format!("Composio cannot be reached: {}", e.without_url());
        let r = req.send().await.map_err(unreachable)?;
        let status = r.status();
        let data = r.bytes().await.map_err(unreachable)?;
        let v: Value = serde_json::from_slice(&data).unwrap_or_default();
        if status.is_success() {
            return if v.is_object() {
                Ok(v)
            } else {
                Err("Composio gave an answer that cannot be read".into())
            };
        }
        let e = &v["error"];
        let reason = [
            e.as_str().unwrap_or(""),
            text(e, "message"),
            text(e, "suggested_fix"),
        ];
        let reason: Vec<&str> = reason.into_iter().filter(|r| !r.is_empty()).collect();
        let reason = truncate(reason.join(" ").replace(&self.key, "***"), 500);
        Err(match status.as_u16() {
            401 => format!("Composio refuses the API key. {reason}"),
            429 => format!("Composio refuses for now: too many requests. {reason}"),
            s => format!("Composio answered {s}. {reason}"),
        })
    }

    /// Reads a list, page by page.
    async fn list(&self, path: &str, query: &[(&str, &str)]) -> Result<Vec<Value>, String> {
        let (mut rows, mut cursor) = (vec![], String::new());
        for _ in 0..MAX_PAGES {
            let mut q = query.to_vec();
            if !cursor.is_empty() {
                q.push(("cursor", &cursor));
            }
            let v = self.send(Method::GET, &[path], &q, None).await?;
            rows.extend(v["items"].as_array().into_iter().flatten().cloned());
            cursor = text(&v, "next_cursor").to_string();
            if cursor.is_empty() {
                break;
            }
        }
        Ok(rows)
    }
}

/// Lists of the form: `listApps`, `listConnections` and `listActions`.
pub async fn composio_choices(
    method: &str,
    config: &Map<String, Value>,
    secret: &Map<String, Value>,
    env: &ToolEnv,
) -> Result<Vec<Choice>, String> {
    let api = Api::new(secret, env)?;
    if method == "listApps" {
        let mut apps = api.list("toolkits", &[("limit", PAGE)]).await?;
        apps.sort_by_key(|a| text(a, "name").to_lowercase());
        return Ok(apps
            .iter()
            .filter(|a| !text(a, "slug").is_empty())
            .map(|a| {
                let about = text(&a["meta"], "description");
                (text(a, "name").into(), text(a, "slug").into(), about.into())
            })
            .collect());
    }
    let app = setting(config, "appName").to_lowercase();
    if app.is_empty() {
        return Err("choose an app first".into());
    }
    if method == "listConnections" {
        let query = [
            ("toolkit_slugs", app.as_str()),
            ("statuses", "ACTIVE"),
            ("limit", PAGE),
        ];
        // The rest of an account holds its tokens: it stays here.
        let all: Vec<Choice> = api
            .list("connected_accounts", &query)
            .await?
            .iter()
            .filter(|a| usable(a, &app).is_ok())
            .map(|a| {
                let label = ["alias", "user_id", "word_id", "id"]
                    .iter()
                    .map(|k| text(a, k))
                    .find(|l| !l.is_empty())
                    .unwrap_or("");
                let day: String = text(a, "created_at").chars().take(10).collect();
                (
                    label.into(),
                    text(a, "id").into(),
                    format!("Created: {day}"),
                )
            })
            .collect();
        if !all.is_empty() {
            return Ok(all);
        }
        let query = [("toolkit_slug", app.as_str()), ("limit", "1")];
        let one = api.send(Method::GET, &["tools"], &query, None).await?;
        return if one["items"][0]["no_auth"] == true {
            let about = "This app works without authentication".into();
            Ok(vec![(NO_ACCOUNT.into(), NO_ACCOUNT.into(), about)])
        } else {
            Err(format!(
                "no active connection for {app}: connect the app in the Composio dashboard, then open this list again"
            ))
        };
    }
    let query = [("toolkit_slug", app.as_str()), ("limit", PAGE)];
    let mut actions = api.list("tools", &query).await?;
    actions.sort_by(|a, b| text(a, "slug").cmp(text(b, "slug")));
    Ok(actions
        .iter()
        .filter(|a| !text(a, "slug").is_empty())
        .map(|a| {
            let slug = text(a, "slug");
            (slug.into(), slug.into(), text(a, "description").into())
        })
        .collect())
}

/// Whether an account can be used for an application.
fn usable(account: &Value, app: &str) -> Result<(), String> {
    let of = text(&account["toolkit"], "slug");
    if !of.eq_ignore_ascii_case(app) {
        return Err(format!(
            "the connected account belongs to {of}, not to {app}"
        ));
    }
    let status = text(account, "status");
    if status != "ACTIVE" || account["is_disabled"] == true {
        return Err(format!(
            "the connected account is no longer active ({status}): choose another one, or connect {app} again in the Composio dashboard"
        ));
    }
    Ok(())
}

/// One tool per chosen action.
pub async fn composio_tools(
    config: &Map<String, Value>,
    secret: &Map<String, Value>,
    env: &ToolEnv,
) -> Result<Vec<Arc<dyn Tool>>, NodeError> {
    tools(config, secret, env)
        .await
        .map_err(|m| NodeError::Message(format!("Composio: {m}")))
}

async fn tools(
    config: &Map<String, Value>,
    secret: &Map<String, Value>,
    env: &ToolEnv,
) -> Result<Vec<Arc<dyn Tool>>, String> {
    let api = Arc::new(Api::new(secret, env)?);
    let app = setting(config, "appName").to_lowercase();
    if app.is_empty() {
        return Err("choose an app".into());
    }
    let mut chosen = names(config.get("actions"));
    chosen.iter_mut().for_each(|c| c.make_ascii_uppercase());
    chosen.sort();
    chosen.dedup();
    if chosen.is_empty() {
        return Err("choose at least one action".into());
    }
    let mut found = vec![];
    for part in chosen.chunks(CHUNK) {
        let slugs = part.join(",");
        let query = [("tool_slugs", slugs.as_str()), ("limit", PAGE)];
        found.extend(api.list("tools", &query).await?);
    }
    let mut actions = vec![];
    for slug in &chosen {
        let a = found
            .iter()
            .find(|a| text(a, "slug").eq_ignore_ascii_case(slug))
            .ok_or_else(|| format!("the action {slug} does not exist: load the actions again"))?;
        let of = text(&a["toolkit"], "slug");
        if !of.eq_ignore_ascii_case(&app) {
            return Err(format!(
                "the action {slug} belongs to {of}, not to {app}: remove it, or choose this app"
            ));
        }
        actions.push(a);
    }
    let id = setting(config, "connectedAccountId");
    let mut account = Map::new();
    if actions.iter().any(|a| a["no_auth"] != true) {
        if id.is_empty() || id == NO_ACCOUNT {
            return Err(format!("choose a connected account for {app}"));
        }
        let a = api
            .send(Method::GET, &["connected_accounts", &id], &[], None)
            .await
            .map_err(|e| format!("{e} Choose the connected account again."))?;
        usable(&a, &app)?;
        account.insert("connected_account_id".into(), json!(id));
        if !text(&a, "user_id").is_empty() {
            account.insert("user_id".into(), json!(text(&a, "user_id")));
        }
    }
    Ok(actions
        .into_iter()
        .map(|a| {
            let mut body = account.clone();
            // The arguments are those of this version.
            if !text(a, "version").is_empty() {
                body.insert("version".into(), json!(text(a, "version")));
            }
            let mut schema = a["input_parameters"].clone();
            if !schema["properties"].is_object() {
                schema = json!({"type": "object", "properties": {}});
            }
            schema["type"] = json!("object");
            Arc::new(ComposioTool {
                api: api.clone(),
                slug: text(a, "slug").into(),
                description: text(a, "description").into(),
                schema,
                body,
                max: env.max_output,
            }) as Arc<dyn Tool>
        })
        .collect())
}

struct ComposioTool {
    api: Arc<Api>,
    slug: String,
    description: String,
    schema: Value,
    /// Account and version, sent with the arguments.
    body: Map<String, Value>,
    max: usize,
}

#[async_trait]
impl Tool for ComposioTool {
    fn name(&self) -> String {
        self.slug.clone()
    }

    fn description(&self) -> String {
        self.description.clone()
    }

    fn schema(&self) -> Value {
        self.schema.clone()
    }

    async fn call(&self, args: Value, ctx: &ToolCallContext) -> Result<String, NodeError> {
        let error = |m: String| {
            let m = m.replace(&self.api.key, "***");
            NodeError::Message(format!("{}: {m}", self.slug))
        };
        let mut body = self.body.clone();
        let args = if args.is_object() { args } else { json!({}) };
        body.insert("arguments".into(), args);
        let body = Value::Object(body);
        let path = ["tools", "execute", &self.slug];
        let r = tokio::select! {
            _ = ctx.cancel.cancelled() => return Err(NodeError::Aborted),
            r = self.api.send(Method::POST, &path, &[], Some(&body)) => r.map_err(error)?,
        };
        if r["successful"] != true {
            let why = match &r["error"] {
                Value::String(s) if !s.trim().is_empty() => s.clone(),
                Value::Null | Value::String(_) => "the action failed".into(),
                e => e.to_string(),
            };
            return Err(error(truncate(why, 2000)));
        }
        Ok(truncate(r["data"].to_string(), self.max))
    }
}

#[cfg(test)]
#[path = "composio_tests.rs"]
mod tests;
