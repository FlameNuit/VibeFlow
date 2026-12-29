//! Agent skills (`FONCTIONNALITES/30_SKILLS.md`).

use crate::auth::User;
use crate::crud::Qs;
use crate::error::{ApiError, ApiResult};
use crate::state::{AppState, SkillAssets, obj};
use axum::Json;
use axum::extract::{Multipart, Path as UrlPath, Query as Params, State};
use axum::http::header;
use axum::response::{IntoResponse, Response};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::fs;
use std::io::{Cursor, Read, Write};
use std::path::{Component, Path, PathBuf};
use vibeflow_db::{Cond, Query, schema, str_col};

const MAX_FILES: usize = 2000;
/// Decompressed size limit: protects against archive bombs.
const MAX_UNPACKED: u64 = 200 * 1024 * 1024;

/// Files of a skill by relative path (`SKILL.md`, `scripts/x.py`…).
type Files = BTreeMap<String, Vec<u8>>;

fn max_import_bytes() -> usize {
    std::env::var("SKILL_MAX_IMPORT_MB")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(50)
        * 1024
        * 1024
}

#[derive(Debug, Default, PartialEq)]
struct Header {
    name: String,
    description: String,
    license: Option<String>,
    version: Option<String>,
}

/// Reads the `key: value` pairs of the YAML header (quoted, folded and literal scalars).
fn parse_header(text: &str) -> Result<Header, String> {
    let text = text.trim_start_matches('\u{feff}').replace("\r\n", "\n");
    let body = text
        .strip_prefix("---\n")
        .and_then(|t| t.split_once("\n---"))
        .map(|(h, _)| h)
        .ok_or("Invalid front matter: missing")?;
    let mut fields: Map<String, Value> = Map::new();
    let mut current = String::new();
    for line in body.lines() {
        if line.starts_with([' ', '\t']) {
            // Continuation of a folded or multi-line value.
            if let Some(Value::String(v)) = fields.get_mut(&current) {
                if !v.is_empty() {
                    v.push(' ');
                }
                v.push_str(line.trim());
            }
        } else if let Some((k, v)) = line.split_once(':') {
            current = k.trim().to_string();
            let v = v.trim();
            let v = if matches!(v, ">" | "|" | ">-" | "|-" | ">+" | "|+") {
                ""
            } else {
                v
            };
            fields.insert(current.clone(), json!(v));
        }
    }
    let get = |k: &str| {
        let v = fields.get(k).and_then(Value::as_str).unwrap_or("").trim();
        let quoted = v.len() >= 2
            && ((v.starts_with('"') && v.ends_with('"'))
                || (v.starts_with('\'') && v.ends_with('\'')));
        if quoted {
            v[1..v.len() - 1].replace("\\\"", "\"").replace("''", "'")
        } else {
            v.to_string()
        }
    };
    let h = Header {
        name: get("name"),
        description: get("description"),
        license: Some(get("license")).filter(|s| !s.is_empty()),
        version: Some(get("version")).filter(|s| !s.is_empty()),
    };
    if h.name.is_empty()
        || h.name.len() > 64
        || !h
            .name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
    {
        return Err(
            "Invalid front matter: name is required (1 to 64 letters, digits, - or _)".into(),
        );
    }
    if h.description.is_empty() || h.description.chars().count() > 1024 {
        return Err("Invalid front matter: description is required (1 to 1024 characters)".into());
    }
    Ok(h)
}

/// Reads an archive in memory; the folder that contains `SKILL.md` becomes the root.
fn read_archive(data: &[u8]) -> Result<Files, ApiError> {
    let invalid =
        |e: &dyn std::fmt::Display| ApiError::bad_request(format!("Invalid archive: {e}"));
    let mut zip = zip::ZipArchive::new(Cursor::new(data)).map_err(|e| invalid(&e))?;
    if zip.len() > MAX_FILES {
        return Err(ApiError::bad_request(format!(
            "Archive contains more than {MAX_FILES} files"
        )));
    }
    let mut files = Files::new();
    let mut budget = MAX_UNPACKED;
    for i in 0..zip.len() {
        let mut f = zip.by_index(i).map_err(|e| invalid(&e))?;
        let name = f.name().replace('\\', "/");
        let unsafe_path = f.enclosed_name().is_none()
            || f.is_symlink()
            || name.contains(':')
            || Path::new(&name)
                .components()
                .any(|c| !matches!(c, Component::Normal(_) | Component::CurDir));
        if unsafe_path {
            return Err(ApiError::bad_request(format!(
                "Archive contains an unsafe path: {name}"
            )));
        }
        if f.is_dir() || name.starts_with("__MACOSX/") {
            continue;
        }
        let mut content = vec![];
        // The declared size is not trusted: reading stops at the limit.
        let n = f
            .by_ref()
            .take(budget + 1)
            .read_to_end(&mut content)
            .map_err(|e| invalid(&e))? as u64;
        budget = budget
            .checked_sub(n)
            .ok_or_else(|| ApiError::new(413, "Archive is too large once decompressed"))?;
        files.insert(name.trim_start_matches("./").to_string(), content);
    }
    let roots: Vec<String> = files
        .keys()
        .filter(|k| *k == "SKILL.md" || k.ends_with("/SKILL.md"))
        .cloned()
        .collect();
    let root = match roots.as_slice() {
        [] => return Err(ApiError::bad_request("SKILL.md not found in the archive")),
        [one] => one.trim_end_matches("SKILL.md").to_string(),
        _ => {
            return Err(ApiError::bad_request(
                "Archive contains several SKILL.md files",
            ));
        }
    };
    if root.matches('/').count() > 1 {
        return Err(ApiError::bad_request("SKILL.md not found in the archive"));
    }
    Ok(files
        .into_iter()
        .filter_map(|(k, v)| k.strip_prefix(root.as_str()).map(|k| (k.to_string(), v)))
        .collect())
}

fn checksum(files: &Files) -> String {
    let mut all = vec![];
    for (k, v) in files {
        all.extend_from_slice(k.as_bytes());
        all.extend_from_slice(vibeflow_crypto::sha256_hex(v).as_bytes());
    }
    vibeflow_crypto::sha256_hex(&all)
}

fn workspace_dir(s: &AppState, ws: &str) -> Result<PathBuf, ApiError> {
    let d = s.skills_dir().join(ws);
    fs::create_dir_all(&d)?;
    Ok(d)
}

/// Writes the files next to the target, then swaps the folders.
fn install_files(dir: &Path, name: &str, files: &Files) -> std::io::Result<PathBuf> {
    let target = dir.join(name);
    let tmp = dir.join(format!(".{}.tmp", vibeflow_core::new_id()));
    let write = || -> std::io::Result<()> {
        for (rel, content) in files {
            let p = tmp.join(rel);
            if let Some(d) = p.parent() {
                fs::create_dir_all(d)?;
            }
            fs::write(p, content)?;
        }
        if target.exists() {
            let old = dir.join(format!(".{}.old", vibeflow_core::new_id()));
            fs::rename(&target, &old)?;
            fs::rename(&tmp, &target)?;
            fs::remove_dir_all(old)
        } else {
            fs::rename(&tmp, &target)
        }
    };
    write().inspect_err(|_| {
        let _ = fs::remove_dir_all(&tmp);
    })?;
    Ok(target)
}

async fn install(
    s: &AppState,
    ws: &str,
    files: &Files,
    source: &str,
    replace: bool,
) -> Result<Map<String, Value>, ApiError> {
    let text = files
        .get("SKILL.md")
        .map(|b| String::from_utf8_lossy(b).to_string())
        .ok_or_else(|| ApiError::bad_request("SKILL.md not found in the archive"))?;
    let h = parse_header(&text).map_err(ApiError::bad_request)?;
    let mine = || Query::new().eq("workspace_id", ws);
    // Compared without case: both names would share the same folder on Windows.
    let existing =
        s.db.find(&schema::SKILL, &mine())
            .await?
            .into_iter()
            .find(|r| str_col(r, "name").eq_ignore_ascii_case(&h.name));
    if existing.is_some() && !replace {
        return Err(ApiError::new(
            409,
            format!("A skill named {} already exists", h.name),
        ));
    }
    let dir = install_files(&workspace_dir(s, ws)?, &h.name, files)?;
    let license = h.license.or_else(|| {
        files
            .keys()
            .find(|k| k.to_uppercase().starts_with("LICENSE"))
            .map(|k| format!("See {k}"))
    });
    let scripts = files.keys().any(|k| {
        [".py", ".js", ".mjs", ".ts", ".sh", ".ps1", ".bat", ".rb"]
            .iter()
            .any(|e| k.to_lowercase().ends_with(e))
    });
    let row = obj([
        ("name", json!(h.name)),
        ("description", json!(h.description)),
        ("version", json!(h.version)),
        ("license", json!(license)),
        ("source", json!(source)),
        ("dir_path", json!(dir.to_string_lossy())),
        ("checksum", json!(checksum(files))),
        ("file_count", json!(files.len())),
        (
            "size_bytes",
            json!(files.values().map(Vec::len).sum::<usize>()),
        ),
        ("has_scripts", json!(scripts)),
    ]);
    Ok(match existing {
        Some(e) => {
            s.db.update(&schema::SKILL, str_col(&e, "id"), row)
                .await?
                .unwrap_or_default()
        }
        None => {
            let mut row = row;
            row.extend(obj([("enabled", json!(true)), ("workspace_id", json!(ws))]));
            s.db.insert(&schema::SKILL, row).await?
        }
    })
}

/// Installs the embedded skills that are missing. Returns their names.
pub async fn restore_native(s: &AppState, ws: &str) -> Result<Vec<String>, ApiError> {
    let mut skills: BTreeMap<String, Files> = BTreeMap::new();
    for p in SkillAssets::iter() {
        if let (Some((name, rel)), Some(f)) = (p.split_once('/'), SkillAssets::get(&p)) {
            skills
                .entry(name.to_string())
                .or_default()
                .insert(rel.to_string(), f.data.to_vec());
        }
    }
    let present: Vec<String> =
        s.db.find(&schema::SKILL, &Query::new().eq("workspace_id", ws))
            .await?
            .iter()
            .filter(|r| {
                Path::new(str_col(r, "dir_path")).join("SKILL.md").is_file()
                    || str_col(r, "source") != "native"
            })
            .map(|r| str_col(r, "name").to_lowercase())
            .collect();
    let mut out = vec![];
    for (name, files) in skills {
        if !present.contains(&name.to_lowercase()) {
            install(s, ws, &files, "native", true).await?;
            out.push(name);
        }
    }
    Ok(out)
}

async fn find(s: &AppState, user: &User, id: &str) -> Result<Map<String, Value>, ApiError> {
    s.db.find_one(
        &schema::SKILL,
        &Query::new().eq("id", id).eq("workspace_id", user.ws()),
    )
    .await?
    .ok_or_else(|| ApiError::not_found(format!("Skill {id} not found")))
}

fn out(mut r: Map<String, Value>) -> Value {
    let available = Path::new(str_col(&r, "dir_path"))
        .join("SKILL.md")
        .is_file();
    r.insert("available".into(), json!(available));
    Value::Object(r)
}

pub async fn index(State(s): State<AppState>, user: User, Params(q): Qs) -> ApiResult {
    user.need("tools:view")?;
    let mut query = Query::new()
        .eq("workspace_id", user.ws())
        .eq_opt("source", q.get("source").filter(|v| !v.is_empty()).cloned())
        .order("name", false);
    if let Some(t) = q.get("q").filter(|t| !t.is_empty()) {
        query = query.cond(Cond::Like("name", t.clone()));
    }
    Ok(Json(json!(
        s.db.find(&schema::SKILL, &query)
            .await?
            .into_iter()
            .map(out)
            .collect::<Vec<_>>()
    )))
}

/// Files of an installed skill, read from the disk (manual changes are included).
fn read_dir_files(root: &Path, dir: &Path, files: &mut Files) -> std::io::Result<()> {
    for e in fs::read_dir(dir)? {
        let e = e?;
        let kind = e.file_type()?;
        if kind.is_dir() {
            read_dir_files(root, &e.path(), files)?;
        } else if kind.is_file() {
            let p = e.path();
            files.insert(
                p.strip_prefix(root)
                    .unwrap_or(&p)
                    .to_string_lossy()
                    .replace('\\', "/"),
                fs::read(&p)?,
            );
        }
    }
    Ok(())
}

pub async fn get(State(s): State<AppState>, user: User, UrlPath(id): UrlPath<String>) -> ApiResult {
    user.need("tools:view")?;
    let r = find(&s, &user, &id).await?;
    let dir = PathBuf::from(str_col(&r, "dir_path"));
    let mut files = Files::new();
    let _ = read_dir_files(&dir, &dir, &mut files);
    let content = files
        .get("SKILL.md")
        .map(|b| String::from_utf8_lossy(b).to_string());
    let list: Vec<Value> = files
        .iter()
        .map(|(k, v)| json!({"path": k, "size": v.len()}))
        .collect();
    let mut v = out(r);
    v["content"] = json!(content);
    v["files"] = json!(list);
    Ok(Json(v))
}

pub async fn update(
    State(s): State<AppState>,
    user: User,
    UrlPath(id): UrlPath<String>,
    Json(b): Json<Value>,
) -> ApiResult {
    user.need("skills:manage")?;
    find(&s, &user, &id).await?;
    let enabled = b["enabled"]
        .as_bool()
        .ok_or_else(|| ApiError::bad_request("enabled is required"))?;
    Ok(Json(out(s
        .db
        .update(&schema::SKILL, &id, obj([("enabled", json!(enabled))]))
        .await?
        .unwrap_or_default())))
}

pub async fn remove(
    State(s): State<AppState>,
    user: User,
    UrlPath(id): UrlPath<String>,
) -> ApiResult {
    user.need("skills:manage")?;
    let r = find(&s, &user, &id).await?;
    let dir = PathBuf::from(str_col(&r, "dir_path"));
    // Only a folder created by an import is deleted.
    if dir.parent() == Some(s.skills_dir().join(user.ws()).as_path()) && dir.exists() {
        fs::remove_dir_all(&dir)?;
    }
    Ok(crate::crud::deleted(
        s.db.delete(&schema::SKILL, &id).await?,
    ))
}

pub async fn import(State(s): State<AppState>, user: User, mut form: Multipart) -> ApiResult {
    user.need("skills:manage")?;
    let bad = |e: axum::extract::multipart::MultipartError| {
        ApiError::bad_request(format!("Invalid upload: {e}"))
    };
    let (mut data, mut replace) = (None, false);
    while let Some(f) = form.next_field().await.map_err(bad)? {
        match f.name() {
            Some("file") => data = Some(f.bytes().await.map_err(bad)?),
            Some("replace") => replace = f.text().await.map_err(bad)? == "true",
            _ => {}
        }
    }
    let data = data.ok_or_else(|| ApiError::bad_request("file is required"))?;
    let max = max_import_bytes();
    if data.len() > max {
        return Err(ApiError::new(
            413,
            format!("Archive exceeds {} MB", max / 1024 / 1024),
        ));
    }
    let files = tokio::task::spawn_blocking(move || read_archive(&data))
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(out(install(
        &s,
        user.ws(),
        &files,
        "imported",
        replace,
    )
    .await?)))
}

pub async fn export(
    State(s): State<AppState>,
    user: User,
    UrlPath(id): UrlPath<String>,
) -> ApiResult<Response> {
    user.need("tools:view")?;
    let r = find(&s, &user, &id).await?;
    let name = str_col(&r, "name").to_string();
    let dir = PathBuf::from(str_col(&r, "dir_path"));
    let mut files = Files::new();
    read_dir_files(&dir, &dir, &mut files)?;
    let mut zip = zip::ZipWriter::new(Cursor::new(vec![]));
    let opts = zip::write::SimpleFileOptions::default();
    for (rel, content) in &files {
        zip.start_file(format!("{name}/{rel}"), opts)
            .map_err(ApiError::internal)?;
        zip.write_all(content)?;
    }
    let data = zip.finish().map_err(ApiError::internal)?.into_inner();
    let headers = [
        (header::CONTENT_TYPE, "application/zip".to_string()),
        (
            header::CONTENT_DISPOSITION,
            format!("attachment; filename=\"{name}.skill\""),
        ),
    ];
    Ok((headers, data).into_response())
}

pub async fn restore(State(s): State<AppState>, user: User) -> ApiResult {
    user.need("skills:manage")?;
    Ok(Json(
        json!({"restored": restore_native(&s, user.ws()).await?}),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn archive(entries: &[(&str, &str)]) -> Vec<u8> {
        let mut z = zip::ZipWriter::new(Cursor::new(vec![]));
        for (n, c) in entries {
            z.start_file(*n, zip::write::SimpleFileOptions::default())
                .unwrap();
            z.write_all(c.as_bytes()).unwrap();
        }
        z.finish().unwrap().into_inner()
    }

    #[test]
    fn header_forms() {
        let h = parse_header("---\nname: my-skill\ndescription: >-\n  First line\n  second line\nlicense: \"MIT\"\n---\nBody").unwrap();
        assert_eq!(
            h,
            Header {
                name: "my-skill".into(),
                description: "First line second line".into(),
                license: Some("MIT".into()),
                version: None
            }
        );
        assert!(
            parse_header("---\nname: a/b\ndescription: x\n---\n")
                .unwrap_err()
                .contains("name")
        );
        assert!(parse_header("# no header").is_err());
    }

    #[test]
    fn archive_root_folder_is_removed() {
        let f = read_archive(&archive(&[
            ("pkg/SKILL.md", "x"),
            ("pkg/scripts/a.py", "y"),
        ]))
        .unwrap();
        assert_eq!(f.keys().collect::<Vec<_>>(), ["SKILL.md", "scripts/a.py"]);
    }

    #[test]
    fn unsafe_archives_are_refused() {
        for bad in ["../evil.txt", "/abs.txt", "C:/x.txt", "a/../../b"] {
            let e = read_archive(&archive(&[("SKILL.md", "x"), (bad, "y")])).unwrap_err();
            assert!(e.message.contains("unsafe path"), "{bad}: {}", e.message);
        }
        assert!(
            read_archive(&archive(&[("readme.md", "x")]))
                .unwrap_err()
                .message
                .contains("SKILL.md not found")
        );
        assert!(
            read_archive(b"not a zip")
                .unwrap_err()
                .message
                .starts_with("Invalid archive")
        );
    }
}
