use super::*;
use axum::response::{Html, Redirect};
use axum::routing::{get, post};
use serde_json::json;
use std::time::Duration;

const FORM: &str = r#"<!doctype html><title>Shop</title><h1>Orders</h1>
<form onsubmit="event.preventDefault(); console.log('sent', {n: 1}); document.querySelector('#out').textContent = [name.value, size.value, ok.checked, confirm('Sure?')].join('|')">
<label>Name <input id=name value=old></label>
<select id=size aria-label=Size><option value=s>Small</option><option value=l>Large</option></select>
<label><input type=checkbox id=ok> Agree</label><input type=password value=s3cret aria-label=Pass>
<button>Order</button></form><p id=out></p><a href="/next" target="_blank">Next page</a>
<div style="display:none">Hidden text</div><button onclick="fetch('/api', {method: 'POST', body: 'x=1'}).then(r => r.text()).then(t => { late.textContent = t; throw new Error('broken') })">Load</button><p id=late></p>"#;

async fn site() -> String {
    let app = axum::Router::new()
        .route("/", get(|| async { Html(FORM) }))
        .route("/next", get(|| async { Html("<title>Second</title><p>Arrived</p>") }))
        .route("/away", get(|| async { Redirect::to("http://127.0.0.1:9/") }))
        .route("/api", post(|| async { "from the server" }));
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    url
}

/// Reference of the first line of a snapshot that contains `what`.
fn reference(snapshot: &str, what: &str) -> String {
    let line = snapshot.lines().find(|l| l.contains(what));
    let line = line.unwrap_or_else(|| panic!("{what} is not in\n{snapshot}"));
    let from = line.split("[ref=").nth(1).unwrap();
    from.split(']').next().unwrap().into()
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_uses_a_page_and_the_person_watches() {
    if installed().is_none() {
        eprintln!("no browser on this computer");
        return;
    }
    let url = site().await;
    let hub = Hub::default();
    hub.allow_private(true);
    let page = hub.page("a").await.unwrap();
    page.navigate(url.trim_start_matches("http://")).await.unwrap();
    page.navigate(&url).await.unwrap();
    assert_eq!(page.state().title, "Shop");
    let s = page.snapshot().await.unwrap();
    assert!(s.contains("heading \"Orders\" [level=1]") && !s.contains("Hidden"), "{s}");
    assert!(!s.contains("s3cret"), "{s}");

    let (viewer, mut frames) = page.view();
    page.fill(&reference(&s, "textbox \"Name\""), "Zoé").await.unwrap();
    page.select("#size", &["Large".into()]).await.unwrap();
    page.fill(&reference(&s, "checkbox \"Agree\""), "true").await.unwrap();
    page.answer_next(false, None);
    page.click(&reference(&s, "button \"Order\""), "left", 1).await.unwrap();
    page.wait_text("Zoé|l|true|false", true, Duration::from_secs(5)).await.unwrap();
    assert_eq!(page.take_dialogs()[0].message, "Sure?");
    assert!(page.console().iter().any(|l| l.text == "sent {n: 1}"), "{:?}", page.console());
    let frame = tokio::time::timeout(Duration::from_secs(10), async {
        frames.wait_for(|f| !f.data.is_empty()).await.unwrap().clone()
    });
    let frame = frame.await.unwrap();
    assert!(frame.width > 0 && frame.height > 0);
    drop(viewer);

    page.click(&reference(&s, "button \"Load\""), "left", 1).await.unwrap();
    page.wait_text("from the server", true, Duration::from_secs(5)).await.unwrap();
    let r = page.requests().into_iter().find(|r| r.url.ends_with("/api")).unwrap();
    assert_eq!((r.method.as_str(), r.status, r.body.as_str()), ("POST", 200, "x=1"));
    assert_eq!(page.response_body(&r.id).await.unwrap(), "from the server");
    assert_eq!(page.state().errors, 1);

    assert_eq!(page.evaluate("1 + 1", None).await.unwrap(), 2);
    let f = "async (e) => e.value + document.title";
    assert_eq!(page.evaluate(f, Some("#name")).await.unwrap(), "ZoéShop");
    assert!(page.evaluate("nope()", None).await.unwrap_err().contains("nope"));
    assert!(page.evaluate("() => { throw 'x' }", None).await.is_err());
    let png = page.screenshot(None, true, false).await.unwrap();
    assert!(png.data.starts_with(b"\x89PNG"));
    assert!(page.screenshot(Some("#size"), false, true).await.unwrap().data.len() < png.data.len());
    assert!(page.click("e999", "left", 1).await.unwrap_err().contains("snapshot"));

    // The person writes in the field, then follows a link made for another window.
    page.evaluate("() => { const i = document.querySelector('#name'); i.focus(); i.select(); }", None).await.unwrap();
    page.gesture(&json!({"type": "key", "key": "B"})).unwrap();
    page.gesture(&json!({"type": "text", "text": "ob"})).unwrap();
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(page.evaluate("document.querySelector('#name').value", None).await.unwrap(), "Bob");
    page.click(&reference(&s, "link \"Next page\""), "left", 1).await.unwrap();
    page.wait_text("Arrived", true, Duration::from_secs(10)).await.unwrap();
    page.history(-1).await.unwrap();
    assert_eq!(page.state().title, "Shop");
    let v = page.measure().await.unwrap();
    assert!(v["loadMs"].is_number() && v["Nodes"].is_number(), "{v}");

    // Another conversation has its own page; a closed one opens again.
    let other = hub.page("b").await.unwrap();
    assert_eq!(other.state().url, "about:blank");
    hub.close("a").await;
    assert!(hub.find("a").is_none() && !page.open());
    assert!(hub.page("a").await.unwrap().open());
    hub.close("a").await;
    hub.close("b").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_shared_server_keeps_its_private_network() {
    let p = Policy::new(false);
    for bad in [
        "file:///etc/passwd",
        "chrome://settings",
        "http://127.0.0.1:3000/",
        "http://localhost/",
        "http://[::1]/",
        "http://10.0.0.1/",
        "http://169.254.169.254/latest",
        "http://2130706433/",
        "http://[::ffff:192.168.1.1]/",
        "nothing",
    ] {
        assert!(p.check(bad).await.is_err(), "{bad}");
    }
    p.open_port(3000);
    assert!(p.check("http://localhost:3000/x").await.is_ok());
    assert!(p.check("http://localhost:3001/").await.is_err());
    assert!(p.check("http://1.1.1.1/").await.is_ok());
    assert!(Policy::new(true).check("http://localhost:3001/").await.is_ok());

    if installed().is_none() {
        return;
    }
    let url = site().await;
    let port = url.rsplit(':').next().unwrap().parse().unwrap();
    let hub = Hub::default();
    let page = hub.page("a").await.unwrap();
    assert!(page.navigate(&url).await.unwrap_err().contains("private"));
    hub.policy("a").open_port(port);
    page.navigate(&url).await.unwrap();
    // A redirection does not go around the rules.
    let e = page.navigate(&format!("{url}/away")).await.unwrap_err();
    assert!(e.contains("private"), "{e}");
    hub.close("a").await;
}

#[test]
fn keys_and_combinations() {
    let k = keys::press("Control+Shift+a").unwrap();
    assert_eq!((&k[0]["modifiers"], &k[0]["code"]), (&json!(10), &json!("KeyA")));
    assert!(k[0]["text"].is_null());
    assert_eq!(keys::press("é").unwrap()[0]["text"], "é");
    assert_eq!(keys::press("Enter").unwrap()[0]["text"], "\r");
    assert_eq!(keys::press("+").unwrap()[0]["text"], "+");
    assert_eq!(keys::press("F5").unwrap()[0]["windowsVirtualKeyCode"], 116);
    assert!(keys::press("Hyper+a").is_err() && keys::press("Nope").is_err());
}
