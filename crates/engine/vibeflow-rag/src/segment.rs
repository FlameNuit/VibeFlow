//! Division of the sources into segments of a few pages
//! (`RAG_HYBRIDE_GRAPHE_CONNAISSANCES.md` §4). The same source always gives the same segments.

use crate::{RagError, SourceFile, clean, extra_metadata, read, text};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use vibeflow_node_api::Document;

/// Characters and rows of an estimated page, for the formats without pages.
const PAGE_CHARS: usize = 3000;
const PAGE_ROWS: usize = 200;
/// Headings that can start a segment.
const LEVELS: usize = 3;
/// Scanned pages of one file that a store reads: each one is sent to a model as a picture.
const MAX_SCANNED: usize = 200;

/// File, web page or text read by a loader.
#[derive(Debug, Clone)]
pub struct Source {
    /// Depends on the address and on the loader.
    pub id: String,
    pub uri: String,
    /// Changes with the content.
    pub content_hash: String,
    pub segments: Vec<Segment>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Segment {
    /// From 1.
    pub index: usize,
    pub page_start: usize,
    pub page_end: usize,
    pub section_path: String,
    pub text: String,
    /// Pictures of its scanned pages, in base64 JPEG, for a model that reads images.
    pub images: Vec<String>,
    /// Metadata shared by the whole segment.
    pub metadata: Map<String, Value>,
}

impl Segment {
    /// `segment-0002-pages-4-6.md`
    pub fn file_name(&self) -> String {
        format!(
            "segment-{:04}-pages-{}-{}.md",
            self.index, self.page_start, self.page_end
        )
    }
}

/// `{source}/v{version}/segment-0002-pages-4-6`, below the folder of the store.
pub fn segment_path(source_id: &str, version: u32, s: &Segment) -> String {
    format!("{source_id}/v{version}/{}", s.file_name())
}

fn hash(parts: &[&str]) -> String {
    let mut h = Sha256::new();
    for p in parts {
        h.update((p.len() as u64).to_le_bytes());
        h.update(p.as_bytes());
    }
    hex::encode(h.finalize())
}

pub fn source_id(loader_id: &str, uri: &str) -> String {
    hash(&[uri, loader_id])[..16].to_string()
}

/// Piece of a source that is never cut again: a page, a row, a part of a section.
struct Unit {
    text: String,
    size: usize,
    pages: (usize, usize),
    /// `(level, title)` of the headings that start here.
    headings: Vec<(usize, String)>,
    meta: usize,
    images: Vec<String>,
}

/// Reads a loader and divides each of its sources into segments of `pages_max` pages at most.
pub async fn sources(
    loader: &str,
    loader_id: &str,
    config: &Map<String, Value>,
    secret: &Map<String, Value>,
    files: Vec<SourceFile>,
    pages_max: usize,
) -> Result<Vec<Source>, RagError> {
    let mut c = config.clone();
    // The pages are needed here, whatever the way the loader returns them.
    c.remove("usage");
    c.remove("pdfUsage");
    c.insert(crate::OUTLINE.into(), json!(true));
    c.insert(crate::IMAGES.into(), json!(MAX_SCANNED));
    let docs = read(loader, &c, secret, files).await?;
    let extra = extra_metadata(config)?;
    let omit = text(config, "omitMetadataKeys");
    let mut groups: Vec<(String, Vec<Document>)> = vec![];
    for d in docs {
        let uri = match d.metadata.get("source").and_then(Value::as_str) {
            Some(s) if !s.is_empty() => s.to_string(),
            _ => loader.to_string(),
        };
        match groups.iter_mut().find(|g| g.0 == uri) {
            Some(g) => g.1.push(d),
            None => groups.push((uri, vec![d])),
        }
    }
    let finish = |m: &mut Map<String, Value>| {
        if omit == "*" {
            m.clear();
        }
        for k in omit.split(',').map(str::trim) {
            m.remove(k);
        }
        m.extend(extra.clone());
    };
    Ok(groups
        .into_iter()
        .map(|(uri, docs)| {
            // The pictures of the scanned pages are part of the content.
            let mut texts: Vec<&str> = docs.iter().map(|d| d.page_content.as_str()).collect();
            let images = docs
                .iter()
                .filter_map(|d| d.metadata.get(crate::IMAGES)?.as_array());
            texts.extend(images.flatten().filter_map(Value::as_str));
            let mut segments = divide(&docs, pages_max);
            segments.iter_mut().for_each(|s| finish(&mut s.metadata));
            Source {
                id: source_id(loader_id, &uri),
                content_hash: hash(&texts),
                uri,
                segments,
            }
        })
        .filter(|s| !s.segments.is_empty())
        .collect())
}

/// Segments of one source.
pub fn divide(docs: &[Document], pages_max: usize) -> Vec<Segment> {
    let max = pages_max.clamp(1, 50);
    let page = |d: &Document| d.metadata.get("loc")?.get("pageNumber")?.as_u64();
    let paged = docs.iter().all(|d| page(d).is_some());
    let (units, cap) = if paged {
        (pages(docs), max)
    } else if docs.len() == 1 {
        (prose(&docs[0].page_content), max * PAGE_CHARS)
    } else {
        // One unit is worth a share of a page: the first limit reached ends the page.
        (rows(docs), max)
    };
    let mut ranges = vec![];
    pack(&units, 0, 1, cap, &mut ranges);
    let glue = if paged || docs.len() > 1 { "\n\n" } else { "" };
    let mut out: Vec<Segment> = vec![];
    let mut path: Vec<(usize, String)> = vec![];
    for (a, b) in ranges {
        let part = &units[a..b];
        let open = |path: &mut Vec<(usize, String)>, h: &(usize, String)| {
            path.retain(|p| p.0 < h.0);
            path.push(h.clone());
        };
        // Place of the first text of the segment.
        for h in &part[0].headings {
            open(&mut path, h);
        }
        let section_path = path
            .iter()
            .map(|p| p.1.as_str())
            .collect::<Vec<_>>()
            .join(" > ");
        for h in part[1..].iter().flat_map(|u| &u.headings) {
            open(&mut path, h);
        }
        let body = part
            .iter()
            .map(|u| u.text.as_str())
            .collect::<Vec<_>>()
            .join(glue);
        let images: Vec<String> = part.iter().flat_map(|u| u.images.clone()).collect();
        if body.trim().is_empty() && images.is_empty() {
            continue;
        }
        let metas: Vec<&Map<String, Value>> = part.iter().map(|u| &docs[u.meta].metadata).collect();
        let mut metadata = metas[0].clone();
        metadata.retain(|k, v| metas.iter().all(|m| m.get(k) == Some(v)));
        for k in ["loc", "line", crate::OUTLINE, crate::IMAGES] {
            metadata.remove(k);
        }
        out.push(Segment {
            index: out.len() + 1,
            page_start: part[0].pages.0,
            page_end: part[part.len() - 1].pages.1,
            section_path,
            text: body.trim().to_string(),
            images,
            metadata,
        });
    }
    out
}

/// Groups the units: whole sections together while they fit, a longer section alone, cut at its own
/// sections, then at the limit.
fn pack(units: &[Unit], at: usize, level: usize, cap: usize, out: &mut Vec<(usize, usize)>) {
    let size = |u: &[Unit]| u.iter().map(|u| u.size).sum::<usize>();
    let last = level > LEVELS;
    let mut starts: Vec<usize> = (0..units.len())
        .filter(|i| *i == 0 || last || units[*i].headings.iter().any(|h| h.0 <= level))
        .collect();
    starts.push(units.len());
    let mut open: Option<(usize, usize)> = None;
    for w in starts.windows(2) {
        let (a, b) = (w[0], w[1]);
        if a == b {
            continue;
        }
        if size(&units[a..b]) > cap && !last {
            out.extend(open.take().map(|(a, b)| (at + a, at + b)));
            pack(&units[a..b], at + a, level + 1, cap, out);
            continue;
        }
        open = match open {
            Some((x, _)) if size(&units[x..b]) <= cap => Some((x, b)),
            o => {
                out.extend(o.map(|(a, b)| (at + a, at + b)));
                Some((a, b))
            }
        };
    }
    out.extend(open.map(|(a, b)| (at + a, at + b)));
}

fn pages(docs: &[Document]) -> Vec<Unit> {
    let texts: Vec<String> = docs.iter().map(|d| d.page_content.clone()).collect();
    clean::pages(texts)
        .into_iter()
        .enumerate()
        .map(|(i, text)| {
            let m = &docs[i].metadata;
            let n = m["loc"]["pageNumber"].as_u64().unwrap_or(i as u64 + 1) as usize;
            let headings = m
                .get(crate::OUTLINE)
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|h| Some((h[0].as_u64()? as usize, h[1].as_str()?.to_string())))
                .collect();
            Unit {
                text,
                size: 1,
                pages: (n, n),
                headings,
                meta: i,
                images: m
                    .get(crate::IMAGES)
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(|v| Some(v.as_str()?.to_string()))
                    .collect(),
            }
        })
        .collect()
}

/// Rows put together in pages.
fn rows(docs: &[Document]) -> Vec<Unit> {
    let mut out: Vec<Unit> = vec![];
    let (mut n, mut chars) = (0, 0);
    for (i, d) in docs.iter().enumerate() {
        // A very long row takes several pages.
        let mut rest = d.page_content.as_str();
        while !rest.is_empty() {
            let (t, after) = rest.split_at(cut(rest, PAGE_CHARS));
            rest = after;
            let l = t.chars().count();
            if let Some(u) = out.last_mut()
                && n < PAGE_ROWS
                && chars + l <= PAGE_CHARS
            {
                u.text.push_str("\n\n");
                u.text.push_str(t);
                n += 1;
                chars += l;
                continue;
            }
            let p = out.len() + 1;
            out.push(Unit {
                text: t.into(),
                size: 1,
                pages: (p, p),
                headings: vec![],
                meta: i,
                images: vec![],
            });
            (n, chars) = (1, l);
        }
    }
    out
}

/// Heading of a Markdown line.
fn heading(l: &str) -> Option<(usize, String)> {
    let n = l.bytes().take_while(|b| *b == b'#').count();
    let title = l[n..].strip_prefix(' ')?.trim();
    ((1..=LEVELS).contains(&n) && !title.is_empty()).then(|| (n, title.to_string()))
}

/// Sections of a text, in pieces of one page at most.
fn prose(t: &str) -> Vec<Unit> {
    let (mut sections, mut at, mut code) = (vec![(0, None)], 0, false);
    for l in t.split_inclusive('\n') {
        if l.trim_start().starts_with("```") {
            code = !code;
        }
        if !code && let Some(h) = heading(l) {
            if at == 0 {
                sections.clear();
            }
            sections.push((at, Some(h)));
        }
        at += l.len();
    }
    let mut out = vec![];
    let mut chars = 0;
    for (i, (start, h)) in sections.iter().enumerate() {
        let end = sections.get(i + 1).map_or(t.len(), |s| s.0);
        let (mut rest, mut h) = (&t[*start..end], h.clone());
        while !rest.is_empty() {
            let (part, after) = rest.split_at(cut(rest, PAGE_CHARS));
            rest = after;
            let size = part.chars().count();
            out.push(Unit {
                text: part.into(),
                size,
                pages: (
                    chars / PAGE_CHARS + 1,
                    (chars + size).saturating_sub(1) / PAGE_CHARS + 1,
                ),
                headings: h.take().into_iter().collect(),
                meta: 0,
                images: vec![],
            });
            chars += size;
        }
    }
    out
}

/// Where to cut a text of more than `max` characters: after a paragraph, a line, a sentence or a
/// word of its second half.
fn cut(t: &str, max: usize) -> usize {
    let Some((end, _)) = t.char_indices().nth(max) else {
        return t.len();
    };
    let half = t.char_indices().nth(max / 2).map_or(0, |c| c.0);
    ["\n\n", "\n", ". ", " "]
        .iter()
        .find_map(|s| {
            let i = t[..end].rfind(s)? + s.len();
            (i > half).then_some(i)
        })
        .unwrap_or(end)
}
