//! Sends the traces of the runs to the services chosen in « Analytics » (`chat_flow.analytic`):
//! LangSmith, Langfuse, Lunary and LangWatch by their ingestion APIs, Arize, Phoenix and Opik by
//! OpenTelemetry with the OpenInference attributes.

use super::otlp::{self, Attr, Attrs, OtSpan, Protocol};
use super::trace::{Run, Step, StepKind, as_text, messages};
use crate::state::AppState;
use base64::Engine;
use serde_json::{Map, Value, json};

/// Services in the order of the settings, with their credential.
pub const PROVIDERS: [(&str, &str); 7] = [
    ("langSmith", "langsmithApi"),
    ("langFuse", "langfuseApi"),
    ("lunary", "lunaryApi"),
    ("langWatch", "langwatchApi"),
    ("arize", "arizeApi"),
    ("phoenix", "phoenixApi"),
    ("opik", "opikApi"),
];

#[derive(Debug, Clone, PartialEq)]
pub enum Body {
    Json(Value),
    Proto(Vec<u8>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Request {
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Body,
}

/// Services switched on in a flow's settings.
pub fn enabled(analytic: &Value) -> Vec<(&'static str, &Value)> {
    PROVIDERS
        .iter()
        .filter_map(|(p, _)| {
            let c = &analytic[*p];
            (c["status"] == true || c["status"] == "true").then_some((*p, c))
        })
        .collect()
}

/// Whether a run of this flow is traced.
pub fn active(s: &AppState, analytic: &Value) -> bool {
    s.cfg.langsmith.is_some() || !enabled(analytic).is_empty()
}

fn field<'a>(m: &'a Map<String, Value>, k: &str) -> Option<&'a str> {
    m.get(k)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|v| !v.is_empty())
}

fn need<'a>(m: &'a Map<String, Value>, k: &str) -> Result<&'a str, String> {
    field(m, k).ok_or_else(|| format!("the credential has no {k}"))
}

fn base(url: &str) -> String {
    url.trim().trim_end_matches('/').to_string()
}

/// `2026-12-19T10:00:00.123456Z`.
fn iso(nanos: u64) -> String {
    chrono::DateTime::from_timestamp_nanos(nanos as i64)
        .format("%Y-%m-%dT%H:%M:%S%.6fZ")
        .to_string()
}

fn ms(nanos: u64) -> u64 {
    nanos / 1_000_000
}

/// Text of a model answer.
fn answer(step: &Step) -> String {
    as_text(&step.output)
}

// ------------------------------------------------------------------ LangSmith

/// `POST /runs/batch`: the run and its children, already finished.
pub fn langsmith(key: &str, endpoint: &str, project: &str, run: &Run) -> Request {
    let stamp = |n: u64| {
        chrono::DateTime::from_timestamp_nanos(n as i64)
            .format("%Y%m%dT%H%M%S%6fZ")
            .to_string()
    };
    let root_order = format!("{}{}", stamp(run.start), run.id);
    let meta = json!({"flowId": run.flow_id, "chatId": run.chat_id, "sessionId": run.session_id});
    let mut post = vec![json!({
        "id": run.id, "trace_id": run.id, "dotted_order": root_order, "name": run.name,
        "run_type": "chain", "inputs": {"input": run.input}, "outputs": {"output": run.output},
        "start_time": iso(run.start), "end_time": iso(run.end), "session_name": project,
        "error": run.error, "extra": {"metadata": meta},
    })];
    for s in &run.steps {
        let mut r = json!({
            "id": s.id, "trace_id": run.id, "parent_run_id": run.id,
            "dotted_order": format!("{root_order}.{}{}", stamp(s.start), s.id), "name": s.name,
            "start_time": iso(s.start), "end_time": iso(s.end), "session_name": project, "error": s.error,
        });
        match s.kind {
            StepKind::Llm => {
                r["run_type"] = json!("llm");
                r["inputs"] = json!({"messages": messages(&s.input)});
                let mut outputs = json!({"content": answer(s)});
                if let Some(u) = &s.usage {
                    outputs["usage_metadata"] = json!({"input_tokens": u.input, "output_tokens": u.output, "total_tokens": u.total});
                }
                r["outputs"] = outputs;
                r["extra"] =
                    json!({"metadata": {"ls_provider": s.provider, "ls_model_name": s.model}});
            }
            StepKind::Tool => {
                r["run_type"] = json!("tool");
                r["inputs"] = json!({"input": s.input});
                r["outputs"] = json!({"output": s.output});
            }
        }
        post.push(r);
    }
    Request {
        url: format!("{}/runs/batch", base(endpoint)),
        headers: vec![("x-api-key".into(), key.into())],
        body: Body::Json(json!({"post": post, "patch": []})),
    }
}

// ------------------------------------------------------------------ Langfuse

/// `POST /api/public/ingestion`: one trace, a generation per model call, a span per tool call.
pub fn langfuse(public: &str, secret: &str, endpoint: &str, release: &str, run: &Run) -> Request {
    let event = |kind: &str, at: u64, body: Value| json!({"id": vibeflow_core::new_id(), "type": kind, "timestamp": iso(at), "body": body});
    let mut trace = json!({
        "id": run.id, "timestamp": iso(run.start), "name": run.name, "input": run.input,
        "output": run.output, "sessionId": run.session_id,
        "metadata": {"flowId": run.flow_id, "chatId": run.chat_id},
    });
    if !release.is_empty() {
        trace["release"] = json!(release);
    }
    let mut batch = vec![event("trace-create", run.start, trace)];
    for s in &run.steps {
        let mut body = json!({
            "id": s.id, "traceId": run.id, "name": s.name,
            "startTime": iso(s.start), "endTime": iso(s.end),
        });
        if let Some(e) = &s.error {
            body["level"] = json!("ERROR");
            body["statusMessage"] = json!(e);
        }
        let kind = match s.kind {
            StepKind::Llm => {
                body["input"] = json!(messages(&s.input));
                body["output"] = json!(answer(s));
                body["model"] = json!(s.model);
                body["metadata"] = json!({"provider": s.provider});
                if let Some(u) = &s.usage {
                    body["usage"] = json!({"input": u.input, "output": u.output, "total": u.total, "unit": "TOKENS"});
                }
                "generation-create"
            }
            StepKind::Tool => {
                body["input"] = s.input.clone();
                body["output"] = s.output.clone();
                "span-create"
            }
        };
        batch.push(event(kind, s.start, body));
    }
    if let Some(e) = &run.error {
        batch.push(event(
            "trace-create",
            run.end,
            json!({"id": run.id, "tags": ["error"], "metadata": {"error": e}}),
        ));
    }
    let auth = base64::engine::general_purpose::STANDARD.encode(format!("{public}:{secret}"));
    Request {
        url: format!("{}/api/public/ingestion", base(endpoint)),
        headers: vec![("authorization".into(), format!("Basic {auth}"))],
        body: Body::Json(json!({"batch": batch})),
    }
}

// ------------------------------------------------------------------ Lunary

/// `POST /v1/runs/ingest`: start and end events of the run and of each call.
pub fn lunary(app: &str, endpoint: &str, run: &Run) -> Request {
    let mut events = vec![json!({
        "type": "chain", "event": "start", "runId": run.id, "name": run.name,
        "timestamp": iso(run.start), "input": run.input, "runtime": "vibeflow",
    })];
    for s in &run.steps {
        let (kind, name, input) = match s.kind {
            StepKind::Llm => (
                "llm",
                if s.model.is_empty() {
                    s.name.clone()
                } else {
                    s.model.clone()
                },
                json!(messages(&s.input)),
            ),
            StepKind::Tool => ("tool", s.name.clone(), s.input.clone()),
        };
        events.push(json!({
            "type": kind, "event": "start", "runId": s.id, "parentRunId": run.id, "name": name,
            "timestamp": iso(s.start), "input": input,
        }));
        let mut end = json!({"type": kind, "runId": s.id, "timestamp": iso(s.end)});
        match &s.error {
            Some(e) => {
                end["event"] = json!("error");
                end["error"] = json!({"message": e});
            }
            None => {
                end["event"] = json!("end");
                end["output"] = match s.kind {
                    StepKind::Llm => json!({"role": "assistant", "content": answer(s)}),
                    StepKind::Tool => s.output.clone(),
                };
            }
        }
        if let Some(u) = &s.usage {
            end["tokensUsage"] = json!({"prompt": u.input, "completion": u.output});
        }
        events.push(end);
    }
    let mut end = json!({"type": "chain", "runId": run.id, "timestamp": iso(run.end)});
    match &run.error {
        Some(e) => {
            end["event"] = json!("error");
            end["error"] = json!({"message": e});
        }
        None => {
            end["event"] = json!("end");
            end["output"] = json!(run.output);
        }
    }
    events.push(end);
    Request {
        url: format!("{}/v1/runs/ingest", base(endpoint)),
        headers: vec![("authorization".into(), format!("Bearer {app}"))],
        body: Body::Json(json!({"events": events})),
    }
}

// ------------------------------------------------------------------ LangWatch

/// `POST /api/collector`: the trace and its spans.
pub fn langwatch(key: &str, endpoint: &str, run: &Run) -> Request {
    let text = |v: &str| json!({"type": "text", "value": v});
    let error = |e: &Option<String>| {
        e.as_ref()
            .map(|m| json!({"has_error": true, "message": m, "stacktrace": []}))
    };
    let root = format!("span_{}", run.id);
    let mut spans = vec![json!({
        "type": "chain", "span_id": root, "trace_id": run.id, "name": run.name,
        "input": text(&run.input), "output": text(&run.output), "error": error(&run.error),
        "timestamps": {"started_at": ms(run.start), "finished_at": ms(run.end)},
    })];
    for s in &run.steps {
        let mut span = json!({
            "span_id": format!("span_{}", s.id), "parent_id": root, "trace_id": run.id, "name": s.name,
            "error": error(&s.error), "timestamps": {"started_at": ms(s.start), "finished_at": ms(s.end)},
        });
        match s.kind {
            StepKind::Llm => {
                span["type"] = json!("llm");
                span["model"] = json!(s.model);
                span["vendor"] = json!(s.provider);
                span["input"] = json!({"type": "chat_messages", "value": messages(&s.input)});
                span["output"] = json!({"type": "chat_messages", "value": [{"role": "assistant", "content": answer(s)}]});
                if let Some(u) = &s.usage {
                    span["metrics"] =
                        json!({"prompt_tokens": u.input, "completion_tokens": u.output});
                }
            }
            StepKind::Tool => {
                span["type"] = json!("tool");
                span["input"] = json!({"type": "json", "value": s.input});
                span["output"] = json!({"type": "json", "value": s.output});
            }
        }
        spans.push(span);
    }
    Request {
        url: format!("{}/api/collector", base(endpoint)),
        headers: vec![("x-auth-token".into(), key.into())],
        body: Body::Json(json!({
            "trace_id": run.id, "spans": spans,
            "metadata": {"thread_id": run.session_id, "labels": [run.name]},
        })),
    }
}

// ------------------------------------------------------------------ OpenInference (OTLP)

fn id_bytes<const N: usize>(uuid: &str, from_end: bool) -> [u8; N] {
    let raw = hex::decode(uuid.replace('-', "")).unwrap_or_default();
    let mut out = [0u8; N];
    let src: &[u8] = if from_end && raw.len() >= N {
        &raw[raw.len() - N..]
    } else {
        &raw[..raw.len().min(N)]
    };
    out[..src.len()].copy_from_slice(src);
    out
}

fn a(k: &str, v: impl Into<Attr>) -> (String, Attr) {
    (k.to_string(), v.into())
}

/// The run as OpenTelemetry spans with the OpenInference attributes.
pub fn openinference(run: &Run) -> Vec<OtSpan> {
    let trace_id: [u8; 16] = id_bytes(&run.id, false);
    let root: [u8; 8] = id_bytes(&run.id, true);
    let mut spans = vec![OtSpan {
        trace_id,
        span_id: root,
        parent: None,
        name: run.name.clone(),
        start_nanos: run.start,
        end_nanos: run.end,
        attrs: vec![
            a("openinference.span.kind", "CHAIN"),
            a("input.value", run.input.as_str()),
            a("input.mime_type", "text/plain"),
            a("output.value", run.output.as_str()),
            a("output.mime_type", "text/plain"),
            a("session.id", run.session_id.as_str()),
        ],
        error: run.error.clone(),
    }];
    for s in &run.steps {
        let mut attrs: Attrs = vec![];
        match s.kind {
            StepKind::Llm => {
                let msgs = messages(&s.input);
                attrs.push(a("openinference.span.kind", "LLM"));
                attrs.push(a("llm.model_name", s.model.as_str()));
                attrs.push(a("llm.provider", s.provider.as_str()));
                attrs.push(a("input.value", json!(msgs).to_string()));
                attrs.push(a("input.mime_type", "application/json"));
                for (i, m) in msgs.iter().enumerate() {
                    attrs.push(a(
                        &format!("llm.input_messages.{i}.message.role"),
                        as_text(&m["role"]),
                    ));
                    attrs.push(a(
                        &format!("llm.input_messages.{i}.message.content"),
                        as_text(&m["content"]),
                    ));
                }
                attrs.push(a("output.value", answer(s)));
                attrs.push(a("output.mime_type", "text/plain"));
                attrs.push(a("llm.output_messages.0.message.role", "assistant"));
                attrs.push(a("llm.output_messages.0.message.content", answer(s)));
                if let Some(u) = &s.usage {
                    attrs.push(a("llm.token_count.prompt", u.input as i64));
                    attrs.push(a("llm.token_count.completion", u.output as i64));
                    attrs.push(a("llm.token_count.total", u.total as i64));
                }
            }
            StepKind::Tool => {
                attrs.push(a("openinference.span.kind", "TOOL"));
                attrs.push(a("tool.name", s.name.as_str()));
                attrs.push(a("input.value", as_text(&s.input)));
                attrs.push(a("output.value", as_text(&s.output)));
            }
        }
        spans.push(OtSpan {
            trace_id,
            span_id: id_bytes(&s.id, false),
            parent: Some(root),
            name: s.name.clone(),
            start_nanos: s.start,
            end_nanos: s.end,
            attrs,
            error: s.error.clone(),
        });
    }
    spans
}

fn project_resource(project: &str, arize: bool) -> Attrs {
    let mut r = vec![
        a("service.name", project),
        a("service.version", "1.0.0"),
        a("openinference.project.name", project),
    ];
    if arize {
        r.push(a("model_id", project));
    }
    r
}

/// Arize by OTLP/HTTP (`/v1/traces`), its documented alternative to gRPC.
pub fn arize(key: &str, space: &str, endpoint: &str, project: &str, run: &Run) -> Request {
    Request {
        url: format!("{}/v1/traces", base(endpoint)),
        headers: vec![
            ("space_id".into(), space.into()),
            ("api_key".into(), key.into()),
        ],
        body: Body::Proto(otlp::traces_proto(
            &project_resource(project, true),
            &openinference(run),
        )),
    }
}

/// Phoenix: `<address>/v1/traces`, the suffix being added only once.
pub fn phoenix(key: &str, endpoint: &str, project: &str, run: &Run) -> Request {
    let address = base(endpoint);
    let address = address.strip_suffix("/v1/traces").unwrap_or(&address);
    Request {
        url: format!("{address}/v1/traces"),
        headers: vec![
            ("api_key".into(), key.into()),
            ("authorization".into(), format!("Bearer {key}")),
        ],
        body: Body::Proto(otlp::traces_proto(
            &project_resource(project, false),
            &openinference(run),
        )),
    }
}

pub fn opik(key: &str, endpoint: &str, workspace: &str, project: &str, run: &Run) -> Request {
    let mut headers = vec![
        ("authorization".into(), key.to_string()),
        ("projectName".into(), project.into()),
    ];
    if !workspace.is_empty() {
        headers.push(("Comet-Workspace".into(), workspace.into()));
    }
    Request {
        url: format!("{}/v1/private/otel/v1/traces", base(endpoint)),
        headers,
        body: Body::Proto(otlp::traces_proto(
            &project_resource(project, false),
            &openinference(run),
        )),
    }
}

// ------------------------------------------------------------------ choice and sending

/// The request of one service, from its settings and its decrypted credential.
pub fn request(
    provider: &str,
    conf: &Value,
    cred: &Map<String, Value>,
    run: &Run,
) -> Result<Request, String> {
    let opt = |k: &str| conf[k].as_str().map(str::trim).filter(|v| !v.is_empty());
    let project = |k: &str| opt(k).unwrap_or("default").to_string();
    Ok(match provider {
        "langSmith" => langsmith(
            need(cred, "langSmithApiKey")?,
            field(cred, "langSmithEndpoint").unwrap_or("https://api.smith.langchain.com"),
            &project("projectName"),
            run,
        ),
        "langFuse" => langfuse(
            need(cred, "langFusePublicKey")?,
            need(cred, "langFuseSecretKey")?,
            field(cred, "langFuseEndpoint").unwrap_or("https://cloud.langfuse.com"),
            opt("release").unwrap_or(""),
            run,
        ),
        "lunary" => lunary(
            need(cred, "lunaryAppId")?,
            field(cred, "lunaryEndpoint").unwrap_or("https://api.lunary.ai"),
            run,
        ),
        "langWatch" => langwatch(
            need(cred, "langWatchApiKey")?,
            field(cred, "langWatchEndpoint").unwrap_or("https://app.langwatch.ai"),
            run,
        ),
        "arize" => arize(
            need(cred, "arizeApiKey")?,
            need(cred, "arizeSpaceId")?,
            field(cred, "arizeEndpoint").unwrap_or("https://otlp.arize.com"),
            &project("projectName"),
            run,
        ),
        "phoenix" => phoenix(
            field(cred, "phoenixApiKey").unwrap_or(""),
            field(cred, "phoenixEndpoint").unwrap_or("https://app.phoenix.arize.com"),
            &project("projectName"),
            run,
        ),
        "opik" => opik(
            need(cred, "opikApiKey")?,
            field(cred, "opikUrl").unwrap_or("https://www.comet.com/opik/api"),
            field(cred, "opikWorkspace").unwrap_or(""),
            &project("opikProjectName"),
            run,
        ),
        p => return Err(format!("unknown service {p}")),
    })
}

pub async fn send(req: Request) -> Result<(), String> {
    match req.body {
        Body::Proto(b) => otlp::send(&req.url, Protocol::Proto, "", &req.headers, b).await,
        Body::Json(v) => {
            let mut r = otlp::http().post(&req.url).json(&v);
            for (k, v) in &req.headers {
                r = r.header(k.as_str(), v.as_str());
            }
            let resp = r.send().await.map_err(|e| format!("{}: {e}", req.url))?;
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            if !status.is_success() {
                return Err(format!(
                    "{}: {status} {}",
                    req.url,
                    text.chars().take(300).collect::<String>()
                ));
            }
            // Langfuse answers 207 with the refused events.
            let refused = serde_json::from_str::<Value>(&text)
                .ok()
                .and_then(|v| v["errors"].as_array().filter(|e| !e.is_empty()).cloned());
            match refused {
                Some(e) => Err(format!(
                    "{}: {} events refused: {}",
                    req.url,
                    e.len(),
                    json!(e)
                )),
                None => Ok(()),
            }
        }
    }
}

/// Sends a run to every service of the flow, and to LangSmith when it traces every flow.
/// Failures are written to the log: they never change the answer of the flow.
pub async fn export(s: AppState, workspace_id: String, analytic: Value, run: Run) {
    let mut jobs = vec![];
    for (provider, conf) in enabled(&analytic) {
        let Some(cred_id) = conf["credentialId"].as_str().filter(|c| !c.is_empty()) else {
            tracing::warn!("analytics {provider}: no credential chosen");
            continue;
        };
        match crate::services::credential_data(&s, &workspace_id, cred_id).await {
            Ok(cred) => jobs.push((provider.to_string(), request(provider, conf, &cred, &run))),
            Err(e) => tracing::warn!("analytics {provider}: {e}"),
        }
    }
    if let Some(env) = &s.cfg.langsmith {
        let flow_has_it = jobs.iter().any(|(p, _)| p == "langSmith");
        if !flow_has_it {
            let r = langsmith(env.api_key.expose(), &env.endpoint, &env.project, &run);
            jobs.push(("langSmith (LANGSMITH_TRACING)".into(), Ok(r)));
        }
    }
    for (provider, req) in jobs {
        let sent = match req {
            Ok(r) => send(r).await,
            Err(e) => Err(e),
        };
        match sent {
            Ok(()) => tracing::debug!("analytics {provider}: trace of {} sent", run.id),
            Err(e) => tracing::warn!("analytics {provider}: {e}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::otlp::tests::{attr_texts, fields, get};
    use super::super::trace::Usage;
    use super::*;

    pub fn run() -> Run {
        let s = 1_766_000_000_000_000_000u64;
        Run {
            id: "0b0c3c1e-8f1a-4f53-9d43-7c1a2b3c4d5e".into(),
            name: "Support".into(),
            flow_id: "f1".into(),
            chat_id: "c1".into(),
            session_id: "c1".into(),
            input: "Hi".into(),
            output: "Hello".into(),
            error: None,
            start: s,
            end: s + 900_000_000,
            steps: vec![
                Step {
                    id: "11111111-2222-4333-8444-555555555555".into(),
                    kind: StepKind::Llm,
                    name: "Agent".into(),
                    input: json!([{"role": "user", "content": "Hi"}]),
                    output: json!("Hello"),
                    start: s + 100_000_000,
                    end: s + 800_000_000,
                    provider: "chatOpenAI".into(),
                    model: "gpt-4o".into(),
                    usage: Some(Usage {
                        input: 3,
                        output: 2,
                        total: 5,
                    }),
                    error: None,
                },
                Step {
                    id: "66666666-7777-4888-8999-aaaaaaaaaaaa".into(),
                    kind: StepKind::Tool,
                    name: "clock".into(),
                    input: json!({"tz": "UTC"}),
                    output: json!("12:00"),
                    start: s + 100_000_000,
                    end: s + 800_000_000,
                    provider: String::new(),
                    model: String::new(),
                    usage: None,
                    error: Some("late".into()),
                },
            ],
        }
    }

    fn body(r: &Request) -> &Value {
        match &r.body {
            Body::Json(v) => v,
            Body::Proto(_) => panic!("JSON expected"),
        }
    }

    #[test]
    fn langsmith_runs_are_nested() {
        let r = langsmith("k", "https://ls.example/", "proj", &run());
        assert_eq!(r.url, "https://ls.example/runs/batch");
        assert_eq!(r.headers, [("x-api-key".to_string(), "k".to_string())]);
        let post = &body(&r)["post"];
        assert_eq!(post[0]["run_type"], "chain");
        assert_eq!(post[0]["session_name"], "proj");
        assert_eq!(post[0]["start_time"], "2025-12-17T19:33:20.000000Z");
        let root = post[0]["dotted_order"].as_str().unwrap();
        assert_eq!(
            root,
            "20251217T193320000000Z0b0c3c1e-8f1a-4f53-9d43-7c1a2b3c4d5e"
        );
        let child = post[1]["dotted_order"].as_str().unwrap();
        assert!(child.starts_with(&format!("{root}.20251217T193320100000Z1111")));
        assert_eq!(post[1]["parent_run_id"], post[0]["id"]);
        assert_eq!(post[1]["inputs"]["messages"][0]["content"], "Hi");
        assert_eq!(post[1]["outputs"]["usage_metadata"]["total_tokens"], 5);
        assert_eq!(post[1]["extra"]["metadata"]["ls_model_name"], "gpt-4o");
        assert_eq!(post[2]["run_type"], "tool");
        assert_eq!(post[2]["error"], "late");
    }

    #[test]
    fn langfuse_batch() {
        let r = langfuse("pk", "sk", "https://lf.example", "v2", &run());
        assert_eq!(r.url, "https://lf.example/api/public/ingestion");
        assert_eq!(r.headers[0].1, "Basic cGs6c2s=");
        let b = &body(&r)["batch"];
        assert_eq!(b[0]["type"], "trace-create");
        assert_eq!(b[0]["body"]["release"], "v2");
        assert_eq!(b[0]["body"]["sessionId"], "c1");
        assert_eq!(b[1]["type"], "generation-create");
        assert_eq!(b[1]["body"]["traceId"], b[0]["body"]["id"]);
        assert_eq!(
            b[1]["body"]["usage"],
            json!({"input": 3, "output": 2, "total": 5, "unit": "TOKENS"})
        );
        assert_eq!(b[2]["type"], "span-create");
        assert_eq!(b[2]["body"]["level"], "ERROR");
        assert_ne!(b[0]["id"], b[1]["id"], "each event has its own id");
    }

    #[test]
    fn lunary_events() {
        let r = lunary("app", "https://lu.example", &run());
        assert_eq!(r.url, "https://lu.example/v1/runs/ingest");
        assert_eq!(r.headers[0].1, "Bearer app");
        let e = body(&r)["events"].as_array().unwrap().clone();
        let kinds: Vec<String> = e
            .iter()
            .map(|x| {
                format!(
                    "{}:{}",
                    x["type"].as_str().unwrap(),
                    x["event"].as_str().unwrap()
                )
            })
            .collect();
        assert_eq!(
            kinds,
            [
                "chain:start",
                "llm:start",
                "llm:end",
                "tool:start",
                "tool:error",
                "chain:end"
            ]
        );
        assert_eq!(e[1]["name"], "gpt-4o");
        assert_eq!(e[2]["tokensUsage"], json!({"prompt": 3, "completion": 2}));
        assert_eq!(e[4]["error"]["message"], "late");
    }

    #[test]
    fn langwatch_spans() {
        let r = langwatch("key", "https://lw.example", &run());
        assert_eq!(r.url, "https://lw.example/api/collector");
        assert_eq!(
            r.headers[0],
            ("x-auth-token".to_string(), "key".to_string())
        );
        let b = body(&r);
        let spans = b["spans"].as_array().unwrap();
        assert_eq!(spans[1]["parent_id"], spans[0]["span_id"]);
        assert_eq!(spans[1]["type"], "llm");
        assert_eq!(spans[1]["timestamps"]["started_at"], 1_766_000_000_100u64);
        assert_eq!(spans[1]["metrics"]["prompt_tokens"], 3);
        assert_eq!(spans[2]["error"]["message"], "late");
        assert_eq!(b["metadata"]["thread_id"], "c1");
    }

    #[test]
    fn openinference_spans() {
        let r = phoenix("k", "https://px.example/v1/traces/", "proj", &run());
        assert_eq!(r.url, "https://px.example/v1/traces");
        let Body::Proto(pb) = &r.body else { panic!() };
        let rs = fields(get(&fields(pb), 1)[0].bytes());
        let resource = fields(get(&rs, 1)[0].bytes());
        assert_eq!(
            attr_texts(&resource, 1),
            [
                "service.name=proj",
                "service.version=1.0.0",
                "openinference.project.name=proj"
            ]
        );
        let ss = fields(get(&rs, 2)[0].bytes());
        let spans: Vec<_> = get(&ss, 2).iter().map(|s| fields(s.bytes())).collect();
        assert_eq!(spans.len(), 3);
        assert_eq!(
            get(&spans[1], 4)[0].bytes(),
            get(&spans[0], 2)[0].bytes(),
            "child of the run"
        );
        let llm = attr_texts(&spans[1], 9);
        for want in [
            "openinference.span.kind=LLM",
            "llm.model_name=gpt-4o",
            "llm.input_messages.0.message.content=Hi",
            "llm.token_count.total=5",
        ] {
            assert!(llm.contains(&want.to_string()), "{want} in {llm:?}");
        }
        assert!(attr_texts(&spans[2], 9).contains(&"tool.name=clock".to_string()));
        let a = arize("k", "space", "https://otlp.arize.com", "proj", &run());
        assert_eq!(a.url, "https://otlp.arize.com/v1/traces");
        assert!(
            a.headers
                .contains(&("space_id".to_string(), "space".to_string()))
        );
        let o = opik("k", "https://op.example/api", "team", "p", &run());
        assert_eq!(o.url, "https://op.example/api/v1/private/otel/v1/traces");
        assert!(
            o.headers
                .contains(&("Comet-Workspace".to_string(), "team".to_string()))
        );
    }

    #[test]
    fn settings_choose_the_services() {
        let analytic = json!({"langSmith": {"status": true, "credentialId": "c"}, "lunary": {"status": false}, "opik": {"status": "true"}});
        let on: Vec<&str> = enabled(&analytic).iter().map(|e| e.0).collect();
        assert_eq!(on, ["langSmith", "opik"]);
        let cred: Map<String, Value> =
            serde_json::from_value(json!({"langSmithApiKey": "k"})).unwrap();
        let r = request("langSmith", &json!({}), &cred, &run()).unwrap();
        assert_eq!(r.url, "https://api.smith.langchain.com/runs/batch");
        assert_eq!(body(&r)["post"][0]["session_name"], "default");
        assert_eq!(
            request("langFuse", &json!({}), &cred, &run()).unwrap_err(),
            "the credential has no langFusePublicKey"
        );
    }
}
