//! Agentflow V2 execution engine (`MOTEUR_EXECUTION_AGENTFLOW_V2.md`).
//!
//! The engine is independent of the database and the HTTP layer: persistence goes through
//! [`ExecutionStore`], node implementations through [`NodeRegistry`], host services through
//! [`RuntimeServices`] and streaming through [`EventSink`].

pub mod graph;

use async_trait::async_trait;
use graph::{Scope, WaitingNode, combine_inputs, nodes_to_ignore};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use vibeflow_core::enums::ExecutionState;
use vibeflow_flow_model::agentflow::{HUMAN_INPUT_NODE, ITERATION_NODE, LOOP_NODE, START_NODE};
use vibeflow_flow_model::{FlowData, FlowNode};
use vibeflow_node_api::events::StreamEvent;
use vibeflow_node_api::runtime::{
    AgentflowNode, CancellationToken, EventSink, IterationContext, NodeResult, NodeRunContext,
    RuntimeServices,
};
use vibeflow_node_api::{HistoryMessage, HumanInput, NodeError};
use vibeflow_vars::VarContext;

/// Element of `execution.executionData` (`IAgentflowExecutedData`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ExecutedData {
    pub node_label: String,
    pub node_id: String,
    pub data: Value,
    #[serde(default)]
    pub previous_node_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
}

impl ExecutedData {
    fn status_is(&self, s: ExecutionState) -> bool {
        self.status.as_deref() == Some(s.as_str())
    }
}

/// Persistence of executions (implemented by the server on the `execution` table).
#[async_trait]
pub trait ExecutionStore: Send + Sync {
    async fn create_execution(
        &self,
        id: &str,
        flow_id: &str,
        session_id: &str,
        workspace_id: &str,
        data: &[ExecutedData],
        state: ExecutionState,
    ) -> Result<(), String>;
    async fn update_execution(
        &self,
        id: &str,
        data: &[ExecutedData],
        state: ExecutionState,
    ) -> Result<(), String>;
}

/// Node implementations available in this build.
pub trait NodeRegistry: Send + Sync {
    fn node(&self, name: &str) -> Option<Arc<dyn AgentflowNode>>;
}

#[derive(Debug, Clone, Copy)]
pub struct EngineLimits {
    pub max_iterations: u32,
    pub max_loop_count: u32,
}

impl Default for EngineLimits {
    fn default() -> Self {
        Self {
            max_iterations: 1000,
            max_loop_count: 10,
        }
    }
}

/// Last execution of the session (for persistent state, forms and human-in-the-loop resume).
#[derive(Debug, Clone)]
pub struct PreviousExecution {
    pub id: String,
    pub state: ExecutionState,
    pub data: Vec<ExecutedData>,
}

pub struct ExecuteRequest {
    pub flow_id: String,
    pub flow: FlowData,
    pub chat_id: String,
    pub session_id: String,
    pub workspace_id: String,
    pub question: Option<String>,
    /// Text content of the uploaded files (`{{file_attachment}}`), prefixed to the question.
    pub file_content: String,
    /// Images of the question, given to the models that accept them (`NodeRunContext::images`).
    pub images: Vec<Value>,
    pub form: Option<Map<String, Value>>,
    pub webhook: Option<Value>,
    pub human_input: Option<HumanInput>,
    /// Allowed override configuration (already filtered by the flow's API config).
    pub override_config: Map<String, Value>,
    pub streaming: bool,
    /// `chat_message.chatType` of the request (`INTERNAL`, `EXTERNAL`, `WEBHOOK`, `SCHEDULED`, `CHATBOT`…).
    pub chat_type: String,
    pub previous_execution: Option<PreviousExecution>,
    pub past_history: Vec<HistoryMessage>,
    pub vars: Map<String, Value>,
    pub project_dir: Option<PathBuf>,
    pub cancel: CancellationToken,
    pub sink: Arc<dyn EventSink>,
    pub services: Arc<dyn RuntimeServices>,
    pub registry: Arc<dyn NodeRegistry>,
    pub store: Arc<dyn ExecutionStore>,
    pub limits: EngineLimits,
}

#[derive(Debug, Clone)]
pub struct ExecuteOutcome {
    pub execution_id: String,
    pub status: ExecutionState,
    /// `output.content` of the last trace element (default `" "`).
    pub text: String,
    pub executed_data: Vec<ExecutedData>,
    pub action: Option<Value>,
    /// Output of the last trace element (sourceDocuments, usedTools, artifacts…).
    pub last_output: Value,
    pub question: String,
    pub form: Map<String, Value>,
    /// Content of the user message to store (`question`, serialized form or webhook payload).
    pub user_message: String,
    pub state: Map<String, Value>,
    pub start_input_type: String,
}

#[derive(Debug, thiserror::Error)]
pub enum EngineError {
    /// Invalid request (HTTP 400).
    #[error("{0}")]
    BadRequest(String),
    /// User abort (`TERMINATED`).
    #[error("Flow execution was cancelled")]
    Aborted { execution_id: String },
    /// Node failure (`ERROR`).
    #[error("{message}")]
    Node {
        execution_id: String,
        node_id: String,
        message: String,
    },
    #[error("{0}")]
    Internal(String),
}

const CANCELLED: &str = "Flow execution was cancelled";

/// Converts legacy rich-text HTML to Markdown before resolution.
fn maybe_html(s: &str) -> String {
    let t = s.trim_start();
    let html = [
        "<p>",
        "<p ",
        "<div",
        "<h1",
        "<h2",
        "<h3",
        "<h4",
        "<h5",
        "<h6",
        "<ul",
        "<ol",
        "<blockquote",
        "<pre",
        "<table",
    ]
    .iter()
    .any(|p| t.starts_with(p));
    if html {
        vibeflow_vars::html_to_markdown(s)
    } else {
        s.to_string()
    }
}

/// Resolves a field. JSON text keeps its structure: a value put into one of its texts can neither
/// break it nor add anything else to it.
fn resolve_field(v: &Value, ctx: &VarContext) -> Value {
    if let Value::String(t) = v
        && t.contains("{{")
        && let Ok(inner @ (Value::Object(_) | Value::Array(_))) = serde_json::from_str(t)
    {
        return Value::String(vibeflow_vars::resolve_value(&inner, ctx).to_string());
    }
    vibeflow_vars::resolve_value(v, ctx)
}

/// Resolves the configuration of a component, field by field.
fn resolve_config(v: &Value, ctx: &VarContext) -> Value {
    let Value::Object(m) = preprocess(v) else {
        return vibeflow_vars::resolve_value(&preprocess(v), ctx);
    };
    // A tool may have its own models, each with a configuration.
    let field = |v: &Value| match v {
        Value::Object(_) => resolve_config(v, ctx),
        _ => resolve_field(v, ctx),
    };
    Value::Object(m.iter().map(|(k, v)| (k.clone(), field(v))).collect())
}

fn preprocess(v: &Value) -> Value {
    match v {
        Value::String(s) => Value::String(maybe_html(s)),
        Value::Array(a) => Value::Array(a.iter().map(preprocess).collect()),
        Value::Object(m) => {
            Value::Object(m.iter().map(|(k, x)| (k.clone(), preprocess(x))).collect())
        }
        other => other.clone(),
    }
}

/// Value of an overridden input for a node; an object whose keys are nodes gives one value to each.
fn overridden<'a>(req: &ExecuteRequest, node: &str, v: &'a Value) -> Option<&'a Value> {
    match v.as_object() {
        Some(m) if req.flow.nodes.iter().any(|n| m.contains_key(&n.id)) => m.get(node),
        _ => Some(v),
    }
}

/// Rows of a flow state given as a list or as an object.
fn state_rows(v: &Value) -> Vec<Value> {
    match v {
        Value::Array(l) => l.clone(),
        Value::Object(m) => (m.iter())
            .map(|(k, v)| json!({"key": k, "value": v}))
            .collect(),
        _ => vec![],
    }
}

/// Overridden input, as in the original: lists are completed, objects are merged, the rest is replaced.
fn merged(old: Option<&Value>, new: &Value) -> Value {
    let text = |t: &str| serde_json::from_str::<Value>(t).ok();
    let old = match old {
        Some(Value::String(t)) if t.starts_with('{') && t.ends_with('}') => text(t),
        o => o.cloned(),
    };
    let new = match (new, &old) {
        // The start state may be given as an object.
        (Value::Object(_), Some(Value::Array(_))) => Value::Array(state_rows(new)),
        (Value::String(t), _) if t == "true" || t == "false" => json!(t == "true"),
        _ => new.clone(),
    };
    match (old, new) {
        (Some(Value::Array(mut l)), Value::Array(more)) => {
            for v in more {
                if !l.contains(&v) {
                    l.push(v);
                }
            }
            Value::Array(l)
        }
        (Some(Value::Object(mut m)), Value::Object(more)) => {
            m.extend(more);
            Value::Object(m)
        }
        (_, new) => new,
    }
}

/// Removes `credentialId`/`FLOWISE_CREDENTIAL_ID` keys recursively (`_removeCredentialId`).
pub fn remove_credential_ids(v: &mut Value) {
    match v {
        Value::Object(m) => {
            m.remove("credentialId");
            m.remove("FLOWISE_CREDENTIAL_ID");
            m.values_mut().for_each(remove_credential_ids);
        }
        Value::Array(a) => a.iter_mut().for_each(remove_credential_ids),
        _ => {}
    }
}

/// `form` serialized as `key: value` lines.
pub fn form_to_text(form: &Map<String, Value>) -> String {
    form.iter()
        .map(|(k, v)| format!("{k}: {}", vibeflow_vars::value_to_text(v)))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Parses `key: value` lines back into a form object (`parseFormStringToJson`).
pub fn parse_form_text(s: &str) -> Map<String, Value> {
    let mut m = Map::new();
    for line in s.lines() {
        if let Some((k, v)) = line.split_once(':') {
            let v = v.trim();
            let val = if v == "true" || v == "false" {
                Value::Bool(v == "true")
            } else if let Ok(n) = v.parse::<f64>() {
                serde_json::Number::from_f64(n)
                    .map(Value::Number)
                    .unwrap_or(Value::String(v.into()))
            } else {
                Value::String(v.into())
            };
            m.insert(k.trim().to_string(), val);
        }
    }
    m
}

fn history_text(h: &[HistoryMessage]) -> String {
    h.iter()
        .map(|m| format!("{}: {}", m.role, m.content))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Final state of a trace: TERMINATED > ERROR > STOPPED > FINISHED.
pub fn final_state(data: &[ExecutedData]) -> ExecutionState {
    data.iter()
        .filter_map(|d| d.status.as_deref().and_then(ExecutionState::parse))
        .max_by_key(|s| s.priority())
        .filter(|s| s.priority() > 0)
        .unwrap_or(ExecutionState::Finished)
}

/// Builds the approval `action` of a stopped node.
pub fn human_action(node: &FlowNode, input: &Value) -> Value {
    json!({
        "id": uuid::Uuid::new_v4().to_string(),
        "mapping": {"approve": "Proceed", "reject": "Reject"},
        "elements": [
            {"type": "agentflowv2-approve-button", "label": "Proceed"},
            {"type": "agentflowv2-reject-button", "label": "Reject"}
        ],
        "data": {"nodeId": node.id, "nodeLabel": node.data.label, "input": input}
    })
}

/// Mutable state of one (sub)graph run.
struct Run<'a> {
    req: &'a ExecuteRequest,
    execution_id: String,
    executed: Vec<ExecutedData>,
    state: Map<String, Value>,
    runtime_history: Vec<HistoryMessage>,
    human_input: Option<HumanInput>,
    question: String,
    form: Map<String, Value>,
    webhook: Option<Value>,
    iteration: Option<IterationContext>,
    recursive: bool,
    action: Option<Value>,
    loop_counts: HashMap<String, u32>,
    last_loop_count: Option<u64>,
    iterations: u32,
    /// `startEphemeralMemory`: the session history is not given to the nodes.
    ephemeral: bool,
}

enum Step {
    Continue,
    Stop,
}

impl Run<'_> {
    fn past_history(&self) -> Vec<HistoryMessage> {
        if self.ephemeral {
            vec![]
        } else {
            self.req.past_history.clone()
        }
    }

    fn node_outputs(&self) -> Map<String, Value> {
        let mut m = Map::new();
        for d in &self.executed {
            if let Some(o) = d.data.get("output") {
                m.insert(d.node_id.clone(), o.clone());
            }
        }
        m
    }

    fn var_ctx(&self) -> VarContext {
        let all_history: Vec<HistoryMessage> = self
            .past_history()
            .iter()
            .chain(self.runtime_history.iter())
            .cloned()
            .collect();
        let mut flow = Map::new();
        flow.insert("chatflowId".into(), json!(self.req.flow_id));
        flow.insert("chatflowid".into(), json!(self.req.flow_id));
        flow.insert("chatId".into(), json!(self.req.chat_id));
        flow.insert("sessionId".into(), json!(self.req.session_id));
        flow.insert("state".into(), Value::Object(self.state.clone()));
        flow.insert("input".into(), json!(self.question));
        VarContext {
            question: self.question.clone(),
            form: self.form.clone(),
            webhook: self.webhook.clone(),
            file_attachment: self.req.file_content.clone(),
            chat_history: history_text(&all_history),
            runtime_messages_length: self.runtime_history.len().saturating_sub(1),
            loop_count: self.last_loop_count,
            current_date_time: chrono::Utc::now()
                .to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
            iteration: self.iteration.as_ref().map(|i| i.value.clone()),
            vars: self.req.vars.clone(),
            flow,
            node_outputs: self.node_outputs(),
        }
    }

    /// Applies the API override config to a node's inputs, by input name (the configuration of a component is
    /// `<input>Config`).
    fn apply_override(&self, node: &FlowNode, inputs: &mut Map<String, Value>) {
        for (k, v) in &self.req.override_config {
            let known = node.data.input_params.iter().any(|p| {
                p.name == *k
                    || (p.load_config == Some(true) && k.strip_suffix("Config") == Some(&p.name))
            });
            if let Some(v) = overridden(self.req, &node.id, v).filter(|_| known) {
                let v = merged(inputs.get(k), v);
                inputs.insert(k.clone(), v);
            }
        }
    }

    /// Resolves `{{ … }}` references of `acceptVariable` params and component configs.
    fn resolve_inputs(&self, node: &FlowNode) -> Map<String, Value> {
        let mut inputs = node.data.inputs.clone();
        self.apply_override(node, &mut inputs);
        let ctx = self.var_ctx();
        let accept: Vec<&str> = node
            .data
            .input_params
            .iter()
            .filter(|p| p.accept_variable == Some(true))
            .map(|p| p.name.as_str())
            .collect();
        let load_config: Vec<String> = node
            .data
            .input_params
            .iter()
            .filter(|p| p.load_config == Some(true))
            .map(|p| format!("{}Config", p.name))
            .collect();
        let json_body = node.data.name == "httpAgentflow"
            && !matches!(
                inputs.get("bodyType").and_then(Value::as_str),
                Some("raw" | "formData" | "xWwwFormUrlencoded")
            );
        let keys: Vec<String> = inputs.keys().cloned().collect();
        for k in keys {
            let is_update_state = k.ends_with("UpdateState");
            if is_update_state {
                // `{{ output }}` is replaced after execution; other references are resolved now.
                let v = preprocess(&inputs[&k]);
                inputs.insert(k, vibeflow_vars::resolve_value(&v, &ctx));
                continue;
            }
            let wanted = accept.contains(&k.as_str())
                || load_config.contains(&k)
                || node.data.name == ITERATION_NODE;
            if load_config.contains(&k) {
                let v = resolve_config(&inputs[&k], &ctx);
                inputs.insert(k, v);
            } else if wanted && k == "toolInputArgs" && inputs[&k].is_array() {
                let rows = inputs[&k].as_array().into_iter().flatten();
                let v = rows.map(|r| resolve_config(r, &ctx)).collect();
                inputs.insert(k, Value::Array(v));
            } else if wanted && k == "body" && json_body {
                let v = resolve_field(&preprocess(&inputs[&k]), &ctx);
                inputs.insert(k, v);
            } else if wanted {
                let v = preprocess(&inputs[&k]);
                inputs.insert(k, vibeflow_vars::resolve_value(&v, &ctx));
            }
        }
        // Lists of tools and MCP servers of an agent: each row has the configuration of its component.
        for p in &node.data.input_params {
            let Some(Value::Array(rows)) = inputs.get_mut(&p.name) else {
                continue;
            };
            for f in p.array.iter().flatten() {
                if f.load_config != Some(true) {
                    continue;
                }
                let key = format!("{}Config", f.name);
                for row in rows.iter_mut() {
                    if let Some(c) = row.get_mut(&key) {
                        *c = resolve_config(c, &ctx);
                    }
                }
            }
        }
        inputs
    }

    fn emit(&self, e: StreamEvent) {
        if !self.recursive || self.req.streaming {
            self.req.sink.emit(&self.req.chat_id, e);
        }
    }

    fn emit_trace(&self) {
        self.emit(StreamEvent::agent_flow_executed_data(
            serde_json::to_value(&self.executed).unwrap_or(Value::Null),
        ));
    }

    async fn persist(&self, state: ExecutionState) {
        if self.recursive {
            return;
        }
        if let Err(e) = self
            .req
            .store
            .update_execution(&self.execution_id, &self.executed, state)
            .await
        {
            tracing::warn!(execution = %self.execution_id, "cannot update execution: {e}");
        }
    }

    fn trace_data(
        &self,
        node: &FlowNode,
        input: Value,
        output: Value,
        chat_history: &[HistoryMessage],
        error: Option<String>,
    ) -> Value {
        let mut d = json!({
            "id": node.id,
            "name": node.data.name,
            "input": input,
            "output": output,
            "state": self.state,
        });
        if !chat_history.is_empty() {
            d["chatHistory"] = serde_json::to_value(chat_history).unwrap_or(Value::Null);
        }
        if let Some(e) = error {
            d["error"] = json!(e);
        }
        if let Some(it) = &self.iteration {
            d["iterationIndex"] = json!(it.index);
            d["iterationContext"] = json!({"index": it.index, "value": it.value, "isFirst": it.is_first, "isLast": it.is_last});
        }
        d
    }

    /// Executes one queued node and schedules its successors.
    async fn execute_node(
        &mut self,
        scope: &Scope,
        node_id: &str,
        incoming: Value,
        queue: &mut VecDeque<(String, Value)>,
        waiting: &mut HashMap<String, WaitingNode>,
    ) -> Result<Step, EngineError> {
        let node = scope
            .node(node_id)
            .ok_or_else(|| EngineError::Internal(format!("Node {node_id} not found")))?
            .clone();
        if self.req.cancel.is_cancelled() {
            return Err(EngineError::Aborted {
                execution_id: self.execution_id.clone(),
            });
        }
        self.emit(StreamEvent::next_agent_flow(
            &node.id,
            &node.data.label,
            ExecutionState::InProgress.as_str(),
        ));

        // Resume of this node: consume the human input and drop its STOPPED element.
        let mut human_input = None;
        let mut resume_data = None;
        if let Some(h) = &self.human_input
            && h.start_node_id.as_deref() == Some(node.id.as_str())
        {
            human_input = self.human_input.take();
            if let Some(pos) = self
                .executed
                .iter()
                .rposition(|d| d.node_id == node.id && d.status_is(ExecutionState::Stopped))
            {
                resume_data = Some(self.executed.remove(pos).data);
            }
        }

        let inputs = self.resolve_inputs(&node);
        let children = scope.children(&node.id);
        let is_last_node = !self.recursive
            && (children.is_empty()
                || (node.data.name == HUMAN_INPUT_NODE && human_input.is_none()));
        let final_input = if !self.question.is_empty() {
            self.question.clone()
        } else if !self.form.is_empty() {
            form_to_text(&self.form)
        } else if let Some(w) = &self.webhook {
            w.to_string()
        } else {
            String::new()
        };
        let previous_nodes: Vec<(String, String)> = self
            .executed
            .iter()
            .map(|d| (d.node_id.clone(), d.node_label.clone()))
            .collect();

        let result: Result<NodeResult, NodeError> = if node.data.name == ITERATION_NODE {
            self.run_iteration(&node, &inputs).await
        } else {
            match self.req.registry.node(&node.data.name) {
                None => Err(NodeError::Unsupported(node.data.name.clone())),
                Some(imp) => {
                    let mut ctx = NodeRunContext {
                        node_id: node.id.clone(),
                        node_label: node.data.label.clone(),
                        node_name: node.data.name.clone(),
                        inputs: inputs.clone(),
                        incoming,
                        final_input,
                        form: self.form.clone(),
                        webhook: self.webhook.clone(),
                        images: self.req.images.clone(),
                        state: self.state.clone(),
                        chat_id: self.req.chat_id.clone(),
                        session_id: self.req.session_id.clone(),
                        flow_id: self.req.flow_id.clone(),
                        workspace_id: self.req.workspace_id.clone(),
                        past_chat_history: self.past_history(),
                        runtime_chat_history: self.runtime_history.clone(),
                        is_last_node,
                        streaming: self.req.streaming,
                        human_input: human_input.clone(),
                        resume_data,
                        iteration: self.iteration.clone(),
                        previous_nodes,
                        project_dir: self.req.project_dir.clone(),
                        cancel: self.req.cancel.clone(),
                        sink: self.req.sink.clone(),
                        services: self.req.services.clone(),
                        vars: self.req.vars.clone(),
                    };
                    tokio_util::sync::CancellationToken::run_until_cancelled(
                        &self.req.cancel,
                        imp.run(&mut ctx),
                    )
                    .await
                    .unwrap_or(Err(NodeError::Aborted))
                }
            }
        };

        let mut result = match result {
            Ok(r) => r,
            Err(e) => {
                let aborted = matches!(e, NodeError::Aborted) || self.req.cancel.is_cancelled();
                let status = if aborted {
                    ExecutionState::Terminated
                } else {
                    ExecutionState::Error
                };
                let message = if aborted {
                    CANCELLED.to_string()
                } else {
                    e.to_string()
                };
                let data = self.trace_data(
                    &node,
                    Value::Object(inputs),
                    json!({"content": message}),
                    &[],
                    Some(message.clone()),
                );
                self.executed.push(ExecutedData {
                    node_label: node.data.label.clone(),
                    node_id: node.id.clone(),
                    data,
                    previous_node_ids: scope.parents(&node.id),
                    status: Some(status.as_str().into()),
                });
                self.emit(StreamEvent::next_agent_flow(
                    &node.id,
                    &node.data.label,
                    status.as_str(),
                ));
                self.emit_trace();
                if !self.recursive {
                    self.emit(StreamEvent::agent_flow_event(status.as_str()));
                }
                self.persist(status).await;
                return Err(if aborted {
                    EngineError::Aborted {
                        execution_id: self.execution_id.clone(),
                    }
                } else {
                    EngineError::Node {
                        execution_id: self.execution_id.clone(),
                        node_id: node.id.clone(),
                        message,
                    }
                });
            }
        };

        self.state = result.state.clone();
        let waiting_for_human = (node.data.name == HUMAN_INPUT_NODE && human_input.is_none())
            || result
                .output
                .get("isWaitingForHumanInput")
                .and_then(Value::as_bool)
                .unwrap_or(false);

        // Decision routing (forces the Else branch when nothing matched).
        let ignored = nodes_to_ignore(scope, &node, &mut result.output);

        if waiting_for_human {
            let action = human_action(&node, &result.input);
            let data = self.trace_data(
                &node,
                result.input.clone(),
                result.output.clone(),
                &result.chat_history,
                None,
            );
            self.executed.push(ExecutedData {
                node_label: node.data.label.clone(),
                node_id: node.id.clone(),
                data,
                previous_node_ids: scope.parents(&node.id),
                status: Some(ExecutionState::Stopped.as_str().into()),
            });
            self.emit(StreamEvent::next_agent_flow(
                &node.id,
                &node.data.label,
                ExecutionState::Stopped.as_str(),
            ));
            self.emit_trace();
            self.emit(StreamEvent::agent_flow_event(
                ExecutionState::Stopped.as_str(),
            ));
            self.emit(StreamEvent::action(action.clone()));
            self.action = Some(action);
            self.persist(ExecutionState::Stopped).await;
            return Ok(Step::Stop);
        }

        let data = self.trace_data(
            &node,
            result.input.clone(),
            result.output.clone(),
            &result.chat_history,
            None,
        );
        self.executed.push(ExecutedData {
            node_label: node.data.label.clone(),
            node_id: node.id.clone(),
            data,
            previous_node_ids: scope.parents(&node.id),
            status: Some(ExecutionState::Finished.as_str().into()),
        });
        self.runtime_history
            .extend(result.chat_history.iter().cloned());
        self.emit(StreamEvent::next_agent_flow(
            &node.id,
            &node.data.label,
            ExecutionState::Finished.as_str(),
        ));
        self.emit_trace();
        self.persist(ExecutionState::InProgress).await;

        // Loop back.
        if node.data.name == LOOP_NODE
            && let Some(target) = result
                .output
                .get("nodeID")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
        {
            let max = result
                .output
                .get("maxLoopCount")
                .and_then(|v| {
                    v.as_u64()
                        .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
                })
                .map(|v| v as u32)
                .unwrap_or(self.req.limits.max_loop_count);
            let count = self.loop_counts.entry(node.id.clone()).or_insert(0);
            if *count < max {
                *count += 1;
                self.last_loop_count = Some(*count as u64);
                self.human_input = None;
                let target = target.to_string();
                waiting.clear();
                queue.push_back((
                    target,
                    json!({"input": result.input, "output": result.output}),
                ));
            } else {
                let fallback = result
                    .output
                    .get("fallbackMessage")
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty())
                    .map(str::to_string)
                    .unwrap_or_else(|| {
                        format!("Loop completed after reaching maximum iteration count of {max}.")
                    });
                if !self.recursive {
                    self.emit(StreamEvent::token(&fallback));
                }
                if let Some(last) = self.executed.last_mut() {
                    last.data["output"]["content"] = json!(fallback);
                }
            }
            return Ok(Step::Continue);
        }

        // Successors and joins.
        let payload = json!({"input": result.input, "output": result.output});
        for child in children.iter().filter(|c| !ignored.contains(c)) {
            let w = waiting
                .entry(child.clone())
                .or_insert_with(|| WaitingNode::setup(scope, child));
            w.received.insert(node.id.clone(), payload.clone());
            if w.is_ready() {
                let data = combine_inputs(&w.received);
                waiting.remove(child);
                queue.push_back((child.clone(), data));
            }
        }
        Ok(Step::Continue)
    }

    /// Runs the children of an iteration node for each element of `iterationInput`.
    async fn run_iteration(
        &mut self,
        node: &FlowNode,
        inputs: &Map<String, Value>,
    ) -> Result<NodeResult, NodeError> {
        let items: Vec<Value> = match inputs.get("iterationInput") {
            Some(Value::Array(a)) => a.clone(),
            Some(Value::String(s)) => match serde_json::from_str::<Value>(s.trim()) {
                Ok(Value::Array(a)) => a,
                _ => return Err(NodeError::Message(format!("Invalid input array: {s}"))),
            },
            Some(Value::Null) | None => vec![],
            Some(other) => return Err(NodeError::Message(format!("Invalid input array: {other}"))),
        };
        let scope = Scope::iteration_children(&self.req.flow.nodes, &self.req.flow.edges, &node.id);
        let n = items.len();
        let mut results = Vec::with_capacity(n);
        for (index, value) in items.into_iter().enumerate() {
            if self.req.cancel.is_cancelled() {
                return Err(NodeError::Aborted);
            }
            let mut child = Run {
                req: self.req,
                execution_id: self.execution_id.clone(),
                executed: Vec::new(),
                state: self.state.clone(),
                runtime_history: self.runtime_history.clone(),
                human_input: None,
                question: self.question.clone(),
                form: self.form.clone(),
                webhook: self.webhook.clone(),
                iteration: Some(IterationContext {
                    index,
                    value: value.clone(),
                    is_first: index == 0,
                    is_last: index + 1 == n,
                }),
                recursive: true,
                action: None,
                loop_counts: HashMap::new(),
                last_loop_count: None,
                iterations: self.iterations,
                ephemeral: self.ephemeral,
            };
            let starts = scope.roots();
            let outcome = Box::pin(child.run_scope(&scope, starts)).await;
            self.iterations = child.iterations;
            let content = match outcome {
                Ok(_) => child
                    .executed
                    .last()
                    .and_then(|d| d.data.get("output"))
                    .and_then(|o| o.get("content"))
                    .map(vibeflow_vars::value_to_text)
                    .unwrap_or_default(),
                Err(EngineError::Aborted { .. }) => return Err(NodeError::Aborted),
                Err(e) => format!("Error in iteration {index}: {e}"),
            };
            self.state = child.state.clone();
            for mut d in child.executed {
                d.data["parentNodeId"] = json!(node.id);
                self.executed.push(d);
            }
            results.push(content);
            self.persist(ExecutionState::InProgress).await;
        }
        let content = results.join("\n");
        Ok(NodeResult {
            input: json!({"iterationInput": inputs.get("iterationInput").cloned().unwrap_or(Value::Null)}),
            output: json!({"iterationResults": results, "content": content}),
            state: self.state.clone(),
            chat_history: vec![],
        })
    }

    async fn run_scope(&mut self, scope: &Scope, starts: Vec<String>) -> Result<(), EngineError> {
        let mut queue: VecDeque<(String, Value)> =
            starts.into_iter().map(|s| (s, json!({}))).collect();
        let mut waiting: HashMap<String, WaitingNode> = HashMap::new();
        while let Some((node_id, data)) = queue.pop_front() {
            self.iterations += 1;
            if self.iterations > self.req.limits.max_iterations {
                return Err(EngineError::Node {
                    execution_id: self.execution_id.clone(),
                    node_id,
                    message: "Maximum iteration limit reached".into(),
                });
            }
            match self
                .execute_node(scope, &node_id, data, &mut queue, &mut waiting)
                .await?
            {
                Step::Continue => {}
                Step::Stop => break,
            }
        }
        Ok(())
    }
}

/// Executes an agentflow (`executeAgentFlow`).
pub async fn execute(req: &ExecuteRequest) -> Result<ExecuteOutcome, EngineError> {
    if req.question.as_deref().is_some_and(|q| !q.is_empty())
        && req.form.as_ref().is_some_and(|f| !f.is_empty())
    {
        return Err(EngineError::BadRequest(
            "Question and form cannot be provided at the same time".into(),
        ));
    }
    let scope = Scope::top_level(&req.flow.nodes, &req.flow.edges);
    let starts: Vec<&FlowNode> = scope
        .nodes
        .iter()
        .filter(|n| n.data.name == START_NODE)
        .collect();
    if starts.len() > 1 {
        return Err(EngineError::BadRequest(
            "Multiple starting nodes are not allowed".into(),
        ));
    }
    let start = *starts
        .first()
        .ok_or_else(|| EngineError::BadRequest("Start node not found".into()))?;
    let start_input_type = start.input_str("startInputType");
    if start_input_type.is_empty() {
        return Err(EngineError::BadRequest("Start input type not found".into()));
    }
    if start_input_type == "webhookTrigger" && req.chat_type != "WEBHOOK" {
        return Err(EngineError::BadRequest(format!(
            "This agentflow is triggered by a webhook. Send the request to /api/v1/webhook/{}",
            req.flow_id
        )));
    }
    if start_input_type == "scheduleInput" && req.chat_type != "SCHEDULED" {
        return Err(EngineError::BadRequest(
            "This agentflow is triggered by a schedule and cannot be run from a prediction request"
                .into(),
        ));
    }

    let previous = req.previous_execution.as_ref();
    let mut state = Map::new();
    let persist_state = start
        .data
        .inputs
        .get("startPersistState")
        .is_some_and(|v| v == &Value::Bool(true) || v == "true");
    if persist_state && let Some(p) = previous {
        if let Some(s) = p
            .data
            .iter()
            .rev()
            .filter_map(|d| d.data.get("state").and_then(Value::as_object))
            .find(|s| !s.is_empty())
        {
            state = s.clone();
        }
        // A kept state would hide the one that the call gives.
        let given = req.override_config.get("startState");
        let given = given.and_then(|v| overridden(req, &start.id, v));
        for r in given.map(state_rows).unwrap_or_default() {
            if let Some(k) = r["key"].as_str().filter(|_| !state.is_empty()) {
                state.insert(k.into(), r["value"].clone());
            }
        }
    }

    let mut form = req.form.clone().unwrap_or_default();
    let mut webhook = req.webhook.clone();
    if let Some(p) = previous {
        let prev_start = p
            .data
            .iter()
            .find(|d| d.data.get("name").and_then(Value::as_str) == Some(START_NODE));
        if start_input_type == "formInput" && form.is_empty() && req.human_input.is_some() {
            if let Some(f) = prev_start
                .and_then(|d| d.data.get("output"))
                .and_then(|o| o.get("form"))
            {
                form = match f {
                    Value::Object(m) => m.clone(),
                    Value::String(s) => parse_form_text(s),
                    _ => Map::new(),
                };
            }
        }
        if req.human_input.is_some() && webhook.is_none() {
            webhook = prev_start
                .and_then(|d| d.data.get("output"))
                .and_then(|o| o.get("webhook"))
                .cloned();
        }
    }

    let mut question = req.question.clone().unwrap_or_default();
    if !req.file_content.is_empty() {
        question = format!("{}\n\n{question}", req.file_content);
    }
    if start_input_type == "webhookTrigger" && req.human_input.is_none() {
        match start.input_str("webhookInputMode").as_str() {
            "none" => question = " ".into(),
            "payload" => {}
            _ => {
                let tpl = start.input_str("webhookDefaultInput");
                if !tpl.is_empty() {
                    let ctx = VarContext {
                        webhook: webhook.clone(),
                        ..Default::default()
                    };
                    question = vibeflow_vars::resolve_text(&tpl, &ctx);
                }
            }
        }
    }

    let mut run = Run {
        req,
        execution_id: String::new(),
        executed: Vec::new(),
        state,
        runtime_history: Vec::new(),
        human_input: None,
        question: question.clone(),
        form,
        webhook,
        iteration: None,
        recursive: false,
        action: None,
        loop_counts: HashMap::new(),
        last_loop_count: None,
        iterations: 0,
        ephemeral: start
            .data
            .inputs
            .get("startEphemeralMemory")
            .is_some_and(|v| v == &Value::Bool(true) || v == "true"),
    };

    let start_ids: Vec<String>;
    if let Some(h) = &req.human_input {
        let p = previous.ok_or_else(|| {
            EngineError::BadRequest("No previous execution found to resume".into())
        })?;
        let mut data = p.data.clone();
        let resumable = match p.state {
            ExecutionState::Stopped => true,
            ExecutionState::Error => {
                let n = data.len();
                n >= 2 && data[n - 2].status_is(ExecutionState::Stopped) && {
                    data.pop();
                    true
                }
            }
            _ => false,
        };
        if !resumable {
            return Err(EngineError::BadRequest(format!(
                "Cannot resume execution {}: it is not waiting for human input",
                p.id
            )));
        }
        let start_node_id = match &h.start_node_id {
            Some(id) if !id.is_empty() => id.clone(),
            _ => data
                .iter()
                .rev()
                .find(|d| d.status_is(ExecutionState::Stopped))
                .map(|d| d.node_id.clone())
                .ok_or_else(|| EngineError::BadRequest("No stopped node to resume".into()))?,
        };
        if !data.iter().any(|d| d.node_id == start_node_id) {
            return Err(EngineError::BadRequest(format!(
                "Node {start_node_id} not found in the previous execution"
            )));
        }
        if let Some(last) = data.last() {
            if let Some(s) = last.data.get("state").and_then(Value::as_object) {
                run.state = s.clone();
            }
            if let Ok(h) = serde_json::from_value::<Vec<HistoryMessage>>(
                last.data.get("chatHistory").cloned().unwrap_or(Value::Null),
            ) {
                run.runtime_history = h;
            }
        }
        if run.question.is_empty() {
            run.question = h.feedback.clone().unwrap_or_default();
        }
        run.executed = data;
        run.execution_id = p.id.clone();
        run.human_input = Some(HumanInput {
            start_node_id: Some(start_node_id.clone()),
            ..h.clone()
        });
        req.store
            .update_execution(&run.execution_id, &run.executed, ExecutionState::InProgress)
            .await
            .map_err(EngineError::Internal)?;
        start_ids = vec![start_node_id];
    } else {
        run.execution_id = uuid::Uuid::new_v4().to_string();
        req.store
            .create_execution(
                &run.execution_id,
                &req.flow_id,
                &req.session_id,
                &req.workspace_id,
                &[],
                ExecutionState::InProgress,
            )
            .await
            .map_err(EngineError::Internal)?;
        start_ids = vec![start.id.clone()];
    }

    run.emit(StreamEvent::agent_flow_event(
        ExecutionState::InProgress.as_str(),
    ));
    match run.run_scope(&scope, start_ids).await {
        Ok(()) => {}
        Err(e @ EngineError::Node { .. })
            if run
                .executed
                .last()
                .is_none_or(|d| !d.status_is(ExecutionState::Error)) =>
        {
            // Limit errors raised outside a node.
            run.emit(StreamEvent::agent_flow_event(
                ExecutionState::Error.as_str(),
            ));
            run.persist(ExecutionState::Error).await;
            return Err(e);
        }
        Err(e) => return Err(e),
    }

    for d in &mut run.executed {
        remove_credential_ids(&mut d.data);
    }
    let status = final_state(&run.executed);
    if status != ExecutionState::Stopped {
        run.emit(StreamEvent::agent_flow_event(status.as_str()));
    }
    run.persist(status).await;

    let last_output = run
        .executed
        .last()
        .and_then(|d| d.data.get("output"))
        .cloned()
        .unwrap_or(Value::Null);
    let text = last_output
        .get("content")
        .map(vibeflow_vars::value_to_text)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| " ".into());
    let user_message = match start_input_type.as_str() {
        "formInput" => form_to_text(&run.form),
        "webhookTrigger" if start.input_str("webhookInputMode") == "payload" => run
            .webhook
            .as_ref()
            .map(Value::to_string)
            .unwrap_or_default(),
        _ => {
            let q = req.question.clone().unwrap_or_default();
            if !q.is_empty() {
                q
            } else {
                req.human_input
                    .as_ref()
                    .and_then(|h| h.feedback.clone())
                    .filter(|f| !f.is_empty())
                    .unwrap_or_else(|| " ".into())
            }
        }
    };
    Ok(ExecuteOutcome {
        execution_id: run.execution_id.clone(),
        status,
        text,
        executed_data: run.executed.clone(),
        action: run.action.clone(),
        last_output,
        question: run.question.clone(),
        form: run.form.clone(),
        user_message,
        state: run.state.clone(),
        start_input_type,
    })
}

#[cfg(test)]
mod tests;
