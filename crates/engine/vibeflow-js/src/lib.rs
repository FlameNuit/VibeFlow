//! Runs the JavaScript of Custom Function nodes and custom tools in an isolated QuickJS engine.
//!
//! The code has no access to the file system, the processes nor the environment. `fetch` is
//! provided by the host. Memory and duration are limited, and the run can be cancelled.

use rquickjs::function::Func;
use rquickjs::{CatchResultExt, Context, Ctx, Runtime};
use serde_json::{Map, Value, json};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;

const MEMORY_LIMIT: usize = 256 * 1024 * 1024;
const STACK_LIMIT: usize = 1024 * 1024;
/// Body size accepted from `fetch`.
const MAX_RESPONSE: usize = 20 * 1024 * 1024;

const PRELUDE: &str = include_str!("prelude.js");

#[derive(Debug, Clone, PartialEq)]
pub enum JsError {
    /// Exception thrown by the code.
    Script(String),
    Timeout(Duration),
    Cancelled,
}

impl std::fmt::Display for JsError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            JsError::Script(m) => f.write_str(m),
            JsError::Timeout(d) => write!(f, "JavaScript execution exceeded {} s", d.as_secs_f32()),
            JsError::Cancelled => f.write_str("JavaScript execution cancelled"),
        }
    }
}

impl std::error::Error for JsError {}

#[derive(Debug, Clone, PartialEq)]
pub struct JsOutput {
    /// Value returned by the code (`null` when it returns nothing).
    pub value: Value,
    /// Lines written with `console`.
    pub logs: Vec<String>,
}

/// Runs `code` as the body of an asynchronous function; each entry of `globals` is a variable.
pub async fn run(
    client: reqwest::Client,
    code: &str,
    globals: Map<String, Value>,
    timeout: Duration,
    cancel: CancellationToken,
) -> Result<JsOutput, JsError> {
    let code = code.to_string();
    let handle = tokio::runtime::Handle::current();
    tokio::task::spawn_blocking(move || {
        run_blocking(&handle, client, &code, globals, timeout, cancel)
    })
    .await
    .map_err(|e| JsError::Script(e.to_string()))?
}

/// Names injected as global variables must be identifiers.
fn is_identifier(s: &str) -> bool {
    s.chars()
        .next()
        .is_some_and(|c| c.is_alphabetic() || matches!(c, '_' | '$'))
        && s.chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '_' | '$'))
}

fn run_blocking(
    handle: &tokio::runtime::Handle,
    client: reqwest::Client,
    code: &str,
    globals: Map<String, Value>,
    timeout: Duration,
    cancel: CancellationToken,
) -> Result<JsOutput, JsError> {
    let deadline = Instant::now() + timeout;
    let logs = Arc::new(Mutex::new(Vec::new()));
    let script = |e: &dyn std::fmt::Display| JsError::Script(e.to_string());
    let rt = Runtime::new().map_err(|e| script(&e))?;
    rt.set_memory_limit(MEMORY_LIMIT);
    rt.set_max_stack_size(STACK_LIMIT);
    let stop = cancel.clone();
    rt.set_interrupt_handler(Some(Box::new(move || {
        stop.is_cancelled() || Instant::now() > deadline
    })));
    let context = Context::full(&rt).map_err(|e| script(&e))?;
    let interrupted = || {
        if cancel.is_cancelled() {
            Some(JsError::Cancelled)
        } else {
            (Instant::now() > deadline).then_some(JsError::Timeout(timeout))
        }
    };

    let globals: Map<String, Value> = globals
        .into_iter()
        .filter(|(k, _)| is_identifier(k))
        .collect();
    let (h, c) = (handle.clone(), cancel.clone());
    let sink = logs.clone();
    context
        .with(|ctx| -> Result<(), String> {
            let g = ctx.globals();
            let http = move |req: String| -> String {
                h.block_on(http(&client, &req, deadline, &c)).to_string()
            };
            g.set("__http", Func::from(http))
                .map_err(|e| e.to_string())?;
            g.set(
                "__log",
                Func::from(move |line: String| {
                    let mut l = sink.lock().unwrap_or_else(|p| p.into_inner());
                    if l.len() < 1000 {
                        l.push(line);
                    }
                }),
            )
            .map_err(|e| e.to_string())?;
            g.set("__globals", Value::Object(globals).to_string())
                .map_err(|e| e.to_string())?;
            g.set("__code", code).map_err(|e| e.to_string())?;
            eval(&ctx, PRELUDE)
        })
        .map_err(|e| interrupted().unwrap_or(JsError::Script(e)))?;

    loop {
        while rt.is_job_pending() {
            // The failure of a job reaches the promise of the code, which records it.
            let _ = context.with(|ctx| ctx.drain_jobs());
            if let Some(e) = interrupted() {
                return Err(e);
            }
        }
        let (done, delay) = context.with(|ctx| {
            let done: Option<String> = ctx.globals().get("__result").ok().flatten();
            let delay: f64 = ctx.eval("__nextTimer()").unwrap_or(-1.0);
            (done, delay)
        });
        if let Some(text) = done {
            let v: Value = serde_json::from_str(&text).map_err(|e| script(&e))?;
            if let Some(e) = v["error"].as_str() {
                return Err(interrupted().unwrap_or(JsError::Script(e.to_string())));
            }
            let logs = std::mem::take(&mut *logs.lock().unwrap_or_else(|p| p.into_inner()));
            return Ok(JsOutput {
                value: v["value"].clone(),
                logs,
            });
        }
        if let Some(e) = interrupted() {
            return Err(e);
        }
        if delay < 0.0 {
            return Err(JsError::Script(
                "The function never returns: a promise stays pending".into(),
            ));
        }
        let wait = Duration::from_millis(delay as u64)
            .min(deadline.saturating_duration_since(Instant::now()) + Duration::from_millis(1));
        handle.block_on(async {
            tokio::select! {
                _ = tokio::time::sleep(wait) => {}
                _ = cancel.cancelled() => {}
            }
        });
        if let Some(e) = interrupted() {
            return Err(e);
        }
        context
            .with(|ctx| eval(&ctx, "__runTimer()"))
            .map_err(|e| interrupted().unwrap_or(JsError::Script(e)))?;
    }
}

fn eval(ctx: &Ctx<'_>, src: &str) -> Result<(), String> {
    ctx.eval::<(), _>(src).catch(ctx).map_err(|e| e.to_string())
}

/// Executes the request of `fetch`; a network failure is returned as `{error}`.
async fn http(
    client: &reqwest::Client,
    req: &str,
    deadline: Instant,
    cancel: &CancellationToken,
) -> Value {
    let call = async {
        let r: Value = serde_json::from_str(req).map_err(|e| e.to_string())?;
        let method = reqwest::Method::from_bytes(
            r["method"]
                .as_str()
                .unwrap_or("GET")
                .to_uppercase()
                .as_bytes(),
        )
        .map_err(|e| e.to_string())?;
        let mut b = client
            .request(method, r["url"].as_str().unwrap_or(""))
            .timeout(deadline.saturating_duration_since(Instant::now()));
        for (k, v) in r["headers"].as_object().into_iter().flatten() {
            b = b.header(
                k.as_str(),
                v.as_str()
                    .map(str::to_string)
                    .unwrap_or_else(|| v.to_string()),
            );
        }
        if let Some(body) = r["body"].as_str() {
            b = b.body(body.to_string());
        }
        let mut resp = b.send().await.map_err(|e| e.to_string())?;
        let status = resp.status();
        let url = resp.url().to_string();
        let headers: Map<String, Value> = resp
            .headers()
            .iter()
            .map(|(k, v)| (k.to_string(), json!(String::from_utf8_lossy(v.as_bytes()))))
            .collect();
        let mut body = vec![];
        while let Some(chunk) = resp.chunk().await.map_err(|e| e.to_string())? {
            if body.len() + chunk.len() > MAX_RESPONSE {
                return Err(format!(
                    "Response larger than {} MB",
                    MAX_RESPONSE / 1024 / 1024
                ));
            }
            body.extend_from_slice(&chunk);
        }
        Ok::<Value, String>(
            json!({"status": status.as_u16(), "statusText": status.canonical_reason().unwrap_or(""), "url": url, "headers": headers, "body": String::from_utf8_lossy(&body)}),
        )
    };
    tokio::select! {
        r = call => r.unwrap_or_else(|e| json!({"error": e})),
        _ = cancel.cancelled() => json!({"error": "cancelled"}),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    async fn js(code: &str, globals: Value) -> Result<JsOutput, JsError> {
        run(
            reqwest::Client::new(),
            code,
            globals.as_object().cloned().unwrap_or_default(),
            Duration::from_secs(5),
            CancellationToken::new(),
        )
        .await
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn values_variables_and_logs() {
        let r = js(
            "console.log('a', {b: 1}); return $x + $flow.state.n",
            json!({"$x": 2, "$flow": {"state": {"n": 3}}}),
        )
        .await
        .unwrap();
        assert_eq!(
            r,
            JsOutput {
                value: json!(5),
                logs: vec!["a {\"b\":1}".into()]
            }
        );
        assert_eq!(js("", json!({})).await.unwrap().value, Value::Null);
        assert_eq!(
            js("return {a: [1, 'é']}", json!({})).await.unwrap().value,
            json!({"a": [1, "é"]})
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn errors_are_reported() {
        assert!(
            matches!(js("throw new Error('boom')", json!({})).await, Err(JsError::Script(m)) if m.contains("boom"))
        );
        assert!(
            matches!(js("return (", json!({})).await, Err(JsError::Script(m)) if m.contains("SyntaxError"))
        );
        assert!(
            matches!(js("require('fs')", json!({})).await, Err(JsError::Script(m)) if m.contains("fs"))
        );
        assert!(
            matches!(js("await new Promise(() => {})", json!({})).await, Err(JsError::Script(m)) if m.contains("never returns"))
        );
        // The code cannot close the wrapper function to leave it.
        assert!(js("}); (() => {", json!({})).await.is_err());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn endless_code_is_interrupted() {
        let t = Duration::from_millis(300);
        let r = run(
            reqwest::Client::new(),
            "while (true) {}",
            Map::new(),
            t,
            CancellationToken::new(),
        )
        .await;
        assert_eq!(r, Err(JsError::Timeout(t)));
        let cancel = CancellationToken::new();
        let c = cancel.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(100)).await;
            c.cancel();
        });
        let started = Instant::now();
        let r = run(
            reqwest::Client::new(),
            "await new Promise(r => setTimeout(r, 60000))",
            Map::new(),
            Duration::from_secs(60),
            cancel,
        )
        .await;
        assert_eq!(r, Err(JsError::Cancelled));
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn timers_run_in_order() {
        let r = js("const o = []; setTimeout(() => o.push(2), 30); setTimeout(() => o.push(1), 5); await new Promise(r => setTimeout(r, 60)); return o", json!({})).await.unwrap();
        assert_eq!(r.value, json!([1, 2]));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn fetch_and_axios() {
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        tokio::spawn(async move {
            loop {
                let (mut s, _) = l.accept().await.unwrap();
                let mut buf = vec![0u8; 4096];
                let n = s.read(&mut buf).await.unwrap();
                let req = String::from_utf8_lossy(&buf[..n]).to_string();
                let body = json!({"echo": req.split("\r\n\r\n").nth(1), "auth": req.to_lowercase().contains("authorization: bearer t")}).to_string();
                s.write_all(format!("HTTP/1.1 201 Created\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes()).await.unwrap();
            }
        });
        let code = "const fetch = require('node-fetch');
            const r = await fetch($url, {method: 'POST', headers: {Authorization: 'Bearer T'}, body: 'hello'});
            const d = await r.json();
            const a = await require('axios').post($url, {x: 1});
            let failed = false; try { await fetch('http://127.0.0.1:1/'); } catch (e) { failed = true; }
            return [r.ok, r.status, r.headers.get('Content-Type'), d, a.data.echo, failed]";
        let r = js(code, json!({"$url": format!("http://127.0.0.1:{port}/")}))
            .await
            .unwrap();
        assert_eq!(
            r.value,
            json!([true, 201, "application/json", {"echo": "hello", "auth": true}, "{\"x\":1}", true])
        );
    }
}
