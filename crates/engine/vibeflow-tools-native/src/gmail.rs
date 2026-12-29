//! Gmail tools: drafts, messages, labels and threads of the connected Google account.
//!
//! One tool per action chosen on the node. A value set on the node always wins and is hidden from
//! the model: a flow can so fix the recipient or the search. The access token is only sent to the
//! Gmail API and never appears in an answer nor in an error.

use crate::{ToolEnv, arg_str, arg_u64, truncate};
use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE, URL_SAFE_NO_PAD};
use regex::Regex;
use reqwest::Method;
use serde_json::{Map, Value, json};
use std::sync::{Arc, LazyLock};
use std::time::Duration;
use vibeflow_node_api::NodeError;
use vibeflow_node_api::runtime::{Tool, ToolCallContext};

pub const GMAIL: &str = "gmail";
pub const GMAIL_API: &str = "https://gmail.googleapis.com/gmail/v1";
const MAX_RESULTS: u64 = 500;

/// Action of the node, name given to the model, description.
type Action = (&'static str, &'static str, &'static str);

const DRAFTS: &[Action] = &[
    (
        "listDrafts",
        "list_drafts",
        "Lists the drafts of the mailbox. Gives identifiers only: read a draft with get_draft.",
    ),
    ("createDraft", "create_draft", "Creates a draft, not sent"),
    ("getDraft", "get_draft", "Reads a draft"),
    (
        "updateDraft",
        "update_draft",
        "Changes a draft. The fields that are not given keep their value.",
    ),
    ("sendDraft", "send_draft", "Sends an existing draft"),
    (
        "deleteDraft",
        "delete_draft",
        "Deletes a draft for good, without the trash",
    ),
];

const MESSAGES: &[Action] = &[
    (
        "listMessages",
        "list_messages",
        "Lists or searches the messages of the mailbox. Gives identifiers only: read a message with get_message.",
    ),
    ("getMessage", "get_message", "Reads a message"),
    ("sendMessage", "send_message", "Sends an email"),
    (
        "modifyMessage",
        "modify_message",
        "Adds labels to a message or removes them. Removing UNREAD marks it as read, removing INBOX archives it.",
    ),
    (
        "trashMessage",
        "trash_message",
        "Moves a message to the trash",
    ),
    (
        "untrashMessage",
        "untrash_message",
        "Takes a message out of the trash",
    ),
    (
        "deleteMessage",
        "delete_message",
        "Deletes a message for good. This cannot be undone: prefer the trash.",
    ),
];

const LABELS: &[Action] = &[
    (
        "listLabels",
        "list_labels",
        "Lists the labels with their identifiers",
    ),
    ("getLabel", "get_label", "Reads a label and its counters"),
    ("createLabel", "create_label", "Creates a label"),
    (
        "updateLabel",
        "update_label",
        "Changes the name or the colour of a label",
    ),
    (
        "deleteLabel",
        "delete_label",
        "Deletes a label and removes it from all the messages",
    ),
];

const THREADS: &[Action] = &[
    (
        "listThreads",
        "list_threads",
        "Lists or searches the conversations of the mailbox. Read one with get_thread.",
    ),
    (
        "getThread",
        "get_thread",
        "Reads all the messages of a conversation",
    ),
    (
        "modifyThread",
        "modify_thread",
        "Adds labels to a conversation or removes them",
    ),
    (
        "trashThread",
        "trash_thread",
        "Moves a conversation to the trash",
    ),
    (
        "untrashThread",
        "untrash_thread",
        "Takes a conversation out of the trash",
    ),
    (
        "deleteThread",
        "delete_thread",
        "Deletes a conversation for good. This cannot be undone: prefer the trash.",
    ),
];

/// Type, input that holds its actions, prefix of its values, path of the API, actions.
const TYPES: &[(&str, &str, &str, &str, &[Action])] = &[
    ("drafts", "draftActions", "draft", "drafts", DRAFTS),
    (
        "messages",
        "messageActions",
        "message",
        "messages",
        MESSAGES,
    ),
    ("labels", "labelActions", "label", "labels", LABELS),
    ("threads", "threadActions", "thread", "threads", THREADS),
];

/// Tools of the actions chosen on the node.
pub fn gmail_tools(
    config: &Map<String, Value>,
    secret: &Map<String, Value>,
    env: &Arc<ToolEnv>,
) -> Result<Vec<Arc<dyn Tool>>, NodeError> {
    let kind = config
        .get("gmailType")
        .and_then(Value::as_str)
        .unwrap_or("");
    let fail = |m: &str| Err(NodeError::Message(format!("Gmail: {m}")));
    let Some((_, input, prefix, path, all)) = TYPES.iter().find(|t| t.0 == kind) else {
        return fail("choose a type (drafts, messages, labels or threads)");
    };
    let chosen = names(config.get(*input));
    let tools: Vec<Arc<dyn Tool>> = all
        .iter()
        .filter(|(action, ..)| chosen.iter().any(|c| c == action))
        .map(|a| Arc::new(GmailTool::new(a, prefix, path, config, secret, env)) as Arc<dyn Tool>)
        .collect();
    if tools.is_empty() {
        return fail("choose at least one action");
    }
    Ok(tools)
}

/// Every tool of the node, to show their schemas.
pub fn gmail_catalog(env: &Arc<ToolEnv>) -> Vec<Arc<dyn Tool>> {
    let none = Map::new();
    TYPES
        .iter()
        .flat_map(|(_, _, prefix, path, all)| all.iter().map(move |a| (a, prefix, path)))
        .map(|(a, prefix, path)| {
            Arc::new(GmailTool::new(a, prefix, path, &none, &none, env)) as Arc<dyn Tool>
        })
        .collect()
}

/// A list, its JSON text, or names separated by commas.
pub(crate) fn names(v: Option<&Value>) -> Vec<String> {
    let parsed;
    let v = match v {
        Some(Value::String(s)) if s.trim_start().starts_with('[') => {
            parsed = serde_json::from_str::<Value>(s).unwrap_or_default();
            Some(&parsed)
        }
        v => v,
    };
    let clean = |s: &str| Some(s.trim().to_string()).filter(|s| !s.is_empty());
    match v {
        Some(Value::Array(a)) => a
            .iter()
            .filter_map(Value::as_str)
            .filter_map(clean)
            .collect(),
        Some(Value::String(s)) => s.split(',').filter_map(clean).collect(),
        _ => vec![],
    }
}

pub struct GmailTool {
    action: &'static str,
    function: &'static str,
    description: &'static str,
    /// Path of the API: drafts, messages, labels or threads.
    path: &'static str,
    /// Values set on the node.
    fixed: Map<String, Value>,
    token: String,
    base: String,
    max: usize,
}

impl GmailTool {
    fn new(
        (action, function, description): &Action,
        prefix: &str,
        path: &'static str,
        config: &Map<String, Value>,
        secret: &Map<String, Value>,
        env: &ToolEnv,
    ) -> Self {
        let mut tool = Self {
            action,
            function,
            description,
            path,
            fixed: Map::new(),
            token: secret
                .get("access_token")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string(),
            base: env.gmail_api.trim_end_matches('/').to_string(),
            max: env.max_output,
        };
        let filled = |v: &Value| match v {
            Value::Null => false,
            Value::String(s) => !s.trim().is_empty(),
            Value::Array(a) => !a.is_empty(),
            _ => true,
        };
        for (arg, ..) in tool.arguments() {
            // `labelName` and `labelColor` have the same name on the node.
            let key = if arg.starts_with("label") {
                arg.to_string()
            } else {
                let prefix = if *action == "updateDraft" && arg != "id" {
                    "draftUpdate"
                } else {
                    prefix
                };
                format!("{prefix}{}{}", arg[..1].to_uppercase(), &arg[1..])
            };
            if let Some(v) = config.get(&key).filter(|v| filled(v)) {
                tool.fixed.insert(arg.to_string(), v.clone());
            }
        }
        tool
    }

    /// Name, JSON type, description, required.
    fn arguments(&self) -> Vec<(&'static str, &'static str, &'static str, bool)> {
        let id = ("id", "string", "Identifier given by the list", true);
        let mail = |needed: bool| {
            vec![
                (
                    "to",
                    "string",
                    "Recipients, separated by commas: ada@example.com or Ada <ada@example.com>",
                    needed,
                ),
                ("subject", "string", "Subject", needed),
                ("body", "string", "Content, as plain text or HTML", needed),
                (
                    "cc",
                    "string",
                    "Recipients of a copy, separated by commas",
                    false,
                ),
                (
                    "bcc",
                    "string",
                    "Recipients of a hidden copy, separated by commas",
                    false,
                ),
            ]
        };
        match self.action {
            "listLabels" => vec![],
            a if a.starts_with("list") => vec![
                (
                    "maxResults",
                    "integer",
                    "Maximum number of results, 500 at most",
                    false,
                ),
                (
                    "query",
                    "string",
                    "Search with the syntax of Gmail, for example: is:unread from:ada@example.com newer_than:7d",
                    false,
                ),
                (
                    "pageToken",
                    "string",
                    "nextPageToken of the previous answer, to read the next page",
                    false,
                ),
            ],
            "createDraft" => mail(false),
            "sendMessage" => mail(true),
            "updateDraft" => {
                let mut v = vec![id];
                v.extend(mail(false));
                v
            }
            "createLabel" | "updateLabel" => {
                let new = self.action == "createLabel";
                let mut v = vec![
                    ("labelName", "string", "Name of the label", new),
                    (
                        "labelColor",
                        "string",
                        "Colour such as #16a766. Gmail has a fixed palette: the nearest colour is used.",
                        false,
                    ),
                ];
                if !new {
                    v.insert(0, id);
                }
                v
            }
            "modifyMessage" | "modifyThread" => vec![
                id,
                (
                    "addLabelIds",
                    "array",
                    "Identifiers of the labels to add, for example STARRED",
                    false,
                ),
                (
                    "removeLabelIds",
                    "array",
                    "Identifiers of the labels to remove, for example UNREAD",
                    false,
                ),
            ],
            _ => vec![id],
        }
    }

    fn error(&self, m: impl std::fmt::Display) -> NodeError {
        NodeError::Message(format!("{}: {m}", self.function))
    }

    /// Identifier of the item, safe in the path of an address.
    fn id(&self, args: &Value) -> Result<String, NodeError> {
        let id = arg_str(args, "id").trim().to_string();
        if id.is_empty() {
            return Err(self.error("id is required"));
        }
        if !id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        {
            return Err(self.error(format!("'{id}' is not an identifier of Gmail")));
        }
        Ok(id)
    }

    async fn send(
        &self,
        method: Method,
        path: &str,
        query: &[(&str, String)],
        body: Option<Value>,
        ctx: &ToolCallContext,
    ) -> Result<Value, NodeError> {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(60))
            // The token is never sent to another address.
            .redirect(reqwest::redirect::Policy::none())
            .user_agent(concat!("VibeFlow/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(|e| self.error(e))?;
        let mut r = client
            .request(method.clone(), format!("{}/users/me/{path}", self.base))
            .bearer_auth(&self.token)
            .query(query);
        if let Some(b) = body {
            r = r.json(&b);
        } else if method == Method::POST {
            // Google refuses a POST request without a length.
            r = r.header("content-length", "0");
        }
        let work = async {
            let r = r.send().await?;
            let status = r.status();
            Ok::<_, reqwest::Error>((status, r.text().await?))
        };
        let (status, text) = tokio::select! {
            _ = ctx.cancel.cancelled() => return Err(NodeError::Aborted),
            r = work => r.map_err(|e| self.error(format!("Gmail cannot be reached: {}", e.without_url())))?,
        };
        if status.is_success() {
            return Ok(serde_json::from_str(&text).unwrap_or(Value::Null));
        }
        let e = serde_json::from_str::<Value>(&text).unwrap_or_default();
        let reason = e["error"]["message"]
            .as_str()
            .map(|m| m.chars().take(500).collect::<String>())
            .unwrap_or_else(|| "no explanation".into());
        let hint = match status.as_u16() {
            401 => " Authenticate the Gmail credential again.",
            403 if reason.to_lowercase().contains("scope") => {
                if self.action == "deleteMessage" || self.action == "deleteThread" {
                    " Deleting for good needs the scope https://mail.google.com/ in the credential; the trash does not."
                } else {
                    " Add the missing scope to the credential, then authenticate it again."
                }
            }
            429 => " Too many requests: try again later.",
            _ => "",
        };
        Err(self.error(format!(
            "Gmail answered {}: {reason}{hint}",
            status.as_u16()
        )))
    }

    /// Mail of the arguments, over the fields of the draft it replaces.
    fn mail(&self, args: &Value, old: Option<&Value>) -> Result<String, NodeError> {
        let field = |k: &str, header: &str| {
            let v = arg_str(args, k);
            if v.trim().is_empty() {
                old.and_then(|o| o[header].as_str())
                    .unwrap_or("")
                    .to_string()
            } else {
                v
            }
        };
        let mut head = String::new();
        let mut recipients = 0;
        for (k, header) in [("to", "To"), ("cc", "Cc"), ("bcc", "Bcc")] {
            let list = addresses(&field(k, header)).map_err(|m| self.error(m))?;
            recipients += list.len();
            if !list.is_empty() {
                head += &format!("{header}: {}\r\n", list.join(",\r\n "));
            }
        }
        if self.action == "sendMessage" && recipients == 0 {
            return Err(self.error("to is required"));
        }
        head += &format!("Subject: {}\r\n", encoded(&field("subject", "Subject")));
        // A draft that answers a message stays in its conversation.
        for h in ["In-Reply-To", "References"] {
            if let Some(v) = old.and_then(|o| o[h].as_str()) {
                head += &format!("{h}: {}\r\n", one_line(v));
            }
        }
        let body = field("body", "body");
        let kind = if is_html(&body) { "html" } else { "plain" };
        head += &format!(
            "MIME-Version: 1.0\r\nContent-Type: text/{kind}; charset=utf-8\r\nContent-Transfer-Encoding: base64\r\n\r\n"
        );
        let content = STANDARD.encode(body.replace("\r\n", "\n").replace('\n', "\r\n"));
        for line in content.as_bytes().chunks(76) {
            head += &String::from_utf8_lossy(line);
            head += "\r\n";
        }
        Ok(URL_SAFE_NO_PAD.encode(head))
    }

    async fn update_draft(
        &self,
        id: &str,
        args: &Value,
        ctx: &ToolCallContext,
    ) -> Result<Value, NodeError> {
        // The API replaces the whole message: what is not given is taken from the present draft.
        let query = [("format", "full".to_string())];
        let old = self
            .send(Method::GET, &format!("drafts/{id}"), &query, None, ctx)
            .await?;
        let old = &old["message"];
        let read = readable(old);
        if read["attachments"].is_array() {
            return Err(self.error(
                "this draft has attachments, which would be lost. Change it in Gmail, or create a new draft.",
            ));
        }
        // An HTML body is kept as it is, not as its text.
        let mut fields = read["headers"].clone();
        fields["body"] = json!(
            bodies(&old["payload"])
                .1
                .unwrap_or_else(|| { read["body"].as_str().unwrap_or("").to_string() })
        );
        let mut message = json!({"raw": self.mail(args, Some(&fields))?});
        if fields["In-Reply-To"].is_string() {
            message["threadId"] = old["threadId"].clone();
        }
        let body = json!({"id": id, "message": message});
        self.send(Method::PUT, &format!("drafts/{id}"), &[], Some(body), ctx)
            .await
    }

    async fn run(&self, args: &Value, ctx: &ToolCallContext) -> Result<Value, NodeError> {
        let path = self.path;
        let (get, post) = (Method::GET, Method::POST);
        match self.action {
            "listLabels" => self.send(get, path, &[], None, ctx).await,
            a if a.starts_with("list") => {
                let mut query = vec![(
                    "maxResults",
                    arg_u64(args, "maxResults")
                        .unwrap_or(100)
                        .clamp(1, MAX_RESULTS)
                        .to_string(),
                )];
                for (arg, name) in [("query", "q"), ("pageToken", "pageToken")] {
                    let v = arg_str(args, arg).trim().to_string();
                    if !v.is_empty() {
                        query.push((name, v));
                    }
                }
                self.send(get, path, &query, None, ctx).await
            }
            "createDraft" => {
                let body = json!({"message": {"raw": self.mail(args, None)?}});
                self.send(post, path, &[], Some(body), ctx).await
            }
            "sendMessage" => {
                let body = json!({"raw": self.mail(args, None)?});
                self.send(post, "messages/send", &[], Some(body), ctx).await
            }
            "updateDraft" => self.update_draft(&self.id(args)?, args, ctx).await,
            "sendDraft" => {
                let body = json!({"id": self.id(args)?});
                self.send(post, "drafts/send", &[], Some(body), ctx).await
            }
            "createLabel" | "updateLabel" => {
                let new = self.action == "createLabel";
                let id = if new { String::new() } else { self.id(args)? };
                let mut body = Map::new();
                let name = arg_str(args, "labelName").trim().to_string();
                if !name.is_empty() {
                    body.insert("name".into(), json!(name));
                } else if new {
                    return Err(self.error("labelName is required"));
                }
                let color = arg_str(args, "labelColor");
                if !color.trim().is_empty() {
                    body.insert(
                        "color".into(),
                        label_color(&color).map_err(|m| self.error(m))?,
                    );
                }
                if new {
                    body.insert("labelListVisibility".into(), json!("labelShow"));
                    body.insert("messageListVisibility".into(), json!("show"));
                    self.send(post, path, &[], Some(body.into()), ctx).await
                } else if body.is_empty() {
                    Err(self.error("give a name or a colour"))
                } else {
                    let path = format!("{path}/{id}");
                    self.send(Method::PATCH, &path, &[], Some(body.into()), ctx)
                        .await
                }
            }
            "modifyMessage" | "modifyThread" => {
                let (add, remove) = (
                    names(args.get("addLabelIds")),
                    names(args.get("removeLabelIds")),
                );
                if add.is_empty() && remove.is_empty() {
                    return Err(self.error("give addLabelIds or removeLabelIds"));
                }
                let path = format!("{path}/{}/modify", self.id(args)?);
                let body = json!({"addLabelIds": add, "removeLabelIds": remove});
                self.send(post, &path, &[], Some(body), ctx).await
            }
            "getMessage" | "getDraft" | "getThread" => {
                let path = format!("{path}/{}", self.id(args)?);
                let query = [("format", "full".to_string())];
                let v = self.send(get, &path, &query, None, ctx).await?;
                Ok(match self.action {
                    "getMessage" => readable(&v),
                    "getDraft" => json!({"id": v["id"], "message": readable(&v["message"])}),
                    _ => json!({
                        "id": v["id"],
                        "messages": v["messages"].as_array().into_iter().flatten().map(readable).collect::<Vec<_>>(),
                    }),
                })
            }
            "getLabel" => {
                let path = format!("{path}/{}", self.id(args)?);
                self.send(get, &path, &[], None, ctx).await
            }
            a if a.starts_with("trash") || a.starts_with("untrash") => {
                let verb = if a.starts_with("trash") {
                    "trash"
                } else {
                    "untrash"
                };
                let path = format!("{path}/{}/{verb}", self.id(args)?);
                self.send(post, &path, &[], None, ctx).await
            }
            _ => {
                let id = self.id(args)?;
                self.send(Method::DELETE, &format!("{path}/{id}"), &[], None, ctx)
                    .await?;
                Ok(json!({"id": id, "deleted": true}))
            }
        }
    }
}

#[async_trait::async_trait]
impl Tool for GmailTool {
    fn name(&self) -> String {
        self.function.into()
    }

    fn description(&self) -> String {
        format!("Gmail. {}", self.description)
    }

    fn schema(&self) -> Value {
        let mut properties = Map::new();
        let mut required = vec![];
        for (name, kind, description, needed) in self.arguments() {
            if self.fixed.contains_key(name) {
                continue;
            }
            let mut p = json!({"type": kind, "description": description});
            if kind == "array" {
                p["items"] = json!({"type": "string"});
            }
            properties.insert(name.into(), p);
            if needed {
                required.push(name);
            }
        }
        json!({"type": "object", "properties": properties, "required": required})
    }

    async fn call(&self, args: Value, ctx: &ToolCallContext) -> Result<String, NodeError> {
        if self.token.is_empty() {
            return Err(self.error("connect a Gmail credential and authenticate it"));
        }
        let mut all = args.as_object().cloned().unwrap_or_default();
        all.extend(self.fixed.clone());
        let v = self.run(&Value::Object(all), ctx).await?;
        Ok(truncate(v.to_string(), self.max))
    }
}

// ------------------------------------------------------------------ mail

/// A value of a header stays on one line: it can never add a header.
fn one_line(s: &str) -> String {
    s.split(|c: char| c.is_control())
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// Text of a header, as encoded words (RFC 2047) when it is not plain ASCII.
fn encoded(s: &str) -> String {
    let s = one_line(s);
    if s.is_ascii() {
        return s;
    }
    let mut words = vec![String::new()];
    for c in s.chars() {
        // An encoded word has 75 characters at most.
        if words.last().is_some_and(|w| w.len() + c.len_utf8() > 45) {
            words.push(String::new());
        }
        if let Some(w) = words.last_mut() {
            w.push(c);
        }
    }
    words
        .iter()
        .map(|w| format!("=?UTF-8?B?{}?=", STANDARD.encode(w)))
        .collect::<Vec<_>>()
        .join("\r\n ")
}

/// Recipients as the headers of a mail want them.
fn addresses(s: &str) -> Result<Vec<String>, String> {
    let format = |(name, address): (String, String)| {
        if name.is_empty() {
            address
        } else if !name.is_ascii() {
            format!("{} <{address}>", encoded(&name))
        } else if name.contains([',', ';', ':', '(', ')', '@', '.']) {
            format!("\"{name}\" <{address}>")
        } else {
            format!("{name} <{address}>")
        }
    };
    Ok(recipients(s)?.into_iter().map(format).collect())
}

/// Name and address of recipients separated by commas (or semicolons), those between quotes excepted.
pub(crate) fn recipients(s: &str) -> Result<Vec<(String, String)>, String> {
    static ADDRESS: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^[^\s@<>,;]+@[^\s@<>,;]+$").unwrap());
    let mut parts = vec![String::new()];
    let mut quoted = false;
    for c in one_line(s).chars() {
        match c {
            '"' => quoted = !quoted,
            ',' | ';' if !quoted => {
                parts.push(String::new());
                continue;
            }
            _ => {}
        }
        if let Some(p) = parts.last_mut() {
            p.push(c);
        }
    }
    parts
        .iter()
        .map(|p| p.trim())
        .filter(|p| !p.is_empty())
        .map(|p| {
            let (name, address) = match p.rsplit_once('<') {
                Some((n, a)) => (n.trim(), a.trim_end_matches('>').trim()),
                None => ("", p),
            };
            if !ADDRESS.is_match(address) {
                return Err(format!("'{p}' is not an email address"));
            }
            Ok((
                name.replace('"', "").trim().to_string(),
                address.to_string(),
            ))
        })
        .collect()
}

pub(crate) fn is_html(s: &str) -> bool {
    static TAG: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)</?(html|body|div|p|br|a|b|i|strong|em|span|ul|ol|li|table|h[1-6]|img|blockquote)(\s[^>]*)?/?>").unwrap()
    });
    TAG.is_match(s)
}

/// Decodes the base64 of the API, with or without its final signs.
fn decoded(part: &Value) -> Option<String> {
    let d = part["body"]["data"].as_str()?;
    let bytes = URL_SAFE_NO_PAD
        .decode(d.trim_end_matches('='))
        .or_else(|_| URL_SAFE.decode(d))
        .ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

/// Plain text and HTML of a message, its attachments excepted.
fn bodies(payload: &Value) -> (Option<String>, Option<String>) {
    let (mut plain, mut html) = (None, None);
    let mut stack = vec![payload];
    while let Some(p) = stack.pop() {
        if let Some(parts) = p["parts"].as_array() {
            stack.extend(parts.iter().rev());
        }
        if !p["filename"].as_str().unwrap_or("").is_empty() {
            continue;
        }
        match p["mimeType"].as_str().unwrap_or("") {
            "text/plain" if plain.is_none() => plain = decoded(p),
            "text/html" if html.is_none() => html = decoded(p),
            _ => {}
        }
    }
    (plain, html)
}

/// What a reader sees of a message: the raw answer holds the parts in base64.
fn readable(m: &Value) -> Value {
    let mut headers = Map::new();
    for h in m["payload"]["headers"].as_array().into_iter().flatten() {
        let name = h["name"].as_str().unwrap_or("");
        for k in [
            "From",
            "To",
            "Cc",
            "Bcc",
            "Reply-To",
            "Date",
            "Subject",
            "Message-ID",
            "In-Reply-To",
            "References",
        ] {
            if name.eq_ignore_ascii_case(k) {
                headers.insert(k.into(), h["value"].clone());
            }
        }
    }
    let (plain, html) = bodies(&m["payload"]);
    let body = plain
        .filter(|t| !t.trim().is_empty())
        .or_else(|| html.map(|h| html_text(&h)))
        .unwrap_or_default();
    let mut out = json!({
        "id": m["id"], "threadId": m["threadId"], "labelIds": m["labelIds"],
        "headers": headers, "body": body.trim(),
    });
    if body.trim().is_empty() {
        out["snippet"] = m["snippet"].clone();
    }
    let mut files = vec![];
    let mut stack = vec![&m["payload"]];
    while let Some(p) = stack.pop() {
        if let Some(parts) = p["parts"].as_array() {
            stack.extend(parts.iter().rev());
        }
        if let Some(name) = p["filename"].as_str().filter(|n| !n.is_empty()) {
            files.push(
                json!({"filename": name, "mimeType": p["mimeType"], "size": p["body"]["size"]}),
            );
        }
    }
    if !files.is_empty() {
        out["attachments"] = json!(files);
    }
    out
}

fn html_text(html: &str) -> String {
    vibeflow_rag::html_text(html)
}

// ------------------------------------------------------------------ labels

/// Only these colours are accepted by Gmail for a label.
const PALETTE: &str = "000000 434343 666666 999999 cccccc efefef f3f3f3 ffffff fb4c2f ffad47 fad165 16a766 43d692 4a86e8 a479e2 f691b3 f6c5be ffe6c7 fef1d1 b9e4d0 c6f3de c9daf8 e4d7f5 fcdee8 efa093 ffd6a2 fce8b3 89d3b2 a0eac9 a4c2f4 d0bcf1 fbc8d9 e66550 ffbc6b fcda83 44b984 68dfa9 6d9eeb b694e8 f7a7c0 cc3a21 eaa041 f2c960 149e60 3dc789 3c78d8 8e63ce e07798 ac2b16 cf8933 d5ae49 0b804b 2a9c68 285bac 653e9b b65775 822111 a46a21 aa8831 076239 1a764d 1c4587 41236d 83334c 464646 e7e7e7 0d3472 b6cff5 0d3b44 98d7e4 3d188e e3d7ff 711a36 fbd3e0 8a1c0a f2b2a8 7a2e0b ffc8af 7a4706 ffdeb5 594c05 fbe983 684e07 fdedc1 0b4f30 b3efd3 04502e a2dcc1 c2c2c2 4986e7 2da2bb b99aff 994a64 f691b2 ff7537 ffad46 662e37 ebdbde cca6ac 094228 42d692 16a765";

fn rgb(hex: &str) -> Option<[i32; 3]> {
    let n = u32::from_str_radix(hex, 16)
        .ok()
        .filter(|_| hex.len() == 6)?;
    Some([16, 8, 0].map(|s| ((n >> s) & 255) as i32))
}

/// Nearest background of the palette, with a black or white text that can be read on it.
fn label_color(color: &str) -> Result<Value, String> {
    let hex = color.trim().trim_start_matches('#').to_lowercase();
    let c =
        rgb(&hex).ok_or_else(|| format!("'{}' is not a colour such as #16a766", color.trim()))?;
    let far = |p: &str| {
        rgb(p).map_or(i32::MAX, |p| {
            p.iter().zip(c).map(|(a, b)| (a - b) * (a - b)).sum()
        })
    };
    let near = PALETTE
        .split(' ')
        .min_by_key(|p| far(p))
        .unwrap_or("999999");
    let [r, g, b] = rgb(near).unwrap_or_default();
    let light = 299 * r + 587 * g + 114 * b > 150_000;
    let text = if light { "#000000" } else { "#ffffff" };
    Ok(json!({"backgroundColor": format!("#{near}"), "textColor": text}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn headers_are_encoded_and_cannot_be_injected() {
        assert_eq!(encoded("Hello\r\nBcc: x@y.z"), "Hello Bcc: x@y.z");
        assert_eq!(encoded("Été"), "=?UTF-8?B?w4l0w6k=?=");
        for word in encoded(&"é".repeat(100)).split("\r\n ") {
            assert!(word.len() <= 75, "{word}");
        }
        assert_eq!(
            addresses("a@b.c, \"Lovelace, Ada\" <ada@b.c>;Élise <e@b.c>").unwrap(),
            [
                "a@b.c",
                "\"Lovelace, Ada\" <ada@b.c>",
                "=?UTF-8?B?w4lsaXNl?= <e@b.c>"
            ]
        );
        assert!(addresses("Ada").is_err());
        assert!(addresses("a@b.c x@y.z").is_err());
    }

    #[test]
    fn colours_come_from_the_palette() {
        assert_eq!(
            label_color("#16A766").unwrap(),
            json!({"backgroundColor": "#16a766", "textColor": "#ffffff"})
        );
        assert_eq!(
            label_color("#ff0000").unwrap()["backgroundColor"],
            "#cc3a21"
        );
        assert_eq!(label_color("#fefefe").unwrap()["textColor"], "#000000");
        assert!(label_color("red").is_err());
    }
}
