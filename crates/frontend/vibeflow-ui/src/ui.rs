//! Shared components: icons, dialogs, notifications, fields, lists.

use crate::{api, dom};
use leptos::prelude::*;
use pulldown_cmark::{CowStr, Event, LinkType, Options, Parser, Tag, TagEnd, html};
use serde_json::Value;
use vibeflow_flow_model::agentflow::node_color;
use vibeflow_flow_model::icons::icon_path;
pub use vibeflow_flow_model::icons::node_icon;
use wasm_bindgen::JsCast;

// ------------------------------------------------------------------ icons

#[component]
pub fn Icon(#[prop(into)] name: Signal<&'static str>) -> impl IntoView {
    view! { <svg class="i" viewBox="0 0 24 24" aria-hidden="true"><path d=move || icon_path(name.get())></path></svg> }
}

pub fn icon(name: &'static str) -> impl IntoView {
    view! { <svg class="i" viewBox="0 0 24 24" aria-hidden="true"><path d=icon_path(name)></path></svg> }
}

pub fn node_badge(name: &str, small: bool) -> impl IntoView + use<> {
    let color = node_color(name);
    view! { <span class=if small { "nic sm" } else { "nic" } style=format!("background:{color}")>{icon(node_icon(name))}</span> }
}

// ------------------------------------------------------------------ notifications

// These services live as long as the application. They are used in event handlers and in
// asynchronous code, where the contexts of Leptos are not available.
thread_local! {
    static TOASTS: std::cell::Cell<Option<Toasts>> = const { std::cell::Cell::new(None) };
    static CONFIRM: std::cell::Cell<Option<Confirm>> = const { std::cell::Cell::new(None) };
}

#[derive(Clone, Copy)]
pub struct Toasts(RwSignal<Vec<(u32, &'static str, String)>>, StoredValue<u32>);

impl Toasts {
    pub fn provide() {
        let t = Self(RwSignal::new(vec![]), StoredValue::new(0));
        TOASTS.with(|c| c.set(Some(t)));
    }
    fn push(self, kind: &'static str, text: String) {
        self.1.update_value(|n| *n += 1);
        let id = self.1.get_value();
        self.0.update(|l| l.push((id, kind, text)));
        dom::timeout(if kind == "error" { 9000 } else { 4000 }, move || {
            self.close(id)
        });
    }
    fn close(self, id: u32) {
        self.0.update(|l| l.retain(|t| t.0 != id));
    }
    pub fn ok(self, t: impl Into<String>) {
        self.push("", t.into());
    }
    pub fn warn(self, t: impl Into<String>) {
        self.push("warn", t.into());
    }
    pub fn error(self, t: impl std::fmt::Display) {
        self.push("error", t.to_string());
    }
}

pub fn toasts() -> Toasts {
    TOASTS
        .with(std::cell::Cell::get)
        .expect("provided by the application")
}

#[component]
pub fn ToastHost() -> impl IntoView {
    let t = toasts();
    view! {
        <div class="toasts" role="status" aria-live="polite">
            <For each=move || t.0.get() key=|x| x.0 children=move |(id, kind, text)| view! {
                <div class=format!("toast {kind}")><span class="grow">{text}</span><button class="ib sm" aria-label="Dismiss" on:click=move |_| t.close(id)>{icon("x")}</button></div>
            }/>
        </div>
    }
}

// ------------------------------------------------------------------ dialogs

/// Modal window. Escape and the cross close it.
#[component]
pub fn Dialog(
    #[prop(into)] title: Signal<String>,
    #[prop(optional)] size: &'static str,
    #[prop(into)] on_close: Callback<()>,
    #[prop(optional, into)] footer: ViewFn,
    children: Children,
) -> impl IntoView {
    let node = NodeRef::<leptos::html::Div>::new();
    let before = dom::document().active_element();
    Effect::new(move |_| {
        if let Some(n) = node.get() {
            let first = n.query_selector("section input:not([type=checkbox]):not([type=file]),section textarea,section select").ok().flatten();
            let _ = first
                .map(|f| f.unchecked_into::<web_sys::HtmlElement>())
                .unwrap_or_else(|| n.unchecked_into())
                .focus();
        }
    });
    let before = StoredValue::new_local(before);
    on_cleanup(move || {
        if let Some(Some(b)) = before.try_get_value() {
            let _ = b.unchecked_into::<web_sys::HtmlElement>().focus();
        }
    });
    view! {
        <div class="mask" on:keydown=move |e| {
            if e.key() == "Escape" {
                e.stop_propagation();
                on_close.run(());
            }
        }>
            <div class=format!("dlg {size}") role="dialog" aria-modal="true" aria-label=move || title.get() tabindex="-1" node_ref=node>
                <header><h2 class="grow ellipsis">{move || title.get()}</h2><button class="ib" aria-label="Close" on:click=move |_| on_close.run(())>{icon("x")}</button></header>
                <section>{children()}</section>
                <footer>{footer.run()}</footer>
            </div>
        </div>
    }
}

/// Keeps signals created in event handlers for as long as the component that called [`Keep::here`].
///
/// Leptos runs a handler in the scope of its element: a signal created by a click on a button
/// disappears with this button. Lists filled from handlers create their signals with this.
#[derive(Clone, Copy)]
pub struct Keep(StoredValue<Owner>);

impl Keep {
    pub fn here() -> Self {
        // A child scope: storing the current one in itself would keep it alive for ever.
        Self(StoredValue::new(
            Owner::current().map(|o| o.child()).unwrap_or_default(),
        ))
    }
    pub fn with<T>(self, f: impl FnOnce() -> T) -> T {
        match self.0.try_get_value() {
            Some(o) => o.with(f),
            None => f(),
        }
    }
}

#[derive(Clone)]
struct Question {
    title: String,
    text: String,
    action: String,
    /// Not a `Callback`: the element that asks (a menu entry) is often gone when the user answers.
    run: std::sync::Arc<dyn Fn() + Send + Sync>,
}

/// Confirmation asked before a destructive action.
#[derive(Clone, Copy)]
pub struct Confirm(RwSignal<Option<Question>>);

impl Confirm {
    pub fn provide() {
        let c = Self(RwSignal::new(None));
        CONFIRM.with(|x| x.set(Some(c)));
    }
    pub fn ask(
        self,
        title: impl Into<String>,
        text: impl Into<String>,
        action: impl Into<String>,
        run: impl Fn() + Send + Sync + 'static,
    ) {
        self.0.set(Some(Question {
            title: title.into(),
            text: text.into(),
            action: action.into(),
            run: std::sync::Arc::new(run),
        }));
    }
}

pub fn confirm() -> Confirm {
    CONFIRM
        .with(std::cell::Cell::get)
        .expect("provided by the application")
}

#[component]
pub fn ConfirmHost() -> impl IntoView {
    let c = confirm();
    move || {
        c.0.get().map(|q| {
            let run = q.run;
            let action = q.action.clone();
            let footer = move || {
                let (action, run) = (action.clone(), run.clone());
                view! {
                    <button class="btn text" on:click=move |_| c.0.set(None)>"Cancel"</button>
                    <button class="btn danger" on:click=move |_| { c.0.set(None); run(); }>{action}</button>
                }
            };
            view! { <Dialog title=q.title size="sm" on_close=move |()| c.0.set(None) footer=footer><p class="pre">{q.text}</p></Dialog> }
        })
    }
}

// ------------------------------------------------------------------ fields

#[component]
pub fn Field(
    #[prop(into)] label: String,
    #[prop(optional)] required: bool,
    #[prop(optional, into)] help: String,
    children: Children,
) -> impl IntoView {
    let help = (!help.is_empty()).then(|| view! { <span class="small muted">{help}</span> });
    view! { <label class="field"><span class="lbl">{label}{required.then(|| view! { <span class="req">" *"</span> })}</span>{children()}{help}</label> }
}

#[component]
pub fn Text(
    value: RwSignal<String>,
    #[prop(optional, into)] placeholder: String,
    #[prop(default = "text")] kind: &'static str,
    #[prop(optional, into)] name: String,
) -> impl IntoView {
    view! { <input class="input" type=kind name=name placeholder=placeholder prop:value=move || value.get() on:input=move |e| value.set(event_target_value(&e))/> }
}

/// Secret field with a button that shows its content.
#[component]
pub fn Password(
    #[prop(into)] value: Signal<String>,
    #[prop(into)] on_input: Callback<String>,
    #[prop(optional, into)] placeholder: String,
    #[prop(default = "new-password")] autocomplete: &'static str,
) -> impl IntoView {
    let shown = RwSignal::new(false);
    view! {
        <span class="combo">
            <input class="input" type=move || if shown.get() { "text" } else { "password" } autocomplete=autocomplete placeholder=placeholder prop:value=move || value.get() on:input=move |e| on_input.run(event_target_value(&e))/>
            <span class="tools"><button type="button" class="ib sm" aria-label="Show or hide" on:click=move |_| shown.update(|s| *s = !*s)><Icon name=Signal::derive(move || if shown.get() { "eyeoff" } else { "eye" })/></button></span>
        </span>
    }
}

#[component]
pub fn Switch(
    #[prop(into)] checked: Signal<bool>,
    #[prop(into)] on_change: Callback<bool>,
    #[prop(into)] label: String,
    #[prop(optional, into)] disabled: Signal<bool>,
) -> impl IntoView {
    view! { <span class="sw"><input type="checkbox" role="switch" aria-label=label prop:checked=move || checked.get() disabled=move || disabled.get() on:change=move |e| on_change.run(event_target_checked(&e))/><i></i></span> }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub struct Opt {
    pub name: String,
    pub label: String,
    pub description: String,
}

impl Opt {
    pub fn new(name: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            label: label.into(),
            description: String::new(),
        }
    }
    /// Reads the options of a parameter or of the server.
    pub fn list(v: &[Value]) -> Vec<Self> {
        v.iter()
            .map(|o| match o {
                Value::String(s) => Self::new(s, s),
                o => {
                    let name = o["name"]
                        .as_str()
                        .map(str::to_string)
                        .unwrap_or_else(|| o["name"].to_string());
                    Self {
                        label: o["label"].as_str().unwrap_or(&name).into(),
                        description: o["description"].as_str().unwrap_or("").into(),
                        name,
                    }
                }
            })
            .collect()
    }
}

/// Drop-down list with search; `free` accepts a value that is not in the list.
#[component]
pub fn Combo(
    #[prop(into)] value: Signal<String>,
    #[prop(into)] options: Signal<Vec<Opt>>,
    #[prop(into)] on_select: Callback<String>,
    #[prop(optional)] free: bool,
    #[prop(optional)] clearable: bool,
    #[prop(optional, into)] placeholder: String,
    /// Called when the list opens (lazy loading).
    #[prop(optional, into)]
    on_open: Option<Callback<()>>,
    #[prop(optional, into)] loading: Signal<bool>,
) -> impl IntoView {
    let open = RwSignal::new(false);
    let typed = RwSignal::new(None::<String>);
    let hi = RwSignal::new(0usize);
    let shown = move || {
        typed.get().unwrap_or_else(|| {
            value.with(|v| {
                options
                    .with(|o| o.iter().find(|x| &x.name == v).map(|x| x.label.clone()))
                    .unwrap_or_else(|| v.clone())
            })
        })
    };
    let filtered = Memo::new(move |_| {
        let t = typed.get().unwrap_or_default().to_lowercase();
        options.with(|o| {
            o.iter()
                .filter(|x| {
                    t.is_empty()
                        || x.label.to_lowercase().contains(&t)
                        || x.name.to_lowercase().contains(&t)
                })
                .take(300)
                .cloned()
                .collect::<Vec<_>>()
        })
    });
    let show = move || {
        if !open.get_untracked() {
            open.set(true);
            hi.set(0);
            if let Some(c) = on_open {
                c.run(());
            }
        }
    };
    let close = move || {
        open.set(false);
        if free && let Some(t) = typed.get_untracked() {
            on_select.run(t);
        }
        typed.set(None);
    };
    let pick = move |n: String| {
        typed.set(None);
        open.set(false);
        on_select.run(n);
    };
    view! {
        <div class="combo">
            <input class="input" role="combobox" autocomplete="off" aria-expanded=move || open.get().to_string() placeholder=placeholder prop:value=shown
                on:focus=move |_| show() on:click=move |_| show()
                on:input=move |e| { show(); hi.set(0); typed.set(Some(event_target_value(&e))); }
                on:blur=move |_| close()
                on:keydown=move |e| match e.key().as_str() {
                    "ArrowDown" => { e.prevent_default(); show(); hi.update(|h| *h = (*h + 1).min(filtered.with_untracked(Vec::len).saturating_sub(1))); }
                    "ArrowUp" => { e.prevent_default(); hi.update(|h| *h = h.saturating_sub(1)); }
                    "Enter" if open.get_untracked() => {
                        e.prevent_default();
                        match filtered.with_untracked(|f| f.get(hi.get_untracked()).cloned()) {
                            Some(o) => pick(o.name),
                            None => close(),
                        }
                    }
                    "Escape" if open.get_untracked() => { e.stop_propagation(); typed.set(None); open.set(false); }
                    _ => {}
                }/>
            <span class="tools">
                {move || (clearable && !value.with(String::is_empty)).then(|| view! { <button type="button" class="ib sm" aria-label="Clear" on:click=move |_| pick(String::new())>{icon("x")}</button> })}
                {move || if loading.get() { view! { <span class="spin sm" style="margin:6px"></span> }.into_any() } else { view! { <span class="ib sm" style="pointer-events:none">{icon("down")}</span> }.into_any() }}
            </span>
            <Show when=move || open.get()>
                // The press is cancelled so that the field keeps the focus until the choice is made.
                <div class="menu" role="listbox" on:mousedown=|e| e.prevent_default()>
                    <For each=move || filtered.get().into_iter().enumerate() key=|(i, o)| (*i, o.clone()) children=move |(i, o)| {
                        let name = o.name.clone();
                        view! {
                            <button type="button" tabindex="-1" class="opt" class:hi=move || hi.get() == i role="option" on:click=move |_| pick(name.clone())>
                                {o.label}{(!o.description.is_empty()).then(|| view! { <span class="small muted">{o.description}</span> })}
                            </button>
                        }
                    }/>
                    {move || (filtered.with(Vec::is_empty) && !loading.get()).then(|| view! { <div class="small muted" style="padding:8px">{if free { "Press Enter to use this value" } else { "No options" }}</div> })}
                </div>
            </Show>
        </div>
    }
}

#[component]
pub fn Select(
    #[prop(into)] value: Signal<String>,
    #[prop(into)] options: Signal<Vec<Opt>>,
    #[prop(into)] on_change: Callback<String>,
    #[prop(into)] label: String,
    #[prop(optional)] disabled: bool,
) -> impl IntoView {
    view! {
        <select class="input" aria-label=label disabled=disabled on:change=move |e| on_change.run(event_target_value(&e))>
            {move || options.get().into_iter().map(|o| { let n = o.name.clone(); view! { <option value=o.name selected=move || value.get() == n>{o.label}</option> } }).collect_view()}
        </select>
    }
}

// ------------------------------------------------------------------ pages

#[component]
pub fn Header(
    #[prop(into)] title: String,
    #[prop(optional, into)] description: String,
    #[prop(optional)] search: Option<RwSignal<String>>,
    #[prop(optional)] children: Option<Children>,
) -> impl IntoView {
    let input = NodeRef::<leptos::html::Input>::new();
    if search.is_some() {
        dom::on_window("keydown", move |e| {
            let k: &web_sys::KeyboardEvent = e.unchecked_ref();
            if (k.ctrl_key() || k.meta_key())
                && k.key() == "f"
                && let Some(i) = input.get_untracked()
            {
                e.prevent_default();
                let _ = i.focus();
            }
        });
    }
    view! {
        <div class="vh">
            <div class="grow"><h1>{title}</h1>{(!description.is_empty()).then(|| view! { <p class="muted">{description}</p> })}</div>
            {search.map(|s| view! { <input class="input search" type="search" node_ref=input placeholder="Search [Ctrl + F]" prop:value=move || s.get() on:input=move |e| s.set(event_target_value(&e)) on:keydown=move |e| if e.key() == "Escape" { if let Some(i) = input.get_untracked() { let _ = i.blur(); } }/> })}
            {children.map(|c| c())}
        </div>
    }
}

#[component]
pub fn Empty(icon_name: &'static str, #[prop(into)] text: String) -> impl IntoView {
    view! { <div class="empty">{icon(icon_name)}<p>{text}</p></div> }
}

pub fn loading() -> impl IntoView {
    view! { <div class="load"><span class="spin" role="status" aria-label="Loading"></span></div> }
}

pub fn copy_button(
    text: impl Fn() -> String + Send + Sync + 'static,
    title: &'static str,
) -> impl IntoView {
    let done = RwSignal::new(false);
    view! {
        <button type="button" class="ib sm" title=move || if done.get() { "Copied" } else { title } aria-label=title on:click=move |e| {
            e.stop_propagation();
            e.prevent_default();
            dom::copy(&text());
            done.set(true);
            dom::timeout(2000, move || { done.try_set(false); });
        }><Icon name=Signal::derive(move || if done.get() { "check" } else { "copy" })/></button>
    }
}

/// Data loaded from the server, with its error and a manual reload.
#[derive(Clone, Copy)]
pub struct Loader {
    pub data: RwSignal<Option<Value>>,
    pub error: RwSignal<Option<String>>,
    pub busy: RwSignal<bool>,
    path: Signal<String>,
    turn: StoredValue<u32>,
}

impl Loader {
    pub fn new(path: impl Fn() -> String + Send + Sync + 'static) -> Self {
        let l = Self {
            data: RwSignal::new(None),
            error: RwSignal::new(None),
            busy: RwSignal::new(false),
            path: Signal::derive(path),
            turn: StoredValue::new(0),
        };
        Effect::new(move |_| {
            l.path.track();
            l.reload();
        });
        l
    }
    pub fn reload(self) {
        let path = self.path.get_untracked();
        self.turn.update_value(|t| *t += 1);
        let turn = self.turn.get_value();
        self.busy.set(true);
        api::spawn(async move {
            let r = api::get(&path).await;
            // The view may be gone, or a newer request may have started.
            if self.turn.try_get_value() != Some(turn) {
                return;
            }
            self.busy.set(false);
            match r {
                Ok(v) => {
                    self.error.set(None);
                    self.data.set(Some(v));
                }
                Err(e) => self.error.set(Some(e.message)),
            }
        });
    }
    /// Rows of an array or of a `{data}` page.
    pub fn rows(self) -> Vec<Value> {
        self.data.with(|d| {
            d.as_ref()
                .and_then(|d| d.as_array().or(d["data"].as_array()))
                .cloned()
                .unwrap_or_default()
        })
    }
    /// Error or progress, `None` once the data is available.
    pub fn state(self) -> Option<AnyView> {
        if let Some(e) = self.error.get() {
            return Some(view! { <div class="alert bad row"><span class="grow">{e}</span><button class="btn outline sm" on:click=move |_| self.reload()>"Retry"</button></div> }.into_any());
        }
        self.data
            .with(Option::is_none)
            .then(|| loading().into_any())
    }
}

#[component]
pub fn Pager(
    page: RwSignal<usize>,
    #[prop(into)] total: Signal<usize>,
    size: usize,
) -> impl IntoView {
    let pages = move || total.get().div_ceil(size).max(1);
    // Written here: a `>` ends the tag in a view.
    let last = move || page.get() >= pages();
    move || {
        (total.get() > size).then(|| {
            view! {
                <div class="row end" style="margin-top:14px">
                    <span class="muted">{move || format!("Page {} of {}", page.get(), pages())}</span>
                    <button class="btn outline sm" disabled=move || page.get() <= 1 on:click=move |_| page.update(|p| *p -= 1)>"Previous"</button>
                    <button class="btn outline sm" disabled=last on:click=move |_| page.update(|p| *p += 1)>"Next"</button>
                </div>
            }
        })
    }
}

pub fn status_chip(status: &str) -> impl IntoView + use<> {
    let class = match status {
        "FINISHED" | "SUCCEEDED" | "COMPLETED" | "AUTHORIZED" | "UPSERTED" | "success" => "chip ok",
        "ERROR" | "FAILED" | "TIMEOUT" => "chip bad",
        "STOPPED" | "WAITING_INPUT" | "TERMINATED" | "CANCELLED" | "SKIPPED" | "PENDING"
        | "STALE" => "chip warn",
        _ => "chip run",
    };
    view! { <span class=class>{status.to_string()}</span> }
}

pub fn s(v: &Value, k: &str) -> String {
    v[k].as_str().unwrap_or("").to_string()
}

/// Object stored as JSON text or as an object.
pub fn parsed(v: &Value) -> Value {
    match v {
        Value::String(t) => serde_json::from_str(t).unwrap_or(Value::Null),
        v => v.clone(),
    }
}

// ------------------------------------------------------------------ Markdown

pub fn safe_url(u: &str) -> bool {
    let l = u.trim().to_lowercase();
    [
        "http://",
        "https://",
        "mailto:",
        "/",
        "#",
        "data:image/png",
        "data:image/jpeg",
        "data:image/gif",
        "data:image/webp",
    ]
    .iter()
    .any(|p| l.starts_with(p))
        || !l.contains(':')
}

/// HTML of a Markdown text. Raw HTML is shown as text, and links only use known protocols.
pub fn markdown(text: &str) -> String {
    render(text, false)
}

/// `raw`: the HTML of the text stays as it is, to be cleaned before it is shown.
fn render(text: &str, raw: bool) -> String {
    let parser = Parser::new_ext(
        text,
        Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS,
    );
    let clean = |u: CowStr<'static>| if safe_url(&u) { u } else { CowStr::from("#") };
    let events = parser.map(|e| match e.into_static() {
        e @ (Event::Html(_)
        | Event::InlineHtml(_)
        | Event::Start(Tag::HtmlBlock)
        | Event::End(TagEnd::HtmlBlock))
            if raw =>
        {
            e
        }
        Event::Html(t) | Event::InlineHtml(t) => Event::Text(t),
        Event::Start(Tag::HtmlBlock) => Event::Start(Tag::Paragraph),
        Event::End(TagEnd::HtmlBlock) => Event::End(TagEnd::Paragraph),
        Event::Start(Tag::Link {
            link_type,
            dest_url,
            title,
            id,
        }) => Event::Start(Tag::Link {
            link_type: if link_type == LinkType::Email {
                link_type
            } else {
                LinkType::Inline
            },
            dest_url: clean(dest_url),
            title,
            id,
        }),
        Event::Start(Tag::Image {
            dest_url,
            title,
            id,
            ..
        }) => Event::Start(Tag::Image {
            link_type: LinkType::Inline,
            dest_url: clean(dest_url),
            title,
            id,
        }),
        e => e,
    });
    let mut out = String::new();
    html::push_html(&mut out, events);
    out.replace(
        "<a href=\"http",
        "<a target=\"_blank\" rel=\"noopener noreferrer\" href=\"http",
    )
}

#[component]
pub fn Markdown(
    #[prop(into)] text: Signal<String>,
    /// The HTML of the text is applied, without what could act on the page.
    #[prop(optional, into)]
    html: Signal<bool>,
) -> impl IntoView {
    let shown = move || {
        text.with(|t| {
            if html.get() {
                crate::html::clean(&render(t, true))
            } else {
                markdown(t)
            }
        })
    };
    view! { <div class="md" inner_html=shown></div> }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markdown_never_runs_code() {
        let h = markdown(
            "<script>alert(1)</script>\n\nx <img src=x onerror=alert(1)> [a](javascript:alert(1)) ![b](JaVaScript:x) [c](https://a.b)",
        );
        assert!(
            !h.contains("<script")
                && !h.contains("<img src=x")
                && !h.to_lowercase().contains("javascript:"),
            "{h}"
        );
        assert!(h.contains("href=\"https://a.b\"") && h.contains("noopener"));
        assert!(markdown("| a |\n|---|\n| b |").contains("<table>"));
    }
}
