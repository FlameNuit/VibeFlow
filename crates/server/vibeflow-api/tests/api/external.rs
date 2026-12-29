//! Document stores whose vectors are in an external database. The database is a small Qdrant in
//! memory, which computes the real distances.

use super::*;
use axum::body::Bytes;
use axum::http::Uri;
use std::collections::BTreeMap;
use std::sync::Mutex;

/// Points of each collection.
type Points = BTreeMap<String, BTreeMap<String, Value>>;

#[derive(Default)]
struct Data {
    collections: Points,
    down: bool,
    key: String,
}

#[derive(Clone)]
struct Qdrant {
    url: String,
    data: Arc<Mutex<Data>>,
}

fn cosine(a: &Value, b: &Value) -> f64 {
    let v = |x: &Value| -> Vec<f64> {
        let l = x.as_array().unwrap();
        l.iter().map(|n| n.as_f64().unwrap()).collect()
    };
    let (a, b) = (v(a), v(b));
    let dot = |x: &[f64], y: &[f64]| x.iter().zip(y).map(|(p, q)| p * q).sum::<f64>();
    dot(&a, &b) / (dot(&a, &a) * dot(&b, &b)).sqrt()
}

fn answer(d: &mut Data, at: &str, b: &Value) -> (u16, Value) {
    if d.down {
        return (503, json!({"status": {"error": "maintenance"}}));
    }
    let mut parts = at.split(['/', '?', ' ']).filter(|p| !p.is_empty());
    let (method, name) = (parts.next().unwrap(), parts.nth(1).unwrap().to_string());
    let rest: Vec<&str> = parts.collect();
    let done = (200, json!({"result": {"status": "completed"}}));
    if method == "PUT" && rest.is_empty() {
        assert_eq!(b["vectors"]["distance"], "Cosine");
        d.collections.insert(name, BTreeMap::new());
        return done;
    }
    let Some(points) = d.collections.get_mut(&name) else {
        return (404, json!({"status": {"error": "Not found"}}));
    };
    match (method, rest.first(), rest.get(1)) {
        ("GET", None, _) => {
            let size = points
                .values()
                .next()
                .map_or(0, |p| p["vector"].as_array().unwrap().len());
            (
                200,
                json!({"result": {"config": {"params": {"vectors": {"size": size, "distance": "Cosine"}}}}}),
            )
        }
        ("PUT", Some(&"index"), _) => done,
        ("PUT", Some(&"points"), _) => {
            for p in b["points"].as_array().unwrap() {
                points.insert(p["id"].as_str().unwrap().into(), p.clone());
            }
            done
        }
        ("POST", _, Some(&"delete")) => {
            for id in b["points"].as_array().unwrap() {
                points.remove(id.as_str().unwrap());
            }
            done
        }
        ("POST", _, Some(&"query")) => {
            let m = &b["filter"]["must"][0];
            let mut found: Vec<Value> = points
                .values()
                .filter(|p| p["payload"][m["key"].as_str().unwrap()] == m["match"]["value"])
                .map(|p| json!({"id": p["id"], "score": cosine(&p["vector"], &b["query"])}))
                .collect();
            found.sort_by(|a, b| {
                b["score"]
                    .as_f64()
                    .partial_cmp(&a["score"].as_f64())
                    .unwrap()
            });
            found.truncate(b["limit"].as_u64().unwrap() as usize);
            (200, json!({"result": {"points": found}}))
        }
        _ => panic!("unknown call {at}"),
    }
}

impl Qdrant {
    async fn new() -> Self {
        let data: Arc<Mutex<Data>> = Arc::default();
        let d = data.clone();
        let app = Router::new().fallback(
            async move |m: Method, u: Uri, h: axum::http::HeaderMap, b: Bytes| {
                let mut d = d.lock().unwrap();
                d.key = h["api-key"].to_str().unwrap().into();
                let body = serde_json::from_slice(&b).unwrap_or_default();
                let (status, v) = answer(&mut d, &format!("{m} {u}"), &body);
                (StatusCode::from_u16(status).unwrap(), v.to_string())
            },
        );
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", l.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(l, app).await });
        Self { url, data }
    }
    fn down(&self, down: bool) {
        self.data.lock().unwrap().down = down;
    }
    fn contents(&self, collection: &str) -> Vec<String> {
        let d = self.data.lock().unwrap();
        let Some(points) = d.collections.get(collection) else {
            return vec![];
        };
        points
            .values()
            .map(|p| p["payload"]["content"].as_str().unwrap().to_string())
            .collect()
    }
    fn drop_collection(&self, name: &str) {
        self.data.lock().unwrap().collections.remove(name);
    }
}

const INSERT: &str = "/document-store/vectorstore/insert";
const SAVE: &str = "/document-store/vectorstore/save";
const QUERY: &str = "/document-store/vectorstore/query";

#[tokio::test]
async fn vectors_in_an_external_database() {
    let a = App::new().await;
    let db = Qdrant::new().await;
    let credential = json!({"name": "q", "credentialName": "qdrantApi", "plainDataObj": {"qdrantApiKey": "sk-qdrant"}});
    let credential = a.ok(Method::POST, "/credentials", credential).await["id"].clone();
    let config = |collection: &str, top: u32| json!({"credential": credential, "qdrantServerUrl": db.url, "qdrantCollection": collection, "topK": top});

    let store = async |name: &str| {
        let b = json!({"name": name, "pipelineVersion": 1});
        let s = a.ok(Method::POST, "/document-store/store", b).await;
        s["id"].as_str().unwrap().to_string()
    };
    let loader = async |sid: &str, text: &str| {
        let b = json!({"storeId": sid, "loaderId": "plainText", "loaderConfig": {"text": text}, "splitterId": "characterTextSplitter", "splitterConfig": {"chunkSize": 40, "chunkOverlap": 0, "separator": "|"}});
        let l = a.ok(Method::POST, "/document-store/loader/save", b).await;
        let id = l["id"].as_str().unwrap().to_string();
        let p = format!("/document-store/loader/process/{id}");
        a.ok(Method::POST, &p, json!({"storeId": sid})).await;
        id
    };
    let with = |sid: &str, config: Value| json!({"storeId": sid, "embeddingName": "vibeflowMockEmbeddings", "vectorStoreName": "qdrant", "vectorStoreConfig": config});
    let search = async |sid: &str, q: &str| -> Vec<String> {
        let b = json!({"storeId": sid, "query": q});
        let r = a.ok(Method::POST, QUERY, b).await;
        r["docs"]
            .as_array()
            .unwrap()
            .iter()
            .map(|d| d["pageContent"].as_str().unwrap().to_string())
            .collect()
    };

    let sid = store("Montagnes").await;
    let first = loader(
        &sid,
        "Le Mont Blanc est une montagne des Alpes|Le Rhône est un fleuve qui coule à Lyon",
    )
    .await;
    let other = store("Cuisine").await;
    loader(&other, "La montagne de crêpes des Alpes est servie").await;

    // The address is tried without saving anything, and a wrong configuration is refused.
    let test = async |b: Value| {
        a.req(Method::POST, "/document-store/vectorstore/test", b)
            .await
    };
    let r = test(with(&sid, config("docs", 1))).await;
    assert_eq!(r.json(), json!({"ok": true, "exists": false}));
    assert_eq!(db.data.lock().unwrap().key, "sk-qdrant");
    db.down(true);
    let r = test(with(&sid, config("docs", 1))).await;
    assert_eq!(r.status, 400);
    assert!(r.text.contains("maintenance"), "{}", r.text);
    db.down(false);
    let bad = json!({"qdrantServerUrl": "nowhere", "qdrantCollection": "docs"});
    assert_eq!(a.req(Method::POST, SAVE, with(&sid, bad)).await.status, 400);

    // Two stores share a collection without seeing each other.
    let r = a
        .ok(Method::POST, INSERT, with(&sid, config("docs", 1)))
        .await;
    assert_eq!(r["numAdded"], 2);
    a.ok(Method::POST, INSERT, with(&other, config("docs", 5)))
        .await;
    assert_eq!(db.contents("docs").len(), 3);
    let found = search(&sid, "montagne des Alpes").await;
    assert_eq!(found.len(), 1);
    assert!(found[0].contains("Mont Blanc"), "{found:?}");
    assert_eq!(search(&other, "fleuve Lyon").await.len(), 1);
    let history = a.get(&format!("/upsert-history/{sid}")).await;
    assert!(!history.to_string().contains("sk-qdrant"));

    // Nothing is sent again; a change of `Top K` is not another collection.
    let r = a
        .ok(Method::POST, INSERT, with(&sid, config("docs", 4)))
        .await;
    assert_eq!((&r["numAdded"], &r["numSkipped"]), (&json!(0), &json!(2)));
    assert_eq!(search(&sid, "montagne des Alpes").await.len(), 2);

    // A changed chunk replaces the old one.
    let list = a
        .get(&format!("/document-store/chunks/{sid}/{first}/1"))
        .await;
    let c = list["chunks"][1]["id"].as_str().unwrap();
    let path = format!("/document-store/chunks/{sid}/{first}/{c}");
    let b = json!({"pageContent": "La Loire est un fleuve", "metadata": {}});
    a.ok(Method::PUT, &path, b).await;
    let r = a
        .ok(Method::POST, INSERT, with(&sid, config("docs", 4)))
        .await;
    assert_eq!((&r["numAdded"], &r["numDeleted"]), (&json!(1), &json!(1)));
    let all = db.contents("docs").join("\n");
    assert!(all.contains("Loire") && !all.contains("Rhône"), "{all}");

    // A collection deleted by someone else is written again.
    db.drop_collection("docs");
    assert_eq!(
        a.req(
            Method::POST,
            QUERY,
            json!({"storeId": sid, "query": "fleuve"})
        )
        .await
        .status,
        400
    );
    let r = a
        .ok(Method::POST, INSERT, with(&sid, config("docs", 4)))
        .await;
    assert_eq!(r["numAdded"], 2);
    assert_eq!(search(&sid, "montagne").await.len(), 2);

    // A loader is deleted although the database does not answer: its chunks are no longer found,
    // and the next upsert deletes them from the database.
    let second = loader(&sid, "Le Cervin est une montagne des Alpes suisses").await;
    a.ok(Method::POST, INSERT, with(&sid, config("docs", 4)))
        .await;
    assert_eq!(db.contents("docs").len(), 3);
    db.down(true);
    let path = format!("/document-store/loader/{sid}/{second}");
    a.ok(Method::DELETE, &path, Value::Null).await;
    // Deleting only the vectors needs the database.
    let path = format!("/document-store/vectorstore/{sid}");
    assert_eq!(a.req(Method::DELETE, &path, Value::Null).await.status, 400);
    db.down(false);
    let found = search(&sid, "Cervin montagne des Alpes suisses").await;
    assert_eq!(found.len(), 2);
    assert!(!found.join("").contains("Cervin"));
    let r = a
        .ok(Method::POST, INSERT, with(&sid, config("docs", 4)))
        .await;
    assert_eq!(r["numDeleted"], 1);
    assert_eq!(db.contents("docs").len(), 2);

    // Another collection: the first one is cleaned, the search waits for the next upsert.
    let s = a.ok(Method::POST, SAVE, with(&sid, config("new", 4))).await;
    assert_eq!((&s["status"], &s["warnings"]), (&json!("SYNC"), &json!([])));
    assert!(db.contents("docs").is_empty());
    a.ok(Method::POST, INSERT, with(&sid, config("new", 4)))
        .await;
    assert_eq!(db.contents("new").len(), 2);

    // Back to the local index: nothing is asked to the database any more.
    let local =
        json!({"storeId": sid, "vectorStoreName": "vibeflowVectorStore", "vectorStoreConfig": {}});
    a.ok(Method::POST, INSERT, local).await;
    assert!(db.contents("new").is_empty());
    db.down(true);
    assert_eq!(search(&sid, "montagne").await.len(), 2);
    db.down(false);

    // The deletion of a store deletes its vectors.
    a.ok(Method::POST, INSERT, with(&sid, config("new", 4)))
        .await;
    assert_eq!(db.contents("new").len(), 2);
    let path = format!("/document-store/store/{sid}");
    a.ok(Method::DELETE, &path, Value::Null).await;
    assert!(db.contents("new").is_empty());
}

#[tokio::test]
async fn hybrid_store_in_an_external_database() {
    let a = App::new().await;
    let db = Qdrant::new().await;
    let b =
        json!({"name": "q", "credentialName": "qdrantApi", "plainDataObj": {"qdrantApiKey": "k"}});
    let credential = a.ok(Method::POST, "/credentials", b).await["id"].clone();
    let s = a
        .ok(
            Method::POST,
            "/document-store/store",
            json!({"name": "Docs"}),
        )
        .await;
    let sid = s["id"].as_str().unwrap().to_string();
    let b = json!({"storeId": sid, "loaderId": "plainText", "loaderConfig": {"text": "Ada Lovelace travaille à Londres"}, "processingMode": "none"});
    let lid = a.ok(Method::POST, "/document-store/loader/save", b).await["id"].clone();
    let p = format!("/document-store/loader/process/{}", lid.as_str().unwrap());
    a.ok(Method::POST, &p, json!({"storeId": sid})).await;
    let b = json!({"storeId": sid, "embeddingName": "vibeflowMockEmbeddings", "vectorStoreName": "qdrant",
        "vectorStoreConfig": {"credential": credential, "qdrantServerUrl": db.url, "qdrantCollection": "h"}});
    let r = a.ok(Method::POST, INSERT, b).await;
    assert_eq!(
        (&r["numAdded"], &r["differences"]),
        (&json!(1), &json!(0)),
        "{r}"
    );
    let ask = json!({"storeId": sid, "query": "Où travaille Ada Lovelace"});
    let r = a.ok(Method::POST, QUERY, ask.clone()).await;
    assert_eq!(r["docs"].as_array().unwrap().len(), 1, "{r}");

    // Without the database, the other searches still answer, and say what is missing.
    db.down(true);
    let r = a.ok(Method::POST, QUERY, ask).await;
    assert_eq!(r["docs"].as_array().unwrap().len(), 1, "{r}");
    let w = r["warnings"].as_array().unwrap();
    assert!(
        w.iter()
            .any(|w| w["code"] == "SEMANTIC_FAILED" && w["message"].to_string().contains("Qdrant")),
        "{r}"
    );
    db.down(false);
    let path = format!("/document-store/store/{sid}");
    a.ok(Method::DELETE, &path, Value::Null).await;
    assert!(db.contents("h").is_empty());
}

/// The databases that also search the words receive those of the question.
#[tokio::test]
async fn words_of_the_question_in_an_external_database() {
    let a = App::new().await;
    // A small Meilisearch: it keeps the documents, and finds them all.
    type Kept = Arc<Mutex<(Vec<Value>, Vec<Value>)>>;
    let kept = Kept::default();
    let all = kept.clone();
    let app = Router::new().fallback(async move |u: Uri, b: Bytes| {
        let body: Value = serde_json::from_slice(&b).unwrap_or_default();
        let mut k = all.lock().unwrap();
        let (docs, searches) = &mut *k;
        let v = match u.path() {
            "/indexes/docs/settings/embedders" => {
                json!({"vibeflow": {"source": "userProvided", "dimensions": 64}})
            }
            "/indexes/docs/documents" => {
                docs.extend(body.as_array().unwrap().clone());
                json!({"taskUid": 1})
            }
            "/indexes/docs/search" => {
                searches.push(body);
                let hits: Vec<Value> = docs
                    .iter()
                    .map(|d| json!({"id": d["id"], "_rankingScore": 0.7}))
                    .collect();
                json!({ "hits": hits })
            }
            _ => json!({"status": "succeeded"}),
        };
        v.to_string()
    });
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, app).await });

    let keys = json!({"meilisearchSearchApiKey": "s", "meilisearchAdminApiKey": "a"});
    let b = json!({"name": "m", "credentialName": "meilisearchApi", "plainDataObj": keys});
    let credential = a.ok(Method::POST, "/credentials", b).await["id"].clone();
    let b = json!({"name": "Mots", "pipelineVersion": 1});
    let s = a.ok(Method::POST, "/document-store/store", b).await;
    let sid = s["id"].as_str().unwrap();
    let b = json!({"storeId": sid, "loaderId": "plainText", "loaderConfig": {"text": "fn main() {}\nfn other() {}"}, "splitterId": "codeTextSplitter", "splitterConfig": {"language": "rust", "chunkSize": 15, "chunkOverlap": 0}});
    let l = a.ok(Method::POST, "/document-store/loader/save", b).await;
    let p = format!(
        "/document-store/loader/process/{}",
        l["id"].as_str().unwrap()
    );
    a.ok(Method::POST, &p, json!({"storeId": sid})).await;
    let config =
        json!({"credential": credential, "host": url, "indexUid": "docs", "semanticRatio": 0.5});
    let b = json!({"storeId": sid, "embeddingName": "vibeflowMockEmbeddings", "vectorStoreName": "meilisearch", "vectorStoreConfig": config});
    a.ok(Method::POST, INSERT, b).await;
    let b = json!({"storeId": sid, "query": "où est main ?"});
    let r = a.ok(Method::POST, QUERY, b).await;
    assert_eq!(r["docs"].as_array().unwrap().len(), 2, "{r}");
    let k = kept.lock().unwrap();
    let last = k.1.last().unwrap();
    assert_eq!(last["q"], "où est main ?");
    assert_eq!(last["hybrid"]["semanticRatio"], 0.5);
}
