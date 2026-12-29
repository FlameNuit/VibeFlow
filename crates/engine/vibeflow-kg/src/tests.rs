use super::*;
use serde_json::json;
use std::collections::HashMap;

fn from(source: &str, chunk: &str) -> Provenance {
    Provenance {
        document_id: format!("doc-{source}"),
        document_version: 1,
        source_id: source.into(),
        segment_id: "s".into(),
        chunk_id: Some(chunk.into()),
        ..Default::default()
    }
}

fn types() -> Vec<String> {
    ENTITY_TYPES.iter().map(|t| t.to_string()).collect()
}

/// Chunk node, then what the model found in it.
fn read(g: &mut Graph, source: &str, chunk: &str, answer: Value) -> usize {
    let p = from(source, chunk);
    let id = format!("chunk:{chunk}");
    g.upsert_node(Node::new(id.clone(), kind::CHUNK, chunk, p.clone()));
    let s = Source {
        store: "st",
        chunk_node: &id,
        from: p,
        extractor: "mock",
        min_confidence: 0.5,
    };
    Extraction::parse(&answer, &types())
        .unwrap()
        .apply(g, &s, None)
}

#[test]
fn the_same_name_gives_one_entity() {
    let mut g = Graph::default();
    let e = |n: &str| json!({"entities": [{"name": n, "type": "organization", "confidence": 0.9}]});
    read(&mut g, "a", "1", e("OpenAI"));
    read(&mut g, "a", "2", e("  openai "));
    read(&mut g, "a", "3", e("Société Générale"));
    let alias = json!({"entities": [{"name": "SG", "type": "Organization", "aliases": ["societe generale"], "confidence": 1}]});
    read(&mut g, "a", "4", alias);
    // Another type is another thing.
    read(
        &mut g,
        "a",
        "5",
        json!({"entities": [{"name": "OpenAI", "type": "Product"}]}),
    );
    let s = g.stats(None);
    assert_eq!(s.nodes_by_type["Entity"], 3);
    assert_eq!(s.relations_by_type["MENTIONS"], 5);
    let sg = g.node(&g.search("SG", &["Entity"], 1)[0].id).unwrap();
    assert_eq!(
        (sg.name.as_str(), &sg.aliases[..]),
        ("Société Générale", &["SG".to_string()][..])
    );
}

#[test]
fn close_vectors_are_merged() {
    let mut g = Graph::default();
    let answer = |n: &str| {
        Extraction::parse(
            &json!({"entities": [{"name": n, "type": "Technology"}]}),
            &types(),
        )
        .unwrap()
    };
    let v = HashMap::from([
        ("JavaScript".to_string(), vec![1.0, 0.0]),
        ("JS lang".to_string(), vec![0.99, 0.05]),
        ("Rust".to_string(), vec![0.0, 1.0]),
    ]);
    g.upsert_node(Node::new("c".into(), kind::CHUNK, "c", from("a", "1")));
    let s = Source {
        store: "st",
        chunk_node: "c",
        from: from("a", "1"),
        extractor: "mock",
        min_confidence: 0.5,
    };
    for n in ["JavaScript", "JS lang", "Rust"] {
        answer(n).apply(&mut g, &s, Some((&v, 0.92)));
    }
    assert_eq!(g.stats(None).nodes_by_type["Entity"], 2);
}

#[test]
fn weak_relations_are_ignored_and_counted() {
    let mut g = Graph::default();
    let a = json!({
        "entities": [{"name": "Ada", "type": "Person"}, {"name": "ACME", "type": "Organization"}],
        "relations": [
            {"source": "Ada", "target": "ACME", "label": "Works for", "confidence": 0.9},
            {"source": "ACME", "target": "Ada", "label": "owns", "confidence": 0.3},
            {"source": "Ada", "target": "nobody", "label": "knows", "confidence": 1}],
    });
    assert_eq!(read(&mut g, "a", "1", a), 1);
    let s = g.stats(None);
    assert_eq!(s.relations_by_type["RELATED_TO"], 1);
    let ada = &g.search("ada", &[], 1)[0].id;
    let r = g.relations_of(ada);
    assert!(
        r.iter()
            .any(|r| r.label == "works_for" && r.confidence == 0.9)
    );
}

#[test]
fn wrong_answers_are_refused() {
    let t = types();
    for v in [
        json!([]),
        json!({}),
        json!({"entities": "x"}),
        json!({"a": 1}),
    ] {
        assert!(Extraction::parse(&v, &t).is_none(), "{v}");
    }
    assert!(Extraction::parse(&json!({"entities": []}), &t).is_some());
}

#[test]
fn a_source_takes_only_its_own_contribution_away() {
    let mut g = Graph::default();
    let ada = json!({"entities": [{"name": "Ada", "type": "Person"}, {"name": "Alan", "type": "Person"}], "relations": [{"source": "Ada", "target": "Alan", "label": "knows", "confidence": 1}]});
    read(&mut g, "a", "1", ada);
    read(
        &mut g,
        "b",
        "2",
        json!({"entities": [{"name": "Ada", "type": "Person"}]}),
    );
    g.written();
    let gone = g.forget(|p| p.source_id == "a");
    // Alan and the chunk; « knows » and the two mentions of the chunk.
    assert_eq!(gone, (2, 3));
    let s = g.stats(None);
    assert_eq!((s.nodes, s.relations), (2, 1));
    let ada = g.node(&g.search("ada", &[], 1)[0].id).unwrap();
    assert_eq!(ada.provenance.len(), 1);
    assert!(g.changes().nodes.contains(&ada.id));
    assert_eq!(g.changes().removed_nodes.len(), 2);
    // The name of a removed entity can be used again.
    read(
        &mut g,
        "b",
        "3",
        json!({"entities": [{"name": "Alan", "type": "Person"}]}),
    );
    assert_eq!(g.stats(None).nodes_by_type["Entity"], 2);
}

#[test]
fn chunks_are_found_through_the_relations() {
    let mut g = Graph::default();
    read(
        &mut g,
        "a",
        "1",
        json!({"entities": [{"name": "Ada", "type": "Person"}]}),
    );
    read(
        &mut g,
        "a",
        "2",
        json!({
            "entities": [{"name": "Ada", "type": "Person"}, {"name": "ACME", "type": "Organization"}],
            "relations": [{"source": "Ada", "target": "ACME", "label": "works_for", "confidence": 0.8}]}),
    );
    read(
        &mut g,
        "a",
        "3",
        json!({"entities": [{"name": "ACME", "type": "Organization"}]}),
    );
    let start = g.mentioned("Où travaille Ada ?", None, 5);
    assert_eq!(start.len(), 1);
    let (hits, used) = g.chunks_near(&start, 2);
    let score = |c: &str| {
        hits.iter()
            .find(|h| h.id == format!("chunk:{c}"))
            .map(|h| h.score)
    };
    assert_eq!((score("1"), score("2")), (Some(1.0), Some(1.0)));
    // Confidence 0.8, one relation away.
    assert!((score("3").unwrap() - 0.4).abs() < 1e-6);
    assert_eq!(used.len(), 1);
    assert!(g.mentioned("Adage", None, 5).is_empty());
}

#[test]
fn pages_of_the_graph_hold_their_relations_once() {
    let mut g = Graph::default();
    for i in 0..30 {
        let id = format!("n{i:02}");
        g.upsert_node(Node::new(id.clone(), kind::ENTITY, &id, from("a", "1")));
        if i > 0 {
            assert!(g.upsert_relation(Relation::new(
                "n00",
                relation::RELATED_TO,
                "x",
                &id,
                from("a", "1")
            )));
        }
    }
    let f = Filter::default();
    let (one, two) = (g.page(&f, 0, 20), g.page(&f, 20, 20));
    assert_eq!((one.nodes.len(), one.total, two.nodes.len()), (20, 30, 10));
    assert_eq!(one.nodes[0].id, "n00");
    assert_eq!((one.relations.len(), two.relations.len()), (19, 10));
    let other = Filter {
        source: Some("b".into()),
        ..Default::default()
    };
    assert_eq!(g.page(&other, 0, 20).total, 0);
    assert_eq!(g.neighbours(&["n05"], 1, 100).nodes.len(), 2);
}

/// 100 nodes, 300 relations, then changes and removals: what is read again is what was written.
async fn contract(engine: Engine, server: Option<&Connection>) {
    let dir = tempfile::tempdir().unwrap();
    let store = format!("test-{}", short_hash(&[&now(), engine.id()]));
    let mut g = Graph::default();
    for i in 0..100 {
        let source = if i % 2 == 0 { "a" } else { "b" };
        let mut n = Node::new(
            format!("{store}:{i}"),
            kind::ENTITY,
            format!("É « {i} »"),
            from(source, "1"),
        );
        n.props.insert("type".into(), json!("Other"));
        g.upsert_node(n);
    }
    for i in 0..300 {
        let (a, b) = (
            format!("{store}:{}", i % 100),
            format!("{store}:{}", (i * 7 + 1) % 100),
        );
        let label = format!("l{}", i / 100);
        assert!(g.upsert_relation(Relation::new(
            &a,
            relation::RELATED_TO,
            &label,
            &b,
            from("a", "1")
        )));
    }
    let check = |g: &Graph, nodes: Vec<Node>, relations: Vec<Relation>| {
        let same = Graph::load(nodes, relations);
        assert_eq!(same.stats(None), g.stats(None), "{}", engine.id());
        for n in g.nodes() {
            assert_eq!(Some(n), same.node(&n.id));
            assert_eq!(g.relations_of(&n.id).len(), same.relations_of(&n.id).len());
        }
    };
    {
        let s = open(engine, &store, dir.path(), server).await.unwrap();
        s.write(&g, g.changes()).await.unwrap();
        g.written();
        // Written twice: nothing is doubled.
        let first = format!("{store}:0");
        let mut n = g.node(&first).unwrap().clone();
        n.description = "changed".into();
        g.upsert_node(n);
        g.forget(|p| p.source_id == "b");
        s.write(&g, g.changes()).await.unwrap();
        g.written();
        let (n, r) = s.load().await.unwrap();
        assert_eq!(n.len(), 50);
        check(&g, n, r);
    }
    let s = open(engine, &store, dir.path(), server).await.unwrap();
    s.health().await.unwrap();
    let (n, r) = s.load().await.unwrap();
    check(&g, n, r);
    s.clear().await.unwrap();
}

#[tokio::test]
async fn redb_keeps_the_graph() {
    contract(Engine::Redb, None).await;
}

#[tokio::test]
async fn grafeo_keeps_the_graph() {
    contract(Engine::Grafeo, None).await;
}

/// Needs a server: `VIBEFLOW_TEST_NEO4J=bolt://localhost:7687|neo4j|password`.
#[tokio::test]
#[ignore = "needs a Neo4j server"]
async fn neo4j_keeps_the_graph() {
    let v = std::env::var("VIBEFLOW_TEST_NEO4J").unwrap();
    let p: Vec<&str> = v.split('|').collect();
    let c = Connection {
        url: p[0].into(),
        user: p[1].into(),
        password: p[2].into(),
    };
    contract(Engine::Neo4j, Some(&c)).await;
}

#[tokio::test]
async fn an_engine_that_cannot_be_used_says_why() {
    let dir = tempfile::tempdir().unwrap();
    let e = async |e, c: Option<&Connection>| match open(e, "s", dir.path(), c).await {
        Ok(_) => panic!("opened"),
        Err(e) => e.to_string(),
    };
    assert!(
        e(Engine::Ladybug, None)
            .await
            .contains("does not contain the LadybugDB")
    );
    assert!(e(Engine::Neo4j, None).await.contains("credential"));
    let c = Connection {
        url: "bolt://127.0.0.1:9".into(),
        user: "neo4j".into(),
        password: "x".into(),
    };
    assert!(!e(Engine::Neo4j, Some(&c)).await.is_empty());
}

#[test]
fn names() {
    assert_eq!(normalize("  Société   Générale "), "societe generale");
    assert_eq!(normalize("C++"), "c");
    assert_eq!(normalize("++"), "++");
}
