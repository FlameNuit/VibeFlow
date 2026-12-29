//! One agentflow run seen as a trace: the flow, then the calls to its models and tools.
//!
//! The trace is built when the run ends. The times of the steps come from the `nextAgentFlow`
//! events of the engine, noted by [`Recorder`] when they are emitted.

use super::metrics::now_nanos;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use vibeflow_node_api::events::StreamEvent;
use vibeflow_node_api::runtime::EventSink;

/// Nodes that call a model.
const MODEL_NODES: [&str; 3] = ["llmAgentflow", "agentAgentflow", "conditionAgentAgentflow"];

#[derive(Default)]
struct Log {
    /// `(node id, status, time)` of each `nextAgentFlow` event.
    marks: Vec<(String, String, u64)>,
    /// Last `agentFlowExecutedData`: still there when the run fails.
    executed: Vec<Value>,
}

/// Notes the steps of a run, then passes every event on.
pub struct Recorder {
    inner: Arc<dyn EventSink>,
    log: Mutex<Log>,
    pub started: u64,
}

impl Recorder {
    pub fn new(inner: Arc<dyn EventSink>) -> Self {
        Self {
            inner,
            log: Mutex::default(),
            started: now_nanos(),
        }
    }

    fn log(&self) -> std::sync::MutexGuard<'_, Log> {
        self.log.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub fn executed(&self) -> Vec<Value> {
        self.log().executed.clone()
    }

    fn marks(&self) -> Vec<(String, String, u64)> {
        self.log().marks.clone()
    }
}

impl EventSink for Recorder {
    fn emit(&self, chat_id: &str, event: StreamEvent) {
        match event.event.as_str() {
            "nextAgentFlow" => {
                let d = &event.data;
                let (id, status) = (text(&d["nodeId"]), text(&d["status"]));
                self.log().marks.push((id, status, now_nanos()));
            }
            "agentFlowExecutedData" => {
                if let Some(list) = event.data.as_array() {
                    self.log().executed = list.clone();
                }
            }
            _ => {}
        }
        self.inner.emit(chat_id, event);
    }
}

fn text(v: &Value) -> String {
    v.as_str().unwrap_or("").to_string()
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum StepKind {
    Llm,
    Tool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Usage {
    pub input: u64,
    pub output: u64,
    pub total: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Step {
    pub id: String,
    pub kind: StepKind,
    pub name: String,
    pub input: Value,
    pub output: Value,
    pub start: u64,
    pub end: u64,
    /// Node of the provider (`chatOpenAI`) and model name, for the model calls.
    pub provider: String,
    pub model: String,
    pub usage: Option<Usage>,
    pub error: Option<String>,
}

/// A finished run, times in nanoseconds since 1970.
#[derive(Debug, Clone, PartialEq)]
pub struct Run {
    pub id: String,
    pub name: String,
    pub flow_id: String,
    pub chat_id: String,
    pub session_id: String,
    pub input: String,
    pub output: String,
    pub error: Option<String>,
    pub start: u64,
    pub end: u64,
    /// Model calls and tool calls, children of the run.
    pub steps: Vec<Step>,
}

/// Inputs of the node `id` in the definition of a flow (`flowData`).
pub fn node_inputs<'a>(flow: &'a Value, id: &Value) -> &'a Value {
    flow["nodes"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|n| &n["id"] == id)
        .map_or(&Value::Null, |n| &n["data"]["inputs"])
}

/// Provider node and model name of a model node, read in its inputs (`llmModel` + `llmModelConfig`).
pub fn model_of(input: &Value) -> (String, String) {
    let Some(m) = input.as_object() else {
        return Default::default();
    };
    m.iter()
        .filter_map(|(k, v)| {
            let provider = v.as_str().filter(|p| !p.is_empty())?;
            let config = m.get(&format!("{k}Config"))?.as_object()?;
            let model = ["modelName", "model"]
                .iter()
                .find_map(|f| config.get(*f).and_then(Value::as_str))
                .unwrap_or("");
            Some((provider.to_string(), model.to_string()))
        })
        .next()
        .unwrap_or_default()
}

/// Start and end of the `nth` passage in a node (loops run a node several times).
fn interval(marks: &[(String, String, u64)], node: &str, nth: usize) -> Option<(u64, u64)> {
    let mut seen = 0;
    for (i, (id, status, t)) in marks.iter().enumerate() {
        if id != node || status != "INPROGRESS" {
            continue;
        }
        if seen == nth {
            let end = marks[i + 1..]
                .iter()
                .find(|(id, s, _)| id == node && s != "INPROGRESS")
                .map(|m| m.2)?;
            return Some((*t, end));
        }
        seen += 1;
    }
    None
}

fn usage(u: &Value) -> Option<Usage> {
    let n = |k: &str| u[k].as_u64().unwrap_or(0);
    u.is_object().then(|| {
        let (input, output) = (n("input_tokens"), n("output_tokens"));
        let total = n("total_tokens");
        Usage {
            input,
            output,
            total: if total == 0 { input + output } else { total },
        }
    })
}

/// The model and tool calls of a run, from its trace elements and the noted events.
pub fn steps(recorder: &Recorder, flow: &Value, run_end: u64) -> Vec<Step> {
    let executed = recorder.executed();
    let marks = recorder.marks();
    let mut out = vec![];
    for (i, e) in executed.iter().enumerate() {
        let data = &e["data"];
        let name = data["name"].as_str().unwrap_or("");
        if !MODEL_NODES.contains(&name) {
            continue;
        }
        let node = e["nodeId"].as_str().unwrap_or("");
        let nth = executed[..i].iter().filter(|p| p["nodeId"] == node).count();
        let out_data = &data["output"];
        let (start, end) = interval(&marks, node, nth).unwrap_or_else(|| {
            let delta = out_data["timeMetadata"]["delta"].as_u64().unwrap_or(0) * 1_000_000;
            (run_end.saturating_sub(delta), run_end)
        });
        let (provider, model) = match model_of(&data["input"]) {
            (p, _) if p.is_empty() => model_of(node_inputs(flow, &e["nodeId"])),
            found => found,
        };
        let input = match &data["input"]["messages"] {
            Value::Null => data["input"].clone(),
            m => m.clone(),
        };
        out.push(Step {
            id: vibeflow_core::new_id(),
            kind: StepKind::Llm,
            name: e["nodeLabel"].as_str().unwrap_or(name).to_string(),
            input,
            output: out_data["content"].clone(),
            start,
            end,
            provider,
            model,
            usage: usage(&out_data["usageMetadata"]),
            error: data["error"].as_str().map(str::to_string),
        });
        // The engine does not time the tool calls: they share the time of their agent.
        for t in out_data["usedTools"].as_array().into_iter().flatten() {
            out.push(Step {
                id: vibeflow_core::new_id(),
                kind: StepKind::Tool,
                name: text(&t["tool"]),
                input: t["toolInput"].clone(),
                output: t["toolOutput"].clone(),
                start,
                end,
                provider: String::new(),
                model: String::new(),
                usage: None,
                error: None,
            });
        }
    }
    out
}

/// Text of a value: strings as they are, the rest in JSON.
pub fn as_text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        v => v.to_string(),
    }
}

/// `[{role, content}]` of the messages given to a model, whatever their stored form.
pub fn messages(v: &Value) -> Vec<Value> {
    match v {
        Value::Array(list) => list
            .iter()
            .map(|m| {
                json!({
                    "role": m["role"].as_str().unwrap_or("user"),
                    "content": as_text(&m["content"]),
                })
            })
            .collect(),
        Value::Null => vec![],
        v => vec![json!({"role": "user", "content": as_text(v)})],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vibeflow_node_api::runtime::NullSink;

    #[test]
    fn steps_take_their_times_from_the_events() {
        let r = Recorder::new(Arc::new(NullSink));
        let ev = |id: &str, status: &str| StreamEvent::next_agent_flow(id, id, status);
        r.emit("c", ev("start_0", "INPROGRESS"));
        r.emit("c", ev("start_0", "FINISHED"));
        r.emit("c", ev("agent_0", "INPROGRESS"));
        r.emit("c", ev("agent_0", "FINISHED"));
        r.emit("c", ev("agent_0", "INPROGRESS"));
        r.emit("c", ev("agent_0", "ERROR"));
        let executed = json!([
            {"nodeId": "start_0", "nodeLabel": "Start", "data": {"name": "startAgentflow", "output": {}}},
            {"nodeId": "agent_0", "nodeLabel": "Agent", "data": {"name": "agentAgentflow",
                "input": {"messages": [{"role": "user", "content": "Hi"}]},
                "output": {"content": "Hello", "usageMetadata": {"input_tokens": 3, "output_tokens": 2, "total_tokens": 0},
                    "usedTools": [{"tool": "clock", "toolInput": {"tz": "UTC"}, "toolOutput": "12:00"}]}}},
            {"nodeId": "agent_0", "nodeLabel": "Agent", "data": {"name": "agentAgentflow",
                "input": {"messages": []}, "output": {}, "error": "quota"}}
        ]);
        r.emit("c", StreamEvent::agent_flow_executed_data(executed));
        let flow = json!({"nodes": [{"id": "agent_0", "data": {"inputs": {
            "agentModel": "chatOllama", "agentModelConfig": {"modelName": "qwen"}}}}]});
        let s = steps(&r, &flow, now_nanos());
        assert_eq!(s.len(), 3, "two model calls and one tool call");
        let marks = r.marks();
        assert_eq!((s[0].start, s[0].end), (marks[2].2, marks[3].2));
        assert_eq!(
            (s[2].start, s[2].end),
            (marks[4].2, marks[5].2),
            "the second passage"
        );
        assert_eq!(
            (s[0].provider.as_str(), s[0].model.as_str()),
            ("chatOllama", "qwen")
        );
        assert_eq!(
            s[0].usage,
            Some(Usage {
                input: 3,
                output: 2,
                total: 5
            })
        );
        assert_eq!(s[0].output, json!("Hello"));
        assert_eq!((s[1].kind, s[1].name.as_str()), (StepKind::Tool, "clock"));
        assert_eq!(s[1].start, s[0].start);
        assert_eq!(s[2].error.as_deref(), Some("quota"));
    }

    #[test]
    fn messages_are_plain() {
        let m = messages(&json!([{"role": "system", "content": "Be short"}, {"content": ["a"]}]));
        assert_eq!(
            m,
            [
                json!({"role": "system", "content": "Be short"}),
                json!({"role": "user", "content": "[\"a\"]"})
            ]
        );
        assert_eq!(
            messages(&json!("q")),
            [json!({"role": "user", "content": "q"})]
        );
    }
}
