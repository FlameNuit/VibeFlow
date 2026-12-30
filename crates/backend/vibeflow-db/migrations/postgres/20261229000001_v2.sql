-- VibeFlow 2.0: tools compiled from Rust, folders of workflows, task list of a ChatBot session.
ALTER TABLE "tool" ADD COLUMN "wasm" text;
ALTER TABLE "chat_flow" ADD COLUMN "folderId" text;
ALTER TABLE "chatbot_session" ADD COLUMN "tasks" text;

CREATE TABLE "workflow_folder" (
  "id" text NOT NULL,
  "name" text NOT NULL,
  "parentId" text,
  "icon" text,
  "workspaceId" text NOT NULL,
  "createdDate" timestamp(3) NOT NULL DEFAULT (now() AT TIME ZONE 'utc'),
  "updatedDate" timestamp(3) NOT NULL DEFAULT (now() AT TIME ZONE 'utc'),
  "rowid" bigint GENERATED ALWAYS AS IDENTITY,
  PRIMARY KEY ("id")
);
CREATE INDEX "IDX_workflow_folder_workspaceId" ON "workflow_folder" ("workspaceId");
