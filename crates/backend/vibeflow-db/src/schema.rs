//! Static table definitions (must match the migrations of every engine).

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColKind {
    Text,
    Bool,
    Int,
    Date,
}

#[derive(Debug)]
pub struct Table {
    pub name: &'static str,
    pub pk: &'static str,
    /// Primary key generated as UUID v4 when missing.
    pub generated_id: bool,
    /// Non-empty for composite keys (e.g. `workspace_user`).
    pub composite_pk: &'static [&'static str],
    pub columns: &'static [(&'static str, ColKind)],
    pub created_cols: &'static [&'static str],
    pub updated_cols: &'static [&'static str],
}

impl Table {
    pub fn kind(&self, col: &str) -> Option<ColKind> {
        self.columns
            .iter()
            .find(|(c, _)| *c == col)
            .map(|(_, k)| *k)
    }
}

use ColKind::{Bool as B, Date as D, Int as I, Text as T};

const CU: &[&str] = &["createdDate"];
const UU: &[&str] = &["updatedDate"];

macro_rules! table {
    ($ident:ident, $name:literal, pk $pk:literal, gen $gen:literal, composite [$($cpk:literal),*], created $created:expr, updated $updated:expr, [$(($col:literal, $kind:expr)),* $(,)?]) => {
        pub static $ident: Table = Table {
            name: $name,
            pk: $pk,
            generated_id: $gen,
            composite_pk: &[$($cpk),*],
            columns: &[$(($col, $kind)),*],
            created_cols: $created,
            updated_cols: $updated,
        };
    };
}

table!(CHAT_FLOW, "chat_flow", pk "id", gen true, composite [], created CU, updated UU, [
    ("id", T), ("name", T), ("flowData", T), ("deployed", B), ("isPublic", B), ("apikeyid", T), ("chatbotConfig", T),
    ("apiConfig", T), ("analytic", T), ("speechToText", T), ("textToSpeech", T), ("followUpPrompts", T), ("category", T),
    ("type", T), ("mcpServerConfig", T), ("webhookSecret", T), ("webhookSecretConfigured", B), ("workspaceId", T),
    ("folderId", T), ("createdDate", D), ("updatedDate", D),
]);

table!(WORKFLOW_FOLDER, "workflow_folder", pk "id", gen true, composite [], created CU, updated UU, [
    ("id", T), ("name", T), ("parentId", T), ("icon", T), ("workspaceId", T), ("createdDate", D), ("updatedDate", D),
]);

table!(CHAT_MESSAGE, "chat_message", pk "id", gen true, composite [], created CU, updated &[], [
    ("id", T), ("role", T), ("chatflowid", T), ("executionId", T), ("content", T), ("sourceDocuments", T), ("usedTools", T),
    ("fileAnnotations", T), ("agentReasoning", T), ("reasonContent", T), ("fileUploads", T), ("artifacts", T), ("action", T),
    ("chatType", T), ("chatId", T), ("memoryType", T), ("sessionId", T), ("leadEmail", T), ("followUpPrompts", T), ("createdDate", D),
]);

table!(CHAT_MESSAGE_FEEDBACK, "chat_message_feedback", pk "id", gen true, composite [], created CU, updated &[], [
    ("id", T), ("chatflowid", T), ("chatId", T), ("messageId", T), ("rating", T), ("content", T), ("createdDate", D),
]);

table!(CREDENTIAL, "credential", pk "id", gen true, composite [], created CU, updated UU, [
    ("id", T), ("name", T), ("credentialName", T), ("encryptedData", T), ("workspaceId", T), ("createdDate", D), ("updatedDate", D),
]);

table!(TOOL, "tool", pk "id", gen true, composite [], created CU, updated UU, [
    ("id", T), ("name", T), ("description", T), ("color", T), ("iconSrc", T), ("schema", T), ("func", T), ("wasm", T), ("workspaceId", T),
    ("createdDate", D), ("updatedDate", D),
]);

table!(ASSISTANT, "assistant", pk "id", gen true, composite [], created CU, updated UU, [
    ("id", T), ("details", T), ("credential", T), ("iconSrc", T), ("type", T), ("workspaceId", T), ("createdDate", D), ("updatedDate", D),
]);

table!(VARIABLE, "variable", pk "id", gen true, composite [], created CU, updated UU, [
    ("id", T), ("name", T), ("value", T), ("type", T), ("workspaceId", T), ("createdDate", D), ("updatedDate", D),
]);

table!(APIKEY, "apikey", pk "id", gen false, composite [], created &[], updated UU, [
    ("id", T), ("apiKey", T), ("apiSecret", T), ("keyName", T), ("permissions", T), ("workspaceId", T), ("updatedDate", D),
]);

table!(UPSERT_HISTORY, "upsert_history", pk "id", gen true, composite [], created &["date"], updated &[], [
    ("id", T), ("chatflowid", T), ("result", T), ("flowData", T), ("date", D),
]);

table!(DOCUMENT_STORE, "document_store", pk "id", gen true, composite [], created CU, updated UU, [
    ("id", T), ("name", T), ("description", T), ("loaders", T), ("whereUsed", T), ("status", T), ("vectorStoreConfig", T),
    ("embeddingConfig", T), ("recordManagerConfig", T), ("workspaceId", T), ("pipelineVersion", I), ("kgEngine", T),
    ("kgConfig", T), ("retrievalConfig", T), ("kgStatus", T), ("createdDate", D), ("updatedDate", D),
]);

table!(DOCUMENT_STORE_FILE_CHUNK, "document_store_file_chunk", pk "id", gen true, composite [], created &[], updated &[], [
    ("id", T), ("docId", T), ("storeId", T), ("chunkNo", I), ("pageContent", T), ("metadata", T), ("segmentId", T),
    ("documentVersion", I), ("vectorId", T), ("graphHash", T),
]);

table!(DOCUMENT_STORE_VECTOR, "document_store_vector", pk "id", gen true, composite [], created &[], updated &[], [
    ("id", T), ("storeId", T), ("docId", T), ("chunkId", T), ("hash", T), ("model", T), ("embedding", T), ("pageContent", T),
    ("metadata", T),
]);

table!(DOCUMENT_STORE_SOURCE, "document_store_source", pk "id", gen true, composite [], created CU, updated UU, [
    ("id", T), ("storeId", T), ("loaderId", T), ("sourceId", T), ("uri", T), ("currentVersion", I), ("contentHash", T),
    ("processingMode", T), ("processingModel", T), ("pagesMax", I), ("status", T), ("createdDate", D), ("updatedDate", D),
]);

table!(DOCUMENT_STORE_SEGMENT, "document_store_segment", pk "id", gen true, composite [], created &[], updated &[], [
    ("id", T), ("storeId", T), ("sourceId", T), ("version", I), ("segmentIndex", I), ("pageStart", I), ("pageEnd", I),
    ("sectionPath", T), ("mdPath", T), ("metadata", T), ("status", T), ("promptVersion", T), ("error", T),
]);

table!(RAG_JOB, "rag_job", pk "id", gen true, composite [], created CU, updated &[], [
    ("id", T), ("storeId", T), ("sourceId", T), ("kind", T), ("status", T), ("progress", T), ("warnings", T), ("error", T),
    ("result", T), ("createdBy", T), ("createdDate", D), ("startedAt", D), ("endedAt", D),
]);

table!(LEAD, "lead", pk "id", gen true, composite [], created CU, updated &[], [
    ("id", T), ("name", T), ("email", T), ("phone", T), ("chatflowid", T), ("chatId", T), ("createdDate", D),
]);

table!(CUSTOM_TEMPLATE, "custom_template", pk "id", gen true, composite [], created CU, updated UU, [
    ("id", T), ("name", T), ("flowData", T), ("description", T), ("badge", T), ("framework", T), ("usecases", T), ("type", T),
    ("workspaceId", T), ("createdDate", D), ("updatedDate", D),
]);

table!(DATASET, "dataset", pk "id", gen true, composite [], created CU, updated UU, [
    ("id", T), ("name", T), ("description", T), ("workspaceId", T), ("createdDate", D), ("updatedDate", D),
]);

table!(DATASET_ROW, "dataset_row", pk "id", gen true, composite [], created &[], updated UU, [
    ("id", T), ("datasetId", T), ("input", T), ("output", T), ("sequenceNo", I), ("updatedDate", D),
]);

table!(EVALUATOR, "evaluator", pk "id", gen true, composite [], created CU, updated UU, [
    ("id", T), ("name", T), ("type", T), ("config", T), ("workspaceId", T), ("createdDate", D), ("updatedDate", D),
]);

table!(EVALUATION, "evaluation", pk "id", gen true, composite [], created &["runDate"], updated &[], [
    ("id", T), ("name", T), ("chatflowId", T), ("chatflowName", T), ("datasetId", T), ("datasetName", T), ("additionalConfig", T),
    ("average_metrics", T), ("status", T), ("evaluationType", T), ("workspaceId", T), ("runDate", D),
]);

table!(EVALUATION_RUN, "evaluation_run", pk "id", gen true, composite [], created &["runDate"], updated &[], [
    ("id", T), ("evaluationId", T), ("input", T), ("expectedOutput", T), ("actualOutput", T), ("metrics", T), ("llmEvaluators", T),
    ("evaluators", T), ("errors", T), ("runDate", D),
]);

table!(EXECUTION, "execution", pk "id", gen true, composite [], created CU, updated UU, [
    ("id", T), ("executionData", T), ("state", T), ("agentflowId", T), ("sessionId", T), ("action", T), ("isPublic", B),
    ("workspaceId", T), ("stoppedDate", D), ("createdDate", D), ("updatedDate", D),
]);

table!(CUSTOM_MCP_SERVER, "custom_mcp_server", pk "id", gen true, composite [], created CU, updated UU, [
    ("id", T), ("name", T), ("serverUrl", T), ("iconSrc", T), ("color", T), ("authType", T), ("authConfig", T), ("tools", T),
    ("toolCount", I), ("status", T), ("workspaceId", T), ("createdDate", D), ("updatedDate", D),
]);

table!(SCHEDULE_RECORD, "schedule_record", pk "id", gen true, composite [], created CU, updated UU, [
    ("id", T), ("triggerType", T), ("targetId", T), ("nodeId", T), ("cronExpression", T), ("timezone", T), ("enabled", B),
    ("scheduleInputMode", T), ("defaultInput", T), ("defaultForm", T), ("lastRunAt", D), ("nextRunAt", D), ("endDate", D),
    ("workspaceId", T), ("createdDate", D), ("updatedDate", D),
]);

table!(SCHEDULE_TRIGGER_LOG, "schedule_trigger_log", pk "id", gen true, composite [], created CU, updated &[], [
    ("id", T), ("scheduleRecordId", T), ("triggerType", T), ("targetId", T), ("executionId", T), ("status", T), ("error", T),
    ("elapsedTimeMs", I), ("scheduledAt", D), ("workspaceId", T), ("createdDate", D),
]);

table!(ORGANIZATION, "organization", pk "id", gen true, composite [], created CU, updated UU, [
    ("id", T), ("name", T), ("customerId", T), ("subscriptionId", T), ("createdDate", D), ("updatedDate", D), ("createdBy", T), ("updatedBy", T),
]);

table!(USER, "user", pk "id", gen true, composite [], created CU, updated UU, [
    ("id", T), ("name", T), ("email", T), ("credential", T), ("tempToken", T), ("tokenExpiry", D), ("status", T),
    ("createdDate", D), ("updatedDate", D), ("createdBy", T), ("updatedBy", T),
]);

table!(ROLE, "role", pk "id", gen true, composite [], created CU, updated UU, [
    ("id", T), ("organizationId", T), ("name", T), ("description", T), ("permissions", T), ("createdDate", D), ("updatedDate", D),
    ("createdBy", T), ("updatedBy", T),
]);

table!(ORGANIZATION_USER, "organization_user", pk "userId", gen false, composite ["organizationId", "userId"], created CU, updated UU, [
    ("organizationId", T), ("userId", T), ("roleId", T), ("status", T), ("createdDate", D), ("updatedDate", D), ("createdBy", T), ("updatedBy", T),
]);

table!(WORKSPACE, "workspace", pk "id", gen true, composite [], created CU, updated UU, [
    ("id", T), ("name", T), ("description", T), ("organizationId", T), ("createdDate", D), ("updatedDate", D), ("createdBy", T), ("updatedBy", T),
]);

table!(WORKSPACE_USER, "workspace_user", pk "userId", gen false, composite ["workspaceId", "userId"], created CU, updated UU, [
    ("workspaceId", T), ("userId", T), ("roleId", T), ("status", T), ("lastLogin", T), ("createdDate", D), ("updatedDate", D),
    ("createdBy", T), ("updatedBy", T),
]);

table!(WORKSPACE_SHARED, "workspace_shared", pk "id", gen true, composite [], created CU, updated UU, [
    ("id", T), ("workspaceId", T), ("sharedItemId", T), ("itemType", T), ("createdDate", D), ("updatedDate", D),
]);

table!(LOGIN_METHOD, "login_method", pk "id", gen true, composite [], created CU, updated UU, [
    ("id", T), ("organizationId", T), ("name", T), ("config", T), ("status", T), ("createdDate", D), ("updatedDate", D),
    ("createdBy", T), ("updatedBy", T),
]);

table!(LOGIN_ACTIVITY, "login_activity", pk "id", gen true, composite [], created &["attemptedDateTime"], updated &[], [
    ("id", T), ("username", T), ("activityCode", I), ("loginMode", T), ("message", T), ("attemptedDateTime", D),
]);

table!(LOGIN_SESSIONS, "login_sessions", pk "sid", gen false, composite [], created &[], updated &[], [
    ("sid", T), ("sess", T), ("expire", I),
]);

// ---------------------------------------------------------------- VibeFlow additions

table!(PROJECT_SPACE, "project_space", pk "id", gen true, composite [], created &["created_date"], updated &["updated_date"], [
    ("id", T), ("name", T), ("local_path", T), ("user_id", T), ("workspace_id", T), ("created_date", D), ("updated_date", D),
]);

table!(CHATBOT_SESSION, "chatbot_session", pk "id", gen true, composite [], created &["created_date"], updated &[], [
    ("id", T), ("title", T), ("title_is_generated", B), ("user_id", T), ("workspace_id", T), ("project_space_id", T),
    ("default_agentflow_id", T), ("context_policy", T), ("tasks", T), ("created_date", D), ("last_activity_date", D),
]);

table!(CHATBOT_MESSAGE, "chatbot_message", pk "id", gen true, composite [], created &["created_date"], updated &[], [
    ("id", T), ("session_id", T), ("parent_message_id", T), ("branch_id", T), ("role", T), ("content", T), ("attachments", T),
    ("transcription", T), ("agentflow_id", T), ("chat_message_id", T), ("retry_of_message_id", T), ("version", I), ("status", T),
    ("created_date", D),
]);

table!(WORKFLOW_EXECUTION_LINK, "workflow_execution_link", pk "id", gen true, composite [], created &["start_time"], updated &[], [
    ("id", T), ("message_id", T), ("agentflow_id", T), ("execution_id", T), ("status", T), ("start_time", D), ("end_time", D),
    ("duration_ms", I), ("error", T), ("override_config", T), ("usage", T),
]);

table!(SKILL, "skill", pk "id", gen true, composite [], created &["created_date"], updated &["updated_date"], [
    ("id", T), ("name", T), ("description", T), ("version", T), ("license", T), ("source", T), ("enabled", B), ("dir_path", T),
    ("checksum", T), ("file_count", I), ("size_bytes", I), ("has_scripts", B), ("workspace_id", T), ("created_date", D), ("updated_date", D),
]);

table!(NOTE_PREF, "note_pref", pk "id", gen true, composite [], created &[], updated &["updated_date"], [
    ("id", T), ("user_id", T), ("workspace_id", T), ("favorites", T), ("open_tabs", T), ("active_tab", T), ("updated_date", D),
]);

pub static ALL_TABLES: &[&Table] = &[
    &CHAT_FLOW,
    &WORKFLOW_FOLDER,
    &CHAT_MESSAGE,
    &CHAT_MESSAGE_FEEDBACK,
    &CREDENTIAL,
    &TOOL,
    &ASSISTANT,
    &VARIABLE,
    &APIKEY,
    &UPSERT_HISTORY,
    &DOCUMENT_STORE,
    &DOCUMENT_STORE_FILE_CHUNK,
    &DOCUMENT_STORE_VECTOR,
    &DOCUMENT_STORE_SOURCE,
    &DOCUMENT_STORE_SEGMENT,
    &RAG_JOB,
    &LEAD,
    &CUSTOM_TEMPLATE,
    &DATASET,
    &DATASET_ROW,
    &EVALUATOR,
    &EVALUATION,
    &EVALUATION_RUN,
    &EXECUTION,
    &CUSTOM_MCP_SERVER,
    &SCHEDULE_RECORD,
    &SCHEDULE_TRIGGER_LOG,
    &ORGANIZATION,
    &USER,
    &ROLE,
    &ORGANIZATION_USER,
    &WORKSPACE,
    &WORKSPACE_USER,
    &WORKSPACE_SHARED,
    &LOGIN_METHOD,
    &LOGIN_ACTIVITY,
    &LOGIN_SESSIONS,
    &PROJECT_SPACE,
    &CHATBOT_SESSION,
    &CHATBOT_MESSAGE,
    &WORKFLOW_EXECUTION_LINK,
    &SKILL,
    &NOTE_PREF,
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Db;

    /// Every static definition matches the migrated schema exactly (CA-DB-2 for SQLite).
    #[tokio::test]
    async fn definitions_match_migrations() {
        let db = Db::open_memory().await.unwrap();
        for t in ALL_TABLES {
            let crate::Pool::Sqlite(pool) = &db.pool else {
                unreachable!()
            };
            let cols: Vec<String> =
                sqlx::query_scalar(&format!("SELECT name FROM pragma_table_info('{}')", t.name))
                    .fetch_all(pool)
                    .await
                    .unwrap();
            let mut expected: Vec<String> = t.columns.iter().map(|(c, _)| c.to_string()).collect();
            let mut got = cols.clone();
            expected.sort();
            got.sort();
            assert_eq!(got, expected, "table {}", t.name);
        }
    }
}
