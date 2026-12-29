//! Small browser helpers.

use js_sys::{Array, Uint8Array};
use serde_json::Value;
use wasm_bindgen::closure::Closure;
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;
use web_sys::{
    Blob, BlobPropertyBag, Event, File, HtmlAnchorElement, HtmlElement, HtmlInputElement, Url,
};

pub fn window() -> web_sys::Window {
    web_sys::window().expect("the interface runs in a browser")
}

pub fn document() -> web_sys::Document {
    window().document().expect("the interface runs in a page")
}

/// Phone, or a very small window.
pub fn is_narrow() -> bool {
    let w = window().inner_width().ok().and_then(|w| w.as_f64());
    w.is_some_and(|w| w <= 640.0)
}

pub fn store_get(key: &str) -> Option<String> {
    window()
        .local_storage()
        .ok()
        .flatten()?
        .get_item(key)
        .ok()
        .flatten()
}

pub fn store_set(key: &str, value: &str) {
    if let Ok(Some(s)) = window().local_storage() {
        let _ = if value.is_empty() {
            s.remove_item(key)
        } else {
            s.set_item(key, value)
        };
    }
}

pub fn origin() -> String {
    window().location().origin().unwrap_or_default()
}

pub fn copy(text: &str) {
    let _ = window().navigator().clipboard().write_text(text);
}

/// Saves bytes as a file.
pub fn download(name: &str, mime: &str, data: &[u8]) {
    let parts = Array::of1(&Uint8Array::from(data));
    let options = BlobPropertyBag::new();
    options.set_type(mime);
    let Ok(blob) = Blob::new_with_u8_array_sequence_and_options(&parts, &options) else {
        return;
    };
    let Ok(url) = Url::create_object_url_with_blob(&blob) else {
        return;
    };
    if let Ok(a) = document().create_element("a") {
        let a: HtmlAnchorElement = a.unchecked_into();
        a.set_href(&url);
        a.set_download(name);
        a.click();
    }
    timeout(2000, move || {
        let _ = Url::revoke_object_url(&url);
    });
}

/// Address of bytes held by the page; free it with `revoke_url`.
pub fn blob_url(data: &[u8], mime: &str) -> Option<String> {
    let options = BlobPropertyBag::new();
    options.set_type(mime);
    let blob = Blob::new_with_u8_array_sequence_and_options(
        &Array::of1(&Uint8Array::from(data)),
        &options,
    )
    .ok()?;
    Url::create_object_url_with_blob(&blob).ok()
}

pub fn revoke_url(url: &str) {
    let _ = Url::revoke_object_url(url);
}

pub fn download_json(name: &str, v: &Value) {
    download(
        name,
        "application/json",
        serde_json::to_string_pretty(v)
            .unwrap_or_default()
            .as_bytes(),
    );
}

/// Runs `f` once after `ms` milliseconds.
pub fn timeout(ms: i32, f: impl FnOnce() + 'static) {
    let _ = window().set_timeout_with_callback_and_timeout_and_arguments_0(
        Closure::once_into_js(f).unchecked_ref(),
        ms,
    );
}

pub async fn sleep(ms: i32) {
    let p = js_sys::Promise::new(&mut |ok, _| {
        let _ = window().set_timeout_with_callback_and_timeout_and_arguments_0(&ok, ms);
    });
    let _ = JsFuture::from(p).await;
}

/// Files chosen in an `<input type="file">`; the field is then emptied.
pub fn chosen_files(e: &Event) -> Vec<File> {
    let Some(i) = e
        .target()
        .and_then(|t| t.dyn_into::<HtmlInputElement>().ok())
    else {
        return vec![];
    };
    let files = i
        .files()
        .map(|l| (0..l.length()).filter_map(|n| l.get(n)).collect())
        .unwrap_or_default();
    i.set_value("");
    files
}

/// Files pasted or dropped on the page.
pub fn transferred_files(d: Option<web_sys::DataTransfer>) -> Vec<File> {
    d.and_then(|d| d.files())
        .map(|l| (0..l.length()).filter_map(|n| l.get(n)).collect())
        .unwrap_or_default()
}

pub async fn file_text(f: &File) -> String {
    JsFuture::from(f.text())
        .await
        .ok()
        .and_then(|t| t.as_string())
        .unwrap_or_default()
}

/// File as a `data:` address.
pub async fn file_data_url(f: &Blob) -> Option<String> {
    let reader = web_sys::FileReader::new().ok()?;
    let p = js_sys::Promise::new(&mut |ok, _| {
        reader.set_onloadend(Some(&ok));
        let _ = reader.read_as_data_url(f);
    });
    JsFuture::from(p).await.ok()?;
    reader.result().ok()?.as_string()
}

/// `true` when the event comes from a text field.
pub fn is_editable(e: &Event) -> bool {
    e.target()
        .and_then(|t| t.dyn_into::<HtmlElement>().ok())
        .is_some_and(|t| {
            matches!(t.tag_name().as_str(), "INPUT" | "TEXTAREA" | "SELECT")
                || t.is_content_editable()
        })
}

/// Listens to an event of the window until the current view is removed.
pub fn on_window(name: &'static str, f: impl FnMut(Event) + 'static) {
    let c = Closure::<dyn FnMut(Event)>::new(f);
    let _ = window().add_event_listener_with_callback(name, c.as_ref().unchecked_ref());
    let c = send_wrapper(c);
    leptos::prelude::on_cleanup(move || {
        c.with(|c| {
            let _ = window().remove_event_listener_with_callback(name, c.as_ref().unchecked_ref());
        });
    });
}

fn send_wrapper<T: 'static>(v: T) -> Local<T> {
    Local(leptos::prelude::StoredValue::new_local(v))
}

/// Value that stays in the browser thread.
pub struct Local<T: 'static>(leptos::prelude::StoredValue<T, leptos::prelude::LocalStorage>);

impl<T: 'static> Local<T> {
    fn with(&self, f: impl FnOnce(&T)) {
        use leptos::prelude::WithValue;
        self.0.try_with_value(f);
    }
}

/// Local date and time of an ISO text.
pub fn date(v: &Value) -> String {
    let Some(t) = v.as_str().filter(|t| !t.is_empty()) else {
        return String::new();
    };
    let d = js_sys::Date::new(&JsValue::from_str(t));
    if d.get_time().is_nan() {
        t.to_string()
    } else {
        format!(
            "{:04}-{:02}-{:02} {:02}:{:02}",
            d.get_full_year(),
            d.get_month() + 1,
            d.get_date(),
            d.get_hours(),
            d.get_minutes()
        )
    }
}
