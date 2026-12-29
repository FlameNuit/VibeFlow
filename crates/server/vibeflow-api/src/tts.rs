//! Text to Speech (`FONCTIONNALITES/23_CONFIGURATION_FLOW.md`, `22_CHAT_INTERFACE_PLAYGROUND.md`): an
//! answer is read aloud by the provider turned on in the `textToSpeech` settings of the flow.
//!
//! The settings keep the shape of the original: `{<provider>: {status, credentialId, voice, autoPlay}}`.
//! Each provider also reads an optional `baseUrl` (a gateway, or a compatible local server) and an
//! optional `model`. The audio goes to the client in base64 pieces: `tts_start`, `tts_data`…, `tts_end`.

use crate::auth::{MaybeUser, User};
use crate::error::{ApiError, ApiResult};
use crate::services::credential_data;
use crate::state::AppState;
use axum::Json;
use axum::body::Body;
use axum::extract::{Query as Params, State};
use axum::http::{HeaderMap, HeaderValue, header};
use axum::response::Response;
use base64::Engine;
use bytes::Bytes;
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::time::Duration;
use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};
use vibeflow_db::{schema, str_col};
use vibeflow_node_api::runtime::CancellationToken;

/// Keys of the providers in `textToSpeech`, and the names shown.
pub const PROVIDERS: [(&str, &str); 2] =
    [("openai", "OpenAI TTS"), ("elevenlabs", "Eleven Labs TTS")];

/// Voices of OpenAI: the service gives no list.
pub const OPENAI_VOICES: [&str; 10] = [
    "alloy", "ash", "ballad", "coral", "echo", "fable", "nova", "onyx", "sage", "shimmer",
];

/// Voice used when none is chosen.
pub fn default_voice(key: &str) -> &'static str {
    if key == "elevenlabs" {
        "21m00Tcm4TlvDq8ikWAM"
    } else {
        "alloy"
    }
}

/// Largest piece of audio in one `tts_data` event.
const PIECE: usize = 8 * 1024;

/// Longest silence of a provider while it sends the audio.
const GAP: Duration = Duration::from_secs(60);

/// Error of a generation stopped by the abort route or by the client leaving.
pub const ABORTED: &str = "TTS generation aborted";

pub fn label(key: &str) -> &'static str {
    PROVIDERS
        .iter()
        .find(|p| p.0 == key)
        .map_or("Text to Speech", |p| p.1)
}

/// The provider turned on, with its settings. `none` is never a provider.
pub fn active(settings: &Value) -> Option<(&'static str, Value)> {
    let m = settings.as_object()?;
    PROVIDERS.iter().find_map(|(key, _)| {
        let c = m.get(*key)?;
        (c["status"] == true).then(|| (*key, c.clone()))
    })
}

/// Provider of a saved flow (`chat_flow.textToSpeech`).
pub fn of_flow(row: &Map<String, Value>) -> Option<(&'static str, Value)> {
    vibeflow_db::json_col(row, "textToSpeech").and_then(|v| active(&v))
}

/// The answers of the flow are read as soon as they are given (« Automatically play audio »).
pub fn auto_play(row: &Map<String, Value>) -> bool {
    of_flow(row).is_some_and(|(_, c)| c["autoPlay"] == true)
}

fn text<'a>(c: &'a Value, k: &str) -> &'a str {
    c[k].as_str().map(str::trim).unwrap_or("")
}

fn or(v: &str, default: &str) -> String {
    if v.is_empty() { default } else { v }
        .trim_end_matches('/')
        .to_string()
}

/// Secrets of the credential of the settings.
async fn secret(s: &AppState, ws: &str, key: &str, c: &Value) -> Result<String, String> {
    let id = text(c, "credentialId");
    if id.is_empty() {
        return Err(format!("{}: connect a credential", label(key)));
    }
    let data = credential_data(s, ws, id)
        .await
        .map_err(|e| e.to_string())?;
    let field = if key == "elevenlabs" {
        "elevenLabsApiKey"
    } else {
        "openAIApiKey"
    };
    Ok(data
        .get(field)
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string())
}

/// Error of a provider with the start of its body.
async fn failure(r: reqwest::Response) -> String {
    let status = r.status().as_u16();
    let body: String = r
        .text()
        .await
        .unwrap_or_default()
        .chars()
        .take(300)
        .collect();
    format!("HTTP {status}: {body}")
}

/// Voices offered by a provider: `[{id, name, category?}]`.
pub async fn voices(s: &AppState, ws: &str, key: &str, c: &Value) -> Result<Vec<Value>, String> {
    match key {
        "openai" => Ok(OPENAI_VOICES
            .iter()
            .map(|v| {
                let mut name = v.to_string();
                name[..1].make_ascii_uppercase();
                json!({"id": v, "name": name})
            })
            .collect()),
        "elevenlabs" => {
            let api_key = secret(s, ws, key, c).await?;
            let base = or(text(c, "baseUrl"), "https://api.elevenlabs.io");
            let r = vibeflow_llm::http_client()
                .get(format!("{base}/v2/voices"))
                .query(&[
                    ("page_size", "100"),
                    ("voice_type", "default"),
                    ("category", "premade"),
                ])
                .header("xi-api-key", api_key)
                .timeout(GAP)
                .send()
                .await
                .map_err(|e| e.to_string())?;
            if !r.status().is_success() {
                return Err(failure(r).await);
            }
            let v: Value = r
                .json()
                .await
                .map_err(|e| format!("unreadable answer: {e}"))?;
            Ok(v["voices"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|v| {
                    let id = v["voice_id"].as_str()?;
                    Some(json!({"id": id, "name": v["name"].as_str().unwrap_or(id), "category": v["category"]}))
                })
                .collect())
        }
        other => Err(format!("Unsupported TTS provider: {other}")),
    }
}

/// Reads `words` with the provider `key`; `on_piece` receives the audio (MP3) as it comes and
/// returns `false` when nobody listens any more.
pub async fn speak(
    s: &AppState,
    ws: &str,
    key: &str,
    c: &Value,
    words: &str,
    cancel: &CancellationToken,
    mut on_piece: impl FnMut(&[u8]) -> bool,
) -> Result<(), String> {
    let api_key = secret(s, ws, key, c).await?;
    let voice = or(text(c, "voice"), default_voice(key));
    let http = vibeflow_llm::http_client();
    let req = match key {
        "openai" => {
            let base = or(text(c, "baseUrl"), "https://api.openai.com/v1");
            http.post(format!("{base}/audio/speech"))
                .bearer_auth(api_key)
                .json(&json!({"model": or(text(c, "model"), "gpt-4o-mini-tts"), "voice": voice, "input": words, "response_format": "mp3"}))
        }
        "elevenlabs" => {
            if !voice
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '-')
            {
                return Err(format!("Eleven Labs TTS: invalid voice {voice}"));
            }
            let base = or(text(c, "baseUrl"), "https://api.elevenlabs.io");
            http.post(format!("{base}/v1/text-to-speech/{voice}/stream"))
                .header("xi-api-key", api_key)
                .json(&json!({"text": words, "model_id": or(text(c, "model"), "eleven_multilingual_v2")}))
        }
        other => return Err(format!("Unsupported TTS provider: {other}")),
    };
    let work = async {
        let mut r = tokio::time::timeout(GAP, req.send())
            .await
            .map_err(|_| format!("{}: no answer within {} s", label(key), GAP.as_secs()))?
            .map_err(|e| e.to_string())?;
        if !r.status().is_success() {
            return Err(failure(r).await);
        }
        loop {
            let chunk = tokio::time::timeout(GAP, r.chunk())
                .await
                .map_err(|_| format!("{}: the audio stopped coming", label(key)))?
                .map_err(|e| e.to_string())?;
            let Some(chunk) = chunk else { return Ok(()) };
            for piece in chunk.chunks(PIECE) {
                if !on_piece(piece) {
                    return Err(ABORTED.to_string());
                }
            }
        }
    };
    tokio::select! {
        () = cancel.cancelled() => Err(ABORTED.into()),
        r = work => r,
    }
}

/// Reads an answer as `tts_start`, `tts_data`…, then `tts_end` (or `tts_abort` when stopped), with
/// `emit(event, data)`, which returns `false` when the client left. The generation can be stopped by
/// `POST /text-to-speech/abort` with the same conversation and message.
pub async fn narrate(
    s: &AppState,
    ws: &str,
    key: &str,
    c: &Value,
    words: &str,
    chat_id: &str,
    message_id: &str,
    emit: &mut (dyn FnMut(&str, Value) -> bool + Send),
) -> Result<(), String> {
    let pool = format!("tts_{chat_id}_{message_id}");
    let cancel = CancellationToken::new();
    s.speaking
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .insert(pool.clone(), cancel.clone());
    let id = json!(message_id);
    let r = if emit("tts_start", json!({"chatMessageId": id, "format": "mp3"})) {
        let b64 = base64::engine::general_purpose::STANDARD;
        speak(s, ws, key, c, words, &cancel, |piece| {
            emit(
                "tts_data",
                json!({"chatMessageId": id, "audioChunk": b64.encode(piece)}),
            )
        })
        .await
    } else {
        Err(ABORTED.into())
    };
    s.speaking
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .remove(&pool);
    match r {
        Ok(()) => {
            emit("tts_end", json!({"chatMessageId": id}));
            Ok(())
        }
        Err(e) if e == ABORTED => {
            emit("tts_abort", json!({"chatMessageId": id}));
            Ok(())
        }
        Err(e) => Err(e),
    }
}

// ------------------------------------------------------------------ routes

/// Settings of a request: from the flow (`chatflowId`), or from the body (test of the dialog).
async fn settings_of(
    s: &AppState,
    user: Option<User>,
    h: &HeaderMap,
    b: &Value,
) -> Result<(String, &'static str, Value), String> {
    let flow_id = text(b, "chatflowId");
    if !flow_id.is_empty() {
        let flow =
            s.db.get(&schema::CHAT_FLOW, flow_id)
                .await
                .map_err(|e| e.to_string())?
                .ok_or_else(|| format!("Agentflow {flow_id} not found"))?;
        let ws = str_col(&flow, "workspaceId").to_string();
        let member = user.is_some_and(|u| {
            u.ws() == ws
                && u.need("agentflows:view,agentflows:update,chatflows:view")
                    .is_ok()
        });
        if !member {
            if flow.get("isPublic") != Some(&json!(true)) {
                return Err("unauthorized access to a non-public agentflow".into());
            }
            crate::predict::check_flow_access(s, &flow, h)
                .await
                .map_err(|e| e.message)?;
        }
        let (key, c) = of_flow(&flow)
            .ok_or("no active Text to Speech provider is configured in this agentflow")?;
        return Ok((ws, key, c));
    }
    let user = user.ok_or("unauthorized")?;
    user.need("agentflows:create,agentflows:update,chatflows:create,chatflows:update")
        .map_err(|e| e.message)?;
    let provider = text(b, "provider");
    if provider.is_empty() {
        return Err("provider not provided".into());
    }
    let key = PROVIDERS
        .iter()
        .find(|p| p.0 == provider)
        .map(|p| p.0)
        .ok_or_else(|| format!("Unsupported TTS provider: {provider}"))?;
    if text(b, "credentialId").is_empty() {
        return Err("credentialId not provided".into());
    }
    let c = json!({"credentialId": b["credentialId"], "voice": b["voice"], "model": b["model"], "baseUrl": b["baseUrl"]});
    Ok((user.ws().to_string(), key, c))
}

fn send(tx: &UnboundedSender<Bytes>, event: &str, data: Value) -> bool {
    let payload = json!({"event": event, "data": data});
    tx.send(Bytes::from(format!("event: {event}\ndata: {payload}\n\n")))
        .is_ok()
}

/// `POST /text-to-speech/generate`: the audio of `text` as an event stream. Errors are sent as a
/// `tts_error` event, as in the original.
pub async fn generate(
    State(s): State<AppState>,
    MaybeUser(user): MaybeUser,
    h: HeaderMap,
    Json(b): Json<Value>,
) -> Response {
    let (tx, rx) = unbounded_channel::<Bytes>();
    let words = text(&b, "text").to_string();
    let prepared = if words.is_empty() {
        Err("text not provided".to_string())
    } else {
        settings_of(&s, user, &h, &b).await
    };
    match prepared {
        Err(e) => {
            send(&tx, "tts_error", json!({"error": e}));
        }
        Ok((ws, key, c)) => {
            let (chat, message) = (
                text(&b, "chatId").to_string(),
                text(&b, "chatMessageId").to_string(),
            );
            tokio::spawn(async move {
                let r = narrate(&s, &ws, key, &c, &words, &chat, &message, &mut |e, d| {
                    send(&tx, e, d)
                })
                .await;
                if let Err(e) = r {
                    tracing::warn!("Text to Speech ({}) failed: {e}", label(key));
                    send(&tx, "tts_error", json!({"error": e}));
                }
            });
        }
    }
    let body = futures::stream::unfold(rx, |mut rx| async move {
        rx.recv().await.map(|b| (Ok::<_, std::io::Error>(b), rx))
    });
    let mut r = Response::new(Body::from_stream(body));
    let hd = r.headers_mut();
    hd.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/event-stream"),
    );
    hd.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    hd.insert("x-accel-buffering", HeaderValue::from_static("no"));
    r
}

/// Stops a reading of this process.
pub fn hush(s: &AppState, pool: &str) -> bool {
    let c = s
        .speaking
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .remove(pool);
    c.map(|c| c.cancel()).is_some()
}

/// `POST /text-to-speech/abort {chatId, chatMessageId, chatflowId}`
pub async fn abort(State(s): State<AppState>, Json(b): Json<Value>) -> ApiResult {
    for k in ["chatId", "chatMessageId", "chatflowId"] {
        if text(&b, k).is_empty() {
            return Err(ApiError::bad_request(format!("{k} not provided")));
        }
    }
    let pool = format!("tts_{}_{}", text(&b, "chatId"), text(&b, "chatMessageId"));
    if !hush(&s, &pool) {
        // Another server may be reading it.
        s.tell("hush", json!({"pool": pool}));
    }
    Ok(Json(json!({
        "message": "TTS stream aborted successfully",
        "chatId": b["chatId"],
        "chatMessageId": b["chatMessageId"],
    })))
}

/// `GET /text-to-speech/voices?provider=&credentialId=`
pub async fn voices_route(
    State(s): State<AppState>,
    user: User,
    Params(q): Params<HashMap<String, String>>,
) -> ApiResult {
    let provider = q.get("provider").map(|p| p.trim()).unwrap_or("");
    if provider.is_empty() {
        return Err(ApiError::bad_request("provider not provided"));
    }
    let c = json!({"credentialId": q.get("credentialId"), "baseUrl": q.get("baseUrl")});
    if provider != "openai" && text(&c, "credentialId").is_empty() {
        return Err(ApiError::bad_request(
            "Credential ID required for this provider",
        ));
    }
    voices(&s, user.ws(), provider, &c)
        .await
        .map(|v| Json(json!(v)))
        .map_err(|e| ApiError::new(500, format!("Error: Text to Speech voices - {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_provider_turned_on_is_chosen() {
        let s = json!({"openai": {"status": false}, "elevenlabs": {"status": true, "voice": "v1", "autoPlay": true}, "none": {"status": true}});
        let (key, c) = active(&s).unwrap();
        assert_eq!((key, c["voice"].as_str()), ("elevenlabs", Some("v1")));
        assert!(active(&json!({"none": {"status": true}})).is_none());
        assert!(active(&json!("x")).is_none());
        assert_eq!(label("openai"), "OpenAI TTS");
        assert_eq!(default_voice("elevenlabs"), "21m00Tcm4TlvDq8ikWAM");
    }

    #[test]
    fn auto_play_needs_the_active_provider() {
        let row = |v: Value| {
            let mut m = Map::new();
            m.insert("textToSpeech".into(), json!(v.to_string()));
            m
        };
        assert!(auto_play(&row(
            json!({"openai": {"status": true, "autoPlay": true}})
        )));
        assert!(!auto_play(&row(json!({"openai": {"status": true}}))));
        assert!(!auto_play(&row(
            json!({"openai": {"status": false, "autoPlay": true}})
        )));
    }
}
