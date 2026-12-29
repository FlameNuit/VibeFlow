//! Code Interpreter: Python run in a remote sandbox of E2B.
//!
//! Protocol of the service: `POST /v2/sandboxes` makes a sandbox, `POST /execute` on its address runs
//! the code and answers one JSON per line, `DELETE /sandboxes/{id}` ends it. The code runs on the
//! machines of E2B, never on this one; the key goes to the API only, never to the sandbox.

use crate::{ToolEnv, arg_str, truncate};
use async_trait::async_trait;
use base64::Engine;
use regex::Regex;
use reqwest::{Client, RequestBuilder};
use serde_json::{Map, Value, json};
use std::sync::LazyLock;
use std::time::Duration;
use vibeflow_node_api::NodeError;
use vibeflow_node_api::runtime::{Artifact, Tool, ToolCallContext};

pub const CODE_INTERPRETER: &str = "codeInterpreterE2B";
pub const E2B_API: &str = "https://api.e2b.app";

const TEMPLATE: &str = "code-interpreter-v1";
/// Port of the server that runs the code, in the sandbox.
const PORT: &str = "49999";
const RUN: Duration = Duration::from_secs(60);
/// The service ends the sandbox by itself after this time, if it was not deleted before.
const LIFETIME_S: u64 = 120;
const MAX_ANSWER: usize = 25 * 1024 * 1024;
const MAX_IMAGE: usize = 5 * 1024 * 1024;
const MAX_TEXT: usize = 500 * 1024;
const MAX_ARTIFACTS: usize = 10;
/// Characters of the warnings and of the traceback given to the model.
const MAX_DETAIL: usize = 3000;

const NAME: &str = "code_interpreter";
const DESCRIPTION: &str = "Runs Python code in an isolated sandbox and returns what it prints. \
Input is a complete Python script, without Markdown fences: nothing is kept from one call to the next, \
so define again every import and variable that you need. Print the values that you want to read. \
The usual data packages (numpy, pandas, matplotlib, scikit-learn) are installed. \
Call plt.show() to show a chart to the user.";

pub(crate) struct CodeInterpreter {
    name: String,
    description: String,
    key: String,
    api: String,
    /// One address for every sandbox (private installation); `None`: the address of each sandbox.
    sandbox: Option<String>,
    limit: Duration,
    max: usize,
}

struct Sandbox {
    id: String,
    url: String,
    headers: Vec<(&'static str, String)>,
}

impl CodeInterpreter {
    pub(crate) fn new(
        config: &Map<String, Value>,
        secret: &Map<String, Value>,
        env: &ToolEnv,
    ) -> Self {
        let get = |m: &Map<String, Value>, k: &str, default: &str| {
            let v = m.get(k).and_then(Value::as_str).unwrap_or("").trim();
            if v.is_empty() { default } else { v }.to_string()
        };
        Self {
            name: get(config, "toolName", NAME),
            description: get(config, "toolDesc", DESCRIPTION),
            key: get(secret, "e2bApiKey", ""),
            api: env.e2b_api.trim_end_matches('/').into(),
            sandbox: env
                .e2b_sandbox
                .as_ref()
                .map(|u| u.trim_end_matches('/').into()),
            limit: RUN,
            max: env.max_output,
        }
    }

    fn error(&self, m: impl std::fmt::Display) -> NodeError {
        let m = m.to_string();
        NodeError::Message(format!(
            "Code Interpreter: {}",
            if self.key.is_empty() {
                m
            } else {
                m.replace(&self.key, "***")
            }
        ))
    }

    fn unreachable(&self, e: reqwest::Error) -> NodeError {
        self.error(format!("E2B cannot be reached: {}", e.without_url()))
    }

    /// Answer of the API of the service, which says why it refuses.
    async fn api(&self, req: RequestBuilder) -> Result<Value, NodeError> {
        let r = req
            .header("X-API-Key", &self.key)
            .send()
            .await
            .map_err(|e| self.unreachable(e))?;
        let status = r.status();
        let text = r.text().await.map_err(|e| self.unreachable(e))?;
        let body: Value = serde_json::from_str(&text).unwrap_or_default();
        if status.is_success() {
            return Ok(body);
        }
        let reason = truncate(body["message"].as_str().unwrap_or("").into(), 300);
        Err(self.error(match status.as_u16() {
            401 | 403 => format!("E2B refuses the API key. {reason}"),
            429 => format!("E2B refuses for now: too many requests or sandboxes. {reason}"),
            s => format!("E2B answered {s}. {reason}"),
        }))
    }

    async fn open(&self, http: &Client) -> Result<Sandbox, NodeError> {
        let made = self
            .api(
                http.post(format!("{}/v2/sandboxes", self.api))
                    .json(&json!({"templateID": TEMPLATE, "timeout": LIFETIME_S})),
            )
            .await?;
        let part = |k: &str| {
            let v = made[k].as_str().filter(|v| !v.is_empty())?;
            v.chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
                .then(|| v.to_string())
        };
        let id = part("sandboxID").ok_or_else(|| self.error("E2B gave no sandbox"))?;
        let url = self.sandbox.clone().unwrap_or_else(|| {
            // `https://api.<domain>`: the sandboxes are beside the API.
            let domain = part("domain").unwrap_or_else(|| {
                let host = self.api.split("://").last().unwrap_or("");
                host.strip_prefix("api.").unwrap_or(host).into()
            });
            format!("https://{PORT}-{id}.{domain}")
        });
        let mut headers = vec![
            ("E2b-Sandbox-Id", id.clone()),
            ("E2b-Sandbox-Port", PORT.into()),
        ];
        for (header, k) in [
            ("X-Access-Token", "envdAccessToken"),
            ("E2B-Traffic-Access-Token", "trafficAccessToken"),
        ] {
            if let Some(token) = made[k].as_str().filter(|t| !t.is_empty()) {
                headers.push((header, token.into()));
            }
        }
        Ok(Sandbox { id, url, headers })
    }

    async fn execute(
        &self,
        http: &Client,
        sandbox: &Sandbox,
        code: &str,
        run: &mut Run,
    ) -> Result<(), NodeError> {
        let mut req = http
            .post(format!("{}/execute", sandbox.url))
            .json(&json!({"code": code, "language": "python"}));
        for (k, v) in &sandbox.headers {
            req = req.header(*k, v);
        }
        let mut r = req.send().await.map_err(|e| self.unreachable(e))?;
        let status = r.status();
        if !status.is_success() {
            let text = r.text().await.unwrap_or_default();
            return Err(self.error(format!(
                "the sandbox answered {}. {}",
                status.as_u16(),
                truncate(text.trim().into(), 300)
            )));
        }
        let (mut line, mut size) = (Vec::new(), 0);
        while let Some(chunk) = r.chunk().await.map_err(|e| self.unreachable(e))? {
            size += chunk.len();
            if size > MAX_ANSWER {
                return Err(self.error("the code gives too much data"));
            }
            for part in chunk.split_inclusive(|b| *b == b'\n') {
                line.extend_from_slice(part);
                if part.ends_with(b"\n") {
                    run.read(&line);
                    line.clear();
                }
            }
        }
        run.read(&line);
        Ok(())
    }
}

/// What a run gave.
#[derive(Default)]
struct Run {
    stdout: String,
    stderr: String,
    results: Vec<String>,
    error: Option<String>,
    artifacts: Vec<Artifact>,
    images: usize,
    notes: Vec<String>,
    ended: bool,
}

static COLOURS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new("\u{1b}\\[[0-9;]*m").expect("valid expression"));

fn as_text(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        v => v.to_string(),
    }
}

impl Run {
    /// One line of the answer.
    fn read(&mut self, line: &[u8]) {
        let Ok(m) = serde_json::from_slice::<Value>(line) else {
            return;
        };
        match m["type"].as_str().unwrap_or("") {
            "stdout" => self.stdout += &as_text(&m["text"]),
            "stderr" => self.stderr += &as_text(&m["text"]),
            "error" => {
                let trace = as_text(&m["traceback"]);
                let trace = COLOURS.replace_all(&trace, "");
                let start = trace.chars().count().saturating_sub(MAX_DETAIL);
                let end: String = trace.chars().skip(start).collect();
                self.error = Some(format!(
                    "{}: {}\n{}",
                    as_text(&m["name"]),
                    truncate(as_text(&m["value"]), MAX_DETAIL),
                    end.trim()
                ));
            }
            "result" => self.result(&m),
            "end_of_execution" => self.ended = true,
            _ => {}
        }
    }

    /// The same value comes in several forms: the picture first, then the page, then the texts.
    fn result(&mut self, m: &Value) {
        let kind = [
            "png",
            "jpeg",
            "html",
            "markdown",
            "latex",
            "json",
            "javascript",
        ]
        .into_iter()
        .find(|k| !as_text(&m[*k]).trim().is_empty());
        let image = matches!(kind, Some("png" | "jpeg"));
        if let Some(kind) = kind {
            self.keep(kind, &as_text(&m[kind]), image);
        }
        // The text of a picture is only the name of its type.
        let text = as_text(&m["text"]);
        if !image && !text.trim().is_empty() {
            self.results.push(text);
        }
    }

    fn keep(&mut self, kind: &str, content: &str, image: bool) {
        let data = if image {
            let packed: String = content.chars().filter(|c| !c.is_whitespace()).collect();
            base64::engine::general_purpose::STANDARD
                .decode(packed)
                .ok()
                .filter(|b| match kind {
                    "png" => b.starts_with(b"\x89PNG\r\n\x1a\n"),
                    _ => b.starts_with(&[0xff, 0xd8, 0xff]),
                })
        } else {
            Some(content.as_bytes().to_vec())
        };
        let max = if image { MAX_IMAGE } else { MAX_TEXT };
        match data {
            None => self.notes.push(format!("[a {kind} result cannot be read]")),
            Some(d) if d.len() > max => self
                .notes
                .push(format!("[a {kind} result is too large to be shown]")),
            Some(_) if self.artifacts.len() >= MAX_ARTIFACTS => {
                let note = format!("[only the first {MAX_ARTIFACTS} results are shown]");
                if !self.notes.contains(&note) {
                    self.notes.push(note);
                }
            }
            Some(data) => {
                self.images += usize::from(image);
                self.artifacts.push(Artifact {
                    kind: kind.into(),
                    data,
                });
            }
        }
    }

    /// Text given to the model.
    fn answer(self, max: usize) -> String {
        let mut parts = vec![truncate(self.stdout.trim_end().into(), max)];
        parts.push(truncate(self.results.join("\n"), max));
        if !self.stderr.trim().is_empty() {
            let warnings = COLOURS.replace_all(self.stderr.trim(), "").into_owned();
            parts.push(format!("[stderr]\n{}", truncate(warnings, MAX_DETAIL)));
        }
        parts.extend(self.error);
        if self.images > 0 {
            parts.push(format!("[{} image(s) shown to the user]", self.images));
        }
        parts.extend(self.notes);
        parts.retain(|p| !p.trim().is_empty());
        if parts.is_empty() {
            return "The code ran without printing anything.".into();
        }
        parts.join("\n")
    }
}

/// The code without the Markdown fence that models often put around it.
fn script(input: &str) -> &str {
    let t = input.trim();
    let Some(inner) = t.strip_prefix("```").and_then(|r| r.strip_suffix("```")) else {
        // The spaces at the start of a script have a meaning.
        return input;
    };
    inner.split_once('\n').map_or(inner, |(_, code)| code)
}

#[async_trait]
impl Tool for CodeInterpreter {
    fn name(&self) -> String {
        self.name.clone()
    }

    fn description(&self) -> String {
        self.description.clone()
    }

    fn schema(&self) -> Value {
        json!({"type": "object", "properties": {"input": {"type": "string", "description": "Python code to run in the sandbox"}}, "required": ["input"]})
    }

    async fn call(&self, args: Value, ctx: &ToolCallContext) -> Result<String, NodeError> {
        let input = arg_str(&args, "input");
        let code = script(&input);
        if code.trim().is_empty() {
            return Err(self.error("input is required: the Python code to run"));
        }
        if self.key.is_empty() {
            return Err(self.error("connect an E2B credential with an API key"));
        }
        // No redirect: the key would go to another address.
        let http = Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(20))
            .timeout(self.limit + Duration::from_secs(30))
            .user_agent(concat!("VibeFlow/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(|e| self.error(e))?;
        let sandbox = tokio::select! {
            _ = ctx.cancel.cancelled() => return Err(NodeError::Aborted),
            s = self.open(&http) => s?,
        };
        let mut run = Run::default();
        let end = tokio::select! {
            _ = ctx.cancel.cancelled() => Some(Err(NodeError::Aborted)),
            r = tokio::time::timeout(self.limit, self.execute(&http, &sandbox, code, &mut run)) => r.ok(),
        };
        // The sandbox is paid by the second: it ends with the call, whatever happened.
        let url = format!("{}/sandboxes/{}", self.api, sandbox.id);
        let gone = self.api(http.delete(url));
        let _ = tokio::time::timeout(Duration::from_secs(10), gone).await;
        match end {
            Some(r) => r?,
            None => run.notes.push(format!(
                "[the code was stopped after {} seconds]",
                self.limit.as_secs()
            )),
        }
        if end_missing(&run) {
            run.notes
                .push("[the sandbox stopped before the end of the code]".into());
        }
        for a in std::mem::take(&mut run.artifacts) {
            ctx.artifacts.add(a);
        }
        Ok(run.answer(self.max))
    }
}

/// The answer stopped without its last line, and nothing says why.
fn end_missing(run: &Run) -> bool {
    !run.ended && run.error.is_none() && run.notes.is_empty()
}

#[cfg(test)]
#[path = "code_interpreter_tests.rs"]
mod tests;
