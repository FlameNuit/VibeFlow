//! Files and contacts of a conversation, event streams, webhook observation and the generator.

use super::*;
use futures::StreamExt;
use vibeflow_db::{Query, schema};

/// The algorithm of the EventSource specification, as a browser or the embedded chat applies it:
/// it ignores `message:` (unknown field) and the comments.
fn event_source(text: &str) -> Vec<Value> {
    let mut out = vec![];
    let mut data = String::new();
    for line in text.split('\n').map(|l| l.trim_end_matches('\r')) {
        if line.is_empty() {
            if !data.is_empty() {
                out.push(serde_json::from_str(data.trim_end_matches('\n')).unwrap());
                data.clear();
            }
        } else if let Some(("data", v)) = line.split_once(':') {
            data.push_str(v.strip_prefix(' ').unwrap_or(v));
            data.push('\n');
        }
    }
    out
}

fn names(events: &[Value]) -> Vec<&str> {
    events
        .iter()
        .map(|e| e["event"].as_str().unwrap())
        .collect()
}

#[tokio::test]
async fn a_standard_client_reads_the_stream() {
    let a = App::new().await;
    // Line breaks, quotes and separators must survive the transport.
    let reply = "a\n\nb \"c\"\u{2028} data: d";
    let id = a.flow(chat_flow(reply, 0, chat_start())).await;
    let req = Request::builder()
        .method(Method::POST)
        .uri(format!("/api/v1/prediction/{id}"))
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(
            json!({"question": "Hi", "streaming": true}).to_string(),
        ))
        .unwrap();
    let r = call(&a.router, req).await;
    assert_eq!(r.headers[header::CONTENT_TYPE], "text/event-stream");
    let events = event_source(&r.text);
    let text: String = events
        .iter()
        .filter(|e| e["event"] == "token")
        .map(|e| e["data"].as_str().unwrap())
        .collect();
    assert_eq!(text, reply);
    let n = names(&events);
    assert!(n.contains(&"agentFlowEvent"), "{n:?}");
    assert_eq!(n.last(), Some(&"end"));
}

#[tokio::test]
async fn uploaded_files_follow_the_conversation() {
    use base64::Engine;
    let a = App::new().await;
    let id = a.flow(chat_flow("ok", 0, chat_start())).await;
    let flow = format!("/chatflows/{id}");
    let encode = |t: &str| {
        format!(
            "data:text/plain;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(t)
        )
    };
    let send = async |chat: &str, name: &str, text: &str| {
        a.ok(Method::POST, &format!("/internal-prediction/{id}"), json!({"question": "Read", "chatId": chat, "uploads": [{"name": name, "type": "file:full", "mime": "text/plain", "data": encode(text)}]})).await
    };
    let file = async |chat: &str, name: &str| {
        let q = format!("/get-upload-file?chatflowId={id}&chatId={chat}&fileName={name}");
        a.req(Method::GET, &q, Value::Null).await
    };
    // Without the option of the flow, the content is read but not kept.
    send("c0", "a.txt", "zero").await;
    assert_eq!(file("c0", "a.txt").await.status, 404);

    a.ok(
        Method::PUT,
        &flow,
        json!({"chatbotConfig": json!({"fullFileUpload": {"status": true}}).to_string()}),
    )
    .await;
    send("c1", "a.txt", "un").await;
    send("c1", "a.txt", "deux").await;
    send("c2", "page.html", "<script>x</script>").await;
    let r = file("c1", "a.txt").await;
    assert_eq!((r.status.as_u16(), r.text.as_str()), (200, "un"));
    assert_eq!(file("c1", "a%20(2).txt").await.text, "deux");
    let page = file("c2", "page.html").await;
    assert!(
        page.headers[header::CONTENT_TYPE]
            .to_str()
            .unwrap()
            .starts_with("text/plain")
    );
    let messages = a.get(&format!("/chatmessage/{id}?chatId=c1")).await;
    assert!(
        messages.to_string().contains("stored-file") && !messages.to_string().contains("base64"),
        "{messages}"
    );
    for bad in ["..%2F..%2Fdatabase.sqlite", "..%5Cx", "C:x"] {
        assert_eq!(file("c1", bad).await.status, 400, "{bad}");
    }

    a.ok(
        Method::DELETE,
        &format!("/chatmessage/{id}?chatId=c1"),
        Value::Null,
    )
    .await;
    assert_eq!(file("c1", "a.txt").await.status, 404);
    assert_eq!(file("c2", "page.html").await.status, 200);
    a.ok(Method::DELETE, &flow, Value::Null).await;
    let left = walk(a.dir.path())
        .into_iter()
        .filter(|p| p.ends_with("page.html"))
        .count();
    assert_eq!(left, 0);
}

fn walk(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut out = vec![];
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        match e.path() {
            p if p.is_dir() => out.extend(walk(&p)),
            p => out.push(p),
        }
    }
    out
}

#[tokio::test]
async fn contacts_are_kept_with_their_messages() {
    let a = App::new().await;
    let id = a.flow(chat_flow("ok", 0, chat_start())).await;
    let visitor = App {
        router: a.router.clone(),
        state: a.state.clone(),
        cookies: String::new(),
        dir: tempfile::tempdir().unwrap(),
    };
    let lead = json!({"chatflowid": id, "chatId": "c1", "name": "Bob", "email": "bob@example.com", "phone": ""});
    visitor.ok(Method::POST, "/leads", lead).await;
    visitor
        .ok(
            Method::POST,
            &format!("/prediction/{id}"),
            json!({"question": "Hi", "chatId": "c1", "leadEmail": "bob@example.com"}),
        )
        .await;
    let list = format!("/leads/{id}");
    assert_eq!(
        visitor.req(Method::GET, &list, Value::Null).await.status,
        401
    );
    assert_eq!(a.get(&list).await[0]["name"], "Bob");
    let messages = a.get(&format!("/chatmessage/{id}?chatId=c1")).await;
    let l = messages.as_array().unwrap();
    assert!(l.len() == 2 && l.iter().all(|m| m["leadEmail"] == "bob@example.com"));
    a.ok(Method::DELETE, &format!("/chatflows/{id}"), Value::Null)
        .await;
    let q = Query::new().eq("chatflowid", id.as_str());
    assert_eq!(a.state.db.count(&schema::LEAD, &q).await.unwrap(), 0);
}

#[tokio::test]
async fn webhook_executions_are_observed_live() {
    let a = App::new().await;
    let start = json!({"startInputType": "webhookTrigger", "webhookMethod": "POST"});
    let id = a.flow(chat_flow("bonjour", 0, start)).await;
    let chat = a.flow(chat_flow("x", 0, chat_start())).await;
    let base = format!("/webhook-listener/{id}");
    let r = a
        .req(
            Method::POST,
            &format!("/webhook-listener/{chat}/register"),
            json!({}),
        )
        .await;
    assert_eq!(r.status, 400, "{}", r.text);

    let l = a
        .ok(Method::POST, &format!("{base}/register"), json!({}))
        .await;
    let key = l["listenerId"].as_str().unwrap();
    let open = async |path: String| {
        let req = Request::builder()
            .uri(format!("/api/v1{path}"))
            .header("x-request-from", "internal")
            .header(header::HOST, "127.0.0.1:3011")
            .header(header::COOKIE, &a.cookies)
            .body(Body::empty())
            .unwrap();
        a.router.clone().oneshot(req).await.unwrap()
    };
    let r = open(format!("{base}/stream/{key}")).await;
    assert_eq!(r.status(), 200);
    let mut body = r.into_body().into_data_stream();
    let mut seen = String::new();
    let mut until = async |what: &str, n: usize| {
        while seen.matches(what).count() < n {
            let b = tokio::time::timeout(Duration::from_secs(20), body.next())
                .await
                .expect("no event")
                .unwrap()
                .unwrap();
            seen.push_str(std::str::from_utf8(&b).unwrap());
        }
        seen.clone()
    };
    until("listenerReady", 1).await;
    // A stream is opened once.
    assert_eq!(open(format!("{base}/stream/{key}")).await.status(), 404);

    let hook = async || {
        let req = Request::builder()
            .method(Method::POST)
            .uri(format!("/api/v1/webhook/{id}"))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from("{}"))
            .unwrap();
        call(&a.router, req).await
    };
    let r = hook().await;
    assert_eq!(r.json()["text"], "bonjour");
    let first = event_source(&until("executionEnd", 1).await);
    let n = names(&first);
    for e in ["agentFlowEvent", "nextAgentFlow", "token", "metadata"] {
        assert!(n.contains(&e), "{e} missing: {n:?}");
    }
    // The connection stays open for the following executions.
    hook().await;
    until("executionEnd", 2).await;

    let done = a
        .ok(
            Method::DELETE,
            &format!("{base}/listener/{key}"),
            Value::Null,
        )
        .await;
    assert_eq!(done["success"], true);
    let end = tokio::time::timeout(Duration::from_secs(20), body.next()).await;
    assert!(end.expect("stream still open").is_none());
    assert!(a.state.listeners.lock().unwrap().is_empty());
}

fn generate(replies: &[Value]) -> Value {
    let all: Vec<String> = replies
        .iter()
        .map(|r| {
            r.as_str()
                .map(str::to_string)
                .unwrap_or_else(|| r.to_string())
        })
        .collect();
    json!({"question": "Sort the questions", "selectedChatModel": {"name": "vibeflowMockChat", "inputs": {"mockReply": all.join("\n---\n"), "temperature": 0.2}}})
}

#[tokio::test]
async fn an_agentflow_is_generated_then_saved_and_run() {
    let a = App::new().await;
    const URL: &str = "/agentflowv2-generator/generate";
    for (body, m) in [
        (json!({}), "question is required"),
        (json!({"question": "x"}), "selectedChatModel is required"),
    ] {
        let r = a.req(Method::POST, URL, body).await;
        assert!(r.status == 400 && r.text.contains(m), "{}", r.text);
    }

    // First answer refused (unknown node type, no Start node), second one correct.
    let wrong = json!({"nodes": [{"id": "x_0", "name": "telepathy", "label": "X", "inputs": {}}], "edges": []});
    let right = json!({
        "nodes": [
            {"id": "startAgentflow_0", "name": "startAgentflow", "label": "Start", "inputs": {"startInputType": "chatInput", "invented": 1}},
            {"id": "conditionAgentflow_0", "name": "conditionAgentflow", "label": "Long?", "inputs": {"conditions": [{"type": "string", "value1": "{{question}}", "operation": "contains", "value2": "hello"}]}},
            {"id": "llmAgentflow_0", "name": "llmAgentflow", "label": "Answer", "inputs": {"llmMessages": [{"role": "system", "content": "Be kind"}], "llmModel": "chatOpenAI"}},
            {"id": "directReplyAgentflow_0", "name": "directReplyAgentflow", "label": "Reply", "inputs": {"directReplyMessage": "<p>No</p>"}},
        ],
        "edges": [
            {"source": "startAgentflow_0", "target": "conditionAgentflow_0"},
            {"source": "conditionAgentflow_0", "target": "llmAgentflow_0", "output": 0},
            {"source": "conditionAgentflow_0", "target": "directReplyAgentflow_0", "output": 1},
        ],
    });
    let mut body = generate(&[wrong.clone(), right]);
    let g = a.ok(Method::POST, URL, body.clone()).await;
    assert_eq!(g["issues"], json!([]), "{g}");
    assert_eq!(g["nodes"].as_array().unwrap().len(), 4);
    assert_eq!(g["edges"].as_array().unwrap().len(), 3);
    let find = |id: &str| {
        g["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|n| n["id"] == id)
            .unwrap()
            .clone()
    };
    let llm = find("llmAgentflow_0");
    // The model is the one of the dialog, not the one that the answer names.
    assert_eq!(llm["data"]["inputs"]["llmModel"], "vibeflowMockChat");
    assert_eq!(llm["data"]["inputs"]["llmModelConfig"]["temperature"], 0.2);
    assert!(llm["position"]["x"].as_f64() > find("startAgentflow_0")["position"]["x"].as_f64());
    assert!(
        find("startAgentflow_0")["data"]["inputs"]
            .get("invented")
            .is_none()
    );

    let mut data = json!({"nodes": g["nodes"], "edges": g["edges"]});
    for n in data["nodes"].as_array_mut().unwrap() {
        if n["id"] == "llmAgentflow_0" {
            n["data"]["inputs"]["llmModelConfig"] = json!({"mockReply": "salut"});
        }
    }
    let id = a.flow(data).await;
    let run = format!("/internal-prediction/{id}");
    for (q, want) in [("hello you", "salut"), ("bye", "No")] {
        let r = a.ok(Method::POST, &run, json!({"question": q})).await;
        assert!(r["text"].as_str().unwrap().contains(want), "{r}");
    }

    // Never a correct answer: the error holds what the model said.
    body = generate(&[json!("I cannot do that")]);
    let g = a.ok(Method::POST, URL, body).await;
    assert_eq!(g["error"], "Failed to validate response format");
    assert_eq!(g["rawResponse"], "I cannot do that");
}

#[tokio::test]
async fn generated_agents_receive_their_tools() {
    let a = App::new().await;
    let flow = json!({
        "nodes": [
            {"id": "startAgentflow_0", "name": "startAgentflow", "label": "Start", "inputs": {"startInputType": "chatInput"}},
            {"id": "agentAgentflow_0", "name": "agentAgentflow", "label": "Worker", "inputs": {"agentMessages": [{"role": "system", "content": "Work"}]}},
        ],
        "edges": [{"source": "startAgentflow_0", "target": "agentAgentflow_0"}],
        // The simulated model gives the same answer to the question about the tools.
        "agentAgentflow_0": ["calculator", "bashTool", "unknownTool"],
    });
    let g = a
        .ok(
            Method::POST,
            "/agentflowv2-generator/generate",
            generate(&[flow]),
        )
        .await;
    let tools = &g["nodes"][1]["data"]["inputs"]["agentTools"];
    assert_eq!(tools.as_array().map(Vec::len), Some(2), "{g}");
    assert_eq!(tools[0]["agentSelectedToolRequiresHumanInput"], false);
    // The shell always asks before it acts.
    assert_eq!(tools[1]["agentSelectedTool"], "bashTool");
    assert_eq!(tools[1]["agentSelectedToolRequiresHumanInput"], true);
}

fn image_chat() -> Value {
    let mut f = chat_flow("", 0, chat_start());
    f["nodes"][1]["data"]["inputs"]["llmModelConfig"] =
        json!({"allowImageUploads": true, "streaming": true});
    f
}

const PNG: &[u8] = b"\x89PNG\r\n\x1a\n-not-really-a-picture-";

fn data_url(mime: &str, bytes: &[u8]) -> String {
    use base64::Engine;
    let b = base64::engine::general_purpose::STANDARD.encode(bytes);
    format!("data:{mime};base64,{b}")
}

#[tokio::test]
async fn images_go_to_the_model_and_stay_with_the_conversation() {
    let a = App::new().await;
    let (blind, id) = (
        a.flow(chat_flow("ok", 0, chat_start())).await,
        a.flow(image_chat()).await,
    );
    let caps = a.get(&format!("/chatflows-uploads/{id}")).await;
    assert_eq!(caps["isImageUploadAllowed"], true);
    assert_eq!(caps["imgUploadSizeAndTypes"][0]["maxUploadSize"], 5);
    let none = a.get(&format!("/chatflows-uploads/{blind}")).await;
    assert_eq!(none["isImageUploadAllowed"], false);

    let send = async |flow: &str, q: &str, uploads: Value| {
        let b = json!({"question": q, "chatId": "c/1", "uploads": uploads});
        let path = format!("/internal-prediction/{flow}");
        a.req(Method::POST, &path, b).await
    };
    let png = |name: &str, mime: &str| json!({"name": name, "type": "file", "mime": mime, "data": data_url(mime, PNG)});
    let sent = data_url("", PNG).len() - "data:;base64,".len();

    // Refused: by the flow, by the content of the file, or because the address is local.
    let r = send(&blind, "x", json!([png("a.png", "image/png")])).await;
    assert!(
        r.status == 400 && r.text.contains("Allow Image Uploads"),
        "{}",
        r.text
    );
    for bad in [
        png("a.jpg", "image/jpeg"),
        json!({"name": "a.png", "type": "file", "mime": "image/png", "data": data_url("image/png", b"<script>")}),
        json!({"name": "a.png", "type": "url", "mime": "image/png", "data": "file:///c:/a.png"}),
    ] {
        // The correct image before it is not stored either.
        let r = send(&id, "x", json!([png("ok.png", "image/png"), bad])).await;
        assert_eq!(r.status, 400, "{}", r.text);
    }
    let stored = || {
        let names = walk(a.dir.path()).into_iter();
        names
            .filter(|p| p.to_string_lossy().ends_with(".png"))
            .count()
    };
    assert_eq!(stored(), 0);

    let r = send(&id, "look", json!([png("a.png", "image/png")])).await;
    assert_eq!(r.status, 200, "{}", r.text);
    let v = r.json();
    assert_eq!(v["text"], format!("Echo: look [images: image/png {sent}]"));
    assert_eq!(
        v["fileUploads"],
        json!([{"name": "a.png", "type": "stored-file", "mime": "image/png"}])
    );
    // Neither the answer, the messages nor the traces hold the content.
    let messages = a.get(&format!("/chatmessage/{id}")).await.to_string();
    for t in [&r.text, &messages] {
        assert!(t.contains("a.png") && !t.contains("iVBOR"), "{t}");
    }
    let f = format!("/get-upload-file?chatflowId={id}&chatId=c%2F1&fileName=a.png");
    let f = a.req(Method::GET, &f, Value::Null).await;
    assert_eq!(f.headers[header::CONTENT_TYPE], "image/png");

    // The model still sees it at the next question, with one given by its address.
    let remote = json!([{"name": "b", "type": "url", "data": "https://example.com/b.png"}]);
    let v = send(&id, "again", remote).await.json();
    assert_eq!(
        v["text"],
        format!("Echo: again [images: image/png {sent}, https://example.com/b.png]")
    );
}

#[tokio::test]
async fn the_chatbot_accepts_images() {
    let a = App::new().await;
    let id = a.flow(image_chat()).await;
    let s = a.ok(Method::POST, "/chatbot/sessions", json!({})).await;
    let session = format!("/chatbot/sessions/{}", s["id"].as_str().unwrap());
    let path = format!("{session}/attachments");
    let attach = async |name: &str, mime: &str, bytes: &[u8]| {
        let mut form = format!("--B\r\nContent-Disposition: form-data; name=\"files\"; filename=\"{name}\"\r\nContent-Type: {mime}\r\n\r\n").into_bytes();
        form.extend_from_slice(bytes);
        form.extend_from_slice(b"\r\n--B--\r\n");
        let req = Request::post(format!("/api/v1{path}"))
            .header("x-request-from", "internal")
            .header(header::HOST, "127.0.0.1:3011")
            .header(header::COOKIE, &a.cookies)
            .header(header::CONTENT_TYPE, "multipart/form-data; boundary=B")
            .body(Body::from(form))
            .unwrap();
        call(&a.router, req).await
    };
    assert_eq!(attach("a.png", "image/png", b"text").await.status, 400);
    let image = attach("a.png", "image/png", PNG).await.json()[0].clone();
    let text = attach("a.txt", "text/plain", b"hello").await.json()[0].clone();
    let ask = async |file: &Value, flow: &str| {
        let b = json!({"text": "look", "agentflowId": flow, "attachmentIds": [file["id"]]});
        a.req(Method::POST, &format!("{session}/messages"), b).await
    };
    // This workflow takes images only, the other one takes nothing.
    let r = ask(&text, &id).await;
    assert!(
        r.status == 400 && r.text.contains("not supported by this workflow: a.txt"),
        "{}",
        r.text
    );
    let blind = a.flow(chat_flow("ok", 0, chat_start())).await;
    assert_eq!(ask(&image, &blind).await.status, 400);

    let r = ask(&image, &id).await;
    assert_eq!(r.status, 201, "{}", r.text);
    let exec = r.json()["executionId"].as_str().unwrap().to_string();
    let stream = format!("/chatbot/executions/{exec}/stream");
    a.req(Method::GET, &stream, Value::Null).await;
    let m = a.get(&format!("{session}/messages")).await;
    let answer = m["data"][1]["content"].as_str().unwrap();
    assert!(answer.contains("[images: image/png "), "{answer}");

    // Like a picture of the page: the session, without the header of the interface.
    let get = async |path: &str, cookies: &str| {
        let req = Request::get(format!("/api/v1{path}"))
            .header(header::HOST, "127.0.0.1:3011")
            .header(header::COOKIE, cookies)
            .body(Body::empty())
            .unwrap();
        call(&a.router, req).await
    };
    let file = format!("{path}/{}", image["id"].as_str().unwrap());
    let r = get(&file, &a.cookies).await;
    assert_eq!(r.status, 200, "{}", r.text);
    assert_eq!(r.headers[header::CONTENT_TYPE], "image/png");
    let r = get(
        &format!("{path}/{}", text["id"].as_str().unwrap()),
        &a.cookies,
    )
    .await;
    assert_eq!(r.headers[header::CONTENT_TYPE], "application/octet-stream");
    let away = format!("{path}/..%2F..%2Fx");
    assert_eq!(get(&away, &a.cookies).await.status, 404);
    assert_eq!(get(&file, "").await.status, 401);
    // The other routes still need the header.
    let messages = format!("{session}/messages");
    assert_eq!(get(&messages, &a.cookies).await.status, 401);
}

/// PDF document with one line of text on each page.
pub fn pdf(pages: &[&str]) -> Vec<u8> {
    let kids: Vec<String> = (0..pages.len())
        .map(|i| format!("{} 0 R", 4 + i * 2))
        .collect();
    let mut objects = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        format!(
            "<< /Type /Pages /Count {} /Kids [{}] >>",
            pages.len(),
            kids.join(" ")
        ),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>".into(),
    ];
    for (i, l) in pages.iter().enumerate() {
        objects.push(format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 300] /Resources << /Font << /F1 3 0 R >> >> /Contents {} 0 R >>", 5 + i * 2));
        let t = format!("BT /F1 12 Tf 20 200 Td ({l}) Tj ET");
        objects.push(format!("<< /Length {} >>\nstream\n{t}\nendstream", t.len()));
    }
    let (mut out, mut table) = ("%PDF-1.4\n".to_string(), String::new());
    for (i, o) in objects.iter().enumerate() {
        table += &format!("{:010} 00000 n \n", out.len());
        out += &format!("{} 0 obj\n{o}\nendobj\n", i + 1);
    }
    let (start, n) = (out.len(), objects.len() + 1);
    out += &format!(
        "xref\n0 {n}\n0000000000 65535 f \n{table}trailer\n<< /Size {n} /Root 1 0 R >>\nstartxref\n{start}\n%%EOF"
    );
    out.into_bytes()
}

fn zipped(parts: &[(&str, &str)]) -> Vec<u8> {
    use std::io::Write;
    let mut z = zip::ZipWriter::new(std::io::Cursor::new(vec![]));
    for (name, xml) in parts {
        z.start_file(*name, zip::write::SimpleFileOptions::default())
            .unwrap();
        z.write_all(xml.as_bytes()).unwrap();
    }
    z.finish().unwrap().into_inner()
}

fn docx(text: &str) -> Vec<u8> {
    let xml = format!(
        "<w:document xmlns:w=\"x\"><w:body><w:p><w:r><w:t>{text}</w:t></w:r></w:p></w:body></w:document>"
    );
    zipped(&[("word/document.xml", &xml)])
}

const LINKS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

/// Workbook of one sheet « Stock » with two rows.
fn xlsx(item: &str, count: u32) -> Vec<u8> {
    let text = |at: &str, t: &str| format!("<c r=\"{at}\" t=\"inlineStr\"><is><t>{t}</t></is></c>");
    let sheet = format!(
        "<worksheet><sheetData><row r=\"1\">{}{}</row><row r=\"2\">{}<c r=\"B2\"><v>{count}</v></c></row></sheetData></worksheet>",
        text("A1", "Item"),
        text("B1", "Count"),
        text("A2", item)
    );
    zipped(&[
        (
            "_rels/.rels",
            &format!(
                "<Relationships><Relationship Id=\"r1\" Type=\"{LINKS}/officeDocument\" Target=\"xl/workbook.xml\"/></Relationships>"
            ),
        ),
        (
            "xl/workbook.xml",
            &format!(
                "<workbook xmlns:r=\"{LINKS}\"><sheets><sheet name=\"Stock\" sheetId=\"1\" r:id=\"r1\"/></sheets></workbook>"
            ),
        ),
        (
            "xl/_rels/workbook.xml.rels",
            &format!(
                "<Relationships><Relationship Id=\"r1\" Type=\"{LINKS}/worksheet\" Target=\"worksheets/s.xml\"/></Relationships>"
            ),
        ),
        ("xl/worksheets/s.xml", &sheet),
    ])
}

/// Presentation of one slide.
fn pptx(title: &str, body: &str) -> Vec<u8> {
    let slide = format!(
        "<p:sld xmlns:p=\"p\" xmlns:a=\"a\"><p:sp><p:ph type=\"title\"/><p:txBody><a:p><a:r><a:t>{title}</a:t></a:r></a:p></p:txBody></p:sp><p:sp><p:txBody><a:p><a:r><a:t>{body}</a:t></a:r></a:p></p:txBody></p:sp></p:sld>"
    );
    zipped(&[
        (
            "ppt/presentation.xml",
            &format!(
                "<p:presentation xmlns:p=\"p\" xmlns:r=\"{LINKS}\"><p:sldIdLst><p:sldId id=\"256\" r:id=\"r1\"/></p:sldIdLst></p:presentation>"
            ),
        ),
        (
            "ppt/_rels/presentation.xml.rels",
            "<Relationships><Relationship Id=\"r1\" Type=\"x/slide\" Target=\"slides/slide1.xml\"/></Relationships>",
        ),
        ("ppt/slides/slide1.xml", &slide),
    ])
}

/// PDF document whose only page is the picture of a scan, in grey without compression.
pub fn scanned() -> Vec<u8> {
    let picture = [vec![200u8; 150], vec![30u8; 150]].concat().repeat(300);
    let mut stream = format!("<< /Type /XObject /Subtype /Image /Width 300 /Height 300 /ColorSpace /DeviceGray /BitsPerComponent 8 /Length {} >>\nstream\n", picture.len()).into_bytes();
    stream.extend_from_slice(&picture);
    stream.extend_from_slice(b"\nendstream");
    let draw = "q 300 0 0 300 0 0 cm /Im1 Do Q";
    let objects: Vec<Vec<u8>> = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Count 1 /Kids [3 0 R] >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 300] /Resources << /XObject << /Im1 5 0 R >> >> /Contents 4 0 R >>".to_vec(),
        format!("<< /Length {} >>\nstream\n{draw}\nendstream", draw.len()).into_bytes(),
        stream,
    ];
    let (mut out, mut table) = (b"%PDF-1.4\n".to_vec(), String::new());
    for (i, o) in objects.iter().enumerate() {
        table += &format!("{:010} 00000 n \n", out.len());
        out.extend_from_slice(format!("{} 0 obj\n", i + 1).as_bytes());
        out.extend_from_slice(o);
        out.extend_from_slice(b"\nendobj\n");
    }
    let start = out.len();
    out.extend_from_slice(format!("xref\n0 6\n0000000000 65535 f \n{table}trailer\n<< /Size 6 /Root 1 0 R >>\nstartxref\n{start}\n%%EOF").as_bytes());
    out
}

/// Sends one file in a form, with or without the session.
async fn send_file(
    a: &App,
    path: &str,
    cookies: &str,
    name: &str,
    mime: &str,
    bytes: &[u8],
) -> Resp {
    let mut form = format!("--B\r\nContent-Disposition: form-data; name=\"files\"; filename=\"{name}\"\r\nContent-Type: {mime}\r\n\r\n").into_bytes();
    form.extend_from_slice(bytes);
    form.extend_from_slice(b"\r\n--B--\r\n");
    let mut req = Request::post(format!("/api/v1{path}"))
        .header(header::HOST, "127.0.0.1:3011")
        .header(header::CONTENT_TYPE, "multipart/form-data; boundary=B");
    if !cookies.is_empty() {
        req = req
            .header("x-request-from", "internal")
            .header(header::COOKIE, cookies);
    }
    call(&a.router, req.body(Body::from(form)).unwrap()).await
}

const PDF: &str = "application/pdf";

async fn file_flow(a: &App, types: &str) -> String {
    let id = a.flow(chat_flow("", 0, chat_start())).await;
    let c =
        json!({"fullFileUpload": {"status": true, "allowedUploadFileTypes": types}}).to_string();
    a.ok(
        Method::PUT,
        &format!("/chatflows/{id}"),
        json!({"chatbotConfig": c}),
    )
    .await;
    id
}

#[tokio::test]
async fn documents_are_read_and_stay_known() {
    let a = App::new().await;
    let id = file_flow(&a, "").await;
    let caps = a.get(&format!("/chatflows-uploads/{id}")).await;
    assert_eq!(caps["fileUploadSizeAndTypes"][0]["fileTypes"][0], ".pdf");
    let send = async |flow: &str, chat: &str, q: &str, uploads: Value| {
        let b = json!({"question": q, "chatId": chat, "uploads": uploads});
        a.req(Method::POST, &format!("/internal-prediction/{flow}"), b)
            .await
    };
    let up = |name: &str, mime: &str, b: &[u8]| json!({"name": name, "type": "file:full", "mime": mime, "data": data_url(mime, b), "text": "invented"});

    // Refused: damaged, empty of text, or of another type.
    let damaged = up("a.pdf", PDF, b"%PDF-1.4 oops");
    let fake = up("a.pdf", PDF, b"hello");
    let scanned = up("scan.pdf", PDF, &pdf(&[""]));
    for (bad, why) in [
        (damaged, "a.pdf"),
        (fake, "not a PDF document"),
        (scanned, "neither text nor pictures"),
        (up("a.xlsx", "", b"PK\x03\x04\0"), "a.xlsx"),
    ] {
        let r = send(&id, "c0", "x", json!([bad])).await;
        assert!(r.status == 400 && r.text.contains(why), "{why}: {}", r.text);
    }

    let plan = pdf(&["The budget is 42 euros", "Second page"]);
    let word = docx("Signed by Ada");
    let both = json!([up("plan.pdf", PDF, &plan), up("memo.docx", "", &word)]);
    let r = send(&id, "c1", "How much?", both).await;
    assert_eq!(r.status, 200, "{}", r.text);
    let v = r.json();
    let answer = v["text"].as_str().unwrap();
    for t in [
        "<doc name='plan.pdf'>The budget is 42 euros",
        "Second page</doc>",
        "<doc name='memo.docx'>Signed by Ada</doc>",
        "How much?",
    ] {
        assert!(answer.contains(t), "{t}: {answer}");
    }
    assert!(!answer.contains("invented"));
    assert_eq!(
        v["fileUploads"][0],
        json!({"name": "plan.pdf", "type": "stored-file:full", "mime": PDF})
    );

    // The next question still gives both documents to the model, but the messages keep the names only.
    let v = send(&id, "c1", "And who signed?", json!([])).await.json();
    assert_eq!(v["text"], "Echo: And who signed?");
    let seen = v["agentFlowExecutedData"][1]["data"]["input"].to_string();
    assert!(
        seen.contains("42 euros") && seen.contains("Signed by Ada"),
        "{seen}"
    );
    let other = send(&id, "c2", "Hello", json!([])).await;
    assert!(!other.text.contains("42 euros"));
    let messages = a.get(&format!("/chatmessage/{id}?chatId=c1")).await;
    assert_eq!(messages[0]["content"], "How much?");

    let file = async |name: &str| {
        let q = format!("/get-upload-file?chatflowId={id}&chatId=c1&fileName={name}");
        a.req(Method::GET, &q, Value::Null).await
    };
    let r = file("plan.pdf").await;
    assert_eq!(
        (r.status.as_u16(), &r.headers[header::CONTENT_TYPE]),
        (200, &header::HeaderValue::from_static(PDF))
    );
    for hidden in [".text", ".text%2Fplan.pdf"] {
        assert_eq!(file(hidden).await.status, 400, "{hidden}");
    }
    let texts = || {
        walk(a.dir.path())
            .into_iter()
            .filter(|p| p.ends_with(".text/plan.pdf"))
            .count()
    };
    assert_eq!(texts(), 1);
    a.ok(
        Method::DELETE,
        &format!("/chatmessage/{id}?chatId=c1"),
        Value::Null,
    )
    .await;
    assert_eq!(texts(), 0);

    // Only the types chosen in the configuration.
    let only = file_flow(&a, PDF).await;
    let r = send(&only, "c", "x", json!([up("a.txt", "text/plain", b"hi")])).await;
    assert!(r.status == 400 && r.text.contains("a.txt"), "{}", r.text);
    assert_eq!(
        send(&only, "c", "x", json!([up("plan.pdf", PDF, &plan)]))
            .await
            .status,
        200
    );
}

#[tokio::test]
async fn workbooks_and_presentations_in_a_chat() {
    let a = App::new().await;
    let id = file_flow(&a, "").await;
    let up = |name: &str, b: &[u8]| json!({"name": name, "type": "file:full", "mime": "", "data": data_url("application/octet-stream", b)});
    let path = format!("/internal-prediction/{id}");
    let files = json!([
        up("stock.xlsx", &xlsx("Lamp", 12)),
        up("plan.pptx", &pptx("Goals", "Sell more"))
    ]);
    let b = json!({"question": "How many?", "chatId": "c1", "uploads": files});
    let v = a.ok(Method::POST, &path, b).await;
    let answer = v["text"].as_str().unwrap();
    for t in [
        "<doc name='stock.xlsx'>## Stock\n\n| Item | Count |\n| --- | --- |\n| Lamp | 12 |",
        "<doc name='plan.pptx'># Goals\n\nSell more</doc>",
    ] {
        assert!(answer.contains(t), "{t}: {answer}");
    }
    // Both are still known at the next question.
    let b = json!({"question": "Sure?", "chatId": "c1"});
    let v = a.ok(Method::POST, &path, b).await;
    let seen = v["agentFlowExecutedData"][1]["data"]["input"].to_string();
    assert!(
        seen.contains("| Lamp | 12 |") && seen.contains("Sell more"),
        "{seen}"
    );

    let sheets = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet";
    let only = file_flow(&a, sheets).await;
    let caps = a.get(&format!("/chatflows-uploads/{only}")).await;
    assert_eq!(
        caps["fileUploadSizeAndTypes"][0]["fileTypes"],
        json!([".xlsx", ".xlsm"])
    );
    let b = json!({"question": "x", "uploads": [up("plan.pptx", &pptx("a", "b"))]});
    let r = a
        .req(Method::POST, &format!("/internal-prediction/{only}"), b)
        .await;
    assert!(
        r.status == 400 && r.text.contains("plan.pptx"),
        "{}",
        r.text
    );
}

#[tokio::test]
async fn scanned_documents_go_to_the_model_as_pictures() {
    let a = App::new().await;
    let id = a.flow(image_chat()).await;
    let c = json!({"fullFileUpload": {"status": true, "allowedUploadFileTypes": ""}}).to_string();
    a.ok(
        Method::PUT,
        &format!("/chatflows/{id}"),
        json!({"chatbotConfig": c}),
    )
    .await;
    let scan = json!({"name": "scan.pdf", "type": "file:full", "mime": PDF, "data": data_url(PDF, &scanned())});
    let ask = async |flow: &str, q: &str, uploads: Value| {
        let b = json!({"question": q, "chatId": "c1", "uploads": uploads});
        a.req(Method::POST, &format!("/internal-prediction/{flow}"), b)
            .await
    };
    let r = ask(&id, "Read it", json!([scan])).await;
    assert_eq!(r.status, 200, "{}", r.text);
    let v = r.json();
    let answer = v["text"].as_str().unwrap();
    for t in [
        "<doc name='scan.pdf'>[Scanned pages 1: they are the pictures given with the message]</doc>",
        "[images: image/jpeg ",
    ] {
        assert!(answer.contains(t), "{t}: {answer}");
    }
    assert_eq!(
        v["fileUploads"],
        json!([
            {"name": "scan.pdf", "type": "stored-file:full", "mime": PDF},
            {"name": "scan - page 1.jpg", "type": "stored-file", "mime": "image/jpeg"},
        ])
    );
    // The page is still seen at the next question.
    let v = ask(&id, "Again", json!([])).await.json();
    assert!(
        v["text"].as_str().unwrap().contains("[images: image/jpeg "),
        "{v}"
    );

    // A model that does not read images cannot read it.
    let text_only = file_flow(&a, "").await;
    let r = ask(&text_only, "Read it", json!([scan])).await;
    assert!(
        r.status == 400 && r.text.contains("scan.pdf is a scanned document: enable"),
        "{}",
        r.text
    );
    let path = format!("/attachments/{text_only}/c2");
    let r = send_file(&a, &path, "", "scan.pdf", PDF, &scanned()).await;
    assert!(
        r.status == 400 && r.text.contains("is a scanned document"),
        "{}",
        r.text
    );
}

#[tokio::test]
async fn attachments_give_their_text_to_the_client() {
    let a = App::new().await;
    let id = file_flow(&a, "").await;
    let plan = pdf(&["The budget is 42 euros"]);
    let path = format!("/attachments/{id}/c1");
    let r = send_file(&a, &path, "", "plan.pdf", PDF, &plan).await;
    assert_eq!(r.status, 200, "{}", r.text);
    let f = r.json()[0].clone();
    assert_eq!(
        (&f["name"], &f["mimeType"], &f["size"]),
        (&json!("plan.pdf"), &json!(PDF), &json!(plan.len()))
    );
    let content = f["content"].as_str().unwrap();
    assert!(content.contains("42 euros"), "{content}");

    // The text comes back with the question: the file is recognised, not stored again.
    let ask = async |text: &str| {
        let b = json!({"question": "q", "chatId": "c1", "uploads": [{"name": "plan.pdf", "type": "file:full", "mime": PDF, "data": text}]});
        a.ok(Method::POST, &format!("/prediction/{id}"), b).await
    };
    let v = ask(content).await;
    assert!(v["text"].as_str().unwrap().contains("42 euros"), "{v}");
    assert_eq!(v["fileUploads"][0]["name"], "plan.pdf");
    // Another text is not presented as the content of this PDF.
    assert_eq!(ask("Other").await["fileUploads"][0]["name"], "plan.pdf.txt");

    let closed = a.flow(chat_flow("ok", 0, chat_start())).await;
    let r = send_file(
        &a,
        &format!("/attachments/{closed}/c1"),
        "",
        "a.txt",
        "text/plain",
        b"hi",
    )
    .await;
    assert!(
        r.status == 400 && r.text.contains("does not accept files"),
        "{}",
        r.text
    );
    let nowhere = format!("/attachments/{}/c1", vibeflow_core::new_id());
    assert_eq!(
        send_file(&a, &nowhere, "", "a.txt", "text/plain", b"hi")
            .await
            .status,
        404
    );
}

#[tokio::test]
async fn the_chatbot_reads_documents() {
    let a = App::new().await;
    let id = file_flow(&a, PDF).await;
    let s = a.ok(Method::POST, "/chatbot/sessions", json!({})).await;
    let session = format!("/chatbot/sessions/{}", s["id"].as_str().unwrap());
    let path = format!("{session}/attachments");
    let attach = async |name: &str, b: &[u8]| {
        send_file(&a, &path, &a.cookies, name, "application/octet-stream", b).await
    };
    // The reason comes at once, before the question is sent.
    let r = attach("scan.pdf", &pdf(&[""])).await;
    assert!(
        r.status == 400 && r.text.contains("neither text nor pictures"),
        "{}",
        r.text
    );
    let ask = async |file: &Value| {
        let b = json!({"text": "How much?", "agentflowId": id, "attachmentIds": [file["id"]]});
        a.req(Method::POST, &format!("{session}/messages"), b).await
    };
    let text = attach("a.txt", b"hello").await.json()[0].clone();
    assert_eq!(ask(&text).await.status, 400);

    let plan = attach("plan.pdf", &pdf(&["The budget is 42 euros"]))
        .await
        .json()[0]
        .clone();
    let r = ask(&plan).await;
    assert_eq!(r.status, 201, "{}", r.text);
    let exec = r.json()["executionId"].as_str().unwrap().to_string();
    a.req(
        Method::GET,
        &format!("/chatbot/executions/{exec}/stream"),
        Value::Null,
    )
    .await;
    let m = a.get(&format!("{session}/messages")).await;
    assert_eq!(m["data"][0]["content"], "How much?");
    let answer = m["data"][1]["content"].as_str().unwrap();
    assert!(
        answer.contains("<doc name='plan.pdf'>The budget is 42 euros</doc>"),
        "{answer}"
    );
}
