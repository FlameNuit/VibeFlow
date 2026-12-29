//! Anthropic Messages API (`POST /v1/messages`, SSE streaming, tool use, extended thinking).

use crate::sse::{for_each_line, sse_data};
use crate::{
    ChatModel, ChatRequest, ChatResponse, DeltaCallback, LlmError, Role, StreamDelta, ToolCall,
    Usage, http_client, provider_error,
};
use async_trait::async_trait;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use tokio_util::sync::CancellationToken;

#[derive(Debug, Clone)]
pub struct Anthropic {
    pub base_url: String,
    pub api_key: String,
    pub model: String,
    pub temperature: Option<f64>,
    pub max_tokens: u64,
    pub top_p: Option<f64>,
    pub top_k: Option<u64>,
    pub thinking_budget: Option<u64>,
    /// Vertex AI: `api_key` is an access token, the model is in the address.
    pub vertex: bool,
}

impl Anthropic {
    pub fn new(api_key: &str, model: &str) -> Self {
        Self {
            base_url: "https://api.anthropic.com".into(),
            api_key: api_key.into(),
            model: model.into(),
            temperature: None,
            max_tokens: 4096,
            top_p: None,
            top_k: None,
            thinking_budget: None,
            vertex: false,
        }
    }

    pub fn build_body(&self, req: &ChatRequest) -> Value {
        let mut system = Vec::new();
        let mut messages: Vec<Value> = Vec::new();
        for m in &req.messages {
            match m.role {
                Role::System => system.push(m.content.clone()),
                Role::Tool => messages.push(json!({"role": "user", "content": [{
                    "type": "tool_result", "tool_use_id": m.tool_call_id.clone().unwrap_or_default(), "content": m.content}]})),
                Role::Assistant => {
                    let mut parts = Vec::new();
                    if !m.content.is_empty() {
                        parts.push(json!({"type": "text", "text": m.content}));
                    }
                    for c in &m.tool_calls {
                        parts.push(json!({"type": "tool_use", "id": c.id, "name": c.name, "input": c.arguments}));
                    }
                    messages.push(json!({"role": "assistant", "content": parts}));
                }
                Role::User => {
                    let mut parts = Vec::new();
                    for i in &m.images {
                        if let Some(d) = &i.data {
                            parts.push(json!({"type": "image", "source": {"type": "base64", "media_type": i.mime, "data": d}}));
                        } else if let Some(u) = &i.url {
                            parts.push(json!({"type": "image", "source": {"type": "url", "url": u}}));
                        }
                    }
                    // An empty text block is refused by the API.
                    if parts.is_empty() || !m.content.trim().is_empty() {
                        parts.push(json!({"type": "text", "text": m.content}));
                    }
                    messages.push(json!({"role": "user", "content": parts}));
                }
            }
        }
        let mut sys = system.join("\n\n");
        if let Some(schema) = &req.response_schema {
            sys.push_str("\n\nRespond only with a JSON object");
            if !schema.is_null() {
                sys.push_str(&format!(" matching this JSON schema: {schema}"));
            }
            sys.push('.');
        }
        let mut body = json!({"model": self.model, "max_tokens": self.max_tokens, "messages": messages, "stream": req.stream});
        let o = body.as_object_mut().expect("object");
        if self.vertex {
            o.remove("model");
            o.insert("anthropic_version".into(), json!("vertex-2023-10-16"));
        }
        if !sys.trim().is_empty() {
            o.insert("system".into(), json!(sys.trim()));
        }
        if let Some(b) = self.thinking_budget {
            o.insert(
                "thinking".into(),
                json!({"type": "enabled", "budget_tokens": b}),
            );
        } else if let Some(t) = self.temperature {
            o.insert("temperature".into(), json!(t));
        }
        if let Some(p) = self.top_p {
            o.insert("top_p".into(), json!(p));
        }
        if let Some(k) = self.top_k {
            o.insert("top_k".into(), json!(k));
        }
        if !req.tools.is_empty() {
            o.insert(
                "tools".into(),
                Value::Array(req.tools.iter().map(|t| json!({"name": t.name, "description": t.description, "input_schema": t.parameters})).collect()),
            );
        }
        body
    }
}

#[async_trait]
impl ChatModel for Anthropic {
    fn model_name(&self) -> String {
        self.model.clone()
    }
    fn provider(&self) -> &'static str {
        if self.vertex {
            "chatGoogleVertexAI"
        } else {
            "chatAnthropic"
        }
    }
    fn context_window(&self) -> Option<u64> {
        Some(200_000)
    }

    async fn chat(
        &self,
        req: ChatRequest,
        on_delta: DeltaCallback<'_>,
        cancel: &CancellationToken,
    ) -> Result<ChatResponse, LlmError> {
        let body = self.build_body(&req);
        let base = self.base_url.trim_end_matches('/');
        let rb = if self.vertex {
            let method = if req.stream {
                "streamRawPredict"
            } else {
                "rawPredict"
            };
            http_client()
                .post(format!("{base}/models/{}:{method}", self.model))
                .bearer_auth(&self.api_key)
        } else {
            http_client()
                .post(format!("{base}/v1/messages"))
                .header("x-api-key", &self.api_key)
                .header("anthropic-version", "2023-06-01")
        };
        let rb = rb.json(&body);
        let resp = tokio::select! {
            _ = cancel.cancelled() => return Err(LlmError::Aborted),
            r = rb.send() => r?,
        };
        if !resp.status().is_success() {
            return Err(provider_error(resp).await);
        }
        if !req.stream {
            let v: Value = resp.json().await?;
            let mut out = ChatResponse {
                model: self.model.clone(),
                ..Default::default()
            };
            for part in v
                .get("content")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default()
            {
                match part.get("type").and_then(Value::as_str) {
                    Some("text") => out
                        .content
                        .push_str(part.get("text").and_then(Value::as_str).unwrap_or_default()),
                    Some("thinking") => {
                        out.reasoning = part
                            .get("thinking")
                            .and_then(Value::as_str)
                            .map(str::to_string)
                    }
                    Some("tool_use") => out.tool_calls.push(ToolCall {
                        id: part
                            .get("id")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .into(),
                        name: part
                            .get("name")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .into(),
                        arguments: part.get("input").cloned().unwrap_or(json!({})),
                    }),
                    _ => {}
                }
            }
            if let Some(u) = v.get("usage") {
                let i = u.get("input_tokens").and_then(Value::as_u64).unwrap_or(0);
                let o = u.get("output_tokens").and_then(Value::as_u64).unwrap_or(0);
                out.usage = Some(Usage {
                    input_tokens: i,
                    output_tokens: o,
                    total_tokens: i + o,
                });
            }
            return Ok(out);
        }
        let mut content = String::new();
        let mut reasoning = String::new();
        let mut blocks: BTreeMap<u64, (String, String, String)> = BTreeMap::new();
        let mut usage = Usage::default();
        for_each_line(resp, cancel, |line| {
            let Some(data) = sse_data(line) else {
                return Ok(true);
            };
            let Ok(v) = serde_json::from_str::<Value>(data) else {
                return Ok(true);
            };
            match v.get("type").and_then(Value::as_str) {
                Some("message_start") => {
                    usage.input_tokens = v
                        .pointer("/message/usage/input_tokens")
                        .and_then(Value::as_u64)
                        .unwrap_or(0);
                }
                Some("content_block_start") => {
                    let idx = v.get("index").and_then(Value::as_u64).unwrap_or(0);
                    let b = &v["content_block"];
                    if b.get("type").and_then(Value::as_str) == Some("tool_use") {
                        blocks.insert(
                            idx,
                            (
                                b["id"].as_str().unwrap_or_default().into(),
                                b["name"].as_str().unwrap_or_default().into(),
                                String::new(),
                            ),
                        );
                    }
                }
                Some("content_block_delta") => {
                    let idx = v.get("index").and_then(Value::as_u64).unwrap_or(0);
                    let d = &v["delta"];
                    match d.get("type").and_then(Value::as_str) {
                        Some("text_delta") => {
                            let t = d["text"].as_str().unwrap_or_default();
                            content.push_str(t);
                            on_delta(StreamDelta::Token(t.into()));
                        }
                        Some("thinking_delta") => {
                            let t = d["thinking"].as_str().unwrap_or_default();
                            reasoning.push_str(t);
                            on_delta(StreamDelta::Thinking(t.into()));
                        }
                        Some("input_json_delta") => {
                            if let Some(b) = blocks.get_mut(&idx) {
                                b.2.push_str(d["partial_json"].as_str().unwrap_or_default());
                            }
                        }
                        _ => {}
                    }
                }
                Some("message_delta") => {
                    usage.output_tokens = v
                        .pointer("/usage/output_tokens")
                        .and_then(Value::as_u64)
                        .unwrap_or(usage.output_tokens);
                }
                Some("message_stop") => return Ok(false),
                Some("error") => {
                    return Err(LlmError::Provider {
                        status: 500,
                        message: v
                            .pointer("/error/message")
                            .and_then(Value::as_str)
                            .unwrap_or("error")
                            .into(),
                    });
                }
                _ => {}
            }
            Ok(true)
        })
        .await?;
        usage.total_tokens = usage.input_tokens + usage.output_tokens;
        let tool_calls = blocks
            .into_values()
            .map(|(id, name, args)| ToolCall {
                id,
                name,
                arguments: serde_json::from_str(&args).unwrap_or(json!({})),
            })
            .collect();
        Ok(ChatResponse {
            content,
            tool_calls,
            reasoning: (!reasoning.is_empty()).then_some(reasoning),
            usage: Some(usage),
            model: self.model.clone(),
            ..Default::default()
        })
    }
}
