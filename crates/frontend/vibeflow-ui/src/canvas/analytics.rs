//! « Analytics » of a saved agentflow: the services that receive the trace of each run.
//! The settings are the `analytic` JSON of the flow; the keys stay in the credentials.

use super::config::{Section, column, save_with};
use super::inputs::CredentialSelect;
use crate::ui::{Field, Switch, Text, icon, parsed, s, toasts};
use leptos::prelude::*;
use serde_json::{Map, Value, json};

/// Key in `analytic`, name shown, credential type, text field (key, label, placeholder), link.
struct Provider {
    key: &'static str,
    label: &'static str,
    credential: &'static str,
    field: Option<(&'static str, &'static str, &'static str)>,
    url: &'static str,
}

const PROJECT: &str = "Project Name";

const PROVIDERS: [Provider; 7] = [
    Provider {
        key: "langSmith",
        label: "LangSmith",
        credential: "langsmithApi",
        field: Some(("projectName", PROJECT, "default")),
        url: "https://smith.langchain.com",
    },
    Provider {
        key: "langFuse",
        label: "LangFuse",
        credential: "langfuseApi",
        field: Some(("release", "Release", "")),
        url: "https://langfuse.com",
    },
    Provider {
        key: "lunary",
        label: "Lunary",
        credential: "lunaryApi",
        field: None,
        url: "https://lunary.ai",
    },
    Provider {
        key: "langWatch",
        label: "LangWatch",
        credential: "langwatchApi",
        field: None,
        url: "https://langwatch.ai",
    },
    Provider {
        key: "arize",
        label: "Arize",
        credential: "arizeApi",
        field: Some(("projectName", PROJECT, "default")),
        url: "https://arize.com",
    },
    Provider {
        key: "phoenix",
        label: "Phoenix",
        credential: "phoenixApi",
        field: Some(("projectName", PROJECT, "default")),
        url: "https://phoenix.arize.com",
    },
    Provider {
        key: "opik",
        label: "Opik",
        credential: "opikApi",
        field: Some(("opikProjectName", PROJECT, "default")),
        url: "https://www.comet.com/site/products/opik",
    },
];

#[derive(Clone, Copy)]
struct Entry {
    credential: RwSignal<String>,
    text: RwSignal<String>,
    on: RwSignal<bool>,
}

#[component]
pub fn AnalyticsSection(row: RwSignal<Value>) -> impl IntoView {
    let t = toasts();
    let stored = parsed(&row.with_untracked(|r| r["analytic"].clone()));
    let entries: Vec<Entry> = PROVIDERS
        .iter()
        .map(|p| {
            let c = &stored[p.key];
            Entry {
                credential: RwSignal::new(s(c, "credentialId")),
                text: RwSignal::new(p.field.map(|f| s(c, f.0)).unwrap_or_default()),
                on: RwSignal::new(c["status"] == true),
            }
        })
        .collect();
    let entries = StoredValue::new(entries);
    let save = move |()| {
        let mut changes = Map::new();
        for (p, e) in PROVIDERS.iter().zip(entries.get_value()) {
            let (credential, on) = (e.credential.get_untracked(), e.on.get_untracked());
            if on && credential.is_empty() {
                return t.error(format!(
                    "{}: connect a credential before turning it on",
                    p.label
                ));
            }
            if credential.is_empty() && !on {
                changes.insert(p.key.into(), Value::Null);
                continue;
            }
            let mut c = json!({"credentialId": credential, "status": on});
            if let Some((k, ..)) = p.field {
                c[k] = json!(e.text.get_untracked().trim());
            }
            changes.insert(p.key.into(), c);
        }
        save_with(row, "Analytic Configuration", move |fresh| {
            // Other keys of the stored settings are kept as they are.
            let mut out = column(fresh, "analytic");
            if let Some(m) = out.as_object_mut() {
                m.extend(changes);
                m.retain(|_, v| !v.is_null());
            }
            json!({"analytic": out.to_string()})
        });
    };
    view! {
        <Section title="Analytics" on_save=save help="Each run of this agentflow is sent to the services turned on: the question, the answer, the calls to the models and to the tools, the tokens used.">
            {PROVIDERS.iter().zip(entries.get_value()).map(|(p, e)| {
                let label = p.label;
                view! {
                    <details class="acc" open=e.on.get_untracked()>
                        <summary class="row">
                            {icon("gauge")}<span class="grow">{label}</span>
                            {move || e.on.get().then(|| view! { <span class="chip ok">"ON"</span> })}
                        </summary>
                        <div>
                            <a class="small" href=p.url target="_blank" rel="noopener noreferrer">{p.url}</a>
                            <Field label="Connect Credential" required=true>
                                <CredentialSelect names=vec![p.credential.to_string()] value=e.credential on_select=move |v: String| e.credential.set(v)/>
                            </Field>
                            {p.field.map(|(_, name, placeholder)| {
                                let help = if placeholder.is_empty() { String::new() } else { format!("If not provided, {placeholder} will be used") };
                                view! { <Field label=name help=help><Text value=e.text placeholder=placeholder/></Field> }
                            })}
                            <div class="row between"><b>"On/Off"</b><Switch checked=e.on label=format!("{label} On/Off") on_change=move |v| e.on.set(v)/></div>
                        </div>
                    </details>
                }
            }).collect_view()}
        </Section>
    }
}
