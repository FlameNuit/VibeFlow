//! Ingestion of the hybrid stores: division, summary or extraction by a model, cleaning, Markdown
//! files, fixed splitter (`RAG_HYBRIDE_GRAPHE_CONNAISSANCES.md` §2 to §7).

use super::jobs::{self, Job};
use super::{Row, files_dir, find_loader, loader_input, loaders, object, remove_files, text};
use crate::error::ApiError;
use crate::services::chat_model;
use crate::state::{AppState, obj};
use futures::StreamExt;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::Duration;
use vibeflow_db::{Cond, Query, json_col, schema, str_col};
use vibeflow_llm::{ChatMessage, ChatModel, ChatRequest, ImagePart, LlmError};
use vibeflow_node_api::Document;
use vibeflow_node_api::events::rewrite_provider_error;
use vibeflow_node_api::runtime::CancellationToken;
use vibeflow_rag::Segment;

pub const STEPS: usize = 3;
/// Changes with the instructions below.
const PROMPT_VERSION: &str = "segment-1";
const TRIES: u32 = 3;
pub const CHUNK_SIZE: usize = 4000;
pub const CHUNK_OVERLAP: usize = 800;

const SUMMARY: &str = "You summarise one part of a document. Write the summary in Markdown, in the language of the document.\n\n\
- Keep every essential piece of information: facts, names, dates, numbers with their units, conclusions and conditions.\n\
- Follow the structure of the text: keep its headings and the order of its ideas.\n\
- Keep the important terms exactly as they are written.\n\
- Add nothing that the text does not say, and do not comment on your work.\n\n\
Answer with the summary only.";

const EXTRACT: &str = "You extract the content of one part of a document. Write it in Markdown, in the language of the document.\n\n\
- Reproduce the whole content faithfully: paragraphs, headings, lists, tables (as Markdown tables), formulas, notes and captions. Omit nothing.\n\
- Repair the layout only: lines cut in two, columns, broken tables.\n\
- After an element whose meaning is implicit (figure, diagram, abbreviation, reference to another part), add one block that starts with `> Explanation:` and explains it from the text. Do not guess what the text does not tell.\n\
- Do not comment on your work.\n\n\
Answer with the extracted content only.";

/// How a loader is processed.
pub struct Settings {
    /// `summary`, `extract`, or `none`: the text is kept as it is.
    pub mode: String,
    /// `{name, config}` of the chat model.
    pub model: Value,
    pub pages_max: usize,
    /// The model reads the pictures of the scanned pages.
    pub vision: bool,
    /// « Use page images »: every page of a PDF is given drawn to the model, with its text.
    pub page_images: bool,
}

pub fn settings(loader: &Value) -> Result<Settings, ApiError> {
    let mode = match text(loader, "processingMode") {
        "" => "none",
        m @ ("none" | "summary" | "extract") => m,
        m => {
            return Err(ApiError::bad_request(format!(
                "Unknown processing mode {m}"
            )));
        }
    };
    let pages = &loader["pagesNumberMax"];
    let pages_max = match pages {
        Value::Null => 3,
        p => p
            .as_u64()
            .or_else(|| p.as_str()?.trim().parse().ok())
            .filter(|n| (1..=50).contains(n))
            .ok_or_else(|| {
                ApiError::bad_request("Pages Number Max must be a number from 1 to 50")
            })?,
    };
    let model = json!({"name": text(&loader["processingModel"], "name"), "config": object(&loader["processingModel"]["config"])});
    if mode != "none" && text(&model, "name").is_empty() {
        return Err(ApiError::bad_request(
            "Choose the model of the summary or of the extraction",
        ));
    }
    let vision = model["config"]
        .as_object()
        .is_some_and(|c| vibeflow_llm::takes_images(text(&model, "name"), c));
    let page_images = mode != "none" && loader["usePageImages"] == true;
    if page_images && !vision {
        return Err(ApiError::bad_request(
            "Use page images needs a model that reads images, with \"Allow Image Uploads\" enabled",
        ));
    }
    Ok(Settings {
        mode: mode.into(),
        model,
        pages_max: pages_max as usize,
        vision,
        page_images,
    })
}

/// Configuration given to the loader: with « Use page images », the PDF pages are drawn.
fn reader_config(loader: &Value, set: &Settings) -> Map<String, Value> {
    let mut c = object(&loader["loaderConfig"]);
    if set.page_images {
        c.insert(vibeflow_rag::ALL_PAGES.into(), json!(true));
    }
    c
}

pub fn digest(parts: &[&str]) -> String {
    hex::encode(Sha256::digest(json!(parts).to_string()))
}

/// Folder of the Markdown files of a store. The identifiers are made by this server.
pub fn work_dir(s: &AppState, store: &str) -> PathBuf {
    s.cfg.rag_work_path.join(store)
}

async fn segment_model(
    s: &AppState,
    ws: &str,
    set: &Settings,
) -> Result<Option<Box<dyn ChatModel>>, ApiError> {
    if set.mode == "none" {
        return Ok(None);
    }
    chat_model(s, ws, &set.model).await.map(Some).map_err(|e| {
        ApiError::bad_request(format!(
            "Summary model unavailable: {}: {e}",
            text(&set.model, "name")
        ))
    })
}

/// Question to a model, asked again after a temporary error.
pub async fn ask(
    model: &dyn ChatModel,
    messages: Vec<ChatMessage>,
    response_schema: Option<Value>,
    cancel: &CancellationToken,
) -> Result<String, ApiError> {
    let mut wait = Duration::from_secs(1);
    for n in 1.. {
        let req = ChatRequest {
            messages: messages.clone(),
            response_schema: response_schema.clone(),
            ..Default::default()
        };
        let e = match model.chat(req, &mut |_| {}, cancel).await {
            Ok(r) => return Ok(vibeflow_llm::split_think(&r.content).1),
            Err(_) if cancel.is_cancelled() => return Err(jobs::cancelled()),
            Err(LlmError::Aborted) => return Err(jobs::cancelled()),
            Err(e) => e,
        };
        let temporary = matches!(&e, LlmError::Network(_))
            || matches!(&e, LlmError::Provider { status, .. } if *status == 429 || *status >= 500);
        if n >= TRIES || !temporary {
            return Err(ApiError::bad_request(rewrite_provider_error(
                &e.to_string(),
            )));
        }
        tokio::select! {
            () = cancel.cancelled() => return Err(jobs::cancelled()),
            () = tokio::time::sleep(wait) => wait *= 2,
        }
    }
    Err(ApiError::internal("no answer"))
}

/// Markdown of a segment.
async fn transform(
    model: Option<&dyn ChatModel>,
    set: &Settings,
    seg: &Segment,
    cancel: &CancellationToken,
) -> Result<String, ApiError> {
    if !seg.images.is_empty() && (model.is_none() || !set.vision) {
        return Err(ApiError::bad_request(
            "No vision model configured for scanned PDF",
        ));
    }
    let raw = match model {
        None => seg.text.clone(),
        Some(m) => {
            let place = if seg.section_path.is_empty() {
                String::new()
            } else {
                format!("Section: {}\n\n", seg.section_path)
            };
            let system = if set.mode == "summary" {
                SUMMARY
            } else {
                EXTRACT
            };
            let pictures = match (seg.images.is_empty(), seg.text.is_empty()) {
                (true, _) => "",
                (false, _) if set.page_images => {
                    "\n\nThe pictures are the pages of this part, in order: read in them what the text does not hold (figures, diagrams, layout)."
                }
                (false, true) => "The pages of this part are the pictures, in order.",
                (false, false) => "\n\nThe pages without text are the pictures, in order.",
            };
            let mut user = ChatMessage::user(format!("{place}{}{pictures}", seg.text));
            user.images = seg
                .images
                .iter()
                .map(|d| ImagePart {
                    mime: "image/jpeg".into(),
                    data: Some(d.clone()),
                    ..Default::default()
                })
                .collect();
            let messages = vec![ChatMessage::system(system), user];
            let answer = ask(m, messages, None, cancel).await?;
            unfence(&answer).to_string()
        }
    };
    let md = vibeflow_rag::clean(&raw);
    if md.is_empty() {
        return Err(ApiError::bad_request("the model returned no text"));
    }
    Ok(md)
}

/// Some models put their whole answer in a code block.
fn unfence(t: &str) -> &str {
    let t = t.trim();
    ["```markdown\n", "```md\n"]
        .iter()
        .find_map(|f| t.strip_prefix(f)?.strip_suffix("```"))
        .filter(|inside| !inside.contains("\n```"))
        .unwrap_or(t)
}

fn pages(a: i64, b: i64) -> String {
    if a == b {
        a.to_string()
    } else {
        format!("{a}-{b}")
    }
}

fn split(md: String, metadata: Map<String, Value>) -> Result<Vec<Document>, ApiError> {
    let conf = obj([
        ("chunkSize", json!(CHUNK_SIZE)),
        ("chunkOverlap", json!(CHUNK_OVERLAP)),
    ]);
    let doc = Document {
        page_content: md,
        metadata,
    };
    Ok(vibeflow_rag::split(
        vec![doc],
        "markdownTextSplitter",
        &conf,
    )?)
}

/// First segments of a loader, as they will be indexed: `(sources, segments, chunks)`.
pub async fn preview(
    s: &AppState,
    ws: &str,
    store: &str,
    loader: &Value,
    max: usize,
) -> Result<Value, ApiError> {
    let set = settings(loader)?;
    let model = segment_model(s, ws, &set).await?;
    let (kind, mut config) = (text(loader, "loaderId"), reader_config(loader, &set));
    let (files, secret) = loader_input(s, ws, store, text(loader, "id"), kind, &mut config).await?;
    let list =
        vibeflow_rag::sources(kind, "preview", &config, &secret, files, set.pages_max).await?;
    let all: Vec<&Segment> = list.iter().flat_map(|x| &x.segments).collect();
    // The calls to a model are slow and may be paid: two segments are enough to judge.
    let shown = if model.is_some() { 2 } else { usize::MAX };
    let cancel = CancellationToken::new();
    let _guard = cancel.clone().drop_guard();
    let (mut chunks, mut read) = (vec![], 0);
    for seg in all.iter().take(shown) {
        if chunks.len() >= max {
            break;
        }
        let md = transform(model.as_deref(), &set, seg, &cancel).await?;
        let mut m = seg.metadata.clone();
        let (a, b) = (seg.page_start as i64, seg.page_end as i64);
        m.insert("pages".into(), json!(pages(a, b)));
        chunks.extend(split(md, m)?);
        read += 1;
    }
    let complete = read == all.len();
    let total = if complete {
        json!(chunks.len())
    } else {
        Value::Null
    };
    chunks.truncate(max);
    Ok(
        json!({"chunks": chunks, "totalDocuments": list.len(), "totalSegments": all.len(), "previewedSegments": read, "totalChunks": total, "previewChunkCount": max}),
    )
}

fn of_source(store: &str, source: &str) -> Query {
    Query::new().eq("storeId", store).eq("sourceId", source)
}

async fn drop_source(s: &AppState, store: &str, row: &Row) -> Result<(), ApiError> {
    let source = str_col(row, "sourceId");
    s.db.delete_where(&schema::DOCUMENT_STORE_SEGMENT, &of_source(store, source))
        .await?;
    s.db.delete(&schema::DOCUMENT_STORE_SOURCE, str_col(row, "id"))
        .await?;
    remove_files(&work_dir(s, store).join(source));
    Ok(())
}

pub async fn loader_sources(s: &AppState, store: &str, loader: &str) -> Result<Vec<Row>, ApiError> {
    let q = Query::new()
        .eq("storeId", store)
        .eq("loaderId", loader)
        .order("uri", false);
    Ok(s.db.find(&schema::DOCUMENT_STORE_SOURCE, &q).await?)
}

/// Forgets the sources of a deleted loader and their files.
pub async fn forget_loader(s: &AppState, store: &str, loader: &str) -> Result<(), ApiError> {
    for row in loader_sources(s, store, loader).await? {
        drop_source(s, store, &row).await?;
    }
    Ok(())
}

/// Segment to send to the model.
struct Todo {
    row: String,
    uri: String,
    path: PathBuf,
    seg: Segment,
}

/// Replaces the chunks of a loader. With `reindex` the saved Markdown files are used: neither the
/// source nor the model are read again. Returns the numbers of chunks and of characters.
pub async fn process(
    s: &AppState,
    ws: &str,
    store: &Row,
    id: &str,
    reindex: bool,
    job: &Job,
) -> Result<(usize, usize), ApiError> {
    let sid = str_col(store, "id");
    let loader = find_loader(store, id)
        .ok_or_else(|| ApiError::not_found(format!("Document loader {id} not found")))?;
    let set = settings(&loader)?;
    let mut failure = None;
    if !reindex {
        let model = segment_model(s, ws, &set).await?;
        let todo = divide(s, ws, sid, &loader, &set, job).await?;
        failure = run_segments(s, &set, model.as_deref(), todo, job).await?;
    }
    write_chunks(s, (sid, id), &set, failure, job).await
}

/// Reads the source, updates the versions and lists the segments without Markdown.
async fn divide(
    s: &AppState,
    ws: &str,
    sid: &str,
    loader: &Value,
    set: &Settings,
    job: &Job,
) -> Result<Vec<Todo>, ApiError> {
    let (id, kind) = (text(loader, "id"), text(loader, "loaderId"));
    let mut config = reader_config(loader, set);
    job.step("Reading the source", 1).await?;
    let (files, secret) = loader_input(s, ws, sid, id, kind, &mut config).await?;
    let list = job
        .until_cancelled(vibeflow_rag::sources(
            kind,
            id,
            &config,
            &secret,
            files,
            set.pages_max,
        ))
        .await??;
    let old = loader_sources(s, sid, id).await?;
    for row in &old {
        if list.iter().all(|x| x.id != str_col(row, "sourceId")) {
            drop_source(s, sid, row).await?;
        }
    }
    let mut todo = vec![];
    for src in list {
        let hash = digest(&[
            &src.content_hash,
            &set.mode,
            &set.model.to_string(),
            &set.pages_max.to_string(),
            PROMPT_VERSION,
            // The additional metadata are part of the chunks.
            &json!(src.segments.first().map(|x| &x.metadata)).to_string(),
        ]);
        let known = old.iter().find(|r| str_col(r, "sourceId") == src.id);
        let current = known.and_then(|r| r["currentVersion"].as_i64());
        let version = match (known, current) {
            (Some(r), Some(v)) if str_col(r, "contentHash") == hash => v,
            (_, v) => v.unwrap_or(0) + 1,
        };
        let row = obj([
            ("storeId", json!(sid)),
            ("loaderId", json!(id)),
            ("sourceId", json!(src.id)),
            ("uri", json!(src.uri)),
            ("currentVersion", json!(version)),
            ("contentHash", json!(hash)),
            ("processingMode", json!(set.mode)),
            ("processingModel", json!(set.model.to_string())),
            ("pagesMax", json!(set.pages_max)),
            ("status", json!("PROCESSING")),
        ]);
        match known {
            Some(r) => {
                s.db.update(&schema::DOCUMENT_STORE_SOURCE, str_col(r, "id"), row)
                    .await?;
            }
            None => {
                s.db.insert(&schema::DOCUMENT_STORE_SOURCE, row).await?;
            }
        }
        let q = of_source(sid, &src.id).eq("version", version);
        let rows = s.db.find(&schema::DOCUMENT_STORE_SEGMENT, &q).await?;
        for seg in src.segments {
            let md = vibeflow_rag::segment_path(&src.id, version as u32, &seg);
            let path = work_dir(s, sid).join(&md);
            let known = rows
                .iter()
                .find(|r| r["segmentIndex"].as_u64() == Some(seg.index as u64));
            if known.is_some_and(|r| str_col(r, "status") == "DONE") && path.is_file() {
                continue;
            }
            let row = match known {
                Some(r) => str_col(r, "id").to_string(),
                None => {
                    let index = seg.index.to_string();
                    let key = digest(&[sid, &src.id, &version.to_string(), &index]);
                    let row = obj([
                        ("id", json!(key[..32])),
                        ("storeId", json!(sid)),
                        ("sourceId", json!(src.id)),
                        ("version", json!(version)),
                        ("segmentIndex", json!(seg.index)),
                        ("pageStart", json!(seg.page_start)),
                        ("pageEnd", json!(seg.page_end)),
                        ("sectionPath", json!(seg.section_path)),
                        ("mdPath", json!(md)),
                        ("metadata", json!(json!(seg.metadata).to_string())),
                        ("status", json!("PENDING")),
                    ]);
                    s.db.insert(&schema::DOCUMENT_STORE_SEGMENT, row).await?;
                    key[..32].to_string()
                }
            };
            todo.push(Todo {
                row,
                uri: src.uri.clone(),
                path,
                seg,
            });
        }
    }
    job.advance(1);
    Ok(todo)
}

/// Processes the segments. When none of them succeeds, returns the first reason: it is only an
/// error when no other segment of the loader is ready.
async fn run_segments(
    s: &AppState,
    set: &Settings,
    model: Option<&dyn ChatModel>,
    todo: Vec<Todo>,
    job: &Job,
) -> Result<Option<ApiError>, ApiError> {
    let step = match set.mode.as_str() {
        "summary" => "Summarising the segments",
        "extract" => "Extracting the segments",
        _ => "Cleaning the segments",
    };
    let n = todo.len();
    job.step(step, n).await?;
    let mut work = futures::stream::iter(todo)
        .map(async |t| {
            job.check().await?;
            let r = transform(model, set, &t.seg, &job.cancel).await;
            let r = match r {
                Err(e) if jobs::is_cancelled(&e) => return Err(e),
                r => r,
            };
            let row = match &r {
                Ok(md) => {
                    if let Some(dir) = t.path.parent() {
                        tokio::fs::create_dir_all(dir).await?;
                    }
                    tokio::fs::write(&t.path, md).await?;
                    obj([("status", json!("DONE")), ("error", Value::Null)])
                }
                Err(e) => obj([("status", json!("FAILED")), ("error", json!(e.message))]),
            };
            let mut row = row;
            row.insert("promptVersion".into(), json!(PROMPT_VERSION));
            s.db.update(&schema::DOCUMENT_STORE_SEGMENT, &t.row, row)
                .await?;
            job.advance(1);
            Ok::<_, ApiError>(r.err().map(|e| {
                let p = pages(t.seg.page_start as i64, t.seg.page_end as i64);
                (
                    format!(
                        "Segment {} of {} (pages {p}) failed: {}",
                        t.seg.index, t.uri, e.message
                    ),
                    e,
                )
            }))
        })
        .buffer_unordered(s.cfg.rag_segment_concurrency);
    let mut failed = vec![];
    while let Some(r) = work.next().await {
        failed.extend(r?);
    }
    let all = n > 0 && failed.len() == n;
    let mut reason = None;
    for (message, e) in failed {
        job.warn(message);
        reason.get_or_insert(e);
    }
    Ok(reason.filter(|_| all))
}

/// Cuts the saved Markdown files; the chunks that did not change are kept. `failure`: why the
/// segments of this turn are not ready.
async fn write_chunks(
    s: &AppState,
    (sid, id): (&str, &str),
    set: &Settings,
    failure: Option<ApiError>,
    job: &Job,
) -> Result<(usize, usize), ApiError> {
    let sources = loader_sources(s, sid, id).await?;
    job.step("Splitting the text", sources.len()).await?;
    let mut new: Vec<Row> = vec![];
    let mut chars = 0;
    for src in &sources {
        let source = str_col(src, "sourceId");
        let version = src["currentVersion"].as_i64().unwrap_or(1);
        let q = of_source(sid, source)
            .eq("version", version)
            .order("segmentIndex", false);
        let segments = s.db.find(&schema::DOCUMENT_STORE_SEGMENT, &q).await?;
        let (mut index, mut done) = (0, 0);
        for seg in segments.iter().filter(|r| str_col(r, "status") == "DONE") {
            let path = work_dir(s, sid).join(str_col(seg, "mdPath"));
            let md = tokio::fs::read_to_string(&path).await.map_err(|_| {
                ApiError::bad_request(format!(
                    "The file {} is missing: synchronise the source",
                    str_col(seg, "mdPath")
                ))
            })?;
            done += 1;
            let mut m = json_col(seg, "metadata")
                .map(|m| object(&m))
                .unwrap_or_default();
            let page = |k: &str| seg[k].as_i64().unwrap_or(1);
            m.extend(obj([
                ("document_store_id", json!(sid)),
                ("loader_id", json!(id)),
                ("source_id", json!(source)),
                ("document_version", json!(version)),
                ("segment_id", seg["id"].clone()),
                ("pages", json!(pages(page("pageStart"), page("pageEnd")))),
                ("section_path", seg["sectionPath"].clone()),
                ("processing_mode", json!(set.mode)),
            ]));
            let parts = tokio::task::spawn_blocking(move || split(md, m))
                .await
                .map_err(ApiError::internal)??;
            for mut c in parts {
                c.metadata.insert("chunk_index".into(), json!(index));
                let key = digest(&[str_col(seg, "id"), &index.to_string()]);
                index += 1;
                chars += c.page_content.chars().count();
                new.push(obj([
                    ("id", json!(key[..32])),
                    ("docId", json!(id)),
                    ("storeId", json!(sid)),
                    ("chunkNo", json!(new.len() + 1)),
                    ("pageContent", json!(c.page_content)),
                    ("metadata", json!(json!(c.metadata).to_string())),
                    ("segmentId", seg["id"].clone()),
                    ("documentVersion", json!(version)),
                ]));
            }
        }
        let status = if done == segments.len() {
            "READY"
        } else {
            "PARTIAL"
        };
        let up = obj([("status", json!(status))]);
        s.db.update(&schema::DOCUMENT_STORE_SOURCE, str_col(src, "id"), up)
            .await?;
        job.advance(1);
    }
    if new.is_empty() {
        return Err(failure.unwrap_or_else(|| {
            ApiError::bad_request("No text is ready: process the source again")
        }));
    }
    let q = Query::new().eq("storeId", sid).eq("docId", id);
    let old = s.db.find(&schema::DOCUMENT_STORE_FILE_CHUNK, &q).await?;
    let old: HashMap<&str, &Row> = old.iter().map(|r| (str_col(r, "id"), r)).collect();
    let wanted: HashSet<&str> = new.iter().map(|r| str_col(r, "id")).collect();
    let gone: Vec<Value> = old
        .keys()
        .filter(|k| !wanted.contains(**k))
        .map(|k| json!(k))
        .collect();
    for ids in gone.chunks(500) {
        let q = Query::new().cond(Cond::In("id", ids.to_vec()));
        s.db.delete_where(&schema::DOCUMENT_STORE_FILE_CHUNK, &q)
            .await?;
    }
    let n = new.len();
    for row in &new {
        let key = str_col(row, "id");
        match old.get(key) {
            None => {
                s.db.insert(&schema::DOCUMENT_STORE_FILE_CHUNK, row.clone())
                    .await?;
            }
            Some(o) if row.iter().any(|(k, v)| o.get(k) != Some(v)) => {
                s.db.update(&schema::DOCUMENT_STORE_FILE_CHUNK, key, row.clone())
                    .await?;
            }
            Some(_) => {}
        }
    }
    // The previous versions are not used any more.
    for src in &sources {
        let source = str_col(src, "sourceId");
        let version = src["currentVersion"].as_i64().unwrap_or(1);
        let q = of_source(sid, source).cond(Cond::Ne("version", json!(version)));
        if s.db
            .delete_where(&schema::DOCUMENT_STORE_SEGMENT, &q)
            .await?
            > 0
        {
            let dir = work_dir(s, sid).join(source);
            let keep = format!("v{version}");
            for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
                if e.file_name().to_string_lossy() != keep {
                    remove_files(&e.path());
                }
            }
        }
    }
    Ok((n, chars))
}

/// Deletes everything that the pipeline keeps for a store.
pub async fn forget_store(s: &AppState, store: &Row) -> Result<(), ApiError> {
    let sid = str_col(store, "id");
    let q = Query::new().eq("storeId", sid);
    for t in [
        &schema::DOCUMENT_STORE_SEGMENT,
        &schema::DOCUMENT_STORE_SOURCE,
        &schema::RAG_JOB,
    ] {
        s.db.delete_where(t, &q).await?;
    }
    remove_files(&work_dir(s, sid));
    for l in loaders(store) {
        remove_files(&files_dir(s, sid).join(text(&l, "id")));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn code_blocks_around_the_answer_are_removed() {
        assert_eq!(unfence("```markdown\n# A\n```"), "# A\n");
        assert_eq!(unfence("# A\n```\nx\n```"), "# A\n```\nx\n```");
    }

    #[test]
    fn settings_are_checked() {
        let s = settings(&json!({})).unwrap();
        assert_eq!((s.mode.as_str(), s.pages_max), ("none", 3));
        assert!(settings(&json!({"processingMode": "summary"})).is_err());
        assert!(settings(&json!({"pagesNumberMax": 51})).is_err());
        assert_eq!(
            settings(&json!({"pagesNumberMax": "7"})).unwrap().pages_max,
            7
        );
    }
}
