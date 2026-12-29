//! Factory: chat model node name + configuration (`<param>Config`) + decrypted credential →
//! [`ChatModel`]. Credential field names follow `CATALOGUE_CREDENTIALS.md`.

use crate::anthropic::Anthropic;
use crate::aws::{Aws, BedrockChat};
use crate::gemini::Gemini;
use crate::google::{Account, VertexChat, VertexModel, location};
use crate::mock::MockChat;
use crate::nemo::NemoGuardrails;
use crate::ollama::Ollama;
use crate::openai::{OpenAiCompatible, headers_from_base_options};
use crate::watsonx::{Access, WatsonxChat};
use crate::{ChatModel, LlmError, cfg_bool, cfg_f64, cfg_str};
use serde_json::{Map, Value};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProviderKind {
    OpenAiCompatible {
        default_base: &'static str,
        key_field: &'static str,
    },
    Azure,
    Ollama,
    Anthropic,
    Gemini,
    Bedrock,
    Vertex,
    Watsonx,
    Nemo,
    Mock,
}

/// Chat model node names supported by this build.
pub const SUPPORTED_CHAT_MODELS: &[&str] = &[
    "chatOpenAI",
    "chatOpenAICustom",
    "azureChatOpenAI",
    "chatOllama",
    "chatAnthropic",
    "chatGoogleGenerativeAI",
    "chatOpenRouter",
    "chatDeepseek",
    "groqChat",
    "chatMistralAI",
    "chatTogetherAI",
    "chatFireworks",
    "chatXAI",
    "chatCerebras",
    "chatSambanova",
    "chatNvidiaNIM",
    "chatLitellm",
    "chatLocalAI",
    "chatPerplexity",
    "chatCometAPI",
    "chatAlibabaTongyi",
    "chatCohere",
    "chatHuggingFace",
    "chatCloudflareWorkersAI",
    "chatBaiduWenxin",
    "chatNemoGuardrails",
    "chatIBMWatsonx",
    "chatGoogleVertexAI",
    "awsChatBedrock",
    "vibeflowMockChat",
];

/// Models of the catalogue that have the setting « Allow Image Uploads » (and the test model).
const IMAGE_MODELS: &[&str] = &[
    "chatOpenAI",
    "azureChatOpenAI",
    "chatOllama",
    "chatAnthropic",
    "chatGoogleGenerativeAI",
    "chatOpenRouter",
    "chatXAI",
    "chatLitellm",
    "awsChatBedrock",
    "chatGoogleVertexAI",
    "vibeflowMockChat",
];

/// Whether a provider can be given images.
pub fn reads_images(name: &str) -> bool {
    IMAGE_MODELS.contains(&name)
}

/// Whether a configured model receives the images of the conversation. The setting may remain in
/// the configuration after a change of provider: the name is checked too.
pub fn takes_images(name: &str, config: &Map<String, Value>) -> bool {
    reads_images(name) && cfg_bool(config, "allowImageUploads", false)
}

pub fn provider_for(name: &str) -> Option<ProviderKind> {
    use ProviderKind::*;
    let oa = |default_base, key_field| {
        Some(OpenAiCompatible {
            default_base,
            key_field,
        })
    };
    match name {
        "chatOpenAI" | "chatOpenAICustom" => oa("https://api.openai.com/v1", "openAIApiKey"),
        "chatOpenRouter" => oa("https://openrouter.ai/api/v1", "openRouterApiKey"),
        "chatDeepseek" => oa("https://api.deepseek.com/v1", "deepseekApiKey"),
        "groqChat" => oa("https://api.groq.com/openai/v1", "groqApiKey"),
        "chatMistralAI" => oa("https://api.mistral.ai/v1", "mistralAIAPIKey"),
        "chatTogetherAI" => oa("https://api.together.xyz/v1", "togetherAIApiKey"),
        "chatFireworks" => oa("https://api.fireworks.ai/inference/v1", "fireworksApiKey"),
        "chatXAI" => oa("https://api.x.ai/v1", "xaiApiKey"),
        "chatCerebras" => oa("https://api.cerebras.ai/v1", "cerebrasApiKey"),
        "chatSambanova" => oa("https://api.sambanova.ai/v1", "sambanovaApiKey"),
        "chatNvidiaNIM" => oa("https://integrate.api.nvidia.com/v1", "nvidiaNIMApiKey"),
        "chatLitellm" => oa("http://localhost:4000", "litellmApiKey"),
        "chatLocalAI" => oa("http://localhost:8080/v1", "localAIApiKey"),
        "chatPerplexity" => oa("https://api.perplexity.ai", "perplexityApiKey"),
        "chatCometAPI" => oa("https://api.cometapi.com/v1", "cometApiKey"),
        "chatAlibabaTongyi" => oa(
            "https://dashscope-intl.aliyuncs.com/compatible-mode/v1",
            "alibabaApiKey",
        ),
        "chatCohere" => oa("https://api.cohere.ai/compatibility/v1", "cohereApiKey"),
        "chatHuggingFace" => oa("https://router.huggingface.co/v1", "huggingFaceApiKey"),
        "chatCloudflareWorkersAI" => oa(
            "https://api.cloudflare.com/client/v4/accounts/{account}/ai/v1",
            "cloudflareApiToken",
        ),
        "chatBaiduWenxin" => oa("https://qianfan.baidubce.com/v2", "qianfanApiKey"),
        "awsChatBedrock" => Some(Bedrock),
        "chatGoogleVertexAI" => Some(Vertex),
        "chatIBMWatsonx" => Some(Watsonx),
        "chatNemoGuardrails" => Some(Nemo),
        "azureChatOpenAI" => Some(Azure),
        "chatOllama" => Some(Ollama),
        "chatAnthropic" => Some(Anthropic),
        "chatGoogleGenerativeAI" => Some(Gemini),
        "vibeflowMockChat" => Some(Mock),
        _ => None,
    }
}

pub(crate) fn value_text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

/// Returns the credential secret: named field first, then the first non-empty string field.
fn secret(cred: &Map<String, Value>, field: &str) -> Option<String> {
    cred.get(field)
        .map(value_text)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            cred.values()
                .filter_map(Value::as_str)
                .find(|s| !s.is_empty())
                .map(str::to_string)
        })
}

/// Model of a configuration: the one typed by the user before the one of the list.
pub fn model_of(config: &Map<String, Value>) -> String {
    ["customModelName", "customModel", "modelName", "model"]
        .iter()
        .map(|k| cfg_str(config, k))
        .find(|s| !s.is_empty())
        .unwrap_or_default()
}

fn comma_list(text: &str) -> Vec<String> {
    text.split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

/// Address of the deployment and version of the API of Azure OpenAI.
pub(crate) fn azure_base(
    config: &Map<String, Value>,
    credential: &Map<String, Value>,
) -> Result<(String, String), LlmError> {
    let instance = cfg_str(credential, "azureOpenAIApiInstanceName");
    let deployment = cfg_str(credential, "azureOpenAIApiDeploymentName");
    let version = cfg_str(credential, "azureOpenAIApiVersion");
    let base = cfg_str(config, "basepath");
    let base = if !base.is_empty() {
        base
    } else if instance.is_empty() || deployment.is_empty() {
        return Err(LlmError::Config(
            "Azure OpenAI: the credential needs an instance name and a deployment name".into(),
        ));
    } else {
        format!("https://{instance}.openai.azure.com/openai/deployments/{deployment}")
    };
    let version = Some(version)
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "2024-10-21".into());
    Ok((base, version))
}

/// Creates a chat model. `config` is the `<param>Config` object of the node (modelName,
/// temperature, basePath, …); `credential` the decrypted credential data (may be empty).
pub fn create_chat_model(
    name: &str,
    config: &Map<String, Value>,
    credential: &Map<String, Value>,
) -> Result<Box<dyn ChatModel>, LlmError> {
    let kind = provider_for(name)
        .ok_or_else(|| LlmError::Config(format!("Node {name} not yet supported in this build")))?;
    let model_name = model_of(config);
    let temperature = cfg_f64(config, "temperature");
    Ok(match kind {
        ProviderKind::OpenAiCompatible {
            default_base,
            key_field,
        } => {
            let base = ["basepath", "basePath", "overrideEndpoint"]
                .iter()
                .map(|k| cfg_str(config, k))
                .find(|s| !s.is_empty());
            let mut base = base.unwrap_or_else(|| default_base.to_string());
            let mut key = secret(credential, key_field);
            match name {
                "chatHuggingFace" => {
                    let e = cfg_str(config, "endpoint");
                    let e = e
                        .trim_end_matches('/')
                        .trim_end_matches("/chat/completions");
                    if !e.is_empty() {
                        base = format!("{}/v1", e.trim_end_matches("/v1"));
                    }
                }
                "chatCloudflareWorkersAI" => {
                    // Never the account in the place of the token.
                    key = Some(cfg_str(credential, key_field)).filter(|k| !k.is_empty());
                    let account = cfg_str(credential, "cloudflareAccountId");
                    let other = cfg_str(config, "baseUrl");
                    if !other.is_empty() {
                        base = other;
                    } else if account.is_empty() {
                        return Err(LlmError::Config(
                            "Cloudflare: the credential has no Account ID".into(),
                        ));
                    } else {
                        base = base.replace("{account}", &account);
                    }
                }
                _ => {}
            }
            if model_name.is_empty() {
                return Err(LlmError::Config("Model Name is required".into()));
            }
            let mut m = OpenAiCompatible::new(static_name(name), &base, key, &model_name);
            m.temperature = temperature;
            m.max_tokens = cfg_f64(config, "maxTokens")
                .or_else(|| cfg_f64(config, "maxOutputTokens"))
                .map(|v| v as u64);
            m.top_p = cfg_f64(config, "topP");
            m.frequency_penalty = cfg_f64(config, "frequencyPenalty");
            m.presence_penalty = cfg_f64(config, "presencePenalty");
            m.timeout_ms = cfg_f64(config, "timeout").map(|v| v as u64);
            m.stop = comma_list(&cfg_str(config, "stopSequence"));
            match name {
                "chatCohere" => m.cohere = true,
                "chatHuggingFace" => {
                    m.stop = comma_list(&cfg_str(config, "stop"));
                    if let Some(k) = cfg_f64(config, "hfTopK") {
                        m.extra_body.insert("top_k".into(), Value::from(k as u64));
                    }
                }
                "chatBaiduWenxin" => {
                    let user = cfg_str(config, "userId");
                    if !user.is_empty() {
                        m.extra_body.insert("user".into(), user.into());
                    }
                }
                _ => {}
            }
            m.extra_headers = headers_from_base_options(config);
            if name == "chatOpenRouter" {
                m.extra_headers.push(("X-Title".into(), "VibeFlow".into()));
            }
            Box::new(m)
        }
        ProviderKind::Azure => {
            let (base, version) = azure_base(config, credential)?;
            let mut m = OpenAiCompatible::new(
                "azureChatOpenAI",
                &base,
                secret(credential, "azureOpenAIApiKey"),
                &model_name,
            );
            m.azure_api_version = Some(version);
            m.temperature = temperature;
            m.max_tokens = cfg_f64(config, "maxTokens").map(|v| v as u64);
            m.top_p = cfg_f64(config, "topP");
            Box::new(m)
        }
        ProviderKind::Ollama => {
            let base = cfg_str(config, "baseUrl");
            let base = if base.is_empty() {
                "http://localhost:11434".to_string()
            } else {
                base
            };
            if model_name.is_empty() {
                return Err(LlmError::Config("Model Name is required".into()));
            }
            let mut m = Ollama::new(&base, &model_name);
            m.api_key = credential
                .get("ollamaApiKey")
                .map(value_text)
                .filter(|s| !s.is_empty());
            if let Some(t) = temperature {
                m.options.insert("temperature".into(), t.into());
            }
            for (cfg_key, opt) in [
                ("topP", "top_p"),
                ("topK", "top_k"),
                ("mirostat", "mirostat"),
                ("mirostatEta", "mirostat_eta"),
                ("mirostatTau", "mirostat_tau"),
                ("numCtx", "num_ctx"),
                ("numGpu", "num_gpu"),
                ("numThread", "num_thread"),
                ("repeatLastN", "repeat_last_n"),
                ("repeatPenalty", "repeat_penalty"),
                ("tfsZ", "tfs_z"),
            ] {
                if let Some(v) = cfg_f64(config, cfg_key) {
                    let v = if v.fract() == 0.0 {
                        Value::from(v as i64)
                    } else {
                        Value::from(v)
                    };
                    m.options.insert(opt.into(), v);
                }
            }
            let stop = cfg_str(config, "stop");
            if !stop.is_empty() {
                m.options.insert(
                    "stop".into(),
                    Value::from(
                        stop.split(',')
                            .map(|s| s.trim().to_string())
                            .collect::<Vec<_>>(),
                    ),
                );
            }
            if config.contains_key("think") {
                m.think = Some(cfg_bool(config, "think", false));
            }
            m.json_mode = cfg_bool(config, "jsonMode", false);
            let ka = cfg_str(config, "keepAlive");
            m.keep_alive = (!ka.is_empty()).then_some(ka);
            Box::new(m)
        }
        ProviderKind::Anthropic => {
            let key = secret(credential, "anthropicApiKey")
                .ok_or_else(|| LlmError::Config("Anthropic API key is required".into()))?;
            let mut m = Anthropic::new(
                &key,
                if model_name.is_empty() {
                    "claude-sonnet-4-5"
                } else {
                    &model_name
                },
            );
            m.temperature = temperature;
            if let Some(t) = cfg_f64(config, "maxTokensToSample") {
                m.max_tokens = t as u64;
            }
            m.top_p = cfg_f64(config, "topP");
            m.top_k = cfg_f64(config, "topK").map(|v| v as u64);
            if cfg_bool(config, "extendedThinking", false) {
                m.thinking_budget = Some(
                    cfg_f64(config, "budgetTokens")
                        .map(|v| v as u64)
                        .unwrap_or(1024),
                );
                m.max_tokens = m.max_tokens.max(m.thinking_budget.unwrap_or(0) + 1024);
            }
            Box::new(m)
        }
        ProviderKind::Gemini => {
            let key = secret(credential, "googleGenerativeAPIKey")
                .ok_or_else(|| LlmError::Config("Google AI API key is required".into()))?;
            let mut m = Gemini::new(
                &key,
                if model_name.is_empty() {
                    "gemini-2.5-flash"
                } else {
                    &model_name
                },
            );
            m.temperature = temperature;
            m.max_output_tokens = cfg_f64(config, "maxOutputTokens").map(|v| v as u64);
            m.top_p = cfg_f64(config, "topP");
            m.top_k = cfg_f64(config, "topK").map(|v| v as u64);
            m.thinking_budget = cfg_f64(config, "thinkingBudget").map(|v| v as i64);
            m.thinking_level = cfg_str(config, "thinkingLevel");
            Box::new(m)
        }
        ProviderKind::Vertex => {
            let account = Account::new(credential)?;
            if model_name.is_empty() {
                return Err(LlmError::Config("Model Name is required".into()));
            }
            let base = location(
                &cfg_str(config, "endpointHost"),
                &account.project,
                &cfg_str(config, "region"),
            )?;
            let max = cfg_f64(config, "maxOutputTokens").map(|v| v as u64);
            let top_p = cfg_f64(config, "topP");
            let top_k = cfg_f64(config, "topK").map(|v| v as u64);
            let budget = cfg_f64(config, "thinkingBudget");
            let model = if model_name.starts_with("claude") {
                let mut m = Anthropic::new("", &model_name);
                m.vertex = true;
                m.base_url = format!("{base}/publishers/anthropic");
                m.temperature = temperature;
                m.max_tokens = max.unwrap_or(m.max_tokens);
                m.top_p = top_p;
                m.top_k = top_k;
                // 1024 is the least that Claude accepts.
                m.thinking_budget = budget.filter(|b| *b >= 1024.0).map(|b| b as u64);
                if let Some(b) = m.thinking_budget {
                    m.max_tokens = m.max_tokens.max(b + 1024);
                }
                VertexModel::Claude(m)
            } else {
                let mut m = Gemini::new("", &model_name);
                m.vertex = true;
                m.base_url = format!("{base}/publishers/google");
                m.temperature = temperature;
                m.max_output_tokens = max;
                m.top_p = top_p;
                m.top_k = top_k;
                m.thinking_budget = budget.map(|b| b as i64);
                m.thinking_level = cfg_str(config, "thinkingLevel");
                VertexModel::Gemini(m)
            };
            Box::new(VertexChat { account, model })
        }
        ProviderKind::Bedrock => {
            if model_name.is_empty() {
                return Err(LlmError::Config("Model Name is required".into()));
            }
            Box::new(BedrockChat {
                aws: Aws::new(config, credential)?,
                model: model_name,
                global: cfg_bool(config, "useGlobalEndpoint", false),
                temperature,
                max_tokens: cfg_f64(config, "max_tokens_to_sample").map(|v| v as u64),
                fast: cfg_bool(config, "latencyOptimized", false),
            })
        }
        ProviderKind::Watsonx => {
            if model_name.is_empty() {
                return Err(LlmError::Config("Model is required".into()));
            }
            let mut inner = OpenAiCompatible::new("chatIBMWatsonx", "", None, &model_name);
            inner.temperature = temperature;
            inner.max_tokens = cfg_f64(config, "maxTokens").map(|v| v as u64);
            inner.top_p = cfg_f64(config, "topP");
            inner.frequency_penalty = cfg_f64(config, "frequencyPenalty");
            inner.presence_penalty = cfg_f64(config, "presencePenalty");
            Box::new(WatsonxChat {
                access: Access::new(credential)?,
                inner,
            })
        }
        ProviderKind::Nemo => {
            let get = |k: &str, label: &str| {
                Some(cfg_str(config, k))
                    .filter(|v| !v.is_empty())
                    .ok_or_else(|| {
                        LlmError::Config(format!("NeMo Guardrails: {label} is required"))
                    })
            };
            Box::new(NemoGuardrails {
                base_url: get("baseUrl", "Base URL")?,
                configuration: get("configurationId", "Configuration ID")?,
            })
        }
        ProviderKind::Mock => {
            let reply = cfg_str(config, "mockReply");
            Box::new(MockChat {
                counter: cfg_str(config, "mockCounter"),
                reply: (!reply.is_empty()).then_some(reply),
                delay_ms: cfg_f64(config, "mockDelayMs").unwrap_or(0.0) as u64,
            })
        }
    })
}

/// Whether streaming is enabled in the model config (`streaming`, default true).
pub fn streaming_enabled(config: &Map<String, Value>) -> bool {
    cfg_bool(config, "streaming", true)
}

fn static_name(name: &str) -> &'static str {
    SUPPORTED_CHAT_MODELS
        .iter()
        .find(|n| **n == name)
        .copied()
        .unwrap_or("chatOpenAI")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn creates_known_providers() {
        let cfg = json!({"modelName": "gpt-4o-mini", "temperature": 0.2})
            .as_object()
            .unwrap()
            .clone();
        let cred = json!({"openAIApiKey": "sk"}).as_object().unwrap().clone();
        let m = create_chat_model("chatOpenAI", &cfg, &cred).unwrap();
        assert_eq!(m.provider(), "chatOpenAI");
        let m = create_chat_model(
            "chatOllama",
            &json!({"modelName":"qwen3","numCtx":"8192"})
                .as_object()
                .unwrap()
                .clone(),
            &Map::new(),
        )
        .unwrap();
        assert_eq!(m.context_window(), Some(8192));
        assert!(create_chat_model("chatUnknown", &cfg, &cred).is_err());
        assert!(create_chat_model("chatAnthropic", &cfg, &Map::new()).is_err());
    }

    /// Every model that the interface offers exists here, and only those it offers.
    #[test]
    fn the_catalogue_and_the_factories_agree() {
        let c: Value =
            serde_json::from_str(include_str!("../../../../assets/nodes/catalog.json")).unwrap();
        let names = |category: &str| -> Vec<&str> {
            let nodes = c["nodes"].as_array().unwrap().iter();
            nodes
                .filter(|n| n["category"] == category)
                .map(|n| n["name"].as_str().unwrap())
                .collect()
        };
        let mut chat = names("Chat Models");
        let mut known = SUPPORTED_CHAT_MODELS.to_vec();
        chat.sort();
        known.sort();
        assert_eq!(chat, known);
        for n in chat {
            assert!(provider_for(n).is_some(), "{n}");
        }
        for n in names("Embeddings") {
            let r = crate::embeddings::create_embeddings(n, &Map::new(), &Map::new());
            let unknown = r.err().is_some_and(|e| e.to_string().contains("not yet"));
            assert!(!unknown, "{n}");
        }
    }

    #[tokio::test]
    async fn mock_tool_call_and_echo() {
        use crate::{ChatMessage, ChatRequest, ToolSpec};
        let m = create_chat_model("vibeflowMockChat", &Map::new(), &Map::new()).unwrap();
        let cancel = tokio_util::sync::CancellationToken::new();
        let mut tokens = Vec::new();
        let r = m
            .chat(
                ChatRequest {
                    messages: vec![ChatMessage::user("hi there")],
                    stream: true,
                    ..Default::default()
                },
                &mut |d| tokens.push(d),
                &cancel,
            )
            .await
            .unwrap();
        assert_eq!(r.content, "Echo: hi there");
        assert_eq!(tokens.len(), 3);
        let req = ChatRequest {
            messages: vec![ChatMessage::user("please use tool calc 1+1")],
            tools: vec![ToolSpec {
                name: "calc".into(),
                description: "".into(),
                parameters: json!({}),
            }],
            ..Default::default()
        };
        let r = m.chat(req, &mut |_| {}, &cancel).await.unwrap();
        assert_eq!(r.tool_calls[0].arguments["input"], "1+1");
    }

    /// The formats of the documentation of each provider.
    #[test]
    fn images_in_the_format_of_each_provider() {
        use crate::{ChatMessage, ChatRequest, ImagePart};
        let request = |text: &str, i: ImagePart| {
            let mut m = ChatMessage::user(text);
            m.images = vec![i];
            ChatRequest {
                messages: vec![m],
                ..Default::default()
            }
        };
        let file = ImagePart {
            mime: "image/png".into(),
            data: Some("QUJD".into()),
            ..Default::default()
        };
        let remote = ImagePart {
            mime: "image/png".into(),
            url: Some("https://x/a.png".into()),
            ..Default::default()
        };
        let text = json!({"type": "text", "text": "hi"});

        let openai =
            |r: &ChatRequest| crate::openai::message_to_openai(&r.messages[0])["content"].clone();
        assert_eq!(
            openai(&request("hi", file.clone())),
            json!([text, {"type": "image_url", "image_url": {"url": "data:image/png;base64,QUJD"}}])
        );
        assert_eq!(
            openai(&request("", remote.clone())),
            json!([{"type": "image_url", "image_url": {"url": "https://x/a.png"}}])
        );

        let m = Anthropic::new("k", "claude");
        let anthropic = |r: &ChatRequest| m.build_body(r)["messages"][0]["content"].clone();
        assert_eq!(
            anthropic(&request("hi", file.clone())),
            json!([{"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": "QUJD"}}, text])
        );
        assert_eq!(
            anthropic(&request("", remote.clone())),
            json!([{"type": "image", "source": {"type": "url", "url": "https://x/a.png"}}])
        );

        let b = Gemini::new("k", "gemini").build_body(&request("hi", file.clone()));
        assert_eq!(
            b["contents"][0]["parts"],
            json!([{"text": "hi"}, {"inlineData": {"mimeType": "image/png", "data": "QUJD"}}])
        );
        let b = Ollama::new("http://x", "llava").build_body(&request("hi", file.clone()));
        assert_eq!(b["messages"][0]["images"], json!(["QUJD"]));

        assert!(crate::refuse_addresses(&request("hi", file), "Ollama").is_ok());
        assert!(crate::refuse_addresses(&request("hi", remote), "Ollama").is_err());
    }

    #[test]
    fn images_need_the_setting_and_a_model_that_has_it() {
        let on = json!({"allowImageUploads": true})
            .as_object()
            .unwrap()
            .clone();
        assert!(takes_images("chatOllama", &on) && !takes_images("chatOllama", &Map::new()));
        assert!(!takes_images("chatDeepseek", &on));
    }
}
