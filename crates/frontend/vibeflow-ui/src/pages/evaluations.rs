//! Evaluations: list, creation wizard and results (`FONCTIONNALITES/14_EVALUATIONS.md`).

use super::evaluators::{JSON as JSON_CHECKS, METRICS, TEXT, label, operator_label};
use super::hybrid::{ModelPick, model_form, model_of};
use crate::auth::denied;
use crate::ui::{
    Dialog, Empty, Field, Header, Loader, Pager, Switch, Text, confirm, icon, parsed, s,
    status_chip, toasts,
};
use crate::{api, dom};
use leptos::prelude::*;
use leptos_router::hooks::{use_navigate, use_params_map};
use serde_json::{Value, json};

const PAGE: usize = 10;
/// Series of the charts, in their fixed order (validated palette, see `style.css`).
const SLOTS: usize = 8;

fn num(v: &Value) -> Option<f64> {
    v.as_f64()
        .or_else(|| v.as_str().and_then(|t| t.parse().ok()))
}

fn money(v: f64) -> String {
    if v >= 0.01 {
        format!("${v:.4}")
    } else {
        format!("${v:.6}")
    }
}

fn ms(v: f64) -> String {
    if v >= 1000.0 {
        format!("{:.2} s", v / 1000.0)
    } else {
        format!("{v:.0} ms")
    }
}

fn names(e: &Value) -> Vec<String> {
    parsed(&e["chatflowName"])
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str().map(str::to_string))
        .collect()
}

/// Chips of the average metrics of an evaluation.
fn averages(e: &Value) -> impl IntoView + use<> {
    let m = parsed(&e["average_metrics"]);
    let mut chips = vec![];
    if let Some(n) = m["totalRuns"].as_u64() {
        chips.push(("chip", format!("Total Runs: {n}")));
    }
    if let Some(l) = num(&m["averageLatency"]) {
        chips.push(("chip", format!("Avg Latency: {}", ms(l))));
    }
    if let Some(p) = num(&m["passPcnt"]).filter(|p| *p >= 0.0) {
        chips.push((
            if p >= 50.0 { "chip ok" } else { "chip bad" },
            format!("Pass Rate: {p}%"),
        ));
    }
    if let Some(c) = num(&m["averageCost"]) {
        chips.push(("chip run", format!("Avg Cost: {}", money(c))));
    }
    view! { <div class="row wrap" style="gap:4px">{chips.into_iter().map(|(c, t)| view! { <span class=c>{t}</span> }).collect_view()}</div> }
}

fn status(e: &Value) -> impl IntoView + use<> {
    let st = s(e, "status");
    let error = parsed(&e["average_metrics"])["error"]
        .as_str()
        .unwrap_or("")
        .to_string();
    view! { <span title=error>{status_chip(&st.to_uppercase())}</span> }
}

// ------------------------------------------------------------------ list

#[component]
pub fn Evaluations() -> impl IntoView {
    let t = toasts();
    let page = RwSignal::new(1usize);
    let l = Loader::new(move || format!("/evaluations?page={}&limit={PAGE}", page.get()));
    let selected = RwSignal::new(Vec::<String>::new());
    let open = RwSignal::new(Vec::<String>::new());
    let creating = RwSignal::new(false);
    let total = Signal::derive(move || {
        l.data
            .with(|d| d.as_ref().and_then(|d| d["total"].as_u64()))
            .unwrap_or(0) as usize
    });
    let remove = move |_| {
        let ids = selected.get_untracked();
        confirm().ask(
            "Delete",
            format!(
                "Delete {} evaluation(s)? All their versions are deleted.",
                ids.len()
            ),
            "Delete",
            move || {
                let ids = ids.clone();
                api::spawn(async move {
                    match api::patch(
                        "/evaluations",
                        json!({"ids": ids, "isDeleteAllVersion": true}),
                    )
                    .await
                    {
                        Ok(_) => {
                            t.ok("Evaluations deleted");
                            selected.set(vec![]);
                            l.reload();
                        }
                        Err(e) => t.error(format!("Failed to delete Evaluations: {e}")),
                    }
                });
            },
        );
    };
    view! {
        <Header title="Evaluations" description="Run datasets on your agentflows, then measure and check the answers">
            <button class="btn outline" on:click=move |_| l.reload()>{icon("refresh")}"Refresh"</button>
            <Show when=move || selected.with(|s| !s.is_empty()) && !denied("evaluations:delete")><button class="btn outline danger" on:click=remove>{icon("trash")}{move || format!("Delete ({})", selected.with(Vec::len))}</button></Show>
            <button hidden=denied("evaluations:create") class="btn primary" on:click=move |_| creating.set(true)>{icon("plus")}"New Evaluation"</button>
        </Header>
        {move || l.state().unwrap_or_else(|| {
            let rows = l.rows();
            let latest: Vec<Value> = rows.iter().filter(|r| r["latestEval"] == true).cloned().collect();
            if latest.is_empty() {
                return view! { <Empty icon_name="gauge" text="No Evaluations Yet"/> }.into_any();
            }
            let ids: Vec<String> = latest.iter().map(|r| s(r, "id")).collect();
            let all = ids.clone();
            view! { <div class="tw"><table><thead><tr><th style="width:30px"></th>
                <th style="width:36px"><input type="checkbox" aria-label="Select all" prop:checked=move || selected.with(|s| all.iter().all(|i| s.contains(i))) on:change={ let ids = ids.clone(); move |e| selected.set(if event_target_checked(&e) { ids.clone() } else { vec![] }) }/></th>
                <th>"Name"</th><th>"Latest Version"</th><th>"Average Metrics"</th><th>"Last Evaluated"</th><th>"Flow(s)"</th><th>"Dataset"</th><th>"Status"</th></tr></thead><tbody>
                {latest.into_iter().map(|r| {
                    let name = s(&r, "name");
                    let versions: Vec<Value> = rows.iter().filter(|v| s(v, "name") == name).cloned().collect();
                    let (rid, rid2, n1, n2) = (s(&r, "id"), s(&r, "id"), name.clone(), name.clone());
                    let many = versions.len() > 1;
                    view! {
                        <tr>
                            <td>{many.then(|| { let n = n1.clone(); view! { <button class="ib sm" aria-label="Versions" on:click=move |_| { let n = n.clone(); open.update(|o| if o.contains(&n) { o.retain(|x| *x != n) } else { o.push(n) }) }>{move || if open.with(|o| o.contains(&n2)) { icon("up").into_any() } else { icon("down").into_any() }}</button> } })}</td>
                            <td><input type="checkbox" aria-label="Select" prop:checked=move || selected.with(|s| s.contains(&rid)) on:change=move |e| { let on = event_target_checked(&e); let id = rid2.clone(); selected.update(|s| { s.retain(|x| *x != id); if on { s.push(id); } }); }/></td>
                            <td><a href=format!("/evaluation_results/{}", s(&r, "id"))><b>{name.clone()}</b></a></td>
                            <td>{r["version"].as_u64().unwrap_or(1)}</td>
                            <td>{averages(&r)}</td>
                            <td>{dom::date(&r["runDate"])}</td>
                            <td><div class="row wrap" style="gap:4px">{names(&r).into_iter().map(|n| view! { <span class="chip">{n}</span> }).collect_view()}</div></td>
                            <td><a class="chip run" href=format!("/dataset_rows/{}", s(&r, "datasetId"))>{s(&r, "datasetName")}</a></td>
                            <td>{status(&r)}</td>
                        </tr>
                        {move || open.with(|o| o.contains(&n1)).then(|| view! {
                            <tr><td></td><td colspan="8" style="padding:0 0 10px">
                                <table><thead><tr><th>"Version"</th><th>"Last Run"</th><th>"Average Metrics"</th><th>"Status"</th></tr></thead><tbody>
                                    {versions.iter().map(|v| view! { <tr><td><a href=format!("/evaluation_results/{}", s(v, "id"))>{format!("Version {}", v["version"].as_u64().unwrap_or(1))}</a></td><td>{dom::date(&v["runDate"])}</td><td>{averages(v)}</td><td>{status(v)}</td></tr> }).collect_view()}
                                </tbody></table>
                            </td></tr>
                        })}
                    }
                }).collect_view()}
            </tbody></table></div> }.into_any()
        })}
        <Pager page=page total=total size=PAGE/>
        {move || creating.get().then(|| view! { <CreateEvaluation on_close=move |saved: bool| { creating.set(false); if saved { l.reload(); } }/> })}
    }
}

// ------------------------------------------------------------------ creation

/// Check boxes of `(id, label, detail)` items.
fn checklist(items: Vec<(String, String, String)>, chosen: RwSignal<Vec<String>>) -> impl IntoView {
    view! { <div class="col" style="gap:6px">{items.into_iter().map(|(id, l, d)| { let (a, b) = (id.clone(), id); view! {
        <label class="chk"><input type="checkbox" prop:checked=move || chosen.with(|c| c.contains(&a)) on:change=move |e| { let on = event_target_checked(&e); let b = b.clone(); chosen.update(|c| { c.retain(|x| *x != b); if on { c.push(b); } }); }/><span>{l}</span>{(!d.is_empty()).then(|| view! { <span class="small muted">{d}</span> })}</label>
    } }).collect_view()}</div> }
}

#[component]
fn CreateEvaluation(#[prop(into)] on_close: Callback<bool>) -> impl IntoView {
    let t = toasts();
    let datasets = Loader::new(|| "/datasets".into());
    let flows = Loader::new(|| "/chatflows?type=AGENTFLOW".into());
    let checks = Loader::new(|| "/evaluators".into());
    let nodes = Loader::new(|| "/nodes".into());
    let catalog = StoredValue::new(Vec::<Value>::new());
    Effect::new(move |_| {
        if nodes.data.with(Option::is_some) {
            catalog.set_value(nodes.rows());
        }
    });
    let step = RwSignal::new(0usize);
    let name = RwSignal::new(String::new());
    let dataset = RwSignal::new(String::new());
    let together = RwSignal::new(false);
    let chosen_flows = RwSignal::new(Vec::<String>::new());
    let simple = RwSignal::new(Vec::<String>::new());
    let graded = RwSignal::new(false);
    let graders = RwSignal::new(Vec::<String>::new());
    let model = model_form(&Value::Null);
    let busy = RwSignal::new(false);
    let of_kind = move |llm: bool| -> Vec<(String, String, String)> {
        checks
            .rows()
            .iter()
            .filter(|e| (s(e, "type") == "llm") == llm)
            .map(|e| (s(e, "id"), s(e, "name"), super::evaluators::summary(e)))
            .collect()
    };
    let can_go = move || match step.get() {
        0 => {
            !name.with(|n| n.trim().is_empty())
                && !dataset.with(String::is_empty)
                && chosen_flows.with(|f| !f.is_empty())
        }
        1 => simple.with(|v| !v.is_empty()),
        _ => !graded.get() || graders.with(|g| !g.is_empty()),
    };
    let start = move |_| {
        if !can_go() {
            t.error("Fill all the mandatory fields");
            return;
        }
        let ds = dataset.get_untracked();
        let ds_name = datasets
            .rows()
            .iter()
            .find(|d| s(d, "id") == ds)
            .map(|d| s(d, "name"))
            .unwrap_or_default();
        let ids = chosen_flows.get_untracked();
        let flow_names: Vec<String> = ids
            .iter()
            .map(|i| {
                flows
                    .rows()
                    .iter()
                    .find(|f| s(f, "id") == *i)
                    .map(|f| s(f, "name"))
                    .unwrap_or_default()
            })
            .collect();
        let mut body = json!({
            "name": name.get_untracked().trim(), "datasetId": ds, "datasetName": ds_name,
            "chatflowId": ids, "chatflowName": flow_names, "chatflowType": ["Agentflow v2"],
            "selectedSimpleEvaluators": simple.get_untracked(), "datasetAsOneConversation": together.get_untracked(),
            "evaluationType": "benchmarking",
        });
        if graded.get_untracked() {
            let (m, missing) = model_of(model, catalog);
            if m.is_null() || !missing.is_empty() {
                t.error(if m.is_null() {
                    "Select the model that grades the answers".to_string()
                } else {
                    format!("Fill {} of the model", missing.join(", "))
                });
                return;
            }
            body["evaluationType"] = json!("llm");
            body["selectedLLMEvaluators"] = json!(graders.get_untracked());
            body["llmConfig"] = m;
        }
        busy.set(true);
        api::spawn(async move {
            let r = api::post("/evaluations", body).await;
            busy.set(false);
            match r {
                Ok(_) => {
                    t.ok("The evaluation has started: its results appear when it is completed");
                    on_close.run(true);
                }
                Err(e) => t.error(format!("Failed to start the Evaluation: {e}")),
            }
        });
    };
    let steps = ["Datasets", "Evaluators", "LLM Graded Metrics"];
    view! {
        <Dialog title="New Evaluation" size="lg" on_close=move |()| on_close.run(false) footer=move || view! {
            <button class="btn text" on:click=move |_| on_close.run(false)>"Cancel"</button>
            <Show when=move || step.get() != 0><button class="btn outline" on:click=move |_| step.update(|s| *s -= 1)>"Back"</button></Show>
            {move || if step.get() < 2 {
                view! { <button class="btn primary" disabled=move || !can_go() on:click=move |_| step.update(|s| *s += 1)>"Next"</button> }.into_any()
            } else {
                view! { <button class="btn primary" disabled=move || busy.get() || !can_go() on:click=start>{icon("play")}"Start Evaluation"</button> }.into_any()
            }}
        }>
            <div class="tabs" role="list">{steps.iter().enumerate().map(|(i, l)| view! { <button type="button" role="listitem" class:on=move || step.get() == i disabled=move || step.get() < i on:click=move |_| step.set(i)>{format!("{}. {l}", i + 1)}</button> }).collect_view()}</div>
            {move || match step.get() {
                0 => view! {
                    <Field label="Name" required=true><Text value=name/></Field>
                    <div class="field"><span class="lbl">"Dataset"<span class="req">" *"</span></span>
                        <select class="input" aria-label="Dataset" on:change=move |e| dataset.set(event_target_value(&e))>
                            <option value="" selected=move || dataset.with(String::is_empty)>"Select dataset to be tested on flows"</option>
                            {move || datasets.rows().into_iter().map(|d| { let id = s(&d, "id"); let id2 = id.clone(); view! { <option value=id selected=move || dataset.get() == id2>{format!("{} ({} rows)", s(&d, "name"), d["rowCount"].as_u64().unwrap_or(0))}</option> } }).collect_view()}
                        </select>
                        {move || (datasets.data.with(Option::is_some) && datasets.rows().is_empty()).then(|| view! { <span class="small muted">"No dataset yet: create one in Datasets."</span> })}
                    </div>
                    <div class="row"><Switch checked=together on_change=move |v| together.set(v) label="Treat all dataset rows as one conversation ?"/><span>"Treat all dataset rows as one conversation ?"</span></div>
                    <span class="small muted">"The rows then share one session: each question sees the previous answers."</span>
                    <div class="field"><span class="lbl">"Flow type"</span><div><span class="chip run">"Agentflow v2"</span></div><span class="small muted">"VibeFlow evaluates the agentflows."</span></div>
                    <div class="field"><span class="lbl">"Select your flows to Evaluate"<span class="req">" *"</span></span>
                        {move || { let items: Vec<_> = flows.rows().iter().map(|f| (s(f, "id"), s(f, "name"), String::new())).collect(); if flows.data.with(Option::is_some) && items.is_empty() { view! { <span class="small muted">"No agentflow yet."</span> }.into_any() } else { checklist(items, chosen_flows).into_any() } }}
                    </div>
                }.into_any(),
                1 => view! {
                    <div class="field"><span class="lbl">"Select the Evaluators"<span class="req">" *"</span></span>
                        {move || { let items = of_kind(false); if checks.data.with(Option::is_some) && items.is_empty() { view! { <span class="small muted">"No evaluator yet: create one in Evaluators."</span> }.into_any() } else { checklist(items, simple).into_any() } }}
                    </div>
                    <div class="alert info"><span>"Measured for every answer: the latency of the prediction, of the flow and of its models, the tokens of each model and their cost when the price of the model is known."</span></div>
                }.into_any(),
                _ => view! {
                    <div class="row"><Switch checked=graded on_change=move |v| graded.set(v) label="Grade flows using an LLM"/><span>"Grade flows using an LLM"</span></div>
                    <Show when=move || graded.get()>
                        <div class="field"><span class="lbl">"Select Model"<span class="req">" *"</span></span>
                            {move || if nodes.data.with(Option::is_some) { view! { <ModelPick form=model catalog=catalog source="/evaluations/models"/> }.into_any() } else { nodes.state().unwrap_or_else(|| ().into_any()) }}
                        </div>
                        <div class="field"><span class="lbl">"Select Evaluators (LLM)"<span class="req">" *"</span></span>
                            {move || { let items = of_kind(true); if items.is_empty() { view! { <span class="small muted">"No evaluator of type LLM based Grading yet."</span> }.into_any() } else { checklist(items, graders).into_any() } }}
                        </div>
                    </Show>
                    <Show when=move || !graded.get()><p class="muted">"This step is optional: without it, only the evaluators of the previous step check the answers."</p></Show>
                }.into_any(),
            }}
        </Dialog>
    }
}

// ------------------------------------------------------------------ charts

fn slot(i: usize) -> String {
    format!("var(--s{})", i % SLOTS + 1)
}

fn legend(series: &[String]) -> impl IntoView + use<> {
    (series.len() > 1).then(|| view! { <div class="row wrap legend">{series.iter().enumerate().map(|(i, n)| view! { <span class="row" style="gap:5px"><i style=format!("background:{}", slot(i))></i>{n.clone()}</span> }).collect_view()}</div> })
}

const W: f64 = 460.0;
const H: f64 = 190.0;
const L: f64 = 48.0;
const R: f64 = 10.0;
const T: f64 = 10.0;
const B: f64 = 24.0;

fn axis(max: f64, unit: &'static str) -> impl IntoView + use<> {
    let ticks = [0.0, 0.5, 1.0];
    view! { {ticks.iter().map(|f| { let y = T + (H - T - B) * (1.0 - f); let v = max * f; let text = match unit { "ms" => ms(v), "%" => format!("{v:.0}%"), _ => format!("{v:.0}") }; view! {
        <line x1=L.to_string() x2=(W - R).to_string() y1=y.to_string() y2=y.to_string() class="grid"/>
        <text x=(L - 6.0).to_string() y=(y + 4.0).to_string() text-anchor="end" class="tick">{text}</text>
    } }).collect_view()} }
}

/// One bar per flow (pass rate).
fn bars(
    title: &'static str,
    values: Vec<(String, f64)>,
    max: f64,
    unit: &'static str,
) -> impl IntoView {
    let n = values.len().max(1) as f64;
    let band = (W - L - R) / n;
    let width = (band * 0.6).min(56.0);
    let base = H - B;
    let names: Vec<String> = values.iter().map(|v| v.0.clone()).collect();
    view! {
        <div class="card chart"><b>{title}</b>{legend(&names)}
            <svg viewBox=format!("0 0 {W} {H}") role="img" aria-label=title>
                {axis(max, unit)}
                {values.into_iter().enumerate().map(|(i, (name, v))| {
                    let h = if max > 0.0 { (H - T - B) * v / max } else { 0.0 };
                    let x = L + band * i as f64 + (band - width) / 2.0;
                    let label = format!("{name}: {v:.1}{unit}");
                    view! {
                        <path d=format!("M{x},{base}v{}q0,-4 4,-4h{}q4,0 4,4v{}z", -(h - 4.0).max(0.0), width - 8.0, (h - 4.0).max(0.0)) fill=slot(i)><title>{label.clone()}</title></path>
                        <text x=(x + width / 2.0).to_string() y=(base - h - 4.0).to_string() text-anchor="middle" class="val">{format!("{v:.0}{unit}")}</text>
                        <text x=(x + width / 2.0).to_string() y=(H - 6.0).to_string() text-anchor="middle" class="tick">{name.chars().take(14).collect::<String>()}</text>
                    }
                }).collect_view()}
            </svg>
        </div>
    }
}

/// One line per flow, a point per dataset row.
fn lines(
    title: &'static str,
    series: Vec<(String, Vec<Option<f64>>)>,
    unit: &'static str,
) -> impl IntoView {
    let count = series.iter().map(|s| s.1.len()).max().unwrap_or(0);
    let max = series
        .iter()
        .flat_map(|s| s.1.iter().flatten())
        .fold(0f64, |a, b| a.max(*b))
        .max(1.0);
    let x = move |i: usize| {
        if count <= 1 {
            (L + W - R) / 2.0
        } else {
            L + (W - L - R) * i as f64 / (count - 1) as f64
        }
    };
    let y = move |v: f64| T + (H - T - B) * (1.0 - v / max);
    let names: Vec<String> = series.iter().map(|s| s.0.clone()).collect();
    view! {
        <div class="card chart"><b>{title}</b>{legend(&names)}
            <svg viewBox=format!("0 0 {W} {H}") role="img" aria-label=title>
                {axis(max, unit)}
                <text x=((L + W - R) / 2.0).to_string() y=(H - 6.0).to_string() text-anchor="middle" class="tick">"Dataset rows"</text>
                {series.into_iter().enumerate().map(|(si, (name, pts))| {
                    let path: String = pts.iter().enumerate().filter_map(|(i, v)| v.map(|v| format!("{},{}", x(i), y(v)))).collect::<Vec<_>>().join(" ");
                    view! {
                        <polyline points=path fill="none" stroke=slot(si) stroke-width="2" stroke-linejoin="round"/>
                        {pts.into_iter().enumerate().filter_map(|(i, v)| v.map(|v| (i, v))).map(|(i, v)| { let tip = format!("{name}, row {}: {}", i + 1, if unit == "ms" { ms(v) } else { format!("{v:.0} {unit}") }); view! {
                            <circle cx=x(i).to_string() cy=y(v).to_string() r="4" fill=slot(si) class="pt"/>
                            <circle cx=x(i).to_string() cy=y(v).to_string() r="10" fill="transparent"><title>{tip}</title></circle>
                        } }).collect_view()}
                    }
                }).collect_view()}
            </svg>
        </div>
    }
}

// ------------------------------------------------------------------ results

fn result_chip(r: &Value) -> impl IntoView + use<> {
    let class = match r["result"].as_str() {
        Some("Pass") => "chip ok",
        Some("Fail") => "chip bad",
        _ => "chip warn",
    };
    view! { <span class=class title=s(r, "result")>{format!("{}: {}", s(r, "name"), s(r, "result"))}</span> }
}

/// What a check compared, in a few words.
fn check_text(r: &Value) -> String {
    match s(r, "type").as_str() {
        "text" => format!("{} \"{}\"", label(TEXT, &s(r, "operator")), s(r, "value")),
        "json" => label(JSON_CHECKS, &s(r, "operator")),
        "numeric" => {
            let actual = num(&r["actual"])
                .map(|a| format!(" (measured: {a})"))
                .unwrap_or_default();
            format!(
                "{} {} {}{actual}",
                label(METRICS, &s(r, "measure")),
                operator_label(&s(r, "operator")).to_lowercase(),
                s(r, "value")
            )
        }
        _ => String::new(),
    }
}

fn grade_text(v: &Value) -> String {
    v.as_object()
        .map(|o| {
            o.iter()
                .map(|(k, v)| {
                    format!(
                        "{k}: {}",
                        v.as_str().map_or_else(|| v.to_string(), str::to_string)
                    )
                })
                .collect::<Vec<_>>()
                .join(" · ")
        })
        .unwrap_or_default()
}

fn metrics_line(m: &Value) -> String {
    let mut parts = vec![];
    if let Some(l) = num(&m["apiLatency"]) {
        parts.push(ms(l));
    }
    if let Some(t) = num(&m["totalTokens"]) {
        parts.push(format!("{t:.0} tokens"));
    }
    if let Some(c) = num(&m["totalCost"]) {
        parts.push(money(c));
    }
    parts.join(" · ")
}

struct Run {
    run: Value,
    flow: usize,
    name: String,
}

#[component]
pub fn EvaluationResult() -> impl IntoView {
    let t = toasts();
    let nav = StoredValue::new(use_navigate());
    let params = use_params_map();
    let id = Memo::new(move |_| params.with(|p| p.get("id").unwrap_or_default()));
    let l = Loader::new(move || format!("/evaluations/{}", id.get()));
    let outdated = Loader::new(move || format!("/evaluations/is-outdated/{}", id.get()));
    let charts = RwSignal::new(true);
    let drawer = RwSignal::new(None::<StoredValue<Run>>);
    let versions = RwSignal::new(false);
    // A running evaluation is read again until it ends.
    Effect::new(move |_| {
        if l.data
            .with(|d| d.as_ref().is_some_and(|d| d["status"] == "pending"))
        {
            dom::timeout(3000, move || {
                if l.data.try_get_untracked().is_some() {
                    l.reload();
                    outdated.reload();
                }
            });
        }
    });
    let blocked = move || {
        outdated.data.with(|d| {
            d.as_ref()
                .is_some_and(|d| d["errors"].as_array().is_some_and(|e| !e.is_empty()))
        })
    };
    let rerun = move |_| {
        let e = l.data.get_untracked().unwrap_or_default();
        let id = s(&e, "id");
        confirm().ask(
            "Re-run",
            format!("Initiate Rerun for Evaluation {}?", s(&e, "name")),
            "Re-run",
            move || {
                let id = id.clone();
                api::spawn(async move {
                    match api::post(&format!("/evaluations/run-again/{id}"), json!({})).await {
                        Ok(v) => {
                            t.ok("The evaluation runs again: this is a new version");
                            nav.with_value(|n| {
                                n(
                                    &format!("/evaluation_results/{}", s(&v, "id")),
                                    Default::default(),
                                )
                            });
                        }
                        Err(e) => t.error(format!("Failed to re-run the Evaluation: {e}")),
                    }
                });
            },
        );
    };
    view! {
        {move || l.state().unwrap_or_else(|| {
            let e = l.data.get().unwrap_or_default();
            let flows = names(&e);
            let avg = parsed(&e["average_metrics"]);
            let runs: Vec<Value> = e["rows"].as_array().cloned().unwrap_or_default();
            let version = (e["versionCount"].as_u64().unwrap_or(1) > 1).then(|| format!("Version: {}/{}", e["versionNo"], e["versionCount"]));
            let pending = s(&e, "status") == "pending";
            let error = (s(&e, "status") == "error").then(|| s(&avg, "error")).filter(|m| !m.is_empty());
            // Per flow: pass rate, then per row latency and tokens.
            let shown = flows.len().min(SLOTS);
            let chart_flows = flows.clone();
            let mut pass = vec![(0u64, 0u64); shown];
            let mut latency: Vec<Vec<Option<f64>>> = vec![vec![]; shown];
            let mut tokens: Vec<Vec<Option<f64>>> = vec![vec![]; shown];
            for r in &runs {
                let (m, c) = (parsed(&r["metrics"]), parsed(&r["evaluators"]));
                for f in 0..shown {
                    latency[f].push(num(&m[f]["apiLatency"]));
                    tokens[f].push(num(&m[f]["totalTokens"]));
                    for x in c[f].as_array().into_iter().flatten() {
                        pass[f].1 += 1;
                        if x["result"] == "Pass" { pass[f].0 += 1; }
                    }
                }
            }
            let checked = pass.iter().any(|p| p.1 > 0);
            let pass_bars: Vec<(String, f64)> = flows.iter().take(shown).zip(&pass).map(|(n, p)| (n.clone(), if p.1 == 0 { 0.0 } else { p.0 as f64 * 100.0 / p.1 as f64 })).collect();
            let with_tokens = tokens.iter().flatten().any(Option::is_some);
            let cards: Vec<(&str, String)> = [
                Some(("Total Runs", avg["totalRuns"].as_u64().unwrap_or(0).to_string())),
                num(&avg["passPcnt"]).filter(|p| *p >= 0.0).map(|p| ("Pass Rate", format!("{p}%"))),
                num(&avg["passPcnt"]).filter(|p| *p >= 0.0).map(|_| ("Pass / Fail / Error", format!("{} / {} / {}", avg["passCount"], avg["failCount"], avg["errorCount"]))),
                num(&avg["averageLatency"]).map(|v| ("Average Latency", ms(v))),
                num(&avg["totalCost"]).map(|v| ("Total Cost", money(v))),
            ].into_iter().flatten().collect();
            view! {
                <div class="vh">
                    <a class="ib" href="/evaluations" aria-label="Evaluations" title="Evaluations">{icon("back")}</a>
                    <div class="grow"><h1 class="row wrap">{s(&e, "name")}{version.map(|v| view! { <span class="chip run">{v}</span> })}{status(&e)}</h1>
                        <p class="muted">{format!("{} · dataset {} · {}", dom::date(&e["runDate"]), s(&e, "datasetName"), if s(&e, "evaluationType") == "llm" { "graded by a model" } else { "benchmarking" })}</p></div>
                    <button class="btn outline" on:click=move |_| { l.reload(); outdated.reload(); }>{icon("refresh")}"Refresh"</button>
                    <button class="btn outline" on:click=move |_| charts.update(|c| *c = !*c)>{icon("gauge")}{move || if charts.get() { "Hide Charts" } else { "Show Charts" }}</button>
                    <button class="btn outline" on:click=move |_| versions.set(true)>{icon("clock")}"Version history"</button>
                    <button hidden=denied("evaluations:run,evaluations:create") class="btn primary" disabled=move || blocked() || pending on:click=rerun>{icon("repeat")}"Re-run Evaluation"</button>
                </div>
                {pending.then(|| view! { <div class="alert info"><span class="spin" style="width:16px;height:16px"></span><span>"The evaluation is running: this page is read again every few seconds."</span></div> })}
                {error.map(|m| view! { <div class="alert bad"><span>{m}</span></div> })}
                {move || outdated.data.get().filter(|o| o["isOutdated"] == true).map(|o| {
                    let errors: Vec<String> = o["errors"].as_array().into_iter().flatten().map(|x| s(x, "message")).collect();
                    view! { <div class="alert col" style="align-items:flex-start;margin-bottom:14px">
                        {if errors.is_empty() {
                            view! {
                                <b>"The following items are outdated, re-run the evaluation for the latest results."</b>
                                <div class="row wrap">
                                    {o["dataset"].is_object().then(|| view! { <a class="chip run" href=format!("/dataset_rows/{}", s(&o["dataset"], "id")) target="_blank">{format!("Dataset: {}", s(&o["dataset"], "name"))}</a> })}
                                    {o["chatflows"].as_array().into_iter().flatten().map(|f| view! { <a class="chip run" href=format!("/v2/agentcanvas/{}", s(f, "id")) target="_blank">{format!("Flow: {}", s(f, "name"))}</a> }).collect_view()}
                                </div>
                            }.into_any()
                        } else {
                            view! { <b>"This evaluation cannot run again:"</b><ul style="margin:0">{errors.into_iter().map(|m| view! { <li>{m}</li> }).collect_view()}</ul> }.into_any()
                        }}
                    </div> }
                })}
                <div class="cards" style="grid-template-columns:repeat(auto-fill,minmax(170px,1fr));margin-bottom:16px">
                    {cards.into_iter().map(|(k, v)| view! { <div class="card" style="min-height:0;gap:4px"><span class="small muted">{k}</span><b style="font-size:1.35rem;color:var(--heading)">{v}</b></div> }).collect_view()}
                </div>
                <div hidden=move || !charts.get() || runs_empty(l)>
                    <div class="cards" style="grid-template-columns:repeat(auto-fill,minmax(330px,1fr));margin-bottom:16px">
                        {checked.then(|| bars("Pass rate by flow", pass_bars, 100.0, "%"))}
                        {lines("Latency", chart_flows.iter().take(shown).cloned().zip(latency).collect(), "ms")}
                        {with_tokens.then(|| lines("Tokens", chart_flows.iter().take(shown).cloned().zip(tokens).collect(), "tokens"))}
                    </div>
                    {(flows.len() > SLOTS).then(|| view! { <p class="small muted">{format!("The charts show the first {SLOTS} flows; the table shows them all.")}</p> })}
                </div>
                {if runs.is_empty() {
                    view! { <Empty icon_name="list" text=if pending { "No result yet" } else { "No result" }/> }.into_any()
                } else { view! {
                    <div class="tw"><table><thead><tr><th>"Input"</th><th>"Expected Output"</th>{flows.iter().map(|f| view! { <th>{f.clone()}</th> }).collect_view()}</tr></thead><tbody>
                        {runs.into_iter().map(|r| {
                            let (actual, metrics, checks, grades, errors) = (parsed(&r["actualOutput"]), parsed(&r["metrics"]), parsed(&r["evaluators"]), parsed(&r["llmEvaluators"]), parsed(&r["errors"]));
                            view! { <tr>
                                <td style="max-width:220px;overflow-wrap:anywhere;white-space:pre-wrap">{s(&r, "input")}</td>
                                <td style="max-width:220px;overflow-wrap:anywhere;white-space:pre-wrap" class="muted">{s(&r, "expectedOutput")}</td>
                                {flows.iter().enumerate().map(|(f, name)| {
                                    let run = StoredValue::new(Run { run: r.clone(), flow: f, name: name.clone() });
                                    let err = errors[f].as_str().unwrap_or("").to_string();
                                    let text = actual[f].as_str().unwrap_or("").to_string();
                                    view! { <td style="min-width:220px;max-width:360px;vertical-align:top;cursor:pointer" title="Show the details" on:click=move |_| drawer.set(Some(run))>
                                        <div class="col" style="gap:6px">
                                            {(!err.is_empty()).then(|| view! { <span class="chip bad" style="white-space:normal">{err.clone()}</span> })}
                                            <div style="overflow-wrap:anywhere;white-space:pre-wrap;max-height:9em;overflow:hidden">{text}</div>
                                            <div class="row wrap" style="gap:4px">{checks[f].as_array().into_iter().flatten().map(result_chip).collect_view()}</div>
                                            {grades[f].as_object().filter(|g| !g.is_empty()).map(|g| view! { <div class="col" style="gap:2px">{g.iter().map(|(k, v)| view! { <span class="small"><b>{k.clone()}</b>" "{if v["error"].is_string() { s(v, "error") } else { grade_text(v) }}</span> }).collect_view()}</div> })}
                                            <span class="small muted">{metrics_line(&metrics[f])}</span>
                                        </div>
                                    </td> }
                                }).collect_view()}
                            </tr> }
                        }).collect_view()}
                    </tbody></table></div>
                }.into_any() }}
            }.into_any()
        })}
        {move || drawer.get().map(|r| view! { <RunDrawer run=r on_close=move |()| drawer.set(None)/> })}
        {move || versions.get().then(|| view! { <Versions id=id.get_untracked() on_close=move |()| versions.set(false)/> })}
    }
}

fn runs_empty(l: Loader) -> bool {
    l.data.with(|d| {
        d.as_ref()
            .is_none_or(|d| d["rows"].as_array().is_none_or(Vec::is_empty))
    })
}

#[component]
fn Drawer(
    #[prop(into)] title: String,
    #[prop(into)] on_close: Callback<()>,
    children: Children,
) -> impl IntoView {
    let label = title.clone();
    view! {
        <div class="mask aside" on:click=move |e| if e.target() == e.current_target() { on_close.run(()) } on:keydown=move |e| if e.key() == "Escape" { on_close.run(()) }>
            <div class="drawer" role="dialog" aria-modal="true" aria-label=label tabindex="-1">
                <header><h2 class="grow ellipsis">{title}</h2><button class="ib" aria-label="Close" on:click=move |_| on_close.run(())>{icon("x")}</button></header>
                <section>{children()}</section>
            </div>
        </div>
    }
}

#[component]
fn RunDrawer(run: StoredValue<Run>, #[prop(into)] on_close: Callback<()>) -> impl IntoView {
    let (r, f, name) = run.with_value(|x| (x.run.clone(), x.flow, x.name.clone()));
    let m = parsed(&r["metrics"])[f].clone();
    let actual = parsed(&r["actualOutput"])[f]
        .as_str()
        .unwrap_or("")
        .to_string();
    let error = parsed(&r["errors"])[f].as_str().unwrap_or("").to_string();
    let checks = parsed(&r["evaluators"])[f]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let grades = parsed(&r["llmEvaluators"])[f]
        .as_object()
        .cloned()
        .unwrap_or_default();
    let nodes = m["nested_metrics"].as_array().cloned().unwrap_or_default();
    let kv: Vec<(&str, String)> = [
        ("Total API Latency", num(&m["apiLatency"]).map(ms)),
        ("Chatflow Latency", num(&m["chain"]).map(ms)),
        ("LLM Latency", num(&m["llm"]).map(ms)),
        (
            "Prompt Tokens",
            num(&m["promptTokens"]).map(|v| format!("{v:.0}")),
        ),
        (
            "Completion Tokens",
            num(&m["completionTokens"]).map(|v| format!("{v:.0}")),
        ),
        (
            "Total Tokens",
            num(&m["totalTokens"]).map(|v| format!("{v:.0}")),
        ),
        ("Total Cost", num(&m["totalCost"]).map(money)),
    ]
    .into_iter()
    .filter_map(|(k, v)| v.map(|v| (k, v)))
    .collect();
    let (input, expected) = (s(&r, "input"), s(&r, "expectedOutput"));
    view! {
        <Drawer title=name on_close=on_close>
            <Field label="Input"><div style="white-space:pre-wrap;overflow-wrap:anywhere">{input}</div></Field>
            <Field label="Expected Output"><div style="white-space:pre-wrap;overflow-wrap:anywhere">{expected}</div></Field>
            <Field label="Actual Output"><div style="white-space:pre-wrap;overflow-wrap:anywhere">{actual}</div></Field>
            {(!error.is_empty()).then(|| view! { <div class="alert bad"><span>{error}</span></div> })}
            <div class="kv">{kv.into_iter().map(|(k, v)| view! { <span class="muted">{k}</span><span>{v}</span> }).collect_view()}</div>
            {(!nodes.is_empty()).then(|| view! {
                <b>"Models of the flow"</b>
                <div class="tw"><table><thead><tr><th>"Node"</th><th>"Model"</th><th>"Latency"</th><th>"Tokens (prompt / completion / total)"</th><th>"Cost"</th></tr></thead><tbody>
                    {nodes.iter().map(|n| view! { <tr><td>{s(n, "nodeLabel")}</td><td>{s(n, "provider")}<br/><span class="small muted">{s(n, "model")}</span></td><td>{num(&n["latency"]).map(ms).unwrap_or_default()}</td>
                        <td>{if n["totalTokens"].is_null() { String::new() } else { format!("{} / {} / {}", n["promptTokens"], n["completionTokens"], n["totalTokens"]) }}</td>
                        <td>{num(&n["totalCost"]).map(money).unwrap_or_default()}</td></tr> }).collect_view()}
                </tbody></table></div>
            })}
            {(!checks.is_empty()).then(|| view! {
                <b>"Evaluators"</b>
                <div class="col" style="gap:8px">{checks.iter().map(|c| view! { <div class="row wrap">{result_chip(c)}<span class="small muted">{check_text(c)}</span></div> }).collect_view()}</div>
            })}
            {(!grades.is_empty()).then(|| view! {
                <b>"Graded by the model"</b>
                <div class="col" style="gap:8px">{grades.iter().map(|(k, v)| view! { <div><b>{k.clone()}</b><div class="kv" style="margin-top:4px">{v.as_object().into_iter().flatten().map(|(f, x)| view! { <span class="muted">{f.clone()}</span><span style="overflow-wrap:anywhere">{x.as_str().map_or_else(|| x.to_string(), str::to_string)}</span> }).collect_view()}</div></div> }).collect_view()}</div>
            })}
        </Drawer>
    }
}

#[component]
fn Versions(id: String, #[prop(into)] on_close: Callback<()>) -> impl IntoView {
    let l = Loader::new(move || format!("/evaluations/versions/{id}"));
    view! {
        <Drawer title="Version history" on_close=on_close>
            {move || l.state().unwrap_or_else(|| {
                let list = l.data.get().and_then(|d| d["versions"].as_array().cloned()).unwrap_or_default();
                view! { <div class="col" style="gap:8px">{list.into_iter().rev().map(|v| view! {
                    <div class="row"><a class="btn outline sm" href=format!("/evaluation_results/{}", s(&v, "id")) on:click=move |_| on_close.run(())>{format!("Version {}", v["version"])}</a><span class="grow muted">{dom::date(&v["runDate"])}</span>{status_chip(&s(&v, "status").to_uppercase())}</div>
                }).collect_view()}</div> }.into_any()
            })}
        </Drawer>
    }
}
