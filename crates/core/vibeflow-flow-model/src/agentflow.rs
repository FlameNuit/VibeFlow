//! Agentflow V2 canvas rules (`FONCTIONNALITES/03_AGENTFLOWS_V2_CANVAS.md` §6, §7.2, §8, §16).
//! Pure functions shared by the WASM editor and the server.

use crate::{FlowData, FlowEdge, FlowNode, NodeData, Position, display};
use serde_json::{Map, Value, json};
use std::collections::{HashMap, HashSet};

pub const START_NODE: &str = "startAgentflow";
pub const ITERATION_NODE: &str = "iterationAgentflow";
pub const HUMAN_INPUT_NODE: &str = "humanInputAgentflow";
pub const CONDITION_NODE: &str = "conditionAgentflow";
pub const CONDITION_AGENT_NODE: &str = "conditionAgentAgentflow";
pub const LOOP_NODE: &str = "loopAgentflow";
pub const STICKY_NOTE_NODE: &str = "stickyNoteAgentflow";

/// Colours of the 15 agentflow nodes (`AGENTFLOW_ICONS`, §7.2).
pub const AGENTFLOW_COLORS: &[(&str, &str)] = &[
    ("conditionAgentflow", "#FFB938"),
    ("startAgentflow", "#7EE787"),
    ("llmAgentflow", "#64B5F6"),
    ("agentAgentflow", "#4DD0E1"),
    ("humanInputAgentflow", "#6E6EFD"),
    ("loopAgentflow", "#FFA07A"),
    ("directReplyAgentflow", "#4DDBBB"),
    ("customFunctionAgentflow", "#E4B7FF"),
    ("toolAgentflow", "#d4a373"),
    ("retrieverAgentflow", "#b8bedd"),
    ("conditionAgentAgentflow", "#ff8fab"),
    ("stickyNoteAgentflow", "#fee440"),
    ("httpAgentflow", "#FF7F7F"),
    ("iterationAgentflow", "#9C89B8"),
    ("executeFlowAgentflow", "#a3b18a"),
];

pub fn node_color(name: &str) -> &'static str {
    AGENTFLOW_COLORS
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, c)| *c)
        .unwrap_or("#9e9e9e")
}

/// Nodes whose outputs are conditional branches (`determineNodesToIgnore`).
pub fn is_decision_node(name: &str) -> bool {
    matches!(
        name,
        CONDITION_NODE | CONDITION_AGENT_NODE | HUMAN_INPUT_NODE
    )
}

/// Depth-first search: would adding `source → target` create a cycle (`wouldCreateCycle`)?
pub fn would_create_cycle(edges: &[FlowEdge], source: &str, target: &str) -> bool {
    if source == target {
        return true;
    }
    let mut adj: HashMap<&str, Vec<&str>> = HashMap::new();
    for e in edges {
        adj.entry(e.source.as_str())
            .or_default()
            .push(e.target.as_str());
    }
    // A cycle appears if `source` is reachable from `target`.
    let mut stack = vec![target];
    let mut seen = HashSet::new();
    while let Some(n) = stack.pop() {
        if n == source {
            return true;
        }
        if seen.insert(n) {
            if let Some(next) = adj.get(n) {
                stack.extend(next.iter().copied());
            }
        }
    }
    false
}

/// `isValidConnectionAgentflowV2`: no self-connection, no cycle, target must exist and not be Start.
pub fn is_valid_connection(flow: &FlowData, source: &str, target: &str) -> bool {
    if source == target {
        return false;
    }
    let Some(t) = flow.node(target) else {
        return false;
    };
    if flow.node(source).is_none() || t.data.name == START_NODE || t.is_sticky_note() {
        return false;
    }
    !would_create_cycle(&flow.edges, source, target)
}

/// Reason for refusing a drop on the canvas (snackbar messages of §6).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DropError {
    OnlyOneStart,
    NestedIteration,
    HumanInputInIteration,
}

impl DropError {
    pub fn message(&self) -> &'static str {
        match self {
            DropError::OnlyOneStart => "Only one start node is allowed",
            DropError::NestedIteration => "Nested iteration node is not supported yet",
            DropError::HumanInputInIteration => {
                "Human input node is not supported inside Iteration node"
            }
        }
    }
}

/// `can_drop(node, parent)`: checks the RG-03-1 and RG-03-3 rules before adding a node.
pub fn can_drop(
    flow: &FlowData,
    node_name: &str,
    parent_iteration: Option<&str>,
) -> Result<(), DropError> {
    if node_name == START_NODE && flow.nodes.iter().any(|n| n.data.name == START_NODE) {
        return Err(DropError::OnlyOneStart);
    }
    if parent_iteration.is_some() {
        if node_name == ITERATION_NODE {
            return Err(DropError::NestedIteration);
        }
        if node_name == HUMAN_INPUT_NODE {
            return Err(DropError::HumanInputInIteration);
        }
    }
    Ok(())
}

/// Label of an edge leaving `source_handle` of `source` (RG-03-5).
pub fn edge_label(source: &FlowNode, source_handle: &str) -> Option<String> {
    let idx = source_handle.rsplit('-').next()?;
    match source.data.name.as_str() {
        HUMAN_INPUT_NODE => match idx {
            "0" => Some("proceed".into()),
            "1" => Some("reject".into()),
            _ => None,
        },
        CONDITION_NODE | CONDITION_AGENT_NODE => idx.parse::<usize>().ok().map(|i| i.to_string()),
        _ => None,
    }
}

/// Builds a new edge with the agentflow data (`onConnect`).
pub fn new_edge(
    flow: &FlowData,
    source: &str,
    source_handle: &str,
    target: &str,
    target_handle: &str,
) -> Option<FlowEdge> {
    let s = flow.node(source)?;
    let t = flow.node(target)?;
    let mut data = json!({
        "sourceColor": s.data.color.clone().unwrap_or_else(|| node_color(&s.data.name).into()),
        "targetColor": t.data.color.clone().unwrap_or_else(|| node_color(&t.data.name).into()),
        "isHumanInput": s.data.name == HUMAN_INPUT_NODE,
    });
    if let Some(l) = edge_label(s, source_handle) {
        data["edgeLabel"] = Value::String(l);
    }
    let same_iteration = s.parent_node.is_some() && s.parent_node == t.parent_node;
    Some(FlowEdge {
        id: format!("{source}-{source_handle}-{target}-{target_handle}"),
        source: source.into(),
        source_handle: Some(source_handle.into()),
        target: target.into(),
        target_handle: Some(target_handle.into()),
        edge_type: Some("agentFlow".into()),
        data: Some(data),
        z_index: same_iteration.then_some(9999),
        extra: Default::default(),
    })
}

/// Output anchors of an agentflow node (`createAgentFlowOutputs` + dynamic condition outputs).
pub fn output_anchors(data: &NodeData) -> Vec<Value> {
    let id = &data.id;
    match data.name.as_str() {
        STICKY_NOTE_NODE => vec![],
        CONDITION_NODE => {
            let n = data
                .inputs
                .get("conditions")
                .and_then(Value::as_array)
                .map(|a| a.len())
                .unwrap_or(1);
            let mut v: Vec<Value> = (0..n)
                .map(|i| json!({"id": format!("{id}-output-{i}"), "label": i, "name": i, "description": format!("Condition {i}")}))
                .collect();
            v.push(json!({"id": format!("{id}-output-{n}"), "label": n, "name": n, "description": "Else"}));
            v
        }
        CONDITION_AGENT_NODE => {
            let n = data
                .inputs
                .get("conditionAgentScenarios")
                .and_then(Value::as_array)
                .map(|a| a.len())
                .unwrap_or(2)
                .max(1);
            (0..n)
                .map(|i| json!({"id": format!("{id}-output-{i}"), "label": i, "name": i, "description": format!("Condition {i}")}))
                .collect()
        }
        HUMAN_INPUT_NODE => vec![
            json!({"id": format!("{id}-output-0"), "label": "Proceed", "name": "proceed"}),
            json!({"id": format!("{id}-output-1"), "label": "Reject", "name": "reject"}),
        ],
        _ => vec![
            json!({"id": format!("{id}-output-{}", data.name), "label": data.label, "name": data.name}),
        ],
    }
}

/// Instantiates a node from its catalogue descriptor (`initNode`): parameter ids, default
/// values of visible parameters, output anchors and colour.
pub fn init_node(descriptor: &NodeData, new_id: &str, position: Position) -> FlowNode {
    let mut data = descriptor.clone();
    data.id = new_id.to_string();
    for p in data.input_params.iter_mut() {
        p.id = Some(format!("{new_id}-input-{}-{}", p.name, p.param_type));
    }
    let mut inputs = serde_json::Map::new();
    for p in &data.input_params {
        inputs.insert(
            p.name.clone(),
            p.default.clone().unwrap_or(Value::String(String::new())),
        );
    }
    display::apply_display(&mut data.input_params, &inputs, None);
    data.inputs = inputs;
    if data.color.is_none() {
        data.color = Some(node_color(&data.name).into());
    }
    data.output_anchors = output_anchors(&data);
    let node_type = match data.name.as_str() {
        ITERATION_NODE => "iteration",
        STICKY_NOTE_NODE => "stickyNote",
        _ => "agentFlow",
    };
    FlowNode {
        id: new_id.to_string(),
        position,
        node_type: Some(node_type.into()),
        width: None,
        height: None,
        position_absolute: None,
        selected: None,
        dragging: None,
        parent_node: None,
        extent: None,
        style: (data.name == ITERATION_NODE).then(|| json!({"width": 300, "height": 250})),
        data,
        extra: Default::default(),
    }
}

/// Removes a node, its iteration children and every attached edge (T-03-02).
pub fn remove_node(flow: &mut FlowData, id: &str) {
    let mut to_remove: HashSet<String> = HashSet::from([id.to_string()]);
    for n in &flow.nodes {
        if n.parent_node.as_deref() == Some(id) {
            to_remove.insert(n.id.clone());
        }
    }
    flow.nodes.retain(|n| !to_remove.contains(&n.id));
    flow.edges
        .retain(|e| !to_remove.contains(&e.source) && !to_remove.contains(&e.target));
}

/// Removes edges whose endpoint or handle no longer exists (`updateEdges` of the generator).
pub fn prune_orphan_edges(flow: &mut FlowData) {
    let ids: HashSet<String> = flow.nodes.iter().map(|n| n.id.clone()).collect();
    flow.edges
        .retain(|e| ids.contains(&e.source) && ids.contains(&e.target));
}

/// Words of a command line; quotes keep the spaces.
fn words(line: &str) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    let (mut quote, mut open) = (None, false);
    for c in line.chars() {
        match quote {
            Some(q) if c == q => quote = None,
            None if c == '"' || c == '\'' => {
                quote = Some(c);
                if !open {
                    out.push(String::new());
                }
                open = true;
            }
            None if c.is_whitespace() => open = false,
            _ => {
                if !open {
                    out.push(String::new());
                }
                open = true;
                if let Some(w) = out.last_mut() {
                    w.push(c);
                }
            }
        }
    }
    out
}

/// The Supergateway server only joins two transports that Custom MCP knows both. Replaces it, with
/// the address or the command of its arguments.
fn without_supergateway(name: &mut Value, config: &mut Map<String, Value>) {
    if name != "supergatewayMCP" {
        return;
    }
    *name = "customMCP".into();
    let args = words(
        config
            .get("arguments")
            .and_then(Value::as_str)
            .unwrap_or(""),
    );
    config.remove("arguments");
    let mut server = Map::new();
    let mut headers = Map::new();
    let mut rest = args.into_iter();
    while let Some(option) = rest.next() {
        let (option, value) = match option.split_once('=') {
            Some((o, v)) if o.starts_with("--") => (o.to_string(), Some(v.to_string())),
            _ => (option, None),
        };
        if !matches!(
            option.as_str(),
            "--sse" | "--streamableHttp" | "--stdio" | "--header" | "--oauth2Bearer"
        ) {
            continue;
        }
        let Some(value) = value.or_else(|| rest.next()) else {
            break;
        };
        match option.as_str() {
            "--stdio" => {
                let mut command = words(&value).into_iter();
                server.insert("command".into(), command.next().unwrap_or_default().into());
                server.insert("args".into(), command.collect::<Vec<_>>().into());
            }
            "--header" => {
                if let Some((k, v)) = value.split_once(':') {
                    headers.insert(k.trim().into(), v.trim().into());
                }
            }
            "--oauth2Bearer" => {
                headers.insert("Authorization".into(), format!("Bearer {value}").into());
            }
            _ => {
                server.insert("url".into(), value.into());
            }
        }
    }
    if server.contains_key("url") && !headers.is_empty() {
        server.insert("headers".into(), Value::Object(headers));
    }
    if !server.is_empty() {
        let text = serde_json::to_string_pretty(&server).unwrap_or_default();
        config.insert("mcpServerConfig".into(), text.into());
    }
}

/// Two tools of the original program that are chosen another way here: each custom tool has its own
/// name, and one tool calls the agentflows. True when the tool has changed.
pub fn own_tool(name: &mut Value, config: &mut Map<String, Value>) -> bool {
    let id = |config: &Map<String, Value>, k: &str| {
        let id = config.get(k).and_then(Value::as_str).unwrap_or("");
        Some(id.to_string()).filter(|i| !i.is_empty())
    };
    match name.as_str() {
        Some("customTool") => {
            let Some(id) = id(config, "selectedTool") else {
                return false;
            };
            *name = Value::from(format!("customTool:{id}"));
            // The tool itself is in the database; the original program copies it here.
            config.retain(|k, _| k != "selectedTool" && !k.starts_with("customTool"));
        }
        Some("agentAsTool") => {
            let id = id(config, "selectedAgentflow").unwrap_or_default();
            *name = Value::from("ChatflowTool");
            config.remove("selectedAgentflow");
            config.insert("selectedChatflow".into(), Value::from(id));
        }
        _ => return false,
    }
    true
}

/// Applies [`own_tool`] to a choice of a node: the name is also in its configuration.
fn rename_tool(choice: &mut Map<String, Value>, key: &str) -> Option<String> {
    let mut name = choice.get(key)?.clone();
    let before = name.as_str()?.to_string();
    let field = format!("{key}Config");
    let config = choice.get(&field).and_then(Value::as_object);
    let mut config = config.cloned().unwrap_or_default();
    if !own_tool(&mut name, &mut config) {
        return None;
    }
    if config.contains_key(key) {
        config.insert(key.into(), name.clone());
    }
    choice.insert(key.into(), name);
    choice.insert(field, Value::Object(config));
    Some(before)
}

/// Adapts the tools of a flow of the original program. It lists the MCP servers of an agent among
/// its tools; here they have their own list. Moves them with their configuration, replaces the
/// Supergateway servers and the tools of [`own_tool`], and returns the names of what changed
/// (`node: tool`).
pub fn adapt_tools(flow: &mut FlowData) -> Vec<String> {
    let mut moved = vec![];
    for n in flow.nodes.iter_mut() {
        let inputs = &mut n.data.inputs;
        if let Some(t) = rename_tool(inputs, "toolAgentflowSelectedTool") {
            moved.push(format!("{}: {t}", n.data.label));
        }
        if inputs.get("toolAgentflowSelectedTool") == Some(&Value::from("supergatewayMCP")) {
            let mut name = Value::from("supergatewayMCP");
            let key = "toolAgentflowSelectedToolConfig";
            let mut config = inputs
                .get(key)
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            without_supergateway(&mut name, &mut config);
            if config.contains_key("toolAgentflowSelectedTool") {
                config.insert("toolAgentflowSelectedTool".into(), name.clone());
            }
            inputs.insert("toolAgentflowSelectedTool".into(), name);
            inputs.insert(key.into(), Value::Object(config));
            moved.push(format!("{}: supergatewayMCP", n.data.label));
        }
    }
    for n in flow
        .nodes
        .iter_mut()
        .filter(|n| n.data.name == "agentAgentflow")
    {
        let is_server = |t: &Value| {
            t["agentSelectedTool"]
                .as_str()
                .is_some_and(|t| t.ends_with("MCP") || t == "customMcpServerTool")
        };
        // A list may be stored as its JSON text.
        let read = |v: Option<&Value>| match v {
            Some(Value::String(s)) => serde_json::from_str(s).unwrap_or_default(),
            Some(Value::Array(a)) => a.clone(),
            _ => Vec::<Value>::new(),
        };
        let inputs = &mut n.data.inputs;
        let mut all = read(inputs.get("agentTools"));
        let before = moved.len();
        for t in all.iter_mut().filter_map(Value::as_object_mut) {
            if let Some(t) = rename_tool(t, "agentSelectedTool") {
                moved.push(format!("{}: {t}", n.data.label));
            }
        }
        let (servers, tools): (Vec<Value>, Vec<Value>) = all.into_iter().partition(is_server);
        if servers.is_empty() {
            if moved.len() > before {
                inputs.insert("agentTools".into(), Value::Array(tools));
            }
            continue;
        }
        let mut list = read(inputs.get("agentMcpServers"));
        for t in servers {
            let mut name = t["agentSelectedTool"].clone();
            let original = name.clone();
            let mut config = t["agentSelectedToolConfig"]
                .as_object()
                .cloned()
                .unwrap_or_default();
            config.remove("agentSelectedTool");
            without_supergateway(&mut name, &mut config);
            config.insert("agentSelectedMcpServer".into(), name.clone());
            moved.push(format!(
                "{}: {}",
                n.data.label,
                original.as_str().unwrap_or_default()
            ));
            list.push(serde_json::json!({
                "agentSelectedMcpServer": name,
                "agentSelectedMcpServerConfig": config,
                "agentSelectedMcpRequiresHumanInput": t["agentSelectedToolRequiresHumanInput"].as_bool().unwrap_or(false),
            }));
        }
        inputs.insert("agentTools".into(), Value::Array(tools));
        inputs.insert("agentMcpServers".into(), Value::Array(list));
    }
    moved
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flow() -> FlowData {
        let mk = |id: &str, name: &str| FlowNode {
            id: id.into(),
            node_type: Some("agentFlow".into()),
            data: NodeData {
                id: id.into(),
                name: name.into(),
                label: name.into(),
                ..Default::default()
            },
            ..Default::default()
        };
        let mut f = FlowData {
            nodes: vec![
                mk("s", START_NODE),
                mk("a", "llmAgentflow"),
                mk("b", "agentAgentflow"),
                mk("h", HUMAN_INPUT_NODE),
            ],
            ..Default::default()
        };
        f.edges
            .push(new_edge(&f, "s", "s-output-startAgentflow", "a", "a").unwrap());
        f.edges
            .push(new_edge(&f, "a", "a-output-llmAgentflow", "b", "b").unwrap());
        f
    }

    #[test]
    fn cycles_are_refused() {
        let f = flow();
        assert!(!is_valid_connection(&f, "b", "a"));
        assert!(!is_valid_connection(&f, "a", "a"));
        assert!(!is_valid_connection(&f, "a", "s"));
        assert!(is_valid_connection(&f, "s", "b"));
    }

    #[test]
    fn drop_rules() {
        let f = flow();
        assert_eq!(can_drop(&f, START_NODE, None), Err(DropError::OnlyOneStart));
        assert_eq!(
            can_drop(&f, ITERATION_NODE, Some("it")),
            Err(DropError::NestedIteration)
        );
        assert_eq!(
            can_drop(&f, HUMAN_INPUT_NODE, Some("it")),
            Err(DropError::HumanInputInIteration)
        );
        assert!(can_drop(&f, "llmAgentflow", Some("it")).is_ok());
    }

    #[test]
    fn labels() {
        let f = flow();
        let h = f.node("h").unwrap();
        assert_eq!(edge_label(h, "h-output-0").as_deref(), Some("proceed"));
        let mut c = h.clone();
        c.data.name = CONDITION_NODE.into();
        assert_eq!(edge_label(&c, "c-output-1").as_deref(), Some("1"));
        let e = new_edge(&f, "h", "h-output-1", "b", "b").unwrap();
        assert_eq!(e.data.unwrap()["edgeLabel"], "reject");
    }

    #[test]
    fn condition_outputs_have_else() {
        let mut d = NodeData {
            id: "c".into(),
            name: CONDITION_NODE.into(),
            ..Default::default()
        };
        d.inputs.insert("conditions".into(), json!([{}, {}]));
        let o = output_anchors(&d);
        assert_eq!(o.len(), 3);
        assert_eq!(o[2]["description"], "Else");
    }

    #[test]
    fn original_tools_get_their_name() {
        let mut f = FlowData::default();
        let mut n = FlowNode::default();
        (n.data.name, n.data.label) = ("agentAgentflow".into(), "Helper".into());
        let custom = json!({"selectedTool": "t1", "customToolName": "x", "returnDirect": true, "agentSelectedTool": "customTool"});
        let flow =
            json!({"selectedAgentflow": "f1", "name": "ask", "agentSelectedTool": "agentAsTool"});
        n.data.inputs.insert("agentTools".into(), json!([
            {"agentSelectedTool": "customTool", "agentSelectedToolConfig": custom, "agentSelectedToolRequiresHumanInput": true},
            {"agentSelectedTool": "agentAsTool", "agentSelectedToolConfig": flow},
            {"agentSelectedTool": "customTool", "agentSelectedToolConfig": {}},
        ]));
        f.nodes.push(n);
        let mut n = FlowNode::default();
        (n.data.name, n.data.label) = ("toolAgentflow".into(), "Tool".into());
        let config = json!({"selectedTool": "t2", "toolAgentflowSelectedTool": "customTool"});
        n.data.inputs = json!({"toolAgentflowSelectedTool": "customTool", "toolAgentflowSelectedToolConfig": config})
            .as_object()
            .cloned()
            .unwrap();
        f.nodes.push(n);
        assert_eq!(
            adapt_tools(&mut f),
            [
                "Tool: customTool",
                "Helper: customTool",
                "Helper: agentAsTool"
            ]
        );
        assert_eq!(
            f.nodes[0].data.inputs["agentTools"],
            json!([
                {"agentSelectedTool": "customTool:t1", "agentSelectedToolConfig": {"returnDirect": true, "agentSelectedTool": "customTool:t1"}, "agentSelectedToolRequiresHumanInput": true},
                {"agentSelectedTool": "ChatflowTool", "agentSelectedToolConfig": {"selectedChatflow": "f1", "name": "ask", "agentSelectedTool": "ChatflowTool"}},
                {"agentSelectedTool": "customTool", "agentSelectedToolConfig": {}},
            ])
        );
        let i = &f.nodes[1].data.inputs;
        assert_eq!(i["toolAgentflowSelectedTool"], "customTool:t2");
        assert_eq!(
            i["toolAgentflowSelectedToolConfig"],
            json!({"toolAgentflowSelectedTool": "customTool:t2"})
        );
        // Done once.
        assert!(adapt_tools(&mut f).is_empty());
    }

    #[test]
    fn mcp_servers_leave_the_tools() {
        let mut f = FlowData::default();
        let mut n = FlowNode::default();
        (n.data.name, n.data.label) = ("agentAgentflow".into(), "Helper".into());
        n.data.inputs.insert("agentTools".into(), json!([
            {"agentSelectedTool": "calculator"},
            {"agentSelectedTool": "slackMCP", "agentSelectedToolRequiresHumanInput": true,
             "agentSelectedToolConfig": {"agentSelectedTool": "slackMCP", "mcpActions": "[\"slack_post_message\"]", "FLOWISE_CREDENTIAL_ID": "c1"}}
        ]));
        f.nodes.push(n);
        assert_eq!(adapt_tools(&mut f), ["Helper: slackMCP"]);
        let i = &f.nodes[0].data.inputs;
        assert_eq!(
            i["agentTools"],
            json!([{"agentSelectedTool": "calculator"}])
        );
        assert_eq!(
            i["agentMcpServers"],
            json!([{"agentSelectedMcpServer": "slackMCP", "agentSelectedMcpRequiresHumanInput": true,
                "agentSelectedMcpServerConfig": {"agentSelectedMcpServer": "slackMCP", "mcpActions": "[\"slack_post_message\"]", "FLOWISE_CREDENTIAL_ID": "c1"}}])
        );
        assert!(adapt_tools(&mut f).is_empty());
    }

    #[test]
    fn supergateway_becomes_a_custom_server() {
        let changed = |arguments: &str| {
            let mut f = FlowData::default();
            let mut n = FlowNode::default();
            (n.data.name, n.data.label) = ("agentAgentflow".into(), "A".into());
            n.data.inputs.insert(
                "agentTools".into(),
                json!([{"agentSelectedTool": "supergatewayMCP",
                "agentSelectedToolConfig": {"arguments": arguments, "mcpActions": "[\"echo\"]"}}]),
            );
            let mut t = FlowNode::default();
            (t.data.name, t.data.label) = ("toolAgentflow".into(), "T".into());
            t.data
                .inputs
                .insert("toolAgentflowSelectedTool".into(), json!("supergatewayMCP"));
            t.data.inputs.insert(
                "toolAgentflowSelectedToolConfig".into(),
                json!({"toolAgentflowSelectedTool": "supergatewayMCP", "arguments": arguments}),
            );
            f.nodes.extend([n, t]);
            assert_eq!(
                adapt_tools(&mut f),
                ["T: supergatewayMCP", "A: supergatewayMCP"]
            );
            assert!(adapt_tools(&mut f).is_empty());
            let row = f.nodes[0].data.inputs["agentMcpServers"][0].clone();
            assert_eq!(row["agentSelectedMcpServer"], "customMCP");
            let c = &row["agentSelectedMcpServerConfig"];
            assert_eq!(c["mcpActions"], "[\"echo\"]");
            assert_eq!(c["agentSelectedMcpServer"], "customMCP");
            let t = &f.nodes[1].data.inputs;
            assert_eq!(t["toolAgentflowSelectedTool"], "customMCP");
            let other = &t["toolAgentflowSelectedToolConfig"];
            assert_eq!(other["toolAgentflowSelectedTool"], "customMCP");
            assert_eq!(other["mcpServerConfig"], c["mcpServerConfig"]);
            c["mcpServerConfig"]
                .as_str()
                .map_or(Value::Null, |t| serde_json::from_str(t).unwrap())
        };
        assert_eq!(
            changed("--sse \"https://mcp.example.com/sse\""),
            json!({"url": "https://mcp.example.com/sse"})
        );
        assert_eq!(
            changed(
                "--streamableHttp=https://e.com/mcp --logLevel none --header 'X-Key: a b' --oauth2Bearer tok"
            ),
            json!({"url": "https://e.com/mcp", "headers": {"X-Key": "a b", "Authorization": "Bearer tok"}})
        );
        assert_eq!(
            changed("--stdio \"npx -y some-server 'C:/My files'\" --port 8000"),
            json!({"command": "npx", "args": ["-y", "some-server", "C:/My files"]})
        );
        assert_eq!(changed(""), Value::Null);
    }

    #[test]
    fn remove_iteration_children() {
        let mut f = flow();
        f.nodes[2].parent_node = Some("a".into());
        remove_node(&mut f, "a");
        assert!(f.node("b").is_none());
        assert!(f.edges.is_empty());
    }
}
