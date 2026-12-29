//! Account e-mails (sent to a small local SMTP server) and rights of a member.

use super::*;
use std::sync::Mutex;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use vibeflow_db::{Query, schema};

pub(super) type Box_ = Arc<Mutex<Vec<String>>>;

/// SMTP server that keeps the messages it receives.
pub(super) async fn smtp() -> (String, Box_) {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port().to_string();
    let inbox = Box_::default();
    let out = inbox.clone();
    tokio::spawn(async move {
        while let Ok((s, _)) = l.accept().await {
            let inbox = inbox.clone();
            tokio::spawn(async move {
                let (r, mut w) = s.into_split();
                let mut lines = BufReader::new(r).lines();
                let _ = w.write_all(b"220 test\r\n").await;
                let mut message: Option<String> = None;
                while let Ok(Some(l)) = lines.next_line().await {
                    if let Some(m) = &mut message {
                        if l == "." {
                            inbox.lock().unwrap().push(message.take().unwrap());
                            let _ = w.write_all(b"250 ok\r\n").await;
                        } else {
                            m.push_str(&l);
                            m.push('\n');
                        }
                        continue;
                    }
                    let answer: &[u8] = match l.get(..4).unwrap_or("").to_uppercase().as_str() {
                        "EHLO" => b"250-test\r\n250 8BITMIME\r\n",
                        "DATA" => {
                            message = Some(String::new());
                            b"354 go\r\n"
                        }
                        "QUIT" => b"221 bye\r\n",
                        _ => b"250 ok\r\n",
                    };
                    let _ = w.write_all(answer).await;
                }
            });
        }
    });
    (port, out)
}

/// Waits for the `n`th message and returns it with its token.
pub(super) async fn mail(inbox: &Box_, n: usize) -> (String, String) {
    for _ in 0..200 {
        if let Some(m) = inbox.lock().unwrap().get(n - 1).cloned() {
            // Quoted-printable: soft line breaks and the `=` sign.
            let m = m.replace("=\n", "").replace("=3D", "=");
            let t = m.split("?token=").nth(1).unwrap_or("");
            let t = t.split_whitespace().next().unwrap_or("").to_string();
            return (m, t);
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("message {n} not received");
}

pub(super) async fn login(a: &App, email: &str, password: &str) -> Resp {
    a.req(
        Method::POST,
        "/auth/login",
        json!({"email": email, "password": password}),
    )
    .await
}

async fn set(a: &App, email: &str, field: &str, value: Value) {
    let q = Query::new().eq("email", email);
    let u = a
        .state
        .db
        .find_one(&schema::USER, &q)
        .await
        .unwrap()
        .unwrap();
    let changes = [(field.to_string(), value)].into_iter().collect();
    a.state
        .db
        .update(&schema::USER, u["id"].as_str().unwrap(), changes)
        .await
        .unwrap();
}

#[tokio::test]
async fn forgotten_password_verification_and_change_of_address() {
    let (port, inbox) = smtp().await;
    let a = App::owned(&[
        ("SMTP_HOST", "127.0.0.1"),
        ("SMTP_PORT", &port),
        ("SENDER_EMAIL", "vibeflow@example.com"),
        ("APP_URL", "http://127.0.0.1:3011"),
    ])
    .await;
    let email = "ada@example.com";

    // The answer is the same for an address without account, and nothing is sent.
    let forgot = async |e: &str| {
        a.req(
            Method::POST,
            "/account/forgot-password",
            json!({"user": {"email": e}}),
        )
        .await
    };
    let (none, some) = (forgot("nobody@example.com").await, forgot(email).await);
    assert_eq!((none.status, &none.text), (some.status, &some.text));
    assert_eq!(some.status, 200);
    let (text, token) = mail(&inbox, 1).await;
    assert!(
        text.contains("To: ada@example.com")
            && text.contains("http://127.0.0.1:3011/reset-password?token="),
        "{text}"
    );
    let row = a
        .state
        .db
        .find_one(&schema::USER, &Query::new().eq("email", email))
        .await
        .unwrap()
        .unwrap();
    assert!(!row["tempToken"].as_str().unwrap().contains(&token));

    let reset = async |token: &str, email: &str, password: &str| {
        a.req(
            Method::POST,
            "/account/reset-password",
            json!({"user": {"email": email, "tempToken": token, "password": password}}),
        )
        .await
    };
    let new = "Other-passw0rd!";
    for (t, e, p) in [
        ("x", email, new),
        (token.as_str(), "eve@example.com", new),
        (token.as_str(), email, "short"),
    ] {
        assert_eq!(reset(t, e, p).await.status, 400);
    }
    set(&a, email, "tokenExpiry", json!("2020-01-01T00:00:00.000Z")).await;
    let late = reset(&token, email, new).await;
    assert!(late.text.contains("Expired Temporary Token"));
    forgot(email).await;
    let (_, token) = mail(&inbox, 2).await;
    let r = reset(&token, email, new).await;
    assert_eq!(r.status, 200, "{}", r.text);
    // The open sessions are closed and the token is used once.
    let me = a.req(Method::GET, "/user/me", Value::Null).await;
    assert_eq!(me.status, 401);
    assert_eq!(reset(&token, email, new).await.status, 400);
    assert_eq!(login(&a, email, PASSWORD).await.status, 401);
    let r = login(&a, email, new).await;
    assert_eq!(r.status, 200, "{}", r.text);

    set(&a, email, "status", json!("unverified")).await;
    let r2 = login(&a, email, new).await;
    assert!(
        r2.status == 401 && r2.text.contains("User Email Unverified"),
        "{}",
        r2.text
    );
    a.ok(
        Method::POST,
        "/account/resend-verification",
        json!({"email": email}),
    )
    .await;
    let (text, token) = mail(&inbox, 3).await;
    assert!(text.contains("/verify?token="));
    a.ok(
        Method::POST,
        "/account/verify",
        json!({"user": {"tempToken": token}}),
    )
    .await;

    let signed = App {
        router: a.router.clone(),
        state: a.state.clone(),
        cookies: cookies(&login(&a, email, new).await),
        dir: tempfile::tempdir().unwrap(),
    };
    let r = signed
        .ok(Method::PUT, "/user/me", json!({"email": "Ada@New.example"}))
        .await;
    assert_eq!(
        (&r["emailChangePending"], &r["pendingEmail"], &r["email"]),
        (&json!(true), &json!("ada@new.example"), &json!(email))
    );
    let (text, token) = mail(&inbox, 4).await;
    assert!(
        text.contains("To: ada@example.com") && text.contains("/confirm-email-change?token="),
        "{text}"
    );
    // This token opens nothing else.
    assert_eq!(reset(&token, email, new).await.status, 400);
    a.ok(
        Method::POST,
        "/account/confirm-email-change",
        json!({"user": {"tempToken": token}}),
    )
    .await;
    assert_eq!(login(&a, email, new).await.status, 401);
    assert_eq!(login(&a, "ada@new.example", new).await.status, 200);

    // Ten requests for one address, then a pause.
    for _ in 0..9 {
        forgot("spam@example.com").await;
    }
    assert_eq!(forgot("spam@example.com").await.status, 200);
    assert_eq!(forgot("spam@example.com").await.status, 429);
}

#[tokio::test]
async fn without_smtp_the_address_changes_at_once() {
    let a = App::new().await;
    let r = a
        .req(
            Method::POST,
            "/account/forgot-password",
            json!({"email": "ada@example.com"}),
        )
        .await;
    assert!(r.status == 400 && r.text.contains("SMTP"), "{}", r.text);
    let r = a
        .ok(Method::PUT, "/user/me", json!({"email": "new@example.com"}))
        .await;
    assert_eq!(r["email"], "new@example.com");
    assert!(r.get("emailChangePending").is_none());
    let r = a.req(Method::PUT, "/user/me", json!({"email": "no"})).await;
    assert_eq!(r.status, 400);
}

/// Adds an active member to the organization of the owner.
pub async fn member(a: &App, email: &str, permissions: Value) -> App {
    let db = &a.state.db;
    let m = |v: Value| v.as_object().unwrap().clone();
    let me = a.get("/user/me").await;
    let (org, ws) = (&me["activeOrganizationId"], &me["activeWorkspaceId"]);
    let hash = db
        .find_one(&schema::USER, &Query::new().eq("email", "ada@example.com"))
        .await
        .unwrap()
        .unwrap()["credential"]
        .clone();
    let by = &me["id"];
    let u = db
        .insert(&schema::USER, m(json!({"name": "Bob", "email": email, "credential": hash, "status": "active", "createdBy": by, "updatedBy": by})))
        .await
        .unwrap();
    let role = db
        .insert(&schema::ROLE, m(json!({"organizationId": org, "name": "editor", "permissions": permissions, "createdBy": by, "updatedBy": by})))
        .await
        .unwrap();
    for (t, k, v) in [
        (&schema::ORGANIZATION_USER, "organizationId", org),
        (&schema::WORKSPACE_USER, "workspaceId", ws),
    ] {
        db.insert(t, m(json!({k: v, "userId": u["id"], "roleId": role["id"], "status": "active", "createdBy": by, "updatedBy": by})))
            .await
            .unwrap();
    }
    let mut b = App {
        router: a.router.clone(),
        state: a.state.clone(),
        cookies: String::new(),
        dir: tempfile::tempdir().unwrap(),
    };
    let r = login(&b, email, PASSWORD).await;
    assert_eq!(r.status, 200, "{}", r.text);
    b.cookies = cookies(&r);
    b
}

#[tokio::test]
async fn a_member_only_does_what_the_role_allows() {
    let a = App::new().await;
    let id = a.flow(chat_flow("ok", 0, chat_start())).await;
    let b = member(
        &a,
        "bob@example.com",
        json!(["agentflows:view", "agentflows:update"]),
    )
    .await;
    let path = format!("/chatflows/{id}");
    assert_eq!(b.get(&path).await["id"], id.as_str());
    b.ok(Method::PUT, &path, json!({"name": "Renamed"})).await;
    let r = b.req(Method::DELETE, &path, Value::Null).await;
    assert_eq!(r.status, 403, "{}", r.text);
    assert_eq!(
        b.req(Method::GET, "/credentials", Value::Null).await.status,
        403
    );
    assert_eq!(
        b.req(Method::GET, "/loginmethod", Value::Null).await.status,
        403
    );
    assert_eq!(a.get(&path).await["name"], "Renamed");
    a.ok(Method::DELETE, &path, Value::Null).await;
}

#[tokio::test]
async fn an_api_key_never_reaches_the_administration() {
    let a = App::new().await;
    let keys = a
        .ok(
            Method::POST,
            "/apikey",
            json!({"keyName": "k", "permissions": ["agentflows:view"]}),
        )
        .await;
    let key = keys
        .as_array()
        .and_then(|l| l.iter().find(|k| k["keyName"] == "k"))
        .unwrap_or(&keys)["apiKey"]
        .as_str()
        .unwrap()
        .to_string();
    let with_key = async |path: &str| {
        let r = Request::builder()
            .uri(format!("/api/v1{path}"))
            .header(header::HOST, "127.0.0.1:3011")
            .header(header::AUTHORIZATION, format!("Bearer {key}"))
            .body(Body::empty())
            .unwrap();
        call(&a.router, r).await.status
    };
    assert_eq!(with_key("/chatflows").await, 200);
    for p in [
        "/workspace",
        "/workspace/x",
        "/workspaceuser?workspaceId=x",
        "/organizationuser",
        "/role",
        "/user/me",
        "/organization",
        "/loginmethod",
        "/files",
    ] {
        assert_eq!(with_key(p).await, 401, "{p}");
    }
}

#[tokio::test]
async fn areas_outside_this_edition_are_closed() {
    let mut a = App::new().await;
    assert_eq!(a.req(Method::GET, "/files", Value::Null).await.status, 403);
    // The evaluations are offered (R4), behind a session like the rest.
    assert_eq!(
        a.req(Method::GET, "/evaluators", Value::Null).await.status,
        200
    );
    a.cookies.clear();
    for p in ["/datasets", "/evaluations/x", "/evaluators", "/files"] {
        assert_eq!(a.req(Method::GET, p, Value::Null).await.status, 401, "{p}");
    }
}

/// Hashes written by the libraries of the original, bcryptjs 2.4.3 and the scrypt of Node (made for
/// these values by a script): an existing database keeps its accounts and its keys (CA-AUTH-9).
#[tokio::test]
async fn accounts_and_keys_of_an_original_database() {
    let a = App::new().await;
    let db = &a.state.db;
    let bob = member(&a, "bob@example.com", json!(["agentflows:view"])).await;
    let bob = bob.get("/user/me").await["id"].clone();
    let set = async |hash: &str| {
        let c = json!({"credential": hash}).as_object().unwrap().clone();
        db.update(&schema::USER, bob.as_str().unwrap(), c)
            .await
            .unwrap();
    };
    for (password, hash) in [
        (
            "Test-passw0rd!",
            "$2a$05$JQvMJ42qXnoxFiFLvTrIJ.eNXJhuDMsd9kuDuHX7K5rGjIXlcL4ve",
        ),
        (
            "Mot de passe é€😀 1!",
            "$2a$10$yT13H.1G2P5fLzyQBv0x.umrnY6kYr3F.awQOwTy5d7tOf2mAaHHa",
        ),
    ] {
        set(hash).await;
        let r = login(&a, "bob@example.com", password).await;
        assert_eq!(r.status, 200, "{}", r.text);
        // The account still opens afterwards: the hash was kept, or made again correctly.
        let r = login(&a, "bob@example.com", password).await;
        assert_eq!(r.status, 200, "{}", r.text);
        set(hash).await;
        let r = login(&a, "bob@example.com", "Wrong-passw0rd!").await;
        assert_eq!(r.status, 401);
    }

    let id = a.flow(chat_flow("ok", 0, chat_start())).await;
    let ws = a.get("/user/me").await["activeWorkspaceId"].clone();
    let (key, hash) = (
        "Ufua24RSY-igLRSRZ583o77MXgYTr0dF31xDzX_MMoQ",
        "2bb166dc0946d714e238811317f4e4c9fb86fdde57850e6a89bf7ce43adb4eb56301d5e1b4f2d0cf33670ddc4f5f85683e2c4cb4ddc48bd705ec95a594b05659.deb74f3173253fa4",
    );
    let row = json!({"id": "11111111-2222-4333-8444-555555555555", "apiKey": key, "apiSecret": hash, "keyName": "Original", "permissions": "[\"chatflows:view\",\"agentflows:view\"]", "workspaceId": ws});
    db.insert(&schema::APIKEY, row.as_object().unwrap().clone())
        .await
        .unwrap();
    let list = async |k: &str| {
        let r = Request::get("/api/v1/chatflows")
            .header(header::HOST, "127.0.0.1:3011")
            .header(header::AUTHORIZATION, format!("Bearer {k}"));
        call(&a.router, r.body(Body::empty()).unwrap()).await
    };
    let r = list(key).await;
    assert_eq!(r.status, 200, "{}", r.text);
    assert!(r.text.contains(&id));
    assert_eq!(list("Ufua24RSY").await.status, 401);
}
