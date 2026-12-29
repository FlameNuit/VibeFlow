//! Pages made by JavaScript, opened in the browser of the computer (Chrome, Chromium or Edge). It
//! is driven by its DevTools protocol: no other program is needed.

use crate::{MAX_BYTES, RagError, fail};
use futures::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use tempfile::TempDir;
use tokio::net::TcpStream;
use tokio::process::{Child, Command};
use tokio::runtime::Handle;
use tokio::sync::{Semaphore, SemaphorePermit};
use tokio::time::{Instant, sleep, timeout};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async};

/// Longest wait for a page, and for one of its elements.
const PATIENCE: Duration = Duration::from_secs(30);
/// Browsers open at the same time: each one uses much memory.
pub(crate) static ROOM: Semaphore = Semaphore::const_new(AT_ONCE);
pub(crate) const AT_ONCE: usize = 2;

const NAMES: &[&str] = &[
    "google-chrome",
    "google-chrome-stable",
    "chromium",
    "chromium-browser",
    "microsoft-edge",
    "microsoft-edge-stable",
];

/// Browser chosen by the administrator, otherwise the first one that is installed.
fn installed() -> Option<PathBuf> {
    let var = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty());
    for k in [
        "BROWSER_EXECUTABLE_PATH",
        "PLAYWRIGHT_EXECUTABLE_PATH",
        "PUPPETEER_EXECUTABLE_FILE_PATH",
    ] {
        if let Some(p) = var(k) {
            return Some(p.into());
        }
    }
    let mut places: Vec<PathBuf> = vec![];
    for folder in ["ProgramFiles", "ProgramFiles(x86)", "LocalAppData"] {
        if let Some(f) = var(folder) {
            places.push(Path::new(&f).join("Google/Chrome/Application/chrome.exe"));
            places.push(Path::new(&f).join("Microsoft/Edge/Application/msedge.exe"));
        }
    }
    for app in ["Google Chrome", "Chromium", "Microsoft Edge"] {
        places.push(format!("/Applications/{app}.app/Contents/MacOS/{app}").into());
    }
    if cfg!(unix) {
        let path = var("PATH").unwrap_or_default();
        for folder in std::env::split_paths(&path) {
            places.extend(NAMES.iter().map(|n| folder.join(n)));
        }
    }
    places.into_iter().find(|p| p.is_file())
}

fn failed(what: &str) -> RagError {
    RagError(format!("The browser {what}"))
}

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

pub struct Browser {
    port: u16,
    client: reqwest::Client,
    /// Program, profile without any data of the user, and place among [`ROOM`].
    rest: Option<(Child, TempDir, SemaphorePermit<'static>)>,
}

/// When a page is considered as loaded.
#[derive(Debug, Clone, Default)]
pub struct Ready {
    /// Event of the page.
    pub event: String,
    /// CSS selector of an element to wait for.
    pub selector: String,
}

impl Ready {
    /// Names of the events in the two original loaders, and in the protocol.
    fn event(&self) -> Result<&'static str, RagError> {
        Ok(match self.event.as_str() {
            "" | "load" => "load",
            "domcontentloaded" => "DOMContentLoaded",
            "networkidle" | "networkidle0" => "networkIdle",
            "networkidle2" => "networkAlmostIdle",
            "commit" => "init",
            e => return fail(format!("Unknown value of Wait Until: {e}")),
        })
    }
}

impl Browser {
    pub async fn open() -> Result<Self, RagError> {
        let program = installed().ok_or_else(|| {
            RagError("This loader needs Chrome, Chromium or Edge on the computer that runs VibeFlow. Install one, or give its path in BROWSER_EXECUTABLE_PATH".into())
        })?;
        let room = ROOM.acquire().await.map_err(|_| failed("is closed"))?;
        let profile = tempfile::Builder::new()
            .prefix("vibeflow-browser-")
            .tempdir()
            .map_err(|_| failed("has no room for its profile"))?;
        let mut c = Command::new(program);
        c.args([
            "--headless=new",
            // A free port, only open to this computer.
            "--remote-debugging-port=0",
            "--no-first-run",
            "--no-default-browser-check",
            "--disable-extensions",
            "--disable-background-networking",
            "--disable-sync",
            "--mute-audio",
        ])
        .arg(format!("--user-data-dir={}", profile.path().display()));
        // A container often runs as root, which the sandbox of the browser refuses.
        if std::env::var("BROWSER_NO_SANDBOX").is_ok_and(|v| v == "true") {
            c.arg("--no-sandbox");
        }
        let process = c
            .arg("about:blank")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .map_err(|_| failed("cannot be started"))?;
        // The browser writes its port in its profile.
        let file = profile.path().join("DevToolsActivePort");
        let mut b = Self {
            port: 0,
            client: reqwest::Client::builder()
                .no_proxy()
                .timeout(PATIENCE)
                .build()
                .map_err(|e| RagError(e.to_string()))?,
            rest: Some((process, profile, room)),
        };
        let start = Instant::now();
        loop {
            let written = std::fs::read_to_string(&file).unwrap_or_default();
            // The second line comes once the port is ready.
            let mut lines = written.lines();
            if let (Some(port), Some(_)) = (lines.next(), lines.next())
                && let Ok(port) = port.trim().parse()
            {
                b.port = port;
                return Ok(b);
            }
            let ended = b.rest.as_mut().is_some_and(|r| {
                // On Windows, a first process can start the browser and end.
                matches!(r.0.try_wait(), Ok(Some(e)) if !e.success())
            });
            if start.elapsed() > PATIENCE || ended {
                return Err(failed("does not start"));
            }
            sleep(Duration::from_millis(50)).await;
        }
    }

    /// HTML of a page once its scripts have run.
    pub async fn page(&self, url: &reqwest::Url, ready: &Ready) -> Result<String, RagError> {
        let event = ready.event()?;
        let base = format!("http://127.0.0.1:{}/json", self.port);
        let new = self.client.put(format!("{base}/new?about:blank")).send();
        let text = match new.await {
            Ok(r) => r.text().await.unwrap_or_default(),
            Err(_) => return Err(failed("does not answer")),
        };
        let target: Value = serde_json::from_str(&text).unwrap_or_default();
        let (Some(id), Some(at)) = (
            target["id"].as_str(),
            target["webSocketDebuggerUrl"].as_str(),
        ) else {
            return Err(failed("does not open a page"));
        };
        let mut tab = Tab::open(at).await?;
        let read = tab.read(url, event, &ready.selector).await;
        let _ = self.client.get(format!("{base}/close/{id}")).send().await;
        read.map_err(|e| RagError(format!("{url}: {e}")))
    }
}

/// What a browser leaves is removed once it is no longer used, even after an error or a request that
/// was given up. The answer does not wait: the end of a browser takes some seconds.
impl Drop for Browser {
    fn drop(&mut self) {
        let (Some(rest), Ok(runtime)) = (self.rest.take(), Handle::try_current()) else {
            return;
        };
        runtime.spawn(async move {
            let (mut process, profile, _room) = rest;
            // Nothing is to be saved: it is not asked to close.
            let _ = process.kill().await;
            // Its last processes still hold some files.
            for _ in 0..40 {
                if std::fs::remove_dir_all(profile.path()).is_ok() {
                    break;
                }
                sleep(Duration::from_millis(250)).await;
            }
        });
    }
}

struct Tab {
    socket: Socket,
    last: u64,
    /// Events received: document and name.
    seen: HashSet<(String, String)>,
}

impl Tab {
    async fn open(address: &str) -> Result<Self, RagError> {
        let (socket, _) = timeout(PATIENCE, connect_async(address))
            .await
            .ok()
            .and_then(Result::ok)
            .ok_or_else(|| failed("does not answer"))?;
        Ok(Self {
            socket,
            last: 0,
            seen: HashSet::new(),
        })
    }

    async fn send(&mut self, method: &str, params: Value) -> Result<u64, RagError> {
        self.last += 1;
        let m = json!({"id": self.last, "method": method, "params": params});
        self.socket
            .send(Message::text(m.to_string()))
            .await
            .map_err(|_| failed("has stopped"))?;
        Ok(self.last)
    }

    /// Next message; the events are noted.
    async fn next(&mut self) -> Result<Value, RagError> {
        let m = match self.socket.next().await {
            Some(Ok(Message::Text(t))) => serde_json::from_str(&t).unwrap_or_default(),
            Some(Ok(Message::Close(_)) | Err(_)) | None => return Err(failed("has stopped")),
            _ => Value::Null,
        };
        match m["method"].as_str() {
            Some("Page.lifecycleEvent") => {
                let of = |k: &str| m["params"][k].as_str().unwrap_or_default().to_string();
                self.seen.insert((of("loaderId"), of("name")));
            }
            // A dialog would stop the page.
            Some("Page.javascriptDialogOpening") => {
                self.send("Page.handleJavaScriptDialog", json!({"accept": true}))
                    .await?;
            }
            _ => {}
        }
        Ok(m)
    }

    async fn call(&mut self, method: &str, params: Value) -> Result<Value, RagError> {
        let id = self.send(method, params).await?;
        loop {
            let mut m = self.next().await?;
            if m["id"] == id {
                return match m["error"]["message"].as_str() {
                    Some(e) => fail(e),
                    None => Ok(m["result"].take()),
                };
            }
        }
    }

    async fn value(&mut self, script: &str) -> Result<Value, RagError> {
        let p = json!({"expression": script, "returnByValue": true});
        let mut r = self.call("Runtime.evaluate", p).await?;
        match r["exceptionDetails"].is_null() {
            true => Ok(r["result"]["value"].take()),
            false => fail("the page cannot be read"),
        }
    }

    async fn go(&mut self, url: &reqwest::Url, event: &str) -> Result<(), RagError> {
        self.call("Page.enable", json!({})).await?;
        self.call("Page.setLifecycleEventsEnabled", json!({"enabled": true}))
            .await?;
        // Nothing is written on the computer.
        let refuse = json!({"behavior": "deny"});
        let _ = self.call("Page.setDownloadBehavior", refuse).await;
        let r = self
            .call("Page.navigate", json!({"url": url.as_str()}))
            .await?;
        match r["errorText"].as_str() {
            None | Some("") => {}
            // An error without a page.
            Some("net::ERR_HTTP_RESPONSE_CODE_FAILURE") => {
                return fail("the site answered with an error");
            }
            Some("net::ERR_ABORTED") => return fail("this is not a web page"),
            Some(_) => return fail("the site cannot be reached"),
        }
        let document = r["loaderId"].as_str().unwrap_or_default().to_string();
        let wanted = (document, event.to_string());
        while !self.seen.contains(&wanted) {
            self.next().await?;
        }
        Ok(())
    }

    async fn read(
        &mut self,
        url: &reqwest::Url,
        event: &str,
        selector: &str,
    ) -> Result<String, RagError> {
        timeout(PATIENCE, self.go(url, event))
            .await
            .map_err(|_| RagError("the page does not load in time".into()))??;
        let status = "performance.getEntriesByType('navigation')[0]?.responseStatus ?? 0";
        if let Some(n) = self.value(status).await?.as_u64().filter(|n| *n >= 400) {
            return fail(format!("the site answered {n}"));
        }
        if !selector.is_empty() {
            let there = format!("document.querySelector({}) !== null", json!(selector));
            let start = Instant::now();
            while self
                .value(&there)
                .await
                .map_err(|_| RagError(format!("Invalid CSS selector: {selector}")))?
                != true
            {
                if start.elapsed() > PATIENCE {
                    return fail(format!("the element {selector} does not appear"));
                }
                sleep(Duration::from_millis(100)).await;
            }
        }
        let v = self.value("document.documentElement.outerHTML").await?;
        let html = v.as_str().unwrap_or_default().to_string();
        if html.len() > MAX_BYTES {
            return fail("the page is too large");
        }
        Ok(html)
    }
}
