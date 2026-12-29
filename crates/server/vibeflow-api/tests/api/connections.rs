//! Credentials revealed, OAuth2 authorization and sign-in with an identity provider. The provider
//! is a small local server that checks what a real one checks.

use super::*;
use axum::extract::{Form, Json, State};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use sha2::{Digest, Sha256};
use std::sync::Mutex;
use vibeflow_db::{Query, schema};

/// What the provider remembers of the authorization request, and how often a token was renewed.
#[derive(Default)]
pub(super) struct Seen {
    challenge: String,
    redirect: String,
    renewals: usize,
    email: String,
    verified: bool,
}

pub(super) type Provider = Arc<Mutex<Seen>>;

async fn token(State(p): State<Provider>, Form(f): Form<HashMap<String, String>>) -> Response {
    let get = |k: &str| f.get(k).map(String::as_str).unwrap_or("");
    let refuse = |e: &str| (StatusCode::BAD_REQUEST, Json(json!({"error": e}))).into_response();
    if (get("client_id"), get("client_secret")) != ("app", "s3cret") {
        return refuse("invalid_client");
    }
    let mut s = p.lock().unwrap();
    match get("grant_type") {
        "authorization_code" => {
            let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(get("code_verifier").as_bytes()));
            if get("code") != "good"
                || challenge != s.challenge
                || get("redirect_uri") != s.redirect
            {
                return refuse("invalid_grant");
            }
            Json(json!({"access_token": "access-1", "refresh_token": "refresh-1", "token_type": "Bearer", "expires_in": 10, "clientSecret": "injected"})).into_response()
        }
        "refresh_token" if get("refresh_token") == "refresh-1" => {
            s.renewals += 1;
            Json(json!({"access_token": "access-2", "token_type": "Bearer", "expires_in": 3600}))
                .into_response()
        }
        _ => refuse("invalid_grant"),
    }
}

async fn profile(State(p): State<Provider>, h: HeaderMap) -> Response {
    if h.get("authorization")
        .is_none_or(|a| a != "Bearer access-1")
    {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let s = p.lock().unwrap();
    Json(json!({"email": s.email, "email_verified": s.verified})).into_response()
}

async fn echo(h: HeaderMap) -> String {
    h.get("authorization")
        .map(|v| v.to_str().unwrap().to_string())
        .unwrap_or_default()
}

/// Returns the address `127.0.0.1:<port>` of the provider.
pub(super) async fn provider() -> (String, Provider) {
    let p = Provider::default();
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let host = l.local_addr().unwrap().to_string();
    let app = Router::new()
        .route("/oauth/token", post(token))
        .route("/userinfo", get(profile))
        .route("/echo", get(echo))
        .with_state(p.clone());
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    (host, p)
}

/// Parameters of an authorization address; the provider keeps those it will check.
fn visit(p: &Provider, url: &str) -> HashMap<String, String> {
    let q: HashMap<String, String> = url
        .split_once('?')
        .unwrap()
        .1
        .split('&')
        .map(|x| x.split_once('=').unwrap())
        .map(|(k, v)| {
            let v = v.replace('+', " ");
            (k.into(), urlencoding::decode(&v).unwrap().to_string())
        })
        .collect();
    assert_eq!(q["response_type"], "code");
    assert_eq!(q["code_challenge_method"], "S256");
    let mut s = p.lock().unwrap();
    s.challenge = q["code_challenge"].clone();
    s.redirect = q["redirect_uri"].clone();
    q
}

async fn stored(a: &App, id: &str) -> serde_json::Map<String, Value> {
    let row = a
        .state
        .db
        .get(&schema::CREDENTIAL, id)
        .await
        .unwrap()
        .unwrap();
    vibeflow_crypto::decrypt_credential_data(
        row["encryptedData"].as_str().unwrap(),
        &a.state.secrets.encryption_key,
    )
    .unwrap()
}

#[tokio::test]
async fn reveal_shows_the_address_and_never_the_secrets() {
    let a = App::new().await;
    let url = "postgresql://bob:hunter2@db:5432/x";
    let made = a.ok(Method::POST, "/credentials", json!({"name": "Pg", "credentialName": "PostgresUrl", "plainDataObj": {"postgresUrl": url}})).await;
    let path = format!("/credentials/{}", made["id"].as_str().unwrap());
    let shown = a.get(&path).await["plainDataObj"]["postgresUrl"].clone();
    let text = shown.as_str().unwrap();
    assert!(
        text.contains("db:5432") && !text.contains("hunter2"),
        "{text}"
    );
    let clear = a.get(&format!("{path}/reveal")).await;
    assert_eq!(clear["plainDataObj"]["postgresUrl"], url);

    // Saving the masked value does not destroy the real one.
    a.ok(
        Method::PUT,
        &path,
        json!({"name": "Pg", "plainDataObj": {"postgresUrl": shown}}),
    )
    .await;
    assert_eq!(
        stored(&a, made["id"].as_str().unwrap()).await["postgresUrl"],
        url
    );

    let key = a.ok(Method::POST, "/credentials", json!({"name": "K", "credentialName": "openAIApi", "plainDataObj": {"openAIApiKey": "sk-secret-value"}})).await;
    let r = a
        .req(
            Method::GET,
            &format!("/credentials/{}/reveal", key["id"].as_str().unwrap()),
            Value::Null,
        )
        .await;
    assert!(
        r.status == 200 && !r.text.contains("sk-secret-value"),
        "{}",
        r.text
    );

    let out = App {
        router: a.router.clone(),
        state: a.state.clone(),
        cookies: String::new(),
        dir: tempfile::tempdir().unwrap(),
    };
    let r = out
        .req(Method::GET, &format!("{path}/reveal"), Value::Null)
        .await;
    assert_eq!(r.status, 401);
}

#[tokio::test]
async fn oauth2_authorization_renewal_and_use() {
    let a = App::owned(&[("OAUTH2_SECURITY_CHECK", "false")]).await;
    let (host, p) = provider().await;
    let data = json!({"authorizationUrl": format!("http://{host}/authorize"), "accessTokenUrl": format!("http://{host}/oauth/token"), "clientId": "app", "clientSecret": "s3cret", "scope": "mail read", "additionalParameters": "access_type=offline&prompt=consent"});
    let made = a
        .ok(
            Method::POST,
            "/credentials",
            json!({"name": "Mail", "credentialName": "gmailOAuth2", "plainDataObj": data}),
        )
        .await;
    let id = made["id"].as_str().unwrap();
    let path = format!("/credentials/{id}");
    assert_eq!(a.get(&path).await["oauth2"]["authorized"], false);

    let authorize = format!("/oauth2-credential/authorize/{id}");
    let start = async || {
        let r = a.ok(Method::POST, &authorize, json!({})).await;
        visit(&p, r["authorizationUrl"].as_str().unwrap())
    };
    let back = |q: String| {
        let a = &a;
        async move {
            let path = format!("/oauth2-credential/callback?{q}");
            a.req(Method::GET, &path, Value::Null).await
        }
    };
    let q = start().await;
    assert_eq!(
        (q["scope"].as_str(), q["access_type"].as_str()),
        ("mail read", "offline")
    );
    assert_eq!(
        q["redirect_uri"],
        "http://127.0.0.1:3011/api/v1/oauth2-credential/callback"
    );
    // The identifier of the credential is not the state: it would be guessable.
    assert_ne!(q["state"], id);
    let r = back(format!("code=good&state={id}")).await;
    assert_eq!(r.status, 404);
    let r = back(format!("code=bad&state={}", q["state"])).await;
    assert!(
        r.status == 400 && r.text.contains("OAUTH2_ERROR"),
        "{}",
        r.text
    );
    // A state is used once.
    let r = back(format!("code=good&state={}", q["state"])).await;
    assert_eq!(r.status, 404);
    let r = back("error=access_denied&error_description=%3Cscript%3Ex".into()).await;
    assert!(r.status == 400 && !r.text.contains("<script>x"));

    let q = start().await;
    let r = back(format!("code=good&state={}", q["state"])).await;
    assert!(
        r.status == 200 && r.text.contains("OAUTH2_SUCCESS"),
        "{}",
        r.text
    );
    assert!(!r.text.contains("access-1"));
    let shown = a.req(Method::GET, &path, Value::Null).await;
    assert_eq!(shown.json()["oauth2"]["authorized"], true);
    for secret in ["access-1", "refresh-1", "s3cret"] {
        assert!(!shown.text.contains(secret), "{}", shown.text);
    }
    let d = stored(&a, id).await;
    assert_eq!(
        (&d["access_token"], &d["clientSecret"]),
        (&json!("access-1"), &json!("s3cret"))
    );

    // The token expires in ten seconds: the HTTP node renews it before the request.
    let flow = a
        .flow(json!({"nodes": [
            node("startAgentflow_0", "Start", chat_start()),
            node("httpAgentflow_0", "HTTP", json!({"FLOWISE_CREDENTIAL_ID": id, "method": "GET", "url": format!("http://{host}/echo"), "responseType": "text"})),
        ], "edges": [edge("startAgentflow_0", "httpAgentflow_0")]}))
        .await;
    let run = format!("/internal-prediction/{flow}");
    let r = a.req(Method::POST, &run, json!({"question": "x"})).await;
    assert!(r.status == 200, "{}", r.text);
    let trace = a.get("/executions").await["data"][0]["executionData"].to_string();
    assert!(trace.contains("Bearer access-2"), "{trace}");
    assert_eq!(p.lock().unwrap().renewals, 1);
    // The refresh token that the provider did not send again is kept.
    assert_eq!(stored(&a, id).await["refresh_token"], "refresh-1");
    let r = a
        .ok(
            Method::POST,
            &format!("/oauth2-credential/refresh/{id}"),
            json!({}),
        )
        .await;
    assert_eq!(r["tokenInfo"]["expires_in"], 3600);
}

#[tokio::test]
async fn oauth2_refuses_unknown_addresses() {
    let a = App::new().await;
    for (url, m) in [
        ("http://accounts.google.com/a", "HTTPS"),
        ("https://evil.example/a", "allowed list"),
        ("", "authorizationUrl"),
    ] {
        let c = a.ok(Method::POST, "/credentials", json!({"name": "x", "credentialName": "gmailOAuth2", "plainDataObj": {"authorizationUrl": url, "clientId": "app"}})).await;
        let r = a
            .req(
                Method::POST,
                &format!("/oauth2-credential/authorize/{}", c["id"].as_str().unwrap()),
                json!({}),
            )
            .await;
        assert!(r.status == 400 && r.text.contains(m), "{}", r.text);
    }
}

#[tokio::test]
async fn sign_in_with_an_identity_provider() {
    let a = App::new().await;
    let (host, p) = provider().await;
    let guest = |cookies: String| App {
        router: a.router.clone(),
        state: a.state.clone(),
        cookies,
        dir: tempfile::tempdir().unwrap(),
    };
    let visitor = guest(String::new());
    assert_eq!(
        visitor.get("/loginmethod/default").await["providers"],
        json!([])
    );
    assert_eq!(
        visitor
            .req(Method::GET, "/loginmethod", Value::Null)
            .await
            .status,
        401
    );
    assert_eq!(
        visitor
            .req(Method::GET, "/auth0/login", Value::Null)
            .await
            .status,
        404
    );

    let save = |status: &str, secret: &str| json!({"providers": [{"providerName": "auth0", "status": status, "config": {"domain": host, "clientID": "app", "clientSecret": secret}}]});
    let r = a.req(Method::PUT, "/loginmethod", save("enable", "")).await;
    assert!(
        r.status == 400 && r.text.contains("Auth0 Client Secret cannot be left blank!"),
        "{}",
        r.text
    );
    let check = |secret: &str| json!({"providerName": "auth0", "config": {"domain": host, "clientID": "app", "clientSecret": secret}});
    let bad = a
        .ok(Method::POST, "/loginmethod/test", check("wrong"))
        .await;
    assert_eq!(bad["error"], "invalid_client");
    let good = a
        .ok(Method::POST, "/loginmethod/test", check("s3cret"))
        .await;
    assert_eq!(good["message"], "Configuration is valid");
    a.ok(Method::PUT, "/loginmethod", save("enable", "s3cret"))
        .await;
    // Saved again without the secret, which the page never receives.
    a.ok(Method::PUT, "/loginmethod", save("enable", "")).await;
    let shown = a.req(Method::GET, "/loginmethod", Value::Null).await;
    assert!(!shown.text.contains("s3cret"), "{}", shown.text);
    assert_eq!(
        shown.json()["callbacks"][2]["callbackURL"],
        "http://127.0.0.1:3011/api/v1/auth0/callback"
    );
    assert_eq!(
        visitor.get("/loginmethod/default").await["providers"],
        json!(["auth0"])
    );

    // Full round trip; returns the redirection of the callback.
    let sign_in = async |email: &str, verified: bool, keep_cookie: bool| {
        let r = visitor.req(Method::GET, "/auth0/login", Value::Null).await;
        assert_eq!(r.status, 303);
        let q = visit(&p, r.headers[header::LOCATION].to_str().unwrap());
        {
            let mut s = p.lock().unwrap();
            s.email = email.into();
            s.verified = verified;
        }
        let browser = guest(if keep_cookie {
            cookies(&r)
        } else {
            String::new()
        });
        let path = format!("/auth0/callback?code=good&state={}", q["state"]);
        let r = browser.req(Method::GET, &path, Value::Null).await;
        assert_eq!(r.status, 303, "{}", r.text);
        let to = r.headers[header::LOCATION].to_str().unwrap().to_string();
        (to, cookies(&r))
    };
    for (email, verified, cookie, why) in [
        ("ada@example.com", true, false, "expired"),
        ("ada@example.com", false, true, "verified"),
        ("eve@example.com", true, true, "User%20Not%20Found"),
    ] {
        let (to, c) = sign_in(email, verified, cookie).await;
        assert!(to.starts_with("/signin?error=") && to.contains(why), "{to}");
        assert!(!c.contains("connect.sid="), "{c}");
    }
    let (to, c) = sign_in("Ada@example.com", true, true).await;
    let t = to.strip_prefix("/sso-success?token=").expect(&to);
    let me = guest(c);
    assert_eq!(me.get("/user/me").await["email"], "ada@example.com");
    let success = format!("/auth/sso-success?token={t}");
    assert_eq!(visitor.get(&success).await["email"], "ada@example.com");
    assert_eq!(
        visitor.req(Method::GET, &success, Value::Null).await.status,
        401
    );

    let log = a
        .state
        .db
        .find(
            &schema::LOGIN_ACTIVITY,
            &Query::new().eq("loginMode", "auth0"),
        )
        .await
        .unwrap();
    assert_eq!(log.len(), 2);
    a.ok(Method::PUT, "/loginmethod", save("disable", "")).await;
    assert_eq!(
        visitor
            .req(Method::GET, "/auth0/login", Value::Null)
            .await
            .status,
        404
    );
}
