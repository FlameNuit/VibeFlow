//! Google Calendar tools: events, calendars and availability of the connected Google account.

use crate::account::{AccountTool, Action, Arg, Service, google, kept};
use crate::gmail::{names, recipients};
use crate::outlook::listed;
use crate::{arg_bool, arg_str, arg_u64};
use chrono::{DateTime, Days, NaiveDate, NaiveDateTime, SecondsFormat, TimeZone};
use chrono_tz::Tz;
use reqwest::Method;
use serde_json::{Map, Value, json};
use vibeflow_node_api::NodeError;
use vibeflow_node_api::runtime::ToolCallContext;

pub const GOOGLE_CALENDAR: &str = "googleCalendarTool";

const CALENDAR: Arg = (
    "calendarId",
    "string",
    "Identifier given by list_calendars. Empty: the main calendar.",
    false,
);
const ONE_CALENDAR: Arg = (
    "calendarId",
    "string",
    "Identifier given by list_calendars",
    true,
);
const EVENT: Arg = ("eventId", "string", "Identifier given by list_events", true);
const TOLD: Arg = (
    "sendUpdates",
    "string",
    "Attendees told by email: all (default), externalOnly or none",
    false,
);
const DETAILS: &[Arg] = &[
    CALENDAR,
    ("summary", "string", "Title of the event", true),
    ("description", "string", "Description", false),
    ("location", "string", "Place", false),
    (
        "startDateTime",
        "string",
        "Start, ISO format: 2026-01-15T10:00:00",
        false,
    ),
    (
        "endDateTime",
        "string",
        "End, ISO format: 2026-01-15T11:00:00",
        false,
    ),
    (
        "timeZone",
        "string",
        "Time zone of the hours, for example Europe/Paris. Empty: the one of the calendar.",
        false,
    ),
    (
        "allDay",
        "boolean",
        "true: the event lasts whole days, given by startDate and endDate",
        false,
    ),
    (
        "startDate",
        "string",
        "First day of an event of whole days: 2026-01-15",
        false,
    ),
    (
        "endDate",
        "string",
        "Day after the last day: 2026-01-16. Empty: one day.",
        false,
    ),
    (
        "attendees",
        "string",
        "Email addresses, separated by commas",
        false,
    ),
    TOLD,
    (
        "recurrence",
        "string",
        "Repetition, as an RRULE: RRULE:FREQ=WEEKLY;COUNT=10",
        false,
    ),
    (
        "reminderMinutes",
        "integer",
        "Minutes between the reminder and the event",
        false,
    ),
    (
        "visibility",
        "string",
        "default, public, private or confidential",
        false,
    ),
];
/// The same, with the event to change.
const CHANGES: &[Arg] = &[
    CALENDAR,
    EVENT,
    ("summary", "string", "New title", false),
    DETAILS[2],
    DETAILS[3],
    DETAILS[4],
    DETAILS[5],
    DETAILS[6],
    DETAILS[7],
    DETAILS[8],
    DETAILS[9],
    (
        "attendees",
        "string",
        "Email addresses, separated by commas. They replace the whole list: repeat those who stay.",
        false,
    ),
    TOLD,
    DETAILS[12],
    DETAILS[13],
    DETAILS[14],
];
const ZONE: Arg = (
    "timeZone",
    "string",
    "Time zone, for example Europe/Paris",
    false,
);

const EVENTS: &[Action] = &[
    Action {
        action: "listEvents",
        function: "list_events",
        description: "Lists or searches the events of a calendar",
        args: &[
            CALENDAR,
            (
                "timeMin",
                "string",
                "Events that end after this time, ISO format: 2026-01-15T00:00:00. Without an offset, in the time zone of the calendar.",
                false,
            ),
            (
                "timeMax",
                "string",
                "Events that start before this time, same format",
                false,
            ),
            (
                "maxResults",
                "integer",
                "Maximum number of events (default 250, at most 2500)",
                false,
            ),
            (
                "singleEvents",
                "boolean",
                "true (default): every occurrence of a series; false: the series only",
                false,
            ),
            (
                "orderBy",
                "string",
                "startTime (only with singleEvents) or updated",
                false,
            ),
            ("query", "string", "Words to search for", false),
        ],
    },
    Action {
        action: "createEvent",
        function: "create_event",
        description: "Creates an event. The attendees receive an invitation, unless sendUpdates says otherwise.",
        args: DETAILS,
    },
    Action {
        action: "getEvent",
        function: "get_event",
        description: "Reads an event",
        args: &[CALENDAR, EVENT],
    },
    Action {
        action: "updateEvent",
        function: "update_event",
        description: "Changes an event. What is not given stays as it is.",
        args: CHANGES,
    },
    Action {
        action: "deleteEvent",
        function: "delete_event",
        description: "Deletes an event",
        args: &[CALENDAR, EVENT, TOLD],
    },
    Action {
        action: "quickAddEvent",
        function: "quick_add_event",
        description: "Creates an event from a sentence that says what and when",
        args: &[
            CALENDAR,
            (
                "quickAddText",
                "string",
                "Sentence, for example: Lunch with Ada tomorrow at 12pm",
                true,
            ),
        ],
    },
];

const CALENDARS: &[Action] = &[
    Action {
        action: "listCalendars",
        function: "list_calendars",
        description: "Lists the calendars of the account",
        args: &[
            (
                "showHidden",
                "boolean",
                "true: the hidden calendars too",
                false,
            ),
            (
                "minAccessRole",
                "string",
                "Least right of the account: freeBusyReader, reader, writer or owner",
                false,
            ),
        ],
    },
    Action {
        action: "createCalendar",
        function: "create_calendar",
        description: "Creates a calendar",
        args: &[
            ("summary", "string", "Name of the calendar", true),
            ("description", "string", "Description", false),
            ("location", "string", "Place, as text", false),
            ZONE,
        ],
    },
    Action {
        action: "getCalendar",
        function: "get_calendar",
        description: "Reads the name and the time zone of a calendar. Its events are given by list_events.",
        args: &[ONE_CALENDAR],
    },
    Action {
        action: "updateCalendar",
        function: "update_calendar",
        description: "Changes a calendar. What is not given stays as it is.",
        args: &[
            ONE_CALENDAR,
            ("summary", "string", "New name", false),
            ("description", "string", "New description", false),
            ("location", "string", "New place, as text", false),
            ZONE,
        ],
    },
    Action {
        action: "deleteCalendar",
        function: "delete_calendar",
        description: "Deletes a calendar with all its events. The main calendar cannot be deleted.",
        args: &[ONE_CALENDAR],
    },
    Action {
        action: "clearCalendar",
        function: "clear_calendar",
        description: "Deletes all the events of the main calendar (calendarId: primary)",
        args: &[ONE_CALENDAR],
    },
];

const FREEBUSY: &[Action] = &[Action {
    action: "queryFreebusy",
    function: "query_freebusy",
    description: "Gives the busy periods of one or several calendars",
    args: &[
        (
            "timeMin",
            "string",
            "Start of the period, ISO format: 2026-01-15T08:00:00. Without an offset, in the time zone of the main calendar.",
            true,
        ),
        ("timeMax", "string", "End of the period, same format", true),
        (
            "calendarIds",
            "string",
            "Identifiers or email addresses, separated by commas. Empty: the main calendar.",
            false,
        ),
        (
            "groupExpansionMax",
            "integer",
            "Maximum number of members read in a group, 100 at most",
            false,
        ),
        (
            "calendarExpansionMax",
            "integer",
            "Maximum number of calendars read, 50 at most",
            false,
        ),
    ],
}];

pub(crate) static SERVICE: Service = Service {
    node: GOOGLE_CALENDAR,
    label: "Google Calendar",
    host: "Google",
    base: |env, _| google(env, "https://www.googleapis.com", "/calendar/v3"),
    type_input: "calendarType",
    kinds: &[
        ("event", "eventActions", EVENTS),
        ("calendar", "calendarActions", CALENDARS),
        ("freebusy", "freebusyActions", FREEBUSY),
    ],
    input: |action, arg| {
        match (action, arg) {
            ("queryFreebusy", "timeMin") => "freebusyTimeMin",
            ("queryFreebusy", "timeMax") => "freebusyTimeMax",
            (a, arg) if a.ends_with("Calendar") => match arg {
                "calendarId" => "calendarIdForCalendar",
                "summary" => "calendarSummary",
                "description" => "calendarDescription",
                "location" => "calendarLocation",
                _ => "calendarTimeZone",
            },
            (_, arg) => arg,
        }
        .to_string()
    },
};

pub(crate) async fn run(
    t: &AccountTool,
    args: &Value,
    ctx: &ToolCallContext,
) -> Result<Value, NodeError> {
    let a = |k: &str| arg_str(args, k).trim().to_string();
    let event = a("eventId");
    let calendar = match a("calendarId") {
        c if c.is_empty() => "primary".to_string(),
        c => c,
    };
    let events = ["calendars", &calendar, "events"];
    let one = ["calendars", &calendar, "events", &event];
    let told = || match a("sendUpdates") {
        v if v.is_empty() => vec![("sendUpdates", "all".to_string())],
        v => vec![("sendUpdates", v)],
    };
    match t.action.action {
        "listEvents" => list_events(t, args, &calendar, ctx).await,
        "createEvent" => {
            let body = event_body(t, args, &calendar, ctx).await?;
            if body.get("start").is_none() {
                return Err(
                    t.error("give startDateTime and endDateTime, or startDate for whole days")
                );
            }
            let url = t.url(&events, &told())?;
            let body = Value::Object(body);
            let v = t.request(Method::POST, url, Some(&body), ctx).await?;
            Ok(shown_event(&v))
        }
        "getEvent" => Ok(shown_event(&t.get(&one, &[], ctx).await?)),
        "updateEvent" => {
            let body = event_body(t, args, &calendar, ctx).await?;
            if body.is_empty() {
                return Err(t.error("give at least one value to change"));
            }
            let url = t.url(&one, &told())?;
            let body = Value::Object(body);
            let v = t.request(Method::PATCH, url, Some(&body), ctx).await?;
            Ok(shown_event(&v))
        }
        "deleteEvent" => {
            let url = t.url(&one, &told())?;
            t.request(Method::DELETE, url, None, ctx).await?;
            Ok(json!({"id": event, "deleted": true}))
        }
        "quickAddEvent" => {
            let path = ["calendars", &calendar, "events", "quickAdd"];
            let url = t.url(&path, &[("text", a("quickAddText"))])?;
            Ok(shown_event(&t.request(Method::POST, url, None, ctx).await?))
        }
        "listCalendars" => {
            let mut query = vec![("maxResults", "250".to_string())];
            if arg_bool(args, "showHidden", false) {
                query.push(("showHidden", "true".into()));
            }
            if !a("minAccessRole").is_empty() {
                query.push(("minAccessRole", a("minAccessRole")));
            }
            let path = ["users", "me", "calendarList"];
            let (rows, more) = t.google_list(&path, query, "items", 1000, ctx).await?;
            Ok(listed("calendars", rows.iter().map(shown_calendar), more))
        }
        "createCalendar" | "updateCalendar" => {
            let mut b = Map::new();
            for k in ["summary", "description", "location", "timeZone"] {
                if !a(k).is_empty() {
                    b.insert(k.into(), json!(a(k)));
                }
            }
            if b.is_empty() {
                return Err(t.error("give at least one value to change"));
            }
            let b = Some(Value::Object(b));
            let v = if t.action.action == "createCalendar" {
                t.send(Method::POST, &["calendars"], b, ctx).await?
            } else {
                t.send(Method::PATCH, &["calendars", &calendar], b, ctx)
                    .await?
            };
            Ok(shown_calendar(&v))
        }
        "getCalendar" => {
            let v = t.get(&["calendars", &calendar], &[], ctx).await?;
            Ok(shown_calendar(&v))
        }
        "deleteCalendar" => {
            t.send(Method::DELETE, &["calendars", &calendar], None, ctx)
                .await?;
            Ok(json!({"id": calendar, "deleted": true}))
        }
        "clearCalendar" => {
            t.send(Method::POST, &["calendars", &calendar, "clear"], None, ctx)
                .await?;
            Ok(json!({"id": calendar, "cleared": true}))
        }
        _ => {
            let mut ids = names(args.get("calendarIds"));
            if ids.is_empty() {
                ids.push("primary".into());
            }
            let (min, max) = period(t, args, "primary", ctx).await?;
            let items: Vec<Value> = ids.iter().map(|id| json!({"id": id})).collect();
            let mut b = json!({"timeMin": min, "timeMax": max, "items": items});
            for (k, most) in [("groupExpansionMax", 100), ("calendarExpansionMax", 50)] {
                if let Some(n) = arg_u64(args, k) {
                    b[k] = json!(n.clamp(1, most));
                }
            }
            let v = t.send(Method::POST, &["freeBusy"], Some(b), ctx).await?;
            Ok(kept(json!({
                "timeMin": v["timeMin"], "timeMax": v["timeMax"], "calendars": v["calendars"], "groups": v["groups"],
            })))
        }
    }
}

async fn list_events(
    t: &AccountTool,
    args: &Value,
    calendar: &str,
    ctx: &ToolCallContext,
) -> Result<Value, NodeError> {
    let max = arg_u64(args, "maxResults").unwrap_or(250).clamp(1, 2500) as usize;
    let single = arg_bool(args, "singleEvents", true);
    let order = arg_str(args, "orderBy").trim().to_string();
    if order == "startTime" && !single {
        return Err(
            t.error("Google sorts by startTime only when singleEvents gives every occurrence")
        );
    }
    let (min, end) = period(t, args, calendar, ctx).await?;
    let mut query = vec![
        ("maxResults", max.to_string()),
        ("singleEvents", single.to_string()),
    ];
    for (k, v) in [
        ("timeMin", min.unwrap_or_default()),
        ("timeMax", end.unwrap_or_default()),
        ("orderBy", order),
        ("q", arg_str(args, "query").trim().to_string()),
    ] {
        if !v.is_empty() {
            query.push((k, v));
        }
    }
    let path = ["calendars", calendar, "events"];
    let (rows, more) = t.google_list(&path, query, "items", max, ctx).await?;
    Ok(listed("events", rows.iter().map(shown_event), more))
}

async fn zone_of(
    t: &AccountTool,
    calendar: &str,
    ctx: &ToolCallContext,
) -> Result<String, NodeError> {
    let v = t.get(&["calendars", calendar], &[], ctx).await?;
    Ok(v["timeZone"].as_str().unwrap_or("UTC").to_string())
}

/// `timeMin` and `timeMax` with the offset that Google requires.
async fn period(
    t: &AccountTool,
    args: &Value,
    calendar: &str,
    ctx: &ToolCallContext,
) -> Result<(Option<String>, Option<String>), NodeError> {
    let mut zone = None;
    let mut out = [None, None];
    for (i, k) in ["timeMin", "timeMax"].into_iter().enumerate() {
        let text = arg_str(args, k);
        if text.trim().is_empty() {
            continue;
        }
        let time = hour(&text).map_err(|m| t.error(m))?;
        out[i] = Some(match time {
            Hour::Exact(s) => s,
            Hour::Local(d) => {
                let tz: Tz = match zone {
                    Some(z) => z,
                    None => {
                        let name = zone_of(t, calendar, ctx).await?;
                        name.parse()
                            .map_err(|_| t.error(format!("unknown time zone {name}")))?
                    }
                };
                zone = Some(tz);
                tz.from_local_datetime(&d)
                    .earliest()
                    .ok_or_else(|| t.error(format!("{d} does not exist in the time zone {tz}")))?
                    .to_rfc3339_opts(SecondsFormat::Secs, true)
            }
        });
    }
    let [min, max] = out;
    Ok((min, max))
}

#[derive(Debug, PartialEq)]
enum Hour {
    /// With its offset.
    Exact(String),
    Local(NaiveDateTime),
}

fn hour(text: &str) -> Result<Hour, String> {
    let text = text.trim();
    let t = text.replacen(' ', "T", 1);
    // The seconds may be missing.
    let short = || DateTime::parse_from_str(&t.replace('Z', "+00:00"), "%Y-%m-%dT%H:%M%:z");
    if let Ok(d) = DateTime::parse_from_rfc3339(&t).or_else(|_| short()) {
        return Ok(Hour::Exact(d.to_rfc3339_opts(SecondsFormat::Secs, true)));
    }
    ["%Y-%m-%dT%H:%M:%S%.f", "%Y-%m-%dT%H:%M"]
        .iter()
        .find_map(|f| NaiveDateTime::parse_from_str(&t, f).ok())
        .or_else(|| day(&t).ok().and_then(|d| d.and_hms_opt(0, 0, 0)))
        .map(Hour::Local)
        .ok_or_else(|| format!("'{text}' is not a date such as 2026-01-15T10:00:00"))
}

fn day(text: &str) -> Result<NaiveDate, String> {
    let d = text.trim();
    NaiveDate::parse_from_str(d, "%Y-%m-%d")
        .map_err(|_| format!("'{d}' is not a day such as 2026-01-15"))
}

/// Fields of the event that the arguments give.
async fn event_body(
    t: &AccountTool,
    args: &Value,
    calendar: &str,
    ctx: &ToolCallContext,
) -> Result<Map<String, Value>, NodeError> {
    let a = |k: &str| arg_str(args, k).trim().to_string();
    let mut b = Map::new();
    for k in ["summary", "description", "location", "visibility"] {
        if !a(k).is_empty() {
            b.insert(k.into(), json!(a(k)));
        }
    }
    let (start, end) = (a("startDateTime"), a("endDateTime"));
    let whole = arg_bool(args, "allDay", false) || (start.is_empty() && !a("startDate").is_empty());
    let mut zone = a("timeZone");
    // A change also removes the hours of an event that becomes whole days, and the reverse.
    let new = t.action.action == "createEvent";
    let time = |v: Value| if new { kept(v) } else { v };
    if whole {
        // The day of an hour does when only the hour is given.
        let first = |k: &str, other: &str| match a(k) {
            d if d.is_empty() => other.chars().take(10).collect::<String>(),
            d => d,
        };
        let from = first("startDate", &start);
        if from.is_empty() {
            return Err(t.error("startDate is required for an event of whole days"));
        }
        let from = day(&from).map_err(|m| t.error(m))?;
        let to = match first("endDate", &end) {
            d if d.is_empty() => from,
            d => day(&d).map_err(|m| t.error(m))?,
        };
        // The end is the day after the last one.
        let to = if to == from {
            from.checked_add_days(Days::new(1)).unwrap_or(from)
        } else {
            to
        };
        for (k, d) in [("start", from), ("end", to)] {
            b.insert(
                k.into(),
                time(json!({"date": d.to_string(), "dateTime": null, "timeZone": null})),
            );
        }
    } else {
        let both = !start.is_empty() && !end.is_empty();
        if new && !both && !(start.is_empty() && end.is_empty()) {
            return Err(t.error("startDateTime and endDateTime are both required"));
        }
        for (k, text) in [("start", &start), ("end", &end)] {
            if text.is_empty() {
                continue;
            }
            let at = match hour(text).map_err(|m| t.error(m))? {
                Hour::Exact(s) => s,
                Hour::Local(d) => d.format("%Y-%m-%dT%H:%M:%S").to_string(),
            };
            // A series needs a time zone too, even when the hours have an offset.
            if zone.is_empty() {
                zone = zone_of(t, calendar, ctx).await?;
            }
            b.insert(
                k.into(),
                time(json!({"dateTime": at, "timeZone": zone, "date": null})),
            );
        }
    }
    if !a("attendees").is_empty() {
        let guests: Vec<Value> = recipients(&a("attendees"))
            .map_err(|m| t.error(m))?
            .into_iter()
            .map(|(name, email)| kept(json!({"email": email, "displayName": name})))
            .collect();
        b.insert("attendees".into(), json!(guests));
    }
    let rules = rules(&a("recurrence"));
    if !rules.is_empty() {
        b.insert("recurrence".into(), json!(rules));
    }
    if let Some(n) = arg_u64(args, "reminderMinutes") {
        b.insert(
            "reminders".into(),
            json!({"useDefault": false, "overrides": [{"method": "popup", "minutes": n}]}),
        );
    }
    Ok(b)
}

/// One rule per line, or a JSON list. The commas belong to the rules.
fn rules(text: &str) -> Vec<String> {
    let list = match serde_json::from_str::<Vec<String>>(text) {
        Ok(l) => l,
        Err(_) => text.lines().map(str::to_string).collect(),
    };
    list.iter()
        .map(|r| r.trim())
        .filter(|r| !r.is_empty())
        .map(|r| {
            if r.to_uppercase().starts_with("FREQ=") {
                format!("RRULE:{r}")
            } else {
                r.to_string()
            }
        })
        .collect()
}

fn shown_calendar(c: &Value) -> Value {
    kept(json!({
        "id": c["id"], "summary": c["summary"], "description": c["description"], "location": c["location"],
        "timeZone": c["timeZone"], "primary": c["primary"], "accessRole": c["accessRole"], "hidden": c["hidden"],
    }))
}

fn shown_event(e: &Value) -> Value {
    let who = |p: &Value| match (p["displayName"].as_str(), p["email"].as_str()) {
        (Some(n), Some(a)) if n != a => json!(format!("{n} <{a}>")),
        (_, a) => json!(a),
    };
    let guests: Vec<Value> = e["attendees"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|g| kept(json!({"who": who(g), "response": g["responseStatus"]})))
        .collect();
    let at = |v: &Value| match v["date"].as_str() {
        Some(d) => json!({"date": d}),
        None => kept(json!({"dateTime": v["dateTime"], "timeZone": v["timeZone"]})),
    };
    let mut v = json!({
        "id": e["id"], "summary": e["summary"], "description": e["description"], "location": e["location"],
        "start": at(&e["start"]), "end": at(&e["end"]), "organizer": who(&e["organizer"]), "attendees": guests,
        "recurrence": e["recurrence"], "recurringEventId": e["recurringEventId"], "visibility": e["visibility"],
        "joinUrl": e["hangoutLink"], "htmlLink": e["htmlLink"],
    });
    if e["status"] != "confirmed" {
        v["status"] = e["status"].clone();
    }
    kept(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hours_and_rules() {
        assert_eq!(
            hour("2026-01-15T10:00:00+02:00").unwrap(),
            Hour::Exact("2026-01-15T10:00:00+02:00".into())
        );
        assert_eq!(
            hour("2026-01-15 10:00Z").unwrap(),
            Hour::Exact("2026-01-15T10:00:00Z".into())
        );
        assert!(matches!(hour("2026-01-15 10:30"), Ok(Hour::Local(_))));
        assert!(matches!(hour("2026-01-15"), Ok(Hour::Local(_))));
        assert!(hour("tomorrow").is_err());
        assert_eq!(
            rules("FREQ=WEEKLY;BYDAY=MO,WE\nEXDATE:20260115"),
            ["RRULE:FREQ=WEEKLY;BYDAY=MO,WE", "EXDATE:20260115"]
        );
        assert_eq!(rules("[\"RRULE:FREQ=DAILY\"]"), ["RRULE:FREQ=DAILY"]);
        assert!(rules("").is_empty());
    }
}
