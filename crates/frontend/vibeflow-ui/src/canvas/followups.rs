//! « Follow-up Prompts » of the configuration: the model that suggests the next questions after
//! each answer. The settings are the `followUpPrompts` JSON of the flow, one entry per provider.

use super::inputs::CredentialSelect;
use crate::api;
use crate::ui::{Combo, Field, Opt, Select, toasts};
use leptos::prelude::*;
use serde_json::{Value, json};

/// Same text as the server uses when no prompt is given.
pub const DEFAULT_PROMPT: &str = "Here is a conversation: {history}. Suggest the three questions the user is most likely to ask next. Keep each question short.";
const OLLAMA_URL: &str = "http://127.0.0.1:11434";
const OLLAMA_MODEL: &str = "qwen3.5:9b-q4_K_M";

/// Key in the settings, name shown, credential type (none for Ollama), default temperature.
const PROVIDERS: [(&str, &str, &str, f64); 7] = [
    ("chatAnthropic", "Anthropic Claude", "anthropicApi", 0.9),
    ("azureChatOpenAI", "Azure ChatOpenAI", "azureOpenAIApi", 0.9),
    (
        "chatGoogleGenerativeAI",
        "Google Gemini",
        "googleGenerativeAI",
        0.9,
    ),
    ("groqChat", "Groq", "groqApi", 0.9),
    ("chatMistralAI", "Mistral AI", "mistralAIApi", 0.9),
    ("chatOpenAI", "OpenAI", "openAIApi", 0.9),
    ("ollama", "Ollama", "", 0.7),
];

fn provider(key: &str) -> Option<&'static (&'static str, &'static str, &'static str, f64)> {
    PROVIDERS.iter().find(|p| p.0 == key)
}

fn text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

/// Fills the empty fields of a provider with their defaults, as the original does on saving.
fn fill_defaults(settings: &mut Value, key: &str) {
    let Some((_, _, credential, temperature)) = provider(key) else {
        return;
    };
    if !settings[key].is_object() {
        settings[key] = json!({});
    }
    let c = &mut settings[key];
    let mut put = |k: &str, v: Value| {
        if text(&c[k]).trim().is_empty() {
            c[k] = v;
        }
    };
    put("prompt", json!(DEFAULT_PROMPT));
    put("temperature", json!(temperature.to_string()));
    if credential.is_empty() {
        put("baseUrl", json!(OLLAMA_URL));
        put("modelName", json!(OLLAMA_MODEL));
    }
}

/// Settings ready to be saved, or the field that is missing.
pub fn checked(settings: &Value, on: bool) -> Result<Value, String> {
    let mut out = if settings.is_object() {
        settings.clone()
    } else {
        json!({})
    };
    out["status"] = json!(on);
    if !on {
        return Ok(out);
    }
    let key = settings["selectedProvider"].as_str().unwrap_or("");
    let Some((_, label, credential, _)) = provider(key) else {
        return Err("Follow-up Prompts: choose a provider".into());
    };
    let c = &settings[key];
    let missing = |k: &str| text(&c[k]).trim().is_empty();
    let need = if credential.is_empty() {
        [("baseUrl", "Base URL"), ("modelName", "Model Name")]
    } else {
        [
            ("credentialId", "Connect Credential"),
            ("modelName", "Model Name"),
        ]
    };
    if let Some((_, name)) = need.iter().find(|(k, _)| missing(k)) {
        return Err(format!("Follow-up Prompts ({label}): {name} is required"));
    }
    Ok(out)
}

#[component]
pub fn FollowUpFields(settings: RwSignal<Value>) -> impl IntoView {
    let t = toasts();
    // A memo: typing in a field does not draw the provider's fields again.
    let chosen = Memo::new(move |_| {
        settings.with(|v| v["selectedProvider"].as_str().unwrap_or("").to_string())
    });
    let options = Signal::derive(|| {
        let mut l = vec![Opt::new("", "Choose a provider")];
        l.extend(PROVIDERS.iter().map(|p| Opt::new(p.0, p.1)));
        l
    });
    let models = RwSignal::new(Vec::<Opt>::new());
    let choose = move |key: String| {
        models.set(vec![]);
        settings.update(|v| {
            if !v.is_object() {
                *v = json!({});
            }
            v["selectedProvider"] = json!(key);
            fill_defaults(v, &key);
        });
    };
    // The fields of the stored provider show their defaults too.
    let stored = chosen.get_untracked();
    if !stored.is_empty() {
        settings.update(|v| fill_defaults(v, &stored));
    }
    let field =
        move |k: &'static str| Signal::derive(move || settings.with(|v| text(&v[chosen.get()][k])));
    let set = move |k: &'static str, val: String| {
        // Read before `update`: reading `settings` inside it would hold its lock twice.
        let key = chosen.get_untracked();
        settings.update(|v| {
            if !v[&key].is_object() {
                v[&key] = json!({});
            }
            v[&key][k] = json!(val);
        });
    };
    let loading = RwSignal::new(false);
    let load_models = move |()| {
        let key = chosen.get_untracked();
        let credential = settings.with_untracked(|v| text(&v[&key]["credentialId"]));
        loading.set(true);
        api::spawn(async move {
            let body = json!({"loadMethod": "listModels", "inputs": {}, "credential": credential});
            let r = api::post(&format!("/node-load-method/{key}"), body).await;
            loading.try_set(false);
            match r {
                Ok(v) => {
                    models.try_set(Opt::list(v.as_array().map(Vec::as_slice).unwrap_or(&[])));
                }
                Err(e) => t.error(e),
            }
        });
    };
    view! {
            <Field label="Providers"><Select value=chosen options=options label="Providers" on_change=choose/></Field>
            {move || provider(&chosen.get()).map(|&(_, _, credential, _)| {
                let connection = if credential.is_empty() {
                    view! { <Field label="Base URL" required=true help="Address of the Ollama server"><input class="input" placeholder=OLLAMA_URL prop:value=field("baseUrl") on:input=move |e| set("baseUrl", event_target_value(&e))/></Field> }.into_any()
                } else {
                    view! { <Field label="Connect Credential" required=true><CredentialSelect names=vec![credential.to_string()] value=field("credentialId") on_select=move |v: String| set("credentialId", v)/></Field> }.into_any()
                };
                let model = if credential.is_empty() {
                    view! { <input class="input" placeholder=OLLAMA_MODEL prop:value=field("modelName") on:input=move |e| set("modelName", event_target_value(&e))/> }.into_any()
                } else {
                    view! { <Combo value=field("modelName") options=models free=true placeholder="Choose or type a model" loading=loading on_open=Callback::new(load_models) on_select=move |v: String| set("modelName", v)/> }.into_any()
                };
                view! {
                    {connection}
                    <Field label="Model Name" required=true>{model}</Field>
                    <Field label="Prompt" help="Instructions given to the model; {history} is replaced by the answer.">
                        <textarea class="input" rows="4" prop:value=field("prompt") on:input=move |e| set("prompt", event_target_value(&e))></textarea>
                    </Field>
                    <Field label="Temperature"><input class="input" type="number" step="0.1" min="0" max="2" prop:value=field("temperature") on:input=move |e| set("temperature", event_target_value(&e))/></Field>
                }
            })}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_settings_are_checked_before_saving() {
        assert_eq!(
            checked(&Value::Null, false).unwrap(),
            json!({"status": false})
        );
        assert!(
            checked(&json!({}), true)
                .unwrap_err()
                .contains("choose a provider")
        );
        let mut s = json!({"selectedProvider": "chatOpenAI"});
        fill_defaults(&mut s, "chatOpenAI");
        assert_eq!(s["chatOpenAI"]["temperature"], "0.9");
        assert_eq!(
            checked(&s, true).unwrap_err(),
            "Follow-up Prompts (OpenAI): Connect Credential is required"
        );
        s["chatOpenAI"]["credentialId"] = json!("c1");
        s["chatOpenAI"]["modelName"] = json!("gpt-4o-mini");
        assert_eq!(checked(&s, true).unwrap()["status"], true);
        let mut o = json!({"selectedProvider": "ollama"});
        fill_defaults(&mut o, "ollama");
        assert_eq!(o["ollama"]["baseUrl"], OLLAMA_URL);
        assert!(checked(&o, true).is_ok());
    }
}
