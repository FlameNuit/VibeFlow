//! Jira and Stripe tools against a local fake service: no request leaves this computer.

use crate::{JIRA, STRIPE, ToolEnv, action_catalog, action_tools};
use axum::Router;
use axum::extract::{Request, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use base64::Engine;
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};
use tokio_util::sync::CancellationToken;
use vibeflow_node_api::runtime::{Tool, ToolCallContext};

/// A request: method and path, query, body, authorization.
#[derive(Clone, Debug, Default)]
struct Call {
    to: String,
    query: BTreeMap<String, String>,
    text: String,
    auth: String,
}

impl Call {
    fn json(&self) -> Value {
        serde_json::from_str(&self.text).unwrap_or(Value::Null)
    }
    fn q(&self, k: &str) -> &str {
        self.query.get(k).map(String::as_str).unwrap_or("-")
    }
    /// Body of a request to Stripe.
    fn form(&self) -> Value {
        let u = reqwest::Url::parse(&format!("http://x/?{}", self.text)).unwrap();
        let pairs: BTreeMap<String, String> = u.query_pairs().into_owned().collect();
        json!(pairs)
    }
}

type Seen = Arc<Mutex<Vec<Call>>>;

/// `cloud`: what the fake Jira says to be.
async fn fake(State((cloud, seen)): State<(bool, Seen)>, req: Request) -> Response {
    let (p, body) = req.into_parts();
    let bytes = axum::body::to_bytes(body, 1 << 20).await.unwrap();
    let url = reqwest::Url::parse(&format!("http://x{}", p.uri)).unwrap();
    let call = Call {
        to: format!("{} {}", p.method, p.uri.path()),
        query: url.query_pairs().into_owned().collect(),
        text: String::from_utf8_lossy(&bytes).into(),
        auth: p.headers["authorization"].to_str().unwrap().into(),
    };
    seen.lock().unwrap().push(call.clone());
    let j = |v: Value| axum::Json(v).into_response();
    let refused =
        |code: u16, v: Value| (StatusCode::from_u16(code).unwrap(), axum::Json(v)).into_response();
    if call.to.contains(" /v1/") {
        assert_eq!(p.headers["stripe-version"], crate::stripe::VERSION);
        if p.method == "POST" {
            assert_eq!(
                p.headers["content-type"],
                "application/x-www-form-urlencoded"
            );
        }
        return match call.to.as_str() {
            "GET /v1/balance" => j(
                json!({"available": [{"amount": 1250, "currency": "eur", "source_types": {"card": 1250}}], "pending": [], "livemode": false}),
            ),
            "GET /v1/customers" => j(
                json!({"data": [{"id": "cus_1", "email": "ada@example.com", "created": 1767225600, "phone": null, "noise": 1}], "has_more": true}),
            ),
            "POST /v1/prices/closed" => refused(
                403,
                json!({"error": {"type": "invalid_request_error", "message": "The provided key 'very-secret' does not have the required permissions"}}),
            ),
            _ => j(
                json!({"id": "made", "object": "x", "url": "https://buy.example/1", "recurring": {"interval": "month", "interval_count": 1},
                "pricing": {"price_details": {"price": "price_1"}}, "metadata": {"noise": 1}, "livemode": false}),
            ),
        };
    }
    let ada = if cloud {
        json!({"accountId": "a1", "displayName": "Ada", "active": true, "avatarUrls": {"noise": 1}})
    } else {
        json!({"name": "ada", "key": "k", "displayName": "Ada", "active": true})
    };
    let text = |t: &str| {
        if cloud {
            json!({"type": "doc", "version": 1, "content": [{"type": "paragraph", "content": [{"type": "text", "text": t}]}]})
        } else {
            json!(t)
        }
    };
    let issue = |key: &str| {
        json!({"key": key, "id": "1", "fields": {"summary": "Panne", "status": {"name": "To Do", "noise": 1}, "assignee": ada,
        "description": text("Rien ne va"), "customfield_1": 5, "customfield_2": {"value": "Rouge", "id": "noise"}, "customfield_3": null}, "names": {"customfield_1": "Points", "customfield_2": "Couleur"}})
    };
    let path = call
        .to
        .replace("/api/3/", "/api/N/")
        .replace("/api/2/", "/api/N/");
    match path.as_str() {
        "GET /rest/api/N/serverInfo" => {
            let kind = if cloud { "Cloud" } else { "Server" };
            j(json!({"version": "9.12.0", "deploymentType": kind}))
        }
        "GET /rest/api/N/search/jql" => {
            let first = call.q("nextPageToken") == "-";
            let n = if first { 100 } else { 5 };
            let rows: Vec<Value> = (0..n).map(|_| issue("MER-1")).collect();
            let mut v = json!({"issues": rows, "isLast": !first});
            if first {
                v["nextPageToken"] = json!("suite");
            }
            j(v)
        }
        "GET /rest/api/N/search" => {
            let from: usize = call.q("startAt").parse().unwrap_or(0);
            let n: usize = call.q("maxResults").parse().unwrap();
            let rows: Vec<Value> = (from..130.min(from + n))
                .map(|i| issue(&format!("MER-{i}")))
                .collect();
            j(json!({"startAt": from, "total": 130, "issues": rows}))
        }
        "POST /rest/api/N/issue" if call.text.contains("Epic") => refused(
            400,
            json!({"errorMessages": ["Refused."], "errors": {"issuetype": "Specify a valid issue type"}}),
        ),
        "POST /rest/api/N/issue" => (
            StatusCode::CREATED,
            axum::Json(json!({"id": "1", "key": "MER-9", "self": "noise"})),
        )
            .into_response(),
        "GET /rest/api/N/issue/MER-1" => j(issue("MER-1")),
        "GET /rest/api/N/issue/LOST-1" => (StatusCode::UNAUTHORIZED, "<html>").into_response(),
        "GET /rest/api/N/issue/MOVED-1" => (
            StatusCode::FOUND,
            [("location", "https://elsewhere.example")],
        )
            .into_response(),
        "GET /rest/api/N/issue/MER-1/transitions" => j(json!({"transitions": [
            {"id": "11", "name": "Start", "to": {"name": "In Progress"}}, {"id": "21", "name": "Close", "to": {"name": "Done"}}]})),
        "GET /rest/api/N/issue/MER-1/comment" => j(
            json!({"comments": [{"id": "7", "author": ada, "body": text("Bonjour")}], "total": 1}),
        ),
        "GET /rest/api/N/user/search" => j(json!([ada])),
        "GET /rest/api/N/user" => j(ada),
        t if t.starts_with("DELETE")
            || (t.starts_with("PUT") && !t.contains("/comment/") && !t.ends_with("/user"))
            || t.ends_with("/transitions") =>
        {
            StatusCode::NO_CONTENT.into_response()
        }
        t if t.contains("/user") => j(ada),
        _ => j(
            json!({"id": "7", "author": ada, "body": text("Bonjour"), "visibility": {"type": "role", "value": "Admins"}}),
        ),
    }
}

async fn start(cloud: bool) -> (String, Seen) {
    let seen = Seen::default();
    let app = Router::new()
        .fallback(fake)
        .with_state((cloud, seen.clone()));
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    (url, seen)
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

fn env() -> Arc<ToolEnv> {
    Arc::new(ToolEnv::new(".".into()))
}

/// Jira tool of one action, with a token (Cloud) or a personal key (server).
fn jira(url: &str, kind: &str, action: &str, more: Value) -> Arc<dyn Tool> {
    let mut c = map(json!({"jiraHost": url, "jiraType": format!("{kind}s"),
        format!("{kind}Actions"): format!("[\"{action}\"]")}));
    c.extend(map(more));
    let secret = map(json!({"username": "ada@example.com", "accessToken": "very-secret"}));
    let t = action_tools(JIRA, &env(), &c, &secret).unwrap().unwrap();
    assert_eq!(t.len(), 1);
    t[0].clone()
}

async fn ok(t: &Arc<dyn Tool>, args: Value) -> Value {
    let r = t.call(args, &ctx()).await.unwrap();
    assert!(!r.contains("noise") && !r.contains("very-secret"), "{r}");
    serde_json::from_str(&r).unwrap()
}

async fn refusal(t: &Arc<dyn Tool>, args: Value) -> String {
    let e = t.call(args, &ctx()).await.unwrap_err().to_string();
    assert!(!e.contains("very-secret"), "{e}");
    e
}

fn last(seen: &Seen) -> Call {
    seen.lock().unwrap().last().cloned().unwrap()
}

#[tokio::test]
async fn jira_cloud_issues() {
    let (url, seen) = start(true).await;
    let issue = |a: &str, more: Value| jira(&url, "issue", a, more);

    // Two pages, then the place where to go on.
    let list = issue(
        "listIssues",
        json!({"projectKey": "MER", "issueMaxResults": 105}),
    );
    let v = ok(&list, json!({"jql": "status = \"To Do\" order by key"})).await;
    assert_eq!((&v["count"], &v["nextPage"]), (&json!(105), &Value::Null));
    assert_eq!(v["issues"][0]["description"], "Rien ne va");
    assert_eq!(v["issues"][0]["assignee"]["accountId"], "a1");
    assert_eq!(v["issues"][0]["url"], format!("{url}/browse/MER-1"));
    let c = last(&seen);
    assert_eq!(c.to, "GET /rest/api/3/search/jql");
    assert_eq!(
        c.q("jql"),
        "project = \"MER\" AND (status = \"To Do\") order by key"
    );
    assert_eq!((c.q("nextPageToken"), c.q("maxResults")), ("suite", "5"));
    // User name and token together.
    assert_eq!(c.auth, "Basic YWRhQGV4YW1wbGUuY29tOnZlcnktc2VjcmV0");
    let v = ok(
        &issue("listIssues", json!({"issueMaxResults": 100})),
        json!({"projectKey": "MER"}),
    )
    .await;
    assert_eq!(v["nextPage"], "suite");
    // The kind of Jira is asked once per tool, the search is refused before it is sent.
    let n = seen
        .lock()
        .unwrap()
        .iter()
        .filter(|c| c.to.ends_with("serverInfo"))
        .count();
    assert_eq!(n, 2);
    let e = refusal(
        &issue("listIssues", json!({})),
        json!({"jql": "order by key"}),
    )
    .await;
    assert!(e.contains("give a project"), "{e}");

    let create = issue(
        "createIssue",
        json!({"projectKey": "MER", "issuePriority": "High"}),
    );
    let shown = create.schema()["properties"].clone();
    assert!(shown["projectKey"].is_null() && !shown["labels"].is_null());
    let v = ok(&create, json!({"issueType": "Bug", "summary": "Panne", "description": "Un\n\nDeux", "assigneeAccountId": "a1", "labels": ["x", "y"]})).await;
    assert_eq!(v["key"], "MER-9");
    let f = last(&seen).json()["fields"].clone();
    assert_eq!(f["description"]["content"].as_array().unwrap().len(), 2);
    assert_eq!(
        (
            &f["project"],
            &f["issuetype"],
            &f["priority"],
            &f["assignee"],
            &f["labels"]
        ),
        (
            &json!({"key": "MER"}),
            &json!({"name": "Bug"}),
            &json!({"name": "High"}),
            &json!({"accountId": "a1"}),
            &json!(["x", "y"])
        )
    );
    let e = refusal(&create, json!({"issueType": "Epic", "summary": "x"})).await;
    assert!(
        e.contains("400: Refused. issuetype: Specify a valid issue type"),
        "{e}"
    );
    let e = refusal(&create, json!({"issueType": "Bug"})).await;
    assert!(e.contains("summary is required"), "{e}");

    let v = ok(
        &issue("getIssue", json!({"issueKey": "MER-1"})),
        json!({"issueKey": "MER-2"}),
    )
    .await;
    assert_eq!(v["otherFields"], json!({"Points": 5, "Couleur": "Rouge"}));
    let update = issue("updateIssue", json!({}));
    assert!(
        refusal(&update, json!({"issueKey": "MER-1"}))
            .await
            .contains("at least one value")
    );
    ok(
        &update,
        json!({"issueKey": "MER-1", "assigneeAccountId": "none"}),
    )
    .await;
    assert_eq!(last(&seen).json(), json!({"fields": {"assignee": null}}));

    let v = ok(
        &issue("deleteIssue", json!({})),
        json!({"issueKey": "MER-1"}),
    )
    .await;
    assert_eq!(v["deleted"], true);
    assert_eq!(last(&seen).q("deleteSubtasks"), "false");
    let assign = issue("assignIssue", json!({}));
    ok(
        &assign,
        json!({"issueKey": "MER-1", "assigneeAccountId": "-1"}),
    )
    .await;
    let c = last(&seen);
    assert_eq!(
        (c.to.as_str(), c.json()),
        (
            "PUT /rest/api/3/issue/MER-1/assignee",
            json!({"accountId": "-1"})
        )
    );

    // By identifier, by name, by status; otherwise the possible ones are given.
    let transition = issue("transitionIssue", json!({}));
    for (given, id) in [("11", "11"), ("close", "21"), ("in progress", "11")] {
        ok(
            &transition,
            json!({"issueKey": "MER-1", "transitionId": given}),
        )
        .await;
        assert_eq!(last(&seen).json(), json!({"transition": {"id": id}}));
    }
    let e = refusal(
        &transition,
        json!({"issueKey": "MER-1", "transitionId": "Later"}),
    )
    .await;
    assert!(
        e.contains("11 (Start → In Progress), 21 (Close → Done)"),
        "{e}"
    );

    // An identifier cannot lead elsewhere; a redirection is not followed.
    let get = issue("getIssue", json!({}));
    assert!(
        refusal(&get, json!({"issueKey": ".."}))
            .await
            .contains("not an identifier")
    );
    assert!(
        refusal(&get, json!({"issueKey": "LOST-1"}))
            .await
            .contains("Check the Jira credential")
    );
    assert!(
        refusal(&get, json!({"issueKey": "MOVED-1"}))
            .await
            .contains("check the host")
    );
}

#[tokio::test]
async fn jira_comments_and_users() {
    let (url, seen) = start(true).await;
    let comment = |a: &str, more: Value| jira(&url, "comment", a, more);
    let user = |a: &str, more: Value| jira(&url, "user", a, more);

    let v = ok(
        &comment("listComments", json!({"commentIssueKey": "MER-1"})),
        json!({}),
    )
    .await;
    assert_eq!(
        (&v["comments"][0]["text"], &v["nextPage"]),
        (&json!("Bonjour"), &Value::Null)
    );
    let create = comment("createComment", json!({"commentIssueKey": "MER-1"}));
    ok(
        &create,
        json!({"text": "Vu", "visibilityType": "role", "visibilityValue": "Admins"}),
    )
    .await;
    assert_eq!(
        last(&seen).json()["visibility"],
        json!({"type": "role", "value": "Admins"})
    );
    // A comment that should be private is not published.
    let before = seen.lock().unwrap().len();
    let e = refusal(&create, json!({"text": "Vu", "visibilityValue": "Admins"})).await;
    assert!(
        e.contains("role or group") && seen.lock().unwrap().len() == before,
        "{e}"
    );
    for (action, to) in [
        ("getComment", "GET"),
        ("updateComment", "PUT"),
        ("deleteComment", "DELETE"),
    ] {
        let t = comment(
            action,
            json!({"commentIssueKey": "MER-1", "commentId": "7", "commentText": "Vu"}),
        );
        ok(&t, json!({})).await;
        assert_eq!(
            last(&seen).to,
            format!("{to} /rest/api/3/issue/MER-1/comment/7")
        );
    }

    let v = ok(&user("searchUsers", json!({})), json!({"query": "ad"})).await;
    assert_eq!(
        v["users"][0],
        json!({"accountId": "a1", "name": "Ada", "active": true})
    );
    assert_eq!(last(&seen).q("query"), "ad");
    ok(&user("getUser", json!({})), json!({"accountId": "a1"})).await;
    assert_eq!(last(&seen).q("accountId"), "a1");
    let create = user("createUser", json!({}));
    ok(&create, json!({"emailAddress": "bob@example.com"})).await;
    // No paid product unless it is asked for.
    assert_eq!(
        last(&seen).json(),
        json!({"emailAddress": "bob@example.com", "products": []})
    );
    let e = refusal(
        &user("updateUser", json!({})),
        json!({"accountId": "a1", "displayName": "B"}),
    )
    .await;
    assert!(e.contains("Jira Cloud does not let"), "{e}");
    ok(
        &user("deleteUser", json!({"userAccountId": "a1"})),
        json!({}),
    )
    .await;
    let c = last(&seen);
    assert_eq!(
        (c.to.as_str(), c.q("accountId")),
        ("DELETE /rest/api/3/user", "a1")
    );
}

#[tokio::test]
async fn jira_on_a_server() {
    let (url, seen) = start(false).await;
    let tool = |kind: &str, action: &str| {
        let c = map(
            json!({"jiraHost": url, "jiraType": format!("{kind}s"), format!("{kind}Actions"): [action]}),
        );
        let secret = map(json!({"bearerToken": "very-secret"}));
        action_tools(JIRA, &env(), &c, &secret).unwrap().unwrap()[0].clone()
    };
    let list = tool("issue", "listIssues");
    let v = ok(&list, json!({"projectKey": "MER", "maxResults": 120})).await;
    assert_eq!((&v["count"], &v["nextPage"]), (&json!(120), &json!("120")));
    let c = last(&seen);
    assert_eq!(
        (c.to.as_str(), c.q("startAt"), c.q("maxResults")),
        ("GET /rest/api/2/search", "100", "20")
    );
    assert_eq!(c.auth, "Bearer very-secret");
    let v = ok(&list, json!({"projectKey": "MER", "page": "120"})).await;
    assert_eq!((&v["count"], &v["nextPage"]), (&json!(10), &Value::Null));
    assert!(
        refusal(&list, json!({"projectKey": "MER", "page": "x"}))
            .await
            .contains("nextPage")
    );

    // Plain texts and user names.
    ok(&tool("issue", "createIssue"), json!({"projectKey": "MER", "issueType": "Bug", "summary": "x", "description": "Un\n\nDeux", "assigneeAccountId": "ada"})).await;
    let f = last(&seen).json()["fields"].clone();
    assert_eq!(
        (&f["description"], &f["assignee"]),
        (&json!("Un\n\nDeux"), &json!({"name": "ada"}))
    );
    ok(
        &tool("issue", "assignIssue"),
        json!({"issueKey": "MER-1", "assigneeAccountId": "none"}),
    )
    .await;
    assert_eq!(last(&seen).json(), json!({"name": null}));
    ok(
        &tool("comment", "createComment"),
        json!({"issueKey": "MER-1", "text": "Vu"}),
    )
    .await;
    assert_eq!(last(&seen).json(), json!({"body": "Vu"}));

    let v = ok(&tool("user", "searchUsers"), json!({"query": "ad"})).await;
    assert_eq!(
        (last(&seen).q("username"), &v["users"][0]["accountId"]),
        ("ad", &json!("ada"))
    );
    let create = tool("user", "createUser");
    assert!(
        refusal(&create, json!({"emailAddress": "b@example.com"}))
            .await
            .contains("displayName")
    );
    ok(
        &create,
        json!({"emailAddress": "b@example.com", "displayName": "Bob"}),
    )
    .await;
    assert_eq!(last(&seen).json()["name"], "b@example.com");
    ok(
        &tool("user", "updateUser"),
        json!({"accountId": "ada", "displayName": "Ada L."}),
    )
    .await;
    let c = last(&seen);
    assert_eq!(
        (c.q("username"), c.json()),
        ("ada", json!({"displayName": "Ada L."}))
    );
}

/// Public part of an authority made for this test. Its key was thrown away.
const AUTHORITY: &str = "-----BEGIN CERTIFICATE-----
MIIBnDCCAUGgAwIBAgIUXVRsR+TYqfXcUZYQ722UcEiZN+kwCgYIKoZIzj0EAwIw
IjEgMB4GA1UEAwwXVmliZUZsb3cgdGVzdCBhdXRob3JpdHkwIBcNMjYxMjIyMTQy
ODMyWhgPMjEyNjExMjgxNDI4MzJaMCIxIDAeBgNVBAMMF1ZpYmVGbG93IHRlc3Qg
YXV0aG9yaXR5MFkwEwYHKoZIzj0CAQYIKoZIzj0DAQcDQgAEHNYb8FWi0T2dNTRH
zl6UsiDrNXkKD+0TgUe2HIxXwFSpv1u/tIVDYcT3Pp3GJ/CHnBJcLCPj5qiUzCA3
zb0sKqNTMFEwHQYDVR0OBBYEFIKrMW7RFjbjqRAaQ4w8eQYFDvFTMB8GA1UdIwQY
MBaAFIKrMW7RFjbjqRAaQ4w8eQYFDvFTMA8GA1UdEwEB/wQFMAMBAf8wCgYIKoZI
zj0EAwIDSQAwRgIhANozghY3zEXJB44g9o7/KwlHf+y/bDUqIIWCJycxKIqZAiEA
6k2WX6JuvDyh7XSuHq1b7tnXxLWUZ6l82OxMieCr64A=
-----END CERTIFICATE-----";

#[test]
fn jira_settings_of_the_node() {
    let make = |more: Value| {
        let mut c = map(
            json!({"jiraHost": "https://jira.example.com", "jiraType": "issues", "issueActions": ["getIssue"]}),
        );
        c.extend(map(more));
        action_tools(JIRA, &env(), &c, &Map::new())
            .unwrap()
            .map(|t| t.len())
            .map_err(|e| e.to_string())
    };
    let file = |t: &str| {
        let d = base64::engine::general_purpose::STANDARD.encode(t);
        json!([format!(
            "data:application/x-pem-file;base64,{d},filename:ca.pem"
        )])
        .to_string()
    };
    assert_eq!(make(json!({})), Ok(1));
    assert_eq!(
        make(json!({"enableSSL": true, "caFile": file(AUTHORITY)})),
        Ok(1)
    );
    // Not used when the switch is off.
    assert_eq!(make(json!({"caFile": file("no")})), Ok(1));
    for (more, message) in [
        (json!({"jiraHost": ""}), "https://example.atlassian.net"),
        (
            json!({"jiraHost": "file:///etc"}),
            "https://example.atlassian.net",
        ),
        (json!({"jiraType": ""}), "issues, comments, users"),
        (json!({"issueActions": "[]"}), "at least one action"),
        (
            json!({"enableSSL": true, "caFile": file("no")}),
            "not valid",
        ),
        (
            json!({"enableSSL": true, "caFile": "FILE-STORAGE::[\"ca.pem\"]"}),
            "choose it again",
        ),
    ] {
        let e = make(more).unwrap_err();
        assert!(e.contains(message), "{e}");
    }
}

/// Needs an https server: `JIRA_TEST_URL`, and `JIRA_TEST_CA`, the certificate file of its authority.
#[tokio::test]
#[ignore = "needs a local https server"]
async fn jira_behind_a_private_authority() {
    let url = std::env::var("JIRA_TEST_URL").unwrap();
    let ca = std::fs::read(std::env::var("JIRA_TEST_CA").unwrap()).unwrap();
    let ca = base64::engine::general_purpose::STANDARD.encode(ca);
    let ca = json!([format!("data:;base64,{ca},filename:ca.crt")]).to_string();
    let get = |on: bool| {
        let c = map(
            json!({"jiraHost": url, "jiraType": "issues", "issueActions": ["getIssue"], "enableSSL": on, "caFile": ca}),
        );
        let secret = map(json!({"bearerToken": "jeton-jira"}));
        action_tools(JIRA, &env(), &c, &secret).unwrap().unwrap()[0].clone()
    };
    let args = json!({"issueKey": "MER-1"});
    let e = refusal(&get(false), args.clone()).await;
    assert!(e.contains("authority that is not known"), "{e}");
    assert_eq!(ok(&get(true), args).await["key"], "MER-1");
}

/// Stripe tools of a node, by function.
fn stripe(url: &str, config: Value) -> BTreeMap<String, Arc<dyn Tool>> {
    let mut env = ToolEnv::new(".".into());
    env.stripe_api = format!("{url}/");
    let secret = map(json!({"stripeApiToken": "very-secret"}));
    action_tools(STRIPE, &Arc::new(env), &map(config), &secret)
        .unwrap()
        .unwrap()
        .into_iter()
        .map(|t| (t.name(), t))
        .collect()
}

#[tokio::test]
async fn stripe_objects() {
    let (url, seen) = start(true).await;
    let all = json!(["create", "update", "read"]).to_string();
    let t = stripe(
        &url,
        json!({"paymentLinks": all, "products": all, "prices": all, "balance": all, "invoiceItems": all, "invoices": all, "customers": all}),
    );
    assert_eq!(t.len(), 20);
    // Every function: arguments, request, values sent.
    for (function, args, to, form) in [
        (
            "create_customer",
            json!({"name": "Ada & Co", "email": "ada@example.com"}),
            "POST /v1/customers",
            json!({"name": "Ada & Co", "email": "ada@example.com"}),
        ),
        (
            "update_customer",
            json!({"customer": "cus_1", "phone": "+33 1"}),
            "POST /v1/customers/cus_1",
            json!({"phone": "+33 1"}),
        ),
        (
            "create_product",
            json!({"name": "Abonnement"}),
            "POST /v1/products",
            json!({"name": "Abonnement"}),
        ),
        (
            "update_product",
            json!({"product": "prod_1", "active": false}),
            "POST /v1/products/prod_1",
            json!({"active": "false"}),
        ),
        (
            "create_price",
            json!({"product": "prod_1", "unitAmount": 1250, "currency": "EUR", "interval": "month"}),
            "POST /v1/prices",
            json!({"product": "prod_1", "unit_amount": "1250", "currency": "eur", "recurring[interval]": "month"}),
        ),
        (
            "update_price",
            json!({"price": "price_1", "nickname": "Mensuel"}),
            "POST /v1/prices/price_1",
            json!({"nickname": "Mensuel"}),
        ),
        (
            "create_payment_link",
            json!({"price": "price_1", "redirectUrl": "https://example.com/merci"}),
            "POST /v1/payment_links",
            json!({"line_items[0][price]": "price_1", "line_items[0][quantity]": "1", "after_completion[type]": "redirect", "after_completion[redirect][url]": "https://example.com/merci"}),
        ),
        (
            "update_payment_link",
            json!({"paymentLink": "plink_1", "active": "false"}),
            "POST /v1/payment_links/plink_1",
            json!({"active": "false"}),
        ),
        (
            "create_invoice",
            json!({"customer": "cus_1"}),
            "POST /v1/invoices",
            json!({"customer": "cus_1", "collection_method": "send_invoice", "auto_advance": "false", "days_until_due": "30", "pending_invoice_items_behavior": "exclude"}),
        ),
        (
            "update_invoice",
            json!({"invoice": "in_1", "daysUntilDue": 10}),
            "POST /v1/invoices/in_1",
            json!({"days_until_due": "10"}),
        ),
        (
            "finalize_invoice",
            json!({"invoice": "in_1"}),
            "POST /v1/invoices/in_1/finalize",
            json!({"auto_advance": "false"}),
        ),
        (
            "create_invoice_item",
            json!({"customer": "cus_1", "invoice": "in_1", "price": "price_1", "quantity": "2"}),
            "POST /v1/invoiceitems",
            json!({"customer": "cus_1", "invoice": "in_1", "pricing[price]": "price_1", "quantity": "2"}),
        ),
        (
            "create_invoice_item",
            json!({"customer": "cus_1", "amount": -500, "currency": "eur", "description": "Remise"}),
            "POST /v1/invoiceitems",
            json!({"customer": "cus_1", "amount": "-500", "currency": "eur", "description": "Remise"}),
        ),
        (
            "update_invoice_item",
            json!({"invoiceItem": "ii_1", "amount": 700}),
            "POST /v1/invoiceitems/ii_1",
            json!({"amount": "700"}),
        ),
    ] {
        let v = ok(&t[function], args).await;
        assert_eq!((&v["id"], &v["livemode"]), (&json!("made"), &json!(false)));
        assert_eq!(
            (&v["interval"], &v["price"]),
            (&json!("month"), &json!("price_1"))
        );
        let c = last(&seen);
        assert_eq!((c.to.as_str(), c.form()), (to, form), "{function}");
        assert_eq!(c.auth, "Bearer very-secret");
    }
    for (function, args, to, query) in [
        (
            "list_customers",
            json!({"email": "a+b@example.com", "limit": 500, "startingAfter": "cus_0"}),
            "customers",
            json!({"email": "a+b@example.com", "limit": "100", "starting_after": "cus_0"}),
        ),
        (
            "list_products",
            json!({"active": false}),
            "products",
            json!({"active": "false", "limit": "10"}),
        ),
        (
            "list_prices",
            json!({"product": "prod_1"}),
            "prices",
            json!({"product": "prod_1", "limit": "10"}),
        ),
        (
            "list_payment_links",
            json!({}),
            "payment_links",
            json!({"limit": "10"}),
        ),
        (
            "list_invoices",
            json!({"customer": "cus_1", "status": "open"}),
            "invoices",
            json!({"customer": "cus_1", "status": "open", "limit": "10"}),
        ),
        (
            "list_invoice_items",
            json!({"pending": true}),
            "invoiceitems",
            json!({"pending": "true", "limit": "10"}),
        ),
    ] {
        let v = ok(&t[function], args).await;
        assert!(v[to].is_array(), "{v}");
        let c = last(&seen);
        assert_eq!((c.to, json!(c.query)), (format!("GET /v1/{to}"), query));
    }
    let v = ok(&t["list_customers"], json!({})).await;
    assert_eq!(
        v,
        json!({"count": 1, "more": true, "customers": [{"id": "cus_1", "email": "ada@example.com", "created": "2026-01-01T00:00:00+00:00"}]})
    );
    let v = ok(&t["retrieve_balance"], json!({})).await;
    assert_eq!(v["available"], json!([{"amount": 1250, "currency": "eur"}]));

    // Refused before anything is sent.
    let before = seen.lock().unwrap().len();
    for (function, args, message) in [
        (
            "create_price",
            json!({"product": "p", "unitAmount": 12.5, "currency": "eur"}),
            "whole number, not '12.5'",
        ),
        (
            "create_invoice_item",
            json!({"customer": "c"}),
            "a price, or an amount",
        ),
        (
            "create_invoice_item",
            json!({"customer": "c", "price": "p", "amount": 1, "currency": "eur"}),
            "a price, or an amount",
        ),
        (
            "create_invoice_item",
            json!({"customer": "c", "amount": 1}),
            "currency",
        ),
        (
            "create_invoice_item",
            json!({"customer": "c", "amount": 1, "currency": "eur", "quantity": 2}),
            "quantity goes with a price",
        ),
        (
            "update_customer",
            json!({"customer": "c"}),
            "at least one value",
        ),
        (
            "finalize_invoice",
            json!({"invoice": ".."}),
            "not an identifier",
        ),
    ] {
        let e = refusal(&t[function], args).await;
        assert!(e.contains(message), "{e}");
    }
    assert_eq!(seen.lock().unwrap().len(), before);
    let e = refusal(
        &t["update_price"],
        json!({"price": "closed", "active": false}),
    )
    .await;
    assert!(
        e.contains("The provided key '***'") && e.contains("check its rights"),
        "{e}"
    );
}

#[tokio::test]
async fn stripe_gives_only_what_is_chosen() {
    let names = |c: Value| -> Vec<String> { stripe("http://127.0.0.1:9", c).into_keys().collect() };
    assert_eq!(
        names(json!({"invoices": "[\"update\"]", "balance": "[\"create\",\"read\"]"})),
        ["finalize_invoice", "retrieve_balance", "update_invoice"]
    );
    let none = action_tools(
        STRIPE,
        &env(),
        &map(json!({"balance": "[\"create\"]"})),
        &Map::new(),
    );
    assert!(
        none.unwrap()
            .err()
            .unwrap()
            .to_string()
            .contains("at least one action")
    );
    let t = action_tools(
        STRIPE,
        &env(),
        &map(json!({"balance": ["read"]})),
        &Map::new(),
    )
    .unwrap()
    .unwrap();
    let e = refusal(&t[0], json!({})).await;
    assert!(e.ends_with("connect a Stripe credential"), "{e}");
}

#[test]
fn the_forms_match_the_functions() {
    let catalog: Value =
        serde_json::from_str(include_str!("../../../../assets/nodes/catalog.json")).unwrap();
    let inputs = |node: &str| -> Vec<Value> {
        let all = catalog["nodes"].as_array().unwrap();
        all.iter().find(|n| n["name"] == node).unwrap()["inputs"]
            .as_array()
            .unwrap()
            .clone()
    };
    assert_eq!(action_catalog(JIRA, &env()).unwrap().len(), 17);
    let count = |c: &Map<String, Value>| {
        let t = action_tools(JIRA, &env(), c, &Map::new()).unwrap().unwrap();
        map(t[0].schema()["properties"].clone()).len()
    };
    let mut actions = 0;
    for i in inputs(JIRA) {
        let name = i["name"].as_str().unwrap();
        let Some(show) = i["show"].as_object().filter(|s| s.contains_key("jiraType")) else {
            continue;
        };
        if i["type"] == "multiOptions" {
            actions += i["options"].as_array().unwrap().len();
            continue;
        }
        let list = show.keys().find(|k| k.ends_with("Actions")).unwrap();
        for action in show[list].as_array().unwrap() {
            let mut c = map(
                json!({"jiraHost": "https://x.atlassian.net", "jiraType": show["jiraType"][0], list: [action]}),
            );
            let before = count(&c);
            c.insert(name.into(), json!("1"));
            assert_eq!(count(&c) + 1, before, "{name} {action}");
        }
    }
    assert_eq!(actions, 17);

    // Stripe: every box ticked alone gives something, and all of them give everything.
    let mut given = BTreeSet::new();
    for i in inputs(STRIPE)
        .iter()
        .filter(|i| i["type"] == "multiOptions")
    {
        for o in i["options"].as_array().unwrap() {
            let c = map(json!({i["name"].as_str().unwrap(): [o["name"]]}));
            let t = action_tools(STRIPE, &env(), &c, &Map::new())
                .unwrap()
                .unwrap();
            given.extend(t.iter().map(|t| t.name()));
        }
    }
    let all: BTreeSet<String> = action_catalog(STRIPE, &env())
        .unwrap()
        .iter()
        .map(|t| t.name())
        .collect();
    assert_eq!(given, all);
    assert_eq!(all.len(), 20);
}
