-- VibeFlow initial schema (SQLite). Table and column names are identical to the original
-- product (PERSISTANCE_BASE_DONNEES.md §3/§10) so that existing databases can be reused.
-- JSON values are stored as TEXT; dates as TEXT 'YYYY-MM-DD HH:MM:SS' (UTC).

CREATE TABLE IF NOT EXISTS "chat_flow" (
  "id" varchar PRIMARY KEY NOT NULL,
  "name" varchar NOT NULL,
  "flowData" text NOT NULL,
  "deployed" boolean,
  "isPublic" boolean,
  "apikeyid" varchar,
  "chatbotConfig" text,
  "apiConfig" text,
  "analytic" text,
  "speechToText" text,
  "textToSpeech" text,
  "followUpPrompts" text,
  "category" text,
  "type" varchar(20) NOT NULL DEFAULT 'CHATFLOW',
  "mcpServerConfig" text,
  "webhookSecret" text,
  "webhookSecretConfigured" boolean NOT NULL DEFAULT (0),
  "workspaceId" text,
  "createdDate" datetime NOT NULL DEFAULT (datetime('now')),
  "updatedDate" datetime NOT NULL DEFAULT (datetime('now'))
);

CREATE TABLE IF NOT EXISTS "chat_message" (
  "id" varchar PRIMARY KEY NOT NULL,
  "role" varchar NOT NULL,
  "chatflowid" varchar NOT NULL,
  "executionId" varchar,
  "content" text NOT NULL,
  "sourceDocuments" text,
  "usedTools" text,
  "fileAnnotations" text,
  "agentReasoning" text,
  "reasonContent" text,
  "fileUploads" text,
  "artifacts" text,
  "action" text,
  "chatType" varchar NOT NULL DEFAULT 'INTERNAL',
  "chatId" varchar NOT NULL,
  "memoryType" varchar,
  "sessionId" varchar,
  "leadEmail" text,
  "followUpPrompts" text,
  "createdDate" datetime NOT NULL DEFAULT (datetime('now'))
);
CREATE INDEX IF NOT EXISTS "IDX_chat_message_chatflowid" ON "chat_message" ("chatflowid");
CREATE INDEX IF NOT EXISTS "IDX_chat_message_chatId" ON "chat_message" ("chatId");

CREATE TABLE IF NOT EXISTS "chat_message_feedback" (
  "id" varchar PRIMARY KEY NOT NULL,
  "chatflowid" varchar NOT NULL,
  "chatId" varchar NOT NULL,
  "messageId" varchar NOT NULL UNIQUE,
  "rating" varchar,
  "content" text,
  "createdDate" datetime NOT NULL DEFAULT (datetime('now'))
);

CREATE TABLE IF NOT EXISTS "credential" (
  "id" varchar PRIMARY KEY NOT NULL,
  "name" varchar NOT NULL,
  "credentialName" varchar NOT NULL,
  "encryptedData" text NOT NULL,
  "workspaceId" text,
  "createdDate" datetime NOT NULL DEFAULT (datetime('now')),
  "updatedDate" datetime NOT NULL DEFAULT (datetime('now'))
);

CREATE TABLE IF NOT EXISTS "tool" (
  "id" varchar PRIMARY KEY NOT NULL,
  "name" varchar NOT NULL,
  "description" text NOT NULL,
  "color" varchar NOT NULL,
  "iconSrc" varchar,
  "schema" text,
  "func" text,
  "workspaceId" text,
  "createdDate" datetime NOT NULL DEFAULT (datetime('now')),
  "updatedDate" datetime NOT NULL DEFAULT (datetime('now'))
);

CREATE TABLE IF NOT EXISTS "assistant" (
  "id" varchar PRIMARY KEY NOT NULL,
  "details" text NOT NULL,
  "credential" varchar NOT NULL,
  "iconSrc" varchar,
  "type" text,
  "workspaceId" text,
  "createdDate" datetime NOT NULL DEFAULT (datetime('now')),
  "updatedDate" datetime NOT NULL DEFAULT (datetime('now'))
);

CREATE TABLE IF NOT EXISTS "variable" (
  "id" varchar PRIMARY KEY NOT NULL,
  "name" varchar NOT NULL,
  "value" text,
  "type" text NOT NULL DEFAULT 'string',
  "workspaceId" text,
  "createdDate" datetime NOT NULL DEFAULT (datetime('now')),
  "updatedDate" datetime NOT NULL DEFAULT (datetime('now'))
);

CREATE TABLE IF NOT EXISTS "apikey" (
  "id" varchar(20) PRIMARY KEY NOT NULL,
  "apiKey" text NOT NULL,
  "apiSecret" text NOT NULL,
  "keyName" text NOT NULL,
  "permissions" text NOT NULL DEFAULT '[]',
  "workspaceId" text,
  "updatedDate" datetime NOT NULL DEFAULT (datetime('now'))
);

CREATE TABLE IF NOT EXISTS "upsert_history" (
  "id" varchar PRIMARY KEY NOT NULL,
  "chatflowid" varchar NOT NULL,
  "result" text NOT NULL,
  "flowData" text NOT NULL,
  "date" datetime NOT NULL DEFAULT (datetime('now'))
);

CREATE TABLE IF NOT EXISTS "document_store" (
  "id" varchar PRIMARY KEY NOT NULL,
  "name" text NOT NULL,
  "description" text,
  "loaders" text,
  "whereUsed" text,
  "status" text NOT NULL,
  "vectorStoreConfig" text,
  "embeddingConfig" text,
  "recordManagerConfig" text,
  "workspaceId" text,
  "createdDate" datetime NOT NULL DEFAULT (datetime('now')),
  "updatedDate" datetime NOT NULL DEFAULT (datetime('now'))
);

CREATE TABLE IF NOT EXISTS "document_store_file_chunk" (
  "id" varchar PRIMARY KEY NOT NULL,
  "docId" varchar NOT NULL,
  "storeId" varchar NOT NULL,
  "chunkNo" integer NOT NULL,
  "pageContent" text NOT NULL,
  "metadata" text
);
CREATE INDEX IF NOT EXISTS "IDX_dsfc_docId" ON "document_store_file_chunk" ("docId");
CREATE INDEX IF NOT EXISTS "IDX_dsfc_storeId" ON "document_store_file_chunk" ("storeId");

CREATE TABLE IF NOT EXISTS "lead" (
  "id" varchar PRIMARY KEY NOT NULL,
  "name" text,
  "email" text,
  "phone" text,
  "chatflowid" varchar NOT NULL,
  "chatId" varchar NOT NULL,
  "createdDate" datetime NOT NULL DEFAULT (datetime('now'))
);

CREATE TABLE IF NOT EXISTS "custom_template" (
  "id" varchar PRIMARY KEY NOT NULL,
  "name" varchar NOT NULL,
  "flowData" text NOT NULL,
  "description" varchar,
  "badge" varchar,
  "framework" varchar,
  "usecases" varchar,
  "type" varchar,
  "workspaceId" text,
  "createdDate" datetime NOT NULL DEFAULT (datetime('now')),
  "updatedDate" datetime NOT NULL DEFAULT (datetime('now'))
);

CREATE TABLE IF NOT EXISTS "dataset" (
  "id" varchar PRIMARY KEY NOT NULL,
  "name" text NOT NULL,
  "description" text,
  "workspaceId" text,
  "createdDate" datetime NOT NULL DEFAULT (datetime('now')),
  "updatedDate" datetime NOT NULL DEFAULT (datetime('now'))
);

CREATE TABLE IF NOT EXISTS "dataset_row" (
  "id" varchar PRIMARY KEY NOT NULL,
  "datasetId" text NOT NULL,
  "input" text NOT NULL,
  "output" text,
  "sequenceNo" integer NOT NULL DEFAULT (-1),
  "updatedDate" datetime NOT NULL DEFAULT (datetime('now'))
);

CREATE TABLE IF NOT EXISTS "evaluator" (
  "id" varchar PRIMARY KEY NOT NULL,
  "name" text NOT NULL,
  "type" text,
  "config" text,
  "workspaceId" text,
  "createdDate" datetime NOT NULL DEFAULT (datetime('now')),
  "updatedDate" datetime NOT NULL DEFAULT (datetime('now'))
);

CREATE TABLE IF NOT EXISTS "evaluation" (
  "id" varchar PRIMARY KEY NOT NULL,
  "name" text NOT NULL,
  "chatflowId" text NOT NULL,
  "chatflowName" text NOT NULL,
  "datasetId" text NOT NULL,
  "datasetName" text NOT NULL,
  "additionalConfig" text,
  "average_metrics" text,
  "status" text NOT NULL,
  "evaluationType" text,
  "workspaceId" text,
  "runDate" datetime NOT NULL DEFAULT (datetime('now'))
);

CREATE TABLE IF NOT EXISTS "evaluation_run" (
  "id" varchar PRIMARY KEY NOT NULL,
  "evaluationId" text NOT NULL,
  "input" text NOT NULL,
  "expectedOutput" text,
  "actualOutput" text,
  "metrics" text,
  "llmEvaluators" text,
  "evaluators" text,
  "errors" text,
  "runDate" datetime NOT NULL DEFAULT (datetime('now'))
);

CREATE TABLE IF NOT EXISTS "execution" (
  "id" varchar PRIMARY KEY NOT NULL,
  "executionData" text NOT NULL,
  "state" varchar NOT NULL,
  "agentflowId" varchar NOT NULL,
  "sessionId" varchar NOT NULL,
  "action" text,
  "isPublic" boolean,
  "workspaceId" text,
  "stoppedDate" datetime,
  "createdDate" datetime NOT NULL DEFAULT (datetime('now')),
  "updatedDate" datetime NOT NULL DEFAULT (datetime('now'))
);
CREATE INDEX IF NOT EXISTS "IDX_execution_agentflowId" ON "execution" ("agentflowId");

CREATE TABLE IF NOT EXISTS "custom_mcp_server" (
  "id" varchar PRIMARY KEY NOT NULL,
  "name" varchar NOT NULL,
  "serverUrl" text NOT NULL,
  "iconSrc" varchar,
  "color" varchar,
  "authType" varchar NOT NULL DEFAULT 'NONE',
  "authConfig" text,
  "tools" text,
  "toolCount" integer NOT NULL DEFAULT (0),
  "status" varchar NOT NULL DEFAULT 'PENDING',
  "workspaceId" text,
  "createdDate" datetime NOT NULL DEFAULT (datetime('now')),
  "updatedDate" datetime NOT NULL DEFAULT (datetime('now'))
);

CREATE TABLE IF NOT EXISTS "schedule_record" (
  "id" varchar PRIMARY KEY NOT NULL,
  "triggerType" varchar NOT NULL,
  "targetId" varchar NOT NULL,
  "nodeId" text,
  "cronExpression" text NOT NULL,
  "timezone" varchar NOT NULL DEFAULT 'UTC',
  "enabled" boolean NOT NULL DEFAULT (1),
  "scheduleInputMode" varchar NOT NULL DEFAULT 'text',
  "defaultInput" text,
  "defaultForm" text,
  "lastRunAt" datetime,
  "nextRunAt" datetime,
  "endDate" datetime,
  "workspaceId" varchar,
  "createdDate" datetime NOT NULL DEFAULT (datetime('now')),
  "updatedDate" datetime NOT NULL DEFAULT (datetime('now'))
);

CREATE TABLE IF NOT EXISTS "schedule_trigger_log" (
  "id" varchar PRIMARY KEY NOT NULL,
  "scheduleRecordId" varchar NOT NULL,
  "triggerType" varchar NOT NULL,
  "targetId" varchar NOT NULL,
  "executionId" varchar,
  "status" varchar NOT NULL,
  "error" text,
  "elapsedTimeMs" integer,
  "scheduledAt" datetime NOT NULL,
  "workspaceId" varchar,
  "createdDate" datetime NOT NULL DEFAULT (datetime('now'))
);

CREATE TABLE IF NOT EXISTS "organization" (
  "id" varchar PRIMARY KEY NOT NULL,
  "name" varchar(100) NOT NULL DEFAULT 'Default Organization',
  "customerId" varchar(100),
  "subscriptionId" varchar(100),
  "createdDate" datetime NOT NULL DEFAULT (datetime('now')),
  "updatedDate" datetime NOT NULL DEFAULT (datetime('now')),
  "createdBy" varchar,
  "updatedBy" varchar
);

CREATE TABLE IF NOT EXISTS "user" (
  "id" varchar PRIMARY KEY NOT NULL,
  "name" varchar(100) NOT NULL,
  "email" varchar(255) NOT NULL UNIQUE,
  "credential" text,
  "tempToken" text,
  "tokenExpiry" datetime,
  "status" varchar(20) NOT NULL DEFAULT 'unverified',
  "createdDate" datetime NOT NULL DEFAULT (datetime('now')),
  "updatedDate" datetime NOT NULL DEFAULT (datetime('now')),
  "createdBy" varchar,
  "updatedBy" varchar
);

CREATE TABLE IF NOT EXISTS "role" (
  "id" varchar PRIMARY KEY NOT NULL,
  "organizationId" varchar,
  "name" varchar(100) NOT NULL,
  "description" text,
  "permissions" text NOT NULL,
  "createdDate" datetime NOT NULL DEFAULT (datetime('now')),
  "updatedDate" datetime NOT NULL DEFAULT (datetime('now')),
  "createdBy" varchar,
  "updatedBy" varchar
);

CREATE TABLE IF NOT EXISTS "organization_user" (
  "organizationId" varchar NOT NULL,
  "userId" varchar NOT NULL,
  "roleId" varchar NOT NULL,
  "status" varchar(20) NOT NULL DEFAULT 'active',
  "createdDate" datetime NOT NULL DEFAULT (datetime('now')),
  "updatedDate" datetime NOT NULL DEFAULT (datetime('now')),
  "createdBy" varchar,
  "updatedBy" varchar,
  PRIMARY KEY ("organizationId", "userId")
);

CREATE TABLE IF NOT EXISTS "workspace" (
  "id" varchar PRIMARY KEY NOT NULL,
  "name" varchar(100) NOT NULL DEFAULT 'Default Workspace',
  "description" text,
  "organizationId" varchar,
  "createdDate" datetime NOT NULL DEFAULT (datetime('now')),
  "updatedDate" datetime NOT NULL DEFAULT (datetime('now')),
  "createdBy" varchar,
  "updatedBy" varchar
);

CREATE TABLE IF NOT EXISTS "workspace_user" (
  "workspaceId" varchar NOT NULL,
  "userId" varchar NOT NULL,
  "roleId" varchar NOT NULL,
  "status" varchar(20) NOT NULL DEFAULT 'invited',
  "lastLogin" varchar,
  "createdDate" datetime NOT NULL DEFAULT (datetime('now')),
  "updatedDate" datetime NOT NULL DEFAULT (datetime('now')),
  "createdBy" varchar,
  "updatedBy" varchar,
  PRIMARY KEY ("workspaceId", "userId")
);

CREATE TABLE IF NOT EXISTS "workspace_shared" (
  "id" varchar PRIMARY KEY NOT NULL,
  "workspaceId" text NOT NULL,
  "sharedItemId" text NOT NULL,
  "itemType" text NOT NULL,
  "createdDate" datetime NOT NULL DEFAULT (datetime('now')),
  "updatedDate" datetime NOT NULL DEFAULT (datetime('now'))
);

CREATE TABLE IF NOT EXISTS "login_method" (
  "id" varchar PRIMARY KEY NOT NULL,
  "organizationId" varchar,
  "name" varchar(100) NOT NULL,
  "config" text NOT NULL,
  "status" varchar(20) NOT NULL DEFAULT 'enable',
  "createdDate" datetime NOT NULL DEFAULT (datetime('now')),
  "updatedDate" datetime NOT NULL DEFAULT (datetime('now')),
  "createdBy" varchar,
  "updatedBy" varchar
);

CREATE TABLE IF NOT EXISTS "login_activity" (
  "id" varchar PRIMARY KEY NOT NULL,
  "username" text NOT NULL,
  "activityCode" integer NOT NULL,
  "loginMode" text,
  "message" text NOT NULL,
  "attemptedDateTime" datetime NOT NULL DEFAULT (datetime('now'))
);

CREATE TABLE IF NOT EXISTS "login_sessions" (
  "sid" varchar PRIMARY KEY NOT NULL,
  "sess" text NOT NULL,
  "expire" bigint
);

-- ---------------------------------------------------------------- VibeFlow additions

CREATE TABLE IF NOT EXISTS "project_space" (
  "id" varchar PRIMARY KEY NOT NULL,
  "name" text NOT NULL,
  "local_path" text NOT NULL,
  "user_id" varchar NOT NULL,
  "workspace_id" varchar,
  "created_date" datetime NOT NULL DEFAULT (datetime('now')),
  "updated_date" datetime NOT NULL DEFAULT (datetime('now')),
  UNIQUE ("user_id", "name")
);

CREATE TABLE IF NOT EXISTS "chatbot_session" (
  "id" varchar PRIMARY KEY NOT NULL,
  "title" text NOT NULL,
  "title_is_generated" boolean NOT NULL DEFAULT (0),
  "user_id" varchar NOT NULL,
  "workspace_id" varchar,
  "project_space_id" varchar,
  "default_agentflow_id" varchar,
  "context_policy" text,
  "created_date" datetime NOT NULL DEFAULT (datetime('now')),
  "last_activity_date" datetime NOT NULL DEFAULT (datetime('now'))
);
CREATE INDEX IF NOT EXISTS "IDX_chatbot_session_user" ON "chatbot_session" ("user_id", "last_activity_date");

CREATE TABLE IF NOT EXISTS "chatbot_message" (
  "id" varchar PRIMARY KEY NOT NULL,
  "session_id" varchar NOT NULL,
  "parent_message_id" varchar,
  "branch_id" varchar NOT NULL,
  "role" varchar NOT NULL,
  "content" text NOT NULL,
  "attachments" text,
  "transcription" text,
  "agentflow_id" varchar,
  "chat_message_id" varchar,
  "retry_of_message_id" varchar,
  "version" integer NOT NULL DEFAULT (1),
  "status" varchar NOT NULL,
  "created_date" datetime NOT NULL DEFAULT (datetime('now'))
);
CREATE INDEX IF NOT EXISTS "IDX_chatbot_message_session" ON "chatbot_message" ("session_id", "created_date");

CREATE TABLE IF NOT EXISTS "workflow_execution_link" (
  "id" varchar PRIMARY KEY NOT NULL,
  "message_id" varchar NOT NULL,
  "agentflow_id" varchar NOT NULL,
  "execution_id" varchar,
  "status" varchar NOT NULL,
  "start_time" datetime NOT NULL DEFAULT (datetime('now')),
  "end_time" datetime,
  "duration_ms" integer,
  "error" text,
  "override_config" text,
  "usage" text
);

CREATE TABLE IF NOT EXISTS "skill" (
  "id" varchar PRIMARY KEY NOT NULL,
  "name" text NOT NULL,
  "description" text NOT NULL,
  "version" text,
  "license" text,
  "source" varchar NOT NULL,
  "enabled" boolean NOT NULL DEFAULT (1),
  "dir_path" text NOT NULL,
  "checksum" text NOT NULL,
  "file_count" integer NOT NULL DEFAULT (0),
  "size_bytes" bigint NOT NULL DEFAULT (0),
  "has_scripts" boolean NOT NULL DEFAULT (0),
  "workspace_id" varchar,
  "created_date" datetime NOT NULL DEFAULT (datetime('now')),
  "updated_date" datetime NOT NULL DEFAULT (datetime('now')),
  UNIQUE ("workspace_id", "name")
);

CREATE TABLE IF NOT EXISTS "note_pref" (
  "id" varchar PRIMARY KEY NOT NULL,
  "user_id" varchar NOT NULL,
  "workspace_id" varchar,
  "favorites" text NOT NULL DEFAULT '[]',
  "open_tabs" text NOT NULL DEFAULT '[]',
  "active_tab" text,
  "updated_date" datetime NOT NULL DEFAULT (datetime('now')),
  UNIQUE ("user_id", "workspace_id")
);
