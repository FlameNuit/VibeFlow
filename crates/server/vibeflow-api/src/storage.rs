//! Files of the conversations (`STOCKAGE_FICHIERS.md`):
//! `<BLOB_STORAGE_PATH>/<organization>/<flow>/<conversation>/<file>`.

use crate::crud::Qs;
use crate::error::{ApiError, ApiResult};
use crate::state::{AppState, Inner};
use axum::Json;
use axum::body::Body;
use axum::extract::{Query as Params, State};
use axum::http::{HeaderValue, header};
use axum::response::Response;
use serde_json::{Map, Value};
use std::path::{Component, Path, PathBuf};
use vibeflow_db::{schema, str_col};

/// A name usable as one path segment on every system, or `None`.
fn segment(name: &str) -> Option<&str> {
    let n = name.trim();
    let stem = n.split('.').next().unwrap_or("").to_uppercase();
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.as_bytes()[3].is_ascii_digit());
    let mut parts = Path::new(n).components();
    let one = matches!(parts.next(), Some(Component::Normal(_))) && parts.next().is_none();
    (one && !reserved
        && n.len() <= 200
        && !n.starts_with('.')
        && !n.ends_with('.')
        && !n.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|', '%'])
        && !n.chars().any(char::is_control))
    .then_some(n)
}

/// Folder of a conversation. A caller of the API may choose any identifier: one that is not a
/// correct folder name is replaced by its hash.
fn chat_folder(chat: &str) -> String {
    segment(chat)
        .map(str::to_string)
        .unwrap_or_else(|| format!("h{}", vibeflow_crypto::sha256_hex(chat.as_bytes())))
}

/// Name given by a browser, without the characters that some systems refuse.
fn clean_name(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or("");
    let t: String = base
        .chars()
        .map(|c| {
            if c.is_control() || ":*?\"<>|%".contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect();
    let t = t.trim_matches(['.', ' ']);
    segment(t).unwrap_or("file").to_string()
}

fn is_uuid(id: &str) -> bool {
    id.len() == 36
        && id.char_indices().all(|(i, c)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                c == '-'
            } else {
                c.is_ascii_hexdigit()
            }
        })
}

async fn flow_dir(s: &Inner, flow: &Map<String, Value>) -> Result<PathBuf, ApiError> {
    let org =
        s.db.get(&schema::WORKSPACE, str_col(flow, "workspaceId"))
            .await?
            .map(|w| str_col(&w, "organizationId").to_string())
            .unwrap_or_default();
    let bad = || ApiError::bad_request("Invalid storage path");
    Ok(s.cfg
        .blob_storage_path
        .join(segment(&org).ok_or_else(bad)?)
        .join(segment(str_col(flow, "id")).ok_or_else(bad)?))
}

/// Largest image accepted, in MB (`imgUploadSizeAndTypes`).
pub const MAX_IMAGE_MB: usize = 5;
pub const IMAGE_TYPES: [&str; 4] = ["image/png", "image/jpeg", "image/gif", "image/webp"];

/// Type of an image according to its first bytes.
pub fn image_type(b: &[u8]) -> Option<&'static str> {
    if b.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if b.starts_with(&[0xff, 0xd8, 0xff]) {
        Some("image/jpeg")
    } else if b.starts_with(b"GIF87a") || b.starts_with(b"GIF89a") {
        Some("image/gif")
    } else if b.len() >= 12 && b.starts_with(b"RIFF") && &b[8..12] == b"WEBP" {
        Some("image/webp")
    } else {
        None
    }
}

/// Type announced by the extension of a name, when it is an image that the models accept.
pub fn image_extension(name: &str) -> Option<&'static str> {
    inline_type(name).filter(|t| name.contains('.') && IMAGE_TYPES.contains(t))
}

/// Checks an image received from a client: size, then extension, declared type and content, which
/// must agree. Returns its type and its name, completed with an extension when it has none.
pub fn check_image(
    name: &str,
    declared: &str,
    bytes: &[u8],
) -> Result<(String, &'static str), ApiError> {
    if bytes.len() > MAX_IMAGE_MB * 1024 * 1024 {
        return Err(ApiError::new(
            413,
            format!("{name} exceeds the maximum size of {MAX_IMAGE_MB} MB"),
        ));
    }
    let kind = image_type(bytes).ok_or_else(|| {
        ApiError::bad_request(format!(
            "{name}: the content is not a PNG, JPEG, GIF or WebP image"
        ))
    })?;
    let declared = declared.split(';').next().unwrap_or("").trim();
    let declared = if declared.eq_ignore_ascii_case("image/jpg") {
        "image/jpeg"
    } else {
        declared
    };
    let mismatch = !declared.is_empty() && !declared.eq_ignore_ascii_case(kind);
    if mismatch || (name.contains('.') && image_extension(name) != Some(kind)) {
        return Err(ApiError::bad_request(format!(
            "{name}: the type of the file does not match its content ({kind})"
        )));
    }
    let name = if name.contains('.') {
        name.to_string()
    } else {
        format!("{name}.{}", kind.trim_start_matches("image/"))
    };
    Ok((name, kind))
}

/// Content of a file of a conversation.
pub async fn read(
    s: &Inner,
    flow: &Map<String, Value>,
    chat: &str,
    file: &str,
) -> Result<Vec<u8>, ApiError> {
    let f = segment(file).ok_or_else(|| ApiError::bad_request("Invalid file path"))?;
    let path = flow_dir(s, flow).await?.join(chat_folder(chat)).join(f);
    tokio::fs::read(&path)
        .await
        .map_err(|_| ApiError::not_found(format!("File {file} not found")))
}

/// Place of the text extracted from a document. The folder starts with a point: no address of
/// `get-upload-file` leads to it (`segment`).
async fn text_path(
    s: &Inner,
    flow: &Map<String, Value>,
    chat: &str,
    file: &str,
) -> Result<PathBuf, ApiError> {
    let f = segment(file).ok_or_else(|| ApiError::bad_request("Invalid file path"))?;
    let dir = flow_dir(s, flow).await?.join(chat_folder(chat));
    Ok(dir.join(".text").join(f))
}

pub async fn store_text(
    s: &Inner,
    flow: &Map<String, Value>,
    chat: &str,
    file: &str,
    text: &str,
) -> Result<(), ApiError> {
    let path = text_path(s, flow, chat, file).await?;
    if let Some(d) = path.parent() {
        tokio::fs::create_dir_all(d).await?;
    }
    Ok(tokio::fs::write(path, text).await?)
}

pub async fn read_text(
    s: &Inner,
    flow: &Map<String, Value>,
    chat: &str,
    file: &str,
) -> Result<String, ApiError> {
    Ok(tokio::fs::read_to_string(text_path(s, flow, chat, file).await?).await?)
}

/// Writes a file of a conversation and returns the name that it received.
pub async fn store(
    s: &Inner,
    flow: &Map<String, Value>,
    chat: &str,
    name: &str,
    bytes: &[u8],
) -> Result<String, ApiError> {
    let dir = flow_dir(s, flow).await?.join(chat_folder(chat));
    let name = clean_name(name);
    tokio::fs::create_dir_all(&dir).await?;
    let (stem, ext) = name
        .rsplit_once('.')
        .map(|(a, b)| (a, format!(".{b}")))
        .unwrap_or((name.as_str(), String::new()));
    // A second file with the same name never replaces the one of a previous message.
    for n in 1..1000 {
        let candidate = if n == 1 {
            name.clone()
        } else {
            format!("{stem} ({n}){ext}")
        };
        let file = dir.join(&candidate);
        match tokio::fs::read(&file).await {
            Ok(old) if old == bytes => return Ok(candidate),
            Ok(_) => continue,
            Err(_) => {
                tokio::fs::write(&file, bytes).await?;
                return Ok(candidate);
            }
        }
    }
    Err(ApiError::bad_request("Too many files with the same name"))
}

async fn remove(dir: PathBuf) {
    if let Err(e) = tokio::fs::remove_dir_all(&dir).await
        && e.kind() != std::io::ErrorKind::NotFound
    {
        tracing::warn!("{} not removed: {e}", dir.display());
    }
}

pub async fn remove_chat(s: &Inner, flow: &Map<String, Value>, chat: &str) {
    if let Ok(d) = flow_dir(s, flow).await {
        remove(d.join(chat_folder(chat))).await;
    }
}

pub async fn remove_flow(s: &Inner, flow: &Map<String, Value>) {
    if let Ok(d) = flow_dir(s, flow).await {
        remove(d).await;
    }
}

/// Types that a browser may show on the address of the application without running anything.
fn inline_type(name: &str) -> Option<&'static str> {
    let ext = name.rsplit('.').next().unwrap_or("").to_lowercase();
    Some(match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "pdf" => "application/pdf",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "webm" => "audio/webm",
        "txt" | "md" | "csv" | "json" | "log" | "yaml" | "yml" | "xml" | "html" | "htm" => {
            "text/plain; charset=utf-8"
        }
        _ => return None,
    })
}

async fn send(
    s: &AppState,
    flow: &str,
    chat: &str,
    file: &str,
    download: bool,
) -> ApiResult<Response> {
    if !is_uuid(flow) {
        return Err(ApiError::bad_request("Invalid chatflowId"));
    }
    if chat.is_empty() {
        return Err(ApiError::bad_request("chatId is required"));
    }
    let missing = || ApiError::not_found(format!("File {file} not found"));
    let f = segment(file).ok_or_else(|| ApiError::bad_request("Invalid file path"))?;
    let row =
        s.db.get(&schema::CHAT_FLOW, flow)
            .await?
            .ok_or_else(missing)?;
    let data = read(s, &row, chat, f).await?;
    let kind = inline_type(f);
    let mut r = Response::new(Body::from(data));
    let h = r.headers_mut();
    h.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static(kind.unwrap_or("application/octet-stream")),
    );
    let mode = if download || kind.is_none() {
        "attachment"
    } else {
        "inline"
    };
    let disposition = format!("{mode}; filename*=UTF-8''{}", urlencoding::encode(f));
    if let Ok(v) = HeaderValue::from_str(&disposition) {
        h.insert(header::CONTENT_DISPOSITION, v);
    }
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("private"));
    Ok(r)
}

/// `GET /get-upload-file`: public like the original, protected by the random conversation id.
pub async fn get_upload_file(State(s): State<AppState>, Params(q): Qs) -> ApiResult<Response> {
    let get = |k: &str| q.get(k).map(String::as_str).unwrap_or("");
    let download = get("download") == "true";
    send(
        &s,
        get("chatflowId"),
        get("chatId"),
        get("fileName"),
        download,
    )
    .await
}

/// `POST /openai-assistants-file/download`: file quoted by an answer.
pub async fn annotated_file(
    State(s): State<AppState>,
    Json(b): Json<Value>,
) -> ApiResult<Response> {
    let get = |k: &str| b[k].as_str().unwrap_or("");
    send(&s, get("chatflowId"), get("chatId"), get("fileName"), true).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unsafe_names_are_refused() {
        for n in [
            "", ".", "..", "../a", "a/b", "a\\b", "C:\\a", "c:a", "/etc", "\\\\x\\y", "a\0b",
            "%2e%2e", ".env", "nul", "COM1.txt", "a.",
        ] {
            assert_eq!(segment(n), None, "{n:?}");
        }
        for n in ["a.txt", "Rapport été (2).md", "0f-1"] {
            assert_eq!(segment(n), Some(n));
        }
        assert_eq!(clean_name("C:\\fake\\a?b.txt"), "a_b.txt");
        assert_eq!(clean_name("..."), "file");
        assert!(chat_folder("../../x").starts_with('h'));
    }

    #[test]
    fn images_are_what_they_say() {
        let png = b"\x89PNG\r\n\x1a\n....";
        let ok = |n: &str, m: &str, b: &[u8]| check_image(n, m, b).ok();
        let expected = Some(("a.PNG".to_string(), "image/png"));
        assert_eq!(ok("a.PNG", "image/png", png), expected);
        assert_eq!(
            ok("capture", "", png),
            Some(("capture.png".into(), "image/png"))
        );
        assert!(ok("a.jpg", "image/jpg", &[0xff, 0xd8, 0xff, 0xe0]).is_some());
        assert!(ok("a.webp", "image/webp", b"RIFF\0\0\0\0WEBPVP8 ").is_some());
        for (n, m, b) in [
            ("a.jpg", "image/jpeg", &png[..]),
            ("a.png", "image/jpeg", &png[..]),
            ("a.html", "image/png", &png[..]),
            ("a.png", "image/png", b"<script>"),
            ("a.svg", "image/svg+xml", b"<svg/>"),
        ] {
            assert_eq!(check_image(n, m, b).unwrap_err().status, 400, "{n} {m}");
        }
        let mut big = png.to_vec();
        big.resize(MAX_IMAGE_MB * 1024 * 1024 + 1, 0);
        assert_eq!(
            check_image("a.png", "image/png", &big).unwrap_err().status,
            413
        );
    }

    #[test]
    fn pages_and_drawings_are_never_run() {
        assert_eq!(inline_type("a.html"), Some("text/plain; charset=utf-8"));
        assert_eq!(inline_type("a.svg"), None);
        assert!(is_uuid("0b1f6e0e-6d0f-4f43-9f61-1c2d3e4f5a6b") && !is_uuid("../x"));
    }
}
