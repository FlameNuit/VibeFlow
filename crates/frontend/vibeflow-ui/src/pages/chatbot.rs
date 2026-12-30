//! ChatBot: persistent sessions, each turn runs an agentflow.

use crate::api::{self, Abort, Body};
use crate::audio::{Recorder, file_name};
use crate::auth::denied;
use crate::chat::{
    Answer, Approval, AskBar, FollowUps, Msg, StartForm, accepted_types, follow_up_list, is_image,
    pending_file, picture, refusal,
};
use super::side::{Panel, Side, side_buttons};
use crate::dom;
use crate::folders::FlowPicker;
use crate::tasks::TaskList;
use crate::ui::{
    Dialog, Field, Keep, Loader, Opt, Select, Text, confirm, copy_button, icon, loading, s,
    status_chip, toasts,
};
use crate::voice::{Voice, speak_button};
use leptos::prelude::*;
use leptos_router::hooks::{use_navigate, use_params_map};
use serde_json::{Map, Value, json};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

/// Message of the session; an answer in progress changes through its signals.
#[derive(Clone)]
struct Turn {
    id: String,
    parent: String,
    user: bool,
    row: Value,
    text: RwSignal<String>,
    meta: RwSignal<Map<String, Value>>,
    status: RwSignal<String>,
}

impl Turn {
    fn new(row: Value) -> Self {
        let mut meta = row["extra"].as_object().cloned().unwrap_or_default();
        if let Some(e) = row["error"].as_str().filter(|e| !e.is_empty()) {
            meta.insert("error".into(), json!(e));
        }
        Self {
            id: s(&row, "id"),
            parent: s(&row, "parentMessageId"),
            user: row["role"] == "user",
            text: RwSignal::new(s(&row, "content")),
            meta: RwSignal::new(meta),
            status: RwSignal::new(s(&row, "status")),
            row,
        }
    }
}

fn running(status: &str) -> bool {
    matches!(status, "QUEUED" | "RUNNING" | "STREAMING" | "CANCELLING")
}

#[component]
pub fn ChatBot() -> impl IntoView {
    let t = toasts();
    let params = use_params_map();
    let current = Memo::new(move |_| params.with(|p| p.get("session")).unwrap_or_default());
    let nav = StoredValue::new(use_navigate());
    let go = move |id: &str| {
        nav.with_value(|n| {
            n(
                &if id.is_empty() {
                    "/chatbot".to_string()
                } else {
                    format!("/chatbot/s/{id}")
                },
                Default::default(),
            )
        })
    };

    let search = RwSignal::new(String::new());
    let space = RwSignal::new(String::new());
    let spaces = Loader::new(|| "/chatbot/project-spaces".into());
    let flows = Loader::new(|| "/chatbot/agentflows".into());
    let sessions = Loader::new(move || {
        format!(
            "/chatbot/sessions?limit=200&q={}&projectSpaceId={}",
            api::enc(&search.get()),
            api::enc(&space.get())
        )
    });
    let (creating, managing) = (RwSignal::new(false), RwSignal::new(false));
    let panel = Panel::new();
    let tabs = Tabs::new(current, panel);
    // The list also shows what runs: it follows the tabs.
    let running_tabs = Memo::new(move |_| {
        let mut all: Vec<String> = tabs.known.with(|k| k.iter().filter(|(_, v)| v.1).map(|(i, _)| i.clone()).collect());
        all.sort();
        all
    });
    Effect::new(move |before: Option<Vec<String>>| {
        let now = running_tabs.get();
        if before.is_some_and(|b| b != now) {
            sessions.reload();
        }
        now
    });
    let renaming = RwSignal::new(None::<(String, String)>);

    let create = move |body: Value, first: String, files: Vec<web_sys::File>| {
        api::spawn(async move {
            match api::post("/chatbot/sessions", body).await {
                Ok(v) => {
                    dom::store_set("chatbot.first", &first);
                    GIVEN.set(files);
                    creating.try_set(false);
                    sessions.reload();
                    go(&s(&v, "id"));
                }
                Err(e) => t.error(e),
            }
        });
    };
    let remove = move |r: &Value| {
        let id = StoredValue::new(s(r, "id"));
        confirm().ask(
            "Delete session",
            format!("Delete \"{}\" and its messages?", s(r, "title")),
            "Delete",
            move || {
                api::spawn(async move {
                    let id = id.get_value();
                    match api::delete(&format!("/chatbot/sessions/{id}")).await {
                        Ok(_) => {
                            dom::store_set(&format!("chatbot.draft.{id}"), "");
                            if let Some(next) = tabs.close(&id) {
                                go(&next);
                            }
                            sessions.reload();
                        }
                        Err(e) => t.error(e),
                    }
                });
            },
        );
    };
    let space_options = Signal::derive(move || {
        std::iter::once(Opt::new("", "All workspaces"))
            .chain(
                spaces
                    .rows()
                    .iter()
                    .map(|p| Opt::new(s(p, "id"), s(p, "name"))),
            )
            .collect::<Vec<_>>()
    });
    let entry = move |r: Value| {
        let (id, a, b) = (StoredValue::new(s(&r, "id")), r.clone(), r.clone());
        view! {
            <div class="s" class:on=move || current.get() == id.get_value()>
                <button title=s(&r, "title") on:click=move |_| go(&id.get_value())><div class="ellipsis">{s(&r, "title")}</div><div class="small muted">{dom::date(&r["lastActivityDate"])}{r["activeExecutionId"].is_string().then_some(" · running")}</div></button>
                <button hidden=denied("chatbot:use") class="ib sm" title="Rename" aria-label="Rename" on:click=move |_| renaming.set(Some((id.get_value(), s(&a, "title"))))>{icon("edit")}</button>
                <button hidden=denied("chatbot:use") class="ib sm danger" title="Delete" aria-label="Delete" on:click=move |_| remove(&b)>{icon("trash")}</button>
            </div>
        }
    };
    view! {
        <div class="cb">
            <div class="sess">
                <button hidden=denied("chatbot:use") class="btn primary" on:click=move |_| creating.set(true)>{icon("plus")}"New Session"</button>
                <div class="row"><div class="grow"><Select value=space options=space_options label="Workspace" on_change=move |v| space.set(v)/></div><button hidden=denied("chatbot:manage-spaces") class="ib" title="Workspaces" aria-label="Workspaces" on:click=move |_| managing.set(true)>{icon("folder")}</button></div>
                <input class="input" type="search" placeholder="Search sessions" aria-label="Search sessions" on:change=move |e| search.set(event_target_value(&e))/>
                <div class="list">{move || sessions.state().unwrap_or_else(|| {
                    let rows = sessions.rows();
                    if rows.is_empty() { view! { <p class="muted small" style="padding:10px">"No sessions yet"</p> }.into_any() } else { rows.into_iter().map(entry).collect_view().into_any() }
                })}</div>
            </div>
            <div class="work">
            <TabBar tabs=tabs on_open=move |id: String| go(&id)/>
            {move || {
                let id = current.get();
                if id.is_empty() {
                    view! { <Welcome flows=flows on_start=move |(flow, text, files): First| {
                        create(json!({"defaultAgentflowId": flow, "projectSpaceId": Some(space.get_untracked()).filter(|p| !p.is_empty())}), text, files);
                    }/> }.into_any()
                } else {
                    view! { <Conversation id=id flows=flows sessions=sessions panel=panel tabs=tabs/> }.into_any()
                }
            }}
            </div>
            <Show when=move || !panel.view.with(String::is_empty) && !current.with(String::is_empty)><Side session=current panel=panel/></Show>
        </div>
        <Show when=move || creating.get()><NewSession flows=flows spaces=spaces space=space.get_untracked() on_close=move |()| creating.set(false) on_create=move |body| create(body, String::new(), vec![])/></Show>
        <Show when=move || managing.get()><Workspaces list=spaces on_close=move |()| managing.set(false)/></Show>
        {move || renaming.get().map(|(id, title)| {
            let (id, value) = (StoredValue::new(id), RwSignal::new(title));
            let save = move || api::spawn(async move {
                match api::patch(&format!("/chatbot/sessions/{}", id.get_value()), json!({"name": value.get_untracked().trim()})).await {
                    Ok(_) => { renaming.set(None); sessions.reload(); }
                    Err(e) => t.error(e),
                }
            });
            view! { <Dialog title="Rename session" size="sm" on_close=move |()| renaming.set(None) footer=move || view! { <button class="btn primary" disabled=move || value.with(|v| v.trim().is_empty()) on:click=move |_| save()>"Rename"</button> }>
                <form on:submit=move |e| { e.prevent_default(); save(); }><Field label="Name" required=true><Text value=value/></Field></form>
            </Dialog> }
        })}
    }
}

// ------------------------------------------------------------------ instances

const TABS: &str = "chatbot.tabs";
const MAX_TABS: usize = 20;

/// Conversations opened side by side. Only the visible one is in the page: the others go on in the
/// server, and are followed again when their tab is chosen.
#[derive(Clone, Copy)]
struct Tabs {
    current: Memo<String>,
    open: RwSignal<Vec<String>>,
    /// Title of each one, and whether a workflow runs in it.
    known: RwSignal<HashMap<String, (String, bool)>>,
    /// Finished while another tab was visible.
    done: RwSignal<HashSet<String>>,
    panel: Panel,
}

impl Tabs {
    fn new(current: Memo<String>, panel: Panel) -> Self {
        let kept = dom::store_get(TABS).unwrap_or_default();
        let kept = kept.split(',').filter(|i| !i.is_empty()).map(str::to_string);
        let t = Self {
            current,
            open: RwSignal::new(kept.collect()),
            known: RwSignal::default(),
            done: RwSignal::default(),
            panel,
        };
        Effect::new(move |_| {
            let id = current.get();
            t.done.update(|d| {
                d.remove(&id);
            });
            if !id.is_empty() && !t.open.with_untracked(|o| o.contains(&id)) {
                t.open.update(|o| {
                    o.push(id);
                    if o.len() > MAX_TABS {
                        o.remove(0);
                    }
                });
                t.refresh();
            }
        });
        Effect::new(move |_| t.open.with(|o| dom::store_set(TABS, &o.join(","))));
        api::spawn(async move {
            while !t.open.is_disposed() {
                t.look().await;
                dom::sleep(4000).await;
            }
        });
        t
    }

    fn refresh(self) {
        api::spawn(async move { self.look().await });
    }

    async fn look(self) {
        let ids = self.open.try_get_untracked().unwrap_or_default();
        if ids.is_empty() {
            return;
        }
        let path = format!("/chatbot/sessions?limit=100&ids={}", ids.join(","));
        let Ok(v) = api::get(&path).await else { return };
        if self.open.is_disposed() {
            return;
        }
        let rows = v["data"].as_array().cloned().unwrap_or_default();
        let new: HashMap<String, (String, bool)> = rows
            .iter()
            .map(|r| (s(r, "id"), (s(r, "title"), r["activeExecutionId"].is_string())))
            .collect();
        let now = self.current.get_untracked();
        // A server that was ready only after the end of the answer.
        if let Some(r) = rows.iter().find(|r| s(r, "id") == now) {
            show_page(self.panel, &now, &s(&r["localServer"], "id"), &r["localServer"]);
        }
        let ended: Vec<String> = self.known.with_untracked(|old| {
            let ran = |i: &String| old.get(i).is_some_and(|o| o.1);
            let ends = |(i, n): (&String, &(String, bool))| (!n.1 && ran(i) && *i != now).then(|| i.clone());
            new.iter().filter_map(ends).collect()
        });
        if !ended.is_empty() {
            self.done.update(|d| d.extend(ended));
        }
        // Deleted from another window. One opened during the request is not in the answer.
        let gone = |i: &String| ids.contains(i) && !new.contains_key(i) && *i != now;
        if self.open.with_untracked(|o| o.iter().any(gone)) {
            self.open.update(|o| o.retain(|i| !gone(i)));
        }
        if self.known.with_untracked(|k| *k != new) {
            self.known.set(new);
        }
    }

    /// Closes a tab; gives the one to show when it was visible, empty for the first page.
    fn close(self, id: &str) -> Option<String> {
        let at = self.open.with_untracked(|o| o.iter().position(|x| x == id));
        self.open.update(|o| o.retain(|x| x != id));
        let left = self.open.get_untracked();
        (self.current.get_untracked() == id).then(|| {
            let i = at.unwrap_or(0).min(left.len().saturating_sub(1));
            left.get(i).cloned().unwrap_or_default()
        })
    }
}

/// Opens the integrated browser for a page of the conversation, once for each one.
fn show_page(panel: Panel, session: &str, key: &str, data: &Value) {
    if !data.is_object() {
        return;
    }
    let url = s(data, "url");
    if SHOWN.with(|x| x.borrow_mut().insert(format!("{session} {key}"))) {
        if !url.is_empty() {
            panel.ask.set(Some((session.into(), url)));
        }
        if !dom::is_narrow() {
            panel.show("browser");
        }
    }
}

#[component]
fn TabBar(tabs: Tabs, #[prop(into)] on_open: Callback<String>) -> impl IntoView {
    let tab = move |id: String| {
        let id = StoredValue::new(id);
        let known = move || tabs.known.with(|k| id.with_value(|i| k.get(i).cloned())).unwrap_or_default();
        let on = move || tabs.current.with(|c| id.with_value(|i| i == c));
        let done = move || tabs.done.with(|d| id.with_value(|i| d.contains(i)));
        let title = move || Some(known().0).filter(|t| !t.is_empty()).unwrap_or_else(|| "…".into());
        let close = move || if let Some(n) = tabs.close(&id.get_value()) { on_open.run(n) };
        view! {
            <div class="tab" class:on=on on:auxclick=move |e| if e.button() == 1 { e.prevent_default(); close(); }>
                <button role="tab" aria-selected=move || on().to_string() title=title on:click=move |_| on_open.run(id.get_value())>
                    {move || if known().1 { Some(view! { <span class="spin sm" role="img" aria-label="Running"></span> }.into_any()) } else if done() { Some(view! { <span class="fin" role="img" aria-label="Finished" title="Finished"></span> }.into_any()) } else { None }}
                    <span class="ellipsis">{title}</span></button>
                <button class="ib sm" title="Close the tab" aria-label="Close the tab" on:click=move |_| close()>{icon("x")}</button>
            </div>
        }
    };
    let home = move || tabs.current.with(String::is_empty);
    view! {
        <div class="ctabs" role="tablist" aria-label="ChatBot instances">
            <For each=move || tabs.open.get() key=|i| i.clone() children=tab/>
            <button class="ib" class:on=home hidden=denied("chatbot:use") title="New instance" aria-label="New instance" on:click=move |_| on_open.run(String::new())>{icon("plus")}</button>
        </div>
    }
}

/// Workflow proposed for a new session.
fn default_flow(flows: Loader) -> String {
    let rows = flows.rows();
    rows.iter()
        .find(|f| f["isDefault"] == true)
        .or(rows.first())
        .map(|f| s(f, "id"))
        .unwrap_or_default()
}

/// Workflow, text and files of the message that opens a session.
type First = (String, String, Vec<web_sys::File>);

thread_local! {
    /// Files of the first message, for the conversation that is about to open. They live outside of
    /// the page, which is built again when the address changes.
    static GIVEN: RefCell<Vec<web_sys::File>> = const { RefCell::new(vec![]) };
    /// Files of the messages being written, by session.
    static HELD: RefCell<HashMap<String, Vec<Value>>> = RefCell::default();
    /// Events that already opened the side panel: the server sends them again to a page that joins.
    static SHOWN: RefCell<HashSet<String>> = RefCell::default();
}

fn chosen_flow(flows: Loader, flow: RwSignal<String>) -> Memo<Value> {
    Memo::new(move |_| {
        flows
            .rows()
            .into_iter()
            .find(|f| f["id"] == flow.get().as_str())
            .unwrap_or(Value::Null)
    })
}

fn accepts(flow: &Value) -> bool {
    let u = &flow["uploads"];
    u["isFullFileUploadAllowed"] == true || u["isImageUploadAllowed"] == true
}

/// Reason why the workflow refuses this file.
fn refused(flow: &Value, f: &web_sys::File) -> Option<String> {
    if !accepts(flow) {
        return Some("This workflow does not accept attachments".into());
    }
    refusal(&flow["uploads"], &f.name(), &f.type_(), f.size())
}

#[component]
fn AttachButton(
    chosen: Memo<Value>,
    #[prop(into)] on_files: Callback<Vec<web_sys::File>>,
) -> impl IntoView {
    let input = NodeRef::<leptos::html::Input>::new();
    let ready = Memo::new(move |_| chosen.with(accepts));
    let types = move || {
        chosen.with(|c| {
            let lists = ["imgUploadSizeAndTypes", "fileUploadSizeAndTypes"];
            let l = lists.map(|k| accepted_types(&c["uploads"], k));
            l.into_iter()
                .filter(|t| !t.is_empty())
                .collect::<Vec<_>>()
                .join(",")
        })
    };
    view! {
        <button class="ib tone" aria-label="Attach files" title=move || if ready.get() { "Attach files" } else { "This workflow does not accept attachments" } disabled=move || !ready.get() on:click=move |_| if let Some(i) = input.get_untracked() { i.click() }>{icon("clip")}</button>
        <input type="file" multiple hidden accept=types node_ref=input on:change=move |e| on_files.run(dom::chosen_files(&e))/>
    }
}

#[component]
fn Welcome(flows: Loader, #[prop(into)] on_start: Callback<First>) -> impl IntoView {
    let t = toasts();
    let text = RwSignal::new(String::new());
    // Each file, with its preview when it is an image.
    let files = RwSignal::new_local(Vec::<(web_sys::File, Option<String>)>::new());
    let flow = RwSignal::new(String::new());
    Effect::new(move |_| {
        if flow.with_untracked(String::is_empty) {
            flow.set(default_flow(flows));
        }
    });
    let chosen = chosen_flow(flows, flow);
    let attach = move |list: Vec<web_sys::File>| {
        for f in list {
            if let Some(e) = chosen.with_untracked(|c| refused(c, &f)) {
                t.error(e);
                continue;
            }
            api::spawn(async move {
                let preview = if is_image(&f.type_()) {
                    dom::file_data_url(&f).await
                } else {
                    None
                };
                files.try_update(|l| l.push((f, preview)));
            });
        }
    };
    let start = move |()| {
        let list: Vec<_> = files.get_untracked().into_iter().map(|(f, _)| f).collect();
        // Another workflow may have been chosen since.
        let no = chosen.with_untracked(|c| list.iter().find_map(|f| refused(c, f)));
        if let Some(e) = no {
            return t.error(e);
        }
        let empty = text.with_untracked(|t| t.trim().is_empty()) && list.is_empty();
        if !empty && !flow.with_untracked(String::is_empty) {
            on_start.run((flow.get_untracked(), text.get_untracked(), list));
        }
    };
    view! {
      <div class="center" on:dragover=|e| e.prevent_default() on:drop=move |e| { e.prevent_default(); attach(dom::transferred_files(e.data_transfer())); }>
        <div class="col in" style="flex:1;justify-content:center;align-items:center;padding:20px">
            <img src="/logo.png" alt="" width="64" height="64"/><h1>"What can I do for you?"</h1>
            {move || flows.state().unwrap_or_else(|| if flows.rows().is_empty() {
                view! { <p class="muted">"No workflow is available yet. "<a href="/v2/agentcanvas">"Create an agentflow"</a></p> }.into_any()
            } else {
                view! { <div style="width:min(360px,100%)"><FlowPicker value=flow flows=flows on_change=move |v| flow.set(v)/></div> }.into_any()
            })}
        </div>
        <div class="in" hidden=denied("chatbot:use")>
            <div class="row wrap" style="padding:4px 16px 0">{move || files.get().into_iter().enumerate().map(|(i, (f, preview))| pending_file(f.name(), preview, move || files.update(|l| { l.remove(i); }))).collect_view()}</div>
            <AskBar text=text busy=false on_send=start on_stop=|()| () on_files=attach><AttachButton chosen=chosen on_files=attach/></AskBar>
        </div>
      </div>
    }
}

#[component]
fn NewSession(
    flows: Loader,
    spaces: Loader,
    space: String,
    #[prop(into)] on_close: Callback<()>,
    #[prop(into)] on_create: Callback<Value>,
) -> impl IntoView {
    let (name, space) = (RwSignal::new(String::new()), RwSignal::new(space));
    let flow = RwSignal::new(
        flows
            .data
            .with_untracked(Option::is_some)
            .then(|| untrack(|| default_flow(flows)))
            .unwrap_or_default(),
    );
    let options = Signal::derive(move || {
        std::iter::once(Opt::new("", "No workspace"))
            .chain(
                spaces
                    .rows()
                    .iter()
                    .filter(|p| p["available"] != false)
                    .map(|p| Opt::new(s(p, "id"), s(p, "name"))),
            )
            .collect::<Vec<_>>()
    });
    let create = move || {
        let pick = |v: RwSignal<String>| {
            Some(v.get_untracked().trim().to_string()).filter(|v| !v.is_empty())
        };
        on_create.run(json!({"name": pick(name), "projectSpaceId": pick(space), "defaultAgentflowId": pick(flow)}));
    };
    view! {
        <Dialog title="New Session" on_close=on_close footer=move || view! { <button class="btn text" on:click=move |_| on_close.run(())>"Cancel"</button><button class="btn primary" disabled=move || flow.with(String::is_empty) on:click=move |_| create()>"Create"</button> }>
            <Field label="Name" help="Empty: the first question gives the name."><Text value=name/></Field>
            <Field label="Workspace" help="Folder where the file and shell tools of the agent work."><Select value=space options=options label="Workspace" on_change=move |v| space.set(v)/></Field>
            <Field label="Workflow" required=true><FlowPicker value=flow flows=flows on_change=move |v: String| flow.set(v)/></Field>
        </Dialog>
    }
}

#[component]
fn Workspaces(list: Loader, #[prop(into)] on_close: Callback<()>) -> impl IntoView {
    let t = toasts();
    let (name, path) = (RwSignal::new(String::new()), RwSignal::new(String::new()));
    let add = move |_| {
        api::spawn(async move {
            match api::post("/chatbot/project-spaces", json!({"name": name.get_untracked().trim(), "localPath": path.get_untracked().trim()})).await {
                Ok(_) => {
                    name.set(String::new());
                    path.set(String::new());
                    list.reload();
                }
                Err(e) => t.error(e),
            }
        });
    };
    let remove = move |p: &Value| {
        let id = StoredValue::new(s(p, "id"));
        confirm().ask(
            "Remove workspace",
            format!("Remove \"{}\"? Its files stay on the disk.", s(p, "name")),
            "Remove",
            move || {
                api::spawn(async move {
                    match api::delete(&format!("/chatbot/project-spaces/{}", id.get_value())).await
                    {
                        Ok(_) => list.reload(),
                        Err(e) => t.error(e),
                    }
                });
            },
        );
    };
    view! {
        <Dialog title="Workspaces" on_close=on_close>
            <p class="muted">"A workspace is a folder of the computer that runs VibeFlow. Agents read and write in it."</p>
            {move || list.state().unwrap_or_else(|| list.rows().into_iter().map(|p| { let a = p.clone(); view! {
                <div class="row"><div class="grow" style="min-width:0"><b>{s(&p, "name")}</b><div class="small muted mono ellipsis">{s(&p, "localPath")}</div></div>{(p["available"] == false).then(|| view! { <span class="chip bad">"Folder not found"</span> })}<button class="ib sm danger" title="Remove" aria-label="Remove" on:click=move |_| remove(&a)>{icon("trash")}</button></div>
            } }).collect_view().into_any())}
            <div class="arr"><Field label="Name" required=true><Text value=name/></Field><Field label="Folder" required=true help="Absolute path, e.g. D:\\projects\\site. Created if it does not exist."><Text value=path/></Field>
                <div><button class="btn primary" disabled=move || name.with(|n| n.trim().is_empty()) || path.with(|n| n.trim().is_empty()) on:click=add>"Add workspace"</button></div></div>
        </Dialog>
    }
}

// ------------------------------------------------------------------ conversation

#[component]
fn Conversation(
    id: String,
    flows: Loader,
    sessions: Loader,
    panel: Panel,
    tabs: Tabs,
) -> impl IntoView {
    let t = toasts();
    let id = StoredValue::new(id);
    let draft = StoredValue::new(format!("chatbot.draft.{}", id.get_value()));
    let text = RwSignal::new(draft.with_value(|d| dom::store_get(d)).unwrap_or_default());
    let session = RwSignal::new(Value::Null);
    let turns = RwSignal::new(None::<Vec<Turn>>);
    let more = RwSignal::new(false);
    let failed = RwSignal::new(None::<String>);
    let flow = RwSignal::new(String::new());
    let active = RwSignal::new(None::<String>);
    // Files sent and not yet asked about: they stay when another tab is shown.
    let files = RwSignal::new(id.with_value(|i| HELD.with(|h| h.borrow_mut().remove(i))).unwrap_or_default());
    Effect::new(move |_| {
        let l = files.get();
        id.with_value(|i| HELD.with(|h| h.borrow_mut().insert(i.clone(), l)));
    });
    let tasks = RwSignal::new(Value::Null);
    // Version shown for each question, the last one by default.
    let versions = RwSignal::new(std::collections::HashMap::<String, usize>::new());
    // Branch shown; empty asks the server for the one of the last message.
    let branch = RwSignal::new(String::new());
    let abort = StoredValue::new_local(None::<Abort>);
    let list = NodeRef::<leptos::html::Div>::new();
    let below = RwSignal::new(false);
    let bottom = move || {
        dom::timeout(30, move || {
            if let Some(Some(l)) = list.try_get_untracked() {
                l.set_scroll_top(l.scroll_height());
            }
        });
    };
    Effect::new(move |_| {
        let v = text.get();
        draft.with_value(|d| dom::store_set(d, &v));
    });
    on_cleanup(move || {
        if let Some(Some(a)) = abort.try_get_value() {
            a.0.abort();
        }
    });

    let keep = Keep::here();
    let turn = move |row: Value| keep.with(|| Turn::new(row));
    let messages = move |before: String| async move {
        let mut b = if before.is_empty() {
            String::new()
        } else {
            format!("&before={}", api::enc(&before))
        };
        let on = branch.get_untracked();
        if !on.is_empty() {
            b += &format!("&branchId={}", api::enc(&on));
        }
        api::get(&format!(
            "/chatbot/sessions/{}/messages?limit=50{b}",
            id.get_value()
        ))
        .await
    };
    let reload = move || async move {
        match messages(String::new()).await {
            Ok(v) if !turns.is_disposed() => {
                more.set(v["hasMore"] == true);
                branch.set(s(&v, "branchId"));
                let rows = v["data"].as_array().cloned().unwrap_or_default();
                // Finished messages keep their signals: the page does not blink.
                let new: Vec<Turn> = turns.with_untracked(|old| {
                    rows.into_iter()
                        .map(|r| {
                            old.iter()
                                .flatten()
                                .find(|o| o.row == r)
                                .cloned()
                                .unwrap_or_else(|| turn(r))
                        })
                        .collect()
                });
                turns.set(Some(new));
            }
            Ok(_) => {}
            Err(e) => {
                failed.try_set(Some(e.message));
            }
        }
    };
    // Follows an execution; the stream can be joined again at any time.
    let follow = move |exec: String, parent: String| {
        let live = turn(
            json!({"id": format!("live-{exec}"), "parentMessageId": parent, "role": "assistant", "status": "RUNNING", "executionId": exec}),
        );
        turns.update(|l| {
            if let Some(l) = l {
                l.retain(|x| x.id != live.id);
                l.push(live.clone());
            }
        });
        versions.update(|v| {
            v.remove(&parent);
        });
        active.set(Some(exec.clone()));
        tabs.refresh();
        let Some(a) = Abort::new() else { return };
        abort.set_value(Some(a.clone()));
        bottom();
        api::spawn(async move {
            let path = format!("/chatbot/executions/{exec}/stream");
            let mut tries = 0;
            loop {
                let (seen, ended) = (std::cell::Cell::new(false), std::cell::Cell::new(false));
                let r = api::stream("GET", &path, Body::None, &a.0, |event, data| {
                    if live.text.is_disposed() {
                        return;
                    }
                    if !seen.replace(true) {
                        // The server replays the run from its beginning.
                        live.text.set(String::new());
                        live.meta.set(Map::new());
                    }
                    if event == "chatbotStatus" {
                        let st = s(data, "status");
                        ended.set(!running(&st));
                        if let Some(e) = data["error"].as_str() {
                            live.meta.update(|m| {
                                m.insert("error".into(), json!(e));
                            });
                        }
                        live.status.set(st);
                    } else {
                        match event {
                            "taskList" => tasks.set(data.clone()),
                            "localServer" | "browser" => {
                                let key = if event == "browser" { exec.clone() } else { s(data, "id") };
                                id.with_value(|i| show_page(panel, i, &key, data));
                            }
                            "usedTools" | "calledTools" | "agentFlowExecutedData" => panel.tick.update(|t| *t = t.wrapping_add(1)),
                            _ => {}
                        }
                        Msg::apply(live.meta, live.text, event, data);
                    }
                    if let Some(l) = list.get_untracked() {
                        if l.scroll_height() - l.scroll_top() - l.client_height() < 80 {
                            bottom()
                        } else {
                            below.set(true)
                        }
                    }
                })
                .await;
                if live.text.is_disposed() || a.0.signal().aborted() {
                    return;
                }
                tries += 1;
                if ended.get() || r.is_ok() || tries > 5 || r.is_err_and(|e| e.status >= 400) {
                    break;
                }
                dom::sleep(1000 * tries).await;
            }
            // The stored answer replaces the one built from the stream.
            active.set(None);
            abort.set_value(None);
            panel.tick.try_update(|t| *t = t.wrapping_add(1));
            reload().await;
            sessions.reload();
            tabs.refresh();
        });
    };
    let send_body = move |mut body: Value| {
        if active.get_untracked().is_some() {
            return;
        }
        body["agentflowId"] = json!(flow.get_untracked());
        body["branchId"] = json!(branch.get_untracked());
        // Blocks a second click until the server answers.
        active.set(Some(String::new()));
        api::spawn(async move {
            match api::post(
                &format!("/chatbot/sessions/{}/messages", id.get_value()),
                body,
            )
            .await
            {
                Ok(v) => {
                    files.try_set(vec![]);
                    reload().await;
                    if !turns.is_disposed() {
                        follow(s(&v, "executionId"), s(&v, "userMessageId"));
                    }
                }
                Err(e) => {
                    active.try_set(None);
                    t.error(e);
                }
            }
        });
    };
    let send = Callback::new(move |()| {
        let q = text.get_untracked();
        let up: Vec<Value> = files
            .get_untracked()
            .iter()
            .map(|f| f["id"].clone())
            .collect();
        if active.get_untracked().is_some() || (q.trim().is_empty() && up.is_empty()) {
            return;
        }
        text.set(String::new());
        send_body(json!({"text": q, "attachmentIds": up}));
    });
    let upload = async move |f: web_sys::File| {
        let Ok(form) = web_sys::FormData::new() else {
            return false;
        };
        let _ = form.append_with_blob_and_filename("files", &f, &f.name());
        let to = format!("/chatbot/sessions/{}/attachments", id.get_value());
        match api::request("POST", &to, Body::Form(form)).await {
            Ok(v) => {
                files.try_update(|l| l.extend(v.as_array().cloned().unwrap_or_default()));
                true
            }
            Err(e) => {
                t.error(e);
                false
            }
        }
    };
    let stop = move |()| {
        let Some(e) = active.get_untracked().filter(|e| !e.is_empty()) else {
            return;
        };
        api::spawn(async move {
            if let Err(e) = api::post(&format!("/chatbot/executions/{e}/cancel"), json!({})).await {
                t.error(e);
            }
        });
    };
    // `branch` replays the question in a new branch, which is then shown.
    let retry = move |user_id: String, mode: &'static str| {
        if active.get_untracked().is_some() {
            return;
        }
        active.set(Some(String::new()));
        api::spawn(async move {
            match api::post(
                &format!("/chatbot/messages/{user_id}/retry"),
                json!({"mode": mode}),
            )
            .await
            {
                Ok(v) => {
                    if mode == "branch" {
                        branch.try_set(String::new());
                    }
                    reload().await;
                    if !turns.is_disposed() {
                        follow(s(&v, "executionId"), s(&v, "userMessageId"));
                    }
                }
                Err(e) => {
                    active.try_set(None);
                    t.error(e);
                }
            }
        });
    };
    let older = move |_| {
        let first = turns
            .with_untracked(|l| l.as_ref().and_then(|l| l.first().map(|f| f.id.clone())))
            .unwrap_or_default();
        api::spawn(async move {
            match messages(first).await {
                Ok(v) if !turns.is_disposed() => {
                    more.set(v["hasMore"] == true);
                    let mut rows: Vec<Turn> = v["data"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .cloned()
                        .map(turn)
                        .collect();
                    turns.update(|l| {
                        rows.extend(l.take().unwrap_or_default());
                        *l = Some(rows);
                    });
                }
                Ok(_) => {}
                Err(e) => t.error(e),
            }
        });
    };
    api::spawn(async move {
        match api::get(&format!("/chatbot/sessions/{}", id.get_value())).await {
            Ok(v) if !session.is_disposed() => {
                flow.set(s(&v, "defaultAgentflowId"));
                let exec = s(&v, "activeExecutionId");
                tasks.set(v["tasks"].clone());
                session.set(v);
                reload().await;
                if turns.is_disposed() {
                    return;
                }
                bottom();
                let first = dom::store_get("chatbot.first").unwrap_or_default();
                dom::store_set("chatbot.first", "");
                let held = GIVEN.take();
                if !exec.is_empty() {
                    let parent = turns
                        .with_untracked(|l| {
                            l.iter()
                                .flatten()
                                .rev()
                                .find(|t| t.user)
                                .map(|t| t.id.clone())
                        })
                        .unwrap_or_default();
                    turns.update(|l| {
                        if let Some(l) = l {
                            l.retain(|t| t.user || !running(&t.status.get_untracked()))
                        }
                    });
                    follow(exec, parent);
                } else if !first.is_empty() || !held.is_empty() {
                    text.set(first);
                    let mut whole = true;
                    for f in held {
                        whole &= upload(f).await;
                    }
                    // A file that was refused leaves the message in the field.
                    if whole && !text.is_disposed() {
                        send.run(());
                    }
                }
            }
            Ok(_) => {}
            Err(e) => {
                failed.try_set(Some(e.message));
            }
        }
    });

    let chosen = chosen_flow(flows, flow);
    let voice = Voice::new();
    // The text of a recording goes into the field, where it is read again before sending.
    let hearing = RwSignal::new(false);
    let transcribe = Callback::new(move |(blob, mime): (web_sys::Blob, String)| {
        let Ok(form) = web_sys::FormData::new() else {
            return;
        };
        let _ = form.append_with_blob_and_filename(
            "audio",
            &blob,
            &file_name(&mime, js_sys::Date::now() as u64),
        );
        let _ = form.append_with_str("agentflowId", &flow.get_untracked());
        hearing.set(true);
        api::spawn(async move {
            let r = api::request("POST", "/chatbot/transcribe", Body::Form(form)).await;
            hearing.try_set(false);
            match r {
                Ok(v) => {
                    let heard = s(&v, "text");
                    if heard.trim().is_empty() {
                        return t.warn("No speech was recognised in the recording");
                    }
                    text.update(|q| {
                        if !q.trim().is_empty() {
                            q.push(' ');
                        }
                        q.push_str(heard.trim());
                    });
                }
                Err(e) => t.error(e),
            }
        });
    });
    let change_flow = move |v: String| {
        flow.set(v.clone());
        api::spawn(async move {
            if let Err(e) = api::patch(
                &format!("/chatbot/sessions/{}", id.get_value()),
                json!({"defaultAgentflowId": v}),
            )
            .await
            {
                t.error(e);
            }
        });
    };
    let source = move |a: &Value| {
        format!(
            "/api/v1/chatbot/sessions/{}/attachments/{}",
            id.get_value(),
            s(a, "id")
        )
    };
    let attach = move |list: Vec<web_sys::File>| {
        for f in list {
            match chosen.with_untracked(|c| refused(c, &f)) {
                Some(e) => t.error(e),
                None => api::spawn(async move {
                    upload(f).await;
                }),
            }
        }
    };
    let empty = Memo::new(move |_| turns.with(|l| l.as_ref().is_some_and(Vec::is_empty)));
    // Questions suggested after the last answer, when the flow asks for them.
    let follow_ups = Signal::derive(move || {
        if active.with(Option::is_some) || chosen.with(|c| c["followUpPrompts"] != true) {
            return vec![];
        }
        turns.with(|l| match l.as_ref().and_then(|l| l.last()) {
            Some(t) if !t.user => t.meta.with(|m| follow_up_list(m.get("followUpPrompts"))),
            _ => vec![],
        })
    });
    let form = move || {
        let c = chosen.get();
        (c["startInputType"] == "formInput" && active.with(Option::is_none)).then(|| {
            (
                s(&c["form"], "title"),
                s(&c["form"], "description"),
                c["form"]["inputTypes"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default(),
            )
        })
    };

    let question = move |m: Turn| {
        let sent = m.row["attachments"].as_array().cloned();
        let sent = sent.unwrap_or_default().into_iter().map(move |a| {
            if is_image(&s(&a, "mime")) {
                return picture(source(&a), s(&a, "name"));
            }
            view! { <a class="chip" rel="external" href=source(&a)>{icon("clip")}{s(&a, "name")}</a> }.into_any()
        });
        let copy = m.text;
        let (asked, others) = (m.id.clone(), m.row["branches"].clone());
        // The question and the branches that replay it, with the one shown.
        let ids: Vec<String> = others["ids"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|b| b.as_str().unwrap_or("").to_string())
            .collect();
        let (n, count) = (others["index"].as_u64().unwrap_or(0) as usize, ids.len());
        let ids = StoredValue::new(ids);
        let go = move |i: usize| {
            if let Some(b) = ids.with_value(|l| l.get(i).cloned()) {
                branch.set(b);
                api::spawn(reload());
            }
        };
        let busy = move || active.with(Option::is_some);
        view! { <div class="msg user"><div class="box"><div class="pre">{move || m.text.get()}</div>{sent.collect_view()}<div class="foot">
            {(count > 1).then(|| view! { <button class="ib sm" aria-label="Previous branch" disabled=move || n == 0 || busy() on:click=move |_| go(n - 1)>{icon("back")}</button><span class="small" title="Branches of this question">{format!("{}/{count}", n + 1)}</span><button class="ib sm" aria-label="Next branch" disabled=move || n + 1 == count || busy() on:click=move |_| go(n + 1)>{icon("right")}</button> })}
            {copy_button(move || copy.get_untracked(), "Copy")}
            <button class="ib sm" title="Retry as New Branch" aria-label="Retry as New Branch" hidden=denied("chatbot:use") disabled=busy on:click=move |_| retry(asked.clone(), "branch")>{icon("branch")}</button>
        </div></div></div> }
    };
    let answers = move |parent: String| {
        let key = StoredValue::new(parent);
        move || {
            let all: Vec<Turn> = turns.with(|l| {
                l.iter()
                    .flatten()
                    .filter(|x| !x.user && x.parent == key.get_value())
                    .cloned()
                    .collect()
            });
            if all.is_empty() {
                return None;
            }
            let count = all.len();
            let n = versions
                .with(|v| v.get(&key.get_value()).copied())
                .unwrap_or(count - 1)
                .min(count - 1);
            let m = all[n].clone();
            let last_turn = turns.with(|l| {
                l.iter()
                    .flatten()
                    .rev()
                    .find(|x| x.user)
                    .is_some_and(|u| u.id == key.get_value())
            });
            let status = m.status;
            let live = Signal::derive(move || running(&status.get()));
            let exec = s(&m.row, "executionId");
            let said = m.id.clone();
            let seconds = m.row["durationMs"]
                .as_f64()
                .map(|d| format!("{:.1} s", d / 1000.0));
            let show = move |i: usize| {
                versions.update(|v| {
                    v.insert(key.get_value(), i);
                })
            };
            Some(view! {
                <div class="msg"><img src="/logo.png" alt="" width="28" height="28"/><div class="box">
                    <Answer text=m.text meta=m.meta busy=live/>
                    {move || (status.get() == "WAITING_INPUT" && last_turn && active.with(Option::is_none)).then(|| m.meta.with(|x| x.get("action").filter(|a| a["data"]["nodeId"].is_string()).cloned())).flatten().map(|a| view! { <Approval action=a on_answer=move |h: Value| send_body(json!({"text": "", "humanInput": h}))/> })}
                    <div class="foot" hidden=move || live.get()>
                        {(count > 1).then(|| view! { <button class="ib sm" aria-label="Previous version" disabled=n == 0 on:click=move |_| show(n - 1)>{icon("back")}</button><span class="small">{format!("{}/{count}", n + 1)}</span><button class="ib sm" aria-label="Next version" disabled=n + 1 == count on:click=move |_| show(n + 1)>{icon("right")}</button> })}
                        {move || chosen.with(|c| c["uploads"]["isTTSEnabled"] == true).then(|| { let said = said.clone(); speak_button(voice, said.clone(), move || voice.toggle(flow.get_untracked(), id.get_value(), said.clone(), m.text.get_untracked())) })}
                        {copy_button(move || m.text.get_untracked(), "Copy")}
                        {last_turn.then(|| view! { <button class="ib sm" title="Retry" aria-label="Retry" disabled=move || active.with(Option::is_some) on:click=move |_| retry(key.get_value(), "retry")>{icon("refresh")}</button> })}
                        {move || Some(status.get()).filter(|s| matches!(s.as_str(), "FAILED" | "CANCELLED" | "WAITING_INPUT")).map(|s| status_chip(&s))}
                        {(!exec.is_empty()).then(|| view! { <a class="small" href=format!("/executions?id={exec}")>"Open execution"</a> })}
                        <span class="small muted">{seconds}</span>
                    </div>
                </div></div>
            })
        }
    };
    let questions = move || {
        turns
            .get()
            .unwrap_or_default()
            .into_iter()
            .filter(|m| m.user)
            .collect::<Vec<_>>()
    };
    let resume = move |()| send_body(json!({"text": "Continue the work: resume the task list at the first task that is not completed."}));
    let clear = move |()| {
        api::spawn(async move {
            match api::patch(&format!("/chatbot/sessions/{}", id.get_value()), json!({"tasks": null})).await {
                Ok(_) => {
                    tasks.try_set(Value::Null);
                }
                Err(e) => t.error(e),
            }
        });
    };
    let submit_form = move |v: Map<String, Value>| send_body(json!({"text": "", "formInputs": v}));
    let scrolled = move |_| {
        if let Some(l) = list.get_untracked()
            && l.scroll_height() - l.scroll_top() - l.client_height() < 80
        {
            below.set(false);
        }
    };
    view! {
        <div class="center" style="position:relative" on:dragover=|e| e.prevent_default() on:drop=move |e| { e.prevent_default(); attach(dom::transferred_files(e.data_transfer())); }>
            <div class="cbar"><h3 class="grow ellipsis">{move || { let i = id.get_value(); sessions.rows().iter().find(|r| r["id"] == i.as_str()).map(|r| s(r, "title")).unwrap_or_else(|| session.with(|v| s(v, "title"))) }}</h3>
                <div style="width:230px"><FlowPicker value=flow flows=flows on_change=change_flow/></div>
                {side_buttons(panel)}</div>
            {move || failed.get().map(|e| view! { <div class="alert bad" style="margin:16px">{e}</div> })}
            <div class="msgs" node_ref=list on:scroll=scrolled>
                <div class="in col" style="gap:16px">
                    {move || (turns.with(Option::is_none) && failed.with(Option::is_none)).then(loading)}
                    <Show when=move || more.get()><button class="btn text sm" on:click=older>"Load older messages"</button></Show>
                    <For each=questions key=|m| format!("{}{}", m.id, m.row["branches"]) children=move |m| { let k = m.id.clone(); view! { {question(m)}{answers(k)} } }/>
                    {move || form().map(|(title, description, fields)| view! { <StartForm title=title description=description fields=fields on_submit=submit_form/> })}
                    <TaskList list=tasks busy=Signal::derive(move || active.with(Option::is_some)) on_resume=resume on_clear=clear/>
                </div>
            </div>
            <Show when=move || below.get()><button class="btn primary sm jump" on:click=move |_| { below.set(false); bottom(); }>"↓ New messages"</button></Show>
            <div class="in" hidden=denied("chatbot:use")>
                <FollowUps list=follow_ups on_pick=Callback::new(move |q: String| { text.set(q); send.run(()); })/>
                <div class="starters" style="padding:0 16px">{move || empty.get().then(|| chosen.get()["starterPrompts"].as_object().into_iter().flat_map(|m| m.values()).map(|p| s(p, "prompt")).filter(|p| !p.is_empty()).map(|p| { let q = p.clone(); view! { <button on:click=move |_| { text.set(q.clone()); send.run(()); }>{p}</button> } }).collect_view())}</div>
                <div class="row wrap" style="padding:4px 16px 0">{move || files.get().into_iter().enumerate().map(|(i, f)| pending_file(s(&f, "name"), is_image(&s(&f, "mime")).then(|| source(&f)), move || files.update(|l| { l.remove(i); }))).collect_view()}</div>
                <AskBar text=text busy=Signal::derive(move || active.with(Option::is_some)) on_send=send on_stop=stop on_files=attach disabled=Signal::derive(move || chosen.with(|c| c["startInputType"] == "formInput"))>
                    <AttachButton chosen=chosen on_files=attach/>
                    <Recorder unavailable=Signal::derive(move || (chosen.with(|c| c["uploads"]["isSpeechToTextEnabled"] != true)).then(|| "No speech-to-text engine configured".to_string())) busy=Signal::derive(move || active.with(Option::is_some) || hearing.get()) on_done=transcribe/>
                </AskBar>
            </div>
        </div>
    }
}

// ------------------------------------------------------------------ monitoring

#[component]
pub fn Monitoring(session: Memo<String>) -> impl IntoView {
    let data = RwSignal::new(None::<Value>);
    // Stops with the panel: the signal is then disposed.
    Effect::new(move |_| {
        let id = session.get();
        api::spawn(async move {
            loop {
                let r = api::get(&format!("/chatbot/monitoring?sessionId={}", api::enc(&id))).await;
                if data.is_disposed() || session.try_get_untracked().as_deref() != Some(id.as_str())
                {
                    return;
                }
                if let Ok(v) = r {
                    data.set(Some(v));
                }
                dom::sleep(3000).await;
                if data.is_disposed() {
                    return;
                }
            }
        });
    });
    let meter = |label: &'static str, percent: f64, text: String| view! { <div><div class="row between"><b>{label}</b><span class="small">{text}</span></div><div class="meter"><i style=format!("width:{:.0}%", percent.clamp(0.0, 100.0))></i></div></div> };
    view! {
        <div class="mon">
            {move || match data.get() {
                None => loading().into_any(),
                Some(d) => {
                    let gb = |v: &Value| v.as_f64().unwrap_or(0.0) / 1024f64.powi(3);
                    let (cpu, mem) = (d["cpu"].as_f64().unwrap_or(0.0), d["memory"].clone());
                    let (used, max) = (d["contextUsed"]["value"].as_f64(), d["contextMax"]["value"].as_f64());
                    let value = |label: &'static str, v: &Value| {
                        let text = match &v["value"] { Value::Null => "N/A".to_string(), Value::String(t) => t.clone(), x => x.to_string() };
                        view! { <div><div class="row between"><b>{label}</b><span>{text}</span></div><span class="small muted">{s(v, "reason")}</span></div> }
                    };
                    let history: Vec<f64> = d["history"].as_array().into_iter().flatten().filter_map(Value::as_f64).collect();
                    let top = history.iter().copied().fold(1.0, f64::max);
                    let points = history.iter().enumerate().map(|(i, v)| format!("{:.1},{:.1}", i as f64 * 220.0 / (history.len().max(2) - 1) as f64, 40.0 - v / top * 38.0)).collect::<Vec<_>>().join(" ");
                    view! {
                        {meter("CPU", cpu, format!("{cpu:.0} %"))}
                        {meter("Memory", mem["percent"].as_f64().unwrap_or(0.0), format!("{:.1} / {:.1} GB", gb(&mem["used"]), gb(&mem["total"])))}
                        {d["model"]["name"].as_str().map(|n| view! { <div><b>"Model"</b><div class="small muted">{n.to_string()}</div></div> })}
                        {match (used, max) { (Some(u), Some(m)) if m > 0.0 => Some(meter("Context", u * 100.0 / m, format!("{:.0} %", u * 100.0 / m))), _ => None }}
                        {value("Context used", &d["contextUsed"])}{value("Context size", &d["contextMax"])}{value("Balance", &d["balance"])}
                        {(history.len() > 1).then(|| view! { <div><b>"Input tokens per question"</b><svg viewBox="0 0 220 42" width="100%" role="img" aria-label=format!("Input tokens: {history:?}")><polyline points=points fill="none" stroke="var(--primary)" stroke-width="2"/></svg></div> })}
                    }.into_any()
                }
            }}
        </div>
    }
}
