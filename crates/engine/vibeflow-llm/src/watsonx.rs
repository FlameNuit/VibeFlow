//! IBM watsonx.ai: text chat (messages and events in the OpenAI form) and embeddings. An IAM key is
//! exchanged for an access token.

use crate::embeddings::{Embeddings, to_vec};
use crate::openai::{OpenAiCompatible, complete};
use crate::providers::value_text;
use crate::{
    ChatModel, ChatRequest, ChatResponse, DeltaCallback, LlmError, http_client, provider_error,
    tokens,
};
use async_trait::async_trait;
use serde_json::{Map, Value, json};
use tokio_util::sync::CancellationToken;

const IAM: &str = "https://iam.cloud.ibm.com/identity/token";

#[derive(Debug, Clone)]
pub struct Access {
    pub service: String,
    pub version: String,
    pub project: String,
    api_key: String,
    bearer: String,
    pub iam: String,
}

impl Access {
    pub fn new(cred: &Map<String, Value>) -> Result<Self, LlmError> {
        let get = |k: &str| {
            cred.get(k)
                .map(value_text)
                .map(|s| s.trim().to_string())
                .unwrap_or_default()
        };
        let need = |k: &str, label: &str| {
            Some(get(k)).filter(|v| !v.is_empty()).ok_or_else(|| {
                LlmError::Config(format!("IBM watsonx: the credential has no {label}"))
            })
        };
        let mut a = Self {
            service: need("serviceUrl", "Service URL")?,
            version: need("version", "Version")?,
            project: need("projectId", "Project ID")?,
            api_key: get("watsonxAIApikey"),
            bearer: get("watsonxAIBearerToken"),
            iam: IAM.into(),
        };
        // The chosen type decides when both are filled.
        if get("watsonxAIAuthType") == "iam" && !a.api_key.is_empty() {
            a.bearer.clear();
        }
        if a.api_key.is_empty() && a.bearer.is_empty() {
            return Err(LlmError::Config(
                "IBM watsonx: the credential has neither an API key nor a bearer token".into(),
            ));
        }
        Ok(a)
    }

    async fn token(&self) -> Result<String, LlmError> {
        if !self.bearer.is_empty() {
            return Ok(self.bearer.clone());
        }
        let id = format!("ibm {} {}", self.iam, self.api_key);
        if let Some(t) = tokens::get(&id) {
            return Ok(t);
        }
        let resp = http_client()
            .post(&self.iam)
            .form(&[
                ("grant_type", "urn:ibm:params:oauth:grant-type:apikey"),
                ("apikey", &self.api_key),
            ])
            .send()
            .await?;
        if !resp.status().is_success() {
            return Err(provider_error(resp).await);
        }
        let v: Value = resp.json().await?;
        let token = v["access_token"]
            .as_str()
            .ok_or_else(|| LlmError::InvalidResponse("IBM Cloud gave no access token".into()))?;
        tokens::put(id, token, v["expires_in"].as_u64().unwrap_or(3600));
        Ok(token.to_string())
    }

    async fn post(&self, path: &str, body: &Value) -> Result<reqwest::RequestBuilder, LlmError> {
        Ok(http_client()
            .post(format!(
                "{}/ml/v1/text/{path}",
                self.service.trim_end_matches('/')
            ))
            .query(&[("version", &self.version)])
            .bearer_auth(self.token().await?)
            .json(body))
    }
}

pub struct WatsonxChat {
    pub access: Access,
    /// Model and settings.
    pub inner: OpenAiCompatible,
}

#[async_trait]
impl ChatModel for WatsonxChat {
    fn model_name(&self) -> String {
        self.inner.model.clone()
    }
    fn provider(&self) -> &'static str {
        "chatIBMWatsonx"
    }

    async fn chat(
        &self,
        req: ChatRequest,
        on_delta: DeltaCallback<'_>,
        cancel: &CancellationToken,
    ) -> Result<ChatResponse, LlmError> {
        let mut body = self.inner.build_body(&req);
        if let Some(o) = body.as_object_mut() {
            for k in ["model", "stream", "stream_options"] {
                o.remove(k);
            }
            o.insert("model_id".into(), json!(self.inner.model));
            o.insert("project_id".into(), json!(self.access.project));
        }
        let path = if req.stream { "chat_stream" } else { "chat" };
        let rb = tokio::select! {
            _ = cancel.cancelled() => return Err(LlmError::Aborted),
            r = self.access.post(path, &body) => r?,
        };
        complete(rb, req.stream, &self.inner.model, on_delta, cancel).await
    }
}

pub struct WatsonxEmbeddings {
    pub access: Access,
    pub model: String,
    pub truncate: Option<u64>,
}

#[async_trait]
impl Embeddings for WatsonxEmbeddings {
    async fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, LlmError> {
        let mut body =
            json!({"model_id": self.model, "project_id": self.access.project, "inputs": texts});
        if let Some(n) = self.truncate {
            body["parameters"] = json!({"truncate_input_tokens": n});
        }
        let resp = self.access.post("embeddings", &body).await?.send().await?;
        if !resp.status().is_success() {
            return Err(provider_error(resp).await);
        }
        let v: Value = resp.json().await?;
        Ok(v["results"]
            .as_array()
            .map(|a| a.iter().map(|r| to_vec(r.get("embedding"))).collect())
            .unwrap_or_default())
    }
}
