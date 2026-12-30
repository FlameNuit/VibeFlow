use super::*;
use axum::body::{Body, to_bytes};
use axum::extract::Request;
use axum::http::HeaderMap;
use axum::response::Response;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tokio_util::sync::CancellationToken;

/// `method path`, headers and body of each call.
type Seen = Arc<Mutex<Vec<(String, HeaderMap, Value)>>>;

const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";

fn lines(all: &[Value]) -> String {
    let mut s: String = all.iter().map(|v| format!("{v}\n")).collect();
    s += "{\"type\": \"end_of_execution\"}\n";
    s
}

fn answer(code: &str) -> String {
    match code {
        "hello" => lines(&[
            json!({"type": "number_of_executions", "execution_count": 1}),
            json!({"type": "stdout", "text": "a\n", "timestamp": 1}),
            json!({"type": "stdout", "text": "é\n", "timestamp": 2}),
            json!({"type": "result", "text": "42", "is_main_result": true}),
        ]),
        "chart" => lines(&[
            json!({"type": "result", "text": "<Figure size 640x480>", "png": format!("{PNG}\n"), "is_main_result": false}),
            json!({"type": "result", "text": "   x\n0  1", "html": "<table><tr><td>1</td></tr></table>", "is_main_result": true}),
            json!({"type": "result", "png": "bm90IGEgcGljdHVyZQ=="}),
        ]),
        "fail" => lines(&[
            json!({"type": "stdout", "text": "before\n"}),
            json!({"type": "stderr", "text": "careful"}),
            json!({"type": "error", "name": "NameError", "value": "name 'x' is not defined", "traceback": "\u{1b}[0;31mNameError\u{1b}[0m at line 3"}),
        ]),
        "cut" => "{\"type\": \"stdout\", \"text\": \"half\"}\n{\"type\": \"std".into(),
        "many" => {
            let one = json!({"type": "result", "html": "<p>x</p>"});
            lines(&vec![one; MAX_ARTIFACTS + 2])
        }
        "large" => lines(&[json!({"type": "result", "html": "x".repeat(MAX_TEXT + 1)})]),
        _ => lines(&[]),
    }
}

async fn service() -> (String, Seen) {
    let seen = Seen::default();
    let log = seen.clone();
    let app = axum::Router::new().fallback(move |req: Request| {
        let log = log.clone();
        async move {
            let (p, body) = req.into_parts();
            let bytes = to_bytes(body, 1 << 20).await.unwrap();
            let body: Value = serde_json::from_slice(&bytes).unwrap_or_default();
            let call = format!("{} {}", p.method, p.uri.path());
            let key = p.headers.get("x-api-key").cloned();
            log.lock().unwrap().push((call.clone(), p.headers, body.clone()));
            let (status, text) = match call.as_str() {
                "POST /v2/sandboxes" if key.is_none_or(|k| k != "very-secret") => {
                    (401, json!({"code": 401, "message": "Invalid key: other-secret"}).to_string())
                }
                "POST /v2/sandboxes" => (201, json!({"sandboxID": "sb-1", "templateID": "t", "clientID": "c", "envdVersion": "1", "envdAccessToken": "envd-token", "trafficAccessToken": null, "domain": null}).to_string()),
                "POST /execute" => {
                    let code = body["code"].as_str().unwrap();
                    if code == "slow" {
                        tokio::time::sleep(Duration::from_secs(30)).await;
                    }
                    if code == "gone" { (502, "sandbox not found".into()) } else { (200, answer(code)) }
                }
                "DELETE /sandboxes/sb-1" => (204, String::new()),
                _ => (404, String::new()),
            };
            Response::builder().status(status).body(Body::from(text)).unwrap()
        }
    });
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    (url, seen)
}

fn tool(url: &str, key: &str, config: Value) -> CodeInterpreter {
    let mut env = ToolEnv::new(PathBuf::from("."));
    env.e2b_api = format!("{url}/");
    env.e2b_sandbox = Some(url.into());
    let secret = json!({"e2bApiKey": key});
    CodeInterpreter::new(
        config.as_object().unwrap(),
        secret.as_object().unwrap(),
        &env,
    )
}

fn ctx() -> ToolCallContext {
    ToolCallContext {
        chat_id: "c".into(),
        session_id: "s".into(),
        flow_id: "f".into(),
        input: String::new(),
        state: Default::default(),
        project_dir: None,
        cancel: CancellationToken::new(),
        artifacts: Default::default(),
        sink: std::sync::Arc::new(vibeflow_node_api::runtime::NullSink),
    }
}

async fn run(t: &CodeInterpreter, code: &str, c: &ToolCallContext) -> Result<String, String> {
    let r = t.call(json!({"input": code}), c).await;
    r.map_err(|e| e.to_string())
}

fn calls(seen: &Seen) -> Vec<String> {
    let seen = seen.lock().unwrap();
    seen.iter().map(|c| c.0.clone()).collect()
}

const WHOLE: [&str; 3] = [
    "POST /v2/sandboxes",
    "POST /execute",
    "DELETE /sandboxes/sb-1",
];

#[tokio::test]
async fn code_runs_in_a_new_sandbox() {
    let (url, seen) = service().await;
    let t = tool(&url, " very-secret ", json!({}));
    assert_eq!(t.name(), "code_interpreter");
    let r = run(&t, "```python\nhello\n```", &ctx()).await.unwrap();
    // The fence is not part of the code: the service would not know it.
    assert_eq!(r, "The code ran without printing anything.");
    let r = run(&t, "hello", &ctx()).await.unwrap();
    assert_eq!(r, "a\né\n42");
    assert_eq!(calls(&seen), [WHOLE, WHOLE].concat());

    let seen = seen.lock().unwrap();
    assert_eq!(
        seen[0].2,
        json!({"templateID": "code-interpreter-v1", "timeout": 120})
    );
    assert_eq!(seen[1].2, json!({"code": "hello\n", "language": "python"}));
    let headers = &seen[1].1;
    assert_eq!(headers["x-access-token"], "envd-token");
    assert_eq!(headers["e2b-sandbox-id"], "sb-1");
    assert_eq!(headers["e2b-sandbox-port"], "49999");
    assert!(
        !headers.contains_key("x-api-key"),
        "the key stays out of the sandbox"
    );
    assert!(!headers.contains_key("e2b-traffic-access-token"));
    assert_eq!(seen[2].1["x-api-key"], "very-secret");
}

#[tokio::test]
async fn pictures_and_pages_are_artifacts() {
    let (url, _) = service().await;
    let t = tool(
        &url,
        "very-secret",
        json!({"toolName": "py", "toolDesc": "Mine"}),
    );
    assert_eq!((t.name(), t.description()), ("py".into(), "Mine".into()));
    let c = ctx();
    let r = run(&t, "chart", &c).await.unwrap();
    assert_eq!(
        r,
        "   x\n0  1\n[1 image(s) shown to the user]\n[a png result cannot be read]"
    );
    let made = c.artifacts.take();
    let kinds: Vec<&str> = made.iter().map(|a| a.kind.as_str()).collect();
    assert_eq!(kinds, ["png", "html"]);
    assert!(made[0].data.starts_with(b"\x89PNG"));
    assert!(c.artifacts.take().is_empty());

    let r = run(&t, "many", &c).await.unwrap();
    assert_eq!(r, "[only the first 10 results are shown]");
    assert_eq!(c.artifacts.take().len(), MAX_ARTIFACTS);
    let r = run(&t, "large", &c).await.unwrap();
    assert_eq!(r, "[a html result is too large to be shown]");
    assert!(c.artifacts.take().is_empty());
}

#[tokio::test]
async fn the_model_reads_the_errors_of_the_code() {
    let (url, seen) = service().await;
    let mut t = tool(&url, "very-secret", json!({}));
    let r = run(&t, "fail", &ctx()).await.unwrap();
    assert_eq!(
        r,
        "before\n[stderr]\ncareful\nNameError: name 'x' is not defined\nNameError at line 3"
    );
    let r = run(&t, "cut", &ctx()).await.unwrap();
    assert_eq!(r, "half\n[the sandbox stopped before the end of the code]");
    let r = run(&t, "gone", &ctx()).await.unwrap_err();
    assert!(
        r.contains("the sandbox answered 502. sandbox not found"),
        "{r}"
    );
    t.limit = Duration::from_secs(1);
    let r = run(&t, "slow", &ctx()).await.unwrap();
    assert_eq!(r, "[the code was stopped after 1 seconds]");

    let c = ctx();
    let stop = c.cancel.clone();
    t.limit = RUN;
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(300)).await;
        stop.cancel();
    });
    let r = t.call(json!({"input": "slow"}), &c).await;
    assert!(matches!(r, Err(NodeError::Aborted)));
    // Every sandbox was deleted, failures and cancellation included.
    assert_eq!(calls(&seen), [WHOLE; 5].concat());
}

#[tokio::test]
async fn nothing_is_sent_without_code_or_key() {
    let (url, seen) = service().await;
    let r = run(&tool(&url, "", json!({})), "hello", &ctx()).await;
    assert!(r.unwrap_err().contains("connect an E2B credential"));
    let r = run(&tool(&url, "very-secret", json!({})), "``` ```", &ctx()).await;
    assert!(r.unwrap_err().contains("input is required"));
    assert!(calls(&seen).is_empty());

    let r = run(&tool(&url, "other-secret", json!({})), "hello", &ctx()).await;
    let r = r.unwrap_err();
    assert!(r.contains("refuses the API key. Invalid key: ***"), "{r}");
    assert_eq!(calls(&seen), [WHOLE[0]]);
}

#[test]
fn only_a_whole_fence_is_removed() {
    assert_eq!(script("```py\nx = 1\n```"), "x = 1\n");
    assert_eq!(script("  x = '```'"), "  x = '```'");
    assert_eq!(script("```print(1)```"), "print(1)");
}
