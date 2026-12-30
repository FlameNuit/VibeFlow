use super::*;
use axum::body::{Body, to_bytes};
use axum::extract::Request;
use axum::response::Response;
use std::path::PathBuf;
use std::sync::Mutex;
use tokio_util::sync::CancellationToken;

/// `method address` and body of each call.
type Seen = Arc<Mutex<Vec<(String, Value)>>>;

fn action(slug: &str, app: &str, no_auth: bool) -> Value {
    json!({"slug": slug, "name": slug, "description": format!("About {slug}"), "toolkit": {"slug": app}, "no_auth": no_auth, "version": "20251201_01",
        "input_parameters": {"type": "object", "title": "R", "properties": {"to": {"type": "string", "description": "Address"}}, "required": ["to"]}})
}

fn account(id: &str, app: &str, status: &str) -> Value {
    json!({"id": id, "toolkit": {"slug": app}, "status": status, "user_id": "ada", "created_at": "2025-12-01T10:00:00Z",
        "state": {"val": {"access_token": "account-token"}}, "data": {"access_token": "account-token"}})
}

fn answer(call: &str, body: &Value) -> (u16, Value) {
    let (path, query) = call.split_once('?').unwrap_or((call, ""));
    let v = match path {
        "GET /api/v3.1/toolkits" if query.contains("cursor=next") => {
            json!({"items": [{"slug": "gmail", "name": "Gmail", "meta": {"description": "Mail"}}], "next_cursor": null})
        }
        "GET /api/v3.1/toolkits" => {
            json!({"items": [{"slug": "slack", "name": "slack", "meta": {"description": "Chat"}}], "next_cursor": "next"})
        }
        "GET /api/v3.1/connected_accounts" if query.contains("gmail") => json!({"items": [
            account("ca_1", "gmail", "ACTIVE"), account("ca_old", "gmail", "EXPIRED"), account("ca_2", "slack", "ACTIVE")]}),
        "GET /api/v3.1/connected_accounts" => json!({"items": []}),
        "GET /api/v3.1/connected_accounts/ca_1" => account("ca_1", "gmail", "ACTIVE"),
        "GET /api/v3.1/connected_accounts/ca_old" => account("ca_old", "gmail", "EXPIRED"),
        "GET /api/v3.1/connected_accounts/ca_2" => account("ca_2", "slack", "ACTIVE"),
        "GET /api/v3.1/tools" => {
            let all = [
                action("GMAIL_SEND", "gmail", false),
                action("GMAIL_LIST", "gmail", false),
                action("SLACK_POST", "slack", false),
                action("NEWS_TOP", "news", true),
            ];
            let kept: Vec<&Value> = all
                .iter()
                .filter(|a| {
                    let app = format!("toolkit_slug={}&", text(&a["toolkit"], "slug"));
                    query.contains(&app) || query.contains(text(a, "slug"))
                })
                .collect();
            json!({"items": kept})
        }
        "POST /api/v3.1/tools/execute/GMAIL_SEND" => match body["arguments"]["to"].as_str() {
            Some("nobody") => {
                json!({"successful": false, "error": "No such address (very-secret)", "data": {}})
            }
            Some("limit") => return (429, json!({"error": {"message": "Slow down"}})),
            _ => json!({"successful": true, "error": null, "data": {"id": "m1"}}),
        },
        "POST /api/v3.1/tools/execute/NEWS_TOP" => {
            json!({"successful": true, "data": {"news": []}})
        }
        _ => {
            let e = json!({"message": "Not found", "suggested_fix": "Check very-secret"});
            return (404, json!({"error": e}));
        }
    };
    (200, v)
}

async fn service() -> (ToolEnv, Seen) {
    let seen = Seen::default();
    let log = seen.clone();
    let app = axum::Router::new().fallback(move |req: Request| {
        let log = log.clone();
        async move {
            let (p, body) = req.into_parts();
            let bytes = to_bytes(body, 1 << 20).await.unwrap();
            let body: Value = serde_json::from_slice(&bytes).unwrap_or_default();
            let call = format!("{} {}", p.method, p.uri);
            let (status, v) = if p.headers["x-api-key"] == "very-secret" {
                answer(&call, &body)
            } else {
                (401, json!({"error": {"message": "Invalid API key"}}))
            };
            log.lock().unwrap().push((call, body));
            Response::builder()
                .status(status)
                .body(Body::from(v.to_string()))
                .unwrap()
        }
    });
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut env = ToolEnv::new(PathBuf::from("."));
    env.composio_api = format!("http://{}/", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    (env, seen)
}

fn map(v: Value) -> Map<String, Value> {
    v.as_object().unwrap().clone()
}

fn key(k: &str) -> Map<String, Value> {
    map(json!({"composioApi": k}))
}

fn ctx() -> ToolCallContext {
    ToolCallContext {
        chat_id: "c".into(),
        session_id: "s".into(),
        flow_id: "f".into(),
        input: String::new(),
        state: Default::default(),
        project_dir: None,
        cancel: CancellationToken::new(),
        artifacts: Default::default(),
        sink: std::sync::Arc::new(vibeflow_node_api::runtime::NullSink),
    }
}

#[tokio::test]
async fn lists_of_the_form() {
    let (env, _) = service().await;
    let list = async |method: &str, app: &str| {
        let config = map(json!({"appName": app}));
        composio_choices(method, &config, &key(" very-secret "), &env).await
    };
    let c = |a: &str, b: &str, d: &str| (a.to_string(), b.to_string(), d.to_string());
    // Two pages, in the order of the alphabet.
    let apps = list("listApps", "").await.unwrap();
    assert_eq!(
        apps,
        [c("Gmail", "gmail", "Mail"), c("slack", "slack", "Chat")]
    );
    // Only the active accounts of the app.
    let accounts = list("listConnections", "GMAIL").await.unwrap();
    assert_eq!(accounts, [c("ada", "ca_1", "Created: 2025-12-01")]);
    let none = list("listConnections", "news").await.unwrap();
    assert_eq!(none[0].1, NO_ACCOUNT);
    let e = list("listConnections", "slack").await.unwrap_err();
    assert!(e.contains("no active connection for slack"), "{e}");
    let actions = list("listActions", "gmail").await.unwrap();
    let slugs: Vec<&str> = actions.iter().map(|a| a.1.as_str()).collect();
    assert_eq!(slugs, ["GMAIL_LIST", "GMAIL_SEND"]);
    assert_eq!(
        list("listActions", "").await.unwrap_err(),
        "choose an app first"
    );

    let config = Map::new();
    let e = composio_choices("listApps", &config, &key("other"), &env).await;
    assert_eq!(
        e.unwrap_err(),
        "Composio refuses the API key. Invalid API key"
    );
    let e = composio_choices("listApps", &config, &key(""), &env).await;
    assert!(e.unwrap_err().contains("connect a Composio credential"));
}

#[tokio::test]
async fn actions_are_run_with_the_account() {
    let (env, seen) = service().await;
    // Old flows keep their choices in a text.
    let config = map(
        json!({"appName": "gmail", "connectedAccountId": "ca_1", "actions": "[\"gmail_send\",\"GMAIL_LIST\"]"}),
    );
    let tools = composio_tools(&config, &key("very-secret"), &env)
        .await
        .unwrap();
    let names: Vec<String> = tools.iter().map(|t| t.name()).collect();
    assert_eq!(names, ["GMAIL_LIST", "GMAIL_SEND"]);
    let send = &tools[1];
    assert_eq!(send.description(), "About GMAIL_SEND");
    assert_eq!(send.schema()["required"], json!(["to"]));

    let r = send.call(json!({"to": "ada@example.com"}), &ctx()).await;
    assert_eq!(r.unwrap(), r#"{"id":"m1"}"#);
    let last = seen.lock().unwrap().last().unwrap().clone();
    assert_eq!(last.0, "POST /api/v3.1/tools/execute/GMAIL_SEND");
    assert_eq!(
        last.1,
        json!({"connected_account_id": "ca_1", "user_id": "ada", "version": "20251201_01", "arguments": {"to": "ada@example.com"}})
    );

    let e = send
        .call(json!({"to": "nobody"}), &ctx())
        .await
        .unwrap_err();
    assert_eq!(e.to_string(), "GMAIL_SEND: No such address (***)");
    let e = send.call(json!({"to": "limit"}), &ctx()).await.unwrap_err();
    assert!(
        e.to_string().contains("too many requests. Slow down"),
        "{e}"
    );
    let c = ctx();
    c.cancel.cancel();
    let e = send.call(json!({}), &c).await;
    assert!(matches!(e, Err(NodeError::Aborted | NodeError::Message(_))));
}

#[tokio::test]
async fn wrong_choices_are_explained() {
    let (env, seen) = service().await;
    let make = async |app: &str, account: &str, actions: Value| {
        let config =
            map(json!({"appName": app, "connectedAccountId": account, "actions": actions}));
        match composio_tools(&config, &key("very-secret"), &env).await {
            Ok(t) => t.iter().map(|t| t.name()).collect::<Vec<_>>().join(","),
            Err(e) => e.to_string(),
        }
    };
    let send = || json!(["GMAIL_SEND"]);
    for (app, account, actions, why) in [
        ("", "ca_1", send(), "choose an app"),
        ("gmail", "ca_1", json!([]), "choose at least one action"),
        ("gmail", "", send(), "choose a connected account for gmail"),
        ("gmail", "ca_old", send(), "no longer active (EXPIRED)"),
        ("gmail", "ca_2", send(), "belongs to slack, not to gmail"),
        (
            "slack",
            "ca_2",
            send(),
            "GMAIL_SEND belongs to gmail, not to slack",
        ),
        (
            "gmail",
            "ca_1",
            json!(["GMAIL_GONE"]),
            "GMAIL_GONE does not exist",
        ),
        (
            "gmail",
            "old-id",
            send(),
            "Not found Check *** Choose the connected account again",
        ),
        ("gmail", "..", send(), "an identifier is not valid"),
    ] {
        let r = make(app, account, actions).await;
        assert!(r.starts_with("Composio: ") && r.contains(why), "{why}: {r}");
    }
    // An identifier is one part of the address, whatever it holds.
    make("gmail", "../../x?y", send()).await;
    let last = seen.lock().unwrap().last().unwrap().0.clone();
    assert_eq!(last, "GET /api/v3.1/connected_accounts/..%2F..%2Fx%3Fy");
    // An app without authentication needs no account.
    for account in ["", NO_ACCOUNT] {
        assert_eq!(make("news", account, json!(["NEWS_TOP"])).await, "NEWS_TOP");
    }
}
