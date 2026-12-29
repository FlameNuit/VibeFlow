//! Outlook tools: calendars, events and messages of the connected Microsoft account.

use crate::account::{AccountTool, Action, Arg, Service, body_text, capital, content, kept};
use crate::gmail::recipients;
use crate::{arg_bool, arg_str};
use chrono::{DateTime, NaiveDate, NaiveDateTime, Utc};
use reqwest::Method;
use serde_json::{Map, Value, json};
use vibeflow_node_api::NodeError;
use vibeflow_node_api::runtime::ToolCallContext;

pub const OUTLOOK: &str = "microsoftOutlook";

const MAX: Arg = (
    "maxResults",
    "integer",
    "Maximum number of results (default 50, at most 1000)",
    false,
);
const CALENDAR: Arg = (
    "calendarId",
    "string",
    "Identifier given by list_calendars",
    true,
);
const EVENT: Arg = ("eventId", "string", "Identifier given by list_events", true);
const MESSAGE: Arg = (
    "messageId",
    "string",
    "Identifier given by list_messages",
    true,
);
const TO: Arg = (
    "to",
    "string",
    "Recipients, separated by commas: ada@example.com or Ada <ada@example.com>",
    true,
);
const ZONE: Arg = (
    "timeZone",
    "string",
    "Time zone of the hours, for example Europe/Paris (default UTC)",
    false,
);
const FOLDER: Arg = (
    "destinationFolderId",
    "string",
    "Identifier of the folder, or one of: inbox, archive, drafts, sentitems, junkemail, deleteditems",
    true,
);

const CALENDARS: &[Action] = &[
    Action {
        action: "listCalendars",
        function: "list_calendars",
        description: "Lists the calendars of the account",
        args: &[MAX],
    },
    Action {
        action: "getCalendar",
        function: "get_calendar",
        description: "Reads the name and the rights of a calendar. Its events are given by list_events.",
        args: &[CALENDAR],
    },
    Action {
        action: "createCalendar",
        function: "create_calendar",
        description: "Creates a calendar",
        args: &[("calendarName", "string", "Name of the calendar", true)],
    },
    Action {
        action: "updateCalendar",
        function: "update_calendar",
        description: "Renames a calendar",
        args: &[
            CALENDAR,
            ("calendarName", "string", "New name of the calendar", true),
        ],
    },
    Action {
        action: "deleteCalendar",
        function: "delete_calendar",
        description: "Deletes a calendar with all its events",
        args: &[CALENDAR],
    },
    Action {
        action: "listEvents",
        function: "list_events",
        description: "Lists the events of a calendar. With a start and an end, gives everything that takes place between them, every occurrence of a series included.",
        args: &[
            (
                "calendarId",
                "string",
                "Identifier given by list_calendars. Empty: the main calendar.",
                false,
            ),
            MAX,
            (
                "startDateTime",
                "string",
                "Start of the period, ISO format, UTC unless it has an offset: 2026-01-15T00:00:00+01:00",
                false,
            ),
            (
                "endDateTime",
                "string",
                "End of the period, same format",
                false,
            ),
        ],
    },
    Action {
        action: "getEvent",
        function: "get_event",
        description: "Reads an event",
        args: &[EVENT],
    },
    Action {
        action: "createEvent",
        function: "create_event",
        description: "Creates an event in the main calendar. The attendees receive an invitation.",
        args: &[
            ("subject", "string", "Title of the event", true),
            (
                "body",
                "string",
                "Description, as plain text or HTML",
                false,
            ),
            (
                "startDateTime",
                "string",
                "Start, ISO format: 2026-01-15T10:00:00",
                true,
            ),
            (
                "endDateTime",
                "string",
                "End, ISO format: 2026-01-15T11:00:00",
                true,
            ),
            ZONE,
            ("location", "string", "Place", false),
            (
                "attendees",
                "string",
                "Email addresses, separated by commas",
                false,
            ),
        ],
    },
    Action {
        action: "updateEvent",
        function: "update_event",
        description: "Changes an event. What is not given stays as it is.",
        args: &[
            EVENT,
            ("subject", "string", "New title", false),
            ("startDateTime", "string", "New start, ISO format", false),
            ("endDateTime", "string", "New end, ISO format", false),
            ZONE,
            ("location", "string", "New place", false),
        ],
    },
    Action {
        action: "deleteEvent",
        function: "delete_event",
        description: "Deletes an event. If the account organizes it, the attendees are told that it is cancelled.",
        args: &[EVENT],
    },
];

const MESSAGES: &[Action] = &[
    Action {
        action: "listMessages",
        function: "list_messages",
        description: "Lists the messages of the mailbox, with the beginning of their text. Read one with get_message.",
        args: &[
            MAX,
            (
                "filter",
                "string",
                "OData filter, for example: isRead eq false, from/emailAddress/address eq 'ada@example.com', receivedDateTime ge 2026-01-15T00:00:00Z, contains(subject,'invoice')",
                false,
            ),
        ],
    },
    Action {
        action: "getMessage",
        function: "get_message",
        description: "Reads a message",
        args: &[MESSAGE],
    },
    Action {
        action: "createDraftMessage",
        function: "create_draft_message",
        description: "Creates a draft, not sent",
        args: &[
            (TO.0, TO.1, TO.2, false),
            ("subject", "string", "Subject", false),
            ("body", "string", "Content, as plain text or HTML", false),
            (
                "cc",
                "string",
                "Recipients of a copy, separated by commas",
                false,
            ),
            (
                "bcc",
                "string",
                "Recipients of a hidden copy, separated by commas",
                false,
            ),
        ],
    },
    Action {
        action: "sendMessage",
        function: "send_message",
        description: "Sends an email",
        args: &[
            TO,
            ("subject", "string", "Subject", false),
            ("body", "string", "Content, as plain text or HTML", false),
        ],
    },
    Action {
        action: "updateMessage",
        function: "update_message",
        description: "Marks a message as read or unread",
        args: &[
            MESSAGE,
            ("isRead", "boolean", "true: read, false: unread", true),
        ],
    },
    Action {
        action: "deleteMessage",
        function: "delete_message",
        description: "Deletes a message. To be sure to keep it in the trash, use move_message with the folder deleteditems.",
        args: &[MESSAGE],
    },
    Action {
        action: "copyMessage",
        function: "copy_message",
        description: "Copies a message to a folder",
        args: &[MESSAGE, FOLDER],
    },
    Action {
        action: "moveMessage",
        function: "move_message",
        description: "Moves a message to a folder. The answer gives its new identifier.",
        args: &[MESSAGE, FOLDER],
    },
    Action {
        action: "replyMessage",
        function: "reply_message",
        description: "Answers the sender of a message",
        args: &[MESSAGE, ("replyBody", "string", "Text of the answer", true)],
    },
    Action {
        action: "forwardMessage",
        function: "forward_message",
        description: "Forwards a message",
        args: &[
            MESSAGE,
            ("forwardTo", TO.1, TO.2, true),
            (
                "forwardComment",
                "string",
                "Text added before the message",
                false,
            ),
        ],
    },
];

pub(crate) static SERVICE: Service = Service {
    node: OUTLOOK,
    label: "Microsoft Outlook",
    host: "Microsoft Graph",
    base: |env, _| env.graph_api.trim_end_matches('/').to_string(),
    type_input: "outlookType",
    kinds: &[
        ("calendar", "calendarActions", CALENDARS),
        ("message", "messageActions", MESSAGES),
    ],
    input: |action, arg| format!("{arg}{}", capital(action)),
};

const EVENT_FIELDS: &str = "id,subject,start,end,isAllDay,isCancelled,location,organizer,attendees,bodyPreview,onlineMeeting,recurrence,type,webLink";
const MESSAGE_FIELDS: &str = "id,conversationId,subject,from,toRecipients,ccRecipients,receivedDateTime,isRead,isDraft,importance,hasAttachments,bodyPreview,webLink";

pub(crate) async fn run(
    t: &AccountTool,
    args: &Value,
    ctx: &ToolCallContext,
) -> Result<Value, NodeError> {
    let a = |k: &str| arg_str(args, k).trim().to_string();
    let (calendar, event, message) = (a("calendarId"), a("eventId"), a("messageId"));
    let people = |k: &str| people(&arg_str(args, k)).map_err(|m| t.error(m));
    let (post, patch, delete) = (Method::POST, Method::PATCH, Method::DELETE);
    match t.action.action {
        "listCalendars" => {
            let max = t.max_results(args);
            let (rows, more) = t
                .list(&["me", "calendars"], vec![], max, Some(100), ctx)
                .await?;
            Ok(listed("calendars", rows.iter().map(shown_calendar), more))
        }
        "getCalendar" => {
            let v = t.get(&["me", "calendars", &calendar], &[], ctx).await?;
            Ok(shown_calendar(&v))
        }
        "createCalendar" => {
            let b = json!({"name": a("calendarName")});
            let v = t.send(post, &["me", "calendars"], Some(b), ctx).await?;
            Ok(shown_calendar(&v))
        }
        "updateCalendar" => {
            let b = json!({"name": a("calendarName")});
            let path = ["me", "calendars", &calendar];
            Ok(shown_calendar(&t.send(patch, &path, Some(b), ctx).await?))
        }
        "deleteCalendar" => {
            t.send(delete, &["me", "calendars", &calendar], None, ctx)
                .await?;
            Ok(json!({"id": calendar, "deleted": true}))
        }
        "listEvents" => list_events(t, args, &calendar, ctx).await,
        "getEvent" => {
            let v = t.get(&["me", "events", &event], &[], ctx).await?;
            Ok(shown_event(&v))
        }
        "createEvent" | "updateEvent" => {
            let mut b = Map::new();
            if !a("subject").is_empty() {
                b.insert("subject".into(), json!(a("subject")));
            }
            if !a("body").is_empty() {
                b.insert("body".into(), content(&arg_str(args, "body")));
            }
            for (arg, field) in [("startDateTime", "start"), ("endDateTime", "end")] {
                if !a(arg).is_empty() {
                    let (at, zone) = when(&a(arg), &a("timeZone")).map_err(|m| t.error(m))?;
                    b.insert(field.into(), json!({"dateTime": at, "timeZone": zone}));
                }
            }
            if !a("location").is_empty() {
                b.insert("location".into(), json!({"displayName": a("location")}));
            }
            let guests: Vec<Value> = people("attendees")?
                .into_iter()
                .map(|mut p| {
                    p["type"] = json!("required");
                    p
                })
                .collect();
            if !guests.is_empty() {
                b.insert("attendees".into(), json!(guests));
            }
            if b.is_empty() {
                return Err(t.error("give at least one value to change"));
            }
            let b = Some(Value::Object(b));
            let v = if t.action.action == "createEvent" {
                t.send(post, &["me", "events"], b, ctx).await?
            } else {
                t.send(patch, &["me", "events", &event], b, ctx).await?
            };
            Ok(shown_event(&v))
        }
        "deleteEvent" => {
            t.send(delete, &["me", "events", &event], None, ctx).await?;
            Ok(json!({"id": event, "deleted": true}))
        }
        "listMessages" => {
            let mut query = vec![("$select", MESSAGE_FIELDS.to_string())];
            if !a("filter").is_empty() {
                query.push(("$filter", a("filter")));
            }
            let max = t.max_results(args);
            let (rows, more) = t
                .list(&["me", "messages"], query, max, Some(1000), ctx)
                .await?;
            Ok(listed("messages", rows.iter().map(shown_message), more))
        }
        "getMessage" => {
            let v = t.get(&["me", "messages", &message], &[], ctx).await?;
            Ok(shown_message(&v))
        }
        "createDraftMessage" => {
            let b = json!({
                "subject": a("subject"), "body": content(&arg_str(args, "body")),
                "toRecipients": people("to")?, "ccRecipients": people("cc")?, "bccRecipients": people("bcc")?,
            });
            let v = t.send(post, &["me", "messages"], Some(b), ctx).await?;
            Ok(shown_message(&v))
        }
        "sendMessage" => {
            let b = json!({"message": {
                "subject": a("subject"), "body": content(&arg_str(args, "body")), "toRecipients": people("to")?,
            }});
            t.send(post, &["me", "sendMail"], Some(b), ctx).await?;
            Ok(json!({"sent": true, "to": a("to"), "subject": a("subject")}))
        }
        "updateMessage" => {
            let read = arg_bool(args, "isRead", true);
            let path = ["me", "messages", &message];
            t.send(patch, &path, Some(json!({"isRead": read})), ctx)
                .await?;
            Ok(json!({"id": message, "isRead": read}))
        }
        "deleteMessage" => {
            t.send(delete, &["me", "messages", &message], None, ctx)
                .await?;
            Ok(json!({"id": message, "deleted": true}))
        }
        "copyMessage" | "moveMessage" => {
            let verb = if t.action.action == "copyMessage" {
                "copy"
            } else {
                "move"
            };
            let b = json!({"destinationId": a("destinationFolderId")});
            let path = ["me", "messages", &message, verb];
            Ok(shown_message(&t.send(post, &path, Some(b), ctx).await?))
        }
        "replyMessage" => {
            let b = json!({"comment": arg_str(args, "replyBody")});
            let path = ["me", "messages", &message, "reply"];
            t.send(post, &path, Some(b), ctx).await?;
            Ok(json!({"id": message, "replied": true}))
        }
        _ => {
            let b = json!({"comment": arg_str(args, "forwardComment"), "toRecipients": people("forwardTo")?});
            let path = ["me", "messages", &message, "forward"];
            t.send(post, &path, Some(b), ctx).await?;
            Ok(json!({"id": message, "forwarded": true, "to": a("forwardTo")}))
        }
    }
}

async fn list_events(
    t: &AccountTool,
    args: &Value,
    calendar: &str,
    ctx: &ToolCallContext,
) -> Result<Value, NodeError> {
    let bound = |k: &str| {
        let v = arg_str(args, k);
        if v.trim().is_empty() {
            return Ok(None);
        }
        when(&v, "UTC")
            .map(|(at, _)| Some(format!("{at}Z")))
            .map_err(|m| t.error(m))
    };
    let (start, end) = (bound("startDateTime")?, bound("endDateTime")?);
    let mut path = vec!["me"];
    if !calendar.is_empty() {
        path.extend(["calendars", calendar]);
    }
    let mut query = vec![("$select", EVENT_FIELDS.to_string())];
    let order = ("$orderby", "start/dateTime".to_string());
    if let (Some(s), Some(e)) = (&start, &end) {
        // Only this view gives the occurrences of a series.
        path.push("calendarView");
        query.extend([
            ("startDateTime", s.clone()),
            ("endDateTime", e.clone()),
            order,
        ]);
    } else {
        path.push("events");
        if let Some(s) = start {
            query.extend([("$filter", format!("start/dateTime ge '{s}'")), order]);
        } else if let Some(e) = end {
            query.push(("$filter", format!("end/dateTime le '{e}'")));
        }
    }
    let max = t.max_results(args);
    let (rows, more) = t.list(&path, query, max, Some(1000), ctx).await?;
    Ok(listed("events", rows.iter().map(shown_event), more))
}

/// Hour and time zone as Graph wants them: an hour with an offset becomes an hour in UTC.
fn when(text: &str, zone: &str) -> Result<(String, String), String> {
    const FORMAT: &str = "%Y-%m-%dT%H:%M:%S";
    let text = text.trim();
    if let Ok(d) = DateTime::parse_from_rfc3339(text) {
        return Ok((
            d.with_timezone(&Utc).format(FORMAT).to_string(),
            "UTC".into(),
        ));
    }
    let zone = if zone.is_empty() { "UTC" } else { zone };
    let t = text.replacen(' ', "T", 1);
    ["%Y-%m-%dT%H:%M:%S%.f", "%Y-%m-%dT%H:%M", "%Y-%m-%dT%H:%MZ"]
        .iter()
        .find_map(|f| NaiveDateTime::parse_from_str(&t, f).ok())
        .or_else(|| {
            NaiveDate::parse_from_str(&t, "%Y-%m-%d")
                .ok()
                .and_then(|d| d.and_hms_opt(0, 0, 0))
        })
        .map(|d| (d.format(FORMAT).to_string(), zone.to_string()))
        .ok_or_else(|| format!("'{text}' is not a date such as 2026-01-15T10:00:00"))
}

fn people(list: &str) -> Result<Vec<Value>, String> {
    Ok(recipients(list)?
        .into_iter()
        .map(|(name, address)| {
            json!({"emailAddress": if name.is_empty() {
                json!({"address": address})
            } else {
                json!({"address": address, "name": name})
            }})
        })
        .collect())
}

pub(crate) fn listed(name: &str, rows: impl Iterator<Item = Value>, more: bool) -> Value {
    let rows: Vec<Value> = rows.collect();
    let mut v = json!({"count": rows.len()});
    v[name] = json!(rows);
    if more {
        v["more"] = json!(true);
    }
    v
}

/// « Ada <ada@example.com> »
fn person(v: &Value) -> Value {
    let e = &v["emailAddress"];
    match (e["name"].as_str(), e["address"].as_str()) {
        (Some(n), Some(a)) if !n.is_empty() && n != a => json!(format!("{n} <{a}>")),
        (_, Some(a)) => json!(a),
        (n, _) => json!(n),
    }
}

fn persons(v: &Value) -> Vec<Value> {
    v.as_array().into_iter().flatten().map(person).collect()
}

/// Whole text, or its beginning in a list.
fn text_of(v: &Value) -> (&'static str, Value) {
    let body = body_text(&v["body"]);
    if body.is_empty() {
        ("preview", v["bodyPreview"].clone())
    } else {
        ("body", json!(body))
    }
}

fn shown_calendar(c: &Value) -> Value {
    kept(json!({
        "id": c["id"], "name": c["name"], "owner": person(&json!({"emailAddress": c["owner"]})),
        "isDefaultCalendar": c["isDefaultCalendar"], "canEdit": c["canEdit"],
    }))
}

fn shown_event(e: &Value) -> Value {
    let (field, text) = text_of(e);
    let guests: Vec<Value> = e["attendees"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|g| kept(json!({"who": person(g), "response": g["status"]["response"]})))
        .collect();
    let mut v = json!({
        "id": e["id"], "subject": e["subject"], "start": e["start"], "end": e["end"], "isAllDay": e["isAllDay"],
        "location": e["location"]["displayName"], "organizer": person(&e["organizer"]), "attendees": guests,
        "recurrence": e["recurrence"]["pattern"]["type"], "joinUrl": e["onlineMeeting"]["joinUrl"], "webLink": e["webLink"],
    });
    if e["isCancelled"] == true {
        v["isCancelled"] = json!(true);
    }
    v[field] = text;
    kept(v)
}

/// What a reader sees of a message.
fn shown_message(m: &Value) -> Value {
    let (field, text) = text_of(m);
    let mut v = json!({
        "id": m["id"], "conversationId": m["conversationId"], "subject": m["subject"], "from": person(&m["from"]),
        "to": persons(&m["toRecipients"]), "cc": persons(&m["ccRecipients"]), "bcc": persons(&m["bccRecipients"]),
        "receivedDateTime": m["receivedDateTime"], "isRead": m["isRead"], "isDraft": m["isDraft"],
        "importance": m["importance"], "hasAttachments": m["hasAttachments"], "webLink": m["webLink"],
    });
    v[field] = text;
    kept(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hours_keep_their_meaning() {
        let ok = |t: &str, z: &str| when(t, z).unwrap();
        let at = |t: &str, z: &str| (t.to_string(), z.to_string());
        assert_eq!(
            ok("2026-01-15T10:00:00", "Europe/Paris"),
            at("2026-01-15T10:00:00", "Europe/Paris")
        );
        // An offset is more precise than the time zone.
        assert_eq!(
            ok("2026-01-15T10:00:00+02:00", "Europe/Paris"),
            at("2026-01-15T08:00:00", "UTC")
        );
        assert_eq!(
            ok("2026-01-15T10:00:00Z", "Asia/Tokyo"),
            at("2026-01-15T10:00:00", "UTC")
        );
        assert_eq!(ok("2026-01-15 10:30", ""), at("2026-01-15T10:30:00", "UTC"));
        assert_eq!(ok("2026-01-15", ""), at("2026-01-15T00:00:00", "UTC"));
        assert!(when("tomorrow", "").is_err());
        assert!(when("2026-01-15T00:00:00' or '1'='1", "").is_err());
    }
}
