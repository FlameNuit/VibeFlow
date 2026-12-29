//! Server started as a child process: one JSON message per line on stdin and stdout.

use crate::{McpError, Pending};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, Command};

const MAX_STDERR: usize = 2_000;

type Input = Arc<tokio::sync::Mutex<Option<ChildStdin>>>;

pub(crate) struct Stdio {
    // The options are emptied by `drop`.
    stdin: Input,
    child: Option<Child>,
    stderr: Arc<Mutex<Vec<u8>>>,
}

impl Stdio {
    pub(crate) fn spawn(
        command: &str,
        args: &[String],
        env: &BTreeMap<String, String>,
        cwd: Option<&str>,
        pending: Arc<Pending>,
    ) -> Result<Self, McpError> {
        let program = find_program(command).ok_or_else(|| {
            McpError::Connect(format!("{command} is not installed or not in the PATH"))
        })?;
        let mut c = Command::new(program);
        for k in vibeflow_node_api::secret_env() {
            c.env_remove(k);
        }
        c.args(args)
            .envs(env)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true);
        if let Some(d) = cwd.filter(|d| !d.is_empty()) {
            c.current_dir(d);
        }
        #[cfg(windows)]
        c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        #[cfg(unix)]
        c.process_group(0);
        let mut child = c
            .spawn()
            .map_err(|e| McpError::Connect(format!("{command}: {e}")))?;
        let stdin: Input = Arc::new(tokio::sync::Mutex::new(child.stdin.take()));
        let stderr = Arc::new(Mutex::new(Vec::new()));

        if let Some(mut err) = child.stderr.take() {
            let keep = stderr.clone();
            tokio::spawn(async move {
                let mut buf = [0u8; 1024];
                while let Ok(n @ 1..) = err.read(&mut buf).await {
                    let mut k = keep.lock().unwrap_or_else(|p| p.into_inner());
                    k.extend_from_slice(&buf[..n]);
                    let extra = k.len().saturating_sub(MAX_STDERR);
                    k.drain(..extra);
                }
            });
        }
        if let Some(out) = child.stdout.take() {
            let reply_to = Arc::downgrade(&stdin);
            tokio::spawn(async move {
                let mut lines = BufReader::new(out).split(b'\n');
                while let Ok(Some(line)) = lines.next_segment().await {
                    // Some servers print plain text on stdout before they are ready.
                    let Ok(msg) = serde_json::from_slice::<Value>(&line) else {
                        continue;
                    };
                    if let (Some(r), Some(stdin)) = (pending.receive(msg), reply_to.upgrade()) {
                        let _ = write(&stdin, &r).await;
                    }
                }
                pending.close();
            });
        }
        Ok(Self {
            stdin,
            child: Some(child),
            stderr,
        })
    }

    pub(crate) async fn send(&self, msg: &Value) -> Result<(), McpError> {
        match write(&self.stdin, msg).await {
            Ok(()) => Ok(()),
            Err(_) => Err(McpError::Closed(self.diagnostic().await)),
        }
    }

    /// Last lines written by the server on stderr.
    pub(crate) async fn diagnostic(&self) -> String {
        // They may come just after the end of stdout.
        tokio::time::sleep(Duration::from_millis(100)).await;
        let b = self.stderr.lock().unwrap_or_else(|p| p.into_inner());
        let s = String::from_utf8_lossy(&b).trim().to_string();
        if s.is_empty() { s } else { format!(": {s}") }
    }
}

async fn write(stdin: &tokio::sync::Mutex<Option<ChildStdin>>, msg: &Value) -> std::io::Result<()> {
    let mut line = msg.to_string();
    line.push('\n');
    let mut s = stdin.lock().await;
    let s = s
        .as_mut()
        .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::BrokenPipe))?;
    s.write_all(line.as_bytes()).await?;
    s.flush().await
}

impl Drop for Stdio {
    /// A closed stdin asks the server to stop; it is killed with its children after 3 seconds.
    fn drop(&mut self) {
        let (Some(mut child), Ok(rt)) = (self.child.take(), tokio::runtime::Handle::try_current())
        else {
            return;
        };
        let stdin = self.stdin.clone();
        rt.spawn(async move {
            stdin.lock().await.take();
            if tokio::time::timeout(Duration::from_secs(3), child.wait())
                .await
                .is_err()
            {
                if let Some(pid) = child.id() {
                    kill_tree(pid).await;
                }
                let _ = child.kill().await;
            }
        });
    }
}

async fn kill_tree(pid: u32) {
    #[cfg(windows)]
    let mut c = {
        let mut c = Command::new("taskkill");
        c.args(["/T", "/F", "/PID", &pid.to_string()])
            .creation_flags(0x0800_0000);
        c
    };
    #[cfg(not(windows))]
    let mut c = {
        // The child leads its own process group.
        let mut c = Command::new("kill");
        c.args(["-9", "--", &format!("-{pid}")]);
        c
    };
    let _ = c
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .await;
}

/// Looks for a program in the PATH. Windows needs the extension (`npx` is `npx.cmd`).
pub fn find_program(name: &str) -> Option<PathBuf> {
    let exts: Vec<String> = if cfg!(windows) {
        std::env::var("PATHEXT")
            .unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".into())
            .split(';')
            .map(str::to_lowercase)
            .collect()
    } else {
        vec![]
    };
    let variants = |p: &Path| -> Option<PathBuf> {
        if (!cfg!(windows) || p.extension().is_some()) && p.is_file() {
            return Some(p.into());
        }
        exts.iter()
            .map(|e| PathBuf::from(format!("{}{e}", p.display())))
            .find(|p| p.is_file())
    };
    if name.contains(['/', '\\']) {
        return variants(Path::new(name));
    }
    std::env::split_paths(&std::env::var_os("PATH")?).find_map(|d| variants(&d.join(name)))
}
