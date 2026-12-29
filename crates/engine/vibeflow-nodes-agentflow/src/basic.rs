//! Start, Condition, Human Input, Loop, Direct Reply, Custom Function, Tool, Retriever, HTTP and
//! Execute Flow nodes.

use crate::model::{call_model, load_model, model_output};
use crate::{
    apply_update_state, as_array, as_object, keep_artifacts, show_artifacts, stream_text, text,
};
use async_trait::async_trait;
use base64::Engine;
use serde_json::{Map, Value, json};
use vibeflow_llm::{ChatMessage, ChatRequest, http_client};
use vibeflow_node_api::events::StreamEvent;
use vibeflow_node_api::runtime::{AgentflowNode, NodeResult, NodeRunContext, ToolSelection};
use vibeflow_node_api::{HistoryMessage, NodeError};

fn assistant(content: &str) -> HistoryMessage {
    HistoryMessage {
        role: "assistant".into(),
        content: content.into(),
        extra: Map::new(),
    }
}

// ------------------------------------------------------------------ Start

pub struct StartNode;

#[async_trait]
impl AgentflowNode for StartNode {
    fn name(&self) -> &'static str {
        "startAgentflow"
    }

    async fn run(&self, ctx: &mut NodeRunContext) -> Result<NodeResult, NodeError> {
        let mut state = ctx.state.clone();
        if state.is_empty() {
            for item in as_array(ctx.inputs.get("startState")) {
                let k = item.get("key").map(text).unwrap_or_default();
                if !k.is_empty() {
                    state.insert(k, item.get("value").cloned().unwrap_or(Value::Null));
                }
            }
        }
        let kind = ctx.input_str("startInputType");
        let mut output = Map::new();
        let input;
        match kind.as_str() {
            "formInput" => {
                output.insert("form".into(), Value::Object(ctx.form.clone()));
                input = json!({"form": ctx.form});
            }
            "webhookTrigger" => {
                output.insert("webhook".into(), ctx.webhook.clone().unwrap_or(Value::Null));
                if !ctx.final_input.trim().is_empty()
                    && ctx.input_str("webhookInputMode") != "payload"
                {
                    output.insert("question".into(), json!(ctx.final_input));
                }
                input = json!({"webhook": ctx.webhook});
            }
            _ => {
                output.insert("question".into(), json!(ctx.final_input));
                input = json!({"question": ctx.final_input});
            }
        }
        if ctx.input_bool("startEphemeralMemory") {
            output.insert("ephemeralMemory".into(), json!(true));
        }
        if ctx.input_bool("startPersistState") {
            output.insert("persistState".into(), json!(true));
        }
        Ok(NodeResult {
            input,
            output: Value::Object(output),
            state,
            chat_history: vec![],
        })
    }
}

// ------------------------------------------------------------------ Condition

fn num(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse().ok(),
        Value::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
        _ => None,
    }
}

/// Evaluates one condition row (`{type, value1, operation, value2}`).
pub fn evaluate_condition(c: &Value) -> bool {
    let ty = c.get("type").map(text).unwrap_or_else(|| "string".into());
    let op = c.get("operation").map(text).unwrap_or_default();
    let v1 = c.get("value1").cloned().unwrap_or(Value::Null);
    let v2 = c.get("value2").cloned().unwrap_or(Value::Null);
    let s1 = text(&v1);
    let s2 = text(&v2);
    match ty.as_str() {
        "number" => {
            if op == "isEmpty" {
                return s1.trim().is_empty();
            }
            if op == "notEmpty" {
                return !s1.trim().is_empty();
            }
            let (Some(a), Some(b)) = (num(&v1), num(&v2)) else {
                return false;
            };
            match op.as_str() {
                "smaller" => a < b,
                "smallerEqual" => a <= b,
                "equal" => a == b,
                "notEqual" => a != b,
                "larger" => a > b,
                "largerEqual" => a >= b,
                _ => false,
            }
        }
        "boolean" => {
            let a = s1.trim().eq_ignore_ascii_case("true");
            let b = s2.trim().eq_ignore_ascii_case("true");
            match op.as_str() {
                "equal" => a == b,
                "notEqual" => a != b,
                _ => false,
            }
        }
        _ => match op.as_str() {
            "contains" => s1.contains(&s2),
            "notContains" => !s1.contains(&s2),
            "endsWith" => s1.ends_with(&s2),
            "startsWith" => s1.starts_with(&s2),
            "equal" => s1 == s2,
            "notEqual" => s1 != s2,
            "regex" => regex_lite::Regex::new(&s2)
                .map(|r| r.is_match(&s1))
                .unwrap_or(false),
            "isEmpty" => s1.trim().is_empty(),
            "notEmpty" => !s1.trim().is_empty(),
            _ => false,
        },
    }
}

pub struct ConditionNode;

#[async_trait]
impl AgentflowNode for ConditionNode {
    fn name(&self) -> &'static str {
        "conditionAgentflow"
    }

    async fn run(&self, ctx: &mut NodeRunContext) -> Result<NodeResult, NodeError> {
        let rows = as_array(ctx.inputs.get("conditions"));
        let mut matched = false;
        let mut conditions: Vec<Value> = rows
            .iter()
            .map(|c| {
                let ok = !matched && evaluate_condition(c);
                matched |= ok;
                let mut o = c.as_object().cloned().unwrap_or_default();
                o.insert("isFulfilled".into(), json!(ok));
                Value::Object(o)
            })
            .collect();
        conditions.push(json!({"type": "string", "value1": "", "operation": "equal", "value2": "", "isFulfilled": false}));
        Ok(NodeResult {
            input: json!({"conditions": rows}),
            output: json!({"conditions": conditions}),
            state: ctx.state.clone(),
            chat_history: vec![],
        })
    }
}

// ------------------------------------------------------------------ Human Input

pub struct HumanInputNode;

#[async_trait]
impl AgentflowNode for HumanInputNode {
    fn name(&self) -> &'static str {
        "humanInputAgentflow"
    }

    async fn run(&self, ctx: &mut NodeRunContext) -> Result<NodeResult, NodeError> {
        if let Some(h) = ctx.human_input.clone() {
            let proceed = h.kind == "proceed";
            let feedback = h.feedback.clone().unwrap_or_default();
            let mut history = vec![];
            if ctx.input_bool("humanInputEnableFeedback") && !feedback.trim().is_empty() {
                history.push(HistoryMessage {
                    role: "user".into(),
                    content: feedback.clone(),
                    extra: Map::new(),
                });
            }
            let output = json!({
                "content": feedback,
                "conditions": [
                    {"type": "proceed", "isFulfilled": proceed},
                    {"type": "reject", "isFulfilled": !proceed}
                ]
            });
            return Ok(NodeResult {
                input: json!({"humanInput": {"type": h.kind, "feedback": h.feedback}}),
                output,
                state: ctx.state.clone(),
                chat_history: history,
            });
        }
        let started = std::time::Instant::now();
        let description = if ctx.input_str("humanInputDescriptionType") == "dynamic" {
            let (model, _) = load_model(ctx, "humanInputModel").await?;
            let prompt = {
                let p = ctx.input_str("humanInputModelPrompt");
                if p.trim().is_empty() {
                    "Summarize the conversation between the user and the assistant, reiterate the last message from the assistant, and ask if user would like to proceed or if they have any feedback.\n- Begin by capturing the key points of the conversation, ensuring that you reflect the main ideas and themes discussed.\n- Then, clearly reproduce the last message sent by the assistant to maintain continuity. Make sure the whole message is reproduced.\n- Finally, ask the user if they would like to proceed, or provide any feedback on the last assistant message.".to_string()
                } else {
                    p
                }
            };
            let mut messages = crate::model::history_messages(ctx, "humanInputModel");
            messages.push(ChatMessage::user(prompt));
            let stream = ctx.is_last_node && ctx.streaming;
            let r = call_model(
                ctx,
                model.as_ref(),
                ChatRequest {
                    messages,
                    ..Default::default()
                },
                stream,
            )
            .await?;
            let mut o = model_output(&r, started);
            o["content"] = json!(r.content);
            return Ok(NodeResult {
                input: json!({}),
                output: o,
                state: ctx.state.clone(),
                chat_history: vec![assistant(&r.content)],
            });
        } else {
            let d = ctx.input_str("humanInputDescription");
            stream_text(ctx, &d);
            d
        };
        Ok(NodeResult {
            input: json!({}),
            output: json!({"content": description}),
            state: ctx.state.clone(),
            chat_history: vec![assistant(&description)],
        })
    }
}

// ------------------------------------------------------------------ Loop

pub struct LoopNode;

#[async_trait]
impl AgentflowNode for LoopNode {
    fn name(&self) -> &'static str {
        "loopAgentflow"
    }

    async fn run(&self, ctx: &mut NodeRunContext) -> Result<NodeResult, NodeError> {
        let target_raw = ctx.input_str("loopBackToNode");
        // Option values may be `nodeId` or `nodeId-Label`.
        let target = ctx
            .previous_nodes
            .iter()
            .map(|(id, _)| id.clone())
            .find(|id| target_raw == *id || target_raw.starts_with(&format!("{id}-")))
            .unwrap_or_else(|| target_raw.split('-').next().unwrap_or("").to_string());
        let max = ctx.input_f64("maxLoopCount").unwrap_or(5.0).max(0.0) as u64;
        let fallback = ctx.input_str("fallbackMessage");
        let output = json!({"nodeID": target, "maxLoopCount": max, "fallbackMessage": fallback, "content": ""});
        let mut state = ctx.state.clone();
        apply_update_state(
            &mut state,
            &as_array(ctx.inputs.get("loopUpdateState")),
            &output,
        );
        Ok(NodeResult {
            input: json!({"loopBackToNode": target_raw}),
            output,
            state,
            chat_history: vec![],
        })
    }
}

// ------------------------------------------------------------------ Direct Reply

pub struct DirectReplyNode;

#[async_trait]
impl AgentflowNode for DirectReplyNode {
    fn name(&self) -> &'static str {
        "directReplyAgentflow"
    }

    async fn run(&self, ctx: &mut NodeRunContext) -> Result<NodeResult, NodeError> {
        let msg = ctx.input_str("directReplyMessage");
        stream_text(ctx, &msg);
        Ok(NodeResult {
            input: json!({}),
            output: json!({"content": msg}),
            state: ctx.state.clone(),
            chat_history: vec![assistant(&msg)],
        })
    }
}

// ------------------------------------------------------------------ Custom Function

pub struct CustomFunctionNode;

#[async_trait]
impl AgentflowNode for CustomFunctionNode {
    fn name(&self) -> &'static str {
        "customFunctionAgentflow"
    }

    async fn run(&self, ctx: &mut NodeRunContext) -> Result<NodeResult, NodeError> {
        let code = ctx.input_str("customFunctionJavascriptFunction");
        let mut sandbox = Map::new();
        let mut inputs = Map::new();
        for v in as_array(ctx.inputs.get("customFunctionInputVariables")) {
            let name = v.get("variableName").map(text).unwrap_or_default();
            if name.is_empty() {
                continue;
            }
            let value = v.get("variableValue").cloned().unwrap_or(Value::Null);
            inputs.insert(name.clone(), value.clone());
            sandbox.insert(format!("${name}"), value);
        }
        sandbox.insert("$vars".into(), Value::Object(ctx.vars.clone()));
        sandbox.insert(
            "$flow".into(),
            json!({"chatflowId": ctx.flow_id, "sessionId": ctx.session_id, "chatId": ctx.chat_id, "input": ctx.final_input, "state": ctx.state, "chatHistory": ctx.past_chat_history.iter().chain(ctx.runtime_chat_history.iter()).collect::<Vec<_>>()}),
        );
        let result = ctx.services.run_javascript(&code, sandbox).await?;
        let content = match &result {
            Value::String(s) => s.clone(),
            other => serde_json::to_string(other).unwrap_or_default(),
        };
        stream_text(ctx, &content);
        let output = json!({"content": content});
        let mut state = ctx.state.clone();
        apply_update_state(
            &mut state,
            &as_array(ctx.inputs.get("customFunctionUpdateState")),
            &output,
        );
        Ok(NodeResult {
            input: json!({"inputVariables": inputs, "code": code}),
            output,
            state,
            chat_history: vec![],
        })
    }
}

// ------------------------------------------------------------------ Tool

pub struct ToolNode;

#[async_trait]
impl AgentflowNode for ToolNode {
    fn name(&self) -> &'static str {
        "toolAgentflow"
    }

    async fn run(&self, ctx: &mut NodeRunContext) -> Result<NodeResult, NodeError> {
        let name = ctx.input_str("toolAgentflowSelectedTool");
        if name.is_empty() {
            return Err(NodeError::Message("Tool is required".into()));
        }
        let config = as_object(ctx.inputs.get("toolAgentflowSelectedToolConfig"));
        let chosen = config
            .get("selectedEndpoints")
            .is_some_and(|v| !matches!(text(v).trim(), "" | "[]"));
        let tools = ctx
            .services
            .tools(&ToolSelection {
                name: name.clone(),
                config,
            })
            .await?;
        let mut args = Map::new();
        for a in as_array(ctx.inputs.get("toolInputArgs")) {
            let k = a.get("inputArgName").map(text).unwrap_or_default();
            if !k.is_empty() {
                let v = a.get("inputArgValue").cloned().unwrap_or(Value::Null);
                let v = match &v {
                    Value::String(s) if s.trim_start().starts_with(['{', '[']) => {
                        serde_json::from_str(s).unwrap_or(v)
                    }
                    _ => v,
                };
                args.insert(k, v);
            }
        }
        if tools.is_empty() {
            return Err(NodeError::Message(format!("Tool {name} not found")));
        }
        // Without a choice, every operation of the file would be sent, deletions included.
        if name == "openAPIToolkit" && tools.len() > 1 && !chosen {
            return Err(NodeError::Message(
                "OpenAPI Toolkit: choose the endpoints to call in Available Endpoints".into(),
            ));
        }
        // Several actions of one tool run one after the other, with the same arguments.
        let tc = ctx.tool_ctx();
        let mut outs = Vec::with_capacity(tools.len());
        for tool in &tools {
            ctx.check_cancelled()?;
            outs.push(tool.call(Value::Object(args.clone()), &tc).await?);
        }
        let out = outs.join("\n");
        let used: Vec<String> = tools.iter().map(|t| t.name()).collect();
        stream_text(ctx, &out);
        let mut output = json!({"content": out});
        let made = keep_artifacts(ctx, &tc).await;
        show_artifacts(ctx, &mut output, made);
        let mut state = ctx.state.clone();
        apply_update_state(
            &mut state,
            &as_array(ctx.inputs.get("toolUpdateState")),
            &output,
        );
        Ok(NodeResult {
            input: json!({"toolInputArgs": args, "selectedTool": used.join(", ")}),
            output,
            state,
            chat_history: vec![],
        })
    }
}

// ------------------------------------------------------------------ Retriever

pub struct RetrieverNode;

pub(crate) fn store_id(v: &Value) -> String {
    let s = text(v);
    s.split(':').next().unwrap_or("").trim().to_string()
}

#[async_trait]
impl AgentflowNode for RetrieverNode {
    fn name(&self) -> &'static str {
        "retrieverAgentflow"
    }

    async fn run(&self, ctx: &mut NodeRunContext) -> Result<NodeResult, NodeError> {
        let query = {
            let q = ctx.input_str("retrieverQuery");
            if q.trim().is_empty() {
                ctx.final_input.clone()
            } else {
                q
            }
        };
        let with_meta = ctx.input_str("outputFormat") == "textWithMetadata";
        let mut docs = Vec::new();
        for s in as_array(ctx.inputs.get("retrieverKnowledgeDocumentStores")) {
            let id = store_id(s.get("documentStore").unwrap_or(&Value::Null));
            if !id.is_empty() {
                docs.extend(ctx.services.retrieve(&id, &query, 4).await?);
            }
        }
        let content = docs
            .iter()
            .map(|d| {
                if with_meta {
                    format!(
                        "{}\n{}",
                        d.page_content,
                        serde_json::to_string(&d.metadata).unwrap_or_default()
                    )
                } else {
                    d.page_content.clone()
                }
            })
            .collect::<Vec<_>>()
            .join("\n\n");
        let output = json!({"content": content, "sourceDocuments": docs});
        let mut state = ctx.state.clone();
        apply_update_state(
            &mut state,
            &as_array(ctx.inputs.get("retrieverUpdateState")),
            &output,
        );
        Ok(NodeResult {
            input: json!({"question": query}),
            output,
            state,
            chat_history: vec![],
        })
    }
}

// ------------------------------------------------------------------ HTTP

pub struct HttpNode;

fn kv_list(v: Option<&Value>) -> Vec<(String, String)> {
    as_array(v)
        .iter()
        .filter_map(|p| {
            let k = p.get("key").map(text).unwrap_or_default();
            if k.is_empty() {
                None
            } else {
                Some((k, p.get("value").map(text).unwrap_or_default()))
            }
        })
        .collect()
}

#[async_trait]
impl AgentflowNode for HttpNode {
    fn name(&self) -> &'static str {
        "httpAgentflow"
    }

    async fn run(&self, ctx: &mut NodeRunContext) -> Result<NodeResult, NodeError> {
        let method = {
            let m = ctx.input_str("method");
            if m.is_empty() {
                "GET".to_string()
            } else {
                m.to_uppercase()
            }
        };
        let url = ctx.input_str("url");
        if url.trim().is_empty() {
            return Err(NodeError::Message("URL is required".into()));
        }
        let method = reqwest::Method::from_bytes(method.as_bytes())
            .map_err(|_| NodeError::Message(format!("Invalid method {method}")))?;
        let mut rb = http_client().request(method.clone(), url.trim());
        let mut headers_in = Map::new();
        for (k, v) in kv_list(ctx.inputs.get("headers")) {
            headers_in.insert(k.clone(), json!(v));
            rb = rb.header(k, v);
        }
        let query = kv_list(ctx.inputs.get("queryParams"));
        if !query.is_empty() {
            rb = rb.query(&query);
        }
        // The editor stores the choice under the second name, like the original.
        let cred_id = Some(ctx.input_str("credential"))
            .filter(|c| !c.is_empty())
            .unwrap_or_else(|| ctx.input_str("FLOWISE_CREDENTIAL_ID"));
        if !cred_id.is_empty() {
            let c = ctx.services.credential(&cred_id).await?;
            if let Some(u) = c.get("basicAuthUsername") {
                rb = rb.basic_auth(text(u), c.get("basicAuthPassword").map(text));
            } else if let Some(t) = c.get("token") {
                rb = rb.bearer_auth(text(t));
            } else if let Some(t) = c.get("access_token") {
                rb = rb.bearer_auth(text(t));
            } else if let (Some(k), Some(v)) = (c.get("key"), c.get("value")) {
                rb = rb.header(text(k), text(v));
            }
        }
        let body_type = ctx.input_str("bodyType");
        let body = ctx.inputs.get("body").cloned().unwrap_or(Value::Null);
        if !matches!(method, reqwest::Method::GET | reqwest::Method::HEAD)
            && !body.is_null()
            && text(&body) != ""
        {
            rb = match body_type.as_str() {
                "formData" => {
                    let mut form = reqwest::multipart::Form::new();
                    for (k, v) in kv_list(Some(&body)) {
                        form = form.text(k, v);
                    }
                    rb.multipart(form)
                }
                "xWwwFormUrlencoded" => rb.form(&kv_list(Some(&body))),
                "raw" => rb.body(text(&body)),
                _ => {
                    let v = match &body {
                        Value::String(s) => serde_json::from_str::<Value>(s)
                            .map_err(|e| NodeError::Message(format!("Invalid JSON body: {e}")))?,
                        other => other.clone(),
                    };
                    rb.json(&v)
                }
            };
        }
        let resp = tokio::select! {
            r = rb.send() => r.map_err(|e| NodeError::Message(format!("HTTP request failed: {e}")))?,
            _ = ctx.cancel.cancelled() => return Err(NodeError::Aborted),
        };
        let status = resp.status();
        let headers: Map<String, Value> = resp
            .headers()
            .iter()
            .map(|(k, v)| (k.to_string(), json!(v.to_str().unwrap_or(""))))
            .collect();
        let bytes = resp
            .bytes()
            .await
            .map_err(|e| NodeError::Message(format!("HTTP response error: {e}")))?;
        let data = match ctx.input_str("responseType").as_str() {
            "text" => json!(String::from_utf8_lossy(&bytes)),
            "arraybuffer" => json!(bytes.to_vec()),
            "base64" => json!(base64::engine::general_purpose::STANDARD.encode(&bytes)),
            _ => serde_json::from_slice::<Value>(&bytes)
                .unwrap_or_else(|_| json!(String::from_utf8_lossy(&bytes))),
        };
        if !status.is_success() {
            return Err(NodeError::Message(format!(
                "HTTP request failed with status {}: {}",
                status.as_u16(),
                text(&data)
            )));
        }
        let output = json!({"http": {"data": data, "status": status.as_u16(), "statusText": status.canonical_reason().unwrap_or(""), "headers": headers}});
        Ok(NodeResult {
            input: json!({"http": {"method": method.as_str(), "url": url, "headers": headers_in, "body": body}}),
            output,
            state: ctx.state.clone(),
            chat_history: vec![],
        })
    }
}

// ------------------------------------------------------------------ Execute Flow

/// Tools, sources and files of the answer of a sub-flow. Its files belong to its own conversation:
/// they are copied to this one, where the answer is read.
async fn pass_on(ctx: &NodeRunContext, flow: &str, resp: &Value, output: &mut Value) {
    let chat = resp["chatId"].as_str().unwrap_or("");
    for (key, field) in [
        ("usedTools", ""),
        ("sourceDocuments", ""),
        ("artifacts", "data"),
        ("fileAnnotations", "filePath"),
    ] {
        let mut list = vec![];
        for mut item in as_array(resp.get(key)) {
            let file = item[field]
                .as_str()
                .and_then(|d| d.strip_prefix("FILE-STORAGE::"))
                .map(str::to_string);
            if let Some(name) = file {
                let copy = async {
                    let place = format!("{chat}/{name}");
                    let data = ctx.services.stored_file(flow, &place).await?;
                    (ctx.services)
                        .store_file(&ctx.flow_id, &ctx.chat_id, &name, &data)
                        .await
                };
                // The answer stays useful without the file.
                let Ok(kept) = copy.await else { continue };
                item[field] = json!(format!("FILE-STORAGE::{kept}"));
                if key == "fileAnnotations" {
                    item["fileName"] = json!(kept);
                }
            }
            list.push(item);
        }
        if list.is_empty() {
            continue;
        }
        if ctx.is_last_node && ctx.streaming {
            ctx.emit(StreamEvent::new(key, json!(list)));
        }
        output[key] = json!(list);
    }
}

pub struct ExecuteFlowNode;

#[async_trait]
impl AgentflowNode for ExecuteFlowNode {
    fn name(&self) -> &'static str {
        "executeFlowAgentflow"
    }

    async fn run(&self, ctx: &mut NodeRunContext) -> Result<NodeResult, NodeError> {
        let flow = ctx.input_str("executeFlowSelectedFlow");
        if flow.is_empty() {
            return Err(NodeError::Message("Flow is required".into()));
        }
        let input = {
            let i = ctx.input_str("executeFlowInput");
            if i.trim().is_empty() {
                ctx.final_input.clone()
            } else {
                i
            }
        };
        let override_cfg = match ctx.inputs.get("executeFlowOverrideConfig") {
            Some(Value::String(s)) if !s.trim().is_empty() => Some(
                serde_json::from_str(s)
                    .map_err(|e| NodeError::Message(format!("Invalid override config: {e}")))?,
            ),
            Some(v @ Value::Object(_)) => Some(v.clone()),
            _ => None,
        };
        let resp = ctx
            .services
            .execute_flow(&flow, &input, override_cfg)
            .await?;
        let content = resp.get("text").map(text).unwrap_or_else(|| text(&resp));
        stream_text(ctx, &content);
        let mut output = json!({"content": content});
        pass_on(ctx, &flow, &resp, &mut output).await;
        let mut state = ctx.state.clone();
        apply_update_state(
            &mut state,
            &as_array(ctx.inputs.get("executeFlowUpdateState")),
            &output,
        );
        let role = if ctx.input_str("executeFlowReturnResponseAs") == "assistantMessage" {
            "assistant"
        } else {
            "user"
        };
        Ok(NodeResult {
            input: json!({"messages": [{"role": "user", "content": input}]}),
            output,
            state,
            chat_history: vec![HistoryMessage {
                role: role.into(),
                content,
                extra: Map::new(),
            }],
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conditions() {
        assert!(evaluate_condition(
            &json!({"type": "string", "value1": "hello world", "operation": "contains", "value2": "world"})
        ));
        assert!(evaluate_condition(
            &json!({"type": "string", "value1": "abc", "operation": "regex", "value2": "^a.c$"})
        ));
        assert!(evaluate_condition(
            &json!({"type": "number", "value1": "3", "operation": "larger", "value2": 2})
        ));
        assert!(!evaluate_condition(
            &json!({"type": "number", "value1": "x", "operation": "larger", "value2": 2})
        ));
        assert!(evaluate_condition(
            &json!({"type": "boolean", "value1": true, "operation": "equal", "value2": "true"})
        ));
        assert!(evaluate_condition(
            &json!({"type": "string", "value1": "", "operation": "isEmpty"})
        ));
    }
}
