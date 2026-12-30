//! Execution contract of node families (native only, feature `runtime`).
//!
//! The engine (`vibeflow-engine`) builds a [`NodeRunContext`] for each node of the queue and calls
//! [`AgentflowNode::run`]. Everything that needs the database, the credentials or the network
//! outside of LLM calls goes through [`RuntimeServices`], implemented by the server: nodes never
//! depend on `vibeflow-db` or `axum`.

use crate::events::StreamEvent;
use crate::{Document, HistoryMessage, HumanInput, NodeError};
use async_trait::async_trait;
use serde_json::{Map, Value};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
pub use tokio_util::sync::CancellationToken;

/// Receives the streaming events of an execution (SSE client, Redis publisher, test recorder…).
pub trait EventSink: Send + Sync {
    fn emit(&self, chat_id: &str, event: StreamEvent);

    /// `false` when nobody listens: the events need not be sent from another process.
    fn listening(&self) -> bool {
        true
    }
}

/// An [`EventSink`] that drops everything (non-streaming executions).
pub struct NullSink;
impl EventSink for NullSink {
    fn emit(&self, _: &str, _: StreamEvent) {}
    fn listening(&self) -> bool {
        false
    }
}

/// Picture, page or text that a tool makes for the person: the model only receives the text of the
/// answer.
#[derive(Debug, Clone, PartialEq)]
pub struct Artifact {
    /// `png`, `jpeg`, `html`, `markdown`, `latex`, `json` or `javascript`.
    pub kind: String,
    pub data: Vec<u8>,
}

/// What the tools of one node made.
#[derive(Clone, Default)]
pub struct Artifacts(Arc<Mutex<Vec<Artifact>>>);

impl Artifacts {
    pub fn add(&self, a: Artifact) {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).push(a);
    }

    pub fn take(&self) -> Vec<Artifact> {
        std::mem::take(&mut self.0.lock().unwrap_or_else(|e| e.into_inner()))
    }
}

/// Context of a tool call (agent loop or Tool node).
#[derive(Clone)]
pub struct ToolCallContext {
    pub chat_id: String,
    pub session_id: String,
    pub flow_id: String,
    /// Question of the person and state of the flow, given to the code of the tools.
    pub input: String,
    pub state: Map<String, Value>,
    /// Root directory of the ChatBot project space (`ProjectSpace`), used by native file tools.
    pub project_dir: Option<PathBuf>,
    pub cancel: CancellationToken,
    pub artifacts: Artifacts,
    /// Where a tool tells the person what it does: a server started, a list of tasks changed.
    pub sink: Arc<dyn EventSink>,
}

impl ToolCallContext {
    pub fn emit(&self, event: StreamEvent) {
        self.sink.emit(&self.chat_id, event);
    }
}

/// A callable tool exposed to an agent (native tool, custom tool, MCP tool, flow tool…).
#[async_trait]
pub trait Tool: Send + Sync {
    fn name(&self) -> String;
    fn description(&self) -> String;
    /// JSON schema of the arguments (`{"type":"object","properties":{…}}`).
    fn schema(&self) -> Value;
    async fn call(&self, args: Value, ctx: &ToolCallContext) -> Result<String, NodeError>;
    /// Whether the result is the answer of the agent, without another call to the model.
    fn return_direct(&self) -> bool {
        false
    }
}

/// A tool selection on a node (`agentSelectedTool` + its configuration).
#[derive(Debug, Clone)]
pub struct ToolSelection {
    pub name: String,
    pub config: Map<String, Value>,
}

/// Tools that the host adds to those of an agent, with their instructions.
#[derive(Default)]
pub struct Companions {
    pub tools: Vec<Arc<dyn Tool>>,
    pub instructions: String,
}

/// Services provided by the host (server) to the nodes.
#[async_trait]
pub trait RuntimeServices: Send + Sync {
    /// Decrypted credential data (`{field: value}`), checked against the execution workspace.
    async fn credential(&self, credential_id: &str) -> Result<Map<String, Value>, NodeError>;
    /// Instantiates the tools of a selection (an MCP server may yield several tools).
    async fn tools(&self, selection: &ToolSelection) -> Result<Vec<Arc<dyn Tool>>, NodeError>;
    /// What the host adds to an agent, `chosen` being the tools selected on its node.
    async fn companions(
        &self,
        ctx: &ToolCallContext,
        chosen: &[String],
    ) -> Result<Companions, NodeError> {
        let _ = (ctx, chosen);
        Ok(Companions::default())
    }
    /// Queries a document store (`retrieverAgentflow`, agent knowledge).
    async fn retrieve(
        &self,
        store_id: &str,
        query: &str,
        top_k: usize,
    ) -> Result<Vec<Document>, NodeError>;
    /// Runs another flow (`executeFlowAgentflow`); returns the prediction JSON.
    async fn execute_flow(
        &self,
        flow_id: &str,
        question: &str,
        override_config: Option<Value>,
    ) -> Result<Value, NodeError>;
    /// Runs user JavaScript (`customFunctionAgentflow`) with `$vars`, `$flow` and `$<name>` inputs.
    async fn run_javascript(
        &self,
        code: &str,
        sandbox: Map<String, Value>,
    ) -> Result<Value, NodeError>;
    /// Content of a file of a conversation (`<chat id>/<name>`), for the images given to a model.
    async fn stored_file(&self, flow_id: &str, file: &str) -> Result<Vec<u8>, NodeError> {
        let _ = flow_id;
        Err(NodeError::Message(format!("File {file} not found")))
    }
    /// Keeps a file with a conversation and returns the name that it received.
    async fn store_file(
        &self,
        flow_id: &str,
        chat_id: &str,
        name: &str,
        data: &[u8],
    ) -> Result<String, NodeError> {
        let _ = (flow_id, chat_id, data);
        Err(NodeError::Message(format!("File {name} cannot be kept")))
    }
    /// Loads the skills selected on an Agent node: `(name, description, content)`.
    async fn skills(&self, names: &[String]) -> Result<Vec<(String, String, String)>, NodeError>;
}

/// Iteration context (`iterationContext`).
#[derive(Debug, Clone)]
pub struct IterationContext {
    pub index: usize,
    pub value: Value,
    pub is_first: bool,
    pub is_last: bool,
}

/// Everything a node receives for one execution.
pub struct NodeRunContext {
    pub node_id: String,
    pub node_label: String,
    pub node_name: String,
    /// Resolved inputs (`node.data.inputs` after variable resolution).
    pub inputs: Map<String, Value>,
    /// Data received from the previous node(s) (`combineNodeInputs`).
    pub incoming: Value,
    /// `finalInput`: question, serialized form or webhook JSON.
    pub final_input: String,
    pub form: Map<String, Value>,
    pub webhook: Option<Value>,
    /// Images sent with the question: `{mime, file | url}` (`vibeflow_llm::ImagePart`).
    pub images: Vec<Value>,
    /// Runtime state (`$flow.state`).
    pub state: Map<String, Value>,
    pub chat_id: String,
    pub session_id: String,
    pub flow_id: String,
    pub workspace_id: String,
    pub past_chat_history: Vec<HistoryMessage>,
    pub runtime_chat_history: Vec<HistoryMessage>,
    pub is_last_node: bool,
    pub streaming: bool,
    pub human_input: Option<HumanInput>,
    /// On human-in-the-loop resume: `data` of this node's `STOPPED` trace element
    /// (pending tool calls, chat history of the agent loop…).
    pub resume_data: Option<Value>,
    pub iteration: Option<IterationContext>,
    /// Ids of the nodes already executed with their label (`listPreviousNodes`, loop targets).
    pub previous_nodes: Vec<(String, String)>,
    pub project_dir: Option<PathBuf>,
    pub cancel: CancellationToken,
    pub sink: Arc<dyn EventSink>,
    pub services: Arc<dyn RuntimeServices>,
    /// Global variables (`$vars`) for user code.
    pub vars: Map<String, Value>,
}

impl NodeRunContext {
    pub fn emit(&self, event: StreamEvent) {
        self.sink.emit(&self.chat_id, event);
    }

    pub fn check_cancelled(&self) -> Result<(), NodeError> {
        if self.cancel.is_cancelled() {
            Err(NodeError::Aborted)
        } else {
            Ok(())
        }
    }

    pub fn tool_ctx(&self) -> ToolCallContext {
        ToolCallContext {
            chat_id: self.chat_id.clone(),
            session_id: self.session_id.clone(),
            flow_id: self.flow_id.clone(),
            input: self.final_input.clone(),
            state: self.state.clone(),
            project_dir: self.project_dir.clone(),
            cancel: self.cancel.clone(),
            artifacts: Artifacts::default(),
            sink: self.sink.clone(),
        }
    }

    pub fn input_str(&self, name: &str) -> String {
        match self.inputs.get(name) {
            Some(Value::String(s)) => s.clone(),
            Some(Value::Null) | None => String::new(),
            Some(v) => v.to_string(),
        }
    }

    pub fn input_bool(&self, name: &str) -> bool {
        match self.inputs.get(name) {
            Some(Value::Bool(b)) => *b,
            Some(Value::String(s)) => s == "true",
            _ => false,
        }
    }

    pub fn input_f64(&self, name: &str) -> Option<f64> {
        match self.inputs.get(name) {
            Some(Value::Number(n)) => n.as_f64(),
            Some(Value::String(s)) => s.trim().parse().ok(),
            _ => None,
        }
    }

    pub fn input_array(&self, name: &str) -> Vec<Value> {
        match self.inputs.get(name) {
            Some(Value::Array(a)) => a.clone(),
            Some(Value::String(s)) if s.trim_start().starts_with('[') => {
                serde_json::from_str(s).unwrap_or_default()
            }
            _ => vec![],
        }
    }
}

/// Result of a node execution (`nodeResult`): stored in `executionData[].data`.
#[derive(Debug, Clone, Default)]
pub struct NodeResult {
    pub input: Value,
    pub output: Value,
    pub state: Map<String, Value>,
    pub chat_history: Vec<HistoryMessage>,
}

/// A node implementation of the Agent Flows family.
#[async_trait]
pub trait AgentflowNode: Send + Sync {
    /// Node name (`startAgentflow`, `llmAgentflow`, …).
    fn name(&self) -> &'static str;
    async fn run(&self, ctx: &mut NodeRunContext) -> Result<NodeResult, NodeError>;
}
