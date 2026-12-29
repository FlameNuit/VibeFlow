//! Shared model helpers: model instantiation from `<param>` + `<param>Config`, memory,
//! streamed calls and structured output.

use crate::{as_array, as_object, text};
use base64::Engine;
use serde_json::{Map, Value, json};
use vibeflow_llm::{
    ChatMessage, ChatModel, ChatRequest, ChatResponse, ImagePart, LlmError, Role, StreamDelta,
};
use vibeflow_node_api::events::{StreamEvent, rewrite_provider_error};
use vibeflow_node_api::runtime::NodeRunContext;
use vibeflow_node_api::{HistoryMessage, NodeError};

pub fn llm_error(e: LlmError) -> NodeError {
    match e {
        LlmError::Aborted => NodeError::Aborted,
        other => NodeError::Message(rewrite_provider_error(&other.to_string())),
    }
}

/// Instantiates the chat model selected in `ctx.inputs[key]` with its `keyConfig`.
pub async fn load_model(
    ctx: &NodeRunContext,
    key: &str,
) -> Result<(Box<dyn ChatModel>, Map<String, Value>), NodeError> {
    let name = ctx.input_str(key);
    if name.is_empty() {
        return Err(NodeError::Message(format!(
            "Model is required for node {}",
            ctx.node_label
        )));
    }
    let config = as_object(ctx.inputs.get(&format!("{key}Config")));
    let cred_id = ["credential", "FLOWISE_CREDENTIAL_ID"]
        .iter()
        .map(|k| config.get(*k).map(text).unwrap_or_default())
        .find(|s| !s.is_empty());
    let credential = match cred_id {
        Some(id) => ctx.services.credential(&id).await?,
        None => Map::new(),
    };
    let model = vibeflow_llm::create_chat_model(&name, &config, &credential).map_err(llm_error)?;
    Ok((model, config))
}

/// Whether the model selected in `ctx.inputs[key]` receives images (« Allow Image Uploads »).
pub fn takes_images(ctx: &NodeRunContext, key: &str) -> bool {
    let config = as_object(ctx.inputs.get(&format!("{key}Config")));
    vibeflow_llm::takes_images(&ctx.input_str(key), &config)
}

/// Images of the question for the model selected in `ctx.inputs[key]`. A previous node of this
/// execution may have put them in the memory: they are then not sent twice.
pub fn question_images(ctx: &NodeRunContext, key: &str, memory: &[ChatMessage]) -> Vec<ImagePart> {
    if !takes_images(ctx, key) {
        return vec![];
    }
    let runtime: Vec<ImagePart> = ctx
        .runtime_chat_history
        .iter()
        .flat_map(images_of)
        .collect();
    let known = |i: &ImagePart| runtime.contains(i) && memory.iter().any(|m| m.images.contains(i));
    ctx.images
        .iter()
        .filter_map(|v| serde_json::from_value(v.clone()).ok())
        .filter(|i| !known(i))
        .collect()
}

fn images_of(h: &HistoryMessage) -> Vec<ImagePart> {
    h.extra
        .get("images")
        .and_then(|v| serde_json::from_value(v.clone()).ok())
        .unwrap_or_default()
}

/// Messages shown in the trace of a node: the images are only named.
pub fn trace_messages<'a>(messages: impl IntoIterator<Item = &'a ChatMessage>) -> Value {
    let name = |i: &ImagePart| {
        let file = i.file.as_deref().map(|f| f.rsplit('/').next().unwrap_or(f));
        file.or(i.url.as_deref()).unwrap_or("image").to_string()
    };
    messages
        .into_iter()
        .map(|m| {
            let mut v = json!({"role": m.role.as_str(), "content": m.content});
            if !m.images.is_empty() {
                v["images"] = m.images.iter().map(name).collect();
            }
            v
        })
        .collect()
}

/// Reads the images that are kept as files. One that was deleted since is mentioned in the text:
/// the conversation continues without it.
async fn load_images(ctx: &NodeRunContext, messages: &mut [ChatMessage]) {
    for m in messages {
        let mut lost = vec![];
        for i in m.images.iter_mut().filter(|i| i.data.is_none()) {
            let Some(file) = &i.file else { continue };
            match ctx.services.stored_file(&ctx.flow_id, file).await {
                Ok(b) => i.data = Some(base64::engine::general_purpose::STANDARD.encode(b)),
                Err(_) => lost.push(file.rsplit('/').next().unwrap_or(file).to_string()),
            }
        }
        m.images.retain(|i| i.data.is_some() || i.url.is_some());
        for name in lost {
            m.content
                .push_str(&format!("\n[The image {name} is no longer available]"));
        }
    }
}

/// Maps a stored history message to a model message (`userMessage`/`apiMessage` roles included).
pub fn to_chat_message(h: &HistoryMessage) -> ChatMessage {
    let role = match h.role.as_str() {
        "userMessage" | "user" | "human" => Role::User,
        "apiMessage" | "assistant" | "ai" => Role::Assistant,
        "system" | "developer" => Role::System,
        "tool" => Role::Tool,
        _ => Role::User,
    };
    let mut m = ChatMessage::new(role, h.content.clone());
    m.images = images_of(h);
    m
}

pub fn to_history(m: &ChatMessage) -> HistoryMessage {
    let mut extra = Map::new();
    if !m.images.is_empty() {
        extra.insert("images".into(), json!(m.images));
    }
    HistoryMessage {
        role: m.role.as_str().to_string(),
        content: m.content.clone(),
        extra,
    }
}

/// Messages configured on the node (`<prefix>Messages: [{role, content}]`).
pub fn configured_messages(ctx: &NodeRunContext, key: &str) -> Vec<ChatMessage> {
    as_array(ctx.inputs.get(key))
        .iter()
        .filter_map(|m| {
            let content = m.get("content").map(text).unwrap_or_default();
            if content.trim().is_empty() {
                return None;
            }
            let role = m.get("role").map(text).unwrap_or_else(|| "user".into());
            let role = if role == "developer" {
                Role::System
            } else {
                Role::parse(&role)
            };
            Some(ChatMessage::new(role, content))
        })
        .collect()
}

/// Rough size of a message; an image costs about a thousand tokens with the usual providers.
fn tokens_of(m: &ChatMessage) -> usize {
    m.content.len() / 4 + 4 + m.images.len() * 1000
}

fn estimate_tokens(msgs: &[ChatMessage]) -> usize {
    msgs.iter().map(tokens_of).sum()
}

async fn summarize(
    model: &dyn ChatModel,
    msgs: &[ChatMessage],
    ctx: &NodeRunContext,
) -> Result<String, NodeError> {
    let transcript = msgs
        .iter()
        .map(|m| format!("{}: {}", m.role.as_str(), m.content))
        .collect::<Vec<_>>()
        .join("\n");
    let req = ChatRequest {
        messages: vec![
            ChatMessage::system(
                "Progressively summarize the conversation provided, keeping every fact, name, decision and open question. Answer with the summary only.",
            ),
            ChatMessage::user(transcript),
        ],
        ..Default::default()
    };
    let r = model
        .chat(req, &mut |_| {}, &ctx.cancel)
        .await
        .map_err(llm_error)?;
    Ok(r.content)
}

/// Whole history; its images are given only to a model that accepts them.
pub fn history_messages(ctx: &NodeRunContext, key: &str) -> Vec<ChatMessage> {
    let images = takes_images(ctx, key);
    let all = ctx
        .past_chat_history
        .iter()
        .chain(ctx.runtime_chat_history.iter());
    all.map(to_chat_message)
        .map(|mut m| {
            if !images {
                m.images.clear();
            }
            m
        })
        .collect()
}

/// History according to the memory settings (`<prefix>EnableMemory`, `<prefix>MemoryType`…).
pub async fn memory_messages(
    ctx: &NodeRunContext,
    prefix: &str,
    model: &dyn ChatModel,
) -> Result<Vec<ChatMessage>, NodeError> {
    let enabled = match ctx.inputs.get(&format!("{prefix}EnableMemory")) {
        None | Some(Value::Null) => true,
        Some(Value::Bool(b)) => *b,
        Some(v) => text(v) == "true",
    };
    if !enabled {
        return Ok(vec![]);
    }
    let all = history_messages(ctx, &format!("{prefix}Model"));
    let kind = ctx.input_str(&format!("{prefix}MemoryType"));
    match kind.as_str() {
        "windowSize" => {
            let n = ctx
                .input_f64(&format!("{prefix}MemoryWindowSize"))
                .unwrap_or(20.0)
                .max(1.0) as usize;
            Ok(all[all.len().saturating_sub(n)..].to_vec())
        }
        "conversationSummary" if !all.is_empty() => {
            let s = summarize(model, &all, ctx).await?;
            Ok(vec![ChatMessage::system(format!(
                "Summary of the conversation so far:\n{s}"
            ))])
        }
        "conversationSummaryBuffer" => {
            let limit = ctx
                .input_f64(&format!("{prefix}MemoryMaxTokenLimit"))
                .unwrap_or(2000.0) as usize;
            if estimate_tokens(&all) <= limit {
                return Ok(all);
            }
            let mut keep = Vec::new();
            let mut tokens = 0;
            for m in all.iter().rev() {
                let t = tokens_of(m);
                if tokens + t > limit / 2 {
                    break;
                }
                tokens += t;
                keep.insert(0, m.clone());
            }
            let older = &all[..all.len() - keep.len()];
            let mut out = vec![ChatMessage::system(format!(
                "Summary of the earlier conversation:\n{}",
                summarize(model, older, ctx).await?
            ))];
            out.extend(keep);
            Ok(out)
        }
        _ => Ok(all),
    }
}

/// Calls the model, streaming tokens/thinking to the client when `stream` is true.
pub async fn call_model(
    ctx: &NodeRunContext,
    model: &dyn ChatModel,
    mut req: ChatRequest,
    stream: bool,
) -> Result<ChatResponse, NodeError> {
    ctx.check_cancelled()?;
    req.stream = stream;
    load_images(ctx, &mut req.messages).await;
    let sink = ctx.sink.clone();
    let chat_id = ctx.chat_id.clone();
    // Clients add up the pieces, then close them at the first event that has a duration.
    let mut thinking: Option<std::time::Instant> = None;
    let ended = |since: std::time::Instant| {
        StreamEvent::thinking("", Some(since.elapsed().as_secs_f64().round() as u64))
    };
    let mut on_delta = |d: StreamDelta| {
        if !stream {
            return;
        }
        match d {
            StreamDelta::Token(t) => {
                if let Some(since) = thinking.take() {
                    sink.emit(&chat_id, ended(since));
                }
                sink.emit(&chat_id, StreamEvent::token(&t));
            }
            StreamDelta::Thinking(t) => {
                thinking.get_or_insert_with(std::time::Instant::now);
                sink.emit(&chat_id, StreamEvent::thinking(&t, None));
            }
        }
    };
    let r = model.chat(req, &mut on_delta, &ctx.cancel).await;
    if let Some(since) = thinking {
        ctx.emit(ended(since));
    }
    let r = r.map_err(llm_error)?;
    if stream && let Some(u) = &r.usage {
        ctx.emit(StreamEvent::usage_metadata(
            serde_json::to_value(u).unwrap_or(Value::Null),
        ));
    }
    Ok(r)
}

/// JSON schema built from `<prefix>StructuredOutput: [{key, type, enumValues, jsonSchema, description}]`.
pub fn structured_schema(items: &[Value]) -> Option<Value> {
    if items.is_empty() {
        return None;
    }
    let mut props = Map::new();
    let mut required = Vec::new();
    for it in items {
        let key = it.get("key").map(text).unwrap_or_default();
        if key.is_empty() {
            continue;
        }
        let desc = it.get("description").map(text).unwrap_or_default();
        let ty = it.get("type").map(text).unwrap_or_else(|| "string".into());
        let mut schema = match ty.as_str() {
            "number" => json!({"type": "number"}),
            "boolean" => json!({"type": "boolean"}),
            "stringArray" => json!({"type": "array", "items": {"type": "string"}}),
            "enum" => {
                let values: Vec<String> = it
                    .get("enumValues")
                    .map(text)
                    .unwrap_or_default()
                    .split(',')
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect();
                json!({"type": "string", "enum": values})
            }
            "jsonArray" => {
                let inner = it
                    .get("jsonSchema")
                    .map(text)
                    .and_then(|s| serde_json::from_str::<Value>(&s).ok())
                    .unwrap_or(json!({"type": "object"}));
                let inner = if inner.get("type").is_some() {
                    inner
                } else {
                    json!({"type": "object", "properties": inner})
                };
                json!({"type": "array", "items": inner})
            }
            _ => json!({"type": "string"}),
        };
        if !desc.is_empty() {
            schema["description"] = json!(desc);
        }
        props.insert(key.clone(), schema);
        required.push(key);
    }
    if props.is_empty() {
        return None;
    }
    Some(
        json!({"type": "object", "properties": props, "required": required, "additionalProperties": false}),
    )
}

/// Parses a structured answer; falls back to `{}` fields when the model ignored the schema.
pub fn parse_structured(content: &str) -> Option<Map<String, Value>> {
    vibeflow_llm::extract_json(content).and_then(|v| v.as_object().cloned())
}

/// Output object common to model-based nodes.
pub fn model_output(r: &ChatResponse, started: std::time::Instant) -> Value {
    let mut o = json!({
        "content": r.content,
        "timeMetadata": {"start": 0, "end": started.elapsed().as_millis() as u64, "delta": started.elapsed().as_millis() as u64},
    });
    if let Some(u) = &r.usage {
        o["usageMetadata"] = serde_json::to_value(u).unwrap_or(Value::Null);
    }
    if let Some(reason) = &r.reasoning {
        o["reasonContent"] = json!(reason);
    }
    o
}
