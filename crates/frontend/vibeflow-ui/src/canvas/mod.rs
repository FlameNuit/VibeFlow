//! Agentflow editor and read-only view of a marketplace template.

mod analytics;
mod config;
mod dialogs;
mod followups;
mod generate;
mod graph;
pub mod inputs;
mod messages;
mod observe;
mod pane;
mod share;
mod speech;
mod voice;

use crate::auth::denied;
use crate::chat::FlowChat;
use crate::folders::{FolderField, HERE};
use crate::ui::{Dialog, Field, Switch, Text, confirm, icon, loading, node_badge, s, toasts};
use crate::{api, dom};
use config::ConfigDialog;
pub use dialogs::TemplateDialog;
use dialogs::{ApiDialog, CONFIGURE, ScheduleLogs};
use generate::Generate;
use graph::{Editor, descriptor};
use inputs::{Help, Host, Params, Scope};
use leptos::ev::PointerEvent;
use leptos::prelude::*;
use leptos_router::hooks::{use_navigate, use_params_map};
use messages::{LeadsDialog, MessagesDialog};
use observe::Observatory;
use pane::{Pane, Surface, is_outdated, refresh_fields, sync_nodes};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use vibeflow_flow_model::agentflow::{adapt_tools, init_node};
use vibeflow_flow_model::{FlowData, Position};
use wasm_bindgen::JsCast;

/// Names of the workspace variables, for the variable list of the fields.
fn load_vars() -> RwSignal<Vec<String>> {
    let vars = RwSignal::new(vec![]);
    api::spawn(async move {
        if let Ok(v) = api::get("/variables").await {
            vars.try_set(
                v.as_array()
                    .into_iter()
                    .flatten()
                    .map(|v| s(v, "name"))
                    .collect::<Vec<_>>(),
            );
        }
    });
    vars
}

#[component]
pub fn CanvasPage() -> impl IntoView {
    let id = use_params_map()
        .with_untracked(|p| p.get("id"))
        .unwrap_or_default();
    let ready = RwSignal::new(None::<Result<(Vec<Value>, Option<Value>), String>>);
    let wanted = id.clone();
    api::spawn(async move {
        let r = async {
            let nodes = api::get("/nodes")
                .await?
                .as_array()
                .cloned()
                .unwrap_or_default();
            let flow = if wanted.is_empty() {
                None
            } else {
                Some(api::get(&format!("/chatflows/{wanted}")).await?)
            };
            Ok::<_, api::ApiError>((nodes, flow))
        };
        ready.try_set(Some(r.await.map_err(|e| e.message)));
    });
    move || {
        match ready.get() {
        None => loading().into_any(),
        Some(Err(e)) => view! { <div class="auth"><form><div class="alert bad">{e}</div><a href="/agentflows">"Back to Agentflows"</a></form></div> }.into_any(),
        Some(Ok((nodes, flow))) => view! { <Canvas nodes=nodes saved=flow/> }.into_any(),
    }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Panel {
    None,
    Menu,
    Save,
    Config,
    Messages,
    Leads,
    Api,
    Template,
    Schedule,
    Generate,
}

#[component]
fn Canvas(nodes: Vec<Value>, saved: Option<Value>) -> impl IntoView {
    let t = toasts();
    let nav = use_navigate();
    let catalog = StoredValue::new(nodes);
    let row = RwSignal::new(saved.clone().unwrap_or(Value::Null));
    let flow_id = Signal::derive(move || row.with(|r| s(r, "id")));
    let name = RwSignal::new(
        saved
            .as_ref()
            .map(|f| s(f, "name"))
            .unwrap_or_else(|| "Untitled agentflow".into()),
    );

    // A template or a duplicated flow is handed over by the previous page.
    let handed = dom::store_get("duplicatedFlowData").filter(|_| saved.is_none());
    dom::store_set("duplicatedFlowData", "");
    let imported = handed.is_some();
    let mut start = match saved
        .as_ref()
        .map(|f| s(f, "flowData"))
        .or(handed)
        .map(|t| FlowData::parse(&t))
    {
        Some(Ok(f)) => f,
        Some(Err(e)) => {
            t.error(format!("This flow cannot be read: {e}"));
            FlowData::default()
        }
        None => {
            let mut f = FlowData::default();
            if let Some(c) =
                catalog.with_value(|c| c.iter().find(|n| n["name"] == "startAgentflow").cloned())
            {
                f.nodes.push(init_node(
                    &descriptor(&c),
                    "startAgentflow_0",
                    Position { x: 100.0, y: 100.0 },
                ));
            }
            f
        }
    };
    catalog.with_value(|c| refresh_fields(&mut start, c));
    let moved = adapt(&mut start);
    let ed = Editor::new(start, false);
    ed.dirty.set(imported || moved);
    let surface = Surface::new(ed, catalog);
    let panel = RwSignal::new(Panel::None);
    let (palette, chat, issues) = (
        RwSignal::new(false),
        RwSignal::new(false),
        RwSignal::new(None::<Vec<Value>>),
    );
    let saving = RwSignal::new(false);
    dom::timeout(150, move || surface.fit());

    let folder = RwSignal::new(dom::store_get(HERE).unwrap_or_default());
    let save_as = {
        let nav = nav.clone();
        Callback::new(move |()| {
            let title = name.get_untracked().trim().to_string();
            if title.is_empty() || saving.get_untracked() {
                return;
            }
            saving.set(true);
            let id = flow_id.get_untracked();
            let sent = ed.flow.get_untracked();
            let mut body =
                json!({"name": title, "flowData": ed.document().to_json(), "type": "AGENTFLOW"});
            if id.is_empty() {
                body["folderId"] = json!(folder.get_untracked());
            }
            let nav = nav.clone();
            api::spawn(async move {
                let r = if id.is_empty() {
                    api::post("/chatflows", body).await
                } else {
                    api::put(&format!("/chatflows/{id}"), body).await
                };
                saving.try_set(false);
                match r {
                    Ok(f) => {
                        // A change made during the request is still to be saved.
                        if ed.flow.with_untracked(|f| *f == sent) {
                            ed.dirty.set(false);
                        }
                        panel.set(Panel::None);
                        t.ok("Agentflow saved");
                        let new = s(&f, "id");
                        row.set(f);
                        if id.is_empty() {
                            nav(
                                &format!("/v2/agentcanvas/{new}"),
                                leptos_router::NavigateOptions {
                                    replace: true,
                                    ..Default::default()
                                },
                            );
                        }
                    }
                    Err(e) => t.error(format!("Failed to save Agentflow: {e}")),
                }
            });
        })
    };
    let save = move || {
        if flow_id.with_untracked(String::is_empty) {
            panel.set(Panel::Save)
        } else {
            save_as.run(())
        }
    };

    dom::on_window("beforeunload", move |e| {
        if ed.dirty.get_untracked() {
            e.prevent_default();
        }
    });
    dom::on_window("keydown", move |e| {
        let k: &web_sys::KeyboardEvent = e.unchecked_ref();
        let ctrl = k.ctrl_key() || k.meta_key();
        let key = k.key().to_lowercase();
        if ctrl && key == "s" {
            e.prevent_default();
            return save();
        }
        if dom::is_editable(&e)
            || ed.editing.with_untracked(Option::is_some)
            || panel.get_untracked() != Panel::None
        {
            return;
        }
        match (ctrl, key.as_str()) {
            (true, "z") => ed.step(!k.shift_key()),
            (true, "y") => ed.step(false),
            (true, "a") => ed.selected.set(
                ed.flow
                    .with_untracked(|f| f.nodes.iter().map(|n| n.id.clone()).collect()),
            ),
            (false, "delete" | "backspace") => ed.delete_selection(),
            (false, "escape") if palette.get_untracked() => palette.set(false),
            (false, "escape") => ed.selected.set(HashSet::new()),
            _ => return,
        }
        e.prevent_default();
    });
    let copy = move |e: web_sys::Event, cut: bool| {
        let selected_text = dom::window()
            .get_selection()
            .ok()
            .flatten()
            .is_some_and(|s| !s.is_collapsed());
        if dom::is_editable(&e) || ed.editing.with_untracked(Option::is_some) || selected_text {
            return;
        }
        if let (Some(v), Some(d)) = (
            ed.copied(),
            e.unchecked_ref::<web_sys::ClipboardEvent>()
                .clipboard_data(),
        ) {
            let _ = d.set_data("text/plain", &v.to_string());
            e.prevent_default();
            if cut {
                ed.delete_selection();
            }
        }
    };
    dom::on_window("copy", move |e| copy(e, false));
    dom::on_window("cut", move |e| copy(e, true));
    dom::on_window("paste", move |e| {
        if dom::is_editable(&e) || ed.editing.with_untracked(Option::is_some) {
            return;
        }
        let text = e
            .unchecked_ref::<web_sys::ClipboardEvent>()
            .clipboard_data()
            .and_then(|d| d.get_data("text/plain").ok())
            .unwrap_or_default();
        let Ok(v) = serde_json::from_str::<Value>(&text) else {
            return;
        };
        if v["nodes"].is_array() && v["edges"].is_array() {
            e.prevent_default();
            if v["vibeflowSelection"] == true {
                ed.paste(&v)
            } else {
                load(ed, surface, &text)
            }
        }
    });

    let watching = RwSignal::new(false);
    let validate = move |_| {
        if issues.with_untracked(Option::is_some) {
            return issues.set(None);
        }
        api::spawn(async move {
            match api::post(
                "/agentflowv2-generator/validate",
                serde_json::to_value(ed.document()).unwrap_or_default(),
            )
            .await
            {
                Ok(v) => match v.as_array().cloned().unwrap_or_default() {
                    l if l.is_empty() => t.ok("No issues found in your flow!"),
                    l => {
                        chat.set(false);
                        watching.set(false);
                        issues.set(Some(l));
                    }
                },
                Err(e) => t.error(e),
            }
        });
    };
    let file = NodeRef::<leptos::html::Input>::new();
    let open_file = move |e: web_sys::Event| {
        if let Some(f) = dom::chosen_files(&e).into_iter().next() {
            api::spawn(async move { load(ed, surface, &dom::file_text(&f).await) });
        }
    };
    let duplicate = move |()| {
        dom::store_set("duplicatedFlowData", &ed.document().to_json());
        let _ = dom::window().open_with_url_and_target("/v2/agentcanvas", "_blank");
        panel.set(Panel::None);
    };
    let delete = {
        let nav = nav.clone();
        move |_| {
            panel.set(Panel::None);
            let nav = nav.clone();
            confirm().ask(
                "Delete",
                format!("Delete agentflow {}?", name.get_untracked()),
                "Delete",
                move || {
                    let (id, nav) = (flow_id.get_untracked(), nav.clone());
                    api::spawn(async move {
                        let r = if id.is_empty() {
                            Ok(Value::Null)
                        } else {
                            api::delete(&format!("/chatflows/{id}")).await
                        };
                        match r {
                            Ok(_) => {
                                ed.dirty.set(false);
                                nav("/agentflows", Default::default());
                            }
                            Err(e) => t.error(e),
                        }
                    });
                },
            );
        }
    };
    let back = {
        let nav = nav.clone();
        move |_| {
            if ed.dirty.get_untracked() {
                let nav = nav.clone();
                confirm().ask(
                    "Unsaved changes",
                    "Leave the editor and lose the changes that are not saved?",
                    "Leave",
                    move || {
                        ed.dirty.set(false);
                        nav("/agentflows", Default::default());
                    },
                );
            } else {
                nav("/agentflows", Default::default());
            }
        }
    };
    let starts_with = move |kind: &'static str| {
        Memo::new(move |_| {
            row.with(|r| {
                FlowData::parse(&s(r, "flowData")).ok().and_then(|f| {
                    f.start_node()
                        .map(|n| n.input_str("startInputType") == kind)
                })
            })
            .unwrap_or(false)
        })
    };
    let (scheduled, hooked) = (starts_with("scheduleInput"), starts_with("webhookTrigger"));
    let outdated = Memo::new(move |_| {
        ed.flow
            .with(|f| catalog.with_value(|c| f.nodes.iter().any(|n| is_outdated(n, c))))
    });
    let status = Callback::new(move |(node, st, err): (String, String, String)| {
        if node.is_empty() {
            ed.status.set(HashMap::new());
        } else {
            ed.status.update(|m| {
                m.insert(node, (st, err));
            });
        }
    });
    let generated = Callback::new(move |l: Vec<Value>| {
        panel.set(Panel::None);
        if !l.is_empty() {
            chat.set(false);
            watching.set(false);
            issues.set(Some(l));
        }
    });
    let vars = load_vars();
    let delete = StoredValue::new(delete);

    view! {
        <div class="cv">
            <div class="bar">
                <button class="ib tone save" title="Back" aria-label="Back" on:click=back>{icon("back")}</button>
                <Title name=name dirty=ed.dirty/>
                <span class="grow"></span>
                {move || scheduled.get().then(|| view! { <ScheduleSwitch flow_id=flow_id row=row/><button class="ib" title="Schedule history" aria-label="Schedule history" on:click=move |_| panel.set(Panel::Schedule)>{icon("clock")}</button> })}
                <button class="ib tone blue" title="API Endpoint" aria-label="API Endpoint" on:click=move |_| if flow_id.with_untracked(String::is_empty) { t.warn("Save the agentflow first") } else { panel.set(Panel::Api) }>{icon("code")}</button>
                <button hidden=denied("agentflows:create,agentflows:update") class="ib tone save" title="Save Agentflow (Ctrl+S)" aria-label="Save Agentflow" disabled=move || saving.get() on:click=move |_| save()>{move || if saving.get() { view! { <span class="spin sm"></span> }.into_any() } else { icon("save").into_any() }}</button>
                <div style="position:relative">
                    <button class="ib tone gray" title="Settings" aria-label="Settings" on:click=move |_| panel.update(|p| *p = if *p == Panel::Menu { Panel::None } else { Panel::Menu })>{icon("settings")}</button>
                    <Show when=move || panel.get() == Panel::Menu>
                        <div style="position:fixed;inset:0;z-index:50" on:click=move |_| panel.set(Panel::None)></div>
                        <div class="menu" style="right:0;top:46px;width:240px;max-height:calc(100vh - 80px)">
                            <Show when=move || !flow_id.with(String::is_empty)>
                                <button class="opt" on:click=move |_| panel.set(Panel::Messages)>{icon("chat")}" View Messages"</button>
                                <button class="opt" on:click=move |_| panel.set(Panel::Leads)>{icon("users")}" View Leads"</button>
                                <button hidden=denied(CONFIGURE) class="opt" on:click=move |_| panel.set(Panel::Config)>{icon("settings")}" Configuration"</button>
                                <a class="opt" style="display:block;padding:8px 10px;color:inherit" href=move || format!("/executions?agentflowId={}", flow_id.get())>{icon("list")}" View Executions"</a>
                                <button hidden=denied("templates:flowexport") class="opt" on:click=move |_| panel.set(Panel::Template)>{icon("store")}" Save As Template"</button>
                            </Show>
                            <button class="opt" on:click=move |_| duplicate(())>{icon("copy")}" Duplicate Agentflow"</button>
                            <button class="opt" on:click=move |_| { panel.set(Panel::None); if let Some(i) = file.get_untracked() { i.click(); } }>{icon("upload")}" Load Agentflow"</button>
                            <button class="opt" on:click=move |_| { panel.set(Panel::None); export(&name.get_untracked(), &ed.document()); }>{icon("download")}" Export Agentflow"</button>
                            <button hidden=denied("agentflows:delete") class="opt err" on:click=move |_| delete.with_value(|d| d(()))>{icon("trash")}" Delete Agentflow"</button>
                        </div>
                    </Show>
                </div>
                <input type="file" accept=".json" hidden node_ref=file on:change=open_file/>
            </div>
            <Pane s=surface>
                <div class="fabs" style="left:16px;top:16px">
                    <button class="fab" title="Add Node" aria-label="Add Node" aria-expanded=move || palette.get().to_string() on:click=move |_| palette.update(|p| *p = !*p)>{move || if palette.get() { icon("minus").into_any() } else { icon("plus").into_any() }}</button>
                    <button class="fab violet" title="Generate an agentflow" aria-label="Generate an agentflow" on:click=move |_| panel.set(Panel::Generate)>{icon("sparkles")}</button>
                    <Show when=move || outdated.get()><button class="fab teal" title="Sync Nodes" aria-label="Sync Nodes" on:click=move |_| catalog.with_value(|c| sync_nodes(ed, c))>{icon("refresh")}</button></Show>
                </div>
                <div class="fabs" style="right:16px;top:16px">
                    <Show when=move || hooked.get()><button class="fab" title="Listen to the webhook" aria-label="Listen to the webhook" on:click=move |_| { issues.set(None); chat.set(false); watching.update(|w| *w = !*w); }>{icon("bolt")}</button></Show>
                    <button class="fab teal" title="Validate Nodes" aria-label="Validate Nodes" on:click=validate>{icon("checklist")}</button>
                    <button class="fab violet" title="Test the agentflow" aria-label="Test the agentflow" on:click=move |_| { issues.set(None); watching.set(false); chat.update(|c| *c = !*c); }>{move || if chat.get() { icon("x").into_any() } else { icon("chat").into_any() }}</button>
                </div>
                <Show when=move || palette.get()><Palette catalog=catalog surface=surface/></Show>
                {move || issues.get().map(|l| view! { <Issues list=l ed=ed/> })}
                <Show when=move || watching.get() && hooked.get()><Observatory flow_id=flow_id.get_untracked() row=row on_status=status on_close=move |()| watching.set(false)/></Show>
                <Show when=move || chat.get()>
                    <div class="pop chatpop">
                        {move || if flow_id.with(String::is_empty) {
                            view! { <div class="empty">{icon("save")}<p>"Save the agentflow to test it"</p><button class="btn primary" on:click=move |_| save()>"Save"</button></div> }.into_any()
                        } else {
                            view! {
                                {move || ed.dirty.get().then(|| view! { <div class="alert row" style="margin:10px 10px 0"><span class="grow small">"The test runs the last saved version."</span><button class="btn outline sm" on:click=move |_| save()>"Save"</button></div> })}
                                <FlowChat flow_id=flow_id.get() public=false on_status=status/>
                            }.into_any()
                        }}
                    </div>
                </Show>
            </Pane>
        </div>
        {move || ed.editing.get().map(|id| view! { <EditNode id=id ed=ed catalog=catalog flow_id=flow_id vars=vars/> })}
        {move || match panel.get() {
            Panel::Save => view! {
                <Dialog title="Save New Agentflow" size="sm" on_close=move |()| panel.set(Panel::None) footer=move || view! { <button class="btn primary" disabled=move || name.with(|n| n.trim().is_empty()) || saving.get() on:click=move |_| save_as.run(())>"Save"</button> }>
                    <form on:submit=move |e| { e.prevent_default(); save_as.run(()); }><Field label="Name" required=true><Text value=name placeholder="My new agentflow"/></Field></form>
                    <FolderField value=folder/>
                </Dialog>
            }.into_any(),
            Panel::Config => view! { <ConfigDialog row=row on_close=move |()| panel.set(Panel::None)/> }.into_any(),
            Panel::Messages => view! { <MessagesDialog flow=flow_id.get_untracked() on_close=move |()| panel.set(Panel::None)/> }.into_any(),
            Panel::Leads => view! { <LeadsDialog flow=flow_id.get_untracked() on_close=move |()| panel.set(Panel::None)/> }.into_any(),
            Panel::Api => view! { <ApiDialog row=row on_close=move |()| panel.set(Panel::None)/> }.into_any(),
            Panel::Template => view! { <TemplateDialog body=json!({"chatflowId": flow_id.get_untracked()}) name=name.get_untracked() on_close=move |()| panel.set(Panel::None)/> }.into_any(),
            Panel::Schedule => view! { <ScheduleLogs id=flow_id.get_untracked() on_close=move |()| panel.set(Panel::None)/> }.into_any(),
            Panel::Generate => view! { <Generate ed=ed surface=surface catalog=catalog flow_id=flow_id vars=vars on_close=move |()| panel.set(Panel::None) on_done=generated/> }.into_any(),
            Panel::None | Panel::Menu => ().into_any(),
        }}
    }
}

/// Tools chosen in a flow of the original program: see `adapt_tools`.
fn adapt(flow: &mut FlowData) -> bool {
    let moved = adapt_tools(flow);
    if !moved.is_empty() {
        toasts().ok(format!(
            "Tools of the original program adapted: {}",
            moved.join(", ")
        ));
    }
    !moved.is_empty()
}

/// Replaces the graph by the content of a file, as one undoable step.
fn load(ed: Editor, surface: Surface, text: &str) {
    match FlowData::parse(text) {
        Ok(mut f) if !f.nodes.is_empty() => {
            adapt(&mut f);
            ed.change(|old| *old = f);
            ed.selected.set(HashSet::new());
            dom::timeout(150, move || surface.fit());
        }
        Ok(_) => toasts().error("This file contains no node"),
        Err(e) => toasts().error(format!("This file is not an agentflow: {e}")),
    }
}

/// File that can be shared: no credential nor secret value.
pub fn export(name: &str, flow: &FlowData) {
    let mut f = flow.clone();
    for n in &mut f.nodes {
        let secret: Vec<String> = n
            .data
            .input_params
            .iter()
            .filter(|p| p.param_type == "password")
            .map(|p| p.name.clone())
            .collect();
        n.data.inputs.retain(|k, _| !secret.contains(k));
        n.data.extra.remove("credential");
        n.data.inputs.values_mut().for_each(strip_credentials);
        n.data.inputs.remove("FLOWISE_CREDENTIAL_ID");
    }
    f.viewport = None;
    dom::download_json(
        &format!("{name} Agentflow.json"),
        &json!({"nodes": f.nodes, "edges": f.edges}),
    );
}

fn strip_credentials(v: &mut Value) {
    match v {
        Value::Object(m) => {
            m.remove("FLOWISE_CREDENTIAL_ID");
            m.remove("credential");
            m.values_mut().for_each(strip_credentials);
        }
        Value::Array(a) => a.iter_mut().for_each(strip_credentials),
        _ => {}
    }
}

#[component]
fn Title(name: RwSignal<String>, dirty: RwSignal<bool>) -> impl IntoView {
    let draft = RwSignal::new(None::<String>);
    let accept = move || {
        if let Some(d) = draft
            .get_untracked()
            .map(|d| d.trim().to_string())
            .filter(|d| !d.is_empty())
            && d != name.get_untracked()
        {
            name.set(d);
            dirty.set(true);
        }
        draft.set(None);
    };
    move || {
        if draft.with(Option::is_some) {
            view! {
                <input class="input" style="max-width:320px" aria-label="Agentflow name" autofocus prop:value=draft.get_untracked().unwrap_or_default() on:input=move |e| draft.update_untracked(|d| *d = Some(event_target_value(&e)))
                    on:keydown=move |e| match e.key().as_str() { "Enter" => accept(), "Escape" => draft.set(None), _ => {} }/>
                <button class="ib" aria-label="Save name" on:click=move |_| accept()>{icon("check")}</button>
                <button class="ib" aria-label="Cancel" on:click=move |_| draft.set(None)>{icon("x")}</button>
            }
            .into_any()
        } else {
            view! {
                <h2 class="ellipsis">{move || dirty.get().then(|| view! { <span title="Unsaved changes" style="color:var(--orange)">"* "</span> })}{move || name.get()}</h2>
                <button class="ib" title="Edit name" aria-label="Edit name" on:click=move |_| draft.set(Some(name.get_untracked()))>{icon("edit")}</button>
            }
            .into_any()
        }
    }
}

#[component]
fn ScheduleSwitch(flow_id: Signal<String>, row: RwSignal<Value>) -> impl IntoView {
    let t = toasts();
    let on = RwSignal::new(false);
    Effect::new(move |_| {
        // The saved start node may have changed the schedule.
        row.track();
        let id = flow_id.get();
        api::spawn(async move {
            if let Ok(v) = api::get(&format!("/chatflows/{id}/schedule/status")).await {
                on.try_set(v["enabled"] == true);
            }
        });
    });
    let change = move |b: bool| {
        api::spawn(async move {
            match api::patch(
                &format!("/chatflows/{}/schedule/enabled", flow_id.get_untracked()),
                json!({"enabled": b}),
            )
            .await
            {
                Ok(v) => {
                    on.set(v["enabled"] == true);
                    t.ok(if b {
                        "Schedule enabled"
                    } else {
                        "Schedule paused"
                    });
                }
                Err(e) => {
                    on.set(!b);
                    t.error(e);
                }
            }
        });
    };
    view! { <span class="row"><span class="small">{move || if on.get() { "Scheduled" } else { "Paused" }}</span><Switch checked=on label="Schedule" on_change=change/></span> }
}

/// Nodes of the catalogue, added by a click or by dragging.
#[component]
fn Palette(catalog: StoredValue<Vec<Value>>, surface: Surface) -> impl IntoView {
    let search = RwSignal::new(String::new());
    let ghost = RwSignal::new(None::<(String, i32, i32)>);
    let pressed = StoredValue::new(None::<(String, i32, i32)>);
    dom::on_window("pointermove", move |e| {
        let e: &PointerEvent = e.unchecked_ref();
        if let Some((n, x, y)) = pressed.get_value()
            && (ghost.with_untracked(Option::is_some)
                || f64::from(e.client_x() - x).hypot(f64::from(e.client_y() - y)) > 5.0)
        {
            ghost.set(Some((n, e.client_x(), e.client_y())));
        }
    });
    dom::on_window("pointerup", move |e| {
        let e: &PointerEvent = e.unchecked_ref();
        let Some((name, ..)) = pressed.try_update_value(Option::take).flatten() else {
            return;
        };
        if ghost.with_untracked(Option::is_some) {
            ghost.set(None);
            // Dropped on the list: nothing to add.
            let on_list = dom::document()
                .element_from_point(e.client_x() as f32, e.client_y() as f32)
                .and_then(|x| x.closest(".pal").ok().flatten())
                .is_some();
            if !on_list {
                surface.add(&name, Some((e.client_x(), e.client_y())));
            }
        } else {
            surface.add(&name, None);
        }
    });
    let items = move || {
        let q = search.get().to_lowercase();
        catalog.with_value(|c| {
            c.iter()
                .filter(|n| n["category"] == "Agent Flows" && n["supported"] != false)
                .filter(|n| {
                    q.is_empty()
                        || s(n, "label").to_lowercase().contains(&q)
                        || s(n, "description").to_lowercase().contains(&q)
                })
                .cloned()
                .collect::<Vec<_>>()
        })
    };
    view! {
        <div class="pop pal">
            <div style="padding:12px"><h3 style="margin-bottom:8px">"Add Nodes"</h3><input class="input" type="search" placeholder="Search nodes" aria-label="Search nodes" on:input=move |e| search.set(event_target_value(&e))/></div>
            <div class="list">
                {move || items().into_iter().map(|n| {
                    let (a, b) = (s(&n, "name"), s(&n, "name"));
                    view! {
                        <button class="it" on:pointerdown=move |e| { e.prevent_default(); pressed.set_value(Some((a.clone(), e.client_x(), e.client_y()))); } on:keydown=move |e| if e.key() == "Enter" { surface.add(&b, None); }>
                            {node_badge(&s(&n, "name"), false)}<span><b>{s(&n, "label")}</b><br/><span class="small muted">{s(&n, "description")}</span></span>
                        </button>
                    }
                }).collect_view()}
            </div>
        </div>
        {move || ghost.get().map(|(n, x, y)| view! { <div class="ghost" style=format!("left:{x}px;top:{y}px")>{node_badge(&n, false)}</div> })}
    }
}

#[component]
fn Issues(list: Vec<Value>, ed: Editor) -> impl IntoView {
    view! {
        <div class="pop issues">
            <h3>{format!("Checklist ({})", list.len())}</h3>
            {list.into_iter().map(|i| {
                let id = s(&i, "id");
                view! {
                    <button class="card" style="min-height:0;padding:10px;margin-top:10px;width:100%" on:click=move |_| if ed.flow.with_untracked(|f| f.node(&id).is_some()) { ed.selected.set(HashSet::from([id.clone()])); ed.editing.set(Some(id.clone())); }>
                        <span class="row">{node_badge(&s(&i, "name"), true)}<b>{s(&i, "label")}</b></span>
                        {i["issues"].as_array().into_iter().flatten().map(|x| view! { <span class="alert small" style="padding:6px 9px">{x.as_str().unwrap_or("").to_string()}</span> }).collect_view()}
                    </button>
                }
            }).collect_view()}
        </div>
    }
}

#[component]
fn EditNode(
    id: String,
    ed: Editor,
    catalog: StoredValue<Vec<Value>>,
    flow_id: Signal<String>,
    vars: RwSignal<Vec<String>>,
) -> AnyView {
    let Some(node) = ed.flow.with_untracked(|f| f.node(&id).cloned()) else {
        return ().into_any();
    };
    let key = StoredValue::new(id);
    let before = StoredValue::new(ed.flow.get_untracked());
    let data = RwSignal::new(node.data.clone());
    let set = Callback::new(move |(k, v): (String, Value)| {
        data.update(|d| {
            d.inputs.insert(k, v);
        });
        ed.set_data(&key.get_value(), data.get_untracked());
    });
    let close = move |()| {
        // The whole visit of the dialog is one step of Undo.
        let b = before.get_value();
        if ed.flow.with_untracked(|f| *f != b) {
            ed.remember(b);
        }
        ed.editing.set(None);
    };
    let params = StoredValue::new(node.data.input_params.clone());
    let values = Signal::derive(move || data.with(|d| d.inputs.clone()));
    let scope = Scope::new(values, set, params);
    let host = Host {
        flow: ed.flow.into(),
        node: key,
        component: StoredValue::new(node.data.name.clone()),
        flow_id,
        catalog,
        vars: vars.into(),
    };
    let rename = move |e| {
        let v = event_target_value(&e);
        if !v.trim().is_empty() {
            data.update(|d| d.label = v.trim().to_string());
            ed.set_data(&key.get_value(), data.get_untracked());
        }
    };
    view! {
        <Dialog title=Signal::derive(move || data.with(|d| d.label.clone())) on_close=close footer=move || view! { <button class="btn primary" on:click=move |_| close(())>"Done"</button> }>
            <div class="row">{node_badge(&node.data.name, false)}<input class="input" aria-label="Node name" prop:value=node.data.label.clone() on:change=rename/><Help text=node.data.description.clone()/></div>
            {params.with_value(|p| p.is_empty()).then(|| view! { <p class="muted">"This node has no parameter."</p> })}
            <Params params=params scope=scope host=host/>
        </Dialog>
    }
    .into_any()
}

// ------------------------------------------------------------------ template

/// Read-only view of a marketplace template.
#[component]
pub fn TemplatePage() -> impl IntoView {
    let id = use_params_map()
        .with_untracked(|p| p.get("id"))
        .unwrap_or_default();
    let found = RwSignal::new(None::<Option<Value>>);
    let nav = use_navigate();
    api::spawn(async move {
        let mut all = vec![];
        for p in ["/marketplaces/templates", "/marketplaces/custom"] {
            all.extend(
                api::get(p)
                    .await
                    .ok()
                    .and_then(|v| v.as_array().cloned())
                    .unwrap_or_default(),
            );
        }
        found.try_set(Some(all.into_iter().find(|t| t["id"] == id.as_str())));
    });
    move || {
        match found.get() {
        None => loading().into_any(),
        Some(None) => view! { <div class="auth"><form><p>"Template not found"</p><a href="/marketplaces">"Back to Marketplaces"</a></form></div> }.into_any(),
        Some(Some(t)) => {
            let text = s(&t, "flowData");
            let ed = Editor::new(FlowData::parse(&text).unwrap_or_default(), true);
            let surface = Surface::new(ed, StoredValue::new(vec![]));
            dom::timeout(150, move || surface.fit());
            let nav = nav.clone();
            view! {
                <div class="cv">
                    <div class="bar">
                        <a class="ib tone save" aria-label="Back" href="/marketplaces">{icon("back")}</a><h2 class="grow ellipsis">{s(&t, "templateName")}</h2>
                        <button class="btn primary" on:click=move |_| { dom::store_set("duplicatedFlowData", &text); nav("/v2/agentcanvas", Default::default()); }>{icon("copy")}"Use Template"</button>
                    </div>
                    <Pane s=surface>{()}</Pane>
                </div>
            }
            .into_any()
        }
    }
    }
}
