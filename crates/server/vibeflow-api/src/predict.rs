//! Prediction pipeline shared by the API, the internal chat, the ChatBot, webhooks and schedules.

use crate::auth::{User, bearer, find_api_key};
use crate::error::{ApiError, ApiResult};
use crate::limits::{Caller, refused};
use crate::live::LiveRun;
use crate::observe::trace::{self, Recorder, Run};
use crate::observe::tracers;
use crate::services::{DbExecutionStore, HostServices};
use crate::state::{AppState, obj};
use crate::storage::{IMAGE_TYPES, check_image, image_extension, store};
use crate::uploads;
use axum::Json;
use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::http::header::ORIGIN;
use axum::response::{IntoResponse, Response};
use base64::Engine;
use futures::FutureExt;
use serde_json::{Map, Value, json};
use std::path::PathBuf;
use std::sync::Arc;
use vibeflow_core::enums::ExecutionState;
use vibeflow_db::{Query, json_col, schema, str_col};
use vibeflow_engine::{
    EngineError, EngineLimits, ExecuteOutcome, ExecuteRequest, PreviousExecution, execute,
};
use vibeflow_flow_model::{FlowData, FlowNode, InputParam};
use vibeflow_node_api::events::{StreamEvent, rewrite_provider_error};
use vibeflow_node_api::runtime::{CancellationToken, EventSink, NullSink};
use vibeflow_node_api::{HistoryMessage, HumanInput, is_secret_env};

fn no_sink() -> Arc<dyn EventSink> {
    Arc::new(NullSink)
}

/// A request to run a flow. In queue mode, it travels as JSON to a worker.
#[derive(serde::Serialize, serde::Deserialize)]
pub struct Prediction {
    pub flow_id: String,
    pub question: Option<String>,
    pub form: Option<Map<String, Value>>,
    pub webhook: Option<Value>,
    pub human_input: Option<HumanInput>,
    pub chat_id: String,
    pub session_id: String,
    pub override_config: Map<String, Value>,
    pub uploads: Vec<Value>,
    /// Address given in the contact form of the chat.
    pub lead_email: Option<String>,
    pub streaming: bool,
    /// Internal calls (UI, ChatBot, nested flows) are not filtered by the flow's override settings.
    pub internal: bool,
    pub chat_type: String,
    pub project_dir: Option<PathBuf>,
    #[serde(skip)]
    pub cancel: CancellationToken,
    pub depth: u32,
    #[serde(skip, default = "no_sink")]
    pub sink: Arc<dyn EventSink>,
}

impl Prediction {
    pub fn new(flow_id: &str) -> Self {
        let chat_id = vibeflow_core::new_id();
        Self {
            flow_id: flow_id.into(),
            question: None,
            form: None,
            webhook: None,
            human_input: None,
            session_id: chat_id.clone(),
            chat_id,
            override_config: Map::new(),
            uploads: vec![],
            lead_email: None,
            streaming: false,
            internal: false,
            chat_type: "EXTERNAL".into(),
            project_dir: None,
            cancel: CancellationToken::new(),
            depth: 0,
            sink: Arc::new(NullSink),
        }
    }

    /// Reads the JSON body of the prediction routes (`PredictionParams`).
    pub fn from_body(flow_id: &str, body: &Value) -> Result<Self, ApiError> {
        let mut p = Self::new(flow_id);
        p.question = body
            .get("question")
            .and_then(Value::as_str)
            .map(str::to_string);
        p.form = body
            .get("form")
            .and_then(Value::as_object)
            .cloned()
            .filter(|f| !f.is_empty());
        if let Some(h) = body.get("humanInput").filter(|h| !h.is_null()) {
            p.human_input = Some(
                serde_json::from_value(h.clone())
                    .map_err(|e| ApiError::bad_request(format!("Invalid humanInput: {e}")))?,
            );
        }
        p.override_config = body
            .get("overrideConfig")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let sid = p
            .override_config
            .remove("sessionId")
            .and_then(|v| v.as_str().map(str::to_string))
            .filter(|s| !s.is_empty());
        if let Some(c) = body
            .get("chatId")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .or_else(|| sid.clone())
        {
            p.chat_id = c;
        }
        p.session_id = sid.unwrap_or_else(|| p.chat_id.clone());
        p.uploads = body
            .get("uploads")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        for u in p.uploads.iter_mut().filter_map(Value::as_object_mut) {
            // Only the ChatBot, which has already read the file, gives its text.
            u.remove("text");
        }
        p.lead_email = body["leadEmail"]
            .as_str()
            .filter(|e| !e.is_empty())
            .map(|e| e.chars().take(500).collect());
        p.streaming = body
            .get("streaming")
            .is_some_and(|v| v == &Value::Bool(true) || v == "true");
        if p.question.as_deref().unwrap_or("").is_empty()
            && p.form.is_none()
            && p.human_input.is_none()
            && p.uploads.is_empty()
        {
            return Err(ApiError::bad_request(
                "question, form or humanInput is required",
            ));
        }
        Ok(p)
    }
}

fn upload_bytes(u: &Value) -> Result<Vec<u8>, ApiError> {
    let name = u["name"].as_str().unwrap_or("file");
    let data = u["data"].as_str().unwrap_or("");
    let b64 = data.split_once("base64,").map(|(_, d)| d).unwrap_or(data);
    base64::engine::general_purpose::STANDARD
        .decode(b64.trim())
        .map_err(|_| ApiError::bad_request(format!("{name}: invalid file content")))
}

/// Recording made in the chat (`type: "audio"`, or one of the recorded audio types).
fn is_audio(u: &Value) -> bool {
    u["type"] == "audio"
        || crate::stt::AUDIO_TYPES
            .contains(&crate::stt::base_mime(u["mime"].as_str().unwrap_or("")).as_str())
}

/// Recordings sent with the question: the text of the last one becomes the question, with the Speech to
/// Text provider of the flow. They are taken out of the uploads and returned to be kept with the conversation.
async fn heard(
    state: &AppState,
    workspace_id: &str,
    flow: &Map<String, Value>,
    p: &mut Prediction,
) -> Result<Vec<crate::stt::Audio>, ApiError> {
    let (audio, rest): (Vec<Value>, Vec<Value>) = std::mem::take(&mut p.uploads)
        .into_iter()
        .partition(is_audio);
    p.uploads = rest;
    if audio.is_empty() {
        return Ok(vec![]);
    }
    let Some((key, settings)) = crate::stt::of_flow(flow) else {
        return Err(ApiError::bad_request(
            "This agentflow received a recording but Speech to Text is not enabled: turn it on in Settings > Configuration > Speech to Text",
        ));
    };
    let mut out = vec![];
    for u in &audio {
        let mime = crate::stt::base_mime(u["mime"].as_str().unwrap_or("audio/webm"));
        let a = crate::stt::Audio {
            name: u["name"].as_str().unwrap_or("audio.webm").to_string(),
            mime: if mime.is_empty() {
                "audio/webm".into()
            } else {
                mime
            },
            bytes: upload_bytes(u)?,
        };
        let text = crate::stt::transcribe(state, workspace_id, key, &settings, &a, &p.cancel)
            .await
            .map_err(|e| {
                ApiError::new(
                    502,
                    format!("Speech to Text ({}) failed: {e}", crate::stt::label(key)),
                )
            })?;
        if !text.is_empty() {
            p.question = Some(text);
        }
        out.push(a);
    }
    if p.question.as_deref().is_none_or(|q| q.trim().is_empty())
        && p.form.is_none()
        && p.human_input.is_none()
    {
        return Err(ApiError::bad_request(
            "No speech was recognised in the recording",
        ));
    }
    Ok(out)
}

/// Image given by its address (`type: "url"`): never read by the server.
fn image_address(u: &Value) -> Option<&str> {
    let a = u["data"].as_str().filter(|_| u["type"] == "url")?;
    (a.starts_with("https://") || a.starts_with("http://")).then_some(a)
}

/// Whether an upload is meant for the models as an image. An SVG drawing is a text.
fn is_image(u: &Value) -> bool {
    let mime = u["mime"].as_str().unwrap_or("").to_lowercase();
    u["type"] == "url"
        || mime == "image/jpg"
        || IMAGE_TYPES.contains(&mime.as_str())
        || image_extension(u["name"].as_str().unwrap_or("")).is_some()
}

/// References given to the engine for the images of a message (`fileUploads`).
fn image_refs(files: &Value, chat_id: &str) -> Vec<Value> {
    let of = |f: &Value| {
        let mime = f["mime"].as_str().filter(|m| m.starts_with("image/"))?;
        match f["type"].as_str()? {
            "url" => Some(json!({"mime": mime, "url": f["data"]})),
            "stored-file" if IMAGE_TYPES.contains(&mime) => {
                Some(json!({"mime": mime, "file": format!("{chat_id}/{}", f["name"].as_str()?)}))
            }
            _ => None,
        }
    };
    files
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(of)
        .collect()
}

/// File of a message whose text goes to the models.
struct Attached {
    name: String,
    mime: Value,
    /// Absent when the client sent the text only, as `POST /attachments` returned it.
    bytes: Option<Vec<u8>>,
    text: String,
}

/// Reads the files that are not images (`{{file_attachment}}`).
async fn attached(flow: &Map<String, Value>, all: &[Value]) -> Result<Vec<Attached>, ApiError> {
    let mut out = vec![];
    for u in all.iter().filter(|u| !is_image(u)) {
        let name = u["name"].as_str().unwrap_or("file").to_string();
        uploads::check_type(flow, &name)?;
        let data = u["data"].as_str().unwrap_or("");
        let (bytes, text) = if u["type"] == "file:full" && !data.starts_with("data:") {
            if data.len() > uploads::MAX_FILE_MB * 1024 * 1024 {
                return Err(ApiError::new(413, format!("{name}: file too large")));
            }
            (None, data.to_string())
        } else {
            let bytes = upload_bytes(u)?;
            let text = match u["text"].as_str() {
                Some(t) => t.to_string(),
                None => uploads::text_of(&name, bytes.clone()).await?,
            };
            (Some(bytes), text)
        };
        out.push(Attached {
            name,
            mime: u["mime"].clone(),
            bytes,
            text,
        });
    }
    Ok(out)
}

/// Reads the documents sent with the question. The pages of a scanned document go to the models as
/// pictures attached to the message.
async fn scanned(
    flow: &Map<String, Value>,
    all: &mut Vec<Value>,
    images: bool,
) -> Result<(), ApiError> {
    let mut pages = vec![];
    for u in all.iter_mut() {
        let name = u["name"].as_str().unwrap_or("").to_string();
        let data = u["data"].as_str().unwrap_or("");
        if is_image(u)
            || u.get("text").is_some()
            || !data.starts_with("data:")
            || !uploads::is_document(&name)
        {
            continue;
        }
        uploads::check_type(flow, &name)?;
        let r = uploads::read(&name, upload_bytes(u)?).await?;
        if !r.pages.is_empty() && !images {
            return Err(ApiError::bad_request(format!(
                "{name} is a scanned document: enable \"Allow Image Uploads\" in the settings of the model so that it reads its pages"
            )));
        }
        u["text"] = json!(r.text);
        let stem = name.rsplit_once('.').map_or(name.as_str(), |(s, _)| s);
        for (n, jpeg) in &r.pages {
            let data = base64::engine::general_purpose::STANDARD.encode(jpeg);
            pages.push(json!({"name": format!("{stem} - page {n}.jpg"), "type": "file", "mime": "image/jpeg", "data": format!("data:image/jpeg;base64,{data}")}));
        }
    }
    all.extend(pages);
    Ok(())
}

/// Applies the flow's `apiConfig.overrideConfig`: each node only takes the parameters turned on for it. The
/// result names the nodes, `{parameter: {nodeId: value}}`.
fn filter_override(
    flow: &FlowData,
    api_config: Option<&Value>,
    requested: Map<String, Value>,
) -> Map<String, Value> {
    let Some(cfg) = api_config
        .and_then(|c| c.get("overrideConfig"))
        .filter(|c| c["status"] == true)
    else {
        return Map::new();
    };
    let allows = |n: &FlowNode, name: &str| {
        let of = &cfg["nodes"];
        let list = of.get(&n.data.label).or_else(|| of.get(&n.data.name));
        let list = list.and_then(Value::as_array);
        list.is_some_and(|l| l.iter().any(|p| p["name"] == name && p["enabled"] == true))
    };
    let mut out = Map::new();
    for (name, value) in requested {
        let targeted = value
            .as_object()
            .is_some_and(|m| flow.nodes.iter().any(|n| m.contains_key(&n.id)));
        let mut by_node = Map::new();
        for n in flow.nodes.iter().filter(|n| allows(n, &name)) {
            let v = if targeted {
                value.get(&n.id)
            } else {
                Some(&value)
            };
            if let Some(v) = v.and_then(|v| guarded(n, &name, v.clone())) {
                by_node.insert(n.id.clone(), v);
            }
        }
        if !by_node.is_empty() {
            out.insert(name, Value::Object(by_node));
        }
    }
    out
}

/// The configuration of a component never receives another credential from a caller, nor another address when
/// it has one: the key would be sent to it.
fn guarded(n: &FlowNode, name: &str, v: Value) -> Option<Value> {
    let of = name.strip_suffix("Config");
    let component = |p: &InputParam| p.load_config == Some(true) && Some(p.name.as_str()) == of;
    if !n.data.input_params.iter().any(component) {
        return Some(v);
    }
    let v = match v {
        Value::String(t) => serde_json::from_str(&t).ok()?,
        v => v,
    };
    let Value::Object(mut m) = v else { return None };
    let current = match n.data.inputs.get(name) {
        Some(Value::String(t)) => serde_json::from_str(t).unwrap_or_default(),
        c => c.cloned().unwrap_or_default(),
    };
    let secured = ["FLOWISE_CREDENTIAL_ID", "credential", "credentialId"]
        .iter()
        .any(|k| current[*k].as_str().is_some_and(|c| !c.is_empty()));
    m.retain(|k, _| {
        let k = k.to_lowercase();
        let has = |l: &[&str]| l.iter().any(|w| k.contains(w));
        !has(&["credential"])
            && !(secured && has(&["url", "path", "endpoint", "host", "proxy", "baseoptions"]))
    });
    Some(Value::Object(m))
}

// ------------------------------------------------------------------ Post Processing

/// JavaScript function that rewrites the answers of a flow (`chatbotConfig.postProcessing`).
pub fn post_processing(flow: &Map<String, Value>) -> Option<String> {
    let c = json_col(flow, "chatbotConfig")?["postProcessing"].take();
    if c["enabled"] != true {
        return None;
    }
    let code = c["customFunction"].as_str()?;
    // Stored as the JSON text of a string, as in the original.
    let code = serde_json::from_str::<String>(code).unwrap_or_else(|_| code.into());
    (!code.trim().is_empty()).then_some(code)
}

/// Answer given by the function; the answer of the flow is kept when it fails or returns nothing.
async fn post_process(req: &ExecuteRequest, code: &str, out: &ExecuteOutcome) -> Option<String> {
    let input = if out.question.is_empty() && !out.form.is_empty() {
        json!(out.form)
    } else {
        json!(out.question)
    };
    let mut history = req.past_history.clone();
    history.push(HistoryMessage::new("userMessage", &out.user_message));
    history.push(HistoryMessage::new("apiMessage", &out.text));
    let mut flow = json!({
        "chatflowId": req.flow_id, "sessionId": req.session_id, "chatId": req.chat_id, "input": input,
        "state": out.state, "rawOutput": out.text, "chatHistory": history,
    });
    for k in [
        "sourceDocuments",
        "usedTools",
        "artifacts",
        "fileAnnotations",
    ] {
        flow[k] = out.last_output[k].clone();
    }
    let sandbox = obj([("$vars", json!(req.vars)), ("$flow", flow)]);
    match req.services.run_javascript(code, sandbox).await {
        Ok(Value::Null) => None,
        Ok(Value::String(t)) => Some(t),
        Ok(v @ (Value::Object(_) | Value::Array(_))) => {
            let t = serde_json::to_string_pretty(&v).unwrap_or_default();
            Some(format!("```json\n{t}\n```"))
        }
        Ok(v) => Some(v.to_string()),
        Err(e) => {
            tracing::warn!("Post Processing of the agentflow {}: {e}", req.flow_id);
            None
        }
    }
}

/// Variables of a workspace (`$vars`).
pub async fn workspace_variables(
    state: &AppState,
    workspace_id: &str,
) -> Result<Map<String, Value>, ApiError> {
    let mut vars = Map::new();
    for v in state
        .db
        .find(
            &schema::VARIABLE,
            &Query::new().eq("workspaceId", workspace_id),
        )
        .await?
    {
        let name = str_col(&v, "name").to_string();
        let value = if str_col(&v, "type") == "runtime" {
            // Server secrets are never readable through a variable.
            if is_secret_env(&name) {
                String::new()
            } else {
                std::env::var(&name).unwrap_or_default()
            }
        } else {
            str_col(&v, "value").to_string()
        };
        vars.insert(name, json!(value));
    }
    Ok(vars)
}

async fn variables(
    state: &AppState,
    workspace_id: &str,
    api_config: Option<&Value>,
    over: &mut Map<String, Value>,
    internal: bool,
) -> Result<Map<String, Value>, ApiError> {
    let mut vars = workspace_variables(state, workspace_id).await?;
    if let Some(Value::Object(o)) = over.remove("vars") {
        let cfg = api_config.and_then(|c| c.get("overrideConfig"));
        for (k, v) in o {
            let enabled = cfg.is_some_and(|c| {
                c["status"] == true
                    && c["variables"].as_array().is_some_and(|a| {
                        a.iter()
                            .any(|x| x["name"] == k.as_str() && x["enabled"] == true)
                    })
            });
            if internal || enabled {
                vars.insert(k, v);
            }
        }
    }
    Ok(vars)
}

async fn history(
    state: &AppState,
    flow: &Map<String, Value>,
    session_id: &str,
) -> Result<Vec<HistoryMessage>, ApiError> {
    let rows = state
        .db
        .find(
            &schema::CHAT_MESSAGE,
            &Query::new()
                .eq("chatflowid", str_col(flow, "id"))
                .eq("sessionId", session_id)
                .order("createdDate", false),
        )
        .await?;
    let mut out = vec![];
    for r in &rows {
        let files = json_col(r, "fileUploads").unwrap_or_default();
        let chat = str_col(r, "chatId");
        // The models read the attached files again, like the images, at each question.
        let mut content = String::new();
        for f in files.as_array().into_iter().flatten() {
            if f["type"] == "stored-file:full" {
                let name = f["name"].as_str().unwrap_or("");
                content += &match uploads::kept_text(state, flow, chat, name).await {
                    Ok(t) => uploads::tagged(name, &t),
                    Err(_) => format!("[The file {name} is no longer available]\n"),
                };
            }
        }
        if !content.is_empty() {
            content.push_str("\n\n");
        }
        content.push_str(str_col(r, "content"));
        let mut m = HistoryMessage::new(str_col(r, "role"), &content);
        let images = image_refs(&files, chat);
        if !images.is_empty() {
            m.extra.insert("images".into(), json!(images));
        }
        out.push(m);
    }
    Ok(out)
}

async fn previous_execution(
    state: &AppState,
    flow_id: &str,
    session_id: &str,
) -> Result<Option<PreviousExecution>, ApiError> {
    let row = state
        .db
        .find_one(
            &schema::EXECUTION,
            &Query::new()
                .eq("agentflowId", flow_id)
                .eq("sessionId", session_id)
                .order("createdDate", true),
        )
        .await?;
    Ok(row.and_then(|r| {
        Some(PreviousExecution {
            id: str_col(&r, "id").into(),
            state: ExecutionState::parse(str_col(&r, "state"))?,
            data: serde_json::from_value(json_col(&r, "executionData")?).ok()?,
        })
    }))
}

/// Keeps an execution registered for the abort route while it runs.
pub struct Running<'a> {
    state: &'a AppState,
    key: String,
    run_id: String,
}

impl Drop for Running<'_> {
    fn drop(&mut self) {
        let mut m = self.state.running.lock().unwrap_or_else(|p| p.into_inner());
        if m.get(&self.key).is_some_and(|(id, _)| *id == self.run_id) {
            m.remove(&self.key);
        }
    }
}

pub fn register<'a>(state: &'a AppState, p: &Prediction) -> Running<'a> {
    let run_id = vibeflow_core::new_id();
    let key = format!("{}_{}", p.flow_id, p.chat_id);
    state
        .running
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(key.clone(), (run_id.clone(), p.cancel.clone()));
    Running { state, key, run_id }
}

/// Cancels the executions of a conversation, whatever the process that runs them. Without
/// `chat_id`: all those of the flow; without `flow_id`: those of the conversation in any flow.
pub fn abort_run(state: &AppState, flow_id: &str, chat_id: &str) {
    state.tell("abort", json!({"flow": flow_id, "chat": chat_id}));
    abort_here(state, flow_id, chat_id);
}

/// Same thing for this process only. Returns `false` when there is none.
pub fn abort_here(state: &AppState, flow_id: &str, chat_id: &str) -> bool {
    if flow_id.is_empty() && chat_id.is_empty() {
        return false;
    }
    let (first, last) = (format!("{flow_id}_"), format!("_{chat_id}"));
    let m = state.running.lock().unwrap_or_else(|p| p.into_inner());
    let mut found = false;
    for (key, (_, t)) in m.iter() {
        let flow = flow_id.is_empty() || key.starts_with(&first);
        if flow && (chat_id.is_empty() || key.ends_with(&last)) {
            t.cancel();
            found = true;
        }
    }
    found
}

/// Runs a flow, stores the messages and returns the prediction response.
pub async fn run_prediction(state: &AppState, p: Prediction) -> ApiResult<Value> {
    let counter = if p.internal {
        "agentflow_prediction_internal"
    } else {
        "agentflow_prediction_external"
    };
    let result = match state.sends_to() {
        Some(q) => crate::cluster::run_elsewhere(state, q, p).boxed().await,
        None => predict(state, p).boxed().await,
    };
    state.metrics.count(counter, result.is_ok());
    result
}

pub async fn predict(state: &AppState, mut p: Prediction) -> ApiResult<Value> {
    let flow_row = state
        .db
        .get(&schema::CHAT_FLOW, &p.flow_id)
        .await?
        .ok_or_else(|| ApiError::not_found(format!("Chatflow {} not found", p.flow_id)))?;
    if str_col(&flow_row, "type") != "AGENTFLOW" {
        return Err(ApiError::bad_request(
            "Only Agentflow V2 flows can be executed",
        ));
    }
    let workspace_id = str_col(&flow_row, "workspaceId").to_string();
    let flow = FlowData::parse(str_col(&flow_row, "flowData"))
        .map_err(|e| ApiError::internal(format!("Invalid flow data: {e}")))?;
    let api_config = json_col(&flow_row, "apiConfig");
    let mut over = std::mem::take(&mut p.override_config);
    let vars = variables(
        state,
        &workspace_id,
        api_config.as_ref(),
        &mut over,
        p.internal,
    )
    .await?;
    let override_config = if p.internal {
        over
    } else {
        filter_override(&flow, api_config.as_ref(), over)
    };
    let rewrite = post_processing(&flow_row);
    let caps = crate::flows::upload_caps(&flow_row);
    let images_allowed = caps["isImageUploadAllowed"] == true;
    let recordings = heard(state, &workspace_id, &flow_row, &mut p).await?;
    scanned(&flow_row, &mut p.uploads, images_allowed).await?;
    if !images_allowed && p.uploads.iter().any(is_image) {
        return Err(ApiError::bad_request(
            "This flow does not accept images: enable \"Allow Image Uploads\" in the settings of one of its models",
        ));
    }
    // Everything is checked before the first file is written.
    let mut images = vec![];
    for u in p.uploads.iter().filter(|u| is_image(u)) {
        if image_address(u).is_none() {
            let (name, bytes) = (u["name"].as_str().unwrap_or("image"), upload_bytes(u)?);
            let (name, kind) = check_image(name, u["mime"].as_str().unwrap_or(""), &bytes)?;
            images.push((name, kind, bytes));
        }
    }
    let mut images = images.into_iter();
    let texts = attached(&flow_row, &p.uploads).await?;
    let file_content: String = texts
        .iter()
        .map(|f| uploads::tagged(&f.name, &f.text))
        .collect();
    let mut texts = texts.into_iter();

    // Files kept with the conversation; a flow that does not offer uploads keeps none.
    let keep = caps["isFullFileUploadAllowed"] == true;
    let mut files = vec![];
    for u in &p.uploads {
        if let Some(address) = image_address(u) {
            let mime = u["mime"].as_str().filter(|m| m.starts_with("image/"));
            files.push(json!({"name": u["name"], "type": "url", "mime": mime.unwrap_or("image/png"), "data": address}));
            continue;
        }
        if is_image(u) {
            if let Some((name, kind, bytes)) = images.next() {
                let name = store(state, &flow_row, &p.chat_id, &name, &bytes).await?;
                files.push(json!({"name": name, "type": "stored-file", "mime": kind}));
            }
            continue;
        }
        let Some(f) = texts.next() else { continue };
        if !keep {
            files.push(json!({"name": f.name, "type": u["type"], "mime": f.mime}));
            continue;
        }
        let chat = &p.chat_id;
        let name = match &f.bytes {
            Some(b) => uploads::keep(state, &flow_row, chat, &f.name, b, &f.text).await?,
            None => {
                let known = uploads::kept_text(state, &flow_row, chat, &f.name).await;
                if known.is_ok_and(|t| t == f.text) {
                    f.name
                } else if uploads::is_document(&f.name) {
                    let name = format!("{}.txt", f.name);
                    store(state, &flow_row, chat, &name, f.text.as_bytes()).await?
                } else {
                    store(state, &flow_row, chat, &f.name, f.text.as_bytes()).await?
                }
            }
        };
        files.push(json!({"name": name, "type": "stored-file:full", "mime": f.mime}));
    }
    for a in &recordings {
        let name = store(state, &flow_row, &p.chat_id, &a.name, &a.bytes).await?;
        files.push(json!({"name": name, "type": "stored-file", "mime": a.mime}));
    }

    let _running = register(state, &p);
    // The steps of a traced run are noted as the engine announces them.
    let analytic = json_col(&flow_row, "analytic").unwrap_or(Value::Null);
    let recorder =
        tracers::active(state, &analytic).then(|| Arc::new(Recorder::new(p.sink.clone())));
    let sink: Arc<dyn EventSink> = match &recorder {
        Some(r) => r.clone(),
        None => p.sink.clone(),
    };

    let req = ExecuteRequest {
        flow_id: p.flow_id.clone(),
        flow,
        chat_id: p.chat_id.clone(),
        session_id: p.session_id.clone(),
        workspace_id: workspace_id.clone(),
        question: p.question.clone(),
        file_content,
        images: image_refs(&json!(files), &p.chat_id),
        form: p.form.clone(),
        webhook: p.webhook.clone(),
        human_input: p.human_input.clone(),
        override_config,
        // The text shown is only known at the end.
        streaming: p.streaming && rewrite.is_none(),
        chat_type: p.chat_type.clone(),
        previous_execution: previous_execution(state, &p.flow_id, &p.session_id).await?,
        past_history: history(state, &flow_row, &p.session_id).await?,
        vars,
        project_dir: p.project_dir.clone(),
        cancel: p.cancel.clone(),
        sink,
        services: Arc::new(HostServices {
            state: state.clone(),
            workspace_id: workspace_id.clone(),
            project_dir: p.project_dir.clone(),
            cancel: p.cancel.clone(),
            depth: p.depth,
        }),
        registry: state.registry.clone(),
        store: Arc::new(DbExecutionStore(state.clone())),
        limits: EngineLimits {
            max_iterations: state.cfg.max_iterations,
            max_loop_count: state.cfg.max_loop_count,
        },
    };
    let mut result = execute(&req).await;
    if let (Some(code), Ok(o)) = (&rewrite, &mut result)
        && !o.text.trim().is_empty()
    {
        if let Some(t) = post_process(&req, code, o).await {
            o.text = t;
        }
        if p.streaming {
            p.sink.emit(&p.chat_id, StreamEvent::token(&o.text));
        }
    }
    if let Some(r) = recorder {
        let end = crate::observe::metrics::now_nanos();
        let definition: Value =
            serde_json::from_str(str_col(&flow_row, "flowData")).unwrap_or(Value::Null);
        let (input, output, error) = match &result {
            Ok(o) => (o.user_message.clone(), o.text.clone(), None),
            Err(e) => (
                p.question.clone().unwrap_or_default(),
                String::new(),
                Some(e.to_string()),
            ),
        };
        let run = Run {
            id: vibeflow_core::new_id(),
            name: match str_col(&flow_row, "name") {
                "" => "Agentflow".into(),
                n => n.to_string(),
            },
            flow_id: p.flow_id.clone(),
            chat_id: p.chat_id.clone(),
            session_id: p.session_id.clone(),
            input,
            output,
            error,
            start: r.started,
            end,
            steps: trace::steps(&r, &definition, end),
        };
        tokio::spawn(tracers::export(
            state.clone(),
            workspace_id.clone(),
            analytic,
            run,
        ));
    }
    let out = result.map_err(|e| match e {
        EngineError::BadRequest(m) => ApiError::bad_request(m),
        EngineError::Aborted { .. } => ApiError::new(499, "Flow execution was cancelled"),
        EngineError::Node { message, .. } => ApiError::internal(rewrite_provider_error(&message)),
        EngineError::Internal(m) => ApiError::internal(m),
    })?;

    let base = |role: &str, content: &str| {
        obj([
            ("role", json!(role)),
            ("content", json!(content)),
            ("chatflowid", json!(p.flow_id)),
            ("chatType", json!(p.chat_type)),
            ("chatId", json!(p.chat_id)),
            ("sessionId", json!(p.session_id)),
            ("executionId", json!(out.execution_id)),
            ("leadEmail", json!(p.lead_email)),
        ])
    };
    let mut user_msg = base("userMessage", &out.user_message);
    if !files.is_empty() {
        user_msg.insert("fileUploads".into(), json!(&files));
    }
    state.db.insert(&schema::CHAT_MESSAGE, user_msg).await?;
    let mut api_msg = base("apiMessage", &out.text);
    for k in [
        "usedTools",
        "sourceDocuments",
        "artifacts",
        "fileAnnotations",
    ] {
        if let Some(v) = out.last_output.get(k).filter(|v| !v.is_null()) {
            api_msg.insert(k.into(), v.clone());
        }
    }
    if let Some(a) = &out.action {
        api_msg.insert("action".into(), a.clone());
    }
    // Suggested next questions, made before the answer is saved, as in the original.
    let follow_ups = match json_col(&flow_row, "followUpPrompts") {
        Some(settings) if settings["status"] == true && !out.text.trim().is_empty() => {
            crate::followups::generate(state, &workspace_id, &settings, &out.text).await
        }
        _ => None,
    };
    if let Some(q) = &follow_ups {
        api_msg.insert("followUpPrompts".into(), json!(q));
    }
    let api_msg = state.db.insert(&schema::CHAT_MESSAGE, api_msg).await?;
    let action = out.action.clone().map(|a| a.to_string());
    state
        .db
        .update(
            &schema::EXECUTION,
            &out.execution_id,
            obj([("action", json!(action))]),
        )
        .await?;

    let mut resp = obj([
        ("text", json!(out.text)),
        ("question", json!(out.question)),
        ("form", json!(out.form)),
        ("chatId", json!(p.chat_id)),
        ("chatMessageId", api_msg["id"].clone()),
        (
            "followUpPrompts",
            follow_ups.map_or(Value::Null, |q| json!(json!(q).to_string())),
        ),
        ("executionId", json!(out.execution_id)),
        ("agentFlowExecutedData", json!(out.executed_data)),
        ("sessionId", json!(p.session_id)),
        ("status", json!(out.status.as_str())),
    ]);
    if let Some(a) = out.action {
        resp.insert("action".into(), a);
    }
    if !files.is_empty() {
        resp.insert("fileUploads".into(), json!(files));
    }
    for k in [
        "usedTools",
        "sourceDocuments",
        "artifacts",
        "fileAnnotations",
    ] {
        if let Some(v) = out.last_output.get(k).filter(|v| !v.is_null()) {
            resp.insert(k.into(), v.clone());
        }
    }
    Ok(Value::Object(resp))
}

/// Runs a prediction whose events go to `live`, then closes the stream.
pub async fn run_streamed(state: &AppState, p: Prediction, live: &LiveRun) -> ApiResult<Value> {
    let flow_id = p.flow_id.clone();
    let r = run_prediction(state, p).await;
    match &r {
        Ok(v) => {
            read_aloud(state, &flow_id, v, live).await;
            let keys = [
                "chatId",
                "chatMessageId",
                "question",
                "sessionId",
                "executionId",
                "followUpPrompts",
                "action",
                "fileUploads",
                "fileAnnotations",
            ];
            live.metadata(
                keys.iter()
                    .filter_map(|k| {
                        v.get(*k)
                            .filter(|x| !x.is_null())
                            .map(|x| (k.to_string(), x.clone()))
                    })
                    .collect(),
            );
        }
        Err(e) if e.status == 499 => live.push(&StreamEvent::abort()),
        Err(e) => live.push(&StreamEvent::error(&e.message)),
    }
    live.finish();
    r
}

/// « Automatically play audio »: the answer is read in the stream, before its metadata.
async fn read_aloud(state: &AppState, flow_id: &str, v: &Value, live: &LiveRun) {
    let Some(words) = v["text"].as_str().filter(|t| !t.trim().is_empty()) else {
        return;
    };
    let Ok(Some(flow)) = state.db.get(&schema::CHAT_FLOW, flow_id).await else {
        return;
    };
    let Some((key, c)) = crate::tts::of_flow(&flow).filter(|_| crate::tts::auto_play(&flow)) else {
        return;
    };
    let text_of = |k: &str| v[k].as_str().unwrap_or("").to_string();
    let (chat, message) = (text_of("chatId"), text_of("chatMessageId"));
    let ws = str_col(&flow, "workspaceId").to_string();
    let mut emit = |e: &str, d: Value| {
        live.push(&StreamEvent::new(e, d));
        true
    };
    if let Err(e) =
        crate::tts::narrate(state, &ws, key, &c, words, &chat, &message, &mut emit).await
    {
        // As in the original, a failed reading only ends the audio: the answer is already given.
        tracing::warn!("Text to Speech ({}) failed: {e}", crate::tts::label(key));
        live.push(&StreamEvent::new(
            "tts_end",
            json!({"chatMessageId": message}),
        ));
    }
}

async fn respond(state: AppState, mut p: Prediction) -> ApiResult<Response> {
    if p.streaming {
        // As in the original, an answer that is rewritten comes in one piece.
        let flow = state.db.get(&schema::CHAT_FLOW, &p.flow_id).await?;
        p.streaming = flow.is_some_and(|f| post_processing(&f).is_none());
    }
    if !p.streaming {
        // Spawned: a client that disconnects does not leave the execution unfinished.
        let r = tokio::spawn(async move { run_prediction(&state, p).await })
            .await
            .map_err(ApiError::internal)?;
        return Ok(Json(r?).into_response());
    }
    let live = Arc::new(LiveRun::default());
    p.sink = live.clone();
    let resp = live.response();
    tokio::spawn(async move {
        let _ = run_streamed(&state, p, &live).await;
    });
    Ok(resp)
}

/// Allowed domains of a flow. The pages of this server, such as the shared chatbot, are always accepted.
pub fn check_origin(
    state: &AppState,
    flow: &Map<String, Value>,
    h: &HeaderMap,
) -> Result<(), ApiError> {
    let chatbot = json_col(flow, "chatbotConfig");
    let origins: Vec<String> = chatbot
        .as_ref()
        .and_then(|c| c["allowedOrigins"].as_array())
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .map(|s| s.trim().trim_end_matches('/').to_lowercase())
                .collect()
        })
        .unwrap_or_default();
    if let Some(origin) = h.get(ORIGIN).and_then(|v| v.to_str().ok())
        && !origins.is_empty()
        && !origins.contains(&origin.to_lowercase())
        && !crate::auth::own_page(state, h, origin)
    {
        let m = chatbot
            .as_ref()
            .and_then(|c| c["allowedOriginsError"].as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("This site is not allowed to access this chatbot");
        return Err(ApiError::new(403, m));
    }
    Ok(())
}

/// Access of an external caller to a flow: allowed domains, then the API key bound to the flow.
pub async fn check_flow_access(
    state: &AppState,
    flow: &Map<String, Value>,
    h: &HeaderMap,
) -> Result<(), ApiError> {
    check_origin(state, flow, h)?;
    let key_id = str_col(flow, "apikeyid");
    if key_id.is_empty() {
        return Ok(());
    }
    let key = match bearer(h) {
        Some(k) => find_api_key(state, k).await?,
        None => None,
    };
    let ok = key.is_some_and(|k| {
        str_col(&k, "id") == key_id && str_col(&k, "workspaceId") == str_col(flow, "workspaceId")
    });
    if ok {
        Ok(())
    } else {
        Err(ApiError::unauthorized())
    }
}

/// `POST /prediction/:id`
pub async fn external(
    State(s): State<AppState>,
    Path(id): Path<String>,
    h: HeaderMap,
    caller: Caller,
    Json(body): Json<Value>,
) -> ApiResult<Response> {
    let flow =
        s.db.get(&schema::CHAT_FLOW, &id)
            .await?
            .ok_or_else(|| ApiError::not_found(format!("Chatflow {id} not found")))?;
    if let Some(r) = refused(&s, &flow, &caller).await {
        return Ok(r);
    }
    check_flow_access(&s, &flow, &h).await?;
    respond(s, Prediction::from_body(&id, &body)?).await
}

/// `POST /internal-prediction/:id`: UI chat, requires a session on the flow's workspace.
pub async fn internal(
    State(s): State<AppState>,
    Path(id): Path<String>,
    user: User,
    Json(body): Json<Value>,
) -> ApiResult<Response> {
    user.need("agentflows:view,agentflows:update,chatflows:view")?;
    if s.db
        .count(
            &schema::CHAT_FLOW,
            &Query::new()
                .eq("id", id.as_str())
                .eq("workspaceId", user.ws()),
        )
        .await?
        == 0
    {
        return Err(ApiError::not_found(format!("Chatflow {id} not found")));
    }
    let mut p = Prediction::from_body(&id, &body)?;
    p.internal = true;
    p.chat_type = "INTERNAL".into();
    respond(s, p).await
}

pub async fn abort(
    State(s): State<AppState>,
    Path((flow_id, chat_id)): Path<(String, String)>,
    h: HeaderMap,
) -> ApiResult {
    if let Some(flow) = s.db.get(&schema::CHAT_FLOW, &flow_id).await? {
        check_origin(&s, &flow, &h)?;
    }
    abort_run(&s, &flow_id, &chat_id);
    Ok(Json(
        json!({"status": 200, "message": "Chat message aborted"}),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn override_is_denied_by_default_and_filtered() {
        let flow: FlowData = serde_json::from_value(json!({"nodes": [{"id": "llmAgentflow_0", "position": {"x": 0, "y": 0}, "data": {"id": "llmAgentflow_0", "name": "llmAgentflow", "label": "LLM"}}], "edges": []})).unwrap();
        let wanted = || {
            obj([
                ("llmModel", json!("x")),
                ("llmReturnResponseAs", json!("y")),
            ])
        };
        assert!(filter_override(&flow, None, wanted()).is_empty());
        let cfg = json!({"overrideConfig": {"status": true, "nodes": {"LLM": [{"name": "llmModel", "enabled": true}, {"name": "llmReturnResponseAs", "enabled": false}]}}});
        assert_eq!(
            filter_override(&flow, Some(&cfg), wanted()),
            obj([("llmModel", json!({"llmAgentflow_0": "x"}))])
        );
    }

    #[test]
    fn a_parameter_is_only_changed_where_it_is_turned_on() {
        let node = |id: &str, label: &str, credential: &str| {
            json!({"id": id, "position": {"x": 0, "y": 0}, "data": {"id": id, "name": "llmAgentflow", "label": label,
                "inputParams": [{"name": "llmModel", "type": "asyncOptions", "loadConfig": true}],
                "inputs": {"llmModelConfig": {"FLOWISE_CREDENTIAL_ID": credential, "temperature": 1}}}})
        };
        let nodes = json!({"nodes": [node("a", "A", "c1"), node("b", "B", ""), node("c", "C", "")], "edges": []});
        let flow: FlowData = serde_json::from_value(nodes).unwrap();
        let on = json!([{"name": "llmModelConfig", "enabled": true}]);
        let cfg = json!({"overrideConfig": {"status": true, "nodes": {"A": on, "B": on}}});
        let ask = |v: Value| filter_override(&flow, Some(&cfg), obj([("llmModelConfig", v)]));
        // A key is never sent to an address chosen by the caller, nor replaced.
        let v = json!({"temperature": 0, "baseUrl": "http://x", "FLOWISE_CREDENTIAL_ID": "other"});
        assert_eq!(
            ask(v.clone())["llmModelConfig"],
            json!({"a": {"temperature": 0}, "b": {"temperature": 0, "baseUrl": "http://x"}})
        );
        assert_eq!(ask(json!(v.to_string())), ask(v));
        let one = ask(json!({"b": {"temperature": 0}, "c": {"temperature": 0}}));
        assert_eq!(one["llmModelConfig"], json!({"b": {"temperature": 0}}));
    }

    #[test]
    fn the_function_is_read_in_both_forms() {
        let of = |c: Value| {
            let c = json!({"postProcessing": c}).to_string();
            post_processing(&obj([("chatbotConfig", json!(c))]))
        };
        let twice = json!({"enabled": true, "customFunction": "\"return 1\""});
        assert_eq!(of(twice).as_deref(), Some("return 1"));
        let plain = json!({"enabled": true, "customFunction": "return 1"});
        assert_eq!(of(plain).as_deref(), Some("return 1"));
        assert!(of(json!({"enabled": false, "customFunction": "return 1"})).is_none());
    }

    #[test]
    fn server_secrets_are_not_runtime_variables() {
        assert!(
            is_secret_env("FLOWISE_SECRETKEY_OVERWRITE") && is_secret_env("JWT_AUTH_TOKEN_SECRET")
        );
        assert!(!is_secret_env("MY_REGION"));
    }

    #[test]
    fn images_are_only_named() {
        let up = json!({"name": "a.png", "type": "file", "mime": "image/png", "data": "data:,"});
        assert!(is_image(&up));
        assert!(!is_image(
            &json!({"name": "a.svg", "type": "file:full", "mime": "image/svg+xml"})
        ));
        let local = json!({"type": "url", "data": "file:///etc/passwd"});
        assert!(is_image(&local) && image_address(&local).is_none());
        let files = json!([
            {"name": "a.png", "type": "stored-file", "mime": "image/png"},
            {"name": "b.txt", "type": "stored-file:full", "mime": "text/plain"},
            {"name": "c", "type": "url", "mime": "image/png", "data": "https://x/c"}
        ]);
        assert_eq!(
            image_refs(&files, "c/1"),
            [
                json!({"mime": "image/png", "file": "c/1/a.png"}),
                json!({"mime": "image/png", "url": "https://x/c"})
            ]
        );
    }
}
