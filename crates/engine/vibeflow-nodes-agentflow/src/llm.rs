//! LLM and Condition Agent nodes.

use crate::model::{
    call_model, configured_messages, load_model, memory_messages, model_output, parse_structured,
    question_images, structured_schema, to_history, trace_messages,
};
use crate::{apply_update_state, as_array, text};
use async_trait::async_trait;
use serde_json::{Value, json};
use vibeflow_llm::{ChatMessage, ChatRequest, Role, cfg_bool};
use vibeflow_node_api::NodeError;
use vibeflow_node_api::runtime::{AgentflowNode, NodeResult, NodeRunContext};

/// Shared by LLM and Agent: messages = configured + memory + user message.
pub(crate) async fn build_messages(
    ctx: &NodeRunContext,
    prefix: &str,
    model: &dyn vibeflow_llm::ChatModel,
) -> Result<(Vec<ChatMessage>, Option<ChatMessage>), NodeError> {
    let mut messages = configured_messages(ctx, &format!("{prefix}Messages"));
    let mut memory = memory_messages(ctx, prefix, model).await?;
    // System messages configured on the node come first, then the memory, then the others.
    let (system, others): (Vec<ChatMessage>, Vec<ChatMessage>) =
        messages.drain(..).partition(|m| m.role == Role::System);
    let has_user = others.iter().any(|m| m.role == Role::User);
    let images = question_images(ctx, &format!("{prefix}Model"), &memory);
    let mut out = system;
    out.append(&mut memory);
    out.extend(others);
    let custom_user = ctx.input_str(&format!("{prefix}UserMessage"));
    let mut user = if !custom_user.trim().is_empty() {
        Some(ChatMessage::user(custom_user))
    } else if !has_user && (!ctx.final_input.trim().is_empty() || !images.is_empty()) {
        Some(ChatMessage::user(ctx.final_input.clone()))
    } else {
        None
    };
    if let Some(u) = &mut user {
        u.images = images;
        out.push(u.clone());
    } else if let Some(m) = out.iter_mut().rev().find(|m| m.role == Role::User) {
        // The question is one of the configured messages.
        m.images = images;
    }
    Ok((out, user))
}

pub(crate) fn return_role(ctx: &NodeRunContext, prefix: &str) -> &'static str {
    if ctx.input_str(&format!("{prefix}ReturnResponseAs")) == "assistantMessage" {
        "assistant"
    } else {
        "user"
    }
}

pub struct LlmNode;

#[async_trait]
impl AgentflowNode for LlmNode {
    fn name(&self) -> &'static str {
        "llmAgentflow"
    }

    async fn run(&self, ctx: &mut NodeRunContext) -> Result<NodeResult, NodeError> {
        let started = std::time::Instant::now();
        let (model, config) = load_model(ctx, "llmModel").await?;
        let (messages, user) = build_messages(ctx, "llm", model.as_ref()).await?;
        let schema = structured_schema(&as_array(ctx.inputs.get("llmStructuredOutput")));
        let stream = ctx.is_last_node
            && ctx.streaming
            && schema.is_none()
            && cfg_bool(&config, "streaming", true);
        let req = ChatRequest {
            messages: messages.clone(),
            response_schema: schema.clone(),
            ..Default::default()
        };
        let r = call_model(ctx, model.as_ref(), req, stream).await?;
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
            if ctx.is_last_node && ctx.streaming {
                crate::stream_text(ctx, &text(&output["content"]));
            }
        }
        let mut state = ctx.state.clone();
        apply_update_state(
            &mut state,
            &as_array(ctx.inputs.get("llmUpdateState")),
            &output,
        );
        let mut history = Vec::new();
        if let Some(u) = &user {
            history.push(to_history(u));
        }
        history.push(vibeflow_node_api::HistoryMessage {
            role: return_role(ctx, "llm").into(),
            content: text(&output["content"]),
            extra: Default::default(),
        });
        let input = json!({"messages": trace_messages(&messages)});
        Ok(NodeResult {
            input,
            output,
            state,
            chat_history: history,
        })
    }
}

pub struct ConditionAgentNode;

#[async_trait]
impl AgentflowNode for ConditionAgentNode {
    fn name(&self) -> &'static str {
        "conditionAgentAgentflow"
    }

    async fn run(&self, ctx: &mut NodeRunContext) -> Result<NodeResult, NodeError> {
        let started = std::time::Instant::now();
        let (model, _config) = load_model(ctx, "conditionAgentModel").await?;
        let scenarios: Vec<String> = as_array(ctx.inputs.get("conditionAgentScenarios"))
            .iter()
            .map(|s| s.get("scenario").map(text).unwrap_or_else(|| text(s)))
            .collect();
        if scenarios.is_empty() {
            return Err(NodeError::Message(
                "Condition Agent requires at least one scenario".into(),
            ));
        }
        let instructions = ctx.input_str("conditionAgentInstructions");
        let input = {
            let i = ctx.input_str("conditionAgentInput");
            if i.trim().is_empty() {
                ctx.final_input.clone()
            } else {
                i
            }
        };
        let default_system = format!(
            "You are part of a multi-agent system designed to make agent coordination and execution easy. Your task is to analyze the given input and select one matching scenario from a provided set of scenarios.\n\n- **Input**: A string representing the user's query, message or data.\n- **Scenarios**: A list of predefined scenarios that relate to the input.\n- **Instruction**: Determine which of the provided scenarios is the best fit for the input.\n\nSteps:\n1. Read the input string and the list of scenarios.\n2. Analyze the content of the input to identify its main topic or intention.\n3. Compare the input with each scenario: evaluate how well the input's topic or intention aligns with each of the provided scenarios and select the one that is the best fit.\n4. Output the result: return the selected scenario in the specified JSON format.\n\nOutput format: a JSON object `{{\"output\": \"<selected scenario>\"}}` and nothing else. The value must be exactly one of the scenarios."
        );
        let system = if ctx.input_bool("conditionAgentOverrideSystemPrompt")
            && !ctx
                .input_str("conditionAgentSystemPrompt")
                .trim()
                .is_empty()
        {
            ctx.input_str("conditionAgentSystemPrompt")
        } else {
            default_system
        };
        let mut messages = vec![ChatMessage::system(system)];
        let memory = memory_messages(ctx, "conditionAgent", model.as_ref()).await?;
        let images = question_images(ctx, "conditionAgentModel", &memory);
        messages.extend(memory);
        let list = scenarios
            .iter()
            .map(|s| format!("- {s}"))
            .collect::<Vec<_>>()
            .join("\n");
        let mut question = ChatMessage::user(format!(
            "{}Input: {input}\nScenarios:\n{list}",
            if instructions.trim().is_empty() {
                String::new()
            } else {
                format!("Instructions: {instructions}\n")
            }
        ));
        question.images = images;
        messages.push(question);
        let schema = json!({"type": "object", "properties": {"output": {"type": "string", "enum": scenarios}}, "required": ["output"], "additionalProperties": false});
        let r = call_model(
            ctx,
            model.as_ref(),
            ChatRequest {
                messages,
                response_schema: Some(schema),
                ..Default::default()
            },
            false,
        )
        .await?;
        let chosen = parse_structured(&r.content)
            .and_then(|m| m.get("output").map(text))
            .unwrap_or_else(|| r.content.trim().to_string());
        let lc = chosen.to_lowercase();
        let idx = scenarios
            .iter()
            .position(|s| s.to_lowercase() == lc)
            .or_else(|| {
                scenarios
                    .iter()
                    .position(|s| lc.contains(&s.to_lowercase()) || s.to_lowercase().contains(&lc))
            });
        let conditions: Vec<Value> = scenarios
            .iter()
            .enumerate()
            .map(|(i, s)| json!({"scenario": s, "isFulfilled": Some(i) == idx}))
            .collect();
        let mut output = model_output(&r, started);
        output["content"] = json!(chosen);
        output["conditions"] = Value::Array(conditions);
        Ok(NodeResult {
            input: json!({"question": input}),
            output,
            state: ctx.state.clone(),
            chat_history: vec![],
        })
    }
}
