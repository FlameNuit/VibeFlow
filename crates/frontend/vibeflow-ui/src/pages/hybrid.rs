//! Hybrid stores: jobs, processing of a loader and knowledge graph settings
//! (`RAG_HYBRIDE_GRAPHE_CONNAISSANCES.md` §3, §9.1, §13).

use super::docstores::Form;
use crate::canvas::inputs::{Config, CredentialSelect};
use crate::ui::{Combo, Field, Loader, Opt, Switch, Text, icon, s, status_chip, toasts};
use crate::{api, dom};
use leptos::prelude::*;
use serde_json::{Map, Value, json};

/// Choice of a model that can really be called, then its parameters. The form receives
/// `model` and `modelConfig`.
#[component]
pub fn ModelPick(
    form: Form,
    catalog: StoredValue<Vec<Value>>,
    /// Only the models that read images.
    #[prop(optional, into)]
    images: MaybeProp<bool>,
    /// Route that lists the models, when it is not the one of the Document Stores.
    #[prop(optional)]
    source: Option<&'static str>,
) -> impl IntoView {
    let l = Loader::new(move || {
        let only = if images.get().unwrap_or(false) {
            "?images=true"
        } else {
            ""
        };
        let path = source.unwrap_or("/document-store/components/chatmodels");
        format!("{path}{only}")
    });
    let options = Signal::derive(move || {
        l.rows()
            .iter()
            .map(|n| Opt::new(s(n, "name"), s(n, "label")))
            .collect::<Vec<_>>()
    });
    let (scope, host) = (form.scope(), form.host(catalog));
    let values = form.values;
    let value = Signal::derive(move || {
        values.with(|v| {
            v.get("model")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string()
        })
    });
    let name = Memo::new(move |_| value.get());
    let pick = move |v: String| {
        if v != value.get_untracked() {
            values.update(|m| {
                m.insert("modelConfig".into(), json!({}));
                m.insert("model".into(), json!(v));
            });
        }
    };
    view! {
        <Combo value=value options=options on_select=pick clearable=true loading=l.busy on_open=Callback::new(move |()| l.reload()) placeholder="Choose a model"/>
        {move || (l.data.with(Option::is_some) && options.with(Vec::is_empty)).then(|| view! { <span class="small muted">"No model is available: add the credential of a provider in Credentials, or start Ollama."</span> })}
        {move || l.error.get().map(|e| view! { <span class="small err">{e}</span> })}
        {move || (!name.with(String::is_empty)).then(|| view! { <Config name="model".into() component=name.get() scope=scope host=host/> })}
    }
}

/// `{name, config}` of the model of a form, and the labels of what is missing.
pub fn model_of(form: Form, catalog: StoredValue<Vec<Value>>) -> (Value, Vec<String>) {
    let (name, config, missing) = form.chosen("model", catalog);
    if name.is_empty() {
        return (Value::Null, vec![]);
    }
    (json!({"name": name, "config": config}), missing)
}

/// Form that holds a saved model.
pub fn model_form(saved: &Value) -> Form {
    let f = Form::new(json!([]), "llmAgentflow");
    if saved["name"].is_string() {
        let mut m = Map::new();
        m.insert("model".into(), saved["name"].clone());
        m.insert("modelConfig".into(), saved["config"].clone());
        f.values.set(m);
    }
    f
}

// ------------------------------------------------------------------ jobs

fn over(j: &Value) -> bool {
    !j["endedAt"].is_null()
}

fn step_text(j: &Value) -> String {
    let p = &j["progress"];
    let (done, total) = (
        p["done"].as_i64().unwrap_or(0),
        p["total"].as_i64().unwrap_or(0),
    );
    let mut t = s(p, "step");
    if total > 1 {
        t.push_str(&format!(" ({done}/{total})"));
    }
    t
}

/// Running job of a store, followed in real time, and result of the last one.
/// `tick` asks to look again; `on_end` runs when a job ends.
#[component]
pub fn Jobs(
    store: StoredValue<String>,
    tick: RwSignal<u32>,
    running: RwSignal<bool>,
    #[prop(into)] on_end: Callback<()>,
) -> impl IntoView {
    let t = toasts();
    let job = RwSignal::new(None::<Value>);
    let hidden = RwSignal::new(String::new());
    let followed = StoredValue::new(String::new());
    let abort = StoredValue::new_local(None::<api::Abort>);
    on_cleanup(move || {
        if let Some(Some(a)) = abort.try_get_value() {
            a.0.abort();
        }
    });
    let look = move || {
        api::spawn(async move {
            let Some(id) = store.try_get_value() else {
                return;
            };
            let r = api::get(&format!("/document-store/jobs?storeId={id}")).await;
            let Ok(Value::Array(l)) = r else { return };
            // The oldest of the unfinished ones is the one that runs.
            let Some(j) = l.iter().rev().find(|j| !over(j)).or(l.first()).cloned() else {
                return;
            };
            let (id, done) = (s(&j, "id"), over(&j));
            if job.try_set(Some(j)).is_some() {
                return;
            }
            running.set(!done);
            if done || followed.get_value() == id {
                return;
            }
            followed.set_value(id.clone());
            let Some(a) = api::Abort::new() else { return };
            abort.set_value(Some(a.clone()));
            let path = format!("/document-store/jobs/{id}/events");
            let r = api::stream("GET", &path, api::Body::None, &a.0, |what, v| {
                if what == "job" {
                    job.try_set(Some(v.clone()));
                }
            })
            .await;
            if job.try_get_untracked().is_none() {
                return;
            }
            followed.set_value(String::new());
            if r.is_err() {
                // The connection is lost, not the job.
                dom::sleep(3000).await;
            }
            running.try_set(false);
            on_end.try_run(());
            tick.try_update(|t| *t += 1);
        });
    };
    Effect::new(move |_| {
        tick.track();
        look();
    });
    // A job may be started elsewhere: API, other window.
    api::spawn(async move {
        loop {
            dom::sleep(5000).await;
            match running.try_get_untracked() {
                None => break,
                Some(false) => look(),
                Some(true) => {}
            }
        }
    });
    let act = move |what: &'static str| {
        let Some(id) = job.with_untracked(|j| j.as_ref().map(|j| s(j, "id"))) else {
            return;
        };
        api::spawn(async move {
            let path = format!("/document-store/jobs/{id}/{what}");
            if let Err(e) = api::post(&path, json!({})).await {
                t.error(e);
            }
        });
    };
    move || {
        let j = job.get()?;
        let status = s(&j, "status");
        let kind = match s(&j, "kind").as_str() {
            "process" => "Processing",
            "graph" => "Graph",
            "sync" => "Sync",
            "reindex" => "Reindex",
            _ => "Upsert",
        };
        if !over(&j) {
            let percent = j["progress"]["percent"].as_f64().unwrap_or(0.0);
            return Some(view! {
                <div class="chunk" role="status">
                    <div class="row wrap">
                        <b>{kind}</b>{status_chip(&status)}<span class="grow muted">{step_text(&j)}</span><span>{format!("{percent:.0} %")}</span>
                        {if status == "PAUSED" { view! { <button class="btn outline sm" on:click=move |_| act("resume")>{icon("play")}"Resume"</button> }.into_any() } else { view! { <button class="btn outline sm" disabled=status != "RUNNING" on:click=move |_| act("pause")>"Pause"</button> }.into_any() }}
                        <button class="btn outline sm" disabled=status == "CANCELLING" on:click=move |_| act("cancel")>{icon("stop")}"Cancel"</button>
                    </div>
                    <div class="pb"><i style:width=format!("{percent}%")></i></div>
                </div>
            }.into_any());
        }
        let warnings = j["warnings"].as_array().cloned().unwrap_or_default();
        let error = s(&j["error"], "message");
        let id = s(&j, "id");
        if hidden.get() == id || (status == "COMPLETED" && warnings.is_empty()) {
            return None;
        }
        Some(view! {
            <div class=if status == "FAILED" { "alert bad" } else { "alert" }>
                <div class="col grow" style="gap:6px">
                    <div class="row"><b>{format!("Last job: {kind}")}</b>{status_chip(&status)}<span class="small muted">{dom::date(&j["endedAt"])}</span></div>
                    {(!error.is_empty()).then(|| view! { <span class="pre">{error}</span> })}
                    {warnings.iter().map(|w| view! { <span class="small pre">{s(w, "message")}</span> }).collect_view()}
                </div>
                <button class="ib sm" title="Hide" aria-label="Hide" on:click=move |_| hidden.set(id.clone())>{icon("x")}</button>
            </div>
        }.into_any())
    }
}

// ------------------------------------------------------------------ processing of a loader

/// The texts of the two last ones are those of the specification.
const MODES: &[(&str, &str, &str)] = &[
    (
        "none",
        "No processing",
        "Le texte de la source est conservé tel quel, après nettoyage.",
    ),
    (
        "summary",
        "Summary All Source",
        "Le modèle choisi résume intégralement chaque segment de la source en conservant les informations essentielles, la structure et les termes importants ; le résumé remplace le texte du segment dans la suite du pipeline.",
    ),
    (
        "extract",
        "Extract and Explain",
        "Le modèle choisi extrait fidèlement le contenu de chaque segment (texte, tableaux, listes, formules) et explique les éléments implicites (figures, schémas, abréviations, références) sans rien omettre ; l'extraction expliquée remplace le texte du segment.",
    ),
];

#[derive(Clone, Copy)]
pub struct Processing {
    mode: RwSignal<String>,
    pages: RwSignal<String>,
    model: Form,
    page_images: RwSignal<bool>,
}

impl Processing {
    pub fn new(saved: &Value) -> Self {
        let mode = match s(saved, "processingMode") {
            m if m.is_empty() => "none".into(),
            m => m,
        };
        let pages = saved["pagesNumberMax"].as_i64().unwrap_or(3);
        Self {
            mode: RwSignal::new(mode),
            pages: RwSignal::new(pages.to_string()),
            model: model_form(&saved["processingModel"]),
            page_images: RwSignal::new(saved["usePageImages"] == true),
        }
    }
    /// Completes the body of the loader; returns what is missing.
    pub fn fill(self, b: &mut Value, catalog: StoredValue<Vec<Value>>) -> Vec<String> {
        let mode = self.mode.get_untracked();
        let (model, mut missing) = model_of(self.model, catalog);
        if mode == "none" {
            missing.clear();
        } else if model.is_null() {
            missing.push("Model".into());
        }
        match self.pages.get_untracked().trim().parse::<u32>() {
            Ok(n) if (1..=50).contains(&n) => b["pagesNumberMax"] = json!(n),
            _ => missing.push("Pages Number Max (1 to 50)".into()),
        }
        b["usePageImages"] = json!(mode != "none" && self.page_images.get_untracked());
        b["processingMode"] = json!(mode);
        b["processingModel"] = model;
        missing
    }
}

#[component]
pub fn ProcessingForm(
    p: Processing,
    catalog: StoredValue<Vec<Value>>,
    /// The loader reads PDF files: their pages can be drawn.
    pdf: bool,
) -> impl IntoView {
    let images = Signal::derive(move || pdf && p.page_images.get());
    view! {
        <Field label="Pages Number Max" help="The source is divided into segments of this number of pages at most, which follow its chapters."><Text value=p.pages kind="number"/></Field>
        <div class="col" role="radiogroup" aria-label="Summary or Extraction" style="gap:8px">
            <span class="lbl">"Summary or Extraction"</span>
            {MODES.iter().map(|(name, label, help)| view! {
                <label class="radio"><input type="radio" name="processingMode" prop:checked=move || p.mode.with(|m| m == name) on:change=move |_| p.mode.set(name.to_string())/><span><b>{*label}</b><br/><span class="small muted">{*help}</span></span></label>
            }).collect_view()}
        </div>
        {move || (pdf && p.mode.with(|m| m != "none")).then(|| view! {
            <div class="row"><Switch checked=p.page_images on_change=move |v| p.page_images.set(v) label="Use page images"/><span>"Use page images"<br/><span class="small muted">"Each page is drawn and given to the model with its text, so that it sees the figures, diagrams and layout. Only the models that read images are listed; enable Allow Image Uploads in the model. The pages without text are always given drawn."</span></span></div>
        })}
        {move || p.mode.with(|m| m != "none").then(|| view! { <div class="field"><span class="lbl">"Model"<span class="req">" *"</span></span><ModelPick form=p.model catalog=catalog images=images/></div> })}
        <div class="alert info">"Markdown Text Splitter — chunk size 4000, overlap 800 (fixed)"</div>
    }
}

// ------------------------------------------------------------------ graph knowledge

#[derive(Clone, Copy)]
pub struct Knowledge {
    engine: RwSignal<String>,
    credential: RwSignal<String>,
    model: Form,
    types: RwSignal<String>,
    confidence: RwSignal<String>,
    merge: RwSignal<bool>,
    categories: RwSignal<String>,
}

impl Knowledge {
    pub fn new(store: &Value) -> Self {
        let c = &store["kgConfig"];
        let list = |k: &str| match &c[k] {
            Value::Array(a) => a
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(", "),
            v => v.as_str().unwrap_or("").to_string(),
        };
        let confidence = match &c["minConfidence"] {
            Value::Null => "0.5".into(),
            v => v
                .as_str()
                .map(String::from)
                .unwrap_or_else(|| v.to_string()),
        };
        Self {
            engine: RwSignal::new(s(store, "kgEngine")),
            credential: RwSignal::new(s(c, "credential")),
            model: model_form(&c["model"]),
            types: RwSignal::new(list("entityTypes")),
            confidence: RwSignal::new(confidence),
            merge: RwSignal::new(c["semanticMerge"] == true),
            categories: RwSignal::new(list("categoryKeys")),
        }
    }
    /// Completes the configuration of the store; returns what is missing.
    pub fn fill(self, b: &mut Value, catalog: StoredValue<Vec<Value>>) -> Vec<String> {
        let (model, mut missing) = model_of(self.model, catalog);
        let split = |t: RwSignal<String>| -> Vec<String> {
            t.get_untracked()
                .split(',')
                .map(|x| x.trim().to_string())
                .filter(|x| !x.is_empty())
                .collect()
        };
        let confidence = self.confidence.get_untracked().trim().parse::<f64>();
        let confidence = confidence.ok().filter(|c| (0.0..=1.0).contains(c));
        if confidence.is_none() {
            missing.push("Min confidence (0 to 1)".into());
        }
        let engine = self.engine.get_untracked();
        if engine == "neo4j" && self.credential.with_untracked(String::is_empty) {
            missing.push("Neo4j credential".into());
        }
        b["kgEngine"] = json!(engine);
        b["kgConfig"] = json!({"credential": self.credential.get_untracked(), "model": model, "entityTypes": split(self.types), "minConfidence": confidence, "semanticMerge": self.merge.get_untracked(), "categoryKeys": split(self.categories)});
        missing
    }
}

/// Section « Graph Knowledge ». `on_build` saves the settings then builds the graph.
#[component]
pub fn KnowledgeForm(
    k: Knowledge,
    store: StoredValue<String>,
    catalog: StoredValue<Vec<Value>>,
    #[prop(into)] busy: Signal<bool>,
    #[prop(into)] on_build: Callback<()>,
) -> impl IntoView {
    let t = toasts();
    let l = Loader::new(|| "/document-store/graph-engines".into());
    let testing = RwSignal::new(false);
    let test = move |_| {
        testing.set(true);
        let b =
            json!({"engine": k.engine.get_untracked(), "credential": k.credential.get_untracked()});
        api::spawn(async move {
            let path = format!("/document-store/graph/{}/test", store.get_value());
            let r = api::post(&path, b).await;
            if testing.try_set(false).is_some() {
                return;
            }
            match r {
                Ok(_) => t.ok("The graph engine answers"),
                Err(e) => t.error(e),
            }
            // The state of the engines may have changed.
            l.reload();
        });
    };
    let default_types = move || {
        l.data.with(|d| {
            d.as_ref()
                .and_then(|d| d["entityTypes"].as_array())
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .collect::<Vec<_>>()
                        .join(", ")
                })
                .unwrap_or_default()
        })
    };
    let engines = move || {
        let mut rows = l.data.with(|d| {
            d.as_ref()
                .and_then(|d| d["engines"].as_array().cloned())
                .unwrap_or_default()
        });
        rows.push(json!({"name": "none", "label": "No graph", "available": true}));
        rows.into_iter().map(|e| {
            let name = StoredValue::new(s(&e, "name"));
            let available = e["available"] == true;
            let reason = s(&e, "reason");
            let chosen = move || k.engine.with(|x| name.with_value(|n| x == n));
            // The first Neo4j credential is made from here: the choice shows its field.
            let free = available || name.with_value(|n| n == "neo4j");
            view! {
                <label class="radio"><input type="radio" name="kgEngine" disabled=!free prop:checked=chosen on:change=move |_| k.engine.set(name.get_value())/>
                    <span class="grow"><b>{s(&e, "label")}</b>{(!reason.is_empty()).then(|| view! { <br/><span class="small muted">{format!("Unavailable: {reason}")}</span> })}</span>
                    <span class=if available { "chip ok" } else { "chip warn" }>{if available { "Available" } else { "Unavailable" }}</span>
                </label>
            }
        }).collect_view()
    };
    let used = Memo::new(move |_| k.engine.with(|e| e != "none"));
    view! {
        <hr/>
        <h3>"Graph Knowledge"</h3>
        <p class="small muted">"The entities and the relations found in the chunks complete the vector search. The graph is built after the vectors, in the same job."</p>
        <div class="col" role="radiogroup" aria-label="Graph Engine" style="gap:8px"><span class="lbl">"Graph Engine"</span>{move || l.state().unwrap_or_else(|| engines().into_any())}</div>
        {move || k.engine.with(|e| e == "neo4j").then(|| view! { <div class="field"><span class="lbl">"Credential"<span class="req">" *"</span></span><div class="row"><CredentialSelect names=vec!["neo4jApi".into()] value=k.credential on_select=move |v| k.credential.set(v)/></div></div> })}
        {move || used.get().then(|| view! {
            <div class="field"><span class="lbl">"Extraction Model"</span><ModelPick form=k.model catalog=catalog/><span class="small muted">"Without a model, the graph only holds the structure of the documents."</span></div>
            <label class="field"><span class="lbl">"Entity types"</span><input class="input" placeholder=default_types prop:value=move || k.types.get() on:input=move |e| k.types.set(event_target_value(&e))/><span class="small muted">"Separated by commas. Empty: the list shown above."</span></label>
            <Field label="Min confidence" help="Between 0 and 1. The relations below are ignored."><Text value=k.confidence kind="number"/></Field>
            <div class="row"><Switch checked=k.merge on_change=move |v| k.merge.set(v) label="Semantic entity merge"/><span>"Semantic entity merge"<br/><span class="small muted">"Entities of the same type whose names have close embeddings become one. Uses the embedding model of the store."</span></span></div>
            <Field label="Category keys" help="Metadata that become categories, separated by commas."><Text value=k.categories placeholder="theme, author"/></Field>
            <div class="row wrap">
                <button class="btn outline" disabled=move || busy.get() on:click=move |_| on_build.run(())>{icon("share")}"Build Graph"</button>
                <button class="btn outline" disabled=move || testing.get() on:click=test>{move || if testing.get() { "Testing..." } else { "Test Connection" }}</button>
            </div>
        })}
    }
}
