//! Task list, side panel and folders of the workflows.

use super::*;

const PIXEL: &str = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";

fn id(v: &Value) -> String {
    v["id"].as_str().unwrap().to_string()
}

#[tokio::test]
async fn an_agent_keeps_the_list_of_its_tasks() {
    let a = App::new().await;
    let agent = json!({"agentModel": "vibeflowMockChat", "agentModelConfig": {"mockReply": ""},
        "agentTools": [{"agentSelectedTool": "calculator", "agentSelectedToolConfig": {"agentSelectedTool": "calculator"}}],
        "agentMessages": [], "agentUserMessage": "", "agentReturnResponseAs": "userMessage"});
    let flow = a
        .flow(json!({"nodes": [node("startAgentflow_0", "Start", chat_start()), node("agentAgentflow_0", "Agent", agent)],
            "edges": [edge("startAgentflow_0", "agentAgentflow_0")]}))
        .await;
    let sid = id(&a.ok(Method::POST, "/chatbot/sessions", json!({})).await);
    let ask = async |args: Value| {
        let text = format!("use tool task_list {args}");
        let to = format!("/chatbot/sessions/{sid}/messages");
        let r = a.ok(Method::POST, &to, json!({"text": text, "agentflowId": flow})).await;
        let exec = r["executionId"].as_str().unwrap().to_string();
        a.req(Method::GET, &format!("/chatbot/executions/{exec}/stream"), Value::Null).await.text
    };
    let list = json!([{"title": "Write", "status": "in_progress", "subtasks": [{"title": "Test", "status": "pending"}]}, {"title": "Publish", "status": "pending"}]);
    let s = ask(json!({"tasks": list})).await;
    assert!(s.contains("\"event\":\"taskList\"") && s.contains("[>] 1 Write"), "{s}");
    // Refused without a check: the list does not change.
    let s = ask(json!({"updates": [{"id": "2", "status": "completed"}]})).await;
    assert!(s.contains("verification"), "{s}");
    ask(json!({"updates": [{"id": "1.1", "status": "completed", "verification": "12 tests pass"}]})).await;
    let path = format!("/chatbot/sessions/{sid}");
    let t = a.get(&path).await["tasks"]["tasks"].clone();
    assert_eq!((&t[0]["subtasks"][0]["status"], &t[1]["status"]), (&json!("completed"), &json!("pending")), "{t}");
    let r = a.ok(Method::PATCH, &path, json!({"tasks": null})).await;
    assert_eq!(r["tasks"], Value::Null);

    // Tabs ask for their own sessions.
    assert_eq!(a.get(&format!("/chatbot/sessions?ids={sid},other")).await["total"], 1);
    assert_eq!(a.get("/chatbot/sessions?ids=other").await["total"], 0);
}

#[tokio::test]
async fn files_of_the_workspace_are_shown() {
    let a = App::new().await;
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("docs")).unwrap();
    std::fs::write(dir.path().join("docs/read me.md"), "# Hello").unwrap();
    std::fs::write(dir.path().join("a.html"), "<script>alert(1)</script>").unwrap();
    let space = a.ok(Method::POST, "/chatbot/project-spaces", json!({"name": "Site", "localPath": dir.path()})).await;
    let sid = id(&a.ok(Method::POST, "/chatbot/sessions", json!({"projectSpaceId": space["id"]})).await);
    let at = format!("/chatbot/sessions/{sid}/files");
    let v = a.get(&at).await;
    let names: Vec<&str> = v["entries"].as_array().unwrap().iter().map(|e| e["name"].as_str().unwrap()).collect();
    assert_eq!((v["root"].as_str().unwrap(), names), ("Site", vec!["docs", "a.html"]));
    let v = a.get(&format!("{at}/preview?path=docs%2Fread%20me.md")).await;
    assert_eq!((v["kind"].clone(), v["text"].clone()), (json!("markdown"), json!("# Hello")));
    // A page of the project never runs with the rights of the application.
    let r = a.req(Method::GET, &format!("{at}/raw?path=a.html"), Value::Null).await;
    assert_eq!(r.headers[header::CONTENT_TYPE], "application/octet-stream");
    assert!(r.headers[header::CONTENT_DISPOSITION].to_str().unwrap().starts_with("attachment"));
    // A picture or a link cannot send the header of the interface: the session is enough to read.
    for (what, cookie, status) in [("raw", a.cookies.as_str(), 200), ("raw", "", 401), ("preview", a.cookies.as_str(), 401)] {
        let req = Request::get(format!("/api/v1{at}/{what}?path=a.html"))
            .header(header::HOST, "127.0.0.1:3011")
            .header(header::COOKIE, cookie);
        let r = call(&a.router, req.body(Body::empty()).unwrap()).await;
        assert_eq!(r.status, status, "{what}: {}", r.text);
    }
    for bad in ["..%2Fx", "%2Fetc%2Fpasswd", "docs%2F..%2F..%2Fx"] {
        let r = a.req(Method::GET, &format!("{at}/raw?path={bad}"), Value::Null).await;
        assert!(matches!(r.status.as_u16(), 400 | 404), "{bad}: {}", r.text);
    }
    let r = a.req(Method::GET, "/chatbot/sessions/other/files", Value::Null).await;
    assert_eq!(r.status, 404);
}

#[tokio::test]
async fn workflows_are_classified_in_folders() {
    let a = App::new().await;
    let make = async |b: Value| a.ok(Method::POST, "/workflow-folders", b).await;
    let sales = id(&make(json!({"name": "Sales", "icon": PIXEL})).await);
    let europe = id(&make(json!({"name": "Europe", "parentId": sales})).await);
    let flow = a.flow(chat_flow("x", 0, chat_start())).await;
    let path = format!("/chatflows/{flow}");
    let f = a.ok(Method::PUT, &path, json!({"folderId": europe})).await;
    assert_eq!(f["folderId"], json!(europe));
    let flows = a.get("/chatbot/agentflows").await;
    assert!(flows.as_array().unwrap().iter().any(|f| f["folderId"] == json!(europe)), "{flows}");

    let refused = async |m: Method, to: String, b: Value| a.req(m, &to, b).await.status.as_u16();
    let one = format!("/workflow-folders/{sales}");
    assert_eq!(refused(Method::PUT, one.clone(), json!({"parentId": europe})).await, 400);
    assert_eq!(refused(Method::PUT, one.clone(), json!({"icon": "data:image/png;base64,AAAA"})).await, 400);
    assert_eq!(refused(Method::PUT, path.clone(), json!({"folderId": "gone"})).await, 404);
    assert_eq!(refused(Method::POST, "/workflow-folders".into(), json!({"name": "sales"})).await, 409);

    // Export, then import beside the first ones: the copies keep their classification.
    let file = a.ok(Method::POST, "/export-import/export", json!({"agentflowv2": true})).await;
    a.ok(Method::POST, "/export-import/import", file).await;
    let all = a.get("/workflow-folders").await;
    let all = all.as_array().unwrap();
    assert_eq!(all.len(), 4, "{all:?}");
    let copy = all.iter().find(|f| f["name"] == "Europe" && f["id"] != json!(europe)).unwrap();
    assert!(copy["parentId"].is_string() && copy["parentId"] != json!(sales));

    // Deleting a folder never deletes a workflow.
    assert_eq!(refused(Method::DELETE, format!("/workflow-folders/{europe}"), Value::Null).await, 204);
    assert_eq!(a.get(&path).await["folderId"], json!(sales));
}
