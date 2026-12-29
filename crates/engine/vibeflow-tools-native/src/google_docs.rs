//! Google Docs tools: creation, reading and changes of the documents of the connected Google
//! account.

use crate::account::{AccountTool, Action, Arg, Service, google, google_id, kept};
use crate::{arg_bool, arg_str, arg_u64};
use reqwest::Method;
use serde_json::{Value, json};
use vibeflow_node_api::NodeError;
use vibeflow_node_api::runtime::ToolCallContext;

pub const GOOGLE_DOCS: &str = "googleDocsTool";

const DOCUMENT: Arg = (
    "documentId",
    "string",
    "Identifier or address of the document",
    true,
);
const INDEX: Arg = (
    "index",
    "integer",
    "Position given by get_document, 1 for the beginning (default)",
    false,
);
const IMAGE: &str = "Public address of a PNG, JPEG or GIF image";
const TABS: Arg = (
    "includeTabsContent",
    "boolean",
    "true: every tab; false: the first one",
    false,
);
const CASE: Arg = (
    "matchCase",
    "boolean",
    "true: capitals and small letters differ",
    false,
);

const ACTIONS: &[Action] = &[
    Action {
        action: "createDocument",
        function: "create_document",
        description: "Creates a document, with an optional text, image and table, in this order",
        args: &[
            ("title", "string", "Title of the document", true),
            ("text", "string", "Text, without formatting", false),
            ("imageUrl", "string", IMAGE, false),
            ("rows", "integer", "Rows of the table", false),
            ("columns", "integer", "Columns of the table", false),
        ],
    },
    Action {
        action: "getDocument",
        function: "get_document",
        description: "Reads a document piece by piece, with the positions that the other functions need",
        args: &[DOCUMENT, TABS],
    },
    Action {
        action: "updateDocument",
        function: "update_document",
        description: "Inserts a text, an image and a table at a position, then replaces a text everywhere. Give only what is needed.",
        args: &[
            DOCUMENT,
            ("text", "string", "Text to insert", false),
            INDEX,
            (
                "replaceText",
                "string",
                "Text to look for, replaced everywhere",
                false,
            ),
            (
                "newText",
                "string",
                "Text put in its place. Empty: the text is removed.",
                false,
            ),
            CASE,
            ("imageUrl", "string", IMAGE, false),
            ("rows", "integer", "Rows of the table to insert", false),
            (
                "columns",
                "integer",
                "Columns of the table to insert",
                false,
            ),
        ],
    },
    Action {
        action: "insertText",
        function: "insert_text",
        description: "Inserts a text at a position",
        args: &[DOCUMENT, ("text", "string", "Text to insert", true), INDEX],
    },
    Action {
        action: "replaceText",
        function: "replace_text",
        description: "Replaces a text everywhere in a document",
        args: &[
            DOCUMENT,
            ("replaceText", "string", "Text to look for", true),
            (
                "newText",
                "string",
                "Text put in its place. Empty: the text is removed.",
                false,
            ),
            CASE,
        ],
    },
    Action {
        action: "appendText",
        function: "append_text",
        description: "Adds a text at the end of a document. Start it with a line break to make a new paragraph.",
        args: &[DOCUMENT, ("text", "string", "Text to add", true)],
    },
    Action {
        action: "getTextContent",
        function: "get_text_content",
        description: "Reads the text of a document",
        args: &[DOCUMENT, TABS],
    },
    Action {
        action: "insertImage",
        function: "insert_image",
        description: "Inserts an image at a position",
        args: &[DOCUMENT, ("imageUrl", "string", IMAGE, true), INDEX],
    },
    Action {
        action: "createTable",
        function: "create_table",
        description: "Inserts an empty table at a position",
        args: &[
            DOCUMENT,
            ("rows", "integer", "Number of rows", true),
            ("columns", "integer", "Number of columns", true),
            INDEX,
        ],
    },
];

pub(crate) static SERVICE: Service = Service {
    node: GOOGLE_DOCS,
    label: "Google Docs",
    host: "Google",
    base: |env, _| google(env, "https://docs.googleapis.com", "/v1"),
    type_input: "",
    kinds: &[("", "actions", ACTIONS)],
    input: |_, arg| arg.to_string(),
};

pub(crate) async fn run(
    t: &AccountTool,
    args: &Value,
    ctx: &ToolCallContext,
) -> Result<Value, NodeError> {
    let action = t.action.action;
    if action == "createDocument" {
        let changes = changes(t, args)?;
        let b = json!({"title": arg_str(args, "title").trim()});
        let v = t.send(Method::POST, &["documents"], Some(b), ctx).await?;
        let id = v["documentId"].as_str().unwrap_or("").to_string();
        if !changes.is_empty() {
            // The document exists: the agent must know it, not create it again.
            change(t, &id, changes, ctx).await.map_err(|e| {
                NodeError::Message(format!("{e} The empty document {id} was created."))
            })?;
        }
        return Ok(json!({"documentId": id, "title": v["title"], "url": address(&id)}));
    }
    let id = google_id(t, args, "documentId")?;
    if matches!(action, "getDocument" | "getTextContent") {
        let all = arg_bool(args, "includeTabsContent", false);
        let query = match all {
            true => vec![("includeTabsContent", "true".to_string())],
            false => vec![],
        };
        let v = t.get(&["documents", &id], &query, ctx).await?;
        let read = |body: &Value| match action {
            "getTextContent" => ("text", json!(text_of(body).trim_end())),
            _ => ("content", json!(pieces(body))),
        };
        let mut out = json!({"documentId": id, "title": v["title"], "url": address(&id)});
        if all {
            let list = tabs(&v["tabs"]).into_iter().map(|tab| {
                let (k, c) = read(&tab["documentTab"]["body"]["content"]);
                let mut r = json!({"title": tab["tabProperties"]["title"]});
                r[k] = c;
                r
            });
            out["tabs"] = list.collect();
        } else {
            let (k, c) = read(&v["body"]["content"]);
            out[k] = c;
        }
        return Ok(out);
    }
    let changes = changes(t, args)?;
    if changes.is_empty() {
        return Err(t.error("give at least one value to change"));
    }
    let v = change(t, &id, changes, ctx).await?;
    let replaced = v["replies"].as_array().into_iter().flatten().find_map(|r| {
        r.get("replaceAllText")
            .map(|r| r["occurrencesChanged"].as_u64().unwrap_or(0))
    });
    Ok(kept(json!({
        "documentId": id, "updated": true, "replaced": replaced, "url": address(&id),
    })))
}

fn address(id: &str) -> String {
    format!("https://docs.google.com/document/d/{id}/edit")
}

async fn change(
    t: &AccountTool,
    id: &str,
    requests: Vec<Value>,
    ctx: &ToolCallContext,
) -> Result<Value, NodeError> {
    let last = format!("{id}:batchUpdate");
    let b = json!({"requests": requests});
    t.send(Method::POST, &["documents", &last], Some(b), ctx)
        .await
}

/// Requests of the arguments. What is inserted at the same position goes in from the last to the
/// first, so that the reader finds the text, then the image, then the table. The replacement comes
/// last: before, it would move the positions.
fn changes(t: &AccountTool, args: &Value) -> Result<Vec<Value>, NodeError> {
    let place = if t.action.action == "appendText" {
        ("endOfSegmentLocation", json!({}))
    } else {
        let index = arg_u64(args, "index").unwrap_or(1).max(1);
        ("location", json!({"index": index}))
    };
    let insert = |name: &str, mut what: Value| {
        what[place.0] = place.1.clone();
        json!({ name: what })
    };
    let mut out = vec![];
    match (arg_u64(args, "rows"), arg_u64(args, "columns")) {
        (Some(r), Some(c)) if r > 0 && c > 0 => {
            out.push(insert("insertTable", json!({"rows": r, "columns": c})));
        }
        (None, None) => {}
        _ => return Err(t.error("a table needs rows and columns, 1 at least")),
    }
    let image = arg_str(args, "imageUrl").trim().to_string();
    if !image.is_empty() {
        if !image.starts_with("https://") && !image.starts_with("http://") {
            return Err(t.error("imageUrl is a public address that starts with https://"));
        }
        out.push(insert("insertInlineImage", json!({"uri": image})));
    }
    let text = arg_str(args, "text");
    if !text.is_empty() {
        out.push(insert("insertText", json!({"text": text})));
    }
    let old = arg_str(args, "replaceText");
    if !old.is_empty() {
        out.push(json!({"replaceAllText": {
            "containsText": {"text": old, "matchCase": arg_bool(args, "matchCase", false)},
            "replaceText": arg_str(args, "newText"),
        }}));
    }
    Ok(out)
}

/// Every tab, those inside another one included.
fn tabs(list: &Value) -> Vec<&Value> {
    list.as_array()
        .into_iter()
        .flatten()
        .flat_map(|t| std::iter::once(t).chain(tabs(&t["childTabs"])))
        .collect()
}

fn items(v: &Value) -> impl Iterator<Item = &Value> {
    v.as_array().into_iter().flatten()
}

fn paragraph(p: &Value) -> String {
    let mut out = String::new();
    if p["bullet"].is_object() {
        let level = p["bullet"]["nestingLevel"].as_u64().unwrap_or(0) as usize;
        out += &"  ".repeat(level);
        out += "- ";
    }
    for e in items(&p["elements"]) {
        if let Some(s) = e["textRun"]["content"].as_str() {
            out += s;
        } else if e["inlineObjectElement"].is_object() {
            out += "[image]";
        } else if let Some(s) = e["richLink"]["richLinkProperties"]["title"].as_str() {
            out += s;
        } else {
            let who = &e["person"]["personProperties"];
            out += who["name"].as_str().or(who["email"].as_str()).unwrap_or("");
        }
    }
    out
}

/// Rows of a table, their cells separated by « | ».
fn table(v: &Value) -> String {
    items(&v["tableRows"])
        .map(|r| {
            let cells: Vec<String> = items(&r["tableCells"])
                .map(|c| text_of(&c["content"]).trim().replace('\n', " "))
                .collect();
            cells.join(" | ") + "\n"
        })
        .collect()
}

fn text_of(content: &Value) -> String {
    items(content)
        .map(|e| {
            if e["paragraph"].is_object() {
                paragraph(&e["paragraph"])
            } else if e["table"].is_object() {
                table(&e["table"])
            } else {
                text_of(&e["tableOfContents"]["content"])
            }
        })
        .collect()
}

/// Paragraphs and tables with their positions.
fn pieces(content: &Value) -> Vec<Value> {
    items(content)
        .filter(|e| e["sectionBreak"].is_null())
        .map(|e| {
            let style = e["paragraph"]["paragraphStyle"]["namedStyleType"]
                .as_str()
                .filter(|s| *s != "NORMAL_TEXT");
            let kind = if e["table"].is_object() { "table" } else { "" };
            let mut v = kept(json!({
                "start": e["startIndex"], "end": e["endIndex"], "style": style, "type": kind,
            }));
            v["text"] = json!(text_of(&json!([e])).trim_end());
            v
        })
        .collect()
}
