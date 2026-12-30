use super::*;
use serde_json::{Value, json};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_util::sync::CancellationToken;

async fn run_for(source: &str, input: Value, limit: Duration) -> Result<ToolOutput, RunError> {
    let wasm = compile(source).await.unwrap();
    let client = reqwest::Client::new();
    run(client, wasm, input, limit, CancellationToken::new()).await
}

#[tokio::test(flavor = "multi_thread")]
async fn a_tool_reads_its_input_and_calls_a_service() {
    let server = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = server.local_addr().unwrap();
    let seen = tokio::spawn(async move {
        let (mut s, _) = server.accept().await.unwrap();
        let mut b = vec![0; 4096];
        let n = s.read(&mut b).await.unwrap();
        let body = r#"{"main":[{"temp":21.5}],"name":"Yaound\u00e9 \ud83c\udde8\ud83c\uddf2"}"#;
        let r = format!("HTTP/1.1 200 OK\r\nX-Kind: test\r\nContent-Length: {}\r\n\r\n{body}", body.len());
        s.write_all(r.as_bytes()).await.unwrap();
        String::from_utf8_lossy(&b[..n]).into_owned()
    });
    let source = r#"
use vibeflow::*;

pub fn run(input: &Input) -> Result<Json> {
    let r = post(input.var("BASE")?)
        .query("q", input.text("city"))
        .bearer(input.var("KEY")?)
        .json(json!({"days": input.number("days"), "list": [1, "a", null, {"x": input.flag("ok")}]}))
        .send()?
        .ok()?;
    log("answered");
    let v = r.json()?;
    Ok(json!({"temp": v.at("main.0.temp"), "city": v["name"], "kind": r.header("x-kind"), "session": input.flow()["sessionId"], "none": v.at("a.b")}))
}
"#;
    let input = json!({
        "args": {"city": "Yaoundé & co", "days": "3", "ok": true},
        "vars": {"BASE": format!("http://{addr}/w"), "KEY": "k1"},
        "flow": {"sessionId": "s1"},
    });
    let out = run_for(source, input, Duration::from_secs(10)).await.unwrap();
    let v: Value = serde_json::from_str(&out.text).unwrap();
    assert_eq!(v, json!({"temp": 21.5, "city": "Yaoundé 🇨🇲", "kind": "test", "session": "s1", "none": null}));
    assert_eq!(out.logs, ["answered"]);
    let seen = seen.await.unwrap();
    assert!(seen.starts_with("POST /w?q=Yaound%C3%A9%20%26%20co HTTP/1.1"), "{seen}");
    assert!(seen.to_lowercase().contains("authorization: bearer k1"), "{seen}");
    assert!(seen.ends_with(r#"{"days":3,"list":[1,"a",null,{"x":true}]}"#), "{seen}");
}

#[tokio::test(flavor = "multi_thread")]
async fn errors_and_limits() {
    // One tool for every case: a compilation is the slow part.
    let source = r#"
use vibeflow::*;

fn deep(n: u64) -> u64 { if n == 0 { 0 } else { 1 + deep(std::hint::black_box(n) + 1) } }

pub fn run(input: &Input) -> Result<String> {
    match input.text("do").as_str() {
        "error" => Err("boom".into()),
        "var" => input.var("MISSING"),
        "panic" => { let v: Vec<i32> = vec![]; Ok(v[input.args().items().len()].to_string()) }
        "loop" => loop { std::hint::black_box(1); },
        "memory" => { let mut v: Vec<Vec<u8>> = vec![]; loop { v.push(vec![1; 10_000_000]); } }
        "deep" => Ok(deep(1).to_string()),
        "sleep" => { sleep_ms(60_000); Ok("late".into()) }
        "time" => local_time("Africa/Douala", "%Z %Y"),
        "zone" => local_time("Nowhere", "%Y"),
        "file" => std::fs::read_to_string("/etc/hosts").map_err(|e| Error(e.to_string())),
        "env" => std::env::var("PATH").map_err(|e| Error(e.to_string())),
        "bad" => Ok(get("http://127.0.0.1:1/?key=secret").send()?.text()),
        _ => Ok(format!("{}", now_ms() > 1_700_000_000_000)),
    }
}
"#;
    let wasm = compile(source).await.unwrap();
    let go = |what: &str, ms: u64| {
        let input = json!({"args": {"do": what}});
        let limit = Duration::from_millis(ms);
        run(reqwest::Client::new(), wasm.clone(), input, limit, CancellationToken::new())
    };
    let text = |r: Result<ToolOutput, RunError>| match r {
        Err(RunError::Tool(m)) => m,
        other => panic!("{other:?}"),
    };
    assert_eq!(go("", 5000).await.unwrap().text, "true");
    assert_eq!(text(go("error", 5000).await), "boom");
    assert!(text(go("var", 5000).await).contains("Create the variable MISSING"));
    assert!(text(go("panic", 5000).await).contains("index out of bounds"));
    assert!(text(go("deep", 20_000).await).contains("stopped"));
    assert!(text(go("memory", 60_000).await).contains("stopped"));
    assert!(go("time", 5000).await.unwrap().text.starts_with("WAT 20"));
    assert!(text(go("zone", 5000).await).contains("Unknown time zone"));
    text(go("file", 5000).await);
    text(go("env", 5000).await);
    let bad = text(go("bad", 5000).await);
    assert!(!bad.contains("secret"), "{bad}");
    for what in ["loop", "sleep"] {
        let from = Instant::now();
        let limit = Duration::from_millis(300);
        assert_eq!(go(what, 300).await, Err(RunError::Timeout(limit)), "{what}");
        assert!(from.elapsed() < Duration::from_secs(5), "{what}");
        let cancel = CancellationToken::new();
        let c = cancel.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(200)).await;
            c.cancel();
        });
        let input = json!({"args": {"do": what}});
        let limit = Duration::from_secs(60);
        let r = run(reqwest::Client::new(), wasm.clone(), input, limit, cancel).await;
        assert_eq!(r, Err(RunError::Cancelled), "{what}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn wrong_sources_are_explained() {
    let e = compile("use vibeflow::*;\npub fn run(input: &Input) -> String {\n    input.txt(\"a\")\n}")
        .await
        .unwrap_err();
    assert!(matches!(&e, CompileError::Source(m) if m.contains("tool.rs:3:11") && m.contains("txt")), "{e}");
    for (code, word) in [
        ("const A: &str = include_str!(\"/etc/passwd\");", "include_str"),
        ("fn a() { std::r#include_bytes!(\"x\"); }", "include_bytes"),
        ("const A: &str = env!(\"PATH\");", "env"),
        ("fn a() { unsafe {} }", "unsafe"),
        ("#[path = \"/etc/passwd\"] mod x;", "single file"),
        ("macro_rules! m { () => { mod x; } }", "single file"),
    ] {
        let source = format!("{code}\npub fn run(_: &vibeflow::Input) -> String {{ String::new() }}");
        let e = compile(&source).await.unwrap_err();
        assert!(matches!(&e, CompileError::Source(m) if m.contains(word)), "{code}: {e}");
    }
}

#[test]
fn languages_are_told_apart() {
    assert!(is_rust("use vibeflow::*;\npub fn run(i: &Input) -> String { i.text(\"a\") }"));
    assert!(is_rust("use vibeflow::*;\npub fn run(i: &Input) -> String { "));
    assert!(!is_rust("const fetch = require('node-fetch');\nreturn await fetch($url)"));
    assert!(!is_rust(""));
    assert_ne!(source_key("a"), source_key("b"));
    assert_eq!(source_key("a\r\nb"), source_key("a\nb"));
}

/// The examples shown to the persons and to the agents must compile.
#[tokio::test]
async fn documented_examples_compile() {
    let page = include_str!("../../../frontend/vibeflow-ui/src/pages/tools.rs");
    let from = page.split("const EXAMPLE: &str = r#\"").nth(1).unwrap();
    let skill = include_str!("../../../../assets/skills/Vibeflow_Custom_Tools_Creator/SKILL.md");
    let json = skill.split("```json").nth(1).unwrap().split("```").next().unwrap();
    let tool: serde_json::Value = serde_json::from_str(json).unwrap();
    let (a, b) = tokio::join!(
        compile(from.split("\"#;").next().unwrap()),
        compile(tool["func"].as_str().unwrap())
    );
    a.unwrap();
    b.unwrap();
}
