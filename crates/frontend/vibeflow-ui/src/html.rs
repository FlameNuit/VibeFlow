//! HTML written by a model (« Render HTML on the chat »): only formatting is kept.

use wasm_bindgen::JsCast;
use web_sys::{Element, Node};

/// Elements that only shape a text.
const KEPT: &[&str] = &[
    "a",
    "abbr",
    "b",
    "blockquote",
    "br",
    "caption",
    "center",
    "cite",
    "code",
    "col",
    "colgroup",
    "dd",
    "del",
    "details",
    "div",
    "dl",
    "dt",
    "em",
    "figcaption",
    "figure",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "hr",
    "i",
    "img",
    "ins",
    "kbd",
    "li",
    "mark",
    "ol",
    "p",
    "pre",
    "q",
    "s",
    "samp",
    "small",
    "span",
    "strong",
    "sub",
    "summary",
    "sup",
    "table",
    "tbody",
    "td",
    "tfoot",
    "th",
    "thead",
    "tr",
    "u",
    "ul",
];

/// Whether an attribute stays. No style, no class and no identifier: a message must not cover the page.
fn keeps(tag: &str, attribute: &str, value: &str) -> bool {
    match (tag, attribute) {
        ("a", "href") | ("img", "src") => crate::ui::safe_url(value),
        ("img", "alt" | "width" | "height")
        | ("td" | "th", "colspan" | "rowspan" | "align")
        | ("ol", "start")
        | ("details", "open")
        | (_, "title") => true,
        _ => false,
    }
}

fn walk(parent: &Node) {
    let mut next = parent.first_child();
    while let Some(n) = next {
        next = n.next_sibling();
        match n.node_type() {
            Node::TEXT_NODE => {}
            Node::ELEMENT_NODE => {
                let e: Element = n.unchecked_into();
                let tag = e.local_name();
                let known = e.namespace_uri().as_deref() == Some("http://www.w3.org/1999/xhtml")
                    && KEPT.contains(&tag.as_str());
                if !known {
                    e.remove();
                    continue;
                }
                for name in e.get_attribute_names() {
                    let name = name.as_string().unwrap_or_default();
                    if !keeps(&tag, &name, &e.get_attribute(&name).unwrap_or_default()) {
                        let _ = e.remove_attribute(&name);
                    }
                }
                if tag == "a" {
                    let _ = e.set_attribute("target", "_blank");
                    let _ = e.set_attribute("rel", "noopener noreferrer nofollow");
                }
                walk(&e);
            }
            _ => {
                let _ = parent.remove_child(&n);
            }
        }
    }
}

/// The text is read in a document of its own, where no script runs and nothing is loaded.
pub fn clean(html: &str) -> String {
    let document = web_sys::DomParser::new()
        .and_then(|p| p.parse_from_string(html, web_sys::SupportedType::TextHtml));
    let Some(body) = document.ok().and_then(|d| d.body()) else {
        return String::new();
    };
    walk(&body);
    body.inner_html()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_formatting_is_kept() {
        assert!(keeps("a", "href", "https://a.b") && keeps("td", "colspan", "2"));
        for (t, a, v) in [
            ("a", "href", "javascript:alert(1)"),
            ("img", "onerror", "alert(1)"),
            ("p", "style", "position:fixed"),
            ("div", "class", "mask"),
            ("img", "srcset", "x"),
        ] {
            assert!(!keeps(t, a, v), "{t} {a}");
        }
        for t in [
            "script", "style", "iframe", "form", "input", "svg", "math", "template", "link",
            "object",
        ] {
            assert!(!KEPT.contains(&t), "{t}");
        }
    }
}
