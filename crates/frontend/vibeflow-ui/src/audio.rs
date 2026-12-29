//! Recording of a spoken question with the browser microphone (`MediaRecorder`), shared by the chat of the
//! canvas, which sends the recording with the question, and the ChatBot, which puts its text in the field.

use crate::ui::{icon, toasts};
use js_sys::Array;
use leptos::prelude::*;
use std::cell::RefCell;
use std::rc::Rc;
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::Closure;
use wasm_bindgen_futures::JsFuture;
use web_sys::{Blob, BlobEvent, BlobPropertyBag, MediaRecorder, MediaRecorderOptions, MediaStream};

/// Longest recording (`29_CHATBOT.md` §7.9).
const MAX_SECONDS: u32 = 300;

/// Recorded types, in the order of preference; the server transcribes webm, ogg and mp4.
const TYPES: [&str; 5] = [
    "audio/webm;codecs=opus",
    "audio/webm",
    "audio/ogg;codecs=opus",
    "audio/ogg",
    "audio/mp4",
];

struct Recording {
    recorder: MediaRecorder,
    stream: MediaStream,
    chunks: Rc<RefCell<Vec<Blob>>>,
    mime: String,
    _on_data: Closure<dyn FnMut(BlobEvent)>,
}

impl Recording {
    fn release(&self) {
        let tracks = self.stream.get_tracks();
        for t in tracks.iter() {
            if let Ok(t) = t.dyn_into::<web_sys::MediaStreamTrack>() {
                t.stop();
            }
        }
    }
}

/// Message for a microphone that cannot be used.
fn refusal(e: &wasm_bindgen::JsValue) -> String {
    let name = js_sys::Reflect::get(e, &"name".into())
        .ok()
        .and_then(|n| n.as_string())
        .unwrap_or_default();
    match name.as_str() {
        "NotAllowedError" | "SecurityError" => {
            "Microphone permission denied. Allow it in your browser settings.".into()
        }
        "NotFoundError" | "OverconstrainedError" => "No microphone found".into(),
        _ => "Microphone unavailable".into(),
    }
}

async fn start() -> Result<Recording, String> {
    let devices = crate::dom::window()
        .navigator()
        .media_devices()
        .map_err(|_| {
            "Microphone unavailable: the page must be opened over HTTPS or on localhost".to_string()
        })?;
    let constraints = web_sys::MediaStreamConstraints::new();
    constraints.set_audio(&true.into());
    let asked = devices
        .get_user_media_with_constraints(&constraints)
        .map_err(|e| refusal(&e))?;
    let stream: MediaStream = JsFuture::from(asked)
        .await
        .map_err(|e| refusal(&e))?
        .unchecked_into();
    let mime = TYPES
        .iter()
        .find(|t| MediaRecorder::is_type_supported(t))
        .map(|t| t.to_string())
        .unwrap_or_default();
    let options = MediaRecorderOptions::new();
    if !mime.is_empty() {
        options.set_mime_type(&mime);
    }
    let recorder =
        match MediaRecorder::new_with_media_stream_and_media_recorder_options(&stream, &options) {
            Ok(r) => r,
            Err(_) => {
                for t in stream.get_tracks().iter() {
                    if let Ok(t) = t.dyn_into::<web_sys::MediaStreamTrack>() {
                        t.stop();
                    }
                }
                return Err("This browser cannot record audio".into());
            }
        };
    let chunks = Rc::new(RefCell::new(vec![]));
    let keep = chunks.clone();
    let on_data = Closure::<dyn FnMut(BlobEvent)>::new(move |e: BlobEvent| {
        if let Some(b) = e.data().filter(|b| b.size() > 0.0) {
            keep.borrow_mut().push(b);
        }
    });
    recorder.set_ondataavailable(Some(on_data.as_ref().unchecked_ref()));
    recorder
        .start()
        .map_err(|_| "Recording could not start".to_string())?;
    let mime = if mime.is_empty() {
        recorder.mime_type()
    } else {
        mime
    };
    Ok(Recording {
        recorder,
        stream,
        chunks,
        mime,
        _on_data: on_data,
    })
}

/// Ends the recording and returns its sound.
async fn finish(r: Recording) -> Option<(Blob, String)> {
    let stopped = js_sys::Promise::new(&mut |ok, _| r.recorder.set_onstop(Some(&ok)));
    if r.recorder.stop().is_ok() {
        let _ = JsFuture::from(stopped).await;
    }
    r.release();
    let parts = Array::new();
    for c in r.chunks.borrow().iter() {
        parts.push(c);
    }
    let mime = r.mime.clone();
    let bag = BlobPropertyBag::new();
    bag.set_type(&mime);
    let blob = Blob::new_with_blob_sequence_and_options(&parts, &bag).ok()?;
    (blob.size() > 0.0).then_some((blob, mime))
}

/// File name of a recording made at `stamp` (milliseconds), with the extension of its type.
pub fn file_name(mime: &str, stamp: u64) -> String {
    let ext = match mime.split(';').next().unwrap_or("") {
        "audio/mp4" | "audio/x-m4a" => "m4a",
        "audio/ogg" | "audio/oga" => "ogg",
        "audio/wav" | "audio/x-wav" => "wav",
        _ => "webm",
    };
    format!("audio_{stamp}.{ext}")
}

/// Microphone button: a first click records, the second ends the recording and gives it to `on_done`.
#[component]
pub fn Recorder(
    /// Why the button cannot be used; `None` when it can.
    #[prop(into)]
    unavailable: Signal<Option<String>>,
    #[prop(into)] busy: Signal<bool>,
    #[prop(into)] on_done: Callback<(Blob, String)>,
) -> impl IntoView {
    let t = toasts();
    let current = StoredValue::new_local(None::<Recording>);
    let (on, seconds) = (RwSignal::new(false), RwSignal::new(0u32));
    // Each recording has its number: the clock of an old one stops by itself.
    let round = StoredValue::new(0u32);
    let stop = move || {
        let Some(r) = current.try_update_value(Option::take).flatten() else {
            return;
        };
        on.set(false);
        api_spawn(async move {
            match finish(r).await {
                Some(done) => on_done.run(done),
                None => t.warn("Nothing was recorded"),
            }
        });
    };
    let cancel = move || {
        if let Some(r) = current.try_update_value(Option::take).flatten() {
            let _ = r.recorder.stop();
            r.release();
        }
        on.set(false);
    };
    let begin = move |_| {
        api_spawn(async move {
            match start().await {
                Ok(r) => {
                    if current.is_disposed() {
                        r.release();
                        return;
                    }
                    current.set_value(Some(r));
                    seconds.set(0);
                    on.set(true);
                    round.update_value(|n| *n += 1);
                    let mine = round.get_value();
                    loop {
                        crate::dom::sleep(1000).await;
                        if round.try_get_value() != Some(mine) || !on.get_untracked() {
                            break;
                        }
                        seconds.update(|s| *s += 1);
                        if seconds.get_untracked() >= MAX_SECONDS {
                            t.warn("Recordings last 5 minutes at most");
                            stop();
                            break;
                        }
                    }
                }
                Err(e) => t.error(e),
            }
        });
    };
    on_cleanup(cancel);
    move || {
        if on.get() {
            let clock = move || {
                let s = seconds.get();
                format!("{:02}:{:02}", s / 60, s % 60)
            };
            view! {
                <span class="rec" role="status" aria-label="Recording"><span class="dot"></span>{clock}</span>
                <button class="ib tone" title="Cancel recording" aria-label="Cancel recording" on:click=move |_| cancel()>{icon("x")}</button>
                <button class="ib tone" style="color:var(--error)" title="Stop recording" aria-label="Stop recording" on:click=move |_| stop()>{icon("stop")}</button>
            }
            .into_any()
        } else {
            let title = move || {
                unavailable
                    .get()
                    .unwrap_or_else(|| "Record a question".into())
            };
            view! {
                <button class="ib tone" aria-label="Recorder" title=title disabled=move || busy.get() || unavailable.with(Option::is_some) on:click=begin>{icon("mic")}</button>
            }
            .into_any()
        }
    }
}

fn api_spawn(f: impl Future<Output = ()> + 'static) {
    crate::api::spawn(f);
}

#[cfg(test)]
mod tests {
    #[test]
    fn names_follow_the_type() {
        for (mime, ext) in [
            ("audio/webm;codecs=opus", ".webm"),
            ("audio/ogg", ".ogg"),
            ("audio/mp4", ".m4a"),
        ] {
            assert_eq!(super::file_name(mime, 7), format!("audio_7{ext}"), "{mime}");
        }
    }
}
