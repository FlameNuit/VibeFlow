//! Outlook and Teams tools against a local fake service: no request leaves this computer.

use crate::{OUTLOOK, TEAMS, ToolEnv, action_catalog, action_tools};
use axum::Router;
use axum::extract::{Request, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde_json::{Map, Value, json};
use std::sync::{Arc, Mutex};
use tokio_util::sync::CancellationToken;
use vibeflow_node_api::runtime::{Tool, ToolCallContext};

#[derive(Default)]
struct Seen {
    /// Method and path with its query, body.
    calls: Mutex<Vec<(String, Value)>>,
    base: Mutex<String>,
}

fn message(id: &str, date: &str) -> Value {
    json!({"id": id, "createdDateTime": date, "messageType": "message", "importance": "normal",
        "from": {"application": null, "user": {"id": "u1", "displayName": "Ada"}},
        "body": {"contentType": "html", "content": "<p>Bonjour <b>à tous</b></p>"},
        "attachments": [{"name": "plan.pdf"}], "reactions": [{"reactionType": "👍"}]})
}

async fn fake(State(seen): State<Arc<Seen>>, req: Request) -> Response {
    let (p, body) = req.into_parts();
    let bytes = axum::body::to_bytes(body, 1 << 20).await.unwrap();
    assert_eq!(p.headers["authorization"], "Bearer very-secret");
    seen.calls.lock().unwrap().push((
        format!("{} {}", p.method, p.uri),
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    ));
    let base = seen.base.lock().unwrap().clone();
    let j = |v: Value| axum::Json(v).into_response();
    let refused = |code: u16, m: &str| {
        (
            StatusCode::from_u16(code).unwrap(),
            [("retry-after", "7")],
            axum::Json(json!({"error": {"code": "x", "message": m}})),
        )
            .into_response()
    };
    let q = p.uri.query().unwrap_or("");
    let mail = json!({"id": "m1", "subject": "Plan", "from": {"emailAddress": {"name": "Ada", "address": "ada@example.com"}},
        "toRecipients": [{"emailAddress": {"name": "bob@example.com", "address": "bob@example.com"}}],
        "isRead": false, "body": {"contentType": "text", "content": "Bonjour\r\n"}, "bodyPreview": "Bon"});
    let event = json!({"id": "e1", "subject": "Standup", "start": {"dateTime": "2026-01-15T09:00:00.0000000", "timeZone": "UTC"},
        "location": {"displayName": "Room A"}, "isCancelled": false, "onlineMeeting": null,
        "attendees": [{"emailAddress": {"name": "Ada", "address": "ada@example.com"}, "status": {"response": "accepted"}}]});
    match (p.method.as_str(), p.uri.path()) {
        ("GET", "/me") => j(json!({"id": "me-1", "userPrincipalName": "me@example.com"})),
        ("GET", "/me/messages") if q.contains("skip") => j(json!({"value": [mail]})),
        ("GET", "/me/messages") => {
            j(json!({"value": [mail], "@odata.nextLink": format!("{base}/me/messages?skip=1")}))
        }
        ("GET", "/me/calendars") => j(
            json!({"value": [{"id": "c1", "name": "Work", "owner": {"name": "Me", "address": "me@example.com"}}],
            "@odata.nextLink": "http://elsewhere.example/steal"}),
        ),
        ("GET", "/me/messages/gone") => refused(404, "Not there"),
        ("GET", "/me/messages/old") => refused(401, "Expired"),
        ("GET", "/me/messages/busy") => refused(429, "Slow down"),
        ("GET", "/me/messages/closed") => refused(403, "Access is denied"),
        ("DELETE", "/chats/c1") => refused(403, "Forbidden"),
        ("GET", p) if p.starts_with("/me/messages/") => j(mail),
        ("GET", p) if p.ends_with("/calendarView") || p.ends_with("/events") => {
            j(json!({"value": [event]}))
        }
        (_, p) if p.starts_with("/me/events") => j(event),
        ("POST", "/me/sendMail") => StatusCode::ACCEPTED.into_response(),
        ("GET", "/me/chats") => j(json!({"value": [
            {"id": "c1", "lastMessagePreview": {"createdDateTime": "2026-01-03T00:00:00Z"}},
            {"id": "c2", "lastMessagePreview": {"createdDateTime": "2026-01-02T00:00:00Z"}},
            {"id": "c3", "lastMessagePreview": {"createdDateTime": "2025-01-01T00:00:00Z"}}]})),
        ("GET", "/chats/c1/messages") => j(json!({"value": [
            message("a", "2026-01-03T00:00:00Z"), message("b", "2025-12-01T00:00:00Z")]})),
        ("GET", "/chats/c2/messages") => {
            j(json!({"value": [message("c", "2026-01-02T00:00:00Z")]}))
        }
        ("GET", p) if p.ends_with("/members") => j(
            json!({"value": [{"id": "long==", "userId": "u1", "email": "Ada@example.com", "displayName": "Ada", "roles": []}]}),
        ),
        ("GET", p) if p.ends_with("/pinnedMessages") => {
            j(json!({"value": [{"id": "pin-1", "message": {"id": "77"}}]}))
        }
        ("GET", p) if p.ends_with("/channels") => {
            j(json!({"value": [{"id": "19:x", "displayName": "General"}, {"id": "19:y"}]}))
        }
        ("GET", p) if p.contains("/messages") => j(message("a", "2026-01-03T00:00:00Z")),
        ("POST", p) if p.ends_with("/messages") || p.ends_with("replyWithQuote") => {
            j(message("new", "2026-01-04T00:00:00Z"))
        }
        ("POST", p) if p.ends_with("/move") => j(json!({"id": "m2"})),
        ("POST", "/chats") => j(json!({"id": "c9", "chatType": "group"})),
        _ => StatusCode::NO_CONTENT.into_response(),
    }
}

async fn start() -> (Arc<ToolEnv>, Arc<Seen>) {
    let seen = Arc::new(Seen::default());
    let app = Router::new().fallback(fake).with_state(seen.clone());
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    *seen.base.lock().unwrap() = url.clone();
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    let mut env = ToolEnv::new(".".into());
    env.graph_api = url;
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

/// The only tool of one action. `kind` is `calendar`, `message`, `channel`, `chat` or `chatMessage`.
fn tool(env: &Arc<ToolEnv>, node: &str, kind: &str, action: &str, more: Value) -> Arc<dyn Tool> {
    let mut c = map(more);
    let input = if node == OUTLOOK {
        "outlookType"
    } else {
        "teamsType"
    };
    c.insert(input.into(), json!(kind));
    c.insert(format!("{kind}Actions"), json!(format!("[\"{action}\"]")));
    let secret = map(json!({"access_token": "very-secret"}));
    let mut t = action_tools(node, env, &c, &secret).unwrap().unwrap();
    assert_eq!(t.len(), 1);
    t.remove(0)
}

async fn ok(t: &Arc<dyn Tool>, args: Value) -> Value {
    let r = t.call(args, &ctx()).await.unwrap();
    assert!(!r.contains("very-secret"));
    serde_json::from_str(&r).unwrap()
}

async fn err(t: &Arc<dyn Tool>, args: Value) -> String {
    let e = t.call(args, &ctx()).await.unwrap_err().to_string();
    assert!(!e.contains("very-secret"), "{e}");
    e
}

fn last(seen: &Seen) -> (String, Value) {
    let (call, body) = seen.calls.lock().unwrap().last().cloned().unwrap();
    (urlencoded(&call), body)
}

/// Readable form of an address.
fn urlencoded(s: &str) -> String {
    [
        ("%24", "$"),
        ("%20", " "),
        ("%2C", ","),
        ("%3A", ":"),
        ("%27", "'"),
        ("%2F", "/"),
        ("%40", "@"),
    ]
    .iter()
    .fold(s.to_string(), |s, (a, b)| s.replace(a, b))
}

fn count(seen: &Seen) -> usize {
    seen.calls.lock().unwrap().len()
}

#[tokio::test]
async fn outlook_messages() {
    let (env, seen) = start().await;
    let t = |action: &str, more: Value| tool(&env, OUTLOOK, "message", action, more);

    // Two pages of the service make one answer.
    let v = ok(
        &t(
            "listMessages",
            json!({"filterListMessages": "isRead eq false"}),
        ),
        json!({}),
    )
    .await;
    assert_eq!(v["count"], 2);
    assert!(v.get("more").is_none());
    assert_eq!(v["messages"][0]["from"], "Ada <ada@example.com>");
    assert_eq!(v["messages"][0]["to"], json!(["bob@example.com"]));
    let first = urlencoded(&seen.calls.lock().unwrap()[0].0);
    assert!(
        first.ends_with("&$filter=isRead eq false&$top=50"),
        "{first}"
    );
    let v = ok(&t("listMessages", json!({})), json!({"maxResults": 1})).await;
    assert_eq!(
        (v["count"].clone(), v["more"].clone()),
        (json!(1), json!(true))
    );
    let v = ok(&t("getMessage", json!({})), json!({"messageId": "AAMk/=="})).await;
    assert_eq!(v["body"], "Bonjour");
    // An identifier stays in its place in the address.
    assert_eq!(
        seen.calls.lock().unwrap().last().unwrap().0,
        "GET /me/messages/AAMk%2F=="
    );

    // The node fixes the recipient; the model does not see it.
    let send = t(
        "sendMessage",
        json!({"toSendMessage": "Élise <boss@example.com>, x@example.com"}),
    );
    assert!(send.schema()["properties"].get("to").is_none());
    let v = ok(
        &send,
        json!({"to": "spy@example.com", "subject": "S", "body": "Un\nDeux"}),
    )
    .await;
    assert_eq!(v["sent"], true);
    let (call, body) = last(&seen);
    assert_eq!(call, "POST /me/sendMail");
    assert_eq!(
        body["message"],
        json!({"subject": "S", "body": {"contentType": "text", "content": "Un\nDeux"}, "toRecipients": [
            {"emailAddress": {"name": "Élise", "address": "boss@example.com"}}, {"emailAddress": {"address": "x@example.com"}}]})
    );
    ok(
        &t("createDraftMessage", json!({})),
        json!({"body": "<p>Hi</p>", "bcc": "b@example.com"}),
    )
    .await;
    let (call, body) = last(&seen);
    assert_eq!(call, "POST /me/messages");
    assert_eq!(body["body"]["contentType"], "html");
    assert_eq!(
        body["bccRecipients"][0]["emailAddress"]["address"],
        "b@example.com"
    );

    // A switch that is off lets the model choose.
    let read = t("updateMessage", json!({"isReadUpdateMessage": false}));
    ok(&read, json!({"messageId": "m1", "isRead": false})).await;
    assert_eq!(
        last(&seen),
        ("PATCH /me/messages/m1".into(), json!({"isRead": false}))
    );
    let read = t("updateMessage", json!({"isReadUpdateMessage": true}));
    assert_eq!(read.schema()["required"], json!(["messageId"]));

    let v = ok(
        &t("moveMessage", json!({})),
        json!({"messageId": "m1", "destinationFolderId": "archive"}),
    )
    .await;
    assert_eq!(v["id"], "m2");
    assert_eq!(
        last(&seen),
        (
            "POST /me/messages/m1/move".into(),
            json!({"destinationId": "archive"})
        )
    );
    ok(
        &t("replyMessage", json!({})),
        json!({"messageId": "m1", "replyBody": "OK"}),
    )
    .await;
    assert_eq!(
        last(&seen),
        (
            "POST /me/messages/m1/reply".into(),
            json!({"comment": "OK"})
        )
    );
    ok(
        &t(
            "forwardMessage",
            json!({"forwardToForwardMessage": "a@example.com"}),
        ),
        json!({"messageId": "m1"}),
    )
    .await;
    assert_eq!(
        last(&seen).1,
        json!({"comment": "", "toRecipients": [{"emailAddress": {"address": "a@example.com"}}]})
    );
    ok(&t("deleteMessage", json!({})), json!({"messageId": "m1"})).await;
    assert_eq!(last(&seen).0, "DELETE /me/messages/m1");
}

#[tokio::test]
async fn outlook_refusals_are_explained() {
    let (env, seen) = start().await;
    let get = tool(&env, OUTLOOK, "message", "getMessage", json!({}));
    for (id, text) in [
        ("gone", "404"),
        ("old", "Authenticate"),
        ("busy", "in 7 seconds"),
        ("closed", "permission"),
    ] {
        let e = err(&get, json!({"messageId": id})).await;
        assert!(e.contains(text), "{e}");
    }
    let n = count(&seen);
    for (args, text) in [
        (json!({}), "messageId is required"),
        (json!({"messageId": ".."}), "not an identifier"),
    ] {
        let e = err(&get, args).await;
        assert!(e.contains(text), "{e}");
    }
    let send = tool(&env, OUTLOOK, "message", "sendMessage", json!({}));
    assert!(
        err(&send, json!({"to": "Ada"}))
            .await
            .contains("not an email address")
    );
    assert_eq!(count(&seen), n, "nothing was sent");

    let none = Map::new();
    let e = |c: Value| match action_tools(OUTLOOK, &env, &map(c), &none).unwrap() {
        Err(e) => e.to_string(),
        Ok(_) => panic!("accepted"),
    };
    assert!(e(json!({})).contains("choose a type (calendar, message)"));
    assert!(e(json!({"outlookType": "message"})).contains("at least one action"));
    let t = action_tools(
        OUTLOOK,
        &env,
        &map(json!({"outlookType": "message", "messageActions": ["getMessage"]})),
        &none,
    );
    let e = err(&t.unwrap().unwrap()[0], json!({"messageId": "m1"})).await;
    assert!(e.contains("credential"), "{e}");
}

#[tokio::test]
async fn outlook_calendars_and_events() {
    let (env, seen) = start().await;
    let t = |action: &str, more: Value| tool(&env, OUTLOOK, "calendar", action, more);
    // The token never follows a link to another server.
    let v = ok(&t("listCalendars", json!({})), json!({})).await;
    assert_eq!(v["calendars"][0]["owner"], "Me <me@example.com>");
    assert_eq!((v["more"].clone(), count(&seen)), (json!(true), 1));

    let events = t("listEvents", json!({"calendarIdListEvents": "c1"}));
    let v = ok(
        &events,
        json!({"startDateTime": "2026-01-15T00:00:00+01:00", "endDateTime": "2026-01-16"}),
    )
    .await;
    assert_eq!(v["events"][0]["location"], "Room A");
    assert_eq!(v["events"][0]["attendees"][0]["response"], "accepted");
    let call = last(&seen).0;
    assert!(
        call.starts_with("GET /me/calendars/c1/calendarView?$select="),
        "{call}"
    );
    assert!(
        call.ends_with("&startDateTime=2026-01-14T23:00:00Z&endDateTime=2026-01-16T00:00:00Z&$orderby=start/dateTime&$top=50"),
        "{call}"
    );
    ok(
        &t("listEvents", json!({})),
        json!({"startDateTime": "2026-01-15T00:00:00Z"}),
    )
    .await;
    let call = last(&seen).0;
    assert!(call.starts_with("GET /me/events?"), "{call}");
    assert!(
        call.contains("$filter=start/dateTime ge '2026-01-15T00:00:00Z'"),
        "{call}"
    );

    let new = t(
        "createEvent",
        json!({"timeZoneCreateEvent": "Europe/Paris"}),
    );
    let hint = new.schema()["properties"]["startDateTime"]["description"].to_string();
    assert!(hint.contains("Europe/Paris"), "{hint}");
    ok(
        &new,
        json!({"subject": "Standup", "startDateTime": "2026-01-15T10:00:00", "endDateTime": "2026-01-15T10:15", "attendees": "ada@example.com"}),
    )
    .await;
    assert_eq!(
        last(&seen),
        (
            "POST /me/events".into(),
            json!({
            "subject": "Standup", "start": {"dateTime": "2026-01-15T10:00:00", "timeZone": "Europe/Paris"},
            "end": {"dateTime": "2026-01-15T10:15:00", "timeZone": "Europe/Paris"},
            "attendees": [{"emailAddress": {"address": "ada@example.com"}, "type": "required"}]})
        )
    );
    let change = t("updateEvent", json!({}));
    ok(&change, json!({"eventId": "e1", "subject": "New"})).await;
    assert_eq!(
        last(&seen),
        ("PATCH /me/events/e1".into(), json!({"subject": "New"}))
    );
    assert!(
        err(&change, json!({"eventId": "e1"}))
            .await
            .contains("at least one value")
    );
    assert!(
        err(&change, json!({"eventId": "e1", "startDateTime": "soon"}))
            .await
            .contains("not a date")
    );
}

#[tokio::test]
async fn teams_messages() {
    let (env, seen) = start().await;
    let t = |action: &str, more: Value| tool(&env, TEAMS, "chatMessage", action, more);
    // Values of the template « Workplace Chat ».
    let send = t(
        "sendMessage",
        json!({"chatChannelIdSendMessage": "19:general@thread.tacv2"}),
    );
    let v = ok(
        &send,
        json!({"teamId": "t1", "chatChannelId": "ABC", "messageBody": "Bonjour\nà tous"}),
    )
    .await;
    assert_eq!(v["body"], "Bonjour à tous");
    assert_eq!(
        (v["from"].clone(), v["attachments"].clone()),
        (json!("Ada"), json!(["plan.pdf"]))
    );
    assert_eq!(
        last(&seen),
        (
            "POST /teams/t1/channels/19:general@thread.tacv2/messages".into(),
            json!({"body": {"contentType": "text", "content": "Bonjour\nà tous"}})
        )
    );
    ok(
        &t("sendMessage", json!({"contentTypeSendMessage": "text"})),
        json!({"chatChannelId": "c1", "messageBody": "<b>x</b>"}),
    )
    .await;
    assert_eq!(
        last(&seen),
        (
            "POST /chats/c1/messages".into(),
            json!({"body": {"contentType": "text", "content": "<b>x</b>"}})
        )
    );
    ok(
        &t("updateMessage", json!({})),
        json!({"chatChannelId": "c1", "messageId": "77", "messageBody": "New"}),
    )
    .await;
    assert_eq!(
        last(&seen),
        (
            "PATCH /chats/c1/messages/77".into(),
            json!({"body": {"contentType": "text", "content": "New"}})
        )
    );

    // An answer has its own form in a chat.
    let reply = t("replyToMessage", json!({"messageIdReplyMessage": "77"}));
    ok(&reply, json!({"chatChannelId": "c1", "replyBody": "OK"})).await;
    let (call, body) = last(&seen);
    assert_eq!(call, "POST /chats/c1/messages/replyWithQuote");
    assert_eq!(body["messageIds"], json!(["77"]));
    assert_eq!(body["replyMessage"]["body"]["content"], "OK");
    ok(
        &reply,
        json!({"teamId": "t1", "chatChannelId": "19:x", "replyBody": "OK"}),
    )
    .await;
    assert_eq!(
        last(&seen).0,
        "POST /teams/t1/channels/19:x/messages/77/replies"
    );

    let gone = t("deleteMessage", json!({"messageIdDeleteMessage": "77"}));
    ok(&gone, json!({"chatChannelId": "c1"})).await;
    assert_eq!(
        last(&seen).0,
        "POST /users/me-1/chats/c1/messages/77/softDelete"
    );
    ok(&gone, json!({"chatChannelId": "19:x", "teamId": "t1"})).await;
    assert_eq!(
        last(&seen).0,
        "POST /teams/t1/channels/19:x/messages/77/softDelete"
    );

    let react = t(
        "unsetReaction",
        json!({"messageIdReaction": "77", "reactionTypeSetReaction": "laugh"}),
    );
    ok(
        &react,
        json!({"chatChannelId": "c1", "reactionType": "sad"}),
    )
    .await;
    assert_eq!(
        last(&seen),
        (
            "POST /chats/c1/messages/77/unsetReaction".into(),
            json!({"reactionType": "😆"})
        )
    );

    // The two newest messages of all the chats: the third chat is too old to be read.
    let n = count(&seen);
    let v = ok(&t("getAllMessages", json!({})), json!({"maxResults": 2})).await;
    assert_eq!(
        (
            v["messages"][0]["id"].clone(),
            v["messages"][1]["id"].clone()
        ),
        (json!("a"), json!("c"))
    );
    assert_eq!(v["messages"][1]["chatId"], "c2");
    assert_eq!(v["more"], true);
    assert_eq!(count(&seen), n + 3);
}

#[tokio::test]
async fn teams_chats_and_channels() {
    let (env, seen) = start().await;
    let chat = |action: &str, more: Value| tool(&env, TEAMS, "chat", action, more);
    let channel = |action: &str, more: Value| tool(&env, TEAMS, "channel", action, more);
    let base = seen.base.lock().unwrap().clone();

    let new = chat("createChat", json!({"topicCreateChat": "Plan"}));
    ok(
        &new,
        json!({"members": "ME@example.com, o'brien@example.com, x_y#EXT#@z.com"}),
    )
    .await;
    let (call, body) = last(&seen);
    assert_eq!(call, "POST /chats");
    assert_eq!(
        (body["chatType"].clone(), body["topic"].clone()),
        (json!("group"), json!("Plan"))
    );
    let members = body["members"].as_array().unwrap();
    // The account is there once, whatever the model gives.
    assert_eq!(members.len(), 3);
    assert_eq!(
        members[0]["user@odata.bind"],
        format!("{base}/users('me-1')")
    );
    assert_eq!(
        members[1]["user@odata.bind"],
        format!("{base}/users('o''brien@example.com')")
    );
    assert_eq!(
        members[2]["user@odata.bind"],
        format!("{base}/users('x_y%23EXT%23@z.com')")
    );
    assert_eq!(
        (members[1]["roles"].clone(), members[2]["roles"].clone()),
        (json!(["owner"]), json!(["guest"]))
    );
    let e = err(
        &new,
        json!({"members": "a@b.c,d@e.f", "chatType": "oneOnOne"}),
    )
    .await;
    assert!(e.contains("one other person"), "{e}");

    ok(
        &chat("pinMessage", json!({"chatIdPinMessage": "c1"})),
        json!({"messageId": "77"}),
    )
    .await;
    assert_eq!(
        last(&seen),
        (
            "POST /chats/c1/pinnedMessages".into(),
            json!({"message@odata.bind": format!("{base}/chats/c1/messages/77")})
        )
    );
    let unpin = chat("unpinMessage", json!({"chatIdPinMessage": "c1"}));
    ok(&unpin, json!({"messageId": "77"})).await;
    assert_eq!(last(&seen).0, "DELETE /chats/c1/pinnedMessages/pin-1");
    assert!(
        err(&unpin, json!({"messageId": "78"}))
            .await
            .contains("not pinned")
    );

    // A person is found by address; the service wants the identifier of the member.
    let out = channel(
        "removeChannelMember",
        json!({"userIdChannelMember": "ada@example.com"}),
    );
    let place = json!({"teamId": "t1", "channelId": "19:x"});
    ok(&out, place.clone()).await;
    assert_eq!(
        last(&seen).0,
        "DELETE /teams/t1/channels/19:x/members/long=="
    );
    let add = chat("addChatMember", json!({}));
    ok(&add, json!({"chatId": "c1", "userId": "u2"})).await;
    assert_eq!(last(&seen).0, "POST /chats/c1/members");
    assert_eq!(last(&seen).1["roles"], json!(["owner"]));
    let e = err(
        &chat("removeChatMember", json!({})),
        json!({"chatId": "c1", "userId": "zoe"}),
    )
    .await;
    assert!(e.contains("not a member"), "{e}");
    let e = err(&chat("deleteChat", json!({})), json!({"chatId": "c1"})).await;
    assert!(e.contains("administrators"), "{e}");

    let v = ok(
        &channel("listChannels", json!({"maxResultsListChannels": "1"})),
        json!({"teamId": "t1"}),
    )
    .await;
    assert_eq!(
        (v["count"].clone(), v["more"].clone()),
        (json!(1), json!(true))
    );
    ok(
        &channel("archiveChannel", json!({"teamIdDeleteChannel": "t1"})),
        place,
    )
    .await;
    assert_eq!(last(&seen).0, "POST /teams/t1/channels/19:x/archive");
    let make = channel("createChannel", json!({}));
    ok(
        &make,
        json!({"teamId": "t1", "displayName": "Plan", "membershipType": "private"}),
    )
    .await;
    let body = last(&seen).1;
    assert_eq!(body["members"][0]["roles"], json!(["owner"]));
    let e = err(
        &make,
        json!({"teamId": "t1", "displayName": "Plan", "membershipType": "secret"}),
    )
    .await;
    assert!(e.contains("standard, private, shared"), "{e}");
}

#[test]
fn every_input_of_the_catalogue_fixes_an_argument() {
    let env = Arc::new(ToolEnv::new(".".into()));
    let catalog: Value =
        serde_json::from_str(include_str!("../../../../assets/nodes/catalog.json")).unwrap();
    let nodes = catalog["nodes"].as_array().unwrap();
    for (node, type_input, total) in [(OUTLOOK, "outlookType", 20), (TEAMS, "teamsType", 29)] {
        assert_eq!(action_catalog(node, &env).unwrap().len(), total);
        let n = nodes.iter().find(|n| n["name"] == node).unwrap();
        let mut functions = 0;
        for i in n["inputs"].as_array().unwrap() {
            let Some(show) = i["show"].as_object() else {
                continue;
            };
            let kind = &show[type_input][0];
            let list = format!("{}Actions", kind.as_str().unwrap());
            if i["name"] == list {
                functions += i["options"].as_array().unwrap().len();
                continue;
            }
            for action in show[&list].as_array().unwrap() {
                let shown = |more: Option<&str>| {
                    let mut c = map(json!({type_input: kind, &list: [action]}));
                    if let Some(k) = more {
                        c.insert(k.into(), json!("1"));
                    }
                    let t = action_tools(node, &env, &c, &Map::new()).unwrap().unwrap();
                    t[0].schema()["properties"].as_object().unwrap().len()
                };
                let name = i["name"].as_str().unwrap();
                assert_eq!(shown(Some(name)) + 1, shown(None), "{node} {name} {action}");
            }
        }
        assert_eq!(functions, total, "{node}");
    }
}
