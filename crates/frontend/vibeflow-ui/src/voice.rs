//! Text to Speech in the chats: an answer is read aloud from the MP3 the server streams in
//! `tts_start`, `tts_data`…, `tts_end` (or `tts_abort`, `tts_error`). The audio plays as it arrives
//! when the browser can (Media Source), otherwise once all of it has arrived.

use crate::api::{self, Abort, Body};
use crate::ui::{Toasts, icon, toasts};
use leptos::prelude::*;
use serde_json::{Value, json};
use std::rc::Rc;

/// Bytes of a base64 text (`tts_data.audioChunk`); `None` when it is not base64.
pub fn unbase64(text: &str) -> Option<Vec<u8>> {
    let value = |c: u8| match c {
        b'A'..=b'Z' => Some(c - b'A'),
        b'a'..=b'z' => Some(c - b'a' + 26),
        b'0'..=b'9' => Some(c - b'0' + 52),
        b'+' | b'-' => Some(62),
        b'/' | b'_' => Some(63),
        _ => None,
    };
    let digits: Vec<u8> = text
        .bytes()
        .filter(|c| !c.is_ascii_whitespace() && *c != b'=')
        .map(value)
        .collect::<Option<_>>()?;
    if digits.len() % 4 == 1 {
        return None;
    }
    let mut out = Vec::with_capacity(digits.len() * 3 / 4);
    for group in digits.chunks(4) {
        let n = group
            .iter()
            .enumerate()
            .fold(0u32, |n, (i, d)| n | (u32::from(*d) << (18 - 6 * i)));
        out.extend_from_slice(&n.to_be_bytes()[1..group.len()]);
    }
    Some(out)
}

#[cfg(target_arch = "wasm32")]
mod player {
    use super::*;
    use js_sys::{Array, Uint8Array};
    use std::cell::{Cell, RefCell};
    use std::collections::VecDeque;
    use wasm_bindgen::JsCast;
    use wasm_bindgen::closure::Closure;
    use web_sys::{
        Blob, BlobPropertyBag, HtmlAudioElement, MediaSource, MediaSourceReadyState, SourceBuffer,
        Url,
    };

    const MIME: &str = "audio/mpeg";

    /// One reading: an audio element fed with the pieces received.
    pub struct Speaker {
        audio: HtmlAudioElement,
        url: RefCell<Option<String>>,
        source: Option<MediaSource>,
        buffer: RefCell<Option<SourceBuffer>>,
        queue: RefCell<VecDeque<Vec<u8>>>,
        /// Everything received, when the browser cannot play a stream.
        all: RefCell<Vec<u8>>,
        ended: Cell<bool>,
        on_end: Rc<dyn Fn(Option<String>)>,
        keep: RefCell<Vec<Closure<dyn FnMut()>>>,
    }

    impl Speaker {
        /// `on_end(None)` when the audio has been played, `on_end(Some(reason))` when it cannot be.
        pub fn new(on_end: Rc<dyn Fn(Option<String>)>) -> Option<Rc<Self>> {
            let audio = HtmlAudioElement::new().ok()?;
            let source = MediaSource::is_type_supported(MIME)
                .then(|| MediaSource::new().ok())
                .flatten();
            let me = Rc::new(Self {
                audio,
                url: RefCell::default(),
                source,
                buffer: RefCell::default(),
                queue: RefCell::default(),
                all: RefCell::default(),
                ended: Cell::new(false),
                on_end,
                keep: RefCell::default(),
            });
            let end = me.on_end.clone();
            me.listen(|f| me.audio.set_onended(f), move || end(None));
            if let Some(ms) = &me.source {
                let url = Url::create_object_url_with_source(ms).ok()?;
                me.audio.set_src(&url);
                *me.url.borrow_mut() = Some(url);
                let weak = Rc::downgrade(&me);
                me.listen(
                    |f| ms.set_onsourceopen(f),
                    move || {
                        if let Some(me) = weak.upgrade() {
                            me.opened();
                        }
                    },
                );
                me.play();
            }
            Some(me)
        }

        fn listen(&self, set: impl FnOnce(Option<&js_sys::Function>), f: impl FnMut() + 'static) {
            let c = Closure::<dyn FnMut()>::new(f);
            set(Some(c.as_ref().unchecked_ref()));
            self.keep.borrow_mut().push(c);
        }

        fn opened(self: &Rc<Self>) {
            let Some(ms) = &self.source else { return };
            let Ok(sb) = ms.add_source_buffer(MIME) else {
                return (self.on_end)(Some("the browser cannot play this audio".into()));
            };
            let weak = Rc::downgrade(self);
            self.listen(
                |f| sb.set_onupdateend(f),
                move || {
                    if let Some(me) = weak.upgrade() {
                        me.pump();
                    }
                },
            );
            *self.buffer.borrow_mut() = Some(sb);
            self.pump();
        }

        /// Gives the next piece to the source, or closes it once everything has been given.
        fn pump(&self) {
            let (Some(ms), Some(sb)) = (&self.source, self.buffer.borrow().clone()) else {
                return;
            };
            if sb.updating() {
                return;
            }
            let next = self.queue.borrow_mut().pop_front();
            match next {
                Some(piece) => {
                    let _ = sb.append_buffer_with_array_buffer_view(&Uint8Array::from(&piece[..]));
                }
                None if self.ended.get() && ms.ready_state() == MediaSourceReadyState::Open => {
                    let _ = ms.end_of_stream();
                }
                None => {}
            }
        }

        fn play(&self) {
            let Ok(p) = self.audio.play() else { return };
            let end = self.on_end.clone();
            api::spawn(async move {
                if let Err(e) = wasm_bindgen_futures::JsFuture::from(p).await {
                    let why = js_sys::Reflect::get(&e, &"message".into())
                        .ok()
                        .and_then(|m| m.as_string())
                        .unwrap_or_else(|| "the browser refused to play the audio".into());
                    end(Some(why));
                }
            });
        }

        pub fn push(&self, piece: Vec<u8>) {
            if self.source.is_some() {
                self.queue.borrow_mut().push_back(piece);
                self.pump();
            } else {
                self.all.borrow_mut().extend(piece);
            }
        }

        /// All the audio has arrived.
        pub fn finish(&self) {
            self.ended.set(true);
            if self.source.is_some() {
                return self.pump();
            }
            let bytes = std::mem::take(&mut *self.all.borrow_mut());
            let options = BlobPropertyBag::new();
            options.set_type(MIME);
            let blob = Blob::new_with_u8_array_sequence_and_options(
                &Array::of1(&Uint8Array::from(&bytes[..])),
                &options,
            );
            if let Some(url) = blob
                .ok()
                .and_then(|b| Url::create_object_url_with_blob(&b).ok())
            {
                self.audio.set_src(&url);
                *self.url.borrow_mut() = Some(url);
                self.play();
            }
        }

        pub fn stop(&self) {
            self.audio.set_onended(None);
            if let Some(ms) = &self.source {
                ms.set_onsourceopen(None);
            }
            if let Some(sb) = self.buffer.borrow().as_ref() {
                sb.set_onupdateend(None);
            }
            let _ = self.audio.pause();
            if let Some(url) = self.url.borrow_mut().take() {
                let _ = Url::revoke_object_url(&url);
            }
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
mod player {
    use super::*;

    /// Outside the browser nothing is played (unit tests).
    pub struct Speaker;

    impl Speaker {
        pub fn new(_: Rc<dyn Fn(Option<String>)>) -> Option<Rc<Self>> {
            None
        }
        pub fn push(&self, _: Vec<u8>) {}
        pub fn finish(&self) {}
        pub fn stop(&self) {}
    }
}

use player::Speaker;

/// Readings of one chat: one at a time, stopped when the chat goes away.
#[derive(Clone, Copy)]
pub struct Voice {
    /// Message read, and whether its audio is still awaited.
    pub now: RwSignal<Option<(String, bool)>>,
    speaker: StoredValue<Option<Rc<Speaker>>, LocalStorage>,
    fetch: StoredValue<Option<Abort>, LocalStorage>,
    t: Toasts,
}

impl Voice {
    pub fn new() -> Self {
        let v = Self {
            now: RwSignal::new(None),
            speaker: StoredValue::new_local(None),
            fetch: StoredValue::new_local(None),
            t: toasts(),
        };
        on_cleanup(move || v.stop());
        v
    }

    fn reading(self, id: &str) -> bool {
        self.now
            .try_with_untracked(|n| n.as_ref().is_some_and(|(i, _)| i == id))
            .unwrap_or(false)
    }

    /// Stops what is read, without telling the server.
    pub fn stop(self) {
        if let Some(Some(a)) = self.fetch.try_get_value() {
            a.0.abort();
        }
        self.fetch.try_set_value(None);
        if let Some(Some(s)) = self.speaker.try_get_value() {
            s.stop();
        }
        self.speaker.try_set_value(None);
        self.now.try_set(None);
    }

    fn fail(self, why: &str) {
        self.stop();
        self.t.error(format!("TTS failed: {why}"));
    }

    /// Event of a stream; `false` when it is not about the audio.
    pub fn on_event(self, event: &str, data: &Value) -> bool {
        let id = data["chatMessageId"].as_str().unwrap_or("").to_string();
        match event {
            "tts_start" => {
                if let Some(Some(s)) = self.speaker.try_get_value() {
                    s.stop();
                }
                let me = self;
                let at = id.clone();
                let end: Rc<dyn Fn(Option<String>)> = Rc::new(move |why: Option<String>| {
                    if !me.reading(&at) {
                        return;
                    }
                    match why {
                        Some(w) => me.fail(&w),
                        None => {
                            me.speaker.try_set_value(None);
                            me.now.try_set(None);
                        }
                    }
                });
                self.speaker.try_set_value(Speaker::new(end));
                self.now.try_set(Some((id, true)));
            }
            "tts_data" => {
                let bytes = data["audioChunk"].as_str().and_then(unbase64);
                if let (Some(Some(s)), Some(b)) = (self.speaker.try_get_value(), bytes) {
                    s.push(b);
                }
                if self.reading(&id) {
                    self.now.try_set(Some((id, false)));
                }
            }
            "tts_end" => {
                if let Some(Some(s)) = self.speaker.try_get_value() {
                    s.finish();
                } else {
                    self.now.try_set(None);
                }
            }
            "tts_abort" => {
                if self.reading(&id) {
                    self.stop();
                }
            }
            "tts_error" => self.fail(data["error"].as_str().unwrap_or("unknown error")),
            _ => return false,
        }
        true
    }

    /// Button of a message: reads it, or stops it when it is being read.
    pub fn toggle(self, flow: String, chat: String, id: String, text: String) {
        if self.reading(&id) {
            self.stop();
            let body = json!({"chatflowId": flow, "chatId": chat, "chatMessageId": id});
            api::spawn(async move {
                let _ = api::post("/text-to-speech/abort", body).await;
            });
            return;
        }
        self.stop();
        self.now.set(Some((id.clone(), true)));
        let Some(a) = Abort::new() else { return };
        self.fetch.set_value(Some(a.clone()));
        let body = json!({"chatflowId": flow, "chatId": chat, "chatMessageId": id, "text": text});
        api::spawn(async move {
            let r = api::stream(
                "POST",
                "/text-to-speech/generate",
                Body::Json(body.to_string()),
                &a.0,
                |event, data| {
                    self.on_event(event, data);
                },
            )
            .await;
            match r {
                Err(e) if e.status != 499 => self.fail(&e.message),
                _ => {
                    self.fetch.try_set_value(None);
                }
            }
        });
    }
}

/// Speaker of a message: « Read aloud », a wheel while the audio is awaited, « Stop reading ».
pub fn speak_button(voice: Voice, id: String, on_click: impl Fn() + 'static) -> impl IntoView {
    let b = id.clone();
    let playing = Memo::new(move |_| {
        voice
            .now
            .with(|n| n.as_ref().is_some_and(|(i, _)| *i == id))
    });
    let waiting = Memo::new(move |_| {
        voice
            .now
            .with(|n| n.as_ref().is_some_and(|(i, w)| *i == b && *w))
    });
    let label = move || {
        if playing.get() {
            "Stop reading"
        } else {
            "Read aloud"
        }
    };
    view! {
        <button type="button" class="ib sm" class:on=playing title=label aria-label=label on:click=move |_| on_click()>
            {move || if waiting.get() { view! { <span class="spin sm" aria-hidden="true"></span> }.into_any() } else if playing.get() { icon("stop").into_any() } else { icon("volume").into_any() }}
        </button>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_pieces_are_decoded() {
        assert_eq!(unbase64("SUQz").unwrap(), b"ID3");
        assert_eq!(unbase64("SUQzBA==").unwrap(), b"ID3\x04");
        assert_eq!(unbase64("SUQzBAA=").unwrap(), b"ID3\x04\x00");
        assert_eq!(unbase64("").unwrap(), b"");
        assert!(unbase64("S").is_none());
        assert!(unbase64("SU*z").is_none());
    }
}
