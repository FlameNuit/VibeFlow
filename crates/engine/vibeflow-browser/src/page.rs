//! A page: what it shows, what it did, and how it is driven.

use crate::chrome::{Chrome, lock};
use crate::policy::Policy;
use crate::{Result, keys};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};
use tokio::sync::watch;
use tokio::time::sleep;

/// Longest wait for a page that loads.
const LOAD: Duration = Duration::from_secs(30);
const MAX_LINES: usize = 500;
const MAX_REQUESTS: usize = 500;
/// Pictures of the page sent at most every so often.
const FRAME_EVERY: Duration = Duration::from_millis(70);
const SCRIPT: &str = include_str!("page.js");

/// Picture of the page for the side panel.
#[derive(Debug, Clone, Default)]
pub struct Frame {
    /// JPEG in Base64.
    pub data: Arc<str>,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct State {
    pub url: String,
    pub title: String,
    pub loading: bool,
    pub back: bool,
    pub forward: bool,
    pub width: u32,
    pub height: u32,
    /// Errors of the console since the page was opened.
    pub errors: usize,
    /// What an agent is doing, for the person who watches.
    pub activity: String,
    pub closed: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ConsoleLine {
    /// `log`, `info`, `warning`, `error`, `debug`.
    pub level: String,
    pub text: String,
    pub at: String,
}

#[derive(Debug, Clone, Default)]
pub struct Request {
    pub id: String,
    pub method: String,
    pub url: String,
    pub kind: String,
    /// 0 while there is no answer.
    pub status: u64,
    pub mime: String,
    pub error: String,
    pub request_headers: Value,
    pub response_headers: Value,
    pub body: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Dialog {
    pub kind: String,
    pub message: String,
    pub accepted: bool,
}

#[derive(Debug, Clone)]
pub struct Image {
    pub kind: &'static str,
    pub data: Vec<u8>,
}

/// Measures of a loading.
pub type Vitals = Value;

struct Seen {
    console: VecDeque<ConsoleLine>,
    requests: VecDeque<Request>,
    dialogs: Vec<Dialog>,
    /// Answer to the next questions of the page: accept, and text.
    answer: (bool, Option<String>),
    last_frame: Instant,
    used: Instant,
    /// Request that the policy refused.
    refused: Option<String>,
}

pub struct Page {
    chrome: Arc<Chrome>,
    policy: Arc<Policy>,
    target: String,
    context: String,
    session: String,
    state: watch::Sender<State>,
    frames: watch::Sender<Frame>,
    seen: Mutex<Seen>,
    viewers: AtomicUsize,
    closed: AtomicBool,
    me: Weak<Page>,
    /// One action at a time.
    turn: tokio::sync::Mutex<()>,
}

/// While it exists, the pictures of the page are produced.
pub struct Viewer(Arc<Page>);

impl Drop for Viewer {
    fn drop(&mut self) {
        if self.0.viewers.fetch_sub(1, Ordering::Relaxed) == 1 {
            self.0.send("Page.stopScreencast", json!({}));
        }
    }
}

fn text(v: &Value) -> String {
    v.as_str().unwrap_or("").to_string()
}

fn cut(s: &str, max: usize) -> String {
    match s.char_indices().nth(max) {
        Some((i, _)) => format!("{}…", &s[..i]),
        None => s.into(),
    }
}

/// Value written by `console.log`.
fn argument(a: &Value) -> String {
    match &a["value"] {
        Value::String(s) => s.clone(),
        Value::Null => {
            let fields = a["preview"]["properties"].as_array();
            match fields.filter(|_| a["subtype"] != "error") {
                Some(p) => {
                    let all: Vec<String> = p
                        .iter()
                        .map(|p| format!("{}: {}", text(&p["name"]), text(&p["value"])))
                        .collect();
                    format!("{{{}}}", all.join(", "))
                }
                None => a["description"]
                    .as_str()
                    .or(a["type"].as_str())
                    .unwrap_or("")
                    .into(),
            }
        }
        v => v.to_string(),
    }
}

/// Address typed by a person or a model: `localhost:3000`, `example.com`…
fn address(typed: &str) -> String {
    let t = typed.trim();
    if t.contains("://") || t.starts_with("about:") {
        return t.replace("://0.0.0.0", "://127.0.0.1");
    }
    let host = t.split(['/', ':', '?']).next().unwrap_or("");
    let here = host == "localhost" || host.parse::<std::net::IpAddr>().is_ok();
    format!("{}://{t}", if here { "http" } else { "https" })
}

impl Page {
    pub(crate) async fn create(chrome: Arc<Chrome>, policy: Arc<Policy>) -> Result<Arc<Self>> {
        // Its cookies are not those of the other conversations.
        let r = chrome
            .call("", "Target.createBrowserContext", json!({}))
            .await?;
        let context = text(&r["browserContextId"]);
        let deny = json!({"behavior": "deny", "browserContextId": context});
        let _ = chrome.call("", "Browser.setDownloadBehavior", deny).await;
        let new = json!({"url": "about:blank", "browserContextId": context, "width": 1280, "height": 800});
        let target = text(&chrome.call("", "Target.createTarget", new).await?["targetId"]);
        let attach = json!({"targetId": target, "flatten": true});
        let r = chrome.call("", "Target.attachToTarget", attach).await?;
        let session = text(&r["sessionId"]);
        let state = State {
            url: "about:blank".into(),
            width: 1280,
            height: 800,
            ..State::default()
        };
        let page = Arc::new_cyclic(|me| Self {
            chrome: chrome.clone(),
            policy,
            target,
            context,
            session: session.clone(),
            state: watch::Sender::new(state),
            frames: watch::Sender::new(Frame::default()),
            seen: Mutex::new(Seen {
                console: VecDeque::new(),
                requests: VecDeque::new(),
                dialogs: vec![],
                answer: (true, None),
                last_frame: Instant::now(),
                used: Instant::now(),
                refused: None,
            }),
            viewers: AtomicUsize::new(0),
            closed: AtomicBool::new(false),
            me: me.clone(),
            turn: tokio::sync::Mutex::new(()),
        });
        lock(&chrome.pages).insert(session, page.me.clone());
        for (method, params) in [
            ("Page.enable", json!({})),
            ("Runtime.enable", json!({})),
            ("Network.enable", json!({"maxPostDataSize": 65536})),
            ("Log.enable", json!({})),
            ("Performance.enable", json!({})),
        ] {
            page.call(method, params).await?;
        }
        // Every request goes through the rules: also those of a page that redirects.
        let all = json!({"patterns": [{"urlPattern": "*"}]});
        if !page.policy.private_allowed {
            page.call("Fetch.enable", all).await?;
        }
        page.resize(1280, 800).await?;
        Ok(page)
    }

    fn send(&self, method: &str, params: Value) {
        self.chrome.send(&self.session, method, params);
    }

    async fn call(&self, method: &str, params: Value) -> Result<Value> {
        self.chrome.call(&self.session, method, params).await
    }

    pub fn open(&self) -> bool {
        !self.closed.load(Ordering::Relaxed)
    }

    pub fn idle(&self) -> Duration {
        if self.viewers.load(Ordering::Relaxed) > 0 {
            return Duration::ZERO;
        }
        lock(&self.seen).used.elapsed()
    }

    pub fn touch(&self) {
        lock(&self.seen).used = Instant::now();
    }

    pub(crate) fn end(&self) {
        self.closed.store(true, Ordering::Relaxed);
        self.change(|s| s.closed = true);
    }

    pub(crate) async fn close(&self) {
        self.end();
        lock(&self.chrome.pages).remove(&self.session);
        let context = json!({"browserContextId": self.context});
        let _ = self
            .chrome
            .call("", "Target.disposeBrowserContext", context)
            .await;
    }

    fn change(&self, f: impl FnOnce(&mut State)) {
        self.state.send_if_modified(|s| {
            let before = s.clone();
            f(s);
            *s != before
        });
    }

    pub fn state(&self) -> State {
        self.state.borrow().clone()
    }

    pub fn watch_state(&self) -> watch::Receiver<State> {
        self.state.subscribe()
    }

    /// Pictures of the page as it changes.
    pub fn view(self: &Arc<Self>) -> (Viewer, watch::Receiver<Frame>) {
        if self.viewers.fetch_add(1, Ordering::Relaxed) == 0 {
            self.start_pictures();
        }
        (Viewer(self.clone()), self.frames.subscribe())
    }

    fn start_pictures(&self) {
        let s = self.state();
        self.send("Page.startScreencast", json!({"format": "jpeg", "quality": 70, "maxWidth": s.width, "maxHeight": s.height, "everyNthFrame": 1}));
    }

    /// An event of the protocol.
    pub(crate) fn event(&self, name: &str, mut p: Value) {
        match name {
            "Page.screencastFrame" => {
                let size = |k: &str| p["metadata"][k].as_f64().unwrap_or(0.0) as u32;
                let frame = Frame {
                    width: size("deviceWidth"),
                    height: size("deviceHeight"),
                    data: p["data"].as_str().unwrap_or("").into(),
                };
                self.frames.send_replace(frame);
                // The next picture only comes after this answer, which sets their pace.
                let wait = {
                    let mut seen = lock(&self.seen);
                    let since = seen.last_frame.elapsed();
                    seen.last_frame = Instant::now();
                    FRAME_EVERY.saturating_sub(since)
                };
                if let Some(me) = self.me.upgrade() {
                    let id = p["sessionId"].take();
                    tokio::spawn(async move {
                        sleep(wait).await;
                        me.send("Page.screencastFrameAck", json!({"sessionId": id}));
                    });
                }
            }
            "Page.frameStartedLoading" if p["frameId"] == self.target.as_str() => {
                self.change(|s| s.loading = true);
            }
            "Page.frameStoppedLoading" if p["frameId"] == self.target.as_str() => {
                self.change(|s| s.loading = false);
                self.read_place();
            }
            "Page.frameNavigated" if p["frame"]["parentId"].is_null() => {
                let url = format!("{}{}", text(&p["frame"]["url"]), text(&p["frame"]["urlFragment"]));
                self.change(|s| s.url = url);
                self.read_place();
            }
            "Page.navigatedWithinDocument" if p["frameId"] == self.target.as_str() => {
                self.change(|s| s.url = text(&p["url"]));
                self.read_place();
            }
            "Page.javascriptDialogOpening" => {
                let (accept, answer) = {
                    let mut seen = lock(&self.seen);
                    // An answer prepared by an agent serves once.
                    let (accept, answer) = std::mem::replace(&mut seen.answer, (true, None));
                    seen.dialogs.push(Dialog {
                        kind: text(&p["type"]),
                        message: text(&p["message"]),
                        accepted: accept,
                    });
                    (accept, answer)
                };
                let mut r = json!({"accept": accept});
                if let Some(t) = answer.or_else(|| p["defaultPrompt"].as_str().map(Into::into)) {
                    r["promptText"] = json!(t);
                }
                self.send("Page.handleJavaScriptDialog", r);
            }
            // Another window: the page itself goes there, since the panel only shows one.
            "Page.windowOpen" => {
                let (Some(me), url) = (self.me.upgrade(), text(&p["url"])) else {
                    return;
                };
                tokio::spawn(async move {
                    if url.starts_with("http") {
                        let _ = me.go(&url).await;
                    }
                    me.close_others().await;
                });
            }
            "Runtime.consoleAPICalled" => {
                let all = p["args"].as_array().into_iter().flatten();
                let line = all.map(argument).collect::<Vec<_>>().join(" ");
                let at = &p["stackTrace"]["callFrames"][0];
                self.log(&text(&p["type"]), line, &at["url"], &at["lineNumber"]);
            }
            "Runtime.exceptionThrown" => {
                let e = &p["exceptionDetails"];
                let what = e["exception"]["description"].as_str().or(e["text"].as_str());
                self.log("error", what.unwrap_or("").into(), &e["url"], &e["lineNumber"]);
            }
            "Log.entryAdded" => {
                let e = &p["entry"];
                // The browser asks for it by itself: its absence is not a fault of the page.
                if e["url"].as_str().is_some_and(|u| u.ends_with("/favicon.ico")) {
                    return;
                }
                self.log(&text(&e["level"]), text(&e["text"]), &e["url"], &e["lineNumber"]);
            }
            "Network.requestWillBeSent" => {
                let r = &p["request"];
                let new = Request {
                    id: text(&p["requestId"]),
                    method: text(&r["method"]),
                    url: cut(&text(&r["url"]), 2000),
                    kind: text(&p["type"]).to_lowercase(),
                    request_headers: r["headers"].clone(),
                    body: cut(&text(&r["postData"]), 20_000),
                    ..Request::default()
                };
                let mut seen = lock(&self.seen);
                if seen.requests.len() >= MAX_REQUESTS {
                    seen.requests.pop_front();
                }
                seen.requests.push_back(new);
            }
            "Network.responseReceived" => self.request(&p["requestId"], |r| {
                r.status = p["response"]["status"].as_u64().unwrap_or(0);
                r.mime = text(&p["response"]["mimeType"]);
                r.response_headers = p["response"]["headers"].clone();
            }),
            "Network.loadingFailed" => {
                self.request(&p["requestId"], |r| r.error = text(&p["errorText"]));
            }
            "Fetch.requestPaused" => {
                let Some(me) = self.me.upgrade() else { return };
                let (id, url) = (p["requestId"].take(), text(&p["request"]["url"]));
                let document = p["resourceType"] == "Document" && p["frameId"] == self.target.as_str();
                tokio::spawn(async move {
                    match me.policy.check(&url).await {
                        Ok(()) => me.send("Fetch.continueRequest", json!({"requestId": id})),
                        Err(e) => {
                            if document {
                                lock(&me.seen).refused = Some(e);
                            }
                            let why = json!({"requestId": id, "errorReason": "BlockedByClient"});
                            me.send("Fetch.failRequest", why);
                        }
                    }
                });
            }
            "Inspector.targetCrashed" | "Inspector.detached" => self.end(),
            _ => {}
        }
    }

    fn log(&self, level: &str, line: String, url: &Value, number: &Value) {
        let at = match (url.as_str().unwrap_or(""), number.as_u64()) {
            ("", _) => String::new(),
            (u, Some(n)) => format!("{}:{}", cut(u, 300), n + 1),
            (u, None) => cut(u, 300),
        };
        let mut seen = lock(&self.seen);
        if seen.console.len() >= MAX_LINES {
            seen.console.pop_front();
        }
        seen.console.push_back(ConsoleLine {
            level: level.into(),
            text: cut(&line, 4000),
            at,
        });
        drop(seen);
        if level == "error" {
            self.change(|s| s.errors += 1);
        }
    }

    fn request(&self, id: &Value, f: impl FnOnce(&mut Request)) {
        let mut seen = lock(&self.seen);
        if let Some(r) = seen.requests.iter_mut().rev().find(|r| *id == r.id) {
            f(r);
        }
    }

    /// Reads the title and the history, outside of the reception of the events.
    fn read_place(&self) {
        let Some(me) = self.me.upgrade() else { return };
        tokio::spawn(async move {
            let Ok(h) = me.call("Page.getNavigationHistory", json!({})).await else {
                return;
            };
            let at = h["currentIndex"].as_u64().unwrap_or(0) as usize;
            let all = h["entries"].as_array().map_or(0, Vec::len);
            let entry = &h["entries"][at];
            me.change(|s| {
                s.title = text(&entry["title"]);
                s.back = at > 0;
                s.forward = at + 1 < all;
            });
        });
    }

    async fn close_others(&self) {
        let Ok(r) = self.chrome.call("", "Target.getTargets", json!({})).await else {
            return;
        };
        for t in r["targetInfos"].as_array().into_iter().flatten() {
            let ours = t["browserContextId"] == self.context.as_str() && t["type"] == "page";
            if ours && t["targetId"] != self.target.as_str() {
                let id = json!({"targetId": t["targetId"]});
                let _ = self.chrome.call("", "Target.closeTarget", id).await;
            }
        }
    }

    /// Shown to the person while an agent acts.
    pub fn activity(&self, what: &str) {
        self.touch();
        self.change(|s| s.activity = what.into());
    }

    // -------------------------------------------------------------- navigation

    async fn go(&self, url: &str) -> Result<()> {
        self.policy.check(url).await?;
        lock(&self.seen).refused = None;
        self.change(|s| s.loading = true);
        let r = self.call("Page.navigate", json!({"url": url})).await;
        let failed = match &r {
            Ok(r) => r["errorText"].as_str().unwrap_or("").to_string(),
            Err(e) => e.clone(),
        };
        if failed.is_empty() {
            // Within the same document, nothing is loaded.
            if r.is_ok_and(|r| r["loaderId"].is_null()) {
                self.change(|s| s.loading = false);
            }
            return Ok(());
        }
        self.change(|s| s.loading = false);
        if let Some(why) = lock(&self.seen).refused.take() {
            return Err(why);
        }
        Err(match failed.as_str() {
            "net::ERR_CONNECTION_REFUSED" => format!("Nothing answers at {url}"),
            "net::ERR_NAME_NOT_RESOLVED" => format!("The site of {url} does not exist"),
            "net::ERR_ABORTED" => format!("{url} is a file, not a page"),
            e => format!("{url} cannot be opened: {e}"),
        })
    }

    /// Opens an address and waits for the page.
    pub async fn navigate(&self, typed: &str) -> Result<()> {
        let _turn = self.turn.lock().await;
        self.touch();
        self.go(&address(typed)).await?;
        self.settle().await;
        Ok(())
    }

    pub async fn history(&self, by: i64) -> Result<()> {
        let _turn = self.turn.lock().await;
        self.touch();
        let h = self.call("Page.getNavigationHistory", json!({})).await?;
        let at = h["currentIndex"].as_i64().unwrap_or(0) + by;
        let entry = usize::try_from(at).map_or(&Value::Null, |i| &h["entries"][i]);
        if entry.is_null() {
            return Err("There is no other page in this direction".into());
        }
        let id = json!({"entryId": entry["id"]});
        self.call("Page.navigateToHistoryEntry", id).await?;
        self.settle().await;
        Ok(())
    }

    pub async fn reload(&self) -> Result<()> {
        let _turn = self.turn.lock().await;
        self.touch();
        self.change(|s| s.loading = true);
        self.call("Page.reload", json!({})).await?;
        self.settle().await;
        Ok(())
    }

    /// Lets the page react: a loading that starts is waited for.
    async fn settle(&self) {
        sleep(Duration::from_millis(250)).await;
        let mut state = self.state.subscribe();
        let done = state.wait_for(|s| !s.loading || s.closed);
        let _ = tokio::time::timeout(LOAD, done).await;
        sleep(Duration::from_millis(100)).await;
    }

    pub async fn resize(&self, width: u32, height: u32) -> Result<()> {
        let (width, height) = (width.clamp(240, 3840), height.clamp(200, 2400));
        self.call("Emulation.setDeviceMetricsOverride", json!({"width": width, "height": height, "deviceScaleFactor": 1, "mobile": false})).await?;
        self.change(|s| (s.width, s.height) = (width, height));
        if self.viewers.load(Ordering::Relaxed) > 0 {
            self.send("Page.stopScreencast", json!({}));
            self.start_pictures();
        }
        Ok(())
    }

    /// `network`: Offline, Slow 3G, Fast 3G, Slow 4G, Fast 4G, No emulation. `cpu`: slowdown.
    pub async fn emulate(
        &self,
        network: Option<&str>,
        cpu: Option<f64>,
        scheme: Option<&str>,
    ) -> Result<()> {
        if let Some(n) = network {
            // Bytes per second and milliseconds.
            let (down, up, wait) = match n {
                "Offline" => (0.0, 0.0, 0.0),
                "Slow 3G" => (50_000.0, 50_000.0, 2000.0),
                "Fast 3G" => (180_000.0, 84_375.0, 562.5),
                "Slow 4G" => (180_000.0, 84_375.0, 562.5),
                "Fast 4G" => (1_012_500.0, 168_750.0, 165.0),
                "No emulation" => (-1.0, -1.0, 0.0),
                _ => return Err(format!("Unknown network conditions: {n}")),
            };
            self.call("Network.emulateNetworkConditions", json!({"offline": n == "Offline", "latency": wait, "downloadThroughput": down, "uploadThroughput": up})).await?;
        }
        if let Some(rate) = cpu {
            let rate = json!({"rate": rate.clamp(1.0, 20.0)});
            self.call("Emulation.setCPUThrottlingRate", rate).await?;
        }
        if let Some(s) = scheme {
            let v = if s == "auto" { "" } else { s };
            let f = json!({"features": [{"name": "prefers-color-scheme", "value": v}]});
            self.call("Emulation.setEmulatedMedia", f).await?;
        }
        Ok(())
    }

    // -------------------------------------------------------------- reading

    /// Runs an expression in the page. `apart`: in a world that its scripts cannot reach.
    async fn run(&self, expression: &str, apart: bool) -> Result<Value> {
        let mut p = json!({"expression": expression, "returnByValue": true, "awaitPromise": true, "userGesture": true});
        if apart {
            let world = json!({"frameId": self.target, "worldName": "vibeflow"});
            let w = self.call("Page.createIsolatedWorld", world).await?;
            p["contextId"] = w["executionContextId"].clone();
        }
        let mut r = self.call("Runtime.evaluate", p).await?;
        let e = &r["exceptionDetails"];
        if !e.is_null() {
            let what = e["exception"]["description"]
                .as_str()
                .or(e["exception"]["value"].as_str())
                .or(e["text"].as_str());
            return Err(what.unwrap_or("The script failed").into());
        }
        Ok(r["result"]["value"].take())
    }

    /// Calls a function of `page.js`, which answers `{error}` or a value.
    async fn ask(&self, call: &str) -> Result<Value> {
        let v = self.run(&format!("{SCRIPT}\n.{call}"), true).await?;
        match v["error"].as_str() {
            Some(e) => Err(e.into()),
            None => Ok(v),
        }
    }

    /// The elements of the page as an indented text, with a reference for each useful one.
    pub async fn snapshot(&self) -> Result<String> {
        self.touch();
        let v = self.ask("snapshot()").await?;
        let s = self.state();
        Ok(format!(
            "- Page URL: {}\n- Page Title: {}\n- Page Snapshot:\n{}",
            text(&v["url"]),
            text(&v["title"]),
            text(&v["tree"])
        ) + if s.errors > 0 {
            "\n- The console has errors: read them with the console tool"
        } else {
            ""
        })
    }

    /// Runs the code of an agent: an expression, or a function which may receive an element.
    pub async fn evaluate(&self, code: &str, element: Option<&str>) -> Result<Value> {
        let _turn = self.turn.lock().await;
        self.touch();
        let code = code.trim().trim_end_matches(';');
        let element = match element {
            Some(e) => {
                // The page only sees the element through a mark, removed at once.
                self.ask(&format!("mark({})", json!(e))).await?;
                "(() => { const e = document.querySelector('[data-vibeflow-mark]'); e?.removeAttribute('data-vibeflow-mark'); return e; })()"
            }
            None => "undefined",
        };
        let all = format!(
            "(async () => {{ const e = {element}; const f = ({code}\n); return typeof f === 'function' ? await f(e) : await f; }})()"
        );
        self.run(&all, false).await
    }

    pub async fn screenshot(&self, element: Option<&str>, full: bool, jpeg: bool) -> Result<Image> {
        let _turn = self.turn.lock().await;
        self.touch();
        let mut p = json!({"format": if jpeg { "jpeg" } else { "png" }});
        if jpeg {
            p["quality"] = json!(80);
        }
        if let Some(e) = element {
            let b = self.ask(&format!("box({})", json!(e))).await?;
            p["clip"] = json!({"x": b["left"], "y": b["top"], "width": b["width"], "height": b["height"], "scale": 1});
            p["captureBeyondViewport"] = json!(true);
        } else if full {
            let m = self.call("Page.getLayoutMetrics", json!({})).await?;
            let size = |k: &str| m["cssContentSize"][k].as_f64().unwrap_or(1.0);
            p["clip"] = json!({"x": 0, "y": 0, "width": size("width"), "height": size("height").min(16_000.0), "scale": 1});
            p["captureBeyondViewport"] = json!(true);
        }
        let r = self.call("Page.captureScreenshot", p).await?;
        let data = STANDARD
            .decode(r["data"].as_str().unwrap_or(""))
            .map_err(|e| e.to_string())?;
        Ok(Image {
            kind: if jpeg { "jpeg" } else { "png" },
            data,
        })
    }

    pub fn console(&self) -> Vec<ConsoleLine> {
        lock(&self.seen).console.iter().cloned().collect()
    }

    pub fn requests(&self) -> Vec<Request> {
        lock(&self.seen).requests.iter().cloned().collect()
    }

    pub async fn response_body(&self, id: &str) -> Result<String> {
        let r = self
            .call("Network.getResponseBody", json!({"requestId": id}))
            .await?;
        if r["base64Encoded"] == true {
            return Ok("(binary content)".into());
        }
        Ok(text(&r["body"]))
    }

    /// Questions asked by the page since the last call.
    pub fn take_dialogs(&self) -> Vec<Dialog> {
        std::mem::take(&mut lock(&self.seen).dialogs)
    }

    /// Prepares the answer to the next question of the page.
    pub fn answer_next(&self, accept: bool, with: Option<String>) {
        lock(&self.seen).answer = (accept, with);
    }

    /// Loads the page again and measures it.
    pub async fn measure(&self) -> Result<Vitals> {
        {
            let mut seen = lock(&self.seen);
            seen.requests.clear();
        }
        self.reload().await?;
        sleep(Duration::from_millis(1500)).await;
        let mut v = self.ask("vitals()").await?;
        let m = self.call("Performance.getMetrics", json!({})).await?;
        for one in m["metrics"].as_array().into_iter().flatten() {
            let name = one["name"].as_str().unwrap_or("");
            if [
                "JSHeapUsedSize",
                "Nodes",
                "LayoutCount",
                "ScriptDuration",
                "LayoutDuration",
                "TaskDuration",
            ]
            .contains(&name)
            {
                v[name] = one["value"].clone();
            }
        }
        v["requests"] = json!(lock(&self.seen).requests.len());
        Ok(v)
    }

    // -------------------------------------------------------------- acting

    fn mouse(&self, kind: &str, x: f64, y: f64, more: Value) -> impl Future<Output = Result<Value>> {
        let mut p = json!({"type": kind, "x": x, "y": y});
        if let (Some(p), Some(more)) = (p.as_object_mut(), more.as_object()) {
            p.extend(more.clone());
        }
        let (chrome, session) = (self.chrome.clone(), self.session.clone());
        async move { chrome.call(&session, "Input.dispatchMouseEvent", p).await }
    }

    /// Centre of an element, once it is visible.
    async fn point(&self, element: &str) -> Result<(f64, f64)> {
        let b = self.ask(&format!("point({})", json!(element))).await?;
        Ok((b["x"].as_f64().unwrap_or(0.0), b["y"].as_f64().unwrap_or(0.0)))
    }

    pub async fn click(&self, element: &str, button: &str, times: u32) -> Result<()> {
        let _turn = self.turn.lock().await;
        self.touch();
        let (x, y) = self.point(element).await?;
        self.click_at(x, y, button, times).await?;
        self.settle().await;
        Ok(())
    }

    async fn click_at(&self, x: f64, y: f64, button: &str, times: u32) -> Result<()> {
        let button = match button {
            b @ ("right" | "middle") => b,
            _ => "left",
        };
        self.mouse("mouseMoved", x, y, json!({})).await?;
        for n in 1..=times.clamp(1, 3) {
            let how = json!({"button": button, "clickCount": n});
            self.mouse("mousePressed", x, y, how.clone()).await?;
            self.mouse("mouseReleased", x, y, how).await?;
        }
        Ok(())
    }

    pub async fn hover(&self, element: &str) -> Result<()> {
        let _turn = self.turn.lock().await;
        self.touch();
        let (x, y) = self.point(element).await?;
        self.mouse("mouseMoved", x, y, json!({})).await?;
        self.settle().await;
        Ok(())
    }

    pub async fn drag(&self, from: &str, to: &str) -> Result<()> {
        let _turn = self.turn.lock().await;
        self.touch();
        let (ax, ay) = self.point(from).await?;
        let (bx, by) = self.point(to).await?;
        let held = json!({"button": "left", "buttons": 1, "clickCount": 1});
        self.mouse("mouseMoved", ax, ay, json!({})).await?;
        self.mouse("mousePressed", ax, ay, held.clone()).await?;
        for i in 1..=10 {
            let t = f64::from(i) / 10.0;
            let (x, y) = (ax + (bx - ax) * t, ay + (by - ay) * t);
            self.mouse("mouseMoved", x, y, held.clone()).await?;
            sleep(Duration::from_millis(15)).await;
        }
        self.mouse("mouseReleased", bx, by, held).await?;
        self.settle().await;
        Ok(())
    }

    /// Replaces the content of a field: text, box to tick, or choice of a list.
    pub async fn fill(&self, element: &str, value: &str) -> Result<()> {
        let _turn = self.turn.lock().await;
        self.touch();
        let r = self
            .ask(&format!("fill({}, {})", json!(element), json!(value)))
            .await?;
        // A text goes through the keyboard, as frameworks expect.
        if r["type"] == true {
            if value.is_empty() {
                self.key_events("Delete").await?;
            } else {
                self.call("Input.insertText", json!({"text": value})).await?;
            }
        } else if r["click"] == true {
            let (x, y) = self.point(element).await?;
            self.click_at(x, y, "left", 1).await?;
        }
        sleep(Duration::from_millis(60)).await;
        Ok(())
    }

    /// Writes key by key where the cursor is, after a click on the element.
    pub async fn type_slowly(&self, element: &str, value: &str) -> Result<()> {
        let _turn = self.turn.lock().await;
        self.touch();
        self.ask(&format!("focus({})", json!(element))).await?;
        for c in value.chars() {
            let name = if c == '\n' { "Enter".into() } else { c.to_string() };
            self.key_events(&name).await?;
            sleep(Duration::from_millis(20)).await;
        }
        Ok(())
    }

    pub async fn select(&self, element: &str, values: &[String]) -> Result<()> {
        let _turn = self.turn.lock().await;
        self.touch();
        self.ask(&format!("select({}, {})", json!(element), json!(values)))
            .await?;
        self.settle().await;
        Ok(())
    }

    async fn key_events(&self, combination: &str) -> Result<()> {
        for e in keys::press(combination)? {
            self.call("Input.dispatchKeyEvent", e).await?;
        }
        Ok(())
    }

    /// `Enter`, `Control+a`…
    pub async fn press(&self, combination: &str) -> Result<()> {
        let _turn = self.turn.lock().await;
        self.touch();
        self.key_events(combination).await?;
        self.settle().await;
        Ok(())
    }

    /// Waits for a text to appear or to leave.
    pub async fn wait_text(&self, wanted: &str, there: bool, limit: Duration) -> Result<()> {
        let begin = Instant::now();
        loop {
            self.touch();
            // The page may be between two documents.
            let found = self.ask(&format!("has({})", json!(wanted))).await;
            if found.is_ok_and(|f| f["found"] == there) {
                return Ok(());
            }
            if begin.elapsed() > limit {
                let what = if there { "did not appear" } else { "is still there" };
                return Err(format!(
                    "The text \"{wanted}\" {what} after {} s",
                    limit.as_secs()
                ));
            }
            sleep(Duration::from_millis(200)).await;
        }
    }

    // -------------------------------------------------------------- the person, in the panel

    /// A gesture of the person on the picture of the page. Nothing is waited for.
    pub fn gesture(&self, g: &Value) -> Result<()> {
        self.touch();
        let n = |k: &str| g[k].as_f64().filter(|v| v.is_finite()).unwrap_or(0.0);
        let held = g["modifiers"].as_u64().unwrap_or(0).min(15) as u32;
        let button = match g["button"].as_u64() {
            Some(1) => "middle",
            Some(2) => "right",
            _ => "left",
        };
        let mouse = |kind: &str, more: Value| {
            let mut p = json!({"type": kind, "x": n("x"), "y": n("y"), "modifiers": held});
            if let (Some(p), Some(more)) = (p.as_object_mut(), more.as_object()) {
                p.extend(more.clone());
            }
            self.send("Input.dispatchMouseEvent", p);
        };
        let clicks = g["clicks"].as_u64().unwrap_or(1).clamp(1, 3);
        match g["type"].as_str().unwrap_or("") {
            "move" => {
                let buttons = g["buttons"].as_u64().unwrap_or(0) & 7;
                let b = if buttons & 1 == 1 { "left" } else { "none" };
                mouse("mouseMoved", json!({"button": b, "buttons": buttons}));
            }
            "down" => mouse("mousePressed", json!({"button": button, "clickCount": clicks})),
            "up" => mouse("mouseReleased", json!({"button": button, "clickCount": clicks})),
            "wheel" => mouse("mouseWheel", json!({"deltaX": n("dx"), "deltaY": n("dy")})),
            "key" => {
                let key = g["key"].as_str().unwrap_or("");
                // Dead keys and the like have no meaning alone.
                for e in keys::events(key, held).into_iter().flatten() {
                    self.send("Input.dispatchKeyEvent", e);
                }
            }
            "text" => {
                let t: String = g["text"].as_str().unwrap_or("").chars().take(100_000).collect();
                self.send("Input.insertText", json!({"text": t}));
            }
            t => return Err(format!("Unknown gesture: {t}")),
        }
        Ok(())
    }

    /// Text selected in the page, to copy it out of the panel.
    pub async fn selection(&self) -> Result<String> {
        Ok(text(&self.ask("selection()").await?["text"]))
    }
}
