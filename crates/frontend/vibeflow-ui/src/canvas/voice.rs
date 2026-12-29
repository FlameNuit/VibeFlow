//! « Text to Speech » of a saved agentflow: the provider that reads the answers aloud. The settings
//! are the `textToSpeech` JSON of the flow (`{<provider>: {status, credentialId, voice, autoPlay}}`);
//! the settings of the other provider are kept, as in the original.

use super::config::{Section, save_with};
use super::inputs::CredentialSelect;
use crate::api::{self, Abort, Body};
use crate::dom;
use crate::ui::{Field, Opt, Select, Switch, icon, parsed, s, toasts};
use crate::voice::unbase64;
use leptos::prelude::*;
use serde_json::{Value, json};

struct Provider {
    key: &'static str,
    label: &'static str,
    url: &'static str,
    credential: &'static str,
    voice: &'static str,
    model: &'static str,
}

const PROVIDERS: [Provider; 2] = [
    Provider {
        key: "openai",
        label: "OpenAI TTS",
        url: "https://platform.openai.com/docs/guides/text-to-speech",
        credential: "openAIApi",
        voice: "alloy",
        model: "gpt-4o-mini-tts",
    },
    Provider {
        key: "elevenlabs",
        label: "Eleven Labs TTS",
        url: "https://elevenlabs.io/",
        credential: "elevenLabsApi",
        voice: "21m00Tcm4TlvDq8ikWAM",
        model: "eleven_multilingual_v2",
    },
];

/// Sentence read by « Test Voice ».
pub const TEST_TEXT: &str = "Today is a wonderful day to build something with VibeFlow!";

fn provider(key: &str) -> Option<&'static Provider> {
    PROVIDERS.iter().find(|p| p.key == key)
}

fn text(v: &Value) -> String {
    v.as_str().unwrap_or("").to_string()
}

/// Settings saved for the chosen provider (`none` turns Text to Speech off), or why they cannot be.
pub fn checked(settings: &Value, chosen: &str) -> Result<Value, String> {
    let mut out = if settings.is_object() {
        settings.clone()
    } else {
        json!({})
    };
    if let Some(p) = provider(chosen)
        && text(&out[chosen]["credentialId"]).trim().is_empty()
    {
        return Err(format!(
            "Text to Speech ({}): Connect Credential is required",
            p.label
        ));
    }
    for key in PROVIDERS.iter().map(|p| p.key).chain(["none"]) {
        if key == chosen || out[key].is_object() {
            if !out[key].is_object() {
                out[key] = json!({});
            }
            out[key]["status"] = json!(key == chosen);
        }
    }
    Ok(out)
}

#[component]
pub fn TextToSpeechSection(row: RwSignal<Value>) -> impl IntoView {
    let t = toasts();
    let stored = parsed(&row.with_untracked(|r| r["textToSpeech"].clone()));
    let first = PROVIDERS
        .iter()
        .find(|p| stored[p.key]["status"] == true)
        .map_or("none", |p| p.key);
    let settings = RwSignal::new(if stored.is_object() {
        stored
    } else {
        json!({})
    });
    // Its own signal: typing in a field does not draw the fields again.
    let chosen = RwSignal::new(first.to_string());
    let options = Signal::derive(|| {
        let mut l = vec![Opt::new("none", "None")];
        l.extend(PROVIDERS.iter().map(|p| Opt::new(p.key, p.label)));
        l
    });
    let value = move |k: &'static str| {
        Signal::derive(move || settings.with(|v| text(&v[chosen.get().as_str()][k])))
    };
    let set = move |k: &'static str, val: Value| {
        // Read before `update`: no signal is read while `settings` is written.
        let key = chosen.get_untracked();
        settings.update(|v| {
            if !v.is_object() {
                *v = json!({});
            }
            if !v[&key].is_object() {
                v[&key] = json!({});
            }
            v[&key][k] = val;
        });
    };
    let credential =
        Memo::new(move |_| settings.with(|v| text(&v[chosen.get().as_str()]["credentialId"])));
    let missing = move || provider(&chosen.get()).is_some() && credential.get().is_empty();

    // Voices of the provider, read again when the credential or the address changes.
    let voices = RwSignal::new(Vec::<Value>::new());
    let loading_voices = RwSignal::new(false);
    let reload = RwSignal::new(0u32);
    Effect::new(move |_| {
        reload.track();
        let (key, cred) = (chosen.get(), credential.get());
        voices.set(vec![]);
        if provider(&key).is_none() || cred.is_empty() {
            return;
        }
        let base = settings.with_untracked(|v| text(&v[key.as_str()]["baseUrl"]));
        let mut path = format!(
            "/text-to-speech/voices?provider={}&credentialId={}",
            api::enc(&key),
            api::enc(&cred)
        );
        if !base.trim().is_empty() {
            path.push_str(&format!("&baseUrl={}", api::enc(base.trim())));
        }
        loading_voices.set(true);
        api::spawn(async move {
            let list = api::get(&path).await;
            // Only the answer to the last request counts.
            if chosen.try_get_untracked().as_deref() == Some(key.as_str())
                && credential.try_get_untracked().as_deref() == Some(cred.as_str())
            {
                if let Ok(v) = list {
                    voices.try_set(v.as_array().cloned().unwrap_or_default());
                }
                loading_voices.try_set(false);
            }
        });
    });

    // « Test Voice »: the sentence read with the settings shown, before they are saved.
    let testing = RwSignal::new(false);
    let sample = RwSignal::new(None::<String>);
    let test = move |_| {
        let key = chosen.get_untracked();
        let Some(p) = provider(&key).filter(|_| !credential.get_untracked().is_empty()) else {
            return t.warn("Please select a provider and configure credentials first");
        };
        let c = settings.with_untracked(|v| v[p.key].clone());
        let body = json!({"provider": p.key, "credentialId": c["credentialId"], "voice": c["voice"], "model": c["model"], "baseUrl": c["baseUrl"], "text": TEST_TEXT});
        let Some(a) = Abort::new() else { return };
        testing.set(true);
        api::spawn(async move {
            let mut audio = vec![];
            let mut error = None;
            let r = api::stream(
                "POST",
                "/text-to-speech/generate",
                Body::Json(body.to_string()),
                &a.0,
                |event, data| match event {
                    "tts_data" => audio.extend(
                        data["audioChunk"]
                            .as_str()
                            .and_then(unbase64)
                            .unwrap_or_default(),
                    ),
                    "tts_error" => error = Some(s(data, "error")),
                    _ => {}
                },
            )
            .await;
            testing.try_set(false);
            let error = match r {
                Err(e) => Some(e.message),
                Ok(()) if error.is_none() && audio.is_empty() => {
                    Some("No audio data received".into())
                }
                Ok(()) => error,
            };
            if let Some(e) = error {
                return t.error(format!("TTS test failed: {e}"));
            }
            if let Some(old) = sample.try_get_untracked().flatten() {
                dom::revoke_url(&old);
            }
            sample.try_set(dom::blob_url(&audio, "audio/mpeg"));
        });
    };
    on_cleanup(move || {
        if let Some(Some(u)) = sample.try_get_untracked() {
            dom::revoke_url(&u);
        }
    });

    let choose = move |key: String| {
        sample.set(None);
        chosen.set(key);
    };
    let save = move |()| {
        let out = match checked(&settings.get_untracked(), &chosen.get_untracked()) {
            Ok(v) => v,
            Err(e) => return t.error(e),
        };
        save_with(
            row,
            "Text To Speech Configuration",
            move |_| json!({"textToSpeech": out.to_string()}),
        );
    };
    let fields = move |p: &'static Provider| {
        let voice = value("voice");
        let voice_options = move || {
            let current = Some(voice.get())
                .filter(|v| !v.is_empty())
                .unwrap_or_else(|| p.voice.to_string());
            let first = if loading_voices.get() {
                "Loading voices..."
            } else {
                "Choose a voice"
            };
            let mut l = vec![view! { <option value="" disabled=true selected=voices.with(Vec::is_empty)>{first}</option> }.into_any()];
            l.extend(voices.get().into_iter().map(|v| {
                let id = s(&v, "id");
                let selected = id == current;
                view! { <option value=id.clone() selected=selected>{s(&v, "name")}</option> }
                    .into_any()
            }));
            l
        };
        view! {
            <a class="small" href=p.url target="_blank" rel="noopener noreferrer">{p.url}</a>
            <Field label="Connect Credential" required=true><CredentialSelect names=vec![p.credential.to_string()] value=value("credentialId") on_select=move |v: String| set("credentialId", json!(v))/></Field>
            <Field label="Voice" help="Voice that reads the answers.">
                <select class="input" aria-label="Voice" disabled=move || loading_voices.get() || credential.get().is_empty() on:change=move |e| set("voice", json!(event_target_value(&e)))>{voice_options}</select>
            </Field>
            <Field label="Base URL" help="Address of the service, for a gateway or a compatible server; the provider's own address when left empty.">
                <input class="input" aria-label="Base URL" placeholder=if p.key == "openai" { "https://api.openai.com/v1" } else { "https://api.elevenlabs.io" } prop:value=value("baseUrl") on:input=move |e| set("baseUrl", json!(event_target_value(&e))) on:change=move |_| reload.update(|n| *n += 1)/>
            </Field>
            <Field label="Model" help=format!("Speech model; {} when left empty.", p.model)>
                <input class="input" aria-label="Model" placeholder=p.model prop:value=value("model") on:input=move |e| set("model", json!(event_target_value(&e)))/>
            </Field>
            <Field label="Automatically play audio" help="Each answer is read aloud as soon as it is given.">
                <Switch label="Automatically play audio" checked=Signal::derive(move || settings.with(|v| v[chosen.get().as_str()]["autoPlay"] == true)) on_change=move |b: bool| set("autoPlay", json!(b))/>
            </Field>
            <div class="field">
                <span class="lbl">{icon("volume")}" Test Voice"</span>
                <span class="small muted">{format!("Test text: “{TEST_TEXT}”")}</span>
                <div class="row">
                    <button type="button" class="btn outline sm" disabled=move || testing.get() || credential.get().is_empty() on:click=test>
                        {move || if testing.get() { view! { <span class="spin sm" aria-hidden="true"></span> }.into_any() } else { icon("play").into_any() }}" Test"
                    </button>
                    {move || sample.get().map(|src| view! { <audio controls=true autoplay=true src=src aria-label="Test Voice"></audio> })}
                </div>
            </div>
        }
    };
    view! {
        <Section title="Text to Speech" on_save=save disabled=Signal::derive(missing) help="The answers of the chat can be read aloud by this provider.">
            <Field label="Providers"><Select value=chosen options=options label="Providers" on_change=choose/></Field>
            {move || provider(&chosen.get()).map(fields)}
        </Section>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_provider_is_turned_on() {
        let stored = json!({"openai": {"status": true, "credentialId": "a", "voice": "nova", "autoPlay": true}});
        assert_eq!(
            checked(&stored, "elevenlabs").unwrap_err(),
            "Text to Speech (Eleven Labs TTS): Connect Credential is required"
        );
        let mut s = stored.clone();
        s["elevenlabs"] = json!({"credentialId": "e"});
        let out = checked(&s, "elevenlabs").unwrap();
        assert_eq!(out["elevenlabs"]["status"], true);
        // The settings of the other provider are kept, turned off.
        assert_eq!(
            (&out["openai"]["status"], &out["openai"]["voice"]),
            (&json!(false), &json!("nova"))
        );
        let off = checked(&out, "none").unwrap();
        assert_eq!(
            (&off["none"]["status"], &off["elevenlabs"]["status"]),
            (&json!(true), &json!(false))
        );
    }
}
