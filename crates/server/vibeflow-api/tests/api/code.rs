//! Code Interpreter in agents and Tool nodes, against a local E2B.

use super::mail::{agent, ask, credential, tool};
use super::*;
use std::sync::Mutex;

const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";

/// The service prints the code that it receives, then gives a picture and a page.
async fn service() -> (String, Arc<Mutex<Vec<String>>>) {
    let seen = Arc::new(Mutex::new(vec![]));
    let log = seen.clone();
    let app = Router::new().fallback(move |req: Request<Body>| {
        let log = log.clone();
        async move {
            let (p, body) = req.into_parts();
            let bytes = to_bytes(body, 1 << 20).await.unwrap();
            log.lock().unwrap().push(format!("{} {}", p.method, p.uri));
            if p.uri.path() != "/execute" {
                let key = p
                    .headers
                    .get("x-api-key")
                    .is_some_and(|k| k == "very-secret");
                let status = if key {
                    StatusCode::CREATED
                } else {
                    StatusCode::UNAUTHORIZED
                };
                return (status, json!({"sandboxID": "sb1"}).to_string());
            }
            let code = serde_json::from_slice::<Value>(&bytes).unwrap()["code"].clone();
            let all = [
                json!({"type": "stdout", "text": code}),
                json!({"type": "result", "text": "<Figure>", "png": PNG}),
                json!({"type": "result", "html": "<b>page</b>"}),
                json!({"type": "end_of_execution"}),
            ];
            (StatusCode::OK, all.map(|v| format!("{v}\n")).concat())
        }
    });
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    (url, seen)
}

const RUN: [&str; 3] = [
    "POST /v2/sandboxes",
    "POST /execute",
    "DELETE /sandboxes/sb1",
];

async fn app() -> (App, Arc<Mutex<Vec<String>>>, Value) {
    let (url, seen) = service().await;
    let a = App::owned(&[("E2B_API_URL", &url), ("E2B_SANDBOX_URL", &url)]).await;
    let id = credential(&a, "E2BApi", json!({"e2bApiKey": "very-secret"})).await;
    (a, seen, json!({"FLOWISE_CREDENTIAL_ID": id}))
}

async fn picture(a: &App, flow: &str, chat: &str, artifact: &Value) -> Resp {
    let name = artifact["data"].as_str().unwrap();
    let name = name.strip_prefix("FILE-STORAGE::").unwrap();
    let q = format!("/get-upload-file?chatflowId={flow}&chatId={chat}&fileName={name}");
    a.req(Method::GET, &q, Value::Null).await
}

#[tokio::test]
async fn an_agent_runs_python_and_shows_its_pictures() {
    let (a, seen, config) = app().await;
    let with = |approval: bool| {
        agent(
            json!({"agentTools": [{"agentSelectedTool": "codeInterpreterE2B", "agentSelectedToolConfig": config,
            "agentSelectedToolRequiresHumanInput": approval}]}),
        )
    };
    let id = a.flow(with(false)).await;
    let send = async |flow: &str, body: Value| {
        let path = format!("/internal-prediction/{flow}");
        a.req(Method::POST, &path, body).await
    };
    let question = "use tool code_interpreter print(6*7)";
    let r = send(&id, json!({"question": question, "chatId": "c1"})).await;
    assert!(!r.text.contains("iVBOR") && !r.text.contains("very-secret"));
    let v = r.json();
    // The model reads the text; the picture is for the person.
    assert_eq!(
        v["text"],
        "Tool result: print(6*7)\n[1 image(s) shown to the user]"
    );
    assert_eq!(*seen.lock().unwrap(), RUN);
    let made = v["artifacts"].as_array().unwrap();
    assert_eq!(made.len(), 2, "{v}");
    assert_eq!(made[0]["type"], "png");
    assert_eq!(made[1], json!({"type": "html", "data": "<b>page</b>"}));
    let r = picture(&a, &id, "c1", &made[0]).await;
    assert_eq!(
        (
            r.status.as_u16(),
            r.headers[header::CONTENT_TYPE].to_str().unwrap()
        ),
        (200, "image/png")
    );
    // The history and the trace of the execution show them again.
    let kept = a.get(&format!("/chatmessage/{id}?chatId=c1")).await;
    let kept = kept.as_array().unwrap().last().unwrap().clone();
    let kept = match &kept["artifacts"] {
        Value::String(s) => serde_json::from_str(s).unwrap(),
        v => v.clone(),
    };
    assert_eq!(kept, v["artifacts"]);
    let trace = v["agentFlowExecutedData"].as_array().unwrap();
    assert_eq!(
        trace.last().unwrap()["data"]["output"]["artifacts"],
        v["artifacts"]
    );

    // While streaming, they come as one event.
    let body = json!({"question": question, "chatId": "c2", "streaming": true});
    let r = send(&id, body).await;
    let events: Vec<Value> = r
        .text
        .split("\n\n")
        .filter_map(|b| b.strip_prefix("message:\ndata:"))
        .map(|d| serde_json::from_str(d).unwrap())
        .filter(|e: &Value| e["event"] == "artifacts")
        .collect();
    assert_eq!(events.len(), 1, "{}", r.text);
    assert_eq!(events[0]["data"].as_array().unwrap().len(), 2);
    assert_eq!(
        picture(&a, &id, "c2", &events[0]["data"][0]).await.status,
        200
    );

    // Nothing runs before the approval of a person.
    seen.lock().unwrap().clear();
    let id = a.flow(with(true)).await;
    let v = send(&id, json!({"question": question, "chatId": "c3"}))
        .await
        .json();
    assert!(seen.lock().unwrap().is_empty());
    assert!(v["artifacts"].is_null(), "{v}");
    let yes =
        json!({"type": "proceed", "startNodeId": v["action"]["data"]["nodeId"], "feedback": ""});
    let body = json!({"question": "", "chatId": "c3", "humanInput": yes});
    let v = send(&id, body).await.json();
    assert_eq!(v["artifacts"].as_array().map(Vec::len), Some(2), "{v}");
    assert_eq!(*seen.lock().unwrap(), RUN);
}

#[tokio::test]
async fn python_in_a_tool_node() {
    let (a, seen, config) = app().await;
    // The quotes of the code stay as they are.
    let code = "print(\"a\", '{b}')";
    let id = a
        .flow(tool("codeInterpreterE2B", config, &[("input", code)]))
        .await;
    let path = format!("/internal-prediction/{id}");
    let v = a
        .ok(
            Method::POST,
            &path,
            json!({"question": "x", "chatId": "c1"}),
        )
        .await;
    assert_eq!(v["text"], format!("{code}\n[1 image(s) shown to the user]"));
    assert_eq!(picture(&a, &id, "c1", &v["artifacts"][0]).await.status, 200);
    assert_eq!(*seen.lock().unwrap(), RUN);

    let r = ask(
        &a,
        tool("codeInterpreterE2B", json!({}), &[("input", code)]),
        "x",
    )
    .await;
    assert!(r.contains("connect an E2B credential"), "{r}");
    let bad = credential(&a, "E2BApi", json!({"e2bApiKey": "wrong-secret"})).await;
    let bad = json!({"FLOWISE_CREDENTIAL_ID": bad});
    let r = ask(&a, tool("codeInterpreterE2B", bad, &[("input", code)]), "x").await;
    assert!(
        r.contains("refuses the API key") && !r.contains("wrong-secret"),
        "{r}"
    );
}
