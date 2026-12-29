//! Embedding models (document stores, agent knowledge): OpenAI-compatible services, Azure, Cohere,
//! Hugging Face, Ollama, Gemini, Vertex AI, watsonx, Bedrock, mock.

use crate::openai::headers_from_base_options;
use crate::providers::{azure_base, value_text};
use crate::{
    LlmError, aws, cfg_bool, cfg_f64, cfg_str, google, http_client, provider_error, watsonx,
};
use async_trait::async_trait;
use serde_json::{Map, Value, json};

#[async_trait]
pub trait Embeddings: Send + Sync {
    async fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, LlmError>;
}

/// Calls a model with as many texts as it accepts, a few calls at a time.
struct Batched<E> {
    inner: E,
    size: usize,
    strip: bool,
}

#[async_trait]
impl<E: Embeddings> Embeddings for Batched<E> {
    async fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, LlmError> {
        let stripped: Vec<String>;
        let texts = if self.strip {
            stripped = texts
                .iter()
                .map(|t| t.replace("\r\n", " ").replace('\n', " "))
                .collect();
            &stripped
        } else {
            texts
        };
        let mut out = Vec::with_capacity(texts.len());
        for group in texts.chunks(self.size * 4) {
            let calls = group.chunks(self.size).map(async |c| {
                let v = self.inner.embed(c).await?;
                // One missing vector would shift those of the next batches.
                if v.len() != c.len() {
                    return Err(LlmError::InvalidResponse(format!(
                        "{} vectors for {} texts",
                        v.len(),
                        c.len()
                    )));
                }
                Ok(v)
            });
            for v in futures::future::try_join_all(calls).await? {
                out.extend(v);
            }
        }
        Ok(out)
    }
}

/// `POST {base}/embeddings` in the OpenAI form.
#[derive(Default)]
pub struct OpenAiEmbeddings {
    pub base_url: String,
    pub api_key: Option<String>,
    pub model: String,
    /// Fields added to the body (`dimensions`…).
    pub extra: Map<String, Value>,
    pub headers: Vec<(String, String)>,
    pub timeout_ms: Option<u64>,
    /// Azure: `api-key` header and `api-version` parameter.
    pub azure_version: Option<String>,
}

#[async_trait]
impl Embeddings for OpenAiEmbeddings {
    async fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, LlmError> {
        let mut body = Map::new();
        if !self.model.is_empty() {
            body.insert("model".into(), json!(self.model));
        }
        body.insert("input".into(), json!(texts));
        body.extend(self.extra.clone());
        let mut rb = http_client()
            .post(format!(
                "{}/embeddings",
                self.base_url.trim_end_matches('/')
            ))
            .json(&body);
        if let Some(v) = &self.azure_version {
            rb = rb.query(&[("api-version", v)]);
        }
        if let Some(k) = self.api_key.as_ref().filter(|k| !k.is_empty()) {
            rb = if self.azure_version.is_some() {
                rb.header("api-key", k)
            } else {
                rb.bearer_auth(k)
            };
        }
        for (k, v) in &self.headers {
            rb = rb.header(k, v);
        }
        if let Some(ms) = self.timeout_ms {
            rb = rb.timeout(std::time::Duration::from_millis(ms));
        }
        let v = answer(rb).await?;
        let mut data = v["data"].as_array().cloned().unwrap_or_default();
        data.sort_by_key(|d| d["index"].as_u64().unwrap_or(0));
        Ok(data.iter().map(|d| to_vec(d.get("embedding"))).collect())
    }
}

async fn answer(rb: reqwest::RequestBuilder) -> Result<Value, LlmError> {
    let resp = rb.send().await?;
    if !resp.status().is_success() {
        return Err(provider_error(resp).await);
    }
    Ok(resp.json().await?)
}

pub struct CohereEmbeddings {
    pub base_url: String,
    pub api_key: String,
    pub model: String,
    pub input_type: String,
}

#[async_trait]
impl Embeddings for CohereEmbeddings {
    async fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, LlmError> {
        let rb = http_client()
            .post(format!("{}/v2/embed", self.base_url))
            .bearer_auth(&self.api_key)
            .json(&json!({"model": self.model, "texts": texts, "input_type": self.input_type, "embedding_types": ["float"]}));
        Ok(list(answer(rb).await?.pointer("/embeddings/float")))
    }
}

/// Feature extraction of Hugging Face: `url` is the one of the model or of a dedicated endpoint.
pub struct HuggingFaceEmbeddings {
    pub url: String,
    pub api_key: Option<String>,
}

#[async_trait]
impl Embeddings for HuggingFaceEmbeddings {
    async fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, LlmError> {
        let mut rb = http_client()
            .post(&self.url)
            .json(&json!({"inputs": texts}));
        if let Some(k) = &self.api_key {
            rb = rb.bearer_auth(k);
        }
        let v = answer(rb).await?;
        if v.pointer("/0/0").is_some_and(Value::is_array) {
            return Err(LlmError::Config(
                "this Hugging Face model gives one vector per token: choose a sentence embedding model"
                    .into(),
            ));
        }
        Ok(list(Some(&v)))
    }
}

fn list(v: Option<&Value>) -> Vec<Vec<f32>> {
    v.and_then(Value::as_array)
        .map(|a| a.iter().map(|x| to_vec(Some(x))).collect())
        .unwrap_or_default()
}

pub struct OllamaEmbeddings {
    pub base_url: String,
    pub model: String,
    /// `num_gpu`, `num_thread`.
    pub options: Map<String, Value>,
}

#[async_trait]
impl Embeddings for OllamaEmbeddings {
    async fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, LlmError> {
        let resp = http_client()
            .post(format!("{}/api/embed", self.base_url.trim_end_matches('/')))
            .json(&json!({"model": self.model, "input": texts, "options": self.options}))
            .send()
            .await?;
        if !resp.status().is_success() {
            return Err(provider_error(resp).await);
        }
        let v: Value = resp.json().await?;
        Ok(v.get("embeddings")
            .and_then(Value::as_array)
            .map(|a| a.iter().map(|e| to_vec(Some(e))).collect())
            .unwrap_or_default())
    }
}

pub struct GeminiEmbeddings {
    pub api_key: String,
    pub model: String,
}

#[async_trait]
impl Embeddings for GeminiEmbeddings {
    async fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, LlmError> {
        let model = format!("models/{}", self.model);
        let reqs: Vec<Value> = texts
            .iter()
            .map(|t| json!({"model": model, "content": {"parts": [{"text": t}]}}))
            .collect();
        let resp = http_client()
            .post(format!(
                "https://generativelanguage.googleapis.com/v1beta/{model}:batchEmbedContents"
            ))
            .header("x-goog-api-key", &self.api_key)
            .json(&json!({"requests": reqs}))
            .send()
            .await?;
        if !resp.status().is_success() {
            return Err(provider_error(resp).await);
        }
        let v: Value = resp.json().await?;
        Ok(v.get("embeddings")
            .and_then(Value::as_array)
            .map(|a| a.iter().map(|e| to_vec(e.get("values"))).collect())
            .unwrap_or_default())
    }
}

/// Hash-based deterministic embeddings (tests, offline demos): 64 dimensions of character trigram counts.
pub struct MockEmbeddings;

#[async_trait]
impl Embeddings for MockEmbeddings {
    async fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, LlmError> {
        Ok(texts.iter().map(|t| hash_embedding(t, 64)).collect())
    }
}

pub fn hash_embedding(text: &str, dims: usize) -> Vec<f32> {
    let mut v = vec![0f32; dims];
    let lower: Vec<char> = text.to_lowercase().chars().collect();
    for w in lower.windows(3) {
        let mut h: u64 = 1469598103934665603;
        for c in w {
            h ^= *c as u64;
            h = h.wrapping_mul(1099511628211);
        }
        v[(h % dims as u64) as usize] += 1.0;
    }
    let n = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    if n > 0.0 {
        v.iter_mut().for_each(|x| *x /= n);
    }
    v
}

pub(crate) fn to_vec(v: Option<&Value>) -> Vec<f32> {
    v.and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_f64)
                .map(|x| x as f32)
                .collect()
        })
        .unwrap_or_default()
}

pub fn cosine(a: &[f32], b: &[f32]) -> f32 {
    let dot: f32 = a.iter().zip(b).map(|(x, y)| x * y).sum();
    let na = a.iter().map(|x| x * x).sum::<f32>().sqrt();
    let nb = b.iter().map(|x| x * x).sum::<f32>().sqrt();
    if na == 0.0 || nb == 0.0 {
        0.0
    } else {
        dot / (na * nb)
    }
}

/// Address, field of the key, model by default and largest batch of the services that speak like
/// OpenAI.
fn compatible(name: &str) -> Option<(&'static str, &'static str, &'static str, usize)> {
    Some(match name {
        "openAIEmbeddings" | "openAIEmbeddingsCustom" => (
            "https://api.openai.com/v1",
            "openAIApiKey",
            "text-embedding-3-small",
            512,
        ),
        "localAIEmbeddings" => ("", "localAIApiKey", "", 512),
        "mistralAIEmbeddings" => (
            "https://api.mistral.ai/v1",
            "mistralAIAPIKey",
            "mistral-embed",
            512,
        ),
        "togetherAIEmbedding" => ("https://api.together.xyz/v1", "togetherAIApiKey", "", 512),
        "jinaEmbeddings" => (
            "https://api.jina.ai/v1",
            "jinaAIAPIKey",
            "jina-embeddings-v3",
            512,
        ),
        "voyageAIEmbeddings" => ("https://api.voyageai.com/v1", "apiKey", "voyage-3.5", 1000),
        "baiduQianfanEmbeddings" => (
            "https://qianfan.baidubce.com/v2",
            "qianfanApiKey",
            "bge-large-zh",
            16,
        ),
        _ => return None,
    })
}

pub fn create_embeddings(
    name: &str,
    config: &Map<String, Value>,
    credential: &Map<String, Value>,
) -> Result<Box<dyn Embeddings>, LlmError> {
    let key = |f: &str| credential.get(f).map(value_text).filter(|s| !s.is_empty());
    let need = |f: &str, label: &str| {
        key(f).ok_or_else(|| LlmError::Config(format!("{label} API key is required")))
    };
    let first = |keys: &[&str], default: &str| {
        keys.iter()
            .map(|k| cfg_str(config, k))
            .find(|s| !s.is_empty())
            .unwrap_or_else(|| default.to_string())
    };
    let model = first(
        &["customModelName", "customModel", "modelName", "model"],
        "",
    );
    let or = |default: &str| {
        if model.is_empty() {
            default.to_string()
        } else {
            model.clone()
        }
    };
    let batch = |most: usize| match cfg_f64(config, "batchSize") {
        Some(n) if n >= 1.0 => most.min(n as usize),
        _ => most,
    };
    let strip = cfg_bool(config, "stripNewLines", name == "mistralAIEmbeddings");
    let timeout_ms = cfg_f64(config, "timeout")
        .filter(|t| *t >= 1.0)
        .map(|t| t as u64);

    if let Some((base, field, default, most)) = compatible(name) {
        let mut base = first(&["basepath", "basePath", "overrideEndpoint"], base);
        let mut extra = Map::new();
        let mut size = batch(most);
        match name {
            "voyageAIEmbeddings" => {
                // The credential holds the whole address.
                if let Some(e) = key("endpoint") {
                    let e = e.trim().trim_end_matches('/');
                    base = e.strip_suffix("/embeddings").unwrap_or(e).to_string();
                }
            }
            "jinaEmbeddings" => {
                if let Some(d) = cfg_f64(config, "modelDimensions") {
                    extra.insert("dimensions".into(), json!(d as u64));
                }
                if cfg_bool(config, "allowLateChunking", false) {
                    extra.insert("late_chunking".into(), json!(true));
                }
            }
            "baiduQianfanEmbeddings" if model == "tao-8k" => size = 1,
            _ => {}
        }
        if let Some(d) = cfg_f64(config, "dimensions").filter(|d| *d >= 1.0) {
            extra.insert("dimensions".into(), json!(d as u64));
        }
        if base.is_empty() {
            return Err(LlmError::Config("Base Path is required".into()));
        }
        let model = or(default);
        if model.is_empty() {
            return Err(LlmError::Config("Model Name is required".into()));
        }
        return Ok(Box::new(Batched {
            inner: OpenAiEmbeddings {
                base_url: base,
                api_key: key(field),
                model,
                extra,
                headers: headers_from_base_options(config),
                timeout_ms,
                azure_version: None,
            },
            size,
            strip,
        }));
    }
    Ok(match name {
        "azureOpenAIEmbeddings" => {
            let (base_url, version) = azure_base(config, credential)?;
            Box::new(Batched {
                inner: OpenAiEmbeddings {
                    base_url,
                    api_key: Some(need("azureOpenAIApiKey", "Azure OpenAI")?),
                    headers: headers_from_base_options(config),
                    timeout_ms,
                    azure_version: Some(version),
                    // The deployment decides of the model.
                    ..Default::default()
                },
                size: batch(512),
                strip,
            })
        }
        "cohereEmbeddings" => Box::new(Batched {
            inner: CohereEmbeddings {
                base_url: "https://api.cohere.com".into(),
                api_key: need("cohereApiKey", "Cohere")?,
                model: or("embed-english-v3.0"),
                input_type: first(&["inputType"], "search_query"),
            },
            size: 96,
            strip,
        }),
        "huggingFaceInferenceEmbeddings" => {
            let endpoint = cfg_str(config, "endpoint");
            if endpoint.is_empty() && model.is_empty() {
                return Err(LlmError::Config("Model Name is required".into()));
            }
            Box::new(Batched {
                inner: HuggingFaceEmbeddings {
                    url: if endpoint.is_empty() {
                        format!(
                            "https://router.huggingface.co/hf-inference/models/{model}/pipeline/feature-extraction"
                        )
                    } else {
                        endpoint
                    },
                    api_key: key("huggingFaceApiKey"),
                },
                size: 32,
                strip,
            })
        }
        "ibmEmbedding" => Box::new(Batched {
            inner: watsonx::WatsonxEmbeddings {
                access: watsonx::Access::new(credential)?,
                model: or("ibm/slate-30m-english-rtrvr"),
                truncate: cfg_f64(config, "truncateInputTokens").map(|v| v as u64),
            },
            size: 100,
            strip,
        }),
        "googlevertexaiEmbeddings" => {
            let account = google::Account::new(credential)?;
            let model = or("text-embedding-005");
            Box::new(Batched {
                // The Gemini models take one text per call, the others five.
                size: if model.starts_with("gemini") { 1 } else { 5 },
                inner: google::VertexEmbeddings {
                    location: google::location(
                        &cfg_str(config, "endpointHost"),
                        &account.project,
                        &cfg_str(config, "region"),
                    )?,
                    account,
                    model,
                },
                strip,
            })
        }
        "AWSBedrockEmbeddings" => {
            let model = or("amazon.titan-embed-text-v2:0");
            let size = aws::embedding_batch(&model).ok_or_else(|| {
                LlmError::Config(format!(
                    "{model} is not supported: choose a Titan or a Cohere embedding model"
                ))
            })?;
            Box::new(Batched {
                inner: aws::BedrockEmbeddings {
                    aws: aws::Aws::new(config, credential)?,
                    model,
                    input_type: first(&["inputType"], "search_document"),
                },
                size,
                strip,
            })
        }
        "ollamaEmbedding" => Box::new(OllamaEmbeddings {
            base_url: first(&["baseUrl"], "http://localhost:11434"),
            model,
            options: [("numGpu", "num_gpu"), ("numThread", "num_thread")]
                .into_iter()
                .filter_map(|(k, o)| Some((o.to_string(), json!(cfg_f64(config, k)? as i64))))
                .collect(),
        }),
        "googleGenerativeAiEmbeddings" => Box::new(Batched {
            inner: GeminiEmbeddings {
                api_key: need("googleGenerativeAPIKey", "Google AI")?,
                model: or("text-embedding-004"),
            },
            size: 100,
            strip,
        }),
        "vibeflowMockEmbeddings" => Box::new(MockEmbeddings),
        other => {
            return Err(LlmError::Config(format!(
                "Node {other} not yet supported in this build"
            )));
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn similar_texts_are_closer() {
        let a = hash_embedding("the rust programming language", 64);
        let b = hash_embedding("rust programming", 64);
        let c = hash_embedding("banana smoothie recipe", 64);
        assert!(cosine(&a, &b) > cosine(&a, &c));
    }
}
