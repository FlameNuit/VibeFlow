//! Tools: Rust tools of the workspace, native tools, skills.

use crate::api::{self, Body};
use crate::auth::denied;
use crate::canvas::TemplateDialog;
use crate::dom;
use crate::ui::{
    Dialog, Empty, Field, Header, Keep, Loader, Markdown, Opt, Select, Switch, Text, confirm, icon,
    loading, parsed, s, toasts,
};
use leptos::prelude::*;
use leptos_router::hooks::{use_navigate, use_query_map};
use serde_json::{Value, json};
use wasm_bindgen::JsCast;

const TABS: [(&str, &str); 4] = [
    ("custom", "Custom Tools"),
    ("native", "Native Tools"),
    ("mcp", "MCP Servers"),
    ("skills", "Skills"),
];

const EXAMPLE: &str = r#"use vibeflow::*;

/// Every property of the input schema is read from `input`.
pub fn run(input: &Input) -> Result<String> {
    let city = input.text("city");
    let found = get("https://geocoding-api.open-meteo.com/v1/search")
        .query("name", &city)
        .query("count", "1")
        .send()?
        .ok()?
        .json()?;
    let place = &found["results"][0];
    let weather = get("https://api.open-meteo.com/v1/forecast")
        .query("latitude", place["latitude"].text())
        .query("longitude", place["longitude"].text())
        .query("current", "temperature_2m,wind_speed_10m")
        .send()?
        .ok()?
        .json()?;
    Ok(format!("{}: {} °C", place["name"].text(), weather["current"]["temperature_2m"].text()))
}
"#;

#[component]
pub fn Tools() -> impl IntoView {
    let q = use_query_map();
    let nav = StoredValue::new(use_navigate());
    let tab = Memo::new(move |_| {
        q.with(|q| q.get("tab"))
            .and_then(|t| TABS.iter().find(|x| x.0 == t))
            .unwrap_or(&TABS[0])
            .0
    });
    let search = RwSignal::new(String::new());
    let go = move |t: &'static str| {
        search.set(String::new());
        nav.with_value(|n| n(&format!("/tools?tab={t}"), Default::default()));
    };
    view! {
        <Header title="Tools" description="Functions and skills that agents can use" search=search>{()}</Header>
        <div class="tabs" role="tablist">{TABS.into_iter().map(|(id, label)| view! { <button role="tab" class:on=move || tab.get() == id on:click=move |_| go(id)>{label}</button> }).collect_view()}</div>
        {move || match tab.get() {
            "native" => view! { <Native search=search/> }.into_any(),
            "mcp" => view! { <super::mcp::Servers search=search/> }.into_any(),
            "skills" => view! { <Skills search=search/> }.into_any(),
            _ => view! { <Custom search=search/> }.into_any(),
        }}
    }
}

// ------------------------------------------------------------------ custom tools

#[component]
fn Custom(search: RwSignal<String>) -> impl IntoView {
    let t = toasts();
    let l = Loader::new(|| "/tools".into());
    let dialog = RwSignal::new(None::<Value>);
    let file = NodeRef::<leptos::html::Input>::new();
    let load = move |e: web_sys::Event| {
        if let Some(f) = dom::chosen_files(&e).into_iter().next() {
            api::spawn(async move {
                match serde_json::from_str::<Value>(&dom::file_text(&f).await) {
                    Ok(mut v) if v["name"].is_string() => {
                        if let Some(o) = v.as_object_mut() {
                            o.remove("id");
                        }
                        dialog.set(Some(v));
                    }
                    _ => t.error("This file is not a tool"),
                }
            });
        }
    };
    view! {
        <div class="row end" style="margin-bottom:14px">
            <button hidden=denied("tools:create") class="btn outline" on:click=move |_| if let Some(i) = file.get_untracked() { i.click() }>{icon("upload")}"Load"</button>
            <button hidden=denied("tools:create") class="btn primary" on:click=move |_| dialog.set(Some(json!({})))>{icon("plus")}"Create"</button>
            <input type="file" accept=".json" hidden node_ref=file on:change=load/>
        </div>
        {move || l.state().unwrap_or_else(|| {
            let q = search.get().to_lowercase();
            let rows: Vec<Value> = l.rows().into_iter().filter(|r| s(r, "name").to_lowercase().contains(&q) || s(r, "description").to_lowercase().contains(&q)).collect();
            if rows.is_empty() {
                return view! { <Empty icon_name="tool" text="No Tools Created Yet"/> }.into_any();
            }
            view! { <div class="cards">{rows.into_iter().map(|r| { let a = r.clone(); view! {
                <button class="card" on:click=move |_| dialog.set(Some(a.clone()))><div class="row">{icon("tool")}<h3 class="ellipsis">{s(&r, "name")}</h3></div><p class="desc muted">{s(&r, "description")}</p>{if r["language"] == "javascript" { view! { <span class="chip warn" style="justify-self:start;align-self:flex-start">"To convert to Rust"</span> } } else { view! { <span class="chip" style="justify-self:start;align-self:flex-start">"Rust"</span> } }}</button>
            } }).collect_view()}</div> }.into_any()
        })}
        {move || dialog.get().map(|v| view! { <ToolDialog tool=v on_close=move |changed: bool| { dialog.set(None); if changed { l.reload(); } }/> })}
    }
}

/// Property of the input schema, edited in a grid.
#[derive(Clone, Copy)]
struct Prop {
    key: u32,
    name: RwSignal<String>,
    kind: RwSignal<String>,
    description: RwSignal<String>,
    required: RwSignal<bool>,
}

fn props(schema: &Value, key: StoredValue<u32>) -> Vec<Prop> {
    parsed(schema)
        .as_array()
        .into_iter()
        .flatten()
        .map(|p| {
            key.update_value(|k| *k += 1);
            let kind = Some(s(p, "type"))
                .filter(|k| !k.is_empty())
                .unwrap_or_else(|| "string".into());
            Prop {
                key: key.get_value(),
                name: RwSignal::new(s(p, "property")),
                kind: RwSignal::new(kind),
                description: RwSignal::new(s(p, "description")),
                required: RwSignal::new(p["required"] == true),
            }
        })
        .collect()
}

/// Creation, edition, import, or read-only view of a template.
#[component]
pub fn ToolDialog(
    tool: Value,
    #[prop(optional)] template: bool,
    #[prop(into)] on_close: Callback<bool>,
) -> impl IntoView {
    let t = toasts();
    let nav = StoredValue::new(use_navigate());
    let id = StoredValue::new(if template {
        String::new()
    } else {
        s(&tool, "id")
    });
    let title_of = |k: &str| s(&tool, k);
    let name = RwSignal::new(if template {
        title_of("templateName")
    } else {
        title_of("name")
    });
    let description = RwSignal::new(title_of("description"));
    let icon_src = RwSignal::new(title_of("iconSrc"));
    let func = RwSignal::new(title_of("func"));
    let key = StoredValue::new(0u32);
    let keep = Keep::here();
    let rows = move |v: &Value| keep.with(|| props(v, key));
    let schema = RwSignal::new(props(&tool["schema"], key));
    let (paste, help, as_template) = (
        RwSignal::new(None::<String>),
        RwSignal::new(false),
        RwSignal::new(false),
    );
    let color = StoredValue::new(
        Some(title_of("color"))
            .filter(|c| !c.is_empty())
            .unwrap_or_else(|| "linear-gradient(rgb(124,77,255), rgb(0,188,212))".into()),
    );
    let body = move || {
        let rows: Vec<Value> = schema
            .get_untracked()
            .iter()
            .enumerate()
            .map(|(i, p)| json!({"id": i, "property": p.name.get_untracked().trim(), "type": p.kind.get_untracked(), "description": p.description.get_untracked(), "required": p.required.get_untracked()}))
            .filter(|p| p["property"] != "")
            .collect();
        json!({"name": name.get_untracked().trim(), "description": description.get_untracked(), "color": color.get_value(), "iconSrc": icon_src.get_untracked(), "schema": json!(rows).to_string(), "func": func.get_untracked()})
    };
    let saving = RwSignal::new(false);
    let failure = RwSignal::new(String::new());
    let save = move |_| {
        let (id, b) = (id.get_value(), body());
        // The function is compiled: it takes some seconds.
        failure.set(String::new());
        saving.set(true);
        api::spawn(async move {
            let r = if id.is_empty() {
                api::post("/tools", b).await
            } else {
                api::put(&format!("/tools/{id}"), b).await
            };
            saving.try_set(false);
            match r {
                Ok(_) => {
                    t.ok(if id.is_empty() {
                        "New Tool added"
                    } else {
                        "Tool saved"
                    });
                    if template {
                        nav.with_value(|n| n("/tools", Default::default()));
                    }
                    on_close.run(true);
                }
                Err(e) if !failure.is_disposed() => {
                    failure.set(e.message);
                    // The message is under the code, often out of the window.
                    dom::timeout(60, || {
                        if let Some(m) = document().get_element_by_id("tool-error") {
                            m.scroll_into_view();
                        }
                    });
                }
                Err(e) => t.error(format!("Failed to save Tool: {e}")),
            }
        });
    };
    let remove = move |_| {
        confirm().ask(
            "Delete Tool",
            format!("Delete tool {}?", name.get_untracked()),
            "Delete",
            move || {
                api::spawn(async move {
                    match api::delete(&format!("/tools/{}", id.get_value())).await {
                        Ok(_) => {
                            t.ok("Tool deleted");
                            on_close.run(true);
                        }
                        Err(e) => t.error(format!("Failed to delete Tool: {e}")),
                    }
                });
            },
        );
    };
    let kinds = Signal::derive(|| {
        ["string", "number", "boolean", "date"]
            .map(|k| Opt::new(k, k))
            .to_vec()
    });
    let existing = !id.with_value(String::is_empty);
    let tool_is_old = tool["language"] == "javascript";
    let add = move |_| {
        schema.update(|l| {
            l.extend(rows(
                &json!([{"property": "", "type": "string", "required": false}]),
            ))
        });
    };
    let title = if template {
        "Tool template"
    } else if existing {
        "Edit Tool"
    } else {
        "Add New Tool"
    };
    let row = move |p: Prop| {
        view! {
            <tr><td><Text value=p.name/></td><td style="width:120px"><Select value=p.kind options=kinds label="Type" on_change=move |v| p.kind.set(v)/></td><td><Text value=p.description/></td>
            <td><input type="checkbox" aria-label="Required" prop:checked=move || p.required.get() on:change=move |e| p.required.set(event_target_checked(&e))/></td>
            <td><button class="ib sm danger" type="button" title="Delete" aria-label="Delete" on:click=move |_| schema.update(|l| l.retain(|x| x.key != p.key))>{icon("trash")}</button></td></tr>
        }
    };
    view! {
        <Dialog title=title size="lg" on_close=move |()| on_close.run(false) footer=move || view! {
            {existing.then(|| view! {
                <button hidden=denied("tools:delete") class="btn danger" on:click=remove>"Delete"</button><span class="grow"></span>
                <button hidden=denied("templates:flowexport,templates:toolexport") class="btn outline" on:click=move |_| as_template.set(true)>"Save As Template"</button>
                <button class="btn outline" on:click=move |_| dom::download_json(&format!("{}-CustomTool.json", name.get_untracked()), &body())>"Export"</button>
            })}
            <button hidden=denied("tools:create,tools:update") class="btn primary" disabled=move || name.with(|n| n.trim().is_empty()) || saving.get() || description.with(|d| d.trim().is_empty()) on:click=save>{move || saving.get().then(|| view! { <span class="spin sm"></span> })}{if template { "Use Template" } else if existing { "Save" } else { "Add" }}</button>
        }>
            <Field label="Tool Name" required=true help="Name seen by the model. Use snake_case, e.g. get_weather."><Text value=name placeholder="My New Tool"/></Field>
            <Field label="Tool description" required=true help="Tells the model when to use the tool."><textarea class="input" prop:value=move || description.get() on:input=move |e| description.set(event_target_value(&e))></textarea></Field>
            <div class="row between"><span class="lbl">"Input Schema"</span><span class="row"><button class="btn outline sm" type="button" on:click=move |_| paste.set(Some(String::new()))>"Paste JSON"</button><button class="btn outline sm" type="button" on:click=add>{icon("plus")}"Add Item"</button></span></div>
            <div class="tw"><table><thead><tr><th>"Property"</th><th>"Type"</th><th>"Description"</th><th>"Required"</th><th></th></tr></thead><tbody><For each=move || schema.get() key=|p| p.key children=row/></tbody></table></div>
            <div class="row between"><span class="lbl">"Rust Function"</span><span class="row"><button class="btn text sm" type="button" on:click=move |_| help.set(true)>"How to use Function"</button><button class="btn text sm" type="button" on:click=move |_| func.set(EXAMPLE.into())>"See Example"</button></span></div>
            {(tool_is_old).then(|| view! { <div class="alert">"This tool is written in JavaScript. The workflows only run tools in Rust: rewrite its function, then save. « See Example » shows the form of a tool."</div> })}
            <textarea class="input mono" style="min-height:280px;white-space:pre;overflow:auto" spellcheck="false" aria-label="Rust Function" prop:value=move || func.get() on:input=move |e| func.set(event_target_value(&e)) on:keydown=move |e| tab_key(&e, func)></textarea>
            {move || Some(failure.get()).filter(|f| !f.is_empty()).map(|f| view! { <pre class="json err" id="tool-error" role="alert">{f}</pre> })}
        </Dialog>
        {move || paste.with(Option::is_some).then(|| view! {
            <Dialog title="Paste JSON Schema" on_close=move |()| paste.set(None) footer=move || view! { <button class="btn primary" on:click=move |_| {
                match serde_json::from_str::<Value>(&paste.get_untracked().unwrap_or_default()) {
                    Ok(v) if v.is_array() => { schema.set(rows(&v)); paste.set(None); }
                    _ => t.error("Expected an array: [{\"property\": \"name\", \"type\": \"string\", \"description\": \"…\", \"required\": true}]"),
                }
            }>"Add"</button> }>
                <textarea class="input mono" style="min-height:220px" placeholder="[{\"property\": \"city\", \"type\": \"string\", \"description\": \"Name of the city\", \"required\": true}]" on:input=move |e| paste.update_untracked(|p| *p = Some(event_target_value(&e)))></textarea>
            </Dialog>
        })}
        {move || help.get().then(|| view! {
            <Dialog title="How To Use Function" on_close=move |()| help.set(false)>
                <ul><li>"The code is a Rust file with the function "<code>"pub fn run(input: &Input) -> Result<String>"</code>". It may also return a "<code>"String"</code>" or a "<code>"Json"</code>"."</li>
                <li>"Properties of the schema: "<code>"input.text(\"city\")"</code>", "<code>"input.number(\"count\")"</code>", "<code>"input.flag(\"all\")"</code>", "<code>"input.has(\"unit\")"</code></li>
                <li>"Variables: "<code>"input.var(\"NAME\")?"</code></li><li>"Flow: "<code>"input.flow()[\"sessionId\"].text()"</code>", chatId, chatflowId, input, state"</li>
                <li>"Network: "<code>"get(url)"</code>", "<code>"post(url)"</code>", then "<code>"header, bearer, query, json, body, send()?"</code>". The answer has "<code>"ok()?, json()?, text(), status"</code></li>
                <li>"The standard library of Rust is available. The tool runs in a WebAssembly sandbox, without access to the files nor to the processes of the server."</li>
                <li>"The tool is compiled when it is saved. The computer that runs VibeFlow needs Rust (rustup.rs) with "<code>"rustup target add wasm32-unknown-unknown"</code>"; running a tool does not need it."</li></ul>
            </Dialog>
        })}
        {move || as_template.get().then(|| view! { <TemplateDialog body=json!({"tool": body()}) name=name.get_untracked() on_close=move |()| as_template.set(false)/> })}
    }
}

/// The Tab key indents the code instead of leaving the editor; Escape then Tab leaves it.
fn tab_key(e: &web_sys::KeyboardEvent, code: RwSignal<String>) {
    if e.key() != "Tab" || e.shift_key() {
        return;
    }
    let Some(a) = e
        .target()
        .and_then(|t| t.dyn_into::<web_sys::HtmlTextAreaElement>().ok())
    else {
        return;
    };
    e.prevent_default();
    let (from, to) = (
        a.selection_start().ok().flatten().unwrap_or(0) as usize,
        a.selection_end().ok().flatten().unwrap_or(0) as usize,
    );
    // The positions of the browser count UTF-16 units.
    let mut units: Vec<u16> = a.value().encode_utf16().collect();
    units.splice(from..to.max(from), "    ".encode_utf16());
    code.set(String::from_utf16_lossy(&units));
    let p = from as u32 + 4;
    dom::timeout(0, move || {
        let _ = a.set_selection_range(p, p);
    });
}

// ------------------------------------------------------------------ native tools

#[component]
fn Native(search: RwSignal<String>) -> impl IntoView {
    let l = Loader::new(|| "/tools/native".into());
    let open = RwSignal::new(None::<Value>);
    view! {
        <p class="muted" style="margin-bottom:14px">"Built in VibeFlow. Choose them in the Tools of an Agent node."</p>
        {move || l.state().unwrap_or_else(|| {
            let q = search.get().to_lowercase();
            view! { <div class="cards">{l.rows().into_iter().filter(|r| s(r, "label").to_lowercase().contains(&q) || s(r, "description").to_lowercase().contains(&q)).map(|r| { let a = r.clone(); view! {
                <button class="card" on:click=move |_| open.set(Some(a.clone()))><div class="row">{icon("tool")}<h3 class="ellipsis">{s(&r, "label")}</h3></div><p class="desc muted">{s(&r, "description")}</p><span class="chip mono">{s(&r, "functionName")}</span></button>
            } }).collect_view()}</div> }.into_any()
        })}
        {move || open.get().map(|v| view! { <Dialog title=s(&v, "label") on_close=move |()| open.set(None)><p>{s(&v, "description")}</p>{match v["functions"].as_array() {
            Some(all) => all.iter().map(|f| view! { <h3 class="mono">{s(f, "name")}</h3><p class="muted">{s(f, "description")}</p><pre class="json">{serde_json::to_string_pretty(&f["schema"]).unwrap_or_default()}</pre> }.into_any()).collect_view().into_any(),
            None => view! { <h3>"Parameters"</h3><pre class="json">{serde_json::to_string_pretty(&v["schema"]).unwrap_or_default()}</pre> }.into_any(),
        }}</Dialog> })}
    }
}

// ------------------------------------------------------------------ skills

#[component]
fn Skills(search: RwSignal<String>) -> impl IntoView {
    let t = toasts();
    let l = Loader::new(|| "/skills".into());
    let open = RwSignal::new(None::<String>);
    let busy = RwSignal::new(false);
    let file = NodeRef::<leptos::html::Input>::new();
    let import = StoredValue::new_local(None::<web_sys::File>);
    let send = move |replace: bool| {
        let Some(f) = import.get_value() else { return };
        busy.set(true);
        api::spawn(async move {
            let r = async {
                let form = web_sys::FormData::new().map_err(|_| "Invalid file".to_string())?;
                let _ = form.append_with_blob_and_filename("file", &f, &f.name());
                let _ = form.append_with_str("replace", if replace { "true" } else { "false" });
                api::request("POST", "/skills/import", Body::Form(form))
                    .await
                    .map_err(|e| {
                        if e.status == 409 {
                            "409".into()
                        } else {
                            e.message
                        }
                    })
            }
            .await;
            busy.try_set(false);
            match r {
                Ok(v) => {
                    t.ok(format!("Skill \"{}\" imported", s(&v, "name")));
                    l.reload();
                }
                Err(e) if e == "409" => ASK_REPLACE.with(|a| {
                    if let Some(a) = a.get() {
                        a.run(());
                    }
                }),
                Err(e) => t.error(e),
            }
        });
    };
    ASK_REPLACE.with(|a| {
        a.set(Some(Callback::new(move |()| {
            confirm().ask(
                "Replace skill",
                "A skill with this name already exists. Replace it?",
                "Replace",
                move || send(true),
            )
        })))
    });
    let choose = move |e: web_sys::Event| {
        if let Some(f) = dom::chosen_files(&e).into_iter().next() {
            import.set_value(Some(f));
            send(false);
        }
    };
    let restore = move |_| {
        api::spawn(async move {
            match api::post("/skills/restore-native", json!({})).await {
                Ok(_) => {
                    t.ok("Native skills restored");
                    l.reload();
                }
                Err(e) => t.error(e),
            }
        });
    };
    let card = move |r: Value| {
        let id = StoredValue::new(s(&r, "id"));
        let name = StoredValue::new(s(&r, "name"));
        let on = RwSignal::new(r["enabled"] == true);
        let missing = r["available"] == false;
        let toggle = move |b: bool| {
            on.set(b);
            api::spawn(async move {
                if let Err(e) = api::patch(
                    &format!("/skills/{}", id.get_value()),
                    json!({"enabled": b}),
                )
                .await
                {
                    on.set(!b);
                    t.error(e);
                }
            });
        };
        let remove = move |_| {
            confirm().ask(
                "Delete",
                format!(
                    "Delete skill \"{}\"? Agents using it will run without it.",
                    name.get_value()
                ),
                "Delete",
                move || {
                    api::spawn(async move {
                        match api::delete(&format!("/skills/{}", id.get_value())).await {
                            Ok(_) => l.reload(),
                            Err(e) => t.error(e),
                        }
                    });
                },
            );
        };
        view! {
            <div class="card">
                <div class="row"><h3 class="grow ellipsis" title=name.get_value()>{name.get_value()}</h3><Switch checked=on disabled=denied("skills:manage") label="Enabled" on_change=toggle/></div>
                <p class="desc muted grow">{s(&r, "description")}</p>
                <div class="row wrap"><span class="chip">{s(&r, "source")}</span>{(r["has_scripts"] == true).then(|| view! { <span class="chip warn">"scripts"</span> })}{missing.then(|| view! { <span class="chip bad">"Files missing"</span> })}<span class="small muted grow">{format!("{} files", r["file_count"].as_u64().unwrap_or(0))}</span>
                    <button class="ib sm" title="View" aria-label="View" on:click=move |_| open.set(Some(id.get_value()))>{icon("eye")}</button>
                    <a class="ib sm" title="Export" aria-label="Export" download="" href=format!("/api/v1/skills/{}/export", id.get_value()) rel="external">{icon("download")}</a>
                    <button hidden=denied("skills:manage") class="ib sm danger" title="Delete" aria-label="Delete" on:click=remove>{icon("trash")}</button></div>
            </div>
        }
    };
    view! {
        <div class="row end" style="margin-bottom:14px">
            <button hidden=denied("skills:manage") class="btn outline" on:click=restore>{icon("refresh")}"Restore native skills"</button>
            <button hidden=denied("skills:manage") class="btn primary" disabled=move || busy.get() on:click=move |_| if let Some(i) = file.get_untracked() { i.click() }>{icon("upload")}"Import a skill"</button>
            <input type="file" accept=".zip,.skill" hidden node_ref=file on:change=choose/>
        </div>
        {move || l.state().unwrap_or_else(|| {
            let q = search.get().to_lowercase();
            let rows: Vec<Value> = l.rows().into_iter().filter(|r| s(r, "name").to_lowercase().contains(&q) || s(r, "description").to_lowercase().contains(&q)).collect();
            if rows.is_empty() {
                return view! { <Empty icon_name="book" text="No skills yet. Import a .zip or .skill archive"/> }.into_any();
            }
            view! { <div class="cards">{rows.into_iter().map(card).collect_view()}</div> }.into_any()
        })}
        {move || open.get().map(|id| view! { <SkillView id=id on_close=move |()| open.set(None)/> })}
    }
}

thread_local! {
    /// Question shown when the server reports an existing skill; set by the Skills tab.
    static ASK_REPLACE: std::cell::Cell<Option<Callback<()>>> = const { std::cell::Cell::new(None) };
}

#[component]
fn SkillView(id: String, #[prop(into)] on_close: Callback<()>) -> impl IntoView {
    let l = Loader::new(move || format!("/skills/{id}"));
    let title = Signal::derive(move || {
        l.data.with(|d| {
            d.as_ref()
                .map(|d| s(d, "name"))
                .unwrap_or_else(|| "Skill".into())
        })
    });
    view! {
        <Dialog title=title size="lg" on_close=on_close>
            {move || l.data.with(Option::is_none).then(loading)}
            {move || l.data.get().map(|d| view! {
                <p class="muted">{s(&d, "description")}</p>
                <div class="row wrap">{[("Version", "version"), ("License", "license"), ("Source", "source")].into_iter().filter(|(_, k)| !s(&d, k).is_empty()).map(|(n, k)| view! { <span class="chip">{format!("{n}: {}", s(&d, k))}</span> }).collect_view()}</div>
                <details class="acc"><summary>"Files"</summary><div>{d["files"].as_array().into_iter().flatten().map(|f| view! { <div class="row between small"><span class="mono">{s(f, "path")}</span><span class="muted">{format!("{:.1} kB", f["size"].as_f64().unwrap_or(0.0) / 1024.0)}</span></div> }).collect_view()}</div></details>
                <div class="arr"><Markdown text=s(&d, "content")/></div>
            })}
        </Dialog>
    }
}
