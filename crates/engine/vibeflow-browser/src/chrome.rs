//! The browser process, its connection, and the pages of the conversations.

use crate::page::Page;
use crate::policy::Policy;
use crate::{Result, installed};
use futures::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::{Duration, Instant};
use tempfile::TempDir;
use tokio::process::{Child, Command};
use tokio::runtime::Handle;
use tokio::sync::{mpsc, oneshot};
use tokio::time::{sleep, timeout};
use tokio_tungstenite::connect_async_with_config;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;

const START: Duration = Duration::from_secs(30);
/// Longest wait for the answer to a command.
const ANSWER: Duration = Duration::from_secs(45);
/// A page that nobody looks at nor drives is closed after this time.
const IDLE: Duration = Duration::from_secs(20 * 60);
const MAX_PAGES: usize = 12;

pub(crate) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

type Waiting = Mutex<HashMap<u64, oneshot::Sender<Result<Value>>>>;

/// Connection to the browser.
pub(crate) struct Chrome {
    out: mpsc::UnboundedSender<Message>,
    last: AtomicU64,
    waiting: Waiting,
    /// Pages by session of the protocol.
    pub(crate) pages: Mutex<HashMap<String, Weak<Page>>>,
    alive: AtomicBool,
    rest: Mutex<Option<(Child, TempDir)>>,
}

impl Chrome {
    async fn start() -> Result<Arc<Self>> {
        let program = installed().ok_or(
            "The integrated browser needs Chrome, Chromium or Edge on the computer that runs VibeFlow. Install one, or give its path in BROWSER_EXECUTABLE_PATH",
        )?;
        let profile = tempfile::Builder::new()
            .prefix("vibeflow-browser-")
            .tempdir()
            .map_err(|e| format!("The browser has no room for its profile: {e}"))?;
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
            "--hide-scrollbars=false",
            "--window-size=1280,800",
        ])
        .arg(format!("--user-data-dir={}", profile.path().display()));
        // A container often runs as root, which the sandbox of the browser refuses.
        if std::env::var("BROWSER_NO_SANDBOX").is_ok_and(|v| v == "true") {
            c.arg("--no-sandbox");
        }
        let mut process = c
            .arg("about:blank")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| format!("The browser cannot be started: {e}"))?;
        // The browser writes its port, then its address, in its profile.
        let file = profile.path().join("DevToolsActivePort");
        let begin = Instant::now();
        let address = loop {
            let written = std::fs::read_to_string(&file).unwrap_or_default();
            let mut lines = written.lines();
            if let (Some(port), Some(path)) = (lines.next(), lines.next())
                && let Ok(port) = port.trim().parse::<u16>()
            {
                break format!("ws://127.0.0.1:{port}{}", path.trim());
            }
            // On Windows, a first process can start the browser and end.
            let ended = matches!(process.try_wait(), Ok(Some(e)) if !e.success());
            if begin.elapsed() > START || ended {
                return Err("The browser does not start".into());
            }
            sleep(Duration::from_millis(50)).await;
        };
        // Large pictures and pages come in one message.
        let limits = WebSocketConfig::default()
            .max_message_size(Some(128 << 20))
            .max_frame_size(Some(128 << 20));
        let socket = timeout(START, connect_async_with_config(address, Some(limits), true))
            .await
            .map_err(|_| "The browser does not answer")?
            .map_err(|e| format!("The browser does not answer: {e}"))?
            .0;
        let (mut write, mut read) = socket.split();
        let (out, mut to_send) = mpsc::unbounded_channel::<Message>();
        let chrome = Arc::new(Self {
            out,
            last: AtomicU64::new(0),
            waiting: Mutex::default(),
            pages: Mutex::default(),
            alive: AtomicBool::new(true),
            rest: Mutex::new(Some((process, profile))),
        });
        tokio::spawn(async move {
            while let Some(m) = to_send.recv().await {
                if write.send(m).await.is_err() {
                    break;
                }
            }
        });
        let me = Arc::downgrade(&chrome);
        tokio::spawn(async move {
            while let Some(Ok(m)) = read.next().await {
                let Some(chrome) = me.upgrade() else { return };
                if let Message::Text(t) = m {
                    chrome.receive(serde_json::from_str(&t).unwrap_or_default());
                }
            }
            if let Some(chrome) = me.upgrade() {
                chrome.stopped();
            }
        });
        Ok(chrome)
    }

    fn receive(&self, mut m: Value) {
        if let Some(id) = m["id"].as_u64() {
            if let Some(answer) = lock(&self.waiting).remove(&id) {
                let _ = answer.send(match m["error"]["message"].as_str() {
                    Some(e) => Err(e.to_string()),
                    None => Ok(m["result"].take()),
                });
            }
            return;
        }
        let page = m["sessionId"].as_str().and_then(|s| {
            let pages = lock(&self.pages);
            pages.get(s).and_then(Weak::upgrade)
        });
        if let Some(page) = page {
            let name = m["method"].as_str().unwrap_or("").to_string();
            page.event(&name, m["params"].take());
        }
    }

    fn stopped(&self) {
        self.alive.store(false, Ordering::Relaxed);
        lock(&self.waiting).clear();
        for p in lock(&self.pages).drain().filter_map(|(_, p)| p.upgrade()) {
            p.end();
        }
    }

    fn alive(&self) -> bool {
        self.alive.load(Ordering::Relaxed)
    }

    /// Sends a command without waiting for its answer.
    pub(crate) fn send(&self, session: &str, method: &str, params: Value) -> u64 {
        let id = self.last.fetch_add(1, Ordering::Relaxed) + 1;
        let mut m = json!({"id": id, "method": method, "params": params});
        if !session.is_empty() {
            m["sessionId"] = json!(session);
        }
        let _ = self.out.send(Message::text(m.to_string()));
        id
    }

    pub(crate) async fn call(&self, session: &str, method: &str, params: Value) -> Result<Value> {
        if !self.alive() {
            return Err("The browser has stopped".into());
        }
        let (tell, answer) = oneshot::channel();
        let id = {
            // Registered before the answer can come.
            let mut waiting = lock(&self.waiting);
            let id = self.send(session, method, params);
            waiting.insert(id, tell);
            id
        };
        match timeout(ANSWER, answer).await {
            Ok(Ok(r)) => r,
            Ok(Err(_)) => Err("The browser has stopped".into()),
            Err(_) => {
                lock(&self.waiting).remove(&id);
                Err("The page does not answer".into())
            }
        }
    }
}

/// What the browser leaves is removed, even after an error. The end takes some seconds: nobody waits
/// for it.
impl Drop for Chrome {
    fn drop(&mut self) {
        let rest = lock(&self.rest).take();
        let (Some((mut process, profile)), Ok(runtime)) = (rest, Handle::try_current()) else {
            return;
        };
        self.send("", "Browser.close", json!({}));
        runtime.spawn(async move {
            // The writer sends the command above, then ends.
            sleep(Duration::from_millis(500)).await;
            let _ = process.kill().await;
            for _ in 0..40 {
                if std::fs::remove_dir_all(profile.path()).is_ok() {
                    break;
                }
                sleep(Duration::from_millis(250)).await;
            }
        });
    }
}

#[derive(Default)]
struct Inside {
    chrome: tokio::sync::Mutex<Option<Arc<Chrome>>>,
    pages: Mutex<HashMap<String, Arc<Page>>>,
    policies: Mutex<HashMap<String, Arc<Policy>>>,
    private_allowed: AtomicBool,
    cleaning: AtomicBool,
}

/// The pages of the conversations, by identifier of conversation.
#[derive(Clone, Default)]
pub struct Hub(Arc<Inside>);

impl std::fmt::Debug for Hub {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Hub({} pages)", lock(&self.0.pages).len())
    }
}

impl Hub {
    /// Lets the pages reach the private network: only for a server used by one person.
    pub fn allow_private(&self, yes: bool) {
        self.0.private_allowed.store(yes, Ordering::Relaxed);
    }

    /// Rules of a conversation, kept when its page is closed.
    pub fn policy(&self, key: &str) -> Arc<Policy> {
        let mut all = lock(&self.0.policies);
        let private = self.0.private_allowed.load(Ordering::Relaxed);
        all.entry(key.into())
            .or_insert_with(|| Arc::new(Policy::new(private)))
            .clone()
    }

    /// The page of a conversation when it is open.
    pub fn find(&self, key: &str) -> Option<Arc<Page>> {
        lock(&self.0.pages).get(key).filter(|p| p.open()).cloned()
    }

    /// The page of a conversation, opened when needed.
    pub async fn page(&self, key: &str) -> Result<Arc<Page>> {
        if let Some(p) = self.find(key) {
            p.touch();
            return Ok(p);
        }
        // Held until the page is there: two requests do not open two pages.
        let mut chrome = self.0.chrome.lock().await;
        if let Some(p) = self.find(key) {
            return Ok(p);
        }
        lock(&self.0.pages).retain(|_, p| p.open());
        if lock(&self.0.pages).len() >= MAX_PAGES {
            return Err("Too many pages are open in the integrated browser: close one".into());
        }
        let running = match chrome.as_ref().filter(|c| c.alive()) {
            Some(c) => c.clone(),
            None => chrome.insert(Chrome::start().await?).clone(),
        };
        let page = Page::create(running, self.policy(key)).await?;
        lock(&self.0.pages).insert(key.into(), page.clone());
        self.clean_later();
        Ok(page)
    }

    pub async fn close(&self, key: &str) {
        let page = lock(&self.0.pages).remove(key);
        if let Some(p) = page {
            p.close().await;
        }
        self.stop_if_unused().await;
    }

    /// Closes the page of a conversation that is deleted, and forgets its rules.
    pub async fn forget(&self, key: &str) {
        lock(&self.0.policies).remove(key);
        self.close(key).await;
    }

    async fn stop_if_unused(&self) {
        let mut chrome = self.0.chrome.lock().await;
        if lock(&self.0.pages).is_empty() {
            *chrome = None;
        }
    }

    fn clean_later(&self) {
        if self.0.cleaning.swap(true, Ordering::Relaxed) {
            return;
        }
        let me = Arc::downgrade(&self.0);
        tokio::spawn(async move {
            loop {
                sleep(Duration::from_secs(60)).await;
                let Some(hub) = me.upgrade().map(Hub) else {
                    return;
                };
                let old: Vec<String> = lock(&hub.0.pages)
                    .iter()
                    .filter(|(_, p)| !p.open() || p.idle() > IDLE)
                    .map(|(k, _)| k.clone())
                    .collect();
                for k in old {
                    hub.close(&k).await;
                }
            }
        });
    }
}
