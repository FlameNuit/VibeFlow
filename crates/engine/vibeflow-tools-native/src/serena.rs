//! Serena node, built in: reads and changes the code by symbols. Same actions as the original MCP
//! server; the symbols come from the text of the files, without a language server.

use crate::symbols::{Symbol, is_code, mask, symbols, uses};
use crate::{Base, ToolEnv, arg_bool, arg_str, arg_u64, normalize, truncate};
use regex::RegexBuilder;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use vibeflow_node_api::NodeError;
use vibeflow_node_api::runtime::{Tool, ToolCallContext};

pub const SERENA: &str = "serenaMCP";

const TOOLS: &[(&str, &str)] = &[
    ("list_dir", "List the files and folders of a folder"),
    ("find_file", "Find files from a mask, such as *.rs"),
    ("search_for_pattern", "Search a regular expression in the files of the project"),
    ("read_file", "Read a file, or some of its lines"),
    ("get_symbols_overview", "List the symbols of a file: types, functions, methods"),
    ("find_symbol", "Find symbols by name (method) or path (Type/method), with their code if wanted"),
    ("find_referencing_symbols", "Find the symbols whose code uses a name"),
    ("replace_symbol_body", "Replace the whole definition of a symbol"),
    ("insert_after_symbol", "Insert code after a symbol"),
    ("insert_before_symbol", "Insert code before a symbol"),
    ("rename_symbol", "Rename a name everywhere in the code of the project, out of comments and strings. Every symbol with this name is renamed."),
    ("replace_content", "Replace a text or a regular expression in a file"),
    ("create_text_file", "Create a file, or replace its content"),
    ("write_memory", "Keep a note about the project for later"),
    ("read_memory", "Read a note about the project"),
    ("list_memories", "List the notes about the project"),
    ("delete_memory", "Delete a note about the project"),
];

/// Larger files are data rather than code.
const MAX_FILE: u64 = 2 * 1024 * 1024;

struct CodeTool {
    name: &'static str,
    about: &'static str,
    base: Base,
    /// Folder chosen on the node.
    project: Option<PathBuf>,
}

pub(crate) fn tools(project: &str, env: &ToolEnv) -> Vec<Arc<dyn Tool>> {
    let project = Some(project.trim()).filter(|p| !p.is_empty()).map(PathBuf::from);
    TOOLS
        .iter()
        .map(|&(name, about)| {
            Arc::new(CodeTool {
                name,
                about,
                base: Base {
                    env: Arc::new(env.clone()),
                    configured_root: None,
                },
                project: project.clone(),
            }) as Arc<dyn Tool>
        })
        .collect()
}

struct Place {
    root: PathBuf,
    file: PathBuf,
}

impl Place {
    fn short(&self, p: &Path) -> String {
        let p = p.strip_prefix(&self.root).unwrap_or(p);
        p.to_string_lossy().replace('\\', "/")
    }
    fn files(&self) -> impl Iterator<Item = PathBuf> {
        ignore::WalkBuilder::new(&self.file)
            .require_git(false)
            .build()
            .flatten()
            .filter(|e| e.file_type().is_some_and(|t| t.is_file()))
            .filter(|e| e.metadata().is_ok_and(|m| m.len() <= MAX_FILE))
            .map(|e| e.into_path())
    }
}

fn read(p: &Path) -> Result<String, String> {
    std::fs::read_to_string(p).map_err(|e| format!("{}: {e}", p.display()))
}

fn write(p: &Path, text: &str) -> Result<(), String> {
    if let Some(d) = p.parent() {
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    std::fs::write(p, text).map_err(|e| format!("{}: {e}", p.display()))
}

fn line_of(text: &str, at: usize) -> usize {
    text[..at].matches('\n').count() + 1
}

/// `method`, `Type/method` or `/Type` for a symbol without container.
fn matches(s: &Symbol, wanted: &str, part: bool) -> bool {
    if let Some(exact) = wanted.strip_prefix('/') {
        return s.path == exact;
    }
    let (front, last) = wanted.rsplit_once('/').map_or(("", wanted), |(a, b)| (a, b));
    let named = if part { s.name.contains(last) } else { s.name == last };
    let parent = s.path.strip_suffix(&s.name).unwrap_or("").trim_end_matches('/');
    // A method of Rust is in `impl Trait for Type`.
    named && (front.is_empty() || parent.ends_with(front) || !uses(parent, front).is_empty())
}

fn describe(text: &str, file: &str, s: &Symbol, body: bool) -> Value {
    let mut v = json!({"name_path": s.path, "kind": s.kind, "relative_path": file, "start_line": line_of(text, s.range.start), "end_line": line_of(text, s.range.end)});
    if body {
        v["body"] = json!(text[s.range.clone()]);
    }
    v
}

impl CodeTool {
    fn place(&self, args: &Value, ctx: &ToolCallContext) -> Result<Place, String> {
        let mut ctx = ctx.clone();
        if let Some(p) = &self.project {
            ctx.project_dir = Some(p.clone());
        }
        let root = self.base.root(&ctx);
        let given = arg_str(args, "relative_path");
        let given = if given.trim().is_empty() { "." } else { given.trim() };
        let file = self.base.resolve_write(&ctx, given).map_err(|e| e.to_string())?;
        Ok(Place {
            root: normalize(&root),
            file,
        })
    }

    /// The only symbol with this name in a file.
    fn one(&self, text: &str, file: &Path, wanted: &str) -> Result<Symbol, String> {
        let name = file.to_string_lossy();
        if !is_code(&name) {
            return Err(format!("The symbols of {name} are not known: use replace_content"));
        }
        let mut found: Vec<Symbol> = symbols(text, &name)
            .into_iter()
            .filter(|s| matches(s, wanted, false))
            .collect();
        match found.len() {
            0 => Err(format!("No symbol {wanted} in this file: see get_symbols_overview")),
            1 => Ok(found.remove(0)),
            _ => {
                let all: Vec<&str> = found.iter().map(|s| s.path.as_str()).collect();
                Err(format!("Several symbols match {wanted}: {}", all.join(", ")))
            }
        }
    }

    fn run(&self, args: &Value, ctx: &ToolCallContext) -> Result<String, String> {
        let at = self.place(args, ctx)?;
        let first = |keys: &[&str]| {
            let all = keys.iter().map(|k| arg_str(args, k));
            all.into_iter().find(|v| !v.is_empty()).unwrap_or_default()
        };
        let need = |keys: &[&str]| {
            let v = first(keys);
            if v.is_empty() {
                Err(format!("{} is required", keys[0]))
            } else {
                Ok(v)
            }
        };
        let path = || need(&["name_path", "name_path_pattern"]);
        Ok(match self.name {
            "list_dir" => {
                let depth = if arg_bool(args, "recursive", false) { None } else { Some(1) };
                let mut all: Vec<String> = ignore::WalkBuilder::new(&at.file)
                    .require_git(false)
                    .max_depth(depth)
                    .build()
                    .flatten()
                    .skip(1)
                    .map(|e| {
                        let end = if e.path().is_dir() { "/" } else { "" };
                        at.short(e.path()) + end
                    })
                    .collect();
                all.sort();
                all.join("\n")
            }
            "find_file" => {
                let glob = globset::Glob::new(&need(&["file_mask"])?)
                    .map_err(|e| e.to_string())?
                    .compile_matcher();
                let fits = |p: &PathBuf| p.file_name().is_some_and(|n| glob.is_match(n)) || glob.is_match(at.short(p));
                let all: Vec<String> = at.files().filter(fits).map(|p| at.short(&p)).collect();
                all.join("\n")
            }
            "search_for_pattern" => {
                let re = RegexBuilder::new(&need(&["substring_pattern", "pattern"])?)
                    .multi_line(true)
                    .dot_matches_new_line(true)
                    .build()
                    .map_err(|e| e.to_string())?;
                let glob = match arg_str(args, "paths_include_glob") {
                    g if g.is_empty() => None,
                    g => Some(globset::Glob::new(&g).map_err(|e| e.to_string())?.compile_matcher()),
                };
                let n = |k: &str| arg_u64(args, k).unwrap_or(0).min(20) as usize;
                let (before, after) = (n("context_lines_before"), n("context_lines_after"));
                let mut out = vec![];
                for f in at.files() {
                    let short = at.short(&f);
                    if glob.as_ref().is_some_and(|g| !g.is_match(&short)) {
                        continue;
                    }
                    let Ok(text) = std::fs::read_to_string(&f) else {
                        continue;
                    };
                    let lines: Vec<&str> = text.lines().collect();
                    for m in re.find_iter(&text).filter(|m| !m.is_empty()) {
                        let from = line_of(&text, m.start()).saturating_sub(1 + before);
                        let to = (line_of(&text, m.end() - 1) + after).min(lines.len());
                        for (i, l) in lines.iter().enumerate().take(to).skip(from) {
                            out.push(format!("{short}:{}: {l}", i + 1));
                        }
                        if out.len() > 2000 {
                            return Err("Too many results: give a more precise pattern".into());
                        }
                    }
                }
                out.dedup();
                out.join("\n")
            }
            "read_file" => {
                let text = read(&at.file)?;
                let from = arg_u64(args, "start_line").unwrap_or(0) as usize;
                let to = arg_u64(args, "end_line").map_or(usize::MAX, |n| n as usize + 1);
                let lines = text.lines().take(to).skip(from);
                lines.collect::<Vec<_>>().join("\n")
            }
            "get_symbols_overview" => {
                let (text, file) = (read(&at.file)?, at.short(&at.file));
                let all: Vec<Value> = symbols(&text, &file)
                    .iter()
                    .map(|s| describe(&text, &file, s, false))
                    .collect();
                json!(all).to_string()
            }
            "find_symbol" => {
                let wanted = path()?;
                let (body, part) = (arg_bool(args, "include_body", false), arg_bool(args, "substring_matching", false));
                let depth = arg_u64(args, "depth").unwrap_or(0) as usize;
                let mut out = vec![];
                for f in at.files() {
                    let short = at.short(&f);
                    let Some(text) = Some(&f).filter(|_| is_code(&short)).and_then(|f| read(f).ok()) else {
                        continue;
                    };
                    let all = symbols(&text, &short);
                    for s in all.iter().filter(|s| matches(s, &wanted, part)) {
                        let mut v = describe(&text, &short, s, body);
                        let level = s.path.matches('/').count();
                        let inside: Vec<Value> = all
                            .iter()
                            .filter(|c| c.path != s.path && s.range.start <= c.range.start && c.range.end <= s.range.end)
                            .filter(|c| c.path.matches('/').count() <= level + depth)
                            .map(|c| describe(&text, &short, c, false))
                            .collect();
                        if !inside.is_empty() {
                            v["children"] = json!(inside);
                        }
                        out.push(v);
                    }
                    if out.len() > 200 {
                        break;
                    }
                }
                json!(out).to_string()
            }
            "find_referencing_symbols" => {
                let wanted = path()?;
                let name = wanted.rsplit('/').next().unwrap_or("").to_string();
                let everywhere = Place {
                    file: at.root.clone(),
                    root: at.root.clone(),
                };
                let mut out = vec![];
                for f in everywhere.files() {
                    let short = at.short(&f);
                    let Some(text) = Some(&f).filter(|_| is_code(&short)).and_then(|f| read(f).ok()) else {
                        continue;
                    };
                    let all = symbols(&text, &short);
                    for i in uses(&mask(&text, &short), &name) {
                        let inside = all.iter().rfind(|s| s.range.contains(&i));
                        let line = line_of(&text, i);
                        // Its own definition is not a use.
                        if inside.is_some_and(|s| s.name == name && line_of(&text, s.range.start) == line) {
                            continue;
                        }
                        out.push(json!({"relative_path": short, "line": line, "in": inside.map(|s| &s.path), "text": text.lines().nth(line - 1).unwrap_or("").trim()}));
                    }
                    if out.len() > 500 {
                        break;
                    }
                }
                json!(out).to_string()
            }
            "replace_symbol_body" | "insert_after_symbol" | "insert_before_symbol" => {
                let mut text = read(&at.file)?;
                let s = self.one(&text, &at.file, &path()?)?;
                let body = need(&["body"])?;
                match self.name {
                    "replace_symbol_body" => {
                        // The code may come without the margin of its first line.
                        let old = &text[s.range.clone()];
                        let margin = &old[..old.len() - old.trim_start().len()];
                        let bare = !body.starts_with([' ', '\t']);
                        let new = if bare { format!("{margin}{body}") } else { body };
                        text.replace_range(s.range, new.trim_end());
                    }
                    "insert_after_symbol" => {
                        text.insert_str(s.range.end, &format!("\n\n{}", body.trim_matches('\n')));
                    }
                    _ => text.insert_str(s.range.start, &format!("{}\n\n", body.trim_matches('\n'))),
                }
                write(&at.file, &text)?;
                format!("{} is changed", at.short(&at.file))
            }
            "rename_symbol" => {
                let (wanted, new) = (path()?, need(&["new_name"])?);
                let old = wanted.rsplit('/').next().unwrap_or("").to_string();
                let fits = |n: &str| !n.is_empty() && n.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '$');
                if !fits(&new) || !fits(&old) {
                    return Err("A name only has letters, digits and _".into());
                }
                let everywhere = Place {
                    file: at.root.clone(),
                    root: at.root.clone(),
                };
                let mut done = vec![];
                for f in everywhere.files() {
                    let short = at.short(&f);
                    let Some(mut text) = Some(&f).filter(|_| is_code(&short)).and_then(|f| read(f).ok()) else {
                        continue;
                    };
                    let all = uses(&mask(&text, &short), &old);
                    for i in all.iter().rev() {
                        text.replace_range(*i..i + old.len(), &new);
                    }
                    if !all.is_empty() {
                        write(&f, &text)?;
                        done.push(format!("{short}: {}", all.len()));
                    }
                }
                if done.is_empty() {
                    return Err(format!("{old} is not used in the project"));
                }
                format!("Renamed to {new}:\n{}", done.join("\n"))
            }
            "replace_content" => {
                let text = read(&at.file)?;
                let (needle, new) = (need(&["needle", "regex"])?, arg_str(args, "repl"));
                let literal = arg_str(args, "mode") != "regex" && arg_str(args, "regex").is_empty();
                let pattern = if literal { regex::escape(&needle) } else { needle };
                let re = RegexBuilder::new(&pattern)
                    .multi_line(true)
                    .dot_matches_new_line(true)
                    .build()
                    .map_err(|e| e.to_string())?;
                let n = re.find_iter(&text).count();
                if n == 0 {
                    return Err("This text is not in the file".into());
                }
                if n > 1 && !arg_bool(args, "allow_multiple_occurrences", false) {
                    return Err(format!("This text is {n} times in the file: give a longer one, or allow_multiple_occurrences"));
                }
                let changed = if literal {
                    re.replace_all(&text, regex::NoExpand(&new))
                } else {
                    re.replace_all(&text, new.as_str())
                };
                write(&at.file, &changed)?;
                format!("{n} replaced in {}", at.short(&at.file))
            }
            "create_text_file" => {
                if at.file == at.root {
                    return Err("relative_path is required".into());
                }
                write(&at.file, &arg_str(args, "content"))?;
                format!("{} is written", at.short(&at.file))
            }
            memory => {
                // The folder of the original program: its notes stay readable.
                let folder = at.root.join(".serena").join("memories");
                if memory == "list_memories" {
                    let all = std::fs::read_dir(&folder).into_iter().flatten().flatten();
                    let mut all: Vec<String> = all
                        .filter_map(|e| Some(e.file_name().to_str()?.strip_suffix(".md")?.to_string()))
                        .collect();
                    all.sort();
                    return Ok(json!(all).to_string());
                }
                let name = need(&["memory_name", "memory_file_name"])?;
                let name = name.trim_end_matches(".md");
                if !name.chars().all(|c| c.is_alphanumeric() || "_- ".contains(c)) {
                    return Err("The name of a note only has letters, digits, _ and -".into());
                }
                let file = folder.join(format!("{name}.md"));
                match memory {
                    "write_memory" => {
                        write(&file, &arg_str(args, "content"))?;
                        format!("The note {name} is kept")
                    }
                    "read_memory" => read(&file).map_err(|_| format!("There is no note {name}"))?,
                    _ => {
                        std::fs::remove_file(&file).map_err(|_| format!("There is no note {name}"))?;
                        format!("The note {name} is deleted")
                    }
                }
            }
        })
    }
}

fn schema(name: &str) -> Value {
    let t = |about: &str| json!({"type": "string", "description": about});
    let n = |about: &str| json!({"type": "integer", "description": about});
    let b = |about: &str| json!({"type": "boolean", "description": about});
    let file = t("File, from the root of the project");
    let folder = t("Folder or file, from the root of the project. Default: everything");
    let symbol = t("Name, or path such as Type/method");
    let (props, required) = match name {
        "list_dir" => (json!({"relative_path": folder, "recursive": b("Also what the folders contain")}), json!([])),
        "find_file" => (json!({"file_mask": t("Such as *.rs"), "relative_path": folder}), json!(["file_mask"])),
        "search_for_pattern" => (
            json!({"substring_pattern": t("Regular expression"), "relative_path": folder, "paths_include_glob": t("Such as src/**/*.ts"), "context_lines_before": n("Lines shown before"), "context_lines_after": n("Lines shown after")}),
            json!(["substring_pattern"]),
        ),
        "read_file" => (
            json!({"relative_path": file, "start_line": n("First line, from 0"), "end_line": n("Last line, included")}),
            json!(["relative_path"]),
        ),
        "get_symbols_overview" => (json!({"relative_path": file}), json!(["relative_path"])),
        "find_symbol" => (
            json!({"name_path": symbol, "relative_path": folder, "include_body": b("With the code"), "depth": n("Levels of the symbols it contains"), "substring_matching": b("The name may be a part of the symbol's")}),
            json!(["name_path"]),
        ),
        "find_referencing_symbols" => (json!({"name_path": symbol}), json!(["name_path"])),
        "replace_symbol_body" | "insert_after_symbol" | "insert_before_symbol" => (
            json!({"name_path": symbol, "relative_path": file, "body": t("Code, with its margin")}),
            json!(["name_path", "relative_path", "body"]),
        ),
        "rename_symbol" => (json!({"name_path": symbol, "new_name": t("New name")}), json!(["name_path", "new_name"])),
        "replace_content" => (
            json!({"relative_path": file, "needle": t("Text to replace"), "repl": t("New text; $1 is a group of the regular expression"), "mode": {"type": "string", "enum": ["literal", "regex"]}, "allow_multiple_occurrences": b("Replace all of them")}),
            json!(["relative_path", "needle", "repl"]),
        ),
        "create_text_file" => (
            json!({"relative_path": file, "content": t("Whole content")}),
            json!(["relative_path", "content"]),
        ),
        "write_memory" => (
            json!({"memory_name": t("Name of the note"), "content": t("Text, in Markdown")}),
            json!(["memory_name", "content"]),
        ),
        "read_memory" | "delete_memory" => (json!({"memory_name": t("Name of the note")}), json!(["memory_name"])),
        _ => (json!({}), json!([])),
    };
    json!({"type": "object", "properties": props, "required": required})
}

#[async_trait::async_trait]
impl Tool for CodeTool {
    fn name(&self) -> String {
        self.name.into()
    }
    fn description(&self) -> String {
        self.about.into()
    }
    fn schema(&self) -> Value {
        schema(self.name)
    }
    async fn call(&self, args: Value, ctx: &ToolCallContext) -> Result<String, NodeError> {
        let me = CodeTool {
            name: self.name,
            about: self.about,
            base: self.base.clone(),
            project: self.project.clone(),
        };
        let ctx = ctx.clone();
        let done = tokio::task::spawn_blocking(move || me.run(&args, &ctx)).await;
        let text = done
            .map_err(|e| NodeError::Message(e.to_string()))?
            .map_err(NodeError::Message)?;
        Ok(truncate(text, self.base.env.max_output))
    }
}
