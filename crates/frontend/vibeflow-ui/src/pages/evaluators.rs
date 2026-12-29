//! Evaluators (`FONCTIONNALITES/13_EVALUATORS.md`).

use crate::auth::denied;
use crate::ui::{
    Dialog, Empty, Field, Header, Loader, Opt, Pager, Select, Text, confirm, icon, s, toasts,
};
use crate::{api, dom};
use leptos::prelude::*;
use serde_json::{Value, json};

const PAGE: usize = 20;

/// `(name, label, description)` of the checks, by type.
pub const TEXT: &[(&str, &str, &str)] = &[
    (
        "ContainsAny",
        "Contains Any",
        "Passes when the answer holds at least one of the values, separated by commas.",
    ),
    (
        "ContainsAll",
        "Contains All",
        "Passes when the answer holds every value, separated by commas.",
    ),
    (
        "DoesNotContainAny",
        "Does Not Contains Any",
        "Passes when the answer holds none of the values, separated by commas.",
    ),
    (
        "DoesNotContainAll",
        "Does Not Contains All",
        "Passes when at least one of the values, separated by commas, is missing from the answer.",
    ),
    (
        "StartsWith",
        "Starts With",
        "Passes when the answer begins with the value.",
    ),
    (
        "NotStartsWith",
        "Does Not Start With",
        "Passes when the answer does not begin with the value.",
    ),
];
pub const JSON: &[(&str, &str, &str)] = &[
    (
        "IsValidJSON",
        "Is Valid JSON",
        "Passes when the answer can be read as JSON.",
    ),
    (
        "IsNotValidJSON",
        "Is Not a Valid JSON",
        "Passes when the answer cannot be read as JSON.",
    ),
];
pub const METRICS: &[(&str, &str, &str)] = &[
    (
        "totalTokens",
        "Total Tokens",
        "Prompt tokens and completion tokens together.",
    ),
    (
        "promptTokens",
        "Prompt Tokens",
        "Tokens sent to the models of the flow.",
    ),
    (
        "completionTokens",
        "Completion Tokens",
        "Tokens written by the models of the flow.",
    ),
    (
        "apiLatency",
        "Total API Latency",
        "Time taken by the whole prediction, in milliseconds.",
    ),
    (
        "llm",
        "LLM Latency",
        "Time spent in the calls to the models, in milliseconds.",
    ),
    (
        "chain",
        "Chatflow Latency",
        "Time spent running the flow, in milliseconds.",
    ),
    (
        "responseLength",
        "Output Chars Length",
        "Number of characters of the answer.",
    ),
];
pub const OPERATORS: &[(&str, &str)] = &[
    ("equals", "Equals"),
    ("notEquals", "Not Equals"),
    ("greaterThan", "Greater Than"),
    ("lessThan", "Less Than"),
    ("greaterThanOrEquals", "Greater Than or Equals"),
    ("lessThanOrEquals", "Less Than or Equals"),
];
pub const TYPES: &[(&str, &str, &str)] = &[
    (
        "text",
        "Evaluate Result (Text Based)",
        "Checks the text of the answer of a flow.",
    ),
    (
        "json",
        "Evaluate Result (JSON)",
        "Checks that the answer of a flow is, or is not, JSON.",
    ),
    (
        "numeric",
        "Evaluate Metrics (Numeric)",
        "Compares a measure of the run (latency, tokens, length of the answer) to a number.",
    ),
    (
        "llm",
        "LLM based Grading (JSON)",
        "After the run, a model grades each answer and gives the fields of a schema.",
    ),
];

pub fn label(list: &[(&str, &str, &str)], name: &str) -> String {
    list.iter()
        .find(|(n, ..)| *n == name)
        .map_or_else(|| name.to_string(), |(_, l, _)| l.to_string())
}

pub fn operator_label(name: &str) -> String {
    OPERATORS
        .iter()
        .find(|(n, _)| *n == name)
        .map_or_else(|| name.to_string(), |(_, l)| l.to_string())
}

/// What the evaluator checks, in a few words.
pub fn summary(e: &Value) -> String {
    match s(e, "type").as_str() {
        "text" => format!("{} \"{}\"", label(TEXT, &s(e, "operator")), s(e, "value")),
        "json" => label(JSON, &s(e, "operator")),
        "numeric" => format!(
            "{} {} {}",
            label(METRICS, &s(e, "measure")),
            operator_label(&s(e, "operator")).to_lowercase(),
            s(e, "value")
        ),
        "llm" => {
            let props: Vec<String> = e["outputSchema"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|p| s(p, "property"))
                .collect();
            format!("Fields: {}", props.join(", "))
        }
        _ => String::new(),
    }
}

/// Prompts written for VibeFlow; the variables are those of the original templates.
const SAMPLES: &[(&str, &str, &str)] = &[
    (
        "correctness",
        "Correctness",
        "You check the answer of an assistant against a reference answer.\n\nQuestion:\n{question}\n\nReference answer:\n{expectedOutput}\n\nAnswer to grade:\n{actualOutput}\n\nGive a score from 1 to 5: 5 when the answer says the same as the reference with no error, 1 when it contradicts the reference or misses the point. Judge the facts, not the wording.",
    ),
    (
        "hallucination",
        "Hallucination",
        "You look for statements that an answer makes without support.\n\nQuestion:\n{question}\n\nReference answer:\n{expectedOutput}\n\nAnswer to check:\n{actualOutput}\n\nGive a score between 0 and 1: 0 when everything in the answer is supported by the reference, 1 when the answer is mostly made up. Explain the score in one sentence.",
    ),
];

fn sample_schema(name: &str) -> Vec<Value> {
    let score = |d: &str| json!({"property": "score", "type": "number", "description": d, "required": true});
    match name {
        "correctness" => vec![score("graded score, 1 to 5")],
        _ => vec![
            score("score between 0 and 1"),
            json!({"property": "reasoning", "type": "string", "description": "one sentence that explains the score", "required": true}),
        ],
    }
}

#[component]
pub fn Evaluators() -> impl IntoView {
    let t = toasts();
    let search = RwSignal::new(String::new());
    let dialog = RwSignal::new(None::<Value>);
    let page = RwSignal::new(1usize);
    let l = Loader::new(move || format!("/evaluators?page={}&limit={PAGE}", page.get()));
    let remove = move |r: Value| {
        let id = s(&r, "id");
        confirm().ask(
            "Delete",
            format!("Delete evaluator {}?", s(&r, "name")),
            "Delete",
            move || {
                let id = id.clone();
                api::spawn(async move {
                    match api::delete(&format!("/evaluators/{id}")).await {
                        Ok(_) => {
                            t.ok("Evaluator deleted");
                            l.reload();
                        }
                        Err(e) => t.error(format!("Failed to delete Evaluator: {e}")),
                    }
                });
            },
        );
    };
    let total = Signal::derive(move || {
        l.data
            .with(|d| d.as_ref().and_then(|d| d["total"].as_u64()))
            .unwrap_or(0) as usize
    });
    view! {
        <Header title="Evaluators" description="Checks applied to the answers of your flows" search=search><button hidden=denied("evaluators:create") class="btn primary" on:click=move |_| dialog.set(Some(json!({})))>{icon("plus")}"New Evaluator"</button></Header>
        {move || l.state().unwrap_or_else(|| {
            let q = search.get().to_lowercase();
            let rows: Vec<Value> = l.rows().into_iter().filter(|r| s(r, "name").to_lowercase().contains(&q)).collect();
            if rows.is_empty() {
                return view! { <Empty icon_name="checklist" text="No Evaluators Yet"/> }.into_any();
            }
            view! { <div class="tw"><table><thead><tr><th>"Type"</th><th>"Name"</th><th>"Details"</th><th>"Last Updated"</th><th></th></tr></thead><tbody>
                {rows.into_iter().map(|r| { let (a, b) = (r.clone(), r.clone()); view! {
                    <tr><td><span class="chip">{label(TYPES, &s(&r, "type"))}</span></td><td><b>{s(&r, "name")}</b></td><td class="muted" style="overflow-wrap:anywhere">{summary(&r)}</td><td>{dom::date(&r["updatedDate"])}</td>
                    <td class="act"><button hidden=denied("evaluators:update,evaluators:create") class="ib sm" aria-label="Edit" title="Edit" on:click=move |_| dialog.set(Some(a.clone()))>{icon("edit")}</button><button hidden=denied("evaluators:delete") class="ib sm danger" aria-label="Delete" title="Delete" on:click=move |_| remove(b.clone())>{icon("trash")}</button></td></tr>
                } }).collect_view()}
            </tbody></table></div> }.into_any()
        })}
        <Pager page=page total=total size=PAGE/>
        {move || dialog.get().map(|v| view! { <EvaluatorDialog row=v on_close=move |saved: bool| { dialog.set(None); if saved { l.reload(); } }/> })}
    }
}

fn options(list: &[(&str, &str, &str)]) -> Vec<Opt> {
    list.iter().map(|(n, l, _)| Opt::new(*n, *l)).collect()
}

fn help(
    list: &'static [(&'static str, &'static str, &'static str)],
    name: RwSignal<String>,
) -> impl IntoView {
    move || {
        list.iter()
            .find(|(n, ..)| *n == name.get())
            .map(|(.., d)| view! { <span class="small muted">{*d}</span> })
    }
}

#[component]
fn EvaluatorDialog(row: Value, #[prop(into)] on_close: Callback<bool>) -> impl IntoView {
    let t = toasts();
    let id = StoredValue::new(s(&row, "id"));
    let creating = id.with_value(String::is_empty);
    let name = RwSignal::new(s(&row, "name"));
    let kind = RwSignal::new(
        Some(s(&row, "type"))
            .filter(|k| !k.is_empty())
            .unwrap_or_else(|| "text".into()),
    );
    let operator = RwSignal::new(s(&row, "operator"));
    let measure = RwSignal::new(
        Some(s(&row, "measure"))
            .filter(|k| !k.is_empty())
            .unwrap_or_else(|| "totalTokens".into()),
    );
    let value = RwSignal::new(s(&row, "value"));
    let prompt = RwSignal::new(s(&row, "prompt"));
    let schema = RwSignal::new(row["outputSchema"].as_array().cloned().unwrap_or_default());
    let sample = RwSignal::new(String::new());
    // The operator must belong to the chosen type.
    Effect::new(move |_| {
        let k = kind.get();
        let ops: Vec<&str> = match k.as_str() {
            "text" => TEXT.iter().map(|o| o.0).collect(),
            "json" => JSON.iter().map(|o| o.0).collect(),
            "numeric" => OPERATORS.iter().map(|o| o.0).collect(),
            _ => vec![],
        };
        if !ops.is_empty() && !ops.contains(&operator.get_untracked().as_str()) {
            operator.set(ops[0].to_string());
        }
    });
    let set_field = move |i: usize, k: &'static str, v: Value| {
        schema.update(|l| {
            if let Some(p) = l.get_mut(i) {
                p[k] = v;
            }
        })
    };
    let valid = move || {
        if name.with(|n| n.trim().is_empty()) {
            return false;
        }
        match kind.get().as_str() {
            "text" => !value.with(|v| v.trim().is_empty()),
            "numeric" => value.with(|v| v.trim().parse::<f64>().is_ok()),
            "llm" => {
                !prompt.with(|p| p.trim().is_empty())
                    && schema.with(|l| {
                        !l.is_empty() && l.iter().all(|p| !s(p, "property").trim().is_empty())
                    })
            }
            _ => true,
        }
    };
    let save = move |_| {
        let k = kind.get_untracked();
        let mut body = json!({"name": name.get_untracked().trim(), "type": k});
        match k.as_str() {
            "text" | "json" => {
                body["operator"] = json!(operator.get_untracked());
                body["value"] = json!(value.get_untracked());
            }
            "numeric" => {
                body["measure"] = json!(measure.get_untracked());
                body["operator"] = json!(operator.get_untracked());
                body["value"] = json!(value.get_untracked().trim());
            }
            _ => {
                body["prompt"] = json!(prompt.get_untracked());
                body["outputSchema"] = json!(schema.get_untracked());
            }
        }
        let id = id.get_value();
        api::spawn(async move {
            let r = if id.is_empty() {
                api::post("/evaluators", body).await
            } else {
                api::put(&format!("/evaluators/{id}"), body).await
            };
            match r {
                Ok(v) => {
                    t.ok(if id.is_empty() {
                        "New Evaluator added".to_string()
                    } else {
                        format!("Evaluator {} updated", s(&v, "name"))
                    });
                    on_close.run(true);
                }
                Err(e) => t.error(format!("Failed to save Evaluator: {e}")),
            }
        });
    };
    let pick_sample = move |v: String| {
        sample.set(v.clone());
        if let Some((n, _, text)) = SAMPLES.iter().find(|(n, ..)| *n == v) {
            prompt.set(text.to_string());
            schema.set(sample_schema(n));
        }
    };
    let types = Signal::derive(|| options(TYPES));
    view! {
        <Dialog title=if creating { "Add Evaluator" } else { "Edit Evaluator" } size="lg" on_close=move |()| on_close.run(false) footer=move || view! { <button class="btn text" on:click=move |_| on_close.run(false)>"Cancel"</button><button class="btn primary" disabled=move || !valid() on:click=save>{if creating { "Add" } else { "Save" }}</button> }>
            <Field label="Name" required=true><Text value=name/></Field>
            <div class="field"><span class="lbl">"Evaluator Type"<span class="req">" *"</span></span><Select value=kind options=types label="Evaluator Type" on_change=move |v| kind.set(v)/>{help(TYPES, kind)}</div>
            {move || match kind.get().as_str() {
                "text" => view! {
                    <div class="field"><span class="lbl">"Available Evaluators"<span class="req">" *"</span></span><Select value=operator options=Signal::derive(|| options(TEXT)) label="Evaluator" on_change=move |v| operator.set(v)/>{help(TEXT, operator)}</div>
                    <Field label="Value" required=true help="Several values are separated by commas; the case does not matter."><Text value=value/></Field>
                }.into_any(),
                "json" => view! {
                    <div class="field"><span class="lbl">"Available Evaluators"<span class="req">" *"</span></span><Select value=operator options=Signal::derive(|| options(JSON)) label="Evaluator" on_change=move |v| operator.set(v)/>{help(JSON, operator)}</div>
                }.into_any(),
                "numeric" => view! {
                    <div class="field"><span class="lbl">"Metric"<span class="req">" *"</span></span><Select value=measure options=Signal::derive(|| options(METRICS)) label="Metric" on_change=move |v| measure.set(v)/>{help(METRICS, measure)}</div>
                    <div class="split" style="gap:14px">
                        <div class="field"><span class="lbl">"Operator"<span class="req">" *"</span></span><Select value=operator options=Signal::derive(|| OPERATORS.iter().map(|(n, l)| Opt::new(*n, *l)).collect::<Vec<_>>()) label="Operator" on_change=move |v| operator.set(v)/></div>
                        <Field label="Value" required=true><Text value=value kind="number"/></Field>
                    </div>
                }.into_any(),
                _ => view! {
                    <div class="field"><span class="lbl">"Sample Prompts"</span><Select value=sample options=Signal::derive(|| { let mut o = vec![Opt::new("", "Choose a sample to start from")]; o.extend(SAMPLES.iter().map(|(n, l, _)| Opt::new(*n, *l))); o }) label="Sample Prompts" on_change=pick_sample/></div>
                    <Field label="Prompt" required=true help="{question}, {actualOutput} and {expectedOutput} are replaced by the question, the answer of the flow and the expected answer."><textarea class="input" rows="9" prop:value=move || prompt.get() on:input=move |e| prompt.set(event_target_value(&e))></textarea></Field>
                    <div class="field"><span class="lbl">"Output Schema"<span class="req">" *"</span></span>
                        <div class="tw"><table><thead><tr><th>"Property"</th><th>"Type"</th><th>"Description"</th><th>"Required"</th><th></th></tr></thead><tbody>
                            {move || schema.get().into_iter().enumerate().map(|(i, p)| { let kind_of = RwSignal::new(Some(s(&p, "type")).filter(|k| !k.is_empty()).unwrap_or_else(|| "string".into())); view! {
                                <tr>
                                    <td><input class="input" aria-label="Property" prop:value=s(&p, "property") on:change=move |e| set_field(i, "property", json!(event_target_value(&e)))/></td>
                                    <td><Select value=kind_of options=Signal::derive(|| vec![Opt::new("string", "string"), Opt::new("number", "number"), Opt::new("boolean", "boolean")]) label="Type" on_change=move |v: String| set_field(i, "type", json!(v))/></td>
                                    <td><input class="input" aria-label="Description" prop:value=s(&p, "description") on:change=move |e| set_field(i, "description", json!(event_target_value(&e)))/></td>
                                    <td><input type="checkbox" aria-label="Required" prop:checked=p["required"] != false on:change=move |e| set_field(i, "required", json!(event_target_checked(&e)))/></td>
                                    <td class="act"><button type="button" class="ib sm danger" aria-label="Remove" on:click=move |_| schema.update(|l| { l.remove(i); })>{icon("trash")}</button></td>
                                </tr>
                            } }).collect_view()}
                        </tbody></table></div>
                        <div><button type="button" class="btn outline sm" on:click=move |_| schema.update(|l| l.push(json!({"property": "", "type": "string", "description": "", "required": true})))>{icon("plus")}"Add Property"</button></div>
                    </div>
                }.into_any(),
            }}
        </Dialog>
    }
}
