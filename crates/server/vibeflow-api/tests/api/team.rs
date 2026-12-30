//! Roles, invitations, users and workspaces: above all what must be refused.

use super::accounts::{login, mail, smtp};
use super::*;
use vibeflow_db::{Query, schema};

fn text(v: &Value) -> &str {
    v.as_str().unwrap_or_else(|| panic!("not a text: {v}"))
}

/// Another browser on the same server.
fn guest(a: &App, cookies: String) -> App {
    App {
        router: a.router.clone(),
        state: a.state.clone(),
        cookies,
        dir: tempfile::tempdir().unwrap(),
    }
}

async fn refused(a: &App, m: Method, path: &str, body: Value, status: u16, why: &str) {
    let r = a.req(m.clone(), path, body).await;
    assert!(
        r.status == status && r.text.contains(why),
        "{m} {path}: {} {} (expected {status} {why})",
        r.status,
        r.text
    );
}

async fn role(a: &App, name: &str, permissions: &[&str]) -> String {
    let b = json!({"name": name, "description": "d", "permissions": permissions});
    text(&a.ok(Method::POST, "/role", b).await["id"]).to_string()
}

async fn workspace(a: &App, name: &str) -> String {
    text(
        &a.ok(Method::POST, "/workspace", json!({"name": name}))
            .await["id"],
    )
    .to_string()
}

fn invitation(email: &str, ws: &str, role: &str) -> Value {
    json!({"user": {"email": email}, "workspace": {"id": ws}, "role": {"id": role}})
}

fn token_of(link: &Value) -> String {
    text(link).split("?token=").nth(1).unwrap().to_string()
}

fn opening(email: &str, token: &str) -> Value {
    json!({"user": {"name": "Bob", "email": email, "credential": PASSWORD, "tempToken": token}})
}

/// Invites somebody and opens the account.
async fn join(a: &App, email: &str, ws: &str, role: &str) -> App {
    let r = a
        .ok(Method::POST, "/account/invite", invitation(email, ws, role))
        .await;
    let b = guest(a, String::new());
    let r = b
        .req(
            Method::POST,
            "/account/register",
            opening(email, &token_of(&r["inviteLink"])),
        )
        .await;
    assert_eq!(r.status, 201, "{}", r.text);
    guest(a, cookies(&r))
}

async fn me(a: &App) -> Value {
    a.get("/user/me").await
}

async fn switch(a: &mut App, ws: &str) {
    let r = a
        .req(
            Method::POST,
            &format!("/workspace/switch?id={ws}"),
            Value::Null,
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text);
    let sid = a
        .cookies
        .split("; ")
        .find(|c| c.starts_with("connect.sid="))
        .unwrap()
        .to_string();
    a.cookies = format!("{}; {sid}", cookies(&r));
    assert_eq!(me(a).await["activeWorkspaceId"], ws);
}

#[tokio::test]
async fn an_invitation_opens_one_account_with_its_role() {
    let a = App::new().await;
    let ws = text(&me(&a).await["activeWorkspaceId"]).to_string();
    let viewer = role(&a, "viewer", &["agentflows:view"]).await;
    let email = "bob@example.com";
    let invite = async |w: &str, r: &str| {
        a.req(
            Method::POST,
            "/account/invite",
            invitation("Bob@Example.com", w, r),
        )
        .await
    };
    assert_eq!(invite("nowhere", &viewer).await.status, 404);
    assert_eq!(invite(&ws, "nobody").await.status, 404);
    let bad = invitation("not an address", &ws, &viewer);
    refused(
        &a,
        Method::POST,
        "/account/invite",
        bad,
        400,
        "Invalid email",
    )
    .await;

    let first = invite(&ws, &viewer).await.json();
    assert_eq!(first["emailSent"], false);
    assert!(text(&first["inviteLink"]).contains("/register?token="));
    // A second invitation replaces the link of the first one.
    let again = invite(&ws, &viewer).await.json();
    let (old, token) = (
        token_of(&first["inviteLink"]),
        token_of(&again["inviteLink"]),
    );
    let list = a.get("/organizationuser").await;
    let bob =
        list.as_array().unwrap().iter().find(|u| {
            u["user"]["email"] == email && u["status"] == "invited" && u["lastLogin"] == ""
        });
    let bob = bob.unwrap_or_else(|| panic!("{list}"));
    assert_eq!(bob["assignedRoles"][0]["role"], "viewer");

    let b = guest(&a, String::new());
    let register = "/account/register";
    for (body, why) in [
        (opening(email, &old), "Invalid Temporary Token"),
        (opening("eve@example.com", &token), "another email address"),
        (
            json!({"user": {"name": "Bob", "email": email, "credential": "weak", "tempToken": token}}),
            "Password",
        ),
    ] {
        refused(&b, Method::POST, register, body, 400, why).await;
    }
    // The invitation is not a way to choose the password of an account.
    let reset = json!({"user": {"email": email, "password": PASSWORD, "tempToken": token}});
    refused(
        &b,
        Method::POST,
        "/account/reset-password",
        reset,
        400,
        "Invalid",
    )
    .await;
    assert_eq!(login(&b, email, PASSWORD).await.status, 401);

    let r = b.req(Method::POST, register, opening(email, &token)).await;
    assert_eq!(r.status, 201, "{}", r.text);
    let b = guest(&a, cookies(&r));
    let m = me(&b).await;
    assert_eq!(m["permissions"], json!(["agentflows:view"]));
    assert_eq!(m["isOrganizationAdmin"], false);
    assert_eq!(b.get("/chatflows").await.as_array().unwrap().len(), 1);
    refused(
        &b,
        Method::POST,
        "/chatflows",
        json!({"name": "x"}),
        403,
        "Forbidden",
    )
    .await;
    // The link is used once.
    let again = opening(email, &token);
    refused(&b, Method::POST, register, again, 400, "Invalid").await;
    assert_eq!(login(&b, email, PASSWORD).await.status, 200);
    let r = invite(&ws, &viewer).await;
    assert!(
        r.status == 400 && r.text.contains("already a member"),
        "{}",
        r.text
    );

    // An existing account is only added to another workspace: no link is made.
    let two = workspace(&a, "Second").await;
    let r = invite(&two, &viewer).await.json();
    assert!(
        r["inviteLink"].is_null() && r["user"]["status"] == "active",
        "{r}"
    );
    assert_eq!(
        me(&b).await["assignedWorkspaces"].as_array().unwrap().len(),
        2
    );
}

#[tokio::test]
async fn an_invitation_sent_by_mail_is_not_shown_and_expires() {
    let (port, inbox) = smtp().await;
    let a = App::owned(&[
        ("SMTP_HOST", "127.0.0.1"),
        ("SMTP_PORT", &port),
        ("SENDER_EMAIL", "vibeflow@example.com"),
        ("APP_URL", "http://127.0.0.1:3011"),
    ])
    .await;
    let ws = text(&me(&a).await["activeWorkspaceId"]).to_string();
    let viewer = role(&a, "viewer", &["agentflows:view"]).await;
    let email = "bob@example.com";
    let body = invitation(email, &ws, &viewer);
    let r = a.ok(Method::POST, "/account/invite", body).await;
    assert!(r["emailSent"] == true && r["inviteLink"].is_null(), "{r}");
    let (message, token) = mail(&inbox, 1).await;
    assert!(
        message.contains("To: bob@example.com")
            && message.contains("http://127.0.0.1:3011/register?token="),
        "{message}"
    );
    let q = Query::new().eq("email", email);
    let u = a
        .state
        .db
        .find_one(&schema::USER, &q)
        .await
        .unwrap()
        .unwrap();
    assert!(!text(&u["tempToken"]).contains(&token));
    let past = [("tokenExpiry".to_string(), json!("2020-01-01T00:00:00.000Z"))];
    a.state
        .db
        .update(&schema::USER, text(&u["id"]), past.into_iter().collect())
        .await
        .unwrap();
    refused(
        &guest(&a, String::new()),
        Method::POST,
        "/account/register",
        opening(email, &token),
        400,
        "Expired",
    )
    .await;
    // Removing an invitation that was never accepted leaves nothing behind.
    let path = format!("/organizationuser?userId={}", text(&u["id"]));
    a.ok(Method::DELETE, &path, Value::Null).await;
    for (t, key) in [
        (&schema::USER, "id"),
        (&schema::ORGANIZATION_USER, "userId"),
        (&schema::WORKSPACE_USER, "userId"),
    ] {
        let q = Query::new().eq(key, text(&u["id"]));
        assert_eq!(a.state.db.count(t, &q).await.unwrap(), 0, "{}", t.name);
    }
}

#[tokio::test]
async fn roles_follow_their_rules() {
    let a = App::new().await;
    let ws = text(&me(&a).await["activeWorkspaceId"]).to_string();
    let id = role(&a, "editor", &["agentflows:view", "agentflows:create"]).await;
    let make = |name: &str, p: Value| json!({"name": name, "permissions": p});
    for (body, why) in [
        (make("", json!(["agentflows:view"])), "Invalid Role Name"),
        (make("two words", json!(["agentflows:view"])), "spaces"),
        (make("Editor", json!(["agentflows:view"])), "already exists"),
        (make("OWNER", json!(["agentflows:view"])), "already exists"),
        (make("x", json!([])), "Invalid Role Permissions"),
        (make("x", json!(["root:all"])), "Invalid Role Permissions"),
    ] {
        refused(&a, Method::POST, "/role", body, 400, why).await;
    }
    let b = join(&a, "bob@example.com", &ws, &id).await;
    let l = a.get("/role").await;
    assert!(
        l.as_array().unwrap().len() == 1
            && l[0]["userCount"] == 1
            && l[0]["assignedUsers"][0]["workspace"] == "Default Workspace",
        "{l}"
    );
    let l = a.get("/role?assignable=true").await;
    let names: Vec<&str> = l
        .as_array()
        .unwrap()
        .iter()
        .map(|r| text(&r["name"]))
        .collect();
    assert_eq!(names, ["editor", "member"]);

    // The change applies to the session that is already open; the name never changes.
    let body = json!({"id": id, "name": "other", "permissions": ["agentflows:view"]});
    assert_eq!(a.ok(Method::PUT, "/role", body).await["name"], "editor");
    assert_eq!(me(&b).await["permissions"], json!(["agentflows:view"]));
    let path = format!("/role?id={id}");
    refused(&a, Method::DELETE, &path, Value::Null, 409, "Remove users").await;

    // The general roles are neither shown nor changed, and give no administration.
    let general = a.state.db.find(&schema::ROLE, &Query::new()).await.unwrap();
    for r in general.iter().filter(|r| r["name"] != "editor") {
        let path = format!("/role?id={}", text(&r["id"]));
        refused(&a, Method::DELETE, &path, Value::Null, 404, "Not Found").await;
    }
    let member = general.iter().find(|r| r["name"] == "member").unwrap();
    let all = vibeflow_core::permissions::all_keys();
    let c = [("permissions".to_string(), json!(all))];
    a.state
        .db
        .update(&schema::ROLE, text(&member["id"]), c.into_iter().collect())
        .await
        .unwrap();
    let user = me(&b).await["id"].clone();
    let change = json!({"workspaceId": ws, "userId": user, "roleId": member["id"]});
    a.ok(Method::PUT, "/workspaceuser", change).await;
    let p = me(&b).await["permissions"].to_string();
    assert!(p.contains("agentflows:delete"), "{p}");
    for x in [
        "users:",
        "roles:",
        "sso:",
        "logs:",
        "loginActivity:",
        "workspace:view",
    ] {
        assert!(!p.contains(x), "{x}: {p}");
    }
    a.ok(Method::DELETE, &path, Value::Null).await;
}

#[tokio::test]
async fn nobody_gives_more_than_they_have() {
    let a = App::new().await;
    let owner = text(&me(&a).await["id"]).to_string();
    let ws = text(&me(&a).await["activeWorkspaceId"]).to_string();
    let other = workspace(&a, "Other").await;
    let managing = [
        "users:manage",
        "roles:manage",
        "workspace:view",
        "workspace:create",
        "workspace:add-user",
        "workspace:unlink-user",
        "workspace:update",
        "workspace:delete",
        "agentflows:view",
    ];
    let manager = role(&a, "manager", &managing).await;
    let strong = role(&a, "strong", &["credentials:view", "agentflows:view"]).await;
    let weak = role(&a, "weak", &["agentflows:view"]).await;
    let b = join(&a, "bob@example.com", &ws, &manager).await;
    let c = join(&a, "carl@example.com", &ws, &strong).await;
    let d = join(&a, "dora@example.com", &ws, &weak).await;
    let id = async |x: &App| text(&me(x).await["id"]).to_string();
    let (bob, carl, dora) = (id(&b).await, id(&c).await, id(&d).await);

    // Roles.
    let more = json!({"name": "more", "permissions": ["credentials:delete"]});
    refused(&b, Method::POST, "/role", more, 403, "do not have").await;
    let more = json!({"id": weak, "permissions": ["agentflows:view", "logs:view"]});
    refused(&b, Method::PUT, "/role", more, 403, "do not have").await;
    let less = json!({"id": strong, "permissions": ["agentflows:view"]});
    refused(&b, Method::PUT, "/role", less, 403, "do not have").await;
    b.ok(
        Method::POST,
        "/role",
        json!({"name": "same", "permissions": ["agentflows:view"]}),
    )
    .await;

    // Invitations: a role that is too strong, the role of the owner, another workspace.
    let owner_role = a
        .state
        .db
        .find_one(&schema::ROLE, &Query::new().eq("name", "owner"))
        .await
        .unwrap()
        .unwrap();
    let owner_role = text(&owner_role["id"]).to_string();
    for (w, r, status) in [
        (&ws, &strong, 403),
        (&ws, &owner_role, 400),
        (&other, &weak, 404),
    ] {
        let body = invitation("eve@example.com", w, r);
        refused(&b, Method::POST, "/account/invite", body, status, "").await;
    }
    let body = invitation("eve@example.com", &ws, &owner_role);
    refused(&a, Method::POST, "/account/invite", body, 400, "Role").await;

    // An invitation that somebody stronger made is not taken over.
    let body = invitation("strong@example.com", &ws, &strong);
    a.ok(Method::POST, "/account/invite", body).await;
    let body = invitation("strong@example.com", &ws, &weak);
    refused(&b, Method::POST, "/account/invite", body, 403, "do not").await;

    // Members of the workspace.
    let put = |u: &str, r: &str| json!({"workspaceId": ws, "userId": u, "roleId": r});
    for (u, r, status) in [
        (&owner, &weak, 400),
        (&bob, &strong, 400),
        (&carl, &weak, 403),
        (&dora, &strong, 403),
    ] {
        refused(&b, Method::PUT, "/workspaceuser", put(u, r), status, "").await;
    }
    b.ok(Method::PUT, "/workspaceuser", put(&dora, &manager))
        .await;
    b.ok(Method::PUT, "/workspaceuser", put(&dora, &weak)).await;
    for (u, status) in [(&owner, 400), (&bob, 400), (&carl, 403)] {
        for path in [
            format!("/workspaceuser?workspaceId={ws}&userId={u}"),
            format!("/organizationuser?userId={u}"),
        ] {
            refused(&b, Method::DELETE, &path, Value::Null, status, "").await;
        }
        let off = json!({"userId": u, "status": "disable"});
        refused(&b, Method::PUT, "/organizationuser", off, status, "").await;
    }
    // The owner cannot lock themselves out either.
    let off = json!({"userId": owner, "status": "disable"});
    refused(&a, Method::PUT, "/organizationuser", off, 400, "owner").await;

    // Workspaces: those of the others do not exist.
    let l = b.get("/workspace").await;
    assert!(
        l.as_array().unwrap().len() == 1 && l[0]["canDelete"] == false,
        "{l}"
    );
    let switch = format!("/workspace/switch?id={other}");
    refused(&b, Method::POST, &switch, Value::Null, 404, "").await;
    let rename = json!({"id": other, "name": "Mine"});
    refused(&b, Method::PUT, "/workspace", rename, 404, "").await;
    let path = format!("/workspace/{other}");
    refused(&b, Method::DELETE, &path, Value::Null, 404, "").await;
    let path = format!("/workspaceuser?workspaceId={other}");
    refused(&b, Method::GET, &path, Value::Null, 404, "").await;
    // Their own one gives them the rights that they already have, and no more.
    workspace(&b, "Of Bob").await;
    let m = me(&b).await;
    assert_eq!(m["assignedWorkspaces"].as_array().unwrap().len(), 2);
    assert_eq!(
        me(&a).await["assignedWorkspaces"].as_array().unwrap().len(),
        3
    );

    // Somebody without any of these permissions.
    let nothing = json!({"name": "x", "permissions": ["agentflows:view"]});
    for (m, p, body) in [
        (Method::GET, "/role", Value::Null),
        (Method::POST, "/role", nothing),
        (Method::GET, "/organizationuser", Value::Null),
        (Method::GET, "/workspace", Value::Null),
        (Method::POST, "/workspace", json!({"name": "W"})),
        (Method::GET, "/logs", Value::Null),
        (Method::GET, "/login-activity", Value::Null),
    ] {
        refused(&d, m, p, body, 403, "Forbidden").await;
    }
    let body = invitation("eve@example.com", &ws, &weak);
    refused(&d, Method::POST, "/account/invite", body, 403, "").await;
}

#[tokio::test]
async fn disabled_and_removed_people_lose_their_access() {
    let a = App::new().await;
    let ws = text(&me(&a).await["activeWorkspaceId"]).to_string();
    let weak = role(&a, "weak", &["agentflows:view"]).await;
    let email = "bob@example.com";
    let b = join(&a, email, &ws, &weak).await;
    let bob = text(&me(&b).await["id"]).to_string();
    let status = async |v: &str| {
        let body = json!({"userId": bob, "status": v});
        a.ok(Method::PUT, "/organizationuser", body).await["status"].clone()
    };
    let body = json!({"userId": bob, "status": "root"});
    refused(&a, Method::PUT, "/organizationuser", body, 400, "Status").await;

    assert_eq!(status("inactive").await, "disable");
    assert_eq!(
        b.req(Method::GET, "/chatflows", Value::Null).await.status,
        401
    );
    let r = login(&b, email, PASSWORD).await;
    assert!(
        r.status == 401 && r.text.contains("No assigned workspace"),
        "{}",
        r.text
    );
    let body = invitation(email, &ws, &weak);
    refused(&a, Method::POST, "/account/invite", body, 400, "inactive").await;
    status("active").await;
    let r = login(&b, email, PASSWORD).await;
    assert_eq!(r.status, 200, "{}", r.text);
    let b = guest(&a, cookies(&r));

    // Out of the workspace: the open session ends, and the refresh does not bring it back.
    let path = format!("/workspaceuser?workspaceId={ws}&userId={bob}");
    a.ok(Method::DELETE, &path, Value::Null).await;
    assert_eq!(
        b.req(Method::GET, "/chatflows", Value::Null).await.status,
        401
    );
    let r = b.req(Method::POST, "/auth/refreshToken", json!({})).await;
    assert_eq!(r.status, 401, "{}", r.text);

    let body = invitation(email, &ws, &weak);
    a.ok(Method::POST, "/account/invite", body).await;
    assert_eq!(b.get("/chatflows").await.as_array().unwrap().len(), 1);
    let path = format!("/organizationuser?userId={bob}");
    a.ok(Method::DELETE, &path, Value::Null).await;
    assert_eq!(
        b.req(Method::GET, "/chatflows", Value::Null).await.status,
        401
    );
    assert_eq!(login(&b, email, PASSWORD).await.status, 401);
    // The account itself is kept.
    assert!(a.state.db.get(&schema::USER, &bob).await.unwrap().is_some());
}

#[tokio::test]
async fn workspaces_do_not_see_each_other() {
    let mut a = App::new().await;
    let home = text(&me(&a).await["activeWorkspaceId"]).to_string();
    let flow = a.flow(chat_flow("ok", 0, chat_start())).await;
    let run = format!("/internal-prediction/{flow}");
    a.ok(Method::POST, &run, json!({"question": "secret question"}))
        .await;
    let execution = a.get("/executions").await["data"][0]["id"].clone();
    let new = async |path: &str, body: Value| {
        let r = a.ok(Method::POST, path, body).await;
        text(&r["id"]).to_string()
    };
    let credential = new(
        "/credentials",
        json!({"name": "K", "credentialName": "httpBearerToken", "plainDataObj": {"token": "t-1"}}),
    )
    .await;
    let variable = new(
        "/variables",
        json!({"name": "V", "value": "v", "type": "static"}),
    )
    .await;
    let tool = new(
        "/tools",
        json!({"name": "my_tool", "description": "d", "color": "#000", "schema": "[]", "func": "use vibeflow::*;\npub fn run(_: &Input) -> String { \"1\".into() }"}),
    )
    .await;
    let store = new("/document-store/store", json!({"name": "Docs"})).await;
    let session = new("/chatbot/sessions", json!({})).await;
    let note = json!({"path": "Private.md", "content": "secret note"});
    a.ok(Method::PUT, "/notes/file", note).await;
    let skill = a.get("/skills").await;
    let skill = skill.as_array().or(skill["skills"].as_array()).unwrap()[0]["id"].clone();
    a.ok(
        Method::POST,
        "/apikey",
        json!({"keyName": "home-key", "permissions": ["agentflows:view"]}),
    )
    .await;

    let two = workspace(&a, "Second").await;
    for (name, why) in [
        ("Default workspace", "reserved"),
        ("personal Workspace", "reserved"),
        ("SECOND", "already exists"),
        (" ", "Invalid Workspace Name"),
    ] {
        refused(
            &a,
            Method::POST,
            "/workspace",
            json!({"name": name}),
            400,
            why,
        )
        .await;
    }
    switch(&mut a, &two).await;
    // The new workspace has its own welcome agentflow and its own skills.
    let l = a.get("/chatflows").await;
    assert_eq!(l.as_array().unwrap().len(), 1, "{l}");
    assert_ne!(l[0]["id"], flow.as_str());
    for p in ["/credentials", "/variables", "/document-store/store"] {
        let l = a.req(Method::GET, p, Value::Null).await;
        for id in [&credential, &variable, &store] {
            assert!(!l.text.contains(id.as_str()), "{p}: {}", l.text);
        }
    }
    for (p, hidden) in [
        ("/tools", tool.as_str()),
        ("/executions", text(&execution)),
        ("/chatbot/sessions", &session),
        ("/notes/tree", "Private"),
        ("/skills", text(&skill)),
        ("/apikey", "home-key"),
    ] {
        let l = a.req(Method::GET, p, Value::Null).await;
        assert!(
            l.status == 200 && !l.text.contains(hidden),
            "{p}: {}",
            l.text
        );
    }
    let x = json!({"name": "stolen", "question": "x", "value": "x", "type": "static", "text": "x", "agentflowId": flow});
    let one = |base: &str, id: &str| format!("{base}/{id}");
    for p in [
        one("/chatflows", &flow),
        one("/credentials", &credential),
        one("/variables", &variable),
        one("/tools", &tool),
        one("/document-store/store", &store),
        one("/executions", text(&execution)),
        one("/chatbot/sessions", &session),
        one("/skills", text(&skill)),
    ] {
        for m in [Method::GET, Method::PUT, Method::PATCH, Method::DELETE] {
            let body = if m == Method::PUT || m == Method::PATCH {
                x.clone()
            } else {
                Value::Null
            };
            let r = a.req(m.clone(), &p, body).await;
            assert!(
                matches!(r.status.as_u16(), 400 | 404 | 405)
                    || r.text.contains("\"deletedCount\":0"),
                "{m} {p}: {} {}",
                r.status,
                r.text
            );
        }
    }
    for p in [
        one("/stats", &flow),
        one("/internal-chatmessage", &flow),
        one("/chatmessage", &flow),
        one("/leads", &flow),
        one("/feedback", &flow),
        one("/upsert-history", &store),
        format!("/chatbot/sessions/{session}/messages"),
        format!("/skills/{}/export", text(&skill)),
        "/notes/file?path=Private.md".into(),
    ] {
        let r = a.req(Method::GET, &p, Value::Null).await;
        assert!(!r.text.contains("secret"), "{p}: {}", r.text);
        assert!(
            r.status == 404 || r.text == "[]",
            "{p}: {} {}",
            r.status,
            r.text
        );
    }
    for p in [
        run,
        one("/oauth2-credential/authorize", &credential),
        one("/document-store/rag-test", &store),
        one("/document-store/refresh", &store),
        one("/document-store/upsert", &store),
        format!("/chatbot/sessions/{session}/messages"),
    ] {
        let r = a.req(Method::POST, &p, x.clone()).await;
        assert!(
            matches!(r.status.as_u16(), 400 | 404),
            "{p}: {} {}",
            r.status,
            r.text
        );
    }
    // Nothing changed at home, where the next sign-in also returns after the last switch.
    switch(&mut a, &home).await;
    assert_eq!(a.get(&one("/chatflows", &flow)).await["name"], "Flow");
    assert_eq!(a.get("/credentials").await[0]["name"], "K");
    assert_eq!(a.get("/executions").await["data"][0]["id"], execution);
    assert_eq!(a.get("/variables").await[0]["value"], "v");
    assert_eq!(a.get("/tools").await[0]["name"], "my_tool");
    switch(&mut a, &two).await;
    let r = login(&a, "ada@example.com", PASSWORD).await;
    assert_eq!(r.json()["activeWorkspaceId"], two.as_str());
}

#[tokio::test]
async fn a_deleted_workspace_leaves_nothing() {
    let mut a = App::new().await;
    let home = text(&me(&a).await["activeWorkspaceId"]).to_string();
    let two = workspace(&a, "Second").await;
    let weak = role(&a, "weak", &["agentflows:view"]).await;
    let b = join(&a, "bob@example.com", &two, &weak).await;
    let bob = text(&me(&b).await["id"]).to_string();
    let path = format!("/workspace/{two}");
    let gone = async |a: &App, why: &str| {
        refused(a, Method::DELETE, &path, Value::Null, 409, why).await;
    };
    gone(&a, "Remove the other users").await;
    refused(
        &a,
        Method::DELETE,
        &format!("/workspace/{home}"),
        Value::Null,
        409,
        "Default Workspace",
    )
    .await;
    let out = format!("/workspaceuser?workspaceId={two}&userId={bob}");
    a.ok(Method::DELETE, &out, Value::Null).await;

    switch(&mut a, &two).await;
    gone(&a, "Switch to another workspace").await;
    let flow = a.flow(chat_flow("ok", 0, chat_start())).await;
    a.ok(
        Method::POST,
        &format!("/internal-prediction/{flow}"),
        json!({"question": "q"}),
    )
    .await;
    let session = a.ok(Method::POST, "/chatbot/sessions", json!({})).await;
    let session = text(&session["id"]).to_string();
    a.ok(
        Method::POST,
        "/document-store/store",
        json!({"name": "Docs"}),
    )
    .await;
    a.ok(
        Method::PUT,
        "/notes/file",
        json!({"path": "N.md", "content": "x"}),
    )
    .await;
    let project = a.dir.path().join("project");
    a.ok(
        Method::POST,
        "/chatbot/project-spaces",
        json!({"name": "P", "localPath": project}),
    )
    .await;
    let dirs = [a.state.notes_dir(&two), a.state.skills_dir().join(&two)];
    assert!(dirs.iter().all(|d| d.is_dir()), "{dirs:?}");

    switch(&mut a, &home).await;
    a.ok(Method::DELETE, &path, Value::Null).await;
    for t in schema::ALL_TABLES {
        for (col, id) in [
            ("workspaceId", &two),
            ("workspace_id", &two),
            ("chatflowid", &flow),
            ("session_id", &session),
        ] {
            if t.kind(col).is_some() {
                let q = Query::new().eq(col, id.as_str());
                let n = a.state.db.count(t, &q).await.unwrap();
                assert_eq!(n, 0, "{} {col}", t.name);
            }
        }
    }
    assert!(dirs.iter().all(|d| !d.exists()), "{dirs:?}");
    // A folder of the user is never deleted.
    assert!(project.is_dir());
    assert_eq!(a.get("/workspace").await.as_array().unwrap().len(), 1);
    assert_eq!(a.get("/chatflows").await.as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn shared_items_are_used_but_not_changed() {
    let mut a = App::new().await;
    let home = text(&me(&a).await["activeWorkspaceId"]).to_string();
    let two = workspace(&a, "Second").await;
    let (host, _p) = super::connections::provider().await;
    let c = a.ok(Method::POST, "/credentials", json!({"name": "Shared key", "credentialName": "httpBearerToken", "plainDataObj": {"token": "t-shared"}})).await;
    let id = text(&c["id"]).to_string();
    let flow = a.flow(chat_flow("ok", 0, chat_start())).await;
    let template = a
        .ok(
            Method::POST,
            "/marketplaces/custom",
            json!({"name": "Shared template", "chatflowId": flow}),
        )
        .await;
    let template = text(&template["id"]).to_string();
    let path = format!("/workspace/shared/{id}");
    let share = |kind: &str, l: Value| json!({"itemType": kind, "workspaceIds": l});
    refused(&a, Method::POST, &path, share("tool", json!([])), 400, "").await;
    let unknown = share("credential", json!(["nowhere"]));
    refused(&a, Method::POST, &path, unknown, 404, "Workspace").await;

    switch(&mut a, &two).await;
    let use_it = json!({"nodes": [
        node("startAgentflow_0", "Start", chat_start()),
        node("httpAgentflow_0", "HTTP", json!({"FLOWISE_CREDENTIAL_ID": id, "method": "GET", "url": format!("http://{host}/echo"), "responseType": "text"})),
    ], "edges": [edge("startAgentflow_0", "httpAgentflow_0")]});
    let user = a.flow(use_it).await;
    let run = format!("/internal-prediction/{user}");
    let r = a.req(Method::POST, &run, json!({"question": "x"})).await;
    assert!(
        r.status != 200 && r.text.contains("not found"),
        "{}",
        r.text
    );
    // The other workspace cannot share with itself what it does not own.
    let grab = share("credential", json!([two]));
    refused(&a, Method::POST, &path, grab, 404, "").await;

    switch(&mut a, &home).await;
    a.ok(Method::POST, &path, share("credential", json!([two])))
        .await;
    a.ok(
        Method::POST,
        &format!("/workspace/shared/{template}"),
        share("custom_template", json!([two])),
    )
    .await;
    let l = a.get(&format!("{path}?itemType=credential")).await;
    assert_eq!(
        l,
        json!([{"workspaceId": two, "workspaceName": "Second", "shared": true}])
    );

    switch(&mut a, &two).await;
    let l = a.get("/credentials").await;
    assert!(
        l.as_array().unwrap().len() == 1 && l[0]["shared"] == true && !l.to_string().contains("t-"),
        "{l}"
    );
    let r = a.req(Method::POST, &run, json!({"question": "x"})).await;
    assert_eq!(r.status, 200, "{}", r.text);
    let trace = a.get("/executions").await["data"][0]["executionData"].to_string();
    assert!(trace.contains("Bearer t-shared"), "{trace}");
    let one = format!("/credentials/{id}");
    refused(&a, Method::GET, &one, Value::Null, 404, "").await;
    let change = json!({"name": "x", "plainDataObj": {"token": "y"}});
    refused(&a, Method::PUT, &one, change, 404, "").await;
    refused(&a, Method::DELETE, &one, Value::Null, 404, "").await;
    let l = a.get("/marketplaces/custom").await;
    assert!(
        l[0]["name"] == "Shared template" && l[0]["shared"] == true,
        "{l}"
    );
    let custom = format!("/marketplaces/custom/{template}");
    refused(&a, Method::DELETE, &custom, Value::Null, 404, "").await;

    // Withdrawn, then deleted: the other workspace loses it at once.
    switch(&mut a, &home).await;
    a.ok(Method::POST, &path, share("credential", json!([])))
        .await;
    a.ok(Method::DELETE, &custom, Value::Null).await;
    switch(&mut a, &two).await;
    assert_eq!(a.get("/credentials").await, json!([]));
    assert_eq!(a.get("/marketplaces/custom").await, json!([]));
    let r = a.req(Method::POST, &run, json!({"question": "x"})).await;
    assert_ne!(r.status, 200);
    let q = Query::new();
    let n = a
        .state
        .db
        .count(&schema::WORKSPACE_SHARED, &q)
        .await
        .unwrap();
    assert_eq!(n, 0);
}

#[tokio::test]
async fn a_personal_workspace_stays_private() {
    let a = App::new().await;
    let ws = text(&me(&a).await["activeWorkspaceId"]).to_string();
    let weak = role(&a, "weak", &["agentflows:view"]).await;
    let email = "bob@example.com";
    let mut body = invitation(email, &ws, &weak);
    body["personalWorkspace"] = json!(true);
    let r = a.ok(Method::POST, "/account/invite", body).await;
    let b = guest(&a, String::new());
    let body = opening(email, &token_of(&r["inviteLink"]));
    let r = b.req(Method::POST, "/account/register", body).await;
    let mut b = guest(&a, cookies(&r));
    let m = me(&b).await;
    let own = m["assignedWorkspaces"]
        .as_array()
        .unwrap()
        .iter()
        .find(|w| w["name"] == "Personal Workspace")
        .unwrap()["id"]
        .clone();
    let own = text(&own).to_string();
    switch(&mut b, &own).await;
    b.ok(
        Method::POST,
        "/variables",
        json!({"name": "V", "value": "v", "type": "static"}),
    )
    .await;
    for (m, p) in [
        (Method::GET, "/role"),
        (Method::GET, "/organizationuser"),
        (Method::GET, "/workspace"),
        (Method::GET, "/loginmethod"),
        (Method::GET, "/logs"),
    ] {
        refused(&b, m, p, Value::Null, 403, "").await;
    }
    // Not even the owner of the organization enters it.
    let l = a.get("/workspace").await.to_string();
    assert!(!l.contains(&own), "{l}");
    for (m, p) in [
        (Method::POST, format!("/workspace/switch?id={own}")),
        (Method::GET, format!("/workspaceuser?workspaceId={own}")),
        (Method::DELETE, format!("/workspace/{own}")),
    ] {
        refused(&a, m, &p, Value::Null, 404, "").await;
    }
    // Removed from the organization, the person keeps it; disabled, the person has nothing.
    let path = format!("/organizationuser?userId={}", text(&m["id"]));
    a.ok(Method::DELETE, &path, Value::Null).await;
    let r = login(&b, email, PASSWORD).await;
    assert_eq!(r.json()["activeWorkspaceId"], own.as_str());
}
