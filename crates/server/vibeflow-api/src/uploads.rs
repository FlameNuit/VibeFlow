//! Files attached to a conversation whose text is given to the models (`file:full`).
//!
//! The text of a document (PDF, DOCX, XLSX, PPTX) is read once and kept next to the file: the following
//! questions of the conversation find it again (`history`).

use crate::error::{ApiError, ApiResult};
use crate::predict::check_flow_access;
use crate::state::{AppState, Inner};
use crate::storage;
use axum::Json;
use axum::extract::{Multipart, Path, State};
use axum::http::HeaderMap;
use serde_json::{Map, Value, json};
use std::time::Duration;
use tokio::sync::Semaphore;
use vibeflow_db::{json_col, schema};
use vibeflow_rag::SourceFile;

/// Largest file accepted, in MB (`fileUploadSizeAndTypes`).
pub const MAX_FILE_MB: usize = 10;
const MAX_FILES: usize = 10;
/// A document can ask for a lot of work: few at a time, and not for ever.
static READERS: Semaphore = Semaphore::const_new(2);
const MAX_READING: Duration = Duration::from_secs(120);

/// Types of `fullFileUpload.allowedUploadFileTypes`, with their other names, and their extensions.
const TYPES: &[(&[&str], &[&str])] = &[
    (&["application/pdf"], &["pdf"]),
    (
        &["application/vnd.openxmlformats-officedocument.wordprocessingml.document"],
        &["docx"],
    ),
    (
        &["application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"],
        &["xlsx", "xlsm"],
    ),
    (
        &["application/vnd.openxmlformats-officedocument.presentationml.presentation"],
        &["pptx"],
    ),
    (
        &["text/plain"],
        &[
            "txt", "log", "ini", "toml", "sql", "css", "js", "ts", "py", "rs", "go", "java", "c",
            "h", "cpp", "cs", "php", "rb", "sh", "ps1",
        ],
    ),
    (&["text/markdown"], &["md", "markdown"]),
    (&["text/csv"], &["csv"]),
    (
        &["application/json", "application/jsonl"],
        &["json", "jsonl"],
    ),
    (&["application/xml", "text/xml"], &["xml"]),
    (
        &["application/yaml", "application/x-yaml", "text/yaml"],
        &["yaml", "yml"],
    ),
    (&["text/html"], &["html", "htm"]),
];

fn extension(name: &str) -> String {
    name.rsplit_once('.')
        .map(|(_, e)| e.to_lowercase())
        .unwrap_or_default()
}

/// Loader of the documents whose text has to be extracted.
fn loader(name: &str) -> Option<&'static str> {
    Some(match extension(name).as_str() {
        "pdf" => "pdfFile",
        "docx" => "docxFile",
        "xlsx" | "xlsm" => "microsoftExcel",
        "pptx" => "microsoftPowerpoint",
        _ => return None,
    })
}

pub fn is_document(name: &str) -> bool {
    loader(name).is_some()
}

/// Settings of the flow: `None` when it takes no file.
fn settings(flow: &Map<String, Value>) -> Option<Value> {
    json_col(flow, "chatbotConfig")
        .map(|c| c["fullFileUpload"].clone())
        .filter(|c| c["status"] == true)
}

/// Types chosen in the settings; `None` when there is no choice, which means all of them.
fn chosen(settings: &Value) -> Option<Vec<&str>> {
    let l: Vec<&str> = settings["allowedUploadFileTypes"]
        .as_str()?
        .split(',')
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .collect();
    (!l.is_empty()).then_some(l)
}

/// Extensions that the flow accepts (`.pdf`); empty when it takes no file.
pub fn extensions(flow: &Map<String, Value>) -> Vec<String> {
    let Some(c) = settings(flow) else {
        return vec![];
    };
    let chosen = chosen(&c);
    TYPES
        .iter()
        .filter(|(names, _)| {
            chosen
                .as_ref()
                .is_none_or(|l| names.iter().any(|n| l.contains(n)))
        })
        .flat_map(|(_, ext)| ext.iter().map(|e| format!(".{e}")))
        .collect()
}

/// Refuses a file whose type is not among those chosen for the flow.
pub fn check_type(flow: &Map<String, Value>, name: &str) -> Result<(), ApiError> {
    let restricted = settings(flow).is_some_and(|c| chosen(&c).is_some());
    if restricted && !extensions(flow).contains(&format!(".{}", extension(name))) {
        return Err(ApiError::bad_request(format!(
            "File type not supported by this workflow: {name}"
        )));
    }
    Ok(())
}

/// Scanned pages of one file that a chat gives to a model.
const MAX_SCANNED: usize = 20;

/// What a model receives of a file: its text, and the pictures of its scanned pages.
pub struct Read {
    pub text: String,
    /// `(page number, JPEG)`.
    pub pages: Vec<(usize, Vec<u8>)>,
}

/// Text of a file, which cannot be a scanned document.
pub async fn text_of(name: &str, bytes: Vec<u8>) -> Result<String, ApiError> {
    let r = read(name, bytes).await?;
    if !r.pages.is_empty() {
        return Err(ApiError::bad_request(format!(
            "{name} is a scanned document: send the file with the question, so that a model that reads images receives its pages"
        )));
    }
    Ok(r.text)
}

/// Text of a file: as it is, or extracted from a document, with the pictures of its scanned pages.
pub async fn read(name: &str, bytes: Vec<u8>) -> Result<Read, ApiError> {
    if bytes.len() > MAX_FILE_MB * 1024 * 1024 {
        return Err(ApiError::new(
            413,
            format!("{name} exceeds the maximum size of {MAX_FILE_MB} MB"),
        ));
    }
    let Some(loader) = loader(name) else {
        let text = String::from_utf8(bytes)
            .ok()
            .filter(|t| !t.contains('\0'))
            .ok_or_else(|| {
                ApiError::bad_request(format!(
                    "{name}: only text files, PDF, DOCX, XLSX and PPTX documents, and PNG, JPEG, GIF or WebP images are supported"
                ))
            })?;
        return Ok(Read {
            text,
            pages: vec![],
        });
    };
    if loader == "pdfFile" {
        let start = &bytes[..bytes.len().min(1024)];
        if !start.windows(5).any(|w| w == b"%PDF-") {
            return Err(ApiError::bad_request(format!(
                "{name}: the content is not a PDF document"
            )));
        }
    }
    let permit = READERS.acquire().await.map_err(ApiError::internal)?;
    let file = SourceFile {
        name: name.into(),
        data: bytes,
    };
    // The place is given back at the end of the work, even if nobody waits for it any more.
    let work = tokio::spawn(async move {
        let _permit = permit;
        let mut config = Map::new();
        config.insert("usage".into(), json!("perFile"));
        config.insert(vibeflow_rag::TABLE.into(), json!(true));
        config.insert(vibeflow_rag::IMAGES.into(), json!(MAX_SCANNED));
        vibeflow_rag::load(loader, &config, &Map::new(), vec![file]).await
    });
    let docs = tokio::time::timeout(MAX_READING, work)
        .await
        .map_err(|_| {
            ApiError::bad_request(format!("{name}: this document takes too long to read"))
        })?
        .map_err(ApiError::internal)?
        .map_err(|e| ApiError::bad_request(e.to_string()))?;
    use base64::Engine;
    let (mut texts, mut pages) = (vec![], vec![]);
    for d in docs {
        if !d.page_content.trim().is_empty() {
            texts.push(d.page_content);
        }
        let page = d.metadata.get("loc").map(|l| &l["pageNumber"]);
        let n = page.and_then(Value::as_u64).unwrap_or(0) as usize;
        let pictures = d
            .metadata
            .get(vibeflow_rag::IMAGES)
            .and_then(Value::as_array);
        for p in pictures.into_iter().flatten().filter_map(Value::as_str) {
            let jpeg = base64::engine::general_purpose::STANDARD
                .decode(p)
                .map_err(ApiError::internal)?;
            pages.push((n, jpeg));
        }
    }
    if !pages.is_empty() {
        let mut numbers: Vec<usize> = pages.iter().map(|p| p.0).collect();
        numbers.dedup();
        let list = numbers.iter().map(usize::to_string).collect::<Vec<_>>();
        texts.push(format!(
            "[Scanned pages {}: they are the pictures given with the message]",
            list.join(", ")
        ));
    }
    Ok(Read {
        text: texts.join("\n\n"),
        pages,
    })
}

/// The form in which the models receive a file.
pub fn tagged(name: &str, text: &str) -> String {
    format!("<doc name='{}'>{text}</doc>\n", name.replace('\'', ""))
}

/// Keeps a file with the conversation, and its text when it had to be extracted.
pub async fn keep(
    s: &Inner,
    flow: &Map<String, Value>,
    chat: &str,
    name: &str,
    bytes: &[u8],
    text: &str,
) -> Result<String, ApiError> {
    let name = storage::store(s, flow, chat, name, bytes).await?;
    if is_document(&name) {
        storage::store_text(s, flow, chat, &name, text).await?;
    }
    Ok(name)
}

/// Text of a file kept with the conversation.
pub async fn kept_text(
    s: &Inner,
    flow: &Map<String, Value>,
    chat: &str,
    name: &str,
) -> Result<String, ApiError> {
    if is_document(name)
        && let Ok(t) = storage::read_text(s, flow, chat, name).await
    {
        return Ok(t);
    }
    text_of(name, storage::read(s, flow, chat, name).await?).await
}

/// `POST /attachments/:chatflowId/:chatId`: reads the files and returns their text, that the client
/// gives back in the `uploads` of the prediction.
pub async fn create(
    State(s): State<AppState>,
    Path((id, chat)): Path<(String, String)>,
    h: HeaderMap,
    mut form: Multipart,
) -> ApiResult {
    let flow =
        s.db.get(&schema::CHAT_FLOW, &id)
            .await?
            .ok_or_else(|| ApiError::not_found(format!("Chatflow {id} not found")))?;
    check_flow_access(&s, &flow, &h).await?;
    if settings(&flow).is_none() {
        return Err(ApiError::bad_request(
            "This flow does not accept files: enable \"File upload\" in its configuration",
        ));
    }
    let bad = |e: axum::extract::multipart::MultipartError| {
        ApiError::bad_request(format!("Invalid upload: {e}"))
    };
    let mut files = vec![];
    while let Some(f) = form.next_field().await.map_err(bad)? {
        let Some(name) = f.file_name().map(str::to_string) else {
            continue;
        };
        if files.len() == MAX_FILES {
            return Err(ApiError::bad_request(format!(
                "At most {MAX_FILES} files can be sent at once"
            )));
        }
        check_type(&flow, &name)?;
        let mime = f.content_type().unwrap_or("text/plain").to_string();
        let bytes = f.bytes().await.map_err(bad)?.to_vec();
        let text = text_of(&name, bytes.clone()).await?;
        files.push((name, mime, bytes, text));
    }
    // Everything is checked before the first file is written.
    let mut out = vec![];
    for (name, mime, bytes, text) in files {
        let name = keep(&s, &flow, &chat, &name, &bytes, &text).await?;
        out.push(json!({"name": name, "mimeType": mime, "size": bytes.len(), "content": text}));
    }
    Ok(Json(json!(out)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flow(upload: Value) -> Map<String, Value> {
        let c = json!({"fullFileUpload": upload}).to_string();
        Map::from_iter([("chatbotConfig".into(), json!(c))])
    }

    #[test]
    fn types_follow_the_settings() {
        assert!(extensions(&flow(json!({"status": false}))).is_empty());
        let all = flow(json!({"status": true, "allowedUploadFileTypes": ""}));
        let l = extensions(&all);
        assert!(
            l.contains(&".pdf".into()) && l.contains(&".docx".into()) && l.contains(&".yml".into())
        );
        // Without a choice, any text is accepted.
        assert!(check_type(&all, "notes.adoc").is_ok());

        let some = flow(
            json!({"status": true, "allowedUploadFileTypes": "application/pdf, text/xml,image/tiff"}),
        );
        assert_eq!(extensions(&some), [".pdf", ".xml"]);
        assert!(check_type(&some, "a.PDF").is_ok());
        assert!(check_type(&some, "a.txt").is_err() && check_type(&some, "pdf").is_err());
    }

    #[tokio::test]
    async fn text_files_and_refused_contents() {
        let t = async |n: &str, b: &[u8]| text_of(n, b.to_vec()).await.map_err(|e| e.status);
        assert_eq!(t("a.txt", b"hi").await, Ok("hi".into()));
        assert_eq!(tagged("l'a.txt", "hi"), "<doc name='la.txt'>hi</doc>\n");
        for (n, b) in [
            ("a.txt", &[0u8, 159][..]),
            ("a.xlsx", b"PK\x03\x04\x00"),
            ("a.pdf", b"hello"),
            ("a.pdf", b"%PDF-1.4 damaged"),
            ("a.docx", b"hello"),
            ("a.pptx", b"hello"),
            ("a.xls", b"\xd0\xcf\x11\xe0\xa1"),
        ] {
            assert_eq!(t(n, b).await, Err(400), "{n}");
        }
        assert_eq!(
            t("a.txt", &vec![b'a'; (MAX_FILE_MB << 20) + 1]).await,
            Err(413)
        );
    }
}
