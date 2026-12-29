//! Pure scheduling logic (no I/O): graph construction, decision branches, joins and input
//! combination (`MOTEUR_EXECUTION_AGENTFLOW_V2.md` §3.5).

use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, HashMap, HashSet};
use vibeflow_flow_model::agentflow::is_decision_node;
use vibeflow_flow_model::{FlowEdge, FlowNode};

/// A (sub)graph being executed: the top-level flow or the children of an iteration node.
pub struct Scope {
    pub nodes: Vec<FlowNode>,
    pub edges: Vec<FlowEdge>,
    /// source → targets
    pub graph: HashMap<String, Vec<String>>,
    /// target → sources
    pub reversed: HashMap<String, Vec<String>>,
}

impl Scope {
    /// Top level: every non-sticky node that is not inside an iteration.
    pub fn top_level(nodes: &[FlowNode], edges: &[FlowEdge]) -> Self {
        let nodes: Vec<FlowNode> = nodes
            .iter()
            .filter(|n| !n.is_sticky_note() && n.parent_node.is_none())
            .cloned()
            .collect();
        Self::build(nodes, edges)
    }

    /// Children of an iteration node.
    pub fn iteration_children(nodes: &[FlowNode], edges: &[FlowEdge], iteration_id: &str) -> Self {
        let nodes: Vec<FlowNode> = nodes
            .iter()
            .filter(|n| !n.is_sticky_note() && n.parent_node.as_deref() == Some(iteration_id))
            .cloned()
            .collect();
        Self::build(nodes, edges)
    }

    fn build(nodes: Vec<FlowNode>, edges: &[FlowEdge]) -> Self {
        let ids: HashSet<&str> = nodes.iter().map(|n| n.id.as_str()).collect();
        let edges: Vec<FlowEdge> = edges
            .iter()
            .filter(|e| ids.contains(e.source.as_str()) && ids.contains(e.target.as_str()))
            .cloned()
            .collect();
        let mut graph: HashMap<String, Vec<String>> = HashMap::new();
        let mut reversed: HashMap<String, Vec<String>> = HashMap::new();
        for n in &nodes {
            graph.entry(n.id.clone()).or_default();
            reversed.entry(n.id.clone()).or_default();
        }
        for e in &edges {
            let g = graph.entry(e.source.clone()).or_default();
            if !g.contains(&e.target) {
                g.push(e.target.clone());
            }
            let r = reversed.entry(e.target.clone()).or_default();
            if !r.contains(&e.source) {
                r.push(e.source.clone());
            }
        }
        Self {
            nodes,
            edges,
            graph,
            reversed,
        }
    }

    pub fn node(&self, id: &str) -> Option<&FlowNode> {
        self.nodes.iter().find(|n| n.id == id)
    }

    pub fn children(&self, id: &str) -> &[String] {
        self.graph.get(id).map(Vec::as_slice).unwrap_or(&[])
    }

    pub fn parents(&self, id: &str) -> Vec<String> {
        self.reversed.get(id).cloned().unwrap_or_default()
    }

    /// Nodes without incoming edges (starting nodes of an iteration sub-flow).
    pub fn roots(&self) -> Vec<String> {
        self.nodes
            .iter()
            .filter(|n| self.reversed.get(&n.id).is_none_or(|v| v.is_empty()))
            .map(|n| n.id.clone())
            .collect()
    }
}

/// Nodes to skip after a decision node (`determineNodesToIgnore`). When no condition is
/// fulfilled, the last one (the "Else" branch) is forced to fulfilled. Mutates `output` so that
/// the stored trace shows the forced branch.
pub fn nodes_to_ignore(scope: &Scope, node: &FlowNode, output: &mut Value) -> Vec<String> {
    if !is_decision_node(&node.data.name) {
        return vec![];
    }
    let Some(conds) = output.get_mut("conditions").and_then(Value::as_array_mut) else {
        return vec![];
    };
    if conds.is_empty() {
        return vec![];
    }
    let any = conds.iter().any(|c| {
        c.get("isFulfilled")
            .and_then(Value::as_bool)
            .unwrap_or(false)
    });
    if !any && let Some(last) = conds.last_mut().and_then(Value::as_object_mut) {
        last.insert("isFulfilled".into(), Value::Bool(true));
    }
    let mut ignore = Vec::new();
    for (i, c) in conds.iter().enumerate() {
        if c.get("isFulfilled")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        {
            continue;
        }
        let handle = format!("{}-output-{}", node.id, i);
        for e in scope
            .edges
            .iter()
            .filter(|e| e.source == node.id && e.source_handle.as_deref() == Some(handle.as_str()))
        {
            ignore.push(e.target.clone());
        }
    }
    // A target reachable from a fulfilled branch is never ignored.
    let fulfilled_targets: HashSet<String> = conds
        .iter()
        .enumerate()
        .filter(|(_, c)| {
            c.get("isFulfilled")
                .and_then(Value::as_bool)
                .unwrap_or(false)
        })
        .flat_map(|(i, _)| {
            let handle = format!("{}-output-{}", node.id, i);
            scope
                .edges
                .iter()
                .filter(move |e| {
                    e.source == node.id && e.source_handle.as_deref() == Some(handle.as_str())
                })
                .map(|e| e.target.clone())
                .collect::<Vec<_>>()
        })
        .collect();
    ignore.retain(|t| !fulfilled_targets.contains(t));
    ignore
}

/// First decision node found by walking up the first parent chain (`findConditionParent`).
pub fn find_condition_parent(scope: &Scope, start: &str) -> Option<String> {
    let mut current = start.to_string();
    let mut seen = HashSet::new();
    while seen.insert(current.clone()) {
        let node = scope.node(&current)?;
        if is_decision_node(&node.data.name) {
            return Some(current);
        }
        current = scope.reversed.get(&current)?.first()?.clone();
    }
    None
}

/// A node waiting for its inputs (`IWaitingNode`).
#[derive(Debug, Clone, Default)]
pub struct WaitingNode {
    pub node_id: String,
    pub received: BTreeMap<String, Value>,
    pub expected: HashSet<String>,
    pub conditional_groups: HashMap<String, Vec<String>>,
}

impl WaitingNode {
    /// `setupNodeDependencies`: inputs coming from a decision branch are grouped by decision node
    /// (one of them is enough); the others are all required.
    pub fn setup(scope: &Scope, node_id: &str) -> Self {
        let mut w = WaitingNode {
            node_id: node_id.into(),
            ..Default::default()
        };
        for src in scope.parents(node_id) {
            match find_condition_parent(scope, &src) {
                Some(cond) => w.conditional_groups.entry(cond).or_default().push(src),
                None => {
                    w.expected.insert(src);
                }
            }
        }
        w
    }

    pub fn is_ready(&self) -> bool {
        self.expected.iter().all(|e| self.received.contains_key(e))
            && self
                .conditional_groups
                .values()
                .all(|g| g.iter().any(|s| self.received.contains_key(s)))
    }
}

/// `combineNodeInputs`: one input as is; several → `{json, text, binary, error}` keyed by source.
pub fn combine_inputs(received: &BTreeMap<String, Value>) -> Value {
    if received.len() == 1 {
        return received.values().next().cloned().unwrap_or(Value::Null);
    }
    let mut json_m = Map::new();
    let mut texts = Vec::new();
    let mut binary = Map::new();
    let mut error: Option<Value> = None;
    for (src, v) in received {
        json_m.insert(
            src.clone(),
            v.get("json").cloned().unwrap_or_else(|| v.clone()),
        );
        let t = v
            .get("text")
            .and_then(Value::as_str)
            .map(str::to_string)
            .or_else(|| {
                v.get("output")
                    .and_then(|o| o.get("content"))
                    .and_then(Value::as_str)
                    .map(str::to_string)
            })
            .unwrap_or_default();
        if !t.is_empty() {
            texts.push(t);
        }
        if let Some(b) = v.get("binary") {
            binary.insert(src.clone(), b.clone());
        }
        if let Some(e) = v.get("error").filter(|e| !e.is_null()) {
            error = Some(e.clone());
        }
    }
    json!({"json": json_m, "text": texts.join("\n"), "binary": binary, "error": error})
}

#[cfg(test)]
mod tests {
    use super::*;
    use vibeflow_flow_model::FlowData;

    fn flow(nodes: &[(&str, &str)], edges: &[(&str, &str, &str)]) -> FlowData {
        let nodes: Vec<Value> = nodes.iter().map(|(id, name)| json!({"id": id, "position": {"x":0,"y":0}, "type": "agentFlow", "data": {"id": id, "name": name, "label": id}})).collect();
        let edges: Vec<Value> = edges.iter().map(|(s, h, t)| json!({"id": format!("{s}-{t}"), "source": s, "sourceHandle": h, "target": t, "targetHandle": t})).collect();
        serde_json::from_value(json!({"nodes": nodes, "edges": edges})).unwrap()
    }

    #[test]
    fn join_waits_for_required_inputs() {
        let f = flow(
            &[
                ("s", "startAgentflow"),
                ("a", "llmAgentflow"),
                ("b", "llmAgentflow"),
                ("j", "llmAgentflow"),
            ],
            &[
                ("s", "s-output-startAgentflow", "a"),
                ("s", "s-output-startAgentflow", "b"),
                ("a", "x", "j"),
                ("b", "x", "j"),
            ],
        );
        let sc = Scope::top_level(&f.nodes, &f.edges);
        let mut w = WaitingNode::setup(&sc, "j");
        assert_eq!(w.expected.len(), 2);
        w.received.insert("a".into(), json!({}));
        assert!(!w.is_ready());
        w.received.insert("b".into(), json!({}));
        assert!(w.is_ready());
    }

    #[test]
    fn conditional_group_needs_one() {
        let f = flow(
            &[
                ("s", "startAgentflow"),
                ("c", "conditionAgentflow"),
                ("a", "llmAgentflow"),
                ("b", "llmAgentflow"),
                ("j", "directReplyAgentflow"),
            ],
            &[
                ("s", "h", "c"),
                ("c", "c-output-0", "a"),
                ("c", "c-output-1", "b"),
                ("a", "x", "j"),
                ("b", "x", "j"),
            ],
        );
        let sc = Scope::top_level(&f.nodes, &f.edges);
        let mut w = WaitingNode::setup(&sc, "j");
        assert!(w.expected.is_empty());
        assert_eq!(w.conditional_groups["c"].len(), 2);
        w.received.insert("b".into(), json!({}));
        assert!(w.is_ready());
    }

    #[test]
    fn else_branch_is_forced() {
        let f = flow(
            &[
                ("c", "conditionAgentflow"),
                ("a", "llmAgentflow"),
                ("b", "llmAgentflow"),
            ],
            &[("c", "c-output-0", "a"), ("c", "c-output-1", "b")],
        );
        let sc = Scope::top_level(&f.nodes, &f.edges);
        let mut out = json!({"conditions": [{"isFulfilled": false}, {"isFulfilled": false}]});
        let ign = nodes_to_ignore(&sc, sc.node("c").unwrap(), &mut out);
        assert_eq!(ign, vec!["a".to_string()]);
        assert_eq!(out["conditions"][1]["isFulfilled"], true);
        let mut out = json!({"conditions": [{"isFulfilled": true}, {"isFulfilled": false}]});
        assert_eq!(
            nodes_to_ignore(&sc, sc.node("c").unwrap(), &mut out),
            vec!["b".to_string()]
        );
    }

    #[test]
    fn combine() {
        let mut r = BTreeMap::new();
        r.insert("a".to_string(), json!({"output": {"content": "A"}}));
        assert_eq!(combine_inputs(&r), json!({"output": {"content": "A"}}));
        r.insert("b".to_string(), json!({"output": {"content": "B"}}));
        let c = combine_inputs(&r);
        assert_eq!(c["text"], "A\nB");
        assert!(c["json"]["a"].is_object());
    }
}
