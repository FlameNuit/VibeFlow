//! Office documents: DOCX, XLSX workbooks and PPTX presentations.

use crate::{MAX_BYTES, OUTLINE, RagError, SourceFile, document, fail, flag, html};
use calamine::{CellErrorType, DataRef, ExcelDateTime, Reader, SheetType, Xlsx};
use quick_xml::events::{BytesStart, Event};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::{Cursor, Read};
use vibeflow_node_api::Document;

/// Asks for each sheet of a workbook as one Markdown table, instead of one document per row.
pub const TABLE: &str = "__table";
/// Size of a document once decompressed: a small file can hide a huge one.
const MAX_SIZE: u64 = 150 * 1024 * 1024;
const MAX_CELLS: usize = 1_000_000;

pub type Zip<'a> = zip::ZipArchive<Cursor<&'a [u8]>>;

pub fn bad(f: &SourceFile, e: impl std::fmt::Display) -> RagError {
    RagError(format!("{}: {e}", f.name))
}

/// Opens a document and really measures its parts, the sizes it announces being those of its author.
pub fn open<'a>(f: &'a SourceFile, kind: &str) -> Result<Zip<'a>, RagError> {
    if f.data.starts_with(&[0xd0, 0xcf, 0x11, 0xe0]) {
        return Err(bad(
            f,
            format!(
                "this document has a password or the old format of Office: save it as {kind}, without a password"
            ),
        ));
    }
    let wrong = |_| bad(f, format!("this is not a {kind} document"));
    let mut zip = zip::ZipArchive::new(Cursor::new(f.data.as_slice())).map_err(wrong)?;
    let mut left = MAX_SIZE;
    for i in 0..zip.len() {
        let part = zip.by_index(i).map_err(wrong)?;
        let read =
            std::io::copy(&mut part.take(left + 1), &mut std::io::sink()).map_err(|e| bad(f, e))?;
        if read > left {
            return Err(bad(f, "this document is too large once decompressed"));
        }
        left -= read;
    }
    Ok(zip)
}

/// XML of a part; `None` when it does not exist.
pub fn part(zip: &mut Zip, name: &str) -> Option<String> {
    let mut xml = String::new();
    let p = zip.by_name(name).ok()?;
    p.take(MAX_SIZE).read_to_string(&mut xml).ok()?;
    Some(xml)
}

pub fn attribute(e: &BytesStart, name: &str) -> Option<String> {
    e.attributes()
        .flatten()
        .find(|a| a.key.as_ref() == name || a.key.local_name().as_ref() == name)
        .map(|a| a.value.to_string())
}

/// Character written as `&amp;` or `&#233;`.
pub fn reference(g: &quick_xml::events::BytesRef, line: &mut String) {
    match g.resolve_char_ref().ok().flatten() {
        Some(c) => line.push(c),
        None => line.push_str(quick_xml::escape::resolve_predefined_entity(g).unwrap_or("")),
    }
}

// ------------------------------------------------------------------ text documents

/// Text of the paragraphs; the headings keep their level as in Markdown.
pub fn docx(f: &SourceFile) -> Result<String, RagError> {
    let mut zip = open(f, "DOCX")?;
    let xml =
        part(&mut zip, "word/document.xml").ok_or_else(|| bad(f, "this is not a DOCX document"))?;
    let mut r = quick_xml::Reader::from_str(&xml);
    let (mut out, mut line, mut level, mut in_text) = (String::new(), String::new(), 0, false);
    loop {
        match r.read_event().map_err(|e| bad(f, e))? {
            Event::Start(e) if e.local_name().as_ref() == "t" => in_text = true,
            Event::Start(e) | Event::Empty(e) => match e.local_name().as_ref() {
                "pStyle" => {
                    let style = attribute(&e, "val").unwrap_or_default().to_lowercase();
                    // The name follows the language of Word: Heading1, Titre1, berschrift1…
                    if let Some(n) = style.chars().last().and_then(|c| c.to_digit(10))
                        && ["heading", "titre", "berschrift", "ttulo"]
                            .iter()
                            .any(|h| style.contains(h))
                    {
                        level = n as usize;
                    }
                }
                "tab" => line.push('\t'),
                "br" | "cr" => line.push('\n'),
                _ => {}
            },
            Event::Text(t) if in_text => line.push_str(&t),
            Event::GeneralRef(g) if in_text => reference(&g, &mut line),
            Event::End(e) => match e.local_name().as_ref() {
                "t" => in_text = false,
                "p" => {
                    if level > 0 && !line.trim().is_empty() {
                        out.push_str(&"#".repeat(level.min(6)));
                        out.push(' ');
                    }
                    out.push_str(&line);
                    out.push_str("\n\n");
                    line.clear();
                    level = 0;
                }
                _ => {}
            },
            Event::Eof => break,
            _ => {}
        }
    }
    Ok(html::tidy(&out))
}

// ------------------------------------------------------------------ presentations

/// Text of a slide, and its title.
fn slide(xml: &str) -> Result<(String, String), quick_xml::Error> {
    let mut r = quick_xml::Reader::from_str(xml);
    let (mut out, mut line, mut title) = (String::new(), String::new(), String::new());
    // Place of the shape that is read, and cells of the row of a table.
    let (mut place, mut in_text) = (String::new(), false);
    let (mut cells, mut cell): (Option<Vec<String>>, String) = (None, String::new());
    loop {
        match r.read_event()? {
            // Same content again, for the older programs.
            Event::Start(e) if e.local_name().as_ref() == "Fallback" => {
                r.read_to_end(e.name())?;
            }
            Event::Start(e) if e.local_name().as_ref() == "t" => in_text = true,
            Event::Start(e) | Event::Empty(e) => match e.local_name().as_ref() {
                "sp" | "graphicFrame" => place.clear(),
                "ph" => place = attribute(&e, "type").unwrap_or_default(),
                "tr" => cells = Some(vec![]),
                "tab" => line.push('\t'),
                "br" => line.push('\n'),
                _ => {}
            },
            Event::Text(t) if in_text => line.push_str(&t),
            Event::GeneralRef(g) if in_text => reference(&g, &mut line),
            Event::End(e) => match e.local_name().as_ref() {
                "t" => in_text = false,
                "p" => {
                    let l = std::mem::take(&mut line);
                    let is_title = matches!(place.as_str(), "title" | "ctrTitle");
                    if cells.is_some() {
                        if !cell.is_empty() {
                            cell.push(' ');
                        }
                        cell.push_str(&l.replace('\n', " "));
                    } else if matches!(place.as_str(), "sldNum" | "dt" | "ftr" | "hdr") {
                        // Same on every slide.
                    } else if is_title && !l.trim().is_empty() {
                        let l = l.split_whitespace().collect::<Vec<_>>().join(" ");
                        out.push_str(&format!("# {l}\n\n"));
                        title = if title.is_empty() {
                            l
                        } else {
                            format!("{title} {l}")
                        };
                    } else {
                        out.push_str(&l);
                        out.push('\n');
                    }
                }
                "tc" => {
                    if let Some(c) = &mut cells {
                        c.push(std::mem::take(&mut cell).trim().to_string());
                    }
                }
                "tr" => {
                    if let Some(c) = cells.take() {
                        out.push_str(&c.join(" | "));
                        out.push('\n');
                    }
                }
                "txBody" if cells.is_none() => out.push('\n'),
                "tbl" => out.push('\n'),
                _ => {}
            },
            Event::Eof => break,
            _ => {}
        }
    }
    Ok((html::tidy(&out), title))
}

/// Parts linked to a part: identifier → (type, path).
fn links(zip: &mut Zip, path: &str) -> HashMap<String, (String, String)> {
    let (dir, file) = path.rsplit_once('/').unwrap_or(("", path));
    let xml = part(zip, &format!("{dir}/_rels/{file}.rels")).unwrap_or_default();
    let mut r = quick_xml::Reader::from_str(&xml);
    let mut out = HashMap::new();
    while let Ok(event) = r.read_event() {
        match event {
            Event::Start(e) | Event::Empty(e) if e.local_name().as_ref() == "Relationship" => {
                let get = |k: &str| attribute(&e, k).unwrap_or_default();
                let target = get("Target");
                let full = match target.strip_prefix('/') {
                    Some(t) => t.to_string(),
                    None => {
                        let mut l: Vec<&str> = dir.split('/').collect();
                        for s in target.split('/') {
                            if s == ".." {
                                l.pop();
                            } else {
                                l.push(s);
                            }
                        }
                        l.join("/")
                    }
                };
                out.insert(get("Id"), (get("Type"), full));
            }
            Event::Eof => break,
            _ => {}
        }
    }
    out
}

/// One document per slide, in the order of the presentation, with the notes of the speaker.
pub fn pptx(f: &SourceFile, c: &Map<String, Value>) -> Result<Vec<Document>, RagError> {
    const MAIN: &str = "ppt/presentation.xml";
    let mut zip = open(f, "PPTX")?;
    let main = part(&mut zip, MAIN).ok_or_else(|| bad(f, "this is not a PPTX document"))?;
    let parts = links(&mut zip, MAIN);
    let mut slides = vec![];
    let mut r = quick_xml::Reader::from_str(&main);
    loop {
        match r.read_event().map_err(|e| bad(f, e))? {
            Event::Start(e) | Event::Empty(e) if e.local_name().as_ref() == "sldId" => {
                // `id` is the number of the slide, `r:id` its link.
                let id = e
                    .attributes()
                    .flatten()
                    .find(|a| a.key.local_name().as_ref() == "id" && a.key.as_ref().contains(':'));
                slides.extend(id.and_then(|a| parts.get(&*a.value)).map(|l| l.1.clone()));
            }
            Event::Eof => break,
            _ => {}
        }
    }
    let total = slides.len();
    let (mut out, mut size) = (vec![], 0);
    for (i, path) in slides.iter().enumerate() {
        let xml =
            part(&mut zip, path).ok_or_else(|| bad(f, format!("slide {} is missing", i + 1)))?;
        let (mut text, title) = slide(&xml).map_err(|e| bad(f, e))?;
        let notes = links(&mut zip, path)
            .into_values()
            .find(|l| l.0.ends_with("/notesSlide"))
            .and_then(|l| part(&mut zip, &l.1));
        if let Some(n) = notes {
            let (n, _) = slide(&n).map_err(|e| bad(f, e))?;
            if !n.is_empty() {
                text = format!("{text}\n\nNotes: {n}").trim_start().to_string();
            }
        }
        size += text.len();
        if size > MAX_BYTES {
            return Err(bad(f, "this document holds too much text"));
        }
        let mut d = document(
            text,
            [
                ("source", json!(f.name)),
                ("loc", json!({"pageNumber": i + 1})),
                ("pptx", json!({"totalSlides": total})),
            ],
        );
        if flag(c, OUTLINE) && !title.is_empty() {
            d.metadata.insert(OUTLINE.into(), json!([[1, title]]));
        }
        out.push(d);
    }
    if out.iter().all(|d| d.page_content.trim().is_empty()) {
        return fail(format!("{} holds no text", f.name));
    }
    Ok(out)
}

// ------------------------------------------------------------------ workbooks

/// Number as Excel shows it: 15 significant digits, without the noise of the binary numbers.
fn number(v: f64) -> String {
    format!("{v:.14e}").parse::<f64>().unwrap_or(v).to_string()
}

fn date(d: &ExcelDateTime) -> String {
    if d.is_duration() {
        let s = (d.as_f64() * 86400.0).round() as i64;
        let sign = if s < 0 { "-" } else { "" };
        let s = s.abs();
        return format!("{sign}{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60);
    }
    let (y, mo, d0, h, mi, s, _) = d.to_ymd_hms_milli();
    let time = format!("{h:02}:{mi:02}:{s:02}");
    if d.as_f64() < 1.0 {
        time
    } else if (h, mi, s) == (0, 0, 0) {
        format!("{y:04}-{mo:02}-{d0:02}")
    } else {
        format!("{y:04}-{mo:02}-{d0:02} {time}")
    }
}

fn cell(v: &DataRef) -> String {
    match v {
        DataRef::Empty => String::new(),
        DataRef::Int(n) => n.to_string(),
        DataRef::Float(n) => number(*n),
        DataRef::String(s) => s.trim().to_string(),
        DataRef::SharedString(s) => s.trim().to_string(),
        DataRef::Bool(b) => if *b { "TRUE" } else { "FALSE" }.into(),
        DataRef::DateTime(d) => date(d),
        DataRef::DateTimeIso(s) | DataRef::DurationIso(s) => s.clone(),
        DataRef::Error(e) => error(e).into(),
    }
}

fn error(e: &CellErrorType) -> &'static str {
    match e {
        CellErrorType::Div0 => "#DIV/0!",
        CellErrorType::NA => "#N/A",
        CellErrorType::Name => "#NAME?",
        CellErrorType::Null => "#NULL!",
        CellErrorType::Num => "#NUM!",
        CellErrorType::Ref => "#REF!",
        CellErrorType::Value => "#VALUE!",
        CellErrorType::GettingData => "#GETTING_DATA",
    }
}

/// Letters of a column: 0 → A, 26 → AA.
fn letters(mut n: u32) -> String {
    let mut out = vec![];
    loop {
        out.push((b'A' + (n % 26) as u8) as char);
        if n < 26 {
            break;
        }
        n = n / 26 - 1;
    }
    out.iter().rev().collect()
}

type Rows = BTreeMap<u32, BTreeMap<u32, String>>;

/// One document per row (`header: value`), or one table per sheet (`TABLE`).
pub fn xlsx(f: &SourceFile, c: &Map<String, Value>) -> Result<Vec<Document>, RagError> {
    drop(open(f, "XLSX")?);
    let mut book: Xlsx<_> = Xlsx::new(Cursor::new(f.data.as_slice()))
        .map_err(|e| bad(f, format!("this is not a XLSX document ({e})")))?;
    let sheets: Vec<String> = book
        .sheets_metadata()
        .iter()
        .filter(|s| s.typ == SheetType::WorkSheet)
        .map(|s| s.name.clone())
        .collect();
    let (mut out, mut count, mut size) = (vec![], 0, 0);
    for name in sheets {
        let rows = cells(&mut book, &name, &mut count, &mut size).map_err(|e| bad(f, e))?;
        let meta = || [("source", json!(f.name)), ("worksheet", json!(name))];
        if rows.is_empty() {
            continue;
        }
        if flag(c, TABLE) {
            let t = table(&rows).ok_or_else(|| bad(f, "this document holds too much text"))?;
            out.push(document(format!("## {name}\n\n{t}"), meta()));
            continue;
        }
        // A title above the table is not its header.
        let head = rows
            .iter()
            .find(|(_, r)| r.len() > 1)
            .or_else(|| rows.iter().next())
            .map(|(n, _)| *n)
            .unwrap_or_default();
        let alone = rows.len() == 1;
        for (n, row) in &rows {
            let text = if *n < head || alone {
                row.values().cloned().collect::<Vec<_>>().join("\n")
            } else if *n == head {
                continue;
            } else {
                row.iter()
                    .map(|(x, v)| match rows[&head].get(x) {
                        Some(h) => format!("{h}: {v}"),
                        None => format!("Column {}: {v}", letters(*x)),
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            };
            size += text.len();
            if size > MAX_BYTES {
                return Err(bad(f, "this document holds too much text"));
            }
            let mut d = document(text, meta());
            d.metadata.insert("line".into(), json!(n + 1));
            out.push(d);
        }
    }
    if out.is_empty() {
        return fail(format!("{} holds no text", f.name));
    }
    Ok(out)
}

/// Cells that hold something. They are read one by one: a single cell at the end of a sheet would
/// make the complete grid take all the memory.
fn cells(
    book: &mut Xlsx<Cursor<&[u8]>>,
    sheet: &str,
    count: &mut usize,
    size: &mut usize,
) -> Result<Rows, String> {
    let text = |e: calamine::XlsxError| e.to_string();
    let mut rows = Rows::new();
    let mut add = |(row, column): (u32, u32), v: String| {
        if v.is_empty() {
            return Ok(());
        }
        (*count, *size) = (*count + 1, *size + v.len());
        if *count > MAX_CELLS || *size > MAX_BYTES {
            return Err("this workbook holds too many cells".to_string());
        }
        rows.entry(row).or_default().insert(column, v);
        Ok(())
    };
    let mut unknown = BTreeSet::new();
    {
        let mut r = book.worksheet_cells_reader(sheet).map_err(text)?;
        while let Some(c) = r.next_cell().map_err(text)? {
            let v = cell(c.get_value());
            if v.is_empty() && unknown.len() < MAX_CELLS {
                unknown.insert(c.get_position());
            }
            add(c.get_position(), v)?;
        }
    }
    // A workbook written by a program may hold formulas that were never computed.
    if !unknown.is_empty() {
        let mut r = book.worksheet_cells_reader(sheet).map_err(text)?;
        while let Some(c) = r.next_formula().map_err(text)? {
            if unknown.contains(&c.get_position()) && !c.get_value().is_empty() {
                add(c.get_position(), format!("={}", c.get_value()))?;
            }
        }
    }
    Ok(rows)
}

/// Markdown table of the used columns; `None` when it is too large.
fn table(rows: &Rows) -> Option<String> {
    let columns: BTreeSet<u32> = rows.values().flat_map(|r| r.keys().copied()).collect();
    let mut out = String::new();
    for (i, row) in rows.values().enumerate() {
        for x in &columns {
            let v = row.get(x).map(String::as_str).unwrap_or("");
            out.push_str("| ");
            out.push_str(&v.replace('|', "\\|").replace(['\n', '\r'], " "));
            out.push(' ');
        }
        out.push_str("|\n");
        if i == 0 {
            out.push_str(&"| --- ".repeat(columns.len()));
            out.push_str("|\n");
        }
        if out.len() > MAX_BYTES {
            return None;
        }
    }
    Some(out)
}
