//! Chat widget shown in the pages of other sites: a bubble with its window, or a chat that fills an element.
//! `public/web.js` gives it a shadow tree, where neither side changes the style of the other.

use crate::chat::{FlowChat, Setup};
use crate::look::{address, colour, isolated, pixels, text};
use crate::ui::{Confirm, ConfirmHost, ToastHost, Toasts, icon};
use crate::{api, dom, html};
use js_sys::{JSON, Reflect};
use leptos::prelude::*;
use serde_json::Value;
use std::any::Any;
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{HtmlElement, PointerEvent, ShadowRoot};

/// A widget in a page; dropping it removes its view and stops what it listens to.
pub struct Mounted(#[allow(dead_code)] Box<dyn Any>);

/// `props`: `{chatflowid, apiHost, chatflowConfig, observersConfig, theme}`.
pub fn mount(root: &ShadowRoot, props: &JsValue, full: bool) -> Result<Mounted, JsValue> {
    // The functions of the page are not part of the text.
    let read = JSON::stringify(props)?;
    let v: Value = serde_json::from_str(&String::from(read)).unwrap_or_default();
    let id = text(&v["chatflowid"]).ok_or("chatflowid is missing")?;
    let host = text(&v["apiHost"]).ok_or("apiHost is missing")?;
    api::embed(&host);
    let theme = v["theme"].clone();
    let setup = Setup {
        look: theme["chatWindow"].clone(),
        config: v["chatflowConfig"].clone(),
        observers: Reflect::get(props, &"observersConfig".into()).unwrap_or_default(),
        embedded: true,
        ..Default::default()
    };
    let page = dom::document();
    let style = page.create_element("style")?;
    let own = theme["customCSS"].as_str().unwrap_or("");
    style.set_text_content(Some(&format!(
        "{}{}\n{own}",
        isolated(include_str!("../style.css")),
        include_str!("../widget.css")
    )));
    let place: HtmlElement = page.create_element("div")?.unchecked_into();
    root.append_child(&style)?;
    root.append_child(&place)?;
    let handle = mount_to(place, move || {
        Toasts::provide();
        Confirm::provide();
        // Dark, as the application; the chat turns light when its background is.
        let inside = if full {
            view! { <Full id=id setup=setup theme=theme/> }.into_any()
        } else {
            view! { <Bubble id=id setup=setup theme=theme/> }.into_any()
        };
        // The shortcuts of the page do not react to what is typed here.
        view! {
            <div class="vf" class:full=full data-theme="dark" on:keydown=|e| e.stop_propagation() on:keyup=|e| e.stop_propagation() on:keypress=|e| e.stop_propagation()>
                {inside}<ConfirmHost/><ToastHost/>
            </div>
        }
    });
    Ok(Mounted(Box::new(handle)))
}

/// Conditions accepted once by browser before the first question.
#[component]
fn Disclaimer(id: String, theme: Value, open: RwSignal<bool>) -> impl IntoView {
    let key = format!("{id}_DISCLAIMER");
    let d = theme["disclaimer"].clone();
    let needed = d.is_object() && dom::store_get(&key).is_none();
    open.set(!needed);
    let accept = move |_| {
        dom::store_set(&key, "accepted");
        open.set(true);
    };
    let accept = StoredValue::new(accept);
    let paint = move |pairs: &[(&str, &str)]| {
        let l = pairs
            .iter()
            .filter_map(|(css, k)| Some(format!("{css}:{};", colour(&d[*k])?)));
        l.collect::<String>()
    };
    let box_style = paint(&[("background", "backgroundColor"), ("color", "textColor")]);
    let button = paint(&[("background", "buttonColor"), ("color", "buttonTextColor")]);
    let veil = paint(&[("background", "blurredBackgroundColor")]);
    let words = |k: &str, or: &str| text(&theme["disclaimer"][k]).unwrap_or_else(|| or.into());
    let words = StoredValue::new((
        words("title", "Disclaimer"),
        html::clean(&words(
            "message",
            "By using this chatbot, you agree to the terms of this site.",
        )),
        words("buttonText", "Start Chatting"),
    ));
    let styles = StoredValue::new((veil, box_style, button));
    move || {
        (!open.get()).then(|| {
            let ((title, message, label), (veil, inside, button)) = (words.get_value(), styles.get_value());
            let name = title.clone();
            view! {
                <div class="terms" style=veil><div role="dialog" aria-label=name style=inside>
                    <b>{title}</b><div class="md" inner_html=message></div>
                    <button class="btn primary" style=button on:click=move |e| accept.with_value(|a| a(e))>{label}</button>
                </div></div>
            }
        })
    }
}

/// Size of a window, when the page gives one.
fn size(theme: &Value) -> (Option<f64>, Option<f64>) {
    let w = &theme["chatWindow"];
    (pixels(&w["width"]), pixels(&w["height"]))
}

#[component]
fn Full(id: String, setup: Setup, theme: Value) -> impl IntoView {
    let (width, height) = size(&theme);
    let open = RwSignal::new(true);
    let setup = Setup {
        shown: open.into(),
        ..setup
    };
    let px = |v: Option<f64>| v.map(|v| format!("{v}px"));
    view! {
        <div class="win" style:width=px(width).unwrap_or_else(|| "100%".into()) style:height=px(height).unwrap_or_else(|| "100%".into())>
            <FlowChat flow_id=id.clone() public=true setup=setup/>
            <Disclaimer id=id theme=theme open=open/>
        </div>
    }
}

/// Side of the round button, in pixels.
fn button_size(v: &Value) -> f64 {
    match v.as_str() {
        Some("small") => 40.0,
        Some("large") => 64.0,
        _ => pixels(v).unwrap_or(48.0).clamp(24.0, 160.0),
    }
}

#[component]
fn Bubble(id: String, setup: Setup, theme: Value) -> impl IntoView {
    let b = theme["button"].clone();
    let side = button_size(&b["size"]);
    let offset = |k: &str| b[k].as_f64().unwrap_or(20.0).max(0.0);
    let place = RwSignal::new((offset("right"), offset("bottom")));
    let open = RwSignal::new(false);
    // The chat starts at the first opening, then stays: closing the window loses nothing.
    let started = RwSignal::new(false);
    let accepted = RwSignal::new(true);
    let show = move |v: bool| {
        if v {
            started.set(true);
        }
        open.set(v);
    };

    let auto = &b["autoWindowOpen"];
    if auto["autoOpen"] == true && (!dom::is_narrow() || auto["autoOpenOnMobile"] == true) {
        let wait = auto["openDelay"].as_f64().unwrap_or(0.0).clamp(0.0, 3600.0) * 1000.0;
        dom::timeout(wait as i32, move || {
            if started.try_get_untracked() == Some(false) {
                show(true);
            }
        });
    }

    // Start of a drag: pointer, then the place of the button. A small move is still a click.
    let movable = b["dragAndDrop"] == true;
    let from = StoredValue::new(None::<(f64, f64, f64, f64)>);
    let moved = StoredValue::new(false);
    let down = move |e: PointerEvent| {
        moved.set_value(false);
        if movable {
            let (r, b) = place.get_untracked();
            from.set_value(Some((e.client_x().into(), e.client_y().into(), r, b)));
            if let Some(t) = e.current_target() {
                let _ = t
                    .unchecked_into::<web_sys::Element>()
                    .set_pointer_capture(e.pointer_id());
            }
        }
    };
    let drag = move |e: PointerEvent| {
        let Some((x, y, r, b)) = from.get_value() else {
            return;
        };
        let (dx, dy) = (f64::from(e.client_x()) - x, f64::from(e.client_y()) - y);
        if moved.get_value() || dx.hypot(dy) > 5.0 {
            moved.set_value(true);
            let limit =
                |v: Result<JsValue, JsValue>| v.ok().and_then(|v| v.as_f64()).unwrap_or(0.0);
            let (w, h) = (
                limit(dom::window().inner_width()),
                limit(dom::window().inner_height()),
            );
            place.set((
                (r - dx).clamp(0.0, (w - side).max(0.0)),
                (b - dy).clamp(0.0, (h - side).max(0.0)),
            ));
        }
    };
    let press = move |_| {
        if !moved.get_value() {
            show(!open.get_untracked());
        }
    };

    let (width, height) = size(&theme);
    let (width, height) = (width.unwrap_or(400.0), height.unwrap_or(700.0));
    let geometry = move || {
        let (r, b) = place.get();
        format!("--right:{r}px;--bottom:{b}px;--side:{side}px;--w:{width}px;--h:{height}px")
    };
    // The window goes where there is more room.
    let below = move || {
        let h = dom::window().inner_height().ok().and_then(|h| h.as_f64());
        place.get().1 > (h.unwrap_or(0.0) - side) / 2.0
    };
    let paint = |css: &str, v: &Value| colour(v).map(|c| format!("{css}:{c};")).unwrap_or_default();
    let button = paint("background", &b["backgroundColor"]) + &paint("color", &b["iconColor"]);
    let picture = address(&b["customIconSrc"]);
    let t = theme["tooltip"].clone();
    let hint = (t["showTooltip"] == true).then(|| {
        let font = pixels(&t["tooltipFontSize"])
            .map(|n| format!("font-size:{n}px;"))
            .unwrap_or_default();
        let style = paint("background", &t["tooltipBackgroundColor"])
            + &paint("color", &t["tooltipTextColor"])
            + &font;
        (
            text(&t["tooltipMessage"]).unwrap_or_else(|| "Hi There 👋!".into()),
            style,
        )
    });
    let hint = StoredValue::new(hint);
    let setup = Setup {
        shown: Signal::derive(move || open.get() && accepted.get()),
        on_close: Some(Callback::new(move |()| show(false))),
        ..setup
    };
    let inside = StoredValue::new_local((id, setup, theme));
    view! {
        <div class="bubble" class:below=below style=geometry>
            <div class="win" hidden=move || !open.get() role="dialog" aria-label="Chat" on:keydown=move |e| if e.key() == "Escape" { show(false) }>
                {move || started.get().then(|| {
                    let (id, setup, theme) = inside.get_value();
                    view! { <FlowChat flow_id=id.clone() public=true setup=setup/><Disclaimer id=id theme=theme open=accepted/> }
                })}
            </div>
            {move || hint.get_value().filter(|_| !started.get()).map(|(t, s)| view! { <div class="hint" role="tooltip" style=s>{t}</div> })}
            <button class="round" class:open=move || open.get() style=button aria-label=move || if open.get() { "Close chat" } else { "Open chat" } aria-expanded=move || open.get().to_string()
                on:pointerdown=down on:pointermove=drag on:pointerup=move |_| from.set_value(None) on:pointercancel=move |_| from.set_value(None) on:click=press>
                {move || match (open.get(), picture.clone()) {
                    (true, _) => icon("down").into_any(),
                    (_, Some(src)) => view! { <img src=src alt="" draggable="false"/> }.into_any(),
                    _ => icon("chat").into_any(),
                }}
            </button>
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_button_has_a_reasonable_size() {
        for (v, n) in [
            (json!("small"), 40.0),
            (json!("medium"), 48.0),
            (json!(null), 48.0),
            (json!(56), 56.0),
            (json!(9000), 48.0),
            (json!(1), 24.0),
        ] {
            assert_eq!(button_size(&v), n, "{v}");
        }
    }
}
