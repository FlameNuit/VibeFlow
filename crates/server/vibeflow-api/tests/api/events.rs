//! Events of the streams (`STREAMING_SSE_EVENEMENTS.md` §3): the name and the JSON of each one, and
//! the files that the tools of OpenAI make, against a local service.

use super::mail::{agent, credential};
use super::*;
use futures::StreamExt;
use std::collections::BTreeSet;

/// Events of the original that come from the engines that VibeFlow removes (assistants,
/// chatflows, agents V1). An agentflow opens its answer with `agentFlowEvent`.
const REMOVED: [&str; 4] = ["start", "tool", "agentReasoning", "nextAgent"];

/// Checks the JSON of every event of a stream and returns their names.
fn check(stream: &str, seen: &mut BTreeSet<String>) -> Vec<Value> {
    let has = |v: &Value, keys: &[&str]| keys.iter().all(|k| !v[*k].is_null());
    let every = |v: &Value, keys: &[&str]| {
        let l = v.as_array().map(Vec::as_slice).unwrap_or_default();
        !l.is_empty() && l.iter().all(|x| has(x, keys))
    };
    let mut all = vec![];
    for block in stream
        .split("\n\n")
        .filter(|b| !b.is_empty() && !b.starts_with(':'))
    {
        let (first, data) = block
            .split_once("\ndata:")
            .unwrap_or_else(|| panic!("{block}"));
        let e: Value = serde_json::from_str(data.trim_start()).unwrap();
        let (name, d) = (e["event"].as_str().unwrap(), &e["data"]);
        assert!(
            first == "message:" || first == format!("event: {name}"),
            "{block}"
        );
        let good = match name {
            "token" | "error" => d.is_string(),
            "thinking" => {
                // Pieces without a duration, then an empty one with it.
                d.is_string() && e["duration"].is_u64() == (d == "")
            }
            "end" | "abort" => d == "[DONE]",
            "sourceDocuments" => every(d, &["pageContent", "metadata"]),
            "artifacts" => every(d, &["type", "data"]),
            "usedTools" | "calledTools" => every(d, &["tool", "toolInput", "toolOutput"]),
            "fileAnnotations" => every(d, &["filePath", "fileName"]),
            "agentFlowEvent" => ["INPROGRESS", "FINISHED", "ERROR", "STOPPED", "TERMINATED"]
                .iter()
                .any(|s| d == s),
            "agentFlowExecutedData" => every(
                d,
                &["nodeId", "nodeLabel", "data", "status", "previousNodeIds"],
            ),
            "nextAgentFlow" => has(d, &["nodeId", "nodeLabel", "status"]),
            "action" => has(d, &["id", "mapping", "elements", "data"]),
            "metadata" => has(d, &["chatId"]) && !d["followUpPrompts"].is_array(),
            "usageMetadata" => has(d, &["input_tokens", "output_tokens", "total_tokens"]),
            "tts_start" => has(d, &["chatMessageId", "format"]),
            "tts_data" => has(d, &["chatMessageId", "audioChunk"]),
            "tts_end" | "tts_abort" => has(d, &["chatMessageId"]),
            "executionEnd" => has(d, &["chatId"]),
            "listenerReady" => has(d, &["listenerId", "replicaId"]),
            _ => false,
        };
        assert!(good, "{e}");
        let extra = |k: &&String| !["event", "data", "duration"].contains(&k.as_str());
        assert!(e.as_object().unwrap().keys().find(extra).is_none(), "{e}");
        seen.insert(name.into());
        all.push(e);
    }
    all
}

/// OpenAI: a function first, then an answer with a picture and a file of its container.
async fn openai() -> String {
    let app = Router::new().fallback(move |req: Request<Body>| async move {
        let (p, body) = req.into_parts();
        assert_eq!(p.headers["authorization"], "Bearer sk-test");
        if p.uri.path() == "/v1/containers/cntr_1/files/cfile_1/content" {
            return "a,b\n1,2\n".to_string();
        }
        assert_eq!(p.uri.path(), "/v1/responses");
        let body: Value = serde_json::from_slice(&to_bytes(body, 1 << 20).await.unwrap()).unwrap();
        assert_eq!(body["tools"][0]["type"], "code_interpreter");
        let input = body["input"].as_array().unwrap();
        let answered = input.iter().any(|i| i["type"] == "function_call_output");
        let usage = json!({"input_tokens": 1, "output_tokens": 2, "total_tokens": 3});
        let output = if answered {
            assert!(input.iter().any(|i| i["type"] == "reasoning"));
            json!([
                {"type": "code_interpreter_call", "status": "completed", "code": "print(1)", "outputs": null},
                {"type": "message", "content": [{"type": "output_text", "text": "See [the table](sandbox:/mnt/data/t.csv).", "annotations": [
                    {"type": "container_file_citation", "container_id": "cntr_1", "file_id": "cfile_1", "filename": "t.csv"}]}]},
                {"type": "image_generation_call", "status": "completed", "result": "iVBORw0KGgo=", "output_format": "png"},
            ])
        } else {
            json!([
                {"type": "reasoning", "id": "rs_1", "summary": []},
                {"type": "function_call", "id": "fc_1", "call_id": "c1", "name": "calculator", "arguments": "{\"input\":\"6*7\"}"},
            ])
        };
        let done = json!({"status": "completed", "model": "gpt-x", "output": output, "usage": usage});
        if body["stream"] != true {
            return done.to_string();
        }
        let mut events = vec![json!({"type": "response.reasoning_summary_text.delta", "delta": "Hm"})];
        if answered {
            for t in ["See [the ", "table](sandbox:/mnt", "/data/t.csv)."] {
                events.push(json!({"type": "response.output_text.delta", "delta": t}));
            }
        }
        events.push(json!({"type": "response.completed", "response": done}));
        events.iter().map(|e| format!("data: {e}\n\n")).collect()
    });
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/v1", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    url
}

async fn openai_agent(a: &App, approval: bool) -> Value {
    let key = credential(a, "openAIApi", json!({"openAIApiKey": "sk-test"})).await;
    agent(json!({
        "agentModel": "chatOpenAI",
        "agentModelConfig": {"credential": key, "FLOWISE_CREDENTIAL_ID": key, "modelName": "gpt-x", "basepath": openai().await, "streaming": true},
        "agentToolsBuiltInOpenAI": "[\"code_interpreter\",\"image_generation\"]",
        "agentTools": [{"agentSelectedTool": "calculator", "agentSelectedToolConfig": {"agentSelectedTool": "calculator"}, "agentSelectedToolRequiresHumanInput": approval}],
    }))
}

async fn ask(a: &App, flow: &str, body: Value) -> Resp {
    let r = a
        .req(Method::POST, &format!("/internal-prediction/{flow}"), body)
        .await;
    assert_eq!(r.status, 200, "{}", r.text);
    r
}

/// File quoted by an answer, as the chat asks for it: without a session.
async fn download(a: &App, flow: &str, chat: &str, name: &str) -> Resp {
    let b = json!({"chatflowId": flow, "chatId": chat, "fileName": name});
    let r = Request::post("/api/v1/openai-assistants-file/download")
        .header(header::HOST, "127.0.0.1:3011")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(b.to_string()));
    call(&a.router, r.unwrap()).await
}

#[tokio::test]
async fn files_made_by_openai_are_downloaded() {
    let a = App::new().await;
    let data = openai_agent(&a, false).await;
    let id = a.flow(data).await;
    let notes = json!([{"filePath": "FILE-STORAGE::t.csv", "fileName": "t.csv"}]);
    let v = ask(&a, &id, json!({"question": "go", "chatId": "c1"}))
        .await
        .json();
    assert_eq!(v["text"], "See the table.", "{v}");
    assert_eq!(v["fileAnnotations"], notes, "{v}");
    assert_eq!(
        v["artifacts"],
        json!([{"type": "png", "data": "FILE-STORAGE::generated_image.png"}])
    );
    let tools: Vec<&str> = (v["usedTools"].as_array().unwrap().iter())
        .map(|t| t["tool"].as_str().unwrap())
        .collect();
    assert_eq!(
        tools,
        ["calculator", "code_interpreter", "image_generation"]
    );
    let r = download(&a, &id, "c1", "t.csv").await;
    assert_eq!((r.status.as_u16(), r.text.as_str()), (200, "a,b\n1,2\n"));
    assert!(
        r.headers[header::CONTENT_DISPOSITION]
            .to_str()
            .unwrap()
            .contains("t.csv")
    );
    assert_eq!(download(&a, &id, "c2", "t.csv").await.status, 404);
    assert_eq!(download(&a, &id, "c1", "../t.csv").await.status, 400);
    // The history shows them again.
    let kept = a.get(&format!("/chatmessage/{id}?chatId=c1")).await;
    assert_eq!(
        kept.as_array().unwrap().last().unwrap()["fileAnnotations"],
        notes
    );

    // Through another agentflow: its own copy, and the same lists.
    let parent = json!({"nodes": [
        node("startAgentflow_0", "Start", chat_start()),
        node("executeFlowAgentflow_0", "Sub", json!({"executeFlowSelectedFlow": id, "executeFlowInput": "{{question}}", "executeFlowReturnResponseAs": "userMessage"})),
    ], "edges": [edge("startAgentflow_0", "executeFlowAgentflow_0")]});
    let parent = a.flow(parent).await;
    let v = ask(&a, &parent, json!({"question": "go", "chatId": "c3"}))
        .await
        .json();
    assert_eq!(v["fileAnnotations"], notes, "{v}");
    assert_eq!(v["usedTools"].as_array().map(Vec::len), Some(3));
    assert_eq!(
        download(&a, &parent, "c3", "t.csv").await.text,
        "a,b\n1,2\n"
    );

    // An approval in the middle keeps the items of the model.
    let data = openai_agent(&a, true).await;
    let id = a.flow(data).await;
    let v = ask(&a, &id, json!({"question": "go", "chatId": "c4"}))
        .await
        .json();
    let yes =
        json!({"type": "proceed", "startNodeId": v["action"]["data"]["nodeId"], "feedback": ""});
    let v = ask(
        &a,
        &id,
        json!({"question": "", "chatId": "c4", "humanInput": yes}),
    )
    .await
    .json();
    assert_eq!(v["fileAnnotations"], notes, "{v}");
}

#[tokio::test]
async fn every_event_has_the_shape_of_the_original() {
    let a = App::new().await;
    let mut seen = BTreeSet::new();
    let live = |q: &str, chat: &str| json!({"question": q, "chatId": chat, "streaming": true});

    // thinking, calledTools, usedTools, artifacts, fileAnnotations, usageMetadata…
    let data = openai_agent(&a, false).await;
    let id = a.flow(data).await;
    let l = check(&ask(&a, &id, live("go", "c1")).await.text, &mut seen);
    let shown: String = (l.iter().filter(|e| e["event"] == "token"))
        .map(|e| e["data"].as_str().unwrap())
        .collect();
    assert_eq!(shown, "See the table.");
    let called = l.iter().find(|e| e["event"] == "calledTools").unwrap();
    assert_eq!(
        called["data"],
        json!([{"tool": "calculator", "toolInput": {"input": "6*7"}, "toolOutput": ""}])
    );

    // sourceDocuments
    let store = json!({"name": "Docs", "pipelineVersion": 1});
    let store = a.ok(Method::POST, "/document-store/store", store).await;
    let sid = store["id"].as_str().unwrap();
    let l = json!({"storeId": sid, "loaderId": "plainText", "loaderConfig": {"text": "Whales eat krill."}, "splitterId": "", "splitterConfig": {}});
    let l = a.ok(Method::POST, "/document-store/loader/save", l).await;
    let path = format!(
        "/document-store/loader/process/{}",
        l["id"].as_str().unwrap()
    );
    a.ok(Method::POST, &path, json!({"storeId": sid})).await;
    let conf = json!({"storeId": sid, "embeddingName": "vibeflowMockEmbeddings", "embeddingConfig": {}, "vectorStoreName": "vibeflowVectorStore", "vectorStoreConfig": {}});
    a.ok(Method::POST, "/document-store/vectorstore/insert", conf)
        .await;
    let data = agent(
        json!({"agentKnowledgeDocumentStores": [{"documentStore": format!("{sid}:Docs"), "docStoreDescription": "Facts", "returnSourceDocuments": true}]}),
    );
    let id = a.flow(data).await;
    check(
        &ask(&a, &id, live("use tool search_Docs krill", "c2"))
            .await
            .text,
        &mut seen,
    );

    // action
    let tool = json!({"agentTools": [{"agentSelectedTool": "calculator", "agentSelectedToolConfig": {"agentSelectedTool": "calculator"}, "agentSelectedToolRequiresHumanInput": true}]});
    let id = a.flow(agent(tool)).await;
    check(
        &ask(&a, &id, live("use tool calculator 1+1", "c3"))
            .await
            .text,
        &mut seen,
    );

    // error
    let id = a.flow(chat_flow("FAIL", 0, chat_start())).await;
    check(&ask(&a, &id, live("Hi", "c4")).await.text, &mut seen);

    // abort
    let id = a
        .flow(chat_flow(&"mot ".repeat(200), 100, chat_start()))
        .await;
    let stop = async {
        let path = format!("/chatmessage/abort/{id}/c5");
        for _ in 0..50 {
            tokio::time::sleep(Duration::from_millis(200)).await;
            if a.req(Method::PUT, &path, json!({})).await.status == 200 {
                break;
            }
        }
    };
    let (r, ()) = tokio::join!(ask(&a, &id, live("Hi", "c5")), stop);
    check(&r.text, &mut seen);

    // tts_start, tts_data, tts_end, tts_abort
    let (url, _) = tts::providers().await;
    let key = credential(&a, "openAIApi", json!({"openAIApiKey": "sk"})).await;
    let read = |place: &str| json!({"provider": "openai", "credentialId": key, "baseUrl": format!("{url}{place}/v1"), "text": "Hi", "chatId": "c6", "chatMessageId": "m6"});
    let path = "/text-to-speech/generate";
    check(&a.req(Method::POST, path, read("")).await.text, &mut seen);
    let stop = async {
        tokio::time::sleep(Duration::from_millis(800)).await;
        let b = json!({"chatId": "c6", "chatMessageId": "m6", "chatflowId": "f"});
        a.ok(Method::POST, "/text-to-speech/abort", b).await
    };
    let (r, _) = tokio::join!(a.req(Method::POST, path, read("/slow")), stop);
    check(&r.text, &mut seen);

    // listenerReady, executionEnd
    let start = json!({"startInputType": "webhookTrigger", "webhookMethod": "POST"});
    let id = a.flow(chat_flow("ok", 0, start)).await;
    let base = format!("/webhook-listener/{id}");
    let l = a
        .ok(Method::POST, &format!("{base}/register"), json!({}))
        .await;
    let r = Request::get(format!(
        "/api/v1{base}/stream/{}",
        l["listenerId"].as_str().unwrap()
    ))
    .header("x-request-from", "internal")
    .header(header::HOST, "127.0.0.1:3011")
    .header(header::COOKIE, &a.cookies);
    let r = a
        .router
        .clone()
        .oneshot(r.body(Body::empty()).unwrap())
        .await;
    let mut body = r.unwrap().into_body().into_data_stream();
    let mut text = String::new();
    let mut called = false;
    while !text.contains("executionEnd") || !text.ends_with("\n\n") {
        let b = tokio::time::timeout(Duration::from_secs(20), body.next()).await;
        text.push_str(std::str::from_utf8(&b.expect("no event").unwrap().unwrap()).unwrap());
        if !called && text.contains("listenerReady") {
            called = true;
            a.ok(Method::POST, &format!("/webhook/{id}"), json!({}))
                .await;
        }
    }
    check(&text, &mut seen);

    let wanted: BTreeSet<String> = [
        "start",
        "token",
        "thinking",
        "sourceDocuments",
        "artifacts",
        "usedTools",
        "calledTools",
        "fileAnnotations",
        "tool",
        "agentReasoning",
        "nextAgent",
        "agentFlowEvent",
        "agentFlowExecutedData",
        "nextAgentFlow",
        "action",
        "abort",
        "error",
        "metadata",
        "usageMetadata",
        "tts_start",
        "tts_data",
        "tts_end",
        "tts_abort",
        "end",
        "executionEnd",
        "listenerReady",
    ]
    .iter()
    .filter(|n| !REMOVED.contains(n))
    .map(|n| n.to_string())
    .collect();
    assert_eq!(seen, wanted);
}
