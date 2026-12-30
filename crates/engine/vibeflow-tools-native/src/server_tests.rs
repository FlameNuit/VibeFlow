//! Built-in and hosted MCP servers, against a local fake service.

use crate::servers::{BRAVE, BROWSERLESS, GITHUB, PIPEDREAM, POSTGRES};
use crate::{TERADATA, THINKING, ToolEnv, hosted_server, server_catalog, server_tools};
use axum::Router;
use axum::body::to_bytes;
use axum::extract::Request;
use serde_json::{Map, Value, json};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use vibeflow_node_api::runtime::{CancellationToken, Tool, ToolCallContext};

type Seen = Arc<Mutex<Vec<(String, Value, String)>>>;

/// Records the requests; `answer` gives the status and the body from the path and the query.
async fn service(answer: fn(&str, usize) -> (u16, Value)) -> (String, Seen) {
    let seen = Seen::default();
    let log = seen.clone();
    let app = Router::new().fallback(move |req: Request| {
        let log = log.clone();
        async move {
            let (p, body) = req.into_parts();
            let body = to_bytes(body, 1 << 20).await.unwrap();
            let uri = p.uri.to_string();
            let key = p.headers.get("x-subscription-token");
            let n = {
                let mut all = log.lock().unwrap();
                all.push((
                    uri.clone(),
                    serde_json::from_slice(&body).unwrap_or_default(),
                    key.map_or("", |k| k.to_str().unwrap()).into(),
                ));
                all.len()
            };
            let (status, body) = answer(&uri, n);
            let status = axum::http::StatusCode::from_u16(status).unwrap();
            (status, axum::Json(body))
        }
    });
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    (url, seen)
}

fn map(v: Value) -> Map<String, Value> {
    v.as_object().unwrap().clone()
}

fn env(url: &str) -> ToolEnv {
    let mut e = ToolEnv::new(PathBuf::from("."));
    e.brave_api = url.into();
    e.pipedream_api = url.into();
    e
}

fn brave(url: &str, name: &str) -> Arc<dyn Tool> {
    let secret = map(json!({"braveApiKey": " very-secret "}));
    server_tools(BRAVE, &[name.into()], &secret, &env(url))
        .unwrap()
        .unwrap()
        .remove(0)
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

async fn call(t: &Arc<dyn Tool>, args: Value) -> Result<Value, String> {
    match t.call(args, &ctx()).await {
        Ok(s) => Ok(serde_json::from_str(&s).unwrap_or(json!(s))),
        Err(e) => Err(e.to_string()),
    }
}

fn answers(uri: &str, n: usize) -> (u16, Value) {
    let path = uri.split('?').next().unwrap();
    let body = match path {
        "/res/v1/web/search" if uri.contains("locations") && uri.contains("q=nowhere") => {
            json!({"web": {"results": [{"title": "W", "url": "https://w"}]}})
        }
        "/res/v1/web/search" if uri.contains("locations") => {
            json!({"locations": {"results": [{"id": "p1"}, {"id": "p2"}]}})
        }
        "/res/v1/web/search" => json!({
            "query": {"more_results_available": true},
            "web": {"results": [{"title": "T", "url": "https://t", "description": "D", "profile": {"img": "x"}}]},
            "news": {"results": [{"title": "N", "url": "https://n"}]},
            "summarizer": {"type": "summarizer", "key": "sum-key"}}),
        "/res/v1/local/pois" => {
            json!({"results": [{"id": "p1", "title": "Café", "rating": {"ratingValue": 4.5}, "thumbnail": {}}, {"id": "p2", "title": "Bar"}]})
        }
        "/res/v1/local/descriptions" => {
            json!({"results": [{"id": "p2", "description": "Quiet"}]})
        }
        "/res/v1/images/search" => {
            json!({"results": [{"title": "I", "url": "https://page", "thumbnail": {"src": "t"}, "properties": {"url": "https://i.png", "width": 10, "height": 20}}]})
        }
        "/res/v1/videos/search" => {
            json!({"results": [{"title": "V", "url": "https://v", "video": {"duration": "01:02", "views": 7}}]})
        }
        "/res/v1/news/search" => {
            json!({"results": [{"title": "N", "url": "https://n", "age": "1 hour ago", "breaking": true}]})
        }
        "/res/v1/local/place_search" => {
            json!({"results": [{"id": "x", "title": "Museum", "pictures": []}], "location": {"name": "Paris"}})
        }
        "/res/v1/llm/context" => {
            json!({"grounding": {"generic": [{"url": "https://t", "snippets": ["S"]}]}, "sources": {}})
        }
        "/res/v1/summarizer/search" if n == 1 => json!({"status": "pending"}),
        "/res/v1/summarizer/search" => json!({"status": "complete", "title": "S", "summary": [
            {"type": "token", "data": "Two things"},
            {"type": "inline_reference", "data": {"url": "https://r", "number": 1}},
            {"type": "enum_start", "data": "ol"},
            {"type": "enum_item", "data": {"text": "one"}},
            {"type": "enum_item", "data": {"name": "two"}},
            {"type": "enum_end"},
            {"type": "token", "data": "End."}]}),
        _ => return (404, json!({})),
    };
    (200, body)
}

#[tokio::test]
async fn brave_searches() {
    let (url, seen) = service(answers).await;
    let last = || seen.lock().unwrap().last().unwrap().clone();

    let r = call(
        &brave(&url, "brave_web_search"),
        json!({"query": "rust & co", "goggles": ["a", "b"], "offset": 1, "unknown": "x"}),
    )
    .await
    .unwrap();
    assert_eq!(
        r["web"],
        json!([{"title": "T", "url": "https://t", "description": "D"}])
    );
    assert_eq!(r["news"][0]["title"], "N");
    assert_eq!(r["more_results"], true);
    let (uri, _, key) = last();
    assert_eq!(
        uri,
        "/res/v1/web/search?q=rust+%26+co&count=10&safesearch=moderate&offset=1&goggles=a&goggles=b&result_filter=web%2Cquery&text_decorations=false"
    );
    assert_eq!(key, "very-secret");

    // The filter would hide the key of the summary.
    let r = call(
        &brave(&url, "brave_web_search"),
        json!({"query": "q", "summary": true}),
    )
    .await
    .unwrap();
    assert_eq!(r["summary_key"], "sum-key");
    let uri = last().0;
    assert!(
        uri.contains("summary=true") && !uri.contains("result_filter"),
        "{uri}"
    );

    let r = call(&brave(&url, "brave_image_search"), json!({"query": "q"}))
        .await
        .unwrap();
    assert_eq!(
        r["images"][0]["image"],
        json!({"url": "https://i.png", "width": 10, "height": 20})
    );
    assert_eq!(
        last().0,
        "/res/v1/images/search?q=q&count=50&safesearch=strict"
    );

    let r = call(&brave(&url, "brave_video_search"), json!({"query": "q"}))
        .await
        .unwrap();
    assert_eq!(r["videos"][0]["duration"], "01:02");

    let r = call(&brave(&url, "brave_news_search"), json!({"query": "q"}))
        .await
        .unwrap();
    assert_eq!(r["news"][0]["breaking"], true);
    assert_eq!(
        last().0,
        "/res/v1/news/search?q=q&count=20&safesearch=moderate&freshness=pd"
    );

    let place = brave(&url, "brave_place_search");
    let r = call(&place, json!({"location": "paris", "radius": 500}))
        .await
        .unwrap();
    assert_eq!(r["places"], json!([{"id": "x", "title": "Museum"}]));
    assert!(
        call(&place, json!({}))
            .await
            .unwrap_err()
            .contains("required")
    );

    let r = call(&brave(&url, "brave_llm_context"), json!({"query": "q"}))
        .await
        .unwrap();
    assert_eq!(r["grounding"]["generic"][0]["snippets"][0], "S");
}

#[tokio::test]
async fn brave_places_and_summary() {
    let (url, seen) = service(answers).await;
    let local = brave(&url, "brave_local_search");
    let r = call(&local, json!({"query": "coffee"})).await.unwrap();
    assert_eq!(
        r["places"],
        json!([{"id": "p1", "title": "Café", "rating": {"ratingValue": 4.5}},
            {"id": "p2", "title": "Bar", "description": "Quiet"}])
    );
    let uris: Vec<String> = seen.lock().unwrap().iter().map(|s| s.0.clone()).collect();
    assert!(uris.contains(&"/res/v1/local/pois?ids=p1&ids=p2".to_string()));
    let r = call(&local, json!({"query": "nowhere"})).await.unwrap();
    assert!(r["note"].is_string() && r["web"][0]["title"] == "W", "{r}");

    let (url, seen) = service(answers).await;
    let r = call(&brave(&url, "brave_summarizer"), json!({"key": "sum-key"}))
        .await
        .unwrap();
    assert_eq!(
        r["summary"],
        "Two things [1](https://r)\n1. one\n2. two\nEnd."
    );
    // The first answer was not ready.
    assert_eq!(seen.lock().unwrap().len(), 2);
}

#[tokio::test]
async fn brave_errors_do_not_show_the_key() {
    let (url, _) = service(|_, n| match n {
        1 => (
            422,
            json!({"error": {"detail": "bad value for very-secret"}}),
        ),
        2 => (429, json!({})),
        _ => (302, json!({})),
    })
    .await;
    let t = brave(&url, "brave_web_search");
    let e = call(&t, json!({"query": "q"})).await.unwrap_err();
    assert!(
        e.contains("422") && e.contains("bad value for ***") && !e.contains("very-secret"),
        "{e}"
    );
    let e = call(&t, json!({"query": "q"})).await.unwrap_err();
    assert!(e.contains("too many requests"), "{e}");
    assert!(call(&t, json!({"query": "q"})).await.is_err());
    let e = call(&t, json!({"query": " "})).await.unwrap_err();
    assert!(e.contains("query is required"), "{e}");
    let none = server_tools(BRAVE, &["brave_web_search".into()], &Map::new(), &env(&url));
    let e = call(&none.unwrap().unwrap()[0], json!({"query": "q"})).await;
    assert!(e.unwrap_err().contains("no API key"));
}

#[test]
fn contract_of_the_built_in_servers() {
    let e = env("");
    let names = |node: &str| -> Vec<String> {
        let all = server_catalog(node, &Map::new(), &e).unwrap();
        for t in &all {
            let s = t.schema();
            for r in s["required"].as_array().unwrap() {
                assert!(s["properties"][r.as_str().unwrap()].is_object(), "{r}");
            }
            assert!(!t.description().is_empty());
        }
        all.iter().map(|t| t.name()).collect()
    };
    assert_eq!(
        names(BRAVE),
        [
            "brave_web_search",
            "brave_local_search",
            "brave_place_search",
            "brave_video_search",
            "brave_image_search",
            "brave_news_search",
            "brave_summarizer",
            "brave_llm_context"
        ]
    );
    assert_eq!(names(POSTGRES), ["query"]);
    assert_eq!(names(THINKING), ["sequentialthinking"]);
    assert!(server_catalog("customMCP", &Map::new(), &e).is_none());
    let r = server_tools(POSTGRES, &["drop".into()], &Map::new(), &e).unwrap();
    assert!(r.is_err());
    let r = server_tools(POSTGRES, &["query".into()], &Map::new(), &e).unwrap();
    assert_eq!(r.unwrap()[0].name(), "postgreSQL__query");
}

#[tokio::test]
async fn thoughts_are_counted() {
    let t = server_catalog(THINKING, &Map::new(), &env(""))
        .unwrap()
        .remove(0);
    let one =
        json!({"thought": "a", "nextThoughtNeeded": true, "thoughtNumber": 1, "totalThoughts": 2});
    let r = call(&t, one.clone()).await.unwrap();
    assert_eq!(
        r,
        json!({"thoughtNumber": 1, "totalThoughts": 2, "nextThoughtNeeded": true, "branches": [], "thoughtHistoryLength": 1})
    );
    let r = call(&t, json!({"thought": "b", "nextThoughtNeeded": "false", "thoughtNumber": "5", "totalThoughts": 2, "branchFromThought": 1, "branchId": "x"}))
        .await
        .unwrap();
    assert_eq!(
        r,
        json!({"thoughtNumber": 5, "totalThoughts": 5, "nextThoughtNeeded": false, "branches": ["x"], "thoughtHistoryLength": 2})
    );
    for k in ["thought", "nextThoughtNeeded", "thoughtNumber"] {
        let mut a = one.clone();
        a.as_object_mut().unwrap().remove(k);
        assert!(call(&t, a).await.unwrap_err().contains(k));
    }
}

#[tokio::test]
async fn addresses_of_the_hosted_servers() {
    let e = env("");
    let at = async |node: &str, config: Value, secret: Value| {
        hosted_server(node, &map(config), &map(secret), &e)
            .await
            .unwrap()
            .map_err(|e| e.to_string())
    };
    let auth = |h: &crate::servers::Hosted| h.1.get("Authorization").cloned();

    let r = at(GITHUB, json!({}), json!({"accessToken": "t"}))
        .await
        .unwrap();
    assert_eq!(r.0, "https://api.githubcopilot.com/mcp/");
    assert_eq!(auth(&r).unwrap(), "Bearer t");
    for u in [
        "https://octocorp.ghe.com/",
        "https://copilot-api.octocorp.ghe.com",
    ] {
        let r = at(
            GITHUB,
            json!({"githubEnterpriseUrl": u}),
            json!({"accessToken": "t"}),
        )
        .await;
        assert_eq!(r.unwrap().0, "https://copilot-api.octocorp.ghe.com/mcp");
    }
    for u in ["http://octocorp.ghe.com", "octocorp", "https://10.0.0.1"] {
        let r = at(
            GITHUB,
            json!({"githubEnterpriseUrl": u}),
            json!({"accessToken": "t"}),
        )
        .await;
        assert!(r.is_err(), "{u}");
    }
    assert!(at(GITHUB, json!({}), json!({})).await.is_err());

    let r = at(BROWSERLESS, json!({}), json!({"browserlessApiToken": "b"})).await;
    assert_eq!(auth(&r.unwrap()).unwrap(), "Bearer b");

    let url = "http://td:8001/mcp";
    let user = json!({"tdUsername": "ada", "tdPassword": "p:w"});
    let r = at(TERADATA, json!({"mcpUrl": url}), user.clone()).await;
    assert_eq!(auth(&r.unwrap()).unwrap(), "Basic YWRhOnA6dw==");
    let r = at(TERADATA, json!({"mcpUrl": url, "bearerToken": "k"}), user).await;
    assert_eq!(auth(&r.unwrap()).unwrap(), "Bearer k");
    let r = at(TERADATA, json!({"mcpUrl": url}), json!({}))
        .await
        .unwrap();
    assert_eq!((r.0.as_str(), auth(&r)), (url, None));
    assert!(at(TERADATA, json!({}), json!({})).await.is_err());
    assert!(
        hosted_server("customMCP", &Map::new(), &Map::new(), &e)
            .await
            .is_none()
    );
}

#[tokio::test]
async fn pipedream_headers() {
    let (url, seen) = service(|_, n| match n {
        1 => (200, json!({"access_token": "tok", "expires_in": 3600})),
        _ => (401, json!({"error": "invalid_client"})),
    })
    .await;
    let e = env(&url);
    let secret = json!({"clientId": "id", "clientSecret": "very-secret", "projectId": "proj_1", "oauthScopes": "connect:*"});
    let config = |app: &str, user: &str| {
        map(json!({"appSlug": app, "externalUserId": user, "environment": "production"}))
    };
    let at = async |c: Map<String, Value>, s: Value| {
        hosted_server(PIPEDREAM, &c, &map(s), &e)
            .await
            .unwrap()
            .map_err(|e| e.to_string())
    };
    let (address, h) = at(
        config("slack, notion", "<p>ada@example.com</p>"),
        secret.clone(),
    )
    .await
    .unwrap();
    assert_eq!(address, "https://remote.mcp.pipedream.net/v3");
    let expected = [
        ("Authorization", "Bearer tok"),
        ("x-pd-project-id", "proj_1"),
        ("x-pd-environment", "production"),
        ("x-pd-external-user-id", "ada@example.com"),
        ("x-pd-app-slug", "slack,notion"),
        ("x-pd-tool-mode", "tools-only"),
    ];
    assert_eq!(h.len(), expected.len());
    for (k, v) in expected {
        assert_eq!(h[k], v);
    }
    assert_eq!(
        seen.lock().unwrap()[0].1,
        json!({"grant_type": "client_credentials", "client_id": "id", "client_secret": "very-secret", "scope": "connect:*"})
    );
    let r = at(config("slack", "ada"), secret.clone())
        .await
        .unwrap_err();
    assert!(
        r.contains("invalid_client") && !r.contains("very-secret"),
        "{r}"
    );
    for (app, user) in [
        ("", "ada"),
        ("Slack!", "ada"),
        ("slack", ""),
        ("slack", "a\nb"),
        ("slack", "{{$vars.x}}"),
    ] {
        assert!(at(config(app, user), secret.clone()).await.is_err());
    }
    assert!(
        at(config("slack", "ada"), json!({"clientId": "id"}))
            .await
            .is_err()
    );
    // Nothing was asked for a wrong configuration.
    assert_eq!(seen.lock().unwrap().len(), 2);
}

fn postgres(url: &str, max: usize) -> Arc<dyn Tool> {
    let mut e = env("");
    e.max_output = max;
    server_catalog(POSTGRES, &map(json!({"postgresUrl": url})), &e)
        .unwrap()
        .remove(0)
}

#[tokio::test]
async fn postgres_refuses_what_is_not_a_reading() {
    // Nothing listens there: a refused statement does not even open a connection.
    let t = postgres("postgresql://ada:very-secret@127.0.0.1:1/db", 1000);
    for sql in [
        "DELETE FROM t",
        "/* a /* b */ SELECT */ drop table t",
        "-- SELECT\nCOPY t TO PROGRAM 'x'",
        "DO $$ BEGIN END $$",
        "COMMIT",
        "(update t set a = 1)",
        "/* SELECT",
        " ; ",
    ] {
        let e = call(&t, json!({"sql": sql})).await.unwrap_err();
        assert!(
            e.contains("refused") || e.contains("required"),
            "{sql}: {e}"
        );
    }
    let e = call(&t, json!({"sql": "select 1"})).await.unwrap_err();
    assert!(
        e.contains("cannot be reached") && !e.contains("very-secret"),
        "{e}"
    );
    let e = call(&postgres("very-secret", 1000), json!({"sql": "select 1"}))
        .await
        .unwrap_err();
    assert!(e.contains("not valid") && !e.contains("very-secret"), "{e}");
}

/// Needs a database where tables may be created: `PG_TEST_URL`.
#[tokio::test]
#[ignore = "needs a PostgreSQL server"]
async fn postgres_reads_and_never_writes() {
    use sqlx::{Connection, Executor};
    let url = std::env::var("PG_TEST_URL").unwrap();
    let mut db = sqlx::PgConnection::connect(&url).await.unwrap();
    db.execute(
        "DROP TABLE IF EXISTS vf_mcp; CREATE TABLE vf_mcp (id int, name text, price numeric(9,2), at timestamptz, tags text[], extra jsonb, empty text);
         INSERT INTO vf_mcp SELECT i, 'n' || i, i + 0.10, '2026-01-02 03:04:05Z', ARRAY['a','b'], '{\"k\": 1}', NULL FROM generate_series(1, 200) i;
         CREATE OR REPLACE FUNCTION vf_write() RETURNS int LANGUAGE plpgsql AS $$ BEGIN DELETE FROM vf_mcp; RETURN 1; END $$;
         CREATE OR REPLACE FUNCTION vf_unlock() RETURNS int LANGUAGE plpgsql AS $$ BEGIN SET TRANSACTION READ WRITE; DELETE FROM vf_mcp; RETURN 1; END $$",
    )
    .await
    .unwrap();
    let t = postgres(&url, 100_000);
    let sql = async |s: &str| call(&t, json!({ "sql": s })).await;

    let r = sql("-- first\nSELECT * FROM vf_mcp ORDER BY id DESC LIMIT 2 ; ")
        .await
        .unwrap();
    assert_eq!(
        r[0],
        json!({"id": 200, "name": "n200", "price": 200.10, "at": "2026-01-02T03:04:05+00:00", "tags": ["a", "b"], "extra": {"k": 1}, "empty": null})
    );
    assert_eq!(r[1]["id"], 199);
    assert_eq!(sql("SELECT 1 WHERE false").await.unwrap(), json!([]));
    assert_eq!(
        sql("WITH a AS (SELECT 7 AS n) SELECT n FROM a -- end")
            .await
            .unwrap(),
        json!([{"n": 7}])
    );
    assert_eq!(
        sql("VALUES (1), (2)").await.unwrap(),
        json!([{"column1": 1}, {"column1": 2}])
    );
    assert_eq!(
        sql("SHOW transaction_read_only").await.unwrap(),
        json!(["on"])
    );
    assert!(
        sql("EXPLAIN SELECT * FROM vf_mcp").await.unwrap()[0]
            .as_str()
            .unwrap()
            .contains("Scan")
    );
    assert!(
        sql("EXPLAIN (FORMAT JSON) SELECT 1").await.unwrap()[0]
            .as_str()
            .unwrap()
            .contains("Plan")
    );

    for bad in [
        "SELECT 1; DELETE FROM vf_mcp",
        "SELECT 1) AS x; COMMIT; DELETE FROM vf_mcp; SELECT (1",
        "SHOW transaction_read_only; COMMIT; DELETE FROM vf_mcp",
        "WITH d AS (DELETE FROM vf_mcp RETURNING *) SELECT * FROM d",
        "EXPLAIN ANALYZE DELETE FROM vf_mcp",
        "SELECT vf_write()",
        "SELECT vf_unlock()",
        "SELECT set_config('transaction_read_only', 'off', true), vf_write()",
        "SELECT nothing FROM nowhere",
    ] {
        let e = sql(bad).await.unwrap_err();
        println!("{bad} -> {e}");
        assert!(
            e.starts_with("query: ") && !e.contains("reached"),
            "{bad}: {e}"
        );
    }
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM vf_mcp")
        .fetch_one(&mut db)
        .await
        .unwrap();
    assert_eq!(n, 200);

    let r = call(&postgres(&url, 500), json!({"sql": "SELECT * FROM vf_mcp"}))
        .await
        .unwrap();
    let r = r.as_str().unwrap();
    assert!(r.contains("[truncated after 4 rows"), "{r}");
    db.execute("DROP FUNCTION vf_write; DROP FUNCTION vf_unlock; DROP TABLE vf_mcp")
        .await
        .unwrap();
}
