//! EPUB books: the chapters, in the order of reading.

use crate::office::{attribute, bad, open, part};
use crate::{OUTLINE, RagError, SourceFile, document, html, text};
use quick_xml::events::Event;
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use vibeflow_node_api::Document;

/// Path of a file written relatively to another one, `%20` and `..` resolved.
fn resolve(from: &str, href: &str) -> String {
    let href = href.split('#').next().unwrap_or("");
    let href = urlencoding::decode(href).map_or_else(|_| href.into(), |h| h.into_owned());
    let mut l: Vec<&str> = from.split('/').collect();
    l.pop();
    for p in href.split('/') {
        match p {
            ".." => {
                l.pop();
            }
            "." | "" => {}
            p => l.push(p),
        }
    }
    l.join("/")
}

pub fn read(f: &SourceFile, c: &Map<String, Value>) -> Result<Vec<Document>, RagError> {
    let mut zip = open(f, "EPUB")?;
    let wrong = || bad(f, "this is not an EPUB book");
    if part(&mut zip, "META-INF/encryption.xml").is_some_and(|x| x.contains("EncryptedKey")) {
        return Err(bad(f, "this book is protected by a digital lock"));
    }
    let main = part(&mut zip, "META-INF/container.xml").ok_or_else(wrong)?;
    let mut r = quick_xml::Reader::from_str(&main);
    let package = loop {
        match r.read_event().map_err(|e| bad(f, e))? {
            Event::Start(e) | Event::Empty(e) if e.local_name().as_ref() == "rootfile" => {
                break attribute(&e, "full-path").unwrap_or_default();
            }
            Event::Eof => return Err(wrong()),
            _ => {}
        }
    };
    let xml = part(&mut zip, &package).ok_or_else(wrong)?;
    let mut r = quick_xml::Reader::from_str(&xml);
    let (mut files, mut order) = (HashMap::new(), vec![]);
    let (mut book, mut in_title) = (String::new(), false);
    loop {
        match r.read_event().map_err(|e| bad(f, e))? {
            Event::Start(e) if e.local_name().as_ref() == "title" => in_title = book.is_empty(),
            Event::Start(e) | Event::Empty(e) => match e.local_name().as_ref() {
                "item" => {
                    let get = |k: &str| attribute(&e, k).unwrap_or_default();
                    if get("media-type").contains("html") {
                        files.insert(get("id"), resolve(&package, &get("href")));
                    }
                }
                "itemref" => order.extend(attribute(&e, "idref")),
                _ => {}
            },
            Event::Text(t) if in_title => book.push_str(&t),
            Event::GeneralRef(g) if in_title => crate::office::reference(&g, &mut book),
            Event::End(e) if e.local_name().as_ref() == "title" => in_title = false,
            Event::Eof => break,
            _ => {}
        }
    }
    let mut chapters = vec![];
    for path in order.iter().filter_map(|id| files.get(id)) {
        let Some(page) = part(&mut zip, path) else {
            continue;
        };
        let p = html::plain(&page)?;
        if !p.text.trim().is_empty() {
            chapters.push(p);
        }
    }
    let book = book.trim().to_string();
    // A hybrid store cuts the whole book itself, along its headings.
    if text(c, "usage") == "perFile" || c.contains_key(OUTLINE) {
        let all: Vec<String> = chapters.into_iter().map(|p| p.text).collect();
        return Ok(vec![document(
            all.join("\n\n"),
            [("source", json!(f.name)), ("title", json!(book))],
        )]);
    }
    Ok(chapters
        .into_iter()
        .enumerate()
        .map(|(i, p)| {
            // The title of the page, or its first heading.
            let first = p.text.lines().find_map(|l| l.strip_prefix('#'));
            let title = match first {
                Some(h) => h.trim_start_matches('#').trim().to_string(),
                None => p.title,
            };
            document(
                p.text,
                [
                    ("source", json!(f.name)),
                    ("title", json!(book)),
                    ("chapter", json!(i + 1)),
                    ("chapterTitle", json!(title)),
                ],
            )
        })
        .collect())
}
