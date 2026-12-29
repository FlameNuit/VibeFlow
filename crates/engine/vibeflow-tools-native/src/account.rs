//! What the tools of a connected account share (Outlook, Teams, Google Calendar, Drive, Docs and
//! Sheets, Jira, Stripe): one tool per action chosen on the node, and the requests to the service.
//!
//! A value set on the node always wins and is hidden from the model. The access token is only sent
//! to the configured address of the service and never appears in an answer nor in an error.

use crate::gmail::{is_html, names};
use crate::{ToolEnv, arg_str, arg_u64, truncate};
use base64::Engine;
use reqwest::{Certificate, Method, Url};
use serde_json::{Map, Value, json};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::OnceCell;
use vibeflow_node_api::NodeError;
use vibeflow_node_api::runtime::{Tool, ToolCallContext};

pub const GRAPH_API: &str = "https://graph.microsoft.com/v1.0";

/// Name, JSON type, description, required.
pub(crate) type Arg = (&'static str, &'static str, &'static str, bool);

pub(crate) struct Action {
    /// Action of the node.
    pub action: &'static str,
    /// Name given to the model.
    pub function: &'static str,
    pub description: &'static str,
    pub args: &'static [Arg],
}

/// Type, input that holds its actions, actions.
type Kind = (&'static str, &'static str, &'static [Action]);

/// Switches that are on when the node says nothing: off is then a choice.
const ON_BY_DEFAULT: &[&str] = &["singleEvents", "sendNotificationEmail"];

pub(crate) struct Service {
    pub node: &'static str,
    pub label: &'static str,
    /// Who answers, for the errors.
    pub host: &'static str,
    /// Address of the API, without a final slash. The host of Jira is a value of the node.
    pub base: fn(&ToolEnv, &Map<String, Value>) -> String,
    /// Input of the node that holds the type; empty when the node shows all its lists of actions.
    pub type_input: &'static str,
    pub kinds: &'static [Kind],
    /// Input of the node that fixes an argument of an action.
    pub input: fn(&str, &str) -> String,
}

pub(crate) fn tools(
    service: &'static Service,
    config: &Map<String, Value>,
    secret: &Map<String, Value>,
    env: &ToolEnv,
) -> Result<Vec<Arc<dyn Tool>>, NodeError> {
    let kind = config
        .get(service.type_input)
        .and_then(Value::as_str)
        .unwrap_or("");
    let error = |m: String| NodeError::Message(format!("{}: {m}", service.label));
    let shown: Vec<&Kind> = service
        .kinds
        .iter()
        .filter(|k| service.type_input.is_empty() || k.0 == kind)
        .collect();
    if shown.is_empty() {
        let kinds: Vec<&str> = service.kinds.iter().map(|k| k.0).collect();
        return Err(error(format!("choose a type ({})", kinds.join(", "))));
    }
    let base = (service.base)(env, config);
    let valid = Url::parse(&base)
        .is_ok_and(|u| matches!(u.scheme(), "http" | "https") && u.host_str().is_some());
    if !valid {
        let m = "the host must be an address, such as https://example.atlassian.net";
        return Err(error(m.into()));
    }
    let certificates = certificates(config).map_err(error)?;
    let mut tools: Vec<Arc<dyn Tool>> = vec![];
    for (_, input, all) in shown {
        let chosen = names(config.get(*input));
        for a in all.iter().filter(|a| chosen.iter().any(|c| c == a.action)) {
            let mut t = AccountTool::new(service, a, config, secret, env);
            t.certificates = certificates.clone();
            tools.push(Arc::new(t));
        }
    }
    if tools.is_empty() {
        return Err(error("choose at least one action".into()));
    }
    Ok(tools)
}

/// Every tool of a node, to show their schemas.
pub(crate) fn catalog(service: &'static Service, env: &ToolEnv) -> Vec<Arc<dyn Tool>> {
    let none = Map::new();
    service
        .kinds
        .iter()
        .flat_map(|k| k.2)
        .map(|a| Arc::new(AccountTool::new(service, a, &none, &none, env)) as Arc<dyn Tool>)
        .collect()
}

/// Certificates of a private authority, chosen as a file on the node (PEM or DER).
fn certificates(config: &Map<String, Value>) -> Result<Vec<Certificate>, String> {
    let on = config
        .get("enableSSL")
        .is_some_and(|v| v == true || v == "true");
    let file = config.get("caFile").and_then(Value::as_str).unwrap_or("");
    if !on || file.trim().is_empty() {
        return Ok(vec![]);
    }
    if file.starts_with("FILE-STORAGE::") {
        return Err("the SSL certificate is not in this file: choose it again".into());
    }
    // A list of `data:<type>;base64,<content>,filename:<name>`.
    let files: Vec<String> = serde_json::from_str(file).unwrap_or_else(|_| vec![file.to_string()]);
    let mut all = vec![];
    for f in &files {
        let content = f
            .split_once("base64,")
            .map(|(_, d)| d.split(',').next().unwrap_or(""))
            .and_then(|d| base64::engine::general_purpose::STANDARD.decode(d).ok())
            .unwrap_or_default();
        let found = match Certificate::from_pem_bundle(&content) {
            Ok(l) if !l.is_empty() => l,
            _ => Certificate::from_der(&content).into_iter().collect(),
        };
        // A text that is not a certificate is only refused by the client.
        let ok = !content.is_empty()
            && !found.is_empty()
            && found
                .iter()
                .cloned()
                .fold(reqwest::Client::builder(), |b, c| b.add_root_certificate(c))
                .build()
                .is_ok();
        if !ok {
            return Err("the SSL certificate is not valid (PEM or DER)".into());
        }
        all.extend(found);
    }
    Ok(all)
}

pub(crate) struct AccountTool {
    service: &'static Service,
    pub action: &'static Action,
    /// Values set on the node.
    fixed: Map<String, Value>,
    token: String,
    /// Sent with the token by the services that want both.
    user: String,
    certificates: Vec<Certificate>,
    /// Jira: hosted by Atlassian, or on a server of the organization.
    pub cloud: OnceCell<bool>,
    pub base: String,
    max: usize,
}

impl AccountTool {
    fn new(
        service: &'static Service,
        action: &'static Action,
        config: &Map<String, Value>,
        secret: &Map<String, Value>,
        env: &ToolEnv,
    ) -> Self {
        let mut fixed = Map::new();
        for (arg, kind, ..) in action.args {
            let value = config
                .get(&(service.input)(action.action, arg))
                .filter(|v| match v {
                    Value::Null => false,
                    // A switch that is off lets the model choose, except when it is on by default.
                    Value::Bool(b) => *b || ON_BY_DEFAULT.contains(arg),
                    Value::String(s) => {
                        let off = *kind == "boolean" && s == "false";
                        !s.trim().is_empty() && (!off || ON_BY_DEFAULT.contains(arg))
                    }
                    _ => true,
                });
            if let Some(v) = value {
                fixed.insert((*arg).into(), v.clone());
            }
        }
        let given = |k: &str| {
            let v = secret.get(k).and_then(Value::as_str).unwrap_or("");
            v.trim().to_string()
        };
        let bearer = ["access_token", "bearerToken", "stripeApiToken"]
            .iter()
            .map(|k| given(k))
            .find(|t| !t.is_empty());
        let (user, token) = match bearer {
            Some(t) => (String::new(), t),
            None if given("username").is_empty() => Default::default(),
            None => (given("username"), given("accessToken")),
        };
        Self {
            service,
            action,
            fixed,
            token,
            user,
            certificates: vec![],
            cloud: OnceCell::new(),
            base: (service.base)(env, config),
            max: env.max_output,
        }
    }

    /// The credential holds a key, not an authorization given in the browser.
    fn has_key(&self) -> bool {
        matches!(self.service.node, crate::JIRA | crate::STRIPE)
    }

    pub fn error(&self, m: impl std::fmt::Display) -> NodeError {
        NodeError::Message(format!("{}: {m}", self.action.function))
    }

    /// Address of a resource. Every part is encoded: an identifier cannot lead to another one.
    pub fn url(&self, path: &[&str], query: &[(&str, String)]) -> Result<Url, NodeError> {
        self.url_at(&self.base, path, query)
    }

    pub fn url_at(
        &self,
        base: &str,
        path: &[&str],
        query: &[(&str, String)],
    ) -> Result<Url, NodeError> {
        if let Some(p) = path
            .iter()
            .find(|p| matches!(**p, "" | "." | "..") || p.contains(char::is_control))
        {
            return Err(self.error(format!("'{p}' is not an identifier")));
        }
        let mut url = Url::parse(base).map_err(|e| self.error(e))?;
        url.path_segments_mut()
            .map_err(|()| self.error("the address of the service is not valid"))?
            .pop_if_empty()
            .extend(path);
        if !query.is_empty() {
            url.query_pairs_mut().extend_pairs(query);
            // A space is %20 in these queries; a real plus is already encoded.
            let q = url.query().unwrap_or("").replace('+', "%20");
            url.set_query(Some(&q));
        }
        Ok(url)
    }

    pub async fn request(
        &self,
        method: Method,
        url: Url,
        body: Option<&Value>,
        ctx: &ToolCallContext,
    ) -> Result<Value, NodeError> {
        let body = body.map(|b| ("application/json".to_string(), b.to_string().into_bytes()));
        let data = self.exchange(method, url, body, ctx).await?;
        Ok(serde_json::from_slice(&data).unwrap_or(Value::Null))
    }

    /// Sends a request and gives the bytes of the answer. `body`: its type and its content.
    pub async fn exchange(
        &self,
        method: Method,
        url: Url,
        body: Option<(String, Vec<u8>)>,
        ctx: &ToolCallContext,
    ) -> Result<Vec<u8>, NodeError> {
        let client = self
            .certificates
            .iter()
            .cloned()
            .fold(reqwest::Client::builder(), |b, c| b.add_root_certificate(c))
            .timeout(Duration::from_secs(60))
            // The token is never sent to another address.
            .redirect(reqwest::redirect::Policy::none())
            .user_agent(concat!("VibeFlow/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(|e| self.error(e))?;
        let r = client.request(method.clone(), url);
        let mut r = if self.user.is_empty() {
            r.bearer_auth(&self.token)
        } else {
            r.basic_auth(&self.user, Some(&self.token))
        };
        if self.service.node == crate::STRIPE {
            r = r.header("stripe-version", crate::stripe::VERSION);
        }
        if self.service.node == crate::OUTLOOK || self.service.node == crate::TEAMS {
            r = r.header("prefer", "outlook.body-content-type=\"text\"");
        }
        if let Some((kind, data)) = body {
            r = r.header("content-type", kind).body(data);
        } else if method == Method::POST {
            r = r.header("content-length", "0");
        }
        let host = self.service.host;
        let work = async {
            let r = r.send().await?;
            let wait = r
                .headers()
                .get("retry-after")
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.parse::<u32>().ok());
            Ok::<_, reqwest::Error>((r.status(), wait, r.bytes().await?))
        };
        let (status, wait, data) = tokio::select! {
            _ = ctx.cancel.cancelled() => return Err(NodeError::Aborted),
            r = work => r.map_err(|e| self.error(format!("{host} cannot be reached: {}", cause(&e.without_url()))))?,
        };
        if status.is_success() {
            return Ok(data.to_vec());
        }
        let e = serde_json::from_slice::<Value>(&data).unwrap_or_default();
        let reason: String = reason(&e)
            .replace(&self.token, "***")
            .chars()
            .take(500)
            .collect();
        // Google also answers 403 when there are too many requests.
        let limit = status == 429 || e.to_string().to_lowercase().contains("ratelimitexceeded");
        let hint = match (status.as_u16(), wait) {
            (300..=399, _) => " The service is at another address: check the host.".into(),
            (401, _) if self.has_key() => format!(" Check the {} credential.", self.service.label),
            (403, _) if self.has_key() && !limit => " The key of the credential may not do this: check its rights.".into(),
            (401, _) => format!(" Authenticate the {} credential again.", self.service.label),
            (_, Some(n)) if limit => format!(" Too many requests: try again in {n} seconds."),
            (_, None) if limit => " Too many requests: try again later.".into(),
            (403, _) if self.action.action == "deleteChat" => " Microsoft lets only the administrators of the organization delete a chat, with the scope Chat.ManageDeletion.All.".into(),
            (403, _) => " The account may not do this, or the scope of the credential lacks a permission: add it, then authenticate again.".into(),
            _ => String::new(),
        };
        Err(self.error(format!(
            "{host} answered {}: {reason}{hint}",
            status.as_u16()
        )))
    }

    pub async fn send(
        &self,
        method: Method,
        path: &[&str],
        body: Option<Value>,
        ctx: &ToolCallContext,
    ) -> Result<Value, NodeError> {
        let url = self.url(path, &[])?;
        self.request(method, url, body.as_ref(), ctx).await
    }

    pub async fn get(
        &self,
        path: &[&str],
        query: &[(&str, String)],
        ctx: &ToolCallContext,
    ) -> Result<Value, NodeError> {
        let url = self.url(path, query)?;
        self.request(Method::GET, url, None, ctx).await
    }

    /// Reads a list of Google page by page, `max` items at most. `field` holds the items. The
    /// second value says that there are more items.
    pub async fn google_list(
        &self,
        path: &[&str],
        query: Vec<(&str, String)>,
        field: &str,
        max: usize,
        ctx: &ToolCallContext,
    ) -> Result<(Vec<Value>, bool), NodeError> {
        let (mut rows, mut token) = (vec![], String::new());
        for _ in 0..100 {
            let mut q = query.clone();
            if !token.is_empty() {
                q.push(("pageToken", token));
            }
            let v = self.get(path, &q, ctx).await?;
            rows.extend(v[field].as_array().into_iter().flatten().cloned());
            token = v["nextPageToken"].as_str().unwrap_or("").to_string();
            if rows.len() >= max || token.is_empty() {
                let more = rows.len() > max || !token.is_empty();
                rows.truncate(max);
                return Ok((rows, more));
            }
        }
        Ok((rows, true))
    }

    /// Reads a list of Graph page by page, `max` items at most. `page` is the largest page of the service,
    /// when it lets us choose. The second value says that there are more items.
    pub async fn list(
        &self,
        path: &[&str],
        mut query: Vec<(&str, String)>,
        max: usize,
        page: Option<usize>,
        ctx: &ToolCallContext,
    ) -> Result<(Vec<Value>, bool), NodeError> {
        if let Some(p) = page {
            query.push(("$top", max.min(p).to_string()));
        }
        let mut url = self.url(path, &query)?;
        let mut rows = vec![];
        for _ in 0..100 {
            let v = self.request(Method::GET, url, None, ctx).await?;
            rows.extend(v["value"].as_array().into_iter().flatten().cloned());
            let next = v["@odata.nextLink"].as_str().unwrap_or("");
            if rows.len() >= max || next.is_empty() {
                let more = rows.len() > max || !next.is_empty();
                rows.truncate(max);
                return Ok((rows, more));
            }
            // The token only goes to the configured address.
            match Url::parse(next) {
                Ok(u) if next.starts_with(&format!("{}/", self.base)) => url = u,
                _ => break,
            }
        }
        Ok((rows, true))
    }

    /// Number of results asked for.
    pub fn max_results(&self, args: &Value) -> usize {
        arg_u64(args, "maxResults").unwrap_or(50).clamp(1, 1000) as usize
    }

    /// Value of an argument that fixes the hours, for the description of the others.
    fn note(&self, name: &str) -> String {
        match self.fixed.get("timeZone").and_then(Value::as_str) {
            Some(tz) if name == "startDateTime" || name == "endDateTime" => {
                format!(". Time zone of the hours: {tz}")
            }
            _ => String::new(),
        }
    }
}

#[async_trait::async_trait]
impl Tool for AccountTool {
    fn name(&self) -> String {
        self.action.function.into()
    }

    fn description(&self) -> String {
        format!("{}. {}", self.service.label, self.action.description)
    }

    fn schema(&self) -> Value {
        let shown = || {
            self.action
                .args
                .iter()
                .filter(|a| !self.fixed.contains_key(a.0))
        };
        let properties: Map<String, Value> = shown()
            .map(|(name, kind, description, _)| {
                let description = format!("{description}{}", self.note(name));
                (
                    (*name).to_string(),
                    json!({"type": kind, "description": description}),
                )
            })
            .collect();
        let required: Vec<&str> = shown().filter(|a| a.3).map(|a| a.0).collect();
        json!({"type": "object", "properties": properties, "required": required})
    }

    async fn call(&self, args: Value, ctx: &ToolCallContext) -> Result<String, NodeError> {
        if self.token.is_empty() {
            let then = if self.has_key() {
                ""
            } else {
                " and authenticate it"
            };
            let label = self.service.label;
            return Err(self.error(format!("connect a {label} credential{then}")));
        }
        let mut all = args.as_object().cloned().unwrap_or_default();
        all.extend(self.fixed.clone());
        let args = Value::Object(all);
        for (name, .., needed) in self.action.args {
            if *needed && arg_str(&args, name).trim().is_empty() {
                return Err(self.error(format!("{name} is required")));
            }
        }
        let v = match self.service.node {
            crate::OUTLOOK => crate::outlook::run(self, &args, ctx).await?,
            crate::TEAMS => crate::teams::run(self, &args, ctx).await?,
            crate::GOOGLE_CALENDAR => crate::google_calendar::run(self, &args, ctx).await?,
            crate::GOOGLE_DRIVE => crate::google_drive::run(self, &args, ctx).await?,
            crate::GOOGLE_DOCS => crate::google_docs::run(self, &args, ctx).await?,
            crate::JIRA => crate::jira::run(self, &args, ctx).await?,
            crate::STRIPE => crate::stripe::run(self, &args, ctx).await?,
            _ => crate::google_sheets::run(self, &args, ctx).await?,
        };
        Ok(truncate(v.to_string(), self.max))
    }
}

/// First cause of a failure, such as a name that is not found or a certificate that is refused.
fn cause(e: &dyn std::error::Error) -> String {
    let mut e = e;
    while let Some(s) = e.source() {
        e = s;
    }
    let m = e.to_string();
    if m.contains("UnknownIssuer") {
        "its certificate comes from an authority that is not known".into()
    } else {
        m
    }
}

/// Why a service refused, in the words it uses.
fn reason(e: &Value) -> String {
    let one = [&e["error"]["message"], &e["error"]["code"], &e["message"]]
        .into_iter()
        .filter_map(Value::as_str)
        .find(|m| !m.trim().is_empty());
    if let Some(m) = one {
        return m.into();
    }
    // Jira: general messages, then one per field.
    let general = e["errorMessages"].as_array().into_iter().flatten();
    let fields = e["errors"].as_object().into_iter().flatten();
    let all: Vec<String> = general
        .filter_map(|m| m.as_str().map(String::from))
        .chain(fields.filter_map(|(k, m)| Some(format!("{k}: {}", m.as_str()?))))
        .collect();
    if all.is_empty() {
        "no explanation".into()
    } else {
        all.join(" ")
    }
}

/// Address of a service of Google: its own, or the one of the settings for all of them.
pub(crate) fn google(env: &ToolEnv, host: &str, path: &str) -> String {
    let host = env.google_api.as_deref().unwrap_or(host);
    format!("{}{path}", host.trim_end_matches('/'))
}

/// Identifier of a document of Google, also found in the address shown by the browser.
pub(crate) fn google_id(t: &AccountTool, args: &Value, name: &str) -> Result<String, NodeError> {
    let given = arg_str(args, name);
    let given = given.trim();
    let id = match Url::parse(given) {
        Ok(u) => {
            let parts: Vec<&str> = u.path().split('/').collect();
            parts
                .windows(2)
                .find(|w| matches!(w[0], "d" | "folders"))
                .map(|w| w[1].to_string())
                .or_else(|| {
                    u.query_pairs()
                        .find(|q| q.0 == "id")
                        .map(|q| q.1.to_string())
                })
                .unwrap_or_default()
        }
        Err(_) => given.to_string(),
    };
    let safe = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
    if id.is_empty() || !id.chars().all(safe) {
        return Err(t.error(format!("{name}: '{given}' is not an identifier of Google")));
    }
    Ok(id)
}

pub(crate) fn capital(s: &str) -> String {
    let mut c = s.chars();
    c.next()
        .map(|f| f.to_uppercase().to_string() + c.as_str())
        .unwrap_or_default()
}

/// Without the empty values.
pub(crate) fn kept(mut v: Value) -> Value {
    if let Some(m) = v.as_object_mut() {
        m.retain(|_, v| !v.is_null() && v != "" && *v != json!([]) && *v != json!({}));
    }
    v
}

/// Content of a message, with the type that keeps its line breaks.
pub(crate) fn content(text: &str) -> Value {
    let kind = if is_html(text) { "html" } else { "text" };
    json!({"contentType": kind, "content": text})
}

/// Text of the body of an answer.
pub(crate) fn body_text(body: &Value) -> String {
    let t = body["content"].as_str().unwrap_or("");
    let html = body["contentType"]
        .as_str()
        .is_some_and(|k| k.eq_ignore_ascii_case("html"));
    if html {
        vibeflow_rag::html_text(t).trim().to_string()
    } else {
        t.trim().to_string()
    }
}
