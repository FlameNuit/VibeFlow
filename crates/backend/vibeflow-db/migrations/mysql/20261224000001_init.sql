-- VibeFlow schema for MySQL 8.0.13 and MariaDB 10.5, or later: same tables and columns as SQLite.
-- `rowid` keeps the order in which the rows were written, as SQLite does by itself.
-- The binary collation makes comparisons exact, as in SQLite.

CREATE TABLE `chat_flow` (
  `id` varchar(255) NOT NULL,
  `name` longtext NOT NULL,
  `flowData` longtext NOT NULL,
  `deployed` boolean,
  `isPublic` boolean,
  `apikeyid` longtext,
  `chatbotConfig` longtext,
  `apiConfig` longtext,
  `analytic` longtext,
  `speechToText` longtext,
  `textToSpeech` longtext,
  `followUpPrompts` longtext,
  `category` longtext,
  `type` longtext NOT NULL DEFAULT ('CHATFLOW'),
  `mcpServerConfig` longtext,
  `webhookSecret` longtext,
  `webhookSecretConfigured` boolean NOT NULL DEFAULT false,
  `workspaceId` longtext,
  `createdDate` datetime(3) NOT NULL DEFAULT CURRENT_TIMESTAMP(3),
  `updatedDate` datetime(3) NOT NULL DEFAULT CURRENT_TIMESTAMP(3),
  `rowid` bigint NOT NULL AUTO_INCREMENT UNIQUE,
  PRIMARY KEY (`id`)
) CHARACTER SET utf8mb4 COLLATE utf8mb4_bin ENGINE = InnoDB;

CREATE TABLE `chat_message` (
  `id` varchar(255) NOT NULL,
  `role` longtext NOT NULL,
  `chatflowid` varchar(255) NOT NULL,
  `executionId` longtext,
  `content` longtext NOT NULL,
  `sourceDocuments` longtext,
  `usedTools` longtext,
  `fileAnnotations` longtext,
  `agentReasoning` longtext,
  `reasonContent` longtext,
  `fileUploads` longtext,
  `artifacts` longtext,
  `action` longtext,
  `chatType` longtext NOT NULL DEFAULT ('INTERNAL'),
  `chatId` longtext NOT NULL,
  `memoryType` longtext,
  `sessionId` longtext,
  `leadEmail` longtext,
  `followUpPrompts` longtext,
  `createdDate` datetime(3) NOT NULL DEFAULT CURRENT_TIMESTAMP(3),
  `rowid` bigint NOT NULL AUTO_INCREMENT UNIQUE,
  PRIMARY KEY (`id`),
  KEY `IDX_chat_message_chatId` (`chatId`(191)),
  KEY `IDX_chat_message_chatflowid` (`chatflowid`)
) CHARACTER SET utf8mb4 COLLATE utf8mb4_bin ENGINE = InnoDB;

CREATE TABLE `chat_message_feedback` (
  `id` varchar(255) NOT NULL,
  `chatflowid` longtext NOT NULL,
  `chatId` longtext NOT NULL,
  `messageId` varchar(255) NOT NULL,
  `rating` longtext,
  `content` longtext,
  `createdDate` datetime(3) NOT NULL DEFAULT CURRENT_TIMESTAMP(3),
  `rowid` bigint NOT NULL AUTO_INCREMENT UNIQUE,
  PRIMARY KEY (`id`),
  UNIQUE (`messageId`)
) CHARACTER SET utf8mb4 COLLATE utf8mb4_bin ENGINE = InnoDB;

CREATE TABLE `credential` (
  `id` varchar(255) NOT NULL,
  `name` longtext NOT NULL,
  `credentialName` longtext NOT NULL,
  `encryptedData` longtext NOT NULL,
  `workspaceId` longtext,
  `createdDate` datetime(3) NOT NULL DEFAULT CURRENT_TIMESTAMP(3),
  `updatedDate` datetime(3) NOT NULL DEFAULT CURRENT_TIMESTAMP(3),
  `rowid` bigint NOT NULL AUTO_INCREMENT UNIQUE,
  PRIMARY KEY (`id`)
) CHARACTER SET utf8mb4 COLLATE utf8mb4_bin ENGINE = InnoDB;

CREATE TABLE `tool` (
  `id` varchar(255) NOT NULL,
  `name` longtext NOT NULL,
  `description` longtext NOT NULL,
  `color` longtext NOT NULL,
  `iconSrc` longtext,
  `schema` longtext,
  `func` longtext,
  `workspaceId` longtext,
  `createdDate` datetime(3) NOT NULL DEFAULT CURRENT_TIMESTAMP(3),
  `updatedDate` datetime(3) NOT NULL DEFAULT CURRENT_TIMESTAMP(3),
  `rowid` bigint NOT NULL AUTO_INCREMENT UNIQUE,
  PRIMARY KEY (`id`)
) CHARACTER SET utf8mb4 COLLATE utf8mb4_bin ENGINE = InnoDB;

CREATE TABLE `assistant` (
  `id` varchar(255) NOT NULL,
  `details` longtext NOT NULL,
  `credential` longtext NOT NULL,
  `iconSrc` longtext,
  `type` longtext,
  `workspaceId` longtext,
  `createdDate` datetime(3) NOT NULL DEFAULT CURRENT_TIMESTAMP(3),
  `updatedDate` datetime(3) NOT NULL DEFAULT CURRENT_TIMESTAMP(3),
  `rowid` bigint NOT NULL AUTO_INCREMENT UNIQUE,
  PRIMARY KEY (`id`)
) CHARACTER SET utf8mb4 COLLATE utf8mb4_bin ENGINE = InnoDB;

CREATE TABLE `variable` (
  `id` varchar(255) NOT NULL,
  `name` longtext NOT NULL,
  `value` longtext,
  `type` longtext NOT NULL DEFAULT ('string'),
  `workspaceId` longtext,
  `createdDate` datetime(3) NOT NULL DEFAULT CURRENT_TIMESTAMP(3),
  `updatedDate` datetime(3) NOT NULL DEFAULT CURRENT_TIMESTAMP(3),
  `rowid` bigint NOT NULL AUTO_INCREMENT UNIQUE,
  PRIMARY KEY (`id`)
) CHARACTER SET utf8mb4 COLLATE utf8mb4_bin ENGINE = InnoDB;

CREATE TABLE `apikey` (
  `id` varchar(255) NOT NULL,
  `apiKey` longtext NOT NULL,
  `apiSecret` longtext NOT NULL,
  `keyName` longtext NOT NULL,
  `permissions` longtext NOT NULL DEFAULT ('[]'),
  `workspaceId` longtext,
  `updatedDate` datetime(3) NOT NULL DEFAULT CURRENT_TIMESTAMP(3),
  `rowid` bigint NOT NULL AUTO_INCREMENT UNIQUE,
  PRIMARY KEY (`id`)
) CHARACTER SET utf8mb4 COLLATE utf8mb4_bin ENGINE = InnoDB;

CREATE TABLE `upsert_history` (
  `id` varchar(255) NOT NULL,
  `chatflowid` longtext NOT NULL,
  `result` longtext NOT NULL,
  `flowData` longtext NOT NULL,
  `date` datetime(3) NOT NULL DEFAULT CURRENT_TIMESTAMP(3),
  `rowid` bigint NOT NULL AUTO_INCREMENT UNIQUE,
  PRIMARY KEY (`id`)
) CHARACTER SET utf8mb4 COLLATE utf8mb4_bin ENGINE = InnoDB;

CREATE TABLE `document_store` (
  `id` varchar(255) NOT NULL,
  `name` longtext NOT NULL,
  `description` longtext,
  `loaders` longtext,
  `whereUsed` longtext,
  `status` longtext NOT NULL,
  `vectorStoreConfig` longtext,
  `embeddingConfig` longtext,
  `recordManagerConfig` longtext,
  `workspaceId` longtext,
  `createdDate` datetime(3) NOT NULL DEFAULT CURRENT_TIMESTAMP(3),
  `updatedDate` datetime(3) NOT NULL DEFAULT CURRENT_TIMESTAMP(3),
  `pipelineVersion` bigint NOT NULL DEFAULT 1,
  `kgEngine` longtext NOT NULL DEFAULT ('none'),
  `kgConfig` longtext,
  `retrievalConfig` longtext,
  `kgStatus` longtext,
  `rowid` bigint NOT NULL AUTO_INCREMENT UNIQUE,
  PRIMARY KEY (`id`)
) CHARACTER SET utf8mb4 COLLATE utf8mb4_bin ENGINE = InnoDB;

CREATE TABLE `document_store_file_chunk` (
  `id` varchar(255) NOT NULL,
  `docId` varchar(255) NOT NULL,
  `storeId` varchar(255) NOT NULL,
  `chunkNo` bigint NOT NULL,
  `pageContent` longtext NOT NULL,
  `metadata` longtext,
  `segmentId` longtext,
  `documentVersion` bigint,
  `vectorId` longtext,
  `graphHash` longtext,
  `rowid` bigint NOT NULL AUTO_INCREMENT UNIQUE,
  PRIMARY KEY (`id`),
  KEY `IDX_document_store_file_chunk_storeId` (`storeId`, `docId`, `chunkNo`),
  KEY `IDX_dsfc_storeId` (`storeId`),
  KEY `IDX_dsfc_docId` (`docId`)
) CHARACTER SET utf8mb4 COLLATE utf8mb4_bin ENGINE = InnoDB;

CREATE TABLE `lead` (
  `id` varchar(255) NOT NULL,
  `name` longtext,
  `email` longtext,
  `phone` longtext,
  `chatflowid` longtext NOT NULL,
  `chatId` longtext NOT NULL,
  `createdDate` datetime(3) NOT NULL DEFAULT CURRENT_TIMESTAMP(3),
  `rowid` bigint NOT NULL AUTO_INCREMENT UNIQUE,
  PRIMARY KEY (`id`)
) CHARACTER SET utf8mb4 COLLATE utf8mb4_bin ENGINE = InnoDB;

CREATE TABLE `custom_template` (
  `id` varchar(255) NOT NULL,
  `name` longtext NOT NULL,
  `flowData` longtext NOT NULL,
  `description` longtext,
  `badge` longtext,
  `framework` longtext,
  `usecases` longtext,
  `type` longtext,
  `workspaceId` longtext,
  `createdDate` datetime(3) NOT NULL DEFAULT CURRENT_TIMESTAMP(3),
  `updatedDate` datetime(3) NOT NULL DEFAULT CURRENT_TIMESTAMP(3),
  `rowid` bigint NOT NULL AUTO_INCREMENT UNIQUE,
  PRIMARY KEY (`id`)
) CHARACTER SET utf8mb4 COLLATE utf8mb4_bin ENGINE = InnoDB;

CREATE TABLE `dataset` (
  `id` varchar(255) NOT NULL,
  `name` longtext NOT NULL,
  `description` longtext,
  `workspaceId` longtext,
  `createdDate` datetime(3) NOT NULL DEFAULT CURRENT_TIMESTAMP(3),
  `updatedDate` datetime(3) NOT NULL DEFAULT CURRENT_TIMESTAMP(3),
  `rowid` bigint NOT NULL AUTO_INCREMENT UNIQUE,
  PRIMARY KEY (`id`)
) CHARACTER SET utf8mb4 COLLATE utf8mb4_bin ENGINE = InnoDB;

CREATE TABLE `dataset_row` (
  `id` varchar(255) NOT NULL,
  `datasetId` longtext NOT NULL,
  `input` longtext NOT NULL,
  `output` longtext,
  `sequenceNo` bigint NOT NULL DEFAULT -1,
  `updatedDate` datetime(3) NOT NULL DEFAULT CURRENT_TIMESTAMP(3),
  `rowid` bigint NOT NULL AUTO_INCREMENT UNIQUE,
  PRIMARY KEY (`id`)
) CHARACTER SET utf8mb4 COLLATE utf8mb4_bin ENGINE = InnoDB;

CREATE TABLE `evaluator` (
  `id` varchar(255) NOT NULL,
  `name` longtext NOT NULL,
  `type` longtext,
  `config` longtext,
  `workspaceId` longtext,
  `createdDate` datetime(3) NOT NULL DEFAULT CURRENT_TIMESTAMP(3),
  `updatedDate` datetime(3) NOT NULL DEFAULT CURRENT_TIMESTAMP(3),
  `rowid` bigint NOT NULL AUTO_INCREMENT UNIQUE,
  PRIMARY KEY (`id`)
) CHARACTER SET utf8mb4 COLLATE utf8mb4_bin ENGINE = InnoDB;

CREATE TABLE `evaluation` (
  `id` varchar(255) NOT NULL,
  `name` longtext NOT NULL,
  `chatflowId` longtext NOT NULL,
  `chatflowName` longtext NOT NULL,
  `datasetId` longtext NOT NULL,
  `datasetName` longtext NOT NULL,
  `additionalConfig` longtext,
  `average_metrics` longtext,
  `status` longtext NOT NULL,
  `evaluationType` longtext,
  `workspaceId` longtext,
  `runDate` datetime(3) NOT NULL DEFAULT CURRENT_TIMESTAMP(3),
  `rowid` bigint NOT NULL AUTO_INCREMENT UNIQUE,
  PRIMARY KEY (`id`)
) CHARACTER SET utf8mb4 COLLATE utf8mb4_bin ENGINE = InnoDB;

CREATE TABLE `evaluation_run` (
  `id` varchar(255) NOT NULL,
  `evaluationId` longtext NOT NULL,
  `input` longtext NOT NULL,
  `expectedOutput` longtext,
  `actualOutput` longtext,
  `metrics` longtext,
  `llmEvaluators` longtext,
  `evaluators` longtext,
  `errors` longtext,
  `runDate` datetime(3) NOT NULL DEFAULT CURRENT_TIMESTAMP(3),
  `rowid` bigint NOT NULL AUTO_INCREMENT UNIQUE,
  PRIMARY KEY (`id`)
) CHARACTER SET utf8mb4 COLLATE utf8mb4_bin ENGINE = InnoDB;

CREATE TABLE `execution` (
  `id` varchar(255) NOT NULL,
  `executionData` longtext NOT NULL,
  `state` longtext NOT NULL,
  `agentflowId` varchar(255) NOT NULL,
  `sessionId` longtext NOT NULL,
  `action` longtext,
  `isPublic` boolean,
  `workspaceId` longtext,
  `stoppedDate` datetime(3),
  `createdDate` datetime(3) NOT NULL DEFAULT CURRENT_TIMESTAMP(3),
  `updatedDate` datetime(3) NOT NULL DEFAULT CURRENT_TIMESTAMP(3),
  `rowid` bigint NOT NULL AUTO_INCREMENT UNIQUE,
  PRIMARY KEY (`id`),
  KEY `IDX_execution_agentflowId` (`agentflowId`)
) CHARACTER SET utf8mb4 COLLATE utf8mb4_bin ENGINE = InnoDB;

CREATE TABLE `custom_mcp_server` (
  `id` varchar(255) NOT NULL,
  `name` longtext NOT NULL,
  `serverUrl` longtext NOT NULL,
  `iconSrc` longtext,
  `color` longtext,
  `authType` longtext NOT NULL DEFAULT ('NONE'),
  `authConfig` longtext,
  `tools` longtext,
  `toolCount` bigint NOT NULL DEFAULT 0,
  `status` longtext NOT NULL DEFAULT ('PENDING'),
  `workspaceId` longtext,
  `createdDate` datetime(3) NOT NULL DEFAULT CURRENT_TIMESTAMP(3),
  `updatedDate` datetime(3) NOT NULL DEFAULT CURRENT_TIMESTAMP(3),
  `rowid` bigint NOT NULL AUTO_INCREMENT UNIQUE,
  PRIMARY KEY (`id`)
) CHARACTER SET utf8mb4 COLLATE utf8mb4_bin ENGINE = InnoDB;

CREATE TABLE `schedule_record` (
  `id` varchar(255) NOT NULL,
  `triggerType` longtext NOT NULL,
  `targetId` longtext NOT NULL,
  `nodeId` longtext,
  `cronExpression` longtext NOT NULL,
  `timezone` longtext NOT NULL DEFAULT ('UTC'),
  `enabled` boolean NOT NULL DEFAULT true,
  `scheduleInputMode` longtext NOT NULL DEFAULT ('text'),
  `defaultInput` longtext,
  `defaultForm` longtext,
  `lastRunAt` datetime(3),
  `nextRunAt` datetime(3),
  `endDate` datetime(3),
  `workspaceId` longtext,
  `createdDate` datetime(3) NOT NULL DEFAULT CURRENT_TIMESTAMP(3),
  `updatedDate` datetime(3) NOT NULL DEFAULT CURRENT_TIMESTAMP(3),
  `rowid` bigint NOT NULL AUTO_INCREMENT UNIQUE,
  PRIMARY KEY (`id`)
) CHARACTER SET utf8mb4 COLLATE utf8mb4_bin ENGINE = InnoDB;

CREATE TABLE `schedule_trigger_log` (
  `id` varchar(255) NOT NULL,
  `scheduleRecordId` longtext NOT NULL,
  `triggerType` longtext NOT NULL,
  `targetId` longtext NOT NULL,
  `executionId` longtext,
  `status` longtext NOT NULL,
  `error` longtext,
  `elapsedTimeMs` bigint,
  `scheduledAt` datetime(3) NOT NULL,
  `workspaceId` longtext,
  `createdDate` datetime(3) NOT NULL DEFAULT CURRENT_TIMESTAMP(3),
  `rowid` bigint NOT NULL AUTO_INCREMENT UNIQUE,
  PRIMARY KEY (`id`)
) CHARACTER SET utf8mb4 COLLATE utf8mb4_bin ENGINE = InnoDB;

CREATE TABLE `organization` (
  `id` varchar(255) NOT NULL,
  `name` longtext NOT NULL DEFAULT ('Default Organization'),
  `customerId` longtext,
  `subscriptionId` longtext,
  `createdDate` datetime(3) NOT NULL DEFAULT CURRENT_TIMESTAMP(3),
  `updatedDate` datetime(3) NOT NULL DEFAULT CURRENT_TIMESTAMP(3),
  `createdBy` longtext,
  `updatedBy` longtext,
  `rowid` bigint NOT NULL AUTO_INCREMENT UNIQUE,
  PRIMARY KEY (`id`)
) CHARACTER SET utf8mb4 COLLATE utf8mb4_bin ENGINE = InnoDB;

CREATE TABLE `user` (
  `id` varchar(255) NOT NULL,
  `name` longtext NOT NULL,
  `email` varchar(255) NOT NULL,
  `credential` longtext,
  `tempToken` longtext,
  `tokenExpiry` datetime(3),
  `status` longtext NOT NULL DEFAULT ('unverified'),
  `createdDate` datetime(3) NOT NULL DEFAULT CURRENT_TIMESTAMP(3),
  `updatedDate` datetime(3) NOT NULL DEFAULT CURRENT_TIMESTAMP(3),
  `createdBy` longtext,
  `updatedBy` longtext,
  `rowid` bigint NOT NULL AUTO_INCREMENT UNIQUE,
  PRIMARY KEY (`id`),
  UNIQUE (`email`)
) CHARACTER SET utf8mb4 COLLATE utf8mb4_bin ENGINE = InnoDB;

CREATE TABLE `role` (
  `id` varchar(255) NOT NULL,
  `organizationId` longtext,
  `name` longtext NOT NULL,
  `description` longtext,
  `permissions` longtext NOT NULL,
  `createdDate` datetime(3) NOT NULL DEFAULT CURRENT_TIMESTAMP(3),
  `updatedDate` datetime(3) NOT NULL DEFAULT CURRENT_TIMESTAMP(3),
  `createdBy` longtext,
  `updatedBy` longtext,
  `rowid` bigint NOT NULL AUTO_INCREMENT UNIQUE,
  PRIMARY KEY (`id`)
) CHARACTER SET utf8mb4 COLLATE utf8mb4_bin ENGINE = InnoDB;

CREATE TABLE `organization_user` (
  `organizationId` varchar(255) NOT NULL,
  `userId` varchar(255) NOT NULL,
  `roleId` longtext NOT NULL,
  `status` longtext NOT NULL DEFAULT ('active'),
  `createdDate` datetime(3) NOT NULL DEFAULT CURRENT_TIMESTAMP(3),
  `updatedDate` datetime(3) NOT NULL DEFAULT CURRENT_TIMESTAMP(3),
  `createdBy` longtext,
  `updatedBy` longtext,
  `rowid` bigint NOT NULL AUTO_INCREMENT UNIQUE,
  PRIMARY KEY (`organizationId`, `userId`)
) CHARACTER SET utf8mb4 COLLATE utf8mb4_bin ENGINE = InnoDB;

CREATE TABLE `workspace` (
  `id` varchar(255) NOT NULL,
  `name` longtext NOT NULL DEFAULT ('Default Workspace'),
  `description` longtext,
  `organizationId` longtext,
  `createdDate` datetime(3) NOT NULL DEFAULT CURRENT_TIMESTAMP(3),
  `updatedDate` datetime(3) NOT NULL DEFAULT CURRENT_TIMESTAMP(3),
  `createdBy` longtext,
  `updatedBy` longtext,
  `rowid` bigint NOT NULL AUTO_INCREMENT UNIQUE,
  PRIMARY KEY (`id`)
) CHARACTER SET utf8mb4 COLLATE utf8mb4_bin ENGINE = InnoDB;

CREATE TABLE `workspace_user` (
  `workspaceId` varchar(255) NOT NULL,
  `userId` varchar(255) NOT NULL,
  `roleId` longtext NOT NULL,
  `status` longtext NOT NULL DEFAULT ('invited'),
  `lastLogin` longtext,
  `createdDate` datetime(3) NOT NULL DEFAULT CURRENT_TIMESTAMP(3),
  `updatedDate` datetime(3) NOT NULL DEFAULT CURRENT_TIMESTAMP(3),
  `createdBy` longtext,
  `updatedBy` longtext,
  `rowid` bigint NOT NULL AUTO_INCREMENT UNIQUE,
  PRIMARY KEY (`workspaceId`, `userId`)
) CHARACTER SET utf8mb4 COLLATE utf8mb4_bin ENGINE = InnoDB;

CREATE TABLE `workspace_shared` (
  `id` varchar(255) NOT NULL,
  `workspaceId` longtext NOT NULL,
  `sharedItemId` longtext NOT NULL,
  `itemType` longtext NOT NULL,
  `createdDate` datetime(3) NOT NULL DEFAULT CURRENT_TIMESTAMP(3),
  `updatedDate` datetime(3) NOT NULL DEFAULT CURRENT_TIMESTAMP(3),
  `rowid` bigint NOT NULL AUTO_INCREMENT UNIQUE,
  PRIMARY KEY (`id`)
) CHARACTER SET utf8mb4 COLLATE utf8mb4_bin ENGINE = InnoDB;

CREATE TABLE `login_method` (
  `id` varchar(255) NOT NULL,
  `organizationId` longtext,
  `name` longtext NOT NULL,
  `config` longtext NOT NULL,
  `status` longtext NOT NULL DEFAULT ('enable'),
  `createdDate` datetime(3) NOT NULL DEFAULT CURRENT_TIMESTAMP(3),
  `updatedDate` datetime(3) NOT NULL DEFAULT CURRENT_TIMESTAMP(3),
  `createdBy` longtext,
  `updatedBy` longtext,
  `rowid` bigint NOT NULL AUTO_INCREMENT UNIQUE,
  PRIMARY KEY (`id`)
) CHARACTER SET utf8mb4 COLLATE utf8mb4_bin ENGINE = InnoDB;

CREATE TABLE `login_activity` (
  `id` varchar(255) NOT NULL,
  `username` longtext NOT NULL,
  `activityCode` bigint NOT NULL,
  `loginMode` longtext,
  `message` longtext NOT NULL,
  `attemptedDateTime` datetime(3) NOT NULL DEFAULT CURRENT_TIMESTAMP(3),
  `rowid` bigint NOT NULL AUTO_INCREMENT UNIQUE,
  PRIMARY KEY (`id`)
) CHARACTER SET utf8mb4 COLLATE utf8mb4_bin ENGINE = InnoDB;

CREATE TABLE `login_sessions` (
  `sid` varchar(255) NOT NULL,
  `sess` longtext NOT NULL,
  `expire` bigint,
  `rowid` bigint NOT NULL AUTO_INCREMENT UNIQUE,
  PRIMARY KEY (`sid`)
) CHARACTER SET utf8mb4 COLLATE utf8mb4_bin ENGINE = InnoDB;

CREATE TABLE `project_space` (
  `id` varchar(255) NOT NULL,
  `name` varchar(255) NOT NULL,
  `local_path` longtext NOT NULL,
  `user_id` varchar(255) NOT NULL,
  `workspace_id` longtext,
  `created_date` datetime(3) NOT NULL DEFAULT CURRENT_TIMESTAMP(3),
  `updated_date` datetime(3) NOT NULL DEFAULT CURRENT_TIMESTAMP(3),
  `rowid` bigint NOT NULL AUTO_INCREMENT UNIQUE,
  PRIMARY KEY (`id`),
  UNIQUE (`user_id`, `name`)
) CHARACTER SET utf8mb4 COLLATE utf8mb4_bin ENGINE = InnoDB;

CREATE TABLE `chatbot_session` (
  `id` varchar(255) NOT NULL,
  `title` longtext NOT NULL,
  `title_is_generated` boolean NOT NULL DEFAULT false,
  `user_id` varchar(255) NOT NULL,
  `workspace_id` longtext,
  `project_space_id` longtext,
  `default_agentflow_id` longtext,
  `context_policy` longtext,
  `created_date` datetime(3) NOT NULL DEFAULT CURRENT_TIMESTAMP(3),
  `last_activity_date` datetime(3) NOT NULL DEFAULT CURRENT_TIMESTAMP(3),
  `rowid` bigint NOT NULL AUTO_INCREMENT UNIQUE,
  PRIMARY KEY (`id`),
  KEY `IDX_chatbot_session_user` (`user_id`, `last_activity_date`)
) CHARACTER SET utf8mb4 COLLATE utf8mb4_bin ENGINE = InnoDB;

CREATE TABLE `chatbot_message` (
  `id` varchar(255) NOT NULL,
  `session_id` varchar(255) NOT NULL,
  `parent_message_id` longtext,
  `branch_id` longtext NOT NULL,
  `role` longtext NOT NULL,
  `content` longtext NOT NULL,
  `attachments` longtext,
  `transcription` longtext,
  `agentflow_id` longtext,
  `chat_message_id` longtext,
  `retry_of_message_id` longtext,
  `version` bigint NOT NULL DEFAULT 1,
  `status` longtext NOT NULL,
  `created_date` datetime(3) NOT NULL DEFAULT CURRENT_TIMESTAMP(3),
  `rowid` bigint NOT NULL AUTO_INCREMENT UNIQUE,
  PRIMARY KEY (`id`),
  KEY `IDX_chatbot_message_session` (`session_id`, `created_date`)
) CHARACTER SET utf8mb4 COLLATE utf8mb4_bin ENGINE = InnoDB;

CREATE TABLE `workflow_execution_link` (
  `id` varchar(255) NOT NULL,
  `message_id` longtext NOT NULL,
  `agentflow_id` longtext NOT NULL,
  `execution_id` longtext,
  `status` longtext NOT NULL,
  `start_time` datetime(3) NOT NULL DEFAULT CURRENT_TIMESTAMP(3),
  `end_time` datetime(3),
  `duration_ms` bigint,
  `error` longtext,
  `override_config` longtext,
  `usage` longtext,
  `rowid` bigint NOT NULL AUTO_INCREMENT UNIQUE,
  PRIMARY KEY (`id`)
) CHARACTER SET utf8mb4 COLLATE utf8mb4_bin ENGINE = InnoDB;

CREATE TABLE `skill` (
  `id` varchar(255) NOT NULL,
  `name` varchar(255) NOT NULL,
  `description` longtext NOT NULL,
  `version` longtext,
  `license` longtext,
  `source` longtext NOT NULL,
  `enabled` boolean NOT NULL DEFAULT true,
  `dir_path` longtext NOT NULL,
  `checksum` longtext NOT NULL,
  `file_count` bigint NOT NULL DEFAULT 0,
  `size_bytes` bigint NOT NULL DEFAULT 0,
  `has_scripts` boolean NOT NULL DEFAULT false,
  `workspace_id` varchar(255),
  `created_date` datetime(3) NOT NULL DEFAULT CURRENT_TIMESTAMP(3),
  `updated_date` datetime(3) NOT NULL DEFAULT CURRENT_TIMESTAMP(3),
  `rowid` bigint NOT NULL AUTO_INCREMENT UNIQUE,
  PRIMARY KEY (`id`),
  UNIQUE (`workspace_id`, `name`)
) CHARACTER SET utf8mb4 COLLATE utf8mb4_bin ENGINE = InnoDB;

CREATE TABLE `note_pref` (
  `id` varchar(255) NOT NULL,
  `user_id` varchar(255) NOT NULL,
  `workspace_id` varchar(255),
  `favorites` longtext NOT NULL DEFAULT ('[]'),
  `open_tabs` longtext NOT NULL DEFAULT ('[]'),
  `active_tab` longtext,
  `updated_date` datetime(3) NOT NULL DEFAULT CURRENT_TIMESTAMP(3),
  `rowid` bigint NOT NULL AUTO_INCREMENT UNIQUE,
  PRIMARY KEY (`id`),
  UNIQUE (`user_id`, `workspace_id`)
) CHARACTER SET utf8mb4 COLLATE utf8mb4_bin ENGINE = InnoDB;

CREATE TABLE `document_store_vector` (
  `id` varchar(255) NOT NULL,
  `storeId` varchar(255) NOT NULL,
  `docId` longtext NOT NULL,
  `chunkId` longtext NOT NULL,
  `hash` longtext NOT NULL,
  `model` longtext NOT NULL,
  `embedding` longtext NOT NULL,
  `pageContent` longtext NOT NULL,
  `metadata` longtext,
  `rowid` bigint NOT NULL AUTO_INCREMENT UNIQUE,
  PRIMARY KEY (`id`),
  KEY `IDX_document_store_vector_storeId` (`storeId`)
) CHARACTER SET utf8mb4 COLLATE utf8mb4_bin ENGINE = InnoDB;

CREATE TABLE `document_store_source` (
  `id` varchar(255) NOT NULL,
  `storeId` varchar(255) NOT NULL,
  `loaderId` longtext NOT NULL,
  `sourceId` varchar(255) NOT NULL,
  `uri` longtext NOT NULL,
  `currentVersion` bigint NOT NULL,
  `contentHash` longtext NOT NULL,
  `processingMode` longtext NOT NULL,
  `processingModel` longtext,
  `pagesMax` bigint NOT NULL,
  `status` longtext NOT NULL,
  `createdDate` datetime(3) NOT NULL DEFAULT CURRENT_TIMESTAMP(3),
  `updatedDate` datetime(3) NOT NULL DEFAULT CURRENT_TIMESTAMP(3),
  `rowid` bigint NOT NULL AUTO_INCREMENT UNIQUE,
  PRIMARY KEY (`id`),
  UNIQUE KEY `IDX_document_store_source` (`storeId`, `sourceId`)
) CHARACTER SET utf8mb4 COLLATE utf8mb4_bin ENGINE = InnoDB;

CREATE TABLE `document_store_segment` (
  `id` varchar(255) NOT NULL,
  `storeId` varchar(255) NOT NULL,
  `sourceId` varchar(255) NOT NULL,
  `version` bigint NOT NULL,
  `segmentIndex` bigint NOT NULL,
  `pageStart` bigint NOT NULL,
  `pageEnd` bigint NOT NULL,
  `sectionPath` longtext,
  `mdPath` longtext NOT NULL,
  `metadata` longtext,
  `status` longtext NOT NULL,
  `promptVersion` longtext,
  `error` longtext,
  `rowid` bigint NOT NULL AUTO_INCREMENT UNIQUE,
  PRIMARY KEY (`id`),
  KEY `IDX_document_store_segment` (`storeId`, `sourceId`, `version`, `segmentIndex`)
) CHARACTER SET utf8mb4 COLLATE utf8mb4_bin ENGINE = InnoDB;

CREATE TABLE `rag_job` (
  `id` varchar(255) NOT NULL,
  `storeId` varchar(255) NOT NULL,
  `sourceId` longtext,
  `kind` longtext NOT NULL,
  `status` longtext NOT NULL,
  `progress` longtext,
  `warnings` longtext,
  `error` longtext,
  `result` longtext,
  `createdBy` longtext,
  `createdDate` datetime(3) NOT NULL DEFAULT CURRENT_TIMESTAMP(3),
  `startedAt` datetime(3),
  `endedAt` datetime(3),
  `rowid` bigint NOT NULL AUTO_INCREMENT UNIQUE,
  PRIMARY KEY (`id`),
  KEY `IDX_rag_job_storeId` (`storeId`, `createdDate`)
) CHARACTER SET utf8mb4 COLLATE utf8mb4_bin ENGINE = InnoDB;
