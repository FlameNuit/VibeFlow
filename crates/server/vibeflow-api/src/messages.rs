//! Messages of an agentflow, their feedback, their statistics and the contacts (`FONCTIONNALITES/25`).

use crate::auth::{MaybeUser, User};
use crate::crud::{Qs, deleted, owned, paging, required};
use crate::error::{ApiError, ApiResult};
use crate::state::{AppState, obj};
use axum::Json;
use axum::extract::{Path, Query as Params, State};
use axum::http::HeaderMap;
use serde_json::{Map, Value, json};
use std::collections::{HashMap, HashSet};
use vibeflow_db::{Cond, Query, json_col, schema, str_col};

type Row = Map<String, Value>;

const FLOW_VIEW: &str = "agentflows:view,agentflows:update,chatflows:view,chatflows:update";
const FLOW_EDIT: &str = "agentflows:create,agentflows:update,chatflows:create,chatflows:update";
const RATINGS: [&str; 2] = ["THUMBS_UP", "THUMBS_DOWN"];
/// Identifiers sent in one query.
const CHUNK: usize = 500;

/// Values of a filter: a list, its JSON text or names separated by commas.
fn several(v: Option<Value>) -> Vec<String> {
    let v = match v {
        Some(Value::String(t)) => serde_json::from_str::<Value>(&t)
            .ok()
            .filter(Value::is_array)
            .unwrap_or_else(|| t.split(',').map(|x| json!(x.trim())).collect()),
        v => v.unwrap_or_default(),
    };
    let l = v.as_array().into_iter().flatten();
    l.filter_map(Value::as_str)
        .filter(|t| !t.is_empty())
        .map(str::to_string)
        .collect()
}

/// Messages of a flow kept by the filters of a request. Evaluations are left out unless they are asked for.
struct Filter {
    query: Query,
    ratings: Vec<String>,
}

impl Filter {
    fn read(flow: &str, get: impl Fn(&str) -> Option<Value>) -> Result<Self, ApiError> {
        let text = |k: &str| {
            get(k)
                .and_then(|v| v.as_str().map(str::to_string))
                .filter(|v| !v.is_empty())
        };
        let mut query = Query::new()
            .eq("chatflowid", flow)
            .eq_opt("id", text("messageId"))
            .eq_opt("chatId", text("chatId"))
            .eq_opt("sessionId", text("sessionId"))
            .eq_opt("memoryType", text("memoryType"));
        let types = several(get("chatType"));
        query = query.cond(if types.is_empty() {
            Cond::Ne("chatType", json!("EVALUATION"))
        } else {
            Cond::In("chatType", types.into_iter().map(Value::String).collect())
        });
        if let Some(d) = text("startDate") {
            query = query.cond(Cond::Gte("createdDate", json!(d)));
        }
        if let Some(d) = text("endDate") {
            query = query.cond(Cond::Lte("createdDate", json!(d)));
        }
        let ratings = several(get("feedbackType"));
        if ratings.iter().any(|r| !RATINGS.contains(&r.as_str())) {
            return Err(ApiError::bad_request("Invalid feedbackType"));
        }
        Ok(Self { query, ratings })
    }

    fn of_query(flow: &str, q: &HashMap<String, String>) -> Result<Self, ApiError> {
        Self::read(flow, |k| q.get(k).map(|v| json!(v)))
    }
}

/// Messages chosen by the filters, oldest first.
struct Chosen {
    /// `id`, `sessionId` and `chatId` only: a flow may have many messages with large documents.
    rows: Vec<Row>,
    /// Feedback of the flow by message, limited to the ratings of the filter.
    feedback: HashMap<String, Row>,
}

impl Chosen {
    fn sessions(&self) -> usize {
        let s: HashSet<&str> = self.rows.iter().map(|m| str_col(m, "sessionId")).collect();
        s.len()
    }

    /// Keeps one page of conversations, the last used first.
    fn page(&mut self, page: usize, size: usize) {
        let mut seen = HashSet::new();
        let kept: HashSet<String> = (self.rows.iter().rev())
            .map(|m| str_col(m, "sessionId"))
            .filter(|s| seen.insert(*s))
            .skip((page - 1) * size)
            .take(size)
            .map(str::to_string)
            .collect();
        self.rows.retain(|m| kept.contains(str_col(m, "sessionId")));
    }

    fn ids(&self) -> Vec<Value> {
        self.rows.iter().map(|m| m["id"].clone()).collect()
    }

    /// The whole messages, in the same order.
    async fn load(&self, s: &AppState) -> Result<Vec<Row>, ApiError> {
        let mut found = HashMap::new();
        for ids in self.ids().chunks(CHUNK) {
            let q = Query::new().cond(Cond::In("id", ids.to_vec()));
            for m in s.db.find(&schema::CHAT_MESSAGE, &q).await? {
                found.insert(str_col(&m, "id").to_string(), m);
            }
        }
        let rows = self.rows.iter();
        Ok(rows
            .filter_map(|m| found.remove(str_col(m, "id")))
            .collect())
    }
}

async fn choose(s: &AppState, flow: &str, f: &Filter) -> Result<Chosen, ApiError> {
    let light = f.query.clone().order("createdDate", false);
    let light = light.only(&["id", "sessionId", "chatId"]);
    let mut rows = s.db.find(&schema::CHAT_MESSAGE, &light).await?;
    let all = Query::new().eq("chatflowid", flow);
    let feedback: HashMap<String, Row> = (s.db.find(&schema::CHAT_MESSAGE_FEEDBACK, &all).await?)
        .into_iter()
        .filter(|b| f.ratings.is_empty() || f.ratings.iter().any(|r| r == str_col(b, "rating")))
        .map(|b| (str_col(&b, "messageId").to_string(), b))
        .collect();
    if !f.ratings.is_empty() {
        // A rated answer comes with the message before it, its question.
        let mut keep = vec![false; rows.len()];
        let mut last: HashMap<&str, usize> = HashMap::new();
        for (i, m) in rows.iter().enumerate() {
            let before = last.insert(str_col(m, "sessionId"), i);
            if feedback.contains_key(str_col(m, "id")) {
                keep[i] = true;
                if let Some(b) = before {
                    keep[b] = true;
                }
            }
        }
        let mut keep = keep.into_iter();
        rows.retain(|_| keep.next() == Some(true));
    }
    Ok(Chosen { rows, feedback })
}

/// Traces of the executions of these messages, by execution.
async fn traces(s: &AppState, rows: &[Row]) -> Result<HashMap<String, Value>, ApiError> {
    let mut ids: Vec<Value> = (rows.iter())
        .filter(|r| !str_col(r, "executionId").is_empty())
        .map(|r| r["executionId"].clone())
        .collect();
    ids.dedup();
    let mut out = HashMap::new();
    for ids in ids.chunks(CHUNK) {
        let q = Query::new().cond(Cond::In("id", ids.to_vec()));
        for e in s.db.find(&schema::EXECUTION, &q).await? {
            out.insert(
                str_col(&e, "id").to_string(),
                json!({"executionData": json_col(&e, "executionData"), "state": e["state"]}),
            );
        }
    }
    Ok(out)
}

/// `page` and `limit` count conversations, not messages; `trace=true` adds the execution of each answer.
async fn message_list(
    s: &AppState,
    user: &User,
    id: &str,
    q: &HashMap<String, String>,
    internal: bool,
) -> ApiResult {
    user.need(FLOW_VIEW)?;
    owned(s, &schema::CHAT_FLOW, user, id, "Chatflow").await?;
    let f = Filter::read(id, |k| match k {
        "chatType" if internal => Some(json!("INTERNAL")),
        k => q.get(k).map(|v| json!(v)),
    })?;
    let mut chosen = choose(s, id, &f).await?;
    if let (Some(p), Some(l)) = paging(q)?
        && p > 0
        && l > 0
    {
        chosen.page(p as usize, l as usize);
    }
    let mut rows = chosen.load(s).await?;
    let traces = if internal || q.get("trace").is_some_and(|t| t == "true") {
        traces(s, &rows).await?
    } else {
        HashMap::new()
    };
    for r in &mut rows {
        for k in [
            "sourceDocuments",
            "usedTools",
            "artifacts",
            "action",
            "fileUploads",
            "fileAnnotations",
            "followUpPrompts",
        ] {
            if let Some(v) = json_col(r, k) {
                r.insert(k.into(), v);
            }
        }
        if let Some(f) = chosen.feedback.get(str_col(r, "id")) {
            r.insert("feedback".into(), Value::Object(f.clone()));
        }
        if let Some(e) = traces.get(str_col(r, "executionId")) {
            r.insert("execution".into(), e.clone());
        }
    }
    if q.get("order")
        .is_some_and(|o| o.eq_ignore_ascii_case("desc"))
    {
        rows.reverse();
    }
    Ok(Json(json!(rows)))
}

pub async fn messages(
    State(s): State<AppState>,
    user: User,
    Path(id): Path<String>,
    Params(q): Qs,
) -> ApiResult {
    message_list(&s, &user, &id, &q, false).await
}

pub async fn internal_messages(
    State(s): State<AppState>,
    user: User,
    Path(id): Path<String>,
    Params(q): Qs,
) -> ApiResult {
    message_list(&s, &user, &id, &q, true).await
}

/// Deletes the messages that the same filters show.
pub async fn messages_delete(
    State(s): State<AppState>,
    user: User,
    Path(id): Path<String>,
    Params(q): Qs,
) -> ApiResult {
    user.need(FLOW_EDIT)?;
    let flow = owned(&s, &schema::CHAT_FLOW, &user, &id, "Chatflow").await?;
    let chosen = choose(&s, &id, &Filter::of_query(&id, &q)?).await?;
    let mut n = 0;
    for ids in chosen.ids().chunks(CHUNK) {
        let of = |c| Query::new().cond(Cond::In(c, ids.to_vec()));
        s.db.delete_where(&schema::CHAT_MESSAGE_FEEDBACK, &of("messageId"))
            .await?;
        n += s.db.delete_where(&schema::CHAT_MESSAGE, &of("id")).await?;
    }
    // The files go with the last message of their conversation.
    let chats: HashSet<&str> = chosen.rows.iter().map(|m| str_col(m, "chatId")).collect();
    for chat in chats {
        let left = Query::new()
            .eq("chatflowid", id.as_str())
            .eq("chatId", chat);
        if s.db.count(&schema::CHAT_MESSAGE, &left).await? == 0 {
            crate::storage::remove_chat(&s, &flow, chat).await;
        }
    }
    Ok(deleted(n))
}

pub async fn flow_stats(
    State(s): State<AppState>,
    user: User,
    Path(id): Path<String>,
    Params(q): Qs,
) -> ApiResult {
    user.need(FLOW_VIEW)?;
    owned(&s, &schema::CHAT_FLOW, &user, &id, "Chatflow").await?;
    let c = choose(&s, &id, &Filter::of_query(&id, &q)?).await?;
    let given: Vec<&Row> = (c.rows.iter())
        .filter_map(|m| c.feedback.get(str_col(m, "id")))
        .collect();
    let good = given.iter().filter(|f| str_col(f, "rating") == RATINGS[0]);
    Ok(Json(json!({
        "totalSessions": c.sessions(),
        "totalMessages": c.rows.len(),
        "totalFeedback": given.len(),
        "positiveFeedback": good.count(),
    })))
}

/// Name of a `chatType` in the exported file.
fn source(chat_type: &str) -> &str {
    match chat_type {
        "INTERNAL" => "UI",
        "EXTERNAL" => "API/Embed",
        "MCP" => "MCP",
        "SCHEDULED" => "Scheduled",
        "WEBHOOK" => "Webhook",
        "EVALUATION" => "Evaluation",
        "CHATBOT" => "ChatBot",
        _ => "Unknown",
    }
}

/// `POST /export-import/chatflow-messages`: the conversations kept by the filters, the last used first.
pub async fn export(
    State(s): State<AppState>,
    user: User,
    Json(b): Json<Map<String, Value>>,
) -> ApiResult {
    user.need("workspace:export")?;
    let id = required(&b, "chatflowId")?;
    owned(&s, &schema::CHAT_FLOW, &user, &id, "Chatflow").await?;
    let f = Filter::read(&id, |k| b.get(k).cloned())?;
    let chosen = choose(&s, &id, &f).await?;
    let mut out: Vec<(String, Value)> = vec![];
    let mut place: HashMap<String, usize> = HashMap::new();
    for m in chosen.load(&s).await?.iter().rev() {
        let (chat, session) = (str_col(m, "chatId"), str_col(m, "sessionId"));
        let bot = str_col(m, "role") == "apiMessage";
        let mut line = json!({
            "content": m["content"], "role": if bot { "bot" } else { "user" }, "time": m["createdDate"],
        });
        let files = json_col(m, "fileUploads").unwrap_or_default();
        // Inside the storage of the server, whose own address is not told.
        let paths: Vec<String> = (files.as_array().into_iter().flatten())
            .filter(|f| {
                let kind = f["type"].as_str().unwrap_or("");
                kind.starts_with("stored-file")
            })
            .filter_map(|f| Some(format!("{id}/{chat}/{}", f["name"].as_str()?)))
            .collect();
        if !paths.is_empty() {
            line["filePaths"] = json!(paths);
        }
        for k in [
            "sourceDocuments",
            "usedTools",
            "fileAnnotations",
            "artifacts",
        ] {
            if let Some(v) = json_col(m, k).filter(|v| !v.is_null()) {
                line[k] = v;
            }
        }
        if let Some(f) = chosen.feedback.get(str_col(m, "id")) {
            line["feedback"] = f["content"].clone();
            line["rating"] = f["rating"].clone();
        }
        let i = *place.entry(session.to_string()).or_insert_with(|| {
            let c = json!({
                "id": chat, "source": source(str_col(m, "chatType")), "sessionId": session,
                "memoryType": m["memoryType"], "email": m["leadEmail"], "messages": [],
            });
            out.push((session.to_string(), c));
            out.len() - 1
        });
        if let Some(l) = out[i].1["messages"].as_array_mut() {
            l.push(line);
        }
    }
    for (_, c) in &mut out {
        if let Some(l) = c["messages"].as_array_mut() {
            l.reverse();
        }
    }
    Ok(Json(out.into_iter().map(|(_, c)| c).collect()))
}

// ------------------------------------------------------------------ feedback

/// Rating and comment of a request; what is not given is not changed.
fn opinion(b: &Row) -> Result<Row, ApiError> {
    let mut out = Row::new();
    if let Some(r) = b.get("rating").filter(|r| !r.is_null()) {
        if !r.as_str().is_some_and(|r| RATINGS.contains(&r)) {
            return Err(ApiError::bad_request("Invalid rating"));
        }
        out.insert("rating".into(), r.clone());
    }
    if let Some(c) = b.get("content").and_then(Value::as_str) {
        let c: String = c.chars().take(5000).collect();
        out.insert("content".into(), json!(c));
    }
    Ok(out)
}

/// The conversation and the flow named by a request must be those of the message.
fn consistent(b: &Row, of: &Row) -> Result<(), ApiError> {
    for (k, what) in [("chatId", "chat"), ("chatflowid", "chatflow")] {
        let given = b.get(k).and_then(Value::as_str).unwrap_or("");
        if !given.is_empty() && given != str_col(of, k) {
            return Err(ApiError::bad_request(format!(
                "Inconsistent {what} ID: the message does not belong to {what} {given}"
            )));
        }
    }
    Ok(())
}

/// Refuses the sites that the flow does not accept.
async fn from_allowed_site(s: &AppState, flow: &str, h: &HeaderMap) -> Result<(), ApiError> {
    match s.db.get(&schema::CHAT_FLOW, flow).await? {
        Some(f) => crate::predict::check_origin(s, &f, h),
        None => Ok(()),
    }
}

/// Public: the message must exist and belong to the flow of the URL. One feedback by message.
pub async fn feedback_create(
    State(s): State<AppState>,
    Path(id): Path<String>,
    h: HeaderMap,
    Json(b): Json<Map<String, Value>>,
) -> ApiResult {
    from_allowed_site(&s, &id, &h).await?;
    let message = (b.get("messageId").and_then(Value::as_str))
        .filter(|m| !m.is_empty())
        .ok_or_else(|| ApiError::bad_request("Message ID is required"))?;
    let mut row = opinion(&b)?;
    if !row.contains_key("rating") {
        return Err(ApiError::bad_request("Invalid rating"));
    }
    let q = Query::new().eq("id", message).eq("chatflowid", id.as_str());
    let m = s.db.find_one(&schema::CHAT_MESSAGE, &q).await?;
    let m = m.ok_or_else(|| ApiError::not_found(format!("Message with ID {message} not found")))?;
    consistent(&b, &m)?;
    let t = &schema::CHAT_MESSAGE_FEEDBACK;
    let known = Query::new().eq("messageId", message);
    if let Some(old) = s.db.find_one(t, &known).await? {
        let new = s.db.update(t, str_col(&old, "id"), row).await?;
        return Ok(Json(json!(new)));
    }
    row.entry("content").or_insert(json!(""));
    row.extend(obj([
        ("chatflowid", json!(id)),
        ("chatId", m["chatId"].clone()),
        ("messageId", json!(message)),
    ]));
    Ok(Json(Value::Object(s.db.insert(t, row).await?)))
}

/// Public, as in the original: only the author of a feedback receives its identifier.
pub async fn feedback_update(
    State(s): State<AppState>,
    Path(id): Path<String>,
    h: HeaderMap,
    Json(b): Json<Map<String, Value>>,
) -> ApiResult {
    let t = &schema::CHAT_MESSAGE_FEEDBACK;
    let missing = || ApiError::not_found(format!("Feedback with ID {id} not found"));
    let old = s.db.get(t, &id).await?.ok_or_else(missing)?;
    from_allowed_site(&s, str_col(&old, "chatflowid"), &h).await?;
    consistent(&b, &old)?;
    let new = opinion(&b)?;
    if new.is_empty() {
        return Ok(Json(Value::Object(old)));
    }
    let row = s.db.update(t, &id, new).await?.ok_or_else(missing)?;
    Ok(Json(Value::Object(row)))
}

pub async fn feedback_list(
    State(s): State<AppState>,
    MaybeUser(u): MaybeUser,
    Path(id): Path<String>,
    Params(q): Qs,
) -> ApiResult {
    let u = u.ok_or_else(ApiError::unauthorized)?;
    owned(&s, &schema::CHAT_FLOW, &u, &id, "Chatflow").await?;
    let get = |k: &str| q.get(k).filter(|v| !v.is_empty()).cloned();
    let oldest = get("order").is_some_and(|o| o.eq_ignore_ascii_case("asc"));
    let mut query = Query::new()
        .eq("chatflowid", id.as_str())
        .eq_opt("chatId", get("chatId"))
        .order("createdDate", !oldest);
    if let Some(d) = get("startDate") {
        query = query.cond(Cond::Gte("createdDate", json!(d)));
    }
    if let Some(d) = get("endDate") {
        query = query.cond(Cond::Lte("createdDate", json!(d)));
    }
    Ok(Json(json!(
        s.db.find(&schema::CHAT_MESSAGE_FEEDBACK, &query).await?
    )))
}

// ------------------------------------------------------------------ contacts

pub async fn lead_create(
    State(s): State<AppState>,
    h: HeaderMap,
    Json(b): Json<Map<String, Value>>,
) -> ApiResult {
    let flow = required(&b, "chatflowid")?;
    let row =
        s.db.get(&schema::CHAT_FLOW, &flow)
            .await?
            .ok_or_else(|| ApiError::not_found(format!("Chatflow {flow} not found")))?;
    crate::predict::check_origin(&s, &row, &h)?;
    let field = |k: &str| {
        json!(
            b.get(k)
                .and_then(Value::as_str)
                .map(|v| v.chars().take(500).collect::<String>())
        )
    };
    let chat = b
        .get("chatId")
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or_else(vibeflow_core::new_id);
    let row = obj([
        ("chatflowid", json!(flow)),
        ("chatId", json!(chat)),
        ("name", field("name")),
        ("email", field("email")),
        ("phone", field("phone")),
    ]);
    Ok(Json(Value::Object(s.db.insert(&schema::LEAD, row).await?)))
}

pub async fn leads_list(
    State(s): State<AppState>,
    MaybeUser(u): MaybeUser,
    Path(id): Path<String>,
) -> ApiResult {
    let u = u.ok_or_else(ApiError::unauthorized)?;
    owned(&s, &schema::CHAT_FLOW, &u, &id, "Chatflow").await?;
    Ok(Json(json!(
        s.db.find(
            &schema::LEAD,
            &Query::new()
                .eq("chatflowid", id.as_str())
                .order("createdDate", true)
        )
        .await?
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: &str, session: &str) -> Row {
        obj([("id", json!(id)), ("sessionId", json!(session))])
    }

    #[test]
    fn lists_are_read_in_every_form() {
        for v in [json!(["A", "B"]), json!("[\"A\",\"B\"]"), json!("A, B")] {
            assert_eq!(several(Some(v)), ["A", "B"]);
        }
        assert!(several(None).is_empty() && several(Some(json!(""))).is_empty());
        assert!(Filter::read("f", |_| Some(json!("BAD"))).is_err());
    }

    #[test]
    fn a_page_is_made_of_conversations() {
        let rows = [("1", "a"), ("2", "b"), ("3", "a"), ("4", "c")];
        let all = || Chosen {
            rows: rows.iter().map(|(i, s)| row(i, s)).collect(),
            feedback: HashMap::new(),
        };
        let page = |n| {
            let mut c = all();
            c.page(n, 2);
            let ids = c.ids();
            ids.iter()
                .map(|v| v.as_str().unwrap().to_string())
                .collect::<Vec<_>>()
        };
        // The last used are c then a.
        assert_eq!(page(1), ["1", "3", "4"]);
        assert_eq!(page(2), ["2"]);
        assert_eq!((page(3).len(), all().sessions()), (0, 3));
    }
}
