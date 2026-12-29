//! « Test RAG »: a hybrid search shown step by step, and the search settings of a store
//! (`RAG_HYBRIDE_GRAPHE_CONNAISSANCES.md` §10, §11).

use super::docstores::Form;
use super::graph::Drawing;
use super::hybrid::{ModelPick, model_form, model_of};
use crate::canvas::inputs::CredentialSelect;
use crate::ui::{Empty, Field, Opt, Select, Switch, Text, copy_button, icon, s, toasts};
use crate::{api, dom};
use leptos::prelude::*;
use serde_json::{Map, Value, json};

const RETRIEVERS: &[(&str, &str)] = &[
    ("semantic", "Semantic"),
    ("keyword", "Keyword (BM25)"),
    ("graph", "Graph"),
];
/// `(name, label, credential)`
const RERANKERS: &[(&str, &str, &str)] = &[
    ("", "None", ""),
    ("cohere", "Cohere Rerank", "cohereApi"),
    ("jina", "Jina Rerank", "jinaAIApi"),
    ("voyage", "Voyage Rerank", "voyageAIApi"),
    ("llm", "Model (score from 0 to 10)", ""),
];
/// `(name, label, default)`
const NUMBERS: &[(&str, &str, &str)] = &[
    ("axes", "Axes (1 to 3)", "3"),
    ("variants", "Variants (1 to 4)", "4"),
    ("k", "Results of each search", "20"),
    ("graphDepth", "Graph depth (0 to 3)", "2"),
    ("topK", "Top K (50 at most)", "50"),
    ("rerankThreshold", "Threshold (0 to 1)", "0.2"),
    ("contextMaxTokens", "Context (tokens)", "8000"),
];

#[derive(Clone, Copy)]
struct Settings {
    numbers: RwSignal<Map<String, Value>>,
    retrievers: RwSignal<Vec<String>>,
    model: Form,
    reranker: RwSignal<String>,
    credential: RwSignal<String>,
    rerank_model: RwSignal<String>,
    /// Address given by the API only: kept as it is.
    base: StoredValue<Value>,
}

impl Settings {
    fn new(c: &Value) -> Self {
        let numbers = NUMBERS
            .iter()
            .map(|(k, _, d)| {
                let v = match &c[*k] {
                    Value::Null => (*d).to_string(),
                    v => v
                        .as_str()
                        .map(String::from)
                        .unwrap_or_else(|| v.to_string()),
                };
                ((*k).to_string(), json!(v))
            })
            .collect();
        let retrievers = c["retrievers"]
            .as_array()
            .filter(|l| !l.is_empty())
            .map(|l| {
                l.iter()
                    .filter_map(|v| v.as_str().map(String::from))
                    .collect()
            })
            .unwrap_or_else(|| RETRIEVERS.iter().map(|r| r.0.to_string()).collect());
        let r = &c["reranker"];
        Self {
            numbers: RwSignal::new(numbers),
            retrievers: RwSignal::new(retrievers),
            model: model_form(&c["model"]),
            reranker: RwSignal::new(s(r, "name")),
            credential: RwSignal::new(s(r, "credential")),
            rerank_model: RwSignal::new(s(r, "model")),
            base: StoredValue::new(r["baseUrl"].clone()),
        }
    }
    fn body(self, catalog: StoredValue<Vec<Value>>) -> Result<Value, String> {
        let (model, missing) = model_of(self.model, catalog);
        if !missing.is_empty() {
            return Err(format!("Please fill in: {}", missing.join(", ")));
        }
        let mut out = Map::new();
        for (k, label, _) in NUMBERS {
            let v = self.numbers.with_untracked(|n| {
                n.get(*k)
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim()
                    .parse::<f64>()
            });
            let v = v.map_err(|_| format!("{label} must be a number"))?;
            out.insert((*k).into(), json!(v));
        }
        let retrievers = self.retrievers.get_untracked();
        if retrievers.is_empty() {
            return Err("Choose at least one search".into());
        }
        out.insert("retrievers".into(), json!(retrievers));
        out.insert("model".into(), model);
        let name = self.reranker.get_untracked();
        let mut r = json!({});
        if !name.is_empty() {
            r = json!({"name": name, "credential": self.credential.get_untracked(), "baseUrl": self.base.get_value()});
            if name != "llm" {
                r["model"] = json!(self.rerank_model.get_untracked().trim());
            }
        }
        out.insert("reranker".into(), r);
        Ok(Value::Object(out))
    }
}

#[component]
fn SettingsForm(r: Settings, catalog: StoredValue<Vec<Value>>) -> impl IntoView {
    let rerankers: Vec<Opt> = RERANKERS.iter().map(|x| Opt::new(x.0, x.1)).collect();
    let credential = Memo::new(move |_| {
        r.reranker
            .with(|n| RERANKERS.iter().find(|x| x.0 == n).map_or("", |x| x.2))
    });
    view! {
        <div class="field"><span class="lbl">"Model that prepares the question"</span><ModelPick form=r.model catalog=catalog/><span class="small muted">"It rewrites the question, divides it into axes and writes variants. Without it, the question is searched as it is."</span></div>
        <div class="field"><span class="lbl">"Searches"</span><div class="row wrap">{RETRIEVERS.iter().map(|(k, label)| view! {
            <label class="chk"><input type="checkbox" prop:checked=move || r.retrievers.with(|l| l.iter().any(|x| x == k)) on:change=move |_| r.retrievers.update(|l| if l.iter().any(|x| x == k) { l.retain(|x| x != k) } else { l.push(k.to_string()) })/><span>{*label}</span></label>
        }).collect_view()}</div></div>
        <div class="nums">{NUMBERS.iter().map(|(k, label, _)| view! {
            <label class="field"><span class="small">{*label}</span><input class="input" type="number" step="any" prop:value=move || r.numbers.with(|n| n.get(*k).and_then(Value::as_str).unwrap_or("").to_string()) on:input=move |e| r.numbers.update(|n| { n.insert((*k).into(), json!(event_target_value(&e))); })/></label>
        }).collect_view()}</div>
        <Field label="Reranker"><Select label="Reranker" value=r.reranker options=Signal::stored(rerankers) on_change=move |v| { r.reranker.set(v); r.credential.set(String::new()); r.rerank_model.set(String::new()); }/></Field>
        {move || Some(credential.get()).filter(|c| !c.is_empty()).map(|c| view! {
            <div class="field"><span class="lbl">"Credential"<span class="req">" *"</span></span><div class="row"><CredentialSelect names=vec![c.into()] value=r.credential on_select=move |v| r.credential.set(v)/></div></div>
            <Field label="Model of the reranker" help="Empty: the default one of the provider."><Text value=r.rerank_model/></Field>
        })}
        {move || r.reranker.with(|n| n == "llm").then(|| view! { <span class="small muted">"The model that prepares the question gives the scores."</span> })}
    }
}

// ------------------------------------------------------------------ trace

fn chip(status: &str) -> &'static str {
    match status {
        "ok" => "chip ok",
        "failed" => "chip bad",
        _ => "chip warn",
    }
}

fn score(v: &Value) -> String {
    v.as_f64().map_or_else(|| "–".into(), |x| format!("{x:.3}"))
}

fn rows(v: &Value) -> Vec<Value> {
    v.as_array().cloned().unwrap_or_default()
}

fn joined(v: &Value, with: &str) -> String {
    rows(v)
        .iter()
        .filter_map(Value::as_str)
        .collect::<Vec<_>>()
        .join(with)
}

/// First of the two that holds a text.
fn either(v: &Value, a: &str, b: &str) -> String {
    Some(s(v, a))
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| s(v, b))
}

fn table(head: &[&'static str], lines: Vec<Vec<String>>) -> AnyView {
    view! { <div class="tw" style="margin:6px 0"><table><thead><tr>{head.iter().map(|h| view! { <th>{*h}</th> }).collect_view()}</tr></thead><tbody>{lines.into_iter().map(|l| view! { <tr>{l.into_iter().map(|c| view! { <td class="small">{c}</td> }).collect_view()}</tr> }).collect_view()}</tbody></table></div> }.into_any()
}

/// Lists of results: `[{axis, variant | query, hits}]`.
fn lists(v: &Value) -> AnyView {
    rows(v).into_iter().map(|l| {
        let hits = rows(&l["hits"]);
        let title = format!("Axis {} · {} — {} hits", l["axis"], either(&l, "variant", "query"), hits.len());
        let lines = hits.iter().map(|h| vec![h["rank"].to_string(), score(&h["score"]), either(h, "extract", "chunkId")]).collect();
        view! { <details><summary class="small">{title}</summary>{table(&["Rank", "Score", "Chunk"], lines)}</details> }
    }).collect_view().into_any()
}

/// Content of a step.
fn data(name: &str, v: &Value) -> AnyView {
    let list = |items: Vec<String>| {
        view! { <ol style="margin:0">{items.into_iter().map(|a| view! { <li>{a}</li> }).collect_view()}</ol> }.into_any()
    };
    match name {
        "Optimization" => {
            let after = Some(s(v, "optimized")).filter(|t| !t.is_empty());
            view! { <div class="kv"><span class="muted">"Original"</span><span class="pre">{s(v, "original")}</span>{after.map(|a| view! { <span class="muted">"Optimised"</span><span class="pre">{a}</span> })}</div> }.into_any()
        }
        "Decomposition" => list(
            rows(&v["axes"])
                .iter()
                .filter_map(|a| a.as_str().map(String::from))
                .collect(),
        ),
        "Variants" => list(
            rows(&v["variants"])
                .iter()
                .map(|a| joined(a, " · "))
                .collect(),
        ),
        "Graph" => {
            let part = StoredValue::new(v["subgraph"].clone());
            let some = part.with_value(|p| p["nodes"].as_array().is_some_and(|n| !n.is_empty()));
            let open = RwSignal::new(false);
            view! {
                {lists(&v["lists"])}
                {some.then(|| view! {
                    <div><button class="btn outline sm" on:click=move |_| open.update(|o| *o = !*o)>{icon("share")}"Subgraph used"</button></div>
                    {move || open.get().then(|| view! { <Drawing content=Signal::derive(move || part.get_value()) on_event=|_| () height="300px"/> })}
                })}
            }.into_any()
        }
        _ if v[0]["hits"].is_array() => lists(v),
        _ if !v[0]["after"].is_null() => table(
            &["Rank", "Before", "After", "Chunk"],
            rows(v)
                .iter()
                .map(|h| {
                    vec![
                        h["rank"].to_string(),
                        score(&h["before"]),
                        score(&h["after"]),
                        s(h, "chunkId"),
                    ]
                })
                .collect(),
        ),
        _ if v[0]["methods"].is_array() => table(
            &["Rank", "Score", "Found by", "Chunk"],
            rows(v)
                .iter()
                .map(|h| {
                    vec![
                        h["rank"].to_string(),
                        score(&h["score"]),
                        joined(&h["methods"], ", "),
                        s(h, "chunkId"),
                    ]
                })
                .collect(),
        ),
        _ if v.is_null() || v.as_array().is_some_and(Vec::is_empty) => ().into_any(),
        _ => {
            view! { <pre class="json">{serde_json::to_string_pretty(v).unwrap_or_default()}</pre> }
                .into_any()
        }
    }
}

/// Page of a chunk.
fn source(store: &str, loader: &str, chunk: &str) -> String {
    format!(
        "/document-stores/chunks/{store}/{loader}?chunk={}",
        api::enc(chunk)
    )
}

fn trace_view(store: &str, v: Value) -> impl IntoView + use<> {
    let store = store.to_string();
    let file = StoredValue::new(v.clone());
    let context = StoredValue::new(s(&v, "final_context"));
    let results = rows(&v["results"]);
    let total: f64 = rows(&v["steps"])
        .iter()
        .filter_map(|x| x["duration_ms"].as_f64())
        .sum();
    let answer = (!v["answer"].is_null()).then(|| {
        let cited = rows(&v["answer"]["citations"]).into_iter().map(|c| {
            let href = source(&store, &s(&c["provenance"], "sourceId"), &s(&c, "chunkId"));
            view! { <a class="chip" href=href>{format!("[{}] open source", c["number"])}</a> }
        }).collect_view();
        view! { <div class="chunk"><b>"Answer"</b><div class="pre">{s(&v["answer"], "text")}</div><div class="row wrap">{cited}</div></div> }
    });
    view! {
        <div class="row wrap" style="margin-bottom:10px"><b class="grow">{format!("{} passages in {total:.0} ms", results.len())}</b><button class="btn outline sm" on:click=move |_| file.with_value(|f| dom::download_json("rag-trace.json", f))>{icon("download")}"Export JSON"</button></div>
        {answer}
        {rows(&v["steps"]).into_iter().map(|x| {
            let (name, status) = (s(&x, "name"), s(&x, "status"));
            let (content, class) = (data(&name, &x["data"]), chip(&status));
            view! {
                <details class="step"><summary><b>{name}</b><span class=class>{status}</span><span class="grow small muted">{s(&x, "summary")}</span><span class="small mono">{format!("{} ms", x["duration_ms"])}</span></summary>
                    <div class="col" style="gap:8px">{rows(&x["warnings"]).iter().map(|w| view! { <div class="alert small">{s(w, "message")}</div> }).collect_view()}{content}</div>
                </details>
            }
        }).collect_view()}
        <details class="step"><summary><b class="grow">"Final context"</b><span class="small muted">{format!("about {} tokens", v["context_tokens"])}</span></summary>
            <div style="position:relative"><pre class="json" style="white-space:pre-wrap">{context.get_value()}</pre><span style="position:absolute;right:8px;top:8px">{copy_button(move || context.get_value(), "Copy")}</span></div>
        </details>
        <h3 style="margin:14px 0 8px">"Results"</h3>
        {results.into_iter().enumerate().map(|(i, r)| {
            let p = r["provenance"].clone();
            let href = source(&store, &s(&p, "sourceId"), &s(&r, "id"));
            let more = json!({"provenance": p, "metadata": r["metadata"]});
            view! {
                <div class="chunk">
                    <div class="row wrap"><b>{format!("#{}", i + 1)}</b><span class="chip run">{format!("Score {}", score(&r["score"]))}</span><span class="small muted grow">{joined(&r["methods"], ", ")}</span><a class="small" href=href>"Open source"</a></div>
                    <div class="pre">{s(&r, "pageContent")}</div>
                    <details><summary class="small muted">"Provenance and metadata"</summary><pre class="json">{serde_json::to_string_pretty(&more).unwrap_or_default()}</pre></details>
                </div>
            }
        }).collect_view()}
    }
}

// ------------------------------------------------------------------ page

#[component]
pub fn RagTest(store: Value, nodes: Vec<Value>) -> impl IntoView {
    let t = toasts();
    let id = StoredValue::new(s(&store, "id"));
    let catalog = StoredValue::new(nodes);
    let settings = Settings::new(&store["retrievalConfig"]);
    let query = RwSignal::new(String::new());
    let answer = RwSignal::new(false);
    let writer = model_form(&store["retrievalConfig"]["model"]);
    let (busy, trace) = (RwSignal::new(false), RwSignal::new(None::<Value>));
    let abort = StoredValue::new_local(None::<api::Abort>);
    let stop = move || {
        if let Some(Some(a)) = abort.try_get_value() {
            a.0.abort();
        }
    };
    on_cleanup(stop);
    let run = move || {
        let q = query.get_untracked();
        if q.trim().is_empty() || busy.get_untracked() {
            return;
        }
        let options = match settings.body(catalog) {
            Ok(o) => o,
            Err(e) => return t.error(e),
        };
        let write = answer.get_untracked();
        let (model, missing) = model_of(writer, catalog);
        if write && (model.is_null() || !missing.is_empty()) {
            return t.error("Choose the model that writes the answer and fill in its parameters");
        }
        let Some(a) = api::Abort::new() else { return };
        abort.set_value(Some(a.clone()));
        busy.set(true);
        let b =
            json!({"query": q, "options": options, "generateAnswer": write, "modelConfig": model});
        api::spawn(async move {
            let path = format!("/document-store/rag-test/{}", id.get_value());
            let r = api::post_with(&path, b, &a.0).await;
            if busy.try_set(false).is_some() {
                return;
            }
            match r {
                Ok(v) => trace.set(Some(v)),
                Err(e) => t.error(e),
            }
        });
    };
    let save = move |_| {
        let c = match settings.body(catalog) {
            Ok(o) => o,
            Err(e) => return t.error(e),
        };
        api::spawn(async move {
            let b = json!({"storeId": id.get_value(), "retrievalConfig": c});
            match api::post("/document-store/vectorstore/save", b).await {
                Ok(_) => t.ok("These settings are now those of the store"),
                Err(e) => t.error(e),
            }
        });
    };
    view! {
        <div class="split rag">
            <div class="col">
                <form class="col" on:submit=move |e| { e.prevent_default(); run(); }>
                    <Field label="Query"><textarea class="input" rows="3" placeholder="Enter your query" prop:value=move || query.get() on:input=move |e| query.set(event_target_value(&e))></textarea></Field>
                    <div class="row"><Switch checked=answer on_change=move |v| answer.set(v) label="Generate answer"/><span>"Generate answer"</span></div>
                    {move || answer.get().then(|| view! { <div class="field"><span class="lbl">"Model of the answer"</span><ModelPick form=writer catalog=catalog/></div> })}
                    <div class="row">
                        <button class="btn primary" disabled=move || busy.get() || query.with(|q| q.trim().is_empty())>{move || if busy.get() { "Searching..." } else { "Test RAG" }}</button>
                        {move || busy.get().then(|| view! { <button type="button" class="btn outline" on:click=move |_| stop()>"Stop"</button> })}
                    </div>
                </form>
                <details class="acc"><summary>"Search settings"</summary><div class="col">
                    <SettingsForm r=settings catalog=catalog/>
                    <button class="btn outline" on:click=save>"Save for this store"</button>
                </div></details>
            </div>
            <div>{move || match trace.get() {
                None => view! { <Empty icon_name="search" text="The steps of the search and their durations appear here."/> }.into_any(),
                Some(v) => id.with_value(|id| trace_view(id, v)).into_any(),
            }}</div>
        </div>
    }
}
