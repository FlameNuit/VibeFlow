//! Speech to Text (`FONCTIONNALITES/23_CONFIGURATION_FLOW.md`, `29_CHATBOT.md` §7.9): a local server answers
//! as the five providers and keeps what it received.

use super::{App, Resp, call, chat_flow, chat_start};
use axum::Router;
use axum::body::Body;
use axum::extract::{Multipart, Query};
use axum::http::{HeaderMap, Method, Request, header};
use axum::routing::{get, post};
use base64::Engine;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

type Seen = Arc<Mutex<Vec<Value>>>;

/// Fields of a multipart body: text values, and `name (mime, size)` for the files.
async fn fields(mut m: Multipart) -> Value {
    let mut out = serde_json::Map::new();
    while let Some(f) = m.next_field().await.unwrap() {
        let name = f.name().unwrap().to_string();
        let value = match f.file_name().map(str::to_string) {
            Some(file) => {
                let mime = f.content_type().unwrap_or("").to_string();
                let size = f.bytes().await.unwrap().len();
                json!(format!("{file} ({mime}, {size})"))
            }
            None => json!(f.text().await.unwrap()),
        };
        out.insert(name, value);
    }
    Value::Object(out)
}

fn auth(h: &HeaderMap, k: &str) -> String {
    h.get(k)
        .map(|v| v.to_str().unwrap().to_string())
        .unwrap_or_default()
}

/// The providers, all on one local server.
async fn providers() -> (String, Seen) {
    let seen = Seen::default();
    let (s1, s2, s3, s4, s5) = (
        seen.clone(),
        seen.clone(),
        seen.clone(),
        seen.clone(),
        seen.clone(),
    );
    let polls = Arc::new(Mutex::new(0));
    let app = Router::new()
        .route(
            "/v1/audio/transcriptions",
            post(move |h: HeaderMap, m: Multipart| async move {
                let f = fields(m).await;
                let fail = f["model"] == "broken";
                s1.lock().unwrap().push(json!({"to": "whisper", "auth": auth(&h, "authorization"), "fields": f}));
                if fail {
                    return (axum::http::StatusCode::INTERNAL_SERVER_ERROR, axum::Json(json!({"error": "down"})));
                }
                (axum::http::StatusCode::OK, axum::Json(json!({"text": " Bonjour depuis le micro "})))
            }),
        )
        .route(
            "/aai/v2/upload",
            post(move |h: HeaderMap, body: axum::body::Bytes| async move {
                s2.lock().unwrap().push(json!({"to": "aai-upload", "auth": auth(&h, "authorization"), "size": body.len()}));
                axum::Json(json!({"upload_url": "https://cdn.example/aai/1"}))
            }),
        )
        .route(
            "/aai/v2/transcript",
            post(move |h: HeaderMap, axum::Json(b): axum::Json<Value>| async move {
                s3.lock().unwrap().push(json!({"to": "aai-transcript", "auth": auth(&h, "authorization"), "body": b}));
                axum::Json(json!({"id": "t1", "status": "queued"}))
            }),
        )
        .route(
            "/aai/v2/transcript/{id}",
            get(move || async move {
                let mut n = polls.lock().unwrap();
                *n += 1;
                axum::Json(if *n < 2 {
                    json!({"id": "t1", "status": "processing"})
                } else {
                    json!({"id": "t1", "status": "completed", "text": "Transcrit par Assembly"})
                })
            }),
        )
        .route(
            "/az/speechtotext/transcriptions:transcribe",
            post(move |h: HeaderMap, Query(q): Query<HashMap<String, String>>, m: Multipart| async move {
                let f = fields(m).await;
                s4.lock().unwrap().push(json!({"to": "azure", "auth": auth(&h, "ocp-apim-subscription-key"), "version": q["api-version"], "fields": f}));
                axum::Json(json!({"combinedPhrases": [{"text": "Hello from Azure"}]}))
            }),
        )
        .route(
            "/groq/audio/transcriptions",
            post(move |h: HeaderMap, m: Multipart| async move {
                let f = fields(m).await;
                s5.lock().unwrap().push(json!({"to": "groq", "auth": auth(&h, "authorization"), "fields": f}));
                axum::Json(json!({"text": "Groq a entendu", "segments": []}))
            }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (url, seen)
}

async fn credential(a: &App, kind: &str, data: Value) -> String {
    let c = a
        .ok(
            Method::POST,
            "/credentials",
            json!({"name": kind, "credentialName": kind, "plainDataObj": data}),
        )
        .await;
    c["id"].as_str().unwrap().to_string()
}

async fn turn_on(a: &App, flow: &str, provider: &str, settings: Value) {
    let mut all = json!({"none": {"status": false}});
    all[provider] = settings;
    all[provider]["status"] = json!(true);
    a.ok(
        Method::PUT,
        &format!("/chatflows/{flow}"),
        json!({"speechToText": all.to_string()}),
    )
    .await;
}

const RECORDING: &[u8] = b"\x1aE\xdf\xa3 not really opus";

fn recorded() -> Value {
    let data = base64::engine::general_purpose::STANDARD.encode(RECORDING);
    json!({"data": format!("data:audio/webm;codecs=opus;base64,{data}"), "type": "audio", "name": "audio_1.webm", "mime": "audio/webm;codecs=opus"})
}

#[tokio::test]
async fn a_recording_becomes_the_question() {
    let a = App::new().await;
    let (url, seen) = providers().await;
    let id = a.flow(chat_flow("Bien reçu", 0, chat_start())).await;
    let ask = async |body: Value| {
        a.req(Method::POST, &format!("/internal-prediction/{id}"), body)
            .await
    };

    // Without a provider the recording is refused, the flow does not run.
    assert_eq!(
        a.get(&format!("/chatflows-uploads/{id}")).await["isSpeechToTextEnabled"],
        false
    );
    let r = ask(json!({"question": "", "chatId": "c1", "uploads": [recorded()]})).await;
    assert_eq!(r.status, 400, "{}", r.text);
    assert!(
        r.text.contains("Speech to Text is not enabled"),
        "{}",
        r.text
    );

    let key = credential(&a, "openAIApi", json!({"openAIApiKey": "sk-test"})).await;
    turn_on(&a, &id, "openAIWhisper", json!({"credentialId": key, "language": "fr", "prompt": "Vocabulaire : VibeFlow", "temperature": "0.2", "baseUrl": format!("{url}/v1")})).await;
    assert_eq!(
        a.get(&format!("/chatflows-uploads/{id}")).await["isSpeechToTextEnabled"],
        true
    );

    let r = ask(json!({"question": "", "chatId": "c1", "uploads": [recorded()]})).await;
    assert!(r.status.is_success(), "{}", r.text);
    let v = r.json();
    assert_eq!(v["question"], "Bonjour depuis le micro");
    assert_eq!(v["text"], "Bien reçu");

    let sent = seen.lock().unwrap()[0].clone();
    assert_eq!(sent["auth"], "Bearer sk-test");
    let f = &sent["fields"];
    assert_eq!(
        f["file"],
        format!("audio_1.webm (audio/webm, {})", RECORDING.len())
    );
    assert_eq!(
        (&f["model"], &f["language"], &f["temperature"], &f["prompt"]),
        (
            &json!("whisper-1"),
            &json!("fr"),
            &json!("0.2"),
            &json!("Vocabulaire : VibeFlow")
        )
    );

    // The question is the transcription in the history, and the recording is kept with it.
    let history = a
        .get(&format!("/internal-chatmessage/{id}?chatId=c1"))
        .await;
    let asked = history
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["role"] == "userMessage")
        .unwrap()
        .clone();
    assert_eq!(asked["content"], "Bonjour depuis le micro");
    let files = match &asked["fileUploads"] {
        Value::String(t) => serde_json::from_str::<Value>(t).unwrap(),
        v => v.clone(),
    };
    assert_eq!(files[0]["type"], "stored-file");
    assert_eq!(files[0]["mime"], "audio/webm");

    // In a stream, the metadata gives the question that was heard.
    let r = ask(json!({"question": "", "streaming": true, "uploads": [recorded()]})).await;
    let meta = r
        .text
        .split("\n\n")
        .filter_map(|b| b.strip_prefix("message:\ndata:"))
        .map(|d| serde_json::from_str::<Value>(d).unwrap())
        .find(|e| e["event"] == "metadata")
        .unwrap();
    assert_eq!(meta["data"]["question"], "Bonjour depuis le micro");

    // A provider that fails stops the run with its reason.
    turn_on(
        &a,
        &id,
        "localAISTT",
        json!({"credentialId": key, "model": "broken", "baseUrl": format!("{url}/v1")}),
    )
    .await;
    let r = ask(json!({"question": "", "uploads": [recorded()]})).await;
    assert_eq!(r.status, 502, "{}", r.text);
    assert!(
        r.text
            .contains("Speech to Text (LocalAi STT) failed: HTTP 500"),
        "{}",
        r.text
    );
}

async fn transcribe(a: &App, flow: &str, language: &str) -> Resp {
    let mut form =
        format!("--B\r\nContent-Disposition: form-data; name=\"agentflowId\"\r\n\r\n{flow}\r\n")
            .into_bytes();
    if !language.is_empty() {
        form.extend(
            format!(
                "--B\r\nContent-Disposition: form-data; name=\"language\"\r\n\r\n{language}\r\n"
            )
            .into_bytes(),
        );
    }
    form.extend(b"--B\r\nContent-Disposition: form-data; name=\"audio\"; filename=\"rec.ogg\"\r\nContent-Type: audio/ogg;codecs=opus\r\n\r\n");
    form.extend_from_slice(RECORDING);
    form.extend(b"\r\n--B--\r\n");
    let req = Request::post("/api/v1/chatbot/transcribe")
        .header("x-request-from", "internal")
        .header(header::HOST, "127.0.0.1:3011")
        .header(header::COOKIE, &a.cookies)
        .header(header::CONTENT_TYPE, "multipart/form-data; boundary=B")
        .body(Body::from(form))
        .unwrap();
    call(&a.router, req).await
}

#[tokio::test]
async fn each_provider_is_spoken_to_in_its_format() {
    let a = App::new().await;
    let (url, seen) = providers().await;
    let id = a.flow(chat_flow("ok", 0, chat_start())).await;
    let engines = format!("/chatbot/stt-engines?agentflowId={id}");
    assert_eq!(a.get(&engines).await, json!([]));
    let r = transcribe(&a, &id, "").await;
    assert_eq!(r.status, 400);
    assert!(
        r.text.contains("No speech-to-text engine configured"),
        "{}",
        r.text
    );

    let groq = credential(&a, "groqApi", json!({"groqApiKey": "gsk"})).await;
    turn_on(&a, &id, "groqWhisper", json!({"credentialId": groq, "model": "", "language": "fr", "baseUrl": format!("{url}/groq")})).await;
    assert_eq!(a.get(&engines).await[0]["id"], "groqWhisper");
    let r = transcribe(&a, &id, "de").await;
    assert!(r.status.is_success(), "{}", r.text);
    assert_eq!(
        (&r.json()["text"], &r.json()["engine"]),
        (&json!("Groq a entendu"), &json!("groqWhisper"))
    );

    let aai = credential(&a, "assemblyAIApi", json!({"assemblyAIApiKey": "aai-key"})).await;
    turn_on(
        &a,
        &id,
        "assemblyAiTranscribe",
        json!({"credentialId": aai, "baseUrl": format!("{url}/aai")}),
    )
    .await;
    let r = transcribe(&a, &id, "").await;
    assert_eq!(r.json()["text"], "Transcrit par Assembly", "{}", r.text);

    let az = credential(
        &a,
        "azureCognitiveServices",
        json!({"azureSubscriptionKey": "az-key", "serviceRegion": "westeurope", "apiVersion": ""}),
    )
    .await;
    turn_on(&a, &id, "azureCognitive", json!({"credentialId": az, "language": "fr-FR", "profanityFilterMode": "Removed", "channels": "0", "baseUrl": format!("{url}/az")})).await;
    let r = transcribe(&a, &id, "").await;
    assert_eq!(r.json()["text"], "Hello from Azure", "{}", r.text);

    let seen = seen.lock().unwrap().clone();
    let to = |k: &str| seen.iter().find(|s| s["to"] == k).unwrap().clone();
    let g = to("groq");
    assert_eq!(g["auth"], "Bearer gsk");
    // The language chosen in the ChatBot wins over the one of the settings.
    assert_eq!(
        (
            &g["fields"]["model"],
            &g["fields"]["language"],
            &g["fields"]["response_format"]
        ),
        (
            &json!("whisper-large-v3"),
            &json!("de"),
            &json!("verbose_json")
        )
    );
    assert_eq!(
        g["fields"]["file"],
        format!("rec.ogg (audio/ogg, {})", RECORDING.len())
    );
    assert_eq!(to("aai-upload")["auth"], "aai-key");
    assert_eq!(to("aai-upload")["size"], RECORDING.len());
    assert_eq!(
        to("aai-transcript")["body"],
        json!({"audio_url": "https://cdn.example/aai/1", "speaker_labels": false})
    );
    let z = to("azure");
    assert_eq!(
        (&z["auth"], &z["version"]),
        (&json!("az-key"), &json!("2024-05-15-preview"))
    );
    let definition: Value =
        serde_json::from_str(z["fields"]["definition"].as_str().unwrap()).unwrap();
    assert_eq!(
        definition,
        json!({"locales": ["fr-FR"], "profanityFilterMode": "Removed", "channels": [0]})
    );
    assert!(
        z["fields"]["audio"]
            .as_str()
            .unwrap()
            .starts_with("rec.ogg (audio/ogg")
    );
}
