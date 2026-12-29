//! File tools: Read, Write, Edit, Delete, Ls, Grep.

use crate::{Base, arg_bool, arg_list, arg_str, arg_u64};
use async_trait::async_trait;
use base64::Engine;
use globset::{Glob, GlobSetBuilder};
use serde_json::{Value, json};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use vibeflow_node_api::NodeError;
use vibeflow_node_api::runtime::{Tool, ToolCallContext};

fn io(e: std::io::Error, p: &Path) -> NodeError {
    NodeError::Message(format!("{}: {e}", p.display()))
}

fn is_glob(s: &str) -> bool {
    s.contains(['*', '?', '[', '{'])
}

fn is_binary(bytes: &[u8]) -> bool {
    bytes.iter().take(8192).any(|b| *b == 0)
}

/// Expands `paths` (files, directories, globs) into files, honoring `.gitignore` when asked.
fn expand(
    base: &Base,
    ctx: &ToolCallContext,
    paths: &[String],
    gitignore: bool,
    max: usize,
) -> (Vec<PathBuf>, Vec<String>) {
    let root = base.root(ctx);
    let mut files = Vec::new();
    let mut missing = Vec::new();
    let walk = |dir: &Path, matcher: Option<&globset::GlobSet>, files: &mut Vec<PathBuf>| {
        let mut wb = ignore::WalkBuilder::new(dir);
        wb.git_ignore(gitignore)
            .git_exclude(gitignore)
            .git_global(gitignore)
            .ignore(gitignore)
            .hidden(false)
            .require_git(false);
        for e in wb.build().flatten() {
            if !e.file_type().is_some_and(|t| t.is_file()) {
                continue;
            }
            let p = e.path();
            if p.components().any(|c| c.as_os_str() == ".git") {
                continue;
            }
            if let Some(m) = matcher {
                let rel = p.strip_prefix(&root).unwrap_or(p);
                if !m.is_match(rel) && !m.is_match(p) {
                    continue;
                }
            }
            files.push(p.to_path_buf());
        }
    };
    for p in paths {
        if is_glob(p) {
            let mut b = GlobSetBuilder::new();
            if let Ok(g) = Glob::new(&p.replace('\\', "/")) {
                b.add(g);
            }
            let Ok(set) = b.build() else { continue };
            // Walk from the static prefix of the pattern.
            let prefix: PathBuf = Path::new(p)
                .components()
                .take_while(|c| !is_glob(&c.as_os_str().to_string_lossy()))
                .collect();
            let start = if prefix.as_os_str().is_empty() {
                root.clone()
            } else {
                base.resolve(ctx, &prefix.to_string_lossy())
            };
            let before = files.len();
            walk(&start, Some(&set), &mut files);
            if files.len() == before {
                missing.push(p.clone());
            }
        } else {
            let full = base.resolve(ctx, p);
            if full.is_dir() {
                walk(&full, None, &mut files);
            } else if full.is_file() {
                files.push(full);
            } else {
                missing.push(p.clone());
            }
        }
    }
    files.sort();
    files.dedup();
    let skipped: Vec<String> = files
        .iter()
        .skip(max)
        .map(|p| p.display().to_string())
        .collect();
    files.truncate(max);
    missing.extend(
        skipped
            .into_iter()
            .map(|s| format!("not read (max_files reached): {s}")),
    );
    (files, missing)
}

// ------------------------------------------------------------------ READ

pub struct ReadTool(pub Base);

#[async_trait]
impl Tool for ReadTool {
    fn name(&self) -> String {
        "read".into()
    }
    fn description(&self) -> String {
        "Read one or more text files. `paths` accepts files, directories (read recursively) and glob patterns such as `src/**/*.rs`. Use `offset`/`limit` (1-based lines) to read part of a single file. Output lines are numbered.".into()
    }
    fn schema(&self) -> Value {
        json!({"type": "object", "properties": {
            "paths": {"type": "array", "items": {"type": "string"}, "description": "Files, directories or glob patterns"},
            "offset": {"type": "integer", "description": "First line (1-based), single file only"},
            "limit": {"type": "integer", "description": "Number of lines, single file only"},
            "max_files": {"type": "integer", "description": "Maximum number of files (default 500)"},
            "respect_gitignore": {"type": "boolean", "description": "Skip files ignored by .gitignore (default true)"},
            "base64": {"type": "boolean", "description": "Return binary files as base64"}
        }, "required": ["paths"]})
    }
    async fn call(&self, args: Value, ctx: &ToolCallContext) -> Result<String, NodeError> {
        let mut paths = arg_list(&args, "paths");
        if paths.is_empty() {
            paths = arg_list(&args, "path");
        }
        if paths.is_empty() {
            return Err(NodeError::Message("paths is required".into()));
        }
        let max = arg_u64(&args, "max_files").unwrap_or(500) as usize;
        let (files, missing) = expand(
            &self.0,
            ctx,
            &paths,
            arg_bool(&args, "respect_gitignore", true),
            max,
        );
        let single = files.len() == 1;
        let offset = arg_u64(&args, "offset").unwrap_or(1).max(1) as usize;
        let limit = arg_u64(&args, "limit").map(|l| l as usize);
        let mut out = String::new();
        for f in &files {
            let bytes = std::fs::read(f).map_err(|e| io(e, f))?;
            if is_binary(&bytes) {
                if arg_bool(&args, "base64", false) {
                    let _ = writeln!(
                        out,
                        "=== {} (base64, {} bytes) ===\n{}",
                        f.display(),
                        bytes.len(),
                        base64::engine::general_purpose::STANDARD.encode(&bytes)
                    );
                } else {
                    let _ = writeln!(
                        out,
                        "=== {} ===\n[binary file: {} bytes]",
                        f.display(),
                        bytes.len()
                    );
                }
                continue;
            }
            let text = String::from_utf8_lossy(&bytes);
            let lines: Vec<&str> = text.lines().collect();
            let _ = writeln!(out, "=== {} ({} lines) ===", f.display(), lines.len());
            let (from, to) = if single {
                (
                    offset - 1,
                    limit
                        .map(|l| (offset - 1 + l).min(lines.len()))
                        .unwrap_or(lines.len()),
                )
            } else {
                (0, lines.len())
            };
            for (i, l) in lines.iter().enumerate().take(to).skip(from) {
                let _ = writeln!(out, "{:>6}\t{l}", i + 1);
            }
        }
        for m in missing {
            let _ = writeln!(out, "[not found] {m}");
        }
        if files.is_empty() && out.is_empty() {
            out.push_str("No file matched.");
        }
        Ok(self.0.truncate(out))
    }
}

// ------------------------------------------------------------------ WRITE

pub struct WriteTool(pub Base);

fn atomic_write(path: &Path, data: &[u8]) -> Result<(), NodeError> {
    let dir = path.parent().unwrap_or(Path::new("."));
    let tmp = dir.join(format!(
        ".{}.vf-tmp-{}",
        path.file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default(),
        std::process::id()
    ));
    std::fs::write(&tmp, data).map_err(|e| io(e, &tmp))?;
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        io(e, path)
    })
}

#[async_trait]
impl Tool for WriteTool {
    fn name(&self) -> String {
        "write".into()
    }
    fn description(&self) -> String {
        "Create or overwrite a file (or create a directory with kind=directory) inside the workspace. Intermediate directories are created. Use encoding=base64 for binary content.".into()
    }
    fn schema(&self) -> Value {
        json!({"type": "object", "properties": {
            "path": {"type": "string"},
            "content": {"type": "string"},
            "kind": {"type": "string", "enum": ["file", "directory"]},
            "create_dirs": {"type": "boolean", "description": "default true"},
            "overwrite": {"type": "boolean", "description": "default true"},
            "encoding": {"type": "string", "enum": ["utf8", "base64"]}
        }, "required": ["path"]})
    }
    async fn call(&self, args: Value, ctx: &ToolCallContext) -> Result<String, NodeError> {
        let path = self.0.resolve_write(ctx, &arg_str(&args, "path"))?;
        if arg_str(&args, "kind") == "directory" {
            std::fs::create_dir_all(&path).map_err(|e| io(e, &path))?;
            return Ok(format!("Directory created: {}", path.display()));
        }
        if path.exists() && !arg_bool(&args, "overwrite", true) {
            return Err(NodeError::Message(format!(
                "{} already exists",
                path.display()
            )));
        }
        if let Some(parent) = path.parent()
            && !parent.exists()
        {
            if !arg_bool(&args, "create_dirs", true) {
                return Err(NodeError::Message(format!(
                    "Directory {} does not exist",
                    parent.display()
                )));
            }
            std::fs::create_dir_all(parent).map_err(|e| io(e, parent))?;
        }
        let content = arg_str(&args, "content");
        let data = if arg_str(&args, "encoding") == "base64" {
            base64::engine::general_purpose::STANDARD
                .decode(content.trim())
                .map_err(|e| NodeError::Message(format!("Invalid base64: {e}")))?
        } else {
            content.into_bytes()
        };
        atomic_write(&path, &data)?;
        Ok(format!("Wrote {} bytes to {}", data.len(), path.display()))
    }
}

// ------------------------------------------------------------------ EDIT

pub struct EditTool(pub Base);

fn unified(path: &Path, old: &str, new: &str) -> String {
    let p = path.display().to_string();
    let d = similar::TextDiff::from_lines(old, new);
    let s = d
        .unified_diff()
        .context_radius(3)
        .header(&p, &p)
        .to_string();
    if s.is_empty() { "No change.".into() } else { s }
}

#[async_trait]
impl Tool for EditTool {
    fn name(&self) -> String {
        "edit".into()
    }
    fn description(&self) -> String {
        "Modify a file inside the workspace. op=replace (old_text → new_text, replace_all), insert (text before 1-based line), delete_lines (start..end inclusive), overwrite (content), rename (from → to). Returns a unified diff.".into()
    }
    fn schema(&self) -> Value {
        json!({"type": "object", "properties": {
            "op": {"type": "string", "enum": ["replace", "insert", "delete_lines", "overwrite", "rename"]},
            "path": {"type": "string"}, "old_text": {"type": "string"}, "new_text": {"type": "string"},
            "replace_all": {"type": "boolean"}, "line": {"type": "integer"}, "text": {"type": "string"},
            "start": {"type": "integer"}, "end": {"type": "integer"}, "content": {"type": "string"},
            "from": {"type": "string"}, "to": {"type": "string"}
        }, "required": ["op"]})
    }
    async fn call(&self, args: Value, ctx: &ToolCallContext) -> Result<String, NodeError> {
        let op = arg_str(&args, "op");
        if op == "rename" {
            let from = self.0.resolve_write(ctx, &arg_str(&args, "from"))?;
            let to = self.0.resolve_write(ctx, &arg_str(&args, "to"))?;
            if let Some(p) = to.parent() {
                std::fs::create_dir_all(p).map_err(|e| io(e, p))?;
            }
            std::fs::rename(&from, &to).map_err(|e| io(e, &from))?;
            return Ok(format!("Renamed {} to {}", from.display(), to.display()));
        }
        let path = self.0.resolve_write(ctx, &arg_str(&args, "path"))?;
        let old = if op == "overwrite" && !path.exists() {
            String::new()
        } else {
            std::fs::read_to_string(&path).map_err(|e| io(e, &path))?
        };
        let new = match op.as_str() {
            "replace" => {
                let from = arg_str(&args, "old_text");
                let to = arg_str(&args, "new_text");
                if from.is_empty() {
                    return Err(NodeError::Message("old_text is required".into()));
                }
                let n = old.matches(&from).count();
                if n == 0 {
                    return Err(NodeError::Message("old_text not found in the file".into()));
                }
                if n > 1 && !arg_bool(&args, "replace_all", false) {
                    return Err(NodeError::Message(format!(
                        "old_text found {n} times: add context or set replace_all"
                    )));
                }
                if arg_bool(&args, "replace_all", false) {
                    old.replace(&from, &to)
                } else {
                    old.replacen(&from, &to, 1)
                }
            }
            "insert" => {
                let line = arg_u64(&args, "line").unwrap_or(1).max(1) as usize;
                let mut lines: Vec<String> = old.lines().map(str::to_string).collect();
                let at = (line - 1).min(lines.len());
                for (i, l) in arg_str(&args, "text").lines().enumerate() {
                    lines.insert(at + i, l.to_string());
                }
                lines.join("\n")
                    + if old.ends_with('\n') || old.is_empty() {
                        "\n"
                    } else {
                        ""
                    }
            }
            "delete_lines" => {
                let start = arg_u64(&args, "start").unwrap_or(1).max(1) as usize;
                let end = arg_u64(&args, "end")
                    .map(|e| e as usize)
                    .unwrap_or(start)
                    .max(start);
                let lines: Vec<&str> = old.lines().collect();
                let kept: Vec<&str> = lines
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| *i + 1 < start || *i + 1 > end)
                    .map(|(_, l)| *l)
                    .collect();
                kept.join("\n") + if old.ends_with('\n') { "\n" } else { "" }
            }
            "overwrite" => arg_str(&args, "content"),
            other => return Err(NodeError::Message(format!("Unknown op {other}"))),
        };
        if let Some(p) = path.parent() {
            std::fs::create_dir_all(p).map_err(|e| io(e, p))?;
        }
        atomic_write(&path, new.as_bytes())?;
        Ok(self.0.truncate(unified(&path, &old, &new)))
    }
}

// ------------------------------------------------------------------ DELETE

pub struct DeleteTool(pub Base);

#[async_trait]
impl Tool for DeleteTool {
    fn name(&self) -> String {
        "delete".into()
    }
    fn description(&self) -> String {
        "Permanently delete files or directories inside the workspace. A non-empty directory needs recursive=true.".into()
    }
    fn schema(&self) -> Value {
        json!({"type": "object", "properties": {"paths": {"type": "array", "items": {"type": "string"}}, "recursive": {"type": "boolean"}}, "required": ["paths"]})
    }
    async fn call(&self, args: Value, ctx: &ToolCallContext) -> Result<String, NodeError> {
        let root = crate::normalize(&self.0.root(ctx));
        let mut deleted = Vec::new();
        for p in arg_list(&args, "paths") {
            let path = self.0.resolve_write(ctx, &p)?;
            if crate::normalize(&path) == root {
                return Err(NodeError::Message(
                    "The workspace root cannot be deleted".into(),
                ));
            }
            if path.is_dir() {
                if arg_bool(&args, "recursive", false) {
                    std::fs::remove_dir_all(&path).map_err(|e| io(e, &path))?;
                } else {
                    std::fs::remove_dir(&path).map_err(|_| {
                        NodeError::Message(format!(
                            "{} is a non-empty directory: set recursive=true",
                            path.display()
                        ))
                    })?;
                }
            } else {
                std::fs::remove_file(&path).map_err(|e| io(e, &path))?;
            }
            deleted.push(path.display().to_string());
        }
        Ok(format!("Deleted:\n{}", deleted.join("\n")))
    }
}

// ------------------------------------------------------------------ LS

pub struct LsTool(pub Base);

fn human(n: u64) -> String {
    const U: [&str; 5] = ["B", "K", "M", "G", "T"];
    let mut v = n as f64;
    let mut i = 0;
    while v >= 1024.0 && i < 4 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 {
        format!("{n}")
    } else if v < 10.0 {
        format!("{v:.1}{}", U[i])
    } else {
        format!("{v:.0}{}", U[i])
    }
}

fn mode_string(md: &std::fs::Metadata) -> String {
    let d = if md.is_dir() {
        'd'
    } else if md.file_type().is_symlink() {
        'l'
    } else {
        '-'
    };
    let ro = md.permissions().readonly();
    format!(
        "{d}r{}{}r{}{}r{}{}",
        if ro { '-' } else { 'w' },
        if md.is_dir() { 'x' } else { '-' },
        '-',
        if md.is_dir() { 'x' } else { '-' },
        '-',
        if md.is_dir() { 'x' } else { '-' }
    )
}

pub(crate) fn ls_text(
    dir: &Path,
    long: bool,
    all: bool,
    hum: bool,
    recursive: bool,
) -> Result<String, NodeError> {
    let mut out = String::new();
    let mut dirs = vec![dir.to_path_buf()];
    let mut first = true;
    while let Some(d) = dirs.pop() {
        if d.is_file() {
            let _ = writeln!(out, "{}", d.display());
            continue;
        }
        let mut entries: Vec<std::fs::DirEntry> = std::fs::read_dir(&d)
            .map_err(|e| io(e, &d))?
            .flatten()
            .collect();
        entries.sort_by_key(|e| e.file_name());
        if recursive {
            if !first {
                out.push('\n');
            }
            let _ = writeln!(out, "{}:", d.display());
        }
        first = false;
        let mut subdirs = Vec::new();
        for e in entries {
            let name = e.file_name().to_string_lossy().to_string();
            if !all && name.starts_with('.') {
                continue;
            }
            let md = e.metadata().map_err(|err| io(err, &e.path()))?;
            if md.is_dir() && recursive {
                subdirs.push(e.path());
            }
            let shown = if md.is_dir() {
                format!("{name}/")
            } else {
                name
            };
            if long {
                let size = if hum {
                    human(md.len())
                } else {
                    md.len().to_string()
                };
                let modified = md
                    .modified()
                    .ok()
                    .map(|t| {
                        chrono::DateTime::<chrono::Local>::from(t)
                            .format("%Y-%m-%d %H:%M")
                            .to_string()
                    })
                    .unwrap_or_default();
                let _ = writeln!(
                    out,
                    "{} {:>8} {} {}",
                    mode_string(&md),
                    size,
                    modified,
                    shown
                );
            } else {
                let _ = writeln!(out, "{shown}");
            }
        }
        subdirs.reverse();
        dirs.extend(subdirs);
    }
    Ok(out)
}

#[async_trait]
impl Tool for LsTool {
    fn name(&self) -> String {
        "ls".into()
    }
    fn description(&self) -> String {
        "List a directory like `ls`: long (-l), all (-a), human (-h), recursive (-R). `args` accepts a shell-style string such as \"-lh src\".".into()
    }
    fn schema(&self) -> Value {
        json!({"type": "object", "properties": {
            "path": {"type": "string"}, "long": {"type": "boolean"}, "all": {"type": "boolean"},
            "human": {"type": "boolean"}, "recursive": {"type": "boolean"}, "args": {"type": "string"}
        }})
    }
    async fn call(&self, args: Value, ctx: &ToolCallContext) -> Result<String, NodeError> {
        let (mut long, mut all, mut hum, mut rec) = (
            arg_bool(&args, "long", false),
            arg_bool(&args, "all", false),
            arg_bool(&args, "human", false),
            arg_bool(&args, "recursive", false),
        );
        let mut path = arg_str(&args, "path");
        for tok in arg_str(&args, "args").split_whitespace() {
            if let Some(flags) = tok.strip_prefix('-') {
                for f in flags.chars() {
                    match f {
                        'l' => long = true,
                        'a' | 'A' => all = true,
                        'h' => hum = true,
                        'R' => rec = true,
                        _ => {}
                    }
                }
            } else {
                path = tok.to_string();
            }
        }
        let dir = self.0.resolve(ctx, &path);
        Ok(self.0.truncate(ls_text(&dir, long, all, hum, rec)?))
    }
}

// ------------------------------------------------------------------ GREP

pub struct GrepTool(pub Base);

#[async_trait]
impl Tool for GrepTool {
    fn name(&self) -> String {
        "grep".into()
    }
    fn description(&self) -> String {
        "Search a regular expression in files (recursively, .gitignore aware) or in a given text (`input`), or filter the output of ls (`stdin_from: {tool: \"ls\", args: {...}}`). Options: ignore_case, fixed_strings, files_with_matches, context, glob.".into()
    }
    fn schema(&self) -> Value {
        json!({"type": "object", "properties": {
            "pattern": {"type": "string"}, "paths": {"type": "array", "items": {"type": "string"}},
            "ignore_case": {"type": "boolean"}, "recursive": {"type": "boolean"}, "fixed_strings": {"type": "boolean"},
            "line_number": {"type": "boolean"}, "files_with_matches": {"type": "boolean"}, "context": {"type": "integer"},
            "glob": {"type": "string"}, "input": {"type": "string"},
            "stdin_from": {"type": "object", "properties": {"tool": {"type": "string"}, "args": {"type": "object"}}}
        }, "required": ["pattern"]})
    }
    async fn call(&self, args: Value, ctx: &ToolCallContext) -> Result<String, NodeError> {
        let pattern = arg_str(&args, "pattern");
        let pat = if arg_bool(&args, "fixed_strings", false) {
            regex::escape(&pattern)
        } else {
            pattern.clone()
        };
        let re = regex::RegexBuilder::new(&pat)
            .case_insensitive(arg_bool(&args, "ignore_case", false))
            .build()
            .map_err(|e| NodeError::Message(format!("Invalid pattern: {e}")))?;
        let line_numbers = arg_bool(&args, "line_number", true);
        let context = arg_u64(&args, "context").unwrap_or(0) as usize;

        let filter_text = |text: &str, label: Option<&str>| -> String {
            let lines: Vec<&str> = text.lines().collect();
            let hits: Vec<usize> = lines
                .iter()
                .enumerate()
                .filter(|(_, l)| re.is_match(l))
                .map(|(i, _)| i)
                .collect();
            let mut keep = std::collections::BTreeSet::new();
            for h in &hits {
                for i in
                    h.saturating_sub(context)..=(h + context).min(lines.len().saturating_sub(1))
                {
                    keep.insert(i);
                }
            }
            let mut out = String::new();
            for i in keep {
                let prefix = match (label, line_numbers) {
                    (Some(l), true) => format!("{l}:{}:", i + 1),
                    (Some(l), false) => format!("{l}:"),
                    (None, true) => format!("{}:", i + 1),
                    (None, false) => String::new(),
                };
                let _ = writeln!(out, "{prefix}{}", lines[i]);
            }
            out
        };

        if let Some(input) = args.get("input").and_then(Value::as_str) {
            return Ok(self.0.truncate(filter_text(input, None)));
        }
        if let Some(src) = args.get("stdin_from") {
            let tool = arg_str(src, "tool");
            if tool != "ls" {
                return Err(NodeError::Message(format!(
                    "stdin_from only supports the ls tool, got {tool}"
                )));
            }
            let text = LsTool(self.0.clone())
                .call(src.get("args").cloned().unwrap_or(json!({})), ctx)
                .await?;
            return Ok(self.0.truncate(filter_text(&text, None)));
        }
        let mut paths = arg_list(&args, "paths");
        if paths.is_empty() {
            paths = vec![".".into()];
        }
        let glob = arg_str(&args, "glob");
        let glob_set = if glob.is_empty() {
            None
        } else {
            let mut b = GlobSetBuilder::new();
            b.add(Glob::new(&glob).map_err(|e| NodeError::Message(format!("Invalid glob: {e}")))?);
            b.build().ok()
        };
        let (files, _) = expand(&self.0, ctx, &paths, true, 100_000);
        let root = self.0.root(ctx);
        let mut out = String::new();
        for f in files {
            if let Some(g) = &glob_set
                && !f.file_name().is_some_and(|n| g.is_match(n))
                && !g.is_match(f.strip_prefix(&root).unwrap_or(&f))
            {
                continue;
            }
            let Ok(bytes) = std::fs::read(&f) else {
                continue;
            };
            if is_binary(&bytes) {
                continue;
            }
            let text = String::from_utf8_lossy(&bytes);
            let label = f.strip_prefix(&root).unwrap_or(&f).display().to_string();
            if arg_bool(&args, "files_with_matches", false) {
                if text.lines().any(|l| re.is_match(l)) {
                    let _ = writeln!(out, "{label}");
                }
            } else {
                out.push_str(&filter_text(&text, Some(&label)));
            }
            if out.len() > self.0.env.max_output * 2 {
                break;
            }
        }
        if out.is_empty() {
            out = "No matches found.".into();
        }
        Ok(self.0.truncate(out))
    }
}
