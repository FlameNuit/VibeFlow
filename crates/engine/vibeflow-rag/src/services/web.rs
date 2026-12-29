//! Web pages and search results read through a service, and any JSON API.

use super::{Docs, MAX_WAIT, POLL, Service, items, shown, string};
use crate::{MAX_PAGES, RagError, document, fail, html, number};
use serde_json::{Map, Value, json};
use std::collections::{HashSet, VecDeque};
use std::time::Instant;
use vibeflow_node_api::Document;

fn pretty(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        v => serde_json::to_string_pretty(v).unwrap_or_default(),
    }
}

/// Address without its parameters, which may hold a key.
fn bare(u: &reqwest::Url) -> String {
    let mut u = u.clone();
    u.set_query(None);
    u.set_fragment(None);
    let _ = u.set_username("");
    let _ = u.set_password(None);
    u.to_string()
}

pub async fn api(s: &Service<'_>) -> Docs {
    let url = s.url(&s.need("url", "the URL")?)?;
    let client = match s.cfg("caFile") {
        pem if pem.is_empty() => s.client.clone(),
        pem => {
            let wrong = || RagError("API Loader: the SSL certificate is not valid PEM".into());
            let l = reqwest::Certificate::from_pem_bundle(pem.as_bytes()).map_err(|_| wrong())?;
            // A text without any certificate gives an empty list, not an error.
            if l.is_empty() {
                return Err(wrong());
            }
            l.into_iter()
                .fold(super::builder(), |b, c| b.add_root_certificate(c))
                .build()
                .map_err(|_| wrong())?
        }
    };
    let post = s.cfg("method") == "POST";
    let headers = s.object("headers", "Headers")?;
    let body = match s.config.get("body") {
        Some(Value::String(t)) if t.trim().is_empty() => Value::Null,
        Some(Value::String(t)) => serde_json::from_str(t)
            .map_err(|_| RagError("API Loader: Body must be valid JSON".into()))?,
        Some(v) => v.clone(),
        None => Value::Null,
    };
    let a = s
        .send(|| {
            let mut r = if post {
                client.post(url.clone())
            } else {
                client.get(url.clone())
            };
            if post && !body.is_null() {
                r = r.json(&body);
            }
            for (k, v) in &headers {
                r = r.header(k.as_str(), shown(v));
            }
            r
        })
        .await?;
    let source = json!(bare(&url));
    if a.kind.contains("html") {
        let p = html::page(&a.text(), "", &url)?;
        return Ok(vec![document(
            p.text,
            [("source", source), ("title", json!(p.title))],
        )]);
    }
    if a.data.contains(&0) {
        return fail("API Loader: the answer is not a text");
    }
    let t = match serde_json::from_slice::<Value>(&a.data) {
        Ok(v) => pretty(&v),
        Err(_) => a.text(),
    };
    Ok(vec![document(t, [("source", source)])])
}

// ------------------------------------------------------------------ search engines

/// One document per result, whatever the names the service gives to the fields.
fn results<'a>(list: impl Iterator<Item = &'a Value>, engine: &str) -> Vec<Document> {
    list.filter_map(|r| {
        let link = ["link", "url"].iter().find_map(|k| r[*k].as_str())?;
        let title = shown(&r["title"]);
        let mut t = title.clone();
        for k in ["snippet", "description"] {
            if let Some(x) = r[k].as_str() {
                // Brave marks the words found with tags.
                t.push_str(&format!("\n\n{}", html::plain(x).ok()?.text));
            }
        }
        for x in items(r, "/extra_snippets") {
            t.push_str(&format!("\n\n{}", html::plain(x.as_str()?).ok()?.text));
        }
        Some(document(
            t,
            [
                ("source", json!(link)),
                ("title", json!(title)),
                ("engine", json!(engine)),
            ],
        ))
    })
    .collect()
}

pub async fn brave(s: &Service<'_>) -> Docs {
    let (key, query) = (s.key("braveApiKey")?, s.need("query", "the query")?);
    let url = format!(
        "{}/res/v1/web/search",
        s.address("", "https://api.search.brave.com")?
    );
    let v = s
        .json(|| {
            s.client
                .get(&url)
                .query(&[("q", query.as_str()), ("count", "20")])
                .header("accept", "application/json")
                .header("x-subscription-token", &key)
        })
        .await?;
    Ok(results(items(&v, "/web/results"), "brave"))
}

/// Direct answer and description of the subject, when the engine gives them.
fn answers(v: &Value, query: &str) -> Vec<Document> {
    let mut out = vec![];
    let mut add = |t: String, kind: &str| {
        if !t.trim().is_empty() {
            let meta = [("source", json!(query)), ("type", json!(kind))];
            out.push(document(t, meta));
        }
    };
    let first = |v: &Value, keys: &[&str]| {
        let l: Vec<String> = keys
            .iter()
            .map(|k| shown(&v[*k]))
            .filter(|t| !t.is_empty())
            .collect();
        l.join("\n")
    };
    let a = &v["answer_box"];
    add(
        first(a, &["title", "answer", "snippet", "result"]),
        "answer",
    );
    let k = &v["knowledge_graph"];
    add(first(k, &["title", "type", "description"]), "knowledge");
    out
}

async fn google_like(
    s: &Service<'_>,
    path: &str,
    base: &str,
    key: String,
    params: Map<String, Value>,
) -> Docs {
    let url = format!("{}{path}", s.address("", base)?);
    let mut q: Vec<(String, String)> = params.iter().map(|(k, v)| (k.clone(), shown(v))).collect();
    if !params.contains_key("engine") {
        q.push(("engine".into(), "google".into()));
    }
    q.push(("api_key".into(), key));
    let v = s.json(|| s.client.get(&url).query(&q)).await?;
    // These two services answer 200 with an error.
    if let Some(e) = v["error"].as_str()
        && v["organic_results"].is_null()
    {
        return fail(format!("{}: {}", s.label, s.hide(e)));
    }
    let mut out = answers(&v, &params.get("q").map(shown).unwrap_or_default());
    out.extend(results(items(&v, "/organic_results"), "google"));
    Ok(out)
}

pub async fn serp_api(s: &Service<'_>) -> Docs {
    let q = s.need("query", "the query")?;
    let params = Map::from_iter([("q".to_string(), json!(q))]);
    let key = s.key("serpApiKey")?;
    google_like(s, "/search.json", "https://serpapi.com", key, params).await
}

pub async fn search_api(s: &Service<'_>) -> Docs {
    let mut params = s.object("customParameters", "Custom Parameters")?;
    // The key only comes from the credential.
    params.remove("api_key");
    let q = s.cfg("query");
    if !q.is_empty() {
        params.insert("q".into(), json!(q));
    }
    if params.is_empty() {
        return fail("SearchApi: a query or custom parameters are required");
    }
    let (key, base) = (s.key("searchApiKey")?, "https://www.searchapi.io");
    google_like(s, "/api/v1/search", base, key, params).await
}

// ------------------------------------------------------------------ crawlers

fn page(text: String, url: &str, title: &str) -> Document {
    document(text, [("source", json!(url)), ("title", json!(title))])
}

/// Page given by FireCrawl.
fn crawled(d: &Value, asked: &str) -> Document {
    let m = &d["metadata"];
    let first = |l: &[&Value]| {
        l.iter()
            .map(|v| shown(v))
            .find(|v| !v.is_empty())
            .unwrap_or_default()
    };
    let url = first(&[&m["sourceURL"], &m["url"], &d["url"], &json!(asked)]);
    let mut p = page(
        first(&[&d["markdown"], &d["description"]]),
        &url,
        &first(&[&m["title"], &d["title"]]),
    );
    for k in ["description", "language"] {
        let v = shown(&m[k]);
        if !v.is_empty() {
            p.metadata.insert(k.into(), json!(v));
        }
    }
    p
}

pub async fn fire_crawl(s: &Service<'_>) -> Docs {
    let key = s.key("firecrawlApiToken")?;
    let base = s.address(
        &crate::text(s.secret, "firecrawlApiUrl"),
        "https://api.firecrawl.dev",
    )?;
    let post = async |path: &str, body: Value| -> Result<Value, RagError> {
        let url = format!("{base}/v2/{path}");
        let v = s
            .json(|| s.client.post(&url).bearer_auth(&key).json(&body))
            .await?;
        if v["success"] == false {
            return fail(format!("FireCrawl: {}", s.hide(&shown(&v["error"]))));
        }
        Ok(v)
    };
    match s.cfg("crawlerType").as_str() {
        "search" => {
            let mut b = json!({"query": s.need("searchQuery", "the query")?, "limit": number(s.config, "searchLimit").unwrap_or(5).clamp(1, 100), "scrapeOptions": {"formats": ["markdown"]}});
            let country = s.cfg("searchCountry");
            if !country.is_empty() {
                b["country"] = json!(country.to_uppercase());
            }
            if let Some(t) = number(s.config, "searchTimeout").filter(|t| *t > 0) {
                b["timeout"] = json!(t);
            }
            let v = post("search", b).await?;
            // An older server of the user gives the list itself.
            let list = if v["data"].is_array() {
                "/data"
            } else {
                "/data/web"
            };
            Ok(items(&v, list).map(|d| crawled(d, "")).collect())
        }
        "scrape" => {
            let mut out = vec![];
            for url in s.urls("url")? {
                let mut b = json!({"url": url, "formats": ["markdown"]});
                for k in ["includeTags", "excludeTags"] {
                    let l = s.list(k);
                    if !l.is_empty() {
                        b[k] = json!(l);
                    }
                }
                if s.config.contains_key("onlyMainContent") {
                    b["onlyMainContent"] = json!(s.on("onlyMainContent"));
                }
                out.push(crawled(&post("scrape", b).await?["data"], &url));
            }
            Ok(out)
        }
        // The `extract` address of the service was closed in December 2026.
        "extract" => {
            let schema = s.object("extractSchema", "Schema")?;
            let prompt = s.cfg("extractPrompt");
            let mut format = json!({"type": "json"});
            if !schema.is_empty() {
                format["schema"] = json!(schema);
            }
            if !prompt.is_empty() {
                format["prompt"] = json!(prompt);
            }
            if schema.is_empty() && prompt.is_empty() {
                return fail("FireCrawl: a schema or a prompt is required to extract data");
            }
            let mut out = vec![];
            for url in s.urls("url")? {
                let v = post("scrape", json!({"url": url, "formats": [format]})).await?;
                let mut d = crawled(&v["data"], &url);
                d.page_content = pretty(&v["data"]["json"]);
                out.push(d);
            }
            Ok(out)
        }
        _ => {
            let mut b = json!({"url": s.urls("url")?[0], "limit": number(s.config, "limit").filter(|n| *n > 0).unwrap_or(MAX_PAGES).min(super::MAX_ITEMS), "scrapeOptions": {"formats": ["markdown"]}});
            for k in ["includePaths", "excludePaths"] {
                let l = s.list(k);
                if !l.is_empty() {
                    b[k] = json!(l);
                }
            }
            let id = string(&post("crawl", b).await?["id"]);
            if id.is_empty() {
                return fail("FireCrawl: the service gave no number for the crawl");
            }
            let start = Instant::now();
            let mut url = format!("{base}/v2/crawl/{}", super::part(&id));
            let get = async |u: &str| s.json(|| s.client.get(u).bearer_auth(&key)).await;
            let mut v = loop {
                let v = get(&url).await?;
                match v["status"].as_str().unwrap_or("") {
                    "completed" => break v,
                    "failed" | "cancelled" => {
                        return fail(format!(
                            "FireCrawl: the crawl has failed. {}",
                            s.hide(&shown(&v["error"]))
                        ));
                    }
                    _ if start.elapsed() > MAX_WAIT => {
                        return fail("FireCrawl: the crawl takes more than 30 minutes");
                    }
                    _ => tokio::time::sleep(POLL).await,
                }
            };
            let mut out = vec![];
            loop {
                out.extend(items(&v, "/data").map(|d| crawled(d, "")));
                let next = v["next"].as_str().and_then(|n| reqwest::Url::parse(n).ok());
                let Some(next) = next.filter(|_| out.len() < super::MAX_ITEMS) else {
                    return Ok(out);
                };
                // The key is only sent to the server chosen by the user.
                let more = next.query().unwrap_or("");
                let again = format!("{base}/v2/crawl/{}?{more}", super::part(&id));
                if again == url {
                    return Ok(out);
                }
                url = again;
                v = get(&url).await?;
            }
        }
    }
}

pub async fn spider(s: &Service<'_>) -> Docs {
    let key = s.key("spiderApiKey")?;
    let crawl = s.cfg("mode") == "crawl";
    let url = s.urls("url")?[0].clone();
    let mut body = json!({"url": url, "return_format": "markdown"});
    if crawl {
        // 0 would crawl, and bill, the whole site.
        body["limit"] = json!(number(s.config, "limit").filter(|n| *n > 0).unwrap_or(25));
    }
    if let Some(b) = body.as_object_mut() {
        b.extend(s.object("params", "Additional Parameters")?);
    }
    let to = format!(
        "{}/{}",
        s.address("", "https://api.spider.cloud")?,
        if crawl { "crawl" } else { "scrape" }
    );
    let slow = MAX_WAIT;
    let v = s
        .json(|| {
            s.client
                .post(&to)
                .timeout(slow)
                .bearer_auth(&key)
                .json(&body)
        })
        .await?;
    let list = match &v {
        Value::Array(a) => a.as_slice(),
        o => std::slice::from_ref(o),
    };
    let mut error = String::new();
    let mut out = vec![];
    for p in list {
        let t = pretty(&p["content"]);
        if t.trim().is_empty() {
            error = shown(&p["error"]);
            continue;
        }
        let at = p["url"].as_str().unwrap_or(&url);
        out.push(page(t, at, &shown(&p["metadata"]["title"])));
    }
    if out.is_empty() && !error.is_empty() {
        return fail(format!("Spider: {}", s.hide(&error)));
    }
    Ok(out)
}

pub async fn apify(s: &Service<'_>) -> Docs {
    let key = s.key("apifyApiToken")?;
    let base = s.address("", "https://api.apify.com")?;
    let urls: Vec<Value> = s.urls("urls")?.iter().map(|u| json!({"url": u})).collect();
    let kind = match s.cfg("crawlerType") {
        k if k.is_empty() => "playwright:firefox".into(),
        k => k,
    };
    let mut input = json!({"startUrls": urls, "crawlerType": kind, "maxCrawlDepth": number(s.config, "maxCrawlDepth").unwrap_or(1), "maxCrawlPages": number(s.config, "maxCrawlPages").unwrap_or(3)});
    if let Some(i) = input.as_object_mut() {
        i.extend(s.object("additionalInput", "Additional input")?);
    }
    let start = Instant::now();
    let to = format!("{base}/v2/acts/apify~website-content-crawler/runs");
    // Sent once: a second request would start, and bill, a second crawl.
    let once = Service {
        retries: 0,
        client: s.client.clone(),
        ..*s
    };
    let mut v = once
        .json(|| s.client.post(&to).bearer_auth(&key).json(&input))
        .await?;
    let run = string(&v["data"]["id"]);
    loop {
        match v["data"]["status"].as_str().unwrap_or("") {
            "SUCCEEDED" => break,
            "READY" | "RUNNING" if start.elapsed() < MAX_WAIT => tokio::time::sleep(POLL).await,
            "READY" | "RUNNING" => return fail("Apify: the crawl takes more than 30 minutes"),
            state => return fail(format!("Apify: the crawl has ended with the state {state}")),
        }
        let to = format!("{base}/v2/actor-runs/{}", super::part(&run));
        v = s.json(|| s.client.get(&to).bearer_auth(&key)).await?;
    }
    let set = super::part(&string(&v["data"]["defaultDatasetId"]));
    let to = format!("{base}/v2/datasets/{set}/items");
    let mut out = vec![];
    loop {
        let q = [
            ("format", "json".to_string()),
            ("clean", "true".into()),
            ("limit", "500".into()),
            ("offset", out.len().to_string()),
        ];
        let v = s
            .json(|| s.client.get(&to).query(&q).bearer_auth(&key))
            .await?;
        let n = items(&v, "").len();
        out.extend(items(&v, "").map(|p| {
            let t = match shown(&p["markdown"]) {
                t if t.is_empty() => shown(&p["text"]),
                t => t,
            };
            page(t, &shown(&p["url"]), &shown(&p["metadata"]["title"]))
        }));
        if n < 500 || out.len() >= super::MAX_ITEMS {
            return Ok(out);
        }
    }
}

pub async fn oxylabs(s: &Service<'_>) -> Docs {
    let (user, password) = (s.key("username")?, s.key("password")?);
    let query = s.need("query", "the query")?;
    let source = match s.cfg("source") {
        v if v.is_empty() => "universal".to_string(),
        v => v,
    };
    let mut b = json!({"source": source, "parse": s.on("parse")});
    b[if source == "universal" {
        "url"
    } else {
        "query"
    }] = json!(query);
    for k in ["geo_location", "user_agent_type"] {
        let v = s.cfg(k);
        if !v.is_empty() {
            b[k] = json!(v);
        }
    }
    if s.on("render") {
        b["render"] = json!("html");
    }
    let to = format!(
        "{}/v1/queries",
        s.address("", "https://realtime.oxylabs.io")?
    );
    let wait = std::time::Duration::from_secs(200);
    let v = s
        .json(|| {
            s.client
                .post(&to)
                .timeout(wait)
                .basic_auth(&user, Some(&password))
                .json(&b)
        })
        .await?;
    let mut out = vec![];
    for r in items(&v, "/results") {
        let url = match shown(&r["url"]) {
            u if u.is_empty() => query.clone(),
            u => u,
        };
        out.push(match &r["content"] {
            Value::String(h) if h.trim_start().starts_with('<') => {
                let p = html::plain(h)?;
                page(p.text, &url, &p.title)
            }
            c => page(pretty(c), &url, &shown(&c["title"])),
        });
    }
    Ok(out)
}

pub async fn gitbook(s: &Service<'_>) -> Docs {
    let start = s.url(&s.need("webPath", "the web path")?)?;
    let get = async |u: &reqwest::Url| -> Result<String, RagError> {
        Ok(s.send(|| s.client.get(u.clone())).await?.text())
    };
    let mut todo = VecDeque::from([start.clone()]);
    let all = s.on("shouldLoadAllPaths");
    if all {
        // The map of a site is often a list of other maps.
        let mut base = start.clone();
        base.set_path(&format!("{}/", start.path().trim_end_matches('/')));
        let first = base
            .join("sitemap.xml")
            .map_err(|e| RagError(e.to_string()))?;
        let (mut maps, mut seen) = (VecDeque::from([first]), HashSet::new());
        todo.clear();
        while let Some(m) = maps.pop_front() {
            if !seen.insert(m.to_string()) || seen.len() > 50 {
                continue;
            }
            for u in html::sitemap(&get(&m).await?) {
                match reqwest::Url::parse(&u) {
                    Ok(u) if u.origin() != start.origin() => {}
                    Ok(u) if u.path().ends_with(".xml") => maps.push_back(u),
                    Ok(u) => todo.push_back(u),
                    Err(_) => {}
                }
            }
        }
        if todo.is_empty() {
            return fail("GitBook: the map of the site gives no page");
        }
    }
    let (mut seen, mut out, mut error) = (HashSet::new(), vec![], None);
    while let Some(u) = todo.pop_front() {
        if seen.len() >= MAX_PAGES {
            break;
        }
        if !seen.insert(u.to_string()) {
            continue;
        }
        match get(&u).await {
            Ok(h) => {
                let mut p = html::page(&h, "main", &u)?;
                if p.text.trim().is_empty() {
                    p = html::page(&h, "", &u)?;
                }
                out.push(page(p.text, u.as_str(), &p.title));
            }
            Err(e) => {
                error.get_or_insert(e);
            }
        }
    }
    match error {
        Some(e) if out.is_empty() => Err(e),
        _ => Ok(out),
    }
}
