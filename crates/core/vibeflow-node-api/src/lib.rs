//! # vibeflow-node-api
//!
//! Contract between the workflow engine and the node families (`SYSTEME_NOEUDS_COMPOSANTS.md`).
//!
//! * [`NodeDescriptor`] / [`CredentialDescriptor`] — serializable metadata identical in shape to
//!   Flowise `INode` / `INodeCredential` (served by `GET /api/v1/nodes`, consumed by the editor).
//! * [`events::StreamEvent`] — SSE events (`STREAMING_SSE_EVENEMENTS.md` §3), wire-compatible.
//! * [`runtime`] (feature `runtime`, native only) — the traits a node implementation uses
//!   ([`runtime::AgentflowNode`], [`runtime::Tool`], [`runtime::RuntimeServices`]).
//!
//! The contract is versioned by [`NODE_API_VERSION`]; a node family declares the version it was
//! written for and the engine refuses incompatible major versions.

pub mod events;
#[cfg(feature = "runtime")]
pub mod runtime;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use vibeflow_flow_model::InputParam;

/// Version of the node contract (semver). Bump the major on breaking changes of `runtime`.
pub const NODE_API_VERSION: &str = "1.0.0";

/// Setting of the server that nobody may read from a flow, a tool or a program it starts.
pub fn is_secret_env(name: &str) -> bool {
    let n = name.to_uppercase();
    [
        "SECRETKEY",
        "JWT_",
        "TOKEN_HASH",
        "SESSION_SECRET",
        "SMTP_PASSWORD",
        "DATABASE_PASSWORD",
        "SOURCE_DATABASE_URL",
        "LANGSMITH_API_KEY",
        "LANGCHAIN_API_KEY",
    ]
    .iter()
    .any(|p| n.contains(p))
}

/// Names of the secret settings of this process, to remove from the programs that the tools start.
#[cfg(feature = "runtime")]
pub fn secret_env() -> impl Iterator<Item = std::ffi::OsString> {
    std::env::vars_os()
        .map(|(k, _)| k)
        .filter(|k| is_secret_env(&k.to_string_lossy()))
}

/// Catalogue entry of a node (`INode` as returned by `GET /api/v1/nodes`).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct NodeDescriptor {
    pub label: String,
    pub name: String,
    pub version: f64,
    #[serde(rename = "type")]
    pub node_type: String,
    #[serde(default)]
    pub icon: String,
    pub category: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub base_classes: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credential: Option<InputParam>,
    #[serde(default)]
    pub inputs: Vec<InputParam>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outputs: Option<Vec<Value>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hide_input: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hide_output: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub badge: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deprecate_message: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tags: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub documentation: Option<String>,
    /// `true` when this build can execute the node (otherwise execution fails with
    /// « Node X not yet supported in this build », `SYSTEME_NOEUDS_COMPOSANTS.md` §8.4).
    #[serde(default)]
    pub supported: bool,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// Credential definition (`INodeCredential`, `GET /api/v1/components-credentials`).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CredentialDescriptor {
    pub label: String,
    pub name: String,
    #[serde(default)]
    pub version: f64,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub inputs: Vec<InputParam>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
}

impl NodeDescriptor {
    /// Converts the descriptor into the `data` of a flow node (before `init_node`).
    pub fn to_node_data(&self) -> vibeflow_flow_model::NodeData {
        let mut params = self.inputs.clone();
        if let Some(c) = &self.credential {
            params.insert(0, c.clone());
        }
        vibeflow_flow_model::NodeData {
            label: self.label.clone(),
            name: self.name.clone(),
            version: Some(Value::from(self.version)),
            node_type: Some(self.node_type.clone()),
            color: self.color.clone(),
            hide_input: self.hide_input,
            base_classes: self.base_classes.clone(),
            category: Some(self.category.clone()),
            description: Some(self.description.clone()),
            input_params: params,
            ..Default::default()
        }
    }

    /// Finds a parameter by name (top level).
    pub fn input(&self, name: &str) -> Option<&InputParam> {
        self.inputs.iter().find(|p| p.name == name)
    }
}

/// Error raised by a node or a tool; the message is shown to the user as-is.
#[derive(Debug, Clone, thiserror::Error)]
pub enum NodeError {
    #[error("{0}")]
    Message(String),
    #[error("Aborted")]
    Aborted,
    #[error("Node {0} not yet supported in this build")]
    Unsupported(String),
}

impl NodeError {
    pub fn msg(s: impl Into<String>) -> Self {
        NodeError::Message(s.into())
    }
}

impl From<serde_json::Error> for NodeError {
    fn from(e: serde_json::Error) -> Self {
        NodeError::Message(e.to_string())
    }
}

/// A message of the conversation history (`IMessage`).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct HistoryMessage {
    pub role: String,
    #[serde(default)]
    pub content: String,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl HistoryMessage {
    pub fn new(role: &str, content: impl Into<String>) -> Self {
        Self {
            role: role.into(),
            content: content.into(),
            extra: Map::new(),
        }
    }
}

/// A retrieved document (`sourceDocuments`).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Document {
    pub page_content: String,
    #[serde(default)]
    pub metadata: Map<String, Value>,
}

/// Human-in-the-loop resume payload (`humanInput`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct HumanInput {
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub start_node_id: Option<String>,
    #[serde(default)]
    pub feedback: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn descriptor_to_node_data_puts_credential_first() {
        let d = NodeDescriptor {
            label: "HTTP".into(),
            name: "httpAgentflow".into(),
            version: 1.1,
            node_type: "HTTP".into(),
            category: "Agent Flows".into(),
            credential: Some(InputParam {
                label: "HTTP Credential".into(),
                name: "credential".into(),
                param_type: "credential".into(),
                ..Default::default()
            }),
            inputs: vec![InputParam {
                label: "URL".into(),
                name: "url".into(),
                param_type: "string".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let nd = d.to_node_data();
        assert_eq!(nd.input_params[0].name, "credential");
        assert_eq!(nd.input_params.len(), 2);
    }
}
