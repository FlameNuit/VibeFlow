//! From the source of a tool to WebAssembly, with the Rust compiler of the machine.

use crate::SDK;
use proc_macro2::{TokenStream, TokenTree};
use sha2::{Digest, Sha256};
use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;
use tokio::sync::Semaphore;

const TARGET: &str = "wasm32-unknown-unknown";
const TIME_LIMIT: Duration = Duration::from_secs(120);
/// Larger sources are refused before the compiler sees them.
const MAX_SOURCE: usize = 256 * 1024;
/// Compilers that run at the same time.
static SLOTS: Semaphore = Semaphore::const_new(2);

/// What would let a source read the files or the environment of the server while it compiles, or
/// leave the sandbox of the SDK.
const REFUSED: &[&str] = &[
    "include",
    "include_str",
    "include_bytes",
    "option_env",
    "asm",
    "global_asm",
    "naked_asm",
    "unsafe",
    "extern",
];

#[derive(Debug, Clone, PartialEq)]
pub enum CompileError {
    /// The source is wrong: the messages of the compiler.
    Source(String),
    /// No usable compiler on this machine.
    Missing(String),
    Failed(String),
}

impl std::fmt::Display for CompileError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Source(m) => write!(f, "The Rust code does not compile:\n{m}"),
            Self::Missing(m) | Self::Failed(m) => f.write_str(m),
        }
    }
}

impl std::error::Error for CompileError {}

/// Whether a source is a Rust tool. The tools of the first version were in JavaScript.
pub fn is_rust(source: &str) -> bool {
    let Ok(tokens) = source.parse::<TokenStream>() else {
        // A Rust source being written, with a bracket missing.
        return source.contains("fn run(") && source.contains("vibeflow");
    };
    let tokens: Vec<TokenTree> = tokens.into_iter().collect();
    let word = |t: &TokenTree, w: &str| matches!(t, TokenTree::Ident(i) if i == w);
    tokens
        .windows(2)
        .any(|w| word(&w[0], "fn") && word(&w[1], "run"))
}

/// Identifies a compiled source: it changes with the source and with the SDK.
pub fn source_key(source: &str) -> String {
    let mut h = Sha256::new();
    // The end of the lines depends on the machine that checked the files out.
    h.update(SDK.replace("\r\n", "\n"));
    h.update([0]);
    h.update(source.replace("\r\n", "\n"));
    hex::encode(h.finalize())
}

fn check(tokens: TokenStream) -> Result<(), String> {
    let tokens: Vec<TokenTree> = tokens.into_iter().collect();
    for (i, t) in tokens.iter().enumerate() {
        match t {
            TokenTree::Group(g) => check(g.stream())?,
            TokenTree::Ident(id) => {
                let name = id.to_string();
                let name = name.trim_start_matches("r#");
                let line = id.span().start().line;
                let is_macro = matches!(tokens.get(i + 1), Some(TokenTree::Punct(p)) if p.as_char() == '!');
                if REFUSED.contains(&name) || (name == "env" && is_macro) {
                    return Err(format!(
                        "tool.rs:{line}: `{name}` is not available in a tool"
                    ));
                }
                let other_file = name == "mod"
                    && matches!(tokens.get(i + 2), Some(TokenTree::Punct(p)) if p.as_char() == ';');
                if other_file {
                    return Err(format!("tool.rs:{line}: a tool is a single file"));
                }
            }
            _ => {}
        }
    }
    Ok(())
}

fn compiler() -> PathBuf {
    if let Some(p) = std::env::var_os("VIBEFLOW_RUSTC").filter(|p| !p.is_empty()) {
        return p.into();
    }
    let exe = format!("rustc{}", std::env::consts::EXE_SUFFIX);
    let path = std::env::var_os("PATH").unwrap_or_default();
    let mut dirs: Vec<PathBuf> = std::env::split_paths(&path).collect();
    // An application started from the desktop does not always have the PATH of the terminals.
    if let Some(home) = std::env::var_os("CARGO_HOME") {
        dirs.push(PathBuf::from(home).join("bin"));
    }
    for home in ["USERPROFILE", "HOME"] {
        if let Some(h) = std::env::var_os(home) {
            dirs.push(PathBuf::from(h).join(".cargo").join("bin"));
        }
    }
    dirs.into_iter()
        .map(|d| d.join(&exe))
        .find(|p| p.is_file())
        .unwrap_or_else(|| exe.into())
}

/// Compiles the source of a tool.
pub async fn compile(source: &str) -> Result<Vec<u8>, CompileError> {
    let failed = |e: &dyn std::fmt::Display| CompileError::Failed(format!("Compilation: {e}"));
    if source.len() > MAX_SOURCE {
        return Err(CompileError::Source("The source is larger than 256 KB".into()));
    }
    // A source that is not even made of Rust tokens goes to the compiler, whose message is better;
    // it stops there, before any macro.
    if let Ok(tokens) = source.parse::<TokenStream>() {
        check(tokens).map_err(CompileError::Source)?;
    }
    let _slot = SLOTS.acquire().await.map_err(|e| failed(&e))?;
    let dir = tempfile::Builder::new()
        .prefix("vibeflow-tool-")
        .tempdir()
        .map_err(|e| failed(&e))?;
    let write = |name: &str, text: &str| std::fs::write(dir.path().join(name), text);
    write("lib.rs", SDK).map_err(|e| failed(&e))?;
    write("tool.rs", source).map_err(|e| failed(&e))?;

    let mut cmd = tokio::process::Command::new(compiler());
    cmd.args(["--edition", "2024", "--target", TARGET])
        .args(["--crate-type", "cdylib", "--crate-name", "vibeflow"])
        .args(["-C", "opt-level=s", "-C", "panic=abort", "-C", "strip=symbols"])
        .args(["-C", "codegen-units=1", "--color", "never"])
        .args(["-o", "tool.wasm", "lib.rs"])
        .current_dir(dir.path())
        .env_clear()
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    // What the compiler and rustup need; never the secrets of the server.
    for k in [
        "PATH",
        "HOME",
        "USERPROFILE",
        "CARGO_HOME",
        "RUSTUP_HOME",
        "RUSTUP_TOOLCHAIN",
        "SYSTEMROOT",
        "SystemDrive",
        "TEMP",
        "TMP",
        "TMPDIR",
        "LD_LIBRARY_PATH",
    ] {
        if let Some(v) = std::env::var_os(k) {
            cmd.env(k, v);
        }
    }
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000); // no console window
    let out = match tokio::time::timeout(TIME_LIMIT, cmd.output()).await {
        Err(_) => {
            return Err(CompileError::Failed(format!(
                "The compilation took more than {} s",
                TIME_LIMIT.as_secs()
            )));
        }
        Ok(Err(e)) if e.kind() == std::io::ErrorKind::NotFound => {
            return Err(CompileError::Missing(format!(
                "Custom tools are compiled with Rust, which is not installed on this computer. \
                 Install it from https://rustup.rs, then run: rustup target add {TARGET}"
            )));
        }
        Ok(r) => r.map_err(|e| failed(&e))?,
    };
    if !out.status.success() {
        let text = String::from_utf8_lossy(&out.stderr).into_owned();
        let no_target = (text.contains("E0463") && text.contains("`std`"))
            || (text.contains(TARGET) && text.contains("may not be installed"));
        return Err(if no_target {
            CompileError::Missing(format!(
                "The Rust of this computer cannot build tools yet. Run: rustup target add {TARGET}"
            ))
        } else {
            CompileError::Source(text.trim().chars().take(12_000).collect())
        });
    }
    std::fs::read(dir.path().join("tool.wasm")).map_err(|e| failed(&e))
}
