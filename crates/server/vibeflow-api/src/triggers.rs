//! Webhook and schedule triggers (`FONCTIONNALITES/27`).

use crate::auth::User;
use crate::crud::{Qs, owned, paging};
use crate::error::{ApiError, ApiResult};
use crate::limits::{Caller, refused};
use crate::live::LiveRun;
use crate::predict::{Prediction, run_prediction, run_streamed};
use crate::state::{AppState, obj};
use axum::Json;
use axum::body::Bytes;
use axum::extract::{Path, Query as Params, State};
use axum::http::{HeaderMap, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use chrono::{DateTime, Utc};
use hmac::{Hmac, Mac};
use serde_json::{Map, Value, json};
use sha2::Sha256;
use std::collections::HashMap;
use std::str::FromStr;
use std::sync::Arc;
use std::time::Duration;
use subtle::ConstantTimeEq;
use vibeflow_db::{Query, date_to_json, schema, str_col};
use vibeflow_flow_model::{FlowData, FlowNode};

fn text(m: &Map<String, Value>, k: &str) -> String {
    match m.get(k) {
        Some(Value::String(s)) => s.trim().to_string(),
        Some(Value::Null) | None => String::new(),
        Some(v) => v.to_string(),
    }
}

/// Values of a multi-select picker: array, JSON text or comma-separated text.
fn picked(m: &Map<String, Value>, k: &str) -> Vec<String> {
    let t = text(m, k);
    let v = m.get(k).filter(|v| v.is_array()).cloned().or_else(|| {
        serde_json::from_str::<Value>(&t)
            .ok()
            .filter(Value::is_array)
    });
    match v {
        Some(Value::Array(a)) => a
            .iter()
            .map(|x| {
                x.as_str()
                    .map(str::to_string)
                    .unwrap_or_else(|| x.to_string())
            })
            .collect(),
        _ => t
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect(),
    }
}

// ------------------------------------------------------------------ schedule

/// Cron expression (5 or 6 fields) of a Start node in schedule mode.
pub fn resolve_cron(i: &Map<String, Value>) -> Result<String, String> {
    let expr = if text(i, "scheduleType") == "cronExpression" {
        text(i, "scheduleCronExpression")
    } else {
        let freq = text(i, "scheduleFrequency");
        let time = || -> Result<(u32, u32), String> {
            let t = text(i, "scheduleOnTime");
            t.split_once(':')
                .and_then(|(h, m)| Some((h.parse().ok()?, m.parse().ok()?)))
                .filter(|(h, m)| *h < 24 && *m < 60)
                .ok_or_else(|| format!("On Time is required for {freq} frequency"))
        };
        match freq.as_str() {
            "hourly" => format!(
                "{} * * * *",
                text(i, "scheduleOnMinute")
                    .parse::<u32>()
                    .map_err(|_| "On Minute is required for hourly frequency")?
            ),
            "daily" => {
                let (h, m) = time()?;
                format!("{m} {h} * * *")
            }
            "weekly" => {
                let (h, m) = time()?;
                let d = picked(i, "scheduleOnDayOfWeek");
                if d.is_empty() {
                    return Err("On Day of Week is required for weekly frequency".into());
                }
                format!("{m} {h} * * {}", d.join(","))
            }
            "monthly" => {
                let (h, m) = time()?;
                let d = picked(i, "scheduleOnDayOfMonth");
                if d.is_empty() {
                    return Err("On Day of Month is required for monthly frequency".into());
                }
                format!("{m} {h} {} * *", d.join(","))
            }
            other => return Err(format!("Invalid frequency: {other}")),
        }
    };
    let tz = text(i, "scheduleTimezone");
    next_run(&expr, &tz, Utc::now())?;
    Ok(expr)
}

/// Day-of-week numbers (0–7, Sunday = 0 or 7) as names: the `cron` crate numbers them from 1.
fn dow_names(field: &str) -> Result<String, String> {
    const NAMES: [&str; 8] = ["SUN", "MON", "TUE", "WED", "THU", "FRI", "SAT", "SUN"];
    let day = |s: &str| {
        s.parse::<usize>().map_or(Ok(s.to_string()), |n| {
            NAMES
                .get(n)
                .map(|d| d.to_string())
                .ok_or_else(|| format!("Invalid day of week: {n}"))
        })
    };
    let mut out = vec![];
    for part in field.split(',') {
        let (range, step) = part
            .split_once('/')
            .map(|(r, s)| (r, format!("/{s}")))
            .unwrap_or((part, String::new()));
        let r = match range.split_once('-') {
            Some((a, b)) => format!("{}-{}", day(a)?, day(b)?),
            None => day(range)?,
        };
        out.push(r + &step);
    }
    Ok(out.join(","))
}

/// Next trigger strictly after `after`.
fn next_run(expr: &str, tz: &str, after: DateTime<Utc>) -> Result<Option<DateTime<Utc>>, String> {
    let mut f: Vec<String> = expr.split_whitespace().map(str::to_string).collect();
    if f.len() == 5 {
        f.insert(0, "0".into());
    }
    if f.len() != 6 {
        return Err("Cron expression must have 5 fields (minute hour day month weekday) or 6 fields (with seconds first)".into());
    }
    if f[3].contains('L') {
        return Err("The last day of month (L) is not supported in this build".into());
    }
    f[5] = dow_names(&f[5])?;
    let tz: chrono_tz::Tz = if tz.is_empty() {
        chrono_tz::UTC
    } else {
        tz.parse().map_err(|_| format!("Invalid timezone: {tz}"))?
    };
    let s = cron::Schedule::from_str(&f.join(" "))
        .map_err(|e| format!("Invalid cron expression: {e}"))?;
    Ok(s.after(&after.with_timezone(&tz))
        .next()
        .map(|d| d.with_timezone(&Utc)))
}

/// Seconds between the next two triggers.
fn interval_seconds(expr: &str, tz: &str) -> Option<i64> {
    let a = next_run(expr, tz, Utc::now()).ok()??;
    let b = next_run(expr, tz, a).ok()??;
    Some((b - a).num_seconds())
}

fn iso(d: DateTime<Utc>) -> Value {
    json!(d.to_rfc3339_opts(chrono::SecondsFormat::Millis, true))
}

/// Creates, updates or removes the schedule of a flow after each save.
pub async fn sync_schedule(s: &AppState, flow: &Map<String, Value>) -> Result<(), ApiError> {
    let id = str_col(flow, "id");
    let target = Query::new()
        .eq("targetId", id)
        .eq("workspaceId", str_col(flow, "workspaceId"));
    let parsed = FlowData::parse(str_col(flow, "flowData")).unwrap_or_default();
    let start = parsed
        .start_node()
        .filter(|n| n.input_str("startInputType") == "scheduleInput");
    let Some(start) = start else {
        s.db.delete_where(&schema::SCHEDULE_RECORD, &target).await?;
        return Ok(());
    };
    let i = &start.data.inputs;
    let tz = Some(text(i, "scheduleTimezone"))
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| "UTC".into());
    let cron = resolve_cron(i);
    let valid = cron.as_ref().is_ok_and(|c| {
        interval_seconds(c, &tz).is_none_or(|n| n >= s.cfg.min_schedule_interval_seconds as i64)
    });
    let expr = cron
        .ok()
        .filter(|_| valid)
        .unwrap_or_else(|| "0 0 * * *".into());
    let mode = text(i, "scheduleInputMode");
    let existing = s.db.find_one(&schema::SCHEDULE_RECORD, &target).await?;
    let enabled = valid && existing.as_ref().is_none_or(|e| e["enabled"] == true);
    let mut row = obj([
        ("triggerType", json!("AGENTFLOW")),
        ("targetId", json!(id)),
        ("nodeId", json!(start.id)),
        ("cronExpression", json!(expr)),
        ("timezone", json!(tz)),
        ("enabled", json!(enabled)),
        ("scheduleInputMode", json!(mode)),
        (
            "defaultInput",
            if mode == "text" {
                json!(text(i, "scheduleDefaultInput"))
            } else {
                Value::Null
            },
        ),
        (
            "defaultForm",
            if mode == "form" {
                json!(text(i, "scheduleFormDefaults"))
            } else {
                Value::Null
            },
        ),
        (
            "nextRunAt",
            next_run(&expr, &tz, Utc::now())
                .ok()
                .flatten()
                .map(iso)
                .unwrap_or(Value::Null),
        ),
        ("workspaceId", flow["workspaceId"].clone()),
    ]);
    let end = text(i, "scheduleEndDate");
    row.insert(
        "endDate".into(),
        if end.is_empty() {
            Value::Null
        } else {
            json!(date_to_json(&end))
        },
    );
    match existing {
        Some(e) => {
            s.db.update(&schema::SCHEDULE_RECORD, str_col(&e, "id"), row)
                .await?;
        }
        None => {
            s.db.insert(&schema::SCHEDULE_RECORD, row).await?;
        }
    }
    Ok(())
}

async fn schedule_of(
    s: &AppState,
    user: &User,
    flow_id: &str,
) -> Result<Option<Map<String, Value>>, ApiError> {
    owned(s, &schema::CHAT_FLOW, user, flow_id, "Chatflow").await?;
    Ok(s.db
        .find_one(
            &schema::SCHEDULE_RECORD,
            &Query::new()
                .eq("targetId", flow_id)
                .eq("workspaceId", user.ws()),
        )
        .await?)
}

pub async fn schedule_status(
    State(s): State<AppState>,
    user: User,
    Path(id): Path<String>,
) -> ApiResult {
    user.need("agentflows:view,agentflows:update,chatflows:view,chatflows:update")?;
    Ok(Json(match schedule_of(&s, &user, &id).await? {
        Some(r) => {
            json!({"isScheduled": true, "enabled": r["enabled"], "canEnable": true, "record": r})
        }
        None => json!({"isScheduled": false, "enabled": false}),
    }))
}

pub async fn schedule_enabled(
    State(s): State<AppState>,
    user: User,
    Path(id): Path<String>,
    Json(b): Json<Value>,
) -> ApiResult {
    user.need("agentflows:update,chatflows:update")?;
    let enabled = b["enabled"]
        .as_bool()
        .ok_or_else(|| ApiError::bad_request("enabled is required"))?;
    let r = schedule_of(&s, &user, &id)
        .await?
        .ok_or_else(|| ApiError::not_found("This agentflow has no schedule"))?;
    let next = next_run(
        str_col(&r, "cronExpression"),
        str_col(&r, "timezone"),
        Utc::now(),
    )
    .map_err(ApiError::bad_request)?;
    let row =
        s.db.update(
            &schema::SCHEDULE_RECORD,
            str_col(&r, "id"),
            obj([
                ("enabled", json!(enabled)),
                ("nextRunAt", next.map(iso).unwrap_or(Value::Null)),
            ]),
        )
        .await?;
    Ok(Json(json!(row)))
}

pub async fn schedule_logs(
    State(s): State<AppState>,
    user: User,
    Path(id): Path<String>,
    Params(q): Qs,
) -> ApiResult {
    user.need("agentflows:view,agentflows:update,chatflows:view,chatflows:update")?;
    owned(&s, &schema::CHAT_FLOW, &user, &id, "Chatflow").await?;
    let (p, l) = paging(&q)?;
    let query = Query::new()
        .eq("targetId", id.as_str())
        .eq("workspaceId", user.ws())
        .order("createdDate", true);
    let total = s.db.count(&schema::SCHEDULE_TRIGGER_LOG, &query).await?;
    let data =
        s.db.find(
            &schema::SCHEDULE_TRIGGER_LOG,
            &query.page(p.or(Some(1)), l.or(Some(20))),
        )
        .await?;
    Ok(Json(json!({"data": data, "total": total})))
}

pub async fn schedule_logs_delete(
    State(s): State<AppState>,
    user: User,
    Path(id): Path<String>,
) -> ApiResult {
    user.need("agentflows:update,chatflows:update,executions:delete")?;
    owned(&s, &schema::CHAT_FLOW, &user, &id, "Chatflow").await?;
    let n =
        s.db.delete_where(
            &schema::SCHEDULE_TRIGGER_LOG,
            &Query::new()
                .eq("targetId", id.as_str())
                .eq("workspaceId", user.ws()),
        )
        .await?;
    Ok(crate::crud::deleted(n))
}

/// Runs the due schedules; called every few seconds by [`spawn_scheduler`].
pub async fn run_due(s: &AppState) -> Result<usize, ApiError> {
    let now = Utc::now();
    let due =
        s.db.find(
            &schema::SCHEDULE_RECORD,
            &Query::new()
                .eq("enabled", true)
                .cond(vibeflow_db::Cond::Lte("nextRunAt", iso(now)))
                .limit(100),
        )
        .await?;
    let n = due.len();
    for r in due {
        let id = str_col(&r, "id").to_string();
        if let Some(q) = &s.queue {
            // One server for each date.
            let name = format!("schedule:{id}:{}", r["nextRunAt"]);
            let first = q.once(&name, Duration::from_secs(3600)).await;
            if !first.map_err(crate::cluster::unavailable)? {
                continue;
            }
        }
        let log = |status: &str| {
            obj([
                ("scheduleRecordId", json!(id)),
                ("triggerType", json!("AGENTFLOW")),
                ("targetId", r["targetId"].clone()),
                ("status", json!(status)),
                ("scheduledAt", r["nextRunAt"].clone()),
                ("workspaceId", r["workspaceId"].clone()),
            ])
        };
        let ended = r["endDate"]
            .as_str()
            .and_then(|d| DateTime::parse_from_rfc3339(d).ok())
            .is_some_and(|d| d < now);
        let mode = str_col(&r, "scheduleInputMode");
        if ended || (mode == "text" && str_col(&r, "defaultInput").trim().is_empty()) {
            s.db.insert(&schema::SCHEDULE_TRIGGER_LOG, log("SKIPPED"))
                .await?;
            s.db.update(
                &schema::SCHEDULE_RECORD,
                &id,
                obj([("enabled", json!(false))]),
            )
            .await?;
            continue;
        }
        // The next date is written first: a slow run is never triggered twice.
        let next = next_run(str_col(&r, "cronExpression"), str_col(&r, "timezone"), now)
            .ok()
            .flatten();
        s.db.update(
            &schema::SCHEDULE_RECORD,
            &id,
            obj([
                ("nextRunAt", next.map(iso).unwrap_or(Value::Null)),
                ("lastRunAt", iso(now)),
            ]),
        )
        .await?;
        let entry =
            s.db.insert(&schema::SCHEDULE_TRIGGER_LOG, log("RUNNING"))
                .await?;
        let mut p = Prediction::new(str_col(&r, "targetId"));
        p.internal = true;
        p.chat_type = "SCHEDULED".into();
        match mode {
            "form" => {
                p.form = Some(serde_json::from_str(str_col(&r, "defaultForm")).unwrap_or_default())
            }
            "none" => p.question = Some(" ".into()),
            _ => p.question = Some(str_col(&r, "defaultInput").to_string()),
        }
        let s = s.clone();
        tokio::spawn(async move {
            let started = std::time::Instant::now();
            let mut done = match run_prediction(&s, p).await {
                Ok(v) => obj([
                    ("status", json!("SUCCEEDED")),
                    ("executionId", v["executionId"].clone()),
                ]),
                Err(e) => obj([("status", json!("FAILED")), ("error", json!(e.message))]),
            };
            done.insert(
                "elapsedTimeMs".into(),
                json!(started.elapsed().as_millis() as u64),
            );
            if let Err(e) =
                s.db.update(&schema::SCHEDULE_TRIGGER_LOG, str_col(&entry, "id"), done)
                    .await
            {
                tracing::error!("schedule log not updated: {e}");
            }
        });
    }
    Ok(n)
}

pub fn spawn_scheduler(s: AppState) {
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(5));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tick.tick().await;
            if let Err(e) = run_due(&s).await {
                tracing::error!("scheduler: {e}");
            }
        }
    });
}

// ------------------------------------------------------------------ webhook

fn verify_signature(
    s: &AppState,
    flow: &Map<String, Value>,
    start: &FlowNode,
    h: &HeaderMap,
    raw: &[u8],
) -> Result<(), ApiError> {
    if start
        .data
        .inputs
        .get("webhookEnableAuth")
        .is_none_or(|v| v != &Value::Bool(true) && v != "true")
    {
        return Ok(());
    }
    let enc = str_col(flow, "webhookSecret");
    if enc.is_empty() {
        return Err(ApiError::internal(
            "Signature verification is enabled but no secret has been generated. Open the Start node and click Generate Secret.",
        ));
    }
    let secret = vibeflow_crypto::aes_decrypt_cryptojs(enc, &s.secrets.encryption_key)
        .map_err(ApiError::internal)?;
    let name = Some(start.input_str("webhookSignatureHeader"))
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| "x-webhook-signature".into());
    let given = h
        .get(name.to_lowercase())
        .and_then(|v| v.to_str().ok())
        .ok_or_else(|| ApiError::new(401, format!("Missing signature header: {name}")))?;
    let ok = if start.input_str("webhookSignatureType") == "plain-token" {
        bool::from(given.as_bytes().ct_eq(secret.as_bytes()))
    } else {
        let mut mac =
            Hmac::<Sha256>::new_from_slice(secret.as_bytes()).map_err(ApiError::internal)?;
        mac.update(raw);
        hex::decode(given.strip_prefix("sha256=").unwrap_or(given))
            .is_ok_and(|sig| mac.verify_slice(&sig).is_ok())
    };
    if ok {
        Ok(())
    } else {
        Err(ApiError::new(401, "Invalid webhook signature"))
    }
}

fn type_matches(v: &Value, t: &str) -> bool {
    let item: fn(&Value) -> bool = match t.trim_start_matches("array[").trim_end_matches(']') {
        "string" => Value::is_string,
        "number" => Value::is_number,
        "boolean" => Value::is_boolean,
        "object" => Value::is_object,
        _ => return true,
    };
    if t.starts_with("array[") {
        v.as_array().is_some_and(|a| a.iter().all(item))
    } else {
        item(v)
    }
}

fn validate_shape(
    i: &Map<String, Value>,
    h: &HeaderMap,
    body: &Value,
    query: &HashMap<String, String>,
) -> Result<(), ApiError> {
    if i.get("webhookEnableValidation")
        .is_none_or(|v| v != &Value::Bool(true) && v != "true")
    {
        return Ok(());
    }
    let params = |k: &str| -> Vec<(String, String, bool)> {
        let list = i
            .get(k)
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        list.iter()
            .filter_map(|p| {
                Some((
                    p["name"].as_str()?.to_string(),
                    p["type"].as_str().unwrap_or("").to_string(),
                    p["required"] == true || p["required"] == "true",
                ))
            })
            .collect()
    };
    let missing = |names: Vec<String>, label: &str| {
        if names.is_empty() {
            Ok(())
        } else {
            Err(ApiError::bad_request(format!(
                "{label}: {}",
                names.join(", ")
            )))
        }
    };
    missing(
        params("webhookHeaderParams")
            .into_iter()
            .filter(|(n, _, r)| *r && !h.contains_key(n.to_lowercase()))
            .map(|p| p.0)
            .collect(),
        "Missing required headers",
    )?;
    let fields = params("webhookBodyParams");
    missing(
        fields
            .iter()
            .filter(|(n, _, r)| *r && body.get(n).is_none_or(Value::is_null))
            .map(|p| p.0.clone())
            .collect(),
        "Missing required webhook body parameters",
    )?;
    missing(
        fields
            .iter()
            .filter(|(n, t, _)| {
                body.get(n)
                    .is_some_and(|v| !v.is_null() && !type_matches(v, t))
            })
            .map(|p| p.0.clone())
            .collect(),
        "Invalid type for parameter(s)",
    )?;
    missing(
        params("webhookQueryParams")
            .into_iter()
            .filter(|(n, _, r)| *r && !query.contains_key(n))
            .map(|p| p.0)
            .collect(),
        "Missing required query parameters",
    )
}

fn parse_body(content_type: &str, raw: &[u8]) -> Result<Value, ApiError> {
    if raw.is_empty() {
        return Ok(json!({}));
    }
    if content_type.starts_with("application/x-www-form-urlencoded") {
        let decode = |s: &str| {
            urlencoding::decode(&s.replace('+', " "))
                .map(|c| c.to_string())
                .unwrap_or_default()
        };
        let m: Map<String, Value> = String::from_utf8_lossy(raw)
            .split('&')
            .filter_map(|p| p.split_once('='))
            .map(|(k, v)| (decode(k), json!(decode(v))))
            .collect();
        // `payload=<json>` (form-encoded webhooks of some forges).
        if let Some(inner) = m
            .get("payload")
            .and_then(Value::as_str)
            .and_then(|p| serde_json::from_str(p).ok())
        {
            return Ok(inner);
        }
        return Ok(Value::Object(m));
    }
    serde_json::from_slice(raw)
        .map_err(|e| ApiError::bad_request(format!("Invalid JSON body: {e}")))
}

/// `ANY /webhook/:id`
pub async fn webhook(
    State(s): State<AppState>,
    Path(id): Path<String>,
    method: Method,
    Params(query): Qs,
    h: HeaderMap,
    caller: Caller,
    raw: Bytes,
) -> ApiResult<Response> {
    let flow =
        s.db.get(&schema::CHAT_FLOW, &id)
            .await?
            .ok_or_else(|| ApiError::not_found(format!("Chatflow {id} not found")))?;
    if let Some(r) = refused(&s, &flow, &caller).await {
        return Ok(r);
    }
    let data = FlowData::parse(str_col(&flow, "flowData"))
        .map_err(|e| ApiError::internal(format!("Invalid flow data: {e}")))?;
    let start = data
        .start_node()
        .filter(|n| n.input_str("startInputType") == "webhookTrigger")
        .ok_or_else(|| {
            ApiError::not_found(format!(
                "Agentflow {id} is not configured as a webhook trigger"
            ))
        })?;
    verify_signature(&s, &flow, start, &h, &raw)?;
    let or = |k: &str, d: &str| {
        Some(start.input_str(k))
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| d.into())
    };
    let expected = or("webhookMethod", "POST");
    if method.as_str() != expected {
        return Err(ApiError::new(
            405,
            format!("Method {method} not allowed. Expected {expected}"),
        ));
    }
    let ctype = h
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_lowercase();
    let wanted = or("webhookContentType", "application/json");
    if !raw.is_empty() && !ctype.starts_with(&wanted) {
        return Err(ApiError::new(
            415,
            format!("Content-Type {ctype} not allowed. Expected {wanted}"),
        ));
    }
    let body = parse_body(&ctype, &raw)?;
    validate_shape(&start.data.inputs, &h, &body, &query)?;

    let mut p = Prediction::new(&id);
    p.chat_type = "WEBHOOK".into();
    p.internal = true;
    let signature = or("webhookSignatureHeader", "x-webhook-signature").to_lowercase();
    let headers: Map<String, Value> = h
        .iter()
        .map(|(k, v)| {
            let secret = matches!(k.as_str(), "authorization" | "cookie" | "x-api-key")
                || k.as_str() == signature;
            (
                k.to_string(),
                if secret {
                    json!("[REDACTED]")
                } else {
                    json!(v.to_str().unwrap_or(""))
                },
            )
        })
        .collect();
    p.webhook = Some(json!({"body": body, "headers": headers, "query": query}));

    let watched = crate::listener::observers(&s, &id).await;
    if let Some(o) = &watched {
        p.sink = o.wrap(p.sink);
        p.streaming = true;
    }
    let chat_id = p.chat_id.clone();
    let also = watched.clone();
    let done = move |r: &ApiResult<Value>| {
        if let Some(o) = &watched {
            o.end(&chat_id, r);
        }
    };
    match or("webhookResponseMode", "sync").as_str() {
        "async" => {
            let (url, secret) = (
                start.input_str("callbackUrl"),
                start.input_str("callbackSecret"),
            );
            if !url.is_empty() && !url.starts_with("http://") && !url.starts_with("https://") {
                return Err(ApiError::bad_request(
                    "Invalid callbackUrl: must be a valid http or https URL",
                ));
            }
            let chat_id = p.chat_id.clone();
            let accepted = json!({"chatId": chat_id, "status": "PROCESSING"});
            tokio::spawn(async move {
                let r = run_prediction(&s, p).await;
                done(&r);
                let payload = match r {
                    Ok(v) => {
                        json!({"status": if v["status"] == "STOPPED" { "STOPPED" } else { "SUCCESS" }, "chatId": chat_id, "data": v})
                    }
                    Err(e) => json!({"status": "ERROR", "chatId": chat_id, "error": e.message}),
                };
                if !url.is_empty() {
                    send_callback(&url, &secret, payload.to_string()).await;
                }
            });
            Ok((StatusCode::ACCEPTED, Json(accepted)).into_response())
        }
        "stream" => {
            let live = Arc::new(LiveRun::default());
            p.sink = match also {
                Some(o) => o.wrap(live.clone()),
                None => live.clone(),
            };
            p.streaming = true;
            let resp = live.response();
            tokio::spawn(async move {
                done(&run_streamed(&s, p, &live).await);
            });
            Ok(resp)
        }
        _ => {
            let run = async move {
                let r = run_prediction(&s, p).await;
                done(&r);
                r
            };
            let r = tokio::spawn(run).await.map_err(ApiError::internal)?;
            Ok(Json(r?).into_response())
        }
    }
}

async fn send_callback(url: &str, secret: &str, body: String) {
    let mut req = vibeflow_llm::http_client()
        .post(url)
        .header("content-type", "application/json")
        .timeout(Duration::from_secs(30));
    if !secret.is_empty()
        && let Ok(mut mac) = Hmac::<Sha256>::new_from_slice(secret.as_bytes())
    {
        mac.update(body.as_bytes());
        req = req.header(
            "X-VibeFlow-Signature",
            format!("sha256={}", hex::encode(mac.finalize().into_bytes())),
        );
    }
    match req.body(body).send().await {
        Ok(r) if !r.status().is_success() => {
            tracing::warn!("webhook callback answered {}", r.status())
        }
        Err(e) => tracing::warn!("webhook callback failed: {e}"),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn visual_picker_to_cron() {
        let c = |v: Value| resolve_cron(v.as_object().unwrap());
        assert_eq!(
            c(json!({"scheduleFrequency": "hourly", "scheduleOnMinute": 5})).unwrap(),
            "5 * * * *"
        );
        assert_eq!(c(json!({"scheduleFrequency": "weekly", "scheduleOnTime": "09:30", "scheduleOnDayOfWeek": "[\"1\",\"5\"]"})).unwrap(), "30 9 * * 1,5");
        assert_eq!(
            c(json!({"scheduleFrequency": "daily"})).unwrap_err(),
            "On Time is required for daily frequency"
        );
        assert_eq!(
            c(json!({"scheduleType": "cronExpression", "scheduleCronExpression": "* *"}))
                .unwrap_err()
                .split(' ')
                .next(),
            Some("Cron")
        );
        assert_eq!(c(json!({"scheduleType": "cronExpression", "scheduleCronExpression": "0 0 * * *", "scheduleTimezone": "Mars/X"})).unwrap_err(), "Invalid timezone: Mars/X");
    }

    #[test]
    fn weekday_numbers_follow_the_cron_convention() {
        // 2026-12-14 is a Monday.
        let after = DateTime::parse_from_rfc3339("2026-12-14T00:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        assert_eq!(
            next_run("0 9 * * 1", "UTC", after)
                .unwrap()
                .unwrap()
                .to_rfc3339(),
            "2026-12-14T09:00:00+00:00"
        );
        assert_eq!(
            next_run("0 9 * * 0", "", after)
                .unwrap()
                .unwrap()
                .to_rfc3339(),
            "2026-12-20T09:00:00+00:00"
        );
        assert_eq!(
            next_run("0 9 * * 1", "Europe/Paris", after)
                .unwrap()
                .unwrap()
                .to_rfc3339(),
            "2026-12-14T08:00:00+00:00"
        );
    }

    #[test]
    fn form_encoded_payload() {
        assert_eq!(
            parse_body("application/x-www-form-urlencoded", b"a=1+2&b=%C3%A9").unwrap(),
            json!({"a": "1 2", "b": "é"})
        );
        assert_eq!(
            parse_body(
                "application/x-www-form-urlencoded",
                b"payload=%7B%22x%22%3A1%7D"
            )
            .unwrap(),
            json!({"x": 1})
        );
        assert!(parse_body("application/json", b"{").is_err());
    }
}
