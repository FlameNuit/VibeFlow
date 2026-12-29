//! The endpoints of the original API (`endpoints.tsv`, made by `scripts/gen_api_contract.py`):
//! each one exists, asks for the same permission, or is refused on purpose. Then the endpoints that
//! the screens do not use.

use super::accounts::{login, member};
use super::*;
use vibeflow_db::{Query, schema};

/// Public in the original; VibeFlow asks for a session (VF-ADR-53).
const STRICTER: [(&str, &str); 7] = [
    ("GET", "/feedback/:id"),
    ("GET", "/leads/:id"),
    ("DELETE", "/leads/:id"),
    ("POST", "/oauth2-credential/refresh/:credentialId"),
    ("POST", "/webhook-listener/:id/register"),
    ("GET", "/webhook-listener/:id/stream/:listenerId"),
    ("DELETE", "/webhook-listener/:id/listener/:listenerId"),
];

/// Public endpoints that check a key or a token by themselves: an unknown one is refused.
const OWN_CHECK: [&str; 4] = [
    "/verify/apikey/",
    "/chatflows/apikey/",
    "/mcp/",
    "/auth/sso-success",
];

struct Endpoint {
    method: Method,
    path: String,
    permissions: Vec<String>,
    access: String,
    expected: String,
}

fn endpoints() -> Vec<Endpoint> {
    include_str!("endpoints.tsv")
        .lines()
        .map(|l| {
            let c: Vec<&str> = l.split('\t').collect();
            Endpoint {
                method: match c[0] {
                    "ALL" => Method::POST,
                    m => m.parse().unwrap(),
                },
                path: c[1].into(),
                // The assistants do not exist any more, and their permissions neither.
                permissions: c[2]
                    .split(',')
                    .filter(|p| !p.is_empty() && !p.starts_with("assistants:"))
                    .map(str::to_string)
                    .collect(),
                access: c[3].into(),
                expected: c[4].into(),
            }
        })
        .collect()
}

impl Endpoint {
    fn url(&self) -> String {
        let parts = self.path.split('/').map(|p| {
            if p == ":pageNo" {
                "1"
            } else if p.starts_with(':') {
                "11111111-2222-4333-8444-555555555555"
            } else {
                p
            }
        });
        let url = parts.collect::<Vec<_>>().join("/");
        // The public paths of the gateway end with the separator.
        if self.expected == "id" && self.access == "public" {
            url + "/"
        } else {
            url
        }
    }

    async fn call(&self, a: &App) -> Resp {
        let body = match self.method {
            Method::GET => Value::Null,
            _ => json!({}),
        };
        a.req(self.method.clone(), &self.url(), body).await
    }

    fn stricter(&self) -> bool {
        STRICTER.contains(&(self.method.as_str(), &self.path))
    }

    fn own_check(&self) -> bool {
        OWN_CHECK.iter().any(|p| self.path.starts_with(p))
    }
}

/// The route is not in the table: this method, or this path.
fn unknown(r: &Resp) -> bool {
    (r.status == 405 && r.text.is_empty())
        || (r.status == 404 && r.json()["message"] == "Not Found")
}

fn said(e: &Endpoint, r: &Resp) -> String {
    let text: String = r.text.chars().take(120).collect();
    format!("{} {}: {} {text}", e.method, e.path, r.status)
}

#[tokio::test]
async fn every_endpoint_of_the_original_is_known() {
    let a = App::new().await;
    let guest = App {
        router: a.router.clone(),
        state: a.state.clone(),
        cookies: String::new(),
        dir: tempfile::tempdir().unwrap(),
    };
    let all = endpoints();
    assert!(all.len() > 300);
    let mut wrong = vec![];
    for e in &all {
        // Without a session. The public endpoints decide by themselves.
        let r = e.call(&guest).await;
        let public = e.access == "public" && e.permissions.is_empty() && !e.stricter();
        if e.expected != "removed" && !e.own_check() && (r.status == 401) == public {
            wrong.push(format!("without session: {}", said(e, &r)));
        }
        if e.path == "/account/logout" {
            continue;
        }
        let r = e.call(&a).await;
        let good = match e.expected.as_str() {
            "kept" => !unknown(&r) && r.status != 401 && r.status != 403,
            "id" => r.status == 412,
            "closed" => r.status == 403,
            _ => r.status == 404 && unknown(&r),
        };
        // Another account is never changed (RG-21-1).
        let own = e.method == Method::PUT && e.path == "/user" && r.status == 403;
        if !good && !(e.own_check() && r.status == 401) && !own {
            wrong.push(format!("{}: {}", e.expected, said(e, &r)));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[tokio::test]
async fn every_endpoint_asks_for_its_permission() {
    let a = App::new().await;
    let b = member(&a, "bob@example.com", json!(["none:none"])).await;
    let db = &a.state.db;
    let role = Query::new().eq("name", "editor");
    let role = db.find_one(&schema::ROLE, &role).await.unwrap().unwrap()["id"].clone();
    let give = async |p: Value| {
        let c = json!({"permissions": p.to_string()});
        let c = c.as_object().unwrap().clone();
        db.update(&schema::ROLE, role.as_str().unwrap(), c)
            .await
            .unwrap();
    };
    let mut wrong = vec![];
    let all = endpoints();
    let asked = || {
        all.iter()
            .filter(|e| !e.permissions.is_empty() && e.expected != "removed")
    };
    assert!(asked().count() > 150);
    for e in asked() {
        let r = e.call(&b).await;
        // A workspace where the caller has no right is not said to exist.
        let hidden = r.status == 404 && r.text.contains("Workspace Not Found");
        if r.status != 403 && !hidden {
            wrong.push(format!("without permission: {}", said(e, &r)));
        }
    }
    let mut each: Vec<&String> = asked().flat_map(|e| &e.permissions).collect();
    each.sort();
    each.dedup();
    for p in each {
        give(json!([p])).await;
        for e in asked().filter(|e| e.permissions.contains(p)) {
            let r = e.call(&b).await;
            if unknown(&r) || r.status == 401 || r.status == 403 {
                wrong.push(format!("with {p}: {}", said(e, &r)));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

async fn with_key(a: &App, key: &str, m: Method, path: &str, body: Value) -> Resp {
    let r = Request::builder()
        .method(m)
        .uri(format!("/api/v1{path}"))
        .header(header::HOST, "127.0.0.1:3011")
        .header(header::AUTHORIZATION, format!("Bearer {key}"))
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    call(&a.router, r).await
}

#[tokio::test]
async fn programs_use_the_other_endpoints_with_a_key() {
    let a = App::new().await;
    let id = a.flow(chat_flow("ok", 0, chat_start())).await;
    let rights = json!(["agentflows:view", "agentflows:update"]);
    let keys = json!({"keyName": "k", "permissions": rights});
    let keys = a.ok(Method::POST, "/apikey", keys).await;
    let key = keys
        .as_array()
        .unwrap()
        .iter()
        .find(|k| k["keyName"] == "k");
    let key = key.unwrap()["apiKey"].as_str().unwrap().to_string();

    // The key is checked without a session.
    let check = async |k: &str| {
        let r = Request::get(format!("/api/v1/verify/apikey/{k}"))
            .header(header::HOST, "127.0.0.1:3011");
        call(&a.router, r.body(Body::empty()).unwrap()).await
    };
    let r = check(&key).await;
    assert_eq!((r.status.as_u16(), r.text.as_str()), (200, "OK"));
    assert_eq!(check("other").await.status, 401);

    let post = async |path: &str, body: Value| with_key(&a, &key, Method::POST, path, body).await;
    // A function: values, variables only for those who see them, and the reason of a failure.
    a.ok(
        Method::POST,
        "/variables",
        json!({"name": "city", "value": "Paris", "type": "static"}),
    )
    .await;
    let code = "return `${$name} ${$n + 1} ${$vars.city}`";
    let body =
        json!({"javascriptFunction": code, "name": "Bob", "functionInputVariables": {"n": 2}});
    let r = post("/node-custom-function", body.clone()).await;
    assert_eq!(r.json(), "Bob 3 undefined", "{}", r.text);
    let r = a.ok(Method::POST, "/node-custom-function", body).await;
    assert_eq!(r, "Bob 3 Paris");
    let bad = json!({"javascriptFunction": "throw new Error('no')"});
    let r = post("/node-custom-function", bad).await;
    assert!(r.status == 500 && r.text.contains("no"), "{}", r.text);

    // Parameters of a node.
    let n = node("llmAgentflow_0", "Answer", json!({"llmEnableMemory": true}));
    let r = post("/node-config", n["data"].clone()).await.json();
    let names: Vec<&str> = (r.as_array().unwrap().iter())
        .map(|p| p["name"].as_str().unwrap())
        .collect();
    assert!(names.contains(&"llmMemoryType"), "{names:?}");
    assert_eq!(
        (&r[0]["node"], &r[0]["nodeId"]),
        (&json!("Answer"), &json!("llmAgentflow_0"))
    );
    assert_eq!(post("/node-config", json!({"name": "x"})).await.status, 404);

    // A message written by a program.
    let m = json!({"role": "apiMessage", "content": "Hello", "chatId": "c1", "usedTools": [{"tool": "t"}]});
    let r = post(&format!("/chatmessage/{id}"), m.clone()).await;
    assert_eq!(r.status, 200, "{}", r.text);
    let mut m = m;
    m["chatflowid"] = json!(id);
    m["content"] = json!("Again");
    assert_eq!(post("/chatmessage", m.clone()).await.status, 200);
    m["role"] = json!("system");
    assert_eq!(post("/chatmessage", m).await.status, 400);
    let l = a.get(&format!("/chatmessage/{id}?chatId=c1")).await;
    assert_eq!(l.as_array().unwrap().len(), 2);
    assert_eq!(l[0]["usedTools"][0]["tool"], "t");

    // Generic icons, for everybody.
    for p in [
        "/node-icon/agentAgentflow",
        "/components-credentials-icon/openAIApi",
    ] {
        let r = Request::get(format!("/api/v1{p}")).header(header::HOST, "127.0.0.1:3011");
        let r = call(&a.router, r.body(Body::empty()).unwrap()).await;
        assert_eq!(r.headers[header::CONTENT_TYPE], "image/svg+xml", "{p}");
        assert!(r.text.starts_with("<svg") && r.text.ends_with("</svg>"));
    }
    let r = a.req(Method::GET, "/node-icon/nothing", Value::Null).await;
    assert_eq!(r.status, 404);
    // A last separator changes nothing.
    assert!(a.get("/chatflows/").await.is_array());
}

/// Site of three pages, with its map.
async fn site() -> String {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    let base = url.clone();
    let app = Router::new().fallback(move |req: Request<Body>| {
        let base = base.clone();
        async move {
            match req.uri().path() {
                "/sitemap.xml" => format!("<?xml version=\"1.0\"?><urlset><url><loc>{base}/m1</loc></url><url><loc>{base}/m2</loc></url><url><loc>http://elsewhere.example/x</loc></url></urlset>"),
                "/" => "<html><body><a href=\"/a\">a</a> <a href=\"/b\">b</a> <a href=\"http://elsewhere.example/\">c</a></body></html>".into(),
                _ => "<html><body>page</body></html>".to_string(),
            }
        }
    });
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    url
}

#[tokio::test]
async fn links_settings_and_description_of_a_store() {
    let a = App::new().await;
    let url = site().await;
    let links = async |method: &str, limit: &str| {
        let q = format!("/fetch-links?url={url}/&relativeLinksMethod={method}&limit={limit}");
        a.req(Method::GET, &q, Value::Null).await
    };
    let r = links("webCrawl", "0").await.json();
    assert_eq!(
        r,
        json!({"status": "OK", "links": [format!("{url}/"), format!("{url}/a"), format!("{url}/b")]})
    );
    let r = links("webCrawl", "2").await.json();
    assert_eq!(r["links"].as_array().unwrap().len(), 2);
    let r = links("scrapeXMLSitemap", "10").await.json();
    assert_eq!(
        r["links"],
        json!([format!("{url}/m1"), format!("{url}/m2")])
    );
    assert_eq!(links("webCrawl", "").await.status, 412);
    assert_eq!(links("other", "1").await.status, 400);

    let store = json!({"name": "Docs", "pipelineVersion": 1});
    let store = a.ok(Method::POST, "/document-store/store", store).await;
    let sid = store["id"].as_str().unwrap();
    let describe = format!("/document-store/generate-tool-desc/{sid}");
    let model = json!({"selectedChatModel": {"name": "vibeflowMockChat", "inputs": {"mockReply": " About whales. "}}});
    let r = a.req(Method::POST, &describe, model.clone()).await;
    assert_eq!(r.status, 404, "no chunk: {}", r.text);
    let loader = json!({"storeId": sid, "loaderId": "plainText", "loaderConfig": {"text": "Whales eat krill."}, "splitterId": "characterTextSplitter", "splitterConfig": {"chunkSize": 50, "chunkOverlap": 0}});
    let loader = a
        .ok(Method::POST, "/document-store/loader/save", loader)
        .await;
    let lid = loader["id"].as_str().unwrap();
    let process = format!("/document-store/loader/process/{lid}");
    a.ok(Method::POST, &process, json!({"storeId": sid})).await;
    let r = a.ok(Method::POST, &describe, model).await;
    assert_eq!(r, json!({"content": "About whales."}));
    assert_eq!(a.req(Method::POST, &describe, json!({})).await.status, 400);

    let conf = json!({"storeId": sid, "embeddingName": "vibeflowMockEmbeddings", "embeddingConfig": {}, "vectorStoreName": "vibeflowVectorStore", "vectorStoreConfig": {"topK": 2}});
    a.ok(Method::POST, "/document-store/vectorstore/insert", conf)
        .await;
    let r = a
        .get(&format!("/document-store/store-configs/{sid}/{lid}"))
        .await;
    let l = r.as_array().unwrap();
    for (node, name) in [
        ("plainText_0", "text"),
        ("characterTextSplitter_0", "chunkSize"),
        ("vibeflowVectorStore_0", "topK"),
    ] {
        assert!(
            l.iter().any(|p| p["nodeId"] == node && p["name"] == name),
            "{node} {name}: {r}"
        );
    }

    // The history of the store is cleaned by identifier.
    let path = format!("/upsert-history/{sid}");
    let h = a.get(&path).await;
    let ids: Vec<&Value> = h.as_array().unwrap().iter().map(|h| &h["id"]).collect();
    assert_eq!(ids.len(), 1);
    let r = a
        .ok(Method::PATCH, "/upsert-history", json!({"ids": ids}))
        .await;
    assert_eq!(r["affected"], 1);
    assert_eq!(a.get(&path).await, json!([]));
    assert_eq!(
        a.req(Method::PATCH, "/upsert-history", json!({"ids": []}))
            .await
            .status,
        400
    );
}

#[tokio::test]
async fn accounts_members_and_log() {
    let a = App::new().await;
    let me = a.get("/user/me").await;
    let (id, org, ws) = (
        &me["id"],
        &me["activeOrganizationId"],
        &me["activeWorkspaceId"],
    );
    assert_eq!(
        a.get(&format!("/user?id={}", id.as_str().unwrap())).await["email"],
        "ada@example.com"
    );

    // CA-21-4: nobody changes the profile of somebody else.
    let new = json!({"name": "Bea", "email": "Bea@Example.com", "credential": PASSWORD});
    let r = a.req(Method::POST, "/user", new.clone()).await;
    assert!(
        r.status == 201 && !r.text.contains("credential"),
        "{}",
        r.text
    );
    let bea = r.json()["id"].clone();
    assert_eq!(a.req(Method::POST, "/user", new).await.status, 400);
    let put = async |b: Value| a.req(Method::PUT, "/user", b).await;
    assert_eq!(put(json!({"id": bea, "name": "X"})).await.status, 403);
    assert_eq!(
        put(json!({"id": id, "name": "Ada L"})).await.json()["name"],
        "Ada L"
    );
    let change = |confirm: &str| json!({"id": id, "oldPassword": PASSWORD, "newPassword": "Other-passw0rd!", "confirmPassword": confirm});
    assert_eq!(put(change("no")).await.status, 400);
    assert_eq!(put(change("Other-passw0rd!")).await.status, 200);
    assert_eq!(login(&a, "ada@example.com", PASSWORD).await.status, 401);

    // The new account belongs to nothing: it enters the organization, then the workspace.
    let role = json!({"name": "viewer", "description": "", "permissions": ["agentflows:view"]});
    let role = a.ok(Method::POST, "/role", role).await["id"].clone();
    let join = json!({"workspaceId": ws, "userId": bea, "roleId": role});
    let r = a.req(Method::POST, "/workspaceuser", join.clone()).await;
    assert_eq!(r.status, 404, "{}", r.text);
    let enter = json!({"organizationId": org, "userId": bea});
    let r = a
        .req(Method::POST, "/organizationuser", enter.clone())
        .await;
    assert_eq!(r.status, 201, "{}", r.text);
    assert_eq!(
        a.req(Method::POST, "/organizationuser", enter).await.status,
        400
    );
    // The default workspace is that of the owner; another one receives the member.
    let r = a.req(Method::POST, "/workspaceuser", join.clone()).await;
    assert_eq!(r.status, 201, "{}", r.text);
    assert_eq!(
        a.req(Method::POST, "/workspaceuser", join).await.status,
        400
    );
    let mut b = App {
        router: a.router.clone(),
        state: a.state.clone(),
        cookies: String::new(),
        dir: tempfile::tempdir().unwrap(),
    };
    let r = login(&b, "bea@example.com", PASSWORD).await;
    assert_eq!(r.status, 200, "{}", r.text);
    b.cookies = cookies(&r);
    assert!(b.get("/chatflows").await.is_array());
    // Somebody who does not manage the users only sees the own account.
    assert_eq!(b.get("/user").await["id"], bea);
    let other = format!("/user?id={}", id.as_str().unwrap());
    assert_eq!(b.req(Method::GET, &other, Value::Null).await.status, 403);
    for (m, p) in [(Method::POST, "/user"), (Method::PUT, "/organization")] {
        assert_eq!(b.req(m, p, json!({"name": "X"})).await.status, 403, "{p}");
    }

    let r = a
        .ok(
            Method::PUT,
            "/organization",
            json!({"id": org, "name": "Whales"}),
        )
        .await;
    assert_eq!(r["name"], "Whales");
    assert_eq!(a.get("/organization").await["name"], "Whales");
    let flow = a.flow(chat_flow("ok", 0, chat_start())).await;
    let ask = json!({"question": "Hi"});
    a.ok(Method::POST, &format!("/internal-prediction/{flow}"), ask)
        .await;
    let u = a.get("/organization/get-current-usage").await;
    assert_eq!(u["predictions"], json!({"usage": 1, "limit": -1}));
    assert!(u["storage"]["usage"].is_number());

    // Every role can receive the permissions of the evaluations.
    for p in ["/auth/permissions/ROLE", "/auth/ROLE"] {
        let p = a.get(p).await;
        assert!(p["evaluations"].is_array() && p["workspace"].is_array());
    }
    assert!(a.get("/auth/permissions/API_KEY").await["workspace"].is_null());

    let log = async |b: Value| a.ok(Method::POST, "/audit/login-activity", b).await;
    let l = log(json!({"pageNo": 1})).await;
    let n = l["count"].as_u64().unwrap();
    assert!(
        n >= 2 && l["pageSize"] == 10 && l["currentPage"] == 1,
        "{l}"
    );
    assert_eq!(l["data"].as_array().unwrap().len() as u64, n);
    let code = l["data"][0]["activityCode"].clone();
    let l = log(json!({"activityCodes": [code]})).await;
    assert!(
        l["data"]
            .as_array()
            .unwrap()
            .iter()
            .all(|r| r["activityCode"] == code)
    );
    let old = json!({"startDate": "2001-01-01", "endDate": "2001-02-01"});
    assert_eq!(log(old).await["count"], 0);
}
