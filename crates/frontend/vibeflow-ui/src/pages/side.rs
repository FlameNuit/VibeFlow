//! Right side panel of the ChatBot: integrated browser, files of the project, monitoring.

use super::chatbot::Monitoring;
use crate::api::{self, Abort, Body};
use crate::auth::denied;
use crate::dom;
use crate::ui::{Loader, Markdown, icon, loading, s, toasts};
use leptos::prelude::*;
use serde_json::{Value, json};
use std::collections::HashSet;
use wasm_bindgen::JsCast;

const VIEWS: [(&str, &str, &str); 3] = [
    ("browser", "Browser", "globe"),
    ("files", "Files", "folder"),
    ("monitor", "Monitoring", "gauge"),
];
const WIDTH: &str = "chatbot.side.width";

/// State shared by a conversation and its panel.
#[derive(Clone, Copy)]
pub struct Panel {
    /// View shown; empty when the panel is closed.
    pub view: RwSignal<String>,
    /// Address to open: (session, address).
    pub ask: RwSignal<Option<(String, String)>>,
    /// Grows when an agent may have changed the files.
    pub tick: RwSignal<u32>,
}

impl Panel {
    pub fn new() -> Self {
        Self {
            view: RwSignal::new(dom::store_get("chatbot.side").unwrap_or_default()),
            ask: RwSignal::new(None),
            tick: RwSignal::new(0),
        }
    }
    pub fn show(self, view: &str) {
        self.view.set(view.into());
        dom::store_set("chatbot.side", view);
    }
}

/// Buttons that open and close the views.
pub fn side_buttons(p: Panel) -> impl IntoView {
    VIEWS.map(|(id, label, i)| view! {
        <button class="ib" class:on=move || p.view.with(|v| v == id) title=label aria-label=label aria-pressed=move || p.view.with(|v| v == id).to_string() on:click=move |_| p.show(if p.view.with_untracked(|v| v == id) { "" } else { id })>{icon(i)}</button>
    }).collect_view()
}

#[component]
pub fn Side(session: Memo<String>, panel: Panel) -> impl IntoView {
    let kept = dom::store_get(WIDTH).and_then(|w| w.parse().ok());
    let width = RwSignal::new(kept.unwrap_or(560.0_f64));
    let from = RwSignal::new(None::<(f64, f64)>);
    dom::on_window("pointermove", move |e| {
        if let (Some((x, w)), Some(e)) = (from.get_untracked(), e.dyn_ref::<web_sys::PointerEvent>()) {
            width.set((w + x - f64::from(e.client_x())).clamp(300.0, 1400.0));
        }
    });
    dom::on_window("pointerup", move |_| {
        if from.get_untracked().is_some() {
            from.set(None);
            dom::store_set(WIDTH, &format!("{:.0}", width.get_untracked()));
        }
    });
    let style = move || {
        let w = if panel.view.with(|v| v == "monitor") { 270.0 } else { width.get() };
        format!("width:{w:.0}px")
    };
    view! {
        <aside class="dock" class:drag=move || from.with(Option::is_some) style=style aria-label="Side panel">
            <div class="grip" title="Resize" on:pointerdown=move |e| { e.prevent_default(); from.set(Some((f64::from(e.client_x()), width.get_untracked()))); }></div>
            <div class="stabs" role="tablist">
                {VIEWS.map(|(id, label, i)| view! { <button role="tab" class:on=move || panel.view.with(|v| v == id) aria-selected=move || panel.view.with(|v| v == id).to_string() on:click=move |_| panel.show(id)>{icon(i)}{label}</button> }).collect_view()}
                <span class="grow"></span><button class="ib sm" title="Close" aria-label="Close the panel" on:click=move |_| panel.show("")>{icon("x")}</button>
            </div>
            {move || {
                let id = session.get();
                match panel.view.get().as_str() {
                    "browser" => view! { <Browser session=id panel=panel/> }.into_any(),
                    "files" => view! { <Files session=id panel=panel/> }.into_any(),
                    _ => view! { <Monitoring session=session/> }.into_any(),
                }
            }}
        </aside>
    }
}

// ------------------------------------------------------------------ browser

/// Sizes of the page. It is drawn at this size, then reduced to the width of the panel.
const SIZES: [(&str, u32, u32); 4] = [
    ("Desktop", 1280, 800),
    ("Large screen", 1920, 1080),
    ("Tablet", 768, 1024),
    ("Phone", 390, 844),
];

fn modifiers(alt: bool, ctrl: bool, meta: bool, shift: bool) -> u32 {
    u32::from(alt) | u32::from(ctrl) << 1 | u32::from(meta) << 2 | u32::from(shift) << 3
}

#[component]
fn Browser(session: String, panel: Panel) -> impl IntoView {
    let t = toasts();
    let id = StoredValue::new(session);
    let base = move || format!("/chatbot/sessions/{}/browser", id.get_value());
    let page = RwSignal::new(None::<Value>);
    let ready = RwSignal::new(None::<bool>);
    let frame = RwSignal::new((String::new(), 0.0_f64, 0.0_f64));
    let typed = RwSignal::new(String::new());
    let editing = RwSignal::new(false);
    let busy = RwSignal::new(false);
    let lines = RwSignal::new(None::<Vec<Value>>);
    let abort = StoredValue::new_local(None::<Abort>);
    let img = NodeRef::<leptos::html::Img>::new();
    on_cleanup(move || {
        if let Some(Some(a)) = abort.try_get_value() {
            a.0.abort();
        }
    });
    let seen = move |v: &Value| {
        if page.is_disposed() {
            return;
        }
        if !editing.get_untracked() {
            let u = s(v, "url");
            typed.set(if u == "about:blank" { String::new() } else { u });
        }
        page.set((v["closed"] != true).then(|| v.clone()));
    };
    // Pictures and state of the page, until it is closed.
    let connect = move || {
        if abort.with_value(Option::is_some) {
            return;
        }
        let Some(a) = Abort::new() else { return };
        abort.set_value(Some(a.clone()));
        api::spawn(async move {
            let path = format!("{}/stream", base());
            let mut tries = 0;
            loop {
                let r = api::stream("GET", &path, Body::None, &a.0, |event, v| {
                    if frame.is_disposed() {
                        return;
                    }
                    if event == "frame" {
                        let n = |k: &str| v[k].as_f64().unwrap_or(0.0);
                        let src = format!("data:image/jpeg;base64,{}", v["data"].as_str().unwrap_or(""));
                        frame.set((src, n("width"), n("height")));
                    } else {
                        seen(v);
                    }
                })
                .await;
                if page.is_disposed() || a.0.signal().aborted() {
                    return;
                }
                tries += 1;
                let refused = r.is_err_and(|e| e.status >= 400);
                if refused || tries > 20 || page.with_untracked(Option::is_none) {
                    break;
                }
                dom::sleep(1000).await;
                if page.is_disposed() {
                    return;
                }
            }
            abort.set_value(None);
            page.set(None);
            frame.set(Default::default());
        });
    };
    let act = move |body: Value| {
        api::spawn(async move {
            let slow = matches!(body["action"].as_str(), Some("open" | "navigate" | "reload" | "back" | "forward"));
            if slow {
                busy.try_set(true);
            }
            let r = api::post(&base(), body).await;
            if page.is_disposed() {
                return;
            }
            if slow {
                busy.set(false);
            }
            match r {
                Ok(v) if v["page"].is_object() => {
                    seen(&v["page"]);
                    connect();
                }
                Ok(v) if v["lines"].is_array() => lines.set(v["lines"].as_array().cloned()),
                Ok(_) => {}
                Err(e) => {
                    t.error(e);
                    // An address that does not answer leaves the page open.
                    if slow && let Ok(v) = api::get(&base()).await && v["page"].is_object() && !page.is_disposed() {
                        seen(&v["page"]);
                        connect();
                    }
                }
            }
        });
    };
    // A server has just been started: its page opens, unless the agent already opened one.
    Effect::new(move |_| {
        let asked = panel.ask.get().filter(|(at, _)| id.with_value(|i| i == at));
        let url = asked.map(|a| a.1);
        if url.is_some() {
            panel.ask.set(None);
        }
        let first = ready.with_untracked(Option::is_none);
        if !first && url.is_none() {
            return;
        }
        api::spawn(async move {
            let r = api::get(&base()).await;
            if page.is_disposed() {
                return;
            }
            let Ok(v) = r else { return };
            ready.set(Some(v["available"] == true));
            if v["page"].is_object() {
                seen(&v["page"]);
                connect();
            }
            let blank = matches!(v["page"]["url"].as_str(), None | Some("" | "about:blank"));
            if let Some(u) = url.filter(|_| blank && v["available"] == true) {
                act(json!({"action": "navigate", "url": u}));
            }
        });
    });

    // Gestures travel together, in their order.
    let queue = StoredValue::new(Vec::<Value>::new());
    let sending = StoredValue::new(false);
    let push = move |g: Value| {
        if denied("chatbot:use") {
            return;
        }
        queue.update_value(|q| {
            if g["type"] == "move" && q.last().is_some_and(|l| l["type"] == "move") {
                q.pop();
            }
            q.push(g);
        });
        if sending.get_value() {
            return;
        }
        sending.set_value(true);
        api::spawn(async move {
            loop {
                dom::sleep(20).await;
                let Some(all) = queue.try_update_value(std::mem::take) else {
                    return;
                };
                if all.is_empty() {
                    sending.try_update_value(|s| *s = false);
                    return;
                }
                let _ = api::post(&base(), json!({"action": "gestures", "gestures": all})).await;
            }
        });
    };
    let place = move |e: &web_sys::MouseEvent| -> Option<(f64, f64)> {
        let r = img.get_untracked()?.get_bounding_client_rect();
        let (_, w, h) = frame.get_untracked();
        let x = (f64::from(e.client_x()) - r.left()) / r.width().max(1.0) * w;
        let y = (f64::from(e.client_y()) - r.top()) / r.height().max(1.0) * h;
        Some((x.round(), y.round()))
    };
    let last = StoredValue::new((0.0_f64, 0.0_f64, 0.0_f64, 0_u32));
    let mouse = move |kind: &'static str, e: &web_sys::MouseEvent| {
        let Some((x, y)) = place(e) else { return };
        let clicks = if kind == "down" {
            // The keyboard follows the mouse: a picture does not take the focus by itself.
            if let Some(i) = img.get_untracked().and_then(|i| i.parent_element()) {
                let _ = i.unchecked_into::<web_sys::HtmlElement>().focus();
            }
            let now = js_sys::Date::now();
            let (at, px, py, n) = last.get_value();
            let again = now - at < 450.0 && (px - x).abs() < 6.0 && (py - y).abs() < 6.0;
            let n = if again { n % 3 + 1 } else { 1 };
            last.set_value((now, x, y, n));
            n
        } else {
            last.get_value().3.max(1)
        };
        let m = modifiers(e.alt_key(), e.ctrl_key(), e.meta_key(), e.shift_key());
        push(json!({"type": kind, "x": x, "y": y, "button": e.button(), "buttons": e.buttons(), "clicks": clicks, "modifiers": m}));
    };
    let key = move |e: web_sys::KeyboardEvent| {
        let k = e.key();
        let (ctrl, shift) = (e.ctrl_key() || e.meta_key(), e.shift_key());
        if k == "Escape" && shift {
            if let Some(i) = img.get_untracked().and_then(|i| i.parent_element()) {
                let _ = i.unchecked_into::<web_sys::HtmlElement>().blur();
            }
            return;
        }
        // The text comes with the paste event.
        if ctrl && !e.alt_key() && k.eq_ignore_ascii_case("v") {
            return;
        }
        e.prevent_default();
        if ctrl && !e.alt_key() && matches!(k.as_str(), "c" | "C" | "x" | "X") {
            api::spawn(async move {
                if let Ok(v) = api::post(&base(), json!({"action": "selection"})).await && !s(&v, "text").is_empty() {
                    dom::copy(&s(&v, "text"));
                }
            });
            if k.eq_ignore_ascii_case("c") {
                return;
            }
        }
        // Characters written with AltGr.
        if e.get_modifier_state("AltGraph") && k.chars().count() == 1 {
            return push(json!({"type": "text", "text": k}));
        }
        push(json!({"type": "key", "key": k, "modifiers": modifiers(e.alt_key(), e.ctrl_key(), e.meta_key(), shift)}));
    };
    let size = move |v: String| {
        if let Some((_, w, h)) = SIZES.iter().find(|x| x.0 == v) {
            act(json!({"action": "resize", "width": w, "height": h}));
        }
    };
    let is = move |k: &'static str| page.with(|p| p.as_ref().is_some_and(|p| p[k] == true));
    let get = move |k: &'static str| page.with(|p| p.as_ref().map(|p| s(p, k)).unwrap_or_default());
    let errors = move || page.with(|p| p.as_ref().and_then(|p| p["errors"].as_u64()).unwrap_or(0));
    let shut = denied("chatbot:use");
    view! {
        <div class="bw">
            <form class="bbar" on:submit=move |e| { e.prevent_default(); editing.set(false); let u = typed.get_untracked(); if !u.trim().is_empty() { act(json!({"action": "navigate", "url": u.trim()})); } }>
                <button type="button" class="ib sm" title="Back" aria-label="Back" disabled=move || shut || !is("back") on:click=move |_| act(json!({"action": "back"}))>{icon("back")}</button>
                <button type="button" class="ib sm" title="Forward" aria-label="Forward" disabled=move || shut || !is("forward") on:click=move |_| act(json!({"action": "forward"}))>{icon("right")}</button>
                <button type="button" class="ib sm" title="Reload" aria-label="Reload" disabled=move || shut || page.with(Option::is_none) on:click=move |_| act(json!({"action": "reload"}))>{move || if busy.get() || is("loading") { view! { <span class="spin sm"></span> }.into_any() } else { icon("refresh").into_any() }}</button>
                <input class="input" aria-label="Address" placeholder="localhost:3000" spellcheck="false" autocomplete="off" disabled=shut prop:value=move || typed.get() on:focus=move |_| editing.set(true) on:blur=move |_| editing.set(false) on:input=move |e| typed.set(event_target_value(&e))/>
                <select class="input" aria-label="Size of the page" title="Size of the page" disabled=move || shut || page.with(Option::is_none) on:change=move |e| size(event_target_value(&e))>
                    {SIZES.map(|(n, w, h)| view! { <option value=n selected=move || page.with(|p| p.as_ref().is_some_and(|p| p["width"] == w && p["height"] == h))>{n}</option> }).collect_view()}
                </select>
                <button type="button" class="ib sm" class:danger=move || { errors() != 0 } title=move || format!("Console: {} error(s)", errors()) aria-label="Console" disabled=move || page.with(Option::is_none) on:click=move |_| if lines.with_untracked(Option::is_some) { lines.set(None) } else { act(json!({"action": "console"})) }>{icon("logs")}</button>
                <a class="ib sm" class:off=move || page.with(Option::is_none) title="Open in your browser" aria-label="Open in your browser" target="_blank" rel="noopener noreferrer" href=move || Some(get("url")).filter(|u| u.starts_with("http"))>{icon("expand")}</a>
                <button type="button" class="ib sm" title="Close the page" aria-label="Close the page" disabled=move || shut || page.with(Option::is_none) on:click=move |_| act(json!({"action": "close"}))>{icon("x")}</button>
            </form>
            {move || Some(get("activity")).filter(|a| !a.is_empty()).map(|a| view! { <div class="bact small" role="status">{icon("robot")}<span class="ellipsis">{a}</span></div> })}
            <div class="bview">
                <Show when=move || page.with(Option::is_some) fallback=move || match ready.get() {
                    None => loading().into_any(),
                    Some(true) => view! { <div class="empty">{icon("globe")}<p>"The page opens here when an agent starts a server on this computer. You can also type an address."</p></div> }.into_any(),
                    Some(false) => view! { <div class="empty">{icon("alert")}<p>"The integrated browser needs Chrome, Chromium or Edge on the computer that runs VibeFlow."</p></div> }.into_any(),
                }>
                    <div class="shot" tabindex="0" role="application" aria-label="Page. Shift and Escape to leave it" on:keydown=key
                        on:paste=move |e: web_sys::ClipboardEvent| { e.prevent_default(); if let Some(x) = e.clipboard_data().and_then(|d| d.get_data("text/plain").ok()).filter(|x| !x.is_empty()) { push(json!({"type": "text", "text": x})); } }>
                        <img node_ref=img draggable="false" alt=move || get("title") src=move || frame.with(|f| f.0.clone()) hidden=move || frame.with(|f| f.0.is_empty())
                            on:mousedown=move |e| mouse("down", &e) on:mouseup=move |e| mouse("up", &e) on:mousemove=move |e| mouse("move", &e) on:contextmenu=|e| e.prevent_default()
                            on:wheel=move |e| { e.prevent_default(); if let Some((x, y)) = place(&e) { let k = if e.delta_mode() == 1 { 32.0 } else { 1.0 }; push(json!({"type": "wheel", "x": x, "y": y, "dx": e.delta_x() * k, "dy": e.delta_y() * k})); } }/>
                    </div>
                </Show>
            </div>
            {move || lines.get().map(|l| view! { <div class="bcon"><div class="row between"><b class="small">"Console"</b><span><button class="ib sm" title="Refresh" aria-label="Refresh the console" on:click=move |_| act(json!({"action": "console"}))>{icon("refresh")}</button><button class="ib sm" title="Close" aria-label="Close the console" on:click=move |_| lines.set(None)>{icon("x")}</button></span></div>
                {if l.is_empty() { view! { <p class="small muted">"No message"</p> }.into_any() } else { l.into_iter().map(|x| view! { <div class=if x["level"] == "error" { "mono small err" } else { "mono small" }>{s(&x, "text")}</div> }).collect_view().into_any() }}</div> })}
        </div>
    }
}

// ------------------------------------------------------------------ files

#[derive(Clone, Copy)]
struct Explorer {
    session: StoredValue<String>,
    chosen: RwSignal<Option<String>>,
    opened: RwSignal<HashSet<String>>,
    tick: RwSignal<u32>,
}

fn file_url(session: &str, what: &str, path: &str) -> String {
    format!("/chatbot/sessions/{session}/files{what}?path={}", api::enc(path))
}

fn size_text(n: f64) -> String {
    if n < 1024.0 {
        format!("{n:.0} B")
    } else if n < 1024.0 * 1024.0 {
        format!("{:.1} KB", n / 1024.0)
    } else {
        format!("{:.1} MB", n / 1024.0 / 1024.0)
    }
}

fn file_icon(name: &str) -> &'static str {
    match name.rsplit('.').next().unwrap_or("").to_lowercase().as_str() {
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" => "image",
        "md" | "txt" | "pdf" | "docx" => "note",
        "pptx" => "gauge",
        "rs" | "js" | "ts" | "tsx" | "py" | "html" | "css" | "json" | "toml" | "yaml" | "yml" => "code",
        _ => "logs",
    }
}

/// Content of a folder; `AnyView` because a folder contains folders.
fn folder(x: Explorer, path: String, depth: usize) -> AnyView {
    let at = path.clone();
    let l = Loader::new(move || {
        let t = x.tick.get();
        format!("{}&t={t}", file_url(&x.session.get_value(), "", &at))
    });
    // The lines stay when a refresh finds the same content.
    let rows = Memo::new(move |_| l.data.get());
    let pad = move |more: usize| format!("padding-left:{}px", 6 + depth * 14 + more);
    (move || {
        let Some(v) = rows.get() else {
            return l.state();
        };
        let entries = v["entries"].as_array().cloned().unwrap_or_default();
        let more = v["more"].as_u64().unwrap_or(0);
        let none = entries.is_empty();
        let path = path.clone();
        let all = entries.into_iter().map(move |e| {
            let name = s(&e, "name");
            let full = if path.is_empty() { name.clone() } else { format!("{path}/{name}") };
            let full = StoredValue::new(full);
            if e["dir"] == true {
                let open = Memo::new(move |_| full.with_value(|f| x.opened.with(|o| o.contains(f))));
                return view! {
                    <div class="ti"><button class="n" style=pad(0) aria-expanded=move || open.get().to_string() on:click=move |_| x.opened.update(|o| { let f = full.get_value(); if !o.remove(&f) { o.insert(f); } })>{move || icon(if open.get() { "down" } else { "right" })}{icon("folder")}<span class="ellipsis">{name}</span></button></div>
                    {move || open.get().then(|| folder(x, full.get_value(), depth + 1))}
                }.into_any();
            }
            let size = size_text(e["size"].as_f64().unwrap_or(0.0));
            view! { <div class="ti" class:on=move || full.with_value(|f| x.chosen.with(|c| c.as_ref() == Some(f)))><button class="n" style=pad(20) title=format!("{name}, {size}") on:click=move |_| x.chosen.set(Some(full.get_value()))>{icon(file_icon(&name))}<span class="ellipsis grow">{name.clone()}</span><span class="small muted">{size.clone()}</span></button></div> }.into_any()
        }).collect_view();
        Some(view! {
            {all}
            {none.then(|| view! { <p class="small muted" style=pad(20)>"Empty folder"</p> })}
            {(more != 0).then(|| view! { <p class="small muted" style=pad(20)>{format!("{more} more files are not shown")}</p> })}
        }.into_any())
    })
    .into_any()
}

#[component]
fn Files(session: String, panel: Panel) -> impl IntoView {
    let id = StoredValue::new(session);
    let x = Explorer {
        session: id,
        chosen: RwSignal::new(None),
        opened: RwSignal::new(HashSet::new()),
        tick: panel.tick,
    };
    let root = Loader::new(move || file_url(&id.get_value(), "", ""));
    let name = move || root.data.with(|d| d.as_ref().map(|d| s(d, "root")).filter(|r| !r.is_empty()).unwrap_or_else(|| "Default workspace".into()));
    let place = move || root.data.with(|d| d.as_ref().map(|d| s(d, "folder")).unwrap_or_default());
    view! {
        <div class="fx">
            <div class="row fhead"><span class="grow ellipsis" title=place>{icon("folder")}" "<b>{name}</b></span><button class="ib sm" title="Refresh" aria-label="Refresh the files" on:click=move |_| x.tick.update(|t| *t = t.wrapping_add(1))>{icon("refresh")}</button></div>
            <div class="flist" class:half=move || x.chosen.with(Option::is_some)>{folder(x, String::new(), 0)}</div>
            {move || x.chosen.get().map(|p| view! { <Preview x=x path=p/> })}
        </div>
    }
}

#[component]
fn Preview(x: Explorer, path: String) -> impl IntoView {
    let path = StoredValue::new(path);
    let url = move |what: &str| x.session.with_value(|i| path.with_value(|p| file_url(i, what, p)));
    let l = Loader::new(move || format!("{}&t={}", url("/preview"), x.tick.get()));
    let shown = Memo::new(move |_| l.data.get());
    let direct = move |what: &str| format!("/api/v1{}", url(what));
    let body = move || {
        // A file being written may be refused for a moment: what was read stays.
        let Some(v) = shown.get() else {
            return l.state();
        };
        let n = |k: &str| v[k].as_u64().unwrap_or(0);
        Some(match v["kind"].as_str().unwrap_or("") {
            "markdown" => view! { <div class="doc"><Markdown text=s(&v, "text")/></div> }.into_any(),
            // The server writes this HTML: the text of the file is escaped.
            "docx" => view! { <div class="doc paper" inner_html=s(&v, "html")></div> }.into_any(),
            "pptx" => {
                let ratio = v["ratio"].as_f64().unwrap_or(1.78);
                let all = v["slides"].as_array().cloned().unwrap_or_default();
                view! { <div class="slides">{all.into_iter().enumerate().map(|(i, h)| view! { <div class="small muted">{i + 1}</div><div class="sl" style=format!("aspect-ratio:{ratio:.4}") inner_html=h.as_str().unwrap_or("").to_string()></div> }).collect_view()}</div> }.into_any()
            }
            "pdf" => {
                let t = x.tick.get_untracked();
                view! { <div class="slides">{(0..n("pages")).map(|i| view! { <img class="pg" loading="lazy" alt=format!("Page {}", i + 1) src=format!("{}&page={i}&t={t}", direct("/page"))/> }).collect_view()}</div> }.into_any()
            }
            "image" => view! { <div class="doc" style="text-align:center"><img alt=s(&v, "name") src=format!("{}&t={}", direct("/raw"), x.tick.get_untracked()) style="max-width:100%"/></div> }.into_any(),
            "text" => view! { <pre class="code">{s(&v, "text")}</pre>{(v["cut"] == true).then(|| view! { <p class="small muted">"Only the first megabyte is shown."</p> })} }.into_any(),
            _ => view! { <div class="empty">{icon("logs")}<p>"No preview for this type of file."</p></div> }.into_any(),
        })
    };
    let name = path.with_value(|p| p.rsplit('/').next().unwrap_or("").to_string());
    view! {
        <div class="fprev">
            <div class="row fhead"><b class="grow ellipsis" title=path.get_value()>{name}</b>
                <a class="ib sm" title="Download" aria-label="Download" rel="external" download="" href=format!("{}&download=1", direct("/raw"))>{icon("download")}</a>
                <button class="ib sm" title="Close" aria-label="Close the preview" on:click=move |_| x.chosen.set(None)>{icon("x")}</button></div>
            <div class="fbody">{body}</div>
        </div>
    }
}
