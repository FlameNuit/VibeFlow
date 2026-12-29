//! « Speech to Text » of a saved agentflow: the provider that turns a recorded question into text.
//! The settings are the `speechToText` JSON of the flow (`{<provider>: {status, credentialId, …}}`); the
//! settings of the other providers are kept, as in the original.

use super::config::{Section, save_with};
use super::inputs::CredentialSelect;
use crate::ui::{Field, Opt, Select, parsed, toasts};
use leptos::prelude::*;
use serde_json::{Value, json};

#[derive(Clone, Copy)]
enum Kind {
    Credential(&'static str),
    Text(&'static str),
    Long,
    Number,
    Choice(&'static [&'static str]),
}

#[derive(Clone, Copy)]
struct Input {
    key: &'static str,
    label: &'static str,
    kind: Kind,
    help: &'static str,
    required: bool,
}

struct Provider {
    key: &'static str,
    label: &'static str,
    url: &'static str,
    inputs: &'static [Input],
}

const fn input(key: &'static str, label: &'static str, kind: Kind, help: &'static str) -> Input {
    Input {
        key,
        label,
        kind,
        help,
        required: false,
    }
}

const fn credential(name: &'static str) -> Input {
    Input {
        key: "credentialId",
        label: "Connect Credential",
        kind: Kind::Credential(name),
        help: "",
        required: true,
    }
}

const LANGUAGE: Input = input(
    "language",
    "Language",
    Kind::Text("en"),
    "Language of the audio, as an ISO-639-1 code; giving it makes the transcription faster and more accurate.",
);
const PROMPT: Input = input(
    "prompt",
    "Prompt",
    Kind::Long,
    "Optional text that guides the style or the vocabulary; write it in the language of the audio.",
);
const TEMPERATURE: Input = input(
    "temperature",
    "Temperature",
    Kind::Number,
    "Between 0 and 1: higher values give freer transcriptions, lower values more literal ones.",
);

const PROVIDERS: [Provider; 5] = [
    Provider {
        key: "openAIWhisper",
        label: "OpenAI Whisper",
        url: "https://platform.openai.com/docs/guides/speech-to-text",
        inputs: &[credential("openAIApi"), LANGUAGE, PROMPT, TEMPERATURE],
    },
    Provider {
        key: "assemblyAiTranscribe",
        label: "Assembly AI",
        url: "https://www.assemblyai.com/",
        inputs: &[credential("assemblyAIApi")],
    },
    Provider {
        key: "localAISTT",
        label: "LocalAi STT",
        url: "https://localai.io/features/audio-to-text/",
        inputs: &[
            credential("localAIApi"),
            Input {
                key: "baseUrl",
                label: "Base URL",
                kind: Kind::Text("http://localhost:8080/v1"),
                help: "Address of the LocalAI server",
                required: true,
            },
            LANGUAGE,
            input(
                "model",
                "Model",
                Kind::Text("whisper-1"),
                "Speech model to load; whisper-1 when left empty.",
            ),
            PROMPT,
            TEMPERATURE,
        ],
    },
    Provider {
        key: "azureCognitive",
        label: "Azure Cognitive Services",
        url: "https://azure.microsoft.com/en-us/products/cognitive-services/speech-services",
        inputs: &[
            credential("azureCognitiveServices"),
            input(
                "language",
                "Language",
                Kind::Text("en-US"),
                "Recognition language, such as en-US or fr-FR.",
            ),
            input(
                "profanityFilterMode",
                "Profanity Filter Mode",
                Kind::Choice(&["None", "Masked", "Removed"]),
                "What happens to profanity in the transcription.",
            ),
            input(
                "channels",
                "Audio Channels",
                Kind::Text("0,1"),
                "Channels to transcribe, separated by commas.",
            ),
        ],
    },
    Provider {
        key: "groqWhisper",
        label: "Groq Whisper",
        url: "https://console.groq.com/",
        inputs: &[
            input(
                "model",
                "Model",
                Kind::Text("whisper-large-v3"),
                "Speech model to load; whisper-large-v3 when left empty.",
            ),
            credential("groqApi"),
            LANGUAGE,
            TEMPERATURE,
        ],
    },
];

fn provider(key: &str) -> Option<&'static Provider> {
    PROVIDERS.iter().find(|p| p.key == key)
}

fn text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

/// Defaults shown for a provider when it is chosen (Azure only has some).
fn fill_defaults(v: &mut Value, key: &str) {
    if !v.is_object() {
        *v = json!({});
    }
    if !v[key].is_object() {
        v[key] = json!({});
    }
    if key == "azureCognitive" {
        for (k, d) in [("profanityFilterMode", "Masked"), ("channels", "0,1")] {
            if text(&v[key][k]).is_empty() {
                v[key][k] = json!(d);
            }
        }
    }
}

/// Settings saved for the chosen provider (`none` turns Speech to Text off), or why they cannot be.
pub fn checked(settings: &Value, chosen: &str) -> Result<Value, String> {
    let mut out = if settings.is_object() {
        settings.clone()
    } else {
        json!({})
    };
    if let Some(p) = provider(chosen) {
        let c = &out[chosen];
        if let Some(i) = p
            .inputs
            .iter()
            .find(|i| i.required && text(&c[i.key]).trim().is_empty())
        {
            return Err(format!(
                "Speech to Text ({}): {} is required",
                p.label, i.label
            ));
        }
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
pub fn SpeechToTextSection(row: RwSignal<Value>) -> impl IntoView {
    let t = toasts();
    let stored = parsed(&row.with_untracked(|r| r["speechToText"].clone()));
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
    let choose = move |key: String| {
        settings.update(|v| fill_defaults(v, &key));
        chosen.set(key);
    };
    let value = move |k: &'static str| {
        Signal::derive(move || settings.with(|v| text(&v[chosen.get().as_str()][k])))
    };
    let set = move |k: &'static str, val: String| {
        // Read before `update`: no signal is read while `settings` is written.
        let key = chosen.get_untracked();
        settings.update(|v| {
            fill_defaults(v, &key);
            v[&key][k] = json!(val);
        });
    };
    let save = move |()| {
        let out = match checked(&settings.get_untracked(), &chosen.get_untracked()) {
            Ok(v) => v,
            Err(e) => return t.error(e),
        };
        save_with(
            row,
            "Speech To Text Configuration",
            move |_| json!({"speechToText": out.to_string()}),
        );
    };
    let field = move |i: Input| {
        let control = match i.kind {
            Kind::Credential(name) => view! { <CredentialSelect names=vec![name.to_string()] value=value(i.key) on_select=move |v: String| set(i.key, v)/> }.into_any(),
            Kind::Text(placeholder) => view! { <input class="input" placeholder=placeholder aria-label=i.label prop:value=value(i.key) on:input=move |e| set(i.key, event_target_value(&e))/> }.into_any(),
            Kind::Long => view! { <textarea class="input" rows="4" aria-label=i.label prop:value=value(i.key) on:input=move |e| set(i.key, event_target_value(&e))></textarea> }.into_any(),
            Kind::Number => view! { <input class="input" type="number" step="0.1" min="0" max="1" aria-label=i.label prop:value=value(i.key) on:input=move |e| set(i.key, event_target_value(&e))/> }.into_any(),
            Kind::Choice(list) => {
                let opts = Signal::derive(move || list.iter().map(|o| Opt::new(*o, *o)).collect::<Vec<_>>());
                view! { <Select value=value(i.key) options=opts label=i.label on_change=move |v: String| set(i.key, v)/> }.into_any()
            }
        };
        view! { <Field label=i.label required=i.required help=i.help>{control}</Field> }
    };
    view! {
        <Section title="Speech to Text" on_save=save help="A question recorded with the microphone of the chat is turned into text by this provider before the agentflow runs.">
            <Field label="Providers"><Select value=chosen options=options label="Providers" on_change=choose/></Field>
            {move || provider(&chosen.get()).map(|p| view! {
                <a class="small" href=p.url target="_blank" rel="noopener noreferrer">{p.url}</a>
                {p.inputs.iter().map(|i| field(*i)).collect_view()}
            })}
        </Section>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_provider_is_turned_on() {
        let stored =
            json!({"openAIWhisper": {"status": true, "credentialId": "a", "language": "fr"}});
        let out = checked(&stored, "groqWhisper");
        assert_eq!(
            out.unwrap_err(),
            "Speech to Text (Groq Whisper): Connect Credential is required"
        );
        let mut s = stored.clone();
        s["groqWhisper"] = json!({"credentialId": "g"});
        let out = checked(&s, "groqWhisper").unwrap();
        assert_eq!(out["groqWhisper"]["status"], true);
        // The settings of the other provider are kept, turned off.
        assert_eq!(
            (
                &out["openAIWhisper"]["status"],
                &out["openAIWhisper"]["language"]
            ),
            (&json!(false), &json!("fr"))
        );
        let off = checked(&out, "none").unwrap();
        assert_eq!(
            (&off["none"]["status"], &off["groqWhisper"]["status"]),
            (&json!(true), &json!(false))
        );
        let local = json!({"localAISTT": {"credentialId": "l", "baseUrl": " "}});
        assert_eq!(
            checked(&local, "localAISTT").unwrap_err(),
            "Speech to Text (LocalAi STT): Base URL is required"
        );
    }

    #[test]
    fn azure_has_its_defaults() {
        let mut v = json!(null);
        fill_defaults(&mut v, "azureCognitive");
        assert_eq!(
            v["azureCognitive"],
            json!({"profanityFilterMode": "Masked", "channels": "0,1"})
        );
    }
}
