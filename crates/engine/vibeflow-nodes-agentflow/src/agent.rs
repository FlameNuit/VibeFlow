//! Agent node: tool-calling loop with knowledge (document stores), skills, memory, structured
//! output and human approval of tool calls.

use crate::basic::store_id;
use crate::llm::{build_messages, return_role};
use crate::model::{
    call_model, load_model, model_output, parse_structured, structured_schema, to_history,
    trace_messages,
};
use crate::{
    apply_update_state, as_array, as_object, keep_artifacts, keep_files, show_artifacts,
    stream_text, text,
};
use async_trait::async_trait;
use serde_json::{Map, Value, json};
use std::sync::Arc;
use vibeflow_llm::responses::BUILT_IN;
use vibeflow_llm::{ChatMessage, ChatRequest, ChatResponse, Role, ToolCall, ToolSpec, cfg_bool};
use vibeflow_node_api::events::StreamEvent;
use vibeflow_node_api::runtime::{
    AgentflowNode, NodeResult, NodeRunContext, Tool, ToolCallContext, ToolSelection,
};
use vibeflow_node_api::{Document, NodeError};

/// Turns of tool calls of one agent. A request broken down into tasks takes many of them.
const MAX_TOOL_TURNS: usize = 100;

fn max_tool_turns() -> usize {
    let asked = std::env::var("VIBEFLOW_AGENT_MAX_TURNS").ok();
    let asked = asked.and_then(|v| v.trim().parse().ok());
    asked.filter(|n| *n > 0).unwrap_or(MAX_TOOL_TURNS)
}

/// Tool name accepted by every provider: `[a-zA-Z0-9_-]{1,64}`.
pub fn sanitize_tool_name(s: &str) -> String {
    let mut out: String = s
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    out.truncate(64);
    if out.is_empty() { "tool".into() } else { out }
}

enum AgentTool {
    External {
        tool: Arc<dyn Tool>,
        requires_approval: bool,
    },
    Knowledge {
        store: String,
        return_docs: bool,
    },
    SkillLoad,
}

struct Registry {
    specs: Vec<ToolSpec>,
    tools: Vec<(String, AgentTool)>,
}

impl Registry {
    fn find(&self, name: &str) -> Option<&AgentTool> {
        self.tools.iter().find(|(n, _)| n == name).map(|(_, t)| t)
    }

    /// Two mailboxes both have `send_message`: the second one takes the name of its node, or the
    /// model would write with the wrong account.
    fn free_name(&self, source: &str, name: &str) -> String {
        let n = sanitize_tool_name(name);
        if self.find(&n).is_none() {
            return n;
        }
        let long = |suffix: &str| {
            let mut s = sanitize_tool_name(&format!("{source}_{name}"));
            s.truncate(64 - suffix.len());
            s + suffix
        };
        (1..)
            .map(|i| {
                long(&if i == 1 {
                    String::new()
                } else {
                    format!("_{i}")
                })
            })
            .find(|n| self.find(n).is_none())
            .unwrap_or(n)
    }
}

/// Names of the tools and of the servers selected on the node.
fn chosen_tools(ctx: &NodeRunContext) -> Vec<String> {
    [
        ("agentTools", "agentSelectedTool"),
        ("agentMcpServers", "agentSelectedMcpServer"),
    ]
    .iter()
    .flat_map(|(list, key)| {
        let list = as_array(ctx.inputs.get(*list));
        list.into_iter()
            .filter_map(|t| Some(text(t.get(*key)?)))
            .collect::<Vec<_>>()
    })
    .filter(|n| !n.is_empty())
    .collect()
}

async fn build_registry(
    ctx: &NodeRunContext,
    skills: &[(String, String, String)],
) -> Result<Registry, NodeError> {
    let mut reg = Registry {
        specs: vec![],
        tools: vec![],
    };
    // An MCP server gives several tools, a tool only one.
    let sources = [
        (
            "agentTools",
            "agentSelectedTool",
            "agentSelectedToolRequiresHumanInput",
        ),
        (
            "agentMcpServers",
            "agentSelectedMcpServer",
            "agentSelectedMcpRequiresHumanInput",
        ),
    ];
    for (list, key, approval) in sources {
        for t in as_array(ctx.inputs.get(list)) {
            let name = t.get(key).map(text).unwrap_or_default();
            if name.is_empty() {
                continue;
            }
            let config = as_object(t.get(&format!("{key}Config")));
            let requires_approval = t
                .get(approval)
                .is_some_and(|v| v == &Value::Bool(true) || text(v) == "true");
            let source = name.clone();
            for tool in ctx.services.tools(&ToolSelection { name, config }).await? {
                let n = reg.free_name(&source, &tool.name());
                reg.specs.push(ToolSpec {
                    name: n.clone(),
                    description: tool.description(),
                    parameters: tool.schema(),
                });
                reg.tools.push((
                    n,
                    AgentTool::External {
                        tool,
                        requires_approval,
                    },
                ));
            }
        }
    }
    for k in as_array(ctx.inputs.get("agentKnowledgeDocumentStores")) {
        let raw = k.get("documentStore").map(text).unwrap_or_default();
        let id = store_id(&json!(raw));
        if id.is_empty() {
            continue;
        }
        let label = raw
            .split_once(':')
            .map(|(_, n)| n.to_string())
            .unwrap_or_else(|| id.clone());
        let n = reg.free_name("store", &format!("search_{label}"));
        let desc = k
            .get("docStoreDescription")
            .map(text)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| {
                format!("Search the knowledge base '{label}' for information relevant to the query")
            });
        reg.specs.push(ToolSpec { name: n.clone(), description: desc, parameters: json!({"type": "object", "properties": {"query": {"type": "string", "description": "Search query"}}, "required": ["query"]}) });
        reg.tools.push((
            n,
            AgentTool::Knowledge {
                store: id,
                return_docs: k
                    .get("returnSourceDocuments")
                    .is_some_and(|v| v == &Value::Bool(true)),
            },
        ));
    }
    if !skills.is_empty() {
        reg.specs.push(ToolSpec {
            name: "skill_load".into(),
            description: "Load the full instructions (SKILL.md) of one of the available skills before using it".into(),
            parameters: json!({"type": "object", "properties": {"name": {"type": "string", "description": "Skill name", "enum": skills.iter().map(|s| s.0.clone()).collect::<Vec<_>>()}}, "required": ["name"]}),
        });
        reg.tools.push(("skill_load".into(), AgentTool::SkillLoad));
    }
    Ok(reg)
}

struct Turn {
    used_tools: Vec<Value>,
    source_documents: Vec<Document>,
    artifacts: Vec<Value>,
    file_annotations: Vec<Value>,
}

impl Turn {
    /// What the tools of the provider did during a call to the model.
    async fn add_built_in(&mut self, ctx: &NodeRunContext, r: &mut ChatResponse) {
        for u in r.built_in_uses.drain(..) {
            self.used_tools
                .push(json!({"tool": u.tool, "toolInput": u.input, "toolOutput": u.output}));
        }
        let (pictures, notes) = keep_files(ctx, std::mem::take(&mut r.files)).await;
        self.artifacts.extend(pictures);
        self.file_annotations.extend(notes);
    }
}

/// Tools of OpenAI chosen in the node. The setting may remain after a change of model.
fn built_in_tools(ctx: &NodeRunContext) -> Vec<String> {
    if ctx.input_str("agentModel") != "chatOpenAI" {
        return vec![];
    }
    let chosen = as_array(ctx.inputs.get("agentToolsBuiltInOpenAI"));
    let chosen: Vec<String> = chosen.iter().map(text).collect();
    (BUILT_IN.iter())
        .filter(|t| chosen.iter().any(|c| c == *t))
        .map(|t| t.to_string())
        .collect()
}

/// Result of a call, and whether it is the answer of the agent (« Return Direct »).
async fn run_tool(
    ctx: &NodeRunContext,
    tc: &ToolCallContext,
    reg: &Registry,
    skills: &[(String, String, String)],
    call: &ToolCall,
    turn: &mut Turn,
) -> (String, bool) {
    let result = match reg.find(&call.name) {
        None => Err(NodeError::Message(format!("Tool {} not found", call.name))),
        Some(AgentTool::External { tool, .. }) => tool.call(call.arguments.clone(), tc).await,
        Some(AgentTool::Knowledge { store, return_docs }) => {
            let q = call.arguments.get("query").map(text).unwrap_or_default();
            match ctx.services.retrieve(store, &q, 4).await {
                Ok(docs) => {
                    let s = docs
                        .iter()
                        .map(|d| d.page_content.clone())
                        .collect::<Vec<_>>()
                        .join("\n\n");
                    if *return_docs {
                        turn.source_documents.extend(docs);
                    }
                    Ok(s)
                }
                Err(e) => Err(e),
            }
        }
        Some(AgentTool::SkillLoad) => {
            let n = call.arguments.get("name").map(text).unwrap_or_default();
            skills
                .iter()
                .find(|s| s.0 == n)
                .map(|s| s.2.clone())
                .ok_or_else(|| NodeError::Message(format!("Skill {n} not found")))
        }
    };
    let direct = result.is_ok()
        && matches!(reg.find(&call.name), Some(AgentTool::External { tool, .. }) if tool.return_direct());
    let out = match result {
        Ok(s) => s,
        Err(NodeError::Aborted) => "Aborted".into(),
        Err(e) => format!("Error: {e}"),
    };
    turn.artifacts.extend(keep_artifacts(ctx, tc).await);
    turn.used_tools
        .push(json!({"tool": call.name, "toolInput": call.arguments, "toolOutput": out}));
    (out, direct)
}

/// Files that the answer quotes, to download.
fn show_files(ctx: &NodeRunContext, output: &mut Value, notes: Vec<Value>) {
    if notes.is_empty() {
        return;
    }
    let notes = Value::Array(notes);
    if ctx.is_last_node && ctx.streaming {
        ctx.emit(StreamEvent::file_annotations(notes.clone()));
    }
    output["fileAnnotations"] = notes;
}

pub struct AgentNode;

#[async_trait]
impl AgentflowNode for AgentNode {
    fn name(&self) -> &'static str {
        "agentAgentflow"
    }

    async fn run(&self, ctx: &mut NodeRunContext) -> Result<NodeResult, NodeError> {
        let started = std::time::Instant::now();
        let (model, config) = load_model(ctx, "agentModel").await?;
        let skill_names: Vec<String> = as_array(ctx.inputs.get("agentSkills"))
            .iter()
            .map(|s| s.get("skill").map(text).unwrap_or_else(|| text(s)))
            .filter(|s| !s.is_empty())
            .collect();
        let skills = if skill_names.is_empty() {
            vec![]
        } else {
            ctx.services.skills(&skill_names).await?
        };
        let mut reg = build_registry(ctx, &skills).await?;
        let stream = ctx.is_last_node && ctx.streaming && cfg_bool(&config, "streaming", true);
        let schema = structured_schema(&as_array(ctx.inputs.get("agentStructuredOutput")));
        let tc = ctx.tool_ctx();
        let companions = ctx.services.companions(&tc, &chosen_tools(ctx)).await?;
        for tool in companions.tools {
            // A tool of the node with the same name comes first.
            let name = tool.name();
            if reg.find(&name).is_none() {
                reg.specs.push(ToolSpec {
                    name: name.clone(),
                    description: tool.description(),
                    parameters: tool.schema(),
                });
                let requires_approval = false;
                reg.tools.push((
                    name,
                    AgentTool::External {
                        tool,
                        requires_approval,
                    },
                ));
            }
        }
        let mut turn = Turn {
            used_tools: vec![],
            source_documents: vec![],
            artifacts: vec![],
            file_annotations: vec![],
        };
        let built_in = built_in_tools(ctx);

        // Fresh run or resume after a tool approval.
        let (mut messages, user, pending): (Vec<ChatMessage>, Option<ChatMessage>, Vec<ToolCall>) =
            match (&ctx.human_input, &ctx.resume_data) {
                (Some(_), Some(data))
                    if data
                        .get("output")
                        .and_then(|o| o.get("pendingToolCalls"))
                        .is_some() =>
                {
                    let out = &data["output"];
                    let msgs: Vec<ChatMessage> = serde_json::from_value(
                        out.get("agentMessages").cloned().unwrap_or(Value::Null),
                    )
                    .unwrap_or_default();
                    let calls: Vec<ToolCall> = serde_json::from_value(
                        out.get("pendingToolCalls").cloned().unwrap_or(Value::Null),
                    )
                    .unwrap_or_default();
                    if let Some(prev) = out.get("usedTools").and_then(Value::as_array) {
                        turn.used_tools.extend(prev.iter().cloned());
                    }
                    turn.artifacts = as_array(out.get("artifacts"));
                    turn.file_annotations = as_array(out.get("fileAnnotations"));
                    (msgs, None, calls)
                }
                _ => {
                    let (mut m, u) = build_messages(ctx, "agent", model.as_ref()).await?;
                    if !companions.instructions.is_empty() {
                        m.insert(0, ChatMessage::system(companions.instructions));
                    }
                    if !skills.is_empty() {
                        let list = skills
                            .iter()
                            .map(|(n, d, _)| format!("- {n}: {d}"))
                            .collect::<Vec<_>>()
                            .join("\n");
                        m.insert(0, ChatMessage::system(format!("You have access to the following skills. Call `skill_load` with the skill name to read its instructions before using it.\n{list}")));
                    }
                    (m, u, vec![])
                }
            };
        let input_messages = messages.clone();

        // Result of a single tool that ends the work of the agent.
        let mut direct = None;
        if !pending.is_empty() {
            let h = ctx
                .human_input
                .clone()
                .unwrap_or(vibeflow_node_api::HumanInput {
                    kind: "proceed".into(),
                    start_node_id: None,
                    feedback: None,
                });
            for call in &pending {
                let out = if h.kind == "proceed" {
                    let (out, end) = run_tool(ctx, &tc, &reg, &skills, call, &mut turn).await;
                    if end && pending.len() == 1 {
                        direct = Some(out.clone());
                    }
                    out
                } else {
                    let fb = h.feedback.clone().unwrap_or_default();
                    format!(
                        "The user rejected the call to tool {}.{}",
                        call.name,
                        if fb.is_empty() {
                            String::new()
                        } else {
                            format!(" Feedback: {fb}")
                        }
                    )
                };
                messages.push(ChatMessage::tool_result(&call.id, &call.name, out));
            }
        }

        let mut last = None;
        let max_turns = max_tool_turns();
        for _ in 0..max_turns {
            ctx.check_cancelled()?;
            if let Some(content) = direct.take() {
                if schema.is_none() {
                    stream_text(ctx, &content);
                }
                last = Some(ChatResponse {
                    content,
                    ..Default::default()
                });
                break;
            }
            let req = ChatRequest {
                messages: messages.clone(),
                tools: reg.specs.clone(),
                built_in: built_in.clone(),
                ..Default::default()
            };
            let mut r = call_model(ctx, model.as_ref(), req, stream && schema.is_none()).await?;
            turn.add_built_in(ctx, &mut r).await;
            if r.tool_calls.is_empty() {
                last = Some(r);
                break;
            }
            let mut assistant_msg = ChatMessage::assistant(r.content.clone());
            assistant_msg.tool_calls = r.tool_calls.clone();
            assistant_msg.provider_items = r.provider_items.clone();
            messages.push(assistant_msg);
            ctx.emit(StreamEvent::called_tools(json!(
                r.tool_calls
                    .iter()
                    .map(|c| json!({"tool": c.name, "toolInput": c.arguments, "toolOutput": ""}))
                    .collect::<Vec<_>>()
            )));

            let needs_approval: Vec<ToolCall> = r
                .tool_calls
                .iter()
                .filter(|c| {
                    matches!(
                        reg.find(&c.name),
                        Some(AgentTool::External {
                            requires_approval: true,
                            ..
                        })
                    )
                })
                .cloned()
                .collect();
            if !needs_approval.is_empty() {
                let names = needs_approval
                    .iter()
                    .map(|c| c.name.clone())
                    .collect::<Vec<_>>()
                    .join(", ");
                let content =
                    format!("The agent wants to call the tool(s) {names}. Do you want to proceed?");
                stream_text(ctx, &content);
                let mut output = json!({
                    "content": content,
                    "isWaitingForHumanInput": true,
                    "pendingToolCalls": r.tool_calls,
                    "agentMessages": messages,
                    "usedTools": turn.used_tools,
                });
                show_artifacts(ctx, &mut output, turn.artifacts);
                show_files(ctx, &mut output, turn.file_annotations);
                let input = json!({"messages": trace_messages(&input_messages)});
                return Ok(NodeResult {
                    input,
                    output,
                    state: ctx.state.clone(),
                    chat_history: vec![],
                });
            }
            for call in &r.tool_calls {
                let (out, end) = run_tool(ctx, &tc, &reg, &skills, call, &mut turn).await;
                if end && r.tool_calls.len() == 1 {
                    direct = Some(out.clone());
                }
                messages.push(ChatMessage::tool_result(&call.id, &call.name, out));
            }
        }
        let mut r = match last {
            Some(r) => r,
            None => {
                return Err(NodeError::Message(format!(
                    "Agent stopped after {max_turns} tool calling iterations"
                )));
            }
        };
        if let Some(schema) = &schema {
            let mut m = messages.clone();
            m.push(ChatMessage::assistant(r.content.clone()));
            m.push(ChatMessage::user(
                "Return the final answer as JSON following the requested schema.",
            ));
            r = call_model(
                ctx,
                model.as_ref(),
                ChatRequest {
                    messages: m,
                    response_schema: Some(schema.clone()),
                    ..Default::default()
                },
                false,
            )
            .await?;
        }
        let mut output = model_output(&r, started);
        if schema.is_some() {
            let fields = parse_structured(&r.content).ok_or_else(|| {
                NodeError::Message(format!(
                    "The model did not return valid JSON: {}",
                    r.content
                ))
            })?;
            output["content"] = json!(serde_json::to_string(&fields).unwrap_or_default());
            for (k, v) in fields {
                output[k.as_str()] = v;
            }
            stream_text(ctx, &text(&output["content"]));
        }
        if !turn.used_tools.is_empty() {
            output["usedTools"] = Value::Array(turn.used_tools.clone());
            if ctx.is_last_node && ctx.streaming {
                ctx.emit(StreamEvent::used_tools(Value::Array(
                    turn.used_tools.clone(),
                )));
            }
        }
        if !turn.source_documents.is_empty() {
            let docs = serde_json::to_value(&turn.source_documents).unwrap_or(Value::Null);
            output["sourceDocuments"] = docs.clone();
            if ctx.is_last_node && ctx.streaming {
                ctx.emit(StreamEvent::source_documents(docs));
            }
        }
        show_artifacts(ctx, &mut output, turn.artifacts);
        show_files(ctx, &mut output, turn.file_annotations);
        let mut state = ctx.state.clone();
        apply_update_state(
            &mut state,
            &as_array(ctx.inputs.get("agentUpdateState")),
            &output,
        );
        let mut history = Vec::new();
        if let Some(u) = &user {
            history.push(to_history(u));
        }
        history.push(vibeflow_node_api::HistoryMessage {
            role: return_role(ctx, "agent").into(),
            content: text(&output["content"]),
            extra: Map::new(),
        });
        let input = json!({"messages": trace_messages(input_messages.iter().filter(|m| m.role != Role::Tool))});
        Ok(NodeResult {
            input,
            output,
            state,
            chat_history: history,
        })
    }
}
