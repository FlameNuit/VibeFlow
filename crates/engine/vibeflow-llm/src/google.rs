//! Google Cloud Vertex AI: access token of a service account, Gemini and Claude models, embeddings.

use crate::anthropic::Anthropic;
use crate::embeddings::{Embeddings, to_vec};
use crate::gemini::Gemini;
use crate::providers::value_text;
use crate::{
    ChatModel, ChatRequest, ChatResponse, DeltaCallback, LlmError, http_client, provider_error,
    tokens,
};
use async_trait::async_trait;
use serde_json::{Map, Value, json};
use std::time::{SystemTime, UNIX_EPOCH};
use tokio_util::sync::CancellationToken;

const SCOPE: &str = "https://www.googleapis.com/auth/cloud-platform";
const TOKEN: &str = "https://oauth2.googleapis.com/token";

/// Credential « Google Vertex Auth »: the JSON file of a service account, or the one that `gcloud`
/// writes for a user.
#[derive(Clone)]
pub struct Account {
    file: Value,
    pub project: String,
}

impl Account {
    pub fn new(cred: &Map<String, Value>) -> Result<Self, LlmError> {
        let get = |k: &str| {
            cred.get(k)
                .map(value_text)
                .map(|s| s.trim().to_string())
                .unwrap_or_default()
        };
        let bad = |m: &str| LlmError::Config(format!("Google Vertex AI: {m}"));
        let mut text = get("googleApplicationCredential");
        let path = get("googleApplicationCredentialFilePath");
        if text.is_empty() && !path.is_empty() {
            text = std::fs::read_to_string(&path)
                .map_err(|_| bad("the credential file cannot be read on the server"))?;
        }
        if text.is_empty() {
            return Err(bad(
                "connect a credential with the JSON of a service account",
            ));
        }
        // The content is never shown: it holds a private key.
        let file: Value = serde_json::from_str(&text)
            .ok()
            .filter(Value::is_object)
            .ok_or_else(|| bad("the credential is not a JSON object"))?;
        let project = [
            get("projectID"),
            file["project_id"].as_str().unwrap_or("").into(),
            file["quota_project_id"].as_str().unwrap_or("").into(),
        ]
        .into_iter()
        .find(|p| !p.is_empty())
        .ok_or_else(|| bad("the credential has no Project ID"))?;
        Ok(Self { file, project })
    }

    pub async fn token(&self) -> Result<String, LlmError> {
        let get = |k: &str| self.file[k].as_str().unwrap_or("");
        let uri = Some(get("token_uri"))
            .filter(|u| !u.is_empty())
            .unwrap_or(TOKEN);
        let user = get("type") == "authorized_user";
        let secret = get(if user { "refresh_token" } else { "private_key" });
        let id = format!("google {uri} {} {secret}", get("client_email"));
        if let Some(t) = tokens::get(&id) {
            return Ok(t);
        }
        let assertion;
        let form = if user {
            vec![
                ("grant_type", "refresh_token"),
                ("client_id", get("client_id")),
                ("client_secret", get("client_secret")),
                ("refresh_token", secret),
            ]
        } else {
            assertion = signed(get("client_email"), get("private_key_id"), secret, uri)?;
            vec![
                ("grant_type", "urn:ietf:params:oauth:grant-type:jwt-bearer"),
                ("assertion", assertion.as_str()),
            ]
        };
        let resp = http_client().post(uri).form(&form).send().await?;
        if !resp.status().is_success() {
            return Err(provider_error(resp).await);
        }
        let v: Value = resp.json().await?;
        let token = v["access_token"]
            .as_str()
            .ok_or_else(|| LlmError::InvalidResponse("Google Cloud gave no access token".into()))?;
        tokens::put(id, token, v["expires_in"].as_u64().unwrap_or(3600));
        Ok(token.to_string())
    }
}

fn signed(email: &str, key_id: &str, pem: &str, uri: &str) -> Result<String, LlmError> {
    use jsonwebtoken::{Algorithm, EncodingKey, Header, encode};
    let bad = || LlmError::Config("Google Vertex AI: the private key is not valid".into());
    let key = EncodingKey::from_rsa_pem(pem.as_bytes()).map_err(|_| bad())?;
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let mut header = Header::new(Algorithm::RS256);
    header.kid = Some(key_id.to_string()).filter(|k| !k.is_empty());
    let claims = json!({"iss": email, "scope": SCOPE, "aud": uri, "iat": now, "exp": now + 3600});
    encode(&header, &claims, &key).map_err(|_| bad())
}

/// `https://…/v1/projects/<project>/locations/<region>`. `base` replaces the address of Google.
pub fn location(base: &str, project: &str, region: &str) -> Result<String, LlmError> {
    let region = if region.is_empty() {
        "us-central1"
    } else {
        region
    };
    // The region is part of the address that receives the token.
    let plain = |s: &str, more: &str| {
        s.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || more.contains(c))
    };
    if !plain(region, "") || !plain(project, ".:_") {
        return Err(LlmError::Config(
            "Google Vertex AI: the region or the project is not valid".into(),
        ));
    }
    let host = match (base, region) {
        ("", "global") => "https://aiplatform.googleapis.com".to_string(),
        ("", r) => format!("https://{r}-aiplatform.googleapis.com"),
        (b, _) => b.trim_end_matches('/').to_string(),
    };
    Ok(format!("{host}/v1/projects/{project}/locations/{region}"))
}

pub enum VertexModel {
    Gemini(Gemini),
    Claude(Anthropic),
}

pub struct VertexChat {
    pub account: Account,
    pub model: VertexModel,
}

#[async_trait]
impl ChatModel for VertexChat {
    fn model_name(&self) -> String {
        match &self.model {
            VertexModel::Gemini(m) => m.model.clone(),
            VertexModel::Claude(m) => m.model.clone(),
        }
    }
    fn provider(&self) -> &'static str {
        "chatGoogleVertexAI"
    }
    fn context_window(&self) -> Option<u64> {
        match &self.model {
            VertexModel::Gemini(m) => m.context_window(),
            VertexModel::Claude(m) => m.context_window(),
        }
    }

    async fn chat(
        &self,
        req: ChatRequest,
        on_delta: DeltaCallback<'_>,
        cancel: &CancellationToken,
    ) -> Result<ChatResponse, LlmError> {
        let token = tokio::select! {
            _ = cancel.cancelled() => return Err(LlmError::Aborted),
            t = self.account.token() => t?,
        };
        match &self.model {
            VertexModel::Gemini(m) => {
                let mut m = m.clone();
                m.api_key = token;
                m.chat(req, on_delta, cancel).await
            }
            VertexModel::Claude(m) => {
                let mut m = m.clone();
                m.api_key = token;
                m.chat(req, on_delta, cancel).await
            }
        }
    }
}

pub struct VertexEmbeddings {
    pub account: Account,
    /// See [`location`].
    pub location: String,
    pub model: String,
}

#[async_trait]
impl Embeddings for VertexEmbeddings {
    async fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, LlmError> {
        let instances: Vec<Value> = texts.iter().map(|t| json!({"content": t})).collect();
        let resp = http_client()
            .post(format!(
                "{}/publishers/google/models/{}:predict",
                self.location, self.model
            ))
            .bearer_auth(self.account.token().await?)
            .json(&json!({"instances": instances}))
            .send()
            .await?;
        if !resp.status().is_success() {
            return Err(provider_error(resp).await);
        }
        let v: Value = resp.json().await?;
        Ok(v["predictions"]
            .as_array()
            .map(|a| {
                a.iter()
                    .map(|p| to_vec(p.pointer("/embeddings/values")))
                    .collect()
            })
            .unwrap_or_default())
    }
}
