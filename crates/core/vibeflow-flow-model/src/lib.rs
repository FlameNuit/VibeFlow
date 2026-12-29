//! # vibeflow-flow-model
//!
//! Lossless model of the `flowData` JSON (React-Flow format used by Flowise 3.1.4) and the pure
//! rules shared by the server and the WASM editor:
//!
//! * [`display`] — `show` / `hide` evaluation of node parameters;
//! * [`agentflow`] — canvas V2 rules (single Start, no cycles, iteration containers, edge labels);
//! * [`validation`] — `GET /validation/:id` issues (also runnable in the editor).
//!
//! Unknown fields are preserved through `#[serde(flatten)] extra` maps so that a flow saved by
//! VibeFlow can still be opened by Flowise and vice-versa (ADR-01).
//!
//! Specification: `SYSTEME_NOEUDS_COMPOSANTS.md`, `FONCTIONNALITES/03_AGENTFLOWS_V2_CANVAS.md` §6-§7, §16.

pub mod agentflow;
pub mod display;
pub mod icons;
pub mod validation;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// `{nodes, edges, viewport}` stored in `chat_flow.flowData`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct FlowData {
    #[serde(default)]
    pub nodes: Vec<FlowNode>,
    #[serde(default)]
    pub edges: Vec<FlowEdge>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub viewport: Option<Viewport>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq)]
pub struct Viewport {
    #[serde(default, serialize_with = "js_num")]
    pub x: f64,
    #[serde(default, serialize_with = "js_num")]
    pub y: f64,
    #[serde(default = "one", serialize_with = "js_num")]
    pub zoom: f64,
}

/// Serializes a float like JavaScript's `JSON.stringify` (integral values without `.0`), which
/// keeps the flowData byte-for-byte comparable after a round trip.
pub fn js_num<S: serde::Serializer>(v: &f64, s: S) -> Result<S::Ok, S::Error> {
    if v.fract() == 0.0 && v.abs() < 9.0e15 {
        s.serialize_i64(*v as i64)
    } else {
        s.serialize_f64(*v)
    }
}

fn js_num_opt<S: serde::Serializer>(v: &Option<f64>, s: S) -> Result<S::Ok, S::Error> {
    match v {
        Some(v) => js_num(v, s),
        None => s.serialize_none(),
    }
}

fn one() -> f64 {
    1.0
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq)]
pub struct Position {
    #[serde(default, serialize_with = "js_num")]
    pub x: f64,
    #[serde(default, serialize_with = "js_num")]
    pub y: f64,
}

/// A React-Flow node. `type` is `agentFlow`, `iteration` or `stickyNote` for agentflows V2.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct FlowNode {
    pub id: String,
    #[serde(default)]
    pub position: Position,
    #[serde(rename = "type", default, skip_serializing_if = "Option::is_none")]
    pub node_type: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        serialize_with = "js_num_opt"
    )]
    pub width: Option<f64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        serialize_with = "js_num_opt"
    )]
    pub height: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position_absolute: Option<Position>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selected: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dragging: Option<bool>,
    /// Parent iteration container (`node.parentNode === iterationId`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_node: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extent: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<Value>,
    pub data: NodeData,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// `node.data` (INodeData): descriptor copy + user inputs.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct NodeData {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<Value>,
    #[serde(default)]
    pub name: String,
    #[serde(rename = "type", default, skip_serializing_if = "Option::is_none")]
    pub node_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hide_input: Option<bool>,
    #[serde(default)]
    pub base_classes: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default)]
    pub input_params: Vec<InputParam>,
    #[serde(default)]
    pub input_anchors: Vec<Value>,
    #[serde(default)]
    pub inputs: Map<String, Value>,
    #[serde(default)]
    pub output_anchors: Vec<Value>,
    #[serde(default)]
    pub outputs: Map<String, Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selected: Option<bool>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// INodeParams: one configurable parameter of a node.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct InputParam {
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub name: String,
    #[serde(rename = "type", default)]
    pub param_type: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub optional: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placeholder: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub options: Option<Vec<Value>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub array: Option<Vec<InputParam>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub show: Option<Map<String, Value>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hide: Option<Map<String, Value>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub load_method: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub load_config: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accept_variable: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rows: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub additional_params: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credential_names: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display: Option<bool>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl InputParam {
    /// `optional` may be a boolean or an object of conditions; only `true` counts as optional.
    pub fn is_optional(&self) -> bool {
        matches!(self.optional, Some(Value::Bool(true)))
    }
}

/// A React-Flow edge.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct FlowEdge {
    #[serde(default)]
    pub id: String,
    pub source: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_handle: Option<String>,
    pub target: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_handle: Option<String>,
    #[serde(rename = "type", default, skip_serializing_if = "Option::is_none")]
    pub edge_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub z_index: Option<i64>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl FlowData {
    /// Parses `chat_flow.flowData`.
    pub fn parse(s: &str) -> Result<Self, serde_json::Error> {
        serde_json::from_str(s)
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_else(|_| "{}".into())
    }

    pub fn node(&self, id: &str) -> Option<&FlowNode> {
        self.nodes.iter().find(|n| n.id == id)
    }

    pub fn node_mut(&mut self, id: &str) -> Option<&mut FlowNode> {
        self.nodes.iter_mut().find(|n| n.id == id)
    }

    /// Nodes that are executed (sticky notes excluded).
    pub fn executable_nodes(&self) -> impl Iterator<Item = &FlowNode> {
        self.nodes.iter().filter(|n| !n.is_sticky_note())
    }

    /// Returns the Start node of an agentflow, if any.
    pub fn start_node(&self) -> Option<&FlowNode> {
        self.nodes
            .iter()
            .find(|n| n.data.name == agentflow::START_NODE && n.parent_node.is_none())
    }
}

impl FlowNode {
    pub fn is_sticky_note(&self) -> bool {
        self.node_type.as_deref() == Some("stickyNote") || self.data.name == "stickyNoteAgentflow"
    }

    /// Reads an input value as a string (empty string when absent).
    pub fn input_str(&self, name: &str) -> String {
        match self.data.inputs.get(name) {
            Some(Value::String(s)) => s.clone(),
            Some(Value::Null) | None => String::new(),
            Some(v) => v.to_string(),
        }
    }
}

/// Generates the next free node id `<name>_<n>` (`getUniqueNodeId`).
pub fn unique_node_id(name: &str, nodes: &[FlowNode]) -> String {
    let mut n = 0;
    loop {
        let candidate = format!("{name}_{n}");
        if !nodes.iter().any(|x| x.id == candidate) {
            return candidate;
        }
        n += 1;
    }
}

/// Generates a unique node label (`getUniqueNodeLabel`): `Label` then `Label 1`, `Label 2`…
pub fn unique_node_label(label: &str, nodes: &[FlowNode]) -> String {
    if !nodes.iter().any(|x| x.data.label == label) {
        return label.to_string();
    }
    let mut n = 1;
    loop {
        let candidate = format!("{label} {n}");
        if !nodes.iter().any(|x| x.data.label == candidate) {
            return candidate;
        }
        n += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r##"{"nodes":[{"id":"startAgentflow_0","type":"agentFlow","position":{"x":1,"y":2},"width":103,"height":66,"data":{"id":"startAgentflow_0","label":"Start","name":"startAgentflow","version":1.1,"baseClasses":[],"inputParams":[{"label":"Input Type","name":"startInputType","type":"options","customKey":42}],"inputAnchors":[],"inputs":{"startInputType":"chatInput"},"outputAnchors":[{"id":"startAgentflow_0-output-startAgentflow","label":"Start","name":"startAgentflow"}],"outputs":{},"unknownField":true}}],"edges":[],"viewport":{"x":0,"y":0,"zoom":1},"someTopLevel":"kept"}"##;

    #[test]
    fn roundtrip_is_lossless() {
        let f = FlowData::parse(SAMPLE).unwrap();
        let a: Value = serde_json::from_str(SAMPLE).unwrap();
        let b: Value = serde_json::from_str(&f.to_json()).unwrap();
        assert_eq!(a, b);
        assert_eq!(
            f.start_node().unwrap().input_str("startInputType"),
            "chatInput"
        );
    }

    #[test]
    fn unique_ids() {
        let f = FlowData::parse(SAMPLE).unwrap();
        assert_eq!(
            unique_node_id("startAgentflow", &f.nodes),
            "startAgentflow_1"
        );
        assert_eq!(unique_node_id("llmAgentflow", &f.nodes), "llmAgentflow_0");
        assert_eq!(unique_node_label("Start", &f.nodes), "Start 1");
    }
}
