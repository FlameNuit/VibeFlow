//! Google Calendar, Drive, Docs and Sheets tools against a local fake service: no request leaves
//! this computer.

use crate::{
    GOOGLE_CALENDAR, GOOGLE_DOCS, GOOGLE_DRIVE, GOOGLE_SHEETS, ToolEnv, action_catalog,
    action_tools,
};
use axum::Router;
use axum::extract::{Request, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use tokio_util::sync::CancellationToken;
use vibeflow_node_api::runtime::{Tool, ToolCallContext};

/// A request: method and path, query, body.
#[derive(Clone, Debug, Default)]
struct Call {
    to: String,
    query: BTreeMap<String, String>,
    kind: String,
    text: String,
}

impl Call {
    fn json(&self) -> Value {
        serde_json::from_str(&self.text).unwrap_or(Value::Null)
    }
    fn q(&self, k: &str) -> &str {
        self.query.get(k).map(String::as_str).unwrap_or("-")
    }
}

type Seen = Arc<Mutex<Vec<Call>>>;

async fn fake(State(seen): State<Seen>, req: Request) -> Response {
    let (p, body) = req.into_parts();
    let bytes = axum::body::to_bytes(body, 1 << 20).await.unwrap();
    assert_eq!(p.headers["authorization"], "Bearer very-secret");
    assert!(p.headers.get("prefer").is_none());
    let url = reqwest::Url::parse(&format!("http://x{}", p.uri)).unwrap();
    let call = Call {
        to: format!("{} {}", p.method, p.uri.path()),
        query: url.query_pairs().into_owned().collect(),
        kind: p
            .headers
            .get("content-type")
            .map(|v| v.to_str().unwrap().to_string())
            .unwrap_or_default(),
        text: String::from_utf8_lossy(&bytes).into(),
    };
    seen.lock().unwrap().push(call.clone());
    let j = |v: Value| axum::Json(v).into_response();
    let refused = |code: u16, m: &str, reason: &str| {
        let e = json!({"error": {"code": code, "message": m, "errors": [{"reason": reason}]}});
        (StatusCode::from_u16(code).unwrap(), axum::Json(e)).into_response()
    };
    let event = json!({"id": "e1", "status": "confirmed", "summary": "Point", "start": {"dateTime": "2026-01-15T10:00:00+01:00", "timeZone": "Europe/Paris"},
        "end": {"date": "2026-01-16"}, "organizer": {"email": "ada@example.com", "self": true},
        "attendees": [{"email": "bob@example.com", "displayName": "Bob", "responseStatus": "accepted"}], "etag": "noise"});
    let file = |id: &str, mime: &str| json!({"id": id, "name": format!("{id}.x"), "mimeType": mime, "size": "12", "parents": ["old"], "owners": [{"emailAddress": "ada@example.com"}], "shared": false});
    let native = |k: &str| format!("application/vnd.google-apps.{k}");
    let paragraph = |start: u64, text: &str| json!({"startIndex": start, "endIndex": start + text.len() as u64, "paragraph": {"elements": [{"textRun": {"content": text}}], "paragraphStyle": {"namedStyleType": "HEADING_1"}}});
    match call.to.as_str() {
        "GET /calendar/v3/calendars/primary"
        | "GET /calendar/v3/calendars/team%23x@example.com" => {
            j(json!({"id": "ada@example.com", "summary": "Ada", "timeZone": "Europe/Paris"}))
        }
        "GET /calendar/v3/calendars/primary/events" if call.q("pageToken") == "-" => {
            j(json!({"items": [event], "nextPageToken": "p2"}))
        }
        "GET /calendar/v3/calendars/closed" => refused(
            403,
            "Request had insufficient authentication scopes.",
            "insufficientPermissions",
        ),
        "GET /calendar/v3/calendars/busy" => refused(403, "Slow down", "rateLimitExceeded"),
        "GET /calendar/v3/users/me/calendarList" => {
            j(json!({"items": [{"id": "ada@example.com", "summary": "Ada", "primary": true}]}))
        }
        "GET /drive/v3/files" => j(json!({"files": [file("f1", "text/plain")]})),
        "GET /drive/v3/files/doc" => j(file("doc", &native("document"))),
        "GET /drive/v3/files/doc/export" => "# Titre\n\nTexte".into_response(),
        "GET /drive/v3/files/folder" => j(file("folder", &native("folder"))),
        "GET /drive/v3/files/pic" => j(file("pic", "image/png")),
        "GET /drive/v3/files/big" => {
            j(json!({"id": "big", "name": "big", "mimeType": "text/plain", "size": "99999999999"}))
        }
        "GET /drive/v3/files/txt" if call.q("alt") == "media" => "{\"a\": 1}".into_response(),
        "GET /drive/v3/files/txt" => j(file("txt", "application/json")),
        "GET /drive/v3/files/f1/permissions" => {
            j(json!({"permissions": [{"id": "9", "type": "user", "role": "owner"}]}))
        }
        "GET /v1/documents/d1" if call.q("includeTabsContent") == "true" => j(
            json!({"documentId": "d1", "title": "T", "tabs": [{"tabProperties": {"title": "Un"}, "documentTab": {"body": {"content": [paragraph(1, "a\n")]}},
            "childTabs": [{"tabProperties": {"title": "Deux"}, "documentTab": {"body": {"content": [paragraph(1, "b\n")]}}}]}]}),
        ),
        "GET /v1/documents/d1" => j(
            json!({"documentId": "d1", "title": "T", "body": {"content": [{"endIndex": 1, "sectionBreak": {}}, paragraph(1, "Titre\n"),
            {"startIndex": 7, "endIndex": 20, "table": {"tableRows": [{"tableCells": [{"content": [paragraph(9, "a\n")]}, {"content": [paragraph(12, "b\n")]}]}]}}]}}),
        ),
        "POST /v1/documents" => j(json!({"documentId": "new", "title": "T"})),
        "POST /v1/documents/new:batchUpdate" if call.text.contains("broken") => {
            refused(400, "The image cannot be read.", "badRequest")
        }
        "POST /v1/documents/d1:batchUpdate" => {
            j(json!({"replies": [{"replaceAllText": {"occurrencesChanged": 2}}]}))
        }
        t if t.starts_with("GET /v4/spreadsheets/s1/values") => {
            j(json!({"range": "A1:B1", "values": [["a", "b"]]}))
        }
        t if t == "GET /v4/spreadsheets/s1" || t == "POST /v4/spreadsheets" => j(
            json!({"spreadsheetId": "s1", "spreadsheetUrl": "u", "properties": {"title": "Budget"}, "sheets": [{"properties": {"sheetId": 0, "title": "Mai", "gridProperties": {"rowCount": 10, "columnCount": 2}},
            "data": [{"startRow": 2, "rowData": [{"values": [{"formattedValue": "12 €"}, {}]}, {}]}]}]}),
        ),
        t if t.starts_with("DELETE") || t.ends_with("/clear") => {
            StatusCode::NO_CONTENT.into_response()
        }
        t if t.contains("/events") && !t.starts_with("GET") => j(event),
        t if t.contains("/calendar/v3/calendars") && t.starts_with("GET") => {
            j(json!({"items": [event]}))
        }
        _ => j(json!({"id": "made", "name": "n"})),
    }
}

async fn start() -> (Arc<ToolEnv>, Seen) {
    let seen = Seen::default();
    let app = Router::new().fallback(fake).with_state(seen.clone());
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut env = ToolEnv::new(".".into());
    env.google_api = Some(format!("http://{}/", l.local_addr().unwrap()));
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    (Arc::new(env), seen)
}

fn ctx() -> ToolCallContext {
    ToolCallContext {
        chat_id: "c".into(),
        session_id: "s".into(),
        flow_id: "f".into(),
        input: String::new(),
        state: Default::default(),
        project_dir: None,
        cancel: CancellationToken::new(),
        artifacts: Default::default(),
        sink: std::sync::Arc::new(vibeflow_node_api::runtime::NullSink),
    }
}

fn map(v: Value) -> Map<String, Value> {
    v.as_object().cloned().unwrap()
}

/// Tool of one action. `list`: input that holds it, `<type>Actions` or `actions`.
fn tool(env: &Arc<ToolEnv>, node: &str, list: &str, action: &str, more: Value) -> Arc<dyn Tool> {
    let kind = list.trim_end_matches("Actions");
    let mut c = map(json!({
        "calendarType": kind, "driveType": kind, "sheetsType": kind, list: format!("[\"{action}\"]"),
    }));
    c.extend(map(more));
    let secret = map(json!({"access_token": "very-secret"}));
    let t = action_tools(node, env, &c, &secret).unwrap().unwrap();
    assert_eq!(t.len(), 1);
    t[0].clone()
}

async fn ok(t: &Arc<dyn Tool>, args: Value) -> Value {
    let r = t.call(args, &ctx()).await.unwrap();
    assert!(!r.contains("noise") && !r.contains("very-secret"), "{r}");
    serde_json::from_str(&r).unwrap()
}

async fn err(t: &Arc<dyn Tool>, args: Value) -> String {
    let e = t.call(args, &ctx()).await.unwrap_err().to_string();
    assert!(!e.contains("very-secret"), "{e}");
    e
}

fn last(seen: &Seen) -> Call {
    seen.lock().unwrap().last().cloned().unwrap_or_default()
}

fn properties(t: &Arc<dyn Tool>) -> Map<String, Value> {
    map(t.schema()["properties"].clone())
}

#[tokio::test]
async fn calendar_events() {
    let (env, seen) = start().await;
    let event = |a: &str, more: Value| tool(&env, GOOGLE_CALENDAR, "eventActions", a, more);

    // Two pages, and hours without an offset read in the time zone of the calendar.
    let list = event("listEvents", json!({}));
    let v = ok(
        &list,
        json!({"timeMin": "2026-01-15T00:00:00", "timeMax": "2026-07-15T00:00:00Z", "query": "point"}),
    )
    .await;
    assert_eq!(v["count"], 2);
    assert_eq!(
        v["events"][0]["attendees"][0]["who"],
        "Bob <bob@example.com>"
    );
    let c = last(&seen);
    assert_eq!(c.q("timeMin"), "2026-01-15T00:00:00+01:00");
    assert_eq!(c.q("timeMax"), "2026-07-15T00:00:00Z");
    assert_eq!((c.q("q"), c.q("singleEvents")), ("point", "true"));
    assert_eq!((c.q("pageToken"), c.q("maxResults")), ("p2", "250"));
    let v = ok(&list, json!({"maxResults": 1})).await;
    assert_eq!(
        (v["count"].clone(), v["more"].clone()),
        (json!(1), json!(true))
    );
    // A switch on by default that is turned off on the node is a choice.
    let series = event("listEvents", json!({"singleEvents": false}));
    assert!(!properties(&series).contains_key("singleEvents"));
    let e = err(
        &series,
        json!({"orderBy": "startTime", "singleEvents": true}),
    )
    .await;
    assert!(e.contains("singleEvents"), "{e}");
    ok(&series, json!({})).await;
    assert_eq!(last(&seen).q("singleEvents"), "false");
    assert!(
        err(&list, json!({"timeMin": "demain"}))
            .await
            .contains("is not a date")
    );

    let new = event(
        "createEvent",
        json!({"calendarId": "team#x@example.com", "attendees": "Bob <bob@example.com>"}),
    );
    assert!(!properties(&new).contains_key("calendarId"));
    ok(&new, json!({"summary": "Point", "startDateTime": "2026-01-15T10:00", "endDateTime": "2026-01-15T11:00:00+01:00",
        "attendees": "eve@example.com", "recurrence": "FREQ=WEEKLY", "reminderMinutes": 0, "sendUpdates": "none"})).await;
    let c = last(&seen);
    assert_eq!(
        c.to,
        "POST /calendar/v3/calendars/team%23x@example.com/events"
    );
    assert_eq!(c.q("sendUpdates"), "none");
    assert_eq!(
        c.json(),
        json!({"summary": "Point", "start": {"dateTime": "2026-01-15T10:00:00", "timeZone": "Europe/Paris"},
            "end": {"dateTime": "2026-01-15T11:00:00+01:00", "timeZone": "Europe/Paris"},
            "attendees": [{"email": "bob@example.com", "displayName": "Bob"}], "recurrence": ["RRULE:FREQ=WEEKLY"],
            "reminders": {"useDefault": false, "overrides": [{"method": "popup", "minutes": 0}]}})
    );
    let count = seen.lock().unwrap().len();
    for (args, message) in [
        (json!({"summary": "x"}), "give startDateTime"),
        (
            json!({"summary": "x", "startDateTime": "2026-01-15T10:00"}),
            "both required",
        ),
        (json!({"startDate": "2026-01-15"}), "summary is required"),
    ] {
        let e = err(&new, args).await;
        assert!(e.contains(message), "{e}");
    }
    assert_eq!(seen.lock().unwrap().len(), count, "nothing was sent");
    ok(&new, json!({"summary": "Congé", "startDate": "2026-01-15"})).await;
    let b = last(&seen).json();
    assert_eq!(
        (b["start"].clone(), b["end"].clone()),
        (json!({"date": "2026-01-15"}), json!({"date": "2026-01-16"}))
    );

    let change = event("updateEvent", json!({}));
    ok(
        &change,
        json!({"eventId": "e1", "allDay": true, "startDateTime": "2026-02-01T10:00:00"}),
    )
    .await;
    let c = last(&seen);
    assert_eq!(c.to, "PATCH /calendar/v3/calendars/primary/events/e1");
    assert_eq!(c.q("sendUpdates"), "all");
    assert_eq!(
        c.json()["start"],
        json!({"date": "2026-02-01", "dateTime": null, "timeZone": null})
    );
    assert!(c.json().get("attendees").is_none());
    assert!(
        err(&change, json!({"eventId": "e1"}))
            .await
            .contains("at least one")
    );
    assert!(
        err(&change, json!({"eventId": "..", "summary": "x"}))
            .await
            .contains("not an identifier")
    );

    ok(
        &event("quickAddEvent", json!({})),
        json!({"quickAddText": "Déjeuner & café à 12h"}),
    )
    .await;
    let c = last(&seen);
    assert_eq!(c.to, "POST /calendar/v3/calendars/primary/events/quickAdd");
    assert_eq!(c.q("text"), "Déjeuner & café à 12h");
    ok(&event("deleteEvent", json!({})), json!({"eventId": "a/b"})).await;
    assert_eq!(
        last(&seen).to,
        "DELETE /calendar/v3/calendars/primary/events/a%2Fb"
    );
}

#[tokio::test]
async fn calendars_and_availability() {
    let (env, seen) = start().await;
    let calendar = |a: &str, more: Value| tool(&env, GOOGLE_CALENDAR, "calendarActions", a, more);
    let v = ok(
        &calendar("listCalendars", json!({"minAccessRole": "writer"})),
        json!({"showHidden": true}),
    )
    .await;
    assert_eq!(v["calendars"][0]["primary"], true);
    let c = last(&seen);
    assert_eq!(
        (c.q("minAccessRole"), c.q("showHidden")),
        ("writer", "true")
    );
    let t = calendar(
        "updateCalendar",
        json!({"calendarSummary": "Équipe", "summary": "of an event"}),
    );
    ok(&t, json!({"calendarId": "c1", "timeZone": "Europe/Paris"})).await;
    let c = last(&seen);
    assert_eq!(c.to, "PATCH /calendar/v3/calendars/c1");
    assert_eq!(
        c.json(),
        json!({"summary": "Équipe", "timeZone": "Europe/Paris"})
    );
    let read = calendar("getCalendar", json!({}));
    let e = err(&read, json!({"calendarId": "closed"})).await;
    assert!(
        e.contains("Google answered 403") && e.contains("lacks a permission"),
        "{e}"
    );
    let e = err(&read, json!({"calendarId": "busy"})).await;
    assert!(
        e.contains("Too many requests") && !e.contains("permission"),
        "{e}"
    );
    ok(
        &calendar("clearCalendar", json!({"calendarIdForCalendar": "primary"})),
        json!({}),
    )
    .await;
    assert_eq!(last(&seen).to, "POST /calendar/v3/calendars/primary/clear");

    let free = tool(
        &env,
        GOOGLE_CALENDAR,
        "freebusyActions",
        "queryFreebusy",
        json!({"freebusyTimeMin": "2026-07-01"}),
    );
    ok(&free, json!({"timeMax": "2026-07-02T08:00:00+02:00", "calendarIds": "primary, bob@example.com", "groupExpansionMax": 999})).await;
    assert_eq!(
        last(&seen).json(),
        json!({"timeMin": "2026-07-01T00:00:00+02:00", "timeMax": "2026-07-02T08:00:00+02:00",
            "items": [{"id": "primary"}, {"id": "bob@example.com"}], "groupExpansionMax": 100})
    );
}

#[tokio::test]
async fn drive_files() {
    let (env, seen) = start().await;
    let file = |a: &str, more: Value| tool(&env, GOOGLE_DRIVE, "fileActions", a, more);

    let list = file(
        "listFiles",
        json!({"maxResults": 5, "searchQuery": "of another action"}),
    );
    let v = ok(&list, json!({"includeItemsFromAllDrives": true})).await;
    assert_eq!(v["files"][0]["owners"], json!(["ada@example.com"]));
    let c = last(&seen);
    assert_eq!((c.q("q"), c.q("pageSize")), ("trashed = false", "5"));
    assert_eq!(
        (c.q("supportsAllDrives"), c.q("corpora")),
        ("true", "allDrives")
    );
    ok(
        &file("listFiles", json!({"fields": "files(id)"})),
        json!({"query": "trashed = true"}),
    )
    .await;
    let c = last(&seen);
    assert_eq!(
        (c.q("q"), c.q("fields")),
        ("trashed = true", "nextPageToken,files(id)")
    );
    let search = tool(
        &env,
        GOOGLE_DRIVE,
        "searchActions",
        "searchFiles",
        json!({}),
    );
    ok(
        &search,
        json!({"query": "name contains 'a' or name contains 'b'"}),
    )
    .await;
    let c = last(&seen);
    assert_eq!(
        c.q("q"),
        "(name contains 'a' or name contains 'b') and trashed = false"
    );
    assert_eq!(c.q("supportsAllDrives"), "-");

    // The address shown by the browser is accepted, any other text is not.
    let get = file("getFile", json!({}));
    for id in [
        "https://docs.google.com/document/d/doc/edit?tab=t.0#h",
        "https://drive.google.com/open?id=doc",
        " doc ",
    ] {
        assert_eq!(ok(&get, json!({"fileId": id})).await["id"], "doc", "{id}");
    }
    for id in ["a/../b", "https://example.com/", "x y"] {
        let e = err(&get, json!({"fileId": id})).await;
        assert!(e.contains("not an identifier"), "{e}");
    }

    let new = file(
        "createFile",
        json!({"parentFolderId": "https://drive.google.com/drive/folders/dir"}),
    );
    ok(
        &new,
        json!({"name": "notes.md", "content": "# é vibeflow\n", "supportsAllDrives": true}),
    )
    .await;
    let c = last(&seen);
    assert_eq!(c.to, "POST /upload/drive/v3/files");
    assert_eq!(
        (c.q("uploadType"), c.q("supportsAllDrives")),
        ("multipart", "true")
    );
    assert_eq!(c.kind, "multipart/related; boundary=vibeflow-x");
    let parts: Vec<&str> = c.text.split("--vibeflow-x").collect();
    assert_eq!((parts.len(), parts[3]), (4, "--\r\n"));
    let meta: Value = serde_json::from_str(parts[1].split("\r\n\r\n").nth(1).unwrap()).unwrap();
    assert_eq!(
        meta,
        json!({"name": "notes.md", "mimeType": "text/markdown", "parents": ["dir"]})
    );
    assert_eq!(
        parts[2],
        "\r\nContent-Type: text/markdown; charset=UTF-8\r\n\r\n# é vibeflow\n\r\n"
    );
    ok(&new, json!({"name": "Plan", "content": "Texte", "mimeType": "application/vnd.google-apps.document"})).await;
    let c = last(&seen);
    assert!(
        c.text.contains("vnd.google-apps.document") && c.text.contains("Content-Type: text/plain;")
    );
    let e = err(
        &new,
        json!({"name": "a.pdf", "content": "x", "mimeType": "application/pdf"}),
    )
    .await;
    assert!(e.contains("cannot be saved as application/pdf"), "{e}");
    ok(&new, json!({"name": "vide.txt"})).await;
    assert_eq!(last(&seen).to, "POST /drive/v3/files");

    // The name of a created file must not rename another one.
    let change = file(
        "updateFile",
        json!({"fileName": "new.txt", "parentFolderId": "dir"}),
    );
    ok(
        &change,
        json!({"fileId": "txt", "parents": "here", "trashed": false}),
    )
    .await;
    let c = last(&seen);
    assert_eq!(c.to, "PATCH /drive/v3/files/txt");
    assert_eq!((c.q("addParents"), c.q("removeParents")), ("here", "old"));
    assert_eq!(c.json(), json!({"trashed": false}));
    assert!(
        err(&change, json!({"fileId": "txt"}))
            .await
            .contains("at least one")
    );
    ok(
        &file("copyFile", json!({"fileName": "Copie"})),
        json!({"fileId": "txt"}),
    )
    .await;
    assert_eq!(
        (last(&seen).to.as_str(), last(&seen).json()),
        ("POST /drive/v3/files/txt/copy", json!({"name": "Copie"}))
    );

    let read = file("downloadFile", json!({"acknowledgeAbuse": true}));
    assert_eq!(
        ok(&read, json!({"fileId": "doc"})).await["content"],
        "# Titre\n\nTexte"
    );
    assert_eq!(last(&seen).q("mimeType"), "text/markdown");
    assert_eq!(
        ok(&read, json!({"fileId": "txt"})).await["content"],
        "{\"a\": 1}"
    );
    assert_eq!(last(&seen).q("acknowledgeAbuse"), "true");
    for (id, message) in [
        ("folder", "list_folder_contents"),
        ("pic", "no text"),
        ("big", "too large"),
    ] {
        let e = err(&read, json!({"fileId": id})).await;
        assert!(e.contains(message), "{e}");
    }
}

#[tokio::test]
async fn drive_folders_and_sharing() {
    let (env, seen) = start().await;
    let folder = |a: &str| tool(&env, GOOGLE_DRIVE, "folderActions", a, json!({}));
    ok(
        &folder("listFolderContents"),
        json!({"folderId": "root", "orderBy": "name"}),
    )
    .await;
    let c = last(&seen);
    assert_eq!(
        (c.q("q"), c.q("orderBy")),
        ("('root' in parents) and trashed = false", "name")
    );
    ok(&folder("createFolder"), json!({"name": "2026"})).await;
    assert_eq!(
        last(&seen).json(),
        json!({"name": "2026", "mimeType": "application/vnd.google-apps.folder"})
    );
    let count = seen.lock().unwrap().len();
    let e = err(&folder("deleteFolder"), json!({"folderId": "root"})).await;
    assert!(
        e.contains("cannot be deleted") && seen.lock().unwrap().len() == count,
        "{e}"
    );
    ok(&folder("deleteFolder"), json!({"folderId": "f9"})).await;
    assert_eq!(last(&seen).to, "DELETE /drive/v3/files/f9");

    let share = |a: &str, more: Value| tool(&env, GOOGLE_DRIVE, "shareActions", a, more);
    let give = share(
        "shareFile",
        json!({"sendNotificationEmail": false, "shareType": "user"}),
    );
    assert!(!properties(&give).contains_key("sendNotificationEmail"));
    ok(&give, json!({"fileId": "f1", "role": "reader", "emailAddress": "bob@example.com", "emailMessage": "Voici", "sendNotificationEmail": true})).await;
    let c = last(&seen);
    assert_eq!(c.to, "POST /drive/v3/files/f1/permissions");
    assert_eq!(
        (c.q("sendNotificationEmail"), c.q("emailMessage")),
        ("false", "-")
    );
    assert_eq!(
        c.json(),
        json!({"role": "reader", "type": "user", "emailAddress": "bob@example.com"})
    );
    // Google wants these two for a new owner.
    ok(
        &give,
        json!({"fileId": "f1", "role": "owner", "emailAddress": "bob@example.com"}),
    )
    .await;
    let c = last(&seen);
    assert_eq!(
        (c.q("transferOwnership"), c.q("sendNotificationEmail")),
        ("true", "true")
    );
    let any = share("shareFile", json!({}));
    ok(
        &any,
        json!({"fileId": "f1", "role": "reader", "type": "anyone"}),
    )
    .await;
    assert_eq!(last(&seen).q("sendNotificationEmail"), "-");
    let e = err(
        &any,
        json!({"fileId": "f1", "role": "reader", "type": "domain"}),
    )
    .await;
    assert!(e.contains("domain is required"), "{e}");
    let v = ok(&share("getPermissions", json!({})), json!({"fileId": "f1"})).await;
    assert_eq!(v["permissions"][0]["id"], "9");
    ok(
        &share("removePermission", json!({"permissionId": "9"})),
        json!({"fileId": "f1"}),
    )
    .await;
    assert_eq!(last(&seen).to, "DELETE /drive/v3/files/f1/permissions/9");
}

#[tokio::test]
async fn documents() {
    let (env, seen) = start().await;
    let docs = |a: &str, more: Value| tool(&env, GOOGLE_DOCS, "actions", a, more);
    let sent = || last(&seen).json()["requests"].clone();

    let v = ok(&docs("getDocument", json!({})), json!({"documentId": "d1"})).await;
    assert_eq!(
        v["content"],
        json!([{"start": 1, "end": 7, "style": "HEADING_1", "text": "Titre"}, {"start": 7, "end": 20, "type": "table", "text": "a | b"}])
    );
    let text = docs("getTextContent", json!({}));
    assert_eq!(
        ok(&text, json!({"documentId": "d1"})).await["text"],
        "Titre\na | b"
    );
    let v = ok(
        &text,
        json!({"documentId": "d1", "includeTabsContent": true}),
    )
    .await;
    assert_eq!(
        v["tabs"],
        json!([{"title": "Un", "text": "a"}, {"title": "Deux", "text": "b"}])
    );

    // The last piece goes in first: the reader finds them in order.
    let v = ok(&docs("updateDocument", json!({"index": 5})), json!({"documentId": "d1", "text": "Bonjour", "index": 9,
        "imageUrl": "https://example.com/a.png", "rows": 2, "columns": 3, "replaceText": "a", "newText": ""})).await;
    assert_eq!(v["replaced"], 2);
    let at = json!({"index": 5});
    assert_eq!(
        sent(),
        json!([{"insertTable": {"rows": 2, "columns": 3, "location": at}}, {"insertInlineImage": {"uri": "https://example.com/a.png", "location": at}},
            {"insertText": {"text": "Bonjour", "location": at}},
            {"replaceAllText": {"containsText": {"text": "a", "matchCase": false}, "replaceText": ""}}])
    );
    let count = seen.lock().unwrap().len();
    let change = docs("updateDocument", json!({}));
    for (args, message) in [
        (json!({"documentId": "d1"}), "at least one"),
        (json!({"documentId": "d1", "rows": 2}), "rows and columns"),
        (
            json!({"documentId": "d1", "imageUrl": "file:///x"}),
            "public address",
        ),
    ] {
        let e = err(&change, args).await;
        assert!(e.contains(message), "{e}");
    }
    assert_eq!(seen.lock().unwrap().len(), count, "nothing was sent");
    ok(
        &docs("appendText", json!({})),
        json!({"documentId": "d1", "text": "\nFin"}),
    )
    .await;
    assert_eq!(
        sent(),
        json!([{"insertText": {"text": "\nFin", "endOfSegmentLocation": {}}}])
    );
    ok(
        &docs("createTable", json!({})),
        json!({"documentId": "d1", "rows": 1, "columns": 1}),
    )
    .await;
    assert_eq!(sent()[0]["insertTable"]["location"]["index"], 1);

    let new = docs("createDocument", json!({}));
    let v = ok(&new, json!({"title": "T"})).await;
    assert_eq!(v["url"], "https://docs.google.com/document/d/new/edit");
    assert_eq!(last(&seen).to, "POST /v1/documents");
    ok(&new, json!({"title": "T", "text": "x"})).await;
    assert_eq!(last(&seen).to, "POST /v1/documents/new:batchUpdate");
    let e = err(
        &new,
        json!({"title": "T", "imageUrl": "https://example.com/broken"}),
    )
    .await;
    assert!(
        e.contains("cannot be read") && e.contains("document new was created"),
        "{e}"
    );
}

#[tokio::test]
async fn spreadsheets() {
    let (env, seen) = start().await;
    let cells = |a: &str, more: Value| tool(&env, GOOGLE_SHEETS, "valuesActions", a, more);
    let range = "Ventes / 2026!A1:B2";

    ok(&cells("getValues", json!({"valueRenderOption": "FORMULA"})), json!({"spreadsheetId": "https://docs.google.com/spreadsheets/d/s1/edit#gid=0", "range": range})).await;
    let c = last(&seen);
    assert_eq!(
        c.to,
        "GET /v4/spreadsheets/s1/values/Ventes%20%2F%202026!A1:B2"
    );
    assert_eq!(
        (c.q("valueRenderOption"), c.q("majorDimension")),
        ("FORMULA", "ROWS")
    );
    ok(
        &cells("batchGetValues", json!({})),
        json!({"spreadsheetId": "s1", "ranges": "A1:B1,C1"}),
    )
    .await;
    assert_eq!(
        (last(&seen).to.as_str(), last(&seen).q("ranges")),
        ("GET /v4/spreadsheets/s1/values:batchGet", "C1")
    );

    ok(
        &cells("updateValues", json!({})),
        json!({"spreadsheetId": "s1", "range": "A1:B1", "values": "[[\"a\", 1]]"}),
    )
    .await;
    let c = last(&seen);
    assert_eq!(
        (c.to.as_str(), c.q("valueInputOption")),
        ("PUT /v4/spreadsheets/s1/values/A1:B1", "USER_ENTERED")
    );
    assert_eq!(
        c.json(),
        json!({"range": "A1:B1", "majorDimension": "ROWS", "values": [["a", 1]]})
    );
    let add = cells(
        "appendValues",
        json!({"insertDataOption": "INSERT_ROWS", "range": "Mai!A1"}),
    );
    ok(&add, json!({"spreadsheetId": "s1", "values": ["a", 1]})).await;
    let c = last(&seen);
    assert_eq!(
        (c.to.as_str(), c.q("insertDataOption")),
        (
            "POST /v4/spreadsheets/s1/values/Mai!A1:append",
            "INSERT_ROWS"
        )
    );
    assert_eq!(c.json()["values"], json!([["a", 1]]));
    let e = err(&add, json!({"spreadsheetId": "s1", "values": "a, 1"})).await;
    assert!(e.contains("not valid JSON"), "{e}");
    ok(
        &cells("clearValues", json!({})),
        json!({"spreadsheetId": "s1", "range": "A1"}),
    )
    .await;
    assert_eq!(last(&seen).to, "POST /v4/spreadsheets/s1/values/A1:clear");
    ok(
        &cells("batchUpdateValues", json!({"valueInputOption": "RAW"})),
        json!({"spreadsheetId": "s1", "values": [{"range": "A1", "values": [[1]]}]}),
    )
    .await;
    let c = last(&seen);
    assert_eq!(c.to, "POST /v4/spreadsheets/s1/values:batchUpdate");
    assert_eq!(
        c.json(),
        json!({"valueInputOption": "RAW", "data": [{"range": "A1", "majorDimension": "ROWS", "values": [[1]]}]})
    );
    ok(
        &cells("batchClearValues", json!({})),
        json!({"spreadsheetId": "s1", "ranges": "A1,B2"}),
    )
    .await;
    assert_eq!(last(&seen).json(), json!({"ranges": ["A1", "B2"]}));

    let sheet = |a: &str| tool(&env, GOOGLE_SHEETS, "spreadsheetActions", a, json!({}));
    ok(
        &sheet("createSpreadsheet"),
        json!({"title": "Budget", "sheetCount": 2}),
    )
    .await;
    let b = last(&seen).json();
    assert_eq!(
        (
            b["properties"].clone(),
            b["sheets"].as_array().unwrap().len()
        ),
        (json!({"title": "Budget"}), 2)
    );
    let v = ok(
        &sheet("getSpreadsheet"),
        json!({"spreadsheetId": "s1", "includeGridData": true}),
    )
    .await;
    let c = last(&seen);
    assert_eq!(
        c.q("fields").matches('(').count(),
        c.q("fields").matches(')').count()
    );
    assert!(c.q("fields").contains("formattedValue"));
    assert_eq!(v["sheets"][0]["rows"], 10);
    assert_eq!(
        v["sheets"][0]["data"],
        json!([{"firstRow": 3, "firstColumn": 1, "values": [["12 €", ""], []]}])
    );
    ok(
        &sheet("updateSpreadsheet"),
        json!({"spreadsheetId": "s1", "title": "B", "locale": "fr_FR"}),
    )
    .await;
    let r = last(&seen).json()["requests"][0]["updateSpreadsheetProperties"].clone();
    assert_eq!(
        r,
        json!({"properties": {"title": "B", "locale": "fr_FR"}, "fields": "title,locale"}).clone()
    );
}

#[test]
fn every_input_of_the_catalogue_fixes_an_argument() {
    let env = Arc::new(ToolEnv::new(".".into()));
    let catalog: Value =
        serde_json::from_str(include_str!("../../../../assets/nodes/catalog.json")).unwrap();
    let nodes = catalog["nodes"].as_array().unwrap();
    for (node, type_input, total) in [
        (GOOGLE_CALENDAR, "calendarType", 13),
        (GOOGLE_DRIVE, "driveType", 14),
        (GOOGLE_DOCS, "", 9),
        (GOOGLE_SHEETS, "sheetsType", 10),
    ] {
        assert_eq!(action_catalog(node, &env).unwrap().len(), total);
        let n = nodes.iter().find(|n| n["name"] == node).unwrap();
        let mut functions = 0;
        for i in n["inputs"].as_array().unwrap() {
            let name = i["name"].as_str().unwrap();
            if i["type"] == "multiOptions" {
                functions += i["options"].as_array().unwrap().len();
                continue;
            }
            let Some(show) = i["show"].as_object() else {
                continue;
            };
            let list = show
                .keys()
                .find(|k| k.to_lowercase().ends_with("actions"))
                .unwrap();
            for action in show[list].as_array().unwrap() {
                let shown = |more: Option<&str>| {
                    let mut c = map(json!({list: [action]}));
                    if !type_input.is_empty() {
                        c.insert(type_input.into(), show[type_input][0].clone());
                    }
                    if let Some(k) = more {
                        c.insert(k.into(), json!("1"));
                    }
                    let t = action_tools(node, &env, &c, &Map::new()).unwrap().unwrap();
                    properties(&t[0]).len()
                };
                assert_eq!(shown(Some(name)) + 1, shown(None), "{node} {name} {action}");
            }
        }
        assert_eq!(functions, total, "{node}");
    }
    // Without the setting, each service has its own address.
    for (node, base) in [
        (GOOGLE_CALENDAR, "https://www.googleapis.com/calendar/v3"),
        (GOOGLE_DRIVE, "https://www.googleapis.com/drive/v3"),
        (GOOGLE_DOCS, "https://docs.googleapis.com/v1"),
        (GOOGLE_SHEETS, "https://sheets.googleapis.com/v4"),
    ] {
        assert_eq!(
            (crate::account(node).unwrap().base)(&env, &Map::new()),
            base
        );
    }
}
