//! Conversation with an agentflow: test panel of the editor and public page.

use crate::api::{self, Abort, Body};
use crate::audio::{Recorder, file_name};
use crate::canvas::inputs::grow;
use crate::dom;
use crate::look;
use crate::ui::{
    Dialog, Field, Keep, Markdown, Opt, Select, Switch, confirm, copy_button, icon, loading,
    node_badge, parsed, s, status_chip, toasts,
};
use crate::voice::{Voice, speak_button};
use leptos::prelude::*;
use leptos_router::hooks::use_params_map;
use serde_json::{Map, Value, json};
use std::cell::Cell;
use vibeflow_flow_model::FlowData;
use wasm_bindgen::{JsCast, JsValue};

/// One message; its content changes during the stream.
#[derive(Clone, Copy)]
pub struct Msg {
    id: u32,
    user: bool,
    text: RwSignal<String>,
    /// `thinking`, `usedTools`, `sourceDocuments`, `executed`, `action`, `error`, `chatMessageId`, `files`.
    meta: RwSignal<Map<String, Value>>,
    /// Milliseconds since 1970.
    at: f64,
}

impl Msg {
    fn new(user: bool, text: &str, meta: Map<String, Value>, at: f64) -> Self {
        thread_local!(static NEXT: Cell<u32> = const { Cell::new(0) });
        let id = NEXT.with(|n| n.replace(n.get() + 1));
        Self {
            id,
            user,
            text: RwSignal::new(text.into()),
            meta: RwSignal::new(meta),
            at,
        }
    }
    fn put(self, k: &str, v: Value) {
        self.meta.update(|m| {
            m.insert(k.into(), v);
        });
    }
    /// Applies an event of the stream to an answer. Shared with the ChatBot.
    pub fn apply(
        meta: RwSignal<Map<String, Value>>,
        text: RwSignal<String>,
        event: &str,
        data: &Value,
    ) {
        let put = |k: &str, v: &Value| {
            meta.update(|m| {
                m.insert(k.into(), v.clone());
            })
        };
        match event {
            "token" => text.update(|t| t.push_str(data.as_str().unwrap_or(""))),
            "thinking" => meta.update(|m| {
                let old = m
                    .get("thinking")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                m.insert("thinking".into(), json!(old + data.as_str().unwrap_or("")));
            }),
            "agentFlowExecutedData" => put("executed", data),
            "usedTools" | "sourceDocuments" | "artifacts" | "fileAnnotations" | "action"
            | "error" => put(event, data),
            "metadata" => {
                put("chatMessageId", &data["chatMessageId"]);
                put("executionId", &data["executionId"]);
                put("followUpPrompts", &parsed(&data["followUpPrompts"]));
            }
            _ => {}
        }
    }
}

/// Details of a stored message, by the names used during the stream.
fn stored(r: &Value) -> Map<String, Value> {
    let mut m = Map::new();
    for k in [
        "usedTools",
        "sourceDocuments",
        "artifacts",
        "action",
        "fileAnnotations",
        "followUpPrompts",
        "feedback",
    ] {
        m.insert(k.into(), parsed(&r[k]));
    }
    m.insert("files".into(), parsed(&r["fileUploads"]));
    m.insert("executed".into(), parsed(&r["execution"]["executionData"]));
    m.insert("chatMessageId".into(), r["id"].clone());
    m
}

/// Prompts stored as `{"0": {"prompt": ".."}}`, in the order of their numbers, or listed by the page of the widget.
pub fn starter_prompts(v: &Value) -> Vec<String> {
    if let Some(l) = v.as_array() {
        return l.iter().filter_map(look::text).collect();
    }
    let mut l: Vec<(usize, String)> = (v.as_object().into_iter().flatten())
        .map(|(k, p)| (k.parse().unwrap_or(usize::MAX), s(p, "prompt")))
        .filter(|(_, p)| !p.trim().is_empty())
        .collect();
    l.sort_by_key(|(i, _)| *i);
    l.into_iter().map(|(_, p)| p).collect()
}

// ------------------------------------------------------------------ parts of an answer

/// Message of a past conversation with its date, its trace and its feedback.
#[component]
pub fn PastMessage(row: Value, flow: String) -> impl IntoView {
    let place = format!("chatflowId={flow}&chatId={}", s(&row, "chatId"));
    let (text, meta) = (s(&row, "content"), stored(&row));
    let date = dom::date(&row["createdDate"]);
    if row["role"] == "userMessage" {
        let files = meta["files"].as_array().into_iter().flatten();
        let files = files.map(|f| sent_file(f, &place)).collect_view();
        return view! { <div class="msg user"><div class="box"><div class="pre">{text}</div>{files}<div class="small muted">{date}</div></div></div> }.into_any();
    }
    let rating = s(&meta["feedback"], "rating");
    let comment = s(&meta["feedback"], "content");
    let rating = (!rating.is_empty()).then(|| {
        let (class, ic, label) = if rating == "THUMBS_UP" {
            ("chip ok", "thumbup", "Positive")
        } else {
            ("chip bad", "thumbdown", "Negative")
        };
        view! { <span class=class>{icon(ic)}{label}</span> }
    });
    view! {
        <div class="msg"><img src=api::address("/logo.png") alt="" width="28" height="28"/><div class="box">
            <Answer text=Signal::stored(text) meta=Signal::stored(meta) busy=false place=place/>
            <div class="foot"><span class="small muted">{date}</span>{rating}</div>
            {(!comment.is_empty()).then(|| view! { <div class="alert small pre">{comment}</div> })}
        </div></div>
    }
    .into_any()
}

/// Texts of the stored or received `followUpPrompts` (a list or its JSON text).
pub fn follow_up_list(v: Option<&Value>) -> Vec<String> {
    v.map(parsed)
        .and_then(|v| v.as_array().cloned())
        .into_iter()
        .flatten()
        .filter_map(|q| {
            q.as_str()
                .map(str::trim)
                .filter(|q| !q.is_empty())
                .map(str::to_string)
        })
        .collect()
}

/// Suggested next questions; a click asks one of them. Shared with the ChatBot.
#[component]
pub fn FollowUps(
    #[prop(into)] list: Signal<Vec<String>>,
    on_pick: Callback<String>,
) -> impl IntoView {
    move || {
        let l = list.get();
        (!l.is_empty()).then(|| view! {
            <div class="starters followups pad" aria-label="Try these prompts">
                <span class="small muted">{icon("sparkles")}" Try these prompts"</span>
                {l.into_iter().map(|q| { let p = q.clone(); view! { <button on:click=move |_| on_pick.run(p.clone())>{q}</button> } }).collect_view()}
            </div>
        })
    }
}

/// Text, tools, documents and trace of an answer.
#[component]
pub fn Answer(
    #[prop(into)] text: Signal<String>,
    #[prop(into)] meta: Signal<Map<String, Value>>,
    #[prop(into)] busy: Signal<bool>,
    /// `chatflowId=…&chatId=…` of the conversation that keeps the files.
    #[prop(optional, into)]
    place: String,
    /// Appearance of a public chat.
    #[prop(optional, into)]
    look: Signal<Value>,
) -> impl IntoView {
    let place = StoredValue::new(place);
    let html = Signal::derive(move || look.with(|l| l["renderHTML"] == true));
    let traced = move || look.with(|l| l["showAgentMessages"] != false);
    let sources = move || {
        let named = !parsed(&meta.with(|m| m.get("sourceDocuments").cloned().unwrap_or_default()))
            .as_array()
            .is_none_or(Vec::is_empty);
        look.with(|l| look::text(&l["sourceDocsTitle"]))
            .filter(|_| named)
    };
    let detail = RwSignal::new(None::<(String, Value)>);
    let get = move |k: &str| meta.with(|m| m.get(k).cloned().unwrap_or(Value::Null));
    let thinking = Memo::new(move |_| get("thinking").as_str().unwrap_or("").to_string());
    let executed = Memo::new(move |_| get("executed"));
    let chips = move |k: &'static str, ic: &'static str| {
        parsed(&get(k))
            .as_array()
            .into_iter()
            .flatten()
            .filter(|v| !v.is_null())
            .enumerate()
            .map(|(i, v)| {
                let title = if k == "usedTools" { s(v, "tool") } else { v["metadata"]["source"].as_str().map(str::to_string).unwrap_or_else(|| format!("Source {}", i + 1)) };
                let (t, v) = (title.clone(), v.clone());
                let class = if v["error"].as_str().is_some_and(|e| !e.is_empty()) { "chip bad" } else { "chip" };
                view! { <button class=class style="border:0" on:click=move |_| detail.set(Some((t.clone(), v.clone())))>{icon(ic)}{title}</button> }
            })
            .collect_view()
    };
    view! {
        {move || (!thinking.with(String::is_empty)).then(|| view! { <details class="acc small" style="margin-bottom:8px"><summary>"Thinking"</summary><div class="pre muted">{move || thinking.get()}</div></details> })}
        {move || Some(executed.get()).filter(|e| traced() && e.as_array().is_some_and(|a| !a.is_empty())).map(|e| view! { <details class="acc small" style="margin-bottom:8px"><summary>"Process Flow"</summary><div><Trace data=e place=place.get_value()/></div></details> })}
        <div class="row wrap">{move || chips("usedTools", "tool")}</div>
        <Markdown text=text html=html/>
        {move || (busy.get() && text.with(String::is_empty)).then(|| view! { <span class="spin sm" role="status" aria-label="Running"></span> })}
        {move || get("error").as_str().filter(|e| !e.is_empty()).map(|e| view! { <div class="alert bad pre">{e.to_string()}</div> })}
        {move || { let a = parsed(&get("artifacts")); let a = a.as_array().cloned().unwrap_or_default(); a.into_iter().map(|a| artifact(&a, &place.get_value())).collect_view() }}
        {move || sources().map(|t| view! { <div class="small muted">{t}</div> })}
        <div class="row wrap">{move || chips("sourceDocuments", "note")}</div>
        <div class="row wrap">{move || { let a = parsed(&get("fileAnnotations")); let a = a.as_array().cloned().unwrap_or_default(); a.into_iter().map(|f| file_chip(&s(&f, "fileName"), &place.get_value(), true)).collect_view() }}</div>
        {move || detail.get().map(|(t, v)| view! { <Dialog title=t size="lg" on_close=move |()| detail.set(None)><pre class="json">{serde_json::to_string_pretty(&v).unwrap_or_default()}</pre></Dialog> })}
    }
}

/// Types announced by `GET /chatflows-uploads/:id`, for the `accept` attribute of a field.
pub fn accepted_types(caps: &Value, list: &str) -> String {
    let types = |l: &Value| {
        let all = l["fileTypes"].as_array().into_iter().flatten();
        all.filter_map(Value::as_str)
            .map(str::to_string)
            .collect::<Vec<_>>()
    };
    let lists = caps[list].as_array().into_iter().flatten();
    lists.flat_map(types).collect::<Vec<_>>().join(",")
}

/// Whether the models read this type as an image.
pub fn is_image(mime: &str) -> bool {
    matches!(
        mime,
        "image/png" | "image/jpeg" | "image/gif" | "image/webp"
    )
}

/// Reason why a workflow refuses a file. The server checks the content again.
pub fn refusal(caps: &Value, name: &str, mime: &str, size: f64) -> Option<String> {
    let (allowed, list) = if is_image(mime) {
        ("isImageUploadAllowed", "imgUploadSizeAndTypes")
    } else {
        ("isFullFileUploadAllowed", "fileUploadSizeAndTypes")
    };
    let end = name.to_lowercase();
    let listed = caps[list][0]["fileTypes"].as_array().is_some_and(|l| {
        let mut l = l.iter().filter_map(Value::as_str);
        l.any(|t| t == mime || end.ends_with(t))
    });
    if caps[allowed] != true || !listed {
        return Some(format!("File type not supported by this workflow: {name}"));
    }
    let max = caps[list][0]["maxUploadSize"].as_f64().unwrap_or(10.0);
    (size > max * 1024.0 * 1024.0)
        .then(|| format!("{name} exceeds the maximum size of {max:.0} MB"))
}

/// Picture of a message; it opens at its real size when it has an address.
pub fn picture(src: String, name: String) -> AnyView {
    let img = view! { <img src=src.clone() alt=name.clone() title=name/> };
    if src.starts_with("data:") {
        // Browsers refuse to open such an address in a tab.
        return view! { <span class="pic">{img}</span> }.into_any();
    }
    view! { <a class="pic" target="_blank" rel="external noopener" href=src>{img}</a> }.into_any()
}

/// File chosen for the next message, with the button that removes it.
pub fn pending_file(
    name: String,
    image: Option<String>,
    on_remove: impl Fn() + 'static,
) -> AnyView {
    let mark = match image {
        Some(src) => view! { <img src=src alt=""/> }.into_any(),
        None => icon("clip").into_any(),
    };
    view! { <span class="chip">{mark}{name}<button class="ib sm" aria-label="Remove file" on:click=move |_| on_remove()>{icon("x")}</button></span> }.into_any()
}

/// File of a question (`fileUploads`).
fn sent_file(f: &Value, place: &str) -> AnyView {
    let (name, image) = (s(f, "name"), is_image(&s(f, "mime")));
    let kept = f["type"]
        .as_str()
        .is_some_and(|t| t.starts_with("stored-file"));
    match f["data"].as_str() {
        // Address given by a caller of the API, or content that is being sent.
        Some(d) if f["type"] == "url" || image => picture(d.to_string(), name),
        _ if kept && image => picture(file_url(&name, place, false), name),
        _ => file_chip(&name, if kept { place } else { "" }, false),
    }
}

/// Address of a file kept with a conversation.
fn file_url(name: &str, place: &str, download: bool) -> String {
    api::address(&format!(
        "/api/v1/get-upload-file?{place}&fileName={}{}",
        api::enc(name),
        if download { "&download=true" } else { "" }
    ))
}

/// File of a message: a link when the server keeps it.
fn file_chip(name: &str, place: &str, download: bool) -> AnyView {
    if place.is_empty() {
        return view! { <span class="chip">{icon("clip")}{name.to_string()}</span> }.into_any();
    }
    view! { <a class="chip" target="_blank" rel="external noopener" href=file_url(name, place, download)>{icon(if download { "download" } else { "clip" })}{name.to_string()}</a> }.into_any()
}

/// Picture, page or text made by a node.
fn artifact(a: &Value, place: &str) -> AnyView {
    let data = s(a, "data");
    match a["type"].as_str().unwrap_or("") {
        "png" | "jpeg" | "jpg" | "webp" | "gif" => {
            let src = match data.rsplit_once("FILE-STORAGE::") {
                Some((_, name)) => file_url(name, place, false),
                None => data,
            };
            view! { <img src=src alt="Artifact" style="max-width:100%;border-radius:9px;margin-top:8px"/> }.into_any()
        }
        "markdown" => view! { <div class="arr" style="margin-top:8px"><Markdown text=data/></div> }.into_any(),
        // No script, no form, no access to the page that contains it.
        "html" => view! { <iframe sandbox="" srcdoc=data title="Artifact" style="width:100%;height:360px;border:1px solid var(--line);border-radius:9px;background:#fff;margin-top:8px"></iframe> }.into_any(),
        _ => view! { <pre class="json" style="margin-top:8px">{data}</pre> }.into_any(),
    }
}

/// Contact details asked before the first question.
#[component]
fn LeadForm(config: Value, #[prop(into)] on_submit: Callback<Map<String, Value>>) -> impl IntoView {
    let fields: Vec<(&'static str, &'static str, &'static str, RwSignal<String>)> = [
        ("name", "Name", "text"),
        ("email", "Email Address", "email"),
        ("phone", "Phone", "tel"),
    ]
    .into_iter()
    .filter(|(k, ..)| config[*k] == true)
    .map(|(k, l, t)| (k, l, t, RwSignal::new(String::new())))
    .collect();
    let values = fields.clone();
    let submit = move |e: leptos::ev::SubmitEvent| {
        e.prevent_default();
        on_submit.run(
            values
                .iter()
                .map(|(k, _, _, v)| (k.to_string(), json!(v.get_untracked().trim())))
                .collect(),
        );
    };
    let title = Some(s(&config, "title"))
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| "Let us know where we can reach you:".into());
    view! {
        <form class="arr" on:submit=submit>
            <p class="pre">{title}</p>
            {fields.into_iter().map(|(_, label, kind, v)| view! { <Field label=label required=true><input class="input" type=kind required prop:value=move || v.get() on:input=move |e| v.set(event_target_value(&e))/></Field> }).collect_view()}
            <button class="btn primary" type="submit">"Save"</button>
        </form>
    }
}

/// Executed nodes, with the details of the selected one.
#[component]
pub fn Trace(
    data: Value,
    /// `chatflowId=…&chatId=…` of the conversation that keeps the files.
    #[prop(optional, into)]
    place: String,
) -> impl IntoView {
    let place = StoredValue::new(place);
    let rows = StoredValue::new(parsed(&data).as_array().cloned().unwrap_or_default());
    let open = RwSignal::new(None::<usize>);
    view! {
        <div class="tree2">
            {rows.get_value().into_iter().enumerate().map(|(i, r)| {
                let name = s(&r["data"], "name");
                let inner = r["data"]["parentNodeId"].is_string() || r["data"]["iterationIndex"].is_number();
                view! {
                    <button class="tn" class:on=move || open.get() == Some(i) style=if inner { "padding-left:34px" } else { "" } on:click=move |_| open.set(Some(i))>
                        {node_badge(&name, true)}<span class="grow ellipsis">{s(&r, "nodeLabel")}{r["data"]["iterationIndex"].as_u64().map(|n| format!(" #{}", n + 1))}</span>{status_chip(&s(&r, "status"))}
                    </button>
                }
            }).collect_view()}
        </div>
        {move || open.get().and_then(|i| rows.with_value(|r| r.get(i).cloned())).map(|r| view! { <Dialog title=s(&r, "nodeLabel") size="lg" on_close=move |()| open.set(None)><NodeTrace row=r place=place.get_value()/></Dialog> })}
    }
}

fn pretty(v: &Value) -> String {
    v.as_str()
        .map(str::to_string)
        .unwrap_or_else(|| serde_json::to_string_pretty(v).unwrap_or_default())
}

/// Input, output, tools, state and error of one executed node.
#[component]
pub fn NodeTrace(row: Value, #[prop(optional, into)] place: String) -> impl IntoView {
    let d = row["data"].clone();
    let raw = RwSignal::new(false);
    let o = d["output"].clone();
    let number = |v: &Value| {
        v.as_f64().map(|n| {
            if n.fract() == 0.0 {
                format!("{n:.0}")
            } else {
                format!("{n}")
            }
        })
    };
    let mut facts: Vec<(&str, String)> = vec![];
    if let Some(ms) = o["timeMetadata"]["delta"].as_f64() {
        facts.push(("Duration", format!("{:.2} s", ms / 1000.0)));
    }
    for (label, k) in [
        ("Input tokens", "input_tokens"),
        ("Output tokens", "output_tokens"),
        ("Total tokens", "total_tokens"),
    ] {
        if let Some(n) = number(&o["usageMetadata"][k]) {
            facts.push((label, n));
        }
    }
    if let Some(n) = number(&o["http"]["status"]).or_else(|| number(&o["statusCode"])) {
        facts.push(("HTTP status", n));
    }
    let content = o["content"]
        .as_str()
        .or(o["text"].as_str())
        .map(str::to_string);
    let messages = d["input"]["messages"].as_array().cloned();
    let error = d["error"].as_str().map(str::to_string);
    let json_block = |title: &'static str, v: &Value| {
        (!v.is_null() && v != &json!({}) && v != &json!([]) && v != "")
            .then(|| view! { <h3>{title}</h3><pre class="json">{pretty(v)}</pre> })
    };
    let tools = json_block("Used tools", &o["usedTools"]);
    let state = json_block("State", &d["state"]);
    let artifacts: Vec<AnyView> = o["artifacts"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|a| artifact(a, &place))
        .collect();
    let input = match messages {
        Some(m) => m
            .into_iter()
            .map(|m| view! { <div class="arr" style="gap:6px"><span class="chip" style="align-self:start">{s(&m, "role")}</span><div class="pre">{pretty(&m["content"])}</div>{m["images"].as_array().map(|l| l.iter().map(|i| view! { <span class="chip" style="align-self:start">{icon("image")}{pretty(i)}</span> }).collect_view())}</div> })
            .collect_view()
            .into_any(),
        None => view! { <pre class="json">{pretty(if d["input"]["question"].is_string() && d["input"].as_object().is_some_and(|o| o.len() == 1) { &d["input"]["question"] } else { &d["input"] })}</pre> }.into_any(),
    };
    let output = match content {
        Some(c) => view! { <div class="arr"><Markdown text=c/></div> }.into_any(),
        None => view! { <pre class="json">{pretty(&o)}</pre> }.into_any(),
    };
    let whole = StoredValue::new(serde_json::to_string_pretty(&row).unwrap_or_default());
    view! {
        <div class="row between"><div class="row wrap">{status_chip(&s(&row, "status"))}{facts.into_iter().map(|(k, v)| view! { <span class="chip">{format!("{k}: {v}")}</span> }).collect_view()}</div>
            <button class="btn outline sm" on:click=move |_| raw.update(|r| *r = !*r)>{move || if raw.get() { "Rendered" } else { "Raw" }}</button></div>
        <Show when=move || raw.get()><pre class="json" style="max-height:none">{move || whole.get_value()}</pre></Show>
        <div class="col" hidden=move || raw.get()>
            {error.map(|e| view! { <div class="alert bad pre">{e}</div> })}
            <h3>"Input"</h3>{input}
            <h3>"Output"</h3>{output}
            {(!artifacts.is_empty()).then(|| view! { <h3>"Artifacts"</h3>{artifacts} })}
            {tools}{state}
        </div>
    }
}

/// Form of the start node.
#[component]
pub fn StartForm(
    title: String,
    description: String,
    fields: Vec<Value>,
    #[prop(into)] on_submit: Callback<Map<String, Value>>,
) -> impl IntoView {
    let values = RwSignal::new(Map::<String, Value>::new());
    let set = move |k: &str, v: Value| {
        values.update(|m| {
            m.insert(k.to_string(), v);
        })
    };
    for f in &fields {
        if f["type"] == "boolean" {
            values.update_untracked(|m| {
                m.insert(s(f, "name"), json!(false));
            });
        }
    }
    view! {
        <form class="arr" on:submit=move |e| { e.prevent_default(); on_submit.run(values.get_untracked()); }>
            {(!title.is_empty()).then(|| view! { <h3>{title}</h3> })}{(!description.is_empty()).then(|| view! { <p class="muted">{description}</p> })}
            {fields.into_iter().map(|f| {
                let (k, label) = (StoredValue::new(s(&f, "name")), s(&f, "label"));
                let label = if label.is_empty() { k.get_value() } else { label };
                let text = Signal::derive(move || values.with(|m| k.with_value(|k| m.get(k).map(|v| v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string())).unwrap_or_default())));
                match f["type"].as_str().unwrap_or("string") {
                    "boolean" => view! { <div class="row between"><span class="lbl">{label.clone()}</span><Switch checked=Signal::derive(move || values.with(|m| k.with_value(|k| m.get(k) == Some(&json!(true))))) label=label on_change=move |b| k.with_value(|k| set(k, json!(b)))/></div> }.into_any(),
                    "options" => {
                        let mut o = vec![Opt::new("", "Choose an option")];
                        o.extend(f["addOptions"].as_array().into_iter().flatten().map(|x| s(x, "option")).map(|x| Opt::new(x.clone(), x)));
                        let o = StoredValue::new(o);
                        view! { <Field label=label.clone()><Select value=text options=Signal::derive(move || o.get_value()) label=label on_change=move |v| k.with_value(|k| set(k, json!(v)))/></Field> }.into_any()
                    }
                    "number" => view! { <Field label=label><input class="input" type="number" step="any" required prop:value=move || text.get() on:change={move |e| if let Ok(n) = event_target_value(&e).parse::<f64>() { k.with_value(|k| set(k, json!(n))) }}/></Field> }.into_any(),
                    _ => view! { <Field label=label><input class="input" required prop:value=move || text.get() on:input=move |e| k.with_value(|k| set(k, json!(event_target_value(&e))))/></Field> }.into_any(),
                }
            }).collect_view()}
            <button class="btn primary" type="submit">"Submit"</button>
        </form>
    }
}

/// Buttons of a step that waits for a person.
#[component]
pub fn Approval(action: Value, #[prop(into)] on_answer: Callback<Value>) -> impl IntoView {
    let feedback = RwSignal::new(None::<String>);
    let node = StoredValue::new(s(&action["data"], "nodeId"));
    let wants_feedback = action["data"]["input"]["humanInputEnableFeedback"] == true;
    let send = move |kind: &str| {
        on_answer.run(json!({"type": kind, "startNodeId": node.get_value(), "feedback": feedback.get_untracked().unwrap_or_default()}))
    };
    let pending = StoredValue::new("proceed");
    let press = move |kind: &'static str| {
        if wants_feedback && feedback.with_untracked(Option::is_none) {
            pending.set_value(kind);
            feedback.set(Some(String::new()));
        } else {
            send(kind);
        }
    };
    let label = |k: &str, d: &str| action["mapping"][k].as_str().unwrap_or(d).to_string();
    let (yes, no) = (label("approve", "Proceed"), label("reject", "Reject"));
    view! {
        <div class="col" style="margin-top:10px">
            <Show when=move || feedback.with(Option::is_some)><textarea class="input" placeholder="Feedback" aria-label="Feedback" on:input=move |e| feedback.set(Some(event_target_value(&e)))></textarea><div><button class="btn primary sm" on:click=move |_| send(pending.get_value())>"Submit"</button></div></Show>
            <div class="row" hidden=move || feedback.with(Option::is_some)><button class="btn outline sm" on:click=move |_| press("proceed")>{icon("check")}{yes}</button><button class="btn outline sm err" on:click=move |_| press("reject")>{icon("x")}{no}</button></div>
        </div>
    }
}

/// Message field: Enter sends, Shift+Enter adds a line.
#[component]
pub fn AskBar(
    text: RwSignal<String>,
    #[prop(into)] busy: Signal<bool>,
    #[prop(into)] on_send: Callback<()>,
    #[prop(into)] on_stop: Callback<()>,
    #[prop(optional, into)] disabled: Signal<bool>,
    /// Receives the files that are pasted, a screenshot for instance.
    #[prop(optional, into)]
    on_files: Option<Callback<Vec<web_sys::File>>>,
    /// Appearance of a public chat.
    #[prop(optional, into)]
    look: Signal<Value>,
    /// The field takes the focus when this becomes true.
    #[prop(optional, into)]
    focus: Signal<bool>,
    #[prop(optional)] children: Option<Children>,
) -> impl IntoView {
    let hint = move || {
        look.with(|l| look::text(&l["textInput"]["placeholder"]))
            .unwrap_or_else(|| "Type your question…".into())
    };
    let too_long = Memo::new(move |_| {
        let max = look.with(|l| look::pixels(&l["textInput"]["maxChars"]))? as usize;
        (text.with(|t| t.chars().count()) > max).then(|| {
            look.with(|l| look::text(&l["textInput"]["maxCharsWarningMessage"])).unwrap_or_else(|| {
                format!("You exceeded the characters limit. Please input less than {max} characters.")
            })
        })
    });
    let blocked = move || disabled.get() || too_long.with(Option::is_some);
    let paste = move |e: web_sys::ClipboardEvent| {
        let files = dom::transferred_files(e.clipboard_data());
        if let Some(c) = on_files.filter(|_| !files.is_empty()) {
            e.prevent_default();
            c.run(files);
        }
    };
    let area = NodeRef::<leptos::html::Textarea>::new();
    Effect::new(move |_| {
        let now = text.get();
        if let Some(a) = area.get() {
            // The height is that of the new text: it may not be in the page yet.
            if a.value() != now {
                a.set_value(&now);
            }
            grow(&a);
        }
    });
    Effect::new(move |_| {
        if focus.get() && !disabled.get() {
            dom::timeout(60, move || {
                if let Some(Some(a)) = area.try_get_untracked() {
                    let _ = a.focus();
                }
            });
        }
    });
    view! {
        {move || too_long.get().map(|m| view! { <div class="alert small" role="alert" style="margin:0 16px">{m}</div> })}
        <div class="ask">
            {children.map(|c| c())}
            <textarea class="input" rows="1" node_ref=area placeholder=hint aria-label="Message" disabled=move || disabled.get() prop:value=move || text.get() on:input=move |e| text.set(event_target_value(&e)) on:paste=paste
                on:keydown=move |e| if e.key() == "Enter" && !e.shift_key() && !e.is_composing() { e.prevent_default(); if !busy.get_untracked() && too_long.with_untracked(Option::is_none) { on_send.run(()); } }></textarea>
            {move || if busy.get() {
                view! { <button class="ib tone" style="color:var(--error)" title="Stop" aria-label="Stop" on:click=move |_| on_stop.run(())>{icon("stop")}</button> }.into_any()
            } else {
                view! { <button class="ib tone blue send" title="Send" aria-label="Send" disabled=blocked on:click=move |_| on_send.run(())>{icon("send")}</button> }.into_any()
            }}
        </div>
    }
}

// ------------------------------------------------------------------ conversation

/// What the page that shows a public chat decides.
#[derive(Clone, Default)]
pub struct Setup {
    /// `theme.chatWindow`, on top of what is saved with the agentflow.
    pub look: Value,
    /// `chatflowConfig`, sent as `overrideConfig`.
    pub config: Value,
    /// `observersConfig`: functions of the page.
    pub observers: JsValue,
    /// The page belongs to another site.
    pub embedded: bool,
    /// The chat can be seen: its field may take the focus.
    pub shown: Signal<bool>,
    pub on_close: Option<Callback<()>>,
}

/// Messages of a public chat kept by the browser.
const REMEMBERED: usize = 60;

/// Message as the browser keeps it, without the content of its files.
fn record(user: bool, text: &str, at: f64, meta: &Map<String, Value>) -> Option<Value> {
    let mut details = Map::new();
    for k in [
        "usedTools",
        "sourceDocuments",
        "action",
        "chatMessageId",
        "followUpPrompts",
        "error",
        "files",
    ] {
        if let Some(v) = meta.get(k).filter(|v| !v.is_null()) {
            details.insert(k.into(), v.clone());
        }
    }
    for f in details
        .get_mut("files")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
    {
        if let Some(f) = f
            .as_object_mut()
            .filter(|f| f.get("type") != Some(&json!("url")))
        {
            f.remove("data");
        }
    }
    let empty = text.is_empty() && details.is_empty();
    let role = if user { "userMessage" } else { "apiMessage" };
    (!empty).then(|| json!({"role": role, "content": text, "at": at, "details": details}))
}

/// Conversation kept by the browser: `{chatId, chatHistory}`, or its identifier alone.
fn remembered(t: &str) -> Option<(String, Vec<Value>)> {
    let v: Value = serde_json::from_str(t).unwrap_or_default();
    let id = v["chatId"].as_str().unwrap_or(t).to_string();
    let history = v["chatHistory"].as_array().cloned().unwrap_or_default();
    vibeflow_core::is_uuid(&id).then_some((id, history))
}

/// Plays the sound chosen by the page, or a short one.
fn ring(place: Option<String>, leaving: bool) {
    thread_local!(static SOUNDS: std::cell::RefCell<[Option<String>; 2]> = const { std::cell::RefCell::new([None, None]) });
    let url = place.or_else(|| {
        SOUNDS.with(|s| {
            let kept = &mut s.borrow_mut()[usize::from(leaving)];
            if kept.is_none() {
                *kept = dom::blob_url(&look::chime(leaving), "audio/wav");
            }
            kept.clone()
        })
    });
    if let Some(a) = url.and_then(|u| web_sys::HtmlAudioElement::new_with_src(&u).ok())
        && let Ok(p) = a.play()
    {
        // The browser refuses a sound before the first click: this is not an error.
        api::spawn(async move {
            let _ = wasm_bindgen_futures::JsFuture::from(p).await;
        });
    }
}

#[component]
pub fn FlowChat(
    flow_id: String,
    public: bool,
    #[prop(optional, into)] on_status: Option<Callback<(String, String, String)>>,
    #[prop(optional)] setup: Setup,
) -> impl IntoView {
    let t = toasts();
    let Setup {
        look: given,
        config: override_config,
        observers,
        embedded,
        shown,
        on_close,
    } = setup;
    let id = StoredValue::new(flow_id.clone());
    let store = StoredValue::new(format!(
        "{flow_id}_{}",
        if public { "EXTERNAL" } else { "INTERNAL" }
    ));
    let (known, history) = store
        .with_value(|k| dom::store_get(k))
        .and_then(|t| remembered(&t))
        .unwrap_or_else(|| (vibeflow_core::new_id(), vec![]));
    let chat = RwSignal::new(known);
    let messages = RwSignal::new(Vec::<Msg>::new());
    // The server keeps the conversations of the editor; those of the visitors are kept by their browser.
    let remember = move || {
        let mut v = json!(chat.get_untracked());
        if public {
            // The first message is the greeting.
            let l: Vec<Value> = messages.with_untracked(|l| {
                let l = l.iter().skip(1).filter_map(|m| {
                    m.text
                        .with_untracked(|t| m.meta.with_untracked(|x| record(m.user, t, m.at, x)))
                });
                l.collect()
            });
            let from = l.len().saturating_sub(REMEMBERED);
            v = json!({"chatId": v, "chatHistory": &l[from..]});
        }
        let text = v
            .as_str()
            .map(str::to_string)
            .unwrap_or_else(|| v.to_string());
        store.with_value(|k| dom::store_set(k, &text));
    };
    if !public {
        remember();
    }
    let keep = Keep::here();
    let msg = move |user: bool, text: &str, meta: Map<String, Value>| {
        keep.with(|| Msg::new(user, text, meta, js_sys::Date::now()))
    };
    let (text, busy) = (RwSignal::new(String::new()), RwSignal::new(false));
    let files = RwSignal::new(Vec::<Value>::new());
    let flow = RwSignal::new(None::<Result<Value, String>>);
    let caps = RwSignal::new(Value::Null);
    api::spawn(async move {
        if !embedded
            && let Ok(v) = api::get(&format!("/chatflows-uploads/{}", id.get_value())).await
        {
            caps.try_set(v);
        }
    });
    let abort = StoredValue::new_local(None::<Abort>);
    let override_config = StoredValue::new(override_config);
    let voice = Voice::new();
    let speaks = move || caps.with(|c| c["isTTSEnabled"] == true);
    let list = NodeRef::<leptos::html::Div>::new();
    let bottom = move || {
        dom::timeout(30, move || {
            if let Some(Some(l)) = list.try_get_untracked() {
                l.set_scroll_top(l.scroll_height());
            }
        });
    };
    let config = Memo::new(move |_| {
        flow.with(|f| {
            f.as_ref()
                .and_then(|f| f.as_ref().ok())
                .map(|f| {
                    let mut c = parsed(&f["chatbotConfig"]);
                    look::merge(&mut c, &given);
                    c
                })
                .unwrap_or_default()
        })
    });
    // The chat of the editor keeps the look of the editor.
    let look = Memo::new(move |_| if public { config.get() } else { Value::Null });
    // The contact form is answered once per browser and per flow.
    let lead_key = StoredValue::new(format!("{flow_id}_LEAD"));
    let lead = RwSignal::new(
        lead_key
            .with_value(|k| dom::store_get(k))
            .and_then(|t| serde_json::from_str::<Value>(&t).ok()),
    );
    let lead_form = Memo::new(move |_| {
        Some(config.get()["leads"].clone())
            .filter(|l| l["status"] == true && lead.with(Option::is_none))
    });
    let place = move || {
        format!(
            "chatflowId={}&chatId={}",
            id.get_value(),
            chat.get_untracked()
        )
    };
    let greet = move || {
        let w = config.get_untracked()["welcomeMessage"]
            .as_str()
            .filter(|w| !w.is_empty())
            .unwrap_or("Hi there! How can I help?")
            .to_string();
        messages.set(vec![msg(false, &w, Map::new())]);
    };

    api::spawn(async move {
        let route = if embedded {
            "public-chatbotConfig"
        } else {
            "public-chatflows"
        };
        let r = api::get(&format!("/{route}/{}", id.get_value())).await;
        let r = r.map_err(|e| match e.status {
            401 => "This chatbot is not public".to_string(),
            _ => e.message,
        });
        // The widget receives the settings themselves.
        let r = r.map(|v| match embedded {
            true => json!({"flowData": v["flowData"], "apikeyid": if v["requiresApiKey"] == true { "?" } else { "" }, "chatbotConfig": v}),
            false => v,
        });
        let r = r.and_then(|v| match public && !s(&v, "apikeyid").is_empty() {
            true => Err("This chatbot requires an API key: it cannot be used from a page".into()),
            false => Ok(v),
        });
        if embedded && let Ok(v) = &r {
            caps.try_set(v["chatbotConfig"]["uploads"].clone());
        }
        let ready = r.is_ok();
        if flow.try_set(Some(r)).is_some() || !ready {
            return;
        }
        greet();
        if public {
            let fresh = config.with_untracked(|c| {
                c["generateNewSession"] == true || c["clearChatOnReload"] == true
            });
            if fresh {
                chat.set(vibeflow_core::new_id());
            } else {
                let old: Vec<Msg> = keep.with(|| {
                    let l = history.iter().map(|r| {
                        let meta = r["details"].as_object().cloned().unwrap_or_default();
                        let at = r["at"].as_f64().unwrap_or_default();
                        Msg::new(r["role"] == "userMessage", &s(r, "content"), meta, at)
                    });
                    l.collect()
                });
                messages.update(|l| l.extend(old));
            }
            remember();
            bottom();
        }
        if !public
            && let Ok(v) = api::get(&format!(
                "/internal-chatmessage/{}?chatId={}&order=ASC",
                id.get_value(),
                chat.get_untracked()
            ))
            .await
        {
            let old: Vec<Msg> = v
                .as_array()
                .into_iter()
                .flatten()
                .map(|r| {
                    let text = r["content"].as_str().unwrap_or("");
                    msg(r["role"] == "userMessage", text, stored(r))
                })
                .collect();
            messages.try_update(|l| l.extend(old));
            bottom();
        }
    });
    on_cleanup(move || {
        // Closing the panel does not stop the run: it only leaves the stream.
        if let Some(Some(a)) = abort.try_get_value() {
            a.0.abort();
        }
    });

    let run = move |shown: String, mut body: Value| {
        busy.set(true);
        if let Some(c) = on_status {
            c.run((String::new(), String::new(), String::new()));
        }
        let mut meta = Map::new();
        if let Some(u) = body["uploads"].as_array() {
            meta.insert(
                "files".into(),
                json!(
                    u.iter()
                        .map(|f| {
                            let image = is_image(&s(f, "mime"));
                            json!({"name": f["name"], "mime": f["mime"], "data": if image { f["data"].clone() } else { Value::Null }})
                        })
                        .collect::<Vec<_>>()
                ),
            );
        }
        let asked = msg(true, &shown, meta);
        messages.update(|l| {
            // A request that was answered no longer waits.
            l.iter().for_each(|m| {
                m.meta.update(|m| {
                    m.remove("action");
                })
            });
            l.push(asked);
        });
        let answer = msg(false, "", Map::new());
        messages.update(|l| l.push(answer));
        bottom();
        body["chatId"] = json!(chat.get_untracked());
        body["streaming"] = json!(true);
        if override_config.with_value(|c| c.as_object().is_some_and(|c| !c.is_empty())) {
            body["overrideConfig"] = override_config.get_value();
        }
        let sound = move |on: &str, place: &str, leaving: bool| {
            let i = look.with_untracked(|l| l["textInput"].clone());
            if i[on] == true {
                ring(look::address(&i[place]), leaving);
            }
        };
        sound("sendMessageSound", "sendSoundLocation", true);
        remember();
        // Text of an error for the visitors, except the reasons that the owner already wrote.
        let excuse = move |e: String| {
            look.with_untracked(|l| look::text(&l["errorMessage"]))
                .unwrap_or(e)
        };
        if let Some(e) = lead.with_untracked(|l| l.as_ref().map(|l| s(l, "email"))) {
            body["leadEmail"] = json!(e);
        }
        let path = format!(
            "/{}/{}",
            if public {
                "prediction"
            } else {
                "internal-prediction"
            },
            id.get_value()
        );
        let Some(a) = Abort::new() else { return };
        abort.set_value(Some(a.clone()));
        api::spawn(async move {
            let r = api::stream(
                "POST",
                &path,
                Body::Json(body.to_string()),
                &a.0,
                |event, data| {
                    if messages.is_disposed() {
                        return;
                    }
                    match event {
                        "nextAgentFlow" => {
                            if let Some(c) = on_status {
                                c.run((s(data, "nodeId"), s(data, "status"), String::new()));
                            }
                        }
                        "agentFlowExecutedData" => {
                            for n in data.as_array().into_iter().flatten() {
                                if let (Some(c), Some(e)) = (on_status, n["data"]["error"].as_str())
                                {
                                    c.run((s(n, "nodeId"), "ERROR".into(), e.into()));
                                }
                            }
                            Msg::apply(answer.meta, answer.text, event, data);
                        }
                        "tts_start" | "tts_data" | "tts_end" | "tts_abort" | "tts_error" => {
                            voice.on_event(event, data);
                        }
                        "json" => {
                            let done = &data["agentFlowExecutedData"];
                            for n in done.as_array().into_iter().flatten() {
                                if let Some(c) = on_status {
                                    let e = n["data"]["error"].as_str().unwrap_or("");
                                    c.run((s(n, "nodeId"), s(n, "status"), e.into()));
                                }
                            }
                            answer.put("executed", done.clone());
                            answer.text.set(
                                data["text"]
                                    .as_str()
                                    .map(str::to_string)
                                    .unwrap_or_else(|| pretty(data)),
                            );
                            for k in [
                                "usedTools",
                                "sourceDocuments",
                                "artifacts",
                                "fileAnnotations",
                                "action",
                                "chatMessageId",
                            ] {
                                answer.put(k, data[k].clone());
                            }
                            answer.put("followUpPrompts", parsed(&data["followUpPrompts"]));
                            heard(asked, data);
                            if data["fileUploads"].is_array() {
                                asked.put("files", data["fileUploads"].clone());
                            }
                        }
                        _ => {
                            // Names that the files received on the server.
                            if event == "metadata" && data["fileUploads"].is_array() {
                                asked.put("files", data["fileUploads"].clone());
                            }
                            if event == "metadata" {
                                heard(asked, data);
                            }
                            Msg::apply(answer.meta, answer.text, event, data);
                            if event == "error" {
                                answer.put("error", json!(excuse(pretty(data))));
                            }
                        }
                    }
                    if list.get_untracked().is_some_and(|l| {
                        l.scroll_height() - l.scroll_top() - l.client_height() < 80
                    }) {
                        bottom();
                    }
                },
            )
            .await;
            if messages.is_disposed() {
                return;
            }
            if let Err(e) = r
                && e.status != 499
            {
                let known = matches!(e.status, 403 | 429);
                answer.put(
                    "error",
                    json!(if known { e.message } else { excuse(e.message) }),
                );
            } else {
                sound("receiveMessageSound", "receiveSoundLocation", false);
            }
            busy.set(false);
            remember();
            abort.set_value(None);
            bottom();
        });
    };
    let send = Callback::new(move |()| {
        let q = text.get_untracked();
        let up = files.get_untracked();
        if busy.get_untracked() || (q.trim().is_empty() && up.is_empty()) {
            return;
        }
        text.set(String::new());
        files.set(vec![]);
        let mut b = json!({"question": q});
        if !up.is_empty() {
            b["uploads"] = json!(up);
        }
        run(q, b);
    });
    // A recording is sent at once with the files waiting; the server turns it into the question.
    let recorded = Callback::new(move |(blob, mime): (web_sys::Blob, String)| {
        api::spawn(async move {
            let Some(data) = dom::file_data_url(&blob).await else {
                return t.error("The recording could not be read");
            };
            if busy.get_untracked() {
                return;
            }
            let mut up = files.get_untracked();
            files.set(vec![]);
            let name = file_name(&mime, js_sys::Date::now() as u64);
            up.push(json!({"data": data, "type": "audio", "name": name, "mime": mime}));
            run(String::new(), json!({"question": "", "uploads": up}));
        });
    });
    let stop = move |()| {
        let path = format!(
            "/chatmessage/abort/{}/{}",
            id.get_value(),
            chat.get_untracked()
        );
        api::spawn(async move {
            if let Err(e) = api::put(&path, json!({})).await {
                t.error(e);
            }
        });
    };
    let restart = move || {
        voice.stop();
        chat.set(vibeflow_core::new_id());
        if let Some(c) = on_status {
            c.run((String::new(), String::new(), String::new()));
        }
        greet();
        remember();
    };
    let clear = move |_| {
        if public {
            return restart();
        }
        confirm().ask(
            "Clear Chat History",
            "Are you sure you want to clear all chat history?",
            "Clear",
            move || {
                let path = format!(
                    "/chatmessage/{}?chatId={}&chatType=INTERNAL",
                    id.get_value(),
                    chat.get_untracked()
                );
                api::spawn(async move {
                    match api::delete(&path).await {
                        Ok(_) => restart(),
                        Err(e) => t.error(e),
                    }
                });
            },
        );
    };
    let attach = move |chosen: Vec<web_sys::File>| {
        for f in chosen {
            if let Some(e) = caps.with_untracked(|c| refusal(c, &f.name(), &f.type_(), f.size())) {
                t.error(e);
                continue;
            }
            let kind = if is_image(&f.type_()) {
                "file"
            } else {
                "file:full"
            };
            api::spawn(async move {
                if let Some(d) = dom::file_data_url(&f).await {
                    files.update(|l| {
                        l.push(
                            json!({"name": f.name(), "mime": f.type_(), "type": kind, "data": d}),
                        )
                    });
                }
            });
        }
    };
    let input = NodeRef::<leptos::html::Input>::new();
    let images = NodeRef::<leptos::html::Input>::new();
    let form = Memo::new(move |_| {
        let f = flow.with(|f| {
            f.as_ref()
                .and_then(|f| f.as_ref().ok())
                .and_then(|f| FlowData::parse(&s(f, "flowData")).ok())
        })?;
        let st = f.start_node()?;
        (st.input_str("startInputType") == "formInput").then(|| {
            (
                st.input_str("formTitle"),
                st.input_str("formDescription"),
                st.data
                    .inputs
                    .get("formInputTypes")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default(),
            )
        })
    });
    let asked = Memo::new(move |_| messages.with(|l| l.iter().any(|m| m.user)));
    let starters = move || match &config.get()["starterPrompts"] {
        p if !asked.get() && lead_form.with(Option::is_none) => starter_prompts(p),
        _ => vec![],
    };
    let rates = move || config.with(|c| c["chatFeedback"]["status"] == true);
    // Questions suggested after the last answer, when the flow asks for them.
    let follow_ups = move || {
        if busy.get() || config.with(|c| c["followUpPrompts"]["status"] != true) {
            return vec![];
        }
        messages.with(|l| match l.last() {
            Some(m) if !m.user => m.meta.with(|x| follow_up_list(x.get("followUpPrompts"))),
            _ => vec![],
        })
    };
    let save_lead = move |v: Map<String, Value>| {
        let mut body = Value::Object(v.clone());
        body["chatflowid"] = json!(id.get_value());
        body["chatId"] = json!(chat.get_untracked());
        let done = config.with_untracked(|c| {
            Some(s(&c["leads"], "successMessage"))
                .filter(|m| !m.is_empty())
                .unwrap_or_else(|| "Thank you for submitting your contact information.".into())
        });
        api::spawn(async move {
            match api::post("/leads", body).await {
                Ok(_) => {
                    let v = Value::Object(v);
                    lead_key.with_value(|k| dom::store_set(k, &v.to_string()));
                    if lead.try_set(Some(v)).is_none() {
                        let thanks = msg(false, &done, Map::new());
                        messages.update(|l| l.push(thanks));
                        remember();
                        bottom();
                    }
                }
                Err(e) => t.error(e),
            }
        });
    };
    let submit_form = move |v: Map<String, Value>| {
        let shown = v
            .iter()
            .map(|(k, v)| format!("{k}: {}", pretty(v)))
            .collect::<Vec<_>>()
            .join("\n");
        run(shown, json!({"form": v}))
    };
    let bubble = move |m: Msg| {
        let last = move || messages.with(|l| l.last().is_some_and(|x| x.id == m.id));
        let date = move || {
            let on = |k: &str| look.with(|l| l["dateTimeToggle"][k] == true);
            let d = js_sys::Date::new(&m.at.into());
            let mut l = vec![];
            if on("date") {
                l.push(String::from(
                    d.to_locale_date_string("default", &JsValue::UNDEFINED),
                ));
            }
            if on("time") {
                l.push(String::from(d.to_locale_time_string("default")));
            }
            (!l.is_empty()).then(|| view! { <div class="small faded">{l.join(" ")}</div> })
        };
        if m.user {
            let face = move || {
                look.with(|l| {
                    (l["userMessage"]["showAvatar"] == true)
                        .then(|| look::address(&l["userMessage"]["avatarSrc"]))
                })
                .map(|a| match a {
                    Some(a) => {
                        view! { <img class="face" src=a alt="" width="28" height="28"/> }.into_any()
                    }
                    None => view! { <span class="face">{icon("user")}</span> }.into_any(),
                })
            };
            return view! { <div class="msg user"><div class="box"><div class="pre">{move || m.text.get()}</div>{move || m.meta.with(|x| x.get("files").and_then(Value::as_array).cloned()).map(|f| f.iter().map(|f| sent_file(f, &place())).collect_view())}{date}</div>{face}</div> }.into_any();
        }
        let face = move || {
            let l = look.with(|l| l["botMessage"].clone());
            (l["showAvatar"] != false).then(|| {
                let src =
                    look::address(&l["avatarSrc"]).unwrap_or_else(|| api::address("/logo.png"));
                view! { <img class="face" src=src alt="" width="28" height="28"/> }
            })
        };
        let waiting = Signal::derive(move || busy.get() && last());
        view! {
            <div class="msg" class:painted=move || look.with(|l| look::colour(&l["botMessage"]["backgroundColor"]).is_some())>{face}<div class="box">
                <Answer text=m.text meta=m.meta busy=waiting place=place() look=look/>
                {move || m.meta.with(|x| x.get("action").filter(|a| a["data"]["nodeId"].is_string()).cloned()).filter(|_| !busy.get()).map(|a| view! { <Approval action=a on_answer=move |h: Value| run(s(&h, "type"), json!({"question": "", "humanInput": h}))/> })}
                {move || (!waiting.get()).then(|| m.meta.with(|x| x.get("chatMessageId").and_then(Value::as_str).map(str::to_string))).flatten().map(|mid| { let said = mid.clone(); view! { <div class="foot">{speaks().then(|| speak_button(voice, mid.clone(), move || voice.toggle(id.get_value(), chat.get_untracked(), said.clone(), m.text.get_untracked())))}{copy_button(move || m.text.get_untracked(), "Copy")}{rates().then(|| view! { <Feedback flow=id.get_value() message=mid chat=chat.get_untracked() given=m.meta.with_untracked(|x| x.get("feedback").cloned().unwrap_or_default())/> })}</div> } })}
                {date}
            </div></div>
        }
        .into_any()
    };
    let title = move || {
        look.with(|l| look::text(&l["title"]))
            .or_else(|| {
                flow.with(|f| f.as_ref()?.as_ref().ok().map(|f| s(f, "name")))
                    .filter(|n| !n.is_empty())
            })
            .or_else(|| embedded.then(|| "Chat".to_string()))
            .unwrap_or_default()
    };
    let picture = move || {
        look.with(|l| look::address(&l["titleAvatarSrc"]))
            .map(|a| view! { <img src=a alt="" width="28" height="28"/> })
    };
    let bar = move || on_close.is_some() || look.with(|l| l["showTitle"] != false);
    let by = move || {
        let f = look.with(|l| l["footer"].clone());
        (public && f["showFooter"] != false).then(|| {
            let company = look::text(&f["company"]).unwrap_or_else(|| "VibeFlow".into());
            let company = match look::address(&f["companyLink"]) {
                Some(a) => view! { <a target="_blank" rel="noopener noreferrer" href=a>{company}</a> }.into_any(),
                None => view! { <b>{company}</b> }.into_any(),
            };
            view! { <div class="by">{look::text(&f["text"]).unwrap_or_else(|| "Powered by".into())}" "{company}</div> }
        })
    };
    let focus = Signal::derive(move || {
        shown.get()
            && match look.with(|l| l["textInput"]["autoFocus"].as_bool()) {
                Some(b) => b,
                // A keyboard that covers the page is not wanted on a phone.
                None => !dom::is_narrow(),
            }
    });
    if observers.is_object() {
        let observers = StoredValue::new_local(observers);
        let tell = move |name: &str, v: JsValue| {
            observers.with_value(|o| {
                if let Ok(f) = js_sys::Reflect::get(o, &name.into())
                    && let Some(f) = f.dyn_ref::<js_sys::Function>()
                {
                    let _ = f.call1(&JsValue::UNDEFINED, &v);
                }
            })
        };
        Effect::new(move |_| tell("observeUserInput", text.get().into()));
        Effect::new(move |_| tell("observeLoading", busy.get().into()));
        Effect::new(move |_| {
            let l: Vec<Value> = messages.with(|l| {
                let l = l.iter().map(|m| {
                    let x = m.meta.get();
                    json!({
                        "message": m.text.get(), "type": if m.user { "userMessage" } else { "apiMessage" },
                        "dateTime": String::from(js_sys::Date::new(&m.at.into()).to_iso_string()),
                        "messageId": x.get("chatMessageId"), "sourceDocuments": x.get("sourceDocuments"),
                    })
                });
                l.collect()
            });
            if let Ok(v) = js_sys::JSON::parse(&json!(l).to_string()) {
                tell("observeMessages", v);
            }
        });
    }
    view! {
        <div class="chat" class:look=public data-theme=move || look.with(look::theme) style=move || look.with(look::style) on:dragover=|e| e.prevent_default() on:drop=move |e| { e.prevent_default(); attach(dom::transferred_files(e.data_transfer())); }>
            <div class="row bar" hidden=move || !bar()>{picture}<b class="grow ellipsis">{move || look.with(|l| l["showTitle"] != false).then(title)}</b>
                <button class="ib" title="Clear chat" aria-label="Clear chat" disabled=move || busy.get() on:click=clear>{icon("trash")}</button>
                {on_close.map(|c| view! { <button class="ib" title="Close" aria-label="Close" on:click=move |_| c.run(())>{icon("x")}</button> })}</div>
            {move || flow.with(|f| match f { None => Some(loading().into_any()), Some(Err(e)) => Some(view! { <div class="alert bad" style="margin:12px">{e.clone()}</div> }.into_any()), _ => None })}
            <div class="msgs" node_ref=list>
                <For each=move || messages.get() key=|m| m.id children=bubble/>
                {move || lead_form.get().map(|c| view! { <LeadForm config=c on_submit=save_lead/> })}
                {move || form.get().filter(|_| !asked.get() && lead_form.with(Option::is_none)).map(|(title, description, fields)| view! { <StartForm title=title description=description fields=fields on_submit=submit_form/> })}
            </div>
            <div class="starters pad">{move || starters().into_iter().map(|p| { let q = p.clone(); view! { <button on:click=move |_| { text.set(q.clone()); send.run(()); }>{p}</button> } }).collect_view()}</div>
            <FollowUps list=Signal::derive(follow_ups) on_pick=Callback::new(move |q: String| { text.set(q); send.run(()); })/>
            <div class="row wrap pad">{move || files.get().into_iter().enumerate().map(|(i, f)| pending_file(s(&f, "name"), is_image(&s(&f, "mime")).then(|| s(&f, "data")), move || files.update(|l| { l.remove(i); }))).collect_view()}</div>
            <AskBar text=text busy=busy on_send=send on_stop=stop on_files=attach look=look focus=focus disabled=Signal::derive(move || flow.with(|f| !matches!(f, Some(Ok(_)))) || lead_form.with(Option::is_some) || (form.with(Option::is_some) && !asked.get()))>
                {move || caps.with(|c| c["isImageUploadAllowed"] == true).then(|| view! { <button class="ib tone" title="Attach images" aria-label="Attach images" on:click=move |_| if let Some(i) = images.get_untracked() { i.click() }>{icon("image")}</button><input type="file" multiple hidden accept=move || caps.with(|c| accepted_types(c, "imgUploadSizeAndTypes")) node_ref=images on:change=move |e| attach(dom::chosen_files(&e))/> })}
                {move || caps.with(|c| c["isFullFileUploadAllowed"] == true).then(|| view! { <button class="ib tone" title="Attach files" aria-label="Attach files" on:click=move |_| if let Some(i) = input.get_untracked() { i.click() }>{icon("clip")}</button><input type="file" multiple hidden accept=move || caps.with(|c| accepted_types(c, "fileUploadSizeAndTypes")) node_ref=input on:change=move |e| attach(dom::chosen_files(&e))/> })}
                {move || caps.with(|c| c["isSpeechToTextEnabled"] == true).then(|| view! { <Recorder unavailable=Signal::derive(|| None::<String>) busy=busy on_done=recorded/> })}
            </AskBar>
            {by}
        </div>
    }
}

/// The question that the server heard in a recording replaces the empty text of the message.
fn heard(asked: Msg, data: &Value) {
    if let Some(q) = data["question"].as_str().filter(|q| !q.trim().is_empty())
        && asked.text.with_untracked(String::is_empty)
    {
        asked.text.set(q.to_string());
    }
}

#[component]
fn Feedback(flow: String, message: String, chat: String, given: Value) -> impl IntoView {
    let t = toasts();
    let chosen = RwSignal::new(s(&given, "rating"));
    // Feedback that waits for a comment.
    let commented = RwSignal::new(None::<String>);
    let comment = RwSignal::new(s(&given, "content"));
    let data = StoredValue::new((flow, message, chat));
    let rate = move |r: &'static str| {
        let (f, m, c) = data.get_value();
        api::spawn(async move {
            match api::post(
                &format!("/feedback/{f}"),
                json!({"chatflowid": f, "chatId": c, "messageId": m, "rating": r}),
            )
            .await
            {
                Ok(v) => {
                    chosen.try_set(r.into());
                    commented.try_set(Some(s(&v, "id")));
                }
                Err(e) => t.error(e),
            }
        });
    };
    let submit = move |_| {
        let Some(f) = commented.get_untracked() else {
            return;
        };
        let body = json!({"content": comment.get_untracked()});
        api::spawn(async move {
            match api::put(&format!("/feedback/{f}"), body).await {
                Ok(_) => {
                    commented.try_set(None);
                    t.ok("Feedback sent");
                }
                Err(e) => t.error(e),
            }
        });
    };
    view! {
        {move || commented.with(Option::is_some).then(|| view! {
            <Dialog title="Provide additional feedback" size="sm" on_close=move |()| commented.set(None) footer=move || view! { <button class="btn text" on:click=move |_| commented.set(None)>"Cancel"</button><button class="btn primary" on:click=submit>"Submit Feedback"</button> }>
                <textarea class="input" rows="4" aria-label="Feedback" placeholder="What do you think of this answer?" prop:value=move || comment.get() on:input=move |e| comment.set(event_target_value(&e))></textarea>
            </Dialog>
        })}
        <button class="ib sm" class:on=move || chosen.get() == "THUMBS_UP" title="Good answer" aria-label="Good answer" on:click=move |_| rate("THUMBS_UP")>{icon("thumbup")}</button>
        <button class="ib sm" class:on=move || chosen.get() == "THUMBS_DOWN" title="Bad answer" aria-label="Bad answer" on:click=move |_| rate("THUMBS_DOWN")>{icon("thumbdown")}</button>
    }
}

/// `/chatbot/:id`: shared chatbot, full page.
#[component]
pub fn PublicChat() -> impl IntoView {
    let id = use_params_map()
        .with_untracked(|p| p.get("id"))
        .unwrap_or_default();
    let setup = Setup {
        shown: Signal::stored(true),
        ..Default::default()
    };
    view! { <div class="page"><FlowChat flow_id=id public=true setup=setup/></div> }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_browser_keeps_the_conversation_of_a_visitor() {
        let meta = json!({"files": [{"name": "a.png", "mime": "image/png", "data": "data:x"}], "executed": [1], "error": null});
        let r = record(true, "hi", 5.0, meta.as_object().unwrap()).unwrap();
        assert_eq!(
            r["details"],
            json!({"files": [{"name": "a.png", "mime": "image/png"}]})
        );
        assert_eq!(record(false, "", 5.0, &Map::new()), None);
        let id = "0b5f0c1e-6d0e-4b0c-9a51-0c1c6a1d2e3f";
        let kept = json!({"chatId": id, "chatHistory": [r]}).to_string();
        assert_eq!(remembered(&kept).unwrap().1.len(), 1);
        assert_eq!(remembered(id), Some((id.into(), vec![])));
        assert_eq!(remembered("x"), None);
        assert_eq!(starter_prompts(&json!(["a", " ", "b"])), ["a", "b"]);
    }

    #[test]
    fn files_follow_the_settings_of_the_workflow() {
        let caps = json!({
            "isImageUploadAllowed": true, "imgUploadSizeAndTypes": [{"fileTypes": ["image/png", "image/webp"], "maxUploadSize": 5}],
            "isFullFileUploadAllowed": false, "fileUploadSizeAndTypes": [],
        });
        assert_eq!(
            accepted_types(&caps, "imgUploadSizeAndTypes"),
            "image/png,image/webp"
        );
        assert_eq!(refusal(&caps, "a.png", "image/png", 10.0), None);
        let big = refusal(&caps, "a.png", "image/png", 6e6).unwrap();
        assert!(big.ends_with("5 MB"), "{big}");
        assert!(refusal(&caps, "a.txt", "text/plain", 10.0).is_some());
        assert!(refusal(&Value::Null, "a.png", "image/png", 10.0).is_some());

        let caps = json!({"isFullFileUploadAllowed": true, "fileUploadSizeAndTypes": [{"fileTypes": [".pdf", ".txt"], "maxUploadSize": 10}]});
        assert_eq!(refusal(&caps, "Plan.PDF", "application/pdf", 10.0), None);
        // Some systems do not know the type of a text file.
        assert_eq!(refusal(&caps, "a.txt", "", 10.0), None);
        for (n, m) in [("a.xlsx", ""), ("a.png", "image/png"), ("pdf", "")] {
            assert!(refusal(&caps, n, m, 10.0).is_some(), "{n}");
        }
    }
}
