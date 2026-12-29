//! Embeddings and chat models of the catalogue, against a local fake service.

use super::*;
use axum::http::HeaderMap;

/// Speaks like OpenAI and refuses another key than « good ».
async fn service() -> String {
    use axum::Json;
    use axum::http::StatusCode;
    use axum::response::IntoResponse;
    let allowed = |h: &HeaderMap| h.get("authorization").is_some_and(|v| v == "Bearer good");
    let embeddings = move |h: HeaderMap, Json(b): Json<Value>| async move {
        if !allowed(&h) {
            let e = json!({"error": {"message": "wrong key"}});
            return (StatusCode::UNAUTHORIZED, Json(e)).into_response();
        }
        // One axis for the sea, another for the mountain.
        let data: Vec<Value> = b["input"]
            .as_array()
            .unwrap()
            .iter()
            .enumerate()
            .map(|(i, t)| {
                let sea = t.as_str().unwrap().contains("krill");
                json!({"index": i, "embedding": if sea { [1.0, 0.0] } else { [0.0, 1.0] }})
            })
            .collect();
        Json(json!({"data": data})).into_response()
    };
    let chat = |Json(b): Json<Value>| async move {
        let last = b["messages"].as_array().unwrap().last().unwrap().clone();
        let text = format!("{} says {}", b["config_id"], last["content"]);
        Json(json!({"messages": [{"role": "assistant", "content": text}]}))
    };
    let app = axum::Router::new()
        .route("/v1/embeddings", axum::routing::post(embeddings))
        .route("/v1/chat/completions", axum::routing::post(chat))
        .route(
            "/v1/models",
            axum::routing::get(|| async {
                Json(json!({"data": [{"id": "mistral-large"}, {"id": "mistral-embed"}]}))
            }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    url
}

#[tokio::test]
async fn a_store_is_indexed_with_a_service_of_the_catalogue() {
    let (a, url) = (App::new().await, service().await);
    let store = json!({"name": "Docs", "pipelineVersion": 1});
    let sid = a.ok(Method::POST, "/document-store/store", store).await["id"].clone();
    let text = "Les baleines mangent du krill.\n\nLe Mont Blanc est dans les Alpes.";
    let loader = json!({"storeId": sid, "loaderId": "plainText", "loaderConfig": {"text": text}, "splitterId": "characterTextSplitter", "splitterConfig": {"chunkSize": 40, "chunkOverlap": 0}});
    let lid = a
        .ok(Method::POST, "/document-store/loader/save", loader)
        .await["id"]
        .as_str()
        .unwrap()
        .to_string();
    a.ok(
        Method::POST,
        &format!("/document-store/loader/process/{lid}"),
        json!({"storeId": sid}),
    )
    .await;

    let key = async |k: &str| {
        a.ok(Method::POST, "/credentials", json!({"name": k, "credentialName": "mistralAIApi", "plainDataObj": {"mistralAIAPIKey": k}})).await["id"].clone()
    };
    let (good, bad) = (key("good").await, key("very-secret").await);
    let conf = |cred: &Value| json!({"storeId": sid, "embeddingName": "mistralAIEmbeddings", "embeddingConfig": {"credential": cred, "modelName": "mistral-embed", "overrideEndpoint": format!("{url}/v1"), "batchSize": 1}, "vectorStoreName": "vibeflowVectorStore", "vectorStoreConfig": {"topK": 1}});
    let insert = "/document-store/vectorstore/insert";
    let r = a.req(Method::POST, insert, conf(&bad)).await;
    assert!(
        r.text.contains("wrong key") && !r.text.contains("very-secret"),
        "{}",
        r.text
    );
    assert_eq!(a.ok(Method::POST, insert, conf(&good)).await["numAdded"], 2);
    let ask = json!({"storeId": sid, "query": "krill"});
    let r = a
        .ok(Method::POST, "/document-store/vectorstore/query", ask)
        .await;
    let best = r["docs"][0]["pageContent"].as_str().unwrap();
    assert!(best.contains("baleines"), "{r}");

    // The list of the models only holds those of the node.
    let list = async |node: &str, body: Value| {
        let r = a
            .ok(Method::POST, &format!("/node-load-method/{node}"), body)
            .await;
        let names = r.as_array().unwrap().iter();
        names
            .map(|o| o["name"].as_str().unwrap().to_string())
            .collect::<Vec<_>>()
    };
    let inputs = json!({"overrideEndpoint": format!("{url}/v1")});
    let body = json!({"loadMethod": "listModels", "credential": good, "inputs": inputs});
    assert_eq!(list("mistralAIEmbeddings", body).await, ["mistral-embed"]);
    let body = || json!({"loadMethod": "listModels", "inputs": {}});
    assert!(
        list("voyageAIEmbeddings", body())
            .await
            .contains(&"voyage-3.5".into())
    );
    assert!(
        list("chatGoogleVertexAI", body())
            .await
            .contains(&"gemini-2.5-flash".into())
    );
    // Nothing is asked to a service without a key.
    for n in [
        "awsChatBedrock",
        "AWSBedrockEmbeddings",
        "chatCohere",
        "cohereEmbeddings",
    ] {
        assert!(list(n, body()).await.is_empty(), "{n}");
    }
}

#[tokio::test]
async fn an_agentflow_answers_with_a_model_of_the_catalogue() {
    let (a, url) = (App::new().await, service().await);
    let run = async |model: &str, config: Value| {
        let flow = json!({"nodes": [
            node("startAgentflow_0", "Start", chat_start()),
            node("llmAgentflow_0", "LLM", json!({"llmModel": model, "llmModelConfig": config, "llmReturnResponseAs": "userMessage", "llmUserMessage": ""})),
        ], "edges": [edge("startAgentflow_0", "llmAgentflow_0")]});
        let id = a.flow(flow).await;
        let path = format!("/internal-prediction/{id}");
        a.req(Method::POST, &path, json!({"question": "hello"}))
            .await
            .text
    };
    let r = run(
        "chatNemoGuardrails",
        json!({"configurationId": "safe", "baseUrl": url}),
    )
    .await;
    assert!(r.contains("safe") && r.contains("hello"), "{r}");
    // The missing settings are told, and nothing is sent.
    for (model, want) in [
        ("awsChatBedrock", "access key"),
        ("chatGoogleVertexAI", "service account"),
        ("chatIBMWatsonx", "Service URL"),
        ("chatCloudflareWorkersAI", "Account ID"),
    ] {
        let r = run(model, json!({"modelName": "m"})).await;
        assert!(r.contains(want), "{model}: {r}");
    }

    // The secrets of the new credentials are masked, the other fields are not.
    let c = json!({"name": "V", "credentialName": "googleVertexAuth", "plainDataObj": {"googleApplicationCredential": "{\"private_key\": \"very-secret\"}", "projectID": "demo"}});
    let id = a.ok(Method::POST, "/credentials", c).await["id"].clone();
    let r = a
        .get(&format!("/credentials/{}", id.as_str().unwrap()))
        .await;
    assert_eq!(r["plainDataObj"]["projectID"], "demo");
    assert!(!r.to_string().contains("very-secret"), "{r}");
}
