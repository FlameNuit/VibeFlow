//! Program of the chat widget, loaded by `public/web.js`.

use vibeflow_ui::widget;
use wasm_bindgen::prelude::*;

/// Widget shown in a page; `free()` removes it.
#[wasm_bindgen]
pub struct Widget(#[allow(dead_code)] widget::Mounted);

#[wasm_bindgen]
pub fn mount(root: &web_sys::ShadowRoot, props: &JsValue, full: bool) -> Result<Widget, JsValue> {
    widget::mount(root, props, full).map(Widget)
}

fn main() {
    console_error_panic_hook::set_once();
}
