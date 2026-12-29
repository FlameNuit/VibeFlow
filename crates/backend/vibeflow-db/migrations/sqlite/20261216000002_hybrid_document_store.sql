-- Hybrid document stores: knowledge graph, versions of the sources, background jobs.
-- The existing stores keep their own splitter and their vector search (version 1).
ALTER TABLE "document_store" ADD COLUMN "pipelineVersion" integer NOT NULL DEFAULT 1;
ALTER TABLE "document_store" ADD COLUMN "kgEngine" varchar NOT NULL DEFAULT 'none';
ALTER TABLE "document_store" ADD COLUMN "kgConfig" text;
ALTER TABLE "document_store" ADD COLUMN "retrievalConfig" text;
ALTER TABLE "document_store" ADD COLUMN "kgStatus" varchar;

ALTER TABLE "document_store_file_chunk" ADD COLUMN "segmentId" varchar;
ALTER TABLE "document_store_file_chunk" ADD COLUMN "documentVersion" integer;
ALTER TABLE "document_store_file_chunk" ADD COLUMN "vectorId" varchar;
-- Content and model of the last reading by the graph extraction.
ALTER TABLE "document_store_file_chunk" ADD COLUMN "graphHash" varchar;

CREATE TABLE IF NOT EXISTS "document_store_source" (
  "id" varchar PRIMARY KEY NOT NULL,
  "storeId" varchar NOT NULL,
  "loaderId" varchar NOT NULL,
  "sourceId" varchar NOT NULL,
  "uri" text NOT NULL,
  "currentVersion" integer NOT NULL,
  "contentHash" varchar NOT NULL,
  "processingMode" varchar NOT NULL,
  "processingModel" text,
  "pagesMax" integer NOT NULL,
  "status" varchar NOT NULL,
  "createdDate" datetime NOT NULL DEFAULT (datetime('now')),
  "updatedDate" datetime NOT NULL DEFAULT (datetime('now'))
);
CREATE UNIQUE INDEX IF NOT EXISTS "IDX_document_store_source" ON "document_store_source" ("storeId", "sourceId");

CREATE TABLE IF NOT EXISTS "document_store_segment" (
  "id" varchar PRIMARY KEY NOT NULL,
  "storeId" varchar NOT NULL,
  "sourceId" varchar NOT NULL,
  "version" integer NOT NULL,
  "segmentIndex" integer NOT NULL,
  "pageStart" integer NOT NULL,
  "pageEnd" integer NOT NULL,
  "sectionPath" text,
  "mdPath" text NOT NULL,
  "metadata" text,
  "status" varchar NOT NULL,
  "promptVersion" varchar,
  "error" text
);
CREATE INDEX IF NOT EXISTS "IDX_document_store_segment" ON "document_store_segment" ("storeId", "sourceId", "version", "segmentIndex");

CREATE TABLE IF NOT EXISTS "rag_job" (
  "id" varchar PRIMARY KEY NOT NULL,
  "storeId" varchar NOT NULL,
  "sourceId" varchar,
  "kind" varchar NOT NULL,
  "status" varchar NOT NULL,
  "progress" text,
  "warnings" text,
  "error" text,
  "result" text,
  "createdBy" varchar,
  "createdDate" datetime NOT NULL DEFAULT (datetime('now')),
  "startedAt" datetime,
  "endedAt" datetime
);
CREATE INDEX IF NOT EXISTS "IDX_rag_job_storeId" ON "rag_job" ("storeId", "createdDate");
