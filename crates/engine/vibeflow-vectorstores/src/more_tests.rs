//! The databases added for the agentflows, against local servers that play their part.

use super::tests::{A, B, Fake, STORE, close, map, points};
use super::*;
use mongodb::bson::{Bson, Document, doc};
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};

fn db(name: &str, config: Value, secret: Value) -> Collection {
    open(name, &map(config), &map(secret)).unwrap()
}

fn refusal(name: &str, config: Value, secret: Value) -> String {
    let c = open(name, &map(config), &map(secret));
    c.err().expect("a refusal").0
}

#[test]
fn wrong_configurations() {
    let key = json!({"dbEndPoint": "http://a", "applicationToken": "t"});
    let e = refusal("Astra", json!({"astraCollection": "a-b"}), key.clone());
    assert!(e.contains("letters, digits"), "{e}");
    let c = json!({"astraCollection": "a", "similarityMetric": "l2"});
    assert!(refusal("Astra", c, key).contains("Similarity Metric"));
    for name in [
        "Astra",
        "couchbase",
        "mongoDBAtlas",
        "redis",
        "supabase",
        "upstash",
        "vectara",
    ] {
        let c = json!({"astraCollection": "a", "indexName": "i"});
        assert!(refusal(name, c, json!({})).contains("credential"), "{name}");
    }
    let c = json!({"host": "http://a", "indexUid": "a", "semanticRatio": 2});
    assert!(refusal("meilisearch", c, json!({})).contains("between 0 and 1"));
    let c = json!({"host": "a", "database": "d", "tableName": "a`b"});
    assert!(refusal("singlestore", c, json!({})).contains("letters, digits"));
    let c = json!({"bucketName": "a`b", "scopeName": "s", "collectionName": "c", "indexName": "i"});
    let secret = json!({"connectionString": "couchbase://a"});
    assert!(refusal("couchbase", c, secret.clone()).contains("Bucket Name"));
}

#[test]
fn lengths_and_scores() {
    assert_eq!(unit(&[3.0, 4.0]), [0.6, 0.8]);
    assert_eq!(unit(&[0.0, 0.0]), [0.0, 0.0]);
    assert_eq!((uncentred(1.0), uncentred(0.5)), (1.0, 0.0));
}

#[tokio::test]
async fn astra() {
    let s = Fake::new(|_, b| {
        let command = b.as_object().unwrap().keys().next().unwrap().as_str();
        (200, match command {
            "findCollections" => json!({"status": {"collections": [
                {"name": "docs", "options": {"vector": {"dimension": 2, "metric": "cosine"}}},
                {"name": "dot", "options": {"vector": {"dimension": 2, "metric": "dot_product"}}},
                {"name": "plain", "options": {}},
            ]}}),
            // Nothing is left after the second call.
            "deleteMany" if b["deleteMany"]["filter"]["_id"]["$in"][0] == "many" => {
                static CALLS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
                let n = CALLS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                json!({"status": {"deletedCount": 20, "moreData": n == 0}})
            }
            "find" => json!({"data": {"documents": [{"_id": A, "$similarity": 0.9}, {"_id": B, "$similarity": 0.5}]}}),
            "insertMany" if b["insertMany"]["documents"][0]["content"] == "bad" => {
                json!({"errors": [{"message": "Document size limitation violated"}]})
            }
            _ => json!({"status": {"ok": 1}}),
        })
    })
    .await;
    let secret = json!({"dbEndPoint": s.url, "applicationToken": "AstraCS:x"});
    let open = |c: &str| db("Astra", json!({"astraCollection": c}), secret.clone());

    open("fresh").prepare(3).await.unwrap();
    let calls = s.take();
    assert_eq!(calls[0].at, "POST /api/json/v1/default_keyspace");
    assert_eq!(calls[0].headers["token"], "AstraCS:x");
    assert_eq!(
        calls[1].body["createCollection"],
        json!({"name": "fresh", "options": {"vector": {"dimension": 3, "metric": "cosine"}, "indexing": {"allow": [OWNER]}}})
    );
    let e = open("dot").prepare(2).await.unwrap_err().0;
    assert!(e.contains("dot_product"), "{e}");
    let e = open("plain").prepare(2).await.unwrap_err().0;
    assert!(e.contains("no vector"), "{e}");
    s.take();

    let docs = open("docs");
    docs.prepare(2).await.unwrap();
    s.take();
    docs.write(&points()).await.unwrap();
    let calls = s.take();
    assert_eq!(calls.len(), 2, "what remains is deleted first");
    assert_eq!(calls[1].at, "POST /api/json/v1/default_keyspace/docs");
    let d = &calls[1].body["insertMany"]["documents"][0];
    assert_eq!((&d["_id"], &d[OWNER]), (&json!(A), &json!(STORE)));
    assert_eq!(d["metadata"]["loc_lines_from"], 1);

    let mut bad = points();
    bad[0].content = "bad".into();
    let e = docs.write(&bad).await.unwrap_err().0;
    assert!(e.contains("size limitation"), "{e}");
    s.take();

    close(
        &docs.find(STORE, &[1.0, 0.0], "", 5).await.unwrap(),
        &[(A, 0.8), (B, 0.0)],
    );
    let f = &s.last().body["find"];
    assert_eq!(f["filter"], json!({OWNER: STORE}));
    assert_eq!(f["options"]["limit"], 5);

    docs.remove(&["many".into()]).await.unwrap();
    // The size, then as many deletions as needed.
    assert_eq!(s.take().len(), 3);
}

#[tokio::test]
async fn upstash() {
    let s = Fake::new(|at, _| match at {
        "GET /info" => (
            200,
            json!({"result": {"dimension": 2, "similarityFunction": "COSINE"}}),
        ),
        "POST /query" => (
            200,
            json!({"result": [{"id": A, "score": 0.95}, {"id": B, "score": 0.5}]}),
        ),
        "DELETE /delete" => (200, json!({"result": {"deleted": 1}})),
        _ => (200, json!({"result": "Success"})),
    })
    .await;
    let secret = json!({"UPSTASH_VECTOR_REST_URL": s.url, "UPSTASH_VECTOR_REST_TOKEN": "t"});
    let c = json!({"upstashMetadataFilter": "source = 'a.md' OR source = 'b.md'"});
    let index = db("upstash", c, secret);
    index.prepare(2).await.unwrap();
    assert_eq!(s.last().headers["authorization"], "Bearer t");
    let e = index.prepare(3).await.unwrap_err().0;
    assert!(e.contains("2 dimensions"), "{e}");

    index.write(&points()).await.unwrap();
    let b = s.last().body;
    assert_eq!(b[0]["data"], "premier");
    assert_eq!(b[0]["metadata"][OWNER], STORE);

    close(
        &index.find(STORE, &[1.0, 0.0], "", 2).await.unwrap(),
        &[(A, 0.9), (B, 0.0)],
    );
    assert_eq!(
        s.last().body["filter"],
        "vibeflow_store = 'store-1' AND (source = 'a.md' OR source = 'b.md')"
    );
    index.remove(&[A.into()]).await.unwrap();
    let c = s.last();
    assert_eq!(
        (c.at.as_str(), c.body),
        ("DELETE /delete", json!({"ids": [A]}))
    );
}

#[tokio::test]
async fn meilisearch() {
    let polls = Arc::new(Mutex::new(0));
    let count = polls.clone();
    let s = Fake::new(move |at, _| match at {
        "GET /indexes/fresh/settings/embedders" => (404, json!({"code": "index_not_found"})),
        "GET /indexes/docs/settings/embedders" => (
            200,
            json!({EMBEDDER: {"source": "userProvided", "dimensions": 2}}),
        ),
        "GET /indexes/other/settings/embedders" => (200, json!({})),
        "GET /tasks/7" => {
            let mut n = count.lock().unwrap();
            *n += 1;
            let state = if *n % 2 == 1 {
                "processing"
            } else {
                "succeeded"
            };
            (200, json!({"status": state}))
        }
        "GET /tasks/8" => (
            200,
            json!({"status": "failed", "error": {"message": "wrong vector"}}),
        ),
        a if a.ends_with("/search") => (200, json!({"hits": [{"id": A, "_rankingScore": 0.75}]})),
        a if a.ends_with("/delete-batch") => (202, json!({"taskUid": 8})),
        _ => (202, json!({"taskUid": 7})),
    })
    .await;
    const EMBEDDER: &str = "vibeflow";
    let secret = json!({"meilisearchSearchApiKey": "search", "meilisearchAdminApiKey": "admin"});
    let open = |uid: &str, more: Value| {
        let mut c = map(json!({"host": s.url, "indexUid": uid}));
        c.extend(map(more));
        db("meilisearch", Value::Object(c), secret.clone())
    };
    open("fresh", json!({})).prepare(2).await.unwrap();
    let calls = s.take();
    assert_eq!(calls[1].at, "PATCH /indexes/fresh/settings");
    assert_eq!(calls[1].headers["authorization"], "Bearer admin");
    assert_eq!(calls[1].body["embedders"][EMBEDDER]["dimensions"], 2);
    // The end of the change is awaited.
    assert_eq!(calls.len(), 4);
    let e = open("other", json!({})).prepare(2).await.unwrap_err().0;
    assert!(e.contains("not made by VibeFlow"), "{e}");
    s.take();

    let docs = open("docs", json!({}));
    docs.write(&points()).await.unwrap();
    let c = &s.take()[0];
    assert_eq!(c.at, "POST /indexes/docs/documents?primaryKey=id");
    assert_eq!(c.body[0]["_vectors"][EMBEDDER], json!([1.0, 0.0]));
    let e = docs.remove(&[A.into()]).await.unwrap_err().0;
    assert_eq!(e, "Meilisearch: wrong vector");

    let q = [1.0, 0.0];
    let found = docs.find(STORE, &q, "hello", 3).await.unwrap();
    close(&found, &[(A, 0.5)]);
    let b = s.last().body;
    assert_eq!(b["hybrid"]["semanticRatio"], 1.0);
    assert!(b["q"].is_null());
    assert_eq!(b["filter"], json!(["vibeflow_store = \"store-1\""]));

    // With words, the score of the server is kept.
    let c = json!({"semanticRatio": "0.4", "searchFilter": "metadata.source = 'a.md'"});
    let found = open("docs", c).find(STORE, &q, "hello", 3).await.unwrap();
    close(&found, &[(A, 0.75)]);
    let b = s.last().body;
    assert_eq!(
        (&b["q"], &b["filter"][1]),
        (&json!("hello"), &json!("metadata.source = 'a.md'"))
    );
}

#[tokio::test]
async fn supabase() {
    let s = Fake::new(|at, _| match at {
        a if a.contains("/missing") => (404, json!({"message": "Could not find the table"})),
        "POST /rest/v1/rpc/match_documents" => {
            (200, json!([{"id": A, "content": "x", "similarity": 0.7}]))
        }
        _ => (200, json!([])),
    })
    .await;
    let open = |table: &str| {
        let c = json!({"supabaseProjUrl": s.url, "tableName": table, "supabaseMetadataFilter": {"source": "a.md"}});
        db("supabase", c, json!({"supabaseApiKey": "key"}))
    };
    let e = open("missing").prepare(1536).await.unwrap_err().0;
    assert!(e.contains("vector(1536)") && e.contains("uuid"), "{e}");
    s.take();
    let docs = open("documents");
    docs.prepare(2).await.unwrap();
    let c = s.last();
    assert_eq!(c.headers["apikey"], "key");
    assert_eq!(c.headers["authorization"], "Bearer key");
    docs.write(&points()).await.unwrap();
    let c = s.last();
    assert_eq!(c.at, "POST /rest/v1/documents?on_conflict=id");
    assert!(
        c.headers["prefer"]
            .to_str()
            .unwrap()
            .contains("merge-duplicates")
    );
    assert_eq!(c.body[1]["metadata"][OWNER], STORE);
    close(
        &docs.find(STORE, &[1.0, 0.0], "", 4).await.unwrap(),
        &[(A, 0.7)],
    );
    assert_eq!(
        s.last().body,
        json!({"query_embedding": [1.0, 0.0], "match_count": 4, "filter": {"source": "a.md", OWNER: STORE}})
    );
    docs.remove(&[A.into(), B.into()]).await.unwrap();
    assert_eq!(
        s.last().at,
        format!("DELETE /rest/v1/documents?id=in.({A},{B})")
    );
}

#[tokio::test]
async fn singlestore() {
    let s = Fake::new(|at, b| {
        let sql = b["sql"].as_str().unwrap_or("");
        let rows = |r: Value| (200, json!({"results": [{"rows": r}]}));
        if at.ends_with("/exec") {
            return match sql.contains("broken") {
                true => (400, json!("Error 1064: syntax")),
                false => (200, json!({"rowsAffected": 1})),
            };
        }
        if sql.contains("information_schema") {
            return match b["args"][1].as_str() {
                Some("fresh") => rows(json!([])),
                Some("other") => rows(json!([{"name": "id"}])),
                _ => rows(json!([{"name": "id"}, {"name": "content"}, {"name": "vector"}, {"name": "metadata"}])),
            };
        }
        if sql.contains("LENGTH") {
            return rows(json!([{"size": 8}]));
        }
        rows(json!([{"id": B, "score": 0.1}, {"id": A, "score": 0.6}]))
    })
    .await;
    let open = |table: &str| {
        let c = json!({"host": s.url, "database": "rag", "tableName": table});
        db("singlestore", c, json!({"user": "u", "password": "p"}))
    };
    open("fresh").prepare(2).await.unwrap();
    let c = s.last();
    assert_eq!(c.at, "POST /api/v2/exec");
    assert_eq!(c.headers["authorization"], "Basic dTpw");
    assert_eq!(c.body["database"], "rag");
    assert!(
        c.body["sql"]
            .as_str()
            .unwrap()
            .starts_with("CREATE TABLE IF NOT EXISTS `fresh`")
    );
    let e = open("other").prepare(2).await.unwrap_err().0;
    assert!(e.contains("no column named vector"), "{e}");
    let e = open("docs").prepare(3).await.unwrap_err().0;
    assert!(e.contains("2 dimensions"), "{e}");
    let e = open("broken").write(&points()).await.unwrap_err().0;
    assert!(e.contains("syntax"), "{e}");
    s.take();

    let mut p = points();
    p[0].vector = vec![3.0, 4.0];
    open("docs").write(&p).await.unwrap();
    let b = s.last().body;
    assert_eq!(b["args"].as_array().unwrap().len(), 8);
    assert_eq!(b["args"][2], "[0.6,0.8]");
    // The server refuses more than 1 MB at once.
    p[0].content = "x".repeat(500_000);
    p[1].content = "y".repeat(500_000);
    open("docs").write(&p).await.unwrap();
    assert_eq!(s.take().len(), 2);

    let found = open("docs").find(STORE, &[2.0, 0.0], "", 2).await.unwrap();
    close(&found, &[(A, 0.6), (B, 0.1)]);
    let b = s.last().body;
    assert_eq!(b["args"], json!(["[1,0]", STORE]));
    open("docs").remove(&[A.into(), B.into()]).await.unwrap();
    let b = s.last().body;
    assert!(b["sql"].as_str().unwrap().ends_with("WHERE id IN (?, ?)"));
}

#[tokio::test]
async fn vectara() {
    let s = Fake::new(|at, _| match at {
        "GET /v2/corpora/none" => (404, json!({"messages": ["unknown"]})),
        a if a.starts_with("DELETE") => (404, json!({})),
        "POST /v2/query" => (
            200,
            json!({"search_results": [{"document_id": A, "score": 0.8, "text": "premier"}]}),
        ),
        a if a.starts_with("POST") => (201, json!({"id": A})),
        _ => (200, json!({"key": "docs"})),
    })
    .await;
    let open = |corpus: &str| {
        let c = json!({"vectaraUrl": s.url, "filter": "doc.lang = 'fr'", "lambda": 0.025});
        db("vectara", c, json!({"apiKey": "k", "corpusID": corpus}))
    };
    let e = open("none").prepare(2).await.unwrap_err().0;
    assert!(e.contains("Create the corpus none"), "{e}");
    let docs = open("docs");
    docs.prepare(2).await.unwrap();
    assert_eq!(s.last().headers["x-api-key"], "k");
    docs.write(&points()).await.unwrap();
    let calls = s.take();
    let sent = calls.iter().find(|c| c.body["id"] == A).unwrap();
    assert_eq!(sent.at, "POST /v2/corpora/docs/documents");
    assert_eq!(sent.body["document_parts"], json!([{"text": "premier"}]));
    assert_eq!(calls.len(), 4);
    let found = docs.find(STORE, &[1.0], "where is it?", 3).await.unwrap();
    close(&found, &[(A, 0.8)]);
    let b = s.last().body;
    assert_eq!(b["query"], "where is it?");
    assert_eq!(
        b["search"]["corpora"][0]["metadata_filter"],
        "doc.lang = 'fr'"
    );
}

#[tokio::test]
async fn couchbase() {
    let url: Arc<Mutex<String>> = Arc::default();
    let own = url.clone();
    let s = Fake::new(move |at, b| match at {
        "GET /pools/default/nodeServices" => {
            let port: u16 = own.lock().unwrap().rsplit_once(':').unwrap().1.parse().unwrap();
            (200, json!({"nodesExt": [{"services": {"mgmt": 1}}, {"hostname": "127.0.0.1", "services": {"n1ql": port, "fts": port}}]}))
        }
        "GET /api/bucket/b/scope/s/index/fresh" => (400, json!({"error": "rest_index: index not found", "status": "fail"})),
        "GET /api/bucket/b/scope/s/index/docs" => (200, json!({"status": "ok", "indexDef": {"params": {"mapping": {"types": {"s.c": {"properties": {
            "embedding": {"fields": [{"type": "vector", "dims": 2}]}}}}}}}})),
        "GET /api/bucket/b/scope/s/index/secret" => (403, json!({"error": "forbidden: not found"})),
        "POST /query/service" if b["statement"].as_str().unwrap().starts_with("DELETE") => {
            (404, json!({"status": "fatal", "errors": [{"code": 12003, "msg": "Keyspace not found"}]}))
        }
        "POST /query/service" => (200, json!({"status": "success", "results": []})),
        a if a.ends_with("/query") => (200, json!({"hits": [{"id": A, "score": 0.42}]})),
        _ => (200, json!({"status": "ok"})),
    })
    .await;
    *url.lock().unwrap() = s.url.clone();
    let open = |index: &str| {
        let c = json!({"bucketName": "b", "scopeName": "s", "collectionName": "c", "indexName": index, "couchbaseMetadataFilter": {"match": "a.md", "field": "metadata.source"}});
        let secret = json!({"connectionString": s.url, "username": "u", "password": "p"});
        db("couchbase", c, secret)
    };
    open("fresh").prepare(2).await.unwrap();
    let c = s.last();
    assert_eq!(c.at, "PUT /api/bucket/b/scope/s/index/fresh");
    let kind = &c.body["params"]["mapping"]["types"]["s.c"]["properties"];
    assert_eq!(kind["embedding"]["fields"][0]["dims"], 2);
    assert_eq!(kind[OWNER]["fields"][0]["analyzer"], "keyword");
    let e = open("secret").exists().await.unwrap_err().0;
    assert!(e.contains("refused the credential"), "{e}");
    s.take();

    let docs = open("docs");
    docs.prepare(2).await.unwrap();
    // The services are asked once.
    docs.write(&points()).await.unwrap();
    let calls = s.take();
    assert_eq!(calls.len(), 3);
    let b = &calls[2].body;
    assert_eq!(
        b["statement"],
        "UPSERT INTO `b`.`s`.`c` (KEY, VALUE) VALUES (?, ?), (?, ?)"
    );
    assert_eq!(b["args"][0], A);
    assert_eq!(b["args"][1][OWNER], STORE);
    close(
        &docs.find(STORE, &[2.0, 0.0], "", 3).await.unwrap(),
        &[(A, 0.42)],
    );
    let knn = &s.last().body["knn"][0];
    assert_eq!(knn["vector"], json!([1.0, 0.0]));
    assert_eq!(
        knn["filter"]["conjuncts"][0],
        json!({"term": STORE, "field": OWNER})
    );
    let e = docs.remove(&[A.into()]).await.unwrap_err().0;
    assert!(
        e.contains("Couchbase") && e.contains("Keyspace not found"),
        "{e}"
    );
}

// ------------------------------------------------------------------ Redis

type Commands = Arc<Mutex<Vec<Vec<Vec<u8>>>>>;

/// Server that speaks the protocol of Redis: `answer` gives the raw answer of a command.
async fn redis_server(
    answer: impl Fn(&[String]) -> String + Clone + Send + Sync + 'static,
) -> (String, Commands) {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("redis://{}", l.local_addr().unwrap());
    let log: Commands = Arc::default();
    let all = log.clone();
    tokio::spawn(async move {
        while let Ok((s, _)) = l.accept().await {
            tokio::spawn(redis_client(s, answer.clone(), all.clone()));
        }
    });
    (url, log)
}

async fn redis_client(s: TcpStream, answer: impl Fn(&[String]) -> String, log: Commands) {
    let (r, mut w) = s.into_split();
    let mut r = BufReader::new(r);
    let mut line = String::new();
    while r.read_line(&mut line).await.is_ok_and(|n| n > 0) {
        let n: usize = line.trim()[1..].parse().unwrap();
        let mut parts = vec![];
        for _ in 0..n {
            line.clear();
            r.read_line(&mut line).await.unwrap();
            let mut b = vec![0; line.trim()[1..].parse::<usize>().unwrap() + 2];
            r.read_exact(&mut b).await.unwrap();
            b.truncate(b.len() - 2);
            parts.push(b);
        }
        line.clear();
        let texts: Vec<String> = parts
            .iter()
            .map(|p| String::from_utf8_lossy(p).into_owned())
            .collect();
        if !texts[0].eq_ignore_ascii_case("client") {
            log.lock().unwrap().push(parts);
        }
        if w.write_all(answer(&texts).as_bytes()).await.is_err() {
            return;
        }
    }
}

fn bulk(s: &str) -> String {
    format!("${}\r\n{s}\r\n", s.len())
}

fn array(items: &[String]) -> String {
    format!("*{}\r\n{}", items.len(), items.concat())
}

#[tokio::test]
async fn redis() {
    let (url, log) = redis_server(|c| match (c[0].to_uppercase().as_str(), c.get(1)) {
        ("FT.INFO", Some(i)) if i == "fresh" => "-ERR Unknown index name\r\n".into(),
        ("FT.INFO", Some(i)) if i == "plain" => "-ERR unknown command 'FT.INFO'\r\n".into(),
        ("FT.INFO", _) => {
            let of = |l: &[&str]| array(&l.iter().map(|s| bulk(s)).collect::<Vec<_>>());
            let owner = of(&["identifier", OWNER, "attribute", OWNER, "type", "TAG"]);
            let vector = array(
                &[
                    "identifier",
                    "content_vector",
                    "attribute",
                    "content_vector",
                    "type",
                    "VECTOR",
                    "algorithm",
                    "HNSW",
                    "dim",
                ]
                .iter()
                .map(|s| bulk(s))
                .chain([":2\r\n".to_string()])
                .collect::<Vec<_>>(),
            );
            array(&[
                bulk("index_name"),
                bulk("docs"),
                bulk("attributes"),
                array(&[owner, vector]),
            ])
        }
        ("FT.SEARCH", _) => {
            let row = |d: &str| array(&[bulk("distance"), bulk(d)]);
            array(&[
                ":2\r\n".into(),
                bulk(&format!("doc:docs:{A}")),
                row("0.1"),
                bulk(&format!("doc:docs:{B}")),
                row("1.25"),
            ])
        }
        ("DEL" | "HSET", _) => ":1\r\n".into(),
        _ => "+OK\r\n".into(),
    })
    .await;
    let open = |index: &str| {
        db(
            "redis",
            json!({"indexName": index}),
            json!({"redisUrl": url}),
        )
    };
    let take = || std::mem::take(&mut *log.lock().unwrap());
    let texts = |c: &[Vec<u8>]| -> Vec<String> {
        c.iter()
            .map(|p| String::from_utf8_lossy(p).into_owned())
            .collect()
    };
    open("fresh").prepare(2).await.unwrap();
    let c = texts(take().last().unwrap()).join(" ");
    assert_eq!(
        c,
        "FT.CREATE fresh ON HASH PREFIX 1 doc:fresh: SCHEMA content TEXT vibeflow_store TAG content_vector VECTOR HNSW 6 TYPE FLOAT32 DIM 2 DISTANCE_METRIC COSINE"
    );
    let e = open("plain").exists().await.unwrap_err().0;
    assert!(e.contains("Redis Stack"), "{e}");
    let docs = open("docs");
    let e = docs.prepare(5).await.unwrap_err().0;
    assert!(e.contains("2 dimensions"), "{e}");
    take();

    docs.write(&points()).await.unwrap();
    let all = take();
    assert_eq!(all.len(), 2);
    assert_eq!(texts(&all[0])[1], format!("doc:docs:{A}"));
    // One float after the other, little endian.
    assert_eq!(all[0].last().unwrap(), &[0, 0, 128, 63, 0, 0, 0, 0]);

    close(
        &docs.find(STORE, &[1.0, 0.0], "", 2).await.unwrap(),
        &[(A, 0.9), (B, -0.25)],
    );
    let c = texts(take().last().unwrap());
    assert_eq!(
        c[2],
        "(@vibeflow_store:{store\\-1})=>[KNN $k @content_vector $vector AS distance]"
    );
    docs.remove(&[A.into()]).await.unwrap();
    assert_eq!(
        texts(take().last().unwrap()),
        ["DEL".to_string(), format!("doc:docs:{A}")]
    );

    let gone =
        json!({"redisCacheHost": "127.0.0.1", "redisCachePort": 1, "redisCachePwd": "sec/ret"});
    let c = db("redis", json!({"indexName": "a"}), gone);
    let e = c.exists().await.unwrap_err().0;
    assert!(e.contains("unavailable") && !e.contains("ret"), "{e}");
}

// ------------------------------------------------------------------ MongoDB

type Seen = Arc<Mutex<Vec<Document>>>;

/// Server that speaks the protocol of MongoDB (OP_MSG, and OP_QUERY for the first greeting).
async fn mongo_server(
    answer: impl Fn(&Document) -> Document + Clone + Send + Sync + 'static,
) -> (String, Seen) {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!(
        "mongodb://{}/?directConnection=true",
        l.local_addr().unwrap()
    );
    let seen: Seen = Arc::default();
    let all = seen.clone();
    tokio::spawn(async move {
        while let Ok((s, _)) = l.accept().await {
            tokio::spawn(mongo_client(s, answer.clone(), all.clone()));
        }
    });
    (url, seen)
}

async fn mongo_client(mut s: TcpStream, answer: impl Fn(&Document) -> Document, seen: Seen) {
    let int = |b: &[u8]| i32::from_le_bytes(b[..4].try_into().unwrap());
    let mut head = [0; 16];
    while s.read_exact(&mut head).await.is_ok() {
        let mut b = vec![0; int(&head) as usize - 16];
        s.read_exact(&mut b).await.unwrap();
        let old = int(&head[12..]) == 2004;
        let mut c = Document::new();
        if old {
            // Flags, name of the collection, two numbers, command.
            let end = 4 + b[4..].iter().position(|x| *x == 0).unwrap();
            c = Document::from_reader(&b[end + 9..]).unwrap();
        } else {
            let mut at = 4;
            while at < b.len() {
                let size = int(&b[at + 1..]) as usize;
                if b[at] == 0 {
                    c.extend(Document::from_reader(&b[at + 1..]).unwrap());
                    at += 1 + size;
                    continue;
                }
                // A list sent apart from the command.
                let name_end = at + 5 + b[at + 5..].iter().position(|x| *x == 0).unwrap();
                let name = String::from_utf8_lossy(&b[at + 5..name_end]).into_owned();
                let (mut list, mut p) = (vec![], name_end + 1);
                while p < at + 1 + size {
                    list.push(Bson::Document(Document::from_reader(&b[p..]).unwrap()));
                    p += int(&b[p..]) as usize;
                }
                c.insert(name, list);
                at += 1 + size;
            }
        }
        let greeting = ["hello", "isMaster", "ismaster"]
            .iter()
            .any(|k| c.contains_key(k));
        let reply = if greeting {
            doc! {"ok": 1, "ismaster": true, "helloOk": true, "maxWireVersion": 21, "minWireVersion": 0,
            "maxBsonObjectSize": 16_777_216, "maxMessageSizeBytes": 48_000_000, "maxWriteBatchSize": 100_000}
        } else {
            seen.lock().unwrap().push(c.clone());
            answer(&c)
        };
        let mut body = vec![];
        if old {
            body.extend([0; 16]);
            body.extend(1i32.to_le_bytes());
        } else {
            body.extend([0; 5]);
        }
        reply.to_writer(&mut body).unwrap();
        let mut out = vec![];
        for n in [
            16 + body.len() as i32,
            1,
            int(&head[4..]),
            if old { 1 } else { 2013 },
        ] {
            out.extend(n.to_le_bytes());
        }
        out.extend(body);
        if s.write_all(&out).await.is_err() {
            return;
        }
    }
}

#[tokio::test]
async fn mongodb_atlas() {
    let made = Arc::new(Mutex::new(0));
    let (url, seen) = mongo_server(move |c| {
        let cursor = |rows: Vec<Document>| doc! {"ok": 1, "cursor": {"id": 0i64, "ns": "rag.docs", "firstBatch": rows}};
        let index = |queryable: bool, filters: &[&str]| {
            let mut fields = vec![doc! {"type": "vector", "path": "embedding", "numDimensions": 2, "similarity": "cosine"}];
            fields.extend(filters.iter().map(|f| doc! {"type": "filter", "path": *f}));
            doc! {"name": "i", "queryable": queryable, "latestDefinition": {"fields": fields}}
        };
        if c.contains_key("aggregate") {
            let stage = c.get_array("pipeline").unwrap()[0].as_document().unwrap();
            if stage.contains_key("$vectorSearch") {
                return cursor(vec![doc! {"_id": A, "score": 0.9}, doc! {"_id": B, "score": 0.5}]);
            }
            let name = stage.get_document("$listSearchIndexes").unwrap().get_str("name").unwrap();
            return match name {
                "poor" => cursor(vec![index(true, &[OWNER])]),
                "docs" => cursor(vec![index(true, &[OWNER, "source"])]),
                _ => {
                    // Missing, then being built, then ready.
                    let mut n = made.lock().unwrap();
                    *n += 1;
                    cursor(if *n == 1 { vec![] } else { vec![index(*n > 2, &[OWNER])] })
                }
            };
        }
        if c.contains_key("listCollections") {
            return cursor(vec![]);
        }
        if c.contains_key("delete") {
            return doc! {"ok": 1, "n": 0, "writeErrors": [{"index": 0, "code": 13, "errmsg": "not authorized"}]};
        }
        doc! {"ok": 1, "n": 2}
    })
    .await;
    let open = |index: &str| {
        let c = json!({"databaseName": "rag", "collectionName": "docs", "indexName": index, "mongoMetadataFilter": {"source": "a.md"}});
        db("mongoDBAtlas", c, json!({"mongoDBConnectUrl": url}))
    };
    let take = || std::mem::take(&mut *seen.lock().unwrap());
    open("fresh").prepare(2).await.unwrap();
    let calls = take();
    assert!(
        calls
            .iter()
            .any(|c| c.get_str("create").is_ok_and(|n| n == "docs"))
    );
    let c = calls
        .iter()
        .find(|c| c.contains_key("createSearchIndexes"))
        .unwrap();
    let text = c.to_string();
    assert!(
        text.contains("\"numDimensions\": 2") && text.contains("\"path\": \"source\""),
        "{text}"
    );
    let e = open("poor").prepare(2).await.unwrap_err().0;
    assert!(e.contains("Add the field source"), "{e}");
    take();

    let docs = open("docs");
    docs.prepare(2).await.unwrap();
    docs.write(&points()).await.unwrap();
    let c = take().pop().unwrap();
    assert_eq!(c.get_str("$db").unwrap(), "rag");
    let u = c.get_array("updates").unwrap()[0].as_document().unwrap();
    assert_eq!(u.get_document("q").unwrap(), &doc! {"_id": A});
    let d = u.get_document("u").unwrap();
    assert_eq!(d.get_str("text").unwrap(), "premier");
    assert_eq!(d.get_str("source").unwrap(), "a.md");
    assert_eq!(d.get_str(OWNER).unwrap(), STORE);

    close(
        &docs.find(STORE, &[1.0, 0.0], "", 2).await.unwrap(),
        &[(A, 0.8), (B, 0.0)],
    );
    let c = take().pop().unwrap();
    let stage = c.get_array("pipeline").unwrap()[0].as_document().unwrap();
    let search = stage.get_document("$vectorSearch").unwrap();
    assert_eq!(
        search.get_document("filter").unwrap(),
        &doc! {"$and": [{OWNER: STORE}, {"source": "a.md"}]}
    );
    let e = docs.remove(&[A.into()]).await.unwrap_err().0;
    assert_eq!(e, "MongoDB: not authorized");
}
