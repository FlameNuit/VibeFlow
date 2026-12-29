//! Frame of the pages: access guard, header, side bar, profile menu.

use crate::auth::{denied, session};
use crate::pages::team::WorkspaceSwitcher;
use crate::ui::{Dialog, icon, loading, toasts};
use crate::{api, dom};
use leptos::prelude::*;
use leptos_router::components::Redirect;
use leptos_router::hooks::{use_location, use_navigate};
use serde_json::{Value, json};

/// `(title, address, icon, permission)`.
const MENU: &[(&str, &str, &str, &str)] = &[
    ("ChatBot", "/chatbot", "chat", "chatbot:view"),
    ("Agentflows", "/agentflows", "flow", "agentflows:view"),
    ("Executions", "/executions", "list", "executions:view"),
    (
        "Marketplaces",
        "/marketplaces",
        "store",
        "templates:marketplace,templates:custom",
    ),
    ("Tools", "/tools", "tool", "tools:view"),
    ("Credentials", "/credentials", "lock", "credentials:view"),
    ("Variables", "/variables", "var", "variables:view"),
    ("API Keys", "/apikey", "key", "apikeys:view"),
    (
        "Document Stores",
        "/document-stores",
        "db",
        "documentStores:view",
    ),
    ("Notes", "/notes", "note", "notes:view"),
];
const EVALUATIONS: &[(&str, &str, &str, &str)] = &[
    ("Datasets", "/datasets", "db", "datasets:view"),
    ("Evaluators", "/evaluators", "checklist", "evaluators:view"),
    ("Evaluations", "/evaluations", "gauge", "evaluations:view"),
];
const TEAM: &[(&str, &str, &str, &str)] = &[
    ("SSO Config", "/sso-config", "key", "sso:manage"),
    ("Roles", "/roles", "checklist", "roles:manage"),
    (
        "Users",
        "/users",
        "users",
        "users:manage,workspace:add-user",
    ),
    ("Workspaces", "/workspaces", "folder", "workspace:view"),
    (
        "Login Activity",
        "/login-activity",
        "clock",
        "loginActivity:view",
    ),
];
const OTHERS: &[(&str, &str, &str, &str)] = &[
    ("Logs", "/logs", "logs", "logs:view"),
    ("Account Settings", "/account", "settings", ""),
];

/// First page that the user can read.
#[component]
pub fn Home() -> impl IntoView {
    let to = MENU
        .iter()
        .chain(EVALUATIONS)
        .chain(TEAM)
        .chain(OTHERS)
        .find(|m| session().can(m.3))
        .map_or("/account", |m| m.1);
    view! { <Redirect path=to/> }
}

/// Shows its content once the user is known; without a session the client opens the sign-in page.
#[component]
pub fn Guard(children: ChildrenFn) -> impl IntoView {
    let s = session();
    let error = RwSignal::new(String::new());
    if s.user.get_untracked().is_none() {
        api::spawn(async move {
            match api::get("/user/me").await {
                Ok(u) => s.user.set(Some(u)),
                Err(e) if e.status == 401 => {}
                Err(e) => error.set(e.message),
            }
        });
    }
    let known = Memo::new(move |_| s.user.with(Option::is_some));
    move || {
        if known.get() {
            children().into_any()
        } else if error.with(String::is_empty) {
            loading().into_any()
        } else {
            view! { <div class="auth"><form><div class="alert bad">{move || error.get()}</div><a class="btn primary" href="/" rel="external">"Retry"</a></form></div> }.into_any()
        }
    }
}

fn narrow() -> bool {
    dom::window()
        .inner_width()
        .ok()
        .and_then(|w| w.as_f64())
        .is_some_and(|w| w < 1200.0)
}

#[component]
pub fn Shell(children: Children) -> impl IntoView {
    let open = RwSignal::new(!narrow() && dom::store_get("sidebar").as_deref() != Some("closed"));
    let s = session();
    let loc = use_location();
    // Page of the queues, when this server has it (`ENABLE_BULLMQ_DASHBOARD`).
    let queues = RwSignal::new(false);
    let admin = Memo::new(move |_| {
        s.user
            .with(|u| u.as_ref().is_some_and(|u| u["isOrganizationAdmin"] == true))
    });
    Effect::new(move |_| {
        if admin.get() {
            api::spawn(async move {
                if let Ok(v) = api::get("/settings").await {
                    queues.set(v["queues"] == true);
                }
            });
        } else {
            queues.set(false);
        }
    });
    let toggle = move |_| {
        open.update(|o| *o = !*o);
        if !narrow() {
            dom::store_set(
                "sidebar",
                if open.get_untracked() {
                    "open"
                } else {
                    "closed"
                },
            );
        }
    };
    let link = move |(title, url, ic, permission): (
        &'static str,
        &'static str,
        &'static str,
        &'static str,
    )| {
        let path = loc.pathname;
        view! {
            <Show when=move || { s.user.track(); s.can(permission) }>
                <a href=url class:on=move || path.with(|p| p == url || p.starts_with(&format!("{url}/"))) on:click=move |_| if narrow() { open.set(false) }>{icon(ic)}{title}</a>
            </Show>
        }
    };
    view! {
        <header class="top">
            <a class="brand" href="/"><img src="/logo.png" alt=""/>"VibeFlow"</a>
            <button class="ib tone save" aria-label="Menu" on:click=toggle>{icon("menu")}</button>
            <div class="grow"></div>
            <WorkspaceSwitcher/>
            <button class="ib" title="Light or dark theme" aria-label="Light or dark theme" on:click=move |_| s.dark.update(|d| *d = !*d)>{move || if s.dark.get() { icon("sun").into_any() } else { icon("moon").into_any() }}</button>
            <Profile/>
        </header>
        <Show when=move || open.get() && narrow()><div class="scrim" on:click=move |_| open.set(false)></div></Show>
        <nav class="side" class:closed=move || !open.get()>
            {MENU.iter().copied().map(link).collect_view()}
            {EVALUATIONS.iter().any(|m| s.can(m.3)).then(|| view! { <hr/><div class="cap">"Evaluations"</div> })}
            {EVALUATIONS.iter().copied().map(link).collect_view()}
            {TEAM.iter().any(|m| s.can(m.3)).then(|| view! { <hr/><div class="cap">"User & Workspace Management"</div> })}
            {TEAM.iter().copied().map(link).collect_view()}
            <hr/><div class="cap">"Others"</div>
            {OTHERS.iter().copied().map(link).collect_view()}
            {move || queues.get().then(|| link(("Queues", "/admin/queues", "checklist", "")))}
        </nav>
        <main class="main" class:wide=move || !open.get()>{children()}</main>
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Open {
    None,
    Menu,
    Export,
    About,
}

#[component]
fn Profile() -> impl IntoView {
    let open = RwSignal::new(Open::None);
    let s = session();
    let t = toasts();
    let nav = use_navigate();
    let file = NodeRef::<leptos::html::Input>::new();
    let to_account = nav.clone();
    let logout = move |_| {
        let nav = nav.clone();
        api::spawn(async move {
            let _ = api::post("/account/logout", json!({})).await;
            s.user.set(None);
            nav("/signin", Default::default());
        });
    };
    let import = move |e: web_sys::Event| {
        let Some(f) = dom::chosen_files(&e).into_iter().next() else {
            return;
        };
        open.set(Open::None);
        api::spawn(async move {
            let Ok(v) = serde_json::from_str::<Value>(&dom::file_text(&f).await) else {
                return t.error("Invalid Imported File");
            };
            t.ok("Importing...");
            match api::post("/export-import/import", v).await {
                Ok(r) => {
                    let ignored = r["ignored"]
                        .as_array()
                        .map(|a| {
                            a.iter()
                                .filter_map(Value::as_str)
                                .collect::<Vec<_>>()
                                .join(", ")
                        })
                        .unwrap_or_default();
                    if let Some(n) = r["movedToMcpServers"]
                        .as_array()
                        .map(Vec::len)
                        .filter(|n| *n > 0)
                    {
                        t.ok(format!(
                            "{n} MCP server(s) of the original program adapted: an agent has them in MCP Servers"
                        ));
                    }
                    if ignored.is_empty() {
                        t.ok("Import All successful")
                    } else {
                        t.warn(format!("Import done. Not supported and ignored: {ignored}"))
                    }
                }
                Err(e) => t.error(format!("Failed to import: {e}")),
            }
        });
    };
    view! {
        <div style="position:relative">
            <button class="ib tone save" aria-label="Profile" aria-haspopup="menu" on:click=move |_| open.update(|o| *o = if *o == Open::Menu { Open::None } else { Open::Menu })>{icon("settings")}</button>
            <Show when=move || open.get() == Open::Menu>
                <div style="position:fixed;inset:0;z-index:50" on:click=move |_| open.set(Open::None)></div>
                <div class="menu" style="right:0;top:46px;width:230px" role="menu">
                    <div style="padding:8px 10px" class="ellipsis"><b>{move || s.user.with(|u| u.as_ref().and_then(|u| u["name"].as_str()).unwrap_or("").to_string())}</b></div>
                    <button class="opt" role="menuitem" hidden=denied("workspace:export") on:click=move |_| open.set(Open::Export)>{icon("download")}" Export"</button>
                    <button class="opt" role="menuitem" hidden=denied("workspace:import") on:click=move |_| if let Some(i) = file.get_untracked() { i.click() }>{icon("upload")}" Import"</button>
                    <button class="opt" role="menuitem" on:click={ let nav = to_account.clone(); move |_| { open.set(Open::None); nav("/account", Default::default()); } }>{icon("user")}" Account Settings"</button>
                    <button class="opt" role="menuitem" on:click=move |_| open.set(Open::About)>{icon("info")}" Version"</button>
                    <button class="opt" role="menuitem" on:click=logout.clone()>{icon("logout")}" Logout"</button>
                </div>
            </Show>
            <input type="file" accept=".json" hidden node_ref=file on:change=import/>
        </div>
        {move || match open.get() {
            Open::Export => view! { <Export on_close=move |()| open.set(Open::None)/> }.into_any(),
            Open::About => view! { <About on_close=move |()| open.set(Open::None)/> }.into_any(),
            _ => ().into_any(),
        }}
    }
}

const EXPORTS: &[(&str, &str)] = &[
    ("agentflowv2", "Agentflows"),
    ("chat_message", "Chat Messages"),
    ("chat_feedback", "Chat Feedbacks"),
    ("custom_template", "Custom Templates"),
    ("execution", "Executions"),
    ("tool", "Tools"),
    ("variable", "Variables"),
];

#[component]
fn Export(#[prop(into)] on_close: Callback<()>) -> impl IntoView {
    let chosen = RwSignal::new(EXPORTS.iter().map(|e| e.0).collect::<Vec<_>>());
    let t = toasts();
    let run = move |_| {
        let sel: serde_json::Map<String, Value> = chosen
            .get_untracked()
            .into_iter()
            .map(|k| (k.to_string(), json!(true)))
            .collect();
        on_close.run(());
        t.ok("Exporting..");
        api::spawn(async move {
            match api::post("/export-import/export", Value::Object(sel)).await {
                Ok(mut v) => {
                    let name = v
                        .as_object_mut()
                        .and_then(|o| o.remove("FileDefaultName"))
                        .and_then(|n| n.as_str().map(str::to_string))
                        .unwrap_or_else(|| "ExportData.json".into());
                    dom::download_json(&name, &v);
                }
                Err(e) => t.error(format!("Failed to export all: {e}")),
            }
        });
    };
    let footer = move || view! { <button class="btn text" on:click=move |_| on_close.run(())>"Cancel"</button><button class="btn primary" disabled=move || chosen.with(Vec::is_empty) on:click=run>"Export"</button> };
    view! {
        <Dialog title="Select Data to Export" on_close=on_close footer=footer>
            {EXPORTS.iter().copied().map(|(k, label)| view! {
                <label class="chk"><input type="checkbox" prop:checked=move || chosen.with(|c| c.contains(&k)) on:change=move |_| chosen.update(|c| if c.contains(&k) { c.retain(|x| *x != k) } else { c.push(k) })/>{label}</label>
            }).collect_view()}
            <p class="small muted">"Credentials, API keys and secret variables are never exported."</p>
        </Dialog>
    }
}

#[component]
fn About(#[prop(into)] on_close: Callback<()>) -> impl IntoView {
    let version = RwSignal::new(String::new());
    api::spawn(async move {
        if let Ok(v) = api::get("/version").await {
            version.try_set(v["version"].as_str().unwrap_or("").to_string());
        }
    });
    view! {
        <Dialog title="VibeFlow" size="sm" on_close=on_close>
            <p>"Server version: "<b>{move || version.get()}</b></p>
            <p>"Interface version: "<b>{vibeflow_core::VERSION}</b></p>
            <p class="muted small">"Apache License 2.0"</p>
        </Dialog>
    }
}
