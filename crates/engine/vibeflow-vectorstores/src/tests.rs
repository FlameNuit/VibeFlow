use super::*;
use axum::Router;
use axum::body::Bytes;
use axum::http::{HeaderMap, Method, StatusCode, Uri};
use std::sync::{Arc, Mutex};

pub(crate) const A: &str = "11111111-1111-8111-8111-111111111111";
pub(crate) const B: &str = "22222222-2222-8222-8222-222222222222";
pub(crate) const STORE: &str = "store-1";

pub(crate) fn map(v: Value) -> Map<String, Value> {
    v.as_object().cloned().unwrap_or_default()
}

pub(crate) fn points() -> Vec<Point> {
    let p = |id: &str, vector: [f32; 2], content: &str| Point {
        id: id.into(),
        store: STORE.into(),
        vector: vector.into(),
        content: content.into(),
        metadata: map(
            json!({"source": "a.md", "loc": {"lines": {"from": 1}}, "tags": ["x"], "none": null}),
        ),
    };
    vec![
        p(A, [1.0, 0.0], "premier"),
        p(B, [0.0, 1.0], "deuxième \"cité\""),
    ]
}

#[derive(Debug, Clone)]
pub(crate) struct Call {
    /// `METHOD /path?query`
    pub(crate) at: String,
    pub(crate) headers: HeaderMap,
    pub(crate) body: Value,
}

/// Server that answers with `answer`, and keeps what it receives.
pub(crate) struct Fake {
    pub(crate) url: String,
    calls: Arc<Mutex<Vec<Call>>>,
}

impl Fake {
    pub(crate) async fn new(
        answer: impl Fn(&str, &Value) -> (u16, Value) + Clone + Send + Sync + 'static,
    ) -> Self {
        let calls: Arc<Mutex<Vec<Call>>> = Arc::default();
        let log = calls.clone();
        let app = Router::new().fallback(
            async move |m: Method, u: Uri, headers: HeaderMap, b: Bytes| {
                let text = String::from_utf8_lossy(&b);
                // Several lines are kept as a list.
                let lines = headers
                    .get("content-type")
                    .is_some_and(|t| t == "application/x-ndjson");
                let body = if lines {
                    text.lines()
                        .map(|l| serde_json::from_str::<Value>(l).expect("JSON lines"))
                        .collect()
                } else {
                    serde_json::from_str(&text).unwrap_or_default()
                };
                let at = format!("{m} {u}");
                let (status, v) = answer(&at, &body);
                log.lock().unwrap().push(Call { at, headers, body });
                (StatusCode::from_u16(status).unwrap(), v.to_string())
            },
        );
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", l.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(l, app).await });
        Self { url, calls }
    }

    /// Calls received since the last time.
    pub(crate) fn take(&self) -> Vec<Call> {
        std::mem::take(&mut self.calls.lock().unwrap())
    }
    pub(crate) fn last(&self) -> Call {
        self.take().pop().expect("a call")
    }
    pub(crate) fn paths(&self) -> Vec<String> {
        self.take().into_iter().map(|c| c.at).collect()
    }
}

pub(crate) fn close(hits: &[Hit], wanted: &[(&str, f32)]) {
    assert_eq!(hits.len(), wanted.len(), "{hits:?}");
    for (h, (id, score)) in hits.iter().zip(wanted) {
        assert_eq!(h.id, *id);
        assert!((h.score - score).abs() < 1e-4, "{hits:?}");
    }
}

#[test]
fn the_identity_ignores_the_search_fields() {
    let id = |v: Value| identity("qdrant", &map(v));
    let a = id(json!({"qdrantServerUrl": "http://a", "qdrantCollection": "c"}));
    let same = json!({"qdrantCollection": "c", "qdrantServerUrl": "http://a", "topK": 3, "qdrantFilter": "{}", "contentPayloadKey": ""});
    assert_eq!(a, id(same));
    assert_ne!(
        a,
        id(json!({"qdrantServerUrl": "http://a", "qdrantCollection": "d"}))
    );
    assert_ne!(
        a,
        identity(
            "chroma",
            &map(json!({"qdrantServerUrl": "http://a", "qdrantCollection": "c"}))
        )
    );
}

#[test]
fn wrong_configurations_are_refused() {
    let none = Map::new();
    let why = |name: &str, c: Value| open(name, &map(c), &none).err().map(|e| e.0);
    let refused = |name: &str, c: Value, part: &str| {
        let e = why(name, c).expect("an error");
        assert!(e.contains(part), "{e}");
    };
    refused("nothing", json!({}), "Unknown vector store");
    refused(
        "qdrant",
        json!({"qdrantCollection": "c"}),
        "Qdrant Server URL is required",
    );
    refused(
        "qdrant",
        json!({"qdrantCollection": "c", "qdrantServerUrl": "file:///etc"}),
        "http://",
    );
    refused(
        "qdrant",
        json!({"qdrantCollection": "..", "qdrantServerUrl": "http://a"}),
        "not valid",
    );
    refused(
        "chroma",
        json!({"collectionName": "c", "chromaMetadataFilter": "{"}),
        "not valid JSON",
    );
    refused(
        "chroma",
        json!({"collectionName": "c", "chromaMetadataFilter": "[1]"}),
        "must be a JSON object",
    );
    refused(
        "weaviate",
        json!({"weaviateHost": "a", "weaviateIndex": "x) { y"}),
        "capital letter",
    );
    refused(
        "elasticsearch",
        json!({"indexName": "c"}),
        "needs a credential",
    );
}

#[tokio::test]
async fn names_of_postgres_tables() {
    let open = |table: &str| {
        let c = json!({"host": "127.0.0.1", "port": 1, "database": "d", "tableName": table});
        open("postgres", &map(c), &Map::new())
    };
    assert!(open("rag.documents_2").is_ok());
    for bad in ["a;b", "a\"b", "a.b.c", "a b", "a."] {
        assert!(open(bad).is_err(), "{bad}");
    }
    let e = open("documents").unwrap().exists().await.unwrap_err();
    assert!(e.0.contains("PostgreSQL is unavailable"), "{e}");
}

#[tokio::test]
async fn unavailable_servers() {
    let c =
        map(json!({"qdrantCollection": "c", "qdrantServerUrl": "http://127.0.0.1:1/secret-path"}));
    let db = open("qdrant", &c, &Map::new()).unwrap();
    let e = db.exists().await.unwrap_err().0;
    assert!(e.starts_with("Qdrant is unavailable"), "{e}");
    assert!(!e.contains("secret-path"), "{e}");

    let s = Fake::new(|_, _| (401, json!({"status": {"error": "key sk-123 is wrong"}}))).await;
    let c = map(json!({"qdrantCollection": "c", "qdrantServerUrl": s.url}));
    let db = open("qdrant", &c, &map(json!({"qdrantApiKey": "sk-123"}))).unwrap();
    let e = db.exists().await.unwrap_err().0;
    assert!(e.contains("refused the credential"), "{e}");
    assert!(!e.contains("sk-123"), "{e}");
}

#[tokio::test]
async fn qdrant() {
    let s = Fake::new(|at, _| {
        match at {
            "GET /collections/mes%20docs" => (404, json!({"status": {"error": "Not found"}})),
            "GET /collections/ready" => (200, json!({"result": {"config": {"params": {"vectors": {"size": 2, "distance": "Cosine"}}}}})),
            "GET /collections/euclid" => (200, json!({"result": {"config": {"params": {"vectors": {"size": 2, "distance": "Euclid"}}}}})),
            a if a.ends_with("/points/query") => (200, json!({"result": {"points": [{"id": B, "score": 0.2}, {"id": A, "score": 0.9}]}})),
            _ => (200, json!({"result": true, "status": "ok"})),
        }
    })
    .await;
    let key = map(json!({"qdrantApiKey": "k"}));
    let db = |name: &str, more: Value| {
        let mut c = map(json!({"qdrantCollection": name, "qdrantServerUrl": s.url}));
        c.extend(map(more));
        open("qdrant", &c, &key).unwrap()
    };

    let settings = json!({"qdrantCollectionConfiguration": "{\"on_disk_payload\": true}"});
    db("mes docs", settings).prepare(2).await.unwrap();
    let calls = s.take();
    assert_eq!(calls[0].headers["api-key"], "k");
    assert_eq!(calls[1].at, "PUT /collections/mes%20docs");
    assert_eq!(
        calls[1].body,
        json!({"on_disk_payload": true, "vectors": {"size": 2, "distance": "Cosine"}})
    );
    assert_eq!(calls[2].at, "PUT /collections/mes%20docs/index?wait=true");

    let ready = db("ready", json!({"qdrantFilter": {"must_not": []}}));
    ready.prepare(2).await.unwrap();
    assert!(
        ready
            .prepare(3)
            .await
            .unwrap_err()
            .0
            .contains("2 dimensions")
    );
    let e = db("euclid", json!({})).prepare(2).await.unwrap_err();
    assert!(e.0.contains("Euclid"), "{e}");

    s.take();
    ready.write(&points()).await.unwrap();
    let c = s.last();
    assert_eq!(c.at, "PUT /collections/ready/points?wait=true");
    let p = &c.body["points"][1];
    assert_eq!(p["id"], B);
    assert_eq!(p["vector"], json!([0.0, 1.0]));
    assert_eq!(p["payload"]["content"], "deuxième \"cité\"");
    assert_eq!(p["payload"]["metadata"]["loc"]["lines"]["from"], 1);
    assert_eq!(p["payload"][OWNER], STORE);

    close(
        &ready.find(STORE, &[1.0, 0.0], "", 5).await.unwrap(),
        &[(A, 0.9), (B, 0.2)],
    );
    let b = s.last().body;
    assert_eq!((&b["limit"], &b["query"]), (&json!(5), &json!([1.0, 0.0])));
    assert_eq!(
        b["filter"]["must"],
        json!([{"key": OWNER, "match": {"value": STORE}}, {"must_not": []}])
    );

    ready.remove(&[A.into()]).await.unwrap();
    let c = s.last();
    assert_eq!(c.at, "POST /collections/ready/points/delete?wait=true");
    assert_eq!(c.body, json!({"points": [A]}));
    // Nothing to delete in a collection that does not exist.
    db("mes docs", json!({})).remove(&[A.into()]).await.unwrap();
    assert_eq!(s.paths(), ["GET /collections/mes%20docs"]);
}

#[tokio::test]
async fn pinecone() {
    // The index gives the address of its own server: here, the same one.
    let url: Arc<Mutex<String>> = Arc::default();
    let host = url.clone();
    let s = Fake::new(move |at, _| {
        let host = host.lock().unwrap().clone();
        match at {
            "GET /indexes/docs" => (
                200,
                json!({"dimension": 2, "metric": "cosine", "host": host}),
            ),
            "POST /query" => (200, json!({"matches": [{"id": A, "score": 0.75}]})),
            "POST /vectors/delete" => (404, json!({"message": "Namespace not found"})),
            "POST /vectors/upsert" => (200, json!({"upsertedCount": 2})),
            _ => (404, json!({"error": {"message": "unknown"}})),
        }
    })
    .await;
    *url.lock().unwrap() = s.url.clone();
    let key = map(json!({"pineconeApiKey": "pk"}));
    let db = |index: &str| {
        let c = json!({"pineconeIndex": index, "pineconeNamespace": "n", "pineconeUrl": s.url, "pineconeMetadataFilter": {"source": "a.md"}});
        open("pinecone", &map(c), &key).unwrap()
    };
    let e = db("other").prepare(2).await.unwrap_err();
    assert!(e.0.contains("create it in Pinecone with 2 dimensions"));
    s.take();

    let docs = db("docs");
    docs.prepare(2).await.unwrap();
    docs.write(&points()).await.unwrap();
    let c = s.last();
    assert_eq!(c.headers["api-key"], "pk");
    assert_eq!(c.headers["x-pinecone-api-version"], "2025-04");
    assert_eq!(c.body["namespace"], "n");
    // Pinecone refuses nested values and nulls.
    assert_eq!(
        c.body["vectors"][0],
        json!({"id": A, "values": [1.0, 0.0], "metadata": {"source": "a.md", "loc.lines.from": 1, "tags": "[\"x\"]", "text": "premier", OWNER: STORE}})
    );
    close(
        &docs.find(STORE, &[1.0, 0.0], "", 3).await.unwrap(),
        &[(A, 0.75)],
    );
    let b = s.last().body;
    assert_eq!(b["topK"], 3);
    assert_eq!(
        b["filter"],
        json!({"$and": [{OWNER: {"$eq": STORE}}, {"source": "a.md"}]})
    );
    docs.remove(&[A.into()]).await.unwrap();
    assert_eq!(s.last().body, json!({"ids": [A], "namespace": "n"}));
}

#[tokio::test]
async fn weaviate() {
    let s = Fake::new(|at, b| match at {
        "GET /v1/schema/Docs" => (200, json!({"vectorIndexConfig": {"distance": "cosine"}})),
        "GET /v1/schema/Dot" => (200, json!({"vectorIndexConfig": {"distance": "dot"}})),
        "GET /v1/schema/New" => (404, json!("")),
        "POST /v1/batch/objects" if b["objects"].as_array().unwrap().len() == 1 => {
            (200, json!([{"result": {"status": "FAILED", "errors": {"error": [{"message": "bad vector"}]}}}]))
        }
        "POST /v1/batch/objects" => (200, json!([{"result": {}}, {"result": {"status": "SUCCESS"}}])),
        "POST /v1/graphql" => (200, json!({"data": {"Get": {"Docs": [{"_additional": {"id": A, "distance": 0.25}}]}}})),
        "DELETE /v1/batch/objects" => (200, json!({"results": {"failed": 0}})),
        _ => (200, json!({})),
    })
    .await;
    let key = map(json!({"weaviateApiKey": "wk"}));
    let db = |index: &str| {
        let host = s.url.trim_start_matches("http://");
        let c = json!({"weaviateHost": host, "weaviateHttpSecure": false, "weaviateIndex": index,
            "weaviateFilter": "{\"path\": [\"source\"], \"operator\": \"Like\", \"valueText\": \"a\\\"*\"}"});
        open("weaviate", &map(c), &key).unwrap()
    };
    db("New").prepare(2).await.unwrap();
    let c = s.last();
    assert_eq!(c.headers["authorization"], "Bearer wk");
    assert_eq!(
        (&c.body["class"], &c.body["vectorizer"]),
        (&json!("New"), &json!("none"))
    );
    assert!(db("Dot").prepare(2).await.is_err());

    let docs = db("Docs");
    docs.prepare(2).await.unwrap();
    docs.write(&points()).await.unwrap();
    let o = &s.last().body["objects"][0];
    assert_eq!((&o["class"], &o["id"]), (&json!("Docs"), &json!(A)));
    assert_eq!(o["properties"]["loc_lines_from"], 1);
    assert_eq!(o["properties"]["text"], "premier");
    let e = docs.write(&points()[..1]).await.unwrap_err();
    assert!(e.0.contains("refused 1 chunks: bad vector"), "{e}");

    close(
        &docs.find(STORE, &[1.0, 0.5], "", 3).await.unwrap(),
        &[(A, 0.75)],
    );
    assert_eq!(
        s.last().body["query"],
        "{ Get { Docs(nearVector: {vector: [1.0,0.5]}, limit: 3, where: {operator: And, operands: [{path: [\"vibeflow_store\"], operator: Equal, valueText: \"store-1\"}, {path: [\"source\"], operator: Like, valueText: \"a\\\"*\"}]}) { _additional { id distance } } } }"
    );
    docs.remove(&[A.into(), B.into()]).await.unwrap();
    assert_eq!(
        s.last().body["match"],
        json!({"class": "Docs", "where": {"path": ["id"], "operator": "ContainsAny", "valueTextArray": [A, B]}})
    );
}

#[tokio::test]
async fn milvus() {
    let s = Fake::new(|at, b| {
        let data = match at.rsplit_once("vectordb/").map_or("", |x| x.1) {
            "collections/has" => json!({"has": b["collectionName"] != "new"}),
            "collections/describe" => json!({"indexes": [{"metricType": if b["collectionName"] == "l2" { "L2" } else { "COSINE" }}],
                "fields": [{"name": "id"}, {"name": "vector", "params": [{"key": "dim", "value": "2"}]}]}),
            "partitions/has" => json!({"has": false}),
            "entities/search" => json!([{"id": A, "distance": 0.5}]),
            "entities/delete" if b["collectionName"] == "broken" => return (200, json!({"code": 1100, "message": "bad filter"})),
            _ => json!({}),
        };
        (200, json!({"code": 0, "data": data}))
    })
    .await;
    let key = map(json!({"milvusUser": "u", "milvusPassword": "p"}));
    let db = |name: &str| {
        let c = json!({"milvusServerUrl": s.url, "milvusCollection": name, "milvusPartition": "part", "milvusFilter": "source == \"a.md\""});
        open("milvus", &map(c), &key).unwrap()
    };
    db("new").prepare(2).await.unwrap();
    let c = s.last();
    assert_eq!(c.at, "POST /v2/vectordb/collections/create");
    assert_eq!(c.headers["authorization"], "Bearer u:p");
    assert_eq!(
        (&c.body["dimension"], &c.body["idType"]),
        (&json!(2), &json!("VarChar"))
    );
    assert!(db("l2").prepare(2).await.unwrap_err().0.contains("L2"));
    let docs = db("docs");
    assert!(docs.prepare(3).await.is_err());

    s.take();
    docs.write(&points()).await.unwrap();
    let calls = s.take();
    assert_eq!(calls[1].at, "POST /v2/vectordb/partitions/create");
    assert_eq!(
        calls[2].body["data"][0],
        json!({"source": "a.md", "loc_lines_from": 1, "tags": "[\"x\"]", "id": A, "vector": [1.0, 0.0], OWNER: STORE, "langchain_text": "premier"})
    );
    close(
        &docs.find(STORE, &[1.0, 0.0], "", 3).await.unwrap(),
        &[(A, 0.5)],
    );
    let b = s.last().body;
    assert_eq!(
        b["filter"],
        "vibeflow_store == \"store-1\" and (source == \"a.md\")"
    );
    assert_eq!(b["partitionNames"], json!(["part"]));
    docs.remove(&[A.into(), B.into()]).await.unwrap();
    assert_eq!(s.last().body["filter"], format!("id in [\"{A}\",\"{B}\"]"));
    let e = db("broken").remove(&[A.into()]).await.unwrap_err();
    assert_eq!(e.0, "Milvus: bad filter");
}

#[tokio::test]
async fn elasticsearch_and_opensearch() {
    let s = Fake::new(|at, b| match at {
        "GET /docs/_mapping" => (200, json!({"docs-v1": {"mappings": {"properties": {"embedding": {"type": "dense_vector", "dims": 2, "similarity": "cosine"}}}}})),
        "GET /knn/_mapping" => (200, json!({"knn": {"mappings": {"properties": {"embedding": {"dimension": 2, "method": {"space_type": "l2"}}}}}})),
        "GET /other/_mapping" => (200, json!({"other": {"mappings": {}}})),
        a if a.ends_with("_mapping") => (404, json!({"error": {"reason": "no such index"}})),
        a if a.ends_with("_search") => (200, json!({"hits": {"hits": [{"_id": A, "_score": 0.9}]}})),
        a if a.contains("_bulk") && b[0]["delete"].is_object() => {
            (200, json!({"errors": false, "items": [{"delete": {"status": 404, "result": "not_found"}}]}))
        }
        a if a.contains("_bulk") && b.as_array().unwrap().len() == 2 => {
            (200, json!({"errors": true, "items": [{"index": {"status": 400, "error": {"reason": "wrong dims"}}}]}))
        }
        _ => (200, json!({})),
    })
    .await;
    let key = map(json!({"endpoint": s.url, "apiKey": "ek"}));
    let elastic = |index: &str| open("elasticsearch", &map(json!({"indexName": index})), &key);
    assert!(elastic("_all").is_err());
    assert!(elastic("a,b").is_err());
    elastic("new").unwrap().prepare(2).await.unwrap();
    let c = s.last();
    assert_eq!(
        (c.at.as_str(), c.headers["authorization"].to_str().unwrap()),
        ("PUT /new", "ApiKey ek")
    );
    assert_eq!(
        c.body["mappings"]["properties"]["embedding"],
        json!({"type": "dense_vector", "dims": 2, "index": true, "similarity": "cosine"})
    );
    assert!(elastic("other").unwrap().prepare(2).await.is_err());

    let docs = elastic("docs").unwrap();
    docs.prepare(2).await.unwrap();
    docs.write(&points()).await.unwrap();
    let c = s.last();
    assert_eq!(c.at, "POST /docs/_bulk?refresh=true");
    assert_eq!(c.headers["content-type"], "application/x-ndjson");
    assert_eq!(c.body[2], json!({"index": {"_id": B}}));
    assert_eq!(c.body[3]["text"], "deuxième \"cité\"");
    let e = docs.write(&points()[..1]).await.unwrap_err();
    assert!(e.0.contains("wrong dims"), "{e}");
    // 0.9 = (1 + 0.8) / 2
    close(
        &docs.find(STORE, &[1.0, 0.0], "", 3).await.unwrap(),
        &[(A, 0.8)],
    );
    let knn = &s.last().body["knn"];
    assert_eq!(
        (&knn["k"], &knn["num_candidates"]),
        (&json!(3), &json!(100))
    );
    assert_eq!(knn["filter"], json!({"term": {OWNER: STORE}}));
    docs.remove(&[A.into()]).await.unwrap();

    let key = map(json!({"openSearchUrl": s.url, "user": "u", "password": "p"}));
    let open_search = |index: &str, space: &str, engine: &str| {
        let c = json!({"indexName": index, "spaceType": space, "engine": engine});
        open("openSearch", &map(c), &key).unwrap()
    };
    open_search("new", "", "").prepare(2).await.unwrap();
    let c = s.last();
    assert_eq!(c.headers["authorization"], "Basic dTpw");
    assert_eq!(c.body["settings"], json!({"index.knn": true}));
    assert_eq!(
        c.body["mappings"]["properties"]["embedding"],
        json!({"type": "knn_vector", "dimension": 2, "method": {"name": "hnsw", "engine": "lucene", "space_type": "cosinesimil"}})
    );
    assert!(open_search("knn", "", "").prepare(2).await.is_err());
    let knn = open_search("knn", "l2", "faiss");
    knn.prepare(2).await.unwrap();
    close(
        &knn.find(STORE, &[1.0, 0.0], "", 3).await.unwrap(),
        &[(A, 0.9)],
    );
    assert_eq!(
        s.last().body["query"]["knn"]["embedding"],
        json!({"vector": [1.0, 0.0], "k": 3, "filter": {"term": {OWNER: STORE}}})
    );
}

/// What any database must do, on a real server.
async fn real(name: &str, config: Value, filter: Value, credential: Value) {
    let credential = map(credential);
    let config = map(config);
    let db = open(name, &config, &credential).unwrap();
    assert!(!db.exists().await.unwrap());
    db.remove(&[A.into()]).await.unwrap();
    db.prepare(2).await.unwrap();
    let mut all = points();
    all[1].metadata.insert("source".into(), json!("b.md"));
    all.push(Point {
        id: "33333333-3333-8333-8333-333333333333".into(),
        store: "store-2".into(),
        ..all[0].clone()
    });
    db.write(&all).await.unwrap();
    // Written again: replaced, not added.
    db.write(&all).await.unwrap();
    // A new connection, as after a restart.
    let db = open(name, &config, &credential).unwrap();
    db.prepare(2).await.unwrap();
    let q = [0.6, 0.8];
    close(
        &db.find(STORE, &q, "", 10).await.unwrap(),
        &[(B, 0.8), (A, 0.6)],
    );
    close(&db.find(STORE, &q, "", 1).await.unwrap(), &[(B, 0.8)]);
    assert!(db.find("store-3", &q, "", 10).await.unwrap().is_empty());
    let mut filtered = config.clone();
    filtered.extend(map(filter));
    let one = open(name, &filtered, &credential).unwrap();
    close(&one.find(STORE, &q, "", 10).await.unwrap(), &[(A, 0.6)]);
    assert!(db.prepare(3).await.unwrap_err().0.contains("2 dimensions"));
    db.remove(&[A.into(), "44444444-4444-8444-8444-444444444444".into()])
        .await
        .unwrap();
    close(&db.find(STORE, &q, "", 10).await.unwrap(), &[(B, 0.8)]);
    assert_eq!(db.find("store-2", &q, "", 10).await.unwrap().len(), 1);
}

fn fresh() -> String {
    let t = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap();
    format!("vibeflow_test_{}", t.as_millis())
}

/// `CHROMA_URL=http://localhost:8000 cargo test -p vibeflow-vectorstores -- --ignored chroma`
#[tokio::test]
#[ignore = "needs a Chroma server"]
async fn real_chroma() {
    let url = std::env::var("CHROMA_URL").expect("CHROMA_URL");
    let c = json!({"chromaURL": url, "collectionName": fresh()});
    let filter = json!({"chromaMetadataFilter": {"source": "a.md"}});
    real("chroma", c, filter, json!({})).await;
}

/// `QDRANT_URL=http://localhost:6333 cargo test -p vibeflow-vectorstores -- --ignored qdrant`
#[tokio::test]
#[ignore = "needs a Qdrant server"]
async fn real_qdrant() {
    let url = std::env::var("QDRANT_URL").expect("QDRANT_URL");
    let c = json!({"qdrantServerUrl": url, "qdrantCollection": fresh()});
    let filter =
        json!({"qdrantFilter": {"must": [{"key": "metadata.source", "match": {"value": "a.md"}}]}});
    real("qdrant", c, filter, json!({})).await;
}

/// `PG_HOST=… PG_DATABASE=… PG_USER=… PG_PASSWORD=… cargo test -p vibeflow-vectorstores -- --ignored postgres`
#[tokio::test]
#[ignore = "needs a PostgreSQL server with pgvector"]
async fn real_postgres() {
    let var = |k: &str| std::env::var(k).expect(k);
    let c = json!({"host": var("PG_HOST"), "database": var("PG_DATABASE"), "tableName": fresh()});
    let filter = json!({"pgMetadataFilter": {"source": "a.md"}});
    let user = json!({"user": var("PG_USER"), "password": var("PG_PASSWORD")});
    real("postgres", c, filter, user).await;
}
