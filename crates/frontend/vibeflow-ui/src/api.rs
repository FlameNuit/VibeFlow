//! HTTP client of the interface: session cookies, token renewal and event streams.

use crate::dom;
use js_sys::{Reflect, Uint8Array};
use serde_json::Value;
use std::cell::RefCell;
use std::future::Future;
use std::rc::Rc;
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{
    AbortController, FormData, Headers, ReadableStreamDefaultReader, RequestCredentials,
    RequestInit, Response,
};

#[derive(Debug, Clone, PartialEq)]
pub struct ApiError {
    /// 0 when the server was not reached.
    pub status: u16,
    pub message: String,
    pub body: Value,
}

impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

pub type Res<T = Value> = Result<T, ApiError>;

fn js_error(e: JsValue) -> ApiError {
    let aborted = Reflect::get(&e, &"name".into())
        .ok()
        .and_then(|n| n.as_string())
        .as_deref()
        == Some("AbortError");
    ApiError {
        status: if aborted { 499 } else { 0 },
        message: if aborted {
            "Aborted".into()
        } else {
            "The VibeFlow server does not respond".into()
        },
        body: Value::Null,
    }
}

#[derive(Clone)]
pub enum Body {
    None,
    Json(String),
    Form(FormData),
}

thread_local! {
    /// Server of the widget, when this code runs in a page of another site.
    static HOST: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// The page belongs to somebody else: requests go to `host`, without a session, and the page is never left.
pub fn embed(host: &str) {
    HOST.with(|h| *h.borrow_mut() = Some(host.trim_end_matches('/').to_string()));
}

fn embedded() -> bool {
    HOST.with(|h| h.borrow().is_some())
}

/// Address on the server of a path of the application.
pub fn address(path: &str) -> String {
    HOST.with(|h| format!("{}{path}", h.borrow().as_deref().unwrap_or("")))
}

async fn raw(
    method: &str,
    path: &str,
    body: &Body,
    abort: Option<&AbortController>,
) -> Res<Response> {
    let init = RequestInit::new();
    init.set_method(method);
    let headers = Headers::new().map_err(js_error)?;
    if embedded() {
        init.set_credentials(RequestCredentials::Omit);
    } else {
        init.set_credentials(RequestCredentials::SameOrigin);
        let _ = headers.set("x-request-from", "internal");
    }
    match body {
        Body::None => {}
        Body::Json(t) => {
            let _ = headers.set("Content-Type", "application/json");
            init.set_body(&JsValue::from_str(t));
        }
        Body::Form(f) => init.set_body(f),
    }
    init.set_headers(&headers);
    if let Some(a) = abort {
        init.set_signal(Some(&a.signal()));
    }
    let r = JsFuture::from(
        dom::window().fetch_with_str_and_init(&address(&format!("/api/v1{path}")), &init),
    )
    .await
    .map_err(js_error)?;
    Ok(r.unchecked_into())
}

async fn text(r: &Response) -> String {
    match r.text() {
        Ok(p) => JsFuture::from(p)
            .await
            .ok()
            .and_then(|t| t.as_string())
            .unwrap_or_default(),
        Err(_) => String::new(),
    }
}

async fn into_error(r: Response) -> ApiError {
    let t = text(&r).await;
    let body: Value = serde_json::from_str(&t).unwrap_or(Value::String(t));
    let message = body["message"]
        .as_str()
        .or(body["error"].as_str())
        .or(body.as_str())
        .filter(|m| !m.is_empty())
        .map(str::to_string);
    ApiError {
        status: r.status(),
        message: message.unwrap_or_else(|| format!("Error {}", r.status())),
        body,
    }
}

thread_local! {
    /// Renewal in progress, shared by the requests that expired together.
    static REFRESH: RefCell<Option<js_sys::Promise>> = const { RefCell::new(None) };
}

async fn refresh() -> bool {
    let p = REFRESH.with(|r| {
        r.borrow_mut()
            .get_or_insert_with(|| {
                wasm_bindgen_futures::future_to_promise(async {
                    let ok = raw("POST", "/auth/refreshToken", &Body::Json("{}".into()), None)
                        .await
                        .is_ok_and(|r| r.ok());
                    REFRESH.with(|r| r.borrow_mut().take());
                    Ok(JsValue::from_bool(ok))
                })
            })
            .clone()
    });
    JsFuture::from(p).await.is_ok_and(|v| v == JsValue::TRUE)
}

/// Sends a request; an expired session is renewed once.
pub async fn send(
    method: &str,
    path: &str,
    body: Body,
    abort: Option<&AbortController>,
) -> Res<Response> {
    let mut r = raw(method, path, &body, abort).await?;
    if r.status() == 401 && path != "/auth/login" {
        let e = into_error(r).await;
        if e.body["retry"] == true && refresh().await {
            r = raw(method, path, &body, abort).await?;
        } else {
            return Err(session_lost(e));
        }
    }
    if r.ok() {
        return Ok(r);
    }
    let wait = r.headers().get("retry-after").ok().flatten();
    let e = into_error(r).await;
    // A page that cannot be read: an action keeps its message and the work in progress.
    if method == "GET" && !embedded() {
        let l = dom::window().location();
        match (e.status, wait) {
            (403, _) if e.message == "Forbidden" => {
                let _ = l.replace("/unauthorized");
            }
            (429, Some(w)) => {
                let _ = l.replace(&format!("/rate-limited?retryAfter={}", seconds(&w)));
            }
            _ => {}
        }
    }
    Err(if e.status == 401 && path != "/auth/login" {
        session_lost(e)
    } else {
        e
    })
}

/// Pause of a `Retry-After` header: seconds or date.
fn seconds(t: &str) -> u32 {
    t.trim().parse().unwrap_or_else(|_| {
        let left = (js_sys::Date::parse(t) - js_sys::Date::now()) / 1000.0;
        if left > 0.0 { left.ceil() as u32 } else { 60 }
    })
}

/// Leaves the pages that need an account when the session is over.
fn session_lost(e: ApiError) -> ApiError {
    let l = dom::window().location();
    let p = l.pathname().unwrap_or_default();
    let public = [
        "/signin",
        "/register",
        "/execution/",
        "/verify",
        "/confirm-email-change",
        "/forgot-password",
        "/reset-password",
        "/unauthorized",
        "/rate-limited",
        "/sso-success",
    ]
    .iter()
    .any(|x| p.starts_with(x))
        || (p.starts_with("/chatbot/") && !p.starts_with("/chatbot/s/"));
    if !public && !embedded() {
        let _ = l.replace(&format!(
            "/signin?next={}",
            js_sys::encode_uri_component(&p)
        ));
    }
    e
}

pub async fn request(method: &str, path: &str, body: Body) -> Res {
    let r = send(method, path, body, None).await?;
    let t = text(&r).await;
    Ok(if t.is_empty() {
        Value::Null
    } else {
        serde_json::from_str(&t).unwrap_or(Value::String(t))
    })
}

pub async fn get(path: &str) -> Res {
    request("GET", path, Body::None).await
}
pub async fn post(path: &str, v: Value) -> Res {
    request("POST", path, Body::Json(v.to_string())).await
}
/// Long request that can be stopped.
pub async fn post_with(path: &str, v: Value, abort: &AbortController) -> Res {
    let r = send("POST", path, Body::Json(v.to_string()), Some(abort)).await?;
    let t = text(&r).await;
    serde_json::from_str(&t).map_err(|_| ApiError {
        status: 0,
        message: "The answer of the server is incomplete".into(),
        body: Value::Null,
    })
}
pub async fn put(path: &str, v: Value) -> Res {
    request("PUT", path, Body::Json(v.to_string())).await
}
pub async fn patch(path: &str, v: Value) -> Res {
    request("PATCH", path, Body::Json(v.to_string())).await
}
pub async fn delete(path: &str) -> Res {
    request("DELETE", path, Body::None).await
}

/// Value of a query parameter or of a path segment.
pub fn enc(s: &str) -> String {
    js_sys::encode_uri_component(s).into()
}

/// Runs an asynchronous action from an event handler.
pub fn spawn(f: impl Future<Output = ()> + 'static) {
    spawn_local(f)
}

/// Data of a `message:\ndata:{…}` block; comments (heartbeat) are ignored.
pub fn parse_block(block: &str) -> Option<Value> {
    let data: Vec<&str> = block
        .lines()
        .filter_map(|l| l.strip_prefix("data:"))
        .map(|d| d.strip_prefix(' ').unwrap_or(d))
        .collect();
    serde_json::from_str(&data.join("\n")).ok()
}

/// Reads an event stream until its end. `on_event` receives `(event, data)`.
pub async fn stream(
    method: &str,
    path: &str,
    body: Body,
    abort: &AbortController,
    mut on_event: impl FnMut(&str, &Value),
) -> Res<()> {
    let r = send(method, path, body, Some(abort)).await?;
    let is_stream = r
        .headers()
        .get("content-type")
        .ok()
        .flatten()
        .is_some_and(|t| t.contains("event-stream"));
    if !is_stream {
        // Flows that do not stream answer in one JSON document.
        let t = text(&r).await;
        on_event(
            "json",
            &serde_json::from_str(&t).unwrap_or(Value::String(t)),
        );
        return Ok(());
    }
    let Some(b) = r.body() else { return Ok(()) };
    let reader: ReadableStreamDefaultReader = b.get_reader().unchecked_into();
    let mut buf: Vec<u8> = vec![];
    loop {
        let chunk = JsFuture::from(reader.read()).await.map_err(js_error)?;
        if Reflect::get(&chunk, &"done".into()).is_ok_and(|d| d.is_truthy()) {
            return Ok(());
        }
        if let Ok(v) = Reflect::get(&chunk, &"value".into()) {
            buf.extend(Uint8Array::new(&v).to_vec());
        }
        // Blocks are cut on bytes: a character is never split.
        while let Some(i) = buf.windows(2).position(|w| w == b"\n\n") {
            let block: Vec<u8> = buf.drain(..i + 2).collect();
            if let Some(v) = parse_block(&String::from_utf8_lossy(&block)) {
                on_event(v["event"].as_str().unwrap_or(""), &v["data"]);
            }
        }
    }
}

/// Handle that stops a stream.
#[derive(Clone)]
pub struct Abort(pub Rc<AbortController>);

impl Abort {
    pub fn new() -> Option<Self> {
        AbortController::new().ok().map(|a| Self(Rc::new(a)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn event_blocks() {
        let v = parse_block("message:\ndata:{\"event\":\"token\",\"data\":\"é\"}").unwrap();
        assert_eq!(v["data"], "é");
        assert!(parse_block(":heartbeat").is_none());
    }
}
