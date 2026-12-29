//! Agent Flows node implementations (`MOTEUR_EXECUTION_AGENTFLOW_V2.md` §6).
//!
//! The Iteration node is driven by the engine itself (recursive sub-flow) and Sticky Notes are
//! never executed, so they have no implementation here.

mod agent;
mod basic;
mod llm;
pub mod model;

use serde_json::{Map, Value, json};
use std::sync::Arc;
use vibeflow_llm::ProducedFile;
use vibeflow_node_api::events::StreamEvent;
use vibeflow_node_api::runtime::{AgentflowNode, NodeRunContext, ToolCallContext};

pub use agent::AgentNode;
pub use basic::{
    ConditionNode, CustomFunctionNode, DirectReplyNode, ExecuteFlowNode, HttpNode, HumanInputNode,
    LoopNode, RetrieverNode, StartNode, ToolNode,
};
pub use llm::{ConditionAgentNode, LlmNode};

/// Every node implementation of this crate.
pub fn all_nodes() -> Vec<Arc<dyn AgentflowNode>> {
    vec![
        Arc::new(StartNode),
        Arc::new(LlmNode),
        Arc::new(AgentNode),
        Arc::new(ConditionNode),
        Arc::new(ConditionAgentNode),
        Arc::new(HumanInputNode),
        Arc::new(LoopNode),
        Arc::new(DirectReplyNode),
        Arc::new(CustomFunctionNode),
        Arc::new(ToolNode),
        Arc::new(RetrieverNode),
        Arc::new(HttpNode),
        Arc::new(ExecuteFlowNode),
    ]
}

/// Text of a JSON value (strings unquoted).
pub(crate) fn text(v: &Value) -> String {
    vibeflow_vars::value_to_text(v)
}

/// Array input that may arrive as JSON text.
pub(crate) fn as_array(v: Option<&Value>) -> Vec<Value> {
    match v {
        Some(Value::Array(a)) => a.clone(),
        Some(Value::String(s)) if s.trim_start().starts_with('[') => {
            serde_json::from_str(s).unwrap_or_default()
        }
        _ => vec![],
    }
}

pub(crate) fn as_object(v: Option<&Value>) -> Map<String, Value> {
    match v {
        Some(Value::Object(m)) => m.clone(),
        Some(Value::String(s)) if s.trim_start().starts_with('{') => {
            serde_json::from_str(s).unwrap_or_default()
        }
        _ => Map::new(),
    }
}

/// `updateFlowState`: applies `[{key, value}]` where values may reference `{{ output }}`.
pub(crate) fn apply_update_state(
    state: &mut Map<String, Value>,
    updates: &[Value],
    output: &Value,
) {
    for u in updates {
        let key = u.get("key").map(text).unwrap_or_default();
        if key.is_empty() {
            continue;
        }
        let value = match u.get("value") {
            Some(Value::String(s)) if s.contains("{{") && s.contains("output") => {
                vibeflow_vars::resolve_output_template(s, output)
            }
            Some(v) => v.clone(),
            None => Value::Null,
        };
        state.insert(key, value);
    }
}

/// Keeps the pictures that the tools made with the conversation (`FILE-STORAGE::<name>`); the other
/// artifacts are texts, which go with the message.
pub(crate) async fn keep_artifacts(ctx: &NodeRunContext, tc: &ToolCallContext) -> Vec<Value> {
    let mut out = vec![];
    for a in tc.artifacts.take() {
        let ext = match a.kind.as_str() {
            "png" => "png",
            "jpeg" => "jpg",
            _ => {
                out.push(json!({"type": a.kind, "data": String::from_utf8_lossy(&a.data)}));
                continue;
            }
        };
        let name = format!("artifact_{}.{ext}", chrono::Utc::now().timestamp_millis());
        let kept = ctx
            .services
            .store_file(&ctx.flow_id, &ctx.chat_id, &name, &a.data)
            .await;
        out.push(match kept {
            Ok(n) => json!({"type": a.kind, "data": format!("FILE-STORAGE::{n}")}),
            // The answer of the tool stays useful without its picture.
            Err(e) => json!({"type": "markdown", "data": format!("The picture was not kept: {e}")}),
        });
    }
    out
}

/// Keeps the files made by the tools of the provider: `(artifacts, fileAnnotations)`. The pictures
/// are shown, the other files are downloaded (`{filePath, fileName}`).
pub(crate) async fn keep_files(
    ctx: &NodeRunContext,
    files: Vec<ProducedFile>,
) -> (Vec<Value>, Vec<Value>) {
    let (mut pictures, mut notes) = (vec![], vec![]);
    for f in files {
        let kept = match &f.data {
            Ok(data) => ctx
                .services
                .store_file(&ctx.flow_id, &ctx.chat_id, &f.name, data)
                .await
                .map_err(|e| e.to_string()),
            Err(e) => Err(e.clone()),
        };
        let name = match kept {
            Ok(n) => n,
            Err(e) => {
                let text = format!("The file {} was not kept: {e}", f.name);
                pictures.push(json!({"type": "markdown", "data": text}));
                continue;
            }
        };
        let path = format!("FILE-STORAGE::{name}");
        let ext = name.rsplit('.').next().unwrap_or("").to_lowercase();
        match ext.as_str() {
            "png" | "jpeg" | "webp" => pictures.push(json!({"type": ext, "data": path})),
            "jpg" => pictures.push(json!({"type": "jpeg", "data": path})),
            _ => notes.push(json!({"filePath": path, "fileName": name})),
        }
    }
    (pictures, notes)
}

/// Puts the artifacts in the output of a node, and in the stream when it gives the final answer.
pub(crate) fn show_artifacts(ctx: &NodeRunContext, output: &mut Value, made: Vec<Value>) {
    if made.is_empty() {
        return;
    }
    let made = Value::Array(made);
    if ctx.is_last_node && ctx.streaming {
        ctx.emit(StreamEvent::artifacts(made.clone()));
    }
    output["artifacts"] = made;
}

/// Streams a complete text as tokens when the node produces the final answer.
pub(crate) fn stream_text(ctx: &NodeRunContext, content: &str) {
    if !(ctx.is_last_node && ctx.streaming) || content.is_empty() {
        return;
    }
    let mut buf = String::new();
    for (i, w) in content.split_inclusive(' ').enumerate() {
        buf.push_str(w);
        if i % 4 == 3 {
            ctx.emit(StreamEvent::token(&buf));
            buf.clear();
        }
    }
    if !buf.is_empty() {
        ctx.emit(StreamEvent::token(&buf));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn update_state_with_output() {
        let mut s = Map::new();
        apply_update_state(
            &mut s,
            &[
                json!({"key": "a", "value": "{{ output }}"}),
                json!({"key": "b", "value": "{{ output.x }}"}),
                json!({"key": "c", "value": "fixed"}),
            ],
            &json!({"content": "hello", "x": 2}),
        );
        assert_eq!(s["a"], "hello");
        assert_eq!(s["b"], 2);
        assert_eq!(s["c"], "fixed");
    }
}
