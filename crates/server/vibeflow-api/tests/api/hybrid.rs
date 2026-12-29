//! Hybrid document stores (`RAG_HYBRIDE_GRAPHE_CONNAISSANCES.md` §18, §19).

use super::*;
use vibeflow_db::{Query, schema};
use vibeflow_llm::mock::calls;

const EMB: &str = "vibeflowMockEmbeddings";

/// Two sections of more than half a page: one segment each with `pagesNumberMax` = 1.
fn source(a: &str, b: &str) -> String {
    let fill = "remplissage ".repeat(170);
    format!("# Un\n\n{a} {fill}\n\n# Deux\n\n{b} {fill}")
}

pub(super) fn mock(reply: &str, counter: &str, delay: u64) -> Value {
    json!({"name": "vibeflowMockChat", "config": {"mockReply": reply, "mockCounter": counter, "mockDelayMs": delay}})
}

const SUMMARY: &str = "IF Ada\n# Ada\n\nAda Lovelace travaille chez ACME.\n---\nIF Rust\n# Rust\n\nRust est un langage de programmation de la société acme.";
const GRAPH: &str = r#"IF Lovelace
{"entities": [{"name": "Ada Lovelace", "type": "Person", "confidence": 0.9}, {"name": "ACME", "type": "Organization", "confidence": 1}], "relations": [{"source": "Ada Lovelace", "target": "ACME", "label": "works for", "confidence": 0.9}, {"source": "ACME", "target": "Ada Lovelace", "label": "owns", "confidence": 0.3}], "concepts": [], "references": []}
---
IF langage
{"entities": [{"name": "Rust", "type": "Technology", "confidence": 1}, {"name": "acme", "type": "Organization", "confidence": 0.8}], "relations": [], "concepts": [{"name": "langage de programmation", "definition": "x"}], "references": []}"#;

impl App {
    pub(super) async fn store(&self, name: &str) -> String {
        let s = self
            .ok(Method::POST, "/document-store/store", json!({"name": name}))
            .await;
        assert_eq!(
            (&s["pipelineVersion"], &s["kgEngine"]),
            (&json!(2), &json!("redb"))
        );
        s["id"].as_str().unwrap().to_string()
    }
    pub(super) async fn loader(&self, b: Value) -> String {
        let l = self
            .ok(Method::POST, "/document-store/loader/save", b)
            .await;
        assert_eq!(
            l["splitterConfig"],
            json!({"chunkSize": 4000, "chunkOverlap": 800})
        );
        l["id"].as_str().unwrap().to_string()
    }
    pub(super) async fn process(&self, sid: &str, lid: &str) -> Value {
        let p = format!("/document-store/loader/process/{lid}");
        self.ok(Method::POST, &p, json!({"storeId": sid})).await
    }
    pub(super) async fn job(&self, id: &Value) -> Value {
        self.get(&format!("/document-store/jobs/{}", id.as_str().unwrap()))
            .await
    }
    /// Waits for a state of a job.
    pub(super) async fn wait(&self, id: &Value, ok: impl Fn(&Value) -> bool) -> Value {
        for _ in 0..600 {
            let j = self.job(id).await;
            if ok(&j) {
                return j;
            }
            assert!(j["endedAt"].is_null(), "{j}");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("the job does not reach this state: {}", self.job(id).await);
    }
    pub(super) async fn end(&self, id: &Value) -> Value {
        self.wait(id, |j| !j["endedAt"].is_null()).await
    }
}

pub(super) fn text_loader(sid: &str, text: &str, mode: &str, model: Value) -> Value {
    json!({"storeId": sid, "loaderId": "plainText", "loaderConfig": {"text": text, "metadata": {"theme": "Histoire"}}, "processingMode": mode, "processingModel": model, "pagesNumberMax": 1, "splitterId": "characterTextSplitter", "splitterConfig": {"chunkSize": 10}})
}

pub(super) fn vector(sid: &str, kg: Value) -> Value {
    json!({"storeId": sid, "embeddingName": EMB, "vectorStoreName": "vibeflowVectorStore", "kgConfig": kg})
}

#[tokio::test]
async fn from_the_source_to_the_hybrid_search() {
    let a = App::new().await;
    let sid = a.store("Docs").await;
    let path = format!("/document-store/store/{sid}");
    let src = source("Ada", "Rust");
    let body = text_loader(&sid, &src, "summary", mock(SUMMARY, "chain-s", 0));
    let lid = a.loader(body.clone()).await;

    // One call to the model for each segment, none when nothing has changed.
    let s = a.process(&sid, &lid).await;
    assert_eq!(
        (&s["status"], &s["totalChunks"]),
        (&json!("SYNC"), &json!(2))
    );
    assert_eq!(calls("chain-s"), 2);
    let list = a
        .get(&format!("/document-store/chunks/{sid}/{lid}/1"))
        .await;
    a.process(&sid, &lid).await;
    assert_eq!(calls("chain-s"), 2);
    let again = a
        .get(&format!("/document-store/chunks/{sid}/{lid}/1"))
        .await;
    assert_eq!(list["chunks"], again["chunks"]);
    let c = &list["chunks"][1];
    let m = &c["metadata"];
    assert_eq!(
        c["pageContent"].as_str().unwrap().lines().next(),
        Some("# Rust")
    );
    assert_eq!(
        (
            &m["document_version"],
            &m["section_path"],
            &m["processing_mode"],
            &m["theme"]
        ),
        (
            &json!(1),
            &json!("Deux"),
            &json!("summary"),
            &json!("Histoire")
        )
    );
    let src_id = m["source_id"].as_str().unwrap().to_string();
    let work = a.dir.path().join("rag-work").join(&sid).join(&src_id);
    assert!(work.join("v1").join("segment-0001-pages-1-1.md").is_file());

    // The vectors, the keywords and the graph in one job.
    let insert = "/document-store/vectorstore/insert";
    let kg = json!({"model": mock(GRAPH, "chain-g", 0), "categoryKeys": "theme"});
    let conf = vector(&sid, kg);
    let r = a.ok(Method::POST, insert, conf.clone()).await;
    assert_eq!(
        (&r["numAdded"], &r["differences"], &r["ignoredRelations"]),
        (&json!(2), &json!(0), &json!(1)),
        "{r}"
    );
    let s = a.get(&path).await;
    assert_eq!(
        (&s["status"], &s["kgStatus"]),
        (&json!("UPSERTED"), &json!("BUILT"))
    );
    let stats = a.get(&format!("/document-store/graph/{sid}/stats")).await;
    let n = |k: &str| stats["nodesByType"][k].as_u64().unwrap_or(0);
    // ACME and acme are one entity.
    assert_eq!(
        (n("Document"), n("Segment"), n("Chunk"), n("Summary")),
        (1, 2, 2, 2)
    );
    assert_eq!((n("Entity"), n("Concept"), n("Category")), (3, 1, 1));
    assert_eq!(stats["relationsByType"]["RELATED_TO"], 1);
    assert_eq!(s["loaders"][0]["nodes"], stats["nodes"]);
    assert_eq!(calls("chain-g"), 2);

    // A second one changes nothing.
    let r = a.ok(Method::POST, insert, conf).await;
    assert_eq!((&r["numAdded"], &r["numSkipped"]), (&json!(0), &json!(2)));
    assert_eq!(calls("chain-g"), 2);
    assert_eq!(
        a.get(&format!("/document-store/graph/{sid}/stats")).await,
        stats
    );

    // The graph gives the second chunk through ACME.
    let query = "/document-store/vectorstore/query";
    let q = json!({"storeId": sid, "query": "Où travaille Ada Lovelace ?"});
    let r = a.ok(Method::POST, query, q).await;
    assert_eq!(r["docs"].as_array().unwrap().len(), 2, "{r}");
    assert!(
        r["docs"][0]["pageContent"]
            .as_str()
            .unwrap()
            .contains("Lovelace")
    );
    for d in r["docs"].as_array().unwrap() {
        let p = &d["provenance"];
        assert_eq!(
            (&p["documentId"], &p["sourceId"], &p["documentVersion"]),
            (&json!(src_id), &json!(lid), &json!(1))
        );
        for k in ["segmentId", "chunkId", "retrievalMethod", "timestamp"] {
            assert!(p[k].as_str().is_some_and(|v| !v.is_empty()), "{k}: {p}");
        }
        assert!(p["score"].is_number());
    }
    assert!(
        r["context"]
            .as_str()
            .unwrap()
            .contains("Ada Lovelace —works_for→ ACME"),
        "{r}"
    );
    let codes: Vec<&Value> = r["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| &w["code"])
        .collect();
    assert_eq!(codes, ["optimizer_skipped", "reranker_skipped"]);

    // The same search, step by step.
    let model = mock(
        "IF divide\n{}\n---\nIF At most 3 axes\n{\"axes\": [\"Ada Lovelace\", \"langage Rust\"]}\n---\nIF variants for each\n{\"variants\": [[\"Ada\", \"employeur\", \"a\", \"b\", \"c\"], [\"Rust\"]]}\n---\nIF Passage 1\n{\"scores\": [{\"index\": 1, \"score\": 2}, {\"index\": 2, \"score\": 9}]}\n---\nIF [1]\nAda travaille chez ACME [2].\n---\n{\"query\": \"Employeur de Ada Lovelace et langage Rust\"}",
        "",
        0,
    );
    let b = json!({"query": "Ada, Rust ?", "options": {"model": model, "reranker": {"name": "llm"}}, "generateAnswer": true, "modelConfig": model});
    let t = a
        .ok(Method::POST, &format!("/document-store/rag-test/{sid}"), b)
        .await;
    let step = |n: &str| {
        let l = t["steps"].as_array().unwrap();
        l.iter()
            .find(|s| s["name"] == n)
            .unwrap_or_else(|| panic!("{n}: {t}"))
            .clone()
    };
    for s in t["steps"].as_array().unwrap() {
        assert_eq!(s["status"], "ok", "{s}");
        assert!(s["duration_ms"].is_number());
    }
    assert_eq!(step("Optimization")["data"]["original"], "Ada, Rust ?");
    assert_eq!(
        step("Variants")["data"]["variants"],
        json!([
            ["Ada Lovelace", "Ada, Rust ?", "Ada", "employeur"],
            ["langage Rust", "Rust"]
        ])
    );
    assert_eq!(step("Semantic")["data"].as_array().unwrap().len(), 6);
    let rank = step("Reranking")["data"][0].clone();
    assert!((rank["after"].as_f64().unwrap() - 0.9).abs() < 1e-6 && rank["before"].is_number());
    assert_eq!(t["answer"]["citations"][0]["number"], 2, "{t}");
    assert!(t["final_context"].as_str().unwrap().starts_with("[1] "));

    // Agents use the same search.
    let flow = json!({"nodes": [
        node("startAgentflow_0", "Start", chat_start()),
        node("retrieverAgentflow_0", "Retriever", json!({"retrieverKnowledgeDocumentStores": [{"documentStore": format!("{sid}:Docs")}], "retrieverQuery": "{{question}}", "outputFormat": "text"})),
        node("directReplyAgentflow_0", "Reply", json!({"directReplyMessage": "{{retrieverAgentflow_0}}"})),
    ], "edges": [edge("startAgentflow_0", "retrieverAgentflow_0"), edge("retrieverAgentflow_0", "directReplyAgentflow_0")]});
    let id = a.flow(flow).await;
    let r = a
        .ok(
            Method::POST,
            &format!("/internal-prediction/{id}"),
            json!({"question": "Ada Lovelace"}),
        )
        .await;
    assert!(r["text"].as_str().unwrap().contains("works_for"), "{r}");

    // A new version replaces the old one in every index.
    let mut b = body;
    b["id"] = json!(lid);
    b["loaderConfig"]["text"] = json!(source("Ada", "Rust modifié"));
    a.loader(b).await;
    let sync = format!("/document-store/source/{sid}/{lid}/sync");
    for _ in 0..2 {
        let j = a.ok(Method::POST, &sync, json!({})).await;
        let j = a.end(&j["id"]).await;
        assert_eq!(j["status"], "COMPLETED", "{j}");
        let new = a.get(&format!("/document-store/graph/{sid}/stats")).await;
        assert_eq!(new, stats);
    }
    assert_eq!(a.get(&path).await["status"], "UPSERTED");
    assert!(!work.join("v1").exists() && work.join("v2").is_dir());
    assert_eq!((calls("chain-s"), calls("chain-g")), (4, 4));

    // Played again from the saved Markdown: only the graph asks its model.
    let j = a
        .ok(
            Method::POST,
            &format!("/document-store/source/{sid}/{lid}/reindex"),
            json!({}),
        )
        .await;
    let j = a.end(&j["id"]).await;
    assert_eq!(
        (
            &j["status"],
            &j["progress"]["percent"],
            &j["result"]["numAdded"]
        ),
        (&json!("COMPLETED"), &json!(100), &json!(2)),
        "{j}"
    );
    assert_eq!((calls("chain-s"), calls("chain-g")), (4, 6));
    let jobs = a.get(&format!("/document-store/jobs?storeId={sid}")).await;
    assert_eq!(jobs[0]["kind"], "reindex");
    let e = a
        .req(
            Method::GET,
            &format!("/document-store/jobs/{}/events", j["id"].as_str().unwrap()),
            Value::Null,
        )
        .await;
    assert!(
        e.text.starts_with("event: job\ndata: {") && e.text.contains("\"COMPLETED\""),
        "{}",
        e.text
    );

    // The graph screen.
    let g = format!("/document-store/graph/{sid}");
    let part = a.get(&format!("{g}/subgraph?limit=5")).await;
    assert_eq!(
        (part["nodes"].as_array().unwrap().len(), &part["nextCursor"]),
        (5, &json!("5"))
    );
    let only = a
        .get(&format!(
            "{g}/subgraph?types=Entity&relations=RELATED_TO&sourceId={lid}"
        ))
        .await;
    assert_eq!(
        (&only["total"], only["relations"].as_array().unwrap().len()),
        (&json!(3), 1)
    );
    let hit = a.get(&format!("{g}/search?q=lovelace")).await[0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let n = a.get(&format!("{g}/node/{}", urlencoding(&hit))).await;
    assert_eq!(
        (&n["node"]["name"], n["relations"].as_array().unwrap().len()),
        (&json!("Ada Lovelace"), 2),
        "{n}"
    );
    let around = a
        .get(&format!("{g}/subgraph?around={}", urlencoding(&hit)))
        .await;
    assert_eq!(around["nodes"].as_array().unwrap().len(), 3);

    a.ok(Method::DELETE, &path, Value::Null).await;
    assert!(!a.dir.path().join("rag-work").join(&sid).exists());
    assert!(!a.dir.path().join("rag-index").join(&sid).exists());
    assert_eq!(
        a.req(Method::GET, &format!("{g}/stats"), Value::Null)
            .await
            .status,
        404
    );
}

fn urlencoding(t: &str) -> String {
    t.replace(':', "%3A")
}

#[tokio::test]
async fn jobs_are_paused_resumed_and_cancelled() {
    let a = App::owned(&[("RAG_SEGMENT_CONCURRENCY", "1")]).await;
    let sid = a.store("Jobs").await;
    let text: String = (0..6)
        .map(|i| format!("# T{i}\n\n{}\n\n", "mot ".repeat(500)))
        .collect();
    let slow = text_loader(&sid, &text, "extract", mock("ok", "jobs", 300));
    let lid = a.loader(slow).await;
    let start = async || {
        let p = format!("/document-store/loader/process/{lid}");
        a.ok(Method::POST, &p, json!({"storeId": sid, "async": true}))
            .await["id"]
            .clone()
    };
    let act = async |id: &Value, what: &str| {
        a.ok(
            Method::POST,
            &format!("/document-store/jobs/{}/{what}", id.as_str().unwrap()),
            json!({}),
        )
        .await
    };
    let id = start().await;
    a.wait(&id, |j| j["progress"]["done"].as_u64() >= Some(1))
        .await;
    // Another change must wait.
    let r = a
        .req(
            Method::DELETE,
            &format!("/document-store/store/{sid}"),
            Value::Null,
        )
        .await;
    assert_eq!(r.status, 409, "{}", r.text);
    act(&id, "pause").await;
    a.wait(&id, |j| j["status"] == "PAUSED").await;
    let before = calls("jobs");
    tokio::time::sleep(Duration::from_millis(700)).await;
    assert_eq!(calls("jobs"), before);
    act(&id, "resume").await;
    assert_eq!(a.end(&id).await["status"], "COMPLETED");
    // No segment is sent twice.
    assert_eq!(calls("jobs"), 6);

    let mut b = text_loader(&sid, &text, "extract", mock("ok bis", "jobs2", 400));
    b["id"] = json!(lid);
    a.loader(b).await;
    let id = start().await;
    a.wait(&id, |j| j["progress"]["done"].as_u64() >= Some(1))
        .await;
    let queued = start().await;
    assert_eq!(a.job(&queued).await["status"], "QUEUED");
    act(&queued, "cancel").await;
    assert_eq!(a.end(&queued).await["status"], "CANCELLED");
    let at = std::time::Instant::now();
    act(&id, "cancel").await;
    assert_eq!(a.end(&id).await["status"], "CANCELLED");
    assert!(at.elapsed() < Duration::from_secs(10));
    let s = a.get(&format!("/document-store/store/{sid}")).await;
    assert_eq!(s["status"], "STALE");
    // The segments already written are kept.
    let done = calls("jobs2");
    a.process(&sid, &lid).await;
    assert!(calls("jobs2") - done < 6);
}

#[tokio::test]
async fn failures_are_shown() {
    let a = App::new().await;
    let sid = a.store("Errors").await;
    let process = async |b: Value| {
        let l = a.loader(b).await;
        let p = format!("/document-store/loader/process/{l}");
        let j = a
            .ok(Method::POST, &p, json!({"storeId": sid, "async": true}))
            .await;
        (l, a.end(&j["id"]).await)
    };
    // The model is checked before the source.
    let none = json!({"name": "chatOpenAI", "config": {"credential": "missing"}});
    let (l, j) = process(text_loader(&sid, "x", "summary", none)).await;
    assert_eq!(
        (&j["status"], &j["error"]["code"]),
        (&json!("FAILED"), &json!("SUMMARY_MODEL_UNAVAILABLE")),
        "{j}"
    );
    a.ok(
        Method::DELETE,
        &format!("/document-store/source/{sid}/{l}"),
        Value::Null,
    )
    .await;
    // One segment of two fails: the other one is used.
    let half = mock("IF Rust\nFAIL\n---\nAda est là.", "half", 0);
    let (l, j) = process(text_loader(&sid, &source("Ada", "Rust"), "extract", half)).await;
    assert_eq!(
        (&j["status"], &j["warnings"][0]["code"]),
        (&json!("COMPLETED_WITH_WARNINGS"), &json!("SEGMENT_FAILED")),
        "{j}"
    );
    // Only the missing one is sent again.
    a.process(&sid, &l).await;
    assert_eq!(calls("half"), 3);

    // A wrong extraction is asked twice, then reported.
    let bad = vector(&sid, json!({"model": mock("not json", "bad", 0)}));
    let insert = "/document-store/vectorstore/insert";
    let mut b = bad.clone();
    b["async"] = json!(true);
    let j = a.ok(Method::POST, insert, b).await;
    let j = a.end(&j["id"]).await;
    assert_eq!(
        (&j["status"], &j["warnings"][0]["code"]),
        (&json!("COMPLETED_WITH_WARNINGS"), &json!("GRAPH_PARTIAL")),
        "{j}"
    );
    assert_eq!(calls("bad"), 2);
    assert_eq!(
        a.get(&format!("/document-store/store/{sid}")).await["kgStatus"],
        "PARTIAL"
    );

    // Engines: what cannot be used says why and cannot be chosen.
    let e = a.get("/document-store/graph-engines").await;
    let state: Vec<(String, bool)> = e["engines"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| (x["name"].as_str().unwrap().into(), x["available"] == true))
        .collect();
    let want = [
        ("neo4j", false),
        ("ladybug", false),
        ("grafeo", true),
        ("redb", true),
    ]
    .map(|(a, b)| (a.to_string(), b));
    assert_eq!(state, want, "{e}");
    let save = async |engine: &str, kg: Value| {
        a.req(
            Method::POST,
            "/document-store/vectorstore/save",
            json!({"storeId": sid, "kgEngine": engine, "kgConfig": kg}),
        )
        .await
    };
    assert_eq!(save("ladybug", json!({})).await.status, 400);
    assert_eq!(save("neo4j", json!({})).await.status, 400);

    // Grafeo gives the same graph; then its server-like failure leaves the vectors usable.
    let r = save("grafeo", json!({"model": mock(GRAPH, "", 0)})).await;
    assert_eq!(r.status, 200, "{}", r.text);
    a.ok(Method::POST, insert, json!({"storeId": sid})).await;
    let g = a.get(&format!("/document-store/graph/{sid}/stats")).await;
    assert_eq!(g["nodesByType"]["Chunk"], 1, "{g}");
    let cred = a.ok(Method::POST, "/credentials", json!({"name": "N", "credentialName": "neo4jApi", "plainDataObj": {"url": "bolt://127.0.0.1:9", "username": "u", "password": "p"}})).await;
    let up =
        json!({"kgEngine": "neo4j", "kgConfig": json!({"credential": cred["id"]}).to_string()});
    let up = up.as_object().unwrap().clone();
    a.state
        .db
        .update(&schema::DOCUMENT_STORE, &sid, up)
        .await
        .unwrap();
    let j = a
        .ok(Method::POST, insert, json!({"storeId": sid, "async": true}))
        .await;
    let j = a.end(&j["id"]).await;
    assert_eq!(
        (&j["status"], &j["error"]["code"]),
        (&json!("FAILED"), &json!("GRAPH_ENGINE_UNAVAILABLE")),
        "{j}"
    );
    let s = a.get(&format!("/document-store/store/{sid}")).await;
    assert_eq!(
        (&s["status"], &s["kgStatus"]),
        (&json!("STALE"), &json!("FAILED"))
    );
    let q = json!({"storeId": sid, "query": "Ada"});
    let r = a
        .ok(Method::POST, "/document-store/vectorstore/query", q)
        .await;
    assert_eq!(r["docs"].as_array().unwrap().len(), 1, "{r}");
    let w = r["warnings"].as_array().unwrap();
    assert!(
        w.iter().any(|w| w["code"] == "GRAPH_ENGINE_UNAVAILABLE"),
        "{r}"
    );
    let e = a.get("/document-store/graph-engines").await;
    assert_eq!(e["engines"][0]["credentials"][0]["available"], false);
    assert!(!e.to_string().contains("\"p\""));
    let n = a
        .state
        .db
        .count(
            &schema::DOCUMENT_STORE_VECTOR,
            &Query::new().eq("storeId", sid.as_str()),
        )
        .await
        .unwrap();
    assert_eq!(n, 1);
    // The deletion does not wait for the server.
    a.ok(
        Method::DELETE,
        &format!("/document-store/store/{sid}"),
        Value::Null,
    )
    .await;
}

#[tokio::test]
async fn scanned_pages_go_to_a_model_that_reads_images() {
    let a = App::new().await;
    let sid = a.store("Scans").await;
    let pdf = {
        use base64::Engine;
        let data = base64::engine::general_purpose::STANDARD.encode(super::runs::scanned());
        json!([format!(
            "data:application/pdf;base64,{data},filename:scan.pdf"
        )])
        .to_string()
    };
    let preview = async |mode: &str, model: Value| {
        let b = json!({"storeId": sid, "loaderId": "pdfFile", "loaderConfig": {"pdfFile": pdf}, "processingMode": mode, "processingModel": model, "previewChunkCount": 5});
        a.req(Method::POST, "/document-store/loader/preview", b)
            .await
    };
    let reads =
        json!({"name": "vibeflowMockChat", "config": {"mockReply": "", "allowImageUploads": true}});
    let r = preview("extract", reads).await;
    assert_eq!(r.status, 200, "{}", r.text);
    let chunk = r.json()["chunks"][0]["pageContent"].clone();
    assert!(
        chunk
            .as_str()
            .unwrap()
            .contains("The pages of this part are the pictures, in order. [images: image/jpeg "),
        "{chunk}"
    );
    for (mode, model) in [("none", Value::Null), ("extract", mock("x", "scan", 0))] {
        let r = preview(mode, model).await;
        assert!(
            r.status == 400
                && r.text
                    .contains("No vision model configured for scanned PDF"),
            "{mode}: {}",
            r.text
        );
    }

    // « Use page images »: the pages which have text are drawn too.
    let text = {
        use base64::Engine;
        let data = base64::engine::general_purpose::STANDARD
            .encode(super::runs::pdf(&["Figure 1 shows the plan"]));
        json!([format!(
            "data:application/pdf;base64,{data},filename:plan.pdf"
        )])
        .to_string()
    };
    let body = |model: Value| json!({"storeId": sid, "loaderId": "pdfFile", "loaderName": "Plan", "loaderConfig": {"pdfFile": text}, "processingMode": "extract", "processingModel": model, "usePageImages": true, "previewChunkCount": 5});
    let reads =
        json!({"name": "vibeflowMockChat", "config": {"mockReply": "", "allowImageUploads": true}});
    let r = a
        .ok(
            Method::POST,
            "/document-store/loader/preview",
            body(reads.clone()),
        )
        .await;
    let chunk = r["chunks"][0]["pageContent"].as_str().unwrap().to_string();
    for t in [
        "Figure 1 shows the plan",
        "The pictures are the pages of this part, in order",
        "[images: image/jpeg ",
    ] {
        assert!(chunk.contains(t), "{t}: {chunk}");
    }
    let r = a
        .req(
            Method::POST,
            "/document-store/loader/preview",
            body(mock("x", "plan", 0)),
        )
        .await;
    assert!(
        r.status == 400
            && r.text
                .contains("Use page images needs a model that reads images"),
        "{}",
        r.text
    );
    // The choice is kept with the loader; without a model, it has no meaning.
    let l = a
        .ok(Method::POST, "/document-store/loader/save", body(reads))
        .await;
    assert_eq!(l["usePageImages"], true, "{l}");
    let mut none = body(Value::Null);
    none["processingMode"] = json!("none");
    none["id"] = l["id"].clone();
    let l = a
        .ok(Method::POST, "/document-store/loader/save", none)
        .await;
    assert_eq!(l["usePageImages"], false, "{l}");
}

#[tokio::test]
async fn rerankers_of_the_providers() {
    let seen = Arc::new(std::sync::Mutex::new(vec![]));
    let log = seen.clone();
    let fake = Router::new().route(
        "/rerank",
        axum::routing::post(move |h: axum::http::HeaderMap, axum::Json(b): axum::Json<Value>| async move {
            let key = h[header::AUTHORIZATION].to_str().unwrap().to_string();
            log.lock().unwrap().push((key, b["model"].clone()));
            let rows: Vec<Value> = b["documents"].as_array().unwrap().iter().enumerate()
                .map(|(i, d)| json!({"index": i, "relevance_score": if d.as_str().unwrap().contains("Rust") { 0.95 } else { 0.1 }}))
                .collect();
            axum::Json(json!({"results": rows, "data": rows}))
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/rerank", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, fake).await.unwrap() });
    let a = App::new().await;
    let sid = a.store("R").await;
    let lid = a
        .loader(text_loader(
            &sid,
            &source("Ada", "Rust"),
            "none",
            Value::Null,
        ))
        .await;
    a.process(&sid, &lid).await;
    // Without extraction model the graph holds the structure, and says it.
    a.ok(
        Method::POST,
        "/document-store/vectorstore/insert",
        vector(&sid, json!({})),
    )
    .await;
    let jobs = a.get(&format!("/document-store/jobs?storeId={sid}")).await;
    assert_eq!(jobs[0]["status"], "COMPLETED_WITH_WARNINGS");
    for (name, credential, field) in [
        ("cohere", "cohereApi", "cohereApiKey"),
        ("jina", "jinaAIApi", "jinaAIAPIKey"),
        ("voyage", "voyageAIApi", "apiKey"),
    ] {
        let c = a.ok(Method::POST, "/credentials", json!({"name": name, "credentialName": credential, "plainDataObj": {field: format!("key-{name}")}})).await;
        let conf = json!({"reranker": {"name": name, "credential": c["id"], "baseUrl": url}});
        a.ok(
            Method::POST,
            "/document-store/vectorstore/save",
            json!({"storeId": sid, "retrievalConfig": conf}),
        )
        .await;
        let r = a
            .ok(
                Method::POST,
                "/document-store/vectorstore/query",
                json!({"storeId": sid, "query": "Ada remplissage"}),
            )
            .await;
        // The other one is below the threshold.
        assert_eq!(r["docs"].as_array().unwrap().len(), 1, "{r}");
        assert!(
            r["docs"][0]["pageContent"]
                .as_str()
                .unwrap()
                .contains("Rust")
        );
        assert_eq!(
            seen.lock().unwrap().pop().unwrap().0,
            format!("Bearer key-{name}")
        );
    }
    let conf = json!({"reranker": {"name": "cohere", "credential": "none"}});
    a.ok(
        Method::POST,
        "/document-store/vectorstore/save",
        json!({"storeId": sid, "retrievalConfig": conf}),
    )
    .await;
    let r = a
        .ok(
            Method::POST,
            "/document-store/vectorstore/query",
            json!({"storeId": sid, "query": "Ada"}),
        )
        .await;
    assert!(
        r["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|w| w["code"] == "RERANKER_UNAVAILABLE"),
        "{r}"
    );
    let v = a
        .ok(
            Method::POST,
            "/document-store/vectorstore/query",
            json!({"storeId": sid, "query": "Ada", "mode": "vector"}),
        )
        .await;
    assert!(v["mode"].is_null() && v["docs"][0]["provenance"].is_null());
}

#[tokio::test]
async fn interrupted_jobs_and_available_models() {
    let a = App::new().await;
    let sid = a.store("X").await;
    let row = json!({"storeId": sid, "kind": "upsert", "status": "RUNNING"});
    let row = a
        .state
        .db
        .insert(&schema::RAG_JOB, row.as_object().unwrap().clone())
        .await
        .unwrap();
    let cfg = a.state.cfg.clone();
    let b = Inner::open(cfg).await.unwrap();
    let j =
        b.db.get(&schema::RAG_JOB, row["id"].as_str().unwrap())
            .await
            .unwrap()
            .unwrap();
    // With other processes running, the job may be theirs.
    let alone = a.state.queue.is_none();
    assert_eq!(j["status"], if alone { "FAILED" } else { "RUNNING" });
    // Models without credential are not offered.
    let names = async || -> Vec<String> {
        let l = a.get("/document-store/components/chatmodels").await;
        l.as_array()
            .unwrap()
            .iter()
            .map(|n| n["name"].as_str().unwrap().to_string())
            .filter(|n| n != "chatOllama")
            .collect()
    };
    assert!(names().await.is_empty());
    a.ok(
        Method::POST,
        "/credentials",
        json!({"name": "K", "credentialName": "openAIApi", "plainDataObj": {"openAIApiKey": "x"}}),
    )
    .await;
    assert!(names().await.contains(&"chatOpenAI".to_string()));
    // With « Use page images », only the models that read images.
    let l = a
        .get("/document-store/components/chatmodels?images=true")
        .await;
    let only: Vec<&str> = l
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|n| n["name"].as_str())
        .collect();
    assert!(only.contains(&"chatOpenAI"), "{only:?}");
    assert!(
        only.iter().all(|n| vibeflow_llm::reads_images(n)),
        "{only:?}"
    );
    // The preview of a hybrid store shows its fixed chunks and writes nothing.
    let mut p = text_loader(&sid, &source("Ada", "Rust"), "none", Value::Null);
    p["previewChunkCount"] = json!(5);
    let r = a
        .ok(Method::POST, "/document-store/loader/preview", p)
        .await;
    assert_eq!(
        (&r["totalSegments"], &r["totalChunks"]),
        (&json!(2), &json!(2)),
        "{r}"
    );
    assert_eq!(
        a.get(&format!("/document-store/store/{sid}")).await["status"],
        "EMPTY"
    );
}
