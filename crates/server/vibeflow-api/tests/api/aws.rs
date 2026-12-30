//! DynamoDB and SNS in agents and Tool nodes, against a local service, and the tools of the
//! original program that have another name here.

use super::mail::{agent, ask, credential, tool};
use super::*;
use std::sync::Mutex;

type Log = Arc<Mutex<Vec<String>>>;

async fn service() -> (String, Log) {
    let log = Log::default();
    let seen = log.clone();
    let app = Router::new().fallback(async move |h: axum::http::HeaderMap, b: String| {
        let auth = h["authorization"].to_str().unwrap();
        assert!(auth.contains("Credential=AKID/") && auth.contains("/eu-west-3/"));
        let target = h.get("x-amz-target").map_or("", |t| t.to_str().unwrap());
        seen.lock().unwrap().push(b.clone());
        match target.rsplit('.').next().unwrap() {
            "ListTables" => json!({"TableNames": ["values"]}).to_string(),
            "DescribeTable" => json!({"Table": {"KeySchema": [{"AttributeName": "pk", "KeyType": "HASH"}, {"AttributeName": "sk", "KeyType": "RANGE"}]}}).to_string(),
            "PutItem" => "{}".into(),
            "Query" => json!({"Items": [{"value": {"S": "krill"}, "timestamp": {"S": "now"}}]}).to_string(),
            _ if b.contains("ListTopics") => "<R><TopicArn>arn:aws:sns:eu-west-3:1:news</TopicArn></R>".into(),
            _ => "<R><MessageId>m-krill</MessageId></R>".into(),
        }
    });
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    (url, log)
}

#[tokio::test]
async fn dynamodb_and_sns() {
    let (url, log) = service().await;
    let a = App::owned(&[("AWS_ENDPOINT_URL", &url)]).await;
    let secret = json!({"awsKey": "AKID", "awsSecret": "very-secret"});
    let id = credential(&a, "awsApi", secret).await;
    let config = json!({"FLOWISE_CREDENTIAL_ID": id, "region": "eu-west-3", "tableName": "values", "topicArn": "arn:aws:sns:eu-west-3:1:news"});

    for (node, method, name) in [
        ("awsDynamoDBKVStorage", "listTables", "values"),
        ("awsSNS", "listTopics", "arn:aws:sns:eu-west-3:1:news"),
    ] {
        let path = format!("/node-load-method/{node}");
        let body = json!({"loadMethod": method, "inputs": config});
        let r = a.ok(Method::POST, &path, body).await;
        assert_eq!(r[0]["name"], name);
        let body = json!({"loadMethod": method, "inputs": {}});
        let r = a.req(Method::POST, &path, body).await;
        assert!(r.status == 400 && r.text.contains("Choose a credential first"));
    }

    let node = "awsDynamoDBKVStorage";
    let store = tool(node, config.clone(), &[("key", "food"), ("value", "krill")]);
    let r = ask(&a, store, "x").await;
    assert!(r.contains("Successfully stored value"), "{r}");
    let sent = log.lock().unwrap().last().unwrap().clone();
    assert!(sent.contains(r#""pk":{"S":"food"}"#), "{sent}");
    let mut read = config.clone();
    read["operation"] = json!("retrieve");
    let r = ask(&a, tool(node, read, &[("key", "food")]), "x").await;
    assert!(r.contains("krill"), "{r}");

    let tools = json!([{"agentSelectedTool": "awsSNS", "agentSelectedToolConfig": config}]);
    let flow = agent(json!({ "agentTools": tools }));
    let r = ask(&a, flow, "use tool aws_sns_publish hello").await;
    assert!(r.contains("m-krill"), "{r}");
    let sent = log.lock().unwrap().last().unwrap().clone();
    assert!(sent.contains("Message=hello"), "{sent}");
    assert!(!r.contains("very-secret"));
}

#[tokio::test]
async fn tools_of_the_original_program() {
    let a = App::new().await;
    let body = json!({"name": "shout", "description": "d", "color": "#fff",
        "schema": "[{\"property\":\"text\",\"type\":\"string\",\"description\":\"t\",\"required\":true}]", "func": "use vibeflow::*;\npub fn run(input: &Input) -> String { input.text(\"text\").to_uppercase() }"});
    let made = a.ok(Method::POST, "/tools", body).await;
    // Never opened here: the engine knows the names of the original program.
    let config = json!({"selectedTool": made["id"], "customToolName": "old"});
    let r = ask(&a, tool("customTool", config, &[("text", "krill")]), "x").await;
    assert!(r.contains("KRILL"), "{r}");
    // A JavaScript tool of version 1.0 is kept, but no workflow runs it.
    let old = json!({"Tool": [{"id": "old-js", "name": "old_js", "description": "d", "color": "#fff", "schema": "[]", "func": "return 1"}]});
    a.ok(Method::POST, "/export-import/import", old).await;
    let l = a.get("/tools").await;
    let kept = l.as_array().unwrap().iter().find(|t| t["name"] == "old_js").unwrap().clone();
    assert_eq!((&kept["language"], &kept["func"]), (&json!("javascript"), &json!("return 1")));
    let config = json!({"selectedTool": kept["id"]});
    let r = ask(&a, tool("customTool", config, &[]), "x").await;
    assert!(r.contains("rewrite its code in Rust"), "{r}");
    let r = ask(&a, tool("customTool", json!({}), &[("text", "a")]), "x").await;
    assert!(r.contains("customTool"), "{r}");

    let flow = agent(json!({}));
    let body = json!({"name": "Child", "type": "AGENTFLOW", "flowData": flow.to_string()});
    let child = a.ok(Method::POST, "/chatflows", body).await;
    let config = json!({"selectedAgentflow": child["id"], "name": "child", "description": "d"});
    let r = ask(
        &a,
        tool("agentAsTool", config, &[("input", "bonjour")]),
        "x",
    )
    .await;
    assert!(r.contains("bonjour"), "{r}");
}
