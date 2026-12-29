//! Loaders of documents that read a service or run a function, against a local fake service.

use super::*;
use axum::extract::Query as Args;
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use std::collections::HashMap;

/// Speaks like a Jira server and refuses another key than « good ».
async fn jira() -> String {
    use axum::Json;
    let search = |h: HeaderMap, Args(q): Args<HashMap<String, String>>| async move {
        let token = h["authorization"].to_str().unwrap_or("").to_string();
        if token != "Bearer good" {
            let e = json!({"errorMessages": [format!("{token} is refused")]});
            return (StatusCode::UNAUTHORIZED, Json(e)).into_response();
        }
        assert!(q["jql"].contains("\"MER\""));
        let issue = |n: u32, t: &str| json!({"id": n.to_string(), "key": format!("MER-{n}"), "fields": {"summary": t, "description": "Le krill nourrit les baleines."}});
        Json(json!({"total": 2, "issues": [issue(1, "Krill"), issue(2, "Baleine")]}))
            .into_response()
    };
    let app = axum::Router::new().route("/rest/api/2/search", axum::routing::get(search));
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    url
}

async fn store(a: &App, version: u32) -> Value {
    let b = json!({"name": "Docs", "pipelineVersion": version});
    a.ok(Method::POST, "/document-store/store", b).await["id"].clone()
}

#[tokio::test]
async fn a_service_is_read_with_the_key_of_the_credential() {
    let (a, url) = (App::new().await, jira().await);
    let key = async |k: &str| {
        let b = json!({"name": k, "credentialName": "jiraApiBearerToken", "plainDataObj": {"bearerToken": k}});
        a.ok(Method::POST, "/credentials", b).await["id"].clone()
    };
    let (good, bad) = (key("good").await, key("very-secret").await);
    let sid = store(&a, 1).await;
    let loader = |cred: &Value| json!({"storeId": sid, "loaderId": "jira", "loaderName": "Jira", "loaderConfig": {"FLOWISE_CREDENTIAL_ID": cred, "host": url, "projectKey": "MER"}, "previewChunkCount": 5});
    let preview = "/document-store/loader/preview";
    let r = a.ok(Method::POST, preview, loader(&good)).await;
    assert_eq!(r["totalDocuments"], 2, "{r}");
    let first = &r["chunks"][0];
    assert!(
        first["pageContent"]
            .as_str()
            .unwrap()
            .starts_with("# MER-1: Krill")
    );
    let r = a.req(Method::POST, preview, loader(&bad)).await;
    assert!(
        r.text.contains("is refused") && !r.text.contains("very-secret"),
        "{}",
        r.text
    );
    let r = a.req(Method::POST, preview, loader(&json!(""))).await;
    assert!(r.text.contains("choose a credential"), "{}", r.text);

    // Saved then processed: the store keeps the identifier of the credential, never the key.
    let l = a
        .ok(Method::POST, "/document-store/loader/save", loader(&good))
        .await;
    let path = format!(
        "/document-store/loader/process/{}",
        l["id"].as_str().unwrap()
    );
    a.ok(Method::POST, &path, json!({"storeId": sid})).await;
    let s = a
        .get(&format!("/document-store/store/{}", sid.as_str().unwrap()))
        .await;
    assert_eq!(
        (&s["loaders"][0]["status"], &s["loaders"][0]["source"]),
        (&json!("SYNC"), &json!("MER")),
        "{s}"
    );
    assert!(!s.to_string().contains("\"good\""));
}

#[tokio::test]
async fn a_hybrid_store_divides_what_a_service_gives() {
    let (a, url) = (App::new().await, jira().await);
    let b = json!({"name": "k", "credentialName": "jiraApiBearerToken", "plainDataObj": {"bearerToken": "good"}});
    let cred = a.ok(Method::POST, "/credentials", b).await["id"].clone();
    let sid = store(&a, 2).await;
    let sid = sid.as_str().unwrap();
    let b = json!({"storeId": sid, "loaderId": "jira", "loaderConfig": {"credential": cred, "host": url, "projectKey": "MER"}, "processingMode": "none", "previewChunkCount": 5});
    let r = a
        .ok(Method::POST, "/document-store/loader/preview", b.clone())
        .await;
    assert!(r.to_string().contains("MER-2: Baleine"), "{r}");
    let lid = a.loader(b).await;
    let s = a.process(sid, &lid).await;
    assert_eq!(s["status"], "SYNC", "{s}");
    let r = a
        .get(&format!("/document-store/chunks/{sid}/{lid}/1"))
        .await;
    assert!(r.to_string().contains("MER-1: Krill"), "{r}");
}

#[tokio::test]
async fn a_function_gives_documents() {
    let a = App::new().await;
    let b = json!({"name": "pays", "value": "France", "type": "static"});
    a.ok(Method::POST, "/variables", b).await;
    let sid = store(&a, 1).await;
    let run = async |code: &str| {
        let b = json!({"storeId": sid, "loaderId": "customDocumentLoader", "loaderConfig": {"functionInputVariables": "{\"ville\": \"Paris\", \"n\": 2}", "javascriptFunction": code}, "previewChunkCount": 5});
        a.req(Method::POST, "/document-store/loader/preview", b)
            .await
    };
    let r = run("return [{ pageContent: $ville + ' ' + ($n + 1), metadata: { pays: $vars.pays } }, { pageContent: 'b' }]").await;
    let v: Value = serde_json::from_str(&r.text).unwrap();
    let first = &v["chunks"][0];
    assert_eq!(
        (&v["totalDocuments"], &first["pageContent"]),
        (&json!(2), &json!("Paris 3")),
        "{}",
        r.text
    );
    assert_eq!(first["metadata"]["pays"], "France");
    for (code, why) in [
        ("", "has no code"),
        ("return 3", "pageContent"),
        ("throw new Error('raté')", "raté"),
    ] {
        let r = run(code).await;
        assert!(!r.status.is_success() && r.text.contains(why), "{}", r.text);
    }
}

#[tokio::test]
async fn catalogue_and_lists_of_the_loaders() {
    let a = App::new().await;
    let nodes = a.get("/nodes").await;
    let n = nodes.as_array().unwrap().iter();
    let loaders = n.filter(|n| n["category"] == "Document Loaders").count();
    assert_eq!(loaders, 39);
    // Nothing is asked to Google without a connected account.
    let list = async |inputs: Value| {
        let b = json!({"loadMethod": "listFiles", "inputs": inputs});
        a.req(Method::POST, "/node-load-method/googleDrive", b)
            .await
    };
    let r = list(json!({})).await;
    assert!(r.text.contains("Choose a credential"), "{}", r.text);
    let b = json!({"name": "g", "credentialName": "googleDriveOAuth2", "plainDataObj": {"clientId": "c", "clientSecret": "very-secret"}});
    let cred = a.ok(Method::POST, "/credentials", b).await["id"].clone();
    let r = list(json!({"FLOWISE_CREDENTIAL_ID": cred})).await;
    assert!(
        r.text.contains("Authenticate") && !r.text.contains("very-secret"),
        "{}",
        r.text
    );
}
