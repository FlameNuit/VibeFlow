-- VibeFlow schema for PostgreSQL: same tables and columns as SQLite.
-- `rowid` keeps the order in which the rows were written, as SQLite does by itself.

CREATE TABLE "chat_flow" (
  "id" text NOT NULL,
  "name" text NOT NULL,
  "flowData" text NOT NULL,
  "deployed" boolean,
  "isPublic" boolean,
  "apikeyid" text,
  "chatbotConfig" text,
  "apiConfig" text,
  "analytic" text,
  "speechToText" text,
  "textToSpeech" text,
  "followUpPrompts" text,
  "category" text,
  "type" text NOT NULL DEFAULT 'CHATFLOW',
  "mcpServerConfig" text,
  "webhookSecret" text,
  "webhookSecretConfigured" boolean NOT NULL DEFAULT false,
  "workspaceId" text,
  "createdDate" timestamp(3) NOT NULL DEFAULT (now() AT TIME ZONE 'utc'),
  "updatedDate" timestamp(3) NOT NULL DEFAULT (now() AT TIME ZONE 'utc'),
  "rowid" bigint GENERATED ALWAYS AS IDENTITY,
  PRIMARY KEY ("id")
);

CREATE TABLE "chat_message" (
  "id" text NOT NULL,
  "role" text NOT NULL,
  "chatflowid" text NOT NULL,
  "executionId" text,
  "content" text NOT NULL,
  "sourceDocuments" text,
  "usedTools" text,
  "fileAnnotations" text,
  "agentReasoning" text,
  "reasonContent" text,
  "fileUploads" text,
  "artifacts" text,
  "action" text,
  "chatType" text NOT NULL DEFAULT 'INTERNAL',
  "chatId" text NOT NULL,
  "memoryType" text,
  "sessionId" text,
  "leadEmail" text,
  "followUpPrompts" text,
  "createdDate" timestamp(3) NOT NULL DEFAULT (now() AT TIME ZONE 'utc'),
  "rowid" bigint GENERATED ALWAYS AS IDENTITY,
  PRIMARY KEY ("id")
);
CREATE INDEX "IDX_chat_message_chatId" ON "chat_message" ("chatId");
CREATE INDEX "IDX_chat_message_chatflowid" ON "chat_message" ("chatflowid");

CREATE TABLE "chat_message_feedback" (
  "id" text NOT NULL,
  "chatflowid" text NOT NULL,
  "chatId" text NOT NULL,
  "messageId" text NOT NULL,
  "rating" text,
  "content" text,
  "createdDate" timestamp(3) NOT NULL DEFAULT (now() AT TIME ZONE 'utc'),
  "rowid" bigint GENERATED ALWAYS AS IDENTITY,
  PRIMARY KEY ("id"),
  UNIQUE ("messageId")
);

CREATE TABLE "credential" (
  "id" text NOT NULL,
  "name" text NOT NULL,
  "credentialName" text NOT NULL,
  "encryptedData" text NOT NULL,
  "workspaceId" text,
  "createdDate" timestamp(3) NOT NULL DEFAULT (now() AT TIME ZONE 'utc'),
  "updatedDate" timestamp(3) NOT NULL DEFAULT (now() AT TIME ZONE 'utc'),
  "rowid" bigint GENERATED ALWAYS AS IDENTITY,
  PRIMARY KEY ("id")
);

CREATE TABLE "tool" (
  "id" text NOT NULL,
  "name" text NOT NULL,
  "description" text NOT NULL,
  "color" text NOT NULL,
  "iconSrc" text,
  "schema" text,
  "func" text,
  "workspaceId" text,
  "createdDate" timestamp(3) NOT NULL DEFAULT (now() AT TIME ZONE 'utc'),
  "updatedDate" timestamp(3) NOT NULL DEFAULT (now() AT TIME ZONE 'utc'),
  "rowid" bigint GENERATED ALWAYS AS IDENTITY,
  PRIMARY KEY ("id")
);

CREATE TABLE "assistant" (
  "id" text NOT NULL,
  "details" text NOT NULL,
  "credential" text NOT NULL,
  "iconSrc" text,
  "type" text,
  "workspaceId" text,
  "createdDate" timestamp(3) NOT NULL DEFAULT (now() AT TIME ZONE 'utc'),
  "updatedDate" timestamp(3) NOT NULL DEFAULT (now() AT TIME ZONE 'utc'),
  "rowid" bigint GENERATED ALWAYS AS IDENTITY,
  PRIMARY KEY ("id")
);

CREATE TABLE "variable" (
  "id" text NOT NULL,
  "name" text NOT NULL,
  "value" text,
  "type" text NOT NULL DEFAULT 'string',
  "workspaceId" text,
  "createdDate" timestamp(3) NOT NULL DEFAULT (now() AT TIME ZONE 'utc'),
  "updatedDate" timestamp(3) NOT NULL DEFAULT (now() AT TIME ZONE 'utc'),
  "rowid" bigint GENERATED ALWAYS AS IDENTITY,
  PRIMARY KEY ("id")
);

CREATE TABLE "apikey" (
  "id" text NOT NULL,
  "apiKey" text NOT NULL,
  "apiSecret" text NOT NULL,
  "keyName" text NOT NULL,
  "permissions" text NOT NULL DEFAULT '[]',
  "workspaceId" text,
  "updatedDate" timestamp(3) NOT NULL DEFAULT (now() AT TIME ZONE 'utc'),
  "rowid" bigint GENERATED ALWAYS AS IDENTITY,
  PRIMARY KEY ("id")
);

CREATE TABLE "upsert_history" (
  "id" text NOT NULL,
  "chatflowid" text NOT NULL,
  "result" text NOT NULL,
  "flowData" text NOT NULL,
  "date" timestamp(3) NOT NULL DEFAULT (now() AT TIME ZONE 'utc'),
  "rowid" bigint GENERATED ALWAYS AS IDENTITY,
  PRIMARY KEY ("id")
);

CREATE TABLE "document_store" (
  "id" text NOT NULL,
  "name" text NOT NULL,
  "description" text,
  "loaders" text,
  "whereUsed" text,
  "status" text NOT NULL,
  "vectorStoreConfig" text,
  "embeddingConfig" text,
  "recordManagerConfig" text,
  "workspaceId" text,
  "createdDate" timestamp(3) NOT NULL DEFAULT (now() AT TIME ZONE 'utc'),
  "updatedDate" timestamp(3) NOT NULL DEFAULT (now() AT TIME ZONE 'utc'),
  "pipelineVersion" bigint NOT NULL DEFAULT 1,
  "kgEngine" text NOT NULL DEFAULT 'none',
  "kgConfig" text,
  "retrievalConfig" text,
  "kgStatus" text,
  "rowid" bigint GENERATED ALWAYS AS IDENTITY,
  PRIMARY KEY ("id")
);

CREATE TABLE "document_store_file_chunk" (
  "id" text NOT NULL,
  "docId" text NOT NULL,
  "storeId" text NOT NULL,
  "chunkNo" bigint NOT NULL,
  "pageContent" text NOT NULL,
  "metadata" text,
  "segmentId" text,
  "documentVersion" bigint,
  "vectorId" text,
  "graphHash" text,
  "rowid" bigint GENERATED ALWAYS AS IDENTITY,
  PRIMARY KEY ("id")
);
CREATE INDEX "IDX_document_store_file_chunk_storeId" ON "document_store_file_chunk" ("storeId", "docId", "chunkNo");
CREATE INDEX "IDX_dsfc_docId" ON "document_store_file_chunk" ("docId");
CREATE INDEX "IDX_dsfc_storeId" ON "document_store_file_chunk" ("storeId");

CREATE TABLE "lead" (
  "id" text NOT NULL,
  "name" text,
  "email" text,
  "phone" text,
  "chatflowid" text NOT NULL,
  "chatId" text NOT NULL,
  "createdDate" timestamp(3) NOT NULL DEFAULT (now() AT TIME ZONE 'utc'),
  "rowid" bigint GENERATED ALWAYS AS IDENTITY,
  PRIMARY KEY ("id")
);

CREATE TABLE "custom_template" (
  "id" text NOT NULL,
  "name" text NOT NULL,
  "flowData" text NOT NULL,
  "description" text,
  "badge" text,
  "framework" text,
  "usecases" text,
  "type" text,
  "workspaceId" text,
  "createdDate" timestamp(3) NOT NULL DEFAULT (now() AT TIME ZONE 'utc'),
  "updatedDate" timestamp(3) NOT NULL DEFAULT (now() AT TIME ZONE 'utc'),
  "rowid" bigint GENERATED ALWAYS AS IDENTITY,
  PRIMARY KEY ("id")
);

CREATE TABLE "dataset" (
  "id" text NOT NULL,
  "name" text NOT NULL,
  "description" text,
  "workspaceId" text,
  "createdDate" timestamp(3) NOT NULL DEFAULT (now() AT TIME ZONE 'utc'),
  "updatedDate" timestamp(3) NOT NULL DEFAULT (now() AT TIME ZONE 'utc'),
  "rowid" bigint GENERATED ALWAYS AS IDENTITY,
  PRIMARY KEY ("id")
);

CREATE TABLE "dataset_row" (
  "id" text NOT NULL,
  "datasetId" text NOT NULL,
  "input" text NOT NULL,
  "output" text,
  "sequenceNo" bigint NOT NULL DEFAULT -1,
  "updatedDate" timestamp(3) NOT NULL DEFAULT (now() AT TIME ZONE 'utc'),
  "rowid" bigint GENERATED ALWAYS AS IDENTITY,
  PRIMARY KEY ("id")
);

CREATE TABLE "evaluator" (
  "id" text NOT NULL,
  "name" text NOT NULL,
  "type" text,
  "config" text,
  "workspaceId" text,
  "createdDate" timestamp(3) NOT NULL DEFAULT (now() AT TIME ZONE 'utc'),
  "updatedDate" timestamp(3) NOT NULL DEFAULT (now() AT TIME ZONE 'utc'),
  "rowid" bigint GENERATED ALWAYS AS IDENTITY,
  PRIMARY KEY ("id")
);

CREATE TABLE "evaluation" (
  "id" text NOT NULL,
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
  "runDate" timestamp(3) NOT NULL DEFAULT (now() AT TIME ZONE 'utc'),
  "rowid" bigint GENERATED ALWAYS AS IDENTITY,
  PRIMARY KEY ("id")
);

CREATE TABLE "evaluation_run" (
  "id" text NOT NULL,
  "evaluationId" text NOT NULL,
  "input" text NOT NULL,
  "expectedOutput" text,
  "actualOutput" text,
  "metrics" text,
  "llmEvaluators" text,
  "evaluators" text,
  "errors" text,
  "runDate" timestamp(3) NOT NULL DEFAULT (now() AT TIME ZONE 'utc'),
  "rowid" bigint GENERATED ALWAYS AS IDENTITY,
  PRIMARY KEY ("id")
);

CREATE TABLE "execution" (
  "id" text NOT NULL,
  "executionData" text NOT NULL,
  "state" text NOT NULL,
  "agentflowId" text NOT NULL,
  "sessionId" text NOT NULL,
  "action" text,
  "isPublic" boolean,
  "workspaceId" text,
  "stoppedDate" timestamp(3),
  "createdDate" timestamp(3) NOT NULL DEFAULT (now() AT TIME ZONE 'utc'),
  "updatedDate" timestamp(3) NOT NULL DEFAULT (now() AT TIME ZONE 'utc'),
  "rowid" bigint GENERATED ALWAYS AS IDENTITY,
  PRIMARY KEY ("id")
);
CREATE INDEX "IDX_execution_agentflowId" ON "execution" ("agentflowId");

CREATE TABLE "custom_mcp_server" (
  "id" text NOT NULL,
  "name" text NOT NULL,
  "serverUrl" text NOT NULL,
  "iconSrc" text,
  "color" text,
  "authType" text NOT NULL DEFAULT 'NONE',
  "authConfig" text,
  "tools" text,
  "toolCount" bigint NOT NULL DEFAULT 0,
  "status" text NOT NULL DEFAULT 'PENDING',
  "workspaceId" text,
  "createdDate" timestamp(3) NOT NULL DEFAULT (now() AT TIME ZONE 'utc'),
  "updatedDate" timestamp(3) NOT NULL DEFAULT (now() AT TIME ZONE 'utc'),
  "rowid" bigint GENERATED ALWAYS AS IDENTITY,
  PRIMARY KEY ("id")
);

CREATE TABLE "schedule_record" (
  "id" text NOT NULL,
  "triggerType" text NOT NULL,
  "targetId" text NOT NULL,
  "nodeId" text,
  "cronExpression" text NOT NULL,
  "timezone" text NOT NULL DEFAULT 'UTC',
  "enabled" boolean NOT NULL DEFAULT true,
  "scheduleInputMode" text NOT NULL DEFAULT 'text',
  "defaultInput" text,
  "defaultForm" text,
  "lastRunAt" timestamp(3),
  "nextRunAt" timestamp(3),
  "endDate" timestamp(3),
  "workspaceId" text,
  "createdDate" timestamp(3) NOT NULL DEFAULT (now() AT TIME ZONE 'utc'),
  "updatedDate" timestamp(3) NOT NULL DEFAULT (now() AT TIME ZONE 'utc'),
  "rowid" bigint GENERATED ALWAYS AS IDENTITY,
  PRIMARY KEY ("id")
);

CREATE TABLE "schedule_trigger_log" (
  "id" text NOT NULL,
  "scheduleRecordId" text NOT NULL,
  "triggerType" text NOT NULL,
  "targetId" text NOT NULL,
  "executionId" text,
  "status" text NOT NULL,
  "error" text,
  "elapsedTimeMs" bigint,
  "scheduledAt" timestamp(3) NOT NULL,
  "workspaceId" text,
  "createdDate" timestamp(3) NOT NULL DEFAULT (now() AT TIME ZONE 'utc'),
  "rowid" bigint GENERATED ALWAYS AS IDENTITY,
  PRIMARY KEY ("id")
);

CREATE TABLE "organization" (
  "id" text NOT NULL,
  "name" text NOT NULL DEFAULT 'Default Organization',
  "customerId" text,
  "subscriptionId" text,
  "createdDate" timestamp(3) NOT NULL DEFAULT (now() AT TIME ZONE 'utc'),
  "updatedDate" timestamp(3) NOT NULL DEFAULT (now() AT TIME ZONE 'utc'),
  "createdBy" text,
  "updatedBy" text,
  "rowid" bigint GENERATED ALWAYS AS IDENTITY,
  PRIMARY KEY ("id")
);

CREATE TABLE "user" (
  "id" text NOT NULL,
  "name" text NOT NULL,
  "email" text NOT NULL,
  "credential" text,
  "tempToken" text,
  "tokenExpiry" timestamp(3),
  "status" text NOT NULL DEFAULT 'unverified',
  "createdDate" timestamp(3) NOT NULL DEFAULT (now() AT TIME ZONE 'utc'),
  "updatedDate" timestamp(3) NOT NULL DEFAULT (now() AT TIME ZONE 'utc'),
  "createdBy" text,
  "updatedBy" text,
  "rowid" bigint GENERATED ALWAYS AS IDENTITY,
  PRIMARY KEY ("id"),
  UNIQUE ("email")
);

CREATE TABLE "role" (
  "id" text NOT NULL,
  "organizationId" text,
  "name" text NOT NULL,
  "description" text,
  "permissions" text NOT NULL,
  "createdDate" timestamp(3) NOT NULL DEFAULT (now() AT TIME ZONE 'utc'),
  "updatedDate" timestamp(3) NOT NULL DEFAULT (now() AT TIME ZONE 'utc'),
  "createdBy" text,
  "updatedBy" text,
  "rowid" bigint GENERATED ALWAYS AS IDENTITY,
  PRIMARY KEY ("id")
);

CREATE TABLE "organization_user" (
  "organizationId" text NOT NULL,
  "userId" text NOT NULL,
  "roleId" text NOT NULL,
  "status" text NOT NULL DEFAULT 'active',
  "createdDate" timestamp(3) NOT NULL DEFAULT (now() AT TIME ZONE 'utc'),
  "updatedDate" timestamp(3) NOT NULL DEFAULT (now() AT TIME ZONE 'utc'),
  "createdBy" text,
  "updatedBy" text,
  "rowid" bigint GENERATED ALWAYS AS IDENTITY,
  PRIMARY KEY ("organizationId", "userId")
);

CREATE TABLE "workspace" (
  "id" text NOT NULL,
  "name" text NOT NULL DEFAULT 'Default Workspace',
  "description" text,
  "organizationId" text,
  "createdDate" timestamp(3) NOT NULL DEFAULT (now() AT TIME ZONE 'utc'),
  "updatedDate" timestamp(3) NOT NULL DEFAULT (now() AT TIME ZONE 'utc'),
  "createdBy" text,
  "updatedBy" text,
  "rowid" bigint GENERATED ALWAYS AS IDENTITY,
  PRIMARY KEY ("id")
);

CREATE TABLE "workspace_user" (
  "workspaceId" text NOT NULL,
  "userId" text NOT NULL,
  "roleId" text NOT NULL,
  "status" text NOT NULL DEFAULT 'invited',
  "lastLogin" text,
  "createdDate" timestamp(3) NOT NULL DEFAULT (now() AT TIME ZONE 'utc'),
  "updatedDate" timestamp(3) NOT NULL DEFAULT (now() AT TIME ZONE 'utc'),
  "createdBy" text,
  "updatedBy" text,
  "rowid" bigint GENERATED ALWAYS AS IDENTITY,
  PRIMARY KEY ("workspaceId", "userId")
);

CREATE TABLE "workspace_shared" (
  "id" text NOT NULL,
  "workspaceId" text NOT NULL,
  "sharedItemId" text NOT NULL,
  "itemType" text NOT NULL,
  "createdDate" timestamp(3) NOT NULL DEFAULT (now() AT TIME ZONE 'utc'),
  "updatedDate" timestamp(3) NOT NULL DEFAULT (now() AT TIME ZONE 'utc'),
  "rowid" bigint GENERATED ALWAYS AS IDENTITY,
  PRIMARY KEY ("id")
);

CREATE TABLE "login_method" (
  "id" text NOT NULL,
  "organizationId" text,
  "name" text NOT NULL,
  "config" text NOT NULL,
  "status" text NOT NULL DEFAULT 'enable',
  "createdDate" timestamp(3) NOT NULL DEFAULT (now() AT TIME ZONE 'utc'),
  "updatedDate" timestamp(3) NOT NULL DEFAULT (now() AT TIME ZONE 'utc'),
  "createdBy" text,
  "updatedBy" text,
  "rowid" bigint GENERATED ALWAYS AS IDENTITY,
  PRIMARY KEY ("id")
);

CREATE TABLE "login_activity" (
  "id" text NOT NULL,
  "username" text NOT NULL,
  "activityCode" bigint NOT NULL,
  "loginMode" text,
  "message" text NOT NULL,
  "attemptedDateTime" timestamp(3) NOT NULL DEFAULT (now() AT TIME ZONE 'utc'),
  "rowid" bigint GENERATED ALWAYS AS IDENTITY,
  PRIMARY KEY ("id")
);

CREATE TABLE "login_sessions" (
  "sid" text NOT NULL,
  "sess" text NOT NULL,
  "expire" bigint,
  "rowid" bigint GENERATED ALWAYS AS IDENTITY,
  PRIMARY KEY ("sid")
);

CREATE TABLE "project_space" (
  "id" text NOT NULL,
  "name" text NOT NULL,
  "local_path" text NOT NULL,
  "user_id" text NOT NULL,
  "workspace_id" text,
  "created_date" timestamp(3) NOT NULL DEFAULT (now() AT TIME ZONE 'utc'),
  "updated_date" timestamp(3) NOT NULL DEFAULT (now() AT TIME ZONE 'utc'),
  "rowid" bigint GENERATED ALWAYS AS IDENTITY,
  PRIMARY KEY ("id"),
  UNIQUE ("user_id", "name")
);

CREATE TABLE "chatbot_session" (
  "id" text NOT NULL,
  "title" text NOT NULL,
  "title_is_generated" boolean NOT NULL DEFAULT false,
  "user_id" text NOT NULL,
  "workspace_id" text,
  "project_space_id" text,
  "default_agentflow_id" text,
  "context_policy" text,
  "created_date" timestamp(3) NOT NULL DEFAULT (now() AT TIME ZONE 'utc'),
  "last_activity_date" timestamp(3) NOT NULL DEFAULT (now() AT TIME ZONE 'utc'),
  "rowid" bigint GENERATED ALWAYS AS IDENTITY,
  PRIMARY KEY ("id")
);
CREATE INDEX "IDX_chatbot_session_user" ON "chatbot_session" ("user_id", "last_activity_date");

CREATE TABLE "chatbot_message" (
  "id" text NOT NULL,
  "session_id" text NOT NULL,
  "parent_message_id" text,
  "branch_id" text NOT NULL,
  "role" text NOT NULL,
  "content" text NOT NULL,
  "attachments" text,
  "transcription" text,
  "agentflow_id" text,
  "chat_message_id" text,
  "retry_of_message_id" text,
  "version" bigint NOT NULL DEFAULT 1,
  "status" text NOT NULL,
  "created_date" timestamp(3) NOT NULL DEFAULT (now() AT TIME ZONE 'utc'),
  "rowid" bigint GENERATED ALWAYS AS IDENTITY,
  PRIMARY KEY ("id")
);
CREATE INDEX "IDX_chatbot_message_session" ON "chatbot_message" ("session_id", "created_date");

CREATE TABLE "workflow_execution_link" (
  "id" text NOT NULL,
  "message_id" text NOT NULL,
  "agentflow_id" text NOT NULL,
  "execution_id" text,
  "status" text NOT NULL,
  "start_time" timestamp(3) NOT NULL DEFAULT (now() AT TIME ZONE 'utc'),
  "end_time" timestamp(3),
  "duration_ms" bigint,
  "error" text,
  "override_config" text,
  "usage" text,
  "rowid" bigint GENERATED ALWAYS AS IDENTITY,
  PRIMARY KEY ("id")
);

CREATE TABLE "skill" (
  "id" text NOT NULL,
  "name" text NOT NULL,
  "description" text NOT NULL,
  "version" text,
  "license" text,
  "source" text NOT NULL,
  "enabled" boolean NOT NULL DEFAULT true,
  "dir_path" text NOT NULL,
  "checksum" text NOT NULL,
  "file_count" bigint NOT NULL DEFAULT 0,
  "size_bytes" bigint NOT NULL DEFAULT 0,
  "has_scripts" boolean NOT NULL DEFAULT false,
  "workspace_id" text,
  "created_date" timestamp(3) NOT NULL DEFAULT (now() AT TIME ZONE 'utc'),
  "updated_date" timestamp(3) NOT NULL DEFAULT (now() AT TIME ZONE 'utc'),
  "rowid" bigint GENERATED ALWAYS AS IDENTITY,
  PRIMARY KEY ("id"),
  UNIQUE ("workspace_id", "name")
);

CREATE TABLE "note_pref" (
  "id" text NOT NULL,
  "user_id" text NOT NULL,
  "workspace_id" text,
  "favorites" text NOT NULL DEFAULT '[]',
  "open_tabs" text NOT NULL DEFAULT '[]',
  "active_tab" text,
  "updated_date" timestamp(3) NOT NULL DEFAULT (now() AT TIME ZONE 'utc'),
  "rowid" bigint GENERATED ALWAYS AS IDENTITY,
  PRIMARY KEY ("id"),
  UNIQUE ("user_id", "workspace_id")
);

CREATE TABLE "document_store_vector" (
  "id" text NOT NULL,
  "storeId" text NOT NULL,
  "docId" text NOT NULL,
  "chunkId" text NOT NULL,
  "hash" text NOT NULL,
  "model" text NOT NULL,
  "embedding" text NOT NULL,
  "pageContent" text NOT NULL,
  "metadata" text,
  "rowid" bigint GENERATED ALWAYS AS IDENTITY,
  PRIMARY KEY ("id")
);
CREATE INDEX "IDX_document_store_vector_storeId" ON "document_store_vector" ("storeId");

CREATE TABLE "document_store_source" (
  "id" text NOT NULL,
  "storeId" text NOT NULL,
  "loaderId" text NOT NULL,
  "sourceId" text NOT NULL,
  "uri" text NOT NULL,
  "currentVersion" bigint NOT NULL,
  "contentHash" text NOT NULL,
  "processingMode" text NOT NULL,
  "processingModel" text,
  "pagesMax" bigint NOT NULL,
  "status" text NOT NULL,
  "createdDate" timestamp(3) NOT NULL DEFAULT (now() AT TIME ZONE 'utc'),
  "updatedDate" timestamp(3) NOT NULL DEFAULT (now() AT TIME ZONE 'utc'),
  "rowid" bigint GENERATED ALWAYS AS IDENTITY,
  PRIMARY KEY ("id")
);
CREATE UNIQUE INDEX "IDX_document_store_source" ON "document_store_source" ("storeId", "sourceId");

CREATE TABLE "document_store_segment" (
  "id" text NOT NULL,
  "storeId" text NOT NULL,
  "sourceId" text NOT NULL,
  "version" bigint NOT NULL,
  "segmentIndex" bigint NOT NULL,
  "pageStart" bigint NOT NULL,
  "pageEnd" bigint NOT NULL,
  "sectionPath" text,
  "mdPath" text NOT NULL,
  "metadata" text,
  "status" text NOT NULL,
  "promptVersion" text,
  "error" text,
  "rowid" bigint GENERATED ALWAYS AS IDENTITY,
  PRIMARY KEY ("id")
);
CREATE INDEX "IDX_document_store_segment" ON "document_store_segment" ("storeId", "sourceId", "version", "segmentIndex");

CREATE TABLE "rag_job" (
  "id" text NOT NULL,
  "storeId" text NOT NULL,
  "sourceId" text,
  "kind" text NOT NULL,
  "status" text NOT NULL,
  "progress" text,
  "warnings" text,
  "error" text,
  "result" text,
  "createdBy" text,
  "createdDate" timestamp(3) NOT NULL DEFAULT (now() AT TIME ZONE 'utc'),
  "startedAt" timestamp(3),
  "endedAt" timestamp(3),
  "rowid" bigint GENERATED ALWAYS AS IDENTITY,
  PRIMARY KEY ("id")
);
CREATE INDEX "IDX_rag_job_storeId" ON "rag_job" ("storeId", "createdDate");
