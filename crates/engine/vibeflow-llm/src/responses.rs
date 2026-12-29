//! OpenAI Responses API (`POST /responses`), used when an agent has tools that OpenAI runs itself:
//! web search, code interpreter, image generation.
//!
//! The files that the code interpreter makes stay a few minutes in its container: those that the
//! answer quotes are downloaded at once.

use crate::openai::{OpenAiCompatible, parse_arguments};
use crate::sse::{for_each_line, sse_data};
use crate::{
    BuiltInUse, ChatMessage, ChatRequest, ChatResponse, DeltaCallback, LlmError, ProducedFile,
    Role, StreamDelta, ToolCall, Usage, http_client, provider_error,
};
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

/// Tools of the setting « OpenAI Built-in Tools ».
pub const BUILT_IN: &[&str] = &["web_search_preview", "code_interpreter", "image_generation"];

/// Largest file taken from a container.
const MAX_FILE: usize = 50 * 1024 * 1024;

/// Replaces the links to the container (`[text](sandbox:/mnt/data/a.csv)`), which open nowhere, by
/// their text: the file itself goes with the message. Works on a text that arrives in pieces.
#[derive(Default)]
struct SandboxLinks {
    held: String,
}

impl SandboxLinks {
    const TARGET: &'static str = "](sandbox:";
    /// A longer text between brackets is not a link.
    const MAX: usize = 2000;

    fn push(&mut self, piece: &str) -> String {
        self.held.push_str(piece);
        let mut out = String::new();
        while let Some(start) = self.held.find('[') {
            out.push_str(&self.held[..start]);
            self.held.drain(..start);
            let Some(close) = self.held.find(']') else {
                if self.held.len() > Self::MAX {
                    out.push_str(&std::mem::take(&mut self.held));
                }
                return out;
            };
            let after = &self.held[close..];
            if after.starts_with(Self::TARGET) {
                let Some(end) = after.find(')') else {
                    return out;
                };
                out.push_str(&self.held[1..close]);
                self.held.drain(..close + end + 1);
            } else if Self::TARGET.starts_with(after) {
                return out;
            } else {
                // Another link, or simple brackets.
                out.push('[');
                self.held.drain(..1);
            }
        }
        out.push_str(&std::mem::take(&mut self.held));
        out
    }

    fn end(self) -> String {
        self.held
    }
}

fn input_items(m: &ChatMessage) -> Vec<Value> {
    match m.role {
        Role::Tool => vec![json!({
            "type": "function_call_output", "call_id": m.tool_call_id.clone().unwrap_or_default(), "output": m.content,
        })],
        // The answer as it was received: a model that reasons needs its own items back.
        Role::Assistant if !m.provider_items.is_empty() => m.provider_items.clone(),
        Role::Assistant => {
            let mut out = vec![];
            if !m.content.is_empty() {
                out.push(json!({"role": "assistant", "content": m.content}));
            }
            out.extend(m.tool_calls.iter().map(|c| {
                json!({"type": "function_call", "call_id": c.id, "name": c.name, "arguments": c.arguments.to_string()})
            }));
            out
        }
        Role::System | Role::User if m.images.is_empty() => {
            vec![json!({"role": m.role.as_str(), "content": m.content})]
        }
        Role::System | Role::User => {
            let mut parts = vec![];
            if !m.content.trim().is_empty() {
                parts.push(json!({"type": "input_text", "text": m.content}));
            }
            for i in &m.images {
                let url = match (&i.data, &i.url) {
                    (Some(d), _) => format!("data:{};base64,{d}", i.mime),
                    (None, Some(u)) => u.clone(),
                    _ => continue,
                };
                parts.push(json!({"type": "input_image", "image_url": url, "detail": "auto"}));
            }
            vec![json!({"role": m.role.as_str(), "content": parts})]
        }
    }
}

fn build_body(m: &OpenAiCompatible, req: &ChatRequest) -> Value {
    let mut tools: Vec<Value> = req
        .built_in
        .iter()
        .map(|t| match t.as_str() {
            "code_interpreter" => json!({"type": t, "container": {"type": "auto"}}),
            _ => json!({"type": t}),
        })
        .collect();
    tools.extend(req.tools.iter().map(|t| {
        json!({"type": "function", "name": t.name, "description": t.description, "parameters": t.parameters, "strict": false})
    }));
    let input: Vec<Value> = req.messages.iter().flat_map(input_items).collect();
    let mut body = json!({"model": m.model, "input": input, "tools": tools, "stream": req.stream});
    if req.built_in.iter().any(|t| t == "code_interpreter") {
        body["include"] = json!(["code_interpreter_call.outputs"]);
    }
    if let Some(t) = m.temperature {
        body["temperature"] = json!(t);
    }
    if let Some(t) = m.max_tokens {
        body["max_output_tokens"] = json!(t);
    }
    if let Some(p) = m.top_p {
        body["top_p"] = json!(p);
    }
    body
}

/// What a tool of OpenAI did, for the list of the used tools.
fn built_in_use(item: &Value) -> Option<BuiltInUse> {
    let status = item["status"].as_str().unwrap_or("completed");
    let done = |ok: &str| match status {
        "completed" => ok.to_string(),
        other => other.to_string(),
    };
    let (tool, input, output) = match item["type"].as_str()? {
        "code_interpreter_call" => {
            let logs: Vec<&str> = (item["outputs"].as_array().into_iter().flatten())
                .filter_map(|o| o["logs"].as_str())
                .collect();
            let logs = logs.concat();
            let out = if logs.trim().is_empty() {
                "Success"
            } else {
                logs.trim_end()
            };
            ("code_interpreter", item["code"].clone(), done(out))
        }
        "web_search_call" => (
            "web_search_preview",
            item["action"].clone(),
            done("Success"),
        ),
        "image_generation_call" => {
            let mut input = json!({"prompt": item["revised_prompt"]});
            for k in ["size", "quality", "output_format"] {
                if item[k].is_string() {
                    input[k] = item[k].clone();
                }
            }
            // The state may stay « generating » with a complete picture.
            let out = if item["result"].is_string() {
                "Image generated and saved".into()
            } else {
                done("No image")
            };
            ("image_generation", input, out)
        }
        _ => return None,
    };
    Some(BuiltInUse {
        tool: tool.into(),
        input,
        output,
    })
}

fn failure(v: &Value) -> LlmError {
    let message = v["message"]
        .as_str()
        .or_else(|| v.pointer("/response/error/message")?.as_str())
        .or_else(|| v.pointer("/error/message")?.as_str())
        .unwrap_or("The provider did not finish the answer");
    LlmError::Provider {
        status: 500,
        message: message.into(),
    }
}

fn authorized(m: &OpenAiCompatible, mut rb: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
    if let Some(k) = m.api_key.as_ref().filter(|k| !k.is_empty()) {
        rb = rb.bearer_auth(k);
    }
    for (k, v) in &m.extra_headers {
        rb = rb.header(k, v);
    }
    if let Some(ms) = m.timeout_ms {
        rb = rb.timeout(std::time::Duration::from_millis(ms));
    }
    rb
}

/// Content of a file of a container.
async fn container_file(m: &OpenAiCompatible, note: &Value) -> Result<Vec<u8>, LlmError> {
    let id = |k: &str| {
        note[k]
            .as_str()
            // The two identifiers go in the address.
            .filter(|s| {
                !s.is_empty()
                    && s.chars()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
            })
            .ok_or_else(|| LlmError::InvalidResponse(format!("citation without {k}")))
    };
    let url = format!(
        "{}/containers/{}/files/{}/content",
        m.base_url,
        id("container_id")?,
        id("file_id")?
    );
    let mut resp = authorized(m, http_client().get(url)).send().await?;
    if !resp.status().is_success() {
        return Err(provider_error(resp).await);
    }
    let mut data = vec![];
    while let Some(chunk) = resp.chunk().await? {
        data.extend_from_slice(&chunk);
        if data.len() > MAX_FILE {
            return Err(LlmError::InvalidResponse("larger than 50 MB".into()));
        }
    }
    Ok(data)
}

/// Files quoted by the answer and pictures that were generated.
async fn files(m: &OpenAiCompatible, output: &[Value]) -> Vec<ProducedFile> {
    let mut out: Vec<ProducedFile> = vec![];
    let mut seen = vec![];
    for item in output {
        if let Some(b64) = item["result"]
            .as_str()
            .filter(|_| item["type"] == "image_generation_call")
        {
            use base64::Engine;
            let ext = item["output_format"].as_str().unwrap_or("png");
            let data = base64::engine::general_purpose::STANDARD.decode(b64);
            out.push(ProducedFile {
                name: format!("generated_image.{ext}"),
                data: data.map_err(|e| e.to_string()),
            });
        }
        let parts = item["content"].as_array().into_iter().flatten();
        for note in parts.flat_map(|p| p["annotations"].as_array().into_iter().flatten()) {
            // The same file may be quoted several times.
            if note["type"] != "container_file_citation" || seen.contains(&&note["file_id"]) {
                continue;
            }
            seen.push(&note["file_id"]);
            out.push(ProducedFile {
                name: note["filename"].as_str().unwrap_or("file").into(),
                data: container_file(m, note).await.map_err(|e| e.to_string()),
            });
        }
    }
    out
}

pub(crate) async fn chat(
    m: &OpenAiCompatible,
    req: ChatRequest,
    on_delta: DeltaCallback<'_>,
    cancel: &CancellationToken,
) -> Result<ChatResponse, LlmError> {
    let rb = authorized(m, http_client().post(format!("{}/responses", m.base_url)));
    let rb = rb.json(&build_body(m, &req));
    let resp = tokio::select! {
        () = cancel.cancelled() => return Err(LlmError::Aborted),
        r = rb.send() => r?,
    };
    if !resp.status().is_success() {
        return Err(provider_error(resp).await);
    }
    let mut out = ChatResponse {
        model: m.model.clone(),
        ..Default::default()
    };
    let mut reasoning = String::new();
    let answer = if req.stream {
        let mut links = SandboxLinks::default();
        let mut last = None;
        for_each_line(resp, cancel, |line| {
            let Some(v) = sse_data(line).and_then(|d| serde_json::from_str::<Value>(d).ok()) else {
                return Ok(true);
            };
            let delta = v["delta"].as_str().unwrap_or("");
            match v["type"].as_str().unwrap_or("") {
                "response.output_text.delta" | "response.refusal.delta" => {
                    let t = links.push(delta);
                    if !t.is_empty() {
                        out.content.push_str(&t);
                        on_delta(StreamDelta::Token(t));
                    }
                }
                "response.reasoning_summary_text.delta" => {
                    reasoning.push_str(delta);
                    on_delta(StreamDelta::Thinking(delta.into()));
                }
                // « incomplete »: the limit of tokens was reached, the text is kept.
                "response.completed" | "response.incomplete" => {
                    last = Some(v["response"].clone());
                    return Ok(false);
                }
                "response.failed" | "error" => return Err(failure(&v)),
                _ => {}
            }
            Ok(true)
        })
        .await?;
        let rest = links.end();
        if !rest.is_empty() {
            out.content.push_str(&rest);
            on_delta(StreamDelta::Token(rest));
        }
        last.ok_or_else(|| LlmError::Network("the answer was interrupted".into()))?
    } else {
        let v: Value = resp.json().await?;
        if v["status"] == "failed" {
            return Err(failure(&v));
        }
        v
    };
    let output = answer["output"].as_array().cloned().unwrap_or_default();
    let texts = |item: &Value, list: &str| -> String {
        (item[list].as_array().into_iter().flatten())
            .filter_map(|p| p["text"].as_str().or_else(|| p["refusal"].as_str()))
            .collect()
    };
    for item in &output {
        match item["type"].as_str().unwrap_or("") {
            "message" if !req.stream => {
                let mut links = SandboxLinks::default();
                out.content.push_str(&links.push(&texts(item, "content")));
                out.content.push_str(&links.end());
            }
            "reasoning" if !req.stream => reasoning.push_str(&texts(item, "summary")),
            "function_call" => out.tool_calls.push(ToolCall {
                id: item["call_id"].as_str().unwrap_or_default().into(),
                name: item["name"].as_str().unwrap_or_default().into(),
                arguments: parse_arguments(item["arguments"].as_str().unwrap_or("")),
            }),
            _ => out.built_in_uses.extend(built_in_use(item)),
        }
    }
    out.files = tokio::select! {
        () = cancel.cancelled() => return Err(LlmError::Aborted),
        f = files(m, &output) => f,
    };
    out.reasoning = (!reasoning.is_empty()).then_some(reasoning);
    if let Some(name) = answer["model"].as_str() {
        out.model = name.into();
    }
    let count = |k: &str| answer["usage"][k].as_u64();
    if let (Some(i), Some(o)) = (count("input_tokens"), count("output_tokens")) {
        out.usage = Some(Usage {
            input_tokens: i,
            output_tokens: o,
            total_tokens: count("total_tokens").unwrap_or(i + o),
        });
    }
    if !out.tool_calls.is_empty() {
        out.provider_items = output;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_to_the_container_become_text() {
        let text =
            "See [the table](sandbox:/mnt/data/a.csv), [a page](https://x.y), [1], a[0] and [end";
        let expected = "See the table, [a page](https://x.y), [1], a[0] and [end";
        for size in 1..text.len() {
            let mut l = SandboxLinks::default();
            let mut out = String::new();
            for c in text.as_bytes().chunks(size) {
                out.push_str(&l.push(std::str::from_utf8(c).unwrap()));
            }
            out.push_str(&l.end());
            assert_eq!(out, expected, "pieces of {size}");
        }
        // Ordinary text does not wait.
        assert_eq!(SandboxLinks::default().push("a[0] b"), "a[0] b");
    }

    type Seen = std::sync::Arc<std::sync::Mutex<Vec<(String, Value)>>>;

    /// Local service that answers `answer` to `/responses` and gives one file of a container.
    async fn service(answer: String) -> (OpenAiCompatible, Seen) {
        use axum::{body::to_bytes, extract::Request, http::StatusCode, response::IntoResponse};
        let seen = Seen::default();
        let log = seen.clone();
        let app = axum::Router::new().fallback(move |req: Request| {
            let (log, answer) = (log.clone(), answer.clone());
            async move {
                let path = req.uri().path().to_string();
                assert_eq!(req.headers()["authorization"], "Bearer k");
                let body = to_bytes(req.into_body(), 1 << 20).await.unwrap();
                let body = serde_json::from_slice(&body).unwrap_or_default();
                log.lock().unwrap().push((path.clone(), body));
                match path.as_str() {
                    "/responses" => answer.into_response(),
                    "/containers/cntr_1/files/cfile_1/content" => "a,b\n1,2\n".into_response(),
                    _ => (
                        StatusCode::NOT_FOUND,
                        "{\"error\":{\"message\":\"expired\"}}",
                    )
                        .into_response(),
                }
            }
        });
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", l.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
        let m = OpenAiCompatible {
            base_url: url,
            api_key: Some("k".into()),
            model: "gpt-x".into(),
            max_tokens: Some(50),
            ..Default::default()
        };
        (m, seen)
    }

    fn cite(file: &str, name: &str) -> Value {
        json!({"type": "container_file_citation", "container_id": "cntr_1", "file_id": file, "filename": name})
    }

    fn output() -> Value {
        json!([
            {"type": "reasoning", "summary": [{"type": "summary_text", "text": "Hm"}]},
            {"type": "web_search_call", "status": "completed", "action": {"type": "search", "query": "krill"}},
            {"type": "code_interpreter_call", "status": "completed", "code": "print(3)", "outputs": [{"type": "logs", "logs": "3\n"}]},
            {"type": "image_generation_call", "status": "completed", "result": "QUJD", "revised_prompt": "a cat", "output_format": "webp", "size": "1024x1024"},
            {"type": "message", "content": [{"type": "output_text", "text": "See [the table](sandbox:/mnt/data/t.csv).",
                "annotations": [cite("cfile_1", "t.csv"), cite("cfile_1", "t.csv"), cite("cfile_2", "gone.csv"), cite("../x", "bad.csv")]}]},
        ])
    }

    fn request(stream: bool) -> ChatRequest {
        ChatRequest {
            messages: vec![ChatMessage::system("Be brief"), ChatMessage::user("go")],
            built_in: BUILT_IN.iter().map(|t| t.to_string()).collect(),
            stream,
            ..Default::default()
        }
    }

    fn check(r: &ChatResponse) {
        assert_eq!(r.content, "See the table.");
        assert_eq!(r.reasoning.as_deref(), Some("Hm"));
        assert_eq!(r.usage.as_ref().unwrap().total_tokens, 9);
        let uses: Vec<_> = (r.built_in_uses.iter())
            .map(|u| (u.tool.as_str(), u.output.as_str()))
            .collect();
        assert_eq!(
            uses,
            [
                ("web_search_preview", "Success"),
                ("code_interpreter", "3"),
                ("image_generation", "Image generated and saved")
            ]
        );
        assert_eq!(r.built_in_uses[1].input, "print(3)");
        assert_eq!(r.built_in_uses[2].input["prompt"], "a cat");
        let files: Vec<_> = r.files.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(
            files,
            ["generated_image.webp", "t.csv", "gone.csv", "bad.csv"]
        );
        assert_eq!(r.files[0].data, Ok(b"ABC".to_vec()));
        assert_eq!(r.files[1].data, Ok(b"a,b\n1,2\n".to_vec()));
        assert!(r.files[2].data.as_ref().unwrap_err().contains("expired"));
        assert!(r.files[3].data.is_err());
        assert!(r.provider_items.is_empty());
    }

    #[tokio::test]
    async fn answers_with_files_and_pictures() {
        let usage = json!({"input_tokens": 4, "output_tokens": 5, "total_tokens": 9});
        let whole =
            json!({"status": "completed", "model": "gpt-x-1", "output": output(), "usage": usage});
        let cancel = CancellationToken::new();

        let (m, seen) = service(whole.to_string()).await;
        let r = chat(&m, request(false), &mut |_| {}, &cancel)
            .await
            .unwrap();
        check(&r);
        assert_eq!(r.model, "gpt-x-1");
        let sent = seen.lock().unwrap().clone();
        let body = &sent[0].1;
        assert_eq!(body["max_output_tokens"], 50);
        assert_eq!(body["include"], json!(["code_interpreter_call.outputs"]));
        assert_eq!(
            body["input"][0],
            json!({"role": "system", "content": "Be brief"})
        );
        assert_eq!(
            body["tools"],
            json!([
                {"type": "web_search_preview"},
                {"type": "code_interpreter", "container": {"type": "auto"}},
                {"type": "image_generation"}
            ])
        );
        // The identifier that is not one never became an address.
        assert_eq!(sent.len(), 3);

        let events = [
            json!({"type": "response.reasoning_summary_text.delta", "delta": "Hm"}),
            json!({"type": "response.output_text.delta", "delta": "See [the ta"}),
            json!({"type": "response.output_text.delta", "delta": "ble](sandbox:/mnt/da"}),
            json!({"type": "response.output_text.delta", "delta": "ta/t.csv)."}),
            json!({"type": "response.completed", "response": whole}),
        ];
        let sse = |e: &[Value]| -> String { e.iter().map(|e| format!("data: {e}\n\n")).collect() };
        let (m, _) = service(sse(&events)).await;
        let mut shown = String::new();
        let mut on = |d| {
            if let StreamDelta::Token(t) = d {
                shown.push_str(&t);
            }
        };
        check(&chat(&m, request(true), &mut on, &cancel).await.unwrap());
        assert_eq!(shown, "See the table.");

        // A stream cut before its end is an error, not a short answer.
        let (m, _) = service(sse(&events[..3])).await;
        let r = chat(&m, request(true), &mut |_| {}, &cancel).await;
        assert!(r.unwrap_err().to_string().contains("interrupted"));
        let failed =
            json!({"type": "response.failed", "response": {"error": {"message": "no quota"}}});
        let (m, _) = service(sse(&[failed])).await;
        let r = chat(&m, request(true), &mut |_| {}, &cancel).await;
        assert!(r.unwrap_err().to_string().contains("no quota"));
    }

    #[tokio::test]
    async fn functions_are_called_with_the_items_of_the_model() {
        let items = json!([
            {"type": "reasoning", "id": "rs_1", "summary": []},
            {"type": "function_call", "id": "fc_1", "call_id": "c1", "name": "add", "arguments": "{\"a\":1}"},
        ]);
        let (m, seen) = service(json!({"status": "completed", "output": items}).to_string()).await;
        let mut req = request(false);
        req.tools = vec![crate::ToolSpec {
            name: "add".into(),
            description: "Adds".into(),
            parameters: json!({"type": "object"}),
        }];
        let cancel = CancellationToken::new();
        let r = chat(&m, req.clone(), &mut |_| {}, &cancel).await.unwrap();
        assert_eq!(r.tool_calls[0].id, "c1");
        assert_eq!(r.tool_calls[0].arguments, json!({"a": 1}));
        let mut answer = ChatMessage::assistant("");
        answer.tool_calls = r.tool_calls;
        answer.provider_items = r.provider_items;
        // An approval by a person keeps the conversation as JSON meanwhile.
        let answer = serde_json::from_value(json!(answer)).unwrap();
        req.messages
            .extend([answer, ChatMessage::tool_result("c1", "add", "2")]);
        chat(&m, req, &mut |_| {}, &cancel).await.unwrap();
        let sent = seen.lock().unwrap()[1].1.clone();
        assert_eq!(sent["tools"][3]["name"], "add");
        assert_eq!(sent["input"][2], items[0]);
        assert_eq!(sent["input"][3], items[1]);
        assert_eq!(
            sent["input"][4],
            json!({"type": "function_call_output", "call_id": "c1", "output": "2"})
        );
    }
}
