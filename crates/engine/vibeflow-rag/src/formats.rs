//! Files: text, Markdown, HTML, PDF, CSV, JSON, JSON Lines; those of Office are in `office`.

use crate::{
    OUTLINE, RagError, SourceFile, document, epub, fail, flag, html, office, read_path, text,
};
use serde_json::{Map, Value, json};
use vibeflow_node_api::Document;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    Text,
    Html,
    Pdf,
    Docx,
    Xlsx,
    Pptx,
    Csv,
    Json,
    JsonLines,
    Epub,
}

pub fn by_extension(name: &str) -> Option<Kind> {
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_lowercase())?;
    Some(match ext.as_str() {
        "pdf" => Kind::Pdf,
        "docx" => Kind::Docx,
        "xlsx" | "xlsm" => Kind::Xlsx,
        "pptx" => Kind::Pptx,
        "csv" => Kind::Csv,
        "json" => Kind::Json,
        "jsonl" | "ndjson" => Kind::JsonLines,
        "html" | "htm" => Kind::Html,
        "epub" => Kind::Epub,
        "txt" | "md" | "markdown" | "log" | "xml" | "yaml" | "yml" | "toml" | "ini" | "rst"
        | "tex" | "srt" | "sql" | "css" | "js" | "ts" | "jsx" | "tsx" | "py" | "rs" | "go"
        | "java" | "c" | "h" | "cpp" | "hpp" | "cs" | "php" | "rb" | "sh" | "ps1" => Kind::Text,
        _ => return None,
    })
}

pub fn kind(loader: &str, file: &str) -> Result<Kind, RagError> {
    Ok(match loader {
        "pdfFile" => Kind::Pdf,
        "docxFile" | "microsoftWord" => Kind::Docx,
        "epubFile" => Kind::Epub,
        "microsoftExcel" => Kind::Xlsx,
        "microsoftPowerpoint" => Kind::Pptx,
        "csvFile" => Kind::Csv,
        "jsonFile" => Kind::Json,
        "jsonlinesFile" => Kind::JsonLines,
        "textFile" => by_extension(file)
            .filter(|k| *k == Kind::Html)
            .unwrap_or(Kind::Text),
        _ => match by_extension(file) {
            Some(k) => k,
            None => return fail(format!("{file}: this type of file is not supported")),
        },
    })
}

/// Files of a folder of this computer. The other types of files are ignored.
pub fn folder(c: &Map<String, Value>) -> Result<Vec<Document>, RagError> {
    let path = text(c, "folderPath");
    if path.is_empty() || !std::path::Path::new(&path).is_dir() {
        return fail(format!("Folder not found: {path}"));
    }
    let depth = if flag(c, "recursive") { usize::MAX } else { 1 };
    let mut out = vec![];
    for e in walkdir::WalkDir::new(&path)
        .max_depth(depth)
        .sort_by_file_name()
        .into_iter()
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_file())
    {
        let Some(k) = by_extension(&e.file_name().to_string_lossy()) else {
            continue;
        };
        let mut docs = read(k, &read_path(e.path())?, c)?;
        for d in &mut docs {
            d.metadata
                .insert("source".into(), json!(e.path().display().to_string()));
        }
        out.extend(docs);
    }
    Ok(out)
}

/// Pages of a Notion workspace exported in Markdown, once the archive is opened.
pub fn notion(c: &Map<String, Value>) -> Result<Vec<Document>, RagError> {
    let path = text(c, "notionFolder");
    if path.is_empty() || !std::path::Path::new(&path).is_dir() {
        return fail(format!("Folder not found: {path}"));
    }
    let mut out = vec![];
    for e in walkdir::WalkDir::new(&path)
        .sort_by_file_name()
        .into_iter()
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_file())
        .filter(|e| e.path().extension().is_some_and(|x| x == "md"))
    {
        let f = read_path(e.path())?;
        // Notion adds the identifier of the page to its name.
        let name = f.name.trim_end_matches(".md");
        let title = match name.rsplit_once(' ') {
            Some((t, id)) if id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()) => t,
            _ => name,
        };
        out.push(document(
            utf8(&f)?,
            [
                ("source", json!(e.path().display().to_string())),
                ("title", json!(title)),
            ],
        ));
    }
    Ok(out)
}

fn utf8(f: &SourceFile) -> Result<String, RagError> {
    let d = f.data.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&f.data);
    if d.contains(&0) {
        return fail(format!("{} is not a text file", f.name));
    }
    // Older Windows files are not in UTF-8: their accents are those of Latin-1.
    Ok(match std::str::from_utf8(d) {
        Ok(s) => s.to_string(),
        Err(_) => d.iter().map(|b| *b as char).collect(),
    })
}

pub fn read(kind: Kind, f: &SourceFile, c: &Map<String, Value>) -> Result<Vec<Document>, RagError> {
    let source = || json!(f.name);
    let one = |t: String| vec![document(t, [("source", source())])];
    let bad = |e: &dyn std::fmt::Display| RagError(format!("{}: {e}", f.name));
    Ok(match kind {
        Kind::Text => one(utf8(f)?),
        Kind::Html => {
            let p = html::plain(&utf8(f)?)?;
            vec![document(
                p.text,
                [("source", source()), ("title", json!(p.title))],
            )]
        }
        Kind::Pdf => pdf(f, c)?,
        Kind::Docx => one(office::docx(f)?),
        Kind::Xlsx => office::xlsx(f, c)?,
        Kind::Pptx => office::pptx(f, c)?,
        Kind::Epub => epub::read(f, c)?,
        Kind::Csv => rows(f, &text(c, "columnName"))?,
        Kind::Json => {
            let v: Value = serde_json::from_str(&utf8(f)?).map_err(|e| bad(&e))?;
            if flag(c, "separateByObject") {
                let Some(a) = v.as_array() else {
                    return Err(bad(&"a JSON array is expected"));
                };
                a.iter()
                    .flat_map(|x| one(serde_json::to_string_pretty(x).unwrap_or_default()))
                    .collect()
            } else {
                let pointers = text(c, "pointersName");
                let names: Vec<&str> = pointers
                    .split(',')
                    .map(|p| p.trim().trim_start_matches('/'))
                    .filter(|p| !p.is_empty())
                    .collect();
                let mut found = vec![];
                strings(&v, &names, names.is_empty(), &mut found);
                found.into_iter().flat_map(one).collect()
            }
        }
        Kind::JsonLines => {
            let pointer = text(c, "pointerName");
            let pointer = pointer.trim_start_matches('/');
            let mut out = vec![];
            for (i, l) in utf8(f)?.lines().enumerate() {
                if l.trim().is_empty() {
                    continue;
                }
                let v: Value =
                    serde_json::from_str(l).map_err(|e| bad(&format!("line {}: {e}", i + 1)))?;
                let v = match pointer {
                    "" => v,
                    p => v.pointer(&format!("/{p}")).cloned().unwrap_or_default(),
                };
                let t = match v {
                    Value::Null => continue,
                    Value::String(s) => s,
                    v => v.to_string(),
                };
                out.push(document(t, [("source", source()), ("line", json!(i + 1))]));
            }
            out
        }
    })
}

/// Every text of the file, or those below the chosen keys.
fn strings(v: &Value, names: &[&str], inside: bool, out: &mut Vec<String>) {
    match v {
        Value::String(s) if inside => out.push(s.clone()),
        Value::Array(a) => a.iter().for_each(|x| strings(x, names, inside, out)),
        Value::Object(m) => m
            .iter()
            .for_each(|(k, x)| strings(x, names, inside || names.contains(&k.as_str()), out)),
        _ => {}
    }
}

fn rows(f: &SourceFile, column: &str) -> Result<Vec<Document>, RagError> {
    let t = utf8(f)?;
    let first = t.lines().next().unwrap_or("");
    let count = |c: char| first.matches(c).count();
    let delimiter = if count(';') > count(',') {
        b';'
    } else if count('\t') > count(',') {
        b'\t'
    } else {
        b','
    };
    let bad = |e: csv::Error| RagError(format!("{}: {e}", f.name));
    let mut r = csv::ReaderBuilder::new()
        .delimiter(delimiter)
        .flexible(true)
        .from_reader(t.as_bytes());
    let head = r.headers().map_err(bad)?.clone();
    let at = match column {
        "" => None,
        c => Some(
            head.iter()
                .position(|h| h.trim() == c)
                .ok_or_else(|| RagError(format!("{}: the column {c} does not exist", f.name)))?,
        ),
    };
    let mut out = vec![];
    for (i, row) in r.records().enumerate() {
        let row = row.map_err(bad)?;
        let t = match at {
            Some(n) => row.get(n).unwrap_or("").to_string(),
            None => head
                .iter()
                .zip(row.iter())
                .map(|(h, v)| format!("{}: {}", h.trim(), v.trim()))
                .collect::<Vec<_>>()
                .join("\n"),
        };
        out.push(document(
            t,
            [("source", json!(f.name)), ("line", json!(i + 1))],
        ));
    }
    Ok(out)
}

fn pdf(f: &SourceFile, c: &Map<String, Value>) -> Result<Vec<Document>, RagError> {
    let pages = pdf_extract::extract_text_from_mem_by_pages(&f.data)
        .map_err(|e| RagError(format!("{}: {e}", f.name)))?;
    let scans = c.get(crate::IMAGES).and_then(Value::as_u64).unwrap_or(0) as usize;
    if pages.iter().all(|p| p.trim().is_empty()) && scans == 0 {
        return fail(format!(
            "{} holds no text: a scanned document is read by a model that reads images, in a Document Store or in a chat",
            f.name
        ));
    }
    let pictures = if scans > 0 {
        pictures(f, &pages, scans, flag(c, crate::ALL_PAGES))?
    } else {
        vec![]
    };
    let info = json!({"totalPages": pages.len()});
    if pictures.is_empty() && (text(c, "usage") == "perFile" || text(c, "pdfUsage") == "perFile") {
        let t = html::tidy(&pages.join("\n\n"));
        return Ok(vec![document(
            t,
            [("source", json!(f.name)), ("pdf", info)],
        )]);
    }
    let outline = if flag(c, OUTLINE) {
        bookmarks(&f.data)
    } else {
        vec![]
    };
    Ok(pages
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let meta = [
                ("source", json!(f.name)),
                ("pdf", info.clone()),
                ("loc", json!({"pageNumber": i + 1})),
            ];
            let mut d = document(html::tidy(p), meta);
            let here: Vec<Value> = outline
                .iter()
                .filter(|b| b.0 == i + 1)
                .map(|b| json!([b.1, b.2]))
                .collect();
            if !here.is_empty() {
                d.metadata.insert(OUTLINE.into(), json!(here));
            }
            if let Some(Some(p)) = pictures.get(i) {
                d.metadata.insert(crate::IMAGES.into(), json!([p]));
            }
            d
        })
        .collect())
}

/// Pictures of the pages without text, or of every page, in base64 JPEG; `None` for the others
/// and for the blank pages.
fn pictures(
    f: &SourceFile,
    pages: &[String],
    max: usize,
    all: bool,
) -> Result<Vec<Option<String>>, RagError> {
    use base64::Engine;
    let wanted: Vec<usize> = (0..pages.len())
        .filter(|&i| all || pages[i].trim().is_empty())
        .collect();
    if wanted.is_empty() {
        return Ok(vec![]);
    }
    if wanted.len() > max {
        let n = wanted.len();
        return fail(if all {
            format!(
                "{}: {n} pages; at most {max} pages can be given as pictures here",
                f.name
            )
        } else {
            format!(
                "{}: {n} pages have no text; at most {max} scanned pages can be read here",
                f.name
            )
        });
    }
    let doc = crate::render::Pages::open(f.data.clone())
        .map_err(|e| RagError(format!("{}: {e}", f.name)))?;
    let b64 = base64::engine::general_purpose::STANDARD;
    let mut out = vec![None; pages.len()];
    for i in wanted {
        out[i] = doc.draw(i).map(|p| b64.encode(p));
    }
    if out.iter().all(Option::is_none) && pages.iter().all(|p| p.trim().is_empty()) {
        return fail(format!("{} holds neither text nor pictures", f.name));
    }
    Ok(out)
}

/// Bookmarks of a PDF: `(page, level, title)`. A file without usable bookmarks has none.
fn bookmarks(data: &[u8]) -> Vec<(usize, usize, String)> {
    use lopdf::Outline;
    use std::collections::HashMap;
    type Pages = HashMap<lopdf::ObjectId, u32>;
    fn walk(list: &[Outline], level: usize, pages: &Pages, out: &mut Vec<(usize, usize, String)>) {
        for o in list {
            match o {
                Outline::SubOutlines(l) => walk(l, level + 1, pages, out),
                Outline::Destination(d) => {
                    let page = d.page().ok().and_then(|p| p.as_reference().ok());
                    let title = d
                        .title()
                        .ok()
                        .and_then(|t| lopdf::decode_text_string(t).ok());
                    if let (Some(p), Some(t)) = (page.and_then(|p| pages.get(&p)), title) {
                        out.push((*p as usize, level, t.trim().to_string()));
                    }
                }
            }
        }
    }
    let mut out = vec![];
    if let Ok(doc) = lopdf::Document::load_mem(data)
        && let Ok(Some(list)) = doc.get_outlines(None, None, &mut Default::default())
    {
        let pages = doc.get_pages().into_iter().map(|(n, id)| (id, n)).collect();
        walk(&list, 1, &pages, &mut out);
    }
    out
}
