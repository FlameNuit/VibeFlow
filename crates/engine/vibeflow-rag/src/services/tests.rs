//! Every service is a local fake one: no test leaves this computer.

use super::*;
use crate::SourceFile;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, Method, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use serde_json::json;
use std::sync::{Arc, Mutex};

/// What the fake service receives.
#[derive(Clone, Debug)]
struct Seen {
    method: String,
    path: String,
    query: String,
    headers: HeaderMap,
    body: Vec<u8>,
}

impl Seen {
    fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap_or_default()
    }
    fn header(&self, k: &str) -> &str {
        self.headers
            .get(k)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
    }
    fn arg(&self, k: &str) -> String {
        Url::parse(&format!("http://x/?{}", self.query))
            .unwrap()
            .query_pairs()
            .find(|p| p.0 == k)
            .map(|p| p.1.into_owned())
            .unwrap_or_default()
    }
}

type Log = Arc<Mutex<Vec<Seen>>>;
type Reply = Arc<dyn Fn(&Seen) -> Response + Send + Sync>;

async fn fake(reply: impl Fn(&Seen) -> Response + Send + Sync + 'static) -> (String, Log) {
    let log = Log::default();
    async fn handle(
        State((log, reply)): State<(Log, Reply)>,
        m: Method,
        u: Uri,
        headers: HeaderMap,
        body: Bytes,
    ) -> Response {
        let seen = Seen {
            method: m.to_string(),
            path: u.path().into(),
            query: u.query().unwrap_or("").into(),
            headers,
            body: body.to_vec(),
        };
        log.lock().unwrap().push(seen.clone());
        reply(&seen)
    }
    let state: (Log, Reply) = (log.clone(), Arc::new(reply));
    let app = axum::Router::new().fallback(handle).with_state(state);
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, app).await });
    (base, log)
}

fn ok(v: Value) -> Response {
    axum::Json(v).into_response()
}
fn no(status: u16, v: Value) -> Response {
    (StatusCode::from_u16(status).unwrap(), axum::Json(v)).into_response()
}
fn m(v: Value) -> Map<String, Value> {
    v.as_object().cloned().unwrap_or_default()
}
async fn run(loader: &str, config: Value, secret: Value, base: &str) -> Docs {
    read(loader, &m(config), &m(secret), &[], Some(base)).await
}
fn texts(d: &[Document]) -> Vec<&str> {
    d.iter().map(|d| d.page_content.as_str()).collect()
}
fn sent(log: &Log) -> Vec<Seen> {
    log.lock().unwrap().clone()
}

#[tokio::test]
async fn airtable_pages_and_limits() {
    let (base, log) = fake(|s| {
        let row = |i: u32| json!({"id": format!("rec{i}"), "fields": {"Name": format!("n{i}"), "Tags": ["a", "b"], "File": [{"filename": "f.pdf", "url": "u"}]}});
        match s.arg("offset").as_str() {
            "" => ok(json!({"records": [row(1), row(2)], "offset": "next"})),
            _ => ok(json!({"records": [row(3)]})),
        }
    })
    .await;
    let secret = || json!({"accessToken": "pat-secret"});
    let conf = json!({"baseId": "app1", "tableId": "tbl 1", "fields": "Name, Tags", "filterByFormula": "{a}=1"});
    let d = run("airtable", conf, secret(), &base).await.unwrap();
    assert_eq!(d.len(), 3);
    assert_eq!(d[0].page_content, "Name: n1\nTags: a, b\nFile: f.pdf");
    assert_eq!(d[2].metadata["recordId"], "rec3");
    let q = &sent(&log)[0];
    assert_eq!(
        (q.path.as_str(), q.header("authorization")),
        ("/v0/app1/tbl%201", "Bearer pat-secret")
    );
    assert_eq!(
        (
            q.arg("fields[]").as_str(),
            q.arg("filterByFormula").as_str()
        ),
        ("Name", "{a}=1")
    );
    let conf = json!({"baseId": "a", "tableId": "t", "returnAll": false, "limit": 1});
    assert_eq!(
        run("airtable", conf, secret(), &base).await.unwrap().len(),
        1
    );
    let e = run(
        "airtable",
        json!({"baseId": "a", "tableId": "t"}),
        json!({}),
        &base,
    )
    .await;
    assert!(e.unwrap_err().to_string().contains("choose a credential"));
}

#[tokio::test]
async fn refusals_are_explained_without_the_key() {
    let (base, log) = fake(|s| match s.path.as_str() {
        "/v0/a/busy" => (
            StatusCode::TOO_MANY_REQUESTS,
            [("retry-after", "0")],
            "{\"error\":{\"message\":\"slow down\"}}",
        )
            .into_response(),
        "/v0/a/away" => (
            StatusCode::FOUND,
            [("location", "http://localhost:1/steal")],
            "",
        )
            .into_response(),
        _ => no(
            401,
            json!({"error": {"message": "Key pat-secret is not valid"}}),
        ),
    })
    .await;
    let run = |t: &'static str| {
        let base = base.clone();
        async move {
            let conf = json!({"baseId": "a", "tableId": t});
            let e = run(
                "airtable",
                conf,
                json!({"accessToken": "pat-secret"}),
                &base,
            )
            .await;
            e.unwrap_err().to_string()
        }
    };
    let e = run("t").await;
    assert_eq!(
        e,
        "Airtable: the service answered 401 Unauthorized: Key *** is not valid"
    );
    assert!(run("busy").await.ends_with("slow down"));
    assert_eq!(
        sent(&log)
            .iter()
            .filter(|s| s.path.ends_with("busy"))
            .count(),
        3
    );
    // The key is not taken to another server.
    assert!(run("away").await.contains("302"));
}

#[tokio::test]
async fn confluence_cloud_and_server() {
    let page = |id: u32| json!({"id": id.to_string(), "title": format!("T{id}"), "version": {"number": 4}, "body": {"storage": {"value": "<p>Bonjour</p><ac:structured-macro><ac:plain-text-body><![CDATA[if a < b && c {}]]></ac:plain-text-body></ac:structured-macro>"}}, "_links": {"webui": format!("/spaces/K/pages/{id}")}});
    let (base, log) = fake(move |s| match (s.path.as_str(), s.arg("cursor").as_str(), s.arg("start").as_str()) {
        ("/wiki/api/v2/spaces", ..) if s.arg("keys") == "K" => ok(json!({"results": [{"id": "77"}]})),
        ("/wiki/api/v2/spaces", ..) => ok(json!({"results": []})),
        ("/wiki/api/v2/spaces/77/pages", "", _) => ok(json!({"results": [page(1)], "_links": {"next": "/wiki/api/v2/spaces/77/pages?cursor=c2&body-format=storage"}})),
        ("/wiki/api/v2/spaces/77/pages", ..) => ok(json!({"results": [page(2)], "_links": {}})),
        ("/rest/api/content", _, "") => ok(json!({"results": [page(3)], "_links": {"next": "/rest/api/content?start=1"}})),
        ("/rest/api/content", ..) => ok(json!({"results": [page(4)], "_links": {}})),
        _ => no(404, json!({})),
    })
    .await;
    let cloud = || json!({"username": "a@b.c", "accessToken": "token-x"});
    let conf =
        |space: &str, limit: u32| json!({"baseUrl": base, "spaceKey": space, "limit": limit});
    let d = run("confluence", conf("K", 0), cloud(), "").await.unwrap();
    assert_eq!(d.len(), 2);
    assert_eq!(d[0].page_content, "# T1\n\nBonjour\n\nif a < b && c {}");
    assert_eq!(
        d[0].metadata["source"],
        json!(format!("{base}/wiki/spaces/K/pages/1"))
    );
    assert!(sent(&log)[0].header("authorization").starts_with("Basic "));
    assert_eq!(
        run("confluence", conf("K", 1), cloud(), "")
            .await
            .unwrap()
            .len(),
        1
    );
    let e = run("confluence", conf("Z", 0), cloud(), "")
        .await
        .unwrap_err();
    assert!(e.to_string().contains("space Z was not found"));
    let server = json!({"personalAccessToken": "pat"});
    let d = run("confluence", conf("K", 0), server, "").await.unwrap();
    assert_eq!(d[1].metadata["title"], "T4");
    assert_eq!(
        sent(&log).last().unwrap().header("authorization"),
        "Bearer pat"
    );
}

#[tokio::test]
async fn figma_texts() {
    let (base, log) = fake(|_| {
        ok(json!({"name": "Site", "nodes": {"1:2": {"document": {"name": "Page", "type": "FRAME", "children": [
            {"name": "Titre", "type": "TEXT", "characters": "Bienvenue"},
            {"name": "Groupe", "type": "GROUP", "children": [{"name": "ok", "type": "TEXT", "characters": "ok"}]}]}}}}))
    })
    .await;
    let conf = |ids: &str, all: bool| json!({"fileKey": "K1", "nodeIds": ids, "recursive": all});
    let secret = || json!({"accessToken": "fig"});
    let d = run("figma", conf("1-2", true), secret(), &base)
        .await
        .unwrap();
    assert_eq!(
        d[0].page_content,
        "- [FRAME] Page\n  - Titre: Bienvenue\n  - [GROUP] Groupe\n    - ok\n"
    );
    let q = &sent(&log)[0];
    assert_eq!(
        (
            q.path.as_str(),
            q.arg("ids").as_str(),
            q.header("x-figma-token")
        ),
        ("/v1/files/K1/nodes", "1:2", "fig")
    );
    let d = run("figma", conf("1:2", false), secret(), &base)
        .await
        .unwrap();
    assert!(!d[0].page_content.contains("ok"));
    let e = run("figma", conf("9:9", false), secret(), &base).await;
    assert!(e.unwrap_err().to_string().contains("9:9 was not found"));
}

#[tokio::test]
async fn github_tree() {
    let (base, log) = fake(|s| {
        let f = |p: &str| json!({"path": p, "type": "blob", "sha": p.replace(['/', '.'], "_"), "size": 10});
        if s.path == "/repos/o/r/git/trees/feature%2Fx" {
            return ok(json!({"tree": [f("README.md"), f("logo.png"), f("raw"), f("src/main.rs"), f("src/lib/a.rs"), f("notes.md"), {"path": "src", "type": "tree", "sha": "t"}]}));
        }
        match s.path.strip_prefix("/repos/o/r/git/blobs/") {
            Some("raw") => vec![0u8, 1, 2].into_response(),
            Some(sha) => format!("texte {sha}").into_response(),
            None => no(404, json!({"message": "Not Found"})),
        }
    })
    .await;
    let conf = |link: &str, more: Value| {
        let mut c = json!({"repoLink": link, "branch": "feature/x", "githubInstanceApi": base});
        c.as_object_mut().unwrap().extend(m(more));
        c
    };
    let link = "https://github.com/o/r.git";
    let d = run(
        "github",
        conf(
            link,
            json!({"recursive": true, "ignorePath": "[\"notes.*\"]"}),
        ),
        json!({"accessToken": "ghp"}),
        "",
    )
    .await
    .unwrap();
    // The files without a text are left out, and the order is the one of the repository.
    assert_eq!(
        texts(&d),
        ["texte README_md", "texte src_main_rs", "texte src_lib_a_rs"]
    );
    assert_eq!(
        d[1].metadata["source"],
        "https://github.com/o/r/blob/feature/x/src/main.rs"
    );
    assert!(
        sent(&log)
            .iter()
            .all(|s| s.header("authorization") == "Bearer ghp" && !s.path.contains("png"))
    );
    let d = run("github", conf(link, json!({})), json!({}), "")
        .await
        .unwrap();
    assert_eq!(d.len(), 2);
    assert_eq!(sent(&log).last().unwrap().header("authorization"), "");
    let e = run(
        "github",
        conf("https://github.com/o/r/tree/main/src", json!({})),
        json!({}),
        "",
    )
    .await;
    assert!(
        e.unwrap_err()
            .to_string()
            .contains("404 Not Found: Not Found")
    );
    let e = run(
        "github",
        conf("https://github.com/o", json!({})),
        json!({}),
        "",
    )
    .await;
    assert!(e.unwrap_err().to_string().contains("must look like"));
}

#[tokio::test]
async fn jira_cloud_and_server() {
    let issue = |n: u32, d: Value| json!({"id": n.to_string(), "key": format!("P-{n}"), "fields": {"summary": "Panne", "status": {"name": "Open"}, "labels": ["x", "y"], "description": d, "comment": {"comments": [{"author": {"displayName": "Ada"}, "body": "vu"}]}}});
    let adf = json!({"type": "doc", "content": [
        {"type": "heading", "attrs": {"level": 2}, "content": [{"type": "text", "text": "Contexte"}]},
        {"type": "bulletList", "content": [{"type": "listItem", "content": [{"type": "paragraph", "content": [{"type": "text", "text": "un"}]}]}, {"type": "listItem", "content": [{"type": "paragraph", "content": [{"type": "text", "text": "deux"}]}]}]}]});
    let first = issue(1, adf);
    let (base, log) = fake(
        move |s| match (s.path.as_str(), s.arg("nextPageToken").as_str()) {
            ("/rest/api/3/search/jql", "") => {
                ok(json!({"issues": [first], "nextPageToken": "n2", "isLast": false}))
            }
            ("/rest/api/3/search/jql", _) => {
                ok(json!({"issues": [issue(2, Value::Null)], "isLast": true}))
            }
            ("/old/rest/api/2/search", _) => {
                let n: u32 = s.arg("startAt").parse().unwrap();
                ok(json!({"total": 2, "issues": [issue(n + 1, json!("texte simple"))]}))
            }
            _ => no(404, json!({})),
        },
    )
    .await;
    let secret = || json!({"username": "u", "accessToken": "t"});
    let conf = json!({"host": base, "projectKey": "P\"x", "createdAfter": "2026-01-31"});
    let d = run("jira", conf, secret(), "").await.unwrap();
    assert_eq!(d.len(), 2);
    assert_eq!(
        d[0].page_content,
        "# P-1: Panne\n\nStatus: Open\nLabels: x, y\n\n## Contexte\n\n- un\n- deux\n\n## Comment of Ada\n\nvu"
    );
    assert_eq!(d[0].metadata["source"], json!(format!("{base}/browse/P-1")));
    assert_eq!(
        sent(&log)[0].arg("jql"),
        "project = \"P\\\"x\" AND created >= \"2026-01-31\" ORDER BY created ASC"
    );
    let old = json!({"host": format!("{base}/old"), "projectKey": "P"});
    let d = run("jira", old, json!({"bearerToken": "pat"}), "")
        .await
        .unwrap();
    assert_eq!(d.len(), 2);
    assert!(d[1].page_content.contains("texte simple"));
    let e = run(
        "jira",
        json!({"host": base, "projectKey": "P", "createdAfter": "hier"}),
        secret(),
        "",
    )
    .await;
    assert!(e.unwrap_err().to_string().contains("must be a date"));
}

#[tokio::test]
async fn notion_pages_and_rows() {
    const ID: &str = "b34ca03f219c4420a6046fc4bdfdf7b4";
    let page = |id: &str, title: &str| json!({"id": id, "url": format!("https://notion.so/{id}"), "properties": {"Name": {"type": "title", "title": [{"plain_text": title}]}, "Etat": {"type": "select", "select": {"name": "Fini"}}, "Quand": {"type": "date", "date": {"start": "2026-01-01", "end": null}}, "Total": {"type": "formula", "formula": {"type": "number", "number": 3}}}});
    let t = |t: &str| json!([{"plain_text": t}]);
    let (base, log) = fake(move |s| {
        let cursor = s.arg("start_cursor");
        match (s.path.as_str(), cursor.as_str()) {
            (p, _) if p == format!("/v1/pages/{ID}") => ok(page(ID, "Racine")),
            ("/v1/pages/child", _) => ok(page("child", "Fille")),
            (p, "") if p == format!("/v1/blocks/{ID}/children") => ok(json!({"next_cursor": "c", "results": [
                {"id": "b1", "type": "heading_2", "heading_2": {"rich_text": t("Plan")}},
                {"id": "b2", "type": "bulleted_list_item", "has_children": true, "bulleted_list_item": {"rich_text": t("un")}}]})),
            (p, "c") if p == format!("/v1/blocks/{ID}/children") => ok(json!({"next_cursor": null, "results": [
                {"id": "b3", "type": "to_do", "to_do": {"rich_text": t("fait"), "checked": true}},
                {"id": "tb", "type": "table", "has_children": true, "table": {}},
                {"id": "child", "type": "child_page", "has_children": true, "child_page": {"title": "Fille"}}]})),
            ("/v1/blocks/b2/children", _) => ok(json!({"results": [{"id": "b4", "type": "bulleted_list_item", "bulleted_list_item": {"rich_text": t("dedans")}}]})),
            ("/v1/blocks/tb/children", _) => ok(json!({"results": [{"id": "r", "type": "table_row", "table_row": {"cells": [t("a"), t("b")]}}]})),
            ("/v1/blocks/child/children", _) => ok(json!({"results": []})),
            (p, _) if p == format!("/v1/databases/{ID}/query") => ok(json!({"results": [page("child", "Ligne")], "next_cursor": null})),
            _ => no(404, json!({"message": "Could not find"})),
        }
    })
    .await;
    let secret = || json!({"notionIntegrationToken": "ntn"});
    let link = format!("https://www.notion.so/moi/Racine-{ID}?v=1");
    let d = run("notionPage", json!({"pageId": link}), secret(), &base)
        .await
        .unwrap();
    assert_eq!(
        d[0].page_content,
        "# Racine\n\n## Plan\n\n- un\n  - dedans\n- [x] fait\n| a | b |\n\nFille"
    );
    assert_eq!(d[1].page_content, "# Fille");
    assert_eq!(
        (&d[0].metadata["Etat"], &d[0].metadata["title"]),
        (&json!("Fini"), &json!("Racine"))
    );
    let d = run("notionDB", json!({"databaseId": ID}), secret(), &base)
        .await
        .unwrap();
    assert_eq!(
        d[0].page_content,
        "Name: Ligne\nEtat: Fini\nQuand: 2026-01-01\nTotal: 3\n\n# Ligne"
    );
    let q = sent(&log).into_iter().find(|s| s.method == "POST").unwrap();
    assert_eq!(
        (q.header("notion-version"), q.header("authorization")),
        ("2022-06-28", "Bearer ntn")
    );
    let e = run("notionPage", json!({"pageId": "../users"}), secret(), &base).await;
    assert!(e.unwrap_err().to_string().contains("is not the ID"));
}

#[tokio::test]
async fn any_api() {
    let (base, log) = fake(|s| match s.path.as_str() {
        "/page" => {
            axum::response::Html("<title>T</title><body><p>Texte</p></body>").into_response()
        }
        "/bin" => vec![0u8, 1].into_response(),
        _ => ok(json!({"a": s.json()["q"], "n": 1})),
    })
    .await;
    let conf = json!({"method": "POST", "url": format!("{base}/x?key=secret"), "headers": "{\"X-A\": \"b\"}", "body": {"q": "é"}});
    let d = run("apiLoader", conf, json!({}), "").await.unwrap();
    assert_eq!(d[0].page_content, "{\n  \"a\": \"é\",\n  \"n\": 1\n}");
    assert_eq!(d[0].metadata["source"], json!(format!("{base}/x")));
    assert_eq!(
        (sent(&log)[0].header("x-a"), sent(&log)[0].method.as_str()),
        ("b", "POST")
    );
    let d = run(
        "apiLoader",
        json!({"url": format!("{base}/page")}),
        json!({}),
        "",
    )
    .await
    .unwrap();
    assert_eq!(
        (d[0].page_content.as_str(), &d[0].metadata["title"]),
        ("Texte", &json!("T"))
    );
    for (conf, why) in [
        (json!({"url": format!("{base}/bin")}), "not a text"),
        (json!({"url": "file:///etc/passwd"}), "invalid URL"),
        (json!({"url": base, "headers": "[1]"}), "Headers must be"),
        (json!({"url": base, "caFile": "x"}), "certificate"),
        (
            json!({"url": base, "headers": {"bad name": "x"}}),
            "not valid",
        ),
    ] {
        let e = run("apiLoader", conf, json!({}), "")
            .await
            .unwrap_err()
            .to_string();
        assert!(e.contains(why), "{e}");
    }
}

#[tokio::test]
async fn search_engines() {
    let (base, log) = fake(|s| match s.path.as_str() {
        "/res/v1/web/search" => ok(json!({"web": {"results": [{"title": "T", "url": "https://a", "description": "un <strong>mot</strong>", "extra_snippets": ["plus"]}]}})),
        _ if s.arg("q") == "rien" => ok(json!({"error": "Invalid key abcdefgh"})),
        _ => ok(json!({"answer_box": {"answer": "42"}, "organic_results": [{"title": "R", "link": "https://b", "snippet": "extrait"}]})),
    })
    .await;
    let d = run(
        "braveSearchApiLoader",
        json!({"query": "x"}),
        json!({"braveApiKey": "k"}),
        &base,
    )
    .await
    .unwrap();
    assert_eq!(
        (d[0].page_content.as_str(), &d[0].metadata["source"]),
        ("T\n\nun mot\n\nplus", &json!("https://a"))
    );
    assert_eq!(sent(&log)[0].header("x-subscription-token"), "k");
    let secret = json!({"serpApiKey": "abcdefgh", "searchApiKey": "abcdefgh"});
    let d = run("serpApi", json!({"query": "x"}), secret.clone(), &base)
        .await
        .unwrap();
    assert_eq!(texts(&d), ["42", "R\n\nextrait"]);
    let e = run("serpApi", json!({"query": "rien"}), secret.clone(), &base).await;
    assert_eq!(e.unwrap_err().to_string(), "SerpApi: Invalid key ***");
    let conf =
        json!({"query": "x", "customParameters": {"engine": "bing", "api_key": "autre", "num": 5}});
    run("searchApi", conf, secret.clone(), &base).await.unwrap();
    let q = sent(&log).pop().unwrap();
    assert_eq!(
        (
            q.path.as_str(),
            q.arg("engine").as_str(),
            q.arg("num").as_str(),
            q.arg("api_key").as_str()
        ),
        ("/api/v1/search", "bing", "5", "abcdefgh")
    );
    assert!(run("searchApi", json!({}), secret, &base).await.is_err());
}

#[tokio::test]
async fn fire_crawl_modes() {
    let polls = Arc::new(Mutex::new(0));
    let (base, log) = fake(move |s| {
        let p = |n: u32| json!({"markdown": format!("page {n}"), "metadata": {"title": "T", "sourceURL": format!("https://a/{n}")}});
        match (s.method.as_str(), s.path.as_str()) {
            ("POST", "/v2/crawl") => ok(json!({"success": true, "id": "job"})),
            ("GET", "/v2/crawl/job") if s.arg("skip") == "1" => ok(json!({"status": "completed", "data": [p(2)]})),
            ("GET", "/v2/crawl/job") => {
                let mut n = polls.lock().unwrap();
                *n += 1;
                if *n < 3 {
                    ok(json!({"status": "scraping", "data": []}))
                } else {
                    // Another server in the answer never receives the key.
                    ok(json!({"status": "completed", "data": [p(1)], "next": "https://elsewhere.example/v2/crawl/job?skip=1"}))
                }
            }
            ("POST", "/v2/scrape") if s.json()["formats"][0]["type"] == "json" => ok(json!({"success": true, "data": {"json": {"prix": 3}, "metadata": {}}})),
            ("POST", "/v2/scrape") => ok(json!({"success": true, "data": p(1)})),
            ("POST", "/v2/search") => ok(json!({"success": true, "data": {"web": [{"title": "S", "url": "https://s", "description": "court"}]}})),
            _ => no(404, json!({})),
        }
    })
    .await;
    let secret = json!({"firecrawlApiToken": "fc", "firecrawlApiUrl": base});
    let run = |v: Value| run("fireCrawl", v, secret.clone(), "");
    let d = run(json!({"crawlerType": "crawl", "url": "https://a", "limit": "20", "includePaths": "blog/.*, news/.*"})).await.unwrap();
    assert_eq!(texts(&d), ["page 1", "page 2"]);
    let b = sent(&log)[0].json();
    assert_eq!(
        (&b["limit"], &b["includePaths"]),
        (&json!(20), &json!(["blog/.*", "news/.*"]))
    );
    let d = run(json!({"crawlerType": "scrape", "url": "https://a, https://b?x=1,2", "onlyMainContent": true, "excludeTags": "nav"})).await.unwrap();
    assert_eq!(d.len(), 2);
    let b = sent(&log).pop().unwrap().json();
    assert_eq!(
        b,
        json!({"url": "https://b/?x=1,2", "formats": ["markdown"], "onlyMainContent": true, "excludeTags": ["nav"]})
    );
    let d = run(json!({"crawlerType": "extract", "url": "https://a", "extractPrompt": "prix"}))
        .await
        .unwrap();
    assert_eq!(
        (d[0].page_content.as_str(), &d[0].metadata["source"]),
        ("{\n  \"prix\": 3\n}", &json!("https://a/"))
    );
    let d = run(json!({"crawlerType": "search", "searchQuery": "q", "searchCountry": "fr"}))
        .await
        .unwrap();
    assert_eq!(
        (d[0].page_content.as_str(), &d[0].metadata["source"]),
        ("court", &json!("https://s"))
    );
    assert_eq!(sent(&log).pop().unwrap().json()["country"], "FR");
}

#[tokio::test]
async fn other_crawlers() {
    let (base, log) = fake(|s| match (s.method.as_str(), s.path.as_str()) {
        ("POST", "/v2/acts/apify~website-content-crawler/runs") => ok(json!({"data": {"id": "r1", "status": "RUNNING"}})),
        ("GET", "/v2/actor-runs/r1") => ok(json!({"data": {"id": "r1", "status": "SUCCEEDED", "defaultDatasetId": "ds"}})),
        ("GET", "/v2/datasets/ds/items") => ok(json!([{"url": "https://a", "text": "brut", "markdown": "# md", "metadata": {"title": "T"}}])),
        ("POST", "/crawl") => ok(json!([{"content": "un", "url": "https://a", "status": 200}, {"content": null, "error": "blocked"}])),
        ("POST", "/scrape") => ok(json!([{"content": "", "error": "blocked"}])),
        ("POST", "/v1/queries") if s.json()["parse"] == true => ok(json!({"results": [{"content": {"title": "Produit"}, "url": "https://z"}]})),
        ("POST", "/v1/queries") => ok(json!({"results": [{"content": "<title>P</title><p>corps</p>", "url": "https://z"}]})),
        _ => no(404, json!({})),
    })
    .await;
    let conf = json!({"urls": "https://a, https://b", "maxCrawlPages": 9, "additionalInput": "{\"proxy\": 1}"});
    let d = run(
        "apifyWebsiteContentCrawler",
        conf,
        json!({"apifyApiToken": "ap"}),
        &base,
    )
    .await
    .unwrap();
    assert_eq!(texts(&d), ["# md"]);
    let b = sent(&log)[0].json();
    assert_eq!(
        (
            b["startUrls"].as_array().unwrap().len(),
            &b["maxCrawlPages"],
            &b["proxy"],
            &b["crawlerType"]
        ),
        (2, &json!(9), &json!(1), &json!("playwright:firefox"))
    );

    let secret = || json!({"spiderApiKey": "sp"});
    let conf =
        json!({"mode": "crawl", "url": "https://a", "limit": 0, "params": {"anti_bot": true}});
    assert_eq!(
        texts(
            &run("spiderDocumentLoaders", conf, secret(), &base)
                .await
                .unwrap()
        ),
        ["un"]
    );
    let b = sent(&log).pop().unwrap().json();
    assert_eq!((&b["limit"], &b["anti_bot"]), (&json!(25), &json!(true)));
    let e = run(
        "spiderDocumentLoaders",
        json!({"mode": "scrape", "url": "https://a"}),
        secret(),
        &base,
    )
    .await;
    assert_eq!(e.unwrap_err().to_string(), "Spider: blocked");

    let secret = || json!({"username": "u", "password": "p"});
    let d = run(
        "oxylabs",
        json!({"query": "https://z", "render": true}),
        secret(),
        &base,
    )
    .await
    .unwrap();
    assert_eq!(
        (d[0].page_content.as_str(), &d[0].metadata["title"]),
        ("corps", &json!("P"))
    );
    let b = sent(&log).pop().unwrap().json();
    assert_eq!(
        (&b["url"], &b["render"]),
        (&json!("https://z"), &json!("html"))
    );
    let d = run(
        "oxylabs",
        json!({"query": "B07", "source": "amazon_product", "parse": true}),
        secret(),
        &base,
    )
    .await
    .unwrap();
    assert!(d[0].page_content.contains("Produit"));
    assert_eq!(sent(&log).pop().unwrap().json()["query"], "B07");
}

#[tokio::test]
async fn gitbook_map_of_maps() {
    let (base, _) = fake(|s| {
        let host = format!("http://{}", s.header("host"));
        match s.path.as_str() {
            "/doc/sitemap.xml" => format!("<sitemapindex><loc>{host}/doc/sitemap-pages.xml</loc></sitemapindex>").into_response(),
            "/doc/sitemap-pages.xml" => format!("<urlset><loc>{host}/doc/a</loc><loc>{host}/doc/a</loc><loc>https://other.example/x</loc><loc>{host}/doc/gone</loc></urlset>").into_response(),
            "/doc/a" => axum::response::Html("<title>A</title><nav>menu</nav><main><h1>Page A</h1></main>").into_response(),
            "/doc" => axum::response::Html("<p>sans main</p>").into_response(),
            _ => no(404, json!({})),
        }
    })
    .await;
    let conf = |all: bool| json!({"webPath": format!("{base}/doc"), "shouldLoadAllPaths": all});
    assert_eq!(
        texts(&run("gitbook", conf(true), json!({}), "").await.unwrap()),
        ["# Page A"]
    );
    assert_eq!(
        texts(&run("gitbook", conf(false), json!({}), "").await.unwrap()),
        ["sans main"]
    );
}

#[tokio::test]
async fn s3_objects_and_folders() {
    let (base, log) = fake(|s| match s.path.as_str() {
        "/seau/" if s.arg("continuation-token").is_empty() => "<ListBucketResult><Contents><Key>doc/a &amp; b.txt</Key></Contents><Contents><Key>doc/x.bin</Key></Contents><NextContinuationToken>t/2=</NextContinuationToken></ListBucketResult>".into_response(),
        "/seau/" => "<ListBucketResult><Contents><Key>doc/c.csv</Key></Contents></ListBucketResult>".into_response(),
        "/seau/doc/a%20%26%20b.txt" => "bonjour".into_response(),
        "/seau/doc/c.csv" => "n\n1".into_response(),
        _ => (StatusCode::FORBIDDEN, "<Error><Message>Access Denied</Message></Error>").into_response(),
    })
    .await;
    let secret = || json!({"awsKey": "AKID", "awsSecret": "very-secret"});
    let conf = |more: Value| {
        let mut c = json!({"bucketName": "seau", "region": "eu-west-3", "serverUrl": base});
        c.as_object_mut().unwrap().extend(m(more));
        c
    };
    let d = run("s3Directory", conf(json!({"prefix": "doc/"})), secret(), "")
        .await
        .unwrap();
    assert_eq!(texts(&d), ["bonjour", "n: 1"]);
    assert_eq!(d[0].metadata["source"], "s3://seau/doc/a & b.txt");
    let q = sent(&log);
    assert_eq!(
        (
            q[0].arg("prefix").as_str(),
            q[1].arg("continuation-token").as_str()
        ),
        ("doc/", "t/2=")
    );
    assert!(q[0].header("authorization").contains(
        "/eu-west-3/s3/aws4_request, SignedHeaders=host;x-amz-content-sha256;x-amz-date"
    ));
    let d = run("S3", conf(json!({"keyName": "doc/c.csv"})), secret(), "")
        .await
        .unwrap();
    assert_eq!(texts(&d), ["n: 1"]);
    for (key, why) in [
        ("no.txt", "S3: Access Denied"),
        ("a.bin", "not supported"),
        ("../a.txt", "not valid"),
    ] {
        let e = run("S3", conf(json!({"keyName": key})), secret(), "").await;
        let e = e.unwrap_err().to_string();
        assert!(e.contains(why) && !e.starts_with("403"), "{e}");
    }
}

#[tokio::test]
async fn google_files_and_sheets() {
    const DOC: &str = "application/vnd.google-apps.document";
    let (base, log) = fake(|s| {
        let f = |id: &str, name: &str, mime: &str| json!({"id": id, "name": name, "mimeType": mime, "webViewLink": format!("https://drive/{id}")});
        match s.path.as_str() {
            "/drive/v3/files" => match s.arg("q").as_str() {
                "'racine' in parents and trashed = false" if s.arg("pageToken").is_empty() => ok(json!({"files": [f("d1", "Note", DOC), f("sub", "Sous", "application/vnd.google-apps.folder")], "nextPageToken": "p2"})),
                "'racine' in parents and trashed = false" => ok(json!({"files": [f("i1", "photo.png", "image/png"), f("t1", "LISEZ", "text/plain")]})),
                "'sub' in parents and trashed = false" => ok(json!({"files": [f("c1", "v.csv", "text/csv")]})),
                q if q.contains("spreadsheet") => ok(json!({"files": [f("s1", "Budget", "x")]})),
                _ => ok(json!({"files": []})),
            },
            "/drive/v3/files/d1/export" if s.arg("mimeType") == "text/markdown" => "# Note".into_response(),
            "/drive/v3/files/t1" if s.arg("alt") == "media" => "lisez".into_response(),
            "/drive/v3/files/c1" if s.arg("alt") == "media" => "n\n1".into_response(),
            "/drive/v3/files/t1" => ok(f("t1", "LISEZ", "text/plain")),
            "/v4/spreadsheets/s1" => ok(json!({"properties": {"title": "Budget"}, "sheets": [{"properties": {"sheetId": 0, "title": "L'an 1"}}, {"properties": {"sheetId": 5, "title": "Vide"}}]})),
            "/v4/spreadsheets/s1/values/%27L%27%27an%201%27%21B2%3AC4" => ok(json!({"range": "'L''an 1'!B2:C4", "values": [["Mois", "Total"], ["Mai", "3"], [], ["Juin"]]})),
            "/v4/spreadsheets/s1/values/%27L%27%27an%201%27" => ok(json!({"range": "'L''an 1'!A1:B2", "values": [["a", 1]]})),
            _ => no(404, json!({"error": {"message": "nothing here"}})),
        }
    })
    .await;
    let secret = || json!({"access_token": "ya29"});
    let conf = |sub: bool| json!({"folderId": "racine", "includeSubfolders": sub, "fileTypes": [DOC, "text/plain"]});
    let d = run("googleDrive", conf(true), secret(), &base)
        .await
        .unwrap();
    assert_eq!(texts(&d), ["# Note", "lisez", "n: 1"]);
    assert_eq!(
        (&d[0].metadata["source"], &d[0].metadata["fileName"]),
        (&json!("https://drive/d1"), &json!("Note"))
    );
    assert!(
        sent(&log)
            .iter()
            .all(|s| s.header("authorization") == "Bearer ya29")
    );
    assert_eq!(
        run("googleDrive", conf(false), secret(), &base)
            .await
            .unwrap()
            .len(),
        2
    );
    let d = run(
        "googleDrive",
        json!({"selectedFiles": "[\"t1\"]"}),
        secret(),
        &base,
    )
    .await
    .unwrap();
    assert_eq!(texts(&d), ["lisez"]);
    let e = run("googleDrive", conf(true), json!({"clientId": "c"}), &base).await;
    assert!(e.unwrap_err().to_string().contains("Authenticate"));

    let conf = json!({"spreadsheetIds": ["s1"], "sheetNames": "L'an 1", "range": "B2:C4"});
    let d = run("googleSheets", conf, secret(), &base).await.unwrap();
    assert_eq!(texts(&d), ["Mois: Mai\nTotal: 3", "Mois: Juin"]);
    assert_eq!(
        (&d[1].metadata["row"], &d[1].metadata["spreadsheet"]),
        (&json!(5), &json!("Budget"))
    );
    let conf = json!({"spreadsheetIds": ["s1"], "sheetNames": "L'an 1", "includeHeaders": false});
    assert_eq!(
        texts(&run("googleSheets", conf, secret(), &base).await.unwrap()),
        ["a | 1"]
    );
    let conf = json!({"spreadsheetIds": ["s1"], "sheetNames": "Autre"});
    assert!(run("googleSheets", conf, secret(), &base).await.is_err());

    let (none, key) = (Map::new(), m(secret()));
    let s = Service::new("googleSheets", &none, &key, Some(&base)).unwrap();
    let l = storage::choices(&s, "googleSheets").await.unwrap();
    assert_eq!((l[0].0.as_str(), l[0].1.as_str()), ("Budget", "s1"));
}

#[tokio::test]
async fn unstructured_elements() {
    let (base, log) = fake(|_| ok(json!([{"type": "Title", "text": "Titre", "metadata": {"page_number": 1}}, {"type": "Text", "text": "Corps", "metadata": {}}]))).await;
    let conf = json!({"unstructuredAPIUrl": format!("{base}/general/v0/general"), "strategy": "fast", "chunkingStrategy": "None", "skipInferTableTypes": "[\"pdf\", \"jpg\"]", "coordinates": false, "sourceIdKey": "doc"});
    let files = [SourceFile {
        name: "a.eml".into(),
        data: b"contenu".to_vec(),
    }];
    let secret = m(json!({"unstructuredAPIKey": "un"}));
    let d = read("unstructuredFileLoader", &m(conf), &secret, &files, None)
        .await
        .unwrap();
    assert_eq!(texts(&d), ["Titre", "Corps"]);
    assert_eq!(
        json!(d[0].metadata),
        json!({"category": "Title", "page_number": 1, "source": "a.eml", "doc": "a.eml"})
    );
    let q = &sent(&log)[0];
    let body = String::from_utf8_lossy(&q.body);
    assert_eq!(q.header("unstructured-api-key"), "un");
    assert_eq!(body.matches("name=\"skip_infer_table_types\"").count(), 2);
    assert!(
        body.contains("filename=\"a.eml\"")
            && body.contains("contenu")
            && !body.contains("chunking_strategy")
    );
}
