//! # vibeflow-vars
//!
//! Resolution of agentflow V2 template variables (`MOTEUR_EXECUTION_AGENTFLOW_V2.md` §4):
//!
//! | Reference | Value |
//! |---|---|
//! | `{{question}}` | question (prefixed with the file content) |
//! | `{{$form.field}}` | form value |
//! | `{{$webhook.body.x}}` / `headers` / `query` | webhook payload |
//! | `{{file_attachment}}` | attached files content |
//! | `{{chat_history}}` | text history |
//! | `{{runtime_messages_length}}` | runtime history length |
//! | `{{loop_count}}` | counter of the most recent loop |
//! | `{{current_date_time}}` | ISO 8601 now |
//! | `{{$iteration}}`, `{{$iteration.path}}` | current iteration item |
//! | `{{$vars.NAME}}` | global variable |
//! | `{{$flow.state.key}}`, `{{$flow.sessionId}}` | flow config |
//! | `{{nodeId.output.path}}` | output of the last execution of the node |
//! | `{{nodeId}}` | `output.content` (or `output.http.data`) of the node |
//!
//! The resolver is pure: the caller provides a [`VarContext`].

use regex_lite::Regex;
use serde_json::{Map, Value};
use std::sync::OnceLock;

/// Everything a template may reference.
#[derive(Debug, Clone, Default)]
pub struct VarContext {
    pub question: String,
    pub form: Map<String, Value>,
    pub webhook: Option<Value>,
    pub file_attachment: String,
    pub chat_history: String,
    pub runtime_messages_length: usize,
    pub loop_count: Option<u64>,
    pub current_date_time: String,
    pub iteration: Option<Value>,
    /// Global variables (`$vars`).
    pub vars: Map<String, Value>,
    /// Flow configuration (`$flow`): `chatflowId`, `sessionId`, `chatId`, `state`, …
    pub flow: Map<String, Value>,
    /// Output of the last execution of each node, keyed by node id.
    pub node_outputs: Map<String, Value>,
}

fn template_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\{\{\s*([^{}]+?)\s*\}\}").expect("valid regex"))
}

/// Reads `a.b.c` / `a[0].b` in a JSON value.
pub fn get_json_path<'a>(root: &'a Value, path: &str) -> Option<&'a Value> {
    let mut cur = root;
    for raw in path.split('.') {
        if raw.is_empty() {
            continue;
        }
        let (key, rest) = match raw.find('[') {
            Some(i) => (&raw[..i], &raw[i..]),
            None => (raw, ""),
        };
        if !key.is_empty() {
            cur = match cur {
                Value::Object(m) => m.get(key)?,
                Value::Array(a) => a.get(key.parse::<usize>().ok()?)?,
                _ => return None,
            };
        }
        let mut r = rest;
        while let Some(s) = r.strip_prefix('[') {
            let end = s.find(']')?;
            let idx: usize = s[..end]
                .trim_matches(|c| c == '"' || c == '\'')
                .parse()
                .ok()?;
            cur = cur.as_array()?.get(idx)?;
            r = &s[end + 1..];
        }
    }
    Some(cur)
}

/// Renders a JSON value as template text: strings as-is, other values as compact JSON.
pub fn value_to_text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// Resolves one reference (content between the braces). Returns `None` when unknown, in which
/// case the original `{{ … }}` text is kept.
pub fn resolve_reference(reference: &str, ctx: &VarContext) -> Option<Value> {
    // Markdown escaping produced by the rich-text editor (`llmAgentflow\_0`).
    let r = reference.trim().replace("\\_", "_");
    let r = r.as_str();
    match r {
        "question" => return Some(Value::String(ctx.question.clone())),
        "file_attachment" => return Some(Value::String(ctx.file_attachment.clone())),
        "chat_history" => return Some(Value::String(ctx.chat_history.clone())),
        "runtime_messages_length" => return Some(Value::from(ctx.runtime_messages_length)),
        "loop_count" => return Some(Value::from(ctx.loop_count.unwrap_or(0))),
        "current_date_time" => return Some(Value::String(ctx.current_date_time.clone())),
        "$iteration" => return ctx.iteration.clone(),
        _ => {}
    }
    if let Some(path) = r.strip_prefix("$iteration.") {
        return ctx
            .iteration
            .as_ref()
            .and_then(|v| get_json_path(v, path))
            .cloned();
    }
    if let Some(path) = r.strip_prefix("$form.") {
        return get_json_path(&Value::Object(ctx.form.clone()), path).cloned();
    }
    if let Some(path) = r.strip_prefix("$webhook.") {
        return ctx
            .webhook
            .as_ref()
            .and_then(|v| get_json_path(v, path))
            .cloned();
    }
    if let Some(path) = r.strip_prefix("$vars.") {
        return get_json_path(&Value::Object(ctx.vars.clone()), path).cloned();
    }
    if let Some(path) = r.strip_prefix("$flow.") {
        return get_json_path(&Value::Object(ctx.flow.clone()), path).cloned();
    }
    // Node output references.
    let (node_id, rest) = match r.find('.') {
        Some(i) => (&r[..i], Some(&r[i + 1..])),
        None => (r, None),
    };
    let out = ctx.node_outputs.get(node_id)?;
    match rest {
        None => out
            .get("content")
            .filter(|c| !c.is_null())
            .or_else(|| out.get("http").and_then(|h| h.get("data")))
            .cloned()
            .or_else(|| Some(Value::String(String::new()))),
        Some(path) => {
            let path =
                path.strip_prefix("output.")
                    .unwrap_or(if path == "output" { "" } else { path });
            if path.is_empty() {
                Some(out.clone())
            } else {
                get_json_path(out, path).cloned()
            }
        }
    }
}

/// Replaces every `{{ … }}` reference of the text.
pub fn resolve_text(text: &str, ctx: &VarContext) -> String {
    template_re()
        .replace_all(
            text,
            |caps: &regex_lite::Captures| match resolve_reference(&caps[1], ctx) {
                Some(v) => value_to_text(&v),
                None => caps[0].to_string(),
            },
        )
        .into_owned()
}

/// Resolves recursively every string inside a JSON value.
pub fn resolve_value(v: &Value, ctx: &VarContext) -> Value {
    match v {
        Value::String(s) if s.contains("{{") => Value::String(resolve_text(s, ctx)),
        Value::Array(a) => Value::Array(a.iter().map(|x| resolve_value(x, ctx)).collect()),
        Value::Object(m) => Value::Object(
            m.iter()
                .map(|(k, x)| (k.clone(), resolve_value(x, ctx)))
                .collect(),
        ),
        other => other.clone(),
    }
}

/// Replaces `{{ output }}` / `{{ output.path }}` by the node output (`processTemplateVariables`,
/// used for `UpdateState` values after execution).
pub fn resolve_output_template(text: &str, output: &Value) -> Value {
    let trimmed = text.trim();
    if let Some(caps) = template_re().captures(trimmed) {
        if caps.get(0).map(|m| m.as_str()) == Some(trimmed) {
            let r = caps[1].trim();
            if r == "output" {
                return output
                    .get("content")
                    .cloned()
                    .unwrap_or_else(|| output.clone());
            }
            if let Some(p) = r.strip_prefix("output.") {
                return get_json_path(output, p).cloned().unwrap_or(Value::Null);
            }
        }
    }
    let replaced = template_re().replace_all(text, |caps: &regex_lite::Captures| {
        let r = caps[1].trim();
        if r == "output" {
            value_to_text(output.get("content").unwrap_or(output))
        } else if let Some(p) = r.strip_prefix("output.") {
            get_json_path(output, p)
                .map(value_to_text)
                .unwrap_or_default()
        } else {
            caps[0].to_string()
        }
    });
    Value::String(replaced.into_owned())
}

/// Converts the legacy rich-text HTML of the editor to plain text / light Markdown before
/// resolution (§4: content starting with `<p>`, `<div>`, `<h1-6>`, lists, …).
pub fn html_to_markdown(s: &str) -> String {
    let t = s.trim_start();
    let is_html = [
        "<p",
        "<div",
        "<h1",
        "<h2",
        "<h3",
        "<h4",
        "<h5",
        "<h6",
        "<ul",
        "<ol",
        "<blockquote",
        "<pre",
        "<table",
    ]
    .iter()
    .any(|p| t.starts_with(p));
    if !is_html {
        return s.to_string();
    }
    static TAGS: OnceLock<Regex> = OnceLock::new();
    let tags = TAGS.get_or_init(|| Regex::new(r"<[^>]+>").expect("valid regex"));
    let with_breaks = t
        .replace("<br>", "\n")
        .replace("<br/>", "\n")
        .replace("<br />", "\n")
        .replace("</p>", "\n")
        .replace("</div>", "\n")
        .replace("<li>", "- ")
        .replace("</li>", "\n");
    let stripped = tags.replace_all(&with_breaks, "");
    stripped
        .replace("&nbsp;", " ")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&amp;", "&")
        .trim_end()
        .to_string()
}

/// Lists the references used by a text (`{{ x }}` → `x`), used by the variable picker.
pub fn references(text: &str) -> Vec<String> {
    template_re()
        .captures_iter(text)
        .map(|c| c[1].trim().to_string())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn ctx() -> VarContext {
        let mut c = VarContext {
            question: "hello".into(),
            current_date_time: "2026-12-14T00:00:00Z".into(),
            ..Default::default()
        };
        c.vars.insert("API".into(), json!("secret"));
        c.flow.insert("state".into(), json!({"topic": "rust"}));
        c.flow.insert("sessionId".into(), json!("s1"));
        c.form.insert("name".into(), json!("Ann"));
        c.node_outputs.insert(
            "llmAgentflow_0".into(),
            json!({"content": "answer", "usage": {"total": 3}}),
        );
        c.node_outputs.insert(
            "httpAgentflow_0".into(),
            json!({"http": {"data": {"ok": true}}}),
        );
        c.iteration = Some(json!({"name": "it"}));
        c
    }

    #[test]
    fn resolves_all_kinds() {
        let c = ctx();
        assert_eq!(
            resolve_text("Q: {{question}} {{ $vars.API }}", &c),
            "Q: hello secret"
        );
        assert_eq!(
            resolve_text("{{$flow.state.topic}}/{{$flow.sessionId}}", &c),
            "rust/s1"
        );
        assert_eq!(resolve_text("{{$form.name}}", &c), "Ann");
        assert_eq!(resolve_text("{{llmAgentflow_0}}", &c), "answer");
        assert_eq!(resolve_text("{{llmAgentflow\\_0}}", &c), "answer");
        assert_eq!(
            resolve_text("{{llmAgentflow_0.output.usage.total}}", &c),
            "3"
        );
        assert_eq!(resolve_text("{{httpAgentflow_0}}", &c), "{\"ok\":true}");
        assert_eq!(resolve_text("{{$iteration.name}}", &c), "it");
        assert_eq!(resolve_text("{{unknown}}", &c), "{{unknown}}");
    }

    #[test]
    fn output_templates() {
        let out = json!({"content": "x", "n": 5});
        assert_eq!(resolve_output_template("{{ output }}", &out), json!("x"));
        assert_eq!(resolve_output_template("{{output.n}}", &out), json!(5));
        assert_eq!(
            resolve_output_template("v={{output.n}}", &out),
            json!("v=5")
        );
    }

    #[test]
    fn html_conversion() {
        assert_eq!(
            html_to_markdown("<p>Hi {{question}}</p><p>bye</p>"),
            "Hi {{question}}\nbye"
        );
        assert_eq!(html_to_markdown("plain"), "plain");
    }
}
