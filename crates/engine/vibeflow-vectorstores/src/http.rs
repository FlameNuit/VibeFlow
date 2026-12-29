//! Calls to the databases that speak HTTP.

use crate::{Result, VectorError, fail};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use reqwest::{Method, StatusCode};
use serde_json::Value;
use std::sync::LazyLock;
use std::time::Duration;

/// The redirections are refused: the key would follow them.
fn builder() -> reqwest::ClientBuilder {
    reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(90))
        .redirect(reqwest::redirect::Policy::none())
}

static CLIENT: LazyLock<reqwest::Client> = LazyLock::new(|| {
    builder()
        .build()
        .expect("the HTTP client has a fixed configuration")
});

#[derive(Clone)]
pub struct Http {
    base: String,
    headers: HeaderMap,
    product: &'static str,
    client: reqwest::Client,
}

pub fn basic(user: &str, password: &str) -> String {
    match user.is_empty() {
        true => String::new(),
        false => format!("Basic {}", BASE64.encode(format!("{user}:{password}"))),
    }
}

impl Http {
    pub fn new(product: &'static str, base: &str) -> Result<Self> {
        let base = base.trim().trim_end_matches('/');
        let ok = reqwest::Url::parse(base)
            .is_ok_and(|u| matches!(u.scheme(), "http" | "https") && u.has_host());
        if !ok {
            return fail(format!(
                "The address of {product} must start with http:// or https://"
            ));
        }
        Ok(Self {
            base: base.into(),
            headers: HeaderMap::new(),
            product,
            client: CLIENT.clone(),
        })
    }

    /// Adds a header, when it has a value.
    pub fn header(mut self, name: &'static str, value: &str) -> Result<Self> {
        if !value.is_empty() {
            let mut v = HeaderValue::from_str(value)
                .map_err(|_| VectorError(format!("The key of {} is not valid", self.product)))?;
            v.set_sensitive(true);
            self.headers.insert(HeaderName::from_static(name), v);
        }
        Ok(self)
    }

    /// Accepts the certificates signed by a private authority (PEM), when there is one.
    pub fn trusting(mut self, pem: &str) -> Result<Self> {
        if !pem.is_empty() {
            let wrong = || VectorError("The certificate is not valid".into());
            let all = reqwest::Certificate::from_pem_bundle(pem.as_bytes()).map_err(|_| wrong())?;
            if all.is_empty() {
                return Err(wrong());
            }
            let b = all
                .into_iter()
                .fold(builder(), |b, c| b.add_root_certificate(c));
            self.client = b.build().map_err(|_| wrong())?;
        }
        Ok(self)
    }

    async fn send(
        &self,
        method: Method,
        path: &str,
        body: Option<(&'static str, String)>,
    ) -> Result<(StatusCode, Value)> {
        let mut r = self
            .client
            .request(method, format!("{}{path}", self.base))
            .headers(self.headers.clone());
        if let Some((kind, text)) = body {
            r = r.header("content-type", kind).body(text);
        }
        let unreachable = |e: reqwest::Error| {
            let why = if e.is_connect() {
                "connection refused or unknown address".into()
            } else if e.is_timeout() {
                "it does not answer in time".to_string()
            } else {
                e.without_url().to_string()
            };
            VectorError(format!("{} is unavailable: {why}", self.product))
        };
        let r = r.send().await.map_err(unreachable)?;
        let status = r.status();
        let text = r.text().await.map_err(unreachable)?;
        let value = serde_json::from_str(&text).unwrap_or(Value::String(text));
        Ok((status, value))
    }

    /// Answer of a call whatever its state.
    pub async fn raw(&self, method: Method, path: &str) -> Result<(StatusCode, Value)> {
        self.send(method, path, None).await
    }

    pub fn refused<T>(&self, status: StatusCode, v: &Value) -> Result<T> {
        self.error(status, v)
    }

    fn error<T>(&self, status: StatusCode, v: &Value) -> Result<T> {
        if matches!(status.as_u16(), 401 | 403) {
            return fail(format!(
                "{} refused the credential ({status})",
                self.product
            ));
        }
        let reason = reason(v).unwrap_or_else(|| v.to_string());
        let reason: String = reason.chars().take(400).collect();
        fail(format!("{}: {status}: {reason}", self.product))
    }

    /// Answer of a call, or `None` when what is asked does not exist.
    pub async fn find(
        &self,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> Result<Option<Value>> {
        let body = body.map(|b| ("application/json", b.to_string()));
        match self.send(method, path, body).await? {
            (s, v) if s.is_success() => Ok(Some(v)),
            (StatusCode::NOT_FOUND, _) => Ok(None),
            (s, v) => self.error(s, &v),
        }
    }

    pub async fn call(&self, method: Method, path: &str, body: Option<Value>) -> Result<Value> {
        let body = body.map(|b| ("application/json", b.to_string()));
        match self.send(method, path, body).await? {
            (s, v) if s.is_success() => Ok(v),
            (s, v) => self.error(s, &v),
        }
    }

    pub async fn post(&self, path: &str, body: Value) -> Result<Value> {
        self.call(Method::POST, path, Some(body)).await
    }

    /// Sends one JSON value per line.
    pub async fn lines(&self, path: &str, lines: &[Value]) -> Result<Value> {
        let body: String = lines.iter().map(|l| format!("{l}\n")).collect();
        let body = Some(("application/x-ndjson", body));
        match self.send(Method::POST, path, body).await? {
            (s, v) if s.is_success() => Ok(v),
            (s, v) => self.error(s, &v),
        }
    }
}

/// Text of an error, wherever the database puts it.
fn reason(v: &Value) -> Option<String> {
    if let Value::String(s) = v {
        return Some(s.clone()).filter(|s| !s.is_empty());
    }
    if let Value::Array(a) = v {
        return a.first().and_then(reason);
    }
    ["message", "msg", "reason", "error", "errors", "status"]
        .iter()
        .find_map(|k| reason(v.get(*k)?))
}
