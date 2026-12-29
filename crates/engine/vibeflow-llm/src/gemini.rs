//! Google Gemini (`generateContent` / `streamGenerateContent?alt=sse`).

use crate::sse::{for_each_line, sse_data};
use crate::{
    ChatModel, ChatRequest, ChatResponse, DeltaCallback, LlmError, Role, StreamDelta, ToolCall,
    Usage, http_client, provider_error,
};
use async_trait::async_trait;
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

#[derive(Debug, Clone)]
pub struct Gemini {
    pub base_url: String,
    pub api_key: String,
    pub model: String,
    pub temperature: Option<f64>,
    pub max_output_tokens: Option<u64>,
    pub top_p: Option<f64>,
    pub top_k: Option<u64>,
    pub thinking_budget: Option<i64>,
    /// `LOW`, `MEDIUM`, `HIGH` (Gemini 3).
    pub thinking_level: String,
    /// Vertex AI: `api_key` is an access token.
    pub vertex: bool,
}

impl Gemini {
    pub fn new(api_key: &str, model: &str) -> Self {
        Self {
            base_url: "https://generativelanguage.googleapis.com/v1beta".into(),
            api_key: api_key.into(),
            model: model.into(),
            temperature: None,
            max_output_tokens: None,
            top_p: None,
            top_k: None,
            thinking_budget: None,
            thinking_level: String::new(),
            vertex: false,
        }
    }

    pub fn build_body(&self, req: &ChatRequest) -> Value {
        let mut system = Vec::new();
        let mut contents = Vec::new();
        for m in &req.messages {
            match m.role {
                Role::System => system.push(m.content.clone()),
                Role::User => {
                    let mut parts = vec![];
                    if m.images.is_empty() || !m.content.trim().is_empty() {
                        parts.push(json!({"text": m.content}));
                    }
                    for i in &m.images {
                        if let Some(d) = &i.data {
                            parts.push(json!({"inlineData": {"mimeType": i.mime, "data": d}}));
                        }
                    }
                    contents.push(json!({"role": "user", "parts": parts}));
                }
                Role::Assistant => {
                    let mut parts = Vec::new();
                    if !m.content.is_empty() {
                        parts.push(json!({"text": m.content}));
                    }
                    for c in &m.tool_calls {
                        parts.push(json!({"functionCall": {"name": c.name, "args": c.arguments}}));
                    }
                    contents.push(json!({"role": "model", "parts": parts}));
                }
                Role::Tool => contents.push(json!({"role": "user", "parts": [{"functionResponse": {
                    "name": m.name.clone().unwrap_or_default(), "response": {"content": m.content}}}]})),
            }
        }
        let mut cfg = serde_json::Map::new();
        if let Some(t) = self.temperature {
            cfg.insert("temperature".into(), json!(t));
        }
        if let Some(t) = self.max_output_tokens {
            cfg.insert("maxOutputTokens".into(), json!(t));
        }
        if let Some(t) = self.top_p {
            cfg.insert("topP".into(), json!(t));
        }
        if let Some(t) = self.top_k {
            cfg.insert("topK".into(), json!(t));
        }
        // The two settings exclude each other: the level is the one of the recent models.
        if !self.thinking_level.is_empty() {
            let t = json!({"thinkingLevel": self.thinking_level});
            cfg.insert("thinkingConfig".into(), t);
        } else if let Some(t) = self.thinking_budget {
            cfg.insert("thinkingConfig".into(), json!({"thinkingBudget": t}));
        }
        match &req.response_schema {
            Some(Value::Null) => {
                cfg.insert("responseMimeType".into(), json!("application/json"));
            }
            Some(_) => {
                cfg.insert("responseMimeType".into(), json!("application/json"));
            }
            None => {}
        }
        let mut body = json!({"contents": contents, "generationConfig": cfg});
        if !system.is_empty() {
            body["systemInstruction"] = json!({"parts": [{"text": system.join("\n\n")}]});
        }
        if !req.tools.is_empty() {
            body["tools"] = json!([{"functionDeclarations": req.tools.iter().map(|t| json!({
                "name": t.name, "description": t.description, "parameters": t.parameters})).collect::<Vec<_>>()}]);
        }
        body
    }
}

fn absorb(v: &Value, out: &mut ChatResponse, on_delta: &mut (dyn FnMut(StreamDelta) + Send)) {
    for part in v
        .pointer("/candidates/0/content/parts")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
    {
        if let Some(t) = part.get("text").and_then(Value::as_str) {
            if part.get("thought").and_then(Value::as_bool) == Some(true) {
                out.reasoning.get_or_insert_with(String::new).push_str(t);
                on_delta(StreamDelta::Thinking(t.into()));
            } else {
                out.content.push_str(t);
                on_delta(StreamDelta::Token(t.into()));
            }
        }
        if let Some(fc) = part.get("functionCall") {
            out.tool_calls.push(ToolCall {
                id: format!("call_{}", uuid::Uuid::new_v4().simple()),
                name: fc["name"].as_str().unwrap_or_default().into(),
                arguments: fc.get("args").cloned().unwrap_or(json!({})),
            });
        }
    }
    if let Some(u) = v.get("usageMetadata") {
        let i = u
            .get("promptTokenCount")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let o = u
            .get("candidatesTokenCount")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        out.usage = Some(Usage {
            input_tokens: i,
            output_tokens: o,
            total_tokens: u
                .get("totalTokenCount")
                .and_then(Value::as_u64)
                .unwrap_or(i + o),
        });
    }
}

#[async_trait]
impl ChatModel for Gemini {
    fn model_name(&self) -> String {
        self.model.clone()
    }
    fn provider(&self) -> &'static str {
        if self.vertex {
            "chatGoogleVertexAI"
        } else {
            "chatGoogleGenerativeAI"
        }
    }
    fn context_window(&self) -> Option<u64> {
        Some(1_000_000)
    }

    async fn chat(
        &self,
        req: ChatRequest,
        on_delta: DeltaCallback<'_>,
        cancel: &CancellationToken,
    ) -> Result<ChatResponse, LlmError> {
        crate::refuse_addresses(&req, "Gemini")?;
        let body = self.build_body(&req);
        let url = if req.stream {
            format!(
                "{}/models/{}:streamGenerateContent?alt=sse",
                self.base_url, self.model
            )
        } else {
            format!("{}/models/{}:generateContent", self.base_url, self.model)
        };
        let rb = http_client().post(url).json(&body);
        let rb = if self.vertex {
            rb.bearer_auth(&self.api_key)
        } else {
            rb.header("x-goog-api-key", &self.api_key)
        };
        let resp = tokio::select! {
            _ = cancel.cancelled() => return Err(LlmError::Aborted),
            r = rb.send() => r?,
        };
        if !resp.status().is_success() {
            return Err(provider_error(resp).await);
        }
        let mut out = ChatResponse {
            model: self.model.clone(),
            ..Default::default()
        };
        if !req.stream {
            let v: Value = resp.json().await?;
            absorb(&v, &mut out, &mut |_| {});
            return Ok(out);
        }
        for_each_line(resp, cancel, |line| {
            if let Some(data) = sse_data(line) {
                if let Ok(v) = serde_json::from_str::<Value>(data) {
                    absorb(&v, &mut out, on_delta);
                }
            }
            Ok(true)
        })
        .await?;
        Ok(out)
    }
}
