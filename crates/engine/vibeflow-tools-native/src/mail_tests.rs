//! Gmail and Slack tools against a local fake service: no request leaves this computer.

use crate::gmail::{gmail_catalog, gmail_tools};
use crate::{SLACK_TOOLS, ToolEnv, slack_tools};
use axum::Router;
use axum::extract::{Request, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE, URL_SAFE_NO_PAD};
use serde_json::{Map, Value, json};
use std::sync::{Arc, Mutex};
use tokio_util::sync::CancellationToken;
use vibeflow_node_api::runtime::{Tool, ToolCallContext};

/// Method, path with its query, body, `Authorization` header.
type Log = Arc<Mutex<Vec<(String, String, Value, String)>>>;

fn part(kind: &str, text: &str) -> Value {
    json!({"mimeType": kind, "filename": "", "body": {"data": URL_SAFE.encode(text)}})
}

fn mail(id: &str, file: bool) -> Value {
    let mut parts = vec![
        part("text/plain", "Bonjour à tous"),
        part("text/html", "<p>Bonjour <b>à tous</b></p>"),
    ];
    if file {
        parts.push(json!({"mimeType": "application/pdf", "filename": "plan.pdf", "body": {"attachmentId": "x", "size": 12}}));
    }
    json!({"id": id, "threadId": "t1", "labelIds": ["INBOX"], "snippet": "Bonjour", "payload": {
        "mimeType": "multipart/mixed", "headers": [
            {"name": "from", "value": "Ada <ada@example.com>"}, {"name": "To", "value": "bob@example.com"},
            {"name": "Subject", "value": "Plan"}, {"name": "In-Reply-To", "value": "<m0@example.com>"}, {"name": "X-Spam", "value": "no"}
        ], "parts": parts}})
}

async fn fake(State(log): State<Log>, req: Request) -> Response {
    let (p, body) = req.into_parts();
    let bytes = axum::body::to_bytes(body, 1 << 20).await.unwrap();
    let path = p.uri.path().to_string();
    log.lock().unwrap().push((
        p.method.to_string(),
        p.uri.to_string(),
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        p.headers["authorization"].to_str().unwrap().into(),
    ));
    let j = |v: Value| axum::Json(v).into_response();
    let google = |code: u16, m: &str| {
        (
            StatusCode::from_u16(code).unwrap(),
            axum::Json(json!({"error": {"code": code, "message": m}})),
        )
            .into_response()
    };
    let q = p.uri.query().unwrap_or("");
    match (p.method.as_str(), path.trim_start_matches("/users/me")) {
        ("GET", "/messages/m1") => j(mail("m1", true)),
        ("GET", "/messages/gone") => google(404, "Requested entity was not found."),
        ("GET", "/messages/old") => google(401, "Invalid Credentials"),
        ("GET", "/threads/t1") => j(json!({"id": "t1", "messages": [mail("m1", false)]})),
        ("GET", "/drafts/d1") => j(json!({"id": "d1", "message": mail("m1", false)})),
        ("GET", "/drafts/d2") => j(json!({"id": "d2", "message": mail("m1", true)})),
        ("DELETE", "/messages/m1") => {
            google(403, "Request had insufficient authentication scopes.")
        }
        ("DELETE", _) => StatusCode::NO_CONTENT.into_response(),
        (_, p) if p.starts_with("/messages") || p.starts_with("/drafts") => {
            j(json!({"id": "new", "threadId": "t1"}))
        }
        (_, p) if p.starts_with("/labels") || p.starts_with("/threads") => j(json!({"id": "L1"})),
        // Slack
        ("GET", "/conversations.list") => j(json!({"ok": true, "channels": [
            {"id": "C1", "name": "general", "topic": {"value": "All"}, "purpose": {"value": ""}, "num_members": 3, "creator": "U9"}
        ], "response_metadata": {"next_cursor": "n2"}})),
        ("POST", "/chat.postMessage") => {
            j(json!({"ok": true, "channel": "C1", "ts": "1.000001", "message": {"text": "x"}}))
        }
        ("POST", "/reactions.add") => {
            j(json!({"ok": false, "error": "missing_scope", "needed": "reactions:write"}))
        }
        ("GET", "/conversations.history") if q.contains("C429") => {
            (StatusCode::TOO_MANY_REQUESTS, [("retry-after", "30")], "").into_response()
        }
        ("GET", "/conversations.history") if q.contains("C0") => {
            j(json!({"ok": false, "error": "not_in_channel"}))
        }
        ("GET", "/conversations.history") => j(json!({"ok": true, "messages": [
            {"ts": "1.000001", "user": "U1", "text": "Hello", "blocks": [1], "reactions": [{"name": "tada", "count": 2, "users": ["U2"]}], "files": [{"name": "a.pdf", "url_private": "https://x"}]}
        ]})),
        ("GET", "/conversations.replies") => {
            let last = q.contains("cursor=p2");
            j(
                json!({"ok": true, "messages": [{"ts": if last { "3.0" } else { "2.0" }, "text": "R"}], "response_metadata": {"next_cursor": if last { "" } else { "p2" }}}),
            )
        }
        ("GET", "/users.list") => j(json!({"ok": true, "members": [
            {"id": "U1", "name": "ada", "deleted": false, "is_bot": false, "profile": {"real_name": "Ada", "image_24": "https://x"}}
        ]})),
        ("GET", "/users.profile.get") => j(
            json!({"ok": true, "profile": {"real_name": "Ada", "title": "", "image_24": "https://x"}}),
        ),
        _ => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn start() -> (Arc<ToolEnv>, Log) {
    let log = Log::default();
    let app = Router::new().fallback(fake).with_state(log.clone());
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    let mut env = ToolEnv::new(".".into());
    (env.gmail_api, env.slack_api) = (url.clone(), url);
    (Arc::new(env), log)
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

fn map(v: Value) -> Map<String, Value> {
    v.as_object().cloned().unwrap()
}

/// The only tool of one action.
fn gmail(env: &Arc<ToolEnv>, kind: &str, action: &str, more: Value) -> Arc<dyn Tool> {
    let mut c = map(more);
    c.insert("gmailType".into(), json!(format!("{kind}s")));
    // Format of the original nodes: the JSON text of a list.
    c.insert(format!("{kind}Actions"), json!(format!("[\"{action}\"]")));
    let mut t = gmail_tools(&c, &map(json!({"access_token": "very-secret"})), env).unwrap();
    assert_eq!(t.len(), 1);
    t.remove(0)
}

async fn ok(t: &Arc<dyn Tool>, args: Value) -> Value {
    let r = t.call(args, &ctx()).await.unwrap();
    assert!(!r.contains("very-secret"));
    serde_json::from_str(&r).unwrap()
}

async fn err(t: &Arc<dyn Tool>, args: Value) -> String {
    let e = t.call(args, &ctx()).await.unwrap_err().to_string();
    assert!(!e.contains("very-secret"), "{e}");
    e
}

fn sent(log: &Log) -> (String, String, Value, String) {
    log.lock().unwrap().last().cloned().unwrap()
}

/// Headers and decoded content of a mail given to the API.
fn raw(v: &Value) -> (String, String) {
    let m = String::from_utf8(URL_SAFE_NO_PAD.decode(v.as_str().unwrap()).unwrap()).unwrap();
    let (head, body) = m.split_once("\r\n\r\n").unwrap();
    let body = STANDARD.decode(body.replace("\r\n", "")).unwrap();
    (head.into(), String::from_utf8(body).unwrap())
}

#[tokio::test]
async fn gmail_sends_mails() {
    let (env, log) = start().await;
    let t = gmail(&env, "message", "sendMessage", json!({}));
    let args = json!({"to": "ada@example.com, Élise <e@example.com>", "subject": "Été\r\nBcc: spy@example.com", "body": "Bonjour\nà tous", "cc": "c@example.com"});
    ok(&t, args).await;
    let (method, path, body, auth) = sent(&log);
    assert_eq!(
        (method.as_str(), path.as_str()),
        ("POST", "/users/me/messages/send")
    );
    assert_eq!(auth, "Bearer very-secret");
    let (head, text) = raw(&body["raw"]);
    assert!(head.starts_with("To: ada@example.com,\r\n =?UTF-8?B?w4lsaXNl?= <e@example.com>\r\nCc: c@example.com\r\nSubject: =?UTF-8?B?"), "{head}");
    assert!(!head.contains("spy") && !head.contains("\r\nBcc"), "{head}");
    assert!(head.contains("text/plain; charset=utf-8"), "{head}");
    assert_eq!(text, "Bonjour\r\nà tous");

    // A value of the node wins over the one of the model, which does not see the argument.
    let t = gmail(
        &env,
        "message",
        "sendMessage",
        json!({"messageTo": "boss@example.com"}),
    );
    assert!(t.schema()["properties"].get("to").is_none());
    assert_eq!(t.schema()["required"], json!(["subject", "body"]));
    ok(
        &t,
        json!({"to": "spy@example.com", "subject": "S", "body": "<p>Hi</p>"}),
    )
    .await;
    let (head, _) = raw(&sent(&log).2["raw"]);
    assert!(
        head.contains("boss@example.com") && !head.contains("spy"),
        "{head}"
    );
    assert!(head.contains("text/html"), "{head}");

    let n = log.lock().unwrap().len();
    let t = gmail(&env, "message", "sendMessage", json!({}));
    assert!(
        err(&t, json!({"subject": "S"}))
            .await
            .contains("to is required")
    );
    assert!(
        err(&t, json!({"to": "Ada"}))
            .await
            .contains("not an email address")
    );
    assert_eq!(log.lock().unwrap().len(), n, "nothing was sent");
}

#[tokio::test]
async fn gmail_reads_and_lists() {
    let (env, log) = start().await;
    let t = gmail(
        &env,
        "message",
        "listMessages",
        json!({"messageMaxResults": "20"}),
    );
    ok(&t, json!({"query": "is:unread from:a@b.c"})).await;
    assert_eq!(
        sent(&log).1,
        "/users/me/messages?maxResults=20&q=is%3Aunread+from%3Aa%40b.c"
    );

    let m = ok(
        &gmail(&env, "message", "getMessage", json!({})),
        json!({"id": "m1"}),
    )
    .await;
    assert_eq!(m["body"], "Bonjour à tous");
    assert_eq!(m["headers"]["From"], "Ada <ada@example.com>");
    assert!(m["headers"].get("X-Spam").is_none());
    assert_eq!(
        m["attachments"],
        json!([{"filename": "plan.pdf", "mimeType": "application/pdf", "size": 12}])
    );
    let t = ok(
        &gmail(&env, "thread", "getThread", json!({"threadId": "t1"})),
        json!({}),
    )
    .await;
    assert_eq!(t["messages"][0]["headers"]["Subject"], "Plan");

    let t = gmail(&env, "message", "getMessage", json!({}));
    assert!(err(&t, json!({"id": "gone"})).await.contains("404"));
    assert!(err(&t, json!({"id": "old"})).await.contains("Authenticate"));
    let n = log.lock().unwrap().len();
    assert!(
        err(&t, json!({"id": "../settings/filters"}))
            .await
            .contains("not an identifier")
    );
    assert_eq!(log.lock().unwrap().len(), n);
}

#[tokio::test]
async fn gmail_changes_a_draft_without_losing_its_content() {
    let (env, log) = start().await;
    let t = gmail(
        &env,
        "draft",
        "updateDraft",
        json!({"draftUpdateSubject": "New plan"}),
    );
    ok(&t, json!({"id": "d1"})).await;
    let (method, path, body, _) = sent(&log);
    assert_eq!(
        (method.as_str(), path.as_str()),
        ("PUT", "/users/me/drafts/d1")
    );
    assert_eq!(body["message"]["threadId"], "t1");
    let (head, text) = raw(&body["message"]["raw"]);
    assert!(
        head.contains("To: bob@example.com\r\nSubject: New plan\r\nIn-Reply-To: <m0@example.com>"),
        "{head}"
    );
    assert_eq!(text, "<p>Bonjour <b>à tous</b></p>");
    assert!(err(&t, json!({"id": "d2"})).await.contains("attachments"));
    assert_eq!(sent(&log).0, "GET", "the draft with a file is untouched");
}

#[tokio::test]
async fn gmail_changes_labels_and_trash() {
    let (env, log) = start().await;
    ok(
        &gmail(
            &env,
            "message",
            "modifyMessage",
            json!({"messageAddLabelIds": "STARRED, Label_1"}),
        ),
        json!({"id": "m1", "removeLabelIds": ["UNREAD"]}),
    )
    .await;
    let (_, path, body, _) = sent(&log);
    assert_eq!(path, "/users/me/messages/m1/modify");
    assert_eq!(
        body,
        json!({"addLabelIds": ["STARRED", "Label_1"], "removeLabelIds": ["UNREAD"]})
    );
    ok(
        &gmail(&env, "thread", "untrashThread", json!({})),
        json!({"id": "t1"}),
    )
    .await;
    assert_eq!(sent(&log).1, "/users/me/threads/t1/untrash");
    let t = gmail(&env, "label", "updateLabel", json!({}));
    ok(&t, json!({"id": "L1", "labelColor": "#ff0000"})).await;
    let (method, _, body, _) = sent(&log);
    assert_eq!(method, "PATCH");
    assert_eq!(
        body,
        json!({"color": {"backgroundColor": "#cc3a21", "textColor": "#ffffff"}})
    );
    let r = ok(
        &gmail(&env, "draft", "deleteDraft", json!({})),
        json!({"id": "d1"}),
    )
    .await;
    assert_eq!(r, json!({"id": "d1", "deleted": true}));
    let t = gmail(&env, "message", "deleteMessage", json!({}));
    assert!(
        err(&t, json!({"id": "m1"}))
            .await
            .contains("https://mail.google.com/")
    );
}

#[test]
fn gmail_gives_the_chosen_actions() {
    let env = Arc::new(ToolEnv::new(".".into()));
    let make = |c: Value| gmail_tools(&map(c), &Map::new(), &env);
    let e = |c: Value| make(c).err().unwrap().to_string();
    assert!(e(json!({})).contains("choose a type"));
    // The actions of another type are ignored.
    assert!(
        e(json!({"gmailType": "drafts", "messageActions": ["sendMessage"]}))
            .contains("at least one action")
    );
    let t =
        make(json!({"gmailType": "messages", "messageActions": ["getMessage", "listMessages"]}))
            .unwrap();
    let n: Vec<String> = t.iter().map(|t| t.name()).collect();
    assert_eq!(n, ["list_messages", "get_message"]);
    assert_eq!(gmail_catalog(&env).len(), 24);
}

#[tokio::test]
async fn slack_calls_the_web_api() {
    let (env, log) = start().await;
    let secret = map(json!({"botToken": "very-secret", "teamId": "T1"}));
    let tool = |n: &str| {
        slack_tools(&[n.to_string()], &secret, &env)
            .unwrap()
            .remove(0)
    };

    let t = tool("slack_list_channels");
    assert_eq!(t.name(), "slack__slack_list_channels");
    let r = ok(&t, json!({"limit": 5000})).await;
    assert_eq!(
        r,
        json!({"channels": [{"id": "C1", "name": "general", "topic": "All", "num_members": 3}], "next_cursor": "n2"})
    );
    let (_, path, _, auth) = sent(&log);
    assert!(
        path.contains("limit=200") && path.contains("team_id=T1"),
        "{path}"
    );
    assert_eq!(auth, "Bearer very-secret");

    ok(
        &tool("slack_reply_to_thread"),
        json!({"channel_id": "C1", "thread_ts": "1234567890123456", "text": "Hi"}),
    )
    .await;
    assert_eq!(
        sent(&log).2,
        json!({"channel": "C1", "text": "Hi", "thread_ts": "1234567890.123456"})
    );
    let r = ok(
        &tool("slack_get_channel_history"),
        json!({"channel_id": "C1"}),
    )
    .await;
    assert_eq!(
        r["messages"][0],
        json!({"ts": "1.000001", "user": "U1", "text": "Hello", "files": ["a.pdf"], "reactions": [{"name": "tada", "count": 2}]})
    );
    let r = ok(
        &tool("slack_get_thread_replies"),
        json!({"channel_id": "C1", "thread_ts": "2.0"}),
    )
    .await;
    assert_eq!(r["messages"].as_array().unwrap().len(), 2, "{r}");
    let r = ok(&tool("slack_get_users"), json!({})).await;
    assert_eq!(r["members"][0]["real_name"], "Ada");
    let r = ok(&tool("slack_get_user_profile"), json!({"user_id": "U1"})).await;
    assert_eq!(r, json!({"profile": {"real_name": "Ada"}}));

    let e = err(
        &tool("slack_add_reaction"),
        json!({"channel_id": "C1", "timestamp": "1.0", "reaction": ":tada:"}),
    )
    .await;
    assert!(e.contains("reactions:write"), "{e}");
    assert_eq!(sent(&log).2["name"], "tada");
    let t = tool("slack_get_channel_history");
    assert!(
        err(&t, json!({"channel_id": "C0"}))
            .await
            .contains("invite the app")
    );
    assert!(
        err(&t, json!({"channel_id": "C429"}))
            .await
            .contains("30 seconds")
    );
    assert!(err(&t, json!({})).await.contains("channel_id is required"));
}

/// Contract with the reference server (CA-TOOL-10): names and arguments.
#[test]
fn slack_has_the_tools_of_the_reference_server() {
    let env = ToolEnv::new(".".into());
    let all: Vec<String> = SLACK_TOOLS.iter().map(|t| t.0.to_string()).collect();
    let got: Vec<Value> = slack_tools(&all, &Map::new(), &env)
        .unwrap()
        .iter()
        .map(|t| {
            let s = t.schema();
            let mut p: Vec<&String> = s["properties"].as_object().unwrap().keys().collect();
            p.sort();
            json!([t.name().trim_start_matches("slack__"), p, s["required"]])
        })
        .collect();
    assert_eq!(
        Value::Array(got),
        json!([
            ["slack_list_channels", ["cursor", "limit"], []],
            [
                "slack_post_message",
                ["channel_id", "text"],
                ["channel_id", "text"]
            ],
            [
                "slack_reply_to_thread",
                ["channel_id", "text", "thread_ts"],
                ["channel_id", "thread_ts", "text"]
            ],
            [
                "slack_add_reaction",
                ["channel_id", "reaction", "timestamp"],
                ["channel_id", "timestamp", "reaction"]
            ],
            [
                "slack_get_channel_history",
                ["channel_id", "limit"],
                ["channel_id"]
            ],
            [
                "slack_get_thread_replies",
                ["channel_id", "thread_ts"],
                ["channel_id", "thread_ts"]
            ],
            ["slack_get_users", ["cursor", "limit"], []],
            ["slack_get_user_profile", ["user_id"], ["user_id"]]
        ])
    );
    assert!(slack_tools(&["x".into()], &Map::new(), &env).is_err());
}
