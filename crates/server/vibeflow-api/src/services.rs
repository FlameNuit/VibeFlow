//! Host services given to the nodes and persistence of the executions.

use crate::browser::{WEB_BROWSER, WebBrowser};
use crate::predict::{Prediction, run_prediction, workspace_variables};
use crate::state::{AppState, obj};
use crate::workspaces::{CREDENTIAL, is_shared_with};
use async_trait::async_trait;
use serde_json::{Map, Value, json};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use vibeflow_core::enums::ExecutionState;
use vibeflow_db::{Cond, Query, json_col, schema, str_col};
use vibeflow_engine::{ExecutedData, ExecutionStore};
use vibeflow_node_api::runtime::{
    CancellationToken, Companions, NullSink, RuntimeServices, Tool, ToolCallContext, ToolSelection,
};
use vibeflow_node_api::{Document, NodeError};
use vibeflow_tool_runtime::RunError;
use vibeflow_tools_native::{COMPOSIO, OPENAPI, OpenApiToolkit};

/// Nested flow calls allowed below a prediction.
const MAX_DEPTH: u32 = 10;

pub struct DbExecutionStore(pub AppState);

#[async_trait]
impl ExecutionStore for DbExecutionStore {
    async fn create_execution(
        &self,
        id: &str,
        flow_id: &str,
        session_id: &str,
        workspace_id: &str,
        data: &[ExecutedData],
        state: ExecutionState,
    ) -> Result<(), String> {
        let row = obj([
            ("id", json!(id)),
            ("agentflowId", json!(flow_id)),
            ("sessionId", json!(session_id)),
            ("workspaceId", json!(workspace_id)),
            ("executionData", json!(data)),
            ("state", json!(state.as_str())),
            ("isPublic", json!(false)),
        ]);
        self.0.own("execution", id).await;
        self.0
            .db
            .insert(&schema::EXECUTION, row)
            .await
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    async fn update_execution(
        &self,
        id: &str,
        data: &[ExecutedData],
        state: ExecutionState,
    ) -> Result<(), String> {
        let mut row = obj([
            ("executionData", json!(data)),
            ("state", json!(state.as_str())),
        ]);
        if state == ExecutionState::Stopped {
            row.insert("stoppedDate".into(), json!(vibeflow_db::now_db()));
        }
        self.0
            .db
            .update_where(&schema::EXECUTION, &Query::new().eq("id", id), row)
            .await
            .map_err(|e| e.to_string())?;
        match state {
            ExecutionState::InProgress => self.0.own("execution", id).await,
            _ => self.0.disown("execution", id).await,
        }
        Ok(())
    }
}

#[derive(Clone)]
pub struct HostServices {
    pub state: AppState,
    pub workspace_id: String,
    pub project_dir: Option<PathBuf>,
    pub cancel: CancellationToken,
    pub depth: u32,
}

fn msg(e: impl std::fmt::Display) -> NodeError {
    NodeError::Message(e.to_string())
}

/// Decrypted data of a credential of the workspace.
pub async fn credential_data(
    state: &AppState,
    workspace_id: &str,
    id: &str,
) -> Result<Map<String, Value>, NodeError> {
    let row = state
        .db
        .find_one(&schema::CREDENTIAL, &Query::new().eq("id", id))
        .await
        .map_err(msg)?;
    let row = match row {
        // Of this workspace, or shared with it.
        Some(r)
            if r["workspaceId"] == workspace_id
                || is_shared_with(state, workspace_id, CREDENTIAL, id)
                    .await
                    .map_err(msg)? =>
        {
            Some(r)
        }
        _ => None,
    };
    let row = row.ok_or_else(|| NodeError::Message(format!("Credential {id} not found")))?;
    let data = vibeflow_crypto::decrypt_credential_data(
        str_col(&row, "encryptedData"),
        &state.secrets.encryption_key,
    )
    .map_err(msg)?;
    Ok(crate::oauth2::fresh(state, id, data).await)
}

/// Chat model chosen by the user: `{name, config}`, the credential being in the configuration.
pub async fn chat_model(
    state: &AppState,
    workspace_id: &str,
    chosen: &Value,
) -> Result<Box<dyn vibeflow_llm::ChatModel>, String> {
    let name = chosen["name"].as_str().unwrap_or("");
    let mut config = chosen["config"].as_object().cloned().unwrap_or_default();
    let credential = ["credential", "FLOWISE_CREDENTIAL_ID"]
        .iter()
        .find_map(|k| config.get(*k).and_then(Value::as_str))
        .filter(|v| !v.is_empty())
        .map(str::to_string);
    let secret = match credential {
        Some(id) => credential_data(state, workspace_id, &id)
            .await
            .map_err(|e| e.to_string())?,
        None => Map::new(),
    };
    if name == "chatOllama"
        && config
            .get("numCtx")
            .is_none_or(|v| v.is_null() || v.as_str() == Some(""))
    {
        // The long instructions do not fit in the default context of Ollama.
        config.insert("numCtx".into(), Value::from(16_384));
    }
    // The forms show the default model of the catalogue even when it was not saved.
    if vibeflow_llm::providers::model_of(&config).is_empty()
        && let Some(n) = state.nodes.iter().find(|n| n.name == name)
    {
        let model = n
            .inputs
            .iter()
            .find(|p| matches!(p.name.as_str(), "modelName" | "model"));
        if let Some((k, d)) = model.and_then(|p| Some((&p.name, p.default.as_ref()?))) {
            config.insert(k.clone(), d.clone());
        }
    }
    vibeflow_llm::create_chat_model(name, &config, &secret).map_err(|e| e.to_string())
}

#[async_trait]
impl RuntimeServices for HostServices {
    async fn companions(
        &self,
        ctx: &ToolCallContext,
        chosen: &[String],
    ) -> Result<Companions, NodeError> {
        crate::companions::of(&self.state, &self.workspace_id, ctx, chosen).await
    }

    async fn credential(&self, id: &str) -> Result<Map<String, Value>, NodeError> {
        credential_data(&self.state, &self.workspace_id, id).await
    }

    async fn tools(&self, sel: &ToolSelection) -> Result<Vec<Arc<dyn Tool>>, NodeError> {
        if self.state.cfg.disabled_nodes.contains(&sel.name) {
            return Err(NodeError::Message(format!(
                "Tool {} is disabled on this server",
                sel.name
            )));
        }
        // A flow written for the original program and never opened here.
        let mut own = (Value::from(sel.name.as_str()), sel.config.clone());
        if vibeflow_flow_model::agentflow::own_tool(&mut own.0, &mut own.1) {
            let name = own.0.as_str().unwrap_or("").to_string();
            let config = own.1;
            return self.tools(&ToolSelection { name, config }).await;
        }
        if let Some(id) = sel.name.strip_prefix("customTool:") {
            let q = Query::new()
                .eq("id", id)
                .eq("workspaceId", self.workspace_id.as_str());
            let row = self
                .state
                .db
                .find_one(&schema::TOOL, &q)
                .await
                .map_err(msg)?
                .ok_or_else(|| NodeError::Message(format!("Custom tool {id} not found")))?;
            return Ok(vec![Arc::new(CustomTool {
                services: self.clone(),
                row,
            })]);
        }
        if self
            .state
            .node(&sel.name)
            .is_some_and(|n| n.category == crate::mcp::CATEGORY)
        {
            return crate::mcp::agent_tools(&self.state, &self.workspace_id, sel).await;
        }
        if sel.name == OPENAPI {
            let kit = OpenApiToolkit::new(&sel.config).await.map_err(msg)?;
            let kit = Arc::new(kit);
            return Ok((0..kit.operations.len())
                .map(|at| {
                    Arc::new(OperationTool {
                        services: self.clone(),
                        kit: kit.clone(),
                        at,
                    }) as Arc<dyn Tool>
                })
                .collect());
        }
        if sel.name == WEB_BROWSER {
            return Ok(vec![Arc::new(WebBrowser::new(self, &sel.config).await?)]);
        }
        if sel.name == "ChatflowTool" {
            let s = |k: &str| {
                sel.config
                    .get(k)
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string()
            };
            if s("selectedChatflow").is_empty() {
                return Err(NodeError::Message(
                    "Agentflow Tool: no agentflow selected".into(),
                ));
            }
            return Ok(vec![Arc::new(FlowTool {
                services: self.clone(),
                flow_id: s("selectedChatflow"),
                name: s("name"),
                description: s("description"),
            })]);
        }
        // The key of a search service stays on the server: the tool receives the decrypted credential.
        let credential = ["FLOWISE_CREDENTIAL_ID", "credential"]
            .iter()
            .find_map(|k| sel.config.get(*k).and_then(Value::as_str))
            .filter(|id| !id.is_empty());
        let secret = match credential {
            Some(id) => self.credential(id).await?,
            None => Map::new(),
        };
        if sel.name == COMPOSIO {
            let env = &self.state.tool_env;
            return vibeflow_tools_native::composio_tools(&sel.config, &secret, env).await;
        }
        if let Some(tools) = vibeflow_tools_native::action_tools(
            &sel.name,
            &self.state.tool_env,
            &sel.config,
            &secret,
        ) {
            return tools;
        }
        vibeflow_tools_native::create_tool_with_secret(
            &sel.name,
            &self.state.tool_env,
            &sel.config,
            &secret,
        )
        .map(|t| vec![t])
        .ok_or_else(|| NodeError::Unsupported(sel.name.clone()))
    }

    async fn retrieve(
        &self,
        store: &str,
        query: &str,
        k: usize,
    ) -> Result<Vec<Document>, NodeError> {
        crate::docstore::retrieve(&self.state, &self.workspace_id, store, query, k)
            .await
            .map_err(|e| NodeError::Message(e.message))
    }

    async fn execute_flow(
        &self,
        flow_id: &str,
        question: &str,
        override_config: Option<Value>,
    ) -> Result<Value, NodeError> {
        if self.depth >= MAX_DEPTH {
            return Err(NodeError::Message(format!(
                "Too many nested agentflow calls (limit {MAX_DEPTH})"
            )));
        }
        let owned = self
            .state
            .db
            .count(
                &schema::CHAT_FLOW,
                &Query::new()
                    .eq("id", flow_id)
                    .eq("workspaceId", self.workspace_id.as_str()),
            )
            .await
            .map_err(msg)?;
        if owned == 0 {
            return Err(NodeError::Message(format!("Agentflow {flow_id} not found")));
        }
        let over = match override_config {
            Some(Value::Object(m)) => m,
            Some(Value::String(s)) => serde_json::from_str(&s).unwrap_or_default(),
            _ => Map::new(),
        };
        let p = Prediction {
            flow_id: flow_id.into(),
            question: Some(question.into()),
            override_config: over,
            internal: true,
            chat_type: "INTERNAL".into(),
            project_dir: self.project_dir.clone(),
            cancel: self.cancel.child_token(),
            depth: self.depth + 1,
            sink: Arc::new(NullSink),
            ..Prediction::new(flow_id)
        };
        // Boxed: a flow may call itself through this method.
        let fut: futures::future::BoxFuture<'_, _> = Box::pin(run_prediction(&self.state, p));
        match fut.await {
            Ok(v) => Ok(v),
            Err(_) if self.cancel.is_cancelled() => Err(NodeError::Aborted),
            Err(e) => Err(msg(e)),
        }
    }

    async fn run_javascript(
        &self,
        code: &str,
        sandbox: Map<String, Value>,
    ) -> Result<Value, NodeError> {
        let timeout = Duration::from_millis(self.state.cfg.sandbox_timeout_ms);
        match vibeflow_js::run(
            vibeflow_llm::http_client(),
            code,
            sandbox,
            timeout,
            self.cancel.clone(),
        )
        .await
        {
            Ok(out) => {
                for line in &out.logs {
                    tracing::info!(target: "vibeflow::javascript", "{line}");
                }
                Ok(out.value)
            }
            Err(vibeflow_js::JsError::Cancelled) => Err(NodeError::Aborted),
            Err(e) => Err(msg(e)),
        }
    }

    async fn stored_file(&self, flow_id: &str, file: &str) -> Result<Vec<u8>, NodeError> {
        // The name never holds a separator, the identifier chosen by a caller may.
        match (self.own_flow(flow_id).await?, file.rsplit_once('/')) {
            (Some(flow), Some((chat, name))) => {
                crate::storage::read(&self.state, &flow, chat, name)
                    .await
                    .map_err(|e| NodeError::Message(e.message))
            }
            _ => Err(NodeError::Message(format!("File {file} not found"))),
        }
    }

    async fn store_file(
        &self,
        flow_id: &str,
        chat_id: &str,
        name: &str,
        data: &[u8],
    ) -> Result<String, NodeError> {
        let flow = self
            .own_flow(flow_id)
            .await?
            .ok_or_else(|| NodeError::Message(format!("Agentflow {flow_id} not found")))?;
        crate::storage::store(&self.state, &flow, chat_id, name, data)
            .await
            .map_err(|e| NodeError::Message(e.message))
    }

    async fn skills(&self, names: &[String]) -> Result<Vec<(String, String, String)>, NodeError> {
        let q = Query::new()
            .eq("workspace_id", self.workspace_id.as_str())
            .eq("enabled", true)
            .cond(Cond::In("name", names.iter().map(|n| json!(n)).collect()));
        let mut out = vec![];
        for row in self.state.db.find(&schema::SKILL, &q).await.map_err(msg)? {
            let dir = PathBuf::from(str_col(&row, "dir_path"));
            match std::fs::read_to_string(dir.join("SKILL.md")) {
                // The directory lets the agent open the referenced files with the Read and Bash tools.
                Ok(text) => out.push((
                    str_col(&row, "name").into(),
                    str_col(&row, "description").into(),
                    format!("Skill directory: {}\n\n{text}", dir.display()),
                )),
                Err(e) => tracing::warn!("skill {} skipped: {e}", str_col(&row, "name")),
            }
        }
        Ok(out)
    }
}

impl HostServices {
    /// A flow of the workspace of the run.
    async fn own_flow(&self, id: &str) -> Result<Option<Map<String, Value>>, NodeError> {
        let q = Query::new()
            .eq("id", id)
            .eq("workspaceId", self.workspace_id.as_str());
        self.state
            .db
            .find_one(&schema::CHAT_FLOW, &q)
            .await
            .map_err(msg)
    }

    /// Runs a custom tool, which also knows the flow and the variables of the workspace.
    async fn run_custom_tool(
        &self,
        row: &Map<String, Value>,
        args: Map<String, Value>,
        ctx: &ToolCallContext,
    ) -> Result<String, NodeError> {
        let wasm = crate::custom_tools::wasm(&self.state, row)
            .await
            .map_err(NodeError::Message)?;
        let vars = workspace_variables(&self.state, &self.workspace_id)
            .await
            .map_err(msg)?;
        let input = json!({
            "args": args,
            "vars": vars,
            "flow": {"chatflowId": ctx.flow_id, "sessionId": ctx.session_id, "chatId": ctx.chat_id, "input": ctx.input, "state": ctx.state},
        });
        let limit = Duration::from_millis(self.state.cfg.sandbox_timeout_ms);
        let client = vibeflow_llm::http_client();
        match vibeflow_tool_runtime::run(client, wasm, input, limit, self.cancel.clone()).await {
            Ok(out) => {
                for line in &out.logs {
                    tracing::info!(target: "vibeflow::tool", "{line}");
                }
                Ok(vibeflow_tools_native::truncate(
                    out.text,
                    self.state.tool_env.max_output,
                ))
            }
            Err(RunError::Cancelled) => Err(NodeError::Aborted),
            Err(e) => Err(msg(e)),
        }
    }
}

/// An agentflow exposed as a tool of an agent.
struct FlowTool {
    services: HostServices,
    flow_id: String,
    name: String,
    description: String,
}

#[async_trait]
impl Tool for FlowTool {
    fn name(&self) -> String {
        if self.name.trim().is_empty() {
            "agentflow_tool".into()
        } else {
            self.name.clone()
        }
    }
    fn description(&self) -> String {
        if self.description.trim().is_empty() {
            "Ask another agentflow".into()
        } else {
            self.description.clone()
        }
    }
    fn schema(&self) -> Value {
        json!({"type": "object", "properties": {"input": {"type": "string", "description": "Input question for the agentflow"}}, "required": ["input"]})
    }
    async fn call(&self, args: Value, _: &ToolCallContext) -> Result<String, NodeError> {
        let r = self
            .services
            .execute_flow(&self.flow_id, args["input"].as_str().unwrap_or(""), None)
            .await?;
        Ok(r["text"].as_str().unwrap_or("").to_string())
    }
}

/// A tool in Rust created in the Tools page.
struct CustomTool {
    services: HostServices,
    row: Map<String, Value>,
}

impl CustomTool {
    fn properties(&self) -> Vec<Value> {
        json_col(&self.row, "schema")
            .and_then(|s| s.as_array().cloned())
            .unwrap_or_default()
    }
}

#[async_trait]
impl Tool for CustomTool {
    fn name(&self) -> String {
        str_col(&self.row, "name").into()
    }
    fn description(&self) -> String {
        str_col(&self.row, "description").into()
    }
    fn schema(&self) -> Value {
        let mut props = Map::new();
        let mut required = vec![];
        for p in self.properties() {
            let Some(name) = p["property"].as_str().filter(|n| !n.is_empty()) else {
                continue;
            };
            let kind = p["type"].as_str().unwrap_or("string");
            let mut field = json!({"type": if kind == "date" { "string" } else { kind }, "description": p["description"]});
            if kind == "date" {
                field["format"] = json!("date-time");
            }
            props.insert(name.into(), field);
            if p["required"] == true {
                required.push(name.to_string());
            }
        }
        json!({"type": "object", "properties": props, "required": required})
    }
    async fn call(&self, args: Value, ctx: &ToolCallContext) -> Result<String, NodeError> {
        let mut given = Map::new();
        for p in self.properties() {
            let Some(name) = p["property"].as_str() else {
                continue;
            };
            match args.get(name).filter(|v| !v.is_null()) {
                Some(v) => {
                    given.insert(name.into(), v.clone());
                }
                None if p["required"] == true => {
                    return Err(NodeError::Message(format!("{name} is required")));
                }
                None => {}
            }
        }
        self.services.run_custom_tool(&self.row, given, ctx).await
    }
}

/// One operation of an OpenAPI Toolkit.
struct OperationTool {
    services: HostServices,
    kit: Arc<OpenApiToolkit>,
    at: usize,
}

#[async_trait]
impl Tool for OperationTool {
    fn name(&self) -> String {
        self.kit.operations[self.at].name.clone()
    }
    fn description(&self) -> String {
        self.kit.operations[self.at].description.clone()
    }
    fn schema(&self) -> Value {
        self.kit.operations[self.at].schema.clone()
    }
    async fn call(&self, args: Value, _: &ToolCallContext) -> Result<String, NodeError> {
        let op = &self.kit.operations[self.at];
        let limit = Duration::from_millis(self.services.state.cfg.sandbox_timeout_ms);
        let client = vibeflow_llm::http_client();
        let out = tokio::select! {
            r = self.kit.send(&client, op, &args, limit) => r,
            _ = self.services.cancel.cancelled() => return Err(NodeError::Aborted),
        }
        .map_err(|e| NodeError::Message(format!("{}: {e}", op.name)))?;
        Ok(vibeflow_tools_native::truncate(
            out,
            self.services.state.tool_env.max_output,
        ))
    }
    fn return_direct(&self) -> bool {
        self.kit.return_direct
    }
}
