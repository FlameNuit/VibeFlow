//! Functional tests of the HTTP API on a real SQLite database and the real engine. Only the
//! language model is a deterministic one (`vibeflowMockChat`).
//!
//! `VIBEFLOW_TEST_DATABASE=postgres://user:password@127.0.0.1:5544/postgres` (or `mysql://…`) runs
//! them all on this server instead, each on a database of its own.
//!
//! `VIBEFLOW_TEST_QUEUE=1` runs them all with `MODE=queue`: a server and a worker linked by a small
//! server that speaks the protocol of Redis.

mod accounts;
mod aws;
mod browser;
mod code;
mod composio;
mod connections;
mod contract;
mod evaluations;
mod events;
mod external;
mod followups;
mod hybrid;
mod loaders;
mod mail;
mod messages;
mod models;
mod observe;
mod openapi;
mod panel;
mod queue;
pub mod runs;
mod servers;
mod stt;
mod team;
mod tts;
mod webtools;

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Method, Request, StatusCode, header};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;
use tower::ServiceExt;
use vibeflow_api::state::{AppState, Inner};
use vibeflow_config::AppConfig;

struct App {
    router: Router,
    state: AppState,
    cookies: String,
    dir: tempfile::TempDir,
}

struct Resp {
    status: StatusCode,
    headers: axum::http::HeaderMap,
    text: String,
}

impl Resp {
    fn json(&self) -> Value {
        serde_json::from_str(&self.text).unwrap_or_else(|e| panic!("{e}: {}", self.text))
    }
}

async fn call(router: &Router, req: Request<Body>) -> Resp {
    let r = router.clone().oneshot(req).await.unwrap();
    let (status, headers) = (r.status(), r.headers().clone());
    let body = tokio::time::timeout(Duration::from_secs(60), to_bytes(r.into_body(), usize::MAX))
        .await
        .expect("response not finished")
        .unwrap();
    Resp {
        status,
        headers,
        text: String::from_utf8_lossy(&body).to_string(),
    }
}

fn cookies(r: &Resp) -> String {
    r.headers
        .get_all(header::SET_COOKIE)
        .iter()
        .map(|c| c.to_str().unwrap().split(';').next().unwrap().to_string())
        .collect::<Vec<_>>()
        .join("; ")
}

/// Settings of a new database on the server of `VIBEFLOW_TEST_DATABASE`.
async fn database() -> Vec<(String, String)> {
    let Ok(url) = std::env::var("VIBEFLOW_TEST_DATABASE") else {
        return vec![];
    };
    use sqlx::{ConnectOptions, Connection, Executor};
    let name = format!("vf_{}", uuid::Uuid::new_v4().simple());
    let sql = format!("CREATE DATABASE {name}");
    let (kind, rest) = url.split_once("://").unwrap();
    if kind == "postgres" {
        let o: sqlx::postgres::PgConnectOptions = url.parse().unwrap();
        let mut c = o.connect().await.unwrap();
        c.execute(sql.as_str()).await.unwrap();
        c.close().await.unwrap();
    } else {
        let o: sqlx::mysql::MySqlConnectOptions = url.parse().unwrap();
        let mut c = o.connect().await.unwrap();
        c.execute(sql.as_str()).await.unwrap();
        c.close().await.unwrap();
    }
    let (user, place) = rest.rsplit_once('@').unwrap();
    let (user, password) = user.split_once(':').unwrap_or((user, ""));
    let (host, port) = place.split('/').next().unwrap().split_once(':').unwrap();
    [
        ("DATABASE_TYPE", kind),
        ("DATABASE_HOST", host),
        ("DATABASE_PORT", port),
        ("DATABASE_USER", user),
        ("DATABASE_PASSWORD", password),
        ("DATABASE_NAME", &name),
    ]
    .map(|(k, v)| (k.to_string(), v.to_string()))
    .into()
}

const PASSWORD: &str = "Test-passw0rd!";

impl App {
    /// Server without any account.
    async fn empty() -> App {
        App::with(&[]).await
    }

    /// Server without any account, with more environment variables.
    async fn with(extra: &[(&str, &str)]) -> App {
        let dir = tempfile::tempdir().unwrap();
        let mut cfg = App::settings(&dir, extra).await;
        if std::env::var("VIBEFLOW_TEST_QUEUE").is_ok() {
            let redis = queue::redis().await;
            cfg.queue = Some(queue::link(&redis.url()));
            queue::worker(cfg.clone()).await;
        }
        App::open(cfg, dir).await
    }

    async fn settings(dir: &tempfile::TempDir, extra: &[(&str, &str)]) -> AppConfig {
        let p = dir.path().to_string_lossy().to_string();
        let vars: HashMap<String, String> = [
            ("DATABASE_PATH", &p),
            ("SECRETKEY_PATH", &p),
            ("BLOB_STORAGE_PATH", &p),
            ("LOG_PATH", &p),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.clone()))
        .chain([("PASSWORD_SALT_HASH_ROUNDS".to_string(), "5".to_string())])
        .chain(database().await)
        .chain(extra.iter().map(|(k, v)| (k.to_string(), v.to_string())))
        .collect();
        AppConfig::from_source(&vars).unwrap()
    }

    async fn open(cfg: AppConfig, dir: tempfile::TempDir) -> App {
        let state = Inner::open(cfg).await.unwrap();
        App {
            router: vibeflow_api::router(state.clone(), Router::new()),
            state,
            cookies: String::new(),
            dir,
        }
    }

    /// Server with its owner signed in.
    async fn new() -> App {
        App::owned(&[]).await
    }

    async fn owned(extra: &[(&str, &str)]) -> App {
        let mut a = App::with(extra).await;
        let r = a.req(Method::POST, "/account/register", json!({"user": {"name": "Ada", "email": "ada@example.com", "credential": PASSWORD}})).await;
        assert_eq!(r.status, 201, "{}", r.text);
        a.cookies = cookies(&r);
        a
    }

    async fn req(&self, m: Method, path: &str, body: Value) -> Resp {
        let mut b = Request::builder()
            .method(m)
            .uri(format!("/api/v1{path}"))
            .header("x-request-from", "internal")
            .header(header::HOST, "127.0.0.1:3011")
            .header(header::COOKIE, &self.cookies);
        let body = if body.is_null() {
            Body::empty()
        } else {
            b = b.header(header::CONTENT_TYPE, "application/json");
            Body::from(body.to_string())
        };
        call(&self.router, b.body(body).unwrap()).await
    }

    async fn ok(&self, m: Method, path: &str, body: Value) -> Value {
        let r = self.req(m, path, body).await;
        assert!(r.status.is_success(), "{path}: {} {}", r.status, r.text);
        if r.text.is_empty() {
            Value::Null
        } else {
            r.json()
        }
    }

    async fn get(&self, path: &str) -> Value {
        self.ok(Method::GET, path, Value::Null).await
    }

    async fn flow(&self, data: Value) -> String {
        self.ok(
            Method::POST,
            "/chatflows",
            json!({"name": "Flow", "type": "AGENTFLOW", "flowData": data.to_string()}),
        )
        .await["id"]
            .as_str()
            .unwrap()
            .to_string()
    }
}

fn node(id: &str, label: &str, inputs: Value) -> Value {
    // The fields of the real node: they tell which values may contain variables.
    static CATALOG: std::sync::LazyLock<Value> = std::sync::LazyLock::new(|| {
        serde_json::from_str(include_str!("../../../../../assets/nodes/catalog.json")).unwrap()
    });
    let c: &Value = &CATALOG;
    let name = id.split('_').next().unwrap();
    let params = c["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["name"] == name)
        .map(|n| n["inputs"].clone())
        .unwrap_or(json!([]));
    json!({"id": id, "type": "agentFlow", "position": {"x": 0, "y": 0}, "data": {"id": id, "name": name, "label": label, "inputs": inputs, "inputParams": params, "outputAnchors": []}})
}

fn edge(a: &str, b: &str) -> Value {
    json!({"id": format!("{a}-{b}"), "source": a, "sourceHandle": format!("{a}-output-{}", a.split('_').next().unwrap()), "target": b, "targetHandle": b})
}

/// Start → LLM (mock model).
fn chat_flow(reply: &str, delay_ms: u64, start: Value) -> Value {
    json!({
        "nodes": [
            node("startAgentflow_0", "Start", start),
            node("llmAgentflow_0", "LLM", json!({"llmModel": "vibeflowMockChat", "llmModelConfig": {"mockReply": reply, "mockDelayMs": delay_ms, "streaming": true}, "llmEnableMemory": true, "llmMemoryType": "allMessages", "llmUserMessage": "", "llmReturnResponseAs": "userMessage"})),
        ],
        "edges": [edge("startAgentflow_0", "llmAgentflow_0")],
    })
}

fn chat_start() -> Value {
    json!({"startInputType": "chatInput"})
}

#[tokio::test]
async fn account_session_and_gateway() {
    let mut a = App::empty().await;
    assert_eq!(
        a.req(Method::POST, "/auth/resolve", Value::Null)
            .await
            .json()["redirectUrl"],
        "/organization-setup"
    );
    assert_eq!(
        a.req(Method::GET, "/chatflows", Value::Null).await.status,
        401
    );
    let weak = a
        .req(
            Method::POST,
            "/account/register",
            json!({"user": {"name": "A", "email": "a@b.co", "credential": "abc"}}),
        )
        .await;
    assert_eq!(weak.status, 400);

    let r = a
        .req(
            Method::POST,
            "/account/register",
            json!({"user": {"name": "Ada", "email": "Ada@Example.com", "credential": PASSWORD}}),
        )
        .await;
    assert_eq!(r.status, 201, "{}", r.text);
    assert!(
        r.json().get("credential").is_none() && !r.text.contains("$2b$"),
        "{}",
        r.text
    );
    for c in r.headers.get_all(header::SET_COOKIE) {
        assert!(c.to_str().unwrap().contains("HttpOnly; SameSite=Lax"));
    }
    a.cookies = cookies(&r);
    assert_eq!(a.get("/user/me").await["email"], "ada@example.com");
    // A second organization cannot be created.
    assert_eq!(
        a.req(
            Method::POST,
            "/account/register",
            json!({"user": {"name": "B", "email": "b@b.co", "credential": PASSWORD}})
        )
        .await
        .status,
        400
    );

    // The JWT alone is not enough: the server session is required.
    let jwt = a
        .cookies
        .split("; ")
        .find(|c| c.starts_with("token="))
        .unwrap()
        .to_string();
    let only_jwt = App {
        router: a.router.clone(),
        state: a.state.clone(),
        cookies: jwt,
        dir: tempfile::tempdir().unwrap(),
    };
    assert_eq!(
        only_jwt
            .req(Method::GET, "/chatflows", Value::Null)
            .await
            .status,
        401
    );
    // Without the access cookie the UI is asked to refresh, and the refresh works.
    let no_access = App {
        cookies: a
            .cookies
            .split("; ")
            .filter(|c| !c.starts_with("token="))
            .collect::<Vec<_>>()
            .join("; "),
        ..only_jwt
    };
    let r = no_access.req(Method::GET, "/chatflows", Value::Null).await;
    assert_eq!(
        (r.status.as_u16(), r.json()["retry"].clone()),
        (401, json!(true))
    );
    assert!(
        cookies(
            &no_access
                .req(Method::POST, "/auth/refreshToken", Value::Null)
                .await
        )
        .starts_with("token=")
    );

    assert_eq!(
        a.req(Method::POST, "/account/logout", Value::Null)
            .await
            .status,
        200
    );
    assert_eq!(
        a.req(Method::GET, "/chatflows", Value::Null).await.status,
        401
    );
    assert_eq!(
        a.req(
            Method::POST,
            "/auth/login",
            json!({"email": "ada@example.com", "password": "bad"})
        )
        .await
        .status,
        401
    );
    let r = a
        .req(
            Method::POST,
            "/auth/login",
            json!({"email": "ada@example.com", "password": PASSWORD}),
        )
        .await;
    assert_eq!(r.status, 200);
    a.cookies = cookies(&r);
    assert_eq!(a.get("/login-activity").await["total"], 3);

    // The new password replaces the old one and closes the other sessions.
    const OTHER: &str = "Another-pass-2";
    let sign_in = json!({"email": "ada@example.com", "password": PASSWORD});
    let elsewhere = a.req(Method::POST, "/auth/login", sign_in.clone()).await;
    let change = async |old: &str, new: &str| {
        let b = json!({"oldPassword": old, "newPassword": new});
        a.req(Method::PUT, "/user/me", b).await.status.as_u16()
    };
    assert_eq!(change("Wrong-pass-9", OTHER).await, 400);
    assert_eq!(change(PASSWORD, "weak").await, 400);
    assert_eq!(change(PASSWORD, OTHER).await, 200);
    let r = a.req(Method::POST, "/auth/login", sign_in).await;
    assert_eq!(r.status, 401);
    a.get("/login-activity").await;
    a.cookies = cookies(&elsewhere);
    let r = a.req(Method::POST, "/auth/refreshToken", Value::Null).await;
    assert_eq!(r.status, 401);
}

#[tokio::test]
async fn foreign_hosts_and_origins_are_refused() {
    let a = App::new().await;
    let send = |host: &'static str, origin: Option<&'static str>| {
        let mut b = Request::builder()
            .method(Method::POST)
            .uri("/api/v1/auth/login")
            .header(header::HOST, host)
            .header(header::CONTENT_TYPE, "application/json");
        if let Some(o) = origin {
            b = b.header(header::ORIGIN, o);
        }
        call(
            &a.router,
            b.body(Body::from(
                json!({"email": "ada@example.com", "password": PASSWORD}).to_string(),
            ))
            .unwrap(),
        )
    };
    assert_eq!(send("evil.example:3011", None).await.status, 403);
    assert_eq!(
        send("127.0.0.1:3011", Some("http://evil.example"))
            .await
            .status,
        403
    );
    assert_eq!(
        send("127.0.0.1:3011", Some("http://127.0.0.1:3011"))
            .await
            .status,
        200
    );
}

#[tokio::test]
async fn default_agentflow_and_native_skills_are_seeded() {
    let a = App::new().await;
    let flows = a.get("/chatflows?type=AGENTFLOW").await;
    assert_eq!(flows[0]["name"], "DEFAULT OLLAMA AGENT");
    assert_eq!(
        a.req(Method::GET, "/chatflows?type=CHATFLOW", Value::Null)
            .await
            .status,
        400
    );
    assert_eq!(
        a.req(Method::GET, "/assistants", Value::Null).await.status,
        404
    );
    vibeflow_api::prepare_workspaces(&a.state).await;
    assert_eq!(a.get("/chatflows").await.as_array().unwrap().len(), 1);

    let skills = a.get("/skills").await;
    let names: Vec<&str> = skills
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        [
            "Vibeflow_Custom_Tools_Creator",
            "Vibeflow_Workflows_Creator",
            "mcp-builder",
            "skill-creator"
        ]
    );
    let id = skills[0]["id"].as_str().unwrap();
    assert!(
        a.get(&format!("/skills/{id}")).await["content"]
            .as_str()
            .unwrap()
            .starts_with("---")
    );
    a.ok(Method::DELETE, &format!("/skills/{id}"), Value::Null)
        .await;
    assert_eq!(
        a.ok(Method::POST, "/skills/restore-native", Value::Null)
            .await["restored"],
        json!(["Vibeflow_Custom_Tools_Creator"])
    );
}

#[tokio::test]
async fn agentflow_crud_and_prediction() {
    let a = App::new().await;
    let id = a.flow(chat_flow("Bonjour", 0, chat_start())).await;
    let f = a.get(&format!("/chatflows/{id}")).await;
    assert_eq!(
        a.get(&format!(
            "/chatflows/has-changed/{id}/{}",
            f["updatedDate"].as_str().unwrap()
        ))
        .await["hasChanged"],
        false
    );
    a.ok(
        Method::PUT,
        &format!("/chatflows/{id}"),
        json!({"name": "Renamed", "workspaceId": "other"}),
    )
    .await;
    let f = a.get(&format!("/chatflows/{id}")).await;
    assert_eq!(f["name"], "Renamed");
    assert_ne!(f["workspaceId"], "other");
    assert_eq!(
        a.req(
            Method::PUT,
            &format!("/chatflows/{id}"),
            json!({"chatbotConfig": "{"})
        )
        .await
        .status,
        400
    );

    let r = a
        .ok(
            Method::POST,
            &format!("/internal-prediction/{id}"),
            json!({"question": "Hi", "chatId": "c1"}),
        )
        .await;
    assert_eq!(r["text"], "Bonjour");
    assert_eq!(r["agentFlowExecutedData"].as_array().unwrap().len(), 2);
    let m = a
        .get(&format!("/internal-chatmessage/{id}?chatId=c1"))
        .await;
    assert_eq!(m.as_array().unwrap().len(), 2);
    assert_eq!(m[1]["execution"]["state"], "FINISHED");
    let e = a.get("/executions").await;
    assert_eq!(
        (
            e["total"].clone(),
            e["data"][0]["agentflow"]["name"].clone()
        ),
        (json!(1), json!("Renamed"))
    );

    // Sharing the trace makes it public.
    let eid = e["data"][0]["id"].as_str().unwrap();
    assert_eq!(
        a.req(
            Method::GET,
            &format!("/public-executions/{eid}"),
            Value::Null
        )
        .await
        .status,
        404
    );
    a.ok(
        Method::PUT,
        &format!("/executions/{eid}"),
        json!({"isPublic": true}),
    )
    .await;
    assert_eq!(
        a.get(&format!("/public-executions/{eid}")).await["state"],
        "FINISHED"
    );

    let fb = json!({"messageId": m[1]["id"], "rating": "THUMBS_UP"});
    a.ok(Method::POST, &format!("/feedback/{id}"), fb.clone())
        .await;
    a.ok(Method::POST, &format!("/feedback/{id}"), fb).await;
    assert_eq!(
        a.get(&format!("/stats/{id}")).await,
        json!({"totalSessions": 1, "totalMessages": 2, "totalFeedback": 1, "positiveFeedback": 1})
    );

    a.ok(Method::DELETE, &format!("/chatflows/{id}"), Value::Null)
        .await;
    assert_eq!(
        a.req(Method::GET, &format!("/chatflows/{id}"), Value::Null)
            .await
            .status,
        404
    );
}

#[tokio::test]
async fn streamed_prediction() {
    let a = App::new().await;
    let id = a.flow(chat_flow("un deux trois", 0, chat_start())).await;
    let r = a
        .req(
            Method::POST,
            &format!("/internal-prediction/{id}"),
            json!({"question": "Hi", "streaming": true}),
        )
        .await;
    assert_eq!(r.headers[header::CONTENT_TYPE], "text/event-stream");
    let events: Vec<Value> = r
        .text
        .split("\n\n")
        .filter_map(|b| b.strip_prefix("message:\ndata:"))
        .map(|d| serde_json::from_str(d).unwrap())
        .collect();
    let names: Vec<&str> = events
        .iter()
        .map(|e| e["event"].as_str().unwrap())
        .collect();
    let tokens: String = events
        .iter()
        .filter(|e| e["event"] == "token")
        .map(|e| e["data"].as_str().unwrap())
        .collect();
    assert_eq!(tokens, "un deux trois");
    assert_eq!(&names[names.len() - 2..], ["metadata", "end"]);
}

#[tokio::test]
async fn external_prediction_with_api_key_and_override() {
    let a = App::new().await;
    let id = a.flow(chat_flow("ok", 0, chat_start())).await;
    let external = |key: Option<String>, body: Value| {
        let mut b = Request::builder()
            .method(Method::POST)
            .uri(format!("/api/v1/prediction/{id}"))
            .header(header::CONTENT_TYPE, "application/json");
        if let Some(k) = key {
            b = b.header(header::AUTHORIZATION, format!("Bearer {k}"));
        }
        call(&a.router, b.body(Body::from(body.to_string())).unwrap())
    };
    assert_eq!(
        external(None, json!({"question": "Hi"})).await.json()["text"],
        "ok"
    );

    assert_eq!(
        a.req(
            Method::POST,
            "/apikey",
            json!({"keyName": "k", "permissions": ["workspace:view"]})
        )
        .await
        .status,
        400
    );
    let keys = a
        .ok(
            Method::POST,
            "/apikey",
            json!({"keyName": "k", "permissions": ["agentflows:view"]}),
        )
        .await;
    assert!(keys[0].get("apiSecret").is_none());
    let (kid, key) = (
        keys[0]["id"].clone(),
        keys[0]["apiKey"].as_str().unwrap().to_string(),
    );
    a.ok(
        Method::PUT,
        &format!("/chatflows/{id}"),
        json!({"apikeyid": kid}),
    )
    .await;
    assert_eq!(external(None, json!({"question": "Hi"})).await.status, 401);
    assert_eq!(
        external(Some("wrong".into()), json!({"question": "Hi"}))
            .await
            .status,
        401
    );
    assert_eq!(
        external(Some(key.clone()), json!({"question": "Hi"}))
            .await
            .status,
        200
    );

    // The key only has its own permissions.
    let with_key = |m: Method, p: &str| {
        call(
            &a.router,
            Request::builder()
                .method(m)
                .uri(format!("/api/v1{p}"))
                .header(header::AUTHORIZATION, format!("Bearer {key}"))
                .body(Body::empty())
                .unwrap(),
        )
    };
    assert_eq!(with_key(Method::GET, "/chatflows").await.status, 200);
    assert_eq!(
        with_key(Method::DELETE, &format!("/chatflows/{id}"))
            .await
            .status,
        403
    );
    assert_eq!(with_key(Method::GET, "/credentials").await.status, 403);
}

#[tokio::test]
async fn credentials_are_never_returned_in_clear() {
    let a = App::new().await;
    let c = a.ok(Method::POST, "/credentials", json!({"name": "OpenAI", "credentialName": "openAIApi", "plainDataObj": {"openAIApiKey": "sk-secret-value"}})).await;
    let id = c["id"].as_str().unwrap();
    for path in ["/credentials".to_string(), format!("/credentials/{id}")] {
        let r = a.req(Method::GET, &path, Value::Null).await;
        assert!(
            !r.text.contains("sk-secret-value") && !r.text.contains("encryptedData"),
            "{}",
            r.text
        );
    }
    let mask = a.get(&format!("/credentials/{id}")).await["plainDataObj"]["openAIApiKey"].clone();
    a.ok(
        Method::PUT,
        &format!("/credentials/{id}"),
        json!({"name": "Renamed", "plainDataObj": {"openAIApiKey": mask}}),
    )
    .await;
    let row = a
        .state
        .db
        .get(&vibeflow_db::schema::CREDENTIAL, id)
        .await
        .unwrap()
        .unwrap();
    let enc = row["encryptedData"].as_str().unwrap();
    assert!(!enc.contains("sk-secret"));
    let data =
        vibeflow_crypto::decrypt_credential_data(enc, &a.state.secrets.encryption_key).unwrap();
    assert_eq!(data["openAIApiKey"], "sk-secret-value");
}

#[tokio::test]
async fn webhook_validates_and_runs() {
    let a = App::new().await;
    let start = json!({"startInputType": "webhookTrigger", "webhookMethod": "POST", "webhookEnableValidation": true, "webhookBodyParams": [{"name": "city", "type": "string", "required": true}], "webhookEnableAuth": true, "webhookSignatureType": "plain-token", "webhookSignatureHeader": "x-sign"});
    let id = a.flow(chat_flow("météo", 0, start)).await;
    let secret = a
        .ok(
            Method::POST,
            &format!("/chatflows/{id}/webhook-secret"),
            Value::Null,
        )
        .await["webhookSecret"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(
        !a.req(Method::GET, &format!("/chatflows/{id}"), Value::Null)
            .await
            .text
            .contains("\"webhookSecret\"")
    );
    let hook = |m: Method, sign: &str, body: &'static str| {
        call(
            &a.router,
            Request::builder()
                .method(m)
                .uri(format!("/api/v1/webhook/{id}"))
                .header("x-sign", sign)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(body))
                .unwrap(),
        )
    };
    assert_eq!(hook(Method::POST, "bad", "{}").await.status, 401);
    assert_eq!(hook(Method::PUT, &secret, "{}").await.status, 405);
    assert_eq!(
        hook(Method::POST, &secret, "{\"city\": 3}").await.status,
        400
    );
    let r = hook(Method::POST, &secret, "{\"city\": \"Lyon\"}").await;
    assert_eq!(
        (r.status.as_u16(), r.json()["text"].clone()),
        (200, json!("météo"))
    );
    let trace = a.get("/executions").await["data"][0]["executionData"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(trace.contains("Lyon") && !trace.contains(&secret));
}

#[tokio::test]
async fn schedule_runs_when_due() {
    let a = App::new().await;
    let start = json!({"startInputType": "scheduleInput", "scheduleInputMode": "text", "scheduleDefaultInput": "ping", "scheduleType": "cronExpression", "scheduleCronExpression": "0 9 * * *", "scheduleTimezone": "Europe/Paris"});
    let id = a.flow(chat_flow("pong", 0, start)).await;
    let st = a.get(&format!("/chatflows/{id}/schedule/status")).await;
    assert_eq!(
        (
            st["enabled"].clone(),
            st["record"]["cronExpression"].clone()
        ),
        (json!(true), json!("0 9 * * *"))
    );
    assert_eq!(vibeflow_api::run_due(&a.state).await.unwrap(), 0);
    let past = serde_json::from_value(json!({"nextRunAt": "2020-01-01T00:00:00.000Z"})).unwrap();
    a.state
        .db
        .update(
            &vibeflow_db::schema::SCHEDULE_RECORD,
            st["record"]["id"].as_str().unwrap(),
            past,
        )
        .await
        .unwrap();
    // A schedule that is off never runs, even when its date has passed.
    let due = |on: bool| {
        serde_json::from_value(json!({"enabled": on, "nextRunAt": "2020-01-01T00:00:00.000Z"}))
            .unwrap()
    };
    let record = st["record"]["id"].as_str().unwrap();
    let switch = format!("/chatflows/{id}/schedule/enabled");
    let r = a
        .ok(Method::PATCH, &switch, json!({"enabled": false}))
        .await;
    assert_eq!(r["enabled"], json!(false));
    let table = &vibeflow_db::schema::SCHEDULE_RECORD;
    a.state.db.update(table, record, due(false)).await.unwrap();
    assert_eq!(vibeflow_api::run_due(&a.state).await.unwrap(), 0);
    let r = a.ok(Method::PATCH, &switch, json!({"enabled": true})).await;
    assert_eq!(r["enabled"], json!(true));
    a.state.db.update(table, record, due(true)).await.unwrap();
    assert_eq!(vibeflow_api::run_due(&a.state).await.unwrap(), 1);
    assert_eq!(vibeflow_api::run_due(&a.state).await.unwrap(), 0);
    let mut log = Value::Null;
    for _ in 0..100 {
        log = a
            .get(&format!("/chatflows/{id}/schedule/trigger-logs"))
            .await["data"][0]
            .clone();
        if log["status"] != "RUNNING" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(log["status"], "SUCCEEDED", "{log}");
}

#[tokio::test]
async fn chatbot_conversation_retry_and_cancel() {
    let a = App::new().await;
    let id = a.flow(chat_flow("réponse", 0, chat_start())).await;
    let slow = a
        .flow(chat_flow(
            "un deux trois quatre cinq six sept huit neuf dix",
            300,
            chat_start(),
        ))
        .await;
    let sid = a.ok(Method::POST, "/chatbot/sessions", json!({})).await["id"]
        .as_str()
        .unwrap()
        .to_string();
    let send = |flow: String| {
        a.ok(
            Method::POST,
            Box::leak(format!("/chatbot/sessions/{sid}/messages").into_boxed_str()),
            json!({"text": "Quelle est la question ?", "agentflowId": flow}),
        )
    };

    let r = send(id.clone()).await;
    let exec = r["executionId"].as_str().unwrap().to_string();
    let s = a
        .req(
            Method::GET,
            &format!("/chatbot/executions/{exec}/stream"),
            Value::Null,
        )
        .await;
    assert!(s.text.contains("\"status\":\"COMPLETED\""), "{}", s.text);
    let m = a.get(&format!("/chatbot/sessions/{sid}/messages")).await;
    assert_eq!(m["data"].as_array().unwrap().len(), 2);
    assert_eq!(
        (
            m["data"][1]["content"].clone(),
            m["data"][1]["role"].clone()
        ),
        (json!("réponse"), json!("assistant"))
    );
    assert!(m["data"][1]["executionId"].is_string());
    assert_eq!(
        a.get("/chatbot/sessions?q=question").await["data"][0]["title"],
        "Quelle est la question ?"
    );
    assert_eq!(a.get("/chatbot/sessions?q=absent").await["total"], 0);

    let mid = r["userMessageId"].as_str().unwrap();
    let r = a
        .ok(
            Method::POST,
            &format!("/chatbot/messages/{mid}/retry"),
            json!({"mode": "retry"}),
        )
        .await;
    a.req(
        Method::GET,
        r["streamUrl"]
            .as_str()
            .unwrap()
            .strip_prefix("/api/v1")
            .unwrap(),
        Value::Null,
    )
    .await;
    let m = a.get(&format!("/chatbot/sessions/{sid}/messages")).await;
    assert_eq!(m["data"][2]["version"], 2);

    // One execution at a time, and Stop interrupts it.
    let r = send(slow.clone()).await;
    let body = json!({"text": "x", "agentflowId": slow});
    assert_eq!(
        a.req(
            Method::POST,
            &format!("/chatbot/sessions/{sid}/messages"),
            body
        )
        .await
        .status,
        409
    );
    let exec = r["executionId"].as_str().unwrap();
    let c = a
        .ok(
            Method::POST,
            &format!("/chatbot/executions/{exec}/cancel"),
            Value::Null,
        )
        .await;
    assert_eq!(c["status"], "CANCELLING");
    let s = a
        .req(
            Method::GET,
            &format!("/chatbot/executions/{exec}/stream"),
            Value::Null,
        )
        .await;
    assert!(s.text.contains("\"status\":\"CANCELLED\""), "{}", s.text);

    let mon = a.get(&format!("/chatbot/monitoring?sessionId={sid}")).await;
    assert!(mon["memory"]["total"].as_u64().unwrap() > 0);
    assert_eq!(mon["balance"]["reason"], "Local model");
    assert_eq!(
        a.req(
            Method::DELETE,
            &format!("/chatbot/sessions/{sid}"),
            Value::Null
        )
        .await
        .status,
        204
    );
    assert_eq!(
        a.get(&format!("/chatmessage/{id}?sessionId={sid}")).await,
        json!([])
    );
}

#[tokio::test]
async fn chatbot_retry_as_a_new_branch() {
    let a = App::new().await;
    // The mock answers with the reply that follows the answers it remembers.
    let id = a
        .flow(chat_flow(
            "un\n---\ndeux\n---\ntrois\n---\nquatre",
            0,
            chat_start(),
        ))
        .await;
    let sid = a.ok(Method::POST, "/chatbot/sessions", json!({})).await["id"]
        .as_str()
        .unwrap()
        .to_string();
    let wait = async |r: &Value| {
        let url = r["streamUrl"]
            .as_str()
            .unwrap()
            .strip_prefix("/api/v1")
            .unwrap();
        let s = a.req(Method::GET, url, Value::Null).await;
        assert!(s.text.contains("\"status\":\"COMPLETED\""), "{}", s.text);
    };
    let send = async |text: &str, branch: &str| {
        let r = a
            .ok(
                Method::POST,
                &format!("/chatbot/sessions/{sid}/messages"),
                json!({"text": text, "agentflowId": id, "branchId": branch}),
            )
            .await;
        wait(&r).await;
        r
    };
    let texts = |m: &Value| -> Vec<String> {
        m["data"]
            .as_array()
            .unwrap()
            .iter()
            .map(|x| x["content"].as_str().unwrap().to_string())
            .collect()
    };
    send("q1", "").await;
    let q2 = send("q2", "").await["userMessageId"]
        .as_str()
        .unwrap()
        .to_string();
    send("q3", "").await;

    // The branch remembers q1 only: the workflow gives its second reply.
    let r = a
        .ok(
            Method::POST,
            &format!("/chatbot/messages/{q2}/retry"),
            json!({"mode": "branch"}),
        )
        .await;
    wait(&r).await;
    let m = a.get(&format!("/chatbot/sessions/{sid}/messages")).await;
    let b = m["branchId"].as_str().unwrap().to_string();
    assert_ne!(b, sid);
    assert_eq!(texts(&m), ["q1", "un", "q2", "deux"]);
    assert_eq!(m["data"][2]["id"], r["userMessageId"]);
    assert_eq!(
        m["data"][2]["branches"],
        json!({"index": 1, "ids": [sid, b]})
    );
    let main = a
        .get(&format!("/chatbot/sessions/{sid}/messages?branchId={sid}"))
        .await;
    assert_eq!(texts(&main), ["q1", "un", "q2", "deux", "q3", "trois"]);
    assert_eq!(main["data"][2]["branches"]["index"], 0);
    assert!(main["data"][0]["branches"].is_null());

    // Each branch keeps its own memory.
    send("q4", &b).await;
    let m = a
        .get(&format!("/chatbot/sessions/{sid}/messages?branchId={b}"))
        .await;
    assert_eq!(texts(&m)[4..], ["q4", "trois"]);
    send("q4", &sid).await;
    let main = a.get(&format!("/chatbot/sessions/{sid}/messages")).await;
    assert_eq!(main["branchId"], sid.as_str());
    assert_eq!(texts(&main)[6..], ["q4", "quatre"]);

    // A branch of a branch replays the same question; the list grows.
    let root = m["data"][2]["id"].as_str().unwrap();
    let r = a
        .ok(
            Method::POST,
            &format!("/chatbot/messages/{root}/retry"),
            json!({"mode": "branch"}),
        )
        .await;
    wait(&r).await;
    let m = a.get(&format!("/chatbot/sessions/{sid}/messages")).await;
    assert_eq!(texts(&m), ["q1", "un", "q2", "deux"]);
    assert_eq!(m["data"][2]["branches"]["index"], 2);
    assert_eq!(m["data"][2]["branches"]["ids"].as_array().unwrap().len(), 3);

    let bad = json!({"text": "x", "agentflowId": id, "branchId": "unknown"});
    let path = format!("/chatbot/sessions/{sid}/messages");
    assert_eq!(a.req(Method::POST, &path, bad).await.status, 404);
    let path = format!("/chatbot/messages/{q2}/retry");
    assert_eq!(
        a.req(Method::POST, &path, json!({"mode": "x"}))
            .await
            .status,
        400
    );
    assert_eq!(
        a.req(
            Method::GET,
            &format!("/chatbot/sessions/{sid}/messages?branchId=x"),
            Value::Null
        )
        .await
        .status,
        404
    );

    // Deleting the session removes the memory of every branch.
    a.req(
        Method::DELETE,
        &format!("/chatbot/sessions/{sid}"),
        Value::Null,
    )
    .await;
    assert_eq!(
        a.get(&format!("/chatmessage/{id}?sessionId={b}")).await,
        json!([])
    );
}

#[tokio::test]
async fn project_space_is_the_root_of_the_tools() {
    let a = App::new().await;
    let dir = a.dir.path().join("projet");
    let sp = a
        .ok(
            Method::POST,
            "/chatbot/project-spaces",
            json!({"name": "P", "localPath": dir}),
        )
        .await;
    assert!(dir.is_dir());
    let flow = json!({"nodes": [
        node("startAgentflow_0", "Start", chat_start()),
        node("toolAgentflow_0", "Tool", json!({"toolAgentflowSelectedTool": "writeTool", "toolAgentflowSelectedToolConfig": {}, "toolInputArgs": [{"inputArgName": "path", "inputArgValue": "note.txt"}, {"inputArgName": "content", "inputArgValue": "{{question}}"}]})),
    ], "edges": [edge("startAgentflow_0", "toolAgentflow_0")]});
    let id = a.flow(flow).await;
    let sid = a
        .ok(
            Method::POST,
            "/chatbot/sessions",
            json!({"projectSpaceId": sp["id"]}),
        )
        .await["id"]
        .as_str()
        .unwrap()
        .to_string();
    let r = a
        .ok(
            Method::POST,
            &format!("/chatbot/sessions/{sid}/messages"),
            json!({"text": "contenu", "agentflowId": id}),
        )
        .await;
    let s = a
        .req(
            Method::GET,
            r["streamUrl"]
                .as_str()
                .unwrap()
                .strip_prefix("/api/v1")
                .unwrap(),
            Value::Null,
        )
        .await;
    assert_eq!(
        std::fs::read_to_string(dir.join("note.txt"))
            .ok()
            .as_deref(),
        Some("contenu"),
        "{}",
        s.text
    );
}

#[tokio::test]
async fn notes_conflict_and_trash() {
    let a = App::new().await;
    let t = a
        .ok(
            Method::PUT,
            "/notes/file",
            json!({"path": "Dossier/Note.md", "content": "v1"}),
        )
        .await["etag"]
        .clone();
    assert_eq!(
        a.req(
            Method::PUT,
            "/notes/file",
            json!({"path": "Dossier/Note.md", "content": "x"})
        )
        .await
        .status,
        409
    );
    a.ok(
        Method::PUT,
        "/notes/file",
        json!({"path": "Dossier/Note.md", "content": "v2", "baseEtag": t}),
    )
    .await;
    let c = a
        .req(
            Method::PUT,
            "/notes/file",
            json!({"path": "Dossier/Note.md", "content": "v3", "baseEtag": t}),
        )
        .await;
    assert_eq!(
        (c.status.as_u16(), c.json()["currentContent"].clone()),
        (409, json!("v2"))
    );
    assert_eq!(
        a.req(
            Method::GET,
            "/notes/file?path=../../etc/passwd",
            Value::Null
        )
        .await
        .status,
        400
    );
    assert_eq!(
        a.req(
            Method::POST,
            "/notes/move",
            json!({"from": "Dossier", "to": "Dossier/Sous"})
        )
        .await
        .status,
        400
    );
    a.ok(
        Method::POST,
        "/notes/move",
        json!({"from": "Dossier/Note.md", "to": "Autre.md"}),
    )
    .await;
    a.ok(Method::DELETE, "/notes?path=Autre.md", Value::Null)
        .await;
    assert_eq!(a.get("/notes/tree").await.as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn export_then_import() {
    let a = App::new().await;
    let mut flow = chat_flow("ok", 0, chat_start());
    let id = a.flow(flow.clone()).await;
    a.ok(
        Method::POST,
        "/variables",
        json!({"name": "v", "value": "1", "type": "static"}),
    )
    .await;
    a.ok(
        Method::POST,
        &format!("/internal-prediction/{id}"),
        json!({"question": "Hi"}),
    )
    .await;
    flow["nodes"][1]["data"]["inputs"]["llmModelConfig"]["FLOWISE_CREDENTIAL_ID"] =
        json!("cred-id");
    a.ok(
        Method::PUT,
        &format!("/chatflows/{id}"),
        json!({"flowData": flow.to_string()}),
    )
    .await;
    let sel = json!({"agentflowv2": true, "tool": true, "variable": true, "execution": true, "chat_message": true, "chat_feedback": true, "custom_template": true});
    let data = a.ok(Method::POST, "/export-import/export", sel).await;
    assert!(!data.to_string().contains("cred-id"));
    let r = a.ok(Method::POST, "/export-import/import", data).await;
    assert_eq!(
        (
            r["imported"]["AgentFlowV2"].clone(),
            r["imported"]["ChatMessage"].clone()
        ),
        (json!(2), json!(2))
    );
    assert_eq!(a.get("/chatflows").await.as_array().unwrap().len(), 4);
    // A broken flow cancels the whole import.
    let bad = json!({"AgentFlowV2": [{"name": "ok", "flowData": "{\"nodes\":[],\"edges\":[]}"}, {"name": "bad", "flowData": "{"}]});
    assert_eq!(
        a.req(Method::POST, "/export-import/import", bad)
            .await
            .status,
        400
    );
    assert_eq!(a.get("/chatflows").await.as_array().unwrap().len(), 4);
}

#[tokio::test]
async fn catalogue_and_marketplace() {
    let a = App::new().await;
    let nodes = a.get("/nodes").await;
    assert_eq!(
        nodes
            .as_array()
            .unwrap()
            .iter()
            .filter(|n| n["category"] == "Agent Flows")
            .count(),
        15
    );
    // Every agentflow node can be used, except the retriever (no document store yet).
    let hidden: Vec<_> = nodes
        .as_array()
        .unwrap()
        .iter()
        .filter(|n| n["category"] == "Agent Flows" && n["supported"] == false)
        .map(|n| n["name"].clone())
        .collect();
    assert!(hidden.is_empty(), "{hidden:?}");
    let t = a.get("/marketplaces/templates").await;
    assert_eq!(t.as_array().unwrap().len(), 27);
    assert_eq!(t[0]["type"], "AgentflowV2");
    let models = a
        .ok(
            Method::POST,
            "/node-load-method/agentAgentflow",
            json!({"loadMethod": "listModels"}),
        )
        .await;
    assert!(
        models
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["name"] == "chatOllama")
    );
    let args = a.ok(Method::POST, "/node-load-method/toolAgentflow", json!({"loadMethod": "listToolInputArgs", "inputs": {"toolAgentflowSelectedTool": "writeTool"}})).await;
    assert!(
        args.as_array()
            .unwrap()
            .iter()
            .any(|m| m["name"] == "content"),
        "{args}"
    );
    let keys = a.ok(Method::POST, "/node-load-method/llmAgentflow", json!({"loadMethod": "listRuntimeStateKeys", "previousNodes": [{"id": "startAgentflow_0", "name": "startAgentflow", "label": "Start", "inputs": {"startState": [{"key": "k", "value": ""}]}}]})).await;
    assert_eq!(keys[0]["name"], "k");
}

#[tokio::test]
async fn parallel_registrations_create_one_organization() {
    let a = Arc::new(App::empty().await);
    let calls = (0..4).map(|i| {
        let a = a.clone();
        tokio::spawn(async move { a.req(Method::POST, "/account/register", json!({"user": {"name": "U", "email": format!("u{i}@example.com"), "credential": PASSWORD}})).await.status.as_u16() })
    });
    let mut codes: Vec<u16> = futures::future::join_all(calls)
        .await
        .into_iter()
        .map(Result::unwrap)
        .collect();
    codes.sort_unstable();
    assert_eq!(codes, [201, 400, 400, 400]);
}

#[tokio::test(flavor = "multi_thread")]
async fn custom_tool_in_rust_and_custom_function() {
    let a = App::new().await;
    a.ok(
        Method::POST,
        "/variables",
        json!({"name": "SUFFIX", "value": "!", "type": "static"}),
    )
    .await;
    let t = json!({"name": "shout", "description": "Writes in capitals", "schema": "[{\"property\":\"text\",\"type\":\"string\",\"description\":\"Text\",\"required\":true}]", "func": "use vibeflow::*;\npub fn run(input: &Input) -> Result<String> { Ok(input.text(\"text\").to_uppercase() + &input.var(\"SUFFIX\")?) }"});
    let tool = a.ok(Method::POST, "/tools", t).await["id"]
        .as_str()
        .unwrap()
        .to_string();
    let flow = json!({"nodes": [
        node("startAgentflow_0", "Start", chat_start()),
        node("toolAgentflow_0", "Tool", json!({"toolAgentflowSelectedTool": format!("customTool:{tool}"), "toolInputArgs": [{"inputArgName": "text", "inputArgValue": "{{question}}"}]})),
        node("customFunctionAgentflow_0", "JS", json!({"customFunctionInputVariables": [{"variableName": "x", "variableValue": "{{toolAgentflow_0}}"}], "customFunctionJavascriptFunction": "return [$x, $flow.input].join('/')"})),
    ], "edges": [edge("startAgentflow_0", "toolAgentflow_0"), edge("toolAgentflow_0", "customFunctionAgentflow_0")]});
    let id = a.flow(flow).await;
    let r = a
        .ok(
            Method::POST,
            &format!("/internal-prediction/{id}"),
            json!({"question": "hey"}),
        )
        .await;
    assert_eq!(r["text"], "HEY!/hey");
}

/// MCP server (Streamable HTTP, JSON answers) with the tools `echo` and `fail`, protected by a
/// header.
async fn mcp_server() -> String {
    use axum::extract::Json;
    use axum::http::HeaderMap;
    use axum::response::{IntoResponse, Response};
    async fn handle(h: HeaderMap, Json(m): Json<Value>) -> Response {
        if h.get("x-key").is_none_or(|k| k != "s3cret") {
            return StatusCode::UNAUTHORIZED.into_response();
        }
        if m["id"].is_null() {
            return StatusCode::ACCEPTED.into_response();
        }
        let result = match m["method"].as_str().unwrap() {
            "initialize" => {
                json!({"protocolVersion": "2025-06-18", "capabilities": {"tools": {}}, "serverInfo": {"name": "t", "version": "1"}})
            }
            "tools/list" => json!({"tools": [
                {"name": "echo", "description": "Repeats", "inputSchema": {"type": "object", "properties": {"input": {"type": "string"}}, "required": ["input"]}, "annotations": {"readOnlyHint": true}},
                {"name": "fail", "description": "Fails", "inputSchema": {"type": "object"}},
            ]}),
            _ => {
                json!({"content": [{"type": "text", "text": format!("<{}>", m["params"]["arguments"]["input"].as_str().unwrap_or(""))}]})
            }
        };
        Json(json!({"jsonrpc": "2.0", "id": m["id"], "result": result})).into_response()
    }
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/private/mcp", l.local_addr().unwrap());
    let app = Router::new().route("/private/mcp", axum::routing::post(handle));
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    url
}

#[tokio::test]
async fn custom_mcp_server_used_by_an_agent() {
    let (a, url) = (App::new().await, mcp_server().await);
    let body = |key: &str| json!({"name": "Local", "serverUrl": url, "authType": "CUSTOM_HEADERS", "authConfig": {"headers": {"x-key": key}}});
    let made = a
        .ok(Method::POST, "/custom-mcp-servers", body("wrong"))
        .await;
    let path = format!("/custom-mcp-servers/{}", made["id"].as_str().unwrap());
    assert_eq!(made["status"], "PENDING");
    assert!(!made.to_string().contains("private") && !made.to_string().contains("wrong"));

    // A refused connection is stored, and the server is not offered to the agents.
    let authorize = format!("{path}/authorize");
    let r = a.req(Method::POST, &authorize, json!({})).await;
    assert_eq!(r.status, 400, "{}", r.text);
    assert_eq!(a.get(&path).await["status"], "ERROR");
    let offered = |method: &'static str, inputs: Value| {
        let a = &a;
        async move {
            let b = json!({"loadMethod": method, "inputs": inputs});
            a.ok(Method::POST, "/node-load-method/customMcpServerTool", b)
                .await
        }
    };
    assert_eq!(offered("listServers", json!({})).await, json!([]));

    a.ok(Method::PUT, &path, body("s3cret")).await;
    let ready = a.ok(Method::POST, &authorize, json!({})).await;
    assert_eq!(
        (&ready["status"], &ready["toolCount"]),
        (&json!("AUTHORIZED"), &json!(2))
    );
    assert_eq!(ready["tools"][0]["annotations"]["readOnlyHint"], true);
    // Saved again with the masked values: the address and the header are kept.
    a.ok(Method::PUT, &path, json!({"name": "Local 2", "serverUrl": ready["serverUrl"], "authType": "CUSTOM_HEADERS", "authConfig": ready["authConfig"]})).await;
    a.ok(Method::POST, &authorize, json!({})).await;
    assert_eq!(
        offered("listServers", json!({})).await[0]["label"],
        "Local 2"
    );
    let names = offered("listActions", json!({"mcpServerId": ready["id"]})).await;
    assert_eq!(names[0]["name"], "echo");

    let agent = |actions: Value| {
        json!({"nodes": [
            node("startAgentflow_0", "Start", chat_start()),
            node("agentAgentflow_0", "Agent", json!({"agentModel": "vibeflowMockChat", "agentModelConfig": {}, "agentReturnResponseAs": "userMessage", "agentUserMessage": "", "agentMcpServers": [
                {"agentSelectedMcpServer": "customMcpServerTool", "agentSelectedMcpServerConfig": {"mcpServerId": ready["id"], "mcpActions": actions}}
            ]})),
        ], "edges": [edge("startAgentflow_0", "agentAgentflow_0")]})
    };
    let id = a.flow(agent(json!(["echo"]))).await;
    let run = format!("/internal-prediction/{id}");
    let r = a
        .ok(
            Method::POST,
            &run,
            json!({"question": "use tool Local_2__echo hello"}),
        )
        .await;
    assert!(
        r["text"].as_str().unwrap().contains("Tool result: <hello>"),
        "{r}"
    );
    // An action that was not chosen does not exist for the agent.
    let r = a
        .ok(
            Method::POST,
            &run,
            json!({"question": "use tool Local_2__fail x"}),
        )
        .await;
    assert!(r["text"].as_str().unwrap().contains("Echo:"), "{r}");

    a.ok(Method::DELETE, &path, Value::Null).await;
    let r = a.req(Method::POST, &run, json!({"question": "x"})).await;
    assert!(!r.status.is_success() && r.text.contains("not found"));
}

#[tokio::test]
async fn agentflow_published_as_an_mcp_server() {
    let a = App::new().await;
    let id = a.flow(chat_flow("Hello from MCP", 0, chat_start())).await;
    let conf = format!("/mcp-server/{id}");
    let rpc = async |token: Option<&str>, method: &str, params: Value| {
        let mut b = Request::post(format!("/api/v1/mcp/{id}"))
            .header(header::HOST, "127.0.0.1:3011")
            .header(header::CONTENT_TYPE, "application/json")
            .header(header::ACCEPT, "application/json, text/event-stream");
        if let Some(t) = token {
            b = b.header(header::AUTHORIZATION, format!("Bearer {t}"));
        }
        let body = json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params});
        call(&a.router, b.body(Body::from(body.to_string())).unwrap()).await
    };
    assert_eq!(a.get(&conf).await["enabled"], false);
    assert_eq!(rpc(Some("x"), "tools/list", json!({})).await.status, 404);
    let bad = a.req(Method::POST, &conf, json!({"toolName": "a b"})).await;
    assert_eq!(bad.status, 400);

    let c = a
        .ok(
            Method::POST,
            &conf,
            json!({"toolName": "greet", "description": "Says hello"}),
        )
        .await;
    let token = c["token"].as_str().unwrap();
    assert_eq!(rpc(None, "tools/list", json!({})).await.status, 401);
    assert_eq!(rpc(Some("x"), "tools/list", json!({})).await.status, 401);
    let init = rpc(
        Some(token),
        "initialize",
        json!({"protocolVersion": "2025-03-26"}),
    )
    .await
    .json();
    assert_eq!(init["result"]["protocolVersion"], "2025-03-26");
    let tools = rpc(Some(token), "tools/list", json!({})).await.json();
    assert_eq!(tools["result"]["tools"][0]["name"], "greet");
    assert_eq!(tools["result"]["tools"][0]["description"], "Says hello");
    let r = rpc(
        Some(token),
        "tools/call",
        json!({"name": "greet", "arguments": {"question": "hi"}}),
    )
    .await
    .json();
    assert_eq!(r["result"]["isError"], false, "{r}");
    assert_eq!(r["result"]["content"][0]["text"], "Hello from MCP");
    let r = rpc(Some(token), "tools/call", json!({"name": "other"})).await;
    assert_eq!(r.json()["error"]["code"], -32602);

    // The token is only given by its own route.
    let flow = a.get(&format!("/chatflows/{id}")).await;
    assert!(!flow.to_string().contains(token));
    let new = a
        .ok(Method::POST, &format!("{conf}/refresh"), json!({}))
        .await;
    assert_eq!(rpc(Some(token), "ping", json!({})).await.status, 401);
    let new = new["token"].as_str().unwrap();
    assert_eq!(rpc(Some(new), "ping", json!({})).await.status, 200);
    a.ok(Method::DELETE, &conf, Value::Null).await;
    assert_eq!(rpc(Some(new), "ping", json!({})).await.status, 404);
}

#[tokio::test]
async fn document_store_from_the_loader_to_the_agent() {
    let a = App::new().await;
    let store = a
        .ok(
            Method::POST,
            "/document-store/store",
            json!({"name": "Docs", "pipelineVersion": 1}),
        )
        .await;
    assert_eq!(store["status"], "EMPTY");
    let sid = store["id"].as_str().unwrap().to_string();
    let path = format!("/document-store/store/{sid}");
    let text = "Les baleines bleues mangent du krill.\n\nLe Mont Blanc est une montagne des Alpes.\n\nRust est un langage de programmation.";
    let loader = |text: &str| json!({"storeId": sid, "loaderId": "plainText", "loaderConfig": {"text": text, "metadata": "{\"lang\":\"fr\"}"}, "splitterId": "characterTextSplitter", "splitterConfig": {"chunkSize": 50, "chunkOverlap": 0}});

    // A preview writes nothing.
    let mut p = loader(text);
    p["previewChunkCount"] = json!(2);
    let r = a
        .ok(Method::POST, "/document-store/loader/preview", p)
        .await;
    assert_eq!(
        (r["chunks"].as_array().unwrap().len(), &r["totalChunks"]),
        (2, &json!(3))
    );
    assert_eq!(a.get(&path).await["status"], "EMPTY");

    let save = async |b: Value| {
        a.ok(Method::POST, "/document-store/loader/save", b).await["id"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let lid = save(loader(text)).await;
    assert_eq!(a.get(&path).await["status"], "STALE");
    let process = format!("/document-store/loader/process/{lid}");
    let r = a.ok(Method::POST, &process, json!({"storeId": sid})).await;
    assert_eq!(
        (&r["status"], &r["totalChunks"]),
        (&json!("SYNC"), &json!(3))
    );

    // Search and agents need the index.
    let ask = json!({"storeId": sid, "query": "montagne des Alpes"});
    let query = "/document-store/vectorstore/query";
    let insert = "/document-store/vectorstore/insert";
    assert_eq!(a.req(Method::POST, query, ask.clone()).await.status, 500);
    let conf = json!({"storeId": sid, "embeddingName": "vibeflowMockEmbeddings", "embeddingConfig": {}, "vectorStoreName": "vibeflowVectorStore", "vectorStoreConfig": {"topK": 2}});
    assert_eq!(
        a.ok(Method::POST, insert, conf.clone()).await["numAdded"],
        3
    );
    let again = a.ok(Method::POST, insert, conf.clone()).await;
    assert_eq!(
        (&again["numAdded"], &again["numSkipped"]),
        (&json!(0), &json!(3))
    );
    assert_eq!(a.get(&path).await["status"], "UPSERTED");
    let r = a.ok(Method::POST, query, ask.clone()).await;
    assert_eq!(r["docs"].as_array().unwrap().len(), 2);
    let best = &r["docs"][0];
    assert!(best["pageContent"].as_str().unwrap().contains("Mont Blanc"));
    assert_eq!(
        (&best["chunkNo"], &best["metadata"]["lang"]),
        (&json!(2), &json!("fr"))
    );

    // Retriever node and agent knowledge.
    let option = a
        .ok(
            Method::POST,
            "/node-load-method/retrieverAgentflow",
            json!({"loadMethod": "listStores"}),
        )
        .await;
    assert_eq!(option[0]["name"], format!("{sid}:Docs"));
    let flow = json!({"nodes": [
        node("startAgentflow_0", "Start", chat_start()),
        node("retrieverAgentflow_0", "Retriever", json!({"retrieverKnowledgeDocumentStores": [{"documentStore": option[0]["name"]}], "retrieverQuery": "{{question}}", "outputFormat": "text"})),
        node("directReplyAgentflow_0", "Reply", json!({"directReplyMessage": "{{retrieverAgentflow_0}}"})),
    ], "edges": [edge("startAgentflow_0", "retrieverAgentflow_0"), edge("retrieverAgentflow_0", "directReplyAgentflow_0")]});
    let id = a.flow(flow).await;
    let run = format!("/internal-prediction/{id}");
    let r = a
        .ok(
            Method::POST,
            &run,
            json!({"question": "langage de programmation"}),
        )
        .await;
    assert!(r["text"].as_str().unwrap().starts_with("Rust"), "{r}");
    assert_eq!(a.get(&path).await["whereUsed"][0]["id"], id.as_str());
    let agent = json!({"nodes": [
        node("startAgentflow_0", "Start", chat_start()),
        node("agentAgentflow_0", "Agent", json!({"agentModel": "vibeflowMockChat", "agentModelConfig": {}, "agentReturnResponseAs": "userMessage", "agentUserMessage": "", "agentKnowledgeDocumentStores": [{"documentStore": option[0]["name"], "docStoreDescription": "Faits", "returnSourceDocuments": true}]})),
    ], "edges": [edge("startAgentflow_0", "agentAgentflow_0")]});
    let agent = a.flow(agent).await;
    let r = a
        .ok(
            Method::POST,
            &format!("/internal-prediction/{agent}"),
            json!({"question": "use tool search_Docs krill"}),
        )
        .await;
    assert!(
        r["text"].as_str().unwrap().starts_with("Tool result:"),
        "{r}"
    );
    assert_eq!(r["sourceDocuments"].as_array().unwrap().len(), 2, "{r}");

    // An edited chunk is the only one sent again.
    let list = a.get(&format!("/document-store/chunks/{sid}/all/1")).await;
    assert_eq!(list["count"], 3);
    let chunk = list["chunks"][0]["id"].as_str().unwrap();
    let chunk = format!("/document-store/chunks/{sid}/{lid}/{chunk}");
    let edited = json!({"pageContent": "Les dauphins mangent des poissons."});
    a.ok(Method::PUT, &chunk, edited).await;
    assert_eq!(a.get(&path).await["status"], "SYNC");
    // Its index still answers, so the store stays in the list.
    let list = json!({"loadMethod": "listStores"});
    let list = a
        .ok(Method::POST, "/node-load-method/agentAgentflow", list)
        .await;
    assert_eq!(list[0]["label"], "Docs");
    let r = a.ok(Method::POST, insert, conf).await;
    assert_eq!(
        (&r["numAdded"], &r["numSkipped"], &r["numDeleted"]),
        (&json!(1), &json!(2), &json!(1))
    );
    a.ok(Method::DELETE, &chunk, Value::Null).await;
    assert_eq!(a.get(&path).await["totalChunks"], 2);
    let h = a.get(&format!("/upsert-history/{sid}")).await;
    assert_eq!(h.as_array().unwrap().len(), 3);

    a.ok(Method::DELETE, &path, Value::Null).await;
    assert_eq!(a.req(Method::GET, &path, Value::Null).await.status, 404);
    let r = a.req(Method::POST, &run, json!({"question": "x"})).await;
    assert!(r.text.contains("not found"), "{}", r.text);
}

#[tokio::test]
async fn document_store_files_and_ingestion_api() {
    let a = App::new().await;
    let store = a
        .ok(
            Method::POST,
            "/document-store/store",
            json!({"name": "Files", "pipelineVersion": 1}),
        )
        .await;
    let sid = store["id"].as_str().unwrap().to_string();
    let upload = |t: &str| {
        use base64::Engine;
        let data = base64::engine::general_purpose::STANDARD.encode(t);
        json!(json!([format!("data:text/csv;base64,{data},filename:../a.csv")]).to_string())
    };
    let b = json!({"storeId": sid, "loaderId": "csvFile", "loaderConfig": {"csvFile": upload("nom,ville\nAda,Paris")}});
    let l = a.ok(Method::POST, "/document-store/loader/save", b).await;
    assert_eq!(l["source"], "a.csv");
    assert_eq!(l["loaderConfig"]["csvFile"], "FILE-STORAGE::[\"a.csv\"]");
    let lid = l["id"].as_str().unwrap();
    let file = a.dir.path().join("docustore").join(&sid).join(lid);
    assert!(file.join("a.csv").is_file());

    let api = format!("/document-store/upsert/{sid}");
    let post = async |b: Value| a.req(Method::POST, &api, b).await;
    assert_eq!(post(json!({"docId": "none"})).await.status, 404);
    assert!(post(json!({})).await.text.contains("Loader not configured"));
    let r = post(json!({"docId": lid})).await;
    assert!(r.text.contains("Vector store not configured"), "{}", r.text);
    let conf = json!({"storeId": sid, "embeddingName": "vibeflowMockEmbeddings", "vectorStoreName": "vibeflowVectorStore"});
    a.ok(Method::POST, "/document-store/vectorstore/save", conf)
        .await;
    let r = post(json!({"docId": lid, "metadata": "{oops"})).await;
    assert_eq!(
        (r.status.as_u16(), r.json()["message"].as_str().unwrap()),
        (400, "Error: Invalid metadata")
    );

    // A new file replaces the one of the loader.
    let form = format!(
        "--B\r\nContent-Disposition: form-data; name=\"files\"; filename=\"b.csv\"\r\nContent-Type: text/csv\r\n\r\nnom,ville\nAlan,Londres\nGrace,New York\r\n--B\r\nContent-Disposition: form-data; name=\"docId\"\r\n\r\n{lid}\r\n--B\r\nContent-Disposition: form-data; name=\"replaceExisting\"\r\n\r\ntrue\r\n--B\r\nContent-Disposition: form-data; name=\"metadata\"\r\n\r\n{{\"k\":1}}\r\n--B--\r\n"
    );
    let req = Request::post(format!("/api/v1{api}"))
        .header("x-request-from", "internal")
        .header(header::HOST, "127.0.0.1:3011")
        .header(header::COOKIE, &a.cookies)
        .header(header::CONTENT_TYPE, "multipart/form-data; boundary=B")
        .body(Body::from(form))
        .unwrap();
    let r = call(&a.router, req).await;
    assert_eq!(r.status, 200, "{}", r.text);
    assert_eq!(
        (&r.json()["numAdded"], &r.json()["docId"]),
        (&json!(2), &json!(lid))
    );
    assert!(file.join("b.csv").is_file() && !file.join("a.csv").exists());

    // Without `replaceExisting`, a second loader with its own copy of the file.
    let r = post(json!({"docId": lid})).await.json();
    assert_ne!(r["docId"], json!(lid));
    let s = a.get(&format!("/document-store/store/{sid}")).await;
    assert_eq!(
        (s["loaders"].as_array().unwrap().len(), &s["totalChunks"]),
        (2, &json!(4))
    );
    let r = a
        .ok(
            Method::POST,
            &format!("/document-store/refresh/{sid}"),
            json!({}),
        )
        .await;
    assert_eq!(
        (&r["numAdded"], &r["numSkipped"]),
        (&json!(0), &json!(4)),
        "{r}"
    );
    let one = format!("/document-store/loader/{sid}/{lid}");
    let s = a.ok(Method::DELETE, &one, Value::Null).await;
    assert_eq!(
        (&s["totalChunks"], &s["status"]),
        (&json!(2), &json!("UPSERTED"))
    );
    assert!(!file.exists());
}
