-- VibeFlow 2.0: tools compiled from Rust, folders of workflows, task list of a ChatBot session.
ALTER TABLE "tool" ADD COLUMN "wasm" text;
ALTER TABLE "chat_flow" ADD COLUMN "folderId" varchar;
ALTER TABLE "chatbot_session" ADD COLUMN "tasks" text;

CREATE TABLE IF NOT EXISTS "workflow_folder" (
  "id" varchar PRIMARY KEY NOT NULL,
  "name" varchar NOT NULL,
  "parentId" varchar,
  "icon" text,
  "workspaceId" varchar NOT NULL,
  "createdDate" datetime NOT NULL DEFAULT (datetime('now')),
  "updatedDate" datetime NOT NULL DEFAULT (datetime('now'))
);
CREATE INDEX IF NOT EXISTS "IDX_workflow_folder_workspaceId" ON "workflow_folder" ("workspaceId");
