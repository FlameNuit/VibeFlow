//! Agentflow routes (`FONCTIONNALITES/01`, `03`). Only the `AGENTFLOW` type is handled (E2–E4).

use crate::auth::{MaybeUser, User, find_api_key};
use crate::crud::{Qs, deleted, list, owned, paging, required, strip_protected};
use crate::error::{ApiError, ApiResult};
use crate::state::{AppState, obj};
use axum::Json;
use axum::extract::{Path, Query as Params, State};
use axum::http::HeaderMap;
use serde_json::{Map, Value, json};
use vibeflow_db::{Query, date_to_json, json_col, schema, str_col};
use vibeflow_flow_model::display::{inputs_with_defaults, is_displayed};
use vibeflow_flow_model::validation::validate_flow;
use vibeflow_flow_model::{FlowData, InputParam};

const VIEW: &str = "agentflows:view,agentflows:update,chatflows:view,chatflows:update";
const EDIT: &str = "agentflows:create,agentflows:update,chatflows:create,chatflows:update";
const CONFIGURE: &str = "agentflows:config,chatflows:config,agentflows:create,agentflows:update,chatflows:create,chatflows:update";
const SETTINGS: [&str; 8] = [
    "chatbotConfig",
    "apiConfig",
    "analytic",
    "speechToText",
    "textToSpeech",
    "followUpPrompts",
    "apikeyid",
    "isPublic",
];

fn out(mut r: Map<String, Value>) -> Value {
    r.remove("webhookSecret");
    // Holds the token of the MCP publication, which has its own route.
    r.remove("mcpServerConfig");
    Value::Object(r)
}

async fn find(s: &AppState, id: &str) -> Result<Map<String, Value>, ApiError> {
    s.db.get(&schema::CHAT_FLOW, id)
        .await?
        .ok_or_else(|| ApiError::not_found(format!("Chatflow {id} not found")))
}

fn check_body(b: &Map<String, Value>) -> Result<(), ApiError> {
    if let Some(fd) = b.get("flowData") {
        let text = fd
            .as_str()
            .map(str::to_string)
            .unwrap_or_else(|| fd.to_string());
        let flow = FlowData::parse(&text)
            .map_err(|e| ApiError::bad_request(format!("Invalid flowData: {e}")))?;
        if let Some(start) = flow.start_node()
            && start.input_str("startInputType") == "scheduleInput"
            && start.input_str("scheduleInputMode").is_empty()
        {
            return Err(ApiError::bad_request(
                "Schedule Input Mode is required on the Start node when Start Input Type is Schedule.",
            ));
        }
    }
    for k in [
        "chatbotConfig",
        "apiConfig",
        "followUpPrompts",
        "speechToText",
        "textToSpeech",
        "analytic",
    ] {
        if let Some(Value::String(s)) = b.get(k).filter(|v| v.as_str() != Some(""))
            && let Err(e) = serde_json::from_str::<Value>(s)
        {
            return Err(ApiError::bad_request(format!("Invalid {k}: {e}")));
        }
    }
    Ok(())
}

pub async fn index(State(s): State<AppState>, user: User, Params(q): Qs) -> ApiResult {
    user.need(VIEW)?;
    if let Some(t) = q.get("type").filter(|t| !t.is_empty() && *t != "AGENTFLOW") {
        return Err(ApiError::bad_request(format!("Invalid Chatflow Type: {t}")));
    }
    let query = Query::new()
        .eq("workspaceId", user.ws())
        .eq("type", "AGENTFLOW")
        .order("updatedDate", true);
    list(&s, &schema::CHAT_FLOW, query, paging(&q)?, out).await
}

pub async fn get(State(s): State<AppState>, user: User, Path(id): Path<String>) -> ApiResult {
    user.need("agentflows:view,agentflows:update,agentflows:delete,chatflows:view,chatflows:update,chatflows:delete")?;
    Ok(Json(out(owned(
        &s,
        &schema::CHAT_FLOW,
        &user,
        &id,
        "Chatflow",
    )
    .await?)))
}

pub async fn create(
    State(s): State<AppState>,
    user: User,
    Json(b): Json<Map<String, Value>>,
) -> ApiResult {
    user.need(EDIT)?;
    if b.get("type").and_then(Value::as_str).unwrap_or("AGENTFLOW") != "AGENTFLOW" {
        return Err(ApiError::bad_request("Invalid Chatflow Type"));
    }
    check_body(&b)?;
    let name = required(&b, "name")?;
    let mut row = strip_protected(b);
    if let Some(f) = row.get("folderId") {
        let folder = crate::folders::check_folder(&s, user.ws(), f).await?;
        row.insert("folderId".into(), folder);
    }
    row.entry("flowData")
        .or_insert_with(|| json!("{\"nodes\":[],\"edges\":[]}"));
    row.extend(obj([
        ("name", json!(name)),
        ("type", json!("AGENTFLOW")),
        ("workspaceId", json!(user.ws())),
    ]));
    let row = s.db.insert(&schema::CHAT_FLOW, row).await?;
    crate::triggers::sync_schedule(&s, &row).await?;
    Ok(Json(out(row)))
}

pub async fn update(
    State(s): State<AppState>,
    user: User,
    Path(id): Path<String>,
    Json(b): Json<Map<String, Value>>,
) -> ApiResult {
    // « Edit Configuration » covers the settings kept beside the diagram.
    let settings = !b.is_empty() && b.keys().all(|k| SETTINGS.contains(&k.as_str()));
    user.need(if settings { CONFIGURE } else { EDIT })?;
    owned(&s, &schema::CHAT_FLOW, &user, &id, "Chatflow").await?;
    check_body(&b)?;
    if b.contains_key("name") {
        required(&b, "name")?;
    }
    let mut b = strip_protected(b);
    b.remove("type");
    if let Some(f) = b.get("folderId") {
        let folder = crate::folders::check_folder(&s, user.ws(), f).await?;
        b.insert("folderId".into(), folder);
    }
    if let Some(k) = b
        .get("apikeyid")
        .and_then(Value::as_str)
        .filter(|k| !k.is_empty())
    {
        owned(&s, &schema::APIKEY, &user, k, "API key").await?;
    }
    let row =
        s.db.update(&schema::CHAT_FLOW, &id, b)
            .await?
            .ok_or_else(|| ApiError::not_found(format!("Chatflow {id} not found")))?;
    crate::triggers::sync_schedule(&s, &row).await?;
    Ok(Json(out(row)))
}

pub async fn delete(State(s): State<AppState>, user: User, Path(id): Path<String>) -> ApiResult {
    user.need("agentflows:delete,chatflows:delete")?;
    let flow = owned(&s, &schema::CHAT_FLOW, &user, &id, "Chatflow").await?;
    Ok(deleted(remove_flow(&s, &flow).await?))
}

/// Deletes a flow with its messages, its schedules and its files.
pub async fn remove_flow(s: &AppState, flow: &Map<String, Value>) -> Result<u64, ApiError> {
    let id = str_col(flow, "id").to_string();
    crate::predict::abort_run(s, &id, "");
    let n = s.db.delete(&schema::CHAT_FLOW, &id).await?;
    crate::storage::remove_flow(s, flow).await;
    for t in [
        &schema::CHAT_MESSAGE,
        &schema::CHAT_MESSAGE_FEEDBACK,
        &schema::UPSERT_HISTORY,
        &schema::LEAD,
    ] {
        s.db.delete_where(t, &Query::new().eq("chatflowid", id.as_str()))
            .await?;
    }
    s.db.delete_where(
        &schema::SCHEDULE_RECORD,
        &Query::new().eq("targetId", id.as_str()),
    )
    .await?;
    Ok(n)
}

pub async fn has_changed(
    State(s): State<AppState>,
    user: User,
    Path((id, last)): Path<(String, String)>,
) -> ApiResult {
    user.need(EDIT)?;
    let f = owned(&s, &schema::CHAT_FLOW, &user, &id, "Chatflow").await?;
    Ok(Json(
        json!({"hasChanged": str_col(&f, "updatedDate") != date_to_json(&last)}),
    ))
}

/// Flows bound to an API key, plus the unprotected flows of its workspace unless `keyonly`.
pub async fn by_api_key(
    State(s): State<AppState>,
    Path(key): Path<String>,
    Params(q): Qs,
) -> ApiResult {
    let k = find_api_key(&s, &key)
        .await?
        .ok_or_else(ApiError::unauthorized)?;
    let rows =
        s.db.find(
            &schema::CHAT_FLOW,
            &Query::new()
                .eq("workspaceId", str_col(&k, "workspaceId"))
                .eq("type", "AGENTFLOW")
                .order("name", false),
        )
        .await?;
    let only = q.contains_key("keyonly");
    let flows: Vec<Value> = rows
        .into_iter()
        .filter(|r| {
            str_col(r, "apikeyid") == str_col(&k, "id")
                || (!only && str_col(r, "apikeyid").is_empty())
        })
        .map(out)
        .collect();
    Ok(Json(json!(flows)))
}

pub async fn webhook_secret_set(
    State(s): State<AppState>,
    user: User,
    Path(id): Path<String>,
) -> ApiResult {
    user.need("agentflows:update,chatflows:update")?;
    owned(&s, &schema::CHAT_FLOW, &user, &id, "Chatflow").await?;
    let secret = vibeflow_crypto::random_token(48);
    let enc = vibeflow_crypto::aes_encrypt_cryptojs(&secret, &s.secrets.encryption_key);
    s.db.update(
        &schema::CHAT_FLOW,
        &id,
        obj([
            ("webhookSecret", json!(enc)),
            ("webhookSecretConfigured", json!(true)),
        ]),
    )
    .await?;
    // Shown once: only the encrypted value is kept.
    Ok(Json(json!({"webhookSecret": secret})))
}

pub async fn webhook_secret_clear(
    State(s): State<AppState>,
    user: User,
    Path(id): Path<String>,
) -> ApiResult {
    user.need("agentflows:update,chatflows:update")?;
    owned(&s, &schema::CHAT_FLOW, &user, &id, "Chatflow").await?;
    s.db.update(
        &schema::CHAT_FLOW,
        &id,
        obj([
            ("webhookSecret", Value::Null),
            ("webhookSecretConfigured", json!(false)),
        ]),
    )
    .await?;
    Ok(Json(json!({"success": true})))
}

/// Keys whose value is a secret wherever they appear in the inputs.
fn is_secret_key(k: &str) -> bool {
    let l = k.to_lowercase();
    matches!(
        l.as_str(),
        "credential"
            | "flowise_credential_id"
            | "authorization"
            | "x-api-key"
            | "x-auth-token"
            | "cookie"
            | "mcpserverconfig"
    ) || ["secret", "password", "apikey"]
        .iter()
        .any(|p| l.contains(p))
}

/// Removes credentials, secret inputs and authentication headers (`sanitizeFlowDataForPublicEndpoint`).
pub fn sanitize_public(text: &str) -> String {
    fn scrub(v: &mut Value) {
        match v {
            Value::Object(m) => {
                m.retain(|k, _| !is_secret_key(k));
                // OpenAPI Toolkit: its file, its headers and its code describe a private service.
                if ["openApiFile", "openApiLink", "selectedEndpoints"]
                    .iter()
                    .any(|k| m.contains_key(*k))
                {
                    m.retain(|k, _| {
                        !matches!(
                            k.as_str(),
                            "openApiFile"
                                | "openApiLink"
                                | "yamlFile"
                                | "headers"
                                | "customCode"
                                | "selectedServer"
                                | "selectedEndpoints"
                        )
                    });
                }
                m.values_mut().for_each(scrub);
            }
            Value::Array(a) => {
                a.retain(|x| {
                    !x.get("key")
                        .and_then(Value::as_str)
                        .is_some_and(is_secret_key)
                });
                a.iter_mut().for_each(scrub);
            }
            // JSON given as text (headers typed in a text field).
            Value::String(s) if s.trim_start().starts_with(['{', '[']) => {
                if let Ok(mut inner) = serde_json::from_str::<Value>(s) {
                    scrub(&mut inner);
                    *s = inner.to_string();
                }
            }
            _ => {}
        }
    }
    let Ok(mut flow) = FlowData::parse(text) else {
        return "{\"nodes\":[],\"edges\":[]}".into();
    };
    for n in &mut flow.nodes {
        let secret: Vec<String> = n
            .data
            .input_params
            .iter()
            .filter(|p| {
                matches!(
                    p.param_type.as_str(),
                    "password" | "file" | "folder" | "credential"
                )
            })
            .map(|p| p.name.clone())
            .collect();
        n.data.inputs.retain(|k, _| !secret.contains(k));
        let mut inputs = Value::Object(std::mem::take(&mut n.data.inputs));
        scrub(&mut inputs);
        if let Value::Object(m) = inputs {
            n.data.inputs = m;
        }
        n.data.extra.remove("credential");
    }
    flow.to_json()
}

fn public_config(f: &Map<String, Value>) -> Value {
    let mut c = json_col(f, "chatbotConfig")
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}));
    if let Some(m) = c.as_object_mut() {
        // Nor the code that rewrites the answers.
        m.retain(|k, _| !k.starts_with("allowedOrigins") && k != "postProcessing");
    }
    c
}

pub async fn public(
    State(s): State<AppState>,
    MaybeUser(u): MaybeUser,
    Path(id): Path<String>,
) -> ApiResult {
    let f = find(&s, &id).await?;
    if f.get("isPublic") != Some(&json!(true))
        && !u.is_some_and(|u| u.ws() == str_col(&f, "workspaceId"))
    {
        return Err(ApiError::unauthorized());
    }
    Ok(Json(json!({
        "id": id,
        "name": f["name"],
        "type": f["type"],
        "isPublic": f["isPublic"],
        // The page cannot send this key: it says so instead of failing at the first question.
        "apikeyid": f["apikeyid"],
        "flowData": sanitize_public(str_col(&f, "flowData")),
        "chatbotConfig": public_config(&f).to_string(),
    })))
}

/// What the chat widget needs. The flow may not be public: only the form of the first question is given.
pub async fn public_chatbot_config(
    State(s): State<AppState>,
    Path(id): Path<String>,
    h: HeaderMap,
) -> ApiResult {
    let f = find(&s, &id).await?;
    crate::predict::check_origin(&s, &f, &h)?;
    let mut c = public_config(&f);
    // The answers are only read aloud when the flow is public.
    let speaks = f.get("isPublic") == Some(&json!(true)) && crate::tts::of_flow(&f).is_some();
    c["uploads"] = upload_caps(&f);
    c["uploads"]["isTTSEnabled"] = json!(speaks);
    c["isTTSEnabled"] = json!(speaks);
    c["requiresApiKey"] = json!(!str_col(&f, "apikeyid").is_empty());
    let shown = serde_json::from_str::<Value>(&sanitize_public(str_col(&f, "flowData")));
    let nodes = shown.unwrap_or_default()["nodes"].take();
    let nodes = nodes.as_array().into_iter().flatten();
    let start = nodes
        .filter(|n| n["data"]["name"] == "startAgentflow")
        .map(|n| {
            let mut inputs = n["data"]["inputs"].clone();
            if let Some(m) = inputs.as_object_mut() {
                m.retain(|k, _| k == "startInputType" || k.starts_with("form"));
            }
            json!({"id": n["id"], "position": {"x": 0, "y": 0},
                "data": {"id": n["id"], "name": "startAgentflow", "label": "Start", "inputs": inputs}})
        });
    let form = json!({"nodes": start.collect::<Vec<_>>(), "edges": []});
    c["flowData"] = json!(form.to_string());
    Ok(Json(c))
}

/// Whether a model of the flow receives images (« Allow Image Uploads » in its settings).
fn accepts_images(f: &Map<String, Value>) -> bool {
    let Ok(flow) = FlowData::parse(str_col(f, "flowData")) else {
        return false;
    };
    flow.nodes.iter().any(|n| {
        ["agentModel", "llmModel", "conditionAgentModel"]
            .iter()
            .any(|k| {
                let config = match n.data.inputs.get(&format!("{k}Config")) {
                    Some(Value::Object(m)) => m.clone(),
                    Some(Value::String(t)) => serde_json::from_str(t).unwrap_or_default(),
                    _ => return false,
                };
                vibeflow_llm::takes_images(&n.input_str(k), &config)
            })
    })
}

/// Uploads accepted by a flow: text files and documents when « full file upload » is enabled, images when one
/// of its models receives them.
pub fn upload_caps(f: &Map<String, Value>) -> Value {
    let types = crate::uploads::extensions(f);
    let full = !types.is_empty();
    let files = if full {
        json!([{"fileTypes": types, "maxUploadSize": crate::uploads::MAX_FILE_MB}])
    } else {
        json!([])
    };
    let images = accepts_images(f);
    let image_types = if images {
        json!([{"fileTypes": crate::storage::IMAGE_TYPES, "maxUploadSize": crate::storage::MAX_IMAGE_MB}])
    } else {
        json!([])
    };
    json!({
        "isSpeechToTextEnabled": crate::stt::of_flow(f).is_some(),
        "isTTSEnabled": crate::tts::of_flow(f).is_some(),
        "isImageUploadAllowed": images,
        "isRAGFileUploadAllowed": false,
        "isFullFileUploadAllowed": full,
        "imgUploadSizeAndTypes": image_types,
        "fileUploadSizeAndTypes": files,
    })
}

pub async fn streaming(
    State(s): State<AppState>,
    Path(id): Path<String>,
    h: HeaderMap,
) -> ApiResult {
    let f = find(&s, &id).await?;
    crate::predict::check_origin(&s, &f, &h)?;
    let rewritten = crate::predict::post_processing(&f).is_some();
    Ok(Json(json!({"isStreaming": !rewritten})))
}

/// Type of a parameter in the list of what a call may change.
fn kind(p: &InputParam) -> String {
    let names = |l: &[Value]| {
        let l = l.iter().filter_map(|o| o["name"].as_str());
        l.collect::<Vec<_>>().join(", ")
    };
    match (&p.options, p.param_type.as_str()) {
        (Some(l), "options" | "multiOptions") => names(l),
        (_, "asyncOptions" | "asyncMultiOptions" | "options") => "string".into(),
        (_, t) => t.into(),
    }
}

/// Parameters of a node that `overrideConfig` can change, those shown in its settings. Credentials,
/// secrets and files are not among them.
pub fn node_parameters(
    node: &str,
    node_id: &str,
    params: &[InputParam],
    inputs: &Map<String, Value>,
) -> Vec<Value> {
    let inputs = inputs_with_defaults(params, inputs);
    let mut out = vec![];
    for p in params {
        if matches!(
            p.param_type.as_str(),
            "credential" | "password" | "file" | "folder"
        ) || !is_displayed(p, &inputs, None)
        {
            continue;
        }
        let row = |label: String, name: String, kind: String, schema: Option<Value>| {
            let mut r = json!({"node": node, "nodeId": node_id, "label": label, "name": name, "type": kind});
            if let Some(s) = schema {
                r["schema"] = s;
            }
            r
        };
        let schema = p.array.as_ref().map(|a| {
            let fields = a.iter().map(|f| (f.name.clone(), json!(kind(f))));
            Value::Object(fields.collect())
        });
        out.push(row(p.label.clone(), p.name.clone(), kind(p), schema));
        if p.load_config != Some(true) {
            continue;
        }
        let name = format!("{}Config", p.name);
        let config = match inputs.get(&name) {
            Some(Value::Object(m)) => m.clone(),
            Some(Value::String(t)) => serde_json::from_str(t).unwrap_or_default(),
            _ => continue,
        };
        let fields = config
            .iter()
            .filter(|(k, _)| **k != p.name && !k.to_lowercase().contains("credential"));
        let schema = fields.map(|(k, v)| {
            let t = match v {
                Value::Bool(_) => "boolean",
                Value::Number(_) => "number",
                Value::Array(_) => "array",
                Value::Object(_) => "object",
                _ => "string",
            };
            (k.clone(), json!(t))
        });
        let schema = Value::Object(schema.collect());
        out.push(row(
            format!("{} Config", p.label),
            name,
            "json".into(),
            Some(schema),
        ));
    }
    out
}

/// `GET /flow-config/:id`: parameters of the nodes of a flow that `overrideConfig` can change.
pub async fn parameters(
    State(s): State<AppState>,
    user: User,
    Path(id): Path<String>,
) -> ApiResult {
    user.need(VIEW)?;
    let f = owned(&s, &schema::CHAT_FLOW, &user, &id, "Chatflow").await?;
    let flow = FlowData::parse(str_col(&f, "flowData"))
        .map_err(|e| ApiError::internal(format!("Invalid flow data: {e}")))?;
    let out: Vec<Value> = flow
        .executable_nodes()
        .flat_map(|n| node_parameters(&n.data.label, &n.id, &n.data.input_params, &n.data.inputs))
        .collect();
    Ok(Json(json!(out)))
}

pub async fn uploads(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult {
    Ok(Json(upload_caps(&find(&s, &id).await?)))
}

fn issues(flow: &FlowData) -> Json<Value> {
    Json(json!(validate_flow(
        flow,
        Some(&|inputs| crate::triggers::resolve_cron(inputs).err())
    )))
}

pub async fn validate_saved(
    State(s): State<AppState>,
    user: User,
    Path(id): Path<String>,
) -> ApiResult {
    user.need(VIEW)?;
    let f = owned(&s, &schema::CHAT_FLOW, &user, &id, "Flow").await?;
    Ok(issues(&FlowData::parse(str_col(&f, "flowData")).map_err(
        |e| ApiError::internal(format!("Invalid flow data: {e}")),
    )?))
}

/// Validates an unsaved flow (`POST /agentflowv2-generator/validate`).
pub async fn validate_body(user: User, Json(b): Json<Value>) -> ApiResult {
    user.need("agentflows:create,agentflows:update")?;
    Ok(issues(&serde_json::from_value(b).map_err(|e| {
        ApiError::bad_request(format!("Invalid flow: {e}"))
    })?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn public_flow_has_no_secret() {
        let flow = json!({"nodes": [{"id": "httpAgentflow_0", "position": {"x": 0, "y": 0}, "data": {
            "id": "httpAgentflow_0", "name": "httpAgentflow", "label": "HTTP", "credential": "CRED-ID",
            "inputParams": [{"label": "T", "name": "tok", "type": "password"}],
            "inputs": {
                "tok": "PLAIN-TOKEN", "url": "https://x",
                "headers": [{"key": "Authorization", "value": "Bearer SECRET1"}, {"key": "Accept", "value": "json"}],
                "requestsGetHeaders": "{\"x-api-key\": \"SECRET3\"}",
                "llmModelConfig": {"FLOWISE_CREDENTIAL_ID": "CRED-ID", "openAIApiKey": "SECRET2", "modelName": "m"},
                "agentTools": [{"agentSelectedToolConfig": {"openApiLink": "https://SECRET4", "headers": "{\"X-Mine\": \"SECRET5\"}", "customCode": "SECRET6"}}]
            }
        }}], "edges": []});
        let text = sanitize_public(&flow.to_string());
        for s in [
            "CRED-ID",
            "PLAIN-TOKEN",
            "SECRET1",
            "SECRET2",
            "SECRET3",
            "SECRET4",
            "SECRET5",
            "SECRET6",
        ] {
            assert!(!text.contains(s), "{s} leaked: {text}");
        }
        assert!(
            text.contains("https://x") && text.contains("Accept") && text.contains("modelName")
        );
    }
}
