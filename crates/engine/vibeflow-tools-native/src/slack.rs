//! Slack tools for a bot token: the names and the arguments of the reference Slack MCP server,
//! without Node.js. They run in the server and call the Slack Web API.

use crate::{ToolEnv, arg_str, arg_u64, truncate};
use reqwest::Method;
use serde_json::{Map, Value, json};
use std::sync::Arc;
use std::time::Duration;
use vibeflow_node_api::NodeError;
use vibeflow_node_api::runtime::{Tool, ToolCallContext};

pub const SLACK_API: &str = "https://slack.com/api";
const MAX_LIMIT: u64 = 200;

/// Name, description, arguments (name, type, description, required).
type Spec = (
    &'static str,
    &'static str,
    &'static [(&'static str, &'static str, &'static str, bool)],
);

const CHANNEL: (&str, &str, &str, bool) = (
    "channel_id",
    "string",
    "Identifier of the channel, for example C0123456789",
    true,
);
const THREAD: (&str, &str, &str, bool) = (
    "thread_ts",
    "string",
    "Timestamp (ts) of the first message of the thread, for example 1234567890.123456",
    true,
);
const TEXT: (&str, &str, &str, bool) = ("text", "string", "Text of the message", true);
const CURSOR: (&str, &str, &str, bool) = (
    "cursor",
    "string",
    "next_cursor of the previous answer, to read the next page",
    false,
);
const LIMIT: (&str, &str, &str, bool) = (
    "limit",
    "number",
    "Maximum number of results (default 100, at most 200)",
    false,
);

pub const SLACK_TOOLS: &[Spec] = &[
    (
        "slack_list_channels",
        "List the public channels of the workspace, page by page",
        &[LIMIT, CURSOR],
    ),
    (
        "slack_post_message",
        "Post a new message to a Slack channel",
        &[CHANNEL, TEXT],
    ),
    (
        "slack_reply_to_thread",
        "Reply to a message thread in Slack",
        &[CHANNEL, THREAD, TEXT],
    ),
    (
        "slack_add_reaction",
        "Add an emoji reaction to a message",
        &[
            CHANNEL,
            ("timestamp", "string", "Timestamp (ts) of the message", true),
            (
                "reaction",
                "string",
                "Name of the emoji, without the colons",
                true,
            ),
        ],
    ),
    (
        "slack_get_channel_history",
        "Get the recent messages of a channel",
        &[
            CHANNEL,
            (
                "limit",
                "number",
                "Number of messages (default 10, at most 200)",
                false,
            ),
        ],
    ),
    (
        "slack_get_thread_replies",
        "Get all the replies of a message thread",
        &[CHANNEL, THREAD],
    ),
    (
        "slack_get_users",
        "Get the users of the workspace with their basic profile",
        &[CURSOR, LIMIT],
    ),
    (
        "slack_get_user_profile",
        "Get the detailed profile of a user",
        &[(
            "user_id",
            "string",
            "Identifier of the user, for example U0123456789",
            true,
        )],
    ),
];

/// Chosen tools of the workspace that the bot token belongs to.
pub fn slack_tools(
    actions: &[String],
    secret: &Map<String, Value>,
    env: &ToolEnv,
) -> Result<Vec<Arc<dyn Tool>>, NodeError> {
    let field = |k: &str| {
        secret
            .get(k)
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string()
    };
    actions
        .iter()
        .map(|a| {
            let spec = SLACK_TOOLS.iter().find(|t| t.0 == a).ok_or_else(|| {
                NodeError::Message(format!("The MCP server slack has no action named {a}"))
            })?;
            Ok(Arc::new(SlackTool {
                spec,
                token: field("botToken"),
                team: field("teamId"),
                base: env.slack_api.trim_end_matches('/').to_string(),
                max: env.max_output,
            }) as Arc<dyn Tool>)
        })
        .collect()
}

struct SlackTool {
    spec: &'static Spec,
    token: String,
    team: String,
    base: String,
    max: usize,
}

impl SlackTool {
    fn error(&self, m: impl std::fmt::Display) -> NodeError {
        NodeError::Message(format!("{}: {m}", self.spec.0))
    }

    /// Calls a method of the Web API; `ok: false` becomes an error.
    async fn send(
        &self,
        http: Method,
        method: &str,
        args: Value,
        ctx: &ToolCallContext,
    ) -> Result<Value, NodeError> {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(60))
            // The token is never sent to another address.
            .redirect(reqwest::redirect::Policy::none())
            .user_agent(concat!("VibeFlow/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(|e| self.error(e))?;
        let r = client
            .request(http.clone(), format!("{}/{method}", self.base))
            .bearer_auth(&self.token);
        let r = if http == Method::GET {
            let query: Vec<(String, String)> = args
                .as_object()
                .into_iter()
                .flatten()
                .map(|(k, _)| (k.clone(), arg_str(&args, k)))
                .filter(|(_, v)| !v.is_empty())
                .collect();
            r.query(&query)
        } else {
            r.json(&args)
        };
        let work = async {
            let r = r.send().await?;
            let wait = r
                .headers()
                .get("retry-after")
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.parse::<u32>().ok());
            Ok::<_, reqwest::Error>((r.status(), wait, r.text().await?))
        };
        let (status, wait, text) = tokio::select! {
            _ = ctx.cancel.cancelled() => return Err(NodeError::Aborted),
            r = work => r.map_err(|e| self.error(format!("Slack cannot be reached: {}", e.without_url())))?,
        };
        if status.as_u16() == 429 {
            return Err(self.error(match wait {
                Some(n) => format!("too many requests, try again in {n} seconds"),
                None => "too many requests, try again later".into(),
            }));
        }
        let v = serde_json::from_str::<Value>(&text).unwrap_or_default();
        if v["ok"] == true {
            return Ok(v);
        }
        let Some(code) = v["error"].as_str() else {
            return Err(self.error(format!("Slack answered {}", status.as_u16())));
        };
        let hint = match code {
            "not_in_channel" => " (invite the app to the channel first)".into(),
            "missing_scope" => format!(
                " (add the scope {} to the app, then install it again)",
                v["needed"].as_str().unwrap_or("it needs")
            ),
            "invalid_auth" | "not_authed" | "token_revoked" | "account_inactive" => {
                " (check the bot token of the credential)".into()
            }
            _ => String::new(),
        };
        Err(self.error(format!("Slack refused: {code}{hint}")))
    }

    async fn run(&self, args: &Value, ctx: &ToolCallContext) -> Result<Value, NodeError> {
        for (name, _, _, needed) in self.spec.2 {
            if *needed && arg_str(args, name).trim().is_empty() {
                return Err(self.error(format!("{name} is required")));
            }
        }
        let a = |k: &str| arg_str(args, k).trim().to_string();
        let limit = |d: u64| arg_u64(args, "limit").unwrap_or(d).clamp(1, MAX_LIMIT);
        let (get, post) = (Method::GET, Method::POST);
        let next = |v: &Value| {
            v["response_metadata"]["next_cursor"]
                .as_str()
                .unwrap_or("")
                .to_string()
        };
        match self.spec.0 {
            "slack_list_channels" => {
                let q = json!({"types": "public_channel", "exclude_archived": true, "limit": limit(100), "team_id": self.team, "cursor": a("cursor")});
                let v = self.send(get, "conversations.list", q, ctx).await?;
                let rows: Vec<Value> = list(&v["channels"])
                    .map(|c| {
                        kept(json!({
                            "id": c["id"], "name": c["name"], "topic": c["topic"]["value"], "purpose": c["purpose"]["value"],
                            "is_member": c["is_member"], "num_members": c["num_members"],
                        }))
                    })
                    .collect();
                Ok(json!({"channels": rows, "next_cursor": next(&v)}))
            }
            "slack_post_message" | "slack_reply_to_thread" => {
                let mut b = json!({"channel": a("channel_id"), "text": arg_str(args, "text")});
                if self.spec.0 == "slack_reply_to_thread" {
                    b["thread_ts"] = json!(timestamp(&a("thread_ts")));
                }
                let v = self.send(post, "chat.postMessage", b, ctx).await?;
                Ok(json!({"ok": true, "channel": v["channel"], "ts": v["ts"]}))
            }
            "slack_add_reaction" => {
                let b = json!({"channel": a("channel_id"), "timestamp": timestamp(&a("timestamp")), "name": a("reaction").trim_matches(':')});
                self.send(post, "reactions.add", b, ctx).await?;
                Ok(json!({"ok": true}))
            }
            "slack_get_channel_history" => {
                let q = json!({"channel": a("channel_id"), "limit": limit(10)});
                let v = self.send(get, "conversations.history", q, ctx).await?;
                Ok(json!({"messages": list(&v["messages"]).map(message).collect::<Vec<_>>()}))
            }
            "slack_get_thread_replies" => {
                let mut cursor = String::new();
                let mut rows = vec![];
                // A long thread comes in pages.
                for _ in 0..10 {
                    let q = json!({"channel": a("channel_id"), "ts": timestamp(&a("thread_ts")), "limit": MAX_LIMIT, "cursor": cursor});
                    let v = self
                        .send(get.clone(), "conversations.replies", q, ctx)
                        .await?;
                    rows.extend(list(&v["messages"]).map(message));
                    cursor = next(&v);
                    if cursor.is_empty() {
                        break;
                    }
                }
                Ok(if cursor.is_empty() {
                    json!({"messages": rows})
                } else {
                    json!({"messages": rows, "incomplete": true})
                })
            }
            "slack_get_users" => {
                let q = json!({"limit": limit(100), "team_id": self.team, "cursor": a("cursor")});
                let v = self.send(get, "users.list", q, ctx).await?;
                let rows: Vec<Value> = list(&v["members"])
                    .map(|u| {
                        kept(json!({
                            "id": u["id"], "name": u["name"], "real_name": u["profile"]["real_name"], "display_name": u["profile"]["display_name"],
                            "title": u["profile"]["title"], "tz": u["tz"], "is_bot": u["is_bot"], "deleted": u["deleted"],
                        }))
                    })
                    .collect();
                Ok(json!({"members": rows, "next_cursor": next(&v)}))
            }
            _ => {
                let q = json!({"user": a("user_id"), "include_labels": true});
                let v = self.send(get, "users.profile.get", q, ctx).await?;
                // The addresses of the picture in every size say nothing to a model.
                let profile: Map<String, Value> = v["profile"]
                    .as_object()
                    .into_iter()
                    .flatten()
                    .filter(|(k, _)| !k.starts_with("image_") && *k != "avatar_hash")
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect();
                Ok(json!({"profile": kept(Value::Object(profile))}))
            }
        }
    }
}

fn list(v: &Value) -> impl Iterator<Item = &Value> {
    v.as_array().into_iter().flatten()
}

/// Without the empty values.
fn kept(mut v: Value) -> Value {
    if let Some(m) = v.as_object_mut() {
        m.retain(|_, v| !v.is_null() && v != "" && *v != json!([]) && *v != json!({}));
    }
    v
}

/// What a reader sees of a message.
fn message(m: &Value) -> Value {
    let names = |k: &str, field: &str| {
        list(&m[k])
            .map(|x| x[field].clone())
            .filter(|x| !x.is_null())
            .collect::<Vec<_>>()
    };
    kept(json!({
        "ts": m["ts"], "thread_ts": m["thread_ts"], "user": m["user"], "username": m["username"], "text": m["text"],
        "reply_count": m["reply_count"], "files": names("files", "name"), "attachments": names("attachments", "fallback"),
        "reactions": list(&m["reactions"]).map(|r| json!({"name": r["name"], "count": r["count"]})).collect::<Vec<_>>(),
    }))
}

/// The timestamps of the links have no point: six digits follow it.
fn timestamp(t: &str) -> String {
    let digits = t.trim_start_matches('p');
    if digits.len() > 6 && digits.bytes().all(|b| b.is_ascii_digit()) {
        let (s, micro) = digits.split_at(digits.len() - 6);
        format!("{s}.{micro}")
    } else {
        t.to_string()
    }
}

#[async_trait::async_trait]
impl Tool for SlackTool {
    /// Same form as the actions of the other MCP servers.
    fn name(&self) -> String {
        format!("slack__{}", self.spec.0)
    }

    fn description(&self) -> String {
        self.spec.1.into()
    }

    fn schema(&self) -> Value {
        let properties: Map<String, Value> = self
            .spec
            .2
            .iter()
            .map(|(name, kind, description, _)| {
                (
                    (*name).to_string(),
                    json!({"type": kind, "description": description}),
                )
            })
            .collect();
        let required: Vec<&str> = self.spec.2.iter().filter(|a| a.3).map(|a| a.0).collect();
        json!({"type": "object", "properties": properties, "required": required})
    }

    async fn call(&self, args: Value, ctx: &ToolCallContext) -> Result<String, NodeError> {
        if self.token.is_empty() {
            return Err(self.error("the credential has no bot token"));
        }
        let v = self.run(&args, ctx).await?;
        Ok(truncate(v.to_string(), self.max))
    }
}
