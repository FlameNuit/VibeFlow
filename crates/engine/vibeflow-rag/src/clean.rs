//! Cleaning of the texts (`RAG_HYBRIDE_GRAPHE_CONNAISSANCES.md` §6). The OCR confusions that need a
//! dictionary (`rn` / `m`) are left as they are: no dictionary is available.

use crate::html;
use std::collections::{HashMap, HashSet};
use unicode_normalization::UnicodeNormalization;

/// Signs corrected before anything else.
fn signs(t: &str) -> String {
    let mut out = String::with_capacity(t.len());
    for c in t.replace("\r\n", "\n").nfc() {
        match c {
            '\r' | '\u{c}' => out.push('\n'),
            'ﬀ' => out.push_str("ff"),
            'ﬁ' => out.push_str("fi"),
            'ﬂ' => out.push_str("fl"),
            'ﬃ' => out.push_str("ffi"),
            'ﬄ' => out.push_str("ffl"),
            'ﬅ' | 'ﬆ' => out.push_str("st"),
            // One space for a run of them.
            '\u{a0}' | '\u{202f}' | '\u{2007}' => {
                if !out.ends_with(' ') {
                    out.push(' ');
                }
            }
            // Soft hyphen, zero width, byte order mark.
            '\u{ad}' | '\u{200b}'..='\u{200f}' | '\u{2060}' | '\u{feff}' => {}
            c if c.is_control() && c != '\n' && c != '\t' => {}
            c => out.push(c),
        }
    }
    out
}

/// `exem-⏎ple` → `exemple⏎`.
fn join_words(t: &str) -> String {
    let mut out = String::with_capacity(t.len());
    let mut rest = t;
    while let Some(i) = rest.find("-\n") {
        let (before, after) = (&rest[..i], rest[i + 2..].trim_start_matches([' ', '\t']));
        let cut_word = before.chars().last().is_some_and(char::is_alphabetic)
            && after.chars().next().is_some_and(char::is_lowercase);
        if cut_word {
            out.push_str(before);
            let end = after.find(char::is_whitespace).unwrap_or(after.len());
            out.push_str(&after[..end]);
            out.push('\n');
            rest = after[end..].trim_start_matches([' ', '\n']);
        } else {
            out.push_str(&rest[..i + 2]);
            rest = &rest[i + 2..];
        }
    }
    out + rest
}

fn markdown_line(l: &str) -> String {
    let body = l.trim_start();
    let indent = &l[..l.len() - body.len()];
    // `##Title` → `## Title`; one sign alone may be a hashtag.
    let n = body.bytes().take_while(|b| *b == b'#').count();
    if (2..=6).contains(&n) && indent.is_empty() && !body[n..].is_empty() {
        return format!("{} {}", &body[..n], body[n..].trim());
    }
    if let Some(t) = body.strip_prefix(['•', '‣', '◦', '▪', '●', '–'])
        && (t.starts_with([' ', '\t']) || !body.starts_with('–'))
        && !t.trim().is_empty()
    {
        return format!("{indent}- {}", t.trim_start());
    }
    if let Some(t) = body.strip_prefix("* ") {
        return format!("{indent}- {}", t.trim_start());
    }
    if body.len() > 2 && body.starts_with('|') && body.trim_end().ends_with('|') {
        let row = body.trim_end();
        let cells: Vec<&str> = row[1..row.len() - 1].split('|').map(str::trim).collect();
        // An escaped bar is part of a cell.
        if !row.contains("\\|") {
            return format!("{indent}| {} |", cells.join(" | "));
        }
    }
    l.to_string()
}

/// Cleaned Markdown. Cleaning twice changes nothing more.
pub fn clean(t: &str) -> String {
    let mut out = String::with_capacity(t.len());
    let mut code = false;
    for l in join_words(&signs(t)).lines() {
        let fence = l.trim_start().starts_with("```");
        if fence || code {
            out.push_str(l);
        } else {
            out.push_str(&markdown_line(l));
        }
        code ^= fence;
        out.push('\n');
    }
    html::tidy(&out)
}

/// `12`, `- 12 -`, `Page 12`, `12 / 40`.
fn page_number(l: &str) -> bool {
    let words: Vec<&str> = l
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    !words.is_empty()
        && words.iter().any(|w| w.bytes().all(|b| b.is_ascii_digit()))
        && words.iter().all(|w| {
            (w.len() <= 4 && w.bytes().all(|b| b.is_ascii_digit()))
                || ["page", "p", "of", "sur", "de"].contains(&w.to_lowercase().as_str())
        })
}

/// Forms of a line of the page `at` under which it can come back on the other pages: the line
/// itself, and the line with one of its numbers following the pages.
fn forms(l: &str, at: usize) -> Vec<String> {
    let l = l.trim();
    let mut out = vec![l.to_string()];
    let mut start = 0;
    while let Some(i) = l[start..].find(|c: char| c.is_ascii_digit()) {
        let a = start + i;
        let n = l[a..].bytes().take_while(u8::is_ascii_digit).count();
        start = a + n;
        if let (true, Ok(v)) = (n <= 4, l[a..start].parse::<i64>()) {
            let shift = v - at as i64;
            out.push(format!("{}\u{1}{shift}\u{1}{}", &l[..a], &l[start..]));
        }
    }
    out
}

/// Pages without their running heads, their feet and their numbers: the lines repeated on half of
/// the pages, from the edge inwards. A page is never emptied.
pub fn pages(texts: Vec<String>) -> Vec<String> {
    /// Lines looked at on each side of a page.
    const EDGE: usize = 3;
    let texts: Vec<String> = texts.iter().map(|t| signs(t)).collect();
    let full = |t: &str| -> Vec<usize> {
        t.lines()
            .enumerate()
            .filter(|(_, l)| !l.trim().is_empty())
            .map(|(i, _)| i)
            .collect()
    };
    let mut seen: HashMap<String, usize> = HashMap::new();
    for (at, t) in texts.iter().enumerate() {
        let lines: Vec<&str> = t.lines().collect();
        let full = full(t);
        let keys: HashSet<String> = full
            .iter()
            .take(EDGE)
            .chain(full.iter().rev().take(EDGE))
            .flat_map(|i| forms(lines[*i], at))
            .collect();
        for k in keys {
            *seen.entry(k).or_default() += 1;
        }
    }
    let many = texts.len() >= 3;
    texts
        .iter()
        .enumerate()
        .map(|(at, t)| {
            let lines: Vec<&str> = t.lines().collect();
            let full = full(t);
            let extra = |nth: usize, i: &usize| {
                let l = lines[*i];
                (nth == 0 && page_number(l))
                    || (many
                        && forms(l, at)
                            .iter()
                            .any(|k| seen.get(k).is_some_and(|n| n * 2 >= texts.len())))
            };
            let side = |l: &mut dyn Iterator<Item = &usize>| -> HashSet<usize> {
                l.take(EDGE)
                    .enumerate()
                    .take_while(|(n, i)| extra(*n, i))
                    .map(|(_, i)| *i)
                    .collect()
            };
            let mut drop = side(&mut full.iter());
            drop.extend(side(&mut full.iter().rev()));
            if drop.len() == full.len() {
                drop.clear();
            }
            let kept: Vec<&str> = (0..lines.len())
                .filter(|i| !drop.contains(i))
                .map(|i| lines[i])
                .collect();
            clean(&kept.join("\n"))
        })
        .collect()
}
