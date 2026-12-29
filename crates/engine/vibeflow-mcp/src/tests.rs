use super::*;
use crate::http::SseParser;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use futures::StreamExt;

const LIMIT: Duration = Duration::from_secs(20);

#[test]
fn configurations() {
    let p = |t: &str| ServerConfig::parse(&json!(t));
    assert_eq!(
        p(r#"{"command": "npx", "args": ["-y", 3], "env": {"A": 1}}"#).expect("stdio"),
        ServerConfig::Stdio {
            command: "npx".into(),
            args: vec!["-y".into(), "3".into()],
            env: [("A".to_string(), "1".to_string())].into(),
            cwd: None
        }
    );
    let wrapped = p(r#"{"mcpServers": {"x": {"url": "https://x.io/mcp", "headers": {"K": "v"}}}}"#);
    assert!(matches!(wrapped, Ok(ServerConfig::Http { url, .. }) if url == "https://x.io/mcp"));
    for bad in [
        "{",
        "[]",
        "{}",
        r#"{"url": "ftp://x"}"#,
        r#"{"url": "x"}"#,
        r#"{"command": ""}"#,
        r#"{"command": "a", "args": "b"}"#,
        r#"{"mcpServers": {}}"#,
    ] {
        assert!(matches!(p(bad), Err(McpError::Config(_))), "{bad}");
    }
}

#[test]
fn sse_events_cut_anywhere() {
    let body =
        "event: endpoint\r\ndata: /m?s=1\r\n\r\n: comment\n\ndata: {\"a\":\ndata: \"é\"}\n\n";
    for size in [1, 2, 7, 500] {
        let mut p = SseParser::default();
        let events: Vec<_> = body
            .as_bytes()
            .chunks(size)
            .flat_map(|c| p.push(c))
            .collect();
        assert_eq!(
            events,
            [
                ("endpoint".to_string(), "/m?s=1".to_string()),
                (String::new(), "{\"a\":\n\"é\"}".to_string())
            ]
        );
    }
}

/// Answers of a small server with the tools `add` and `fail`, on two pages.
fn answer(msg: &Value) -> Option<Value> {
    let id = msg.get("id")?;
    let p = &msg["params"];
    let result = match msg["method"].as_str()? {
        "initialize" => {
            json!({"protocolVersion": "2025-03-26", "capabilities": {"tools": {}}, "serverInfo": {"name": "t", "version": "1"}})
        }
        "tools/list" if p["cursor"].is_null() => {
            json!({"tools": [{"name": "add", "description": "Adds", "inputSchema": {"type": "object"}}], "nextCursor": "2"})
        }
        "tools/list" => json!({"tools": [{"name": "fail"}]}),
        "tools/call" if p["name"] == "add" => {
            let n = p["arguments"]["a"].as_i64()? + p["arguments"]["b"].as_i64()?;
            json!({"content": [{"type": "text", "text": n.to_string()}, {"type": "image", "mimeType": "image/png", "data": ""}]})
        }
        "tools/call" => json!({"content": [{"type": "text", "text": "broken"}], "isError": true}),
        _ => {
            return Some(
                json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32601, "message": "no"}}),
            );
        }
    };
    Some(json!({"jsonrpc": "2.0", "id": id, "result": result}))
}

async fn serve(app: Router) -> String {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("port");
    let url = format!("http://{}/mcp", l.local_addr().expect("address"));
    tokio::spawn(async move { axum::serve(l, app).await });
    url
}

async fn exercise(cfg: ServerConfig) {
    let c = Client::connect(&cfg, LIMIT).await.expect("connection");
    let tools = c.list_tools().await.expect("list");
    let names: Vec<&str> = tools.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(names, ["add", "fail"]);
    let cancel = CancellationToken::new();
    let r = c.call_tool("add", json!({"a": 2, "b": 3}), &cancel).await;
    assert_eq!(r.expect("call"), "5\n[image image/png]");
    let r = c.call_tool("fail", Value::Null, &cancel).await;
    assert!(matches!(r, Err(McpError::Protocol(m)) if m == "broken"));
    cancel.cancel();
    let r = c.call_tool("add", json!({"a": 1, "b": 1}), &cancel).await;
    assert!(matches!(r, Err(McpError::Aborted) | Ok(_)));

    let chosen = server_tools("srv", &cfg, &["fail".into()], LIMIT, 10)
        .await
        .expect("tools");
    assert_eq!(chosen.len(), 1);
    assert_eq!(chosen[0].name(), "srv__fail");
    assert!(
        server_tools("srv", &cfg, &["nope".into()], LIMIT, 10)
            .await
            .is_err()
    );
}

/// Streamable HTTP: a session, a secret header, JSON answers for the odd ids and SSE for the even.
#[tokio::test]
async fn streamable_http() {
    async fn handler(h: HeaderMap, Json(msg): Json<Value>) -> Response {
        if h.get("x-key").is_none_or(|v| v != "s3cret") {
            return StatusCode::UNAUTHORIZED.into_response();
        }
        if msg["method"] != "initialize" && h.get("mcp-session-id").is_none_or(|v| v != "S1") {
            return StatusCode::BAD_REQUEST.into_response();
        }
        let Some(a) = answer(&msg) else {
            return StatusCode::ACCEPTED.into_response();
        };
        let session = [("mcp-session-id", "S1")];
        if msg["id"].as_u64().is_some_and(|i| i % 2 == 0) {
            let note = json!({"jsonrpc": "2.0", "method": "notifications/message", "params": {}});
            let body = format!("data: {note}\n\nevent: message\ndata: {a}\n\n");
            return (session, [("content-type", "text/event-stream")], body).into_response();
        }
        (session, Json(a)).into_response()
    }
    let url = serve(Router::new().route("/mcp", post(handler))).await;
    let cfg = |k: &str| ServerConfig::parse(&json!({"url": url, "headers": {"X-Key": k}}));
    exercise(cfg("s3cret").expect("configuration")).await;
    let e = Client::connect(&cfg("bad").expect("configuration"), LIMIT)
        .await
        .err()
        .expect("refused");
    assert!(e.to_string().contains("401"), "{e}");
}

/// Older transport: the POST on the address is refused, the answers come on the GET stream.
#[tokio::test]
async fn http_with_sse() {
    type Out = Arc<Mutex<Option<tokio::sync::mpsc::UnboundedSender<String>>>>;
    async fn open(State(out): State<Out>) -> Response {
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel::<String>();
        let _ = tx.send("event: endpoint\ndata: /messages?s=1\n\n".into());
        *out.lock().expect("lock") = Some(tx);
        let body = futures::stream::unfold(rx, |mut rx| async {
            rx.recv()
                .await
                .map(|s| (Ok::<_, std::io::Error>(Bytes::from(s)), rx))
        });
        (
            [("content-type", "text/event-stream")],
            axum::body::Body::from_stream(body.boxed()),
        )
            .into_response()
    }
    async fn message(State(out): State<Out>, Json(msg): Json<Value>) -> StatusCode {
        if let (Some(a), Some(tx)) = (answer(&msg), out.lock().expect("lock").as_ref()) {
            let _ = tx.send(format!("event: message\ndata: {a}\n\n"));
        }
        StatusCode::ACCEPTED
    }
    let app = Router::new()
        .route("/mcp", get(open))
        .route("/messages", post(message))
        .with_state(Out::default());
    let url = serve(app).await;
    exercise(ServerConfig::parse(&json!({"url": url})).expect("configuration")).await;
}

#[tokio::test]
async fn unreachable_servers() {
    let http = ServerConfig::parse(&json!({"url": "http://127.0.0.1:9/mcp"})).expect("http");
    assert!(matches!(
        Client::connect(&http, LIMIT).await,
        Err(McpError::Connect(_))
    ));
    let cmd = ServerConfig::parse(&json!({"command": "no-such-program-xyz"})).expect("command");
    let e = Client::connect(&cmd, LIMIT).await.err().expect("missing");
    assert!(e.to_string().contains("not installed"), "{e}");
    // A server that never answers.
    async fn slow() {
        tokio::time::sleep(Duration::from_secs(60)).await;
    }
    let url = serve(Router::new().route("/mcp", post(slow))).await;
    let cfg = ServerConfig::parse(&json!({"url": url})).expect("http");
    let e = Client::connect(&cfg, Duration::from_millis(300)).await;
    assert!(matches!(e, Err(McpError::Timeout(300))));
}

/// The test program, started again with a variable, plays the server on its stdin and stdout.
#[tokio::test]
async fn stdio() {
    let me = std::env::current_exe().expect("program");
    let cfg = |mode: &str| {
        ServerConfig::parse(&json!({
            "command": me, "env": {"MCP_TEST_SERVER": mode},
            "args": ["--exact", "tests::stdio_server", "--nocapture", "--test-threads=1"],
        }))
        .expect("configuration")
    };
    exercise(cfg("ok")).await;
    let e = Client::connect(&cfg("crash"), LIMIT)
        .await
        .err()
        .expect("crash");
    assert!(e.to_string().contains("no licence"), "{e}");
}

/// `stdio` again, in an application that holds a secret.
#[test]
fn secrets_stay_in_the_application() {
    let me = std::env::current_exe().expect("program");
    let r = std::process::Command::new(me)
        .args(["--exact", "tests::stdio"])
        .env("DATABASE_PASSWORD", "leak-test")
        .output()
        .expect("run");
    let text = String::from_utf8_lossy(&r.stdout);
    assert!(r.status.success() && text.contains("1 passed"), "{text}");
}

#[test]
fn stdio_server() {
    use std::io::{BufRead, Write};
    let Ok(mode) = std::env::var("MCP_TEST_SERVER") else {
        return;
    };
    if std::env::var_os("DATABASE_PASSWORD").is_some() {
        eprintln!("a secret of the application reached the server");
        std::process::exit(4);
    }
    if mode == "crash" {
        eprintln!("no licence");
        std::process::exit(3);
    }
    println!("server ready, this is not JSON");
    for line in std::io::stdin().lock().lines().map_while(Result::ok) {
        let Ok(msg) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        if msg["method"] == "initialize" {
            // A request of the server: the client must answer and go on.
            println!(
                "{}",
                json!({"jsonrpc": "2.0", "id": "srv-1", "method": "ping"})
            );
        }
        if let Some(a) = answer(&msg) {
            println!("{a}");
            let _ = std::io::stdout().flush();
        }
    }
    std::process::exit(0);
}
