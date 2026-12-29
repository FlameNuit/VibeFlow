//! « Generate »: an agentflow from its description (`FONCTIONNALITES/03` §7.3, `30` §7.6).
//!
//! The model answers with a compact graph (node types, inputs, edges); the complete nodes are
//! built here from the catalogue, so that the result never holds an invented parameter.

use crate::auth::User;
use crate::error::{ApiError, ApiResult};
use crate::services::chat_model;
use crate::state::{AppState, Inner, MarketplaceAssets, SkillAssets};
use axum::Json;
use axum::extract::State;
use serde_json::{Map, Value, json};
use std::collections::{HashMap, HashSet};
use vibeflow_db::{Query, schema};
use vibeflow_flow_model::agentflow::{
    ITERATION_NODE, STICKY_NOTE_NODE, can_drop, init_node, is_decision_node, is_valid_connection,
    new_edge, output_anchors,
};
use vibeflow_flow_model::validation::validate_flow;
use vibeflow_flow_model::{FlowData, NodeData, Position, display};
use vibeflow_llm::{ChatMessage, ChatModel, ChatRequest, extract_json};
use vibeflow_node_api::events::rewrite_provider_error;
use vibeflow_node_api::runtime::CancellationToken;

const SKILL: &str = "Vibeflow_Workflows_Creator";
const CORRECTIONS: usize = 2;

/// Inputs that point to objects of the workspace: the model cannot know them.
const LOCAL_INPUTS: &[&str] = &[
    "agentTools",
    "agentMcpServers",
    "agentSkills",
    "agentKnowledgeDocumentStores",
    "agentKnowledgeVSEmbeddings",
    "executeFlowSelectedFlow",
];

/// Tools whose settings only the user can choose.
const TO_CHOOSE: &[&str] = &[
    "ChatflowTool",
    crate::browser::WEB_BROWSER,
    vibeflow_tools_native::COMPOSIO,
];

/// Tools that change something: the agent asks before it uses them.
const CONFIRMED_TOOLS: &[&str] = &[
    "bashTool",
    "writeTool",
    "editTool",
    "deleteTool",
    "gitTool",
    "requestsPost",
    "requestsPut",
    "requestsDelete",
    "gmail",
    "microsoftOutlook",
    "microsoftTeams",
    "googleCalendarTool",
    "googleDriveTool",
    "googleDocsTool",
    "googleSheetsTool",
    "jiraTool",
    "stripeAgentTool",
];

const FORMAT: &str = r#"
# Answer format

Answer with one JSON object and nothing else:
{"nodes": [{"id": "startAgentflow_0", "name": "startAgentflow", "label": "Start", "inputs": {"startInputType": "chatInput"}}, {"id": "agentAgentflow_0", "name": "agentAgentflow", "label": "Researcher", "inputs": {"agentMessages": [{"role": "system", "content": "..."}]}}],
 "edges": [{"source": "startAgentflow_0", "target": "agentAgentflow_0"}]}

- `inputs` holds only the values that differ from the defaults, with the parameter names of the node list.
- For an edge that leaves a Condition, Condition Agent or Human Input node add "output": the number of the branch (0, 1...).
- For a node inside an iteration add "parentNode": the id of the iteration.
- Do not choose models, credentials, tools nor document stores: VibeFlow fills them in.
- Write complete and precise system prompts for the agents and LLM nodes, in the language of the request.
"#;

fn asset<T: rust_embed::RustEmbed>(path: &str) -> String {
    T::get(path)
        .map(|f| String::from_utf8_lossy(&f.data).to_string())
        .unwrap_or_default()
}

/// Shape of the agentflow templates: node types and connections.
fn templates() -> String {
    let mut files: Vec<_> = MarketplaceAssets::iter()
        .filter(|f| f.starts_with("agentflowsv2/") && f.ends_with(".json"))
        .collect();
    files.sort();
    let mut out = String::new();
    for f in files {
        let Ok(flow) = FlowData::parse(&asset::<MarketplaceAssets>(&f)) else {
            continue;
        };
        let nodes: Vec<String> = flow
            .executable_nodes()
            .map(|n| format!("{} ({})", n.id, n.data.label))
            .collect();
        let edges: Vec<String> = flow
            .edges
            .iter()
            .map(|e| format!("{} -> {}", e.source, e.target))
            .collect();
        let name = f
            .trim_start_matches("agentflowsv2/")
            .trim_end_matches(".json");
        out.push_str(&format!(
            "- {name}: {}. Edges: {}\n",
            nodes.join(", "),
            edges.join("; ")
        ));
    }
    out
}

fn node_list(s: &Inner) -> String {
    s.nodes
        .iter()
        .filter(|n| n.category == "Agent Flows" && n.supported && n.name != STICKY_NOTE_NODE)
        .map(|n| {
            let inputs: Vec<&str> = n.inputs.iter().map(|i| i.name.as_str()).collect();
            format!(
                "- {} (`{}`): {} Inputs: {}\n",
                n.label,
                n.name,
                n.description,
                inputs.join(", ")
            )
        })
        .collect()
}

async fn system_prompt(s: &AppState, ws: &str) -> Result<String, ApiError> {
    let skill =
        s.db.count(
            &schema::SKILL,
            &Query::new()
                .eq("name", SKILL)
                .eq("workspace_id", ws)
                .eq("enabled", true),
        )
        .await?
            > 0;
    let mut p = String::from(
        "You design VibeFlow agentflows. Turn the request of the user into a complete workflow that runs.\n\n",
    );
    if skill {
        p.push_str(&asset::<SkillAssets>(&format!("{SKILL}/SKILL.md")));
        p.push_str("\n\n");
        p.push_str(&asset::<SkillAssets>(&format!(
            "{SKILL}/references/nodes.md"
        )));
    } else {
        p.push_str("# Nodes\n\n");
        p.push_str(&node_list(s));
    }
    p.push_str("\n\n# Examples of structures\n\n");
    p.push_str(&templates());
    p.push_str(FORMAT);
    Ok(p)
}

fn answer_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "nodes": {"type": "array", "items": {"type": "object", "properties": {
                "id": {"type": "string"}, "name": {"type": "string"}, "label": {"type": "string"},
                "parentNode": {"type": "string"}, "inputs": {"type": "object"}
            }, "required": ["id", "name", "label", "inputs"]}},
            "edges": {"type": "array", "items": {"type": "object", "properties": {
                "source": {"type": "string"}, "target": {"type": "string"}, "output": {"type": "integer"}
            }, "required": ["source", "target"]}}
        },
        "required": ["nodes", "edges"]
    })
}

/// Catalogue entry as an empty node.
fn descriptor(s: &Inner, name: &str) -> Option<NodeData> {
    let d = s.nodes.iter().find(|n| {
        n.name == name && n.category == "Agent Flows" && n.supported && n.name != STICKY_NOTE_NODE
    })?;
    let mut v = serde_json::to_value(d).ok()?;
    let o = v.as_object_mut()?;
    let params = o.remove("inputs").unwrap_or_else(|| json!([]));
    o.insert("inputParams".into(), params);
    o.insert("inputs".into(), json!({}));
    o.remove("icon");
    o.remove("supported");
    serde_json::from_value(v).ok()
}

fn str_of<'a>(v: &'a Value, keys: &[&str]) -> &'a str {
    keys.iter()
        .find_map(|k| v.pointer(k).and_then(Value::as_str))
        .unwrap_or("")
}

/// The chat model chosen in the dialog.
struct Chosen {
    name: String,
    config: Map<String, Value>,
}

/// Complete graph of a compact answer, and what is wrong in its structure.
fn build(s: &Inner, raw: &Value, model: &Chosen) -> (FlowData, Vec<String>) {
    let mut flow = FlowData::default();
    let mut wrong = vec![];
    let list = |k: &str| raw[k].as_array().cloned().unwrap_or_default();
    let mut parents: HashMap<String, String> = HashMap::new();
    for n in list("nodes") {
        let id = str_of(&n, &["/id", "/data/id"]).to_string();
        let name = match str_of(&n, &["/name", "/data/name"]) {
            "" => id.rsplit_once('_').map(|(a, _)| a).unwrap_or(&id),
            x => x,
        };
        let Some(d) = descriptor(s, name) else {
            wrong.push(format!("Unknown node type \"{name}\" (node {id})"));
            continue;
        };
        if id.is_empty() || flow.node(&id).is_some() {
            wrong.push(format!("Node identifier \"{id}\" is empty or used twice"));
            continue;
        }
        let parent = str_of(&n, &["/parentNode"]);
        if let Err(e) = can_drop(&flow, name, (!parent.is_empty()).then_some(parent)) {
            wrong.push(format!("{id}: {}", e.message()));
            continue;
        }
        let mut node = init_node(&d, &id, Position::default());
        let label = str_of(&n, &["/label", "/data/label"]).trim();
        if !label.is_empty() {
            node.data.label = label.into();
        }
        let given = n
            .get("inputs")
            .or_else(|| n.pointer("/data/inputs"))
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        for p in &node.data.input_params {
            if p.load_method.as_deref() == Some("listModels") {
                node.data.inputs.insert(p.name.clone(), json!(model.name));
                let mut c = model.config.clone();
                c.insert(p.name.clone(), json!(model.name));
                node.data
                    .inputs
                    .insert(format!("{}Config", p.name), Value::Object(c));
            } else if let Some(v) = given.get(&p.name).filter(|_| {
                p.param_type != "credential"
                    && p.param_type != "password"
                    && !LOCAL_INPUTS.contains(&p.name.as_str())
            }) {
                node.data.inputs.insert(p.name.clone(), v.clone());
            }
        }
        let inputs = node.data.inputs.clone();
        display::apply_display(&mut node.data.input_params, &inputs, None);
        node.data.output_anchors = output_anchors(&node.data);
        if !parent.is_empty() {
            parents.insert(id.clone(), parent.into());
        }
        flow.nodes.push(node);
    }
    for (id, parent) in parents {
        if flow
            .node(&parent)
            .is_some_and(|p| p.data.name == ITERATION_NODE)
        {
            if let Some(n) = flow.node_mut(&id) {
                n.parent_node = Some(parent);
                n.extent = Some(json!("parent"));
            }
        } else {
            wrong.push(format!("{id}: parentNode {parent} is not an iteration"));
        }
    }
    if flow.start_node().is_none() {
        wrong.push("The flow has no startAgentflow node".into());
    }
    for e in list("edges") {
        let (source, target) = (str_of(&e, &["/source"]), str_of(&e, &["/target"]));
        let Some(from) = flow.node(source) else {
            wrong.push(format!(
                "Edge {source} -> {target}: the source does not exist"
            ));
            continue;
        };
        let handle = if is_decision_node(&from.data.name) {
            let branch = e
                .get("output")
                .and_then(|o| o.as_u64().or_else(|| o.as_str()?.parse().ok()))
                .or_else(|| {
                    str_of(&e, &["/sourceHandle"])
                        .rsplit('-')
                        .next()?
                        .parse()
                        .ok()
                });
            let count = from.data.output_anchors.len() as u64;
            match branch.filter(|b| *b < count) {
                Some(b) => format!("{source}-output-{b}"),
                None => {
                    wrong.push(format!(
                        "Edge {source} -> {target}: \"output\" must be a branch number from 0 to {}",
                        count.saturating_sub(1)
                    ));
                    continue;
                }
            }
        } else {
            format!("{source}-output-{}", from.data.name)
        };
        if !is_valid_connection(&flow, source, target) {
            wrong.push(format!(
                "Edge {source} -> {target} is refused: unknown target, Start node or cycle (use a loopAgentflow node to go back)"
            ));
            continue;
        }
        if let Some(edge) = new_edge(&flow, source, &handle, target, target)
            && !flow.edges.iter().any(|x| x.id == edge.id)
        {
            flow.edges.push(edge);
        }
    }
    arrange(&mut flow);
    (flow, wrong)
}

/// Places the nodes in columns, from the Start node to the right.
fn arrange(flow: &mut FlowData) {
    let mut depth: HashMap<String, usize> = flow.nodes.iter().map(|n| (n.id.clone(), 0)).collect();
    // The graph has no cycle: as many passes as nodes are enough.
    for _ in 0..flow.nodes.len() {
        for e in &flow.edges {
            let d = depth[&e.source] + 1;
            if depth[&e.target] < d {
                depth.insert(e.target.clone(), d);
            }
        }
    }
    let parents: HashSet<String> = flow
        .nodes
        .iter()
        .filter_map(|n| n.parent_node.clone())
        .collect();
    let first: HashMap<String, usize> = parents
        .iter()
        .map(|p| {
            let d = flow
                .nodes
                .iter()
                .filter(|n| n.parent_node.as_ref() == Some(p))
                .map(|n| depth[&n.id])
                .min();
            (p.clone(), d.unwrap_or(0))
        })
        .collect();
    let mut used: HashMap<(Option<String>, usize), usize> = HashMap::new();
    let mut size: HashMap<String, (f64, f64)> = HashMap::new();
    for n in &mut flow.nodes {
        let parent = n.parent_node.clone();
        let column = depth[&n.id] - parent.as_ref().map_or(0, |p| first[p]);
        let line = used.entry((parent.clone(), column)).or_insert(0);
        n.position = match &parent {
            Some(p) => {
                let at = Position {
                    x: 50.0 + column as f64 * 280.0,
                    y: 90.0 + *line as f64 * 130.0,
                };
                let s = size.entry(p.clone()).or_insert((300.0, 250.0));
                *s = (s.0.max(at.x + 270.0), s.1.max(at.y + 130.0));
                at
            }
            None => Position {
                x: 100.0 + column as f64 * 320.0,
                y: 100.0 + *line as f64 * 160.0,
            },
        };
        *line += 1;
    }
    for (id, (w, h)) in size {
        if let Some(n) = flow.node_mut(&id) {
            n.style = Some(json!({"width": w, "height": h}));
        }
    }
}

/// Second question to the model: the tools of each agent.
async fn choose_tools(
    s: &Inner,
    model: &dyn ChatModel,
    flow: &mut FlowData,
    request: &str,
    cancel: &CancellationToken,
) -> Result<(), String> {
    let agents: Vec<Value> = flow
        .nodes
        .iter()
        .filter(|n| n.data.name == "agentAgentflow")
        .map(|n| json!({"id": n.id, "label": n.data.label, "messages": n.data.inputs.get("agentMessages")}))
        .collect();
    if agents.is_empty() {
        return Ok(());
    }
    let tools: Vec<_> = s
        .nodes
        .iter()
        .filter(|n| n.category == "Tools" && n.supported)
        // A flow, two models or an app must first be chosen by the user.
        .filter(|n| !TO_CHOOSE.contains(&n.name.as_str()))
        .collect();
    let list: String = tools
        .iter()
        .map(|t| format!("- {}: {}\n", t.name, t.description))
        .collect();
    let properties: Map<String, Value> = agents
        .iter()
        .filter_map(|a| a["id"].as_str())
        .map(|id| {
            (
                id.to_string(),
                json!({"type": "array", "items": {"type": "string"}}),
            )
        })
        .collect();
    let req = ChatRequest {
        messages: vec![
            ChatMessage::system(format!(
                "Choose the tools that each agent of a workflow needs. Give an agent only the tools that its task requires, and none when it needs none.\n\nTools:\n{list}\nAnswer with one JSON object: the agent identifiers as keys, the list of tool names as values."
            )),
            ChatMessage::user(format!(
                "Request: {request}\n\nAgents: {}",
                Value::Array(agents)
            )),
        ],
        response_schema: Some(json!({"type": "object", "properties": properties})),
        ..Default::default()
    };
    let r = model
        .chat(req, &mut |_| {}, cancel)
        .await
        .map_err(|e| e.to_string())?;
    let chosen = extract_json(&r.content).ok_or("invalid answer")?;
    for n in flow
        .nodes
        .iter_mut()
        .filter(|n| n.data.name == "agentAgentflow")
    {
        let names: Vec<&str> = chosen[n.id.as_str()]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .filter(|x| tools.iter().any(|t| t.name == *x))
            .collect();
        if !names.is_empty() {
            let rows: Vec<Value> = names
                .iter()
                .map(|t| {
                    json!({
                        "agentSelectedTool": t,
                        "agentSelectedToolRequiresHumanInput": CONFIRMED_TOOLS.contains(t),
                        "agentSelectedToolConfig": {"agentSelectedTool": t},
                    })
                })
                .collect();
            n.data.inputs.insert("agentTools".into(), json!(rows));
        }
    }
    Ok(())
}

/// Problems that the model can correct, then those left to the user.
fn check(flow: &FlowData) -> (Vec<String>, Value) {
    let issues = validate_flow(
        flow,
        Some(&|inputs| crate::triggers::resolve_cron(inputs).err()),
    );
    let fixable = issues
        .iter()
        .flat_map(|v| v.issues.iter().map(move |i| (v, i)))
        .filter(|(_, i)| {
            let i = i.to_lowercase();
            !["credential", "document store", "select flow"]
                .iter()
                .any(|w| i.contains(w))
        })
        .map(|(v, i)| format!("{}: {i}", v.id))
        .collect();
    (fixable, json!(issues))
}

/// `POST /agentflowv2-generator/generate`
pub async fn generate(State(s): State<AppState>, user: User, Json(b): Json<Value>) -> ApiResult {
    user.need("agentflows:create,agentflows:update")?;
    let r = match s.sends_to() {
        Some(q) => {
            let data = json!({"ws": user.ws(), "body": b});
            crate::cluster::generate_elsewhere(q, data).await
        }
        None => run(&s, user.ws(), &b).await,
    };
    r.map(Json)
}

/// Asks the model for the graph, checks it and has it corrected.
pub async fn run(s: &AppState, ws: &str, b: &Value) -> ApiResult<Value> {
    let question = b["question"].as_str().unwrap_or("").trim();
    if question.is_empty() {
        return Err(ApiError::bad_request("question is required"));
    }
    let chosen = &b["selectedChatModel"];
    let name = chosen["name"].as_str().unwrap_or("").to_string();
    if name.is_empty() {
        return Err(ApiError::bad_request("selectedChatModel is required"));
    }
    let mut config = chosen["inputs"].as_object().cloned().unwrap_or_default();
    let credential = [
        chosen.get("credential"),
        config.get("credential"),
        config.get("FLOWISE_CREDENTIAL_ID"),
    ]
    .into_iter()
    .flatten()
    .find_map(|v| v.as_str().filter(|x| !x.is_empty()))
    .map(str::to_string);
    if let Some(id) = &credential {
        config.insert("credential".into(), json!(id));
    }
    let model = chat_model(s, ws, &json!({"name": name, "config": config}))
        .await
        .map_err(ApiError::bad_request)?;
    let chosen = Chosen { name, config };
    // Stops the model when the browser gives up.
    let cancel = CancellationToken::new();
    let _guard = cancel.clone().drop_guard();

    let mut messages = vec![
        ChatMessage::system(system_prompt(s, ws).await?),
        ChatMessage::user(question),
    ];
    let mut raw = Value::Null;
    for attempt in 0..=CORRECTIONS {
        let req = ChatRequest {
            messages: messages.clone(),
            response_schema: Some(answer_schema()),
            ..Default::default()
        };
        let r = model.chat(req, &mut |_| {}, &cancel).await.map_err(|e| {
            ApiError::internal(format!(
                "Error: generateAgentflowv2 - {}",
                rewrite_provider_error(&e.to_string())
            ))
        })?;
        let answer = extract_json(&r.content);
        raw = answer.clone().unwrap_or_else(|| json!(r.content));
        let (flow, wrong) = match &answer {
            Some(v) => build(s, v, &chosen),
            None => (
                FlowData::default(),
                vec!["The answer is not a JSON object".into()],
            ),
        };
        let (fixable, _) = check(&flow);
        let last = attempt == CORRECTIONS;
        // Unknown types or a missing Start node make the result unusable; a field still empty
        // after the corrections is shown to the user in the checklist of the editor.
        let unusable = flow.start_node().is_none() || flow.executable_nodes().count() < 2;
        if (wrong.is_empty() && fixable.is_empty()) || (last && !unusable) {
            let mut flow = flow;
            let mut notes = wrong;
            if let Err(e) = choose_tools(s, model.as_ref(), &mut flow, question, &cancel).await {
                tracing::warn!("tools of the generated agents not chosen: {e}");
                notes.push("The tools of the agents could not be chosen".into());
            }
            let (_, issues) = check(&flow);
            return Ok(
                json!({"nodes": flow.nodes, "edges": flow.edges, "issues": issues, "notes": notes}),
            );
        }
        let problems: Vec<String> = wrong.into_iter().chain(fixable).collect();
        tracing::debug!("generated agentflow refused: {problems:?}");
        messages.push(ChatMessage::assistant(r.content));
        messages.push(ChatMessage::user(format!(
            "This workflow is refused. Correct every problem and answer with the complete JSON object:\n- {}",
            problems.join("\n- ")
        )));
    }
    Ok(json!({"error": "Failed to validate response format", "rawResponse": raw}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use vibeflow_flow_model::agentflow::{
        CONDITION_AGENT_NODE, CONDITION_NODE, HUMAN_INPUT_NODE, START_NODE,
    };

    #[test]
    fn the_prompt_shows_every_template_without_values() {
        let t = templates();
        assert!(
            t.contains("Agents Handoff") && t.contains("startAgentflow_0"),
            "{t}"
        );
        assert!(t.len() < 20_000, "{}", t.len());
        assert!(asset::<SkillAssets>(&format!("{SKILL}/references/nodes.md")).len() > 1000);
        for n in [
            CONDITION_NODE,
            CONDITION_AGENT_NODE,
            HUMAN_INPUT_NODE,
            START_NODE,
        ] {
            assert!(asset::<SkillAssets>(&format!("{SKILL}/references/nodes.md")).contains(n));
        }
    }
}
