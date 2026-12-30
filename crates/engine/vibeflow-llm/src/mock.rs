//! Deterministic simulated LLM (`vibeflowMockChat`) used by tests and parity scenarios
//! (`PLAN_IMPLEMENTATION.md` phase 13: « exécuter avec un LLM simulé »).
//!
//! Behaviour:
//! * when tools are offered and the last message is a user message containing `use tool <name>`
//!   (or `CALL:<name>`), it returns a tool call with `{"input": <rest>}`, or with <rest>
//!   when it is a JSON object;
//! * after a tool result, it answers `Tool result: <content>`;
//! * a configured `reply` may hold several answers separated by a line `---`: the number of
//!   previous answers in the conversation chooses the one that is given;
//! * a `reply` that starts with `IF <text>` on its first line is given only when the last user
//!   message contains that text; the reply `FAIL` is an error of the provider;
//! * with a response schema it answers a JSON object filled with placeholder values;
//! * otherwise it echoes `Echo: <last user message>` (or a fixed `reply` when configured), then
//!   lists the images of the whole conversation: `[images: image/png 12]` (type, base64 length);
//!   The answer is streamed word by word.

use crate::{
    ChatModel, ChatRequest, ChatResponse, DeltaCallback, LlmError, Role, StreamDelta, ToolCall,
    Usage,
};
use async_trait::async_trait;
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex, PoisonError};
use std::time::Duration;
use tokio_util::sync::CancellationToken;

#[derive(Debug, Clone, Default)]
pub struct MockChat {
    pub reply: Option<String>,
    pub delay_ms: u64,
    /// Name under which the calls are counted.
    pub counter: String,
}

static CALLS: LazyLock<Mutex<HashMap<String, usize>>> = LazyLock::new(Default::default);

/// Number of calls made with a `mockCounter`.
pub fn calls(counter: &str) -> usize {
    let m = CALLS.lock().unwrap_or_else(PoisonError::into_inner);
    m.get(counter).copied().unwrap_or(0)
}

impl MockChat {
    fn chosen_reply(&self, req: &ChatRequest) -> Option<String> {
        let all = self.reply.as_ref()?;
        let user = req.messages.iter().rev().find(|m| m.role == Role::User);
        let user = user.map(|m| m.content.as_str()).unwrap_or_default();
        let mut plain = vec![];
        for r in all.split("\n---\n") {
            match r.strip_prefix("IF ").and_then(|r| r.split_once('\n')) {
                Some((text, reply)) if user.contains(text) => return Some(reply.into()),
                Some(_) => {}
                None => plain.push(r),
            }
        }
        let n = req
            .messages
            .iter()
            .filter(|m| m.role == Role::Assistant)
            .count();
        Some(plain.get(n).or(plain.last())?.to_string())
    }
}

fn sample_for_schema(schema: &Value) -> Value {
    match schema.get("type").and_then(Value::as_str) {
        Some("object") => {
            let mut m = Map::new();
            if let Some(props) = schema.get("properties").and_then(Value::as_object) {
                for (k, v) in props {
                    m.insert(k.clone(), sample_for_schema(v));
                }
            }
            Value::Object(m)
        }
        Some("array") => json!([]),
        Some("number") | Some("integer") => json!(0),
        Some("boolean") => json!(true),
        _ => schema
            .get("enum")
            .and_then(|e| e.get(0))
            .cloned()
            .unwrap_or(json!("value")),
    }
}

#[async_trait]
impl ChatModel for MockChat {
    fn model_name(&self) -> String {
        "vibeflow-mock".into()
    }
    fn provider(&self) -> &'static str {
        "vibeflowMockChat"
    }
    fn context_window(&self) -> Option<u64> {
        Some(8192)
    }

    async fn chat(
        &self,
        req: ChatRequest,
        on_delta: DeltaCallback<'_>,
        cancel: &CancellationToken,
    ) -> Result<ChatResponse, LlmError> {
        if !self.counter.is_empty() {
            let mut m = CALLS.lock().unwrap_or_else(PoisonError::into_inner);
            *m.entry(self.counter.clone()).or_default() += 1;
        }
        let last = req.messages.last().cloned();
        let input_tokens: u64 = req
            .messages
            .iter()
            .map(|m| m.content.split_whitespace().count() as u64)
            .sum();
        let mut resp = ChatResponse {
            model: self.model_name(),
            ..Default::default()
        };
        if let Some(l) = &last {
            if l.role == Role::Tool {
                resp.content = format!("Tool result: {}", l.content);
            } else if !req.tools.is_empty() {
                let text = l.content.clone();
                let marker = text
                    .find("use tool ")
                    .map(|i| i + 9)
                    .or_else(|| text.find("CALL:").map(|i| i + 5));
                if let Some(i) = marker {
                    let rest = &text[i..];
                    let name: String = rest.chars().take_while(|c| !c.is_whitespace()).collect();
                    if let Some(tool) = req.tools.iter().find(|t| t.name == name) {
                        let arg = rest[name.len()..].trim().to_string();
                        resp.tool_calls.push(ToolCall {
                            id: "call_mock_1".into(),
                            name: tool.name.clone(),
                            arguments: serde_json::from_str(&arg)
                                .ok()
                                .filter(serde_json::Value::is_object)
                                .unwrap_or_else(|| json!({"input": arg})),
                        });
                    }
                }
            }
        }
        if resp.tool_calls.is_empty() && resp.content.is_empty() {
            resp.content = if let Some(r) = self.chosen_reply(&req) {
                r
            } else if let Some(schema) = &req.response_schema {
                let default_schema = json!({"type": "object"});
                sample_for_schema(if schema.is_null() {
                    &default_schema
                } else {
                    schema
                })
                .to_string()
            } else {
                let user = req
                    .messages
                    .iter()
                    .rev()
                    .find(|m| m.role == Role::User)
                    .map(|m| m.content.clone())
                    .unwrap_or_default();
                let images: Vec<String> = req
                    .messages
                    .iter()
                    .flat_map(|m| &m.images)
                    .map(|i| match (&i.data, &i.url) {
                        (Some(d), _) => format!("{} {}", i.mime, d.len()),
                        (None, u) => u.clone().unwrap_or_else(|| "nothing".into()),
                    })
                    .collect();
                if images.is_empty() {
                    format!("Echo: {user}")
                } else {
                    format!("Echo: {user} [images: {}]", images.join(", "))
                }
            };
        }
        if resp.content == "FAIL" {
            return Err(LlmError::Provider {
                status: 400,
                message: "simulated failure".into(),
            });
        }
        if self.delay_ms > 0 && !req.stream {
            tokio::select! {
                () = cancel.cancelled() => return Err(LlmError::Aborted),
                () = tokio::time::sleep(Duration::from_millis(self.delay_ms)) => {}
            }
        }
        if req.stream {
            let words: Vec<String> = resp
                .content
                .split_inclusive(' ')
                .map(str::to_string)
                .collect();
            for w in words {
                if cancel.is_cancelled() {
                    return Err(LlmError::Aborted);
                }
                if self.delay_ms > 0 {
                    tokio::time::sleep(Duration::from_millis(self.delay_ms)).await;
                }
                on_delta(StreamDelta::Token(w));
            }
        }
        let out = resp.content.split_whitespace().count() as u64;
        resp.usage = Some(Usage {
            input_tokens,
            output_tokens: out,
            total_tokens: input_tokens + out,
        });
        Ok(resp)
    }
}
