//! Flow validation (`GET /validation/:id`, `FONCTIONNALITES/03_AGENTFLOWS_V2_CANVAS.md` §7.4).
//! The same function runs in the editor on the unsaved graph (documented improvement).

use crate::{FlowData, InputParam, display};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::HashSet;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ValidationResult {
    pub id: String,
    pub label: String,
    pub name: String,
    pub issues: Vec<String>,
}

fn is_empty(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => true,
        Some(Value::String(s)) => s.is_empty(),
        _ => false,
    }
}

/// Validates a flow. `schedule_check` validates the Start node schedule (cron) and returns an
/// error message when invalid; it is provided by the server (cron parsing is native-only).
pub fn validate_flow(
    flow: &FlowData,
    schedule_check: Option<&dyn Fn(&Map<String, Value>) -> Option<String>>,
) -> Vec<ValidationResult> {
    let mut results = Vec::new();
    let mut connected: HashSet<&str> = HashSet::new();
    for e in &flow.edges {
        connected.insert(e.source.as_str());
        connected.insert(e.target.as_str());
    }
    let node_ids: HashSet<&str> = flow.nodes.iter().map(|n| n.id.as_str()).collect();

    for node in flow.executable_nodes() {
        let mut issues = Vec::new();
        let single_node_flow = flow.executable_nodes().count() == 1;
        if !connected.contains(node.id.as_str()) && !single_node_flow {
            issues.push("This node is not connected to anything".to_string());
        }
        let inputs = display::inputs_with_defaults(&node.data.input_params, &node.data.inputs);
        for p in &node.data.input_params {
            if !display::is_displayed(p, &inputs, None) {
                continue;
            }
            check_param(p, &node.data.inputs, &mut issues);
        }
        if node.data.name == crate::agentflow::START_NODE {
            if let Some(check) = schedule_check {
                if node.input_str("startInputType") == "scheduleInput" {
                    if let Some(err) = check(&node.data.inputs) {
                        issues.push(format!("Schedule configuration is invalid: {err}"));
                    }
                }
            }
        }
        if !issues.is_empty() {
            results.push(ValidationResult {
                id: node.id.clone(),
                label: node.data.label.clone(),
                name: node.data.name.clone(),
                issues,
            });
        }
    }

    for e in &flow.edges {
        let s = node_ids.contains(e.source.as_str());
        let t = node_ids.contains(e.target.as_str());
        let issue = match (s, t) {
            (false, false) => {
                Some("Disconnected edge - both source and target nodes do not exist".to_string())
            }
            (false, true) => Some(format!(
                "Connected to non-existent source node {}",
                e.source
            )),
            (true, false) => Some(format!(
                "Connected to non-existent target node {}",
                e.target
            )),
            _ => None,
        };
        if let Some(issue) = issue {
            results.push(ValidationResult {
                id: e.id.clone(),
                label: "Edge".into(),
                name: "edge".into(),
                issues: vec![issue],
            });
        }
    }
    results
}

fn check_param(p: &InputParam, inputs: &Map<String, Value>, issues: &mut Vec<String>) {
    let value = inputs.get(&p.name);
    if p.param_type == "credential" {
        if !p.is_optional() && is_empty(value) {
            issues.push("Credential is required".into());
        }
        return;
    }
    if !p.is_optional() && is_empty(value) {
        issues.push(format!("{} is required", p.label));
        return;
    }
    if p.param_type == "array" {
        if let (Some(sub), Some(Value::Array(items))) = (&p.array, value) {
            for (i, item) in items.iter().enumerate() {
                let item_map = item.as_object().cloned().unwrap_or_default();
                // Conditions may reference siblings (`field`) or indexed paths (`name[$index].field`).
                let mut scope = inputs.clone();
                for (k, v) in &item_map {
                    scope.insert(k.clone(), v.clone());
                }
                for sp in sub {
                    if !display::is_displayed(sp, &scope, Some(i)) {
                        continue;
                    }
                    if !sp.is_optional() && is_empty(item_map.get(&sp.name)) {
                        issues.push(format!(
                            "{} item #{}: {} is required",
                            p.label,
                            i + 1,
                            sp.label
                        ));
                    }
                }
            }
        }
    }
    // Sub-configuration of a selected component (`<name>Config`), e.g. `llmModelConfig`.
    if p.load_config == Some(true) {
        if let Some(Value::Object(cfg)) = inputs.get(&format!("{}Config", p.name)) {
            if cfg.get("credential").is_some_and(|c| is_empty(Some(c)))
                && cfg.contains_key("FLOWISE_CREDENTIAL_ID")
            {
                issues.push(format!("{} requires a credential", p.label));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agentflow;
    use serde_json::json;

    #[test]
    fn llm_without_model() {
        let flow: FlowData = serde_json::from_value(json!({
            "nodes":[
              {"id":"startAgentflow_0","data":{"id":"startAgentflow_0","name":"startAgentflow","label":"Start","inputParams":[],"inputs":{}}},
              {"id":"llmAgentflow_0","data":{"id":"llmAgentflow_0","name":"llmAgentflow","label":"LLM",
                 "inputParams":[{"label":"Model","name":"llmModel","type":"asyncOptions"},
                                {"label":"Messages","name":"llmMessages","type":"array","optional":true,
                                 "array":[{"label":"Role","name":"role","type":"options"},{"label":"Content","name":"content","type":"string"}]}],
                 "inputs":{"llmModel":"","llmMessages":[{"role":"system","content":""}]}}},
              {"id":"lonely_0","data":{"id":"lonely_0","name":"directReplyAgentflow","label":"Direct Reply","inputParams":[],"inputs":{}}}
            ],
            "edges":[{"id":"e1","source":"startAgentflow_0","target":"llmAgentflow_0"},{"id":"e2","source":"x","target":"llmAgentflow_0"}]
        })).unwrap();
        let r = validate_flow(&flow, None);
        let llm = r.iter().find(|x| x.id == "llmAgentflow_0").unwrap();
        assert!(llm.issues.contains(&"Model is required".to_string()));
        assert!(
            llm.issues
                .contains(&"Messages item #1: Content is required".to_string())
        );
        let lonely = r.iter().find(|x| x.id == "lonely_0").unwrap();
        assert_eq!(
            lonely.issues,
            vec!["This node is not connected to anything"]
        );
        assert!(
            r.iter()
                .any(|x| x.issues[0] == "Connected to non-existent source node x")
        );
        let _ = agentflow::START_NODE;
    }

    #[test]
    fn schedule_hook() {
        let flow: FlowData = serde_json::from_value(json!({
            "nodes":[{"id":"startAgentflow_0","data":{"id":"startAgentflow_0","name":"startAgentflow","label":"Start","inputParams":[],"inputs":{"startInputType":"scheduleInput"}}}],
            "edges":[]
        })).unwrap();
        let check = |_: &Map<String, Value>| Some("bad cron".to_string());
        let r = validate_flow(&flow, Some(&check));
        assert_eq!(
            r[0].issues,
            vec!["Schedule configuration is invalid: bad cron"]
        );
    }
}
