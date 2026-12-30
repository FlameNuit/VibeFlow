//! Runs a compiled tool.

use serde_json::{Map, Value, json};
use std::time::{Duration, Instant};
use tokio::runtime::Handle;
use tokio_util::sync::CancellationToken;
use wasmi::{
    Caller, Config, Engine, Extern, Linker, Memory, Module, Store, StoreLimits, StoreLimitsBuilder,
    TypedResumableCall,
};

const MEMORY_LIMIT: usize = 256 * 1024 * 1024;
/// Size of an answer accepted from a web service.
const MAX_RESPONSE: usize = 20 * 1024 * 1024;
const MAX_LOGS: usize = 1000;
/// Work done between two looks at the clock: a few hundredths of a second.
const SLICE: u64 = 10_000_000;

#[derive(Debug, Clone, PartialEq)]
pub enum RunError {
    /// Error returned by the tool.
    Tool(String),
    Timeout(Duration),
    Cancelled,
}

impl std::fmt::Display for RunError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Tool(m) => f.write_str(m),
            Self::Timeout(d) => write!(f, "The tool ran for more than {} s", d.as_secs_f32()),
            Self::Cancelled => f.write_str("The tool was cancelled"),
        }
    }
}

impl std::error::Error for RunError {}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct ToolOutput {
    pub text: String,
    /// Lines written with `log`.
    pub logs: Vec<String>,
}

struct Host {
    handle: Handle,
    client: reqwest::Client,
    input: String,
    deadline: Instant,
    cancel: CancellationToken,
    limits: StoreLimits,
    /// Result of the last operation, until the tool copies it.
    pending: Vec<u8>,
    logs: Vec<String>,
    result: Option<Value>,
}

impl Host {
    fn call(&mut self, op: u32, text: String) -> String {
        match op {
            0 => std::mem::take(&mut self.input),
            1 => {
                let r = http(&self.client, &text, self.deadline, &self.cancel);
                self.handle.block_on(r).to_string()
            }
            2 => {
                if self.logs.len() < MAX_LOGS {
                    self.logs.push(text.chars().take(4000).collect());
                }
                String::new()
            }
            3 => {
                let left = self.deadline.saturating_duration_since(Instant::now());
                let wait = Duration::from_millis(text.parse().unwrap_or(0)).min(left);
                let cancel = self.cancel.clone();
                self.handle.block_on(async {
                    tokio::select! {
                        _ = tokio::time::sleep(wait) => {}
                        _ = cancel.cancelled() => {}
                    }
                });
                String::new()
            }
            4 => chrono::Utc::now().timestamp_millis().to_string(),
            5 => {
                self.result = serde_json::from_str(&text).ok();
                String::new()
            }
            6 => local_time(&text)
                .map_or_else(|e| json!({"error": e}), |t| json!({"text": t}))
                .to_string(),
            _ => String::new(),
        }
    }
}

fn local_time(request: &str) -> Result<String, String> {
    use std::fmt::Write;
    let v: Value = serde_json::from_str(request).map_err(|e| e.to_string())?;
    let zone = v[0].as_str().unwrap_or("");
    let zone: chrono_tz::Tz = if zone.is_empty() { "UTC" } else { zone }
        .parse()
        .map_err(|_| format!("Unknown time zone: {zone}"))?;
    let now = chrono::Utc::now().with_timezone(&zone);
    let mut out = String::new();
    // An unknown format is an error of `write!`, and a panic of `to_string`.
    write!(out, "{}", now.format(v[1].as_str().unwrap_or("%+")))
        .map_err(|_| "Unknown date format".to_string())?;
    Ok(out)
}

/// Sends the request of a tool; a network failure is returned as `{error}`.
async fn http(
    client: &reqwest::Client,
    req: &str,
    deadline: Instant,
    cancel: &CancellationToken,
) -> Value {
    let call = async {
        let r: Value = serde_json::from_str(req).map_err(|e| e.to_string())?;
        let method = r["method"].as_str().unwrap_or("GET").to_uppercase();
        let method =
            reqwest::Method::from_bytes(method.as_bytes()).map_err(|e| e.to_string())?;
        let mut b = client
            .request(method, r["url"].as_str().unwrap_or(""))
            .timeout(deadline.saturating_duration_since(Instant::now()));
        for (k, v) in r["headers"].as_object().into_iter().flatten() {
            let text = v.as_str().map_or_else(|| v.to_string(), str::to_string);
            b = b.header(k.as_str(), text);
        }
        if let Some(body) = r["body"].as_str() {
            b = b.body(body.to_string());
        }
        // The address may hold a key: it is left out of the message.
        let fail = |e: reqwest::Error| {
            let e = e.without_url();
            let cause = std::error::Error::source(&e).map(|c| format!(": {c}"));
            format!("{e}{}", cause.unwrap_or_default())
        };
        let mut resp = b.send().await.map_err(fail)?;
        let status = resp.status().as_u16();
        let headers: Map<String, Value> = resp
            .headers()
            .iter()
            .map(|(k, v)| (k.to_string(), json!(String::from_utf8_lossy(v.as_bytes()))))
            .collect();
        let mut body = vec![];
        while let Some(chunk) = resp.chunk().await.map_err(fail)? {
            if body.len() + chunk.len() > MAX_RESPONSE {
                return Err("The answer is larger than 20 MB".to_string());
            }
            body.extend_from_slice(&chunk);
        }
        let body = String::from_utf8_lossy(&body);
        Ok(json!({"status": status, "headers": headers, "body": body}))
    };
    tokio::select! {
        r = call => r.unwrap_or_else(|e| json!({"error": e})),
        _ = cancel.cancelled() => json!({"error": "cancelled"}),
    }
}

/// Runs a compiled tool with `input`: `{args, vars, flow}`.
pub async fn run(
    client: reqwest::Client,
    wasm: Vec<u8>,
    input: Value,
    timeout: Duration,
    cancel: CancellationToken,
) -> Result<ToolOutput, RunError> {
    let handle = Handle::current();
    tokio::task::spawn_blocking(move || {
        let host = Host {
            handle,
            client,
            input: input.to_string(),
            deadline: Instant::now() + timeout,
            cancel,
            limits: StoreLimitsBuilder::new()
                .memory_size(MEMORY_LIMIT)
                .table_elements(100_000)
                .instances(1)
                .memories(1)
                .build(),
            pending: vec![],
            logs: vec![],
            result: None,
        };
        run_blocking(&wasm, host, timeout)
    })
    .await
    .map_err(|e| RunError::Tool(e.to_string()))?
}

fn memory(caller: &Caller<'_, Host>) -> Result<Memory, wasmi::Error> {
    caller
        .get_export("memory")
        .and_then(Extern::into_memory)
        .ok_or_else(|| wasmi::Error::new("The tool has no memory"))
}

fn host_call(
    mut caller: Caller<'_, Host>,
    op: u32,
    ptr: u32,
    len: u32,
) -> Result<u32, wasmi::Error> {
    let (data, host) = memory(&caller)?.data_and_store_mut(&mut caller);
    let from = ptr as usize;
    let text = data
        .get(from..from.saturating_add(len as usize))
        .ok_or_else(|| wasmi::Error::new("Text outside of the memory"))?;
    let text = String::from_utf8_lossy(text).into_owned();
    host.pending = host.call(op, text).into_bytes();
    Ok(host.pending.len() as u32)
}

fn host_take(mut caller: Caller<'_, Host>, ptr: u32) -> Result<(), wasmi::Error> {
    let (data, host) = memory(&caller)?.data_and_store_mut(&mut caller);
    let bytes = std::mem::take(&mut host.pending);
    let from = ptr as usize;
    data.get_mut(from..from.saturating_add(bytes.len()))
        .ok_or_else(|| wasmi::Error::new("Text outside of the memory"))?
        .copy_from_slice(&bytes);
    Ok(())
}

fn run_blocking(wasm: &[u8], host: Host, timeout: Duration) -> Result<ToolOutput, RunError> {
    let fail = |e: wasmi::Error| RunError::Tool(format!("The tool stopped: {e}"));
    let mut config = Config::default();
    config.consume_fuel(true);
    let engine = Engine::new(&config);
    let module = Module::new(&engine, wasm).map_err(fail)?;
    let (deadline, cancel) = (host.deadline, host.cancel.clone());
    let interrupted = || {
        if cancel.is_cancelled() {
            Some(RunError::Cancelled)
        } else {
            (Instant::now() >= deadline).then_some(RunError::Timeout(timeout))
        }
    };
    let mut store = Store::new(&engine, host);
    store.limiter(|h| &mut h.limits);
    store.set_fuel(SLICE).map_err(fail)?;
    let mut linker = Linker::new(&engine);
    linker
        .func_wrap("vibeflow", "call", host_call)
        .and_then(|l| l.func_wrap("vibeflow", "take", host_take))
        .map_err(|e| RunError::Tool(e.to_string()))?;
    let instance = linker
        .instantiate_and_start(&mut store, &module)
        .map_err(fail)?;
    let main = instance
        .get_typed_func::<(), ()>(&store, "vibeflow_run")
        .map_err(fail)?;
    let mut call = main.call_resumable(&mut store, ());
    let end = loop {
        match call {
            Ok(TypedResumableCall::OutOfFuel(paused)) => {
                if let Some(e) = interrupted() {
                    return Err(e);
                }
                let fuel = SLICE.max(paused.required_fuel());
                store.set_fuel(fuel).map_err(fail)?;
                call = paused.resume(&mut store);
            }
            Ok(TypedResumableCall::Finished(())) => break Ok(()),
            Ok(TypedResumableCall::HostTrap(t)) => {
                break Err(RunError::Tool(t.host_error().to_string()));
            }
            Err(e) => break Err(fail(e)),
        }
    };
    if let Some(e) = interrupted() {
        return Err(e);
    }
    let host = store.into_data();
    // A panic leaves its message, then stops the program.
    match host.result {
        Some(v) if v["error"].is_string() => {
            Err(RunError::Tool(v["error"].as_str().unwrap_or("").into()))
        }
        Some(v) if end.is_ok() => Ok(ToolOutput {
            text: v["text"].as_str().unwrap_or("").into(),
            logs: host.logs,
        }),
        _ => Err(end.err().unwrap_or_else(|| RunError::Tool("The tool returned nothing".into()))),
    }
}
