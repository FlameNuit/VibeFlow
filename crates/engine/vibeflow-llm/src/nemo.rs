//! NeMo Guardrails server: `POST {base}/v1/chat/completions` with a `config_id`. The rails and the
//! model are chosen by the configuration of that server; it neither streams nor calls tools here.

use crate::{
    ChatModel, ChatRequest, ChatResponse, DeltaCallback, LlmError, Role, StreamDelta, http_client,
    provider_error,
};
use async_trait::async_trait;
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

pub struct NemoGuardrails {
    pub base_url: String,
    pub configuration: String,
}

#[async_trait]
impl ChatModel for NemoGuardrails {
    fn model_name(&self) -> String {
        self.configuration.clone()
    }
    fn provider(&self) -> &'static str {
        "chatNemoGuardrails"
    }

    async fn chat(
        &self,
        req: ChatRequest,
        on_delta: DeltaCallback<'_>,
        cancel: &CancellationToken,
    ) -> Result<ChatResponse, LlmError> {
        if !req.tools.is_empty() {
            return Err(LlmError::Config(
                "NeMo Guardrails cannot call tools: remove them or choose another model".into(),
            ));
        }
        let messages: Vec<Value> = req
            .messages
            .iter()
            .map(|m| {
                let role = if m.role == Role::Tool {
                    Role::User
                } else {
                    m.role
                };
                json!({"role": role.as_str(), "content": m.content})
            })
            .collect();
        let rb = http_client()
            .post(format!(
                "{}/v1/chat/completions",
                self.base_url.trim_end_matches('/')
            ))
            .json(&json!({"config_id": self.configuration, "messages": messages}));
        let resp = tokio::select! {
            _ = cancel.cancelled() => return Err(LlmError::Aborted),
            r = rb.send() => r?,
        };
        if !resp.status().is_success() {
            return Err(provider_error(resp).await);
        }
        let v: Value = resp.json().await?;
        // Recent servers answer like OpenAI.
        let content = v["messages"]
            .as_array()
            .map(|a| {
                let texts = a.iter().filter_map(|m| m["content"].as_str());
                texts.collect::<Vec<_>>().join("\n")
            })
            .or_else(|| {
                let c = v.pointer("/choices/0/message/content")?;
                c.as_str().map(str::to_string)
            })
            .ok_or_else(|| LlmError::InvalidResponse(v.to_string()))?;
        if req.stream && !content.is_empty() {
            on_delta(StreamDelta::Token(content.clone()));
        }
        Ok(ChatResponse {
            content,
            model: self.configuration.clone(),
            ..Default::default()
        })
    }
}
