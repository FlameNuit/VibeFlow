//! Document stores: stores, loaders, chunks, vector index, search.

use super::graph::{GraphPane, Numbers, Toggle};
use super::hybrid::{Jobs, Knowledge, KnowledgeForm, Processing, ProcessingForm};
use super::ragtest::RagTest;
use crate::auth::denied;
use crate::canvas::inputs::{Host, Params, Scope};
use crate::ui::{
    Dialog, Empty, Field, Header, Loader, Pager, Text, confirm, copy_button, icon, loading, s,
    status_chip, toasts,
};
use crate::{api, dom};
use leptos::prelude::*;
use leptos_router::hooks::{use_navigate, use_params_map, use_query_map};
use serde_json::{Map, Value, json};
use vibeflow_flow_model::display::{inputs_with_defaults, is_displayed};
use vibeflow_flow_model::{FlowData, InputParam};

type Inputs = Map<String, Value>;

const BASE: &str = "/document-stores";

fn param(name: &str) -> String {
    use_params_map()
        .with_untracked(|p| p.get(name))
        .unwrap_or_default()
}

fn go(
    nav: StoredValue<impl Fn(&str, leptos_router::NavigateOptions) + Send + Sync + 'static>,
    to: &str,
) {
    nav.with_value(|n| n(to, Default::default()));
}

/// Vector, keyword and graph indexes, with the fixed splitter.
fn hybrid(store: &Value) -> bool {
    store["pipelineVersion"].as_i64().unwrap_or(1) >= 2
}

fn count(v: &Value, k: &str) -> i64 {
    v[k].as_i64().unwrap_or(0)
}

/// `1 234`
fn thousands(n: i64) -> String {
    let t = n.to_string();
    let mut out = String::new();
    for (i, c) in t.chars().enumerate() {
        if i > 0 && (t.len() - i) % 3 == 0 {
            out.push(' ');
        }
        out.push(c);
    }
    out
}

/// Title with the way back.
#[component]
fn Top(#[prop(into)] title: Signal<String>, back: String, children: Children) -> impl IntoView {
    view! {
        <div class="row wrap" style="margin-bottom:18px">
            <a class="ib tone save" href=back title="Back" aria-label="Back">{icon("back")}</a>
            <h1 class="grow ellipsis" style="min-width:min(100%,180px)">{move || title.get()}</h1>
            {children()}
        </div>
    }
}

// ------------------------------------------------------------------ list

#[component]
pub fn Stores() -> impl IntoView {
    let l = Loader::new(|| "/document-store/store".into());
    let search = RwSignal::new(String::new());
    let dialog = RwSignal::new(None::<Value>);
    let nav = StoredValue::new(use_navigate());
    let created = move |id: Option<String>| {
        dialog.set(None);
        if let Some(id) = id {
            go(nav, &format!("{BASE}/{id}"));
        }
    };
    view! {
        <Header title="Document Store" description="Store and upsert documents for LLM retrieval (RAG)" search=search>
            <button hidden=denied("documentStores:create") class="btn primary" on:click=move |_| dialog.set(Some(json!({})))>{icon("plus")}"Add New"</button>
        </Header>
        {move || l.state().unwrap_or_else(|| {
            let q = search.get().to_lowercase();
            let rows: Vec<Value> = l.rows().into_iter().filter(|r| s(r, "name").to_lowercase().contains(&q) || s(r, "description").to_lowercase().contains(&q)).collect();
            if rows.is_empty() {
                return view! { <Empty icon_name="db" text="No Document Stores Created Yet"/> }.into_any();
            }
            view! { <div class="cards">{rows.into_iter().map(|r| {
                let to = format!("{BASE}/{}", s(&r, "id"));
                let used = r["whereUsed"].as_array().map_or(0, Vec::len);
                view! {
                    <button class="card" on:click=move |_| go(nav, &to)>
                        <div class="row">{icon("db")}<h3 class="ellipsis grow">{s(&r, "name")}</h3>{status_chip(&s(&r, "status"))}</div>
                        <p class="desc muted">{s(&r, "description")}</p>
                        <span class="small muted">{format!("{} chunks · {} chars · used by {used} agentflow(s)", thousands(count(&r, "totalChunks")), thousands(count(&r, "totalChars")))}</span>
                    </button>
                }
            }).collect_view()}</div> }.into_any()
        })}
        {move || dialog.get().map(|v| view! { <StoreDialog store=v on_close=created/> })}
    }
}

/// Creates or renames a store; closes with its identifier once it is written.
#[component]
fn StoreDialog(store: Value, #[prop(into)] on_close: Callback<Option<String>>) -> impl IntoView {
    let t = toasts();
    let (name, description) = (
        RwSignal::new(s(&store, "name")),
        RwSignal::new(s(&store, "description")),
    );
    let id = StoredValue::new(s(&store, "id"));
    let new = id.with_value(String::is_empty);
    let save = move |_| {
        let b = json!({"name": name.get_untracked().trim(), "description": description.get_untracked()});
        api::spawn(async move {
            let r = if new {
                api::post("/document-store/store", b).await
            } else {
                api::put(&format!("/document-store/store/{}", id.get_value()), b).await
            };
            match r {
                Ok(v) => on_close.run(Some(s(&v, "id"))),
                Err(e) => t.error(e),
            }
        });
    };
    view! {
        <Dialog title=if new { "Add New Document Store" } else { "Edit Document Store" } size="sm" on_close=move |()| on_close.run(None) footer=move || view! { <button class="btn primary" disabled=move || name.with(|n| n.trim().is_empty()) on:click=save>{if new { "Add" } else { "Save" }}</button> }>
            <Field label="Name" required=true><Text value=name/></Field>
            <Field label="Description"><Text value=description/></Field>
        </Dialog>
    }
}

// ------------------------------------------------------------------ one store

#[component]
pub fn Detail() -> impl IntoView {
    let t = toasts();
    let id = StoredValue::new(param("id"));
    let l = Loader::new(move || format!("/document-store/store/{}", id.get_value()));
    let nav = StoredValue::new(use_navigate());
    let (rename, pick, how) = (
        RwSignal::new(false),
        RwSignal::new(false),
        RwSignal::new(false),
    );
    let busy = RwSignal::new(false);
    let (tick, graph) = (RwSignal::new(0u32), RwSignal::new(false));
    let source = RwSignal::new(String::new());
    let numbers = RwSignal::new(None::<(String, String)>);
    let store = Memo::new(move |_| l.data.with(|d| d.clone().unwrap_or(Value::Null)));
    let url = move |kind: &str| format!("{BASE}/{kind}/{}", id.get_value());
    // What runs on the server is followed until its end.
    let alive = StoredValue::new(());
    api::spawn(async move {
        loop {
            dom::sleep(2500).await;
            if alive.try_get_value().is_none() {
                break;
            }
            let running = store.with_untracked(|v| {
                s(v, "status") == "UPSERTING"
                    || v["loaders"]
                        .as_array()
                        .is_some_and(|a| a.iter().any(|x| s(x, "status") == "SYNCING"))
            });
            if running || busy.get_untracked() {
                l.reload();
            }
        }
    });
    // The job is followed by [`Jobs`].
    let start = move |path: String, body: Value| {
        api::spawn(async move {
            if let Err(e) = api::post(&path, body).await {
                t.error(e);
            }
            tick.try_update(|t| *t += 1);
            l.reload();
        });
    };
    let run = move |path: String, body: Value, ok: fn(&Value) -> String| {
        busy.set(true);
        tick.update(|t| *t += 1);
        api::spawn(async move {
            let r = api::post(&path, body).await;
            if busy.try_set(false).is_some() {
                return;
            }
            match r {
                Ok(v) => t.ok(ok(&v)),
                Err(e) => t.error(e),
            }
            l.reload();
        });
    };
    let refresh = move |_| {
        confirm().ask("Refresh all loaders and upsert all chunks?", "This will re-process all loaders and upsert all chunks. This action might take some time.", "Refresh", move || {
            run(format!("/document-store/refresh/{}", id.get_value()), json!({}), summary);
        });
    };
    let remove = move |_| {
        confirm().ask("Delete", format!("Delete Store {}? This will delete all the associated loaders, document chunks, vectors and graph.", store.with_untracked(|v| s(v, "name"))), "Delete", move || {
            api::spawn(async move {
                match api::delete(&format!("/document-store/store/{}", id.get_value())).await {
                    Ok(_) => {
                        t.ok("Store, Loader and associated document chunks deleted");
                        go(nav, BASE);
                    }
                    Err(e) => t.error(e),
                }
            });
        });
    };
    let loader = move |x: Value| {
        let (lid, kind) = (StoredValue::new(s(&x, "id")), s(&x, "loaderId"));
        let edit = format!(
            "{BASE}/{}/{kind}?loader={}",
            id.get_value(),
            lid.get_value()
        );
        let chunks = format!("{BASE}/chunks/{}/{}", id.get_value(), lid.get_value());
        let name = StoredValue::new(s(&x, "loaderName"));
        let upsert = move |_| {
            start(
                "/document-store/vectorstore/insert".into(),
                json!({"storeId": id.get_value(), "docId": lid.get_value(), "async": true}),
            );
        };
        let replay = move |what: &str| {
            start(
                format!(
                    "/document-store/source/{}/{}/{what}",
                    id.get_value(),
                    lid.get_value()
                ),
                json!({}),
            );
        };
        let remove = move |_| {
            confirm().ask("Delete", format!("Delete \"{}\"? This will delete all the associated document chunks from the document store.", name.get_value()), "Delete", move || {
                api::spawn(async move {
                    match api::delete(&format!("/document-store/loader/{}/{}", id.get_value(), lid.get_value())).await {
                        Ok(_) => {
                            t.ok("Loader and associated document chunks deleted");
                            l.reload();
                        }
                        Err(e) => t.error(e),
                    }
                });
            });
        };
        let error = s(&x, "error");
        if store.with_untracked(hybrid) {
            let dash = |v: &Value| v.as_i64().map_or_else(|| "–".to_string(), thousands);
            let mode = match s(&x, "processingMode").as_str() {
                "summary" => "Summary",
                "extract" => "Extraction",
                _ => "None",
            };
            let model = s(&x["processingModel"], "name");
            let g = &x["graph"];
            let (text, class) = match (s(&x, "status").as_str(), s(g, "status").as_str()) {
                ("SYNCING", _) => ("Waiting".to_string(), "chip run"),
                (_, "BUILT") => ("Built".into(), "chip ok"),
                (_, "PARTIAL") => (
                    format!("Partial ({} warnings)", count(g, "warnings")),
                    "chip warn",
                ),
                _ => match store.with_untracked(|v| s(v, "kgStatus")).as_str() {
                    "BUILDING" => ("Building".into(), "chip run"),
                    "FAILED" => ("Failed".into(), "chip bad"),
                    _ => ("Not built".into(), "chip"),
                },
            };
            let built = g["status"].is_string();
            return view! {
                <tr>
                    <td><b>{name.get_value()}</b><br/>{status_chip(&s(&x, "status"))}{(!error.is_empty()).then(|| view! { <div class="small err">{error}</div> })}</td>
                    <td>{mode}<div class="small muted">{model}</div></td>
                    <td class="small">"Markdown 4000/800 (fixed)"</td>
                    <td class="ellipsis" style="max-width:130px" title=s(&x, "source")>{s(&x, "source")}</td>
                    <td>{thousands(count(&x, "totalChunks"))}</td>
                    <td>{thousands(count(&x, "totalChars"))}</td>
                    <td>{dash(&x["relations"])}</td>
                    <td>{dash(&x["nodes"])}</td>
                    <td><span class=class>{text}</span></td>
                    <td><div class="row" style="gap:3px">
                        <a class="ib sm" href=edit title="Preview & Process" aria-label="Preview & Process">{icon("edit")}</a>
                        <a class="ib sm" href=chunks title="View & Edit Chunks" aria-label="View & Edit Chunks">{icon("list")}</a>
                        <button class="ib sm" title="View graph" aria-label="View graph" disabled=!built on:click=move |_| { source.set(lid.get_value()); graph.set(true); }>{icon("share")}</button>
                        <button class="ib sm" title="Statistics" aria-label="Statistics" disabled=!built on:click=move |_| numbers.set(Some((lid.get_value(), name.get_value())))>{icon("gauge")}</button>
                        <button class="ib sm" title="Sync: play the missing steps" aria-label="Sync" on:click=move |_| replay("sync")>{icon("refresh")}</button>
                        <button class="ib sm" title="Reindex: play again from the saved Markdown" aria-label="Reindex" on:click=move |_| replay("reindex")>{icon("repeat")}</button>
                        <button hidden=denied("documentStores:delete-loader") class="ib sm danger" title="Delete the source, its vectors and its graph" aria-label="Delete loader" on:click=remove>{icon("trash")}</button>
                    </div></td>
                </tr>
            }.into_any();
        }
        view! {
            <tr>
                <td><b>{name.get_value()}</b>{(!error.is_empty()).then(|| view! { <div class="small err">{error}</div> })}</td>
                <td>{Some(s(&x, "splitterName")).filter(|n| !n.is_empty()).unwrap_or_else(|| "None".into())}</td>
                <td class="ellipsis" style="max-width:260px" title=s(&x, "source")>{s(&x, "source")}</td>
                <td>{thousands(count(&x, "totalChunks"))}</td>
                <td>{thousands(count(&x, "totalChars"))}</td>
                <td>{status_chip(&s(&x, "status"))}</td>
                <td><div class="row">
                    <a class="ib sm" href=edit title="Preview & Process" aria-label="Preview & Process">{icon("edit")}</a>
                    <a class="ib sm" href=chunks title="View & Edit Chunks" aria-label="View & Edit Chunks">{icon("list")}</a>
                    <button class="ib sm" title="Upsert Chunks" aria-label="Upsert Chunks" disabled=move || busy.get() on:click=upsert>{icon("upload")}</button>
                    <button hidden=denied("documentStores:delete-loader") class="ib sm danger" title="Delete" aria-label="Delete loader" on:click=remove>{icon("trash")}</button>
                </div></td>
            </tr>
        }
        .into_any()
    };
    let detail = move || {
        store.with(|v| {
            let rows = v["loaders"].as_array().cloned().unwrap_or_default();
            let used = v["whereUsed"].as_array().cloned().unwrap_or_default();
            view! {
                <p class="muted">{s(v, "description")}</p>
                <div class="row wrap small" style="margin-bottom:14px">
                    {status_chip(&s(v, "status"))}
                    <span class="muted">{format!("{} chunks · {} chars", thousands(count(v, "totalChunks")), thousands(count(v, "totalChars")))}</span>
                    {(!used.is_empty()).then(|| view! { <span class="muted">"Used by"</span> })}
                    {used.iter().map(|f| view! { <a class="chip" href=format!("/v2/agentcanvas/{}", s(f, "id"))>{s(f, "name")}</a> }).collect_view()}
                </div>
                {if graph.get() && hybrid(v) && s(v, "kgEngine") != "none" {
                    let list = rows.iter().map(|x| (s(x, "id"), s(x, "loaderName"))).collect();
                    view! { <GraphPane store=id loaders=list source=source/> }.into_any()
                } else if graph.get() && hybrid(v) {
                    view! { <Empty icon_name="share" text="This store has no graph: choose an engine in Upsert Config."/> }.into_any()
                } else if rows.is_empty() {
                    view! { <Empty icon_name="note" text="No Document Added Yet"/> }.into_any()
                } else if hybrid(v) {
                    view! { <div class="tw tight"><table><thead><tr><th>"Loader"</th><th>"Summary"</th><th>"Splitter"</th><th>"Sources"</th><th>"Chunks"</th><th>"Characters"</th><th>"Relations"</th><th>"Nodes"</th><th>"Graph"</th><th>"Actions"</th></tr></thead><tbody>{rows.into_iter().map(loader).collect_view()}</tbody></table></div> }.into_any()
                } else {
                    view! { <div class="tw"><table><thead><tr><th>"Loader"</th><th>"Splitter"</th><th>"Source(s)"</th><th>"Chunks"</th><th>"Chars"</th><th>"Status"</th><th>"Actions"</th></tr></thead><tbody>{rows.into_iter().map(loader).collect_view()}</tbody></table></div> }.into_any()
                }}
            }
            .into_any()
        })
    };
    let renamed = move |done: Option<String>| {
        rename.set(false);
        if done.is_some() {
            l.reload();
        }
    };
    view! {
        <Top title=Signal::derive(move || store.with(|v| s(v, "name"))) back=BASE.into()>
            {move || store.with(hybrid).then(|| view! { <Toggle graph=graph/> })}
            <button class="ib" title="Rename" aria-label="Rename" on:click=move |_| rename.set(true)>{icon("edit")}</button>
            <a class="btn outline" href=format!("{BASE}/chunks/{}/all", id.get_value())>"Chunks"</a>
            <a class="btn outline" href=url("vector")>"Upsert Config"</a>
            <a class="btn outline" href=url("query")>{move || if store.with(|v| s(v, "id").is_empty() || hybrid(v)) { "Test RAG" } else { "Retrieval Query" }}</a>
            <button class="btn outline" disabled=move || busy.get() on:click=refresh>{move || if busy.get() { "Working..." } else { "Refresh" }}</button>
            <button class="btn outline" on:click=move |_| how.set(true)>"View API"</button>
            <button hidden=denied("documentStores:delete") class="ib danger" title="Delete" aria-label="Delete store" on:click=remove>{icon("trash")}</button>
            <button hidden=denied("documentStores:add-loader") class="btn primary" on:click=move |_| pick.set(true)>{icon("plus")}"Add Document Loader"</button>
        </Top>
        <Jobs store=id tick=tick running=RwSignal::new(false) on_end=move |()| l.reload()/>
        {move || l.state().unwrap_or_else(detail)}
        {move || numbers.get().map(|(lid, name)| view! { <Dialog title=format!("Statistics — {name}") size="lg" on_close=move |()| numbers.set(None)><Numbers store=id source=lid/></Dialog> })}
        {move || rename.get().then(|| view! { <StoreDialog store=store.get_untracked() on_close=renamed/> })}
        {move || pick.get().then(|| view! { <Loaders store=id.get_value() on_close=move |()| pick.set(false)/> })}
        {move || how.get().then(|| view! { <Api store=store.get_untracked() on_close=move |()| how.set(false)/> })}
    }
}

fn summary(v: &Value) -> String {
    format!(
        "{} added, {} skipped, {} deleted",
        count(v, "numAdded"),
        count(v, "numSkipped"),
        count(v, "numDeleted")
    )
}

#[component]
fn Loaders(store: String, #[prop(into)] on_close: Callback<()>) -> impl IntoView {
    let l = Loader::new(|| "/document-store/components/loaders".into());
    let q = RwSignal::new(String::new());
    let store = StoredValue::new(store);
    view! {
        <Dialog title="Select Document Loader" size="lg" on_close=on_close>
            <Text value=q placeholder="Search"/>
            {move || l.state().unwrap_or_else(|| view! { <div class="cards">{l.rows().into_iter().filter(|r| s(r, "label").to_lowercase().contains(&q.get().to_lowercase())).map(|r| view! {
                <a class="card" href=format!("{BASE}/{}/{}", store.get_value(), s(&r, "name"))><div class="row">{icon("note")}<h3>{s(&r, "label")}</h3></div><p class="desc muted">{s(&r, "description")}</p></a>
            }).collect_view()}</div> }.into_any())}
        </Dialog>
    }
}

#[component]
fn Api(store: Value, #[prop(into)] on_close: Callback<()>) -> impl IntoView {
    let url = format!("{}/api/v1/document-store", dom::origin());
    let id = s(&store, "id");
    let first = store["loaders"][0].clone();
    let doc = match s(&first, "id") {
        d if d.is_empty() => "<loader id>".to_string(),
        d => d,
    };
    let sample = |title: &'static str, text: String| {
        let copy = text.clone();
        view! { <b>{title}</b><div style="position:relative"><pre class="json">{text}</pre><span style="position:absolute;right:8px;top:8px">{copy_button(move || copy.clone(), "Copy")}</span></div> }
    };
    let file = format!(
        "curl -X POST {url}/upsert/{id} \\\n  -H \"Authorization: Bearer <API key>\" \\\n  -F \"files=@document.pdf\" \\\n  -F \"docId={doc}\" \\\n  -F \"replaceExisting=true\""
    );
    let text = format!(
        "curl -X POST {url}/upsert/{id} \\\n  -H \"Authorization: Bearer <API key>\" \\\n  -H \"Content-Type: application/json\" \\\n  -d '{{\"loader\": {{\"name\": \"plainText\", \"config\": {{\"text\": \"Content to index\"}}}}, \"splitter\": {{\"name\": \"recursiveCharacterTextSplitter\", \"config\": {{\"chunkSize\": 1000, \"chunkOverlap\": 200}}}}, \"metadata\": {{\"source\": \"api\"}}}}'"
    );
    let refresh = format!(
        "curl -X POST {url}/refresh/{id} \\\n  -H \"Authorization: Bearer <API key>\" \\\n  -H \"Content-Type: application/json\" -d '{{}}'"
    );
    view! {
        <Dialog title="Document Store API" size="lg" on_close=on_close>
            <p class="muted">"The store needs an embedding model and a vector store (Upsert Config). The API keys are made in the page API Keys."</p>
            {sample("Replace the file of a loader, then upsert", file)}
            {sample("Add a text", text)}
            {sample("Process all the loaders again", refresh)}
        </Dialog>
    }
}

// ------------------------------------------------------------------ forms of the components

/// Form outside of the canvas: there is no flow, hence no variable.
#[derive(Clone, Copy)]
pub struct Form {
    pub values: RwSignal<Inputs>,
    params: StoredValue<Vec<InputParam>>,
    component: StoredValue<String>,
}

impl Form {
    pub fn new(params: Value, component: &str) -> Self {
        Self {
            values: RwSignal::new(Map::new()),
            params: StoredValue::new(serde_json::from_value(params).unwrap_or_default()),
            component: StoredValue::new(component.into()),
        }
    }
    /// Choice of a component followed by its own parameters.
    fn choice(list: &[(&str, &str, &str)]) -> Self {
        let params: Vec<Value> = list.iter().map(|(label, name, method)| json!({"label": label, "name": name, "type": "asyncOptions", "loadMethod": method, "loadConfig": true, "optional": *name == "splitter"})).collect();
        Self::new(json!(params), "retrieverAgentflow")
    }
    pub fn scope(self) -> Scope {
        let values = self.values;
        let set = Callback::new(move |(k, v): (String, Value)| {
            values.update(|m| {
                m.insert(k, v);
            })
        });
        Scope::new(values.into(), set, self.params)
    }
    pub fn host(self, catalog: StoredValue<Vec<Value>>) -> Host {
        let empty = serde_json::from_value::<FlowData>(json!({"nodes": [], "edges": []}))
            .unwrap_or_default();
        Host {
            flow: RwSignal::new(empty).into(),
            node: StoredValue::new(String::new()),
            component: self.component,
            flow_id: RwSignal::new(String::new()).into(),
            catalog,
            vars: RwSignal::new(vec![]).into(),
        }
    }
    fn view(self, catalog: StoredValue<Vec<Value>>) -> impl IntoView {
        view! { <Params params=self.params scope=self.scope() host=self.host(catalog)/> }
    }
    fn get(self, k: &str) -> Value {
        self.values
            .with_untracked(|v| v.get(k).cloned().unwrap_or(Value::Null))
    }
    /// Component chosen in the field `k`, and its parameters completed with their defaults.
    pub fn chosen(
        self,
        k: &str,
        catalog: StoredValue<Vec<Value>>,
    ) -> (String, Inputs, Vec<String>) {
        let name = self.get(k).as_str().unwrap_or("").to_string();
        let given = self
            .get(&format!("{k}Config"))
            .as_object()
            .cloned()
            .unwrap_or_default();
        let params: Vec<InputParam> = catalog.with_value(|c| {
            c.iter()
                .find(|n| n["name"] == name.as_str())
                .and_then(|n| serde_json::from_value(n["inputs"].clone()).ok())
                .unwrap_or_default()
        });
        let (config, missing) = complete(&params, &given);
        (name, config, missing)
    }
}

/// Values with the defaults, and labels of the mandatory fields that are empty.
fn complete(params: &[InputParam], given: &Inputs) -> (Inputs, Vec<String>) {
    let all = inputs_with_defaults(params, given);
    let missing = params
        .iter()
        .filter(|p| !p.is_optional() && p.param_type != "boolean" && is_displayed(p, &all, None))
        .filter(|p| {
            let v = all.get(&p.name).or_else(|| {
                // The canvas stores the credential of a component under another name.
                (p.param_type == "credential")
                    .then(|| all.get("FLOWISE_CREDENTIAL_ID"))
                    .flatten()
            });
            match v {
                None | Some(Value::Null) => true,
                Some(Value::String(t)) => t.trim().is_empty(),
                _ => false,
            }
        })
        .map(|p| p.label.clone())
        .collect();
    (all, missing)
}

fn mandatory(missing: &[String]) -> Option<String> {
    (!missing.is_empty()).then(|| {
        format!(
            "Please fill in the following mandatory fields: {}",
            missing.join(", ")
        )
    })
}

/// Shows its content once the catalogue and the store are known.
#[component]
fn Ready<V: IntoView + 'static>(
    store: StoredValue<String>,
    content: impl Fn(Vec<Value>, Value) -> V + Send + Sync + 'static,
) -> impl IntoView {
    let nodes = Loader::new(|| "/nodes".into());
    let l = Loader::new(move || format!("/document-store/store/{}", store.get_value()));
    let content = StoredValue::new(content);
    // Read once: a reload would throw away what the user is typing.
    let ready =
        Memo::new(move |_| nodes.data.with(Option::is_some) && l.data.with(Option::is_some));
    move || {
        if ready.get() {
            let store = l.data.get_untracked().unwrap_or_default();
            let rows = untrack(move || nodes.rows());
            return content.with_value(|c| c(rows, store)).into_any();
        }
        nodes
            .state()
            .or_else(|| l.state())
            .unwrap_or_else(|| loading().into_any())
    }
}

// ------------------------------------------------------------------ loader

#[component]
pub fn LoaderPage() -> impl IntoView {
    let store = StoredValue::new(param("id"));
    let kind = param("name");
    let loader = use_query_map()
        .with_untracked(|q| q.get("loader"))
        .unwrap_or_default();
    view! { <Ready store=store content=move |nodes, st| view! { <LoaderForm nodes=nodes store=st kind=kind.clone() loader=loader.clone()/> }/> }
}

#[component]
fn LoaderForm(nodes: Vec<Value>, store: Value, kind: String, loader: String) -> AnyView {
    let t = toasts();
    let nav = StoredValue::new(use_navigate());
    let Some(node) = nodes
        .iter()
        .find(|n| n["name"] == kind.as_str() && n["category"] == "Document Loaders")
        .cloned()
    else {
        return view! { <div class="alert bad">"Unknown document loader"</div> }.into_any();
    };
    let saved = store["loaders"]
        .as_array()
        .and_then(|a| a.iter().find(|l| l["id"] == loader.as_str()))
        .cloned()
        .unwrap_or(Value::Null);
    let catalog = StoredValue::new(nodes);
    let (sid, kind, loader) = (
        StoredValue::new(s(&store, "id")),
        StoredValue::new(kind),
        StoredValue::new(s(&saved, "id")),
    );
    let name = RwSignal::new(match s(&saved, "loaderName") {
        n if n.is_empty() => s(&node, "label"),
        n => n,
    });
    let form = Form::new(node["inputs"].clone(), &kind.get_value());
    form.values.set(
        saved["loaderConfig"]
            .as_object()
            .cloned()
            .unwrap_or_default(),
    );
    let splitter = Form::choice(&[("Text Splitter", "splitter", "listSplitters")]);
    let mut first = Map::new();
    if saved.is_null() {
        first.insert("splitter".into(), json!("recursiveCharacterTextSplitter"));
    } else {
        first.insert("splitter".into(), saved["splitterId"].clone());
        first.insert("splitterConfig".into(), saved["splitterConfig"].clone());
    }
    splitter.values.set(first);
    let is_pdf = kind.with_value(|k| k == "pdfFile");
    let processing = hybrid(&store).then(|| Processing::new(&saved));
    let number = RwSignal::new("20".to_string());
    let (busy, shown) = (RwSignal::new(false), RwSignal::new(None::<Value>));
    let body = move || -> Result<Value, String> {
        let (config, mut missing) = form.params.with_value(|p| {
            let given = form.values.get_untracked();
            complete(p, &given)
        });
        let (split, split_config, more) = splitter.chosen("splitter", catalog);
        let mut b = json!({"storeId": sid.get_value(), "id": loader.get_value(), "loaderId": kind.get_value(), "loaderName": name.get_untracked().trim(), "loaderConfig": config, "splitterId": split, "splitterConfig": split_config, "previewChunkCount": number.get_untracked().trim().parse::<u64>().unwrap_or(20)});
        missing.extend(match processing {
            Some(p) => p.fill(&mut b, catalog),
            None => more,
        });
        match mandatory(&missing) {
            Some(m) => Err(m),
            None => Ok(b),
        }
    };
    let preview = move |_| {
        let b = match body() {
            Ok(b) => b,
            Err(m) => return t.error(m),
        };
        busy.set(true);
        api::spawn(async move {
            let r = api::post("/document-store/loader/preview", b).await;
            if busy.try_set(false).is_some() {
                return;
            }
            match r {
                Ok(v) => shown.set(Some(v)),
                Err(e) => t.error(e),
            }
        });
    };
    let process = move |_| {
        let b = match body() {
            Ok(b) => b,
            Err(m) => return t.error(m),
        };
        busy.set(true);
        api::spawn(async move {
            match api::post("/document-store/loader/save", b).await {
                Ok(v) => {
                    let path = format!("/document-store/loader/process/{}", s(&v, "id"));
                    let b = json!({"storeId": sid.get_value()});
                    // Its end is followed in the page of the store.
                    api::spawn(async move {
                        let _ = api::post(&path, b).await;
                    });
                    t.ok("File submitted for processing. Redirecting to Document Store..");
                    dom::sleep(300).await;
                    go(nav, &format!("{BASE}/{}", sid.get_value()));
                }
                Err(e) => {
                    busy.try_set(false);
                    t.error(e);
                }
            }
        });
    };
    view! {
        <Top title=Signal::stored(s(&node, "label")) back=format!("{BASE}/{}", sid.get_value())>
            <button class="btn outline" disabled=move || busy.get() on:click=preview>{move || if busy.get() { "Working..." } else { "Preview" }}</button>
            <button class="btn primary" disabled=move || busy.get() on:click=process>"Process"</button>
        </Top>
        <div class="split">
            <div class="col">
                <Field label="Name" required=true><Text value=name/></Field>
                {form.view(catalog)}
                <hr/>
                {match processing {
                    Some(p) => view! { <ProcessingForm p=p catalog=catalog pdf=is_pdf/> }.into_any(),
                    None => splitter.view(catalog).into_any(),
                }}
            </div>
            <div class="col">
                <Field label="Show Chunks in Preview"><Text value=number kind="number"/></Field>
                {move || match shown.get() {
                    None => view! { <Empty icon_name="note" text="Click Preview to see the chunks. Nothing is saved before Process."/> }.into_any(),
                    Some(v) => view! {
                        <p class="muted">{format!("{} of {} chunks", v["chunks"].as_array().map_or(0, Vec::len), count(&v, "totalChunks"))}</p>
                        {v["chunks"].as_array().cloned().unwrap_or_default().into_iter().enumerate().map(|(i, c)| view! { <Chunk number=json!(i + 1) chunk=c/> }).collect_view()}
                    }.into_any(),
                }}
            </div>
        </div>
    }
    .into_any()
}

/// Text of a chunk and its metadata, folded.
#[component]
fn Chunk(
    number: Value,
    chunk: Value,
    #[prop(optional)] children: Option<Children>,
) -> impl IntoView {
    let content = s(&chunk, "pageContent");
    let meta = serde_json::to_string_pretty(&chunk["metadata"]).unwrap_or_default();
    view! {
        <div class="chunk">
            <div class="row"><b class="grow">{format!("#{number}. Characters: {}", content.chars().count())}</b>{children.map(|c| c())}</div>
            <div class="pre">{content}</div>
            <details><summary class="small muted">"Metadata"</summary><pre class="json">{meta}</pre></details>
        </div>
    }
}

// ------------------------------------------------------------------ chunks

#[component]
pub fn Chunks() -> impl IntoView {
    let t = toasts();
    let (id, file) = (
        StoredValue::new(param("id")),
        StoredValue::new(param("file")),
    );
    let page = RwSignal::new(1usize);
    // Chunk to show first, when the page is opened from a search or from the graph.
    let wanted = StoredValue::new(
        use_query_map()
            .with_untracked(|q| q.get("chunk"))
            .unwrap_or_default(),
    );
    let first = RwSignal::new(!wanted.with_value(String::is_empty));
    let l = Loader::new(move || {
        let ask = if first.get() {
            format!("?chunk={}", api::enc(&wanted.get_value()))
        } else {
            String::new()
        };
        format!(
            "/document-store/chunks/{}/{}/{}{ask}",
            id.get_value(),
            file.get_value(),
            page.get()
        )
    });
    Effect::new(move |_| {
        let at = l
            .data
            .with(|d| d.as_ref().and_then(|d| d["currentPage"].as_u64()));
        if let (Some(at), true) = (at, first.get_untracked()) {
            // The pages are then turned normally.
            page.set(at as usize);
            first.set(false);
            api::spawn(async move {
                for _ in 0..20 {
                    dom::sleep(100).await;
                    let Some(id) = wanted.try_get_value() else {
                        return;
                    };
                    if let Some(e) = dom::document().get_element_by_id(&format!("chunk-{id}")) {
                        e.scroll_into_view();
                        return;
                    }
                }
            });
        }
    });
    let total = Signal::derive(move || {
        l.data
            .with(|d| d.as_ref().map_or(0, |d| count(d, "count")) as usize)
    });
    let edit = RwSignal::new(None::<Value>);
    let path = move |c: &Value| {
        format!(
            "/document-store/chunks/{}/{}/{}",
            id.get_value(),
            s(c, "docId"),
            s(c, "id")
        )
    };
    let remove = move |c: Value| {
        confirm().ask(
            "Delete",
            "Delete chunk? This action cannot be undone.",
            "Delete",
            move || {
                let p = path(&c);
                api::spawn(async move {
                    match api::delete(&p).await {
                        Ok(_) => l.reload(),
                        Err(e) => t.error(e),
                    }
                });
            },
        );
    };
    let title = Signal::derive(move || {
        l.data.with(|d| {
            let d = d.as_ref().unwrap_or(&Value::Null);
            match s(&d["file"], "loaderName") {
                n if n.is_empty() => s(d, "storeName"),
                n => format!("{} / {n}", s(d, "storeName")),
            }
        })
    });
    view! {
        <Top title=title back=format!("{BASE}/{}", id.get_value())>{()}</Top>
        {move || l.state().unwrap_or_else(|| {
            let d = l.data.get().unwrap_or_default();
            let rows = d["chunks"].as_array().cloned().unwrap_or_default();
            if rows.is_empty() {
                return view! { <Empty icon_name="list" text="No Chunks"/> }.into_any();
            }
            view! {
                <p class="muted">{format!("{} chunks · {} chars", thousands(count(&d, "count")), thousands(count(&d, "characters")))}</p>
                {rows.into_iter().map(|c| { let (a, b) = (c.clone(), c.clone()); let cid = s(&c, "id"); let on = wanted.with_value(|w| *w == cid); view! {
                    <div id=format!("chunk-{cid}") class:found=on><Chunk number=c["chunkNo"].clone() chunk=c>
                        <button class="ib sm" title="Edit" aria-label="Edit chunk" on:click=move |_| edit.set(Some(a.clone()))>{icon("edit")}</button>
                        <button class="ib sm danger" title="Delete" aria-label="Delete chunk" on:click=move |_| remove(b.clone())>{icon("trash")}</button>
                    </Chunk></div>
                } }).collect_view()}
            }.into_any()
        })}
        <Pager page=page total=total size=50/>
        {move || edit.get().map(|c| view! { <ChunkDialog path=path(&c) chunk=c on_close=move |changed: bool| { edit.set(None); if changed { l.reload(); } }/> })}
    }
}

#[component]
fn ChunkDialog(
    path: String,
    chunk: Value,
    #[prop(into)] on_close: Callback<bool>,
) -> impl IntoView {
    let t = toasts();
    let content = RwSignal::new(s(&chunk, "pageContent"));
    let meta = RwSignal::new(serde_json::to_string_pretty(&chunk["metadata"]).unwrap_or_default());
    let path = StoredValue::new(path);
    let save = move |_| {
        let Ok(m) = serde_json::from_str::<Map<String, Value>>(&meta.get_untracked()) else {
            return t.error("Metadata must be a JSON object");
        };
        let b = json!({"pageContent": content.get_untracked(), "metadata": m});
        api::spawn(async move {
            match api::put(&path.get_value(), b).await {
                Ok(_) => {
                    t.ok("Document chunk successfully edited! Upsert the store to use it.");
                    on_close.run(true);
                }
                Err(e) => t.error(e),
            }
        });
    };
    view! {
        <Dialog title=format!("Chunk #{}", chunk["chunkNo"]) size="lg" on_close=move |()| on_close.run(false) footer=move || view! { <button class="btn primary" disabled=move || content.with(|c| c.trim().is_empty()) on:click=save>"Save"</button> }>
            <Field label="Content" required=true><textarea class="input" rows="14" prop:value=move || content.get() on:input=move |e| content.set(event_target_value(&e))></textarea></Field>
            <Field label="Metadata"><textarea class="input mono" rows="7" prop:value=move || meta.get() on:input=move |e| meta.set(event_target_value(&e))></textarea></Field>
        </Dialog>
    }
}

// ------------------------------------------------------------------ vector index

#[component]
pub fn VectorPage() -> impl IntoView {
    let store = StoredValue::new(param("id"));
    view! { <Ready store=store content=move |nodes, st| view! { <VectorForm nodes=nodes store=st/> }/> }
}

#[component]
fn VectorForm(nodes: Vec<Value>, store: Value) -> impl IntoView {
    let t = toasts();
    let id = StoredValue::new(s(&store, "id"));
    let catalog = StoredValue::new(nodes);
    let form = Form::choice(&[
        ("Embeddings", "embedding", "listEmbeddings"),
        ("Vector Store", "vectorStore", "listVectorStores"),
    ]);
    let saved = move |st: &Value| {
        let mut m = Map::new();
        for k in ["embedding", "vectorStore"] {
            let c = &st[format!("{k}Config")];
            if c["name"].is_string() {
                m.insert(k.into(), c["name"].clone());
                m.insert(format!("{k}Config"), c["config"].clone());
            }
        }
        // The only choice is made in advance.
        m.entry("vectorStore")
            .or_insert_with(|| json!("vibeflowVectorStore"));
        m
    };
    form.values.set(saved(&store));
    let knowledge = hybrid(&store).then(|| Knowledge::new(&store));
    let store = StoredValue::new(store);
    let (sending, running) = (RwSignal::new(false), RwSignal::new(false));
    let busy = Signal::derive(move || sending.get() || running.get());
    let tick = RwSignal::new(0u32);
    let h = Loader::new(move || format!("/upsert-history/{}", id.get_value()));
    let send = move |then: &'static str| {
        let (emb, emb_config, mut missing) = form.chosen("embedding", catalog);
        let (vs, vs_config, more) = form.chosen("vectorStore", catalog);
        missing.extend(more);
        if emb.is_empty() {
            missing.insert(0, "Embeddings".into());
        }
        if vs.is_empty() {
            missing.push("Vector Store".into());
        }
        let mut b = json!({"storeId": id.get_value(), "embeddingName": emb, "embeddingConfig": emb_config, "vectorStoreName": vs, "vectorStoreConfig": vs_config, "async": true});
        if let Some(k) = knowledge {
            missing.extend(k.fill(&mut b, catalog));
        }
        if let Some(m) = mandatory(&missing) {
            return t.error(m);
        }
        sending.set(true);
        api::spawn(async move {
            let path = format!(
                "/document-store/vectorstore/{}",
                if then == "upsert" { "insert" } else { "save" }
            );
            let mut r = api::post(&path, b).await;
            if then == "graph" && r.is_ok() {
                let path = format!("/document-store/graph/{}/build", id.get_value());
                r = api::post(&path, json!({})).await;
            }
            if sending.try_set(false).is_some() {
                return;
            }
            match r {
                Ok(r) if then == "save" => {
                    t.ok("Configuration saved successfully");
                    for w in r["warnings"].as_array().into_iter().flatten() {
                        t.error(w.as_str().unwrap_or_default());
                    }
                    store.set_value(r);
                }
                Ok(_) => tick.update(|t| *t += 1),
                Err(e) => t.error(e),
            }
        });
    };
    let reset = move |_| store.with_value(|st| form.values.set(saved(st)));
    let local = Memo::new(move |_| {
        form.values.with(|v| {
            v.get("vectorStore")
                .is_none_or(|n| n == "vibeflowVectorStore")
        })
    });
    let testing = RwSignal::new(false);
    let test = move |_| {
        let (vs, vs_config, missing) = form.chosen("vectorStore", catalog);
        if let Some(m) = mandatory(&missing) {
            return t.error(m);
        }
        testing.set(true);
        api::spawn(async move {
            let b = json!({"vectorStoreName": vs, "vectorStoreConfig": vs_config});
            let r = api::post("/document-store/vectorstore/test", b).await;
            if testing.try_set(false).is_some() {
                return;
            }
            match r {
                Ok(r) if r["exists"] == true => t.ok("Connected: the collection exists"),
                Ok(_) => t.ok("Connected: the collection does not exist yet"),
                Err(e) => t.error(e),
            }
        });
    };
    view! {
        <Top title=Signal::stored(format!("{} / Upsert Config", store.with_value(|x| s(x, "name")))) back=format!("{BASE}/{}", id.get_value())>
            <button class="btn outline" disabled=move || busy.get() on:click=reset>"Reset"</button>
            <button class="btn outline" disabled=move || busy.get() on:click=move |_| send("save")>"Save Config"</button>
            <button class="btn primary" disabled=move || busy.get() on:click=move |_| send("upsert")>{move || if busy.get() { "Working..." } else { "Upsert All Chunks" }}</button>
        </Top>
        <Jobs store=id tick=tick running=running on_end=move |()| h.reload()/>
        <div class="split">
            <div class="col">
                {form.view(catalog)}
                {move || (!local.get()).then(|| view! { <div class="row"><button class="btn outline" disabled=move || testing.get() || busy.get() on:click=test>{move || if testing.get() { "Testing..." } else { "Test Connection" }}</button></div> })}
                <p class="small muted">{move || if local.get() { "The vectors are kept in the database of VibeFlow." } else { "The vectors, the texts and the metadata of the chunks are sent to this database. Several stores can share a collection. When the collection changes, the vectors are deleted from the previous one." }}" Only new or changed chunks are sent to the embedding model; after a change of model or of vector store, all of them are."</p>
                {knowledge.map(|k| view! { <KnowledgeForm k=k store=id catalog=catalog busy=busy on_build=move |()| send("graph")/> })}
            </div>
            <div class="col">
                <h3>"Upsert History"</h3>
                {move || h.state().unwrap_or_else(|| {
                    let rows = h.rows();
                    if rows.is_empty() {
                        return view! { <p class="muted">"No Upsert History Yet"</p> }.into_any();
                    }
                    view! { <div class="tw"><table><thead><tr><th>"Date"</th><th>"Added"</th><th>"Skipped"</th><th>"Deleted"</th></tr></thead><tbody>{rows.into_iter().map(|r| { let x = &r["result"]; view! {
                        <tr><td>{dom::date(&r["date"])}</td><td>{count(x, "numAdded")}</td><td>{count(x, "numSkipped")}</td><td>{count(x, "numDeleted")}</td></tr>
                    } }).collect_view()}</tbody></table></div> }.into_any()
                })}
            </div>
        </div>
    }
}

// ------------------------------------------------------------------ search

#[component]
pub fn QueryPage() -> impl IntoView {
    let store = StoredValue::new(param("id"));
    view! { <Ready store=store content=move |nodes, st| if hybrid(&st) {
        let title = format!("{} / Test RAG", s(&st, "name"));
        view! {
            <Top title=Signal::stored(title) back=format!("{BASE}/{}", store.get_value())>{()}</Top>
            <RagTest store=st nodes=nodes/>
        }.into_any()
    } else {
        view! { <VectorQuery/> }.into_any()
    }/> }
}

/// Search by vectors only, for the stores of the first version.
#[component]
fn VectorQuery() -> impl IntoView {
    let t = toasts();
    let id = StoredValue::new(param("id"));
    let l = Loader::new(move || format!("/document-store/store/{}", id.get_value()));
    let query = RwSignal::new(String::new());
    let (busy, found) = (RwSignal::new(false), RwSignal::new(None::<Value>));
    let run = move || {
        let q = query.get_untracked();
        if q.trim().is_empty() || busy.get_untracked() {
            return;
        }
        busy.set(true);
        api::spawn(async move {
            let r = api::post(
                "/document-store/vectorstore/query",
                json!({"storeId": id.get_value(), "query": q}),
            )
            .await;
            if busy.try_set(false).is_some() {
                return;
            }
            match r {
                Ok(v) => found.set(Some(v)),
                Err(e) => t.error(e),
            }
        });
    };
    let title = Signal::derive(move || {
        format!(
            "{} / Retrieval Query",
            l.data
                .with(|d| d.as_ref().map(|d| s(d, "name")).unwrap_or_default())
        )
    });
    view! {
        <Top title=title back=format!("{BASE}/{}", id.get_value())>{()}</Top>
        <form class="row" on:submit=move |e| { e.prevent_default(); run(); }>
            <input class="input grow" aria-label="Query" placeholder="Enter your query" prop:value=move || query.get() on:input=move |e| query.set(event_target_value(&e))/>
            <button class="btn primary" disabled=move || busy.get() || query.with(|q| q.trim().is_empty())>{move || if busy.get() { "Searching..." } else { "Search" }}</button>
        </form>
        {move || found.get().map(|v| {
            let docs = v["docs"].as_array().cloned().unwrap_or_default();
            view! {
                <p class="muted">{format!("{} documents in {} ms", docs.len(), count(&v, "timeTaken"))}</p>
                {docs.into_iter().map(|d| view! { <Chunk number=d["chunkNo"].clone() chunk=d.clone()><span class="chip run">{format!("Score {:.3}", d["score"].as_f64().unwrap_or(0.0))}</span></Chunk> }).collect_view()}
            }
        })}
    }
}
