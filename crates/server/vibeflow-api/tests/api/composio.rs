//! Composio in agents and Tool nodes, against a local service.

use super::mail::{agent, ask, credential, tool};
use super::*;
use std::sync::Mutex;

async fn service() -> (String, Arc<Mutex<Vec<(String, Value)>>>) {
    let seen = Arc::new(Mutex::new(vec![]));
    let log = seen.clone();
    let app = Router::new().fallback(move |req: Request<Body>| {
        let log = log.clone();
        async move {
            let (p, body) = req.into_parts();
            let bytes = to_bytes(body, 1 << 20).await.unwrap();
            assert_eq!(p.headers["x-api-key"], "very-secret");
            let path = p.uri.path().trim_start_matches("/api/v3.1/").to_string();
            let account = json!({"id": "ca_1", "alias": "Work", "toolkit": {"slug": "gmail"}, "status": "ACTIVE", "user_id": "ada", "created_at": "2025-12-01T10:00:00Z", "state": {"val": {"access_token": "account-token"}}});
            let action = |slug: &str| json!({"slug": slug, "description": "D", "toolkit": {"slug": "gmail"}, "no_auth": false, "version": "1",
                "input_parameters": {"type": "object", "properties": {"input": {"type": "string", "description": "Text"}}}});
            let v = match path.as_str() {
                "toolkits" => json!({"items": [{"slug": "gmail", "name": "Gmail", "meta": {"description": "Mail"}}]}),
                "connected_accounts" => json!({"items": [account]}),
                "connected_accounts/ca_1" => account,
                "tools" => json!({"items": [action("GMAIL_SEND"), action("GMAIL_LIST")]}),
                _ => json!({"successful": true, "data": {"done": "m-krill"}}),
            };
            log.lock().unwrap().push((
                format!("{} {path}", p.method),
                serde_json::from_slice(&bytes).unwrap_or_default(),
            ));
            axum::Json(v)
        }
    });
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    (url, seen)
}

#[tokio::test]
async fn composio_in_an_agent_and_in_a_tool_node() {
    let (url, seen) = service().await;
    let a = App::owned(&[("COMPOSIO_API_URL", &url)]).await;
    let id = credential(&a, "composioApi", json!({"composioApi": "very-secret"})).await;
    let config = json!({"FLOWISE_CREDENTIAL_ID": id, "appName": "gmail", "connectedAccountId": "ca_1", "actions": ["GMAIL_SEND", "GMAIL_LIST"]});

    // The lists of the form never hold the tokens of the accounts.
    let load = async |method: &str, inputs: &Value| {
        let body = json!({"loadMethod": method, "inputs": inputs});
        a.req(Method::POST, "/node-load-method/composio", body)
            .await
    };
    for (method, first) in [
        (
            "listApps",
            json!({"label": "Gmail", "name": "gmail", "description": "Mail"}),
        ),
        (
            "listConnections",
            json!({"label": "Work", "name": "ca_1", "description": "Created: 2025-12-01"}),
        ),
        (
            "listActions",
            json!({"label": "GMAIL_LIST", "name": "GMAIL_LIST", "description": "D"}),
        ),
    ] {
        let r = load(method, &config).await;
        assert_eq!(r.json()[0], first, "{method}");
        assert!(!r.text.contains("account-token"));
        let r = load(method, &json!({"appName": "gmail"})).await;
        assert!(r.status == 400 && r.text.contains("Choose a credential first"));
    }

    let flow = agent(
        json!({"agentTools": [{"agentSelectedTool": "composio", "agentSelectedToolConfig": config}]}),
    );
    let r = ask(&a, flow, "use tool GMAIL_SEND hello").await;
    assert!(r.contains("m-krill"), "{r}");
    assert!(!r.contains("very-secret") && !r.contains("account-token"));
    let last = seen.lock().unwrap().last().unwrap().clone();
    assert_eq!(last.0, "POST tools/execute/GMAIL_SEND");
    assert_eq!(
        last.1,
        json!({"connected_account_id": "ca_1", "user_id": "ada", "version": "1", "arguments": {"input": "hello"}})
    );

    let mut one = config.clone();
    one["actions"] = json!(["GMAIL_LIST"]);
    let r = ask(&a, tool("composio", one.clone(), &[("input", "x")]), "x").await;
    assert!(r.contains("m-krill"), "{r}");
    let body = json!({"loadMethod": "listToolInputArgs", "inputs": {"toolAgentflowSelectedTool": "composio", "toolAgentflowSelectedToolConfig": one}});
    let args = a
        .ok(Method::POST, "/node-load-method/toolAgentflow", body)
        .await;
    assert_eq!(
        args,
        json!([{"label": "input", "name": "input", "description": "Text"}])
    );

    let r = ask(
        &a,
        tool("composio", json!({"FLOWISE_CREDENTIAL_ID": id}), &[]),
        "x",
    )
    .await;
    assert!(r.contains("Composio: choose an app"), "{r}");
}
