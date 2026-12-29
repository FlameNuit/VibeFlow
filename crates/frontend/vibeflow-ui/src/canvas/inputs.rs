//! Fields of the nodes, generated from the parameters of the catalogue.

use crate::auth::denied;
use crate::pages::credentials::CredentialDialog;
use crate::ui::{Combo, Opt, Password, Switch, copy_button, icon, markdown, s, toasts};
use crate::{api, dom};
use leptos::prelude::*;
use serde_json::{Map, Value, json};
use vibeflow_flow_model::display::{apply_visible_defaults, inputs_with_defaults, is_displayed};
use vibeflow_flow_model::{FlowData, InputParam};
use wasm_bindgen::JsCast;

type Inputs = Map<String, Value>;

/// What the fields need to know about the node that contains them.
#[derive(Clone, Copy)]
pub struct Host {
    /// Flow that is edited (variables, previous nodes).
    pub flow: Signal<FlowData>,
    /// Identifier of the node.
    pub node: StoredValue<String>,
    /// Catalogue name whose load methods are called.
    pub component: StoredValue<String>,
    /// Identifier of the saved flow, empty before the first save.
    pub flow_id: Signal<String>,
    pub catalog: StoredValue<Vec<Value>>,
    /// Workspace variables (`$vars`).
    pub vars: Signal<Vec<String>>,
}

/// Values of one form level: the node, a sub-configuration or an element of a list.
#[derive(Clone, Copy)]
pub struct Scope {
    values: Signal<Inputs>,
    set: Callback<(String, Value)>,
    /// Values used by the display conditions, and position in the list.
    root: Signal<Inputs>,
    index: Option<usize>,
}

impl Scope {
    pub fn new(
        values: Signal<Inputs>,
        set: Callback<(String, Value)>,
        params: StoredValue<Vec<InputParam>>,
    ) -> Self {
        let root =
            Memo::new(move |_| params.with_value(|p| values.with(|v| inputs_with_defaults(p, v))));
        Self {
            values,
            set,
            root: root.into(),
            index: None,
        }
    }
    fn get(&self, k: &str) -> Value {
        self.values
            .with(|v| v.get(k).cloned().unwrap_or(Value::Null))
    }
    fn put(&self, k: &str, v: Value) {
        self.set.run((k.to_string(), v));
    }
}

fn text_of(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::String(t) => t.clone(),
        v => v.to_string(),
    }
}

/// Text shown for a stored value: the rich text of older files becomes plain text.
fn editable(v: &Value) -> String {
    let t = text_of(v);
    if t.trim_start().starts_with("<p") || t.contains("data-type=\"mention\"") {
        vibeflow_vars::html_to_markdown(&t)
    } else {
        t
    }
}

#[component]
pub fn Params(params: StoredValue<Vec<InputParam>>, scope: Scope, host: Host) -> impl IntoView {
    params
        .get_value()
        .into_iter()
        .map(|p| {
            let q = p.clone();
            let root = scope.root;
            let shown = Memo::new(move |_| root.with(|r| is_displayed(&q, r, scope.index)));
            let p = StoredValue::new(p);
            view! { <Show when=move || shown.get()><Param p=p.get_value() scope=scope host=host/></Show> }
        })
        .collect_view()
}

#[component]
fn Param(p: InputParam, scope: Scope, host: Host) -> AnyView {
    let name = StoredValue::new(p.name.clone());
    let raw = Memo::new(move |_| name.with_value(|n| scope.get(n)));
    let default = StoredValue::new(p.default.clone().unwrap_or(Value::Null));
    // A value that was never set shows the default of the catalogue.
    let value = Signal::derive(move || {
        raw.with(|v| {
            if v.is_null() {
                default.get_value()
            } else {
                v.clone()
            }
        })
    });
    let text = Signal::derive(move || value.with(text_of));
    let put = move |v: Value| name.with_value(|n| scope.put(n, v));
    let placeholder = p.placeholder.clone().unwrap_or_default();
    let options = StoredValue::new(p.options.as_deref().map(Opt::list).unwrap_or_default());
    let kind = p.param_type.clone();
    let required = !p.is_optional() && kind != "boolean";

    let body = match kind.as_str() {
        "boolean" => {
            let label = p.label.clone();
            return view! {
                <div class="row between">
                    <span class="lbl">{p.label.clone()}<Help text=p.description.clone()/></span>
                    <Switch label=label checked=Signal::derive(move || value.with(|v| v == true || v == "true")) on_change=move |b| put(json!(b))/>
                </div>
            }
            .into_any();
        }
        "options" if p.extra.get("freeSolo") != Some(&json!(true)) => view! { <Combo value=text options=Signal::derive(move || options.get_value()) on_select=move |v| put(json!(v)) clearable=p.is_optional() placeholder="Choose an option"/> }.into_any(),
        "options" => view! { <Combo value=text options=Signal::derive(move || options.get_value()) on_select=move |v| put(json!(v)) free=true/> }.into_any(),
        "multiOptions" => multi(options, value, put).into_any(),
        "asyncOptions" => view! { <AsyncOptions p=p.clone() scope=scope host=host/> }.into_any(),
        "asyncMultiOptions" => view! { <Actions p=p.clone() scope=scope host=host/> }.into_any(),
        "credential" => view! { <CredentialSelect names=p.credential_names.clone().unwrap_or_default() value=Signal::derive(move || s_of(scope, "FLOWISE_CREDENTIAL_ID")) on_select=move |v: String| scope.put("FLOWISE_CREDENTIAL_ID", json!(v))/> }.into_any(),
        "file" => view! { <FileField p=p.clone() value=value put=Callback::new(put)/> }.into_any(),
        "array" => view! { <ArrayField p=p.clone() scope=scope host=host/> }.into_any(),
        "password" => view! { <Password value=text on_input=move |v| put(json!(v)) placeholder=placeholder/> }.into_any(),
        "number" if p.accept_variable != Some(true) => {
            let step = p.extra.get("step").map(|v| v.to_string()).unwrap_or_else(|| "any".into());
            view! {
                <input class="input" type="number" step=step placeholder=placeholder prop:value=move || text.get() on:change=move |e| {
                    let t = event_target_value(&e);
                    put(t.parse::<f64>().ok().map(|n| if n.fract() == 0.0 { json!(n as i64) } else { json!(n) }).unwrap_or_else(|| json!("")));
                }/>
            }
            .into_any()
        }
        "code" | "json" => {
            let example = p.extra.get("codeExample").and_then(Value::as_str).map(str::to_string);
            let bad = Memo::new(move |_| kind == "json" && value.with(|v| v.as_str().is_some_and(|t| !t.trim().is_empty() && !t.contains("{{") && serde_json::from_str::<Value>(t).is_err())));
            let shown = Signal::derive(move || value.with(|v| if v.is_object() || v.is_array() { serde_json::to_string_pretty(v).unwrap_or_default() } else { text_of(v) }));
            view! {
                {example.map(|x| view! { <button type="button" class="btn outline sm" style="align-self:start" on:click=move |_| put(json!(x))>"See Example"</button> })}
                <VarText value=shown on_input=move |t: String| put(json!(t)) rows=if p.rows.is_some() { 4 } else { 9 } code=true variables=p.accept_variable == Some(true) host=host output=false placeholder=placeholder/>
                {move || bad.get().then(|| view! { <span class="small err">"Invalid JSON"</span> })}
            }
            .into_any()
        }
        "timePicker" => view! { <input class="input" type="time" prop:value=move || text.get() on:change=move |e| put(json!(event_target_value(&e)))/> }.into_any(),
        "datePicker" => view! { <input class="input" type="date" prop:value={move || text.get().chars().take(10).collect::<String>()} on:change=move |e| put(json!(event_target_value(&e)))/> }.into_any(),
        "weekDaysPicker" => {
            let days = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
            days_picker(days.iter().enumerate().map(|(i, d)| (if i == 0 { 7 } else { i }.to_string(), d.to_string())).collect(), text, put).into_any()
        }
        "monthDaysPicker" => days_picker((1..=31).map(|d| (d.to_string(), d.to_string())).collect(), text, put).into_any(),
        _ if p.name == "webhookURL" => webhook_url(scope, host).into_any(),
        _ if p.name == "webhookSecret" => view! { <WebhookSecret host=host/> }.into_any(),
        // Text, and any type of a future version.
        _ => {
            let rows = p.rows.unwrap_or(0);
            let output = p.extra.get("acceptNodeOutputAsVariable") == Some(&json!(true));
            let shown = Signal::derive(move || value.with(editable));
            view! { <VarText value=shown on_input=move |t: String| put(json!(t)) rows=rows code=false variables=p.accept_variable == Some(true) host=host output=output placeholder=placeholder/> }.into_any()
        }
    };
    let variable = (p.accept_variable == Some(true)).then(|| view! { <span class="small" style="color:var(--teal)" title="Type {{ to select variables">"{{ }}"</span> });
    view! {
        <div class="field">
            <div class="row"><span class="lbl">{p.label.clone()}{required.then(|| view! { <span class="req">" *"</span> })}</span><Help text=p.description.clone()/>{variable}</div>
            {body}
        </div>
    }
    .into_any()
}

fn s_of(scope: Scope, k: &str) -> String {
    scope.values.with(|v| {
        v.get(k)
            .or_else(|| v.get("credential"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string()
    })
}

/// Description of a parameter. The catalogue may contain simple HTML: only its text is shown.
#[component]
pub fn Help(text: Option<String>) -> impl IntoView {
    text.filter(|t| !t.is_empty()).map(|t| {
        let plain = vibeflow_vars::html_to_markdown(&format!("<p>{t}</p>"));
        view! { <span class="muted" title=plain.clone() aria-label=plain tabindex="0">{icon("info")}</span> }
    })
}

fn multi(
    options: StoredValue<Vec<Opt>>,
    value: Signal<Value>,
    put: impl Fn(Value) + Copy + Send + Sync + 'static,
) -> impl IntoView {
    // The file format stores the list as JSON text.
    let list = move || {
        value.with(|v| {
            v.as_array()
                .cloned()
                .or_else(|| serde_json::from_str(v.as_str()?).ok())
                .unwrap_or_default()
        })
    };
    options
        .get_value()
        .into_iter()
        .map(|o| {
            let (a, b) = (json!(o.name), json!(o.name));
            view! {
                <label class="chk"><input type="checkbox" prop:checked=move || list().contains(&a) on:change=move |_| {
                    let mut l: Vec<Value> = list();
                    if l.contains(&b) { l.retain(|x| x != &b) } else { l.push(b.clone()) }
                    put(json!(json!(l).to_string()));
                }/>{o.label}</label>
            }
        })
        .collect_view()
}

/// Days stored as `1,3,5`.
fn days_picker(
    days: Vec<(String, String)>,
    text: Signal<String>,
    put: impl Fn(Value) + Copy + Send + Sync + 'static,
) -> impl IntoView {
    let on = move |d: &str| text.with(|t| t.split(',').any(|x| x.trim() == d));
    let items = days
        .into_iter()
        .map(|(v, label)| {
            let d = StoredValue::new(v);
            view! {
                <button type="button" class="btn sm" class:primary=move || d.with_value(|d| on(d)) class:outline=move || !d.with_value(|d| on(d)) on:click=move |_| {
                    let mut l: Vec<String> = text.get_untracked().split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect();
                    let v = d.get_value();
                    if l.contains(&v) { l.retain(|x| x != &v) } else { l.push(v) }
                    l.sort_by_key(|x| x.parse::<u32>().unwrap_or(0));
                    put(json!(l.join(",")));
                }>{label}</button>
            }
        })
        .collect_view();
    view! { <div class="row wrap">{items}</div> }
}

// ------------------------------------------------------------------ text with variables

#[derive(Clone, PartialEq)]
struct Variable {
    name: String,
    detail: String,
}

/// Nodes executed before `id`, the container of an iteration included.
fn ancestors(flow: &FlowData, id: &str) -> Vec<String> {
    let mut found: Vec<String> = vec![];
    let mut todo = vec![id.to_string()];
    while let Some(n) = todo.pop() {
        let parent = flow.node(&n).and_then(|x| x.parent_node.clone());
        let sources = flow
            .edges
            .iter()
            .filter(|e| e.target == n)
            .map(|e| e.source.clone());
        for x in sources.chain(parent) {
            if x != id && !found.contains(&x) {
                found.push(x.clone());
                todo.push(x);
            }
        }
    }
    found
}

fn variables(host: &Host, output: bool) -> Vec<Variable> {
    let v = |n: &str, d: &str| Variable {
        name: n.into(),
        detail: d.into(),
    };
    let mut out = vec![
        v("question", "User's question from chatbox"),
        v(
            "chat_history",
            "Past conversation history between user and AI",
        ),
        v("current_date_time", "Current date and time"),
        v(
            "runtime_messages_length",
            "Total messages between LLM and Agent",
        ),
        v("file_attachment", "Files uploaded from the chat"),
        v("$flow.sessionId", "Current session ID"),
        v("$flow.chatId", "Current chat ID"),
        v("$flow.chatflowId", "Current flow ID"),
    ];
    if output {
        out.insert(0, v("output", "Output from the current node"));
    }
    let id = host.node.get_value();
    host.flow.with(|f| {
        if let Some(start) = f.start_node() {
            let names = |k: &str, field: &str| -> Vec<String> {
                start
                    .data
                    .inputs
                    .get(k)
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(|i| i[field].as_str())
                    .filter(|n| !n.is_empty())
                    .map(str::to_string)
                    .collect()
            };
            out.extend(
                names("startState", "key")
                    .iter()
                    .map(|k| v(&format!("$flow.state.{k}"), "Flow state")),
            );
            out.extend(
                names("formInputTypes", "name")
                    .iter()
                    .map(|k| v(&format!("$form.{k}"), "Form input")),
            );
            for (list, part) in [
                ("webhookBodyParams", "body"),
                ("webhookQueryParams", "query"),
                ("webhookHeaderParams", "headers"),
            ] {
                out.extend(
                    names(list, "name")
                        .iter()
                        .map(|k| v(&format!("$webhook.{part}.{k}"), "Webhook input")),
                );
            }
        }
        if f.node(&id).is_some_and(|n| n.parent_node.is_some()) {
            out.push(v("$iteration", "Current item of the iteration"));
        }
        for a in ancestors(f, &id) {
            if let Some(n) = f.node(&a).filter(|n| n.data.name != "startAgentflow") {
                out.push(v(&a, &format!("Output of {}", n.data.label)));
            }
        }
    });
    out.extend(
        host.vars
            .get()
            .iter()
            .map(|n| v(&format!("$vars.{n}"), "Variable of the workspace")),
    );
    out
}

/// Position and text of the variable being typed before the cursor.
fn open_variable(before: &str) -> Option<(usize, &str)> {
    let i = before.rfind("{{")?;
    let t = &before[i + 2..];
    (!t.contains('}') && !t.contains('\n') && t.len() < 60).then(|| (i, t.trim()))
}

/// Byte offset of a position counted in UTF-16 units by the browser.
fn byte_offset(t: &str, utf16: usize) -> usize {
    let mut n = 0;
    for (i, c) in t.char_indices() {
        if n >= utf16 {
            return i;
        }
        n += c.len_utf16();
    }
    t.len()
}

/// Text field; typing `{{` opens the list of variables.
#[component]
pub fn VarText(
    #[prop(into)] value: Signal<String>,
    #[prop(into)] on_input: Callback<String>,
    rows: u32,
    code: bool,
    variables: bool,
    host: Host,
    output: bool,
    placeholder: String,
) -> impl IntoView {
    let area = NodeRef::<leptos::html::Textarea>::new();
    let term = RwSignal::new(None::<String>);
    let hi = RwSignal::new(0usize);
    let matches = Memo::new(move |_| {
        let Some(t) = term.get() else { return vec![] };
        let t = t.to_lowercase();
        self::variables(&host, output)
            .into_iter()
            .filter(|v| v.name.to_lowercase().contains(&t) || v.detail.to_lowercase().contains(&t))
            .collect::<Vec<_>>()
    });
    let look = move || {
        if let Some(a) = area.get_untracked().filter(|_| variables) {
            let t = a.value();
            let at = byte_offset(&t, a.selection_start().ok().flatten().unwrap_or(0) as usize);
            term.set(open_variable(&t[..at]).map(|(_, x)| x.to_string()));
            hi.set(0);
        }
    };
    let insert = move |name: String| {
        let Some(a) = area.get_untracked() else {
            return;
        };
        let t = a.value();
        let at = byte_offset(&t, a.selection_start().ok().flatten().unwrap_or(0) as usize);
        if let Some((i, _)) = open_variable(&t[..at]) {
            let rest = t[at..].strip_prefix("}}").unwrap_or(&t[at..]);
            let head = format!("{}{{{{{name}}}}}", &t[..i]);
            let caret = head.encode_utf16().count() as u32;
            let new = format!("{head}{rest}");
            a.set_value(&new);
            let _ = a.set_selection_range(caret, caret);
            on_input.run(new);
        }
        term.set(None);
    };
    // A single-line value stays one line high but may contain line breaks.
    let lines = if rows == 0 { 1 } else { rows };
    let style = if rows == 0 {
        "min-height:40px;height:40px"
    } else {
        ""
    };
    view! {
        <div style="position:relative">
            <textarea class="input" class:code=code node_ref=area rows=lines style=style placeholder=placeholder spellcheck=if code { "false" } else { "true" } prop:value=move || value.get()
                on:input=move |e| { on_input.run(event_target_value(&e)); look(); }
                on:click=move |_| look()
                on:blur=move |_| term.set(None)
                on:keydown=move |e| {
                    let n = matches.with_untracked(Vec::len);
                    if n > 0 {
                        match e.key().as_str() {
                            "ArrowDown" => { e.prevent_default(); hi.update(|h| *h = (*h + 1).min(n - 1)); }
                            "ArrowUp" => { e.prevent_default(); hi.update(|h| *h = h.saturating_sub(1)); }
                            "Enter" | "Tab" => { e.prevent_default(); if let Some(v) = matches.with_untracked(|m| m.get(hi.get_untracked()).cloned()) { insert(v.name); } }
                            "Escape" => { e.stop_propagation(); term.set(None); }
                            _ => {}
                        }
                    } else if code && e.key() == "Tab" && !e.shift_key() && let Some(a) = area.get_untracked() {
                        e.prevent_default();
                        let _ = a.set_range_text("    ");
                        let end = a.selection_start().ok().flatten().unwrap_or(0) + 4;
                        let _ = a.set_selection_range(end, end);
                        on_input.run(a.value());
                    }
                }></textarea>
            {move || (!matches.with(Vec::is_empty)).then(|| view! {
                <div class="menu vars" on:mousedown=|e| e.prevent_default()>
                    {matches.get().into_iter().enumerate().map(|(i, v)| { let n = v.name.clone(); view! {
                        <button type="button" tabindex="-1" class="opt" class:hi=move || hi.get() == i on:click=move |_| insert(n.clone())><b class="mono">{v.name}</b><span class="small muted">{v.detail}</span></button>
                    } }).collect_view()}
                </div>
            })}
        </div>
    }
}

// ------------------------------------------------------------------ lists of the server

#[component]
fn AsyncOptions(p: InputParam, scope: Scope, host: Host) -> impl IntoView {
    let t = toasts();
    let name = StoredValue::new(p.name.clone());
    let method = StoredValue::new(p.load_method.clone().unwrap_or_default());
    let default = StoredValue::new(p.default.as_ref().map(text_of).unwrap_or_default());
    // Like the other fields, a value that was never set shows the default of the catalogue.
    let value = Signal::derive(move || {
        name.with_value(|n| match scope.get(n) {
            Value::Null => default.get_value(),
            v => v.as_str().unwrap_or("").to_string(),
        })
    });
    let (options, busy) = (RwSignal::new(Vec::<Opt>::new()), RwSignal::new(false));
    let load = move |quiet: bool| {
        busy.set(true);
        let id = host.node.get_value();
        let body = host.flow.with_untracked(|f| {
            let data = |id: &str| f.node(id).map(|n| json!({"id": n.id, "name": n.data.name, "label": n.data.label, "inputs": n.data.inputs}));
            // The start node is always given: it declares the keys of the flow state.
            let mut previous = ancestors(f, &id);
            if let Some(st) = f.start_node().map(|n| n.id.clone()).filter(|st| !previous.contains(st)) {
                previous.push(st);
            }
            json!({"loadMethod": method.get_value(), "inputs": scope.root.get_untracked(), "credential": s_of(scope, "FLOWISE_CREDENTIAL_ID"), "previousNodes": previous.iter().filter_map(|p| data(p)).collect::<Vec<_>>(), "currentNode": data(&id)})
        });
        let component = host.component.get_value();
        api::spawn(async move {
            let r = api::post(&format!("/node-load-method/{component}"), body).await;
            busy.try_set(false);
            match r {
                Ok(v) => {
                    options.try_set(Opt::list(v.as_array().map(Vec::as_slice).unwrap_or(&[])));
                }
                Err(e) if !quiet => {
                    // The former list may be the one of another app or credential.
                    options.try_set(vec![]);
                    t.error(e);
                }
                Err(_) => {}
            }
        });
    };
    // Labels of a stored value are needed at once; models are read from their provider on demand.
    if method.with_value(|m| m != "listModels") || p.load_config == Some(true) {
        load(true);
    }
    let free = p.extra.get("freeSolo") == Some(&json!(true))
        || (p.load_config != Some(true) && p.load_method.as_deref() == Some("listModels"));
    let config = p.load_config == Some(true);
    let pick = move |v: String| {
        if config {
            // The configuration belongs to the component: it restarts from its defaults.
            let changed = value.get_untracked() != v;
            name.with_value(|n| {
                scope.put(n, json!(v));
                if changed {
                    let mut c = host
                        .catalog
                        .with_value(|nodes| default_config(&component_params(nodes, &v)));
                    c.insert(n.clone(), json!(v));
                    scope.put(&format!("{n}Config"), Value::Object(c));
                }
            });
        } else {
            name.with_value(|n| scope.put(n, json!(v)));
        }
    };
    let component = Memo::new(move |_| value.get());
    view! {
        <Combo value=value options=options on_select=pick free=free clearable=true loading=busy on_open=Callback::new(move |()| load(false)) placeholder=if free { "Choose or type a value" } else { "Choose an option" }/>
        {move || (config && !component.with(String::is_empty)).then(|| view! { <Config name=name.get_value() component=component.get() scope=scope host=host/> })}
    }
}

const STORED: &str = "FILE-STORAGE::";
const MAX_FILES: f64 = 40.0 * 1024.0 * 1024.0;

/// Files sent with the form (`data:…;base64,…,filename:name`), or the names of the saved ones.
#[component]
fn FileField(p: InputParam, value: Signal<Value>, put: Callback<Value>) -> impl IntoView {
    let t = toasts();
    let input = NodeRef::<leptos::html::Input>::new();
    let accept = p
        .extra
        .get("fileType")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let names = move || -> Vec<String> {
        value.with(|v| {
            let t = v.as_str().unwrap_or("");
            let saved = t.strip_prefix(STORED);
            let t = saved.unwrap_or(t);
            // A single file may be stored without a list.
            serde_json::from_str::<Vec<String>>(t)
                .unwrap_or_else(|_| {
                    let one = saved.is_some() || t.contains(",filename:");
                    if one { vec![t.to_string()] } else { vec![] }
                })
                .into_iter()
                .map(|f| match f.rsplit_once(",filename:") {
                    Some((_, n)) if saved.is_none() => n.to_string(),
                    _ => f,
                })
                .collect()
        })
    };
    let single = p.extra.get("multiple") == Some(&json!(false));
    let choose = move |e: web_sys::Event| {
        let files = dom::chosen_files(&e);
        if files.iter().map(|f| f.size()).sum::<f64>() > MAX_FILES {
            return t.error("The files are larger than 40 MB");
        }
        api::spawn(async move {
            let mut all = vec![];
            for f in files {
                match dom::file_data_url(&f).await {
                    Some(u) => {
                        // An empty or unknown type is written `data:;base64` or `data:`.
                        all.push(format!("{u},filename:{}", f.name()));
                    }
                    None => return t.error(format!("{} cannot be read", f.name())),
                }
            }
            if !all.is_empty() {
                put.try_run(json!(json!(all).to_string()));
            }
        });
    };
    view! {
        <div class="row wrap">
            <button type="button" class="btn outline sm" on:click=move |_| if let Some(i) = input.get_untracked() { i.click() }>{icon("upload")}"Upload File"</button>
            {move || names().into_iter().map(|n| view! { <span class="chip run">{n}</span> }).collect_view()}
            <input type="file" hidden multiple=!single accept=accept node_ref=input on:change=choose/>
        </div>
    }
}

/// Actions of an MCP server. Reading them may start a program: it is done on demand.
#[component]
fn Actions(p: InputParam, scope: Scope, host: Host) -> impl IntoView {
    let name = StoredValue::new(p.name.clone());
    let method = StoredValue::new(p.load_method.clone().unwrap_or_default());
    let chosen = Memo::new(move |_| {
        let v = name.with_value(|n| scope.get(n));
        v.as_array()
            .cloned()
            .or_else(|| serde_json::from_str(v.as_str()?).ok())
            .unwrap_or_default()
    });
    let put = move |l: Vec<Value>| name.with_value(|n| scope.put(n, json!(l)));
    let what = method.with_value(|m| match m.as_str() {
        "listActions" => "actions",
        "listEndpoints" => "endpoints",
        _ => "the list",
    });
    let found = RwSignal::new(None::<Vec<Opt>>);
    let (busy, error) = (RwSignal::new(false), RwSignal::new(String::new()));
    // A list belongs to the settings that gave it, such as the app or the credential.
    let settings = Memo::new(move |_| {
        let mut all = scope.root.get();
        name.with_value(|n| all.remove(n));
        all
    });
    Effect::new(move |before: Option<()>| {
        settings.track();
        if before.is_some() {
            found.set(None);
            error.set(String::new());
        }
    });
    let load = move |_| {
        busy.set(true);
        error.set(String::new());
        let asked = settings.get_untracked();
        let path = format!("/node-load-method/{}", host.component.get_value());
        let body = json!({"loadMethod": method.get_value(), "inputs": scope.root.get_untracked()});
        api::spawn(async move {
            let r = api::post(&path, body).await;
            busy.try_set(false);
            // The settings changed during the reading: this list is not theirs.
            if settings.try_get_untracked().is_none_or(|now| now != asked) {
                return;
            }
            match r {
                Ok(v) => {
                    found.try_set(Some(Opt::list(
                        v.as_array().map(Vec::as_slice).unwrap_or(&[]),
                    )));
                }
                Err(e) => {
                    error.try_set(e.to_string());
                }
            }
        });
    };
    // A saved choice that is not in the list stays visible: it can be removed. Before the first
    // reading, these choices are the only ones known.
    let options = move || {
        let mut all = found.get().unwrap_or_default();
        chosen.with(|c| {
            for s in c.iter().filter_map(Value::as_str) {
                if !all.iter().any(|o| o.name == s) {
                    all.push(Opt::new(s, s));
                }
            }
        });
        all
    };
    let all = move |_| {
        let names: Vec<Value> = options().into_iter().map(|o| json!(o.name)).collect();
        put(if chosen.with_untracked(Vec::len) == names.len() {
            vec![]
        } else {
            names
        });
    };
    view! {
        <div class="row">
            <button type="button" class="btn outline sm" disabled=move || busy.get() on:click=load>{icon("refresh")}{move || if busy.get() { "Connecting...".to_string() } else if found.with(Option::is_some) { format!("Refresh {what}") } else { format!("Load {what}") }}</button>
            {move || (options().len() > 1).then(|| view! { <button type="button" class="btn text sm" on:click=all>"Select all"</button> })}
            <span class="small muted">{move || format!("{} selected", chosen.with(Vec::len))}</span>
        </div>
        {move || Some(error.get()).filter(|e| !e.is_empty()).map(|e| view! { <div class="alert bad pre">{e}</div> })}
        <div class="actions">{move || options().into_iter().map(|o| {
            let (a, b) = (json!(o.name), json!(o.name));
            view! {
                <label class="chk" title=o.description><input type="checkbox" prop:checked=move || chosen.with(|c| c.contains(&a)) on:change=move |_| {
                    let mut l = chosen.get_untracked();
                    if l.contains(&b) { l.retain(|x| x != &b) } else { l.push(b.clone()) }
                    put(l);
                }/><span class="mono">{o.label}</span></label>
            }
        }).collect_view()}</div>
    }
}

fn component_params(catalog: &[Value], name: &str) -> Vec<InputParam> {
    catalog
        .iter()
        .find(|n| n["name"] == name)
        .and_then(|n| serde_json::from_value(n["inputs"].clone()).ok())
        .unwrap_or_default()
}

/// First configuration of a component: what the form shows is what the provider receives.
fn default_config(params: &[InputParam]) -> Inputs {
    let mut c = Inputs::new();
    apply_visible_defaults(params, &mut c);
    c
}

/// Sets a value. The fields that it makes visible get the default they show: otherwise the form
/// would say something that the server does not know.
fn set_value(params: &[InputParam], c: &mut Inputs, k: String, v: Value) {
    c.insert(k, v);
    apply_visible_defaults(params, c);
}

/// Whether a mandatory field is still empty.
fn incomplete(params: &[InputParam], given: &Inputs) -> bool {
    let all = inputs_with_defaults(params, given);
    params
        .iter()
        .filter(|p| !p.is_optional() && p.param_type != "boolean" && is_displayed(p, &all, None))
        .any(|p| {
            let name = if p.param_type == "credential" {
                "FLOWISE_CREDENTIAL_ID"
            } else {
                &p.name
            };
            all.get(name).is_none_or(|v| text_of(v).trim().is_empty())
        })
}

/// Parameters of the model or tool selected in the field `name`.
#[component]
pub fn Config(name: String, component: String, scope: Scope, host: Host) -> AnyView {
    let node = host
        .catalog
        .with_value(|c| c.iter().find(|n| n["name"] == component.as_str()).cloned());
    let Some(node) = node else {
        return ().into_any();
    };
    let params: Vec<InputParam> =
        serde_json::from_value(node["inputs"].clone()).unwrap_or_default();
    if params.is_empty() {
        return ().into_any();
    }
    let params = StoredValue::new(params);
    let key = StoredValue::new(format!("{name}Config"));
    let values = Memo::new(move |_| {
        key.with_value(|k| scope.get(k).as_object().cloned().unwrap_or_default())
    });
    let set = Callback::new(move |(k, v): (String, Value)| {
        let mut m = values.get_untracked();
        params.with_value(|p| set_value(p, &mut m, k, v));
        key.with_value(|key| scope.put(key, Value::Object(m)));
    });
    let sub = Scope::new(values.into(), set, params);
    let host = Host {
        component: StoredValue::new(component),
        ..host
    };
    let label = format!("{} Parameters", node["label"].as_str().unwrap_or(""));
    // What is missing must be visible at once.
    let open = params.with_value(|p| values.with_untracked(|v| v.len() <= 1 || incomplete(p, v)));
    view! { <details class="acc" open=open><summary>{label}</summary><div><Params params=params scope=sub host=host/></div></details> }.into_any()
}

#[component]
fn ArrayField(p: InputParam, scope: Scope, host: Host) -> impl IntoView {
    let name = StoredValue::new(p.name.clone());
    let params = StoredValue::new(p.array.clone().unwrap_or_default());
    let items = Memo::new(move |_| {
        name.with_value(|n| match scope.get(n) {
            Value::Array(a) => a,
            // Older files store some lists as JSON text.
            Value::String(t) => serde_json::from_str(&t).unwrap_or_default(),
            _ => vec![],
        })
    });
    let count = Memo::new(move |_| items.with(Vec::len));
    let put = move |v: Vec<Value>| name.with_value(|n| scope.put(n, Value::Array(v)));
    let label = StoredValue::new(p.label.clone());
    let minimum = usize::from(p.name == "conditions")
        + if p.name == "conditionAgentScenarios" {
            1
        } else {
            0
        };
    let add = move |_| {
        let mut v = items.get_untracked();
        let mut m = Map::new();
        for x in params.get_value() {
            // Alternative fields share a name: the first default is the visible one.
            if let Some(d) = x.default {
                m.entry(x.name).or_insert(d);
            }
        }
        v.push(Value::Object(m));
        put(v);
    };
    view! {
        <For each=move || 0..count.get() key=|i| *i children=move |i| {
            let values = Memo::new(move |_| items.with(|a| a.get(i).and_then(Value::as_object).cloned().unwrap_or_default()));
            let set = Callback::new(move |(k, v): (String, Value)| {
                let mut a = items.get_untracked();
                if let Some(Value::Object(m)) = a.get_mut(i) {
                    m.insert(k, v);
                    put(a);
                }
            });
            // Conditions of nested lists refer to the closest list: `addOptions` of a form field.
            let sub = Scope { values: values.into(), set, root: scope.root, index: Some(i) };
            view! {
                <div class="arr">
                    <div class="row"><span class="chip">{i}</span><span class="grow"></span>
                        <button type="button" class="ib sm danger" aria-label="Delete item" disabled=move || count.get() <= minimum on:click=move |_| { let mut a = items.get_untracked(); a.remove(i); put(a); }>{icon("trash")}</button>
                    </div>
                    <Params params=params scope=sub host=host/>
                </div>
            }
        }/>
        <button type="button" class="btn outline sm" on:click=add>{icon("plus")}{move || format!("Add {}", label.get_value())}</button>
    }
}

// ------------------------------------------------------------------ credentials and webhook

#[component]
pub fn CredentialSelect(
    names: Vec<String>,
    #[prop(into)] value: Signal<String>,
    #[prop(into)] on_select: Callback<String>,
) -> impl IntoView {
    const NEW: &str = "__new";
    let names = StoredValue::new(names);
    let list = RwSignal::new(Vec::<Opt>::new());
    let own = RwSignal::new(Vec::<String>::new());
    let dialog = RwSignal::new(None::<Option<String>>);
    let load = move || {
        let q = names.with_value(|n| n.iter().map(|x| api::enc(x)).collect::<Vec<_>>().join(","));
        api::spawn(async move {
            if let Ok(v) = api::get(&format!("/credentials?credentialName={q}")).await {
                let mut l = vec![];
                if !denied("credentials:create") {
                    l.push(Opt::new(NEW, "- Create New -"));
                }
                l.extend(v.as_array().into_iter().flatten().map(|c| {
                    let shared = if c["shared"] == true { " (shared)" } else { "" };
                    Opt::new(s(c, "id"), format!("{}{shared}", s(c, "name")))
                }));
                // A shared credential is only changed in its own workspace.
                let mine = v.as_array().into_iter().flatten();
                let mine = mine.filter(|c| c["shared"] != true);
                own.try_set(mine.map(|c| s(c, "id")).collect());
                list.try_set(l);
            }
        });
    };
    load();
    view! {
        <div class="row"><div class="grow">
            <Combo value=value options=list clearable=true placeholder="Choose a credential" on_select=move |v: String| if v == NEW { dialog.set(Some(None)) } else { on_select.run(v) }/>
        </div>
        {move || Some(value.get()).filter(|v| own.with(|o| o.contains(v)) && !denied("credentials:update")).map(|id| view! { <button type="button" class="ib" aria-label="Edit credential" on:click=move |_| dialog.set(Some(Some(id.clone())))>{icon("edit")}</button> })}
        </div>
        {move || dialog.get().map(|id| view! {
            <CredentialDialog id=id kinds=names.get_value() on_close=move |()| dialog.set(None) on_saved=move |id: String| { dialog.set(None); load(); on_select.run(id); }/>
        })}
    }
}

fn webhook_url(scope: Scope, host: Host) -> impl IntoView {
    let url = move || {
        let id = host.flow_id.get();
        (!id.is_empty()).then(|| format!("{}/api/v1/webhook/{id}", dom::origin()))
    };
    move || match url() {
        None => {
            view! { <div class="alert">"Save the flow first to generate the webhook URL"</div> }
                .into_any()
        }
        Some(u) => {
            let method = scope
                .get("webhookMethod")
                .as_str()
                .unwrap_or("POST")
                .to_string();
            let c = u.clone();
            view! { <div class="row"><input class="input mono" readonly prop:value=format!("{method} {u}")/>{copy_button(move || c.clone(), "Copy URL")}</div> }.into_any()
        }
    }
}

#[component]
fn WebhookSecret(host: Host) -> impl IntoView {
    let t = toasts();
    let (configured, shown) = (RwSignal::new(false), RwSignal::new(None::<String>));
    let id = move || host.flow_id.get_untracked();
    if !id().is_empty() {
        api::spawn(async move {
            if let Ok(f) = api::get(&format!("/chatflows/{}", id())).await {
                configured.try_set(f["webhookSecretConfigured"] == true);
            }
        });
    }
    let generate = move |_| {
        if id().is_empty() {
            return t.warn("Save the flow first to generate the webhook secret");
        }
        api::spawn(async move {
            match api::post(&format!("/chatflows/{}/webhook-secret", id()), json!({})).await {
                Ok(v) => {
                    shown.set(Some(s(&v, "webhookSecret")));
                    configured.set(true);
                }
                Err(e) => t.error(e),
            }
        });
    };
    let clear = move |_| {
        api::spawn(async move {
            match api::delete(&format!("/chatflows/{}/webhook-secret", id())).await {
                Ok(_) => {
                    shown.set(None);
                    configured.set(false);
                }
                Err(e) => t.error(e),
            }
        });
    };
    view! {
        {move || shown.get().map(|v| { let c = v.clone(); view! { <div class="row"><input class="input mono" readonly prop:value=v/>{copy_button(move || c.clone(), "Copy secret")}</div><span class="small muted">"Copy the secret now: it will not be shown again."</span> } })}
        <div class="row">
            <button type="button" class="btn outline sm" on:click=generate>{move || if configured.get() { "Regenerate" } else { "Generate secret" }}</button>
            <Show when=move || configured.get()><button type="button" class="btn text sm" on:click=clear>"Remove"</button><span class="chip ok">"Configured"</span></Show>
        </div>
    }
}

/// Fields of a credential or of any descriptor with the same shape as a node.
pub fn description_html(t: &str) -> String {
    markdown(&vibeflow_vars::html_to_markdown(&format!("<p>{t}</p>")))
}

/// Height adapted to the content, up to the limit of the style sheet.
pub fn grow(a: &web_sys::HtmlTextAreaElement) {
    let style = a.unchecked_ref::<web_sys::HtmlElement>().style();
    let _ = style.set_property("height", "auto");
    let _ = style.set_property("height", &format!("{}px", a.scroll_height() + 2));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn variable_being_typed() {
        assert_eq!(open_variable("a {{ques"), Some((2, "ques")));
        assert_eq!(open_variable("a {{question}} b"), None);
        assert_eq!(byte_offset("é😀a", 3), "é😀".len());
    }

    #[test]
    fn ancestors_include_the_iteration_container() {
        let f: FlowData = serde_json::from_value(json!({"nodes": [
            {"id": "s", "position": {"x": 0, "y": 0}, "data": {}}, {"id": "it", "position": {"x": 0, "y": 0}, "data": {}},
            {"id": "c", "position": {"x": 0, "y": 0}, "parentNode": "it", "data": {}}, {"id": "z", "position": {"x": 0, "y": 0}, "data": {}}],
            "edges": [{"id": "1", "source": "s", "target": "it"}, {"id": "2", "source": "it", "target": "z"}]})).unwrap();
        assert_eq!(ancestors(&f, "c"), ["it", "s"]);
    }

    #[test]
    fn a_chosen_component_starts_with_the_defaults_shown() {
        let catalog = vec![json!({"name": "m", "inputs": [
            {"label": "Credential", "name": "credential", "type": "credential", "credentialNames": ["x"]},
            {"label": "Model", "name": "modelName", "type": "asyncOptions", "default": "small"},
            {"label": "Temperature", "name": "temperature", "type": "number", "default": 0.9, "optional": true},
            {"label": "Budget", "name": "budget", "type": "number", "default": 1, "optional": true, "show": {"think": true}}
        ]})];
        let p = component_params(&catalog, "m");
        let mut c = default_config(&p);
        assert_eq!(json!(c), json!({"modelName": "small", "temperature": 0.9}));
        assert!(incomplete(&p, &c));
        c.insert("FLOWISE_CREDENTIAL_ID".into(), json!("id"));
        assert!(!incomplete(&p, &c));
        assert!(component_params(&catalog, "unknown").is_empty());

        // A field that appears later, then one that the user empties.
        set_value(&p, &mut c, "think".into(), json!(true));
        assert_eq!(c["budget"], 1);
        set_value(&p, &mut c, "budget".into(), json!(""));
        assert_eq!(c["budget"], "");
    }
}
