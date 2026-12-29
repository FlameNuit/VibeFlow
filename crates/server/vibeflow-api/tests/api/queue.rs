//! Several servers and workers for one application (`FILES_QUEUE_WORKERS.md`). Redis is a small
//! server that speaks its protocol, written for the tests.

use super::hybrid::{mock, text_loader, vector};
use super::*;
use futures::StreamExt;
use std::time::Instant;
use tokio_util::sync::CancellationToken;
use vibeflow_config::QueueConfig;
use vibeflow_db::{Query, schema};
use vibeflow_queue::testing::SmallRedis;

/// Kept until the end of the test program: the processes of a test stop with its runtime.
pub async fn redis() -> &'static SmallRedis {
    Box::leak(Box::new(SmallRedis::start().await))
}

pub fn link(url: &str) -> QueueConfig {
    let vars = [("MODE", "queue"), ("REDIS_URL", url)];
    let vars: HashMap<String, String> = vars.map(|(k, v)| (k.into(), v.into())).into();
    AppConfig::from_source(&vars).unwrap().queue.unwrap()
}

pub async fn worker(cfg: AppConfig) -> (AppState, CancellationToken) {
    let state = Inner::open_worker(cfg).await.unwrap();
    let stop = CancellationToken::new();
    let (s, t) = (state.clone(), stop.clone());
    tokio::spawn(async move {
        vibeflow_api::work(&s, t).await;
        vibeflow_api::leave(&s).await;
    });
    (state, stop)
}

struct Group {
    a: App,
    /// Second server, with the session opened on the first one.
    b: App,
    cfg: AppConfig,
    redis: &'static SmallRedis,
}

impl Group {
    async fn new(extra: &[(&str, &str)]) -> Group {
        let redis = redis().await;
        let dir = tempfile::tempdir().unwrap();
        let mut cfg = App::settings(&dir, extra).await;
        let mut queue = link(&redis.url());
        queue.dashboard = extra.contains(&("ENABLE_BULLMQ_DASHBOARD", "true"));
        cfg.queue = Some(queue);
        let mut a = App::open(cfg.clone(), dir).await;
        let mut b = App::open(cfg.clone(), tempfile::tempdir().unwrap()).await;
        let account =
            json!({"user": {"name": "Ada", "email": "ada@example.com", "credential": PASSWORD}});
        let r = a.req(Method::POST, "/account/register", account).await;
        assert_eq!(r.status, 201, "{}", r.text);
        a.cookies = cookies(&r);
        b.cookies = a.cookies.clone();
        Group { a, b, cfg, redis }
    }

    async fn with_worker() -> Group {
        let g = Group::new(&[]).await;
        worker(g.cfg.clone()).await;
        g
    }
}

fn plain(v: &Value) -> Value {
    let mut v = v.clone();
    let m = v.as_object_mut().unwrap();
    for k in ["chatId", "chatMessageId", "executionId", "sessionId"] {
        assert!(m.remove(k).is_some_and(|v| v.is_string()), "{k}: {m:?}");
    }
    // Contains dates and the time spent.
    m.remove("agentFlowExecutedData");
    v
}

/// Reads an open answer little by little.
struct Reader(axum::body::BodyDataStream, String);

impl Reader {
    async fn open(a: &App, m: Method, path: &str, body: Value) -> Reader {
        let req = Request::builder()
            .method(m)
            .uri(format!("/api/v1{path}"))
            .header("x-request-from", "internal")
            .header(header::HOST, "127.0.0.1:3011")
            .header(header::CONTENT_TYPE, "application/json")
            .header(header::COOKIE, &a.cookies)
            .body(Body::from(body.to_string()))
            .unwrap();
        let r = a.router.clone().oneshot(req).await.unwrap();
        assert_eq!(r.status(), 200, "{path}");
        Reader(r.into_body().into_data_stream(), String::new())
    }
    async fn until(&mut self, what: &str) {
        while !self.1.contains(what) {
            let b = tokio::time::timeout(Duration::from_secs(20), self.0.next()).await;
            let b = b.unwrap_or_else(|_| panic!("no {what}: {}", self.1));
            let b = b.unwrap_or_else(|| panic!("end without {what}: {}", self.1));
            self.1.push_str(std::str::from_utf8(&b.unwrap()).unwrap());
        }
    }
    async fn rest(mut self) -> String {
        while let Ok(Some(b)) = tokio::time::timeout(Duration::from_secs(20), self.0.next()).await {
            self.1.push_str(std::str::from_utf8(&b.unwrap()).unwrap());
        }
        self.1
    }
}

#[tokio::test]
async fn same_answers_as_a_single_process() {
    let alone = App::new().await;
    let g = Group::with_worker().await;
    let flow = chat_flow("un deux trois", 0, chat_start());
    let (x, y) = (alone.flow(flow.clone()).await, g.a.flow(flow).await);
    let ask = async |a: &App, id: &str| {
        let p = format!("/internal-prediction/{id}");
        let one = a
            .ok(
                Method::POST,
                &p,
                json!({"question": "Hi", "streaming": false}),
            )
            .await;
        let stream = a
            .req(
                Method::POST,
                &p,
                json!({"question": "Hi", "streaming": true}),
            )
            .await;
        let events: Vec<Value> = stream
            .text
            .split("\n\n")
            .filter_map(|b| b.strip_prefix("message:\ndata:"))
            .map(|d| serde_json::from_str(d).unwrap())
            .collect();
        let names: Vec<String> = events.iter().map(|e| e["event"].to_string()).collect();
        let tokens: Vec<Value> = events
            .iter()
            .filter(|e| e["event"] == "token")
            .map(|e| e["data"].clone())
            .collect();
        (plain(&one), names, tokens)
    };
    let expected = ask(&alone, &x).await;
    // The second server knows the session and the flow created by the first one.
    assert_eq!(ask(&g.a, &y).await, expected);
    assert_eq!(ask(&g.b, &y).await, expected);
    let all = g.b.get("/executions").await;
    assert_eq!(all["total"], 4);
    assert!(
        all["data"]
            .as_array()
            .unwrap()
            .iter()
            .all(|e| e["state"] == "FINISHED")
    );

    // An error keeps its status and its message.
    let bad = json!({"nodes": [node("startAgentflow_0", "Start", chat_start()), node("llmAgentflow_0", "LLM", json!({"llmModel": "unknown"}))], "edges": [edge("startAgentflow_0", "llmAgentflow_0")]});
    let (x, y) = (alone.flow(bad.clone()).await, g.a.flow(bad).await);
    let fail = async |a: &App, id: &str| {
        let p = format!("/internal-prediction/{id}");
        let r = a.req(Method::POST, &p, json!({"question": "Hi"})).await;
        (r.status, r.json()["message"].clone())
    };
    let (one, two) = (fail(&alone, &x).await, fail(&g.b, &y).await);
    assert!(!one.0.is_success());
    assert_eq!(one, two);
}

#[tokio::test]
async fn a_run_is_stopped_from_another_server() {
    let g = Group::with_worker().await;
    let id =
        g.a.flow(chat_flow(
            "a b c d e f g h i j k l m n o p",
            400,
            chat_start(),
        ))
        .await;
    let body = json!({"question": "Hi", "chatId": "c1", "streaming": true});
    let p = format!("/internal-prediction/{id}");
    let mut r = Reader::open(&g.a, Method::POST, &p, body).await;
    r.until("\"token\"").await;
    let at = Instant::now();
    let stop = format!("/chatmessage/abort/{id}/c1");
    g.b.ok(Method::PUT, &stop, Value::Null).await;
    let all = r.rest().await;
    assert!(at.elapsed() < Duration::from_secs(3), "{:?}", at.elapsed());
    assert!(all.contains("\"abort\""), "{all}");
    let e = g.b.get("/executions").await;
    assert_eq!(e["data"][0]["state"], "TERMINATED", "{e}");
}

#[tokio::test]
async fn a_conversation_is_shared_by_the_servers() {
    let g = Group::with_worker().await;
    let slow =
        g.a.flow(chat_flow(
            "un deux trois quatre cinq six sept huit",
            300,
            chat_start(),
        ))
        .await;
    let sid = g.a.ok(Method::POST, "/chatbot/sessions", json!({})).await;
    let sid = sid["id"].as_str().unwrap().to_string();
    let to = format!("/chatbot/sessions/{sid}/messages");
    let message = json!({"text": "Bonjour", "agentflowId": slow});
    let exec = g.a.ok(Method::POST, &to, message.clone()).await["executionId"].clone();
    let exec = exec.as_str().unwrap().to_string();
    // The second server sees the run, refuses another one, and follows it from its beginning.
    let s = g.b.get(&format!("/chatbot/sessions/{sid}")).await;
    assert!(s.to_string().contains(&exec), "{s}");
    let r = g.b.req(Method::POST, &to, message.clone()).await;
    assert_eq!(r.status, 409, "{}", r.text);
    let path = format!("/chatbot/executions/{exec}/stream");
    let mut there = Reader::open(&g.b, Method::GET, &path, Value::Null).await;
    let mut here = Reader::open(&g.a, Method::GET, &path, Value::Null).await;
    there.until("deux").await;
    here.until("deux").await;
    let (there, here) = tokio::join!(there.rest(), here.rest());
    let lines = |t: &str| -> Vec<String> {
        let l = t
            .split("\n\n")
            .filter(|l| !l.is_empty() && !l.starts_with(':'));
        l.map(str::to_string).collect()
    };
    assert_eq!(lines(&there), lines(&here));
    assert!(there.contains("\"COMPLETED\""), "{there}");

    // Cancelled from the other server.
    let exec = g.b.ok(Method::POST, &to, message).await["executionId"].clone();
    let exec = exec.as_str().unwrap().to_string();
    let path = format!("/chatbot/executions/{exec}/stream");
    let mut r = Reader::open(&g.a, Method::GET, &path, Value::Null).await;
    r.until("\"token\"").await;
    let cancel = format!("/chatbot/executions/{exec}/cancel");
    let c = g.a.ok(Method::POST, &cancel, json!({})).await;
    assert_eq!(c["status"], "CANCELLING");
    assert!(r.rest().await.contains("\"CANCELLED\""));
    let m = g.a.get(&to).await;
    assert_eq!(m["data"].as_array().unwrap().len(), 4, "{m}");
}

#[tokio::test]
async fn every_token_arrives_while_the_run_goes_on() {
    let g = Group::with_worker().await;
    let a = &g.a;
    let flow = a
        .flow(chat_flow(&"mot ".repeat(60), 20, chat_start()))
        .await;
    let body = json!({"question": "Hi", "streaming": true});
    let p = format!("/internal-prediction/{flow}");
    let at = Instant::now();
    let mut r = Reader::open(a, Method::POST, &p, body).await;
    r.until("\"token\"").await;
    let first = at.elapsed();
    let all = r.rest().await;
    assert_eq!(all.matches("\"event\":\"token\"").count(), 60, "{all}");
    let after = at.elapsed() - first;
    assert!(
        after > Duration::from_millis(600),
        "{first:?} then {after:?}"
    );
}

#[tokio::test]
async fn limits_are_counted_once_for_all_the_servers() {
    let g = Group::with_worker().await;
    let id = g.a.flow(chat_flow("ok", 0, chat_start())).await;
    let limit = json!({"rateLimit": {"status": true, "limitMax": 3, "limitDuration": 60, "limitMsg": "Quota reached"}});
    let body = json!({"apiConfig": limit.to_string()});
    g.a.ok(Method::PUT, &format!("/chatflows/{id}"), body).await;
    let from = async |a: &App| {
        let req = Request::builder()
            .method(Method::POST)
            .uri(format!("/api/v1/prediction/{id}"))
            .header(header::CONTENT_TYPE, "application/json")
            .header("x-forwarded-for", "203.0.113.7")
            .body(Body::from(json!({"question": "Hi"}).to_string()));
        call(&a.router, req.unwrap()).await.status.as_u16()
    };
    let mut all = vec![];
    for a in [&g.a, &g.b, &g.a, &g.b, &g.a] {
        all.push(from(a).await);
    }
    assert_eq!(all, [200, 200, 200, 429, 429]);

    // The failures of a sign-in too.
    let bad = json!({"email": "ada@example.com", "password": "bad"});
    let mut n = 0;
    for a in [&g.a, &g.b].into_iter().cycle().take(30) {
        let r = a.req(Method::POST, "/auth/login", bad.clone()).await;
        if r.status == 429 {
            break;
        }
        n += 1;
    }
    assert!(n < 30);
    for a in [&g.a, &g.b] {
        let r = a.req(Method::POST, "/auth/login", bad.clone()).await;
        assert_eq!(r.status, 429);
    }
}

#[tokio::test]
async fn values_given_once_are_read_by_any_server() {
    let g = Group::new(&[]).await;
    let life = Duration::from_secs(60);
    let v = json!({"kind": "sso-user", "user": {"id": "secret-value"}});
    let key = g.a.state.transient_put(v.clone(), life).await.unwrap();
    // Neither the key nor the value can be read in Redis.
    let name = g
        .redis
        .keys()
        .into_iter()
        .find(|k| k.contains("transient:"));
    assert!(!name.unwrap().contains(&key));
    assert_eq!(g.b.state.transient_take(&key).await, Some(v));
    assert_eq!(g.a.state.transient_take(&key).await, None);
}

#[tokio::test]
async fn a_schedule_runs_once_for_all_the_servers() {
    let g = Group::with_worker().await;
    let start = json!({"startInputType": "scheduleInput", "scheduleInputMode": "text", "scheduleDefaultInput": "ping", "scheduleType": "cronExpression", "scheduleCronExpression": "0 9 * * *", "scheduleTimezone": "Europe/Paris"});
    let id = g.a.flow(chat_flow("pong", 0, start)).await;
    let st = g.a.get(&format!("/chatflows/{id}/schedule/status")).await;
    let past = json!({"nextRunAt": "2020-01-01T00:00:00.000Z"});
    let past = past.as_object().unwrap().clone();
    let record = st["record"]["id"].as_str().unwrap();
    let db = &g.a.state.db;
    db.update(&schema::SCHEDULE_RECORD, record, past)
        .await
        .unwrap();
    let (x, y) = tokio::join!(
        vibeflow_api::run_due(&g.a.state),
        vibeflow_api::run_due(&g.b.state)
    );
    x.unwrap();
    y.unwrap();
    let logs = format!("/chatflows/{id}/schedule/trigger-logs");
    let mut l = Value::Null;
    for _ in 0..100 {
        l = g.b.get(&logs).await;
        if l["data"][0]["status"] == "SUCCEEDED" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(l["data"].as_array().unwrap().len(), 1, "{l}");
    assert_eq!(l["data"][0]["status"], "SUCCEEDED", "{l}");
}

#[tokio::test]
async fn a_webhook_received_by_another_server_is_observed() {
    let g = Group::with_worker().await;
    let start = json!({"startInputType": "webhookTrigger", "webhookMethod": "POST"});
    let id = g.a.flow(chat_flow("bonjour", 0, start)).await;
    let base = format!("/webhook-listener/{id}");
    // Registered on a server, opened on the other: a load balancer may do that.
    let l =
        g.a.ok(Method::POST, &format!("{base}/register"), json!({}))
            .await;
    assert_ne!(l["replicaId"], "single");
    let key = l["listenerId"].as_str().unwrap();
    let path = format!("{base}/stream/{key}");
    let mut r = Reader::open(&g.b, Method::GET, &path, Value::Null).await;
    r.until("listenerReady").await;
    let req = Request::builder()
        .method(Method::POST)
        .uri(format!("/api/v1/webhook/{id}"))
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from("{}"));
    let hook = call(&g.a.router, req.unwrap()).await;
    assert_eq!(hook.json()["text"], "bonjour");
    r.until("executionEnd").await;
    assert!(
        r.1.contains("\"token\"") && r.1.contains("nextAgentFlow"),
        "{}",
        r.1
    );
}

#[tokio::test]
async fn documents_are_processed_by_a_worker() {
    let g = Group::with_worker().await;
    let sid = g.a.store("Docs").await;
    let text = "# Un\n\nAda Lovelace travaille chez ACME.";
    let body = text_loader(&sid, text, "extract", mock("Ada Lovelace", "queue-d", 0));
    let lid = g.a.loader(body.clone()).await;
    let preview = json!({"storeId": sid, "id": lid, "loaderId": "plainText", "loaderConfig": {"text": "Ada"}, "previewChunkCount": 5});
    let p =
        g.b.ok(Method::POST, "/document-store/loader/preview", preview)
            .await;
    assert!(!p["chunks"].as_array().unwrap().is_empty(), "{p}");
    assert_eq!(g.a.process(&sid, &lid).await["status"], "SYNC");
    let insert = "/document-store/vectorstore/insert";
    g.a.ok(Method::POST, insert, vector(&sid, json!({}))).await;
    let ask = async |a: &App, q: &str| {
        let b = json!({"storeId": sid, "query": q, "mode": "hybrid"});
        let r = a
            .ok(Method::POST, "/document-store/vectorstore/query", b)
            .await;
        r["docs"].to_string()
    };
    // The indexes written by the worker are read by both servers, the graph included.
    for a in [&g.a, &g.b] {
        assert!(ask(a, "Ada").await.contains("Ada Lovelace"));
        let st = a.get(&format!("/document-store/store/{sid}")).await;
        assert_eq!(st["status"], "UPSERTED", "{st}");
        let graph = a.get(&format!("/document-store/graph/{sid}/stats")).await;
        assert!(graph.to_string().contains("nodes"), "{graph}");
    }
    // A change asked to a server is seen by the other one, which had them in memory.
    let mut b = text_loader(
        &sid,
        "# Un\n\nGrace",
        "extract",
        mock("Grace Hopper", "queue-e", 0),
    );
    b["id"] = json!(lid);
    g.b.loader(b).await;
    g.b.process(&sid, &lid).await;
    g.b.ok(Method::POST, insert, vector(&sid, json!({}))).await;
    let mut found = String::new();
    for _ in 0..40 {
        found = ask(&g.a, "Grace").await;
        if found.contains("Grace Hopper") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(
        found.contains("Grace Hopper") && !found.contains("Lovelace"),
        "{found}"
    );
    g.b.ok(
        Method::DELETE,
        &format!("/document-store/store/{sid}"),
        Value::Null,
    )
    .await;
}

#[tokio::test]
async fn document_jobs_are_controlled_from_any_server() {
    let mut g = Group::new(&[("RAG_SEGMENT_CONCURRENCY", "1")]).await;
    g.cfg.queue.as_mut().unwrap().concurrency = 1;
    let sid = g.a.store("Jobs").await;
    // Long enough for all the orders, which go through another server.
    let text: String = (0..15)
        .map(|i| format!("# T{i}\n\n{}\n\n", "mot ".repeat(500)))
        .collect();
    let slow = text_loader(&sid, &text, "extract", mock("ok", "queue-j", 300));
    let lid = g.a.loader(slow).await;
    let start = async |a: &App| {
        let p = format!("/document-store/loader/process/{lid}");
        let b = json!({"storeId": sid, "async": true});
        a.ok(Method::POST, &p, b).await["id"].clone()
    };
    let act = async |a: &App, id: &Value, what: &str| {
        let p = format!("/document-store/jobs/{}/{what}", id.as_str().unwrap());
        a.req(Method::POST, &p, json!({})).await
    };
    // No worker yet: the job waits, the store is reserved, and the job can be given up.
    let id = start(&g.a).await;
    let r = act(&g.b, &id, "pause").await;
    assert_eq!(r.status, 409, "{}", r.text);
    let store = format!("/document-store/store/{sid}");
    let r = g.b.req(Method::DELETE, &store, Value::Null).await;
    assert_eq!(r.status, 409, "{}", r.text);
    assert_eq!(act(&g.b, &id, "cancel").await.json()["status"], "CANCELLED");
    assert_eq!(g.a.job(&id).await["status"], "CANCELLED");

    worker(g.cfg.clone()).await;
    let id = start(&g.a).await;
    let path = format!("/document-store/jobs/{}/events", id.as_str().unwrap());
    let events = Reader::open(&g.b, Method::GET, &path, Value::Null).await;
    // Read at once, as a browser does: the state is only looked at when somebody reads.
    let events = tokio::spawn(events.rest());
    g.b.wait(&id, |j| j["progress"]["done"].as_u64() >= Some(1))
        .await;
    let st = g.b.get(&store).await;
    assert_eq!(st["loaders"][0]["status"], "SYNCING", "{st}");
    let r = g.b.req(Method::DELETE, &store, Value::Null).await;
    assert_eq!(r.status, 409, "{}", r.text);
    act(&g.b, &id, "pause").await;
    g.a.wait(&id, |j| j["status"] == "PAUSED").await;
    // The other servers read the state a few times per second.
    tokio::time::sleep(Duration::from_secs(1)).await;
    act(&g.a, &id, "resume").await;
    g.b.wait(&id, |j| j["status"] == "RUNNING").await;
    act(&g.b, &id, "cancel").await;
    assert_eq!(g.a.end(&id).await["status"], "CANCELLED");
    let all = events.await.unwrap();
    assert!(all.contains("PAUSED") && all.contains("CANCELLED"), "{all}");
    // The store is free again.
    g.b.ok(Method::DELETE, &store, Value::Null).await;
}

#[tokio::test]
async fn processes_that_cannot_work_together_are_refused() {
    let g = Group::new(&[]).await;
    // Another key: this process could not read the credentials.
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = App::settings(&dir, &[]).await;
    cfg.queue = Some(link(&g.redis.url()));
    let e = Inner::open(cfg.clone()).await.err().unwrap();
    assert!(e.contains("encryption key"), "{e}");
    cfg.queue = None;
    let e = Inner::open_worker(cfg.clone()).await.err().unwrap();
    assert!(e.contains("MODE=queue"), "{e}");
    cfg.queue = Some(link("redis://127.0.0.1:1"));
    let e = Inner::open(cfg).await.err().unwrap();
    assert!(e.contains("REDIS_URL"), "{e}");
}

#[tokio::test]
async fn what_a_stopped_server_was_doing_is_closed() {
    let g = Group::new(&[]).await;
    let row = json!({"agentflowId": "x", "sessionId": "s", "state": "INPROGRESS", "executionData": "[]", "workspaceId": "w"});
    let db = &g.a.state.db;
    let mut ids = vec![];
    for s in [&g.a.state, &g.b.state] {
        let r = db.insert(&schema::EXECUTION, row.as_object().unwrap().clone());
        let id = r.await.unwrap()["id"].as_str().unwrap().to_string();
        s.own("execution", &id).await;
        ids.push(id);
    }
    // A third server starts, then the second one leaves: only the runs of the latter are closed.
    let dir = tempfile::tempdir().unwrap();
    let c = App::open(g.cfg.clone(), dir).await;
    vibeflow_api::leave(&g.b.state).await;
    let mut states = vec![];
    for id in &ids {
        let r = c.state.db.get(&schema::EXECUTION, id).await.unwrap();
        states.push(r.unwrap()["state"].clone());
    }
    assert_eq!(states, ["INPROGRESS", "TERMINATED"]);
}

#[tokio::test]
async fn the_page_of_the_queues_shows_no_content() {
    let g = Group::new(&[]).await;
    let r = g.a.req(Method::GET, "/admin/queues", Value::Null).await;
    assert_eq!(r.status, 404);
    assert_eq!(g.a.get("/settings").await["queues"], false);

    let g = Group::new(&[("ENABLE_BULLMQ_DASHBOARD", "true")]).await;
    worker(g.cfg.clone()).await;
    assert_eq!(g.a.get("/settings").await["queues"], true);
    let id = g.a.flow(chat_flow("réponse", 0, chat_start())).await;
    let p = format!("/internal-prediction/{id}");
    g.a.ok(Method::POST, &p, json!({"question": "question privée"}))
        .await;
    let o = g.b.get("/admin/queues").await;
    let members = o["members"].as_array().unwrap();
    let roles: Vec<_> = members.iter().map(|m| &m["role"]).collect();
    assert_eq!(roles, ["server", "server", "worker"], "{o}");
    assert_eq!(o["jobs"][0]["name"], "Flow", "{o}");
    assert_eq!(o["jobs"][0]["state"], "completed", "{o}");
    assert!(!o.to_string().contains("privée"));
    let anonymous = App {
        cookies: String::new(),
        ..g.b
    };
    let r = anonymous
        .req(Method::GET, "/admin/queues", Value::Null)
        .await;
    assert_eq!(r.status, 401);
    // Nothing remains of the question in Redis.
    let q = Query::new();
    assert_eq!(
        anonymous
            .state
            .db
            .count(&schema::CHAT_FLOW, &q)
            .await
            .unwrap(),
        2
    );
}
