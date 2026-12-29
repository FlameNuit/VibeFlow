//! Markdown notes stored as files (`FONCTIONNALITES/31_NOTES.md`).

use crate::auth::User;
use crate::crud::Qs;
use crate::error::{ApiError, ApiResult};
use crate::state::{AppState, obj};
use axum::Json;
use axum::extract::{Query as Params, State};
use axum::http::{HeaderValue, header};
use axum::response::{IntoResponse, Response};
use serde_json::{Map, Value, json};
use std::fs;
use std::path::{Component, Path, PathBuf};
use vibeflow_db::{Query, json_col, schema, str_col};

const MAX_NOTE: u64 = 10 * 1024 * 1024;

fn root(s: &AppState, user: &User) -> Result<PathBuf, ApiError> {
    let d = s.notes_dir(user.ws());
    fs::create_dir_all(&d)?;
    Ok(d.canonicalize()?)
}

/// Windows device names, reserved whatever their extension.
fn reserved(name: &str) -> bool {
    let stem = name
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end()
        .to_uppercase();
    matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ((stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.len() == 4
            && stem.ends_with(|c: char| c.is_ascii_digit()))
}

/// Relative path of a note inside the workspace directory.
fn resolve(root: &Path, rel: &str) -> Result<PathBuf, ApiError> {
    let invalid = || ApiError::bad_request("Invalid name");
    let rel = rel.replace('\\', "/");
    let mut out = root.to_path_buf();
    for part in rel.split('/').filter(|p| !p.is_empty()) {
        let normal = matches!(
            Path::new(part).components().collect::<Vec<_>>().as_slice(),
            [Component::Normal(_)]
        );
        if !normal
            || part.starts_with('.')
            || part.ends_with(['.', ' '])
            || part.contains(['<', '>', ':', '"', '|', '?', '*'])
            || part.chars().any(char::is_control)
            || reserved(part)
        {
            return Err(invalid());
        }
        out.push(part);
    }
    // A symbolic link inside the directory must not lead outside of it.
    let existing = out.ancestors().find(|p| p.exists()).unwrap_or(root);
    if !existing.canonicalize()?.starts_with(root) {
        return Err(invalid());
    }
    Ok(out)
}

fn note(root: &Path, rel: &str) -> Result<PathBuf, ApiError> {
    let p = resolve(root, rel)?;
    if p.extension().is_some_and(|e| e.eq_ignore_ascii_case("md")) {
        Ok(p)
    } else {
        Err(ApiError::bad_request("Only .md files can be edited"))
    }
}

fn relative(root: &Path, p: &Path) -> String {
    p.strip_prefix(root)
        .unwrap_or(p)
        .to_string_lossy()
        .replace('\\', "/")
}

fn etag(content: &[u8]) -> String {
    vibeflow_crypto::sha256_hex(content)
}

/// Writes through a temporary file: an interrupted write never truncates the note.
fn write_atomic(p: &Path, content: &[u8]) -> std::io::Result<()> {
    let tmp = p.with_file_name(format!(".{}.tmp", vibeflow_core::new_id()));
    fs::write(&tmp, content)?;
    fs::rename(&tmp, p).inspect_err(|_| {
        let _ = fs::remove_file(&tmp);
    })
}

fn read_tree(root: &Path, dir: &Path, depth: usize) -> std::io::Result<Vec<Value>> {
    let mut out = vec![];
    for e in fs::read_dir(dir)? {
        let e = e?;
        let name = e.file_name().to_string_lossy().to_string();
        let kind = e.file_type()?;
        if name.starts_with('.') || kind.is_symlink() {
            continue;
        }
        let path = e.path();
        let m = e.metadata()?;
        let modified = m
            .modified()
            .ok()
            .map(|t| chrono::DateTime::<chrono::Utc>::from(t).to_rfc3339());
        out.push(if kind.is_dir() {
            let children = if depth < 32 { read_tree(root, &path, depth + 1)? } else { vec![] };
            json!({"path": relative(root, &path), "name": name, "kind": "folder", "modified": modified, "children": children})
        } else {
            let is_note = name.to_lowercase().ends_with(".md");
            json!({"path": relative(root, &path), "name": name, "kind": if is_note { "note" } else { "other" }, "size": m.len(), "modified": modified})
        });
    }
    out.sort_by_key(|n| {
        (
            n["kind"] != "folder",
            n["name"].as_str().unwrap_or("").to_lowercase(),
        )
    });
    Ok(out)
}

fn param<'a>(q: &'a std::collections::HashMap<String, String>, k: &str) -> &'a str {
    q.get(k).map(String::as_str).unwrap_or("")
}

pub async fn tree(State(s): State<AppState>, user: User, Params(q): Qs) -> ApiResult {
    user.need("notes:view")?;
    let root = root(&s, &user)?;
    let dir = resolve(&root, param(&q, "path"))?;
    Ok(Json(json!(read_tree(&root, &dir, 0)?)))
}

pub async fn read(State(s): State<AppState>, user: User, Params(q): Qs) -> ApiResult {
    user.need("notes:view")?;
    let p = note(&root(&s, &user)?, param(&q, "path"))?;
    if fs::metadata(&p)
        .map_err(|_| ApiError::not_found("Note not found"))?
        .len()
        > MAX_NOTE
    {
        return Err(ApiError::new(413, "Note too large"));
    }
    let raw = fs::read(&p)?;
    let tag = etag(&raw);
    Ok(Json(
        json!({"path": param(&q, "path"), "content": String::from_utf8_lossy(&raw), "etag": tag}),
    ))
}

/// Creates or saves a note. `baseEtag` is the version the editor started from; without it the
/// note must not exist yet.
pub async fn write(
    State(s): State<AppState>,
    user: User,
    Json(b): Json<Value>,
) -> ApiResult<Response> {
    user.need("notes:edit")?;
    let rel = b["path"].as_str().unwrap_or("");
    let p = note(&root(&s, &user)?, rel)?;
    let content = b["content"].as_str().unwrap_or("");
    if content.len() as u64 > MAX_NOTE {
        return Err(ApiError::new(413, "Note too large"));
    }
    if let Ok(current) = fs::read(&p) {
        let tag = etag(&current);
        match b["baseEtag"].as_str() {
            Some(base) if base == tag => {}
            Some(_) => {
                let body = json!({"message": "Changed on disk", "currentContent": String::from_utf8_lossy(&current), "etag": tag});
                return Ok((axum::http::StatusCode::CONFLICT, Json(body)).into_response());
            }
            None => {
                return Err(ApiError::new(
                    409,
                    "A file or folder with this name already exists",
                ));
            }
        }
    } else if p.exists() {
        return Err(ApiError::new(
            409,
            "A file or folder with this name already exists",
        ));
    }
    if let Some(d) = p.parent() {
        fs::create_dir_all(d)?;
    }
    write_atomic(&p, content.as_bytes())?;
    Ok(Json(json!({"path": rel, "etag": etag(content.as_bytes())})).into_response())
}

pub async fn folder(State(s): State<AppState>, user: User, Json(b): Json<Value>) -> ApiResult {
    user.need("notes:edit")?;
    let root = root(&s, &user)?;
    let p = resolve(&root, b["path"].as_str().unwrap_or(""))?;
    if p.exists() {
        return Err(ApiError::new(
            409,
            "A file or folder with this name already exists",
        ));
    }
    fs::create_dir_all(&p)?;
    Ok(Json(json!({"path": relative(&root, &p)})))
}

pub async fn rename(State(s): State<AppState>, user: User, Json(b): Json<Value>) -> ApiResult {
    user.need("notes:edit")?;
    let root = root(&s, &user)?;
    let (from, to) = (
        resolve(&root, b["from"].as_str().unwrap_or(""))?,
        resolve(&root, b["to"].as_str().unwrap_or(""))?,
    );
    if from == root || !from.exists() {
        return Err(ApiError::not_found("Note not found"));
    }
    if from.is_file() && note(&root, &relative(&root, &from)).is_ok() {
        note(&root, &relative(&root, &to))?;
    }
    if from.is_dir() && to != from && to.starts_with(&from) {
        return Err(ApiError::bad_request("Cannot move a folder into itself"));
    }
    // `Note.md` → `note.md` is the same entry on a case-insensitive file system.
    let same = to.exists() && to.canonicalize()? == from.canonicalize()?;
    if to.exists() && !same {
        return Err(ApiError::new(
            409,
            "A file or folder with this name already exists",
        ));
    }
    if let Some(d) = to.parent() {
        fs::create_dir_all(d)?;
    }
    fs::rename(&from, &to)?;
    Ok(Json(json!({"path": relative(&root, &to)})))
}

/// Moves the element to `.trash/`: nothing is destroyed.
pub async fn remove(State(s): State<AppState>, user: User, Params(q): Qs) -> ApiResult {
    user.need("notes:edit")?;
    let root = root(&s, &user)?;
    let p = resolve(&root, param(&q, "path"))?;
    if p == root || !p.exists() {
        return Err(ApiError::not_found("Note not found"));
    }
    let trash = root.join(".trash");
    fs::create_dir_all(&trash)?;
    let name = p
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    let stamp = chrono::Utc::now().format("%Y%m%d-%H%M%S%3f");
    fs::rename(&p, trash.join(format!("{stamp} {name}")))?;
    Ok(Json(json!({"success": true})))
}

pub async fn search(State(s): State<AppState>, user: User, Params(q): Qs) -> ApiResult {
    user.need("notes:view")?;
    let root = root(&s, &user)?;
    let term = param(&q, "q").trim().to_lowercase();
    if term.is_empty() {
        return Ok(Json(json!([])));
    }
    let hits = tokio::task::spawn_blocking(move || search_files(&root, &term))
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(json!(hits)))
}

/// Notes whose name or content contains `term` (lowercase); 200 notes at most.
fn search_files(root: &Path, term: &str) -> std::io::Result<Vec<Value>> {
    fn walk(nodes: &[Value], out: &mut Vec<String>) {
        for n in nodes {
            match n["kind"].as_str() {
                Some("folder") => walk(
                    n["children"].as_array().map(Vec::as_slice).unwrap_or(&[]),
                    out,
                ),
                Some("note") => out.push(n["path"].as_str().unwrap_or("").into()),
                _ => {}
            }
        }
    }
    let mut paths = vec![];
    walk(&read_tree(root, root, 0)?, &mut paths);
    let mut out = vec![];
    for rel in paths {
        let text = fs::read(root.join(&rel))
            .map(|b| String::from_utf8_lossy(&b).to_string())
            .unwrap_or_default();
        let matches: Vec<Value> = text
            .lines()
            .enumerate()
            .filter(|(_, l)| l.to_lowercase().contains(term))
            .take(5)
            .map(|(i, l)| json!({"line": i + 1, "text": l.chars().take(200).collect::<String>()}))
            .collect();
        if !matches.is_empty() || rel.to_lowercase().contains(term) {
            out.push(json!({"path": rel, "matches": matches}));
            if out.len() == 200 {
                break;
            }
        }
    }
    Ok(out)
}

/// Images displayed by the preview. SVG is served without scripts.
pub async fn asset(State(s): State<AppState>, user: User, Params(q): Qs) -> ApiResult<Response> {
    user.need("notes:view")?;
    let p = resolve(&root(&s, &user)?, param(&q, "path"))?;
    let mime = match p
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_lowercase()
        .as_str()
    {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        _ => return Err(ApiError::bad_request("Only images are served")),
    };
    let data = fs::read(&p).map_err(|_| ApiError::not_found("File not found"))?;
    let mut r = data.into_response();
    r.headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_static(mime));
    r.headers_mut().insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("default-src 'none'; style-src 'unsafe-inline'; sandbox"),
    );
    r.headers_mut().insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    Ok(r)
}

fn prefs_query(user: &User) -> Query {
    Query::new()
        .eq("user_id", user.0.id.as_str())
        .eq("workspace_id", user.ws())
}

pub async fn prefs(State(s): State<AppState>, user: User) -> ApiResult {
    user.need("notes:view")?;
    let r =
        s.db.find_one(&schema::NOTE_PREF, &prefs_query(&user))
            .await?
            .unwrap_or_default();
    let list = |k: &str| json_col(&r, k).unwrap_or_else(|| json!([]));
    Ok(Json(
        json!({"favorites": list("favorites"), "openTabs": list("open_tabs"), "activeTab": r.get("active_tab")}),
    ))
}

pub async fn prefs_save(State(s): State<AppState>, user: User, Json(b): Json<Value>) -> ApiResult {
    user.need("notes:view")?;
    let mut row: Map<String, Value> = Map::new();
    for (k, col) in [("favorites", "favorites"), ("openTabs", "open_tabs")] {
        if let Some(v) = b.get(k).filter(|v| v.is_array()) {
            row.insert(col.into(), json!(v.to_string()));
        }
    }
    if let Some(v) = b.get("activeTab") {
        row.insert("active_tab".into(), v.clone());
    }
    match s
        .db
        .find_one(&schema::NOTE_PREF, &prefs_query(&user))
        .await?
    {
        Some(r) => {
            s.db.update(&schema::NOTE_PREF, str_col(&r, "id"), row)
                .await?;
        }
        None => {
            row.extend(obj([
                ("user_id", json!(user.0.id)),
                ("workspace_id", json!(user.ws())),
            ]));
            s.db.insert(&schema::NOTE_PREF, row).await?;
        }
    }
    prefs(State(s), user).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_stay_in_the_workspace() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path().canonicalize().unwrap();
        for bad in [
            "../x.md",
            "a/../../x.md",
            "C:/x.md",
            "a:b.md",
            ".trash/x.md",
            "nul.md",
            "a./b.md",
        ] {
            assert_eq!(note(&root, bad).unwrap_err().status, 400, "{bad}");
        }
        assert_eq!(note(&root, "/a/b.md").unwrap(), root.join("a").join("b.md"));
        assert_eq!(note(&root, "a/b.txt").unwrap_err().status, 400);
    }

    #[test]
    fn search_in_names_and_content() {
        let d = tempfile::tempdir().unwrap();
        fs::create_dir_all(d.path().join("sub")).unwrap();
        fs::write(d.path().join("sub/Été.md"), "# Titre\nLe mot CLÉ").unwrap();
        fs::write(d.path().join("other.txt"), "clé").unwrap();
        let r = search_files(d.path(), "clé").unwrap();
        assert_eq!(
            r,
            vec![json!({"path": "sub/Été.md", "matches": [{"line": 2, "text": "Le mot CLÉ"}]})]
        );
    }
}
