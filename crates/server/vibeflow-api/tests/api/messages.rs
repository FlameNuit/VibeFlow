//! « View Messages », feedback, and the settings applied to the calls: rate limit, override, post processing.

use super::*;

impl App {
    async fn ask(&self, flow: &str, route: &str, chat: &str, question: &str) -> Value {
        let body = json!({"question": question, "chatId": chat});
        self.ok(Method::POST, &format!("/{route}/{flow}"), body)
            .await
    }

    async fn configure(&self, flow: &str, column: &str, value: Value) {
        let body = json!({column: value.to_string()});
        self.ok(Method::PUT, &format!("/chatflows/{flow}"), body)
            .await;
    }
}

/// Call from a page of another site, without the session.
async fn from_site(a: &App, site: &str, m: Method, path: &str, body: Value) -> Resp {
    let req = Request::builder()
        .method(m)
        .uri(format!("/api/v1{path}"))
        .header(header::HOST, "127.0.0.1:3011")
        .header(header::ORIGIN, site)
        .header(header::CONTENT_TYPE, "application/json");
    let body = if body.is_null() {
        String::new()
    } else {
        body.to_string()
    };
    call(&a.router, req.body(Body::from(body)).unwrap()).await
}

#[tokio::test(flavor = "multi_thread")]
async fn the_widget_is_accepted_from_the_allowed_sites() {
    let a = App::owned(&[
        ("CORS_ORIGINS", "https://admin.example"),
        ("CORS_ALLOW_CREDENTIALS", "true"),
    ])
    .await;
    let mut flow = chat_flow("ok", 0, chat_start());
    flow["nodes"][0]["data"]["inputs"]["startState"] = json!([{"key": "secret", "value": "42"}]);
    let id = a.flow(flow).await;
    let (shop, other) = ("https://shop.example", "https://other.example");
    let config = format!("/public-chatbotConfig/{id}");
    let ask = format!("/prediction/{id}");
    let hello = || json!({"question": "hi", "chatId": "w"});
    let allowed = |r: &Resp| {
        let v = r.headers.get(header::ACCESS_CONTROL_ALLOW_ORIGIN);
        v.map(|v| v.to_str().unwrap().to_string())
    };

    // Without a list, every site can show the widget, with no more than what it needs.
    let r = from_site(&a, shop, Method::GET, &config, Value::Null).await;
    assert_eq!((r.status, allowed(&r)), (StatusCode::OK, Some(shop.into())));
    assert!(
        r.headers
            .get(header::ACCESS_CONTROL_ALLOW_CREDENTIALS)
            .is_none()
    );
    let c = r.json();
    assert_eq!(c["requiresApiKey"], false);
    let form = s(&c, "flowData");
    assert!(form.contains("startAgentflow") && !form.contains("secret") && !form.contains("llm"));

    // The other routes keep the global rule.
    let r = from_site(&a, shop, Method::GET, "/chatflows", Value::Null).await;
    assert_eq!((r.status, allowed(&r)), (StatusCode::UNAUTHORIZED, None));
    let r = from_site(
        &a,
        "https://admin.example",
        Method::GET,
        "/chatflows",
        Value::Null,
    )
    .await;
    assert_eq!(allowed(&r).as_deref(), Some("https://admin.example"));
    assert_eq!(r.headers[header::ACCESS_CONTROL_ALLOW_CREDENTIALS], "true");

    // A list refuses the other sites, that can read why. The pages of this server are not a foreign site.
    a.configure(
        &id,
        "chatbotConfig",
        json!({"allowedOrigins": [shop], "allowedOriginsError": "Not here", "title": "Shop"}),
    )
    .await;
    let r = from_site(&a, shop, Method::GET, &config, Value::Null).await;
    assert_eq!(r.json()["title"], "Shop");
    let answer = from_site(&a, shop, Method::POST, &ask, hello())
        .await
        .json();
    let own = from_site(&a, "http://127.0.0.1:3011", Method::POST, &ask, hello()).await;
    assert_eq!(own.status, 200);
    let rating = json!({"messageId": answer["chatMessageId"], "rating": "THUMBS_UP"});
    let feedback = format!("/feedback/{id}");
    let lead = json!({"chatflowid": id, "name": "Ada"});
    let stop = format!("/chatmessage/abort/{id}/w");
    let given = from_site(&a, shop, Method::POST, &feedback, rating.clone()).await;
    let given = format!("/feedback/{}", s(&given.json(), "id"));
    for (m, path, body) in [
        (Method::GET, config.as_str(), Value::Null),
        (
            Method::GET,
            &format!("/chatflows-streaming/{id}"),
            Value::Null,
        ),
        (Method::POST, &ask, hello()),
        (Method::POST, &feedback, rating),
        (Method::PUT, &given, json!({"content": "x"})),
        (Method::POST, "/leads", lead),
        (Method::PUT, &stop, Value::Null),
    ] {
        let r = from_site(&a, other, m.clone(), path, body.clone()).await;
        assert_eq!(r.status, 403, "{path}");
        assert!(r.text.contains("Not here"), "{path}: {}", r.text);
        assert_eq!(allowed(&r).as_deref(), Some(other), "{path}");
        assert_eq!(
            from_site(&a, shop, m, path, body).await.status,
            200,
            "{path}"
        );
    }

    a.ok(
        Method::POST,
        "/apikey",
        json!({"keyName": "k", "permissions": ["agentflows:view"]}),
    )
    .await;
    let key = a.get("/apikey").await[0]["id"].clone();
    assert!(key.is_string());
    a.ok(
        Method::PUT,
        &format!("/chatflows/{id}"),
        json!({"apikeyid": key}),
    )
    .await;
    let r = from_site(&a, shop, Method::GET, &config, Value::Null).await;
    assert_eq!(r.json()["requiresApiKey"], true);
    assert!(!r.text.contains(key.as_str().unwrap()));
}

fn contents(v: &Value) -> Vec<&str> {
    let l = v.as_array().unwrap().iter();
    l.map(|m| m["content"].as_str().unwrap()).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn messages_are_filtered_rated_exported_and_deleted() {
    let a = App::new().await;
    let id = a.flow(chat_flow("ok", 0, chat_start())).await;
    let ui = a.ask(&id, "internal-prediction", "ui", "u1").await;
    a.ask(&id, "internal-prediction", "ui", "u2").await;
    let api = a.ask(&id, "prediction", "api", "e1").await;
    a.ask(&id, "prediction", "api2", "e2").await;
    let list = async |q: &str| a.get(&format!("/chatmessage/{id}?{q}")).await;
    let stats = async |q: &str| a.get(&format!("/stats/{id}?{q}")).await;

    // Source and order.
    assert_eq!(
        contents(&list("chatType=EXTERNAL").await),
        ["e1", "ok", "e2", "ok"]
    );
    let both = "chatType=%5B%22INTERNAL%22,%22EXTERNAL%22%5D&order=DESC";
    assert_eq!(list(both).await.as_array().unwrap().len(), 8);
    assert_eq!(contents(&list("sessionId=ui&order=ASC").await)[2], "u2");
    // A page is made of whole conversations, the last used first.
    assert_eq!(contents(&list("page=1&limit=1").await), ["e2", "ok"]);
    assert_eq!(
        contents(&list("page=3&limit=1").await),
        ["u1", "ok", "u2", "ok"]
    );
    let traced = list("sessionId=api&trace=true").await;
    assert_eq!(traced[1]["execution"]["state"], "FINISHED");
    assert!(
        list("sessionId=api").await[1]["execution"].is_null()
            && list("endDate=2020-01-01T00:00:00Z").await == json!([])
    );

    // Feedback: created by a visitor, then completed.
    let to = format!("/feedback/{id}");
    let (good, bad) = (&ui["chatMessageId"], &api["chatMessageId"]);
    let rate = |m: &Value, r: &str| json!({"messageId": m, "rating": r});
    let mut wrong = rate(bad, "THUMBS_DOWN");
    wrong["chatId"] = json!("ui");
    let r = a.req(Method::POST, &to, wrong).await;
    assert!(
        r.status == 400 && r.text.contains("Inconsistent chat ID"),
        "{}",
        r.text
    );
    for (body, status) in [
        (json!({"rating": "THUMBS_UP"}), 400),
        (rate(&json!("none"), "THUMBS_UP"), 404),
        (rate(good, "GREAT"), 400),
    ] {
        assert_eq!(a.req(Method::POST, &to, body).await.status, status);
    }
    a.ok(Method::POST, &to, rate(good, "THUMBS_UP")).await;
    let f = a.ok(Method::POST, &to, rate(bad, "THUMBS_DOWN")).await;
    let of = format!("/feedback/{}", f["id"].as_str().unwrap());
    let done = a
        .ok(Method::PUT, &of, json!({"content": "Too short"}))
        .await;
    assert_eq!(
        (&done["content"], &done["rating"]),
        (&json!("Too short"), &json!("THUMBS_DOWN"))
    );
    let r = a
        .req(Method::PUT, "/feedback/none", json!({"content": "x"}))
        .await;
    assert_eq!(r.status, 404);

    // A rating keeps the rated answers and their questions.
    let negative = "feedbackType=THUMBS_DOWN";
    assert_eq!(contents(&list(negative).await), ["e1", "ok"]);
    assert_eq!(list(negative).await[1]["feedback"]["content"], "Too short");
    assert_eq!(
        stats(negative).await,
        json!({"totalSessions": 1, "totalMessages": 2, "totalFeedback": 1, "positiveFeedback": 0})
    );
    assert_eq!(
        stats("chatType=INTERNAL").await,
        json!({"totalSessions": 1, "totalMessages": 4, "totalFeedback": 1, "positiveFeedback": 1})
    );

    // Export.
    let body = json!({"chatflowId": id, "chatType": ["EXTERNAL"], "feedbackType": []});
    let e = a
        .ok(Method::POST, "/export-import/chatflow-messages", body)
        .await;
    assert_eq!(e.as_array().unwrap().len(), 2);
    assert_eq!(
        (&e[0]["id"], &e[1]["id"], &e[1]["source"]),
        (&json!("api2"), &json!("api"), &json!("API/Embed"))
    );
    let l = &e[1]["messages"];
    assert_eq!(contents(l), ["e1", "ok"]);
    assert_eq!(
        (&l[0]["role"], &l[1]["role"], &l[1]["feedback"]),
        (&json!("user"), &json!("bot"), &json!("Too short"))
    );

    // The same filters choose what is deleted.
    let del = async |q: &str| {
        let path = format!("/chatmessage/{id}?{q}");
        a.ok(Method::DELETE, &path, Value::Null).await
    };
    del(negative).await;
    assert_eq!(
        contents(&list("").await),
        ["u1", "ok", "u2", "ok", "e2", "ok"]
    );
    del("chatType=EXTERNAL").await;
    del("sessionId=other").await;
    assert_eq!(stats("").await["totalMessages"], 4);
    assert_eq!(stats("").await["totalFeedback"], 1);
    assert_eq!(a.get(&to).await.as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn calls_over_the_limit_are_refused() {
    let a = App::new().await;
    let id = a.flow(chat_flow("ok", 0, chat_start())).await;
    let limit = |on: bool| json!({"rateLimit": {"status": on, "limitMax": "2", "limitDuration": "60", "limitMsg": "Quota reached"}});
    a.configure(&id, "apiConfig", limit(true)).await;
    let from = |ip: &str| {
        let req = Request::builder()
            .method(Method::POST)
            .uri(format!("/api/v1/prediction/{id}"))
            .header(header::CONTENT_TYPE, "application/json")
            .header("x-forwarded-for", ip);
        call(
            &a.router,
            req.body(Body::from(json!({"question": "Hi"}).to_string()))
                .unwrap(),
        )
    };
    for _ in 0..2 {
        assert_eq!(from("203.0.113.7").await.status, 200);
    }
    let r = from("203.0.113.7").await;
    assert_eq!((r.status.as_u16(), r.text.as_str()), (429, "Quota reached"));
    assert!(r.headers.contains_key(header::RETRY_AFTER));
    // Another client, and the test panel of the editor, are not concerned.
    assert_eq!(from("203.0.113.8").await.status, 200);
    a.ask(&id, "internal-prediction", "c", "Hi").await;
    // The limit is lifted at once.
    a.configure(&id, "apiConfig", limit(false)).await;
    assert_eq!(from("203.0.113.7").await.status, 200);
}

#[tokio::test]
async fn webhooks_and_mcp_clients_have_the_same_limit() {
    let a = App::new().await;
    let limit = json!({"rateLimit": {"status": true, "limitMax": 1, "limitDuration": 60, "limitMsg": "Quota reached"}});
    let start = json!({"startInputType": "webhookTrigger", "webhookMethod": "POST"});
    let hook = a.flow(chat_flow("ok", 0, start)).await;
    let tool = a.flow(chat_flow("ok", 0, chat_start())).await;
    let conf = format!("/mcp-server/{tool}");
    let c = json!({"toolName": "greet", "description": "Says hello"});
    let token = s(&a.ok(Method::POST, &conf, c).await, "token");
    let ping = json!({"jsonrpc": "2.0", "id": 1, "method": "ping", "params": {}});
    for (flow, path, body) in [
        (&hook, format!("/webhook/{hook}"), json!({})),
        (&tool, format!("/mcp/{tool}"), ping),
    ] {
        a.configure(flow, "apiConfig", limit.clone()).await;
        for status in [200, 429] {
            let req = Request::post(format!("/api/v1{path}"))
                .header(header::HOST, "127.0.0.1:3011")
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::ACCEPT, "application/json, text/event-stream")
                .header(header::AUTHORIZATION, format!("Bearer {token}"));
            let r = call(&a.router, req.body(Body::from(body.to_string())).unwrap()).await;
            assert_eq!(r.status, status, "{path}: {}", r.text);
        }
    }
}

fn s(v: &Value, k: &str) -> String {
    v[k].as_str().unwrap().to_string()
}

#[tokio::test]
async fn the_settings_have_their_own_permission() {
    let a = App::new().await;
    let id = a.flow(chat_flow("ok", 0, chat_start())).await;
    let role = json!(["agentflows:view", "agentflows:config"]);
    let b = accounts::member(&a, "bob@example.com", role).await;
    let c = json!({"chatFeedback": {"status": true}, "postProcessing": {"enabled": false, "customFunction": "secret"}});
    b.configure(&id, "chatbotConfig", c).await;
    // The diagram is not one of them.
    let both = json!({"flowData": "{}", "chatbotConfig": "{}"});
    let r = b.req(Method::PUT, &format!("/chatflows/{id}"), both).await;
    assert_eq!(r.status, 403, "{}", r.text);
    // The visitors do not receive the code that rewrites the answers.
    let public = a.get(&format!("/public-chatflows/{id}")).await;
    let c = s(&public, "chatbotConfig");
    assert!(c.contains("chatFeedback") && !c.contains("secret"), "{c}");
}

#[tokio::test]
async fn only_the_parameters_turned_on_are_overridden() {
    let a = App::new().await;
    let start =
        json!({"startInputType": "chatInput", "startState": [{"key": "tone", "value": "calm"}]});
    let mut flow = chat_flow("ok", 0, start);
    flow["nodes"][1]["data"]["inputs"]["llmModelConfig"]["FLOWISE_CREDENTIAL_ID"] = json!("");
    let id = a.flow(flow).await;
    let list = a.get(&format!("/flow-config/{id}")).await;
    let find = |node: &str, name: &str| {
        let l = list.as_array().unwrap();
        l.iter()
            .find(|p| p["node"] == node && p["name"] == name)
            .cloned()
    };
    let config = find("LLM", "llmModelConfig").unwrap();
    assert_eq!(config["label"], "Model Config");
    assert_eq!(
        (
            &config["schema"]["mockReply"],
            &config["schema"]["mockDelayMs"]
        ),
        (&json!("string"), &json!("number"))
    );
    assert!(config["schema"]["FLOWISE_CREDENTIAL_ID"].is_null());
    assert_eq!(
        find("Start", "startState").unwrap()["schema"]["key"],
        "string"
    );
    // Hidden parameters have no effect: they are not offered.
    assert!(find("Start", "webhookMethod").is_none());

    let ask = async |over: Value| {
        let body = json!({"question": "Hi", "overrideConfig": over});
        a.ok(Method::POST, &format!("/prediction/{id}"), body).await
    };
    let over = json!({"llmModelConfig": {"mockReply": "changed"}, "startState": {"tone": "loud"}});
    assert_eq!(ask(over.clone()).await["text"], "ok");
    let on = json!({"overrideConfig": {"status": true, "nodes": {"LLM": [{"name": "llmModelConfig", "enabled": true}]}}});
    a.configure(&id, "apiConfig", on).await;
    let r = ask(over.clone()).await;
    let tone = |r: &Value| r["agentFlowExecutedData"][0]["data"]["state"]["tone"].clone();
    assert_eq!((&r["text"], tone(&r)), (&json!("changed"), json!("calm")));
    let on = json!({"overrideConfig": {"status": true, "nodes": {"Start": [{"name": "startState", "enabled": true}]}}});
    a.configure(&id, "apiConfig", on).await;
    let r = ask(over).await;
    assert_eq!((&r["text"], tone(&r)), (&json!("ok"), json!("loud")));
}

#[tokio::test(flavor = "multi_thread")]
async fn answers_are_rewritten_by_a_function() {
    let a = App::new().await;
    let id = a.flow(chat_flow("raw", 0, chat_start())).await;
    let set = async |code: &str| {
        let code = json!(code).to_string();
        let c = json!({"postProcessing": {"enabled": true, "customFunction": code}});
        a.configure(&id, "chatbotConfig", c).await;
        let s = a.get(&format!("/chatflows-streaming/{id}")).await;
        assert_eq!(s["isStreaming"], false);
    };
    set("return `${$flow.rawOutput} ${$flow.input} ${$flow.chatHistory.length}`").await;
    // A stream is asked: the whole answer comes at once, in JSON.
    let body = json!({"question": "Hi", "chatId": "c", "streaming": true});
    let r = a
        .ok(Method::POST, &format!("/internal-prediction/{id}"), body)
        .await;
    assert_eq!(r["text"], "raw Hi 2");
    let m = a.get(&format!("/chatmessage/{id}?chatId=c")).await;
    assert_eq!(contents(&m), ["Hi", "raw Hi 2"]);

    set("return {n: 1}").await;
    let r = a.ask(&id, "prediction", "d", "Hi").await;
    assert_eq!(r["text"], "```json\n{\n  \"n\": 1\n}\n```");
    // The answer of the flow is kept when the function fails or returns nothing.
    for code in ["throw new Error('x')", "const a = 1"] {
        set(code).await;
        assert_eq!(a.ask(&id, "prediction", "e", "Hi").await["text"], "raw");
    }
}
