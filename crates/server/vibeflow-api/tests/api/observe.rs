//! Metrics (`/api/v1/metrics`, OpenTelemetry) and traces sent to the analytics services.
//! The services are local servers that keep what they receive.

use super::{App, chat_flow, chat_start, node};
use axum::Router;
use axum::body::Bytes;
use axum::http::{HeaderMap, Method, StatusCode, Uri};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Clone, Debug)]
struct Received {
    path: String,
    headers: HeaderMap,
    body: Bytes,
}

type Inbox = Arc<Mutex<Vec<Received>>>;

/// A service that answers 200 to every POST and keeps the requests.
async fn service() -> (String, Inbox) {
    let inbox = Inbox::default();
    let keep = inbox.clone();
    let app = Router::new().fallback(move |uri: Uri, headers: HeaderMap, body: Bytes| {
        let keep = keep.clone();
        async move {
            keep.lock().unwrap().push(Received {
                path: uri.path().to_string(),
                headers,
                body,
            });
            "{}"
        }
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (url, inbox)
}

async fn wait_for(inbox: &Inbox, n: usize) -> Vec<Received> {
    for _ in 0..100 {
        let got = inbox.lock().unwrap().clone();
        if got.len() >= n {
            return got;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!(
        "{n} requests expected, {} received",
        inbox.lock().unwrap().len()
    );
}

async fn metrics(a: &App) -> String {
    let r = a.req(Method::GET, "/metrics", Value::Null).await;
    assert_eq!(r.status, 200, "{}", r.text);
    assert_eq!(
        r.headers["content-type"],
        "text/plain; version=0.0.4; charset=utf-8"
    );
    r.text
}

/// Value of the series whose line starts with `start`.
fn value(text: &str, start: &str) -> f64 {
    text.lines()
        .find(|l| l.starts_with(start))
        .and_then(|l| l.rsplit(' ').next())
        .and_then(|v| v.parse().ok())
        .unwrap_or_else(|| panic!("no {start} in\n{text}"))
}

/// A flow whose model does not exist: its runs fail.
fn broken_flow() -> Value {
    json!({
        "nodes": [
            node("startAgentflow_0", "Start", chat_start()),
            node("llmAgentflow_0", "LLM", json!({"llmModel": "noSuchModel", "llmModelConfig": {}})),
        ],
        "edges": [super::edge("startAgentflow_0", "llmAgentflow_0")],
    })
}

#[tokio::test]
async fn metrics_count_the_requests_and_the_runs() {
    let a = App::owned(&[
        ("ENABLE_METRICS", "true"),
        ("METRICS_SERVICE_NAME", "vf-test"),
    ])
    .await;
    let ok = a.flow(chat_flow("Hello", 0, chat_start())).await;
    let broken = a.flow(broken_flow()).await;
    let refused = a
        .req(Method::POST, "/chatflows", json!({"type": "AGENTFLOW"}))
        .await;
    assert!(!refused.status.is_success());
    a.ok(
        Method::POST,
        &format!("/internal-prediction/{ok}"),
        json!({"question": "Hi"}),
    )
    .await;
    let failed = a
        .req(
            Method::POST,
            &format!("/internal-prediction/{broken}"),
            json!({"question": "Hi"}),
        )
        .await;
    assert!(!failed.status.is_success(), "{}", failed.text);
    a.get(&format!("/chatflows/{ok}")).await;

    let text = metrics(&a).await;
    let app = r#"app="vf-test""#;
    assert_eq!(
        value(
            &text,
            &format!(r#"agentflow_created{{status="success",{app}}}"#)
        ),
        2.0
    );
    assert_eq!(
        value(
            &text,
            &format!(r#"agentflow_created{{status="failure",{app}}}"#)
        ),
        1.0
    );
    assert_eq!(
        value(
            &text,
            &format!(r#"agentflow_prediction_internal{{status="success",{app}}}"#)
        ),
        1.0
    );
    assert_eq!(
        value(
            &text,
            &format!(r#"agentflow_prediction_internal{{status="failure",{app}}}"#)
        ),
        1.0
    );
    assert!(
        text.contains("# HELP tool_created Total number of Tool Created"),
        "{text}"
    );
    assert!(text.contains(&format!(
        r#"vibeflow_version_info{{version="{}",{app}}} 1"#,
        env!("CARGO_PKG_VERSION")
    )));
    // One series per route, whatever the identifier.
    let route = r#"http_requests_total{method="GET",path="/api/v1/chatflows/{id}",status="200","#;
    assert_eq!(value(&text, route), 1.0);
    assert!(text.contains(r#"http_request_duration_ms_bucket{le="+Inf",method="POST",route="/api/v1/chatflows",code="200","#), "{text}");
    assert!(text.contains("vibeflow_process_resident_memory_bytes"));
    assert!(
        !text.contains("/api/v1/metrics"),
        "the scrapes are not counted"
    );
    assert!(!text.contains("ada@example.com"));

    // Counted again on the next read.
    a.get(&format!("/chatflows/{ok}")).await;
    assert_eq!(value(&metrics(&a).await, route), 2.0);
}

#[tokio::test]
async fn metrics_need_an_account_and_the_setting() {
    let off = App::new().await;
    assert_eq!(
        off.req(Method::GET, "/metrics", Value::Null).await.status,
        StatusCode::NOT_FOUND
    );
    let mut on = App::owned(&[("ENABLE_METRICS", "true")]).await;
    let cookies = std::mem::take(&mut on.cookies);
    assert_eq!(
        on.req(Method::GET, "/metrics", Value::Null).await.status,
        StatusCode::UNAUTHORIZED
    );
    let flow = on.req(Method::GET, "/chatflows/some-id", Value::Null).await;
    assert_eq!(flow.status, StatusCode::UNAUTHORIZED);
    // Refused before routing: one series for all of them, whatever the address.
    on.cookies = cookies;
    let text = metrics(&on).await;
    assert!(
        text.contains(r#"http_requests_total{method="GET",path="refused",status="401","#),
        "{text}"
    );
}

#[tokio::test]
async fn metrics_are_sent_to_an_opentelemetry_collector() {
    let (url, inbox) = service().await;
    for (protocol, kind) in [
        ("http", "application/json"),
        ("proto", "application/x-protobuf"),
    ] {
        let endpoint = format!("{url}/v1/metrics");
        let a = App::owned(&[
            ("ENABLE_METRICS", "true"),
            ("METRICS_PROVIDER", "open_telemetry"),
            ("METRICS_OPEN_TELEMETRY_METRIC_ENDPOINT", &endpoint),
            ("METRICS_OPEN_TELEMETRY_PROTOCOL", protocol),
        ])
        .await;
        a.flow(chat_flow("Hello", 0, chat_start())).await;
        // Prometheus is not offered when OpenTelemetry is chosen.
        assert_eq!(
            a.req(Method::GET, "/metrics", Value::Null).await.status,
            StatusCode::NOT_FOUND
        );
        vibeflow_api::observe::export_metrics(&a.state, &endpoint)
            .await
            .unwrap();
        let got = inbox.lock().unwrap().pop().unwrap();
        assert_eq!(got.path, "/v1/metrics");
        assert_eq!(got.headers["content-type"], kind);
        let body = String::from_utf8_lossy(&got.body);
        for name in [
            "agentflow_created",
            "http_requests_total",
            "vibeflow_version_info",
        ] {
            assert!(body.contains(name), "{protocol}: {name} missing");
        }
        if protocol == "http" {
            let v: Value = serde_json::from_slice(&got.body).unwrap();
            let rm = &v["resourceMetrics"][0];
            assert_eq!(
                rm["resource"]["attributes"][0]["value"]["stringValue"],
                "VibeFlow"
            );
        }
    }
}

#[tokio::test]
async fn a_run_is_traced_in_the_services_turned_on() {
    let a = App::new().await;
    let (url, inbox) = service().await;
    let cred = |name: &str, kind: &str, data: Value| json!({"name": name, "credentialName": kind, "plainDataObj": data});
    let smith = a
        .ok(
            Method::POST,
            "/credentials",
            cred(
                "LS",
                "langsmithApi",
                json!({"langSmithApiKey": "ls-key", "langSmithEndpoint": format!("{url}/smith")}),
            ),
        )
        .await;
    let phoenix = a
        .ok(
            Method::POST,
            "/credentials",
            cred(
                "PX",
                "phoenixApi",
                json!({"phoenixApiKey": "px-key", "phoenixEndpoint": format!("{url}/phoenix")}),
            ),
        )
        .await;
    let id = a.flow(chat_flow("Hello there", 0, chat_start())).await;
    let analytic = json!({
        "langSmith": {"credentialId": smith["id"], "projectName": "support", "status": true},
        "phoenix": {"credentialId": phoenix["id"], "projectName": "px", "status": true},
        "lunary": {"credentialId": "", "status": false},
    });
    a.ok(
        Method::PUT,
        &format!("/chatflows/{id}"),
        json!({"name": "Support", "analytic": analytic.to_string()}),
    )
    .await;
    a.ok(
        Method::POST,
        &format!("/internal-prediction/{id}"),
        json!({"question": "Hi", "chatId": "chat-1"}),
    )
    .await;

    let mut got = wait_for(&inbox, 2).await;
    got.sort_by(|x, y| x.path.cmp(&y.path));
    let (px, ls) = (&got[0], &got[1]);
    assert_eq!(ls.path, "/smith/runs/batch");
    assert_eq!(ls.headers["x-api-key"], "ls-key");
    let runs: Value = serde_json::from_slice(&ls.body).unwrap();
    let post = runs["post"].as_array().unwrap();
    assert_eq!(post.len(), 2, "{runs}");
    assert_eq!(post[0]["name"], "Support");
    assert_eq!(post[0]["run_type"], "chain");
    assert_eq!(post[0]["session_name"], "support");
    assert_eq!(post[0]["inputs"]["input"], "Hi");
    assert_eq!(post[0]["outputs"]["output"], "Hello there");
    assert_eq!(post[0]["extra"]["metadata"]["chatId"], "chat-1");
    assert_eq!(post[1]["run_type"], "llm");
    assert_eq!(post[1]["name"], "LLM");
    assert_eq!(post[1]["parent_run_id"], post[0]["id"]);
    assert_eq!(post[1]["outputs"]["content"], "Hello there");
    assert_eq!(
        post[1]["extra"]["metadata"]["ls_provider"],
        "vibeflowMockChat"
    );
    let (start, end) = (
        post[1]["start_time"].as_str().unwrap(),
        post[1]["end_time"].as_str().unwrap(),
    );
    assert!(start <= end && post[0]["start_time"].as_str().unwrap() <= start);

    assert_eq!(px.path, "/phoenix/v1/traces");
    assert_eq!(px.headers["content-type"], "application/x-protobuf");
    assert_eq!(px.headers["authorization"], "Bearer px-key");
    let body = String::from_utf8_lossy(&px.body);
    for text in [
        "openinference.span.kind",
        "CHAIN",
        "LLM",
        "Hello there",
        "px",
    ] {
        assert!(body.contains(text), "{text} missing");
    }

    // Turned off: nothing more is sent.
    let off = json!({"langSmith": {"credentialId": smith["id"], "status": false}});
    a.ok(
        Method::PUT,
        &format!("/chatflows/{id}"),
        json!({"analytic": off.to_string()}),
    )
    .await;
    a.ok(
        Method::POST,
        &format!("/internal-prediction/{id}"),
        json!({"question": "Again"}),
    )
    .await;
    tokio::time::sleep(Duration::from_millis(800)).await;
    assert_eq!(inbox.lock().unwrap().len(), 2);
}

#[tokio::test]
async fn a_failed_run_is_traced_with_its_error() {
    let (url, inbox) = service().await;
    let endpoint = format!("{url}/env");
    let a = App::owned(&[
        ("LANGSMITH_TRACING", "true"),
        ("LANGSMITH_API_KEY", "env-key"),
        ("LANGSMITH_ENDPOINT", &endpoint),
        ("LANGSMITH_PROJECT", "every-flow"),
    ])
    .await;
    let id = a.flow(broken_flow()).await;
    let r = a
        .req(
            Method::POST,
            &format!("/internal-prediction/{id}"),
            json!({"question": "Hi"}),
        )
        .await;
    assert!(!r.status.is_success());
    let got = wait_for(&inbox, 1).await;
    assert_eq!(got[0].path, "/env/runs/batch");
    assert_eq!(got[0].headers["x-api-key"], "env-key");
    let runs: Value = serde_json::from_slice(&got[0].body).unwrap();
    let root = &runs["post"][0];
    assert_eq!(root["session_name"], "every-flow");
    assert_eq!(root["inputs"]["input"], "Hi");
    assert!(
        root["error"].as_str().is_some_and(|e| !e.is_empty()),
        "{runs}"
    );
    // The key of the variables never reaches the flows.
    let vars = a.req(Method::GET, "/variables", Value::Null).await;
    assert!(!vars.text.contains("env-key"));
}
