//! Evaluations: the rows of a dataset run on agentflows, measured and checked
//! (`FONCTIONNALITES/14_EVALUATIONS.md`, VF-ADR-30).
//!
//! The flows are run inside the server (no HTTP call to itself), one row after the
//! other, as internal predictions of type `EVALUATION`: a flow protected by an API key
//! needs no key here. The run goes on in the background; the evaluation stays
//! `pending` until it ends `completed` or `error`.

use crate::auth::User;
use crate::crud::{Qs, deleted, owned, paging, required};
use crate::error::{ApiError, ApiResult};
use crate::evaluators;
use crate::observe::trace::{model_of, node_inputs};
use crate::predict::{Prediction, run_prediction};
use crate::state::{AppState, obj};
use axum::Json;
use axum::extract::{Path, Query as Params, State};
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::sync::LazyLock;
use std::time::Instant;
use vibeflow_db::{Cond, Query, json_col, schema, str_col};

const FLOW_TYPE: &str = "Agentflow v2";
const INTERRUPTED: &str = "The server stopped before the end of the evaluation";

type Prices = HashMap<String, HashMap<String, (f64, f64)>>;

/// Prices per token of the chat models (`assets/models/prices.json`, see NOTICE).
static PRICES: LazyLock<Prices> = LazyLock::new(|| {
    let raw: HashMap<String, HashMap<String, Vec<f64>>> =
        serde_json::from_str(include_str!("../../../../assets/models/prices.json"))
            .unwrap_or_default();
    raw.into_iter()
        .map(|(p, models)| {
            let models = models
                .into_iter()
                .filter_map(|(m, c)| Some((m, (*c.first()?, *c.get(1)?))))
                .collect();
            (p, models)
        })
        .collect()
});

/// Names of the models of a provider that have a price.
pub fn priced_models(provider: &str) -> Vec<String> {
    let mut v: Vec<String> = PRICES
        .get(provider)
        .map(|m| m.keys().cloned().collect())
        .unwrap_or_default();
    v.sort();
    v
}

/// Text columns that hold JSON (`chatflowId`, `additionalConfig`, …).
fn parsed(r: &Map<String, Value>, k: &str) -> Value {
    json_col(r, k).unwrap_or(Value::Null)
}

fn strings(v: &Value) -> Vec<String> {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|x| x.as_str().map(str::to_string))
        .collect()
}

/// A list given as a JSON array or as its text (`JSON.stringify` of the original client).
fn list_of(b: &Map<String, Value>, k: &str) -> Result<Vec<String>, ApiError> {
    let bad = || ApiError::bad_request(format!("{k} must be a valid array"));
    match b.get(k) {
        None | Some(Value::Null) => Ok(vec![]),
        Some(Value::String(s)) => serde_json::from_str::<Value>(s)
            .ok()
            .filter(Value::is_array)
            .map(|v| strings(&v))
            .ok_or_else(bad),
        Some(v @ Value::Array(_)) => Ok(strings(v)),
        Some(_) => Err(bad()),
    }
}

/// Model, name and credential of the grading model, as saved in `additionalConfig.llmConfig`.
fn grading_model(b: &Map<String, Value>) -> Value {
    let picked = b.get("llmConfig").filter(|v| v.is_object());
    let text = |v: Option<&Value>| v.and_then(Value::as_str).unwrap_or("").trim().to_string();
    // The fields of the original client first, then the model picked in VibeFlow.
    let first = |a: String, b: String| if a.is_empty() { b } else { a };
    let llm = first(text(b.get("llm")), text(picked.and_then(|p| p.get("name"))));
    let mut config = picked
        .and_then(|p| p.get("config"))
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let model = first(
        text(b.get("model")),
        vibeflow_llm::providers::model_of(&config),
    );
    let credential = first(text(b.get("credentialId")), text(config.get("credential")));
    if !model.is_empty() && !config.contains_key("model") {
        config.insert("modelName".into(), json!(model));
    }
    if !credential.is_empty() {
        config.insert("credential".into(), json!(credential));
    }
    json!({"llm": llm, "model": model, "credentialId": credential, "config": config})
}

pub async fn create(
    State(s): State<AppState>,
    user: User,
    Json(b): Json<Map<String, Value>>,
) -> ApiResult {
    user.need("evaluations:create")?;
    let name = required(&b, "name")?;
    let dataset_id = required(&b, "datasetId")?;
    let flows = list_of(&b, "chatflowId")?;
    let simple = list_of(&b, "selectedSimpleEvaluators")?;
    let graders = list_of(&b, "selectedLLMEvaluators")?;
    let types = list_of(&b, "chatflowType")?;
    let mut config = json!({
        "chatflowTypes": if types.is_empty() { vec![FLOW_TYPE.to_string()] } else { types },
        "datasetAsOneConversation": b.get("datasetAsOneConversation") == Some(&json!(true)),
        "simpleEvaluators": simple,
        "lLMEvaluators": graders,
    });
    if !graders.is_empty() {
        config["llmConfig"] = grading_model(&b);
    }
    let row = start(&s, &user, &name, &dataset_id, &flows, config).await?;
    Ok(Json(Value::Object(row)))
}

/// Checks the evaluation, saves it `pending` and runs it in the background.
async fn start(
    s: &AppState,
    user: &User,
    name: &str,
    dataset_id: &str,
    flows: &[String],
    config: Value,
) -> Result<Map<String, Value>, ApiError> {
    let dataset = owned(s, &schema::DATASET, user, dataset_id, "Dataset").await?;
    if flows.is_empty() {
        return Err(ApiError::bad_request(
            "Select at least one flow to evaluate",
        ));
    }
    let mut names = vec![];
    for id in flows {
        let f = owned(s, &schema::CHAT_FLOW, user, id, "Chatflow").await?;
        if str_col(&f, "type") != "AGENTFLOW" {
            return Err(ApiError::bad_request(
                "Only Agentflow V2 flows can be evaluated",
            ));
        }
        names.push(str_col(&f, "name").to_string());
    }
    for (key, llm) in [("simpleEvaluators", false), ("lLMEvaluators", true)] {
        for id in strings(&config[key]) {
            let e = evaluators::out(owned(s, &schema::EVALUATOR, user, &id, "Evaluator").await?);
            if (evaluators::kind(&e) == "llm") != llm {
                return Err(ApiError::bad_request(format!(
                    "The evaluator {} cannot be used here",
                    e["name"].as_str().unwrap_or("")
                )));
            }
        }
    }
    let graded = config.get("llmConfig").is_some();
    if graded {
        let m = &config["llmConfig"];
        if m["llm"].as_str().is_none_or(str::is_empty) {
            return Err(ApiError::bad_request(
                "Select the model that grades the answers",
            ));
        }
        if let Some(c) = m["credentialId"].as_str().filter(|c| !c.is_empty()) {
            owned(s, &schema::CREDENTIAL, user, c, "Credential").await?;
        }
    }
    let row =
        s.db.insert(
            &schema::EVALUATION,
            obj([
                ("name", json!(name)),
                ("chatflowId", json!(json!(flows).to_string())),
                ("chatflowName", json!(json!(names).to_string())),
                ("datasetId", json!(dataset_id)),
                ("datasetName", json!(str_col(&dataset, "name"))),
                ("additionalConfig", json!(config.to_string())),
                ("average_metrics", json!("{}")),
                ("status", json!("pending")),
                (
                    "evaluationType",
                    json!(if graded { "llm" } else { "benchmarking" }),
                ),
                ("workspaceId", json!(user.ws())),
            ]),
        )
        .await?;
    let (state, id) = (s.clone(), str_col(&row, "id").to_string());
    tokio::spawn(async move {
        state.own("evaluation", &id).await;
        if let Err(e) = run(&state, &id).await {
            tracing::warn!("evaluation {id}: {e}");
            finish(&state, &id, "error", json!({"error": e})).await;
        }
        state.disown("evaluation", &id).await;
    });
    Ok(row)
}

async fn finish(s: &AppState, id: &str, status: &str, metrics: Value) {
    let changes = obj([
        ("status", json!(status)),
        ("average_metrics", json!(metrics.to_string())),
    ]);
    if let Err(e) = s.db.update(&schema::EVALUATION, id, changes).await {
        tracing::warn!("evaluation {id}: {e}");
    }
}

/// Evaluations left `pending` by a stop of the server will never finish: they keep the totals of
/// the rows already run, with the reason of the stop. `only`: this one, else all of them.
pub async fn close_interrupted(db: &vibeflow_db::Db, only: Option<&str>) -> Result<(), String> {
    let q = Query::new()
        .eq("status", "pending")
        .eq_opt("id", only.map(String::from));
    let pending = db
        .find(&schema::EVALUATION, &q)
        .await
        .map_err(|e| e.to_string())?;
    for e in pending {
        let mut metrics = parsed(&e, "average_metrics");
        if !metrics.is_object() {
            metrics = json!({});
        }
        metrics["error"] = json!(INTERRUPTED);
        let changes = obj([
            ("status", json!("error")),
            ("average_metrics", json!(metrics.to_string())),
        ]);
        db.update(&schema::EVALUATION, str_col(&e, "id"), changes)
            .await
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn round(v: f64, digits: i32) -> f64 {
    let p = 10f64.powi(digits);
    (v * p).round() / p
}

/// Latencies, tokens and costs of one answer, with the detail of each model node.
/// The trace keeps only the messages given to a node: its model is read in the flow (`flow`, its
/// `flowData`).
pub fn metrics_of(answer: &Value, latency_ms: u64, prices: &Prices, flow: &Value) -> Value {
    let mut nested = vec![];
    let (mut prompt, mut completion, mut total, mut llm_ms) = (0u64, 0u64, 0u64, 0u64);
    let (mut prompt_cost, mut completion_cost, mut priced) = (0f64, 0f64, false);
    let mut usage = false;
    for n in answer["agentFlowExecutedData"]
        .as_array()
        .into_iter()
        .flatten()
    {
        let out = &n["data"]["output"];
        let (time, u) = (&out["timeMetadata"], &out["usageMetadata"]);
        if time.is_null() && u.is_null() {
            continue;
        }
        let delta = time["delta"].as_u64().unwrap_or(0);
        llm_ms += delta;
        let (provider, model) = match model_of(&n["data"]["input"]) {
            (p, _) if p.is_empty() => model_of(node_inputs(flow, &n["nodeId"])),
            found => found,
        };
        let mut m = json!({
            "nodeLabel": n["nodeLabel"], "nodeId": n["nodeId"],
            "provider": provider, "model": model, "latency": delta,
        });
        if u.is_object() {
            usage = true;
            let i = u["input_tokens"].as_u64().unwrap_or(0);
            let c = u["output_tokens"].as_u64().unwrap_or(0);
            let t = u["total_tokens"]
                .as_u64()
                .filter(|t| *t > 0)
                .unwrap_or(i + c);
            (prompt, completion, total) = (prompt + i, completion + c, total + t);
            m["promptTokens"] = json!(i);
            m["completionTokens"] = json!(c);
            m["totalTokens"] = json!(t);
            if let Some((pi, po)) = prices.get(&provider).and_then(|p| p.get(&model)) {
                let (a, b) = (i as f64 * pi, c as f64 * po);
                priced = true;
                prompt_cost += a;
                completion_cost += b;
                m["promptCost"] = json!(round(a, 8));
                m["completionCost"] = json!(round(b, 8));
                m["totalCost"] = json!(round(a + b, 8));
            }
        }
        nested.push(m);
    }
    // Inside the server, the latency of the call and the time of the flow are the same measure.
    let mut m = json!({"apiLatency": latency_ms, "chain": latency_ms});
    if !nested.is_empty() {
        m["llm"] = json!(llm_ms);
        if let [only] = nested.as_slice() {
            m["provider"] = only["provider"].clone();
            m["model"] = only["model"].clone();
        }
    }
    if usage {
        m["promptTokens"] = json!(prompt);
        m["completionTokens"] = json!(completion);
        m["totalTokens"] = json!(total);
    }
    if priced {
        m["promptCost"] = json!(round(prompt_cost, 8));
        m["completionCost"] = json!(round(completion_cost, 8));
        m["totalCost"] = json!(round(prompt_cost + completion_cost, 8));
    }
    if !nested.is_empty() {
        m["nested_metrics"] = json!(nested);
    }
    m
}

#[derive(Default)]
struct Totals {
    runs: u64,
    latency: u64,
    pass: u64,
    fail: u64,
    error: u64,
    cost: f64,
    priced: bool,
    failed: u64,
}

impl Totals {
    fn average(&self) -> Value {
        let checked = self.pass + self.fail + self.error;
        let pcnt = if checked == 0 {
            -1.0
        } else {
            round(self.pass as f64 * 100.0 / checked as f64, 2)
        };
        let mut m = json!({
            "averageLatency": round(self.latency as f64 / self.runs.max(1) as f64, 2),
            "totalRuns": self.runs,
            "passCount": self.pass, "failCount": self.fail, "errorCount": self.error,
            "passPcnt": pcnt,
        });
        if self.priced {
            m["totalCost"] = json!(round(self.cost, 8));
            m["averageCost"] = json!(round(self.cost / self.runs.max(1) as f64, 8));
        }
        if self.failed > 0 {
            m["error"] = json!(format!("{} of {} runs failed", self.failed, self.runs));
        }
        m
    }
}

/// Runs every row on every flow, one after the other, and saves the results.
async fn run(s: &AppState, id: &str) -> Result<(), String> {
    let db_err = |e: vibeflow_db::DbError| e.to_string();
    let Some(e) = s.db.get(&schema::EVALUATION, id).await.map_err(db_err)? else {
        return Ok(());
    };
    let ws = str_col(&e, "workspaceId").to_string();
    let config = parsed(&e, "additionalConfig");
    let flows = strings(&parsed(&e, "chatflowId"));
    let rows =
        s.db.find(
            &schema::DATASET_ROW,
            &Query::new()
                .eq("datasetId", str_col(&e, "datasetId"))
                .order("sequenceNo", false),
        )
        .await
        .map_err(db_err)?;
    if rows.is_empty() {
        return Err("The dataset has no rows".into());
    }
    let load = |k: &str| strings(&config[k]);
    let simple = evaluators::load(s, &ws, &load("simpleEvaluators"))
        .await
        .map_err(|e| e.message)?;
    let graders = evaluators::load(s, &ws, &load("lLMEvaluators"))
        .await
        .map_err(|e| e.message)?;
    let model = if graders.is_empty() {
        None
    } else {
        let m = &config["llmConfig"];
        let chosen = json!({"name": m["llm"], "config": m["config"]});
        Some(
            crate::services::chat_model(s, &ws, &chosen)
                .await
                .map_err(|e| format!("The grading model cannot be used: {e}"))?,
        )
    };
    let mut definitions = HashMap::new();
    for f in &flows {
        if let Some(row) = s.db.get(&schema::CHAT_FLOW, f).await.map_err(db_err)? {
            let text = str_col(&row, "flowData");
            definitions.insert(f.clone(), serde_json::from_str(text).unwrap_or(Value::Null));
        }
    }
    let session = (config["datasetAsOneConversation"] == true).then(vibeflow_core::new_id);
    let mut totals = Totals::default();
    let mut last_stamp = 0i64;
    for row in rows {
        // A deleted evaluation stops.
        if s.db
            .get(&schema::EVALUATION, id)
            .await
            .map_err(db_err)?
            .is_none()
        {
            return Ok(());
        }
        let (input, expected) = (str_col(&row, "input"), str_col(&row, "output"));
        let (mut actual, mut metrics, mut errors) = (vec![], vec![], vec![]);
        let (mut checks, mut grades) = (vec![], vec![]);
        for flow in &flows {
            let mut p = Prediction::new(flow);
            p.question = Some(input.to_string());
            p.internal = true;
            p.chat_type = "EVALUATION".into();
            if let Some(sid) = &session {
                p.session_id = sid.clone();
            }
            let t0 = Instant::now();
            let r = run_prediction(s, p).await;
            let latency = t0.elapsed().as_millis() as u64;
            totals.runs += 1;
            totals.latency += latency;
            match r {
                Ok(answer) => {
                    let text = answer["text"].as_str().unwrap_or("").to_string();
                    let definition = definitions.get(flow).unwrap_or(&Value::Null);
                    let m = metrics_of(&answer, latency, &PRICES, definition);
                    if let Some(c) = m["totalCost"].as_f64() {
                        totals.cost += c;
                        totals.priced = true;
                    }
                    let results: Vec<Value> = simple
                        .iter()
                        .map(|ev| evaluators::check(ev, &text, &m))
                        .collect();
                    let mut graded = Map::new();
                    if let Some(model) = &model {
                        for ev in &graders {
                            let name = ev["name"].as_str().unwrap_or("").to_string();
                            let g =
                                evaluators::grade(model.as_ref(), ev, input, &text, expected).await;
                            graded.insert(name, g);
                        }
                    }
                    actual.push(json!(text));
                    metrics.push(m);
                    errors.push(json!(""));
                    checks.push(json!(results));
                    grades.push(Value::Object(graded));
                }
                Err(err) => {
                    totals.failed += 1;
                    let results: Vec<Value> = simple
                        .iter()
                        .map(|ev| json!({"id": ev["id"], "name": ev["name"], "type": ev["type"], "result": "Error"}))
                        .collect();
                    actual.push(json!(""));
                    metrics.push(json!({"apiLatency": latency}));
                    errors.push(json!(err.message));
                    checks.push(json!(results));
                    grades.push(json!({}));
                }
            }
        }
        for r in checks
            .iter()
            .flat_map(|c| c.as_array().into_iter().flatten())
        {
            match r["result"].as_str() {
                Some("Pass") => totals.pass += 1,
                Some("Fail") => totals.fail += 1,
                _ => totals.error += 1,
            }
        }
        // Dates that follow each other keep the order of the dataset.
        last_stamp = chrono::Utc::now().timestamp_millis().max(last_stamp + 1);
        s.db.insert(
            &schema::EVALUATION_RUN,
            obj([
                ("evaluationId", json!(id)),
                ("input", json!(input)),
                ("expectedOutput", json!(expected)),
                ("actualOutput", json!(json!(actual).to_string())),
                ("metrics", json!(json!(metrics).to_string())),
                ("evaluators", json!(json!(checks).to_string())),
                ("llmEvaluators", json!(json!(grades).to_string())),
                ("errors", json!(json!(errors).to_string())),
                ("runDate", json!(last_stamp)),
            ]),
        )
        .await
        .map_err(db_err)?;
        // The totals so far: the page shows the progress, and a stop of the server keeps them.
        finish(s, id, "pending", totals.average()).await;
    }
    let status = if totals.failed > 0 {
        "error"
    } else {
        "completed"
    };
    finish(s, id, status, totals.average()).await;
    Ok(())
}

/// Models that can grade the answers (the same list as the Document Stores).
pub async fn models(State(s): State<AppState>, user: User) -> ApiResult {
    user.need("evaluations:create,evaluations:run")?;
    Ok(Json(json!(
        crate::docstore::chat_models(&s, &user, false).await?
    )))
}

// ------------------------------------------------------------------ reading

async fn evaluation_of(
    s: &AppState,
    user: &User,
    id: &str,
) -> Result<Map<String, Value>, ApiError> {
    owned(s, &schema::EVALUATION, user, id, "Evaluation").await
}

/// Every evaluation of this name, oldest first.
async fn versions_of(
    s: &AppState,
    ws: &str,
    name: &str,
) -> Result<Vec<Map<String, Value>>, ApiError> {
    Ok(s.db
        .find(
            &schema::EVALUATION,
            &Query::new()
                .eq("workspaceId", ws)
                .eq("name", name)
                .order("runDate", false),
        )
        .await?)
}

/// Evaluations grouped by name, the latest name first; a page holds names, with all their versions.
pub async fn list(State(s): State<AppState>, user: User, Params(q): Qs) -> ApiResult {
    user.need("evaluations:view")?;
    let all =
        s.db.find(
            &schema::EVALUATION,
            &Query::new()
                .eq("workspaceId", user.ws())
                .order("runDate", true),
        )
        .await?;
    let mut names: Vec<String> = vec![];
    let mut groups: HashMap<String, Vec<Map<String, Value>>> = HashMap::new();
    for r in all {
        let n = str_col(&r, "name").to_string();
        if !groups.contains_key(&n) {
            names.push(n.clone());
        }
        groups.entry(n).or_default().push(r);
    }
    let total = names.len();
    let (page, limit) = paging(&q)?;
    let shown: Vec<&String> = match (page, limit) {
        (Some(p), Some(l)) if p > 0 && l > 0 => names
            .iter()
            .skip(((p - 1) * l) as usize)
            .take(l as usize)
            .collect(),
        _ => names.iter().collect(),
    };
    let mut data = vec![];
    for n in shown {
        let group = groups.remove(n).unwrap_or_default();
        let count = group.len();
        for (i, mut r) in group.into_iter().enumerate() {
            r.insert("version".into(), json!(count - i));
            r.insert("latestEval".into(), json!(i == 0));
            data.push(Value::Object(r));
        }
    }
    Ok(Json(json!({"data": data, "total": total})))
}

pub async fn get(State(s): State<AppState>, user: User, Path(id): Path<String>) -> ApiResult {
    user.need("evaluations:view")?;
    let mut e = evaluation_of(&s, &user, &id).await?;
    let versions = versions_of(&s, user.ws(), str_col(&e, "name")).await?;
    let no = versions
        .iter()
        .position(|v| str_col(v, "id") == id)
        .map_or(1, |i| i + 1);
    let rows =
        s.db.find(
            &schema::EVALUATION_RUN,
            &Query::new()
                .eq("evaluationId", id.as_str())
                .order("runDate", false),
        )
        .await?;
    e.insert("versionCount".into(), json!(versions.len()));
    e.insert("versionNo".into(), json!(no));
    e.insert("rows".into(), json!(rows));
    Ok(Json(Value::Object(e)))
}

pub async fn versions(State(s): State<AppState>, user: User, Path(id): Path<String>) -> ApiResult {
    user.need("evaluations:view")?;
    let e = evaluation_of(&s, &user, &id).await?;
    let versions: Vec<Value> = versions_of(&s, user.ws(), str_col(&e, "name"))
        .await?
        .iter()
        .enumerate()
        .map(|(i, v)| {
            json!({"id": v["id"], "runDate": v["runDate"], "version": i + 1, "status": v["status"]})
        })
        .collect();
    Ok(Json(json!({"versions": versions})))
}

/// Dataset and flows changed since the run; the deleted ones are errors that forbid a re-run.
async fn outdated_of(s: &AppState, user: &User, e: &Map<String, Value>) -> Result<Value, ApiError> {
    let run = e.get("runDate").and_then(Value::as_str).unwrap_or("");
    let newer =
        |r: &Map<String, Value>| r.get("updatedDate").and_then(Value::as_str).unwrap_or("") > run;
    let mut errors = vec![];
    let mut dataset = Value::Null;
    let ds =
        s.db.find_one(
            &schema::DATASET,
            &Query::new()
                .eq("id", str_col(e, "datasetId"))
                .eq("workspaceId", user.ws()),
        )
        .await?;
    match ds {
        None => errors.push(json!({
            "id": str_col(e, "datasetId"),
            "message": format!("Dataset {} not found", str_col(e, "datasetName")),
        })),
        Some(d) if newer(&d) => dataset = json!({"id": d["id"], "name": d["name"]}),
        Some(_) => {}
    }
    let ids = strings(&parsed(e, "chatflowId"));
    let names = strings(&parsed(e, "chatflowName"));
    let mut chatflows = vec![];
    for (i, fid) in ids.iter().enumerate() {
        let f =
            s.db.find_one(
                &schema::CHAT_FLOW,
                &Query::new()
                    .eq("id", fid.as_str())
                    .eq("workspaceId", user.ws()),
            )
            .await?;
        match f {
            None => errors.push(json!({
                "id": fid,
                "message": format!("Flow {} not found", names.get(i).map_or(fid.as_str(), String::as_str)),
            })),
            Some(f) if newer(&f) => chatflows.push(
                json!({"id": f["id"], "name": f["name"], "chatflowType": FLOW_TYPE}),
            ),
            Some(_) => {}
        }
    }
    let outdated = !dataset.is_null() || !chatflows.is_empty() || !errors.is_empty();
    Ok(
        json!({"isOutdated": outdated, "chatflows": chatflows, "dataset": dataset, "errors": errors}),
    )
}

pub async fn outdated(State(s): State<AppState>, user: User, Path(id): Path<String>) -> ApiResult {
    user.need("evaluations:view")?;
    let e = evaluation_of(&s, &user, &id).await?;
    Ok(Json(outdated_of(&s, &user, &e).await?))
}

/// A new version of the same name, with the current dataset, flows and evaluators.
pub async fn run_again(State(s): State<AppState>, user: User, Path(id): Path<String>) -> ApiResult {
    user.need("evaluations:run,evaluations:create")?;
    let e = evaluation_of(&s, &user, &id).await?;
    let check = outdated_of(&s, &user, &e).await?;
    if let Some(first) = check["errors"].as_array().and_then(|a| a.first()) {
        return Err(ApiError::bad_request(
            first["message"].as_str().unwrap_or("").to_string(),
        ));
    }
    let flows = strings(&parsed(&e, "chatflowId"));
    let row = start(
        &s,
        &user,
        str_col(&e, "name"),
        str_col(&e, "datasetId"),
        &flows,
        parsed(&e, "additionalConfig"),
    )
    .await?;
    Ok(Json(Value::Object(row)))
}

async fn remove(s: &AppState, ids: Vec<String>) -> Result<u64, ApiError> {
    if ids.is_empty() {
        return Ok(0);
    }
    let list: Vec<Value> = ids.iter().map(|i| json!(i)).collect();
    s.db.delete_where(
        &schema::EVALUATION_RUN,
        &Query::new().cond(Cond::In("evaluationId", list.clone())),
    )
    .await?;
    Ok(s.db
        .delete_where(
            &schema::EVALUATION,
            &Query::new().cond(Cond::In("id", list)),
        )
        .await?)
}

pub async fn delete(State(s): State<AppState>, user: User, Path(id): Path<String>) -> ApiResult {
    user.need("evaluations:delete")?;
    evaluation_of(&s, &user, &id).await?;
    Ok(deleted(remove(&s, vec![id]).await?))
}

/// `{ids, isDeleteAllVersion}`: with all versions, every evaluation of the same names.
pub async fn delete_many(
    State(s): State<AppState>,
    user: User,
    Json(b): Json<Map<String, Value>>,
) -> ApiResult {
    user.need("evaluations:delete")?;
    let ids = list_of(&b, "ids")?;
    let all = b.get("isDeleteAllVersion") == Some(&json!(true));
    let mut gone = vec![];
    for id in &ids {
        let e = evaluation_of(&s, &user, id).await?;
        if all {
            for v in versions_of(&s, user.ws(), str_col(&e, "name")).await? {
                gone.push(str_col(&v, "id").to_string());
            }
        } else {
            gone.push(id.clone());
        }
    }
    gone.sort();
    gone.dedup();
    Ok(deleted(remove(&s, gone).await?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn metrics_come_from_the_model_nodes() {
        let answer = json!({"agentFlowExecutedData": [
            {"nodeLabel": "Start", "nodeId": "start_0", "data": {"output": {"content": "q"}}},
            {"nodeLabel": "LLM", "nodeId": "llm_0", "data": {
                "input": {"llmModel": "chatOpenAI", "llmModelConfig": {"modelName": "gpt-4o"}},
                "output": {"timeMetadata": {"delta": 40}, "usageMetadata": {"input_tokens": 1000, "output_tokens": 100, "total_tokens": 1100}}
            }},
            {"nodeLabel": "Agent", "nodeId": "agent_0", "data": {
                "input": {"messages": []},
                "output": {"timeMetadata": {"delta": 60}, "usageMetadata": {"input_tokens": 5, "output_tokens": 5, "total_tokens": 0}}
            }}
        ]});
        let prices: Prices = [(
            "chatOpenAI".to_string(),
            [("gpt-4o".to_string(), (0.000_002_5, 0.000_01))].into(),
        )]
        .into();
        let flow = json!({"nodes": [{"id": "agent_0", "data": {"inputs": {
            "agentModel": "chatOllama", "agentModelConfig": {"modelName": "qwen"}
        }}}]});
        let m = metrics_of(&answer, 120, &prices, &flow);
        assert_eq!(
            (m["apiLatency"].as_u64(), m["llm"].as_u64()),
            (Some(120), Some(100))
        );
        assert_eq!(
            m["totalTokens"], 1110,
            "a total of 0 is the sum of its parts"
        );
        assert_eq!(m["promptTokens"], 1005);
        assert_eq!(m["totalCost"], json!(0.0035));
        assert_eq!(m["nested_metrics"].as_array().unwrap().len(), 2);
        assert_eq!(m["nested_metrics"][0]["model"], "gpt-4o");
        assert_eq!(
            (
                &m["nested_metrics"][1]["provider"],
                &m["nested_metrics"][1]["model"]
            ),
            (&json!("chatOllama"), &json!("qwen")),
            "the trace keeps only the messages: the model is read in the flow"
        );
        assert!(
            m["nested_metrics"][1].get("totalCost").is_none(),
            "no price for a local model"
        );
        assert!(m.get("model").is_none(), "two models: no single model");
        let bare = metrics_of(&json!({}), 7, &prices, &Value::Null);
        assert_eq!(bare, json!({"apiLatency": 7, "chain": 7}));
    }

    #[tokio::test]
    async fn an_interrupted_evaluation_keeps_its_totals() {
        let db = vibeflow_db::Db::open_memory().await.unwrap();
        let row = |name: &str, status: &str, metrics: &str| {
            obj([
                ("name", json!(name)),
                ("chatflowId", json!("[]")),
                ("chatflowName", json!("[]")),
                ("datasetId", json!("d")),
                ("datasetName", json!("d")),
                ("status", json!(status)),
                ("average_metrics", json!(metrics)),
            ])
        };
        let running = db
            .insert(
                &schema::EVALUATION,
                row("a", "pending", r#"{"totalRuns":1}"#),
            )
            .await
            .unwrap();
        let done = db
            .insert(
                &schema::EVALUATION,
                row("b", "completed", r#"{"totalRuns":3}"#),
            )
            .await
            .unwrap();
        close_interrupted(&db, None).await.unwrap();
        let get = async |r: &Map<String, Value>| {
            let e = db
                .get(&schema::EVALUATION, str_col(r, "id"))
                .await
                .unwrap()
                .unwrap();
            (
                str_col(&e, "status").to_string(),
                parsed(&e, "average_metrics"),
            )
        };
        assert_eq!(
            get(&running).await,
            (
                "error".into(),
                json!({"totalRuns": 1, "error": INTERRUPTED})
            )
        );
        assert_eq!(
            get(&done).await,
            ("completed".into(), json!({"totalRuns": 3}))
        );
    }

    #[test]
    fn averages_and_pass_rate() {
        let t = Totals {
            runs: 4,
            latency: 100,
            pass: 3,
            fail: 1,
            ..Default::default()
        };
        let a = t.average();
        assert_eq!(
            (a["passPcnt"].as_f64(), a["averageLatency"].as_f64()),
            (Some(75.0), Some(25.0))
        );
        assert!(a.get("totalCost").is_none() && a.get("error").is_none());
        let none = Totals {
            runs: 2,
            failed: 1,
            ..Default::default()
        }
        .average();
        assert_eq!(none["passPcnt"], json!(-1.0));
        assert_eq!(none["error"], "1 of 2 runs failed");
    }

    #[test]
    fn lists_are_arrays_or_their_text() {
        let b = |v: Value| v.as_object().cloned().unwrap();
        assert_eq!(list_of(&b(json!({"a": ["x"]})), "a").unwrap(), vec!["x"]);
        assert_eq!(
            list_of(&b(json!({"a": "[\"x\",\"y\"]"})), "a")
                .unwrap()
                .len(),
            2
        );
        assert!(list_of(&b(json!({"a": "x"})), "a").is_err());
        assert!(list_of(&b(json!({"a": 3})), "a").is_err());
        assert!(list_of(&b(json!({})), "a").unwrap().is_empty());
        assert!(
            PRICES
                .get("chatOpenAI")
                .is_some_and(|m| m.contains_key("gpt-4o"))
        );
    }
}
