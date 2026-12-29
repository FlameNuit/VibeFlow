//! Loaders backed by a service: Airtable, Confluence, GitHub, Google Drive, Jira, Notion, S3…
//!
//! The server decrypts the credential of the configuration and hands it over apart: a key is never
//! written in a document, in an error nor in an address that is shown.

mod storage;
mod web;
mod work;

use crate::{MAX_BYTES, RagError, fail, flag, text};
use reqwest::{Client, RequestBuilder, Url, redirect};
use serde_json::{Map, Value};
use std::time::Duration;
use vibeflow_node_api::Document;

/// Pages, records or files read at most by one loader.
const MAX_ITEMS: usize = 10_000;
/// Longest wait for a crawl made by a service.
const MAX_WAIT: Duration = Duration::from_secs(30 * 60);
const POLL: Duration = Duration::from_millis(if cfg!(test) { 5 } else { 2000 });

type Docs = Result<Vec<Document>, RagError>;

pub use work::rich as jira_text;

/// Element of a list shown to the user: `(label, value, description)`.
pub type Choice = (String, String, String);

/// Refusal of a service; `status` is 0 when it did not answer.
struct Refusal {
    status: u16,
    message: String,
}

impl From<Refusal> for RagError {
    fn from(r: Refusal) -> Self {
        RagError(r.message)
    }
}

struct Answer {
    kind: String,
    data: Vec<u8>,
}

impl Answer {
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.data).into_owned()
    }
}

/// A call to a service with the settings of the loader.
pub(crate) struct Service<'a> {
    label: &'static str,
    config: &'a Map<String, Value>,
    secret: &'a Map<String, Value>,
    /// Address of a local fake service, for the tests only.
    base: Option<&'a str>,
    client: Client,
    retries: u32,
}

fn label(loader: &str) -> Option<&'static str> {
    Some(match loader {
        "airtable" => "Airtable",
        "apiLoader" => "API Loader",
        "apifyWebsiteContentCrawler" => "Apify",
        "braveSearchApiLoader" => "Brave Search",
        "confluence" => "Confluence",
        "figma" => "Figma",
        "fireCrawl" => "FireCrawl",
        "gitbook" => "GitBook",
        "github" => "GitHub",
        "googleDrive" => "Google Drive",
        "googleSheets" => "Google Sheets",
        "jira" => "Jira",
        "notionDB" | "notionPage" => "Notion",
        "oxylabs" => "Oxylabs",
        "S3" | "s3Directory" => "S3",
        "searchApi" => "SearchApi",
        "serpApi" => "SerpApi",
        "spiderDocumentLoaders" => "Spider",
        "unstructuredFileLoader" => "Unstructured",
        _ => return None,
    })
}

/// Whether the loader reads a service.
pub(crate) fn is_service(loader: &str) -> bool {
    label(loader).is_some()
}

/// Redirections stay on the same server: the others would receive the key.
fn builder() -> reqwest::ClientBuilder {
    Client::builder()
        .connect_timeout(Duration::from_secs(20))
        .timeout(Duration::from_secs(120))
        .user_agent("VibeFlow")
        .redirect(redirect::Policy::custom(|a| {
            let to = a.url();
            let same = a.previous().last().is_some_and(|from| {
                from.host_str() == to.host_str()
                    && (from.origin() == to.origin()
                        || (from.scheme() == "http" && to.scheme() == "https"))
            });
            if same && a.previous().len() < 6 {
                a.follow()
            } else {
                a.stop()
            }
        }))
}

impl<'a> Service<'a> {
    pub fn new(
        loader: &str,
        config: &'a Map<String, Value>,
        secret: &'a Map<String, Value>,
        base: Option<&'a str>,
    ) -> Result<Self, RagError> {
        let Some(label) = label(loader) else {
            return fail(format!("Unknown document loader {loader}"));
        };
        Ok(Self {
            label,
            config,
            secret,
            base,
            client: builder().build().map_err(|e| RagError(e.to_string()))?,
            retries: 2,
        })
    }

    fn cfg(&self, k: &str) -> String {
        text(self.config, k)
    }

    fn on(&self, k: &str) -> bool {
        flag(self.config, k)
    }

    fn need(&self, k: &str, name: &str) -> Result<String, RagError> {
        match self.cfg(k) {
            v if v.is_empty() => fail(format!("{}: {name} is required", self.label)),
            v => Ok(v),
        }
    }

    /// Field of the credential.
    fn key(&self, k: &str) -> Result<String, RagError> {
        match text(self.secret, k) {
            v if v.is_empty() => fail(format!(
                "{}: choose a credential that holds the key of the service",
                self.label
            )),
            v => Ok(v),
        }
    }

    /// Address without a final slash: the one chosen by the user, or the one of the service.
    fn address(&self, chosen: &str, default: &str) -> Result<String, RagError> {
        let a = match (chosen.trim().trim_end_matches('/'), self.base) {
            ("", Some(b)) => b,
            ("", None) => default,
            (c, _) => c,
        };
        self.url(a)?;
        Ok(a.trim_end_matches('/').to_string())
    }

    fn url(&self, u: &str) -> Result<Url, RagError> {
        Url::parse(u.trim())
            .ok()
            .filter(|u| matches!(u.scheme(), "http" | "https") && u.host_str().is_some())
            .ok_or_else(|| RagError(format!("{}: invalid URL: {u}", self.label)))
    }

    /// JSON object typed by the user.
    fn object(&self, k: &str, name: &str) -> Result<Map<String, Value>, RagError> {
        match self.config.get(k) {
            Some(Value::Object(m)) => Ok(m.clone()),
            Some(Value::String(t)) if !t.trim().is_empty() => serde_json::from_str(t)
                .map_err(|_| RagError(format!("{}: {name} must be a JSON object", self.label))),
            _ => Ok(Map::new()),
        }
    }

    /// Several values: a JSON array, or a list separated by commas.
    fn list(&self, k: &str) -> Vec<String> {
        let clean = |l: Vec<String>| -> Vec<String> {
            l.iter()
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
                .collect()
        };
        let strings = |a: &[Value]| {
            a.iter()
                .filter_map(|v| v.as_str())
                .map(String::from)
                .collect()
        };
        match self.config.get(k) {
            Some(Value::Array(a)) => clean(strings(a)),
            Some(Value::String(t)) => match serde_json::from_str::<Vec<Value>>(t) {
                Ok(a) => clean(strings(&a)),
                Err(_) => clean(t.split(',').map(String::from).collect()),
            },
            _ => vec![],
        }
    }

    /// Several addresses separated by commas; an address may hold a comma itself.
    fn urls(&self, k: &str) -> Result<Vec<String>, RagError> {
        let mut out: Vec<String> = vec![];
        for p in self.cfg(k).split([',', '\n']) {
            match out.last_mut() {
                Some(l) if !p.trim_start().starts_with("http") => {
                    l.push(',');
                    l.push_str(p);
                }
                _ => out.push(p.to_string()),
            }
        }
        let mut list = vec![];
        for u in out {
            let u = u.trim().trim_end_matches(',').trim();
            if !u.is_empty() {
                list.push(self.url(u)?.to_string());
            }
        }
        if list.is_empty() {
            return fail(format!("{}: a URL is required", self.label));
        }
        Ok(list)
    }

    /// The text of a refusal, without the key that some services repeat.
    fn hide(&self, t: &str) -> String {
        let mut t: String = t.split_whitespace().collect::<Vec<_>>().join(" ");
        for v in self.secret.values().filter_map(Value::as_str) {
            if v.len() >= 6 {
                t = t.replace(v, "***");
            }
        }
        match t.char_indices().nth(300) {
            Some((i, _)) => format!("{}…", &t[..i]),
            None => t,
        }
    }

    /// Sends a request, and once more when the service is busy.
    async fn send(&self, make: impl Fn() -> RequestBuilder) -> Result<Answer, Refusal> {
        let refusal = |status: u16, m: String| Refusal {
            status,
            message: format!("{}: {m}", self.label),
        };
        let mut tries = 0;
        loop {
            // The address of an error can hold the key.
            let mut r = make().send().await.map_err(|e| {
                refusal(
                    0,
                    if e.is_timeout() {
                        "the service takes too long to answer".into()
                    } else if e.is_builder() {
                        format!("this request is not valid ({})", e.without_url())
                    } else {
                        "the service cannot be reached".into()
                    },
                )
            })?;
            let status = r.status();
            if (status == 429 || status.is_server_error()) && tries < self.retries {
                let asked = r
                    .headers()
                    .get(reqwest::header::RETRY_AFTER)
                    .and_then(|v| v.to_str().ok()?.trim().parse::<u64>().ok());
                tokio::time::sleep(match asked {
                    Some(s) => Duration::from_secs(s.min(60)),
                    None => POLL * 2u32.pow(tries.min(4)),
                })
                .await;
                tries += 1;
                continue;
            }
            let kind = r
                .headers()
                .get(reqwest::header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .unwrap_or("")
                .to_lowercase();
            let mut data = vec![];
            while let Some(c) = r
                .chunk()
                .await
                .map_err(|_| refusal(0, "the connection was cut".into()))?
            {
                data.extend_from_slice(&c);
                if data.len() > MAX_BYTES {
                    return Err(refusal(0, "the answer is larger than 50 MB".into()));
                }
            }
            if status.is_success() {
                return Ok(Answer { kind, data });
            }
            let why = self.hide(&reason(&data));
            let why = if why.is_empty() {
                String::new()
            } else {
                format!(": {why}")
            };
            return Err(refusal(
                status.as_u16(),
                format!("the service answered {status}{why}"),
            ));
        }
    }

    async fn json(&self, make: impl Fn() -> RequestBuilder) -> Result<Value, Refusal> {
        let a = self.send(make).await?;
        serde_json::from_slice(&a.data).map_err(|_| Refusal {
            status: 0,
            message: format!("{}: the answer of the service is not JSON", self.label),
        })
    }

    async fn read(&self, loader: &str, files: &[crate::SourceFile]) -> Docs {
        match loader {
            "airtable" => work::airtable(self).await,
            "apiLoader" => web::api(self).await,
            "apifyWebsiteContentCrawler" => web::apify(self).await,
            "braveSearchApiLoader" => web::brave(self).await,
            "confluence" => work::confluence(self).await,
            "figma" => work::figma(self).await,
            "fireCrawl" => web::fire_crawl(self).await,
            "gitbook" => web::gitbook(self).await,
            "github" => work::github(self).await,
            "googleDrive" => storage::drive(self).await,
            "googleSheets" => storage::sheets(self).await,
            "jira" => work::jira(self).await,
            "notionDB" => work::notion_database(self).await,
            "notionPage" => work::notion_page(self).await,
            "oxylabs" => web::oxylabs(self).await,
            "S3" => storage::s3_file(self).await,
            "s3Directory" => storage::s3_directory(self).await,
            "searchApi" => web::search_api(self).await,
            "serpApi" => web::serp_api(self).await,
            "spiderDocumentLoaders" => web::spider(self).await,
            _ => storage::unstructured(self, files).await,
        }
    }
}

/// Explanation given by a service that refuses.
fn reason(data: &[u8]) -> String {
    let Ok(v) = serde_json::from_slice::<Value>(data) else {
        // A page made for a browser explains nothing.
        let t = String::from_utf8_lossy(data).trim().to_string();
        return if t.starts_with('<') { String::new() } else { t };
    };
    [
        "/error/message",
        "/error_description",
        "/message",
        "/errorMessages/0",
        "/errors/0/title",
        "/errors/0/message",
        "/error",
        "/err",
        "/detail",
        "/title",
    ]
    .iter()
    .filter_map(|p| v.pointer(p))
    .find_map(|m| m.as_str().filter(|m| !m.is_empty()))
    .unwrap_or("")
    .to_string()
}

pub(crate) async fn read(
    loader: &str,
    config: &Map<String, Value>,
    secret: &Map<String, Value>,
    files: &[crate::SourceFile],
    base: Option<&str>,
) -> Docs {
    Service::new(loader, config, secret, base)?
        .read(loader, files)
        .await
}

/// Files or spreadsheets that the account of the credential can read.
pub async fn choices(
    loader: &str,
    config: &Map<String, Value>,
    secret: &Map<String, Value>,
) -> Result<Vec<Choice>, RagError> {
    storage::choices(&Service::new(loader, config, secret, None)?, loader).await
}

/// Part of the path of an address.
fn part(s: &str) -> String {
    urlencoding::encode(s).into_owned()
}

/// What a reader sees of a value: the name of a person, the label of a choice…
fn shown(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::String(s) => s.trim().to_string(),
        Value::Array(a) => {
            let l: Vec<String> = a.iter().map(shown).filter(|t| !t.is_empty()).collect();
            l.join(", ")
        }
        Value::Object(m) => [
            "name",
            "displayName",
            "filename",
            "title",
            "value",
            "email",
            "url",
        ]
        .iter()
        .find_map(|k| m.get(*k)?.as_str())
        .map_or_else(|| v.to_string(), String::from),
        v => v.to_string(),
    }
}

/// `Name: value` lines, without the empty values.
fn lines<'a>(fields: impl Iterator<Item = (&'a str, String)>) -> String {
    fields
        .filter(|(_, v)| !v.is_empty())
        .map(|(k, v)| format!("{k}: {v}"))
        .collect::<Vec<_>>()
        .join("\n")
}

fn items<'a>(v: &'a Value, path: &str) -> std::slice::Iter<'a, Value> {
    v.pointer(path)
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
}

fn string(v: &Value) -> String {
    v.as_str().unwrap_or("").to_string()
}

#[cfg(test)]
mod tests;
