//! Starts the real server on a free port and talks to it over TCP.

use vibeflow_config::{AppConfig, DeploymentMode};

#[tokio::test]
async fn serves_api_and_pages_then_stops() {
    let dir = tempfile::tempdir().unwrap();
    let ui = dir.path().join("ui");
    std::fs::create_dir_all(&ui).unwrap();
    std::fs::write(
        ui.join("index.html"),
        "<title>VibeFlow</title><script>1</script>",
    )
    .unwrap();
    std::fs::write(ui.join("a.css"), "a{}").unwrap();
    std::fs::write(ui.join("web.js"), "export default 1").unwrap();
    let mut cfg =
        AppConfig::from_source(&std::collections::HashMap::<String, String>::new()).unwrap();
    cfg.set_data_dir(&dir.path().join("data"));
    cfg.port = 0;
    cfg.ui_dir = Some(ui);
    assert_eq!(cfg.deployment_mode, DeploymentMode::Local);
    let server = vibeflow_server::start(cfg).await.unwrap();
    let http = reqwest::Client::builder().no_proxy().build().unwrap();
    let get = |p: &str| http.get(format!("{}{p}", server.url)).send();
    assert_eq!(
        get("/api/v1/ping").await.unwrap().text().await.unwrap(),
        "pong"
    );
    let page = get("/canvas/123").await.unwrap();
    let policy = page.headers()["content-security-policy"]
        .to_str()
        .unwrap()
        .to_string();
    assert!(
        policy.contains("sha256-") && policy.contains("frame-ancestors 'self'"),
        "{policy}"
    );
    assert!(page.text().await.unwrap().contains("VibeFlow"));
    assert_eq!(
        get("/a.css").await.unwrap().headers()["content-type"],
        "text/css"
    );
    assert_eq!(get("/missing.js").await.unwrap().status(), 404);
    // The script of the widget is loaded by other sites, and only sent again when it changed.
    let widget = async |tag: &str| {
        let r = http.get(format!("{}/web.js", server.url));
        let r = r.header("origin", "https://shop.example");
        r.header("if-none-match", tag).send().await.unwrap()
    };
    let r = widget("").await;
    assert_eq!(r.headers()["access-control-allow-origin"], "*");
    let tag = r.headers()["etag"].to_str().unwrap().to_string();
    assert_eq!(r.text().await.unwrap(), "export default 1");
    assert_eq!(widget(&tag).await.status(), 304);
    let css = get("/a.css").await.unwrap();
    assert!(css.headers().get("access-control-allow-origin").is_none());
    assert_eq!(
        get("/..%2fdata%2fdatabase.sqlite")
            .await
            .unwrap()
            .text()
            .await
            .unwrap()
            .contains("SQLite"),
        false
    );
    let url = server.url.clone();
    server.stop().await;
    assert!(http.get(url).send().await.is_err());
}
