//! # vibeflow-llm
//!
//! Home-made LLM abstraction (ADR-06): a [`ChatModel`] trait with streaming and tool calls, and
//! provider adapters speaking the providers' REST APIs directly:
//!
//! | Adapter | Node names |
//! |---|---|
//! | [`openai::OpenAiCompatible`] | `chatOpenAI`, `chatOpenAICustom`, `azureChatOpenAI`, `chatOpenRouter`, `chatDeepseek`, `groqChat`, `chatMistralAI`, `chatTogetherAI`, `chatFireworks`, `chatXAI`, `chatCerebras`, `chatSambanova`, `chatNvidiaNIM`, `chatLitellm`, `chatLocalAI`, `chatPerplexity`, `chatCometAPI`, `chatAlibabaTongyi` |
//! | [`responses`] | `chatOpenAI` with the tools that OpenAI runs itself |
//! | [`ollama::Ollama`] | `chatOllama` |
//! | [`anthropic::Anthropic`] | `chatAnthropic` |
//! | [`gemini::Gemini`] | `chatGoogleGenerativeAI` |
//! | [`openai::OpenAiCompatible`] | `chatCohere`, `chatHuggingFace`, `chatCloudflareWorkersAI` |
//! | [`aws::BedrockChat`] | `awsChatBedrock` |
//! | [`google::VertexChat`] | `chatGoogleVertexAI` |
//! | [`watsonx::WatsonxChat`] | `chatIBMWatsonx` |
//! | [`nemo::NemoGuardrails`] | `chatNemoGuardrails` |
//! | [`mock::MockChat`] | `vibeflowMockChat` (tests, parity scenarios with a simulated LLM) |
//!
//! The engine never depends on a provider SDK: everything goes through this crate.

pub mod anthropic;
pub mod aws;
#[cfg(test)]
mod cloud_tests;
pub mod embeddings;
pub mod gemini;
pub mod google;
pub mod mock;
pub mod nemo;
pub mod ollama;
pub mod openai;
pub mod providers;
pub mod responses;
mod sse;
pub mod watsonx;

pub use providers::{ProviderKind, create_chat_model, provider_for, reads_images, takes_images};

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use tokio_util::sync::CancellationToken;

#[derive(Debug, thiserror::Error)]
pub enum LlmError {
    #[error("{0}")]
    Config(String),
    #[error("{status} {message}")]
    Provider { status: u16, message: String },
    #[error("Request failed: {0}")]
    Network(String),
    #[error("Aborted")]
    Aborted,
    #[error("Invalid response: {0}")]
    InvalidResponse(String),
}

impl From<reqwest::Error> for LlmError {
    fn from(e: reqwest::Error) -> Self {
        if e.is_connect()
            && let Some(u) = e.url()
        {
            return LlmError::Network(format!(
                "unable to reach {}. Check that the service is running and that the address is right.",
                u.origin().ascii_serialization()
            ));
        }
        LlmError::Network(e.to_string())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    System,
    User,
    Assistant,
    Tool,
}

impl Role {
    pub fn parse(s: &str) -> Role {
        match s {
            "system" | "developer" => Role::System,
            "assistant" | "ai" | "apiMessage" => Role::Assistant,
            "tool" | "function" => Role::Tool,
            _ => Role::User,
        }
    }
    pub fn as_str(&self) -> &'static str {
        match self {
            Role::System => "system",
            Role::User => "user",
            Role::Assistant => "assistant",
            Role::Tool => "tool",
        }
    }
}

/// An image attached to a user message: content, address, or file kept by the server.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ImagePart {
    pub mime: String,
    /// Base64 without the `data:` prefix.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// File of the conversation (`<chat id>/<name>`). The history and the traces keep only this
    /// reference; the content is read just before the call.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
}

/// For the providers that only receive contents: an address would be lost without a message.
pub(crate) fn refuse_addresses(req: &ChatRequest, provider: &str) -> Result<(), LlmError> {
    let remote = |i: &ImagePart| i.data.is_none() && i.url.is_some();
    if req.messages.iter().any(|m| m.images.iter().any(remote)) {
        return Err(LlmError::Config(format!(
            "{provider} cannot read an image from its address: attach the file instead"
        )));
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub arguments: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChatMessage {
    pub role: Role,
    pub content: String,
    #[serde(default)]
    pub images: Vec<ImagePart>,
    #[serde(default)]
    pub tool_calls: Vec<ToolCall>,
    #[serde(default)]
    pub tool_call_id: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
    /// Answer as the provider gave it, for the providers that want it back ([`responses`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub provider_items: Vec<Value>,
}

impl ChatMessage {
    pub fn new(role: Role, content: impl Into<String>) -> Self {
        Self {
            role,
            content: content.into(),
            images: vec![],
            tool_calls: vec![],
            tool_call_id: None,
            name: None,
            provider_items: vec![],
        }
    }
    pub fn system(c: impl Into<String>) -> Self {
        Self::new(Role::System, c)
    }
    pub fn user(c: impl Into<String>) -> Self {
        Self::new(Role::User, c)
    }
    pub fn assistant(c: impl Into<String>) -> Self {
        Self::new(Role::Assistant, c)
    }
    pub fn tool_result(id: &str, name: &str, content: impl Into<String>) -> Self {
        let mut m = Self::new(Role::Tool, content);
        m.tool_call_id = Some(id.into());
        m.name = Some(name.into());
        m
    }
}

/// Tool made available to the model.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolSpec {
    pub name: String,
    pub description: String,
    /// JSON schema of the arguments.
    pub parameters: Value,
}

#[derive(Debug, Clone, Default)]
pub struct ChatRequest {
    pub messages: Vec<ChatMessage>,
    pub tools: Vec<ToolSpec>,
    /// Tools that the provider runs itself ([`responses::BUILT_IN`]).
    pub built_in: Vec<String>,
    /// JSON schema the answer must follow (structured output); `Some(Value::Null)` = plain JSON mode.
    pub response_schema: Option<Value>,
    pub stream: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct Usage {
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub total_tokens: u64,
}

/// Use of a tool that the provider ran itself.
#[derive(Debug, Clone, PartialEq)]
pub struct BuiltInUse {
    pub tool: String,
    pub input: Value,
    pub output: String,
}

/// File made by a tool of the provider: its content, or why it could not be read.
#[derive(Debug, Clone, PartialEq)]
pub struct ProducedFile {
    pub name: String,
    pub data: Result<Vec<u8>, String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ChatResponse {
    pub content: String,
    pub tool_calls: Vec<ToolCall>,
    pub reasoning: Option<String>,
    pub usage: Option<Usage>,
    pub model: String,
    pub built_in_uses: Vec<BuiltInUse>,
    pub files: Vec<ProducedFile>,
    /// See [`ChatMessage::provider_items`]; empty without a tool call.
    pub provider_items: Vec<Value>,
}

/// Incremental output of a streamed call.
#[derive(Debug, Clone, PartialEq)]
pub enum StreamDelta {
    Token(String),
    Thinking(String),
}

/// Callback receiving the streamed deltas.
pub type DeltaCallback<'a> = &'a mut (dyn FnMut(StreamDelta) + Send);

#[async_trait]
pub trait ChatModel: Send + Sync {
    /// Model identifier (for usage metadata and monitoring).
    fn model_name(&self) -> String;
    /// Provider node name (`chatOpenAI`, …).
    fn provider(&self) -> &'static str;
    /// Maximum context window when known (AI monitoring of the ChatBot).
    fn context_window(&self) -> Option<u64> {
        None
    }
    async fn chat(
        &self,
        req: ChatRequest,
        on_delta: DeltaCallback<'_>,
        cancel: &CancellationToken,
    ) -> Result<ChatResponse, LlmError>;
}

/// Reads a config value as string (`""` when absent).
pub fn cfg_str(cfg: &Map<String, Value>, key: &str) -> String {
    match cfg.get(key) {
        Some(Value::String(s)) => s.trim().to_string(),
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::Bool(b)) => b.to_string(),
        _ => String::new(),
    }
}

pub fn cfg_f64(cfg: &Map<String, Value>, key: &str) -> Option<f64> {
    match cfg.get(key) {
        Some(Value::Number(n)) => n.as_f64(),
        Some(Value::String(s)) if !s.trim().is_empty() => s.trim().parse().ok(),
        _ => None,
    }
}

pub fn cfg_bool(cfg: &Map<String, Value>, key: &str, default: bool) -> bool {
    match cfg.get(key) {
        Some(Value::Bool(b)) => *b,
        Some(Value::String(s)) if s == "true" => true,
        Some(Value::String(s)) if s == "false" => false,
        _ => default,
    }
}

/// Shared HTTP client for providers (`vibeflow-http-guard` role: one place for timeouts/proxy).
pub fn http_client() -> reqwest::Client {
    use std::sync::OnceLock;
    static C: OnceLock<reqwest::Client> = OnceLock::new();
    C.get_or_init(|| {
        reqwest::Client::builder()
            .user_agent(concat!("VibeFlow/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(std::time::Duration::from_secs(20))
            .build()
            .expect("http client")
    })
    .clone()
}

/// What a service gave for a key (access tokens above all), kept in memory until a few minutes
/// before its end.
pub(crate) mod tokens {
    use std::collections::HashMap;
    use std::sync::{LazyLock, Mutex, PoisonError};
    use std::time::{Duration, Instant};

    static KEPT: LazyLock<Mutex<HashMap<String, (String, Instant)>>> =
        LazyLock::new(Mutex::default);

    pub fn get(key: &str) -> Option<String> {
        let mut kept = KEPT.lock().unwrap_or_else(PoisonError::into_inner);
        kept.retain(|_, (_, end)| *end > Instant::now());
        kept.get(key).map(|(token, _)| token.clone())
    }

    pub fn put(key: String, token: &str, seconds: u64) {
        let end = Instant::now() + Duration::from_secs(seconds.saturating_sub(300));
        KEPT.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(key, (token.to_string(), end));
    }
}

/// Converts a non-success provider response into an [`LlmError`] with the provider message.
pub(crate) async fn provider_error(resp: reqwest::Response) -> LlmError {
    let status = resp.status().as_u16();
    let text = resp.text().await.unwrap_or_default();
    let message = serde_json::from_str::<Value>(&text)
        .ok()
        .and_then(|v| {
            v.pointer("/error/message")
                .or_else(|| v.pointer("/error"))
                .or_else(|| v.pointer("/message"))
                .or_else(|| v.pointer("/errors/0/message"))
                .or_else(|| v.pointer("/detail"))
                .map(|m| {
                    m.as_str()
                        .map(str::to_string)
                        .unwrap_or_else(|| m.to_string())
                })
        })
        .unwrap_or(text);
    LlmError::Provider { status, message }
}

/// Extracts the first JSON object of a text (structured output fallback when a model wraps JSON
/// in prose or a code fence).
pub fn extract_json(text: &str) -> Option<Value> {
    if let Ok(v) = serde_json::from_str::<Value>(text.trim()) {
        return Some(v);
    }
    let t = text.trim();
    let t = t
        .strip_prefix("```json")
        .or_else(|| t.strip_prefix("```"))
        .unwrap_or(t);
    let t = t.strip_suffix("```").unwrap_or(t);
    if let Ok(v) = serde_json::from_str::<Value>(t.trim()) {
        return Some(v);
    }
    let start = text.find('{')?;
    let end = text.rfind('}')?;
    serde_json::from_str(&text[start..=end]).ok()
}

/// Splits `<think>…</think>` reasoning emitted inline by some local models.
pub fn split_think(content: &str) -> (Option<String>, String) {
    if let Some(start) = content.find("<think>") {
        if let Some(end) = content.find("</think>") {
            let reasoning = content[start + 7..end].trim().to_string();
            let rest = format!("{}{}", &content[..start], &content[end + 8..])
                .trim()
                .to_string();
            return (Some(reasoning), rest);
        }
    }
    (None, content.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_extraction() {
        assert_eq!(extract_json("```json\n{\"a\":1}\n```").unwrap()["a"], 1);
        assert_eq!(extract_json("Sure: {\"b\":2} done").unwrap()["b"], 2);
        assert!(extract_json("nothing").is_none());
    }

    #[test]
    fn think_split() {
        let (r, c) = split_think("<think>hmm</think>Answer");
        assert_eq!(r.as_deref(), Some("hmm"));
        assert_eq!(c, "Answer");
    }

    #[test]
    fn roles() {
        assert_eq!(Role::parse("developer"), Role::System);
        assert_eq!(Role::parse("ai"), Role::Assistant);
    }
}
