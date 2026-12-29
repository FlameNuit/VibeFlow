-- Local vector index of the document stores.
CREATE TABLE IF NOT EXISTS "document_store_vector" (
  "id" varchar PRIMARY KEY NOT NULL,
  "storeId" varchar NOT NULL,
  "docId" varchar NOT NULL,
  "chunkId" varchar NOT NULL,
  "hash" varchar NOT NULL,
  "model" varchar NOT NULL,
  "embedding" text NOT NULL,
  "pageContent" text NOT NULL,
  "metadata" text
);
CREATE INDEX IF NOT EXISTS "IDX_document_store_vector_storeId" ON "document_store_vector" ("storeId");
CREATE INDEX IF NOT EXISTS "IDX_document_store_file_chunk_storeId" ON "document_store_file_chunk" ("storeId", "docId", "chunkNo");
