//! Tools backed by a web service: search engines (Tavily, Brave Search, Serper, SerpApi, SearchApi, Exa,
//! Google Custom Search, SearXNG), WolframAlpha, Arxiv and the Web Scraper; plus the JSON Path Extractor, which needs no service.
//!
//! The key comes from the credential chosen in the tool configuration; the server decrypts it and hands it
//! over here: it never reaches the interface. Each tool answers a compact JSON (or text) cut at
//! `NATIVE_TOOLS_MAX_OUTPUT` characters.

use async_trait::async_trait;
use regex::Regex;
use reqwest::{Client, RequestBuilder};
use serde_json::{Map, Value, json};
use std::sync::LazyLock;
use std::time::Duration;
use vibeflow_node_api::NodeError;
use vibeflow_node_api::runtime::{Tool, ToolCallContext};

/// Service tool nodes: node name, function name given to the model, credential field of the key.
pub const SERVICE_TOOLS: &[(&str, &str, &str)] = &[
    ("tavilyAPI", "tavily_search", "tavilyApiKey"),
    ("braveSearchAPI", "brave_search", "braveApiKey"),
    ("serper", "serper_search", "serperApiKey"),
    ("serpAPI", "serpapi_search", "serpApiKey"),
    ("searchAPI", "searchapi_search", "searchApiKey"),
    ("exaSearch", "exa_search", "exaSearchApiKey"),
    (
        "googleCustomSearch",
        "google_custom_search",
        "googleCustomSearchApiKey",
    ),
    ("searXNG", "searxng_search", ""),
    ("wolframAlpha", "wolfram_alpha", "wolframAlphaAppId"),
    ("arxiv", "arxiv_search", ""),
    ("webScraperTool", "web_scraper_tool", ""),
    ("jsonPathExtractor", "json_path_extractor", ""),
];

fn default_base(node: &str) -> &'static str {
    match node {
        "tavilyAPI" => "https://api.tavily.com",
        "braveSearchAPI" => "https://api.search.brave.com",
        "serper" => "https://google.serper.dev",
        "serpAPI" => "https://serpapi.com",
        "searchAPI" => "https://www.searchapi.io",
        "exaSearch" => "https://api.exa.ai",
        "googleCustomSearch" => "https://www.googleapis.com",
        "searXNG" => "http://localhost:8080",
        "wolframAlpha" => "https://www.wolframalpha.com",
        "arxiv" => "https://export.arxiv.org",
        _ => "",
    }
}

fn default_description(node: &str) -> &'static str {
    match node {
        "tavilyAPI" => {
            "A search engine optimized for comprehensive, accurate, and trusted results. Input should be a search query."
        }
        "exaSearch" => {
            "A wrapper around Exa Search. Input should be an Exa-optimized query. Output is a JSON array of the query results."
        }
        "searXNG" => {
            "A meta search engine. Useful for when you need to answer questions about current events. Input should be a search query."
        }
        "wolframAlpha" => {
            "A wrapper around Wolfram Alpha. Useful for when you need to answer questions about math, science, technology, culture, society and everyday life. Input should be a search query."
        }
        "arxiv" => {
            "Search for academic papers on Arxiv. Input should be a search query; returns the title, authors, date and summary of the best papers."
        }
        "webScraperTool" => {
            "Reads web pages of a site. Input should be a single URL. Returns a JSON array with the address, title, description and text of each page."
        }
        "jsonPathExtractor" => {
            "Extract a value from a JSON document with the configured path. Input is the JSON document."
        }
        _ => {
            "A search engine. Useful for when you need to answer questions about current events. Input should be a search query."
        }
    }
}

/// A tool of [`SERVICE_TOOLS`].
pub struct ServiceTool {
    node: &'static str,
    function: &'static str,
    key_field: &'static str,
    config: Map<String, Value>,
    secret: Map<String, Value>,
    base: String,
    max_output: usize,
}

impl ServiceTool {
    /// `secret`: decrypted data of the credential of the configuration (empty when there is none).
    pub fn new(
        node: &str,
        config: &Map<String, Value>,
        secret: &Map<String, Value>,
        max_output: usize,
    ) -> Option<Self> {
        let &(node, function, key_field) = SERVICE_TOOLS.iter().find(|t| t.0 == node)?;
        let base = if node == "searXNG" {
            text(config, "apiBase")
        } else {
            String::new()
        };
        let base = if base.is_empty() {
            default_base(node).to_string()
        } else {
            base
        };
        Some(Self {
            node,
            function,
            key_field,
            config: config.clone(),
            secret: secret.clone(),
            base: base.trim_end_matches('/').to_string(),
            max_output,
        })
    }

    /// Address of the service (tests point it at a local fake service).
    pub fn with_base(mut self, base: &str) -> Self {
        self.base = base.trim_end_matches('/').to_string();
        self
    }

    fn cfg(&self, k: &str) -> String {
        text(&self.config, k)
    }

    fn num(&self, k: &str, default: i64) -> i64 {
        match self.config.get(k) {
            Some(Value::Number(n)) => n.as_i64().unwrap_or(default),
            Some(Value::String(s)) => s.trim().parse().unwrap_or(default),
            _ => default,
        }
    }

    fn flag(&self, k: &str) -> bool {
        matches!(self.config.get(k), Some(v) if v == true || v == "true")
    }

    fn list(&self, k: &str) -> Vec<String> {
        self.cfg(k)
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect()
    }

    fn key(&self) -> Result<String, NodeError> {
        let k = text(&self.secret, self.key_field);
        if k.is_empty() {
            return Err(NodeError::Message(format!(
                "{}: connect a credential with an API key",
                self.function
            )));
        }
        Ok(k)
    }

    async fn send(&self, req: RequestBuilder, ctx: &ToolCallContext) -> Result<String, NodeError> {
        let res = tokio::select! {
            // Some services take their key in the address: it must not appear in the error.
            r = req.send() => r.map_err(|e| NodeError::Message(format!("{}: request failed: {}", self.function, e.without_url())))?,
            _ = ctx.cancel.cancelled() => return Err(NodeError::Aborted),
        };
        let status = res.status();
        let body = res
            .text()
            .await
            .map_err(|e| NodeError::Message(e.without_url().to_string()))?;
        if !status.is_success() {
            let body: String = body.chars().take(500).collect();
            return Err(NodeError::Message(format!(
                "{}: the service answered HTTP {status}: {body}",
                self.function
            )));
        }
        Ok(body)
    }

    async fn json(&self, req: RequestBuilder, ctx: &ToolCallContext) -> Result<Value, NodeError> {
        let body = self.send(req, ctx).await?;
        serde_json::from_str(&body)
            .map_err(|e| NodeError::Message(format!("{}: unexpected answer: {e}", self.function)))
    }

    fn cut(&self, s: String) -> String {
        if s.chars().count() <= self.max_output {
            return s;
        }
        s.chars().take(self.max_output).collect()
    }

    async fn search(&self, q: &str, ctx: &ToolCallContext) -> Result<String, NodeError> {
        let http = client()?;
        let b = &self.base;
        let out = match self.node {
            "tavilyAPI" => {
                let mut body = json!({
                    "query": q,
                    "topic": or(self.cfg("topic"), "general"),
                    "search_depth": or(self.cfg("searchDepth"), "basic"),
                    "max_results": self.num("maxResults", 5),
                    "include_answer": self.flag("includeAnswer"),
                    "include_raw_content": self.flag("includeRawContent"),
                    "include_images": self.flag("includeImages"),
                    "include_image_descriptions": self.flag("includeImageDescriptions"),
                    "include_domains": self.list("includeDomains"),
                    "exclude_domains": self.list("excludeDomains"),
                });
                if body["search_depth"] == "advanced" {
                    body["chunks_per_source"] = json!(self.num("chunksPerSource", 3));
                }
                if !self.cfg("timeRange").is_empty() {
                    body["time_range"] = json!(self.cfg("timeRange"));
                }
                if body["topic"] == "news" {
                    body["days"] = json!(self.num("days", 7));
                }
                let r = self
                    .json(
                        http.post(format!("{b}/search"))
                            .bearer_auth(self.key()?)
                            .json(&body),
                        ctx,
                    )
                    .await?;
                let results = pick(
                    &r["results"],
                    &["title", "url", "content", "raw_content", "score"],
                );
                let mut o = json!({ "results": results });
                if r["answer"].is_string() {
                    o["answer"] = r["answer"].clone();
                }
                if r["images"].as_array().is_some_and(|a| !a.is_empty()) {
                    o["images"] = r["images"].clone();
                }
                o
            }
            "braveSearchAPI" => {
                let r = self
                    .json(
                        http.get(format!("{b}/res/v1/web/search"))
                            .query(&[("q", q)])
                            .header("Accept", "application/json")
                            .header("X-Subscription-Token", self.key()?),
                        ctx,
                    )
                    .await?;
                json!(pick(&r["web"]["results"], &["title", "url", "description"]))
            }
            "serper" => {
                let r = self
                    .json(
                        http.post(format!("{b}/search"))
                            .header("X-API-KEY", self.key()?)
                            .json(&json!({ "q": q })),
                        ctx,
                    )
                    .await?;
                let mut o = json!({ "organic": pick(&r["organic"], &["title", "link", "snippet", "date"]) });
                for k in ["answerBox", "knowledgeGraph"] {
                    if r[k].is_object() {
                        o[k] = r[k].clone();
                    }
                }
                o
            }
            "serpAPI" | "searchAPI" => {
                let mut req = if self.node == "serpAPI" {
                    http.get(format!("{b}/search")).query(&[
                        ("engine", "google"),
                        ("q", q),
                        ("api_key", &self.key()?),
                    ])
                } else {
                    http.get(format!("{b}/api/v1/search"))
                        .query(&[("engine", "google"), ("q", q)])
                        .bearer_auth(self.key()?)
                };
                req = req.header("Accept", "application/json");
                let r = self.json(req, ctx).await?;
                let mut o = json!({ "organic_results": pick(&r["organic_results"], &["title", "link", "snippet", "date"]) });
                for k in ["answer_box", "knowledge_graph"] {
                    if r[k].is_object() {
                        o[k] = r[k].clone();
                    }
                }
                o
            }
            "exaSearch" => {
                let mut body = json!({
                    "query": q,
                    "numResults": self.num("numResults", 10),
                    "useAutoprompt": self.flag("useAutoprompt"),
                    "contents": { "text": { "maxCharacters": 2000 } },
                });
                for k in [
                    "type",
                    "category",
                    "startCrawlDate",
                    "endCrawlDate",
                    "startPublishedDate",
                    "endPublishedDate",
                ] {
                    if !self.cfg(k).is_empty() {
                        body[k] = json!(self.cfg(k));
                    }
                }
                for k in ["includeDomains", "excludeDomains"] {
                    if !self.list(k).is_empty() {
                        body[k] = json!(self.list(k));
                    }
                }
                let r = self
                    .json(
                        http.post(format!("{b}/search"))
                            .header("x-api-key", self.key()?)
                            .json(&body),
                        ctx,
                    )
                    .await?;
                json!(pick(
                    &r["results"],
                    &["title", "url", "publishedDate", "author", "text"]
                ))
            }
            "googleCustomSearch" => {
                let key = self.key()?;
                let cx = text(&self.secret, "googleCustomSearchApiId");
                if cx.is_empty() {
                    return Err(NodeError::Message(
                        "google_custom_search: the credential has no Programmable Search Engine ID"
                            .into(),
                    ));
                }
                let r = self
                    .json(
                        http.get(format!("{b}/customsearch/v1")).query(&[
                            ("key", key.as_str()),
                            ("cx", &cx),
                            ("q", q),
                        ]),
                        ctx,
                    )
                    .await?;
                json!(pick(&r["items"], &["title", "link", "snippet"]))
            }
            "searXNG" => return self.searxng(q, &http, ctx).await,
            "wolframAlpha" => {
                let req = http
                    .get(format!("{b}/api/v1/llm-api"))
                    .query(&[("appid", self.key()?.as_str()), ("input", q)]);
                return Ok(self.cut(self.send(req, ctx).await?));
            }
            "arxiv" => return self.arxiv(q, &http, ctx).await,
            "webScraperTool" => return self.scrape(q, ctx).await,
            _ => return Err(NodeError::Unsupported(self.node.to_string())),
        };
        Ok(self.cut(out.to_string()))
    }

    async fn searxng(
        &self,
        q: &str,
        http: &Client,
        ctx: &ToolCallContext,
    ) -> Result<String, NodeError> {
        let format = or(self.cfg("format"), "json");
        let mut params: Vec<(&str, String)> =
            vec![("q", q.to_string()), ("format", format.clone())];
        for k in [
            "categories",
            "engines",
            "language",
            "pageno",
            "time_range",
            "safesearch",
        ] {
            let v = match self.config.get(k) {
                Some(Value::Number(n)) => n.to_string(),
                _ => self.cfg(k),
            };
            if !v.is_empty() {
                params.push((k, v));
            }
        }
        let mut req = http.get(format!("{}/search", self.base)).query(&params);
        let headers = match self.config.get("headers") {
            Some(Value::Object(m)) => m.clone(),
            Some(Value::String(s)) if !s.trim().is_empty() => {
                serde_json::from_str(s).map_err(|e| {
                    NodeError::Message(format!("searxng_search: Headers is not a JSON object: {e}"))
                })?
            }
            _ => Map::new(),
        };
        for (k, v) in headers {
            req = req.header(
                k,
                v.as_str()
                    .map(str::to_string)
                    .unwrap_or_else(|| v.to_string()),
            );
        }
        let body = self.send(req, ctx).await?;
        if format != "json" {
            return Ok(self.cut(strip_html(&body)));
        }
        let r: Value = serde_json::from_str(&body)
            .map_err(|e| NodeError::Message(format!("searxng_search: unexpected answer: {e}")))?;
        let mut o = json!({ "results": pick(&r["results"], &["title", "url", "content", "publishedDate"]) });
        if r["answers"].as_array().is_some_and(|a| !a.is_empty()) {
            o["answers"] = r["answers"].clone();
        }
        Ok(self.cut(o.to_string()))
    }

    async fn arxiv(
        &self,
        q: &str,
        http: &Client,
        ctx: &ToolCallContext,
    ) -> Result<String, NodeError> {
        let q: String = q
            .chars()
            .take(self.num("maxQueryLength", 300).max(1) as usize)
            .collect();
        let k = self.num("topKResults", 3).clamp(1, 50);
        let req = http.get(format!("{}/api/query", self.base)).query(&[
            ("search_query", format!("all:{q}")),
            ("start", "0".into()),
            ("max_results", k.to_string()),
        ]);
        let feed = self.send(req, ctx).await?;
        let papers = arxiv_entries(&feed);
        if papers.is_empty() {
            return Ok("No good Arxiv result was found".into());
        }
        let limit = self.num("docContentCharsMax", 10_000).max(1) as usize;
        let full = self.flag("loadFullContent");
        let mut parts = Vec::new();
        for p in papers {
            let mut s = format!(
                "Published: {}\nTitle: {}\nAuthors: {}\nURL: {}\nSummary: {}",
                p.published, p.title, p.authors, p.id, p.summary
            );
            if full {
                match self.pdf_text(&p.pdf, http, ctx).await {
                    Ok(t) => s.push_str(&format!("\nContent:\n{t}")),
                    Err(NodeError::Aborted) => return Err(NodeError::Aborted),
                    Err(e) if self.flag("continueOnFailure") => {
                        s.push_str(&format!("\nContent: not loaded ({e})"))
                    }
                    Err(e) => return Err(e),
                }
            }
            parts.push(s);
        }
        let all = parts.join("\n\n");
        Ok(all.chars().take(limit.min(self.max_output)).collect())
    }

    async fn scrape(&self, url: &str, ctx: &ToolCallContext) -> Result<String, NodeError> {
        let seconds = match self.config.get("timeoutS") {
            Some(Value::Number(n)) => n.as_f64(),
            _ => self.cfg("timeoutS").parse().ok(),
        };
        let seconds = seconds
            .filter(|s| s.is_finite() && *s > 0.0)
            .unwrap_or(60.0);
        // An emptied field means « no page limit »; a field that was never set, the default.
        let pages = match self.config.get("maxPages") {
            Some(Value::String(s)) if s.trim().is_empty() => 0,
            _ => self.num("maxPages", 10).max(0) as usize,
        };
        let read = vibeflow_rag::scrape(
            url,
            self.cfg("scrapeMode") == "sitemap",
            self.num("maxDepth", 1).max(1) as usize,
            pages,
            Duration::from_secs_f64(seconds.min(600.0)),
        );
        let found = tokio::select! {
            r = read => r.map_err(|e| NodeError::Message(format!("{}: {e}", self.function)))?,
            _ = ctx.cancel.cancelled() => return Err(NodeError::Aborted),
        };
        let list: Vec<Value> = found
            .into_iter()
            .map(|p| {
                let mut o = json!({"url": p.url, "title": p.title, "description": p.description, "body_text": p.text});
                if let Some(e) = p.error {
                    o["error"] = json!(e);
                }
                o
            })
            .collect();
        Ok(self.cut(json!(list).to_string()))
    }

    async fn pdf_text(
        &self,
        url: &str,
        http: &Client,
        ctx: &ToolCallContext,
    ) -> Result<String, NodeError> {
        if url.is_empty() {
            return Err(NodeError::Message("the paper has no PDF link".into()));
        }
        let res = tokio::select! {
            r = http.get(url).send() => r.map_err(|e| NodeError::Message(format!("PDF download failed: {e}")))?,
            _ = ctx.cancel.cancelled() => return Err(NodeError::Aborted),
        };
        if !res.status().is_success() {
            return Err(NodeError::Message(format!(
                "PDF download: HTTP {}",
                res.status()
            )));
        }
        let bytes = res
            .bytes()
            .await
            .map_err(|e| NodeError::Message(e.to_string()))?;
        let text = tokio::task::spawn_blocking(move || pdf_extract::extract_text_from_mem(&bytes))
            .await
            .map_err(|e| NodeError::Message(e.to_string()))?
            .map_err(|e| NodeError::Message(format!("PDF not readable: {e}")))?;
        Ok(text.split_whitespace().collect::<Vec<_>>().join(" "))
    }
}

#[async_trait]
impl Tool for ServiceTool {
    fn name(&self) -> String {
        let custom = match self.node {
            "searXNG" => self.cfg("toolName"),
            "arxiv" => self.cfg("arxivName"),
            _ => String::new(),
        };
        let custom: String = custom
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '-' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        if custom.trim_matches('_').is_empty() {
            self.function.to_string()
        } else {
            custom
        }
    }

    fn description(&self) -> String {
        let custom = match self.node {
            "searXNG" => self.cfg("toolDescription"),
            "arxiv" => self.cfg("arxivDescription"),
            "exaSearch" | "webScraperTool" => self.cfg("description"),
            _ => String::new(),
        };
        or(custom, default_description(self.node))
    }

    fn schema(&self) -> Value {
        if self.node == "jsonPathExtractor" {
            return json!({"type": "object", "properties": {
                "json": {"type": "string", "description": "The JSON document (text or object)"}
            }, "required": ["json"]});
        }
        json!({"type": "object", "properties": {
            "input": {"type": "string", "description": if self.node == "webScraperTool" { "The URL of the page" } else { "The search query" }}
        }, "required": ["input"]})
    }

    async fn call(&self, args: Value, ctx: &ToolCallContext) -> Result<String, NodeError> {
        if self.node == "jsonPathExtractor" {
            return self.extract(&args);
        }
        let q = ["input", "query", "q"]
            .iter()
            .find_map(|k| args.get(*k).and_then(Value::as_str))
            .map(str::trim)
            .unwrap_or("");
        if q.is_empty() {
            return Err(NodeError::Message(format!(
                "{}: input is required",
                self.function
            )));
        }
        self.search(q, ctx).await
    }
}

impl ServiceTool {
    fn extract(&self, args: &Value) -> Result<String, NodeError> {
        let soft = self.flag("returnNullOnError");
        let fail = |m: String| {
            if soft {
                Ok("null".to_string())
            } else {
                Err(NodeError::Message(format!("json_path_extractor: {m}")))
            }
        };
        let doc = match args.get("json").or_else(|| args.get("input")) {
            Some(Value::String(s)) => match serde_json::from_str::<Value>(s) {
                Ok(v) => v,
                Err(e) => return fail(format!("the input is not JSON: {e}")),
            },
            Some(v) => v.clone(),
            None => return fail("json is required".into()),
        };
        match json_path(&doc, &self.cfg("path")) {
            Ok(Value::String(s)) => Ok(self.cut(s)),
            Ok(v) => Ok(self.cut(v.to_string())),
            Err(m) => fail(m),
        }
    }
}

/// Reads `a.b[0].c` (also `a.0.c`, `['b']`, a leading `$`) in a JSON value.
pub fn json_path(doc: &Value, path: &str) -> Result<Value, String> {
    let mut cur = doc;
    let p = path.trim().trim_start_matches('$').trim_start_matches('.');
    for step in path_steps(p)? {
        let next = match (&step, cur) {
            (Step::Key(k), Value::Object(m)) => m.get(k),
            (Step::Key(k), Value::Array(a)) => k.parse::<usize>().ok().and_then(|i| a.get(i)),
            (Step::Index(i), Value::Array(a)) => a.get(*i),
            _ => None,
        };
        cur = next.ok_or_else(|| format!("nothing at '{path}'"))?;
    }
    Ok(cur.clone())
}

enum Step {
    Key(String),
    Index(usize),
}

fn path_steps(p: &str) -> Result<Vec<Step>, String> {
    let mut out = Vec::new();
    let mut key = String::new();
    let mut chars = p.chars().peekable();
    let flush = |key: &mut String, out: &mut Vec<Step>| {
        if !key.is_empty() {
            out.push(Step::Key(std::mem::take(key)));
        }
    };
    while let Some(c) = chars.next() {
        match c {
            '.' => flush(&mut key, &mut out),
            '[' => {
                flush(&mut key, &mut out);
                let mut inner = String::new();
                for d in chars.by_ref() {
                    if d == ']' {
                        break;
                    }
                    inner.push(d);
                }
                let inner = inner.trim();
                if let Some(q) = inner
                    .strip_prefix('\'')
                    .and_then(|s| s.strip_suffix('\''))
                    .or_else(|| inner.strip_prefix('"').and_then(|s| s.strip_suffix('"')))
                {
                    out.push(Step::Key(q.to_string()));
                } else {
                    out.push(Step::Index(
                        inner.parse().map_err(|_| format!("bad index [{inner}]"))?,
                    ));
                }
            }
            c => key.push(c),
        }
    }
    flush(&mut key, &mut out);
    Ok(out)
}

struct Paper {
    id: String,
    title: String,
    summary: String,
    published: String,
    authors: String,
    pdf: String,
}

/// Entries of an Atom feed of the Arxiv API.
fn arxiv_entries(feed: &str) -> Vec<Paper> {
    static ENTRY: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?s)<entry>(.*?)</entry>").unwrap());
    static NAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?s)<name>(.*?)</name>").unwrap());
    static PDF: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r#"<link[^>]*title="pdf"[^>]*href="([^"]+)"|<link[^>]*href="([^"]+)"[^>]*title="pdf""#,
        )
        .unwrap()
    });
    let tag = |e: &str, t: &str| -> String {
        let re = Regex::new(&format!(r"(?s)<{t}[^>]*>(.*?)</{t}>")).unwrap();
        re.captures(e)
            .map(|c| {
                unescape(
                    c[1].split_whitespace()
                        .collect::<Vec<_>>()
                        .join(" ")
                        .as_str(),
                )
            })
            .unwrap_or_default()
    };
    ENTRY
        .captures_iter(feed)
        .map(|c| {
            let e = &c[1];
            Paper {
                id: tag(e, "id"),
                title: tag(e, "title"),
                summary: tag(e, "summary"),
                published: tag(e, "published").chars().take(10).collect(),
                authors: NAME
                    .captures_iter(e)
                    .map(|n| unescape(n[1].trim()))
                    .collect::<Vec<_>>()
                    .join(", "),
                pdf: PDF
                    .captures(e)
                    .and_then(|p| p.get(1).or_else(|| p.get(2)))
                    .map(|m| unescape(m.as_str()))
                    .unwrap_or_default(),
            }
        })
        .collect()
}

fn unescape(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

fn strip_html(html: &str) -> String {
    static SCRIPT: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?is)<(script|style)[^>]*>.*?</(script|style)>").unwrap());
    static TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?s)<[^>]+>").unwrap());
    let t = SCRIPT.replace_all(html, " ");
    let t = TAG.replace_all(&t, " ");
    unescape(&t)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Keeps some fields of each object of a list.
pub(crate) fn pick(list: &Value, keys: &[&str]) -> Vec<Value> {
    list.as_array()
        .map(|a| {
            a.iter()
                .map(|x| {
                    let mut o = Map::new();
                    for k in keys {
                        if let Some(v) = x.get(*k).filter(|v| !v.is_null()) {
                            o.insert((*k).to_string(), v.clone());
                        }
                    }
                    Value::Object(o)
                })
                .collect()
        })
        .unwrap_or_default()
}

fn text(m: &Map<String, Value>, k: &str) -> String {
    m.get(k)
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string()
}

fn or(s: String, default: &str) -> String {
    if s.is_empty() { default.to_string() } else { s }
}

fn client() -> Result<Client, NodeError> {
    Client::builder()
        .timeout(Duration::from_secs(60))
        .user_agent(concat!("VibeFlow/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| NodeError::Message(e.to_string()))
}
