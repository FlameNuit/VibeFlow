//! Right side panel of the ChatBot: files of the project and integrated browser.

use crate::auth::User;
use crate::chatbot::{USE, VIEW, session, session_root};
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;
use crate::storage::image_type;
use axum::Json;
use axum::extract::{Path, Query as Params, State};
use axum::http::{HeaderValue, header};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use futures::stream::Stream;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::{Path as FsPath, PathBuf};
use std::time::UNIX_EPOCH;
use vibeflow_rag::preview;
use vibeflow_rag::SourceFile;

type Asked = Params<HashMap<String, String>>;

/// Entries of a folder sent at once.
const MAX_ENTRIES: usize = 2000;
const MAX_TEXT: usize = 1024 * 1024;
const MAX_FILE: u64 = 100 * 1024 * 1024;

// ------------------------------------------------------------------ files

/// A path of the project, checked: links that leave the folder are refused.
fn inside(root: &FsPath, asked: &str) -> Result<PathBuf, ApiError> {
    let gone = || ApiError::not_found("File not found");
    let asked = FsPath::new(asked);
    let plain = |c: std::path::Component| matches!(c, std::path::Component::Normal(_));
    if !asked.components().all(plain) {
        return Err(ApiError::bad_request("Path outside the workspace"));
    }
    let root = root.canonicalize().map_err(|_| gone())?;
    let full = root.join(asked).canonicalize().map_err(|_| gone())?;
    if !full.starts_with(&root) {
        return Err(ApiError::bad_request("Path outside the workspace"));
    }
    Ok(full)
}

async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, ApiError> + Send + 'static,
) -> Result<T, ApiError> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?
}

fn asked(q: &HashMap<String, String>) -> String {
    q.get("path").cloned().unwrap_or_default()
}

/// `GET /chatbot/sessions/:id/files?path=`: content of a folder, folders first.
pub async fn files(
    State(s): State<AppState>,
    user: User,
    Path(id): Path<String>,
    Params(q): Asked,
) -> ApiResult {
    user.need(VIEW)?;
    let row = session(&s, &user, &id).await?;
    let (root, name) = session_root(&s, &user, &row).await?;
    let path = asked(&q);
    let out = blocking(move || {
        let folder = inside(&root, &path)?;
        let mut all: Vec<(bool, String, u64, u64)> = std::fs::read_dir(folder)
            .map_err(|e| ApiError::bad_request(e.to_string()))?
            .flatten()
            .filter_map(|e| {
                // Follows the links: a link to a folder opens as a folder.
                let m = std::fs::metadata(e.path()).ok()?;
                let when = m.modified().ok()?.duration_since(UNIX_EPOCH).ok();
                let when = when.map_or(0, |d| d.as_millis() as u64);
                let name = e.file_name().to_string_lossy().into_owned();
                Some((m.is_dir(), name, m.len(), when))
            })
            .collect();
        all.sort_by_key(|e| (!e.0, e.1.to_lowercase()));
        let more = all.len().saturating_sub(MAX_ENTRIES);
        all.truncate(MAX_ENTRIES);
        let entries: Vec<Value> = all
            .into_iter()
            .map(|(dir, name, size, when)| json!({"name": name, "dir": dir, "size": if dir { 0 } else { size }, "modified": if dir { 0 } else { when }}))
            .collect();
        Ok(json!({"root": name, "folder": root, "path": path, "entries": entries, "more": more}))
    });
    Ok(Json(out.await?))
}

fn extension(p: &FsPath) -> String {
    let e = p.extension().unwrap_or_default();
    e.to_string_lossy().to_lowercase()
}

/// Checks a file and reads it.
fn read(root: &FsPath, path: &str) -> Result<(PathBuf, Vec<u8>), ApiError> {
    let file = inside(root, path)?;
    let m = std::fs::metadata(&file).map_err(|e| ApiError::bad_request(e.to_string()))?;
    if !m.is_file() {
        return Err(ApiError::bad_request("This is not a file"));
    }
    if m.len() > MAX_FILE {
        return Err(ApiError::new(413, "This file is larger than 100 MB"));
    }
    let data = std::fs::read(&file).map_err(|e| ApiError::bad_request(e.to_string()))?;
    Ok((file, data))
}

fn preview_of(file: &FsPath, data: Vec<u8>) -> Result<Value, ApiError> {
    let name = file.file_name().unwrap_or_default().to_string_lossy();
    let name = name.into_owned();
    let size = data.len();
    let ext = extension(file);
    let wrong = |e: &dyn std::fmt::Display| ApiError::bad_request(e.to_string());
    let source = |data| SourceFile {
        name: name.clone(),
        data,
    };
    let mut v = match ext.as_str() {
        "pdf" => {
            let pages = preview::Pages::open(data).map_err(|e| wrong(&format!("{name}: {e}")))?;
            json!({"kind": "pdf", "pages": pages.count()})
        }
        "docx" | "docm" => {
            let html = preview::docx_html(&source(data)).map_err(|e| wrong(&e))?;
            json!({"kind": "docx", "html": html})
        }
        "pptx" | "pptm" => {
            let (slides, ratio) = preview::pptx_html(&source(data)).map_err(|e| wrong(&e))?;
            json!({"kind": "pptx", "slides": slides, "ratio": ratio})
        }
        _ if image_type(&data).is_some() => json!({"kind": "image"}),
        _ => {
            let cut = data.len() > MAX_TEXT;
            let part = &data[..data.len().min(MAX_TEXT)];
            // UTF-16 files of Windows have many zeros and a mark.
            if part.contains(&0) {
                json!({"kind": "binary"})
            } else {
                let text = String::from_utf8_lossy(part);
                let kind = if ["md", "markdown", "mdx"].contains(&ext.as_str()) {
                    "markdown"
                } else {
                    "text"
                };
                json!({"kind": kind, "text": text, "cut": cut})
            }
        }
    };
    v["name"] = json!(name);
    v["size"] = json!(size);
    Ok(v)
}

/// `GET …/files/preview?path=`: what the panel shows of a file.
pub async fn file_preview(
    State(s): State<AppState>,
    user: User,
    Path(id): Path<String>,
    Params(q): Asked,
) -> ApiResult {
    user.need(VIEW)?;
    let row = session(&s, &user, &id).await?;
    let (root, _) = session_root(&s, &user, &row).await?;
    let path = asked(&q);
    let out = blocking(move || {
        let (file, data) = read(&root, &path)?;
        preview_of(&file, data)
    });
    Ok(Json(out.await?))
}

/// `GET …/files/page?path=&page=`: a page of a PDF document, as a picture.
pub async fn file_page(
    State(s): State<AppState>,
    user: User,
    Path(id): Path<String>,
    Params(q): Asked,
) -> ApiResult<Response> {
    user.need(VIEW)?;
    let row = session(&s, &user, &id).await?;
    let (root, _) = session_root(&s, &user, &row).await?;
    let path = asked(&q);
    let page: usize = q.get("page").and_then(|p| p.parse().ok()).unwrap_or(0);
    let picture = blocking(move || {
        let (_, data) = read(&root, &path)?;
        let pages = preview::Pages::open(data).map_err(ApiError::bad_request)?;
        pages
            .show(page)
            .ok_or_else(|| ApiError::not_found("Page not found"))
    });
    let headers = [
        (header::CONTENT_TYPE, "image/jpeg"),
        (header::CACHE_CONTROL, "private, max-age=60"),
    ];
    Ok((headers, picture.await?).into_response())
}

/// `GET …/files/raw?path=`: a picture is displayed, anything else is downloaded.
pub async fn file_raw(
    State(s): State<AppState>,
    user: User,
    Path(id): Path<String>,
    Params(q): Asked,
) -> ApiResult<Response> {
    user.need(VIEW)?;
    let row = session(&s, &user, &id).await?;
    let (root, _) = session_root(&s, &user, &row).await?;
    let path = asked(&q);
    let (file, data) = blocking(move || read(&root, &path)).await?;
    let (kind, mode) = match image_type(&data) {
        Some(k) if !q.contains_key("download") => (k, "inline"),
        _ => ("application/octet-stream", "attachment"),
    };
    let name = file.file_name().unwrap_or_default().to_string_lossy();
    let name = urlencoding::encode(&name).into_owned();
    let mut r = data.into_response();
    let h = r.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static(kind));
    h.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    if let Ok(v) = HeaderValue::from_str(&format!("{mode}; filename*=UTF-8''{name}")) {
        h.insert(header::CONTENT_DISPOSITION, v);
    }
    Ok(r)
}

// ------------------------------------------------------------------ browser

fn state_out(s: &vibeflow_browser::State) -> Value {
    json!({"url": s.url, "title": s.title, "loading": s.loading, "back": s.back, "forward": s.forward, "width": s.width, "height": s.height, "errors": s.errors, "activity": s.activity, "closed": s.closed})
}

/// `GET /chatbot/sessions/:id/browser`: whether the page of the conversation is open.
pub async fn browser_get(
    State(s): State<AppState>,
    user: User,
    Path(id): Path<String>,
) -> ApiResult {
    user.need(VIEW)?;
    session(&s, &user, &id).await?;
    let page = s.tool_env.browsers.find(&id).map(|p| state_out(&p.state()));
    Ok(Json(json!({"available": vibeflow_browser::installed().is_some(), "page": page})))
}

/// `POST /chatbot/sessions/:id/browser`: `{action, …}` of the person.
pub async fn browser_act(
    State(s): State<AppState>,
    user: User,
    Path(id): Path<String>,
    Json(b): Json<Value>,
) -> ApiResult {
    user.need(USE)?;
    session(&s, &user, &id).await?;
    let hub = &s.tool_env.browsers;
    let action = b["action"].as_str().unwrap_or("");
    if action == "close" {
        hub.close(&id).await;
        return Ok(Json(json!({})));
    }
    let bad = |m: String| ApiError::bad_request(m);
    let page = if action == "open" || action == "navigate" {
        hub.page(&id).await.map_err(bad)?
    } else {
        let page = hub.find(&id);
        page.ok_or_else(|| ApiError::not_found("The page is closed"))?
    };
    let mut out = json!({});
    match action {
        "open" => {}
        "navigate" => page.navigate(b["url"].as_str().unwrap_or("")).await.map_err(bad)?,
        "back" => page.history(-1).await.map_err(bad)?,
        "forward" => page.history(1).await.map_err(bad)?,
        "reload" => page.reload().await.map_err(bad)?,
        "resize" => {
            let side = |k: &str| b[k].as_u64().and_then(|n| u32::try_from(n).ok()).unwrap_or(0);
            page.resize(side("width"), side("height")).await.map_err(bad)?;
        }
        "gestures" => {
            // Several moves of the mouse travel together.
            for g in b["gestures"].as_array().into_iter().flatten().take(200) {
                page.gesture(g).map_err(bad)?;
            }
            return Ok(Json(out));
        }
        "selection" => out["text"] = json!(page.selection().await.map_err(bad)?),
        "console" => {
            let lines = page.console();
            out["lines"] = lines
                .iter()
                .map(|l| json!({"level": l.level, "text": l.text, "at": l.at}))
                .collect();
        }
        _ => return Err(ApiError::bad_request("Unknown action")),
    }
    out["page"] = state_out(&page.state());
    Ok(Json(out))
}

/// `GET /chatbot/sessions/:id/browser/stream`: state and pictures of the page.
pub async fn browser_stream(
    State(s): State<AppState>,
    user: User,
    Path(id): Path<String>,
) -> ApiResult<Sse<impl Stream<Item = Result<Event, axum::Error>>>> {
    user.need(VIEW)?;
    session(&s, &user, &id).await?;
    let page = s.tool_env.browsers.find(&id);
    let page = page.ok_or_else(|| ApiError::not_found("The page is closed"))?;
    let (viewer, mut frames) = page.view();
    let mut state = page.watch_state();
    state.mark_changed();
    let next = futures::stream::unfold((viewer, frames.clone(), state, false), {
        frames.mark_unchanged();
        |(viewer, mut frames, mut state, over)| async move {
            if over {
                return None;
            }
            let v = tokio::select! {
                biased;
                r = state.changed() => {
                    r.ok()?;
                    let v = state_out(&state.borrow_and_update());
                    json!({"event": "state", "data": v})
                }
                r = frames.changed() => {
                    r.ok()?;
                    let f = frames.borrow_and_update();
                    json!({"event": "frame", "data": {"data": &*f.data, "width": f.width, "height": f.height}})
                }
            };
            let over = v["data"]["closed"] == true;
            let event = Event::default().json_data(&v);
            Some((event, (viewer, frames, state, over)))
        }
    });
    Ok(Sse::new(next).keep_alive(KeepAlive::default()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_explorer_stays_in_the_project() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("p");
        std::fs::create_dir_all(root.join("a")).unwrap();
        std::fs::write(root.join("a/n.md"), "# T").unwrap();
        std::fs::write(dir.path().join("secret"), "s").unwrap();
        assert!(inside(&root, "a/n.md").is_ok() && inside(&root, "").is_ok());
        let absolute = dir.path().join("secret");
        for bad in ["../secret", "a/../../secret", absolute.to_str().unwrap(), "C:secret", "/etc/passwd", "a/none"] {
            assert!(inside(&root, bad).is_err(), "{bad}");
        }
        let v = |n: &str, d: &[u8]| preview_of(FsPath::new(n), d.to_vec());
        assert_eq!(v("a.MD", b"# T").unwrap()["kind"], "markdown");
        assert_eq!(v("a.rs", b"fn").unwrap()["kind"], "text");
        assert_eq!(v("a.bin", &[1, 0, 2]).unwrap()["kind"], "binary");
        assert!(v("a.docx", b"no").is_err() && v("a.pdf", b"no").is_err());
    }
}
