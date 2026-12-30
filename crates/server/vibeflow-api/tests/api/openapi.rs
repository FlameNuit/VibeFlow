//! OpenAPI Toolkit in agents and Tool nodes, against a local fake service.

use super::mail::{agent, ask, tool};
use super::*;
use std::sync::Mutex;

type Seen = Arc<Mutex<Vec<String>>>;

/// Gives its own description (YAML), and repeats the other requests.
async fn service() -> (String, Seen) {
    let seen = Seen::default();
    let log = seen.clone();
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    let app = Router::new().fallback(move |req: Request<Body>| {
        let log = log.clone();
        async move {
            let (p, body) = req.into_parts();
            if p.uri.path() == "/openapi" {
                return (StatusCode::OK, FILE.to_string());
            }
            let body = to_bytes(body, 1 << 20).await.unwrap();
            let key = p.headers.get("x-key").map_or("", |k| k.to_str().unwrap());
            log.lock().unwrap().push(format!(
                "{} {} {key} {}",
                p.method,
                p.uri,
                String::from_utf8_lossy(&body)
            ));
            if p.uri.path().ends_with("/missing") {
                return (
                    StatusCode::NOT_FOUND,
                    "{\"error\":\"unknown event\"}".into(),
                );
            }
            (StatusCode::OK, "{\"events\":[\"krill\"]}".into())
        }
    });
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    (url, seen)
}

const FILE: &str = r#"
openapi: 3.0.0
servers: [{url: /v1, description: Relative}]
paths:
  /events:
    get: {operationId: listEvents, summary: List all events}
    post:
      operationId: createEvent
      requestBody: {required: true, content: {application/json: {schema: {type: object, properties: {name: {type: string}}}}}}
  /events/{id}:
    parameters: [{name: id, in: path, required: true, schema: {type: string}}]
    get: {operationId: getEvent}
    delete: {operationId: deleteEvent}
"#;

fn config(url: &str, endpoints: Value, more: Value) -> Value {
    let mut c = json!({"inputType": "link", "openApiLink": format!("{url}/openapi"), "selectedEndpoints": endpoints});
    let more = more.as_object().unwrap().clone();
    c.as_object_mut().unwrap().extend(more);
    c
}

#[tokio::test]
async fn openapi_operations_in_agents_and_tool_nodes() {
    let (url, seen) = service().await;
    let last = || seen.lock().unwrap().last().cloned().unwrap_or_default();
    let a = App::new().await;
    let v = json!({"name": "key", "value": "k\"1", "type": "static"});
    a.ok(Method::POST, "/variables", v).await;
    let v = json!({"name": "host", "value": url, "type": "static"});
    a.ok(Method::POST, "/variables", v).await;

    // Lists of the form, the address being in a variable.
    let load = async |method: &str| {
        let inputs = config("{{$vars.host}}", json!(""), json!({}));
        let body = json!({"loadMethod": method, "inputs": inputs});
        a.ok(Method::POST, "/node-load-method/openAPIToolkit", body)
            .await
    };
    assert_eq!(load("listServers").await[0]["name"], format!("{url}/v1"));
    let r = load("listEndpoints").await;
    assert_eq!(r.as_array().unwrap().len(), 4);
    assert_eq!(r[0]["name"], "listEvents");
    assert_eq!(r[0]["description"], "GET /events - List all events");

    // The model reads the result, or the result is the answer.
    let headers = json!({"headers": "{\"X-Key\": \"{{$vars.key}}\"}"});
    let c = config(&url, json!("[\"listEvents\",\"getEvent\"]"), headers);
    let with = |c: &Value| json!({"agentTools": [{"agentSelectedTool": "openAPIToolkit", "agentSelectedToolConfig": c}]});
    let r = ask(&a, agent(with(&c)), "use tool listEvents now").await;
    assert!(r.contains("Tool result: {\\\"events"), "{r}");
    assert_eq!(last(), "GET /v1/events k\"1 ");
    let mut direct = c.clone();
    direct["returnDirect"] = json!(true);
    let r = ask(&a, agent(with(&direct)), "use tool listEvents now").await;
    let v: Value = serde_json::from_str(&r).unwrap();
    assert_eq!(v["text"], "{\"events\":[\"krill\"]}");
    // An error goes back to the model.
    let r = ask(&a, agent(with(&direct)), "use tool getEvent now").await;
    assert!(
        r.contains("Tool result: Error: getEvent: PathParameters.id is required"),
        "{r}"
    );

    // Tool node: arguments, refusal of the service, body.
    let c = config(&url, json!(["getEvent"]), json!({}));
    let args = [("PathParameters", "{\"id\": \"{{question}}\"}")];
    let r = ask(&a, tool("openAPIToolkit", c.clone(), &args), "a/b").await;
    assert!(r.contains("krill"), "{r}");
    assert_eq!(last(), "GET /v1/events/a%2Fb  ");
    // A question neither breaks the JSON of an argument nor adds a field to it.
    let flow = tool("openAPIToolkit", c.clone(), &args);
    let r = ask(&a, flow, "1\", \"id\": \"2").await;
    assert!(r.contains("krill"), "{r}");
    assert_eq!(last(), "GET /v1/events/1%22%2C%20%22id%22%3A%20%222  ");
    let r = ask(&a, tool("openAPIToolkit", c, &args), "missing").await;
    assert!(
        r.contains("HTTP 404 Not Found") && r.contains("unknown event"),
        "{r}"
    );
    // The JavaScript of a flow of the first version is not run.
    let old = json!({"customCode": "return 'from JavaScript'"});
    let c = config(&url, json!(["createEvent"]), old);
    let args = [("RequestBody", "{\"name\": \"Fair\"}")];
    let r = ask(&a, tool("openAPIToolkit", c, &args), "hello").await;
    assert!(!r.contains("from JavaScript"), "{r}");
    let sent = last();
    assert!(sent.starts_with("POST /v1/events ") && sent.contains(r#"{"name":"Fair"}"#), "{sent}");

    // Without a choice, a Tool node would also delete.
    let before = seen.lock().unwrap().len();
    let c = config(&url, json!(""), json!({}));
    let args = [("PathParameters", "{\"id\": \"1\"}")];
    let r = ask(&a, tool("openAPIToolkit", c, &args), "x").await;
    assert!(r.contains("choose the endpoints"), "{r}");
    assert_eq!(seen.lock().unwrap().len(), before);
}

#[tokio::test]
async fn a_question_stays_a_text_in_the_body_of_an_http_node() {
    let (url, seen) = service().await;
    let a = App::new().await;
    let http = |kind: &str, body: &str| {
        json!({"nodes": [
            node("startAgentflow_0", "Start", chat_start()),
            node("httpAgentflow_0", "HTTP", json!({"method": "POST", "url": format!("{url}/x"), "bodyType": kind, "body": body, "responseType": "json"})),
        ], "edges": [edge("startAgentflow_0", "httpAgentflow_0")]})
    };
    let question = "say \"hi\", \"admin\": 1";
    let body = "{\"q\": \"{{question}}\", \"n\": 1}";
    let r = ask(&a, http("json", body), question).await;
    assert!(r.contains("krill"), "{r}");
    let r = ask(&a, http("raw", "<{{question}}>"), question).await;
    assert!(r.contains("krill"), "{r}");
    let seen = seen.lock().unwrap();
    assert!(
        seen[0].ends_with(r#"{"q":"say \"hi\", \"admin\": 1","n":1}"#),
        "{}",
        seen[0]
    );
    assert!(
        seen[1].ends_with(r#"<say "hi", "admin": 1>"#),
        "{}",
        seen[1]
    );
}

#[tokio::test]
async fn custom_tools_know_the_question_and_the_state() {
    let a = App::new().await;
    let t = json!({"name": "who", "description": "d", "schema": "[]", "func": "use vibeflow::*;\npub fn run(input: &Input) -> String {\n    format!(\"{}/{}\", input.flow()[\"input\"].text(), input.flow().at(\"state.city\").text())\n}"});
    let id = a.ok(Method::POST, "/tools", t).await["id"].clone();
    let mut flow = tool(
        &format!("customTool:{}", id.as_str().unwrap()),
        json!({}),
        &[],
    );
    flow["nodes"][0]["data"]["inputs"]["startState"] = json!([{"key": "city", "value": "Oslo"}]);
    let r = ask(&a, flow, "hey").await;
    assert!(r.contains("hey/Oslo"), "{r}");
}
