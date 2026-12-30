//! Service tools against a local fake service: no request leaves this computer.

use crate::{SERVICE_TOOLS, ServiceTool, json_path};
use axum::Router;
use axum::body::Bytes;
use axum::extract::{Request, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde_json::{Map, Value, json};
use std::sync::{Arc, Mutex};
use tokio_util::sync::CancellationToken;
use vibeflow_node_api::runtime::{Tool, ToolCallContext};

/// One request received by the fake service.
#[derive(Debug, Clone)]
struct Seen {
    method: String,
    path: String,
    query: String,
    headers: Map<String, Value>,
    body: Value,
}

type Log = Arc<Mutex<Vec<Seen>>>;

async fn fake(State(log): State<Log>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let bytes: Bytes = axum::body::to_bytes(body, 1 << 20).await.unwrap();
    let mut headers = Map::new();
    for (k, v) in &parts.headers {
        headers.insert(k.to_string(), json!(v.to_str().unwrap_or("")));
    }
    let path = parts.uri.path().to_string();
    log.lock().unwrap().push(Seen {
        method: parts.method.to_string(),
        path: path.clone(),
        query: parts.uri.query().unwrap_or("").to_string(),
        headers,
        body: serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    });
    let j = |v: Value| axum::Json(v).into_response();
    match path.as_str() {
        "/search" if parts.uri.query().is_some_and(|q| q.contains("format=json")) => j(json!({
            "results": [{"title": "Rust", "url": "https://rust.example", "content": "A language", "engine": "x"}],
            "answers": ["42"]
        })),
        "/search" if parts.uri.query().is_some_and(|q| q.contains("format=html")) => {
            "<html><style>p{}</style><body><h1>Rust &amp; co</h1><script>x()</script><p>A language</p></body></html>".into_response()
        }
        "/search" if parts.uri.query().is_some_and(|q| q.contains("engine=google")) => j(json!({
            "organic_results": [{"title": "Rust", "link": "https://rust.example", "snippet": "A language", "position": 1}],
            "answer_box": {"answer": "1.0"}
        })),
        "/search" if parts.headers.contains_key("x-api-key") && !parts.headers.contains_key("authorization") && bytes.starts_with(b"{\"q\"") => j(json!({
            "organic": [{"title": "Rust", "link": "https://rust.example", "snippet": "A language", "position": 1}],
            "knowledgeGraph": {"title": "Rust"}
        })),
        "/search" if parts.headers.contains_key("x-api-key") => j(json!({
            "results": [{"title": "Rust", "url": "https://rust.example", "text": "A language", "id": "1", "score": 0.5}]
        })),
        "/search" => j(json!({
            "answer": "A language",
            "results": [{"title": "Rust", "url": "https://rust.example", "content": "A language", "score": 0.9, "favicon": null}],
            "images": [],
            "response_time": 1.2
        })),
        "/api/v1/search" => j(json!({
            "organic_results": [{"title": "Rust", "link": "https://rust.example", "snippet": "A language"}]
        })),
        "/res/v1/web/search" => j(json!({
            "web": {"results": [{"title": "Rust", "url": "https://rust.example", "description": "A language", "age": "1d"}]}
        })),
        "/customsearch/v1" => j(json!({
            "items": [{"title": "Rust", "link": "https://rust.example", "snippet": "A language", "kind": "x"}]
        })),
        "/api/v1/llm-api" => "Result: x = 2".into_response(),
        "/api/query" => ATOM.into_response(),
        "/pdf/1" => (
            [("content-type", "application/pdf")],
            tiny_pdf("Full text of the paper"),
        )
            .into_response(),
        "/fail" => (StatusCode::UNAUTHORIZED, "bad key").into_response(),
        _ => StatusCode::NOT_FOUND.into_response(),
    }
}

const ATOM: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<feed xmlns="http://www.w3.org/2005/Atom">
  <entry>
    <id>http://arxiv.example/abs/1</id>
    <published>2024-05-01T10:00:00Z</published>
    <title>Graphs &amp; Retrieval</title>
    <summary>  We study
      retrieval.  </summary>
    <author><name>Ada Lovelace</name></author>
    <author><name>Alan Turing</name></author>
    <link href="http://arxiv.example/abs/1" rel="alternate" type="text/html"/>
    <link title="pdf" href="BASE/pdf/1" rel="related" type="application/pdf"/>
  </entry>
  <entry>
    <id>http://arxiv.example/abs/2</id>
    <published>2023-01-02T10:00:00Z</published>
    <title>Second</title>
    <summary>Other.</summary>
    <author><name>Grace Hopper</name></author>
    <link title="pdf" href="BASE/pdf/missing" rel="related" type="application/pdf"/>
  </entry>
</feed>"#;

/// A one-page PDF with a line of text in a standard font.
fn tiny_pdf(text: &str) -> Vec<u8> {
    let stream = format!("BT /F1 12 Tf 72 720 Td ({text}) Tj ET");
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>".to_string(),
        format!("<< /Length {} >>\nstream\n{stream}\nendstream", stream.len()),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>".to_string(),
    ];
    let mut out = b"%PDF-1.4\n".to_vec();
    let mut offsets = vec![];
    for (i, o) in objects.iter().enumerate() {
        offsets.push(out.len());
        out.extend(format!("{} 0 obj\n{o}\nendobj\n", i + 1).bytes());
    }
    let xref = out.len();
    out.extend(format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).bytes());
    for o in offsets {
        out.extend(format!("{o:010} 00000 n \n").bytes());
    }
    out.extend(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
            objects.len() + 1
        )
        .bytes(),
    );
    out
}

async fn service() -> (String, Log) {
    let log: Log = Arc::default();
    let app = Router::new().fallback(fake).with_state(log.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (format!("http://{addr}"), log)
}

fn ctx() -> ToolCallContext {
    ToolCallContext {
        chat_id: "c".into(),
        session_id: "s".into(),
        flow_id: "f".into(),
        input: String::new(),
        state: Default::default(),
        project_dir: None,
        cancel: CancellationToken::new(),
        artifacts: Default::default(),
        sink: std::sync::Arc::new(vibeflow_node_api::runtime::NullSink),
    }
}

fn map(v: Value) -> Map<String, Value> {
    v.as_object().cloned().unwrap()
}

async fn run(
    node: &str,
    config: Value,
    secret: Value,
    base: &str,
    input: &str,
) -> Result<String, String> {
    ServiceTool::new(node, &map(config), &map(secret), 100_000)
        .unwrap()
        .with_base(base)
        .call(json!({"input": input}), &ctx())
        .await
        .map_err(|e| e.to_string())
}

fn last(log: &Log) -> Seen {
    log.lock().unwrap().last().cloned().unwrap()
}

#[test]
fn every_service_tool_exists_with_a_query_schema() {
    for (node, function, _) in SERVICE_TOOLS {
        let t = ServiceTool::new(node, &Map::new(), &Map::new(), 1000).unwrap();
        assert_eq!(&t.name(), function);
        assert!(!t.description().is_empty());
        assert_eq!(t.schema()["type"], "object");
    }
    assert!(ServiceTool::new("unknownTool", &Map::new(), &Map::new(), 1000).is_none());
}

#[tokio::test]
async fn tavily_sends_the_settings_and_keeps_the_results() {
    let (base, log) = service().await;
    let config = json!({"topic": "news", "searchDepth": "advanced", "maxResults": "3", "includeAnswer": true,
        "includeDomains": "a.example, b.example", "timeRange": "week"});
    let out = run(
        "tavilyAPI",
        config,
        json!({"tavilyApiKey": "tv-1"}),
        &base,
        "rust",
    )
    .await
    .unwrap();
    let seen = last(&log);
    assert_eq!(
        (seen.method.as_str(), seen.path.as_str()),
        ("POST", "/search")
    );
    assert_eq!(seen.headers["authorization"], "Bearer tv-1");
    let b = &seen.body;
    assert_eq!(
        (
            b["query"].as_str(),
            b["topic"].as_str(),
            b["search_depth"].as_str()
        ),
        (Some("rust"), Some("news"), Some("advanced"))
    );
    assert_eq!(
        (
            b["max_results"].as_i64(),
            b["chunks_per_source"].as_i64(),
            b["days"].as_i64()
        ),
        (Some(3), Some(3), Some(7))
    );
    assert_eq!(b["include_domains"], json!(["a.example", "b.example"]));
    assert_eq!(
        (b["include_answer"].as_bool(), b["time_range"].as_str()),
        (Some(true), Some("week"))
    );
    let out: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(out["answer"], "A language");
    assert_eq!(
        out["results"],
        json!([{"title": "Rust", "url": "https://rust.example", "content": "A language", "score": 0.9}])
    );
    assert!(out.get("images").is_none());
}

#[tokio::test]
async fn search_engines_send_their_key_and_answer_the_results() {
    let (base, log) = service().await;
    let out = run(
        "braveSearchAPI",
        json!({}),
        json!({"braveApiKey": "br-1"}),
        &base,
        "rust lang",
    )
    .await
    .unwrap();
    let seen = last(&log);
    assert_eq!(
        (seen.method.as_str(), seen.path.as_str()),
        ("GET", "/res/v1/web/search")
    );
    assert_eq!(
        (
            seen.query.as_str(),
            seen.headers["x-subscription-token"].as_str()
        ),
        ("q=rust+lang", Some("br-1"))
    );
    assert_eq!(
        serde_json::from_str::<Value>(&out).unwrap(),
        json!([{"title": "Rust", "url": "https://rust.example", "description": "A language"}])
    );

    let out = run(
        "serper",
        json!({}),
        json!({"serperApiKey": "se-1"}),
        &base,
        "rust",
    )
    .await
    .unwrap();
    let seen = last(&log);
    assert_eq!(
        (seen.method.as_str(), seen.path.as_str(), &seen.body),
        ("POST", "/search", &json!({"q": "rust"}))
    );
    assert_eq!(seen.headers["x-api-key"], "se-1");
    let out: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(
        out["organic"][0],
        json!({"title": "Rust", "link": "https://rust.example", "snippet": "A language"})
    );
    assert_eq!(out["knowledgeGraph"]["title"], "Rust");

    let out = run(
        "serpAPI",
        json!({}),
        json!({"serpApiKey": "sp-1"}),
        &base,
        "rust",
    )
    .await
    .unwrap();
    let seen = last(&log);
    assert_eq!(
        (seen.path.as_str(), seen.query.as_str()),
        ("/search", "engine=google&q=rust&api_key=sp-1")
    );
    let out: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(
        (
            out["organic_results"][0]["link"].as_str(),
            out["answer_box"]["answer"].as_str()
        ),
        (Some("https://rust.example"), Some("1.0"))
    );

    let out = run(
        "searchAPI",
        json!({}),
        json!({"searchApiKey": "sa-1"}),
        &base,
        "rust",
    )
    .await
    .unwrap();
    let seen = last(&log);
    assert_eq!(
        (seen.path.as_str(), seen.query.as_str()),
        ("/api/v1/search", "engine=google&q=rust")
    );
    assert_eq!(seen.headers["authorization"], "Bearer sa-1");
    assert!(out.contains("https://rust.example"));

    let config = json!({"numResults": 2, "type": "neural", "category": "research paper", "excludeDomains": "x.example", "startPublishedDate": "2023-01-01T00:00:00.000Z"});
    let out = run(
        "exaSearch",
        config,
        json!({"exaSearchApiKey": "ex-1"}),
        &base,
        "rust",
    )
    .await
    .unwrap();
    let seen = last(&log);
    assert_eq!(
        (seen.path.as_str(), seen.headers["x-api-key"].as_str()),
        ("/search", Some("ex-1"))
    );
    let b = &seen.body;
    assert_eq!(
        (
            b["query"].as_str(),
            b["numResults"].as_i64(),
            b["type"].as_str(),
            b["category"].as_str()
        ),
        (
            Some("rust"),
            Some(2),
            Some("neural"),
            Some("research paper")
        )
    );
    assert_eq!(
        (&b["excludeDomains"], b.get("includeDomains")),
        (&json!(["x.example"]), None)
    );
    assert_eq!(b["startPublishedDate"], "2023-01-01T00:00:00.000Z");
    assert_eq!(
        serde_json::from_str::<Value>(&out).unwrap(),
        json!([{"title": "Rust", "url": "https://rust.example", "text": "A language"}])
    );

    let secret = json!({"googleCustomSearchApiKey": "gk-1", "googleCustomSearchApiId": "cx-1"});
    let out = run("googleCustomSearch", json!({}), secret, &base, "rust")
        .await
        .unwrap();
    let seen = last(&log);
    assert_eq!(
        (seen.path.as_str(), seen.query.as_str()),
        ("/customsearch/v1", "key=gk-1&cx=cx-1&q=rust")
    );
    assert_eq!(
        serde_json::from_str::<Value>(&out).unwrap(),
        json!([{"title": "Rust", "link": "https://rust.example", "snippet": "A language"}])
    );

    let out = run(
        "wolframAlpha",
        json!({}),
        json!({"wolframAlphaAppId": "wa-1"}),
        &base,
        "solve x+1=3",
    )
    .await
    .unwrap();
    let seen = last(&log);
    assert_eq!(
        (seen.path.as_str(), seen.query.as_str()),
        ("/api/v1/llm-api", "appid=wa-1&input=solve+x%2B1%3D3")
    );
    assert_eq!(out, "Result: x = 2");
}

#[tokio::test]
async fn missing_key_and_service_errors_are_reported() {
    let (base, log) = service().await;
    let e = run("serper", json!({}), json!({}), &base, "rust")
        .await
        .unwrap_err();
    assert!(e.contains("connect a credential"), "{e}");
    assert!(
        log.lock().unwrap().is_empty(),
        "nothing is sent without a key"
    );
    let e = run(
        "googleCustomSearch",
        json!({}),
        json!({"googleCustomSearchApiKey": "k"}),
        &base,
        "rust",
    )
    .await
    .unwrap_err();
    assert!(e.contains("Programmable Search Engine ID"), "{e}");
    let e = run(
        "wolframAlpha",
        json!({}),
        json!({"wolframAlphaAppId": "k"}),
        &format!("{base}/fail"),
        "x",
    )
    .await
    .unwrap_err();
    assert!(e.contains("404"), "{e}");
    let e = run(
        "tavilyAPI",
        json!({}),
        json!({"tavilyApiKey": "k"}),
        &base,
        " ",
    )
    .await
    .unwrap_err();
    assert!(e.contains("input is required"), "{e}");
}

#[tokio::test]
async fn a_failed_request_does_not_show_the_key() {
    // A free port that nobody listens to.
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let base = format!("http://127.0.0.1:{port}");
    for (node, _, field) in SERVICE_TOOLS.iter().filter(|t| !t.2.is_empty()) {
        let mut secret = map(json!({"googleCustomSearchApiId": "cx-1"}));
        secret.insert((*field).into(), json!("very-secret"));
        let e = run(node, json!({}), Value::Object(secret), &base, "rust")
            .await
            .unwrap_err();
        assert!(e.contains("request failed"), "{node}: {e}");
        assert!(!e.contains("very-secret"), "{node}: {e}");
    }
}

#[tokio::test]
async fn searxng_uses_its_address_headers_and_format() {
    let (base, log) = service().await;
    let config = json!({"apiBase": format!("{base}/"), "toolName": "my search", "toolDescription": "Look things up",
        "headers": "{\"X-Token\": \"t1\"}", "categories": "general", "pageno": 2, "safesearch": 1});
    let tool = ServiceTool::new("searXNG", &map(config.clone()), &Map::new(), 100_000).unwrap();
    assert_eq!(
        (tool.name().as_str(), tool.description().as_str()),
        ("my_search", "Look things up")
    );
    let out = tool.call(json!({"input": "rust"}), &ctx()).await.unwrap();
    let seen = last(&log);
    assert_eq!(seen.path, "/search");
    assert_eq!(
        seen.query,
        "q=rust&format=json&categories=general&pageno=2&safesearch=1"
    );
    assert_eq!(seen.headers["x-token"], "t1");
    let out: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(
        (out["results"][0]["content"].as_str(), &out["answers"]),
        (Some("A language"), &json!(["42"]))
    );

    let mut html = map(config);
    html.insert("format".into(), json!("html"));
    let out = ServiceTool::new("searXNG", &html, &Map::new(), 100_000)
        .unwrap()
        .call(json!({"input": "rust"}), &ctx())
        .await
        .unwrap();
    assert_eq!(out, "Rust & co A language");
}

#[tokio::test]
async fn arxiv_reads_the_feed_and_the_full_text() {
    let (base, log) = service().await;
    let feed_base = base.clone();
    let tool = |config: Value| {
        ServiceTool::new("arxiv", &map(config), &Map::new(), 100_000)
            .unwrap()
            .with_base(&feed_base)
    };
    let out = tool(json!({"topKResults": "2", "maxQueryLength": "4"}))
        .call(json!({"input": "graphs and retrieval"}), &ctx())
        .await
        .unwrap();
    let seen = last(&log);
    assert_eq!(
        (seen.path.as_str(), seen.query.as_str()),
        (
            "/api/query",
            "search_query=all%3Agrap&start=0&max_results=2"
        )
    );
    assert!(out.starts_with("Published: 2024-05-01\nTitle: Graphs & Retrieval\nAuthors: Ada Lovelace, Alan Turing\nURL: http://arxiv.example/abs/1\nSummary: We study retrieval."), "{out}");
    assert!(out.contains("Title: Second"));
    assert!(!out.contains("Content"));

    let out = tool(json!({"docContentCharsMax": "60"}))
        .call(json!({"input": "x"}), &ctx())
        .await
        .unwrap();
    assert_eq!(out.chars().count(), 60);
}

#[tokio::test]
async fn arxiv_full_content_and_failures() {
    let (base, _log) = service().await;
    // A second fake service answers the feed with links to the first one.
    let feed = ATOM.replace("BASE", &base);
    let app = Router::new().fallback(move || {
        let f = feed.clone();
        async move { f }
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let feed_base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let tool = |config: Value| {
        ServiceTool::new("arxiv", &map(config), &Map::new(), 100_000)
            .unwrap()
            .with_base(&feed_base)
    };

    let e = tool(json!({"loadFullContent": true}))
        .call(json!({"input": "x"}), &ctx())
        .await
        .unwrap_err();
    assert!(e.to_string().contains("HTTP 404"), "{e}");
    let out = tool(json!({"loadFullContent": true, "continueOnFailure": true}))
        .call(json!({"input": "x"}), &ctx())
        .await
        .unwrap();
    assert!(out.contains("Content:\nFull text of the paper"), "{out}");
    assert!(
        out.contains("Content: not loaded (PDF download: HTTP 404"),
        "{out}"
    );
}

#[test]
fn json_paths() {
    let doc =
        json!({"data": {"items": [{"name": "a"}, {"name": "b", "tags": ["x", "y"]}], "my key": 3}});
    assert_eq!(json_path(&doc, "data.items[1].name").unwrap(), json!("b"));
    assert_eq!(
        json_path(&doc, "$.data.items.1.tags[0]").unwrap(),
        json!("x")
    );
    assert_eq!(json_path(&doc, "data['my key']").unwrap(), json!(3));
    assert_eq!(json_path(&doc, "").unwrap(), doc);
    assert!(json_path(&doc, "data.items[5]").is_err());
    assert!(json_path(&doc, "data.items[a]").is_err());
}

#[tokio::test]
async fn json_path_extractor_tool() {
    let t = |path: &str, soft: bool| {
        ServiceTool::new(
            "jsonPathExtractor",
            &map(json!({"path": path, "returnNullOnError": soft})),
            &Map::new(),
            1000,
        )
        .unwrap()
    };
    let doc = json!({"user": {"name": "Ada", "langs": ["en", "fr"]}});
    assert_eq!(
        t("user.name", false)
            .call(json!({"json": doc.to_string()}), &ctx())
            .await
            .unwrap(),
        "Ada"
    );
    assert_eq!(
        t("user.langs", false)
            .call(json!({"json": doc}), &ctx())
            .await
            .unwrap(),
        r#"["en","fr"]"#
    );
    assert!(
        t("user.age", false)
            .call(json!({"json": doc}), &ctx())
            .await
            .is_err()
    );
    assert_eq!(
        t("user.age", true)
            .call(json!({"json": doc}), &ctx())
            .await
            .unwrap(),
        "null"
    );
    assert_eq!(
        t("a", true)
            .call(json!({"json": "not json"}), &ctx())
            .await
            .unwrap(),
        "null"
    );
}

#[tokio::test]
async fn web_scraper_follows_the_links_or_the_sitemap() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let site = base.clone();
    let app = Router::new().fallback(move |uri: axum::http::Uri| {
        let site = site.clone();
        async move {
            let page = |title: &str, links: &str| {
                axum::response::Html(format!("<html><head><title>{title}</title><meta name=\"description\" content=\"About {title}\"></head><body><p>Text of {title}</p>{links}</body></html>")).into_response()
            };
            match uri.path() {
                "/" => page("Home", "<a href='/a'>A</a><a href='/'>Home</a><a href='http://other.example/x'>X</a>"),
                "/a" => page("A", "<a href='/b'>B</a><a href='/gone'>G</a>"),
                "/b" => page("B", ""),
                "/sitemap.xml" => ([("content-type", "application/xml")], format!("<urlset><url><loc>{site}/b</loc></url><url><loc>http://other.example/x</loc></url></urlset>")).into_response(),
                _ => StatusCode::NOT_FOUND.into_response(),
            }
        }
    });
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let read = async |config: Value| -> Vec<Value> {
        let out = run("webScraperTool", config, json!({}), "", &base)
            .await
            .unwrap();
        serde_json::from_str(&out).unwrap()
    };
    let titles = |v: &[Value]| -> Vec<String> {
        v.iter()
            .map(|p| p["title"].as_str().unwrap().to_string())
            .collect()
    };

    let one = read(json!({})).await;
    assert_eq!(one.len(), 1);
    assert_eq!(
        (one[0]["title"].as_str(), one[0]["description"].as_str()),
        (Some("Home"), Some("About Home"))
    );
    assert!(
        one[0]["body_text"]
            .as_str()
            .unwrap()
            .contains("Text of Home")
    );
    // The other site is never read; a missing page is reported with its error.
    assert_eq!(titles(&read(json!({"maxDepth": 2})).await), ["Home", "A"]);
    let deep = read(json!({"maxDepth": "3", "maxPages": ""})).await;
    assert_eq!(titles(&deep), ["Home", "A", "B", ""]);
    assert!(deep[3]["error"].as_str().unwrap().contains("404"));
    assert_eq!(
        titles(&read(json!({"maxDepth": 3, "maxPages": 2})).await),
        ["Home", "A"]
    );
    assert_eq!(titles(&read(json!({"scrapeMode": "sitemap"})).await), ["B"]);

    let e = run(
        "webScraperTool",
        json!({}),
        json!({}),
        "",
        "file:///etc/passwd",
    )
    .await
    .unwrap_err();
    assert!(e.contains("Invalid URL"), "{e}");
}
