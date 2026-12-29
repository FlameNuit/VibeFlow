//! Hybrid search: optimised question, axes and variants, three retrievers, fusion, reranking,
//! context (`RAG_HYBRIDE_GRAPHE_CONNAISSANCES.md` §10 to §12). A step that cannot work says so
//! and the search goes on with the others.

use super::pipeline::ask;
use super::{Row, VIEW, Vector, external, object, store, text};
use crate::auth::User;
use crate::error::{ApiError, ApiResult};
use crate::services::{chat_model, credential_data};
use crate::state::{AppState, obj};
use axum::Json;
use axum::extract::{Path, State};
use serde_json::{Map, Value, json};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Instant;
use vibeflow_db::{json_col, str_col};
use vibeflow_kg::{Provenance, Relation};
use vibeflow_llm::{ChatMessage, ChatModel, extract_json};
use vibeflow_node_api::Document;
use vibeflow_node_api::runtime::CancellationToken;
use vibeflow_rag::{Passage, RRF_K, normalize, rrf, sort};

const MAX_RESULTS: usize = 50;
const FALLBACK_RESULTS: usize = 5;

struct Options {
    k: usize,
    axes: usize,
    variants: usize,
    depth: usize,
    top_k: usize,
    threshold: f32,
    context_tokens: usize,
    retrievers: Vec<String>,
    /// `{name, config}` of the model that prepares the question.
    model: Value,
    /// `{name, credential, model, baseUrl, config}`
    reranker: Value,
}

impl Options {
    /// Settings of the store, replaced by those of the request.
    fn new(row: &Row, over: &Value) -> Self {
        let mut c = json_col(row, "retrievalConfig")
            .map(|v| object(&v))
            .unwrap_or_default();
        c.extend(object(over).into_iter().filter(|(_, v)| !v.is_null()));
        let number = |k: &str, default: f64, min: f64, max: f64| {
            let v = c.get(k);
            v.and_then(Value::as_f64)
                .or_else(|| v?.as_str()?.trim().parse().ok())
                .unwrap_or(default)
                .clamp(min, max)
        };
        let all = ["semantic", "keyword", "graph"];
        let retrievers = match c.get("retrievers").and_then(Value::as_array) {
            Some(l) if !l.is_empty() => l
                .iter()
                .filter_map(Value::as_str)
                .filter(|r| all.contains(r))
                .map(String::from)
                .collect(),
            _ => all.map(String::from).to_vec(),
        };
        Self {
            k: number("k", 20.0, 1.0, 100.0) as usize,
            axes: number("axes", 3.0, 1.0, 3.0) as usize,
            variants: number("variants", 4.0, 1.0, 4.0) as usize,
            depth: number("graphDepth", 2.0, 0.0, 3.0) as usize,
            top_k: number("topK", MAX_RESULTS as f64, 1.0, MAX_RESULTS as f64) as usize,
            threshold: number("rerankThreshold", 0.2, 0.0, 1.0) as f32,
            context_tokens: number("contextMaxTokens", 8000.0, 100.0, 1_000_000.0) as usize,
            retrievers,
            model: c.get("model").cloned().unwrap_or_default(),
            reranker: c.get("reranker").cloned().unwrap_or_default(),
        }
    }
}

// ------------------------------------------------------------------ trace

/// What happened, step by step, shown by « Test RAG ».
struct Trace {
    steps: Vec<Value>,
    warnings: Vec<Value>,
}

struct Step {
    name: &'static str,
    at: Instant,
    started: String,
}

fn begin(name: &'static str) -> Step {
    Step {
        name,
        at: Instant::now(),
        started: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
    }
}

impl Trace {
    /// `problem`: code and message of a step that failed or was skipped.
    fn end(
        &mut self,
        step: Step,
        status: &str,
        summary: String,
        data: Value,
        problems: &[(&str, String)],
    ) {
        let warnings: Vec<Value> = problems
            .iter()
            .map(|(c, m)| json!({"code": c, "message": m}))
            .collect();
        self.warnings.extend(warnings.clone());
        let ms = (step.at.elapsed().as_secs_f64() * 10_000.0).round() / 10.0;
        self.steps.push(json!({"name": step.name, "status": status, "started_at": step.started, "duration_ms": ms, "summary": summary, "warnings": warnings, "data": data}));
    }
}

// ------------------------------------------------------------------ preparation of the question

async fn json_answer(
    model: &dyn ChatModel,
    system: &str,
    user: String,
    schema: Value,
    cancel: &CancellationToken,
) -> Result<Value, String> {
    let messages = vec![ChatMessage::system(system), ChatMessage::user(user)];
    let t = ask(model, messages, Some(schema), cancel)
        .await
        .map_err(|e| e.message)?;
    extract_json(&t).ok_or_else(|| "the model did not return a JSON object".into())
}

fn strings(v: &Value) -> Vec<String> {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty())
        .collect()
}

/// Without repetition, in the same order.
fn unique(list: Vec<String>) -> Vec<String> {
    let mut seen = HashSet::new();
    list.into_iter()
        .filter(|t| seen.insert(vibeflow_kg::normalize(t)))
        .collect()
}

const OPTIMIZE: &str = "You prepare a question for a search in documents. Rewrite it so that it can be understood alone and found easily: explicit terms, abbreviations developed, no politeness. Keep its language, its meaning and its proper names. Answer with a JSON object: {\"query\": \"...\"}.";
const DECOMPOSE: &str = "You divide a question into independent search axes. A simple question has one axis: itself. A question that asks for several things has one axis for each of them. Keep the language of the question. Answer with a JSON object: {\"axes\": [\"...\"]}.";
const VARIANTS: &str = "You write variants of search queries: synonyms, another wording, a list of keywords. Keep the meaning, the proper names and the language of each query. Answer with a JSON object: {\"variants\": [[\"...\"], [\"...\"]]}: one list for each query, in the same order.";

/// Axes with their variants, the first variant being the axis itself.
async fn prepare(
    model: Option<&dyn ChatModel>,
    missing: Option<String>,
    query: &str,
    o: &Options,
    t: &mut Trace,
    cancel: &CancellationToken,
) -> Vec<Vec<String>> {
    let one = |q: &str| json!({"type": "object", "properties": {"query": {"type": "string"}}, "required": ["query"], "description": q});
    let Some(model) = model else {
        let (code, m) = (
            "optimizer_skipped",
            missing.unwrap_or_else(|| "No model is chosen to prepare the question".into()),
        );
        let step = begin("Optimization");
        let data = json!({"original": query, "optimized": null});
        t.end(
            step,
            "skipped",
            "The original question is used".into(),
            data,
            &[(code, m)],
        );
        let step = begin("Decomposition");
        t.end(
            step,
            "skipped",
            "1 axis".into(),
            json!({"axes": [query]}),
            &[],
        );
        let step = begin("Variants");
        t.end(
            step,
            "skipped",
            "1 variant".into(),
            json!({"variants": [[query]]}),
            &[],
        );
        return vec![vec![query.into()]];
    };

    let step = begin("Optimization");
    let answer = json_answer(model, OPTIMIZE, query.into(), one(""), cancel).await;
    let optimized = match answer.map(|v| text(&v, "query").trim().to_string()) {
        Ok(q) if !q.is_empty() => {
            let data = json!({"original": query, "optimized": q});
            t.end(step, "ok", q.clone(), data, &[]);
            q
        }
        r => {
            let m = format!(
                "The question was not optimised: {}",
                r.err().unwrap_or_else(|| "empty answer".into())
            );
            let data = json!({"original": query, "optimized": null});
            t.end(
                step,
                "failed",
                "The original question is used".into(),
                data,
                &[("optimizer_skipped", m)],
            );
            query.to_string()
        }
    };

    let list = json!({"type": "array", "items": {"type": "string"}});
    let step = begin("Decomposition");
    let mut axes = vec![optimized.clone()];
    if o.axes > 1 {
        let schema = json!({"type": "object", "properties": {"axes": list}, "required": ["axes"]});
        let ask = format!("At most {} axes.\n\nQuestion: {optimized}", o.axes);
        match json_answer(model, DECOMPOSE, ask, schema, cancel).await {
            Ok(v) => {
                let found = unique(strings(&v["axes"]));
                if !found.is_empty() {
                    axes = found;
                    axes.truncate(o.axes);
                }
                let s = format!("{} axes", axes.len());
                t.end(step, "ok", s, json!({"axes": axes}), &[]);
            }
            Err(e) => t.end(
                step,
                "failed",
                "1 axis".into(),
                json!({"axes": axes}),
                &[(
                    "decomposition_skipped",
                    format!("The question was not divided: {e}"),
                )],
            ),
        }
    } else {
        t.end(step, "skipped", "1 axis".into(), json!({"axes": axes}), &[]);
    }

    let step = begin("Variants");
    let mut out: Vec<Vec<String>> = axes.iter().map(|a| vec![a.clone()]).collect();
    let mut problem = vec![];
    if o.variants > 1 {
        let schema = json!({"type": "object", "properties": {"variants": {"type": "array", "items": list}}, "required": ["variants"]});
        let lines: Vec<String> = axes
            .iter()
            .enumerate()
            .map(|(i, a)| format!("{}. {a}", i + 1))
            .collect();
        let ask = format!(
            "At most {} variants for each query.\n\n{}",
            o.variants - 1,
            lines.join("\n")
        );
        match json_answer(model, VARIANTS, ask, schema, cancel).await {
            Ok(v) => {
                for (i, a) in out.iter_mut().enumerate() {
                    a.extend(strings(&v["variants"][i]));
                }
            }
            Err(e) => problem.push(("variants_skipped", format!("No variant was written: {e}"))),
        }
    }
    // The original question is always searched, inside the number of variants.
    for (i, a) in out.iter_mut().enumerate() {
        if i == 0 && vibeflow_kg::normalize(&a[0]) != vibeflow_kg::normalize(query) {
            let at = 1.min(o.variants - 1);
            a.insert(at, query.into());
        }
        *a = unique(std::mem::take(a));
        a.truncate(o.variants);
    }
    let n: usize = out.iter().map(Vec::len).sum();
    let status = if problem.is_empty() { "ok" } else { "failed" };
    t.end(
        step,
        status,
        format!("{} axes, {n} variants", out.len()),
        json!({"variants": out}),
        &problem,
    );
    out
}

// ------------------------------------------------------------------ search

struct Found {
    /// Place in the index.
    at: usize,
    score: f32,
    before: f32,
    methods: Vec<&'static str>,
}

pub struct Answer {
    /// Results with their provenance, best first.
    pub results: Vec<Value>,
    /// Passages of the context, numbered from 1.
    pub documents: Vec<Document>,
    pub context: vibeflow_rag::Context,
    facts: Vec<String>,
    pub warnings: Vec<Value>,
    steps: Vec<Value>,
}

/// One list of results: retriever, axis, variant, chunks with their score.
struct List {
    method: &'static str,
    axis: usize,
    variant: String,
    hits: Vec<(String, f32)>,
}

fn lists_out(lists: &[List], method: &str, all: &HashMap<&str, usize>, index: &[Vector]) -> Value {
    let hits = |l: &List| -> Vec<Value> {
        l.hits
            .iter()
            .enumerate()
            .map(|(i, (c, s))| {
                let extract: String = all
                    .get(c.as_str())
                    .map(|i| index[*i].doc.page_content.chars().take(160).collect())
                    .unwrap_or_default();
                json!({"rank": i + 1, "chunkId": c, "score": s, "extract": extract})
            })
            .collect()
    };
    lists
        .iter()
        .filter(|l| l.method == method)
        .map(|l| json!({"axis": l.axis + 1, "variant": l.variant, "hits": hits(l)}))
        .collect()
}

async fn vectors_of(
    s: &AppState,
    ws: &str,
    row: &Row,
    index: &[Vector],
    texts: &[String],
) -> Result<Vec<Vec<f32>>, ApiError> {
    let e = super::embedder(s, ws, row).await?;
    if index.iter().any(|v| v.model != e.id) {
        return Err(ApiError::bad_request(
            "The embedding model or the vector store has changed since the last upsert: upsert the document store again",
        ));
    }
    e.embed(texts).await
}

fn provenance(v: &Vector, score: f32, methods: &[&str], now: &str) -> Provenance {
    let m = &v.doc.metadata;
    let get = |k: &str| m.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    Provenance {
        document_id: get("source_id"),
        document_version: m
            .get("document_version")
            .and_then(Value::as_u64)
            .unwrap_or(1) as u32,
        source_id: v.loader.clone(),
        segment_id: get("segment_id"),
        chunk_id: Some(v.chunk.clone()),
        retrieval_method: Some(match methods {
            [one] => one.to_string(),
            _ => "fused".into(),
        }),
        score: Some(score),
        timestamp: now.into(),
        ..Default::default()
    }
}

fn fact(r: &Relation, names: &HashMap<String, String>) -> Option<String> {
    Some(format!(
        "{} —{}→ {}",
        names.get(&r.from)?,
        r.label,
        names.get(&r.to)?
    ))
}

/// Whole search of §10.
pub async fn search(
    s: &AppState,
    ws: &str,
    row: &Row,
    query: &str,
    over: &Value,
    cancel: &CancellationToken,
) -> Result<Answer, ApiError> {
    let sid = str_col(row, "id");
    let o = Options::new(row, over);
    let mut t = Trace {
        steps: vec![],
        warnings: vec![],
    };
    let index: Arc<Vec<Vector>> = super::index(s, sid).await?;
    if index.is_empty() {
        return Err(ApiError::bad_request(format!(
            "The document store {} is empty: upsert it first",
            str_col(row, "name")
        )));
    }
    let place: HashMap<&str, usize> = index
        .iter()
        .enumerate()
        .map(|(i, v)| (v.chunk.as_str(), i))
        .collect();

    let (model, missing) = if text(&o.model, "name").is_empty() {
        (None, None)
    } else {
        match chat_model(s, ws, &o.model).await {
            Ok(m) => (Some(m), None),
            Err(e) => (
                None,
                Some(format!("The model of the question is unavailable: {e}")),
            ),
        }
    };
    let axes = prepare(model.as_deref(), missing, query, &o, &mut t, cancel).await;
    let flat: Vec<(usize, String)> = axes
        .iter()
        .enumerate()
        .flat_map(|(i, a)| a.iter().map(move |v| (i, v.clone())))
        .collect();
    let on = |r: &str| o.retrievers.iter().any(|x| x == r);
    let mut lists: Vec<List> = vec![];
    let mut errors = vec![];
    let summary = |lists: &[List], m: &str| {
        let n: usize = lists
            .iter()
            .filter(|l| l.method == m)
            .map(|l| l.hits.len())
            .sum();
        format!("{n} hits")
    };
    let off = || "Switched off".to_string();

    // Semantic.
    let step = begin("Semantic");
    let mut vectors: Vec<Vec<f32>> = vec![];
    if on("semantic") {
        let texts: Vec<String> = flat.iter().map(|f| f.1.clone()).collect();
        let searched = async {
            vectors = vectors_of(s, ws, row, &index, &texts).await?;
            external::nearest(s, ws, row, &index, &vectors, &texts, o.k).await
        };
        match searched.await {
            Ok(found) => {
                for ((axis, variant), found) in flat.iter().zip(found) {
                    let hits = found
                        .into_iter()
                        .filter(|h| h.1 > 0.0)
                        .map(|(i, score)| (index[i].chunk.clone(), score))
                        .collect();
                    lists.push(List {
                        method: "semantic",
                        axis: *axis,
                        variant: variant.clone(),
                        hits,
                    });
                }
                let data = lists_out(&lists, "semantic", &place, &index);
                t.end(step, "ok", summary(&lists, "semantic"), data, &[]);
            }
            Err(e) => {
                errors.push(e.message.clone());
                t.end(
                    step,
                    "failed",
                    "0 hits".into(),
                    json!([]),
                    &[("SEMANTIC_FAILED", e.message)],
                );
            }
        }
    } else {
        t.end(step, "skipped", off(), json!([]), &[]);
    }

    // Keywords.
    let step = begin("Keyword");
    if on("keyword") {
        let (dir, queries, k) = (super::graph::keyword_dir(s, sid), flat.clone(), o.k);
        let r = tokio::task::spawn_blocking(move || {
            queries
                .into_iter()
                .map(|(axis, variant)| {
                    let hits = vibeflow_rag::keyword::search(&dir, &variant, k)?;
                    Ok(List {
                        method: "keyword",
                        axis,
                        variant,
                        hits,
                    })
                })
                .collect::<Result<Vec<_>, vibeflow_rag::RagError>>()
        })
        .await
        .map_err(ApiError::internal)?;
        match r {
            Ok(l) => {
                lists.extend(l);
                let data = lists_out(&lists, "keyword", &place, &index);
                t.end(step, "ok", summary(&lists, "keyword"), data, &[]);
            }
            Err(e) => {
                let m = e.to_string();
                errors.push(m.clone());
                let p = [("KEYWORD_INDEX_MISSING", m)];
                t.end(step, "failed", "0 hits".into(), json!([]), &p);
            }
        }
    } else {
        t.end(step, "skipped", off(), json!([]), &[]);
    }

    // Graph.
    let step = begin("Graph");
    let mut facts: Vec<(f32, String)> = vec![];
    let mut used_nodes: HashSet<String> = HashSet::new();
    if str_col(row, "kgEngine") == "none" {
        let m = "This store has no knowledge graph".to_string();
        t.end(step, "skipped", m, json!([]), &[]);
    } else if on("graph") {
        match super::graph::open(s, ws, row).await {
            Ok(open) => {
                let g = open.graph.read().await;
                let mut relations: HashMap<String, Relation> = HashMap::new();
                for (i, (axis, variant)) in flat.iter().enumerate() {
                    let start = g.mentioned(variant, vectors.get(i).map(Vec::as_slice), 10);
                    let (chunks, used) = g.chunks_near(&start, o.depth);
                    used_nodes.extend(start.iter().map(|h| h.id.clone()));
                    relations.extend(used.into_iter().map(|r| (r.id.clone(), r)));
                    let hits = chunks
                        .into_iter()
                        .filter_map(|h| {
                            let id = h.id.rsplit(':').next()?.to_string();
                            Some((id, h.score))
                        })
                        .take(o.k)
                        .collect();
                    lists.push(List {
                        method: "graph",
                        axis: *axis,
                        variant: variant.clone(),
                        hits,
                    });
                }
                let mut names = HashMap::new();
                for r in relations.values() {
                    for id in [&r.from, &r.to] {
                        if let Some(n) = g.node(id) {
                            names.insert(id.clone(), n.name.clone());
                        }
                        used_nodes.insert(id.clone());
                    }
                }
                facts = relations
                    .values()
                    .filter_map(|r| Some((r.confidence, fact(r, &names)?)))
                    .collect();
                facts.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
                facts.truncate(50);
                let ids: Vec<&str> = used_nodes.iter().map(String::as_str).collect();
                let sub = g.neighbours(&ids, 0, 200);
                let data = json!({"lists": lists_out(&lists, "graph", &place, &index), "subgraph": {"nodes": sub.nodes, "relations": sub.relations}});
                t.end(step, "ok", summary(&lists, "graph"), data, &[]);
            }
            Err(e) => {
                errors.push(e.message.clone());
                let p = [("GRAPH_ENGINE_UNAVAILABLE", e.message)];
                t.end(step, "failed", "0 hits".into(), json!([]), &p);
            }
        }
    } else {
        t.end(step, "skipped", off(), json!([]), &[]);
    }
    if lists.is_empty() {
        return Err(ApiError::bad_request(if errors.is_empty() {
            "No retriever is active".to_string()
        } else {
            errors.join("; ")
        }));
    }
    // A chunk deleted since the last upsert is not a result.
    for l in &mut lists {
        l.hits.retain(|h| place.contains_key(h.0.as_str()));
    }

    // Fusion of the retrievers and of the variants of each axis, then of the axes.
    let step = begin("Axis fusion");
    let ids: Vec<(usize, Vec<String>)> = lists
        .iter()
        .map(|l| (l.axis, l.hits.iter().map(|h| h.0.clone()).collect()))
        .collect();
    let per_axis: Vec<Vec<(String, f32)>> = (0..axes.len())
        .map(|a| {
            let mine = ids.iter().filter(|l| l.0 == a).map(|l| l.1.as_slice());
            rrf(mine, RRF_K)
        })
        .collect();
    let shown: Vec<Value> = per_axis
        .iter()
        .enumerate()
        .map(|(i, l)| {
            let hits: Vec<Value> = l
                .iter()
                .take(MAX_RESULTS)
                .enumerate()
                .map(|(r, h)| json!({"rank": r + 1, "chunkId": h.0, "score": h.1}))
                .collect();
            json!({"axis": i + 1, "query": axes[i][0], "hits": hits})
        })
        .collect();
    let s1 = format!("{} axes", per_axis.len());
    t.end(step, "ok", s1, json!(shown), &[]);

    let step = begin("Global fusion");
    let mut merged: HashMap<String, f32> = HashMap::new();
    for (id, score) in per_axis.iter().flatten() {
        let x = merged.entry(id.clone()).or_default();
        *x = x.max(*score);
    }
    let mut merged: Vec<(String, f32)> = merged.into_iter().collect();
    sort(&mut merged);
    normalize(&mut merged);
    let mut contents = HashSet::new();
    let mut found: Vec<Found> = merged
        .iter()
        .filter_map(|(id, score)| {
            let at = *place.get(id.as_str())?;
            // The same text in two sources is one result.
            contents.insert(index[at].doc.page_content.trim()).then(|| {
                let mut methods: Vec<&'static str> = lists
                    .iter()
                    .filter(|l| l.hits.iter().any(|h| h.0 == *id))
                    .map(|l| l.method)
                    .collect();
                methods.sort_unstable();
                methods.dedup();
                Found {
                    at,
                    score: *score,
                    before: *score,
                    methods,
                }
            })
        })
        .collect();
    found.truncate(MAX_RESULTS);
    let shown: Vec<Value> = found
        .iter()
        .enumerate()
        .map(|(i, f)| json!({"rank": i + 1, "chunkId": index[f.at].chunk, "score": f.score, "methods": f.methods}))
        .collect();
    let s1 = format!("{} results", found.len());
    t.end(step, "ok", s1, json!(shown), &[]);

    // Reranking.
    let step = begin("Reranking");
    let name = text(&o.reranker, "name");
    if name.is_empty() || name == "none" {
        t.end(
            step,
            "skipped",
            "Order of the fusion".into(),
            json!([]),
            &[(
                "reranker_skipped",
                "No reranker is configured: the results keep the order of the fusion".into(),
            )],
        );
    } else {
        let texts: Vec<&str> = found
            .iter()
            .map(|f| index[f.at].doc.page_content.as_str())
            .collect();
        match rerank(s, ws, &o, query, &texts, cancel).await {
            Ok(scores) => {
                for (f, x) in found.iter_mut().zip(scores) {
                    f.score = x;
                }
                found.sort_by(|a, b| {
                    b.score
                        .total_cmp(&a.score)
                        .then(b.before.total_cmp(&a.before))
                });
                let data: Vec<Value> = found
                    .iter()
                    .enumerate()
                    .map(|(i, f)| json!({"rank": i + 1, "chunkId": index[f.at].chunk, "before": f.before, "after": f.score}))
                    .collect();
                t.end(
                    step,
                    "ok",
                    format!("{name}: {} results", found.len()),
                    json!(data),
                    &[],
                );
            }
            Err(e) => t.end(
                step,
                "failed",
                "Order of the fusion".into(),
                json!([]),
                &[(
                    "RERANKER_UNAVAILABLE",
                    format!("Reranker unavailable — results not reranked ({e})"),
                )],
            ),
        }
    }

    // Selection.
    let step = begin("Selection");
    let total = found.len();
    let above = found.iter().filter(|f| f.score >= o.threshold).count();
    let mut problem = vec![];
    if above == 0 && total > 0 {
        found.truncate(FALLBACK_RESULTS.min(o.top_k));
        problem.push((
            "below_threshold",
            format!(
                "No result reaches the threshold {}: the best ones are kept",
                o.threshold
            ),
        ));
    } else {
        found.retain(|f| f.score >= o.threshold);
        found.truncate(o.top_k);
    }
    let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let results: Vec<Value> = found
        .iter()
        .map(|f| {
            let v = &index[f.at];
            let p = provenance(v, f.score, &f.methods, &now);
            json!({"id": v.chunk, "pageContent": v.doc.page_content, "metadata": v.doc.metadata, "score": f.score, "scoreBefore": f.before, "methods": f.methods, "provenance": p})
        })
        .collect();
    t.end(
        step,
        "ok",
        format!("{} of {total} results", results.len()),
        json!({"threshold": o.threshold, "topK": o.top_k}),
        &problem,
    );

    let step = begin("Context");
    let passages: Vec<Passage> = found
        .iter()
        .map(|f| {
            let d = &index[f.at].doc;
            let get = |k: &str| d.metadata.get(k).and_then(Value::as_str).unwrap_or("");
            let mut title = get("source").to_string();
            for x in [get("section_path"), get("pages")] {
                if !x.is_empty() {
                    if !title.is_empty() {
                        title.push_str(" · ");
                    }
                    title.push_str(x);
                }
            }
            Passage {
                document: get("source_id").into(),
                title,
                text: d.page_content.clone(),
            }
        })
        .collect();
    let facts: Vec<String> = facts.into_iter().map(|f| f.1).collect();
    let context = vibeflow_rag::context(&passages, &facts, o.context_tokens);
    let documents = context
        .used
        .iter()
        .map(|i| {
            let mut d = index[found[*i].at].doc.clone();
            let p = results[*i]["provenance"].clone();
            d.metadata.insert("provenance".into(), p);
            d
        })
        .collect();
    let summary = format!(
        "{} passages, about {} tokens",
        context.used.len(),
        context.tokens
    );
    let ids: Vec<&Value> = context.used.iter().map(|i| &results[*i]["id"]).collect();
    t.end(
        step,
        "ok",
        summary,
        json!({"tokens": context.tokens, "estimated": true, "chunkIds": ids}),
        &[],
    );
    Ok(Answer {
        results,
        documents,
        context,
        facts,
        warnings: t.warnings,
        steps: t.steps,
    })
}

// ------------------------------------------------------------------ rerankers

/// Scores between 0 and 1, in the order of the texts.
async fn rerank(
    s: &AppState,
    ws: &str,
    o: &Options,
    query: &str,
    texts: &[&str],
    cancel: &CancellationToken,
) -> Result<Vec<f32>, String> {
    let r = &o.reranker;
    let name = text(r, "name");
    if name == "llm" {
        let chosen = if text(&r["model"], "name").is_empty() {
            &o.model
        } else {
            &r["model"]
        };
        if text(chosen, "name").is_empty() {
            return Err("no model is chosen".into());
        }
        let model = chat_model(s, ws, chosen).await?;
        return judge(model.as_ref(), query, texts, cancel).await;
    }
    // Address, model, name of the limit and of the list of results.
    let (base, default, limit, list, key) = match name {
        "cohere" => (
            "https://api.cohere.com/v2/rerank",
            "rerank-v3.5",
            "top_n",
            "results",
            "cohereApiKey",
        ),
        "jina" => (
            "https://api.jina.ai/v1/rerank",
            "jina-reranker-v2-base-multilingual",
            "top_n",
            "results",
            "jinaAIAPIKey",
        ),
        "voyage" => (
            "https://api.voyageai.com/v1/rerank",
            "rerank-2.5",
            "top_k",
            "data",
            "apiKey",
        ),
        n => return Err(format!("unknown reranker {n}")),
    };
    let credential = text(r, "credential");
    if credential.is_empty() {
        return Err("choose its credential".into());
    }
    let c = credential_data(s, ws, credential)
        .await
        .map_err(|e| e.to_string())?;
    let secret = c.get(key).and_then(Value::as_str).unwrap_or("");
    let or = |v: &str, d: &str| if v.trim().is_empty() { d } else { v.trim() }.to_string();
    let mut body = obj([
        ("model", json!(or(text(r, "model"), default))),
        ("query", json!(query)),
        ("documents", json!(texts)),
    ]);
    body.insert(limit.into(), json!(texts.len()));
    let send = vibeflow_llm::http_client()
        .post(or(text(r, "baseUrl"), base))
        .bearer_auth(secret)
        .timeout(std::time::Duration::from_secs(30))
        .json(&body)
        .send();
    let answer = tokio::select! {
        () = cancel.cancelled() => return Err("cancelled".into()),
        a = send => a.map_err(|e| e.without_url().to_string())?,
    };
    let status = answer.status();
    if !status.is_success() {
        return Err(format!("{name} answered {status}"));
    }
    let v: Value = answer
        .json()
        .await
        .map_err(|e| e.without_url().to_string())?;
    let mut out = vec![0.0; texts.len()];
    let rows = v[list].as_array().ok_or("unexpected answer")?;
    for x in rows {
        let i = x["index"].as_u64().unwrap_or(u64::MAX) as usize;
        if let (Some(o), Some(score)) = (out.get_mut(i), x["relevance_score"].as_f64()) {
            *o = score.clamp(0.0, 1.0) as f32;
        }
    }
    Ok(out)
}

const JUDGE: &str = "You judge passages found for a question. Give each passage a score from 0 (useless) to 10 (it answers the question). Answer with a JSON object: {\"scores\": [{\"index\": 1, \"score\": 7}]}, with every passage.";

async fn judge(
    model: &dyn ChatModel,
    query: &str,
    texts: &[&str],
    cancel: &CancellationToken,
) -> Result<Vec<f32>, String> {
    let schema = json!({"type": "object", "properties": {"scores": {"type": "array", "items": {"type": "object", "properties": {"index": {"type": "integer"}, "score": {"type": "number"}}, "required": ["index", "score"]}}}, "required": ["scores"]});
    let mut user = format!("Question: {query}\n");
    for (i, t) in texts.iter().enumerate() {
        let t: String = t.chars().take(1500).collect();
        user.push_str(&format!("\nPassage {}:\n{t}\n", i + 1));
    }
    let v = json_answer(model, JUDGE, user, schema, cancel).await?;
    let rows = v["scores"].as_array().ok_or("unexpected answer")?;
    let mut out = vec![0.0; texts.len()];
    let mut n = 0;
    for x in rows {
        let i = x["index"].as_u64().unwrap_or(0) as usize;
        if let (Some(i), Some(score)) = (i.checked_sub(1), x["score"].as_f64())
            && let Some(o) = out.get_mut(i)
        {
            *o = (score / 10.0).clamp(0.0, 1.0) as f32;
            n += 1;
        }
    }
    if n == 0 {
        return Err("the model gave no score".into());
    }
    Ok(out)
}

// ------------------------------------------------------------------ use

/// Passages of the context for a node, then the facts of the graph.
pub async fn retrieve(
    s: &AppState,
    ws: &str,
    row: &Row,
    query: &str,
) -> Result<Vec<Document>, ApiError> {
    let cancel = CancellationToken::new();
    let _guard = cancel.clone().drop_guard();
    let a = search(s, ws, row, query, &Value::Null, &cancel).await?;
    for w in &a.warnings {
        tracing::debug!("hybrid search: {}", text(w, "message"));
    }
    let mut docs = a.documents;
    let facts: Vec<&String> = a
        .facts
        .iter()
        .filter(|f| a.context.text.contains(f.as_str()))
        .collect();
    if !facts.is_empty() {
        let lines: Vec<String> = facts.iter().map(|f| format!("- {f}")).collect();
        docs.push(Document {
            page_content: format!("Known relations:\n{}", lines.join("\n")),
            metadata: obj([("source", json!("Graph Knowledge"))]),
        });
    }
    Ok(docs)
}

const ANSWER: &str = "Answer the question with the numbered passages only. After each fact, cite its passage: [1]. When the passages do not hold the answer, say so. Answer in the language of the question.";

/// `POST /document-store/rag-test/:storeId` `{query, options, generateAnswer, modelConfig}`
pub async fn test(
    State(s): State<AppState>,
    user: User,
    Path(id): Path<String>,
    Json(b): Json<Value>,
) -> ApiResult {
    user.need(VIEW)?;
    let row = store(&s, user.ws(), &id).await?;
    if !super::is_hybrid(&row) {
        return Err(ApiError::bad_request(
            "This store only has the vector search",
        ));
    }
    let query = text(&b, "query").trim();
    if query.is_empty() {
        return Err(ApiError::bad_request("query is required"));
    }
    // Stops the models when the browser gives up.
    let cancel = CancellationToken::new();
    let _guard = cancel.clone().drop_guard();
    let a = search(&s, user.ws(), &row, query, &b["options"], &cancel).await?;
    let mut t = Trace {
        steps: a.steps,
        warnings: a.warnings,
    };
    let mut answer = Value::Null;
    if b["generateAnswer"] == true {
        let step = begin("Answer");
        let chosen = &b["modelConfig"];
        let r = match text(chosen, "name") {
            "" => Err("choose the model of the answer".to_string()),
            _ => match chat_model(&s, user.ws(), chosen).await {
                Err(e) => Err(e),
                Ok(m) => {
                    let messages = vec![
                        ChatMessage::system(ANSWER),
                        ChatMessage::user(format!("{}\n\nQuestion: {query}", a.context.text)),
                    ];
                    ask(m.as_ref(), messages, None, &cancel)
                        .await
                        .map_err(|e| e.message)
                }
            },
        };
        match r {
            Ok(x) => {
                let cited: Vec<Value> = a
                    .context
                    .used
                    .iter()
                    .enumerate()
                    .filter(|(n, _)| x.contains(&format!("[{}]", n + 1)))
                    .map(|(n, i)| json!({"number": n + 1, "chunkId": a.results[*i]["id"], "provenance": a.results[*i]["provenance"]}))
                    .collect();
                let summary = format!("{} citations", cited.len());
                t.end(step, "ok", summary, Value::Null, &[]);
                answer = json!({"text": x, "citations": cited});
            }
            Err(e) => t.end(
                step,
                "failed",
                "No answer".into(),
                Value::Null,
                &[("ANSWER_FAILED", format!("No answer was written: {e}"))],
            ),
        }
    }
    Ok(Json(
        json!({"query": query, "steps": t.steps, "warnings": t.warnings, "results": a.results, "final_context": a.context.text, "context_tokens": a.context.tokens, "answer": answer}),
    ))
}

/// Options of the request kept for `vectorstore/query`.
pub fn over(b: &Value) -> Value {
    let mut m: Map<String, Value> = object(&b["options"]);
    if !b["topK"].is_null() {
        m.insert("topK".into(), b["topK"].clone());
    }
    Value::Object(m)
}
