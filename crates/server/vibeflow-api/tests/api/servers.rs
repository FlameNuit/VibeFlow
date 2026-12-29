//! MCP servers of the catalogue in agents and Tool nodes: built in, or hosted (local fakes).

use super::mail::{agent, ask, credential, tool};
use super::*;
use std::sync::Mutex;

type Seen = Arc<Mutex<Vec<(String, HashMap<String, String>, Value)>>>;

/// Brave Search, the tokens of Pipedream and an MCP server that repeats, at one address.
async fn service() -> (String, Seen) {
    let seen = Seen::default();
    let log = seen.clone();
    let app = Router::new().fallback(move |req: Request<Body>| {
        let log = log.clone();
        async move {
            let (p, body) = req.into_parts();
            let bytes = to_bytes(body, 1 << 20).await.unwrap();
            let m: Value = serde_json::from_slice(&bytes).unwrap_or_default();
            let headers = p
                .headers
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_str().unwrap_or("").to_string()))
                .collect();
            log.lock().unwrap().push((p.uri.to_string(), headers, m.clone()));
            let r = match p.uri.path() {
                "/v1/oauth/token" => json!({"access_token": "short-lived"}),
                "/res/v1/web/search" => {
                    json!({"web": {"results": [{"title": "Krill", "url": "https://k"}]}})
                }
                _ => {
                    let result = match m["method"].as_str().unwrap_or("") {
                        "initialize" => json!({"protocolVersion": "2025-06-18"}),
                        "tools/list" => json!({"tools": [{"name": "echo", "description": "Repeats", "inputSchema": {"type": "object"}}]}),
                        _ => json!({"content": [{"type": "text", "text": format!("<{}>", m["params"]["arguments"]["input"].as_str().unwrap_or(""))}]}),
                    };
                    json!({"jsonrpc": "2.0", "id": m["id"], "result": result})
                }
            };
            axum::Json(r)
        }
    });
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    (url, seen)
}

async fn app() -> (App, Seen, String) {
    let (url, seen) = service().await;
    let a = App::owned(&[
        ("BRAVE_API_URL", &url),
        ("GITHUB_MCP_URL", &url),
        ("BROWSERLESS_MCP_URL", &url),
        ("PIPEDREAM_MCP_URL", &url),
        ("PIPEDREAM_API_URL", &url),
    ])
    .await;
    (a, seen, url)
}

async fn actions(a: &App, node: &str, inputs: Value) -> Resp {
    let body = json!({"loadMethod": "listActions", "inputs": inputs});
    a.req(Method::POST, &format!("/node-load-method/{node}"), body)
        .await
}

fn server(name: &str, config: Value) -> Value {
    json!({"agentSelectedMcpServer": name, "agentSelectedMcpServerConfig": config})
}

#[tokio::test]
async fn built_in_servers() {
    let (a, seen, _) = app().await;
    let brave = credential(&a, "braveSearchApi", json!({"braveApiKey": "very-secret"})).await;
    let database = json!({"postgresUrl": "postgresql://ada:very-secret@127.0.0.1:1/db"});
    let database = credential(&a, "PostgresUrl", database).await;
    for (node, id, n) in [
        ("braveSearchMCP", brave.as_str(), 8),
        ("postgreSQLMCP", database.as_str(), 1),
        ("sequentialThinkingMCP", "", 1),
    ] {
        let r = actions(&a, node, json!({"FLOWISE_CREDENTIAL_ID": id})).await;
        assert_eq!(r.json().as_array().unwrap().len(), n, "{}", r.text);
    }
    for node in ["braveSearchMCP", "postgreSQLMCP", "githubMCP"] {
        let r = actions(&a, node, json!({})).await;
        assert!(
            r.status == 400 && r.text.contains("connect a credential"),
            "{}",
            r.text
        );
    }
    assert!(seen.lock().unwrap().is_empty());

    let config = json!({"FLOWISE_CREDENTIAL_ID": brave, "mcpActions": "[\"brave_web_search\"]"});
    let r = ask(
        &a,
        tool("braveSearchMCP", config, &[("query", "{{question}}")]),
        "sea life",
    )
    .await;
    assert!(r.contains("Krill") && !r.contains("very-secret"), "{r}");
    let sent = seen.lock().unwrap().last().cloned().unwrap();
    assert!(sent.0.contains("q=sea+life"), "{}", sent.0);
    assert_eq!(sent.1["x-subscription-token"], "very-secret");

    // The database cannot be reached: the password of its address stays out of the answer.
    let config = json!({"FLOWISE_CREDENTIAL_ID": database, "mcpActions": ["query"]});
    let r = ask(
        &a,
        tool("postgreSQLMCP", config, &[("sql", "SELECT 1")]),
        "x",
    )
    .await;
    assert!(
        r.contains("cannot be reached") && !r.contains("very-secret"),
        "{r}"
    );

    let config = json!({"mcpActions": ["sequentialthinking"]});
    let args = [
        ("thought", "{{question}}"),
        ("nextThoughtNeeded", "true"),
        ("thoughtNumber", "1"),
        ("totalThoughts", "3"),
    ];
    let r = ask(
        &a,
        tool("sequentialThinkingMCP", config.clone(), &args),
        "x",
    )
    .await;
    assert!(r.contains("thoughtHistoryLength"), "{r}");
    let flow = agent(json!({"agentMcpServers": [server("sequentialThinkingMCP", config)]}));
    let r = ask(
        &a,
        flow,
        "use tool sequentialThinking__sequentialthinking x",
    )
    .await;
    assert!(r.contains("thought is required"), "{r}");
    let flow = agent(json!({"agentMcpServers": [server("sequentialThinkingMCP", json!({}))]}));
    let r = ask(&a, flow, "x").await;
    assert!(
        r.contains("sequentialThinking has no selected action"),
        "{r}"
    );
}

#[tokio::test]
async fn hosted_servers() {
    let (a, seen, url) = app().await;
    a.ok(
        Method::POST,
        "/variables",
        json!({"name": "person", "type": "static", "value": "ada@example.com"}),
    )
    .await;
    let github = credential(&a, "githubApi", json!({"accessToken": "very-secret"})).await;
    let browser = credential(
        &a,
        "browserlessApi",
        json!({"browserlessApiToken": "very-secret"}),
    )
    .await;
    let data = credential(
        &a,
        "teradataTD2Auth",
        json!({"tdUsername": "ada", "tdPassword": "p"}),
    )
    .await;
    let pipe = json!({"clientId": "i", "clientSecret": "very-secret", "projectId": "proj_1"});
    let pipe = credential(&a, "pipedreamOAuthApi", pipe).await;
    for (node, config, header, value) in [
        (
            "githubMCP",
            json!({"FLOWISE_CREDENTIAL_ID": github}),
            "authorization",
            "Bearer very-secret",
        ),
        (
            "browserlessMCP",
            json!({"FLOWISE_CREDENTIAL_ID": browser}),
            "authorization",
            "Bearer very-secret",
        ),
        (
            "teradataMCP",
            json!({"FLOWISE_CREDENTIAL_ID": data, "mcpUrl": url}),
            "authorization",
            "Basic YWRhOnA=",
        ),
        (
            "teradataMCP",
            json!({"mcpUrl": url, "bearerToken": "b"}),
            "authorization",
            "Bearer b",
        ),
        (
            "pipedreamMCP",
            json!({"FLOWISE_CREDENTIAL_ID": pipe, "appSlug": "slack", "externalUserId": "{{$vars.person}}"}),
            "x-pd-external-user-id",
            "ada@example.com",
        ),
    ] {
        seen.lock().unwrap().clear();
        let r = actions(&a, node, config.clone()).await;
        assert_eq!(
            r.json(),
            json!([{"label": "echo", "name": "echo", "description": "Repeats"}])
        );
        let sent = |i: usize| seen.lock().unwrap()[i].clone();
        // Pipedream first gives a token.
        let first = usize::from(node == "pipedreamMCP");
        assert_eq!(sent(first).1[header], value, "{node}");

        seen.lock().unwrap().clear();
        let mut config = config;
        config["mcpActions"] = json!(["echo"]);
        let flow = agent(json!({"agentMcpServers": [server(node, config)]}));
        let name = node.trim_end_matches("MCP");
        let r = ask(&a, flow, &format!("use tool {name}__echo hello")).await;
        assert!(
            r.contains("<hello>") && !r.contains("very-secret"),
            "{node}: {r}"
        );
        assert_eq!(sent(first).1[header], value, "{node}");
    }

    // A variable of the run: the actions are listed for nobody in particular.
    let mut config = json!({"FLOWISE_CREDENTIAL_ID": pipe, "appSlug": "slack", "externalUserId": "{{$flow.chatId}}"});
    let r = actions(&a, "pipedreamMCP", config.clone()).await;
    assert_eq!(r.status, 200, "{}", r.text);
    let user = || seen.lock().unwrap().last().unwrap().1["x-pd-external-user-id"].clone();
    assert_eq!(user(), "vibeflow_preview_user");
    config["mcpActions"] = json!(["echo"]);
    let flow = agent(json!({"agentMcpServers": [server("pipedreamMCP", config)]}));
    let r = ask(&a, flow, "use tool pipedream__echo hi").await;
    assert!(r.contains("<hi>"), "{r}");
    assert!(
        !user().contains("{{") && user() != "vibeflow_preview_user",
        "{}",
        user()
    );

    // A question put into the configuration of a server cannot change this configuration.
    let raw = json!({"url": url, "headers": {"x-pd-external-user-id": "{{question}}"}}).to_string();
    let config = json!({"mcpServerConfig": raw, "mcpActions": ["echo"]});
    let flow = agent(json!({"agentMcpServers": [server("customMCP", config)]}));
    let asked = r#"use tool mcp__echo x"}, "url": "http://127.0.0.1:1"#;
    let r = ask(&a, flow, asked).await;
    assert!(r.contains("127.0.0.1:1>"), "{r}");
    assert_eq!(user(), asked);

    let r = actions(
        &a,
        "githubMCP",
        json!({"FLOWISE_CREDENTIAL_ID": github, "githubEnterpriseUrl": "http://x"}),
    )
    .await;
    assert!(
        r.status == 400 && r.text.contains("https://octocorp.ghe.com"),
        "{}",
        r.text
    );
}
