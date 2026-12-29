//! Text to Speech (`FONCTIONNALITES/23_CONFIGURATION_FLOW.md`, `22_CHAT_INTERFACE_PLAYGROUND.md`): a local
//! server answers as OpenAI and Eleven Labs and keeps what it received.

use super::{App, Resp, call, chat_flow, chat_start};
use axum::Router;
use axum::body::Body;
use axum::extract::{Path, Query};
use axum::http::{HeaderMap, Method, Request, header};
use axum::routing::{get, post};
use base64::Engine;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub type Seen = Arc<Mutex<Vec<Value>>>;

/// MP3 of the fake providers: longer than one `tts_data` piece.
fn audio() -> Vec<u8> {
    let mut a = b"ID3\x04\x00".to_vec();
    a.extend((0..20_000u32).map(|i| (i % 251) as u8));
    a
}

fn mp3(bytes: Vec<u8>) -> axum::response::Response {
    axum::response::Response::builder()
        .header(header::CONTENT_TYPE, "audio/mpeg")
        .body(Body::from(bytes))
        .unwrap()
}

fn auth(h: &HeaderMap, k: &str) -> String {
    h.get(k)
        .map(|v| v.to_str().unwrap().to_string())
        .unwrap_or_default()
}

pub async fn providers() -> (String, Seen) {
    let seen = Seen::default();
    let (s1, s2, s3, waiting) = (seen.clone(), seen.clone(), seen.clone(), seen.clone());
    let app = Router::new()
        .route(
            "/v1/audio/speech",
            post(move |h: HeaderMap, axum::Json(b): axum::Json<Value>| async move {
                s1.lock().unwrap().push(json!({"to": "openai", "auth": auth(&h, "authorization"), "body": b}));
                if b["input"] == "fail" {
                    return axum::response::Response::builder().status(500).body(Body::from("{\"error\":\"down\"}")).unwrap();
                }
                mp3(audio())
            }),
        )
        .route(
            "/el/v1/text-to-speech/{voice}/stream",
            post(move |Path(voice): Path<String>, h: HeaderMap, axum::Json(b): axum::Json<Value>| async move {
                s2.lock().unwrap().push(json!({"to": "elevenlabs", "voice": voice, "auth": auth(&h, "xi-api-key"), "body": b}));
                mp3(audio())
            }),
        )
        .route(
            "/el/v2/voices",
            get(move |h: HeaderMap, Query(q): Query<HashMap<String, String>>| async move {
                s3.lock().unwrap().push(json!({"to": "voices", "auth": auth(&h, "xi-api-key"), "query": q}));
                axum::Json(json!({"voices": [{"voice_id": "v1", "name": "Rachel", "category": "premade"}], "has_more": false, "total_count": 1}))
            }),
        )
        // A provider that sends a first piece, notes it, then keeps the connection waiting.
        .route(
            "/slow/v1/audio/speech",
            post(move || async move {
                let body = futures::stream::unfold(0, move |n| {
                    let waiting = waiting.clone();
                    async move { match n {
                        0 => Some((Ok::<_, std::io::Error>(bytes::Bytes::from_static(b"ID3 first")), 1)),
                        1 => {
                            waiting.lock().unwrap().push(json!("waiting"));
                            tokio::time::sleep(Duration::from_secs(20)).await;
                            Some((Ok(bytes::Bytes::from_static(b"late")), 2))
                        }
                        _ => None,
                    }}
                });
                axum::response::Response::builder()
                    .header(header::CONTENT_TYPE, "audio/mpeg")
                    .body(Body::from_stream(body))
                    .unwrap()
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
        json!({"textToSpeech": all.to_string()}),
    )
    .await;
}

/// Events of a stream, whatever the line before `data:`.
fn events(r: &Resp) -> Vec<Value> {
    r.text
        .split("\n\n")
        .filter_map(|b| {
            b.lines()
                .find_map(|l| l.strip_prefix("data:"))
                .and_then(|d| serde_json::from_str(d.trim_start()).ok())
        })
        .collect()
}

/// Audio carried by the `tts_data` events.
fn heard(ev: &[Value]) -> Vec<u8> {
    ev.iter()
        .filter(|e| e["event"] == "tts_data")
        .flat_map(|e| {
            base64::engine::general_purpose::STANDARD
                .decode(e["data"]["audioChunk"].as_str().unwrap())
                .unwrap()
        })
        .collect()
}

fn names(ev: &[Value]) -> Vec<String> {
    ev.iter()
        .map(|e| e["event"].as_str().unwrap_or("").to_string())
        .filter(|e| e.starts_with("tts_") && e != "tts_data")
        .collect()
}

/// `POST /text-to-speech/generate` as a visitor of a public page: no session.
async fn as_visitor(a: &App, body: Value) -> Resp {
    let req = Request::post("/api/v1/text-to-speech/generate")
        .header(header::HOST, "127.0.0.1:3011")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    call(&a.router, req).await
}

#[tokio::test]
async fn answers_are_read_aloud() {
    let a = App::new().await;
    let (url, seen) = providers().await;
    let id = a.flow(chat_flow("Bien reçu", 0, chat_start())).await;
    let generate = async |body: Value| a.req(Method::POST, "/text-to-speech/generate", body).await;
    let caps = format!("/chatflows-uploads/{id}");
    let public = format!("/public-chatbotConfig/{id}");
    assert_eq!(a.get(&caps).await["isTTSEnabled"], false);
    assert_eq!(a.get(&public).await["isTTSEnabled"], false);

    // Errors come as a `tts_error` event, as in the original.
    let r = generate(json!({"chatflowId": id, "text": "Bonjour"})).await;
    assert_eq!(r.status, 200);
    let e = &events(&r)[0];
    assert_eq!(e["event"], "tts_error");
    assert!(
        e["data"]["error"]
            .as_str()
            .unwrap()
            .contains("no active Text to Speech provider"),
        "{e}"
    );
    let r = generate(json!({"chatflowId": id, "text": " "})).await;
    assert_eq!(events(&r)[0]["data"]["error"], "text not provided");

    let key = credential(&a, "openAIApi", json!({"openAIApiKey": "sk-test"})).await;
    turn_on(
        &a,
        &id,
        "openai",
        json!({"credentialId": key, "voice": "nova", "baseUrl": format!("{url}/v1")}),
    )
    .await;
    assert_eq!(a.get(&caps).await["isTTSEnabled"], true);
    // Visitors can only listen to a public chat.
    assert_eq!(a.get(&public).await["isTTSEnabled"], false);

    let r = generate(
        json!({"chatflowId": id, "chatId": "c1", "chatMessageId": "m1", "text": "Bonjour à tous"}),
    )
    .await;
    assert_eq!(r.headers[header::CONTENT_TYPE], "text/event-stream");
    assert!(r.text.starts_with("event: tts_start\ndata: "), "{}", r.text);
    let ev = events(&r);
    assert_eq!(names(&ev), ["tts_start", "tts_end"]);
    assert_eq!(
        ev[0]["data"],
        json!({"chatMessageId": "m1", "format": "mp3"})
    );
    assert!(ev.iter().filter(|e| e["event"] == "tts_data").count() > 1);
    assert_eq!(heard(&ev), audio());
    let sent = seen.lock().unwrap()[0].clone();
    assert_eq!(sent["auth"], "Bearer sk-test");
    assert_eq!(
        sent["body"],
        json!({"model": "gpt-4o-mini-tts", "voice": "nova", "input": "Bonjour à tous", "response_format": "mp3"})
    );

    // A provider that fails gives its reason.
    let r = generate(json!({"chatflowId": id, "text": "fail"})).await;
    let ev = events(&r);
    assert_eq!(ev.last().unwrap()["event"], "tts_error");
    assert!(
        ev.last().unwrap()["data"]["error"]
            .as_str()
            .unwrap()
            .contains("HTTP 500"),
        "{ev:?}"
    );

    // Without « Automatically play audio », a streamed answer has no audio.
    let ask = async || {
        let r = a
            .req(
                Method::POST,
                &format!("/internal-prediction/{id}"),
                json!({"question": "Salut", "streaming": true}),
            )
            .await;
        events(&r)
    };
    assert!(names(&ask().await).is_empty());

    // With it, the answer is read in the stream, before its metadata.
    turn_on(&a, &id, "openai", json!({"credentialId": key, "voice": "nova", "autoPlay": true, "baseUrl": format!("{url}/v1")})).await;
    let ev = ask().await;
    assert_eq!(names(&ev), ["tts_start", "tts_end"]);
    assert_eq!(heard(&ev), audio());
    let at = |name: &str| ev.iter().position(|e| e["event"] == name).unwrap();
    assert!(at("tts_end") < at("metadata") && at("metadata") < at("end"));
    assert_eq!(
        ev[at("tts_start")]["data"]["chatMessageId"],
        ev[at("metadata")]["data"]["chatMessageId"]
    );
    assert_eq!(
        seen.lock().unwrap().last().unwrap()["body"]["input"],
        "Bien reçu"
    );

    // A failed reading only ends the audio: the answer is still given.
    turn_on(&a, &id, "openai", json!({"credentialId": key, "autoPlay": true, "model": "x", "baseUrl": format!("{url}/missing")})).await;
    let ev = ask().await;
    assert_eq!(names(&ev), ["tts_start", "tts_end"]);
    assert!(ev.iter().any(|e| e["event"] == "metadata"));

    // A visitor reads only the answers of a public flow.
    let r = as_visitor(&a, json!({"chatflowId": id, "text": "Bonjour"})).await;
    assert!(
        events(&r)[0]["data"]["error"]
            .as_str()
            .unwrap()
            .contains("non-public"),
        "{}",
        r.text
    );
    turn_on(
        &a,
        &id,
        "openai",
        json!({"credentialId": key, "baseUrl": format!("{url}/v1")}),
    )
    .await;
    a.ok(
        Method::PUT,
        &format!("/chatflows/{id}"),
        json!({"isPublic": true}),
    )
    .await;
    let config = a.get(&format!("/public-chatbotConfig/{id}")).await;
    assert_eq!(config["isTTSEnabled"], true);
    let r = as_visitor(&a, json!({"chatflowId": id, "text": "Bonjour"})).await;
    assert_eq!(names(&events(&r)), ["tts_start", "tts_end"]);
    // Settings sent in the body are only for signed-in editors.
    let r = as_visitor(
        &a,
        json!({"provider": "openai", "credentialId": key, "text": "Bonjour"}),
    )
    .await;
    assert_eq!(events(&r)[0]["data"]["error"], "unauthorized");
}

#[tokio::test]
async fn voices_tests_and_aborts() {
    let a = App::new().await;
    let (url, seen) = providers().await;

    let r = a
        .req(Method::GET, "/text-to-speech/voices", Value::Null)
        .await;
    assert_eq!(r.status, 400);
    let openai = a.get("/text-to-speech/voices?provider=openai").await;
    assert_eq!(openai.as_array().unwrap().len(), 10);
    assert_eq!(openai[0], json!({"id": "alloy", "name": "Alloy"}));
    let r = a
        .req(
            Method::GET,
            "/text-to-speech/voices?provider=elevenlabs",
            Value::Null,
        )
        .await;
    assert_eq!(r.status, 400, "{}", r.text);

    let key = credential(&a, "elevenLabsApi", json!({"elevenLabsApiKey": "xi-key"})).await;
    let voices = a
        .get(&format!(
            "/text-to-speech/voices?provider=elevenlabs&credentialId={key}&baseUrl={url}/el"
        ))
        .await;
    assert_eq!(
        voices,
        json!([{"id": "v1", "name": "Rachel", "category": "premade"}])
    );
    let asked = seen.lock().unwrap()[0].clone();
    assert_eq!(asked["auth"], "xi-key");
    assert_eq!(
        asked["query"],
        json!({"page_size": "100", "voice_type": "default", "category": "premade"})
    );

    // The test of the dialog sends the settings in the body.
    let r = a
        .req(
            Method::POST,
            "/text-to-speech/generate",
            json!({"provider": "elevenlabs", "credentialId": key, "voice": "v1", "baseUrl": format!("{url}/el"), "text": "Un essai"}),
        )
        .await;
    let ev = events(&r);
    assert_eq!(names(&ev), ["tts_start", "tts_end"], "{}", r.text);
    assert_eq!(heard(&ev), audio());
    let sent = seen.lock().unwrap()[1].clone();
    assert_eq!(
        (&sent["voice"], &sent["auth"]),
        (&json!("v1"), &json!("xi-key"))
    );
    assert_eq!(
        sent["body"],
        json!({"text": "Un essai", "model_id": "eleven_multilingual_v2"})
    );

    // An abort stops a reading in progress.
    let r = a
        .req(
            Method::POST,
            "/text-to-speech/abort",
            json!({"chatId": "c9"}),
        )
        .await;
    assert_eq!(r.status, 400);
    let slow = credential(&a, "openAIApi", json!({"openAIApiKey": "sk"})).await;
    let started = Instant::now();
    let reading = a.req(
        Method::POST,
        "/text-to-speech/generate",
        json!({"provider": "openai", "credentialId": slow, "baseUrl": format!("{url}/slow/v1"), "text": "Long", "chatId": "c9", "chatMessageId": "m9"}),
    );
    let stop = async {
        // Once the first piece has left the provider, whatever the load of the computer.
        while seen.lock().unwrap().last() != Some(&json!("waiting")) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
        a.ok(
            Method::POST,
            "/text-to-speech/abort",
            json!({"chatId": "c9", "chatMessageId": "m9", "chatflowId": "f"}),
        )
        .await
    };
    let (r, stopped) = tokio::join!(reading, stop);
    assert_eq!(stopped["message"], "TTS stream aborted successfully");
    let ev = events(&r);
    assert_eq!(names(&ev), ["tts_start", "tts_abort"], "{}", r.text);
    assert_eq!(heard(&ev), b"ID3 first");
    assert!(started.elapsed() < Duration::from_secs(10));
}
