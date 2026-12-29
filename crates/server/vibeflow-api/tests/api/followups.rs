//! Follow-up prompts (`FONCTIONNALITES/23_CONFIGURATION_FLOW.md`): a local server answers as Ollama.

use super::{App, chat_flow, chat_start};
use axum::Router;
use axum::http::Method;
use axum::routing::post;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

type Asked = Arc<Mutex<Vec<Value>>>;

/// An Ollama server that answers every chat with `reply` and keeps the requests.
async fn ollama(reply: &'static str) -> (String, Asked) {
    let asked = Asked::default();
    let keep = asked.clone();
    let app = Router::new().route(
        "/api/chat",
        post(move |axum::Json(body): axum::Json<Value>| {
            let keep = keep.clone();
            async move {
                keep.lock().unwrap().push(body);
                axum::Json(json!({"model": "m", "message": {"role": "assistant", "content": reply}, "done": true, "prompt_eval_count": 12, "eval_count": 9}))
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (url, asked)
}

async fn configured(a: &App, url: &str, on: bool, prompt: &str) -> String {
    let id = a
        .flow(chat_flow(
            "Paris is the capital of France.",
            0,
            chat_start(),
        ))
        .await;
    let settings = json!({"status": on, "selectedProvider": "ollama", "ollama": {
        "baseUrl": url, "modelName": "qwen-test", "prompt": prompt, "temperature": "0.7"}});
    a.ok(
        Method::PUT,
        &format!("/chatflows/{id}"),
        json!({"chatbotConfig": json!({"followUpPrompts": {"status": on}}).to_string(), "followUpPrompts": settings.to_string()}),
    )
    .await;
    id
}

const QUESTIONS: &str = r#"{"questions": ["What is its population?", "Which river crosses it?", "When was it founded?"]}"#;

#[tokio::test]
async fn questions_follow_the_answer() {
    let a = App::new().await;
    let (url, asked) = ollama(QUESTIONS).await;
    let id = configured(
        &a,
        &url,
        true,
        "Answer given: {history}. Three next questions?",
    )
    .await;
    let r = a
        .ok(
            Method::POST,
            &format!("/internal-prediction/{id}"),
            json!({"question": "Capital?", "chatId": "c1"}),
        )
        .await;
    // A JSON text, as in the original answer.
    let list: Vec<String> = serde_json::from_str(r["followUpPrompts"].as_str().unwrap()).unwrap();
    assert_eq!(
        list,
        [
            "What is its population?",
            "Which river crosses it?",
            "When was it founded?"
        ]
    );

    let sent = asked.lock().unwrap().clone();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["model"], "qwen-test");
    assert_eq!(
        sent[0]["messages"][0]["content"],
        "Answer given: Paris is the capital of France.. Three next questions?"
    );
    assert_eq!(
        sent[0]["format"]["required"],
        json!(["questions"]),
        "{}",
        sent[0]
    );
    assert_eq!(sent[0]["options"]["temperature"], 0.7);

    // Stored with the answer, read again with the history.
    let history = a
        .get(&format!("/internal-chatmessage/{id}?chatId=c1"))
        .await;
    let answer = history
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["role"] == "apiMessage")
        .unwrap()
        .clone();
    let stored = match &answer["followUpPrompts"] {
        Value::String(t) => serde_json::from_str::<Value>(t).unwrap(),
        v => v.clone(),
    };
    assert_eq!(stored[1], "Which river crosses it?");

    // In a stream, the questions come in the metadata, as a JSON text: the original widget parses it.
    let r = a
        .req(
            Method::POST,
            &format!("/internal-prediction/{id}"),
            json!({"question": "Again", "streaming": true}),
        )
        .await;
    let meta: Value = r
        .text
        .split("\n\n")
        .filter_map(|b| b.strip_prefix("message:\ndata:"))
        .map(|d| serde_json::from_str::<Value>(d).unwrap())
        .find(|e| e["event"] == "metadata")
        .unwrap();
    let list = meta["data"]["followUpPrompts"].as_str().unwrap();
    let list: Vec<String> = serde_json::from_str(list).unwrap();
    assert_eq!(list[2], "When was it founded?");
}

#[tokio::test]
async fn the_answer_comes_without_questions_when_they_fail_or_are_off() {
    let a = App::new().await;
    let (url, asked) = ollama("I cannot help with that").await;
    let broken = configured(&a, &url, true, "").await;
    let r = a
        .ok(
            Method::POST,
            &format!("/internal-prediction/{broken}"),
            json!({"question": "Capital?"}),
        )
        .await;
    assert_eq!(r["text"], "Paris is the capital of France.");
    assert!(r["followUpPrompts"].is_null());
    // The default prompt holds the answer.
    let prompt = asked.lock().unwrap()[0]["messages"][0]["content"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(
        prompt.contains("Paris is the capital of France."),
        "{prompt}"
    );
    assert!(!prompt.contains("{history}"));

    let off = configured(&a, &url, false, "").await;
    let r = a
        .ok(
            Method::POST,
            &format!("/internal-prediction/{off}"),
            json!({"question": "Capital?"}),
        )
        .await;
    assert!(r["followUpPrompts"].is_null());
    assert_eq!(asked.lock().unwrap().len(), 1, "no call when they are off");

    // An unreachable model does not change the answer.
    let gone = configured(&a, "http://127.0.0.1:9", true, "").await;
    let r = a
        .ok(
            Method::POST,
            &format!("/internal-prediction/{gone}"),
            json!({"question": "Capital?"}),
        )
        .await;
    assert_eq!(r["text"], "Paris is the capital of France.");
    assert!(r["followUpPrompts"].is_null());
}
