//! Speech to Text (`FONCTIONNALITES/23_CONFIGURATION_FLOW.md`, `29_CHATBOT.md` §7.9): the recording of a
//! question becomes its text, with the provider turned on in the `speechToText` settings of the flow.
//!
//! The settings keep the shape of the original: `{<provider>: {status, credentialId, language, …}}`.
//! Each provider also reads an optional `baseUrl` (only shown for LocalAI) so that a gateway or a local
//! stand-in can answer in its place.

use crate::services::credential_data;
use crate::state::AppState;
use reqwest::multipart::{Form, Part};
use serde_json::{Value, json};
use std::time::Duration;
use vibeflow_node_api::runtime::CancellationToken;

/// Keys of the providers in `speechToText`, and the names shown.
pub const PROVIDERS: [(&str, &str); 5] = [
    ("openAIWhisper", "OpenAI Whisper"),
    ("assemblyAiTranscribe", "Assembly AI"),
    ("localAISTT", "LocalAi STT"),
    ("azureCognitive", "Azure Cognitive Services"),
    ("groqWhisper", "Groq Whisper"),
];

/// Recordings transcribed when they come with a question.
pub const AUDIO_TYPES: [&str; 3] = ["audio/webm", "audio/mp4", "audio/ogg"];

/// Largest recording sent to a provider (the limit of the Whisper services).
pub const MAX_AUDIO_MB: usize = 25;

/// Longest wait for a transcription.
const DEADLINE: Duration = Duration::from_secs(60);

/// A recording to transcribe.
pub struct Audio {
    pub name: String,
    pub mime: String,
    pub bytes: Vec<u8>,
}

/// MIME type without its parameters: `audio/webm;codecs=opus` is `audio/webm`.
pub fn base_mime(mime: &str) -> String {
    mime.split(';').next().unwrap_or("").trim().to_lowercase()
}

pub fn label(key: &str) -> &'static str {
    PROVIDERS
        .iter()
        .find(|p| p.0 == key)
        .map_or("Speech to Text", |p| p.1)
}

/// The provider turned on, with its settings. `none` is never a provider.
pub fn active(settings: &Value) -> Option<(&'static str, Value)> {
    let m = settings.as_object()?;
    PROVIDERS.iter().find_map(|(key, _)| {
        let c = m.get(*key)?;
        (c["status"] == true).then(|| (*key, c.clone()))
    })
}

/// Provider of a saved flow (`chat_flow.speechToText`).
pub fn of_flow(row: &serde_json::Map<String, Value>) -> Option<(&'static str, Value)> {
    vibeflow_db::json_col(row, "speechToText").and_then(|v| active(&v))
}

fn text<'a>(c: &'a Value, k: &str) -> &'a str {
    c[k].as_str().map(str::trim).unwrap_or("")
}

/// A number given as text or as a number; empty means absent.
fn number(c: &Value, k: &str) -> Option<f64> {
    match &c[k] {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}

fn or<'a>(v: &'a str, default: &'a str) -> String {
    if v.is_empty() { default } else { v }
        .trim_end_matches('/')
        .to_string()
}

/// Text of a recording, with the provider `key` and its settings `c`.
pub async fn transcribe(
    s: &AppState,
    workspace_id: &str,
    key: &str,
    c: &Value,
    audio: &Audio,
    cancel: &CancellationToken,
) -> Result<String, String> {
    if audio.bytes.len() > MAX_AUDIO_MB * 1024 * 1024 {
        return Err(format!(
            "the recording exceeds {MAX_AUDIO_MB} MB, the largest size the providers accept"
        ));
    }
    let credential = text(c, "credentialId");
    if credential.is_empty() {
        return Err(format!("{}: connect a credential", label(key)));
    }
    let secrets = credential_data(s, workspace_id, credential)
        .await
        .map_err(|e| e.to_string())?;
    let secret = |k: &str| {
        secrets
            .get(k)
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string()
    };
    let work = async {
        match key {
            "openAIWhisper" => {
                let base = or(text(c, "baseUrl"), "https://api.openai.com/v1");
                whisper(&base, &secret("openAIApiKey"), "whisper-1", c, audio, false).await
            }
            "localAISTT" => {
                let base = text(c, "baseUrl");
                if base.is_empty() {
                    return Err("LocalAi STT: Base URL is required".into());
                }
                let model = or(text(c, "model"), "whisper-1");
                whisper(
                    &or(base, ""),
                    &secret("localAIApiKey"),
                    &model,
                    c,
                    audio,
                    false,
                )
                .await
            }
            "groqWhisper" => {
                let base = or(text(c, "baseUrl"), "https://api.groq.com/openai/v1");
                let model = or(text(c, "model"), "whisper-large-v3");
                whisper(&base, &secret("groqApiKey"), &model, c, audio, true).await
            }
            "assemblyAiTranscribe" => {
                let base = or(text(c, "baseUrl"), "https://api.assemblyai.com");
                assembly(&base, &secret("assemblyAIApiKey"), audio).await
            }
            "azureCognitive" => {
                let region = secret("serviceRegion");
                let base = if text(c, "baseUrl").is_empty() {
                    if region.trim().is_empty() {
                        return Err("Azure Cognitive Services: the credential has no region".into());
                    }
                    format!("https://{}.cognitiveservices.azure.com", region.trim())
                } else {
                    or(text(c, "baseUrl"), "")
                };
                let version = or(secret("apiVersion").trim(), "2024-05-15-preview");
                azure(&base, &version, &secret("azureSubscriptionKey"), c, audio).await
            }
            other => Err(format!("unknown Speech to Text provider {other}")),
        }
    };
    tokio::select! {
        () = cancel.cancelled() => Err("cancelled".into()),
        r = tokio::time::timeout(DEADLINE, work) => r.unwrap_or_else(|_| Err(format!("{}: no answer within {} s", label(key), DEADLINE.as_secs()))),
    }
}

fn file_part(audio: &Audio) -> Result<Part, String> {
    Part::bytes(audio.bytes.clone())
        .file_name(audio.name.clone())
        .mime_str(&base_mime(&audio.mime))
        .map_err(|e| e.to_string())
}

/// JSON answer of a provider, or its error with the start of its body.
async fn answer(r: reqwest::RequestBuilder) -> Result<Value, String> {
    let r = r.send().await.map_err(|e| e.to_string())?;
    let status = r.status();
    let body = r.text().await.map_err(|e| e.to_string())?;
    if !status.is_success() {
        let start: String = body.chars().take(300).collect();
        return Err(format!("HTTP {}: {start}", status.as_u16()));
    }
    serde_json::from_str(&body).map_err(|e| format!("unreadable answer: {e}"))
}

/// OpenAI, LocalAI and Groq: `POST {base}/audio/transcriptions`.
async fn whisper(
    base: &str,
    key: &str,
    model: &str,
    c: &Value,
    audio: &Audio,
    verbose: bool,
) -> Result<String, String> {
    let mut form = Form::new()
        .part("file", file_part(audio)?)
        .text("model", model.to_string());
    if !text(c, "language").is_empty() {
        form = form.text("language", text(c, "language").to_string());
    }
    if let Some(t) = number(c, "temperature") {
        form = form.text("temperature", t.to_string());
    }
    if !verbose && !text(c, "prompt").is_empty() {
        form = form.text("prompt", text(c, "prompt").to_string());
    }
    if verbose {
        form = form.text("response_format", "verbose_json");
    }
    let mut req = vibeflow_llm::http_client()
        .post(format!("{base}/audio/transcriptions"))
        .multipart(form);
    if !key.is_empty() {
        req = req.bearer_auth(key);
    }
    let v = answer(req).await?;
    Ok(v["text"].as_str().unwrap_or("").trim().to_string())
}

/// AssemblyAI: the file is uploaded, then a transcript is asked for and followed until it is ready.
async fn assembly(base: &str, key: &str, audio: &Audio) -> Result<String, String> {
    let http = vibeflow_llm::http_client();
    let up = answer(
        http.post(format!("{base}/v2/upload"))
            .header("authorization", key)
            .header("content-type", "application/octet-stream")
            .body(audio.bytes.clone()),
    )
    .await?;
    let url = up["upload_url"]
        .as_str()
        .ok_or("no upload_url in the answer")?;
    let job = answer(
        http.post(format!("{base}/v2/transcript"))
            .header("authorization", key)
            .json(&json!({"audio_url": url, "speaker_labels": false})),
    )
    .await?;
    let id = job["id"].as_str().ok_or("no transcript id in the answer")?;
    let mut v = job.clone();
    loop {
        match v["status"].as_str().unwrap_or("") {
            "completed" => return Ok(v["text"].as_str().unwrap_or("").trim().to_string()),
            "error" => return Err(v["error"].as_str().unwrap_or("transcription failed").into()),
            _ => {}
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
        v = answer(
            http.get(format!("{base}/v2/transcript/{id}"))
                .header("authorization", key),
        )
        .await?;
    }
}

/// Azure AI Speech, fast transcription: the file and its definition in one request.
async fn azure(
    base: &str,
    version: &str,
    key: &str,
    c: &Value,
    audio: &Audio,
) -> Result<String, String> {
    let channels: Vec<u32> = or(text(c, "channels"), "0,1")
        .split(',')
        .filter_map(|n| n.trim().parse().ok())
        .collect();
    let definition = json!({
        "locales": [or(text(c, "language"), "en-US")],
        "profanityFilterMode": or(text(c, "profanityFilterMode"), "Masked"),
        "channels": channels,
    });
    let form = Form::new()
        .part("audio", file_part(audio)?)
        .text("definition", definition.to_string());
    let v = answer(
        vibeflow_llm::http_client()
            .post(format!(
                "{base}/speechtotext/transcriptions:transcribe?api-version={version}"
            ))
            .header("Ocp-Apim-Subscription-Key", key)
            .header("accept", "application/json")
            .multipart(form),
    )
    .await?;
    Ok(v["combinedPhrases"][0]["text"]
        .as_str()
        .unwrap_or("")
        .trim()
        .to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_provider_turned_on_is_chosen() {
        let s = json!({"none": {"status": true}, "openAIWhisper": {"status": false, "credentialId": "a"},
            "groqWhisper": {"status": true, "credentialId": "g", "model": ""}});
        let (key, c) = active(&s).unwrap();
        assert_eq!(
            (key, c["credentialId"].as_str()),
            ("groqWhisper", Some("g"))
        );
        assert!(active(&json!({"none": {"status": true}})).is_none());
        assert!(active(&json!("oops")).is_none());
        assert_eq!(label("azureCognitive"), "Azure Cognitive Services");
    }

    #[test]
    fn settings_are_read_loosely() {
        let c = json!({"temperature": "0.2", "t2": 0.5, "t3": "", "language": " fr "});
        assert_eq!(number(&c, "temperature"), Some(0.2));
        assert_eq!(number(&c, "t2"), Some(0.5));
        assert_eq!(number(&c, "t3"), None);
        assert_eq!(text(&c, "language"), "fr");
        assert_eq!(or("", "http://x/v1/"), "http://x/v1");
        assert_eq!(base_mime("audio/webm;codecs=opus"), "audio/webm");
    }
}
