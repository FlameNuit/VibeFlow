//! Scenario tests of the engine with the real node implementations and the mock model
//! (CA-AF-1..9 of `MOTEUR_EXECUTION_AGENTFLOW_V2.md`).

use super::*;
use std::sync::Mutex;
use vibeflow_node_api::runtime::{Tool, ToolSelection};
use vibeflow_node_api::{Document, NodeError};

#[derive(Default)]
struct MemStore {
    rows: Mutex<HashMap<String, (Vec<ExecutedData>, ExecutionState)>>,
}

#[async_trait]
impl ExecutionStore for MemStore {
    async fn create_execution(
        &self,
        id: &str,
        _: &str,
        _: &str,
        _: &str,
        data: &[ExecutedData],
        state: ExecutionState,
    ) -> Result<(), String> {
        self.rows
            .lock()
            .unwrap()
            .insert(id.into(), (data.to_vec(), state));
        Ok(())
    }
    async fn update_execution(
        &self,
        id: &str,
        data: &[ExecutedData],
        state: ExecutionState,
    ) -> Result<(), String> {
        self.rows
            .lock()
            .unwrap()
            .insert(id.into(), (data.to_vec(), state));
        Ok(())
    }
}

#[derive(Default)]
struct Recorder(Mutex<Vec<StreamEvent>>);
impl EventSink for Recorder {
    fn emit(&self, _: &str, e: StreamEvent) {
        self.0.lock().unwrap().push(e);
    }
}
impl Recorder {
    fn events(&self, name: &str) -> Vec<Value> {
        self.0
            .lock()
            .unwrap()
            .iter()
            .filter(|e| e.event == name)
            .map(|e| e.data.clone())
            .collect()
    }
}

struct Services;
#[async_trait]
impl RuntimeServices for Services {
    async fn credential(&self, _: &str) -> Result<Map<String, Value>, NodeError> {
        Ok(Map::new())
    }
    async fn tools(&self, s: &ToolSelection) -> Result<Vec<Arc<dyn Tool>>, NodeError> {
        Err(NodeError::Message(format!("no tool {}", s.name)))
    }
    async fn retrieve(&self, _: &str, _: &str, _: usize) -> Result<Vec<Document>, NodeError> {
        Ok(vec![])
    }
    async fn execute_flow(&self, _: &str, _: &str, _: Option<Value>) -> Result<Value, NodeError> {
        Ok(json!({"text": "sub"}))
    }
    async fn run_javascript(&self, _: &str, _: Map<String, Value>) -> Result<Value, NodeError> {
        Err(NodeError::Unsupported("customFunctionAgentflow".into()))
    }
    async fn stored_file(&self, flow: &str, file: &str) -> Result<Vec<u8>, NodeError> {
        match (flow, file) {
            ("flow1", "chat1/a.png") => Ok(b"abc".to_vec()),
            _ => Err(NodeError::Message("missing".into())),
        }
    }
    async fn skills(&self, _: &[String]) -> Result<Vec<(String, String, String)>, NodeError> {
        Ok(vec![])
    }
}

struct Reg(HashMap<&'static str, Arc<dyn AgentflowNode>>);
impl NodeRegistry for Reg {
    fn node(&self, name: &str) -> Option<Arc<dyn AgentflowNode>> {
        self.0.get(name).cloned()
    }
}

fn registry() -> Arc<dyn NodeRegistry> {
    Arc::new(Reg(vibeflow_nodes_agentflow::all_nodes()
        .into_iter()
        .map(|n| (n.name(), n))
        .collect()))
}

/// `(id, name, inputs, parentNode)`; every input accepts variables.
fn node(id: &str, name: &str, inputs: Value, parent: Option<&str>) -> Value {
    let params: Vec<Value> = inputs
        .as_object()
        .unwrap()
        .keys()
        .map(|k| json!({"name": k, "label": k, "type": "string", "acceptVariable": true}))
        .collect();
    let mut n = json!({"id": id, "type": "agentFlow", "position": {"x": 0, "y": 0}, "data": {"id": id, "name": name, "label": id, "inputs": inputs, "inputParams": params}});
    if let Some(p) = parent {
        n["parentNode"] = json!(p);
    }
    n
}

fn edge(s: &str, handle: &str, t: &str) -> Value {
    json!({"id": format!("{s}-{handle}-{t}"), "source": s, "sourceHandle": handle, "target": t, "targetHandle": t})
}

fn mock_model() -> Value {
    json!("vibeflowMockChat")
}

struct Env {
    store: Arc<MemStore>,
    sink: Arc<Recorder>,
}

fn request(env: &Env, nodes: Vec<Value>, edges: Vec<Value>, question: &str) -> ExecuteRequest {
    let flow: FlowData = serde_json::from_value(json!({"nodes": nodes, "edges": edges})).unwrap();
    ExecuteRequest {
        flow_id: "flow1".into(),
        flow,
        chat_id: "chat1".into(),
        session_id: "chat1".into(),
        workspace_id: "ws".into(),
        question: Some(question.into()),
        file_content: String::new(),
        images: vec![],
        form: None,
        webhook: None,
        human_input: None,
        override_config: Map::new(),
        streaming: true,
        chat_type: "INTERNAL".into(),
        previous_execution: None,
        past_history: vec![],
        vars: Map::new(),
        project_dir: None,
        cancel: CancellationToken::new(),
        sink: env.sink.clone(),
        services: Arc::new(Services),
        registry: registry(),
        store: env.store.clone(),
        limits: EngineLimits::default(),
    }
}

fn env() -> Env {
    Env {
        store: Arc::new(MemStore::default()),
        sink: Arc::new(Recorder::default()),
    }
}

fn start() -> Value {
    node(
        "startAgentflow_0",
        "startAgentflow",
        json!({"startInputType": "chatInput"}),
        None,
    )
}

#[tokio::test]
async fn start_llm_streams_and_finishes() {
    let e = env();
    let llm = node(
        "llmAgentflow_0",
        "llmAgentflow",
        json!({"llmModel": mock_model(), "llmModelConfig": {"streaming": true}}),
        None,
    );
    let req = request(
        &e,
        vec![start(), llm],
        vec![edge(
            "startAgentflow_0",
            "startAgentflow_0-output-startAgentflow",
            "llmAgentflow_0",
        )],
        "hello there",
    );
    let out = execute(&req).await.unwrap();
    assert_eq!(out.status, ExecutionState::Finished);
    assert_eq!(out.text, "Echo: hello there");
    assert_eq!(out.executed_data.len(), 2);
    let tokens: String = e
        .sink
        .events("token")
        .iter()
        .map(|t| t.as_str().unwrap().to_string())
        .collect();
    assert_eq!(tokens, "Echo: hello there");
    assert_eq!(
        e.store.rows.lock().unwrap()[&out.execution_id].1,
        ExecutionState::Finished
    );
    let last_event = e.sink.events("agentFlowEvent").last().cloned().unwrap();
    assert_eq!(last_event, json!("FINISHED"));
}

#[tokio::test]
async fn condition_else_branch_runs() {
    let e = env();
    let cond = node(
        "conditionAgentflow_0",
        "conditionAgentflow",
        json!({"conditions": [{"type": "string", "value1": "{{question}}", "operation": "equal", "value2": "yes"}]}),
        None,
    );
    let a = node(
        "directReplyAgentflow_0",
        "directReplyAgentflow",
        json!({"directReplyMessage": "matched"}),
        None,
    );
    let b = node(
        "directReplyAgentflow_1",
        "directReplyAgentflow",
        json!({"directReplyMessage": "else"}),
        None,
    );
    let edges = vec![
        edge("startAgentflow_0", "s", "conditionAgentflow_0"),
        edge(
            "conditionAgentflow_0",
            "conditionAgentflow_0-output-0",
            "directReplyAgentflow_0",
        ),
        edge(
            "conditionAgentflow_0",
            "conditionAgentflow_0-output-1",
            "directReplyAgentflow_1",
        ),
    ];
    let out = execute(&request(
        &e,
        vec![start(), cond.clone(), a.clone(), b.clone()],
        edges.clone(),
        "no",
    ))
    .await
    .unwrap();
    assert_eq!(out.text, "else");
    let out = execute(&request(&env(), vec![start(), cond, a, b], edges, "yes"))
        .await
        .unwrap();
    assert_eq!(out.text, "matched");
    assert_eq!(out.executed_data.len(), 3);
}

#[tokio::test]
async fn join_waits_for_both_branches() {
    let e = env();
    let a = node(
        "directReplyAgentflow_0",
        "directReplyAgentflow",
        json!({"directReplyMessage": "A"}),
        None,
    );
    let b = node(
        "directReplyAgentflow_1",
        "directReplyAgentflow",
        json!({"directReplyMessage": "B"}),
        None,
    );
    let j = node(
        "directReplyAgentflow_2",
        "directReplyAgentflow",
        json!({"directReplyMessage": "{{directReplyAgentflow_0}}+{{directReplyAgentflow_1}}"}),
        None,
    );
    let edges = vec![
        edge("startAgentflow_0", "s", "directReplyAgentflow_0"),
        edge("startAgentflow_0", "s", "directReplyAgentflow_1"),
        edge("directReplyAgentflow_0", "o", "directReplyAgentflow_2"),
        edge("directReplyAgentflow_1", "o", "directReplyAgentflow_2"),
    ];
    let out = execute(&request(&e, vec![start(), a, b, j], edges, "q"))
        .await
        .unwrap();
    assert_eq!(out.text, "A+B");
    assert_eq!(
        out.executed_data
            .iter()
            .filter(|d| d.node_id == "directReplyAgentflow_2")
            .count(),
        1
    );
}

#[tokio::test]
async fn loop_stops_at_max_count() {
    let e = env();
    let r = node(
        "directReplyAgentflow_0",
        "directReplyAgentflow",
        json!({"directReplyMessage": "turn"}),
        None,
    );
    let l = node(
        "loopAgentflow_0",
        "loopAgentflow",
        json!({"loopBackToNode": "directReplyAgentflow_0", "maxLoopCount": 3}),
        None,
    );
    let edges = vec![
        edge("startAgentflow_0", "s", "directReplyAgentflow_0"),
        edge("directReplyAgentflow_0", "o", "loopAgentflow_0"),
    ];
    let out = execute(&request(&e, vec![start(), r, l], edges, "q"))
        .await
        .unwrap();
    assert_eq!(
        out.executed_data
            .iter()
            .filter(|d| d.node_id == "directReplyAgentflow_0")
            .count(),
        4
    );
    assert_eq!(
        out.text,
        "Loop completed after reaching maximum iteration count of 3."
    );
}

#[tokio::test]
async fn human_input_stops_then_resumes() {
    let e = env();
    let h = node(
        "humanInputAgentflow_0",
        "humanInputAgentflow",
        json!({"humanInputDescriptionType": "fixed", "humanInputDescription": "Approve?"}),
        None,
    );
    let ok = node(
        "directReplyAgentflow_0",
        "directReplyAgentflow",
        json!({"directReplyMessage": "approved"}),
        None,
    );
    let ko = node(
        "directReplyAgentflow_1",
        "directReplyAgentflow",
        json!({"directReplyMessage": "rejected"}),
        None,
    );
    let nodes = vec![start(), h, ok, ko];
    let edges = vec![
        edge("startAgentflow_0", "s", "humanInputAgentflow_0"),
        edge(
            "humanInputAgentflow_0",
            "humanInputAgentflow_0-output-0",
            "directReplyAgentflow_0",
        ),
        edge(
            "humanInputAgentflow_0",
            "humanInputAgentflow_0-output-1",
            "directReplyAgentflow_1",
        ),
    ];
    let first = execute(&request(&e, nodes.clone(), edges.clone(), "go"))
        .await
        .unwrap();
    assert_eq!(first.status, ExecutionState::Stopped);
    assert!(first.action.is_some());
    assert_eq!(first.text, "Approve?");
    assert_eq!(e.sink.events("action").len(), 1);

    let mut req = request(&e, nodes, edges, "");
    req.question = None;
    req.human_input = Some(HumanInput {
        kind: "proceed".into(),
        start_node_id: Some("humanInputAgentflow_0".into()),
        feedback: None,
    });
    req.previous_execution = Some(PreviousExecution {
        id: first.execution_id.clone(),
        state: first.status,
        data: first.executed_data.clone(),
    });
    let second = execute(&req).await.unwrap();
    assert_eq!(second.execution_id, first.execution_id);
    assert_eq!(second.status, ExecutionState::Finished);
    assert_eq!(second.text, "approved");
    assert!(
        !second
            .executed_data
            .iter()
            .any(|d| d.status.as_deref() == Some("STOPPED"))
    );
}

#[tokio::test]
async fn iteration_runs_children_per_item() {
    let e = env();
    let it = node(
        "iterationAgentflow_0",
        "iterationAgentflow",
        json!({"iterationInput": "[\"a\",\"b\",\"c\"]"}),
        None,
    );
    let child = node(
        "directReplyAgentflow_0",
        "directReplyAgentflow",
        json!({"directReplyMessage": "item {{$iteration}}"}),
        Some("iterationAgentflow_0"),
    );
    let edges = vec![edge("startAgentflow_0", "s", "iterationAgentflow_0")];
    let out = execute(&request(&e, vec![start(), it, child], edges, "q"))
        .await
        .unwrap();
    let it_trace = out
        .executed_data
        .iter()
        .find(|d| d.node_id == "iterationAgentflow_0")
        .unwrap();
    assert_eq!(
        it_trace.data["output"]["iterationResults"]
            .as_array()
            .unwrap()
            .len(),
        3
    );
    assert_eq!(out.text, "item a\nitem b\nitem c");
    let children: Vec<&ExecutedData> = out
        .executed_data
        .iter()
        .filter(|d| d.node_id == "directReplyAgentflow_0")
        .collect();
    assert_eq!(children.len(), 3);
    assert_eq!(children[2].data["iterationIndex"], 2);
}

#[tokio::test]
async fn abort_terminates() {
    let e = env();
    let llm = node(
        "llmAgentflow_0",
        "llmAgentflow",
        json!({"llmModel": mock_model(), "llmModelConfig": {"mockDelayMs": 50}}),
        None,
    );
    let req = request(
        &e,
        vec![start(), llm],
        vec![edge("startAgentflow_0", "s", "llmAgentflow_0")],
        "a b c d e f g h",
    );
    let cancel = req.cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_millis(80)).await;
        cancel.cancel();
    });
    let err = execute(&req).await.unwrap_err();
    assert!(matches!(err, EngineError::Aborted { .. }));
    assert_eq!(err.to_string(), "Flow execution was cancelled");
    let rows = e.store.rows.lock().unwrap();
    assert_eq!(rows.values().next().unwrap().1, ExecutionState::Terminated);
}

#[tokio::test]
async fn persistent_state_is_reused() {
    let e = env();
    let s = node(
        "startAgentflow_0",
        "startAgentflow",
        json!({"startInputType": "chatInput", "startPersistState": true, "startState": [{"key": "count", "value": "0"}]}),
        None,
    );
    let r = node(
        "directReplyAgentflow_0",
        "directReplyAgentflow",
        json!({"directReplyMessage": "count={{$flow.state.count}}"}),
        None,
    );
    let edges = vec![edge("startAgentflow_0", "s", "directReplyAgentflow_0")];
    let mut req = request(&e, vec![s, r], edges, "q");
    let first = execute(&req).await.unwrap();
    assert_eq!(first.text, "count=0");
    let mut prev = first.executed_data.clone();
    prev[1].data["state"] = json!({"count": "5"});
    req.previous_execution = Some(PreviousExecution {
        id: first.execution_id,
        state: ExecutionState::Finished,
        data: prev,
    });
    let second = execute(&req).await.unwrap();
    assert_eq!(second.text, "count=5");
}

#[tokio::test]
async fn webhook_flow_refuses_prediction() {
    let e = env();
    let s = node(
        "startAgentflow_0",
        "startAgentflow",
        json!({"startInputType": "webhookTrigger"}),
        None,
    );
    let err = execute(&request(&e, vec![s], vec![], "q"))
        .await
        .unwrap_err();
    assert!(matches!(err, EngineError::BadRequest(m) if m.contains("/api/v1/webhook/flow1")));
}

#[tokio::test]
async fn unsupported_node_errors() {
    let e = env();
    let c = node(
        "customFunctionAgentflow_0",
        "customFunctionAgentflow",
        json!({"customFunctionJavascriptFunction": "return 1"}),
        None,
    );
    let err = execute(&request(
        &e,
        vec![start(), c],
        vec![edge("startAgentflow_0", "s", "customFunctionAgentflow_0")],
        "q",
    ))
    .await
    .unwrap_err();
    assert!(err.to_string().contains("not yet supported"));
}

/// Start, then one LLM per configuration, in a row.
fn image_flow(configs: &[Value]) -> (Vec<Value>, Vec<Value>) {
    let (mut nodes, mut edges) = (vec![start()], vec![]);
    let mut from = "startAgentflow_0".to_string();
    for (i, c) in configs.iter().enumerate() {
        let id = format!("llmAgentflow_{i}");
        let inputs = json!({"llmModel": mock_model(), "llmModelConfig": c, "llmUserMessage": ""});
        nodes.push(node(&id, "llmAgentflow", inputs, None));
        edges.push(edge(&from, "out", &id));
        from = id;
    }
    (nodes, edges)
}

#[tokio::test]
async fn images_reach_only_the_models_that_accept_them() {
    let e = env();
    let image = || json!({"mime": "image/png", "file": "chat1/a.png"});
    let on = json!({"allowImageUploads": true});
    let (nodes, edges) = image_flow(&[json!({}), on.clone(), on.clone()]);
    let mut req = request(&e, nodes, edges, "what is it");
    req.images = vec![image()];
    let out = execute(&req).await.unwrap();
    let content = |i: usize| {
        let d = &out.executed_data[i].data;
        d["output"]["content"].as_str().unwrap().to_string()
    };
    assert_eq!(content(1), "Echo: what is it");
    assert_eq!(content(2), "Echo: what is it [images: image/png 4]");
    // The second model finds the image in the memory: it is not sent twice.
    assert_eq!(content(3), "Echo: what is it [images: image/png 4]");
    // The traces name the image and never hold its content ("YWJj").
    let trace = serde_json::to_string(&out.executed_data).unwrap();
    assert!(trace.contains(r#""images":["a.png"]"#), "{trace}");
    assert!(!trace.contains("YWJj"), "{trace}");
}

#[tokio::test]
async fn images_alone_and_images_of_the_past() {
    let e = env();
    let on = json!({"allowImageUploads": true});
    let image = |f: &str| json!({"mime": "image/png", "file": f});

    // An image without any text is a question.
    let (nodes, edges) = image_flow(std::slice::from_ref(&on));
    let mut req = request(&e, nodes, edges, "");
    req.images = vec![image("chat1/a.png")];
    let out = execute(&req).await.unwrap();
    assert_eq!(out.text, "Echo:  [images: image/png 4]");

    // A previous image is sent again; one that was deleted is only mentioned.
    let (nodes, edges) = image_flow(std::slice::from_ref(&on));
    let mut req = request(&e, nodes, edges, "and now");
    for f in ["chat1/a.png", "chat1/deleted.png"] {
        let mut m = HistoryMessage::new("userMessage", "before");
        m.extra.insert("images".into(), json!([image(f)]));
        req.past_history.push(m);
    }
    let out = execute(&req).await.unwrap();
    assert_eq!(out.text, "Echo: and now [images: image/png 4]");

    // The memory of a model that reads only text.
    let (nodes, edges) = image_flow(&[json!({})]);
    req.flow = serde_json::from_value(json!({"nodes": nodes, "edges": edges})).unwrap();
    let out = execute(&req).await.unwrap();
    assert_eq!(out.text, "Echo: and now");
}

#[test]
fn an_overridden_input_completes_what_it_can() {
    let m = |old: Value, new: Value| super::merged(Some(&old), &new);
    assert_eq!(m(json!([1, 2]), json!([2, 3])), json!([1, 2, 3]));
    let c = json!({"a": 1, "b": 2});
    let both = json!({"a": 1, "b": 3});
    assert_eq!(m(c.clone(), json!({"b": 3})), both);
    assert_eq!(m(json!(c.to_string()), json!({"b": 3})), both);
    assert_eq!(m(json!("x"), json!("true")), json!(true));
    assert_eq!(m(json!("x"), json!(0)), json!(0));
    // The start state, given as an object.
    let row = |k: &str, v: i32| json!({"key": k, "value": v});
    assert_eq!(
        m(json!([row("n", 0)]), json!({"n": 5})),
        json!([row("n", 0), row("n", 5)])
    );
}
