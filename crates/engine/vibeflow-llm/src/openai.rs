//! OpenAI Chat Completions protocol (also used by Azure OpenAI and every OpenAI-compatible provider).

use crate::sse::{for_each_line, sse_data};
use crate::{
    ChatModel, ChatRequest, ChatResponse, DeltaCallback, LlmError, Role, StreamDelta, ToolCall,
    Usage, http_client, provider_error,
};
use async_trait::async_trait;
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use tokio_util::sync::CancellationToken;

#[derive(Debug, Clone, Default)]
pub struct OpenAiCompatible {
    pub provider: &'static str,
    /// Base URL ending with `/v1` (or the Azure deployment URL).
    pub base_url: String,
    pub api_key: Option<String>,
    pub model: String,
    pub temperature: Option<f64>,
    pub max_tokens: Option<u64>,
    pub top_p: Option<f64>,
    pub frequency_penalty: Option<f64>,
    pub presence_penalty: Option<f64>,
    pub stop: Vec<String>,
    /// Azure uses `api-key` header and an `api-version` query parameter.
    pub azure_api_version: Option<String>,
    pub extra_headers: Vec<(String, String)>,
    pub timeout_ms: Option<u64>,
    pub context_window: Option<u64>,
    /// Fields added to the body (`top_k` of Hugging Face…).
    pub extra_body: Map<String, Value>,
    /// Cohere documents neither `stream_options` nor the `json_schema` answers: the schema goes
    /// next to `json_object`.
    pub cohere: bool,
}

impl OpenAiCompatible {
    pub fn new(
        provider: &'static str,
        base_url: &str,
        api_key: Option<String>,
        model: &str,
    ) -> Self {
        Self {
            provider,
            base_url: base_url.trim_end_matches('/').to_string(),
            api_key,
            model: model.to_string(),
            temperature: None,
            max_tokens: None,
            top_p: None,
            frequency_penalty: None,
            presence_penalty: None,
            stop: vec![],
            azure_api_version: None,
            extra_headers: vec![],
            timeout_ms: None,
            context_window: None,
            extra_body: Map::new(),
            cohere: false,
        }
    }

    fn url(&self) -> String {
        match &self.azure_api_version {
            Some(v) => format!("{}/chat/completions?api-version={v}", self.base_url),
            None => format!("{}/chat/completions", self.base_url),
        }
    }

    pub fn build_body(&self, req: &ChatRequest) -> Value {
        let messages: Vec<Value> = req.messages.iter().map(message_to_openai).collect();
        let mut body = json!({ "model": self.model, "messages": messages, "stream": req.stream });
        let o = body.as_object_mut().expect("object");
        if let Some(t) = self.temperature {
            o.insert("temperature".into(), json!(t));
        }
        if let Some(m) = self.max_tokens {
            o.insert("max_tokens".into(), json!(m));
        }
        if let Some(p) = self.top_p {
            o.insert("top_p".into(), json!(p));
        }
        if let Some(p) = self.frequency_penalty {
            o.insert("frequency_penalty".into(), json!(p));
        }
        if let Some(p) = self.presence_penalty {
            o.insert("presence_penalty".into(), json!(p));
        }
        if !self.stop.is_empty() {
            o.insert("stop".into(), json!(self.stop));
        }
        if req.stream && !self.cohere {
            o.insert("stream_options".into(), json!({"include_usage": true}));
        }
        if !req.tools.is_empty() {
            let tools: Vec<Value> = req
                .tools
                .iter()
                .map(|t| json!({"type": "function", "function": {"name": t.name, "description": t.description, "parameters": t.parameters}}))
                .collect();
            o.insert("tools".into(), Value::Array(tools));
        }
        match &req.response_schema {
            Some(Value::Null) => {
                o.insert("response_format".into(), json!({"type": "json_object"}));
            }
            Some(schema) if self.cohere => {
                o.insert(
                    "response_format".into(),
                    json!({"type": "json_object", "schema": schema}),
                );
            }
            Some(schema) => {
                o.insert(
                    "response_format".into(),
                    json!({"type": "json_schema", "json_schema": {"name": "structured_output", "schema": schema}}),
                );
            }
            None => {}
        }
        o.extend(self.extra_body.clone());
        body
    }

    fn request(&self, body: &Value) -> reqwest::RequestBuilder {
        let mut rb = http_client().post(self.url()).json(body);
        if let Some(k) = self.api_key.as_ref().filter(|k| !k.is_empty()) {
            rb = if self.azure_api_version.is_some() {
                rb.header("api-key", k)
            } else {
                rb.bearer_auth(k)
            };
        }
        for (k, v) in &self.extra_headers {
            rb = rb.header(k, v);
        }
        if let Some(ms) = self.timeout_ms {
            rb = rb.timeout(std::time::Duration::from_millis(ms));
        }
        rb
    }
}

pub(crate) fn message_to_openai(m: &crate::ChatMessage) -> Value {
    let mut v = json!({"role": m.role.as_str()});
    if m.images.is_empty() {
        v["content"] = Value::String(m.content.clone());
    } else {
        let mut parts = vec![];
        if !m.content.trim().is_empty() {
            parts.push(json!({"type": "text", "text": m.content}));
        }
        for img in &m.images {
            let url = match (&img.data, &img.url) {
                (Some(d), _) => format!("data:{};base64,{d}", img.mime),
                (None, Some(u)) => u.clone(),
                _ => continue,
            };
            parts.push(json!({"type": "image_url", "image_url": {"url": url}}));
        }
        v["content"] = Value::Array(parts);
    }
    if !m.tool_calls.is_empty() {
        v["tool_calls"] = Value::Array(
            m.tool_calls
                .iter()
                .map(|c| json!({"id": c.id, "type": "function", "function": {"name": c.name, "arguments": c.arguments.to_string()}}))
                .collect(),
        );
        if m.content.is_empty() {
            v["content"] = Value::Null;
        }
    }
    if m.role == Role::Tool {
        v["tool_call_id"] = json!(m.tool_call_id.clone().unwrap_or_default());
    }
    v
}

fn parse_usage(u: &Value) -> Option<Usage> {
    let input = u.get("prompt_tokens")?.as_u64().unwrap_or(0);
    let output = u
        .get("completion_tokens")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let total = u
        .get("total_tokens")
        .and_then(Value::as_u64)
        .unwrap_or(input + output);
    Some(Usage {
        input_tokens: input,
        output_tokens: output,
        total_tokens: total,
    })
}

pub(crate) fn parse_arguments(s: &str) -> Value {
    if s.trim().is_empty() {
        return json!({});
    }
    serde_json::from_str(s).unwrap_or_else(|_| json!({"input": s}))
}

/// Parses a non-streamed Chat Completions response.
pub fn parse_response(v: &Value, model: &str) -> Result<ChatResponse, LlmError> {
    let msg = v
        .pointer("/choices/0/message")
        .ok_or_else(|| LlmError::InvalidResponse(v.to_string()))?;
    let content = msg
        .get("content")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let reasoning = msg
        .get("reasoning_content")
        .or_else(|| msg.get("reasoning"))
        .and_then(Value::as_str)
        .map(str::to_string);
    let tool_calls = msg
        .get("tool_calls")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .map(|c| ToolCall {
                    id: c
                        .get("id")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string(),
                    name: c
                        .pointer("/function/name")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string(),
                    arguments: parse_arguments(
                        c.pointer("/function/arguments")
                            .and_then(Value::as_str)
                            .unwrap_or("{}"),
                    ),
                })
                .collect()
        })
        .unwrap_or_default();
    Ok(ChatResponse {
        content,
        tool_calls,
        reasoning,
        usage: v.get("usage").and_then(parse_usage),
        model: v
            .get("model")
            .and_then(Value::as_str)
            .unwrap_or(model)
            .to_string(),
        ..Default::default()
    })
}

#[async_trait]
impl ChatModel for OpenAiCompatible {
    fn model_name(&self) -> String {
        self.model.clone()
    }
    fn provider(&self) -> &'static str {
        self.provider
    }
    fn context_window(&self) -> Option<u64> {
        self.context_window
    }

    async fn chat(
        &self,
        req: ChatRequest,
        on_delta: DeltaCallback<'_>,
        cancel: &CancellationToken,
    ) -> Result<ChatResponse, LlmError> {
        if !req.built_in.is_empty() {
            return crate::responses::chat(self, req, on_delta, cancel).await;
        }
        let rb = self.request(&self.build_body(&req));
        complete(rb, req.stream, &self.model, on_delta, cancel).await
    }
}

/// Sends a Chat Completions request and reads its answer, whole or streamed.
pub(crate) async fn complete(
    rb: reqwest::RequestBuilder,
    stream: bool,
    model: &str,
    on_delta: DeltaCallback<'_>,
    cancel: &CancellationToken,
) -> Result<ChatResponse, LlmError> {
    let resp = tokio::select! {
        _ = cancel.cancelled() => return Err(LlmError::Aborted),
        r = rb.send() => r?,
    };
    if !resp.status().is_success() {
        return Err(provider_error(resp).await);
    }
    if !stream {
        let v: Value = resp.json().await?;
        return parse_response(&v, model);
    }
    let mut content = String::new();
    let mut reasoning = String::new();
    let mut usage = None;
    let mut model = model.to_string();
    // index -> (id, name, arguments)
    let mut calls: BTreeMap<u64, (String, String, String)> = BTreeMap::new();
    for_each_line(resp, cancel, |line| {
        let Some(data) = sse_data(line) else {
            return Ok(true);
        };
        if data == "[DONE]" {
            return Ok(false);
        }
        let Ok(v) = serde_json::from_str::<Value>(data) else {
            return Ok(true);
        };
        if let Some(err) = v.get("error") {
            return Err(LlmError::Provider {
                status: 500,
                message: err
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("stream error")
                    .to_string(),
            });
        }
        if let Some(m) = v.get("model").and_then(Value::as_str) {
            model = m.to_string();
        }
        if let Some(u) = v.get("usage").filter(|u| !u.is_null()) {
            usage = parse_usage(u);
        }
        if let Some(delta) = v.pointer("/choices/0/delta") {
            if let Some(t) = delta.get("content").and_then(Value::as_str) {
                if !t.is_empty() {
                    content.push_str(t);
                    on_delta(StreamDelta::Token(t.to_string()));
                }
            }
            if let Some(t) = delta
                .get("reasoning_content")
                .or_else(|| delta.get("reasoning"))
                .and_then(Value::as_str)
            {
                if !t.is_empty() {
                    reasoning.push_str(t);
                    on_delta(StreamDelta::Thinking(t.to_string()));
                }
            }
            if let Some(tcs) = delta.get("tool_calls").and_then(Value::as_array) {
                for tc in tcs {
                    let idx = tc.get("index").and_then(Value::as_u64).unwrap_or(0);
                    let e = calls.entry(idx).or_default();
                    if let Some(id) = tc.get("id").and_then(Value::as_str) {
                        e.0 = id.to_string();
                    }
                    if let Some(n) = tc.pointer("/function/name").and_then(Value::as_str) {
                        e.1.push_str(n);
                    }
                    if let Some(a) = tc.pointer("/function/arguments").and_then(Value::as_str) {
                        e.2.push_str(a);
                    }
                }
            }
        }
        Ok(true)
    })
    .await?;
    let tool_calls = calls
        .into_values()
        .map(|(id, name, args)| ToolCall {
            id: if id.is_empty() {
                format!("call_{}", uuid::Uuid::new_v4().simple())
            } else {
                id
            },
            name,
            arguments: parse_arguments(&args),
        })
        .collect();
    Ok(ChatResponse {
        content,
        tool_calls,
        reasoning: (!reasoning.is_empty()).then_some(reasoning),
        usage,
        model,
        ..Default::default()
    })
}

/// Lists the models of an OpenAI-compatible endpoint (`GET /models`).
pub async fn list_models(base_url: &str, api_key: Option<&str>) -> Result<Vec<String>, LlmError> {
    let mut rb = http_client().get(format!("{}/models", base_url.trim_end_matches('/')));
    if let Some(k) = api_key.filter(|k| !k.is_empty()) {
        rb = rb.bearer_auth(k);
    }
    let resp = rb.send().await?;
    if !resp.status().is_success() {
        return Err(provider_error(resp).await);
    }
    let v: Value = resp.json().await?;
    let mut out: Vec<String> = v
        .get("data")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|m| m.get("id").and_then(Value::as_str).map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    out.sort();
    Ok(out)
}

/// Builds the extra HTTP headers stored as JSON in `baseOptions`.
pub fn headers_from_base_options(cfg: &Map<String, Value>) -> Vec<(String, String)> {
    let raw = match cfg.get("baseOptions") {
        Some(Value::String(s)) if !s.trim().is_empty() => serde_json::from_str::<Value>(s).ok(),
        Some(v @ Value::Object(_)) => Some(v.clone()),
        _ => None,
    };
    raw.and_then(|v| v.get("headers").cloned().or(Some(v)))
        .and_then(|v| v.as_object().cloned())
        .map(|m| {
            m.into_iter()
                .map(|(k, v)| (k, crate::providers::value_text(&v)))
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ChatMessage, ToolSpec};

    #[test]
    fn body_contains_tools_and_schema() {
        let m = OpenAiCompatible::new(
            "chatOpenAI",
            "https://api.openai.com/v1/",
            Some("k".into()),
            "gpt-4o-mini",
        );
        let req = ChatRequest {
            messages: vec![ChatMessage::system("s"), ChatMessage::user("u")],
            tools: vec![ToolSpec {
                name: "t".into(),
                description: "d".into(),
                parameters: json!({"type":"object"}),
            }],
            response_schema: Some(json!({"type":"object"})),
            stream: true,
            ..Default::default()
        };
        let b = m.build_body(&req);
        assert_eq!(b["tools"][0]["function"]["name"], "t");
        assert_eq!(b["response_format"]["type"], "json_schema");
        assert_eq!(b["stream_options"]["include_usage"], true);
        assert_eq!(m.url(), "https://api.openai.com/v1/chat/completions");
    }

    #[test]
    fn parse_tool_call_response() {
        let v = json!({"model":"m","choices":[{"message":{"content":null,"tool_calls":[{"id":"c1","function":{"name":"add","arguments":"{\"a\":1}"}}]}}],"usage":{"prompt_tokens":3,"completion_tokens":2,"total_tokens":5}});
        let r = parse_response(&v, "m").unwrap();
        assert_eq!(r.tool_calls[0].arguments["a"], 1);
        assert_eq!(r.usage.unwrap().total_tokens, 5);
    }
}
