//! Ollama native API (`POST /api/chat`, NDJSON streaming, tools, `think`).

use crate::sse::for_each_line;
use crate::{
    ChatModel, ChatRequest, ChatResponse, DeltaCallback, LlmError, Role, StreamDelta, ToolCall,
    Usage, http_client, provider_error,
};
use async_trait::async_trait;
use serde_json::{Map, Value, json};
use tokio_util::sync::CancellationToken;

#[derive(Debug, Clone)]
pub struct Ollama {
    pub base_url: String,
    pub model: String,
    pub api_key: Option<String>,
    pub think: Option<bool>,
    pub keep_alive: Option<String>,
    pub json_mode: bool,
    /// `options` object (temperature, top_p, num_ctx, …).
    pub options: Map<String, Value>,
}

impl Ollama {
    pub fn new(base_url: &str, model: &str) -> Self {
        Self {
            base_url: base_url.trim_end_matches('/').to_string(),
            model: model.into(),
            api_key: None,
            think: None,
            keep_alive: None,
            json_mode: false,
            options: Map::new(),
        }
    }

    pub fn build_body(&self, req: &ChatRequest) -> Value {
        let messages: Vec<Value> = req
            .messages
            .iter()
            .map(|m| {
                let mut v = json!({"role": m.role.as_str(), "content": m.content});
                if !m.images.is_empty() {
                    v["images"] = Value::Array(
                        m.images
                            .iter()
                            .filter_map(|i| i.data.clone().map(Value::String))
                            .collect(),
                    );
                }
                if !m.tool_calls.is_empty() {
                    v["tool_calls"] = Value::Array(
                        m.tool_calls
                            .iter()
                            .map(
                                |c| json!({"function": {"name": c.name, "arguments": c.arguments}}),
                            )
                            .collect(),
                    );
                }
                if m.role == Role::Tool {
                    if let Some(n) = &m.name {
                        v["tool_name"] = json!(n);
                    }
                }
                v
            })
            .collect();
        let mut body = json!({"model": self.model, "messages": messages, "stream": req.stream});
        let o = body.as_object_mut().expect("object");
        if !self.options.is_empty() {
            o.insert("options".into(), Value::Object(self.options.clone()));
        }
        if let Some(t) = self.think {
            o.insert("think".into(), json!(t));
        }
        if let Some(k) = &self.keep_alive {
            o.insert("keep_alive".into(), json!(k));
        }
        match &req.response_schema {
            Some(Value::Null) => {
                o.insert("format".into(), json!("json"));
            }
            Some(s) => {
                o.insert("format".into(), s.clone());
            }
            None if self.json_mode => {
                o.insert("format".into(), json!("json"));
            }
            None => {}
        }
        if !req.tools.is_empty() {
            o.insert(
                "tools".into(),
                Value::Array(
                    req.tools
                        .iter()
                        .map(|t| json!({"type": "function", "function": {"name": t.name, "description": t.description, "parameters": t.parameters}}))
                        .collect(),
                ),
            );
        }
        body
    }
}

fn parse_calls(msg: &Value) -> Vec<ToolCall> {
    msg.get("tool_calls")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .map(|c| ToolCall {
                    id: format!("call_{}", uuid::Uuid::new_v4().simple()),
                    name: c
                        .pointer("/function/name")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string(),
                    arguments: c
                        .pointer("/function/arguments")
                        .cloned()
                        .unwrap_or(json!({})),
                })
                .collect()
        })
        .unwrap_or_default()
}

fn usage(v: &Value) -> Option<Usage> {
    let i = v.get("prompt_eval_count").and_then(Value::as_u64);
    let o = v.get("eval_count").and_then(Value::as_u64);
    if i.is_none() && o.is_none() {
        return None;
    }
    let (i, o) = (i.unwrap_or(0), o.unwrap_or(0));
    Some(Usage {
        input_tokens: i,
        output_tokens: o,
        total_tokens: i + o,
    })
}

#[async_trait]
impl ChatModel for Ollama {
    fn model_name(&self) -> String {
        self.model.clone()
    }
    fn provider(&self) -> &'static str {
        "chatOllama"
    }
    fn context_window(&self) -> Option<u64> {
        self.options
            .get("num_ctx")
            .and_then(Value::as_u64)
            .or(Some(2048))
    }

    async fn chat(
        &self,
        req: ChatRequest,
        on_delta: DeltaCallback<'_>,
        cancel: &CancellationToken,
    ) -> Result<ChatResponse, LlmError> {
        crate::refuse_addresses(&req, "Ollama")?;
        let body = self.build_body(&req);
        let mut rb = http_client()
            .post(format!("{}/api/chat", self.base_url))
            .json(&body);
        if let Some(k) = self.api_key.as_ref().filter(|k| !k.is_empty()) {
            rb = rb.bearer_auth(k);
        }
        let resp = tokio::select! {
            _ = cancel.cancelled() => return Err(LlmError::Aborted),
            r = rb.send() => r?,
        };
        if !resp.status().is_success() {
            return Err(provider_error(resp).await);
        }
        if !req.stream {
            let v: Value = resp.json().await?;
            let msg = v.get("message").cloned().unwrap_or_default();
            let content = msg
                .get("content")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let thinking = msg
                .get("thinking")
                .and_then(Value::as_str)
                .map(str::to_string);
            let (inline, content) = crate::split_think(content);
            return Ok(ChatResponse {
                content,
                tool_calls: parse_calls(&msg),
                reasoning: thinking.or(inline),
                usage: usage(&v),
                model: self.model.clone(),
                ..Default::default()
            });
        }
        let mut content = String::new();
        let mut reasoning = String::new();
        let mut calls = Vec::new();
        let mut u = None;
        for_each_line(resp, cancel, |line| {
            if line.trim().is_empty() {
                return Ok(true);
            }
            let v: Value =
                serde_json::from_str(line).map_err(|e| LlmError::InvalidResponse(e.to_string()))?;
            if let Some(e) = v.get("error").and_then(Value::as_str) {
                return Err(LlmError::Provider {
                    status: 500,
                    message: e.to_string(),
                });
            }
            if let Some(msg) = v.get("message") {
                if let Some(t) = msg
                    .get("thinking")
                    .and_then(Value::as_str)
                    .filter(|t| !t.is_empty())
                {
                    reasoning.push_str(t);
                    on_delta(StreamDelta::Thinking(t.to_string()));
                }
                if let Some(t) = msg
                    .get("content")
                    .and_then(Value::as_str)
                    .filter(|t| !t.is_empty())
                {
                    content.push_str(t);
                    on_delta(StreamDelta::Token(t.to_string()));
                }
                calls.extend(parse_calls(msg));
            }
            if v.get("done").and_then(Value::as_bool) == Some(true) {
                u = usage(&v);
                return Ok(false);
            }
            Ok(true)
        })
        .await?;
        let (inline, content) = crate::split_think(&content);
        let reasoning = if reasoning.is_empty() {
            inline
        } else {
            Some(reasoning)
        };
        Ok(ChatResponse {
            content,
            tool_calls: calls,
            reasoning,
            usage: u,
            model: self.model.clone(),
            ..Default::default()
        })
    }
}

/// Lists local models (`GET /api/tags`).
pub async fn list_models(base_url: &str) -> Result<Vec<String>, LlmError> {
    let resp = http_client()
        .get(format!("{}/api/tags", base_url.trim_end_matches('/')))
        .send()
        .await?;
    if !resp.status().is_success() {
        return Err(provider_error(resp).await);
    }
    let v: Value = resp.json().await?;
    Ok(v.get("models")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|m| m.get("name").and_then(Value::as_str).map(str::to_string))
                .collect()
        })
        .unwrap_or_default())
}

/// Context length of a model (`POST /api/show`), used by the ChatBot AI monitoring.
pub async fn context_length(base_url: &str, model: &str) -> Option<u64> {
    let resp = http_client()
        .post(format!("{}/api/show", base_url.trim_end_matches('/')))
        .json(&json!({"model": model}))
        .send()
        .await
        .ok()?;
    let v: Value = resp.json().await.ok()?;
    v.get("model_info")?
        .as_object()?
        .iter()
        .find(|(k, _)| k.ends_with(".context_length"))
        .and_then(|(_, v)| v.as_u64())
}
