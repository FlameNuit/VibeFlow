//! Text of the web pages, written as light Markdown.

use crate::RagError;
use scraper::{ElementRef, Html, Node, Selector};

#[derive(Debug, Default)]
pub struct Page {
    pub title: String,
    pub description: String,
    pub text: String,
    pub links: Vec<reqwest::Url>,
}

const HIDDEN: &str = " script style noscript template svg head iframe canvas ";
const BLOCKS: &str = " p div section article main header footer nav aside ul ol table blockquote pre h1 h2 h3 h4 h5 h6 form dl figure hr ";

fn one_of(list: &str, name: &str) -> bool {
    list.contains(&format!(" {name} "))
}

fn space(out: &mut String) {
    if !out.is_empty() && !out.ends_with(char::is_whitespace) {
        out.push(' ');
    }
}

/// `links`: address of the page, to write its links as Markdown.
fn write(e: ElementRef, pre: bool, links: Option<&reqwest::Url>, out: &mut String) {
    for child in e.children() {
        match child.value() {
            Node::Text(t) if pre => out.push_str(t),
            Node::Text(t) => {
                if t.starts_with(char::is_whitespace) {
                    space(out);
                }
                out.push_str(&t.split_whitespace().collect::<Vec<_>>().join(" "));
                if t.ends_with(char::is_whitespace) {
                    space(out);
                }
            }
            Node::Element(_) => {
                let Some(c) = ElementRef::wrap(child) else {
                    continue;
                };
                let name = c.value().name();
                if one_of(HIDDEN, name) {
                    continue;
                }
                let to = links
                    .filter(|_| name == "a")
                    .and_then(|base| base.join(c.value().attr("href")?.trim()).ok())
                    .filter(|u| matches!(u.scheme(), "http" | "https"));
                if let Some(to) = to {
                    let mut label = String::new();
                    write(c, false, None, &mut label);
                    let words: Vec<&str> = label.split_whitespace().collect();
                    if !words.is_empty() {
                        out.push_str(&format!("[{}]({to})", words.join(" ")));
                    }
                    continue;
                }
                let block = one_of(BLOCKS, name);
                if block {
                    out.push_str("\n\n");
                }
                match name {
                    "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                        out.push_str(&"#".repeat(name[1..].parse().unwrap_or(1)));
                        out.push(' ');
                    }
                    "li" => out.push_str("\n- "),
                    "tr" | "br" | "dt" | "dd" => out.push('\n'),
                    _ => {}
                }
                write(c, pre || name == "pre", links, out);
                if matches!(name, "td" | "th") {
                    out.push_str(" | ");
                }
                if block {
                    out.push_str("\n\n");
                }
            }
            _ => {}
        }
    }
}

/// No space at the end of the lines, and one empty line at most.
pub fn tidy(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut empty = false;
    for l in s.lines().map(str::trim_end) {
        if l.is_empty() {
            empty = true;
            continue;
        }
        if !out.is_empty() {
            out.push_str(if empty { "\n\n" } else { "\n" });
        }
        empty = false;
        out.push_str(l);
    }
    out
}

/// Text of the page, or of the elements chosen by a CSS selector.
pub fn page(html: &str, selector: &str, url: &reqwest::Url) -> Result<Page, RagError> {
    read(html, selector, url, false)
}

/// Text of the page, its links being written `[text](address)`.
pub fn page_with_links(html: &str, url: &reqwest::Url) -> Result<Page, RagError> {
    read(html, "", url, true)
}

fn read(html: &str, selector: &str, url: &reqwest::Url, links: bool) -> Result<Page, RagError> {
    let written = links.then_some(url);
    let doc = Html::parse_document(html);
    let mut text = String::new();
    if selector.is_empty() {
        write(doc.root_element(), false, written, &mut text);
    } else {
        let s = Selector::parse(selector)
            .map_err(|_| RagError(format!("Invalid CSS selector: {selector}")))?;
        for e in doc.select(&s) {
            write(e, false, written, &mut text);
            text.push_str("\n\n");
        }
    }
    let find = |s: &str| Selector::parse(s).ok();
    let title = find("title")
        .and_then(|s| doc.select(&s).next())
        .map(|e| e.text().collect::<String>().trim().to_string())
        .unwrap_or_default();
    let description = find("meta[name=description]")
        .and_then(|s| doc.select(&s).next())
        .and_then(|e| e.value().attr("content"))
        .unwrap_or_default()
        .trim()
        .to_string();
    let links = find("a[href]")
        .map(|s| {
            doc.select(&s)
                .filter_map(|a| url.join(a.value().attr("href")?).ok())
                .filter(|u| matches!(u.scheme(), "http" | "https"))
                .map(|mut u| {
                    u.set_fragment(None);
                    u
                })
                .collect()
        })
        .unwrap_or_default();
    Ok(Page {
        title,
        description,
        text: tidy(&text),
        links,
    })
}

/// Text of a document that is not a web page.
pub fn plain(html: &str) -> Result<Page, RagError> {
    let base = reqwest::Url::parse("http://localhost/").map_err(|e| RagError(e.to_string()))?;
    page(html, "", &base)
}

/// Addresses of a `sitemap.xml`.
pub fn sitemap(xml: &str) -> Vec<String> {
    xml.split("<loc>")
        .skip(1)
        .filter_map(|p| p.split("</loc>").next())
        .map(|u| u.trim().replace("&amp;", "&"))
        .collect()
}
