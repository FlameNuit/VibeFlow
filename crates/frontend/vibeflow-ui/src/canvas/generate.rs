//! « Generate »: an agentflow from its description.

use super::graph::{Editor, descriptor};
use super::inputs::{Host, Params, Scope};
use super::pane::{Surface, refresh_fields};
use crate::api::{self, Abort};
use crate::dom;
use crate::ui::{Dialog, Field, icon, s, toasts};
use leptos::prelude::*;
use serde_json::{Map, Value, json};
use std::collections::HashSet;
use vibeflow_flow_model::FlowData;

const EXAMPLES: [&str; 4] = [
    "An agent that can autonomously search the web and generate report",
    "Summarize a document",
    "Generate response to user queries and send it to Slack",
    "A team of agents that can handle all customer queries",
];

/// Labels of the required fields of the model that are still empty.
fn missing(catalog: &[Value], name: &str, config: &Map<String, Value>) -> Vec<String> {
    let Some(model) = catalog.iter().find(|n| n["name"] == name) else {
        return vec!["Model".into()];
    };
    let empty = |v: Option<&Value>| v.is_none_or(|v| v.is_null() || v == "");
    model["inputs"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|p| p["optional"] != true && p["default"].is_null() && p["type"] != "boolean")
        .filter(|p| {
            let key = if p["type"] == "credential" {
                "FLOWISE_CREDENTIAL_ID"
            } else {
                p["name"].as_str().unwrap_or("")
            };
            empty(config.get(key))
        })
        .map(|p| s(p, "label"))
        .collect()
}

#[component]
pub fn Generate(
    ed: Editor,
    surface: Surface,
    catalog: StoredValue<Vec<Value>>,
    flow_id: Signal<String>,
    vars: RwSignal<Vec<String>>,
    #[prop(into)] on_close: Callback<()>,
    /// Receives what is left to complete in the new agentflow.
    #[prop(into)]
    on_done: Callback<Vec<Value>>,
) -> impl IntoView {
    let t = toasts();
    let question = RwSignal::new(String::new());
    let error = RwSignal::new(String::new());
    let busy = RwSignal::new(false);
    let abort = StoredValue::new_local(None::<Abort>);
    on_cleanup(move || {
        if let Some(Some(a)) = abort.try_get_value() {
            a.0.abort();
        }
    });

    // The model field of the LLM node, with its configuration and its credential.
    let params = StoredValue::new(catalog.with_value(|c| {
        c.iter()
            .find(|n| n["name"] == "llmAgentflow")
            .map(|n| descriptor(n).input_params)
            .unwrap_or_default()
            .into_iter()
            .filter(|p| p.name == "llmModel")
            .collect::<Vec<_>>()
    }));
    let values = RwSignal::new(Map::<String, Value>::new());
    let set = Callback::new(move |(k, v): (String, Value)| {
        values.update(|m| {
            m.insert(k, v);
        })
    });
    let scope = Scope::new(values.into(), set, params);
    let host = Host {
        flow: ed.flow.into(),
        node: StoredValue::new("generator".into()),
        component: StoredValue::new("llmAgentflow".into()),
        flow_id,
        catalog,
        vars: vars.into(),
    };

    let run = move |_| {
        error.set(String::new());
        let (name, config) = values.with_untracked(|v| {
            (
                v.get("llmModel")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                v.get("llmModelConfig")
                    .and_then(Value::as_object)
                    .cloned()
                    .unwrap_or_default(),
            )
        });
        if name.is_empty() {
            return error.set("Choose the model that writes the agentflow".into());
        }
        let empty = catalog.with_value(|c| missing(c, &name, &config));
        if !empty.is_empty() {
            return error.set(format!("Please fill in: {}", empty.join(", ")));
        }
        let Some(a) = Abort::new() else { return };
        abort.set_value(Some(a.clone()));
        busy.set(true);
        let body = json!({
            "question": question.get_untracked().trim(),
            "selectedChatModel": {"name": name, "inputs": config},
        });
        api::spawn(async move {
            let r = api::post_with("/agentflowv2-generator/generate", body, &a.0).await;
            if busy.try_set(false).is_some() {
                // The dialog was closed during the request.
                return;
            }
            let v = match r {
                Ok(v) => v,
                Err(e) if e.status == 499 => return,
                Err(e) => return error.set(e.message),
            };
            if let Some(e) = v["error"].as_str() {
                return error.set(format!(
                    "{e}. The model did not answer with a correct agentflow: try again, or choose a more capable model."
                ));
            }
            let text = json!({"nodes": v["nodes"], "edges": v["edges"]}).to_string();
            let mut flow = match FlowData::parse(&text) {
                Ok(f) => f,
                Err(e) => return error.set(e.to_string()),
            };
            catalog.with_value(|c| refresh_fields(&mut flow, c));
            ed.change(|old| *old = flow);
            ed.selected.set(HashSet::new());
            dom::timeout(150, move || surface.fit());
            for n in v["notes"].as_array().into_iter().flatten() {
                t.warn(n.as_str().unwrap_or(""));
            }
            t.ok("Agentflow generated. Ctrl+Z restores the previous one.");
            on_done.run(v["issues"].as_array().cloned().unwrap_or_default());
        });
    };
    let footer = move || {
        view! {
            <button class="btn text" on:click=move |_| on_close.run(())>"Cancel"</button>
            <button class="btn primary" disabled=move || busy.get() || question.with(|q| q.trim().is_empty()) on:click=run>
                {move || if busy.get() { view! { <span class="spin sm"></span> }.into_any() } else { icon("sparkles").into_any() }}
                {move || if busy.get() { "Generating…" } else { "Generate" }}
            </button>
        }
    };
    view! {
        <Dialog title="What would you like to build?" size="lg" on_close=on_close footer=footer>
            <div class="starters">{EXAMPLES.into_iter().map(|e| view! { <button type="button" disabled=move || busy.get() on:click=move |_| question.set(e.into())>{e}</button> }).collect_view()}</div>
            <Field label="Description" required=true><textarea class="input" rows="5" placeholder="Describe your agent here" disabled=move || busy.get() prop:value=move || question.get() on:input=move |e| question.set(event_target_value(&e))></textarea></Field>
            <Params params=params scope=scope host=host/>
            <p class="small muted">"The same model is used in the nodes of the new agentflow, which replaces the one on screen."</p>
            {move || (!error.with(String::is_empty)).then(|| view! { <div class="alert bad" role="alert">{error.get()}</div> })}
        </Dialog>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_required_fields_are_named() {
        let c = [json!({"name": "m", "inputs": [
            {"label": "Key", "name": "credential", "type": "credential"},
            {"label": "Model Name", "name": "modelName", "type": "asyncOptions"},
            {"label": "Temperature", "name": "temperature", "type": "number", "default": 0.9},
            {"label": "Top P", "name": "topP", "type": "number", "optional": true}]})];
        let mut v = Map::new();
        assert_eq!(missing(&c, "m", &v), ["Key", "Model Name"]);
        v.insert("FLOWISE_CREDENTIAL_ID".into(), json!("id"));
        v.insert("modelName".into(), json!("x"));
        assert!(missing(&c, "m", &v).is_empty());
        assert_eq!(missing(&c, "unknown", &v), ["Model"]);
    }
}
