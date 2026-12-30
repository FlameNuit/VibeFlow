//! Ingestion of the document stores (`FONCTIONNALITES/11_DOCUMENT_STORES.md` §7.2): a loader
//! reads a source, a splitter cuts its text into chunks.

mod browser;
mod clean;
mod code;
mod epub;
mod formats;
mod fusion;
mod html;
pub mod keyword;
mod office;
pub mod preview;
mod render;
mod segment;
mod services;
mod splitter;

pub use clean::clean;
pub use fusion::{Context, Passage, RRF_K, context, normalize, rrf, sort, tokens};
pub use office::TABLE;
pub use render::{ALL_PAGES, IMAGES};
pub use segment::{Segment, Source, divide, segment_path, source_id, sources};
pub use services::{Choice, choices, jira_text};
pub use splitter::split;

use serde_json::{Map, Value, json};
use std::collections::{HashSet, VecDeque};
use std::path::Path;
use std::time::Duration;
use vibeflow_node_api::Document;

/// Largest page or file read by a loader.
const MAX_BYTES: usize = 50 * 1024 * 1024;
const MAX_PAGES: usize = 1000;
/// Asks for the bookmarks of the PDF files, then holds those of a page: `[[level, title]]`.
const OUTLINE: &str = "__outline";

#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct RagError(String);

fn fail<T>(m: impl Into<String>) -> Result<T, RagError> {
    Err(RagError(m.into()))
}

/// File sent by the user.
#[derive(Debug, Clone)]
pub struct SourceFile {
    pub name: String,
    pub data: Vec<u8>,
}

fn text(c: &Map<String, Value>, k: &str) -> String {
    match c.get(k) {
        Some(Value::String(s)) => s.trim().to_string(),
        None | Some(Value::Null) => String::new(),
        Some(v) => v.to_string(),
    }
}

fn flag(c: &Map<String, Value>, k: &str) -> bool {
    c.get(k).is_some_and(|v| v == true || v == "true")
}

fn number(c: &Map<String, Value>, k: &str) -> Option<usize> {
    text(c, k).parse().ok()
}

/// Field of the configuration that holds the files of a loader.
pub fn file_field(loader: &str) -> Option<&'static str> {
    Some(match loader {
        "fileLoader" => "file",
        "textFile" => "txtFile",
        "pdfFile" => "pdfFile",
        "docxFile" | "microsoftWord" => "docxFile",
        "epubFile" => "epubFile",
        "unstructuredFileLoader" => "fileObject",
        "microsoftExcel" => "excelFile",
        "microsoftPowerpoint" => "powerpointFile",
        "csvFile" => "csvFile",
        "jsonFile" => "jsonFile",
        "jsonlinesFile" => "jsonlinesFile",
        _ => return None,
    })
}

/// What the user sees in the column « Source », the files excepted.
pub fn source_of(loader: &str, config: &Map<String, Value>) -> String {
    match loader {
        "cheerioWebScraper" | PLAYWRIGHT | PUPPETEER | "spiderDocumentLoaders" => {
            text(config, "url")
        }
        "folderFiles" => text(config, "folderPath"),
        "notionFolder" => text(config, "notionFolder"),
        "apifyWebsiteContentCrawler" => text(config, "urls"),
        // The parameters of an address can hold a key.
        "apiLoader" => text(config, "url")
            .split('?')
            .next()
            .unwrap_or("")
            .to_string(),
        "fireCrawl" if text(config, "crawlerType") == "search" => text(config, "searchQuery"),
        "fireCrawl" => text(config, "url"),
        "gitbook" => text(config, "webPath"),
        "github" => text(config, "repoLink"),
        "braveSearchApiLoader" | "searchApi" | "serpApi" | "oxylabs" => text(config, "query"),
        "airtable" => format!("{}/{}", text(config, "baseId"), text(config, "tableId")),
        "confluence" => text(config, "spaceKey"),
        "jira" => text(config, "projectKey"),
        "figma" => text(config, "fileKey"),
        "notionDB" => text(config, "databaseId"),
        "notionPage" => text(config, "pageId"),
        "S3" => format!(
            "s3://{}/{}",
            text(config, "bucketName"),
            text(config, "keyName")
        ),
        "s3Directory" => format!(
            "s3://{}/{}",
            text(config, "bucketName"),
            text(config, "prefix")
        ),
        _ => String::new(),
    }
}

/// Documents of a source, before the splitter. `secret`: decrypted credential of the loader, empty
/// when it needs none.
pub async fn load(
    loader: &str,
    config: &Map<String, Value>,
    secret: &Map<String, Value>,
    files: Vec<SourceFile>,
) -> Result<Vec<Document>, RagError> {
    let mut docs = read(loader, config, secret, files).await?;
    let extra = extra_metadata(config)?;
    let omit = text(config, "omitMetadataKeys");
    for d in &mut docs {
        if omit == "*" {
            d.metadata.clear();
        }
        for k in omit.split(',').map(str::trim) {
            d.metadata.remove(k);
        }
        d.metadata.extend(extra.clone());
    }
    Ok(docs)
}

/// Documents with the metadata of the loader only.
async fn read(
    loader: &str,
    config: &Map<String, Value>,
    secret: &Map<String, Value>,
    files: Vec<SourceFile>,
) -> Result<Vec<Document>, RagError> {
    let mut docs = match loader {
        "plainText" => vec![document(text(config, "text"), [])],
        "cheerioWebScraper" => crawl(config, "selector", None).await?,
        PLAYWRIGHT | PUPPETEER => {
            let b = browser::Browser::open().await?;
            crawl(config, "cssSelector", Some(&b)).await?
        }
        "folderFiles" => {
            let c = config.clone();
            blocking(move || formats::folder(&c)).await?
        }
        "notionFolder" => {
            let c = config.clone();
            blocking(move || formats::notion(&c)).await?
        }
        FUNCTION => made_by_function(&files)?,
        name if services::is_service(name) => {
            services::read(name, config, secret, &files, None).await?
        }
        name => {
            if file_field(name).is_none() {
                return fail(format!("Unknown document loader {name}"));
            }
            if files.is_empty() {
                return fail("No file to load");
            }
            let (c, name) = (config.clone(), name.to_string());
            blocking(move || {
                let mut out = vec![];
                for f in &files {
                    out.extend(formats::read(formats::kind(&name, &f.name)?, f, &c)?);
                }
                Ok(out)
            })
            .await?
        }
    };
    // An empty page can still start a chapter, or be a picture.
    let kept = |d: &Document| !d.page_content.trim().is_empty() || d.metadata.contains_key(IMAGES);
    docs.retain(|d| kept(d) || d.metadata.contains_key(OUTLINE));
    if !docs.iter().any(kept) {
        return fail("No text was found in the source");
    }
    Ok(docs)
}

/// Two names of the original program for the same loader: the pages are opened in a browser.
const PLAYWRIGHT: &str = "playwrightWebScraper";
const PUPPETEER: &str = "puppeteerWebScraper";

/// Loader written in JavaScript by the user. The server runs it and gives its result, as JSON, in
/// the place of the files.
pub const FUNCTION: &str = "customDocumentLoader";

fn made_by_function(files: &[SourceFile]) -> Result<Vec<Document>, RagError> {
    let wrong = || {
        RagError("The function must return a text, or an array of { pageContent, metadata }".into())
    };
    let v = files
        .first()
        .and_then(|f| serde_json::from_slice::<Value>(&f.data).ok())
        .ok_or_else(wrong)?;
    let list = match v {
        Value::String(t) => return Ok(vec![document(t, [])]),
        Value::Array(a) => a,
        _ => return Err(wrong()),
    };
    list.into_iter()
        .map(|d| {
            let text = d["pageContent"].as_str().ok_or_else(wrong)?.to_string();
            let mut out = document(text, []);
            match &d["metadata"] {
                Value::Object(m) => out.metadata = m.clone(),
                Value::Null => {}
                _ => return Err(wrong()),
            }
            Ok(out)
        })
        .collect()
}

/// A file that makes its parser panic gives an error, not a stopped server.
async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, RagError> + Send + 'static,
) -> Result<T, RagError> {
    tokio::task::spawn_blocking(f)
        .await
        .unwrap_or_else(|_| fail("This file is damaged or uses an unsupported format"))
}

fn extra_metadata(config: &Map<String, Value>) -> Result<Map<String, Value>, RagError> {
    match config.get("metadata") {
        Some(Value::Object(m)) => Ok(m.clone()),
        Some(Value::String(t)) if !t.trim().is_empty() => serde_json::from_str(t)
            .map_err(|_| RagError("Additional Metadata must be a JSON object".into())),
        _ => Ok(Map::new()),
    }
}

fn document<const N: usize>(text: String, meta: [(&str, Value); N]) -> Document {
    Document {
        page_content: text,
        metadata: meta.into_iter().map(|(k, v)| (k.to_string(), v)).collect(),
    }
}

// ------------------------------------------------------------------ web pages

async fn fetch(client: &reqwest::Client, url: &reqwest::Url) -> Result<String, RagError> {
    Ok(fetch_page(client, url).await?.0)
}

/// Text of the answer, and its address after the redirections.
async fn fetch_page(
    client: &reqwest::Client,
    url: &reqwest::Url,
) -> Result<(String, reqwest::Url), RagError> {
    let bad = |e: &str| RagError(format!("{url}: {e}"));
    let mut r = client
        .get(url.clone())
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|e| match e.status() {
            Some(s) => bad(&format!("the site answered {s}")),
            None => bad("the site cannot be reached"),
        })?;
    let kind = r
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("text/html")
        .to_lowercase();
    if !["text", "html", "xml"].iter().any(|k| kind.contains(k)) {
        return Err(bad(&format!("{kind} is not a web page")));
    }
    let last = r.url().clone();
    let mut data = vec![];
    while let Some(c) = r.chunk().await.map_err(|_| bad("the connection was cut"))? {
        data.extend_from_slice(&c);
        if data.len() > MAX_BYTES {
            return Err(bad("the page is too large"));
        }
    }
    Ok((String::from_utf8_lossy(&data).into_owned(), last))
}

/// A page read by the « Web Scraper Tool » of an agent.
#[derive(Debug, Default)]
pub struct Scraped {
    pub url: String,
    pub title: String,
    pub description: String,
    pub text: String,
    pub error: Option<String>,
}

/// Text of an HTML document that is not a page of the web, such as an email.
pub fn html_text(html: &str) -> String {
    html::plain(html).map(|p| p.text).unwrap_or_default()
}

/// Reads one page, with the addresses of its links.
pub async fn read_page(url: &str, timeout: Duration) -> Result<Scraped, RagError> {
    let (url, client) = visitor(url, timeout)?;
    let (page, url) = fetch_page(&client, &url).await?;
    let p = html::page_with_links(&page, &url)?;
    Ok(Scraped {
        url: url.to_string(),
        title: p.title,
        description: p.description,
        text: p.text,
        error: None,
    })
}

fn visitor(url: &str, timeout: Duration) -> Result<(reqwest::Url, reqwest::Client), RagError> {
    let start = reqwest::Url::parse(url.trim())
        .ok()
        .filter(|u| matches!(u.scheme(), "http" | "https"))
        .ok_or_else(|| RagError(format!("Invalid URL: {url}")))?;
    let client = reqwest::Client::builder()
        .timeout(timeout)
        .user_agent("Mozilla/5.0 (compatible; VibeFlow)")
        .build()
        .map_err(|e| RagError(e.to_string()))?;
    Ok((start, client))
}

/// Reads a page, then the pages of the same site: those of its sitemap, or the links followed up to
/// `depth` levels (1 = the first page only). A site without a sitemap is read by its links.
/// `pages`: 0 = no limit other than 1000 pages.
pub async fn scrape(
    url: &str,
    sitemap: bool,
    depth: usize,
    pages: usize,
    timeout: Duration,
) -> Result<Vec<Scraped>, RagError> {
    let (start, client) = visitor(url, timeout)?;
    let limit = if pages == 0 {
        MAX_PAGES
    } else {
        pages.min(MAX_PAGES)
    };
    let mut todo = VecDeque::new();
    if sitemap {
        let map = start
            .join("/sitemap.xml")
            .map_err(|e| RagError(e.to_string()))?;
        if let Ok(xml) = fetch(&client, &map).await {
            todo.extend(
                html::sitemap(&xml)
                    .iter()
                    .filter_map(|u| reqwest::Url::parse(u).ok())
                    .filter(|u| u.origin() == start.origin())
                    // The links of these pages are not followed.
                    .map(|u| (u, depth)),
            );
        }
    }
    if todo.is_empty() {
        todo.push_back((start.clone(), 1));
    }
    let (mut seen, mut out) = (HashSet::new(), vec![]);
    while let Some((u, level)) = todo.pop_front() {
        if out.len() >= limit {
            break;
        }
        if !seen.insert(u.to_string()) {
            continue;
        }
        let page = match fetch(&client, &u).await {
            Ok(h) => html::page(&h, "", &u),
            Err(e) => Err(e),
        };
        out.push(match page {
            Ok(p) => {
                if level < depth {
                    let same = p.links.into_iter().filter(|l| l.origin() == start.origin());
                    todo.extend(same.map(|l| (l, level + 1)));
                }
                Scraped {
                    url: u.to_string(),
                    title: p.title,
                    description: p.description,
                    text: p.text,
                    error: None,
                }
            }
            Err(e) => Scraped {
                url: u.to_string(),
                error: Some(e.to_string()),
                ..Scraped::default()
            },
        });
    }
    Ok(out)
}

/// Site that a web loader reads.
struct Site {
    start: reqwest::Url,
    client: reqwest::Client,
    method: String,
    limit: usize,
}

impl Site {
    fn new(config: &Map<String, Value>) -> Result<Self, RagError> {
        let url = text(config, "url");
        let start = reqwest::Url::parse(&url)
            .ok()
            .filter(|u| matches!(u.scheme(), "http" | "https"))
            .ok_or_else(|| RagError(format!("Invalid URL: {url}")))?;
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(30))
            .user_agent("Mozilla/5.0 (compatible; VibeFlow)")
            .build()
            .map_err(|e| RagError(e.to_string()))?;
        Ok(Self {
            start,
            client,
            method: text(config, "relativeLinksMethod"),
            limit: match number(config, "limit") {
                // 0 = all the links
                Some(0) => MAX_PAGES,
                n => n.unwrap_or(10).min(MAX_PAGES),
            },
        })
    }

    /// First pages to read: those of the map of the site, or the address itself.
    async fn first(&self) -> Result<VecDeque<reqwest::Url>, RagError> {
        let start = &self.start;
        if self.method != "scrapeXMLSitemap" {
            return Ok(VecDeque::from([start.clone()]));
        }
        let map = if start.path().ends_with(".xml") {
            start.clone()
        } else {
            start
                .join("/sitemap.xml")
                .map_err(|e| RagError(e.to_string()))?
        };
        Ok(html::sitemap(&fetch(&self.client, &map).await?)
            .iter()
            .filter_map(|u| reqwest::Url::parse(u).ok())
            .filter(|u| u.origin() == start.origin())
            .collect())
    }
}

/// Addresses that a web loader would read, without their content.
pub async fn links(url: &str, method: &str, limit: usize) -> Result<Vec<String>, RagError> {
    let config = json!({"url": url, "relativeLinksMethod": method, "limit": limit});
    let config = config.as_object().cloned().unwrap_or_default();
    if method == "scrapeXMLSitemap" {
        let site = Site::new(&config)?;
        let (mut out, limit) = (vec![], site.limit);
        for u in site.first().await? {
            let u = u.to_string();
            if out.len() < limit && !out.contains(&u) {
                out.push(u);
            }
        }
        return Ok(out);
    }
    let pages = crawl(&config, "selector", None).await?;
    let source = |d: &Document| d.metadata["source"].as_str().map(str::to_string);
    Ok(pages.iter().filter_map(source).collect())
}

/// `selector`: field of the configuration that chooses the elements to keep. `browser`: opens the
/// pages, to run their scripts.
async fn crawl(
    config: &Map<String, Value>,
    selector: &str,
    browser: Option<&browser::Browser>,
) -> Result<Vec<Document>, RagError> {
    let site = Site::new(config)?;
    let selector = text(config, selector);
    let ready = browser::Ready {
        event: text(config, "waitUntilGoToOption"),
        selector: text(config, "waitForSelector"),
    };
    let mut todo = site.first().await?;
    let Site {
        start,
        client,
        method,
        limit,
    } = site;
    let (mut seen, mut docs, mut error) = (HashSet::new(), vec![], None);
    while let Some(u) = todo.pop_front() {
        if seen.len() >= limit {
            break;
        }
        if !seen.insert(u.to_string()) {
            continue;
        }
        let page = match browser {
            Some(b) => b.page(&u, &ready).await,
            None => fetch(&client, &u).await,
        };
        match page {
            Ok(h) => {
                let p = html::page(&h, &selector, &u)?;
                if method == "webCrawl" {
                    todo.extend(p.links.into_iter().filter(|l| l.origin() == start.origin()));
                }
                docs.push(document(
                    p.text,
                    [("source", json!(u.as_str())), ("title", json!(p.title))],
                ));
            }
            Err(e) => {
                error.get_or_insert(e);
            }
        }
    }
    match error {
        // One unreachable page among others is not an error of the source.
        Some(e) if docs.is_empty() => Err(e),
        _ => Ok(docs),
    }
}

fn read_path(p: &Path) -> Result<SourceFile, RagError> {
    let name = p
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let size = p.metadata().map(|m| m.len()).unwrap_or(0);
    if size > MAX_BYTES as u64 {
        return fail(format!("{name} is larger than 50 MB"));
    }
    let data = std::fs::read(p).map_err(|e| RagError(format!("{name}: {e}")))?;
    Ok(SourceFile { name, data })
}

#[cfg(test)]
mod tests;
