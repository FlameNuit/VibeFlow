//! Text splitters. Sizes are counted in characters, or in tokens by the Token Text Splitter.

use crate::{RagError, code, fail, html, number, text};
use serde_json::{Map, Value, json};
use std::collections::VecDeque;
use tiktoken_rs::CoreBPE;
use vibeflow_node_api::Document;

const PLAIN: &[&str] = &["\n\n", "\n", " ", ""];
const MARKDOWN: &[&str] = &[
    "\n## ",
    "\n### ",
    "\n#### ",
    "\n##### ",
    "\n###### ",
    "```\n\n",
    "\n\n---\n\n",
    "\n\n",
    "\n",
    " ",
    "",
];

fn len(s: &str) -> usize {
    s.chars().count()
}

/// Cuts the documents; without splitter they are kept whole.
pub fn split(
    docs: Vec<Document>,
    splitter: &str,
    config: &Map<String, Value>,
) -> Result<Vec<Document>, RagError> {
    if splitter.is_empty() {
        return Ok(docs);
    }
    let size = number(config, "chunkSize").unwrap_or(1000);
    let overlap = number(config, "chunkOverlap").unwrap_or(200);
    if size == 0 {
        return fail("Chunk Size must be greater than 0");
    }
    if overlap >= size {
        return fail("Chunk Overlap must be smaller than Chunk Size");
    }
    let owned = |l: &[&str]| -> Vec<String> { l.iter().map(|s| s.to_string()).collect() };
    let separators = match splitter {
        "recursiveCharacterTextSplitter" => match text(config, "separators").as_str() {
            "" => owned(PLAIN),
            t => serde_json::from_str(t)
                .map_err(|_| RagError("Custom Separators must be a JSON list of texts".into()))?,
        },
        "characterTextSplitter" => {
            // Not trimmed: a space is a valid separator.
            let s = config
                .get("separator")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .unwrap_or("\n\n");
            vec![s.replace("\\n", "\n").replace("\\t", "\t")]
        }
        "markdownTextSplitter" | "htmlToMarkdownTextSplitter" => owned(MARKDOWN),
        "codeTextSplitter" => match text(config, "language").as_str() {
            "" => return fail("Choose the language of the code"),
            l => code::separators(l).ok_or_else(|| RagError(format!("Unknown language {l}")))?,
        },
        "tokenTextSplitter" => vec![],
        n => return fail(format!("Unknown text splitter {n}")),
    };
    let headers = text(config, "splitByHeaders")
        .strip_prefix('h')
        .and_then(|n| n.parse().ok())
        .unwrap_or(0);
    let tokens = match splitter {
        "tokenTextSplitter" => Some(encoding(&text(config, "encodingName"))?),
        _ => None,
    };
    let mut out = vec![];
    for mut d in docs {
        if splitter == "htmlToMarkdownTextSplitter" && d.page_content.contains("</") {
            d.page_content = html::plain(&d.page_content)?.text;
        }
        let mut chunks = vec![];
        match tokens {
            Some(t) => by_tokens(&d.page_content, t, size, overlap, &mut chunks)?,
            None => {
                for section in sections(&d.page_content, headers) {
                    cut(section, &separators, size, overlap, &mut chunks);
                }
            }
        }
        let (mut from, mut line) = (0, 1);
        for c in chunks {
            // Lines of the source, searched from the previous chunk.
            if let Some(i) = d.page_content[from..].find(&c) {
                line += d.page_content[from..from + i].matches('\n').count();
                from += i;
            }
            let mut metadata = d.metadata.clone();
            let lines = json!({"from": line, "to": line + c.matches('\n').count()});
            match metadata.get_mut("loc").and_then(Value::as_object_mut) {
                Some(l) => l.insert("lines".into(), lines),
                None => metadata.insert("loc".into(), json!({"lines": lines})),
            };
            out.push(Document {
                page_content: c,
                metadata,
            });
        }
    }
    Ok(out)
}

fn encoding(name: &str) -> Result<&'static CoreBPE, RagError> {
    Ok(match name {
        // Both names are those of the same encoding.
        "" | "gpt2" | "r50k_base" => tiktoken_rs::r50k_base_singleton(),
        "p50k_base" => tiktoken_rs::p50k_base_singleton(),
        "p50k_edit" => tiktoken_rs::p50k_edit_singleton(),
        "cl100k_base" => tiktoken_rs::cl100k_base_singleton(),
        "o200k_base" => tiktoken_rs::o200k_base_singleton(),
        n => return fail(format!("Unknown encoding {n}")),
    })
}

/// Chunks of a number of tokens. A token can hold a part of a character: the character then goes
/// whole to the chunk where it starts.
fn by_tokens(
    t: &str,
    encoding: &CoreBPE,
    size: usize,
    overlap: usize,
    out: &mut Vec<String>,
) -> Result<(), RagError> {
    // Place where each token starts, then the end of the text.
    let mut places = vec![0];
    for token in encoding.encode_ordinary(t) {
        let n = encoding
            .decode_bytes(&[token])
            .map_err(|e| RagError(e.to_string()))?
            .len();
        places.push(places[places.len() - 1] + n);
    }
    let border = |i: usize| {
        let whole = (places[i]..t.len()).find(|p| t.is_char_boundary(*p));
        whole.unwrap_or(t.len())
    };
    let count = places.len() - 1;
    let mut from = 0;
    while from < count {
        let to = (from + size).min(count);
        push(&t[border(from)..border(to)], out);
        if to == count {
            break;
        }
        from += size - overlap;
    }
    Ok(())
}

/// Parts that start with a Markdown heading of this level or above.
fn sections(t: &str, level: usize) -> Vec<&str> {
    if level == 0 {
        return vec![t];
    }
    let (mut starts, mut at, mut code) = (vec![0], 0, false);
    for l in t.split_inclusive('\n') {
        if l.trim_start().starts_with("```") {
            code = !code;
        }
        let n = l.bytes().take_while(|b| *b == b'#').count();
        if !code && at > 0 && (1..=level).contains(&n) && l[n..].starts_with(' ') {
            starts.push(at);
        }
        at += l.len();
    }
    starts.push(t.len());
    starts.windows(2).map(|w| &t[w[0]..w[1]]).collect()
}

/// Pieces that start with the separator, the first one excepted.
fn pieces<'a>(t: &'a str, sep: &str) -> Vec<&'a str> {
    if sep.is_empty() {
        return t
            .char_indices()
            .map(|(i, c)| &t[i..i + c.len_utf8()])
            .collect();
    }
    let mut at: Vec<usize> = std::iter::once(0)
        .chain(t.match_indices(sep).map(|(i, _)| i))
        .chain([t.len()])
        .collect();
    at.dedup();
    at.windows(2).map(|w| &t[w[0]..w[1]]).collect()
}

/// The text is cut at the first separator it contains; what is still too long is cut with the
/// next ones.
fn cut(t: &str, separators: &[String], size: usize, overlap: usize, out: &mut Vec<String>) {
    let Some(i) = separators
        .iter()
        .position(|s| s.is_empty() || t.contains(s.as_str()))
    else {
        push(t, out);
        return;
    };
    let mut small = vec![];
    for p in pieces(t, &separators[i]) {
        if len(p) <= size {
            small.push(p);
            continue;
        }
        merge(&small, size, overlap, out);
        small.clear();
        cut(p, &separators[i + 1..], size, overlap, out);
    }
    merge(&small, size, overlap, out);
}

fn push(t: &str, out: &mut Vec<String>) {
    let t = t.trim();
    if !t.is_empty() {
        out.push(t.to_string());
    }
}

/// Joins the pieces up to the size; a chunk begins with the end of the previous one.
fn merge(parts: &[&str], size: usize, overlap: usize, out: &mut Vec<String>) {
    let mut window: VecDeque<(&str, usize)> = VecDeque::new();
    let mut total = 0;
    let join = |w: &VecDeque<(&str, usize)>| w.iter().map(|p| p.0).collect::<String>();
    for p in parts {
        let n = len(p);
        if total + n > size && !window.is_empty() {
            push(&join(&window), out);
            while total > overlap || total + n > size {
                match window.pop_front() {
                    Some((_, l)) => total -= l,
                    None => break,
                }
            }
        }
        window.push_back((p, n));
        total += n;
    }
    push(&join(&window), out);
}
