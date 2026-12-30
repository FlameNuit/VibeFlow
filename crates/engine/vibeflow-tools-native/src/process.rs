//! Process tools: Bash (any shell command) and Git (allow-listed subcommands).

use crate::local_server::{self, Watch};
use crate::{Base, arg_bool, arg_list, arg_str, arg_u64};
use async_trait::async_trait;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::process::Command;
use tokio_util::sync::CancellationToken;
use vibeflow_node_api::NodeError;
use vibeflow_node_api::runtime::{Tool, ToolCallContext};

/// Bytes kept per stream; the remainder is drained so that the child never blocks.
const STREAM_CAP: usize = 4 * 1024 * 1024;

type Buffer = Arc<Mutex<Vec<u8>>>;

fn pump<R: AsyncRead + Unpin + Send + 'static>(
    mut r: R,
    buf: Buffer,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut chunk = [0u8; 8192];
        while let Ok(n) = r.read(&mut chunk).await {
            if n == 0 {
                break;
            }
            if let Ok(mut b) = buf.lock() {
                let room = STREAM_CAP.saturating_sub(b.len());
                b.extend_from_slice(&chunk[..n.min(room)]);
            }
        }
    })
}

fn text_of(b: &Buffer) -> String {
    b.lock()
        .map(|b| String::from_utf8_lossy(&b).to_string())
        .unwrap_or_default()
}

/// Kills a process that this module started, with its children.
async fn kill_tree(pid: u32) {
    #[cfg(windows)]
    {
        let mut c = Command::new("taskkill");
        c.args(["/T", "/F", "/PID", &pid.to_string()]);
        hide_window(&mut c);
        let _ = c.stdout(Stdio::null()).stderr(Stdio::null()).status().await;
    }
    #[cfg(not(windows))]
    {
        // The child leads its own process group (see `prepare`).
        let _ = Command::new("kill")
            .args(["-9", "--", &format!("-{pid}")])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .await;
    }
}

#[cfg(windows)]
fn hide_window(c: &mut Command) {
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    c.creation_flags(CREATE_NO_WINDOW);
}

fn prepare(c: &mut Command) {
    c.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(windows)]
    hide_window(c);
    #[cfg(unix)]
    c.process_group(0);
}

struct Finished {
    stdout: String,
    stderr: String,
    exit_code: Option<i32>,
    timed_out: bool,
}

async fn run(
    mut cmd: Command,
    label: &str,
    timeout_ms: u64,
    cancel: &CancellationToken,
) -> Result<Finished, NodeError> {
    prepare(&mut cmd);
    let mut child = cmd
        .spawn()
        .map_err(|e| NodeError::Message(format!("Unable to start {label}: {e}")))?;
    let pid = child.id();
    let (out, err) = (Buffer::default(), Buffer::default());
    let mut pumps = vec![];
    if let Some(s) = child.stdout.take() {
        pumps.push(pump(s, out.clone()));
    }
    if let Some(s) = child.stderr.take() {
        pumps.push(pump(s, err.clone()));
    }
    let limit = async {
        if timeout_ms == 0 {
            std::future::pending::<()>().await
        } else {
            tokio::time::sleep(Duration::from_millis(timeout_ms)).await
        }
    };
    let mut timed_out = false;
    let mut aborted = false;
    let mut exit_code = None;
    tokio::select! {
        s = child.wait() => exit_code = s.map_err(|e| NodeError::Message(e.to_string()))?.code(),
        _ = limit => timed_out = true,
        _ = cancel.cancelled() => aborted = true,
    }
    if timed_out || aborted {
        if let Some(pid) = pid {
            kill_tree(pid).await;
        }
        let _ = child.kill().await;
    }
    // A detached grandchild may keep the pipes open: do not wait for it forever.
    for p in pumps {
        let _ = tokio::time::timeout(Duration::from_secs(2), p).await;
    }
    if aborted {
        return Err(NodeError::Aborted);
    }
    Ok(Finished {
        stdout: text_of(&out),
        stderr: text_of(&err),
        exit_code,
        timed_out,
    })
}

// ------------------------------------------------------------------ BASH

struct Background {
    /// Session that started the command: the only one allowed to read or stop it.
    owner: String,
    pid: Option<u32>,
    stdout: Buffer,
    stderr: Buffer,
    /// `None` while running; `Some(code)` once finished.
    status: Arc<Mutex<Option<Option<i32>>>>,
    pumps: Vec<tokio::task::JoinHandle<()>>,
}

/// A background command is watched for this time.
const WATCH: Duration = Duration::from_secs(300);
/// A server that still answers after this time is there to stay.
const SETTLED: Duration = Duration::from_secs(4);

static BACKGROUND: LazyLock<Mutex<HashMap<String, Background>>> = LazyLock::new(Mutex::default);
static NEXT_ID: AtomicU64 = AtomicU64::new(1);

pub struct BashTool(pub Base);

fn in_path(bin: &str) -> bool {
    let Some(path) = std::env::var_os("PATH") else {
        return false;
    };
    let names = if cfg!(windows) {
        vec![format!("{bin}.exe")]
    } else {
        vec![bin.to_string()]
    };
    std::env::split_paths(&path).any(|d| names.iter().any(|n| d.join(n).is_file()))
}

/// Resolves `auto` to the first available shell of the platform.
fn pick_shell(requested: &str) -> Result<String, NodeError> {
    let candidates: &[&str] = match requested {
        "" | "auto" if cfg!(windows) => &["pwsh", "powershell", "cmd"],
        "" | "auto" if cfg!(target_os = "macos") => &["zsh", "bash"],
        "" | "auto" => &["bash", "sh"],
        s @ ("bash" | "sh" | "zsh" | "pwsh" | "powershell" | "cmd") => return Ok(s.to_string()),
        other => return Err(NodeError::Message(format!("Unknown shell {other}"))),
    };
    candidates
        .iter()
        .find(|c| in_path(c))
        .map(|c| c.to_string())
        .ok_or_else(|| NodeError::Message("No shell found in PATH".into()))
}

/// Program started for a model: the secrets of the server are not in its environment.
fn program(name: &str) -> Command {
    let mut c = Command::new(name);
    for k in vibeflow_node_api::secret_env() {
        c.env_remove(k);
    }
    c
}

fn shell_command(shell: &str, command: &str) -> Command {
    let mut c = program(shell);
    match shell {
        "pwsh" | "powershell" => {
            // UTF-8 output whatever the console code page is.
            c.args(["-NoProfile", "-NonInteractive", "-Command"])
                .arg(format!(
                    "[Console]::OutputEncoding=[Text.Encoding]::UTF8; {command}"
                ));
        }
        "cmd" => {
            #[cfg(windows)]
            c.raw_arg(format!("/D /S /C \"{command}\""));
            #[cfg(not(windows))]
            c.args(["/C", command]);
        }
        _ => {
            c.args(["-c", command]);
        }
    }
    c
}

impl BashTool {
    fn background_action(
        &self,
        action: &str,
        id: &str,
        owner: &str,
    ) -> Result<(String, Option<u32>), NodeError> {
        let map = BACKGROUND
            .lock()
            .map_err(|_| NodeError::msg("background registry unavailable"))?;
        let b = map
            .get(id)
            .filter(|b| b.owner == owner)
            .ok_or_else(|| NodeError::Message(format!("Unknown background id {id}")))?;
        let status = b.status.lock().ok().and_then(|s| *s);
        let running = status.is_none();
        let text = json!({
            "id": id, "running": running, "exit_code": status.flatten(),
            "stdout": self.0.truncate(text_of(&b.stdout)), "stderr": self.0.truncate(text_of(&b.stderr)),
        })
        .to_string();
        Ok((
            text,
            if action == "kill" && running {
                b.pid
            } else {
                None
            },
        ))
    }

    fn start_background(
        &self,
        mut cmd: Command,
        shell: &str,
        owner: &str,
    ) -> Result<String, NodeError> {
        prepare(&mut cmd);
        let mut child = cmd
            .spawn()
            .map_err(|e| NodeError::Message(format!("Unable to start {shell}: {e}")))?;
        let b = Background {
            owner: owner.into(),
            pid: child.id(),
            stdout: Buffer::default(),
            stderr: Buffer::default(),
            status: Arc::default(),
            pumps: vec![],
        };
        let mut b = b;
        if let Some(s) = child.stdout.take() {
            b.pumps.push(pump(s, b.stdout.clone()));
        }
        if let Some(s) = child.stderr.take() {
            b.pumps.push(pump(s, b.stderr.clone()));
        }
        let status = b.status.clone();
        tokio::spawn(async move {
            let code = child.wait().await.ok().and_then(|s| s.code());
            if let Ok(mut s) = status.lock() {
                *s = Some(code);
            }
        });
        let id = format!("bg_{}", NEXT_ID.fetch_add(1, Ordering::Relaxed));
        BACKGROUND
            .lock()
            .map_err(|_| NodeError::msg("background registry unavailable"))?
            .insert(id.clone(), b);
        Ok(id)
    }

    /// What a command wrote, and whether it still runs.
    fn progress(id: &str) -> Option<(String, bool)> {
        let map = BACKGROUND.lock().ok()?;
        let b = map.get(id)?;
        let running = b.status.lock().is_ok_and(|s| s.is_none());
        Some((text_of(&b.stdout) + "\n" + &text_of(&b.stderr), running))
    }

    /// Looks for the web servers of a background command during its first minutes.
    fn watch(&self, id: String, mut watch: Watch, ctx: &ToolCallContext) {
        let (env, ctx) = (self.0.env.clone(), ctx.clone());
        tokio::spawn(async move {
            let started = Instant::now();
            while started.elapsed() < WATCH {
                tokio::time::sleep(Duration::from_millis(400)).await;
                let Some((output, true)) = Self::progress(&id) else {
                    return;
                };
                for (port, url) in watch.look(&output).await {
                    local_server::tell(&env, &ctx, port, &url);
                }
            }
        });
    }

    /// Runs a command to its end. A web server never ends: once it answers, it goes on in the
    /// background and the agent goes on with its work.
    async fn foreground(
        &self,
        cmd: Command,
        shell: &str,
        timeout: u64,
        mut watch: Watch,
        ctx: &ToolCallContext,
    ) -> Result<String, NodeError> {
        let started = Instant::now();
        let id = self.start_background(cmd, shell, &ctx.session_id)?;
        let mut server: Option<(Instant, String)> = None;
        let mut wait = Duration::from_millis(5);
        let (mut looked, mut timed_out) = (Instant::now(), false);
        loop {
            tokio::select! {
                _ = tokio::time::sleep(wait) => {}
                _ = ctx.cancel.cancelled() => {
                    self.end(&id).await;
                    return Err(NodeError::Aborted);
                }
            }
            wait = (wait * 2).min(Duration::from_millis(100));
            let running = {
                let map = BACKGROUND.lock().ok();
                map.is_some_and(|m| m.get(&id).is_some_and(|b| b.status.lock().is_ok_and(|s| s.is_none())))
            };
            if !running {
                break;
            }
            if timeout > 0 && started.elapsed() > Duration::from_millis(timeout) {
                timed_out = true;
                break;
            }
            if looked.elapsed() > Duration::from_millis(500) {
                looked = Instant::now();
                let output = Self::progress(&id).map(|p| p.0).unwrap_or_default();
                for (port, url) in watch.look(&output).await {
                    local_server::tell(&self.0.env, ctx, port, &url);
                    server.get_or_insert((Instant::now(), url));
                }
            }
            // The tests of a project also start servers, but not for long.
            if let Some((_, url)) = server.as_ref().filter(|s| s.0.elapsed() > SETTLED) {
                let output = Self::progress(&id).map(|p| p.0).unwrap_or_default();
                let output = self.0.truncate(output);
                return Ok(json!({"id": id, "running": true, "url": url, "output": output, "hint": "A web server answers: the command goes on in the background. Read it with action=output, stop it with action=kill and this id."}).to_string());
            }
        }
        let b = {
            let mut map = BACKGROUND
                .lock()
                .map_err(|_| NodeError::msg("background registry unavailable"))?;
            map.remove(&id)
        };
        let Some(b) = b else {
            return Err(NodeError::msg("the command was lost"));
        };
        if timed_out && let Some(pid) = b.pid {
            kill_tree(pid).await;
        }
        // The last lines may still be in the pipes.
        for p in b.pumps {
            let _ = tokio::time::timeout(Duration::from_secs(2), p).await;
        }
        let code = b.status.lock().ok().and_then(|s| *s).flatten();
        let mut out = json!({
            "stdout": self.0.truncate(text_of(&b.stdout)), "stderr": self.0.truncate(text_of(&b.stderr)),
            "exit_code": code, "duration_ms": started.elapsed().as_millis() as u64,
        });
        if timed_out {
            out["error"] = json!(format!(
                "Command timed out after {timeout} ms and was killed"
            ));
        }
        Ok(out.to_string())
    }

    async fn end(&self, id: &str) {
        let b = BACKGROUND.lock().ok().and_then(|mut m| m.remove(id));
        if let Some(pid) = b.and_then(|b| b.pid) {
            kill_tree(pid).await;
        }
    }
}

#[async_trait]
impl Tool for BashTool {
    fn name(&self) -> String {
        "bash".into()
    }
    fn description(&self) -> String {
        let default = pick_shell("auto").unwrap_or_else(|_| "sh".into());
        format!(
            "Run a shell command in the workspace (default shell here: {default}). Returns stdout, stderr, exit_code and duration_ms. With background=true the command keeps running and an id is returned: read it with action=output, stop it with action=kill. Start web servers this way: the person sees them in the integrated browser."
        )
    }
    fn schema(&self) -> Value {
        json!({"type": "object", "properties": {
            "command": {"type": "string"},
            "shell": {"type": "string", "enum": ["auto", "bash", "sh", "zsh", "pwsh", "powershell", "cmd"]},
            "cwd": {"type": "string", "description": "Working directory, default: workspace root"},
            "timeout_ms": {"type": "integer", "description": "default 120000, 0 = no limit"},
            "env": {"type": "object", "additionalProperties": {"type": "string"}},
            "background": {"type": "boolean"},
            "action": {"type": "string", "enum": ["run", "output", "kill"], "description": "default run"},
            "id": {"type": "string", "description": "Background id, for output and kill"}
        }})
    }
    async fn call(&self, args: Value, ctx: &ToolCallContext) -> Result<String, NodeError> {
        let action = arg_str(&args, "action");
        if action == "output" || action == "kill" {
            let (text, pid) =
                self.background_action(&action, &arg_str(&args, "id"), &ctx.session_id)?;
            if let Some(pid) = pid {
                kill_tree(pid).await;
            }
            return Ok(text);
        }
        let command = arg_str(&args, "command");
        if command.trim().is_empty() {
            return Err(NodeError::Message("command is required".into()));
        }
        let shell = pick_shell(&arg_str(&args, "shell"))?;
        let mut cmd = shell_command(&shell, &command);
        cmd.current_dir(self.0.resolve(ctx, &arg_str(&args, "cwd")));
        for (k, v) in args
            .get("env")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
        {
            cmd.env(
                k,
                v.as_str()
                    .map(str::to_string)
                    .unwrap_or_else(|| v.to_string()),
            );
        }
        let watch = Watch::before(&command).await;
        if arg_bool(&args, "background", false) {
            let id = self.start_background(cmd, &shell, &ctx.session_id)?;
            // A server needs a moment before it answers: the agent would otherwise test it too early.
            let patience = Duration::from_secs(if watch.expects() { 15 } else { 3 });
            let mut watch = watch;
            let started = Instant::now();
            let mut url = Value::Null;
            while url.is_null() && started.elapsed() < patience && !ctx.cancel.is_cancelled() {
                tokio::time::sleep(Duration::from_millis(150)).await;
                let Some((output, true)) = Self::progress(&id) else {
                    break;
                };
                for (port, address) in watch.look(&output).await {
                    local_server::tell(&self.0.env, ctx, port, &address);
                    url = json!(address);
                }
            }
            self.watch(id.clone(), watch, ctx);
            let (output, running) = Self::progress(&id).unwrap_or_default();
            let mut out = json!({"id": id, "running": running, "output": self.0.truncate(output.trim().into()), "hint": "Call this tool with action=output or action=kill and this id."});
            if !url.is_null() {
                out["url"] = url;
            }
            return Ok(out.to_string());
        }
        let timeout = arg_u64(&args, "timeout_ms").unwrap_or(120_000);
        self.foreground(cmd, &shell, timeout, watch, ctx).await
    }
}

// ------------------------------------------------------------------ GIT

const GIT_ALLOWED: &[&str] = &[
    "init", "clone", "fetch", "branch", "checkout", "switch", "add", "commit", "log", "status",
    "diff", "show", "grep",
];

pub struct GitTool(pub Base);

#[async_trait]
impl Tool for GitTool {
    fn name(&self) -> String {
        "git".into()
    }
    fn description(&self) -> String {
        format!(
            "Run git in the workspace, without a shell. Allowed subcommands: {}. Other subcommands (push, pull, merge, config…) are refused.",
            GIT_ALLOWED.join(", ")
        )
    }
    fn schema(&self) -> Value {
        json!({"type": "object", "properties": {
            "subcommand": {"type": "string", "enum": GIT_ALLOWED},
            "args": {"type": "array", "items": {"type": "string"}},
            "cwd": {"type": "string"}
        }, "required": ["subcommand"]})
    }
    async fn call(&self, args: Value, ctx: &ToolCallContext) -> Result<String, NodeError> {
        let sub = arg_str(&args, "subcommand");
        // The subcommand is always git's first argument, so global options (`-c`, `--config-env`,
        // `--exec-path`) can only come through this field and are refused with it.
        if !GIT_ALLOWED.contains(&sub.as_str()) {
            return Err(NodeError::Message(format!(
                "git {sub} is not allowed by the Git tool"
            )));
        }
        let rest = arg_list(&args, "args");
        // `git clone -c key=value` / `--config` writes configuration: same refusal as `git config`.
        if sub == "clone"
            && rest
                .iter()
                .any(|a| a.starts_with("--config") || (a.starts_with("-c") && !a.starts_with("--")))
        {
            return Err(NodeError::Message(
                "git config is not allowed by the Git tool".into(),
            ));
        }
        if sub == "fetch" && rest.iter().any(|a| a.starts_with("--recurse-submodules")) {
            return Err(NodeError::Message(
                "git fetch --recurse-submodules is not allowed by the Git tool".into(),
            ));
        }
        let mut cmd = program("git");
        cmd.arg(&sub)
            .args(&rest)
            .current_dir(self.0.resolve(ctx, &arg_str(&args, "cwd")));
        // Never block on a pager, an editor or a credential prompt.
        cmd.env("GIT_PAGER", "cat")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_EDITOR", "true");
        let r = run(cmd, "git", 600_000, &ctx.cancel).await?;
        let mut out = r.stdout;
        if !r.stderr.trim().is_empty() {
            if !out.is_empty() && !out.ends_with('\n') {
                out.push('\n');
            }
            out.push_str(&r.stderr);
        }
        if r.timed_out {
            out.push_str("\n[timed out]");
        } else if r.exit_code != Some(0) {
            out.push_str(&format!(
                "\n[exit code {}]",
                r.exit_code
                    .map(|c| c.to_string())
                    .unwrap_or_else(|| "unknown".into())
            ));
        }
        if out.trim().is_empty() {
            out = format!("git {sub}: done");
        }
        Ok(self.0.truncate(out))
    }
}
