//! Workspace export and import (`EXPORT_IMPORT.md`).
//!
//! The file is cleaned by the server: credential identifiers and secret inputs never leave it.

use crate::auth::User;
use crate::error::{ApiError, ApiResult};
use crate::marketplace::export_flow_data;
use crate::state::{AppState, obj};
use axum::Json;
use axum::extract::State;
use serde_json::{Map, Value, json};
use std::collections::{HashMap, HashSet};
use vibeflow_db::schema::Table;
use vibeflow_db::{Cond, Query, schema, str_col};

type Row = Map<String, Value>;

/// Selection key, file key, table, exported columns. Flows come first: the messages refer to them.
const ENTITIES: &[(&str, &str, &Table, &[&str])] = &[
    (
        "agentflowv2",
        "WorkflowFolder",
        &schema::WORKFLOW_FOLDER,
        &["id", "name", "parentId", "icon"],
    ),
    (
        "agentflowv2",
        "AgentFlowV2",
        &schema::CHAT_FLOW,
        &[
            "id",
            "name",
            "flowData",
            "type",
            "category",
            "chatbotConfig",
            "folderId",
        ],
    ),
    (
        "tool",
        "Tool",
        &schema::TOOL,
        &[
            "id",
            "name",
            "description",
            "color",
            "iconSrc",
            "schema",
            "func",
        ],
    ),
    (
        "variable",
        "Variable",
        &schema::VARIABLE,
        &["id", "name", "value", "type"],
    ),
    (
        "custom_template",
        "CustomTemplate",
        &schema::CUSTOM_TEMPLATE,
        &[
            "id",
            "name",
            "flowData",
            "description",
            "badge",
            "framework",
            "usecases",
            "type",
            "createdDate",
            "updatedDate",
        ],
    ),
    (
        "execution",
        "Execution",
        &schema::EXECUTION,
        &[
            "id",
            "executionData",
            "state",
            "agentflowId",
            "sessionId",
            "action",
            "isPublic",
            "createdDate",
            "updatedDate",
            "stoppedDate",
        ],
    ),
    (
        "chat_message",
        "ChatMessage",
        &schema::CHAT_MESSAGE,
        &[
            "id",
            "role",
            "chatflowid",
            "executionId",
            "content",
            "sourceDocuments",
            "usedTools",
            "fileAnnotations",
            "fileUploads",
            "artifacts",
            "action",
            "chatType",
            "chatId",
            "memoryType",
            "sessionId",
            "createdDate",
        ],
    ),
    (
        "chat_feedback",
        "ChatMessageFeedback",
        &schema::CHAT_MESSAGE_FEEDBACK,
        &[
            "id",
            "chatflowid",
            "chatId",
            "messageId",
            "rating",
            "content",
            "createdDate",
        ],
    ),
];

/// Tables without a `workspaceId` column: attached to the flows of the workspace.
fn by_flow(key: &str) -> bool {
    matches!(key, "ChatMessage" | "ChatMessageFeedback")
}

pub async fn export(
    State(s): State<AppState>,
    user: User,
    Json(sel): Json<Map<String, Value>>,
) -> ApiResult {
    user.need("workspace:export")?;
    if let Some((k, _)) = sel.iter().find(|(_, v)| !v.is_boolean()) {
        return Err(ApiError::bad_request(format!(
            "Invalid {k} property in ExportInput object"
        )));
    }
    let flows: Vec<Value> =
        s.db.find(
            &schema::CHAT_FLOW,
            &Query::new()
                .eq("workspaceId", user.ws())
                .eq("type", "AGENTFLOW"),
        )
        .await?
        .iter()
        .map(|f| f["id"].clone())
        .collect();
    let mut out = obj([("FileDefaultName", json!("ExportData.json"))]);
    for (select, key, table, cols) in ENTITIES {
        let rows = if sel.get(*select) != Some(&json!(true)) {
            vec![]
        } else if by_flow(key) {
            s.db.find(
                table,
                &Query::new()
                    .cond(Cond::In("chatflowid", flows.clone()))
                    .order("createdDate", false),
            )
            .await?
        } else {
            s.db.find(table, &Query::new().eq("workspaceId", user.ws()))
                .await?
        };
        let rows: Vec<Value> = rows
            .into_iter()
            .filter(|r| *key != "AgentFlowV2" || str_col(r, "type") == "AGENTFLOW")
            .map(|r| {
                let mut r: Row = r
                    .into_iter()
                    .filter(|(k, _)| cols.contains(&k.as_str()))
                    .collect();
                if *key == "AgentFlowV2" {
                    r.insert(
                        "flowData".into(),
                        json!(export_flow_data(str_col(&r, "flowData"))),
                    );
                }
                if *key == "Execution" {
                    let mut d: Value = serde_json::from_str(str_col(&r, "executionData"))
                        .unwrap_or_else(|_| json!([]));
                    vibeflow_engine::remove_credential_ids(&mut d);
                    r.insert("executionData".into(), json!(d.to_string()));
                }
                Value::Object(r)
            })
            .collect();
        out.insert(key.to_string(), json!(rows));
    }
    Ok(Json(Value::Object(out)))
}

/// Replaces identifiers where they are a whole value (also inside JSON stored as text), never
/// inside a sentence.
fn remap(v: &mut Value, ids: &HashMap<String, String>) {
    match v {
        Value::Object(m) => m.values_mut().for_each(|x| remap(x, ids)),
        Value::Array(a) => a.iter_mut().for_each(|x| remap(x, ids)),
        Value::String(s) => {
            if let Some(n) = ids.get(s.as_str()) {
                *s = n.clone();
            } else if let Some(n) = s.strip_prefix("customTool:").and_then(|i| ids.get(i)) {
                *s = format!("customTool:{n}");
            } else if s.starts_with(['{', '['])
                && let Ok(mut inner) = serde_json::from_str::<Value>(s)
            {
                let before = inner.clone();
                remap(&mut inner, ids);
                if inner != before {
                    *s = inner.to_string();
                }
            }
        }
        _ => {}
    }
}

fn strip_nul(v: &mut Value) {
    match v {
        Value::Object(m) => m.values_mut().for_each(strip_nul),
        Value::Array(a) => a.iter_mut().for_each(strip_nul),
        Value::String(s) if s.contains('\0') => *s = s.replace('\0', ""),
        _ => {}
    }
}

pub async fn import(
    State(s): State<AppState>,
    user: User,
    Json(mut data): Json<Value>,
) -> ApiResult {
    user.need("workspace:import")?;
    if !data.is_object()
        || !ENTITIES
            .iter()
            .any(|(_, k, ..)| data.get(*k).is_some_and(Value::is_array))
    {
        return Err(ApiError::bad_request("Invalid Imported File"));
    }
    strip_nul(&mut data);
    let mut ids: HashMap<String, String> = HashMap::new();
    for (_, key, table, _) in ENTITIES {
        let given: Vec<Value> = data[*key]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|r| r["id"].is_string())
            .map(|r| r["id"].clone())
            .collect();
        for chunk in given.chunks(900) {
            for r in
                s.db.find(table, &Query::new().cond(Cond::In("id", chunk.to_vec())))
                    .await?
            {
                ids.insert(str_col(&r, "id").to_string(), vibeflow_core::new_id());
            }
        }
    }
    // Messages and executions are kept when their flow is in the file or in the workspace.
    let mut flows: HashSet<String> =
        s.db.find(
            &schema::CHAT_FLOW,
            &Query::new().eq("workspaceId", user.ws()),
        )
        .await?
        .iter()
        .map(|f| str_col(f, "id").to_string())
        .collect();
    // A flow of another export may name a folder that is not in the file.
    let folders: HashSet<String> = data["WorkflowFolder"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|f| f["id"].as_str())
        .map(|id| ids.get(id).cloned().unwrap_or_else(|| id.to_string()))
        .collect();
    let mut done: Vec<(&Table, String)> = vec![];
    let mut counts = Map::new();
    let mut moved: Vec<String> = vec![];
    let result: Result<(), ApiError> = async {
        for (_, key, table, cols) in ENTITIES {
            let mut n = 0;
            for r in data[*key].as_array().cloned().unwrap_or_default() {
                let Value::Object(r) = r else { continue };
                let mut r: Row = r
                    .into_iter()
                    .filter(|(k, _)| cols.contains(&k.as_str()))
                    .collect();
                for v in r.values_mut() {
                    remap(v, &ids);
                }
                for k in ["folderId", "parentId"] {
                    if r.get(k).is_some_and(|v| !v.as_str().is_some_and(|f| folders.contains(f))) {
                        r.insert(k.into(), Value::Null);
                    }
                }
                match *key {
                    "WorkflowFolder" => {
                        let icon = r.get("icon").map(crate::folders::icon);
                        r.insert("icon".into(), icon.transpose()?.unwrap_or(Value::Null));
                    }
                    "AgentFlowV2" => {
                        let mut flow = vibeflow_flow_model::FlowData::parse(str_col(
                            &r, "flowData",
                        ))
                        .map_err(|e| {
                            ApiError::bad_request(format!(
                                "Invalid flow {}: {e}",
                                str_col(&r, "name")
                            ))
                        })?;
                        let servers = vibeflow_flow_model::agentflow::adapt_tools(&mut flow);
                        if !servers.is_empty() {
                            moved.extend(
                                servers
                                    .iter()
                                    .map(|m| format!("{} / {m}", str_col(&r, "name"))),
                            );
                            r.insert("flowData".into(), json!(flow.to_json()));
                        }
                        r.insert("type".into(), json!("AGENTFLOW"));
                    }
                    "Variable" if str_col(&r, "type") == "runtime" => continue,
                    "Execution" if !flows.contains(str_col(&r, "agentflowId")) => continue,
                    k if by_flow(k) && !flows.contains(str_col(&r, "chatflowid")) => continue,
                    _ => {}
                }
                if !by_flow(key) {
                    r.insert("workspaceId".into(), json!(user.ws()));
                }
                let row = s.db.insert(table, r).await?;
                let id = str_col(&row, "id").to_string();
                if *key == "AgentFlowV2" {
                    crate::triggers::sync_schedule(&s, &row).await?;
                    flows.insert(id.clone());
                }
                done.push((table, id));
                n += 1;
            }
            counts.insert(key.to_string(), json!(n));
        }
        Ok(())
    }
    .await;
    if let Err(e) = result {
        // All or nothing: the rows already written are removed.
        for (table, id) in done.iter().rev() {
            s.db.delete(table, id).await?;
            s.db.delete_where(
                &schema::SCHEDULE_RECORD,
                &Query::new().eq("targetId", id.as_str()),
            )
            .await?;
        }
        return Err(e);
    }
    // Categories of the original format that this product does not handle.
    let ignored: Vec<&str> = [
        "AgentFlow",
        "ChatFlow",
        "AssistantCustom",
        "AssistantFlow",
        "AssistantOpenAI",
        "AssistantAzure",
        "DocumentStore",
        "DocumentStoreFileChunk",
    ]
    .into_iter()
    .filter(|k| data[*k].as_array().is_some_and(|a| !a.is_empty()))
    .collect();
    Ok(Json(
        json!({"message": "success", "imported": counts, "ignored": ignored, "movedToMcpServers": moved}),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identifiers_are_replaced_as_whole_values() {
        let ids = HashMap::from([("A-1".to_string(), "B-2".to_string())]);
        let mut v = json!({"chatflowid": "A-1", "content": "see A-1 please", "flowData": "{\"x\":\"A-1\",\"t\":\"customTool:A-1\"}"});
        remap(&mut v, &ids);
        assert_eq!(v["chatflowid"], "B-2");
        assert_eq!(v["content"], "see A-1 please");
        assert_eq!(
            serde_json::from_str::<Value>(v["flowData"].as_str().unwrap()).unwrap(),
            json!({"x": "B-2", "t": "customTool:B-2"})
        );
    }
}
