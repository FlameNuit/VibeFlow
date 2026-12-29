//! Search tools of an agent, against a local fake service.

use super::*;

/// A fake SearXNG server that repeats the query it received.
async fn searxng() -> String {
    let app = axum::Router::new().route(
        "/search",
        axum::routing::get(|uri: axum::http::Uri| async move {
            let q = uri.query().unwrap_or("").to_string();
            axum::Json(json!({"results": [{"title": "Krill", "url": "https://krill.example", "content": q}]}))
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    url
}

fn agent(tool: &str, config: Value) -> Value {
    json!({"nodes": [
        node("startAgentflow_0", "Start", chat_start()),
        node("agentAgentflow_0", "Agent", json!({"agentModel": "vibeflowMockChat", "agentModelConfig": {}, "agentReturnResponseAs": "userMessage", "agentUserMessage": "", "agentTools": [
            {"agentSelectedTool": tool, "agentSelectedToolConfig": config}
        ]})),
    ], "edges": [edge("startAgentflow_0", "agentAgentflow_0")]})
}

#[tokio::test]
async fn an_agent_searches_the_web() {
    let (a, url) = (App::new().await, searxng().await);
    let ask = async |tool: &str, config: Value, question: &str| {
        let id = a.flow(agent(tool, config)).await;
        a.req(
            Method::POST,
            &format!("/internal-prediction/{id}"),
            json!({"question": question}),
        )
        .await
        .text
    };

    let r = ask(
        "searXNG",
        json!({"apiBase": url, "language": "fr"}),
        "use tool searxng_search small krill",
    )
    .await;
    assert!(r.contains("https://krill.example"), "{r}");
    assert!(r.contains("q=small+krill&format=json&language=fr"), "{r}");

    // The chosen credential is decrypted for the tool: without it the key is missing, with it only
    // the search engine is. Nothing is sent in both cases.
    let question = "use tool google_custom_search krill";
    let r = ask("googleCustomSearch", json!({}), question).await;
    assert!(r.contains("connect a credential"), "{r}");
    let made = a.ok(Method::POST, "/credentials", json!({"name": "G", "credentialName": "googleCustomSearchApi", "plainDataObj": {"googleCustomSearchApiKey": "very-secret"}})).await;
    let r = ask(
        "googleCustomSearch",
        json!({"FLOWISE_CREDENTIAL_ID": made["id"]}),
        question,
    )
    .await;
    assert!(r.contains("Programmable Search Engine ID"), "{r}");
    assert!(!r.contains("very-secret"), "{r}");
    let r = ask(
        "googleCustomSearch",
        json!({"FLOWISE_CREDENTIAL_ID": "unknown"}),
        question,
    )
    .await;
    assert!(r.contains("Credential unknown not found"), "{r}");
}

#[tokio::test]
async fn every_tool_of_the_catalogue_is_offered_with_its_schema() {
    let a = App::new().await;
    let nodes = a.get("/nodes").await;
    let tools: Vec<&Value> = nodes
        .as_array()
        .unwrap()
        .iter()
        .filter(|n| n["category"] == "Tools" && n["name"] != "ChatflowTool")
        .collect();
    assert_eq!(tools.len(), 41);
    let offered = a.get("/tools/native").await;
    for t in &tools {
        let o = offered
            .as_array()
            .unwrap()
            .iter()
            .find(|o| o["name"] == t["name"]);
        let o = o.unwrap_or_else(|| panic!("{} is not offered", t["name"]));
        // The accounts (Gmail, Outlook, Google Drive...) give one function per action.
        let functions = o["functions"].as_array().cloned();
        for f in functions.unwrap_or_else(|| vec![o.clone()]) {
            assert_eq!(f["schema"]["type"], "object", "{f}");
        }
    }
    let credentials = a.get("/components-credentials").await.to_string();
    for t in &tools {
        for i in t["inputs"].as_array().unwrap() {
            for c in i["credentialNames"].as_array().into_iter().flatten() {
                assert!(credentials.contains(&format!("\"name\":{c}")), "{c}");
            }
        }
    }
}
