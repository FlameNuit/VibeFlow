//! Google Drive tools: files, folders, search and sharing of the connected Google account.

use crate::account::{AccountTool, Action, Arg, Service, google, google_id, kept};
use crate::gmail::{is_html, names};
use crate::outlook::listed;
use crate::{arg_bool, arg_str, arg_u64};
use reqwest::Method;
use serde_json::{Map, Value, json};
use vibeflow_node_api::NodeError;
use vibeflow_node_api::runtime::ToolCallContext;
use vibeflow_rag::SourceFile;

pub const GOOGLE_DRIVE: &str = "googleDriveTool";
const FOLDER: &str = "application/vnd.google-apps.folder";
const NATIVE: &str = "application/vnd.google-apps.";
/// Largest file whose text is read.
const MAX_FILE: u64 = 50 * 1024 * 1024;

const FILE: Arg = (
    "fileId",
    "string",
    "Identifier given by a list or a search, or address of the file",
    true,
);
const INSIDE: Arg = (
    "folderId",
    "string",
    "Identifier or address of the folder; root is the main folder",
    true,
);
const PARENT: Arg = (
    "parents",
    "string",
    "Identifier of the folder that receives it. Empty: the main folder.",
    false,
);
const SHARED: Arg = (
    "supportsAllDrives",
    "boolean",
    "true when it is in a shared drive",
    false,
);
const ALL_DRIVES: Arg = (
    "includeItemsFromAllDrives",
    "boolean",
    "true: the shared drives too",
    false,
);
const SIZE: Arg = (
    "pageSize",
    "integer",
    "Maximum number of results (default 10, at most 1000)",
    false,
);
const ORDER: Arg = (
    "orderBy",
    "string",
    "name, createdTime, modifiedTime, quotaBytesUsed or folder; add desc for the reverse: modifiedTime desc",
    false,
);
const QUERY: &str = "Search with the syntax of Drive, for example: name contains 'budget', fullText contains 'invoice', mimeType = 'application/pdf', modifiedTime > '2026-01-15T00:00:00', 'ada@example.com' in owners. Conditions are joined by and, or.";

const FILES: &[Action] = &[
    Action {
        action: "listFiles",
        function: "list_files",
        description: "Lists the files and folders. The trash is left out unless the search names it.",
        args: &[
            SIZE,
            ORDER,
            ("query", "string", QUERY, false),
            (
                "fields",
                "string",
                "Fields to give, for example files(id,name,mimeType)",
                false,
            ),
            ALL_DRIVES,
            SHARED,
        ],
    },
    Action {
        action: "getFile",
        function: "get_file",
        description: "Gives the name, the type, the dates and the address of a file. Its content is given by download_file.",
        args: &[
            FILE,
            (
                "fields",
                "string",
                "Fields to give, for example id,name,mimeType",
                false,
            ),
            SHARED,
        ],
    },
    Action {
        action: "createFile",
        function: "create_file",
        description: "Creates a text file, or a Google document or spreadsheet from a text",
        args: &[
            ("name", "string", "Name of the file", true),
            (
                "content",
                "string",
                "Content, as text. Empty: an empty file.",
                false,
            ),
            (
                "mimeType",
                "string",
                "Type: text/plain, text/markdown, text/csv... application/vnd.google-apps.document makes a Google document, application/vnd.google-apps.spreadsheet a spreadsheet from CSV",
                false,
            ),
            PARENT,
            ("description", "string", "Description", false),
            SHARED,
        ],
    },
    Action {
        action: "updateFile",
        function: "update_file",
        description: "Renames, describes, moves, stars or puts a file in the trash. Its content does not change.",
        args: &[
            FILE,
            ("name", "string", "New name", false),
            ("description", "string", "New description", false),
            (
                "parents",
                "string",
                "Identifier of the folder where it goes",
                false,
            ),
            ("starred", "boolean", "true: with a star", false),
            (
                "trashed",
                "boolean",
                "true: in the trash; false: out of it",
                false,
            ),
            SHARED,
        ],
    },
    Action {
        action: "deleteFile",
        function: "delete_file",
        description: "Deletes a file for good, without the trash. To be able to restore it, use update_file with trashed.",
        args: &[FILE, SHARED],
    },
    Action {
        action: "copyFile",
        function: "copy_file",
        description: "Copies a file",
        args: &[
            FILE,
            (
                "name",
                "string",
                "Name of the copy. Empty: chosen by Google.",
                false,
            ),
            PARENT,
            SHARED,
        ],
    },
    Action {
        action: "downloadFile",
        function: "download_file",
        description: "Reads the text of a file: Google documents, spreadsheets and slides, Office, PDF and text files",
        args: &[
            FILE,
            (
                "acknowledgeAbuse",
                "boolean",
                "true: accepts to read a file that Google reports as dangerous",
                false,
            ),
            SHARED,
        ],
    },
];

const FOLDERS: &[Action] = &[
    Action {
        action: "createFolder",
        function: "create_folder",
        description: "Creates a folder",
        args: &[
            ("name", "string", "Name of the folder", true),
            PARENT,
            ("description", "string", "Description", false),
            SHARED,
        ],
    },
    Action {
        action: "listFolderContents",
        function: "list_folder_contents",
        description: "Lists the files and the folders of a folder",
        args: &[INSIDE, SIZE, ORDER, ALL_DRIVES, SHARED],
    },
    Action {
        action: "deleteFolder",
        function: "delete_folder",
        description: "Deletes a folder and all it contains for good, without the trash",
        args: &[
            (
                INSIDE.0,
                INSIDE.1,
                "Identifier or address of the folder",
                true,
            ),
            SHARED,
        ],
    },
];

const SEARCH: &[Action] = &[Action {
    action: "searchFiles",
    function: "search_files",
    description: "Searches the files. The trash is left out unless the search names it.",
    args: &[
        ("query", "string", QUERY, true),
        SIZE,
        ORDER,
        ALL_DRIVES,
        SHARED,
    ],
}];

const SHARE: &[Action] = &[
    Action {
        action: "shareFile",
        function: "share_file",
        description: "Shares a file or a folder",
        args: &[
            FILE,
            (
                "role",
                "string",
                "Right given: reader, commenter, writer or owner",
                true,
            ),
            (
                "type",
                "string",
                "To whom: user, group, domain or anyone (every person who has the link)",
                true,
            ),
            (
                "emailAddress",
                "string",
                "Address of the user or of the group",
                false,
            ),
            ("domain", "string", "Domain, for the type domain", false),
            (
                "allowFileDiscovery",
                "boolean",
                "true: a search can find the file, for the types domain and anyone",
                false,
            ),
            (
                "sendNotificationEmail",
                "boolean",
                "false: the person receives no email (default true)",
                false,
            ),
            ("emailMessage", "string", "Text added to the email", false),
            SHARED,
        ],
    },
    Action {
        action: "getPermissions",
        function: "get_permissions",
        description: "Lists who may open a file or a folder",
        args: &[FILE, SHARED],
    },
    Action {
        action: "removePermission",
        function: "remove_permission",
        description: "Stops sharing a file or a folder with someone",
        args: &[
            FILE,
            (
                "permissionId",
                "string",
                "Identifier given by get_permissions",
                true,
            ),
            SHARED,
        ],
    },
];

pub(crate) static SERVICE: Service = Service {
    node: GOOGLE_DRIVE,
    label: "Google Drive",
    host: "Google",
    base: |env, _| google(env, "https://www.googleapis.com", API),
    type_input: "driveType",
    kinds: &[
        ("file", "fileActions", FILES),
        ("folder", "folderActions", FOLDERS),
        ("search", "searchActions", SEARCH),
        ("share", "shareActions", SHARE),
    ],
    input: |action, arg| {
        match (action, arg) {
            // The form has no input for these: a value of another action must not apply.
            ("updateFile", "name" | "parents") | ("listFiles", "query") => "",
            (_, "name") => "fileName",
            (_, "content") => "fileContent",
            (_, "parents") => "parentFolderId",
            (_, "query") => "searchQuery",
            (_, "pageSize") => "maxResults",
            (_, "role") => "shareRole",
            (_, "type") => "shareType",
            (_, "domain") => "domainName",
            (_, arg) => arg,
        }
        .to_string()
    },
};

const API: &str = "/drive/v3";
const FIELDS: &str = "id,name,mimeType,description,size,parents,createdTime,modifiedTime,webViewLink,owners(emailAddress),shared,starred,trashed";
const PERMISSION: &str = "id,type,role,emailAddress,displayName,domain";

pub(crate) async fn run(
    t: &AccountTool,
    args: &Value,
    ctx: &ToolCallContext,
) -> Result<Value, NodeError> {
    let a = |k: &str| arg_str(args, k).trim().to_string();
    let file = match t.action.args.iter().any(|x| x.0 == "fileId") {
        true => google_id(t, args, "fileId")?,
        false => String::new(),
    };
    let one = ["files", file.as_str()];
    let query = |fields: &str| {
        let mut q = vec![("fields", fields.to_string())];
        if arg_bool(args, "supportsAllDrives", false) {
            q.push(("supportsAllDrives", "true".into()));
        }
        q
    };
    match t.action.action {
        "listFiles" | "searchFiles" => list(t, args, &a("query"), ctx).await,
        "listFolderContents" => {
            let folder = google_id(t, args, "folderId")?;
            list(t, args, &format!("'{folder}' in parents"), ctx).await
        }
        "getFile" => {
            let fields = a("fields");
            if fields.is_empty() {
                Ok(shown(&t.get(&one, &query(FIELDS), ctx).await?))
            } else {
                t.get(&one, &query(&fields), ctx).await
            }
        }
        "createFile" | "createFolder" => create(t, args, query(FIELDS), ctx).await,
        "copyFile" => {
            let mut b = Map::new();
            if !a("name").is_empty() {
                b.insert("name".into(), json!(a("name")));
            }
            if let Some(p) = parents(t, args)? {
                b.insert("parents".into(), p);
            }
            let url = t.url(&["files", &file, "copy"], &query(FIELDS))?;
            let b = Value::Object(b);
            Ok(shown(&t.request(Method::POST, url, Some(&b), ctx).await?))
        }
        "updateFile" => {
            let mut b = Map::new();
            for k in ["name", "description"] {
                if !a(k).is_empty() {
                    b.insert(k.into(), json!(a(k)));
                }
            }
            for k in ["starred", "trashed"] {
                if !a(k).is_empty() {
                    b.insert(k.into(), json!(arg_bool(args, k, false)));
                }
            }
            let mut q = query(FIELDS);
            if let Some(new) = parents(t, args)? {
                // A file has one folder: it leaves the old one.
                let old = t.get(&one, &query("parents"), ctx).await?;
                q.push(("addParents", joined(&new)));
                if !joined(&old["parents"]).is_empty() {
                    q.push(("removeParents", joined(&old["parents"])));
                }
            } else if b.is_empty() {
                return Err(t.error("give at least one value to change"));
            }
            let url = t.url(&one, &q)?;
            let b = Value::Object(b);
            Ok(shown(&t.request(Method::PATCH, url, Some(&b), ctx).await?))
        }
        "deleteFile" | "deleteFolder" => {
            let id = if file.is_empty() {
                google_id(t, args, "folderId")?
            } else {
                file
            };
            if id == "root" {
                return Err(t.error("the main folder cannot be deleted"));
            }
            let url = t.url(&["files", &id], &query("id")[1..])?;
            t.request(Method::DELETE, url, None, ctx).await?;
            Ok(json!({"id": id, "deleted": true}))
        }
        "downloadFile" => download(t, args, &one, query("id,name,mimeType,size"), ctx).await,
        "shareFile" => share(t, args, &file, query(PERMISSION), ctx).await,
        "getPermissions" => {
            let mut q = query(&format!("nextPageToken,permissions({PERMISSION})"));
            q.push(("pageSize", "100".into()));
            let path = ["files", &file, "permissions"];
            let (rows, more) = t.google_list(&path, q, "permissions", 1000, ctx).await?;
            Ok(listed("permissions", rows.into_iter().map(kept), more))
        }
        _ => {
            let id = a("permissionId");
            let url = t.url(&["files", &file, "permissions", &id], &query("id")[1..])?;
            t.request(Method::DELETE, url, None, ctx).await?;
            Ok(json!({"fileId": file, "permissionId": id, "removed": true}))
        }
    }
}

async fn list(
    t: &AccountTool,
    args: &Value,
    search: &str,
    ctx: &ToolCallContext,
) -> Result<Value, NodeError> {
    let max = arg_u64(args, "pageSize").unwrap_or(10).clamp(1, 1000) as usize;
    let q = match search {
        "" => "trashed = false".to_string(),
        s if s.contains("trashed") => s.to_string(),
        s => format!("({s}) and trashed = false"),
    };
    let own = arg_str(args, "fields").trim().to_string();
    let fields = match own.as_str() {
        "" => format!("nextPageToken,files({FIELDS})"),
        f if f == "*" || f.contains("nextPageToken") => f.to_string(),
        f => format!("nextPageToken,{f}"),
    };
    let mut query = vec![("q", q), ("pageSize", max.to_string()), ("fields", fields)];
    let order = arg_str(args, "orderBy").trim().to_string();
    if !order.is_empty() {
        query.push(("orderBy", order));
    }
    let everywhere = arg_bool(args, "includeItemsFromAllDrives", false);
    if everywhere {
        query.push(("includeItemsFromAllDrives", "true".into()));
        query.push(("corpora", "allDrives".into()));
    }
    if everywhere || arg_bool(args, "supportsAllDrives", false) {
        query.push(("supportsAllDrives", "true".into()));
    }
    let (rows, more) = t.google_list(&["files"], query, "files", max, ctx).await?;
    let rows = rows
        .into_iter()
        .map(|f| if own.is_empty() { shown(&f) } else { f });
    Ok(listed("files", rows, more))
}

/// Folders of the arguments.
fn parents(t: &AccountTool, args: &Value) -> Result<Option<Value>, NodeError> {
    let ids = names(args.get("parents"))
        .iter()
        .map(|p| google_id(t, &json!({"parents": p}), "parents"))
        .collect::<Result<Vec<_>, _>>()?;
    Ok((!ids.is_empty()).then(|| json!(ids)))
}

fn joined(list: &Value) -> String {
    names(Some(list)).join(",")
}

async fn create(
    t: &AccountTool,
    args: &Value,
    mut query: Vec<(&str, String)>,
    ctx: &ToolCallContext,
) -> Result<Value, NodeError> {
    let a = |k: &str| arg_str(args, k).trim().to_string();
    let content = arg_str(args, "content");
    let mut mime = a("mimeType");
    if t.action.action == "createFolder" {
        mime = FOLDER.into();
    } else if mime.is_empty() {
        mime = by_name(&a("name")).into();
    }
    let mut b = json!({"name": a("name"), "mimeType": mime, "description": a("description")});
    if let Some(p) = parents(t, args)? {
        b["parents"] = p;
    }
    let b = kept(b);
    if content.is_empty() {
        let url = t.url(&["files"], &query)?;
        return Ok(shown(&t.request(Method::POST, url, Some(&b), ctx).await?));
    }
    // What is sent; Google turns it into the type of the file.
    let sent = match mime.strip_prefix(NATIVE) {
        Some("spreadsheet") => "text/csv",
        Some("document") if is_html(&content) => "text/html",
        Some("document" | "presentation") => "text/plain",
        Some(_) => return Err(t.error(format!("{mime} cannot be made from a text"))),
        None if textual(&mime) => &mime,
        None => {
            return Err(t.error(format!(
                "a text cannot be saved as {mime}. Use a text type, or {NATIVE}document"
            )));
        }
    };
    let mut boundary = String::from("vibeflow");
    while content.contains(&boundary) {
        boundary.push_str("-x");
    }
    let data = format!(
        "--{boundary}\r\nContent-Type: application/json; charset=UTF-8\r\n\r\n{b}\r\n--{boundary}\r\nContent-Type: {sent}; charset=UTF-8\r\n\r\n{content}\r\n--{boundary}--\r\n"
    );
    query.push(("uploadType", "multipart".into()));
    let host = t.base.strip_suffix(API).unwrap_or(&t.base);
    let url = t.url_at(&format!("{host}/upload{API}"), &["files"], &query)?;
    let kind = format!("multipart/related; boundary={boundary}");
    let body = Some((kind, data.into_bytes()));
    let v = t.exchange(Method::POST, url, body, ctx).await?;
    Ok(shown(&serde_json::from_slice(&v).unwrap_or_default()))
}

/// Type of a text file, from its name.
fn by_name(name: &str) -> &'static str {
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_lowercase());
    match ext.as_deref() {
        Some("md" | "markdown") => "text/markdown",
        Some("csv") => "text/csv",
        Some("html" | "htm") => "text/html",
        Some("json") => "application/json",
        Some("xml") => "application/xml",
        _ => "text/plain",
    }
}

/// `mime` goes into a header: only the characters of a type are accepted.
fn textual(mime: &str) -> bool {
    let safe = |c: char| c.is_ascii_alphanumeric() || "/+-._".contains(c);
    let known = ["json", "xml", "yaml", "javascript", "x-sh", "sql"];
    mime.chars().all(safe)
        && (mime.starts_with("text/")
            || mime == "image/svg+xml"
            || (mime.starts_with("application/") && !mime.contains("openxml"))
                && known.iter().any(|k| mime.ends_with(k)))
}

/// Text of a file.
async fn download(
    t: &AccountTool,
    args: &Value,
    path: &[&str],
    query: Vec<(&str, String)>,
    ctx: &ToolCallContext,
) -> Result<Value, NodeError> {
    const OFFICE: &str = "application/vnd.openxmlformats-officedocument.";
    let f = t.get(path, &query, ctx).await?;
    let text = |k: &str| f[k].as_str().unwrap_or("").to_string();
    let (name, mime) = (text("name"), text("mimeType"));
    let size: u64 = text("size").parse().unwrap_or(0);
    if size > MAX_FILE {
        return Err(t.error(format!("{name} is too large ({} MB)", size / 1024 / 1024)));
    }
    let mut query: Vec<(&str, String)> = query[1..].to_vec();
    // Name that says how to read the file, and address of its content.
    let (file, url) = match mime.strip_prefix(NATIVE) {
        Some(kind) => {
            let (to, ext) = match kind {
                "document" => ("text/markdown".to_string(), "md"),
                "spreadsheet" => (format!("{OFFICE}spreadsheetml.sheet"), "xlsx"),
                "presentation" => (format!("{OFFICE}presentationml.presentation"), "pptx"),
                "folder" => {
                    return Err(t.error(format!(
                        "{name} is a folder: read it with list_folder_contents"
                    )));
                }
                _ => return Err(t.error(format!("{name}: a Google {kind} has no text to read"))),
            };
            let url = t.url(&[path[0], path[1], "export"], &[("mimeType", to)])?;
            (format!("file.{ext}"), url)
        }
        None => {
            query.push(("alt", "media".into()));
            if arg_bool(args, "acknowledgeAbuse", false) {
                query.push(("acknowledgeAbuse", "true".into()));
            }
            let file = match mime.as_str() {
                "application/pdf" => "file.pdf".to_string(),
                "text/html" => "file.html".into(),
                m if textual(m) => "file.txt".into(),
                m if m.contains("wordprocessingml.document") => "file.docx".into(),
                m if m.contains("spreadsheetml.sheet") => "file.xlsx".into(),
                m if m.contains("presentationml.presentation") => "file.pptx".into(),
                m if ["image/", "audio/", "video/"]
                    .iter()
                    .any(|k| m.starts_with(k)) =>
                {
                    return Err(t.error(format!("{name} ({m}) has no text to read")));
                }
                _ => name.clone(),
            };
            (file, t.url(path, &query)?)
        }
    };
    let data = t.exchange(Method::GET, url, None, ctx).await?;
    let source = SourceFile { name: file, data };
    let none = Map::new();
    let docs = vibeflow_rag::load("fileLoader", &none, &none, vec![source])
        .await
        .map_err(|e| t.error(format!("{name}: {e}")))?;
    let content: Vec<&str> = docs.iter().map(|d| d.page_content.trim()).collect();
    Ok(json!({"id": f["id"], "name": name, "mimeType": mime, "content": content.join("\n\n")}))
}

async fn share(
    t: &AccountTool,
    args: &Value,
    file: &str,
    mut query: Vec<(&str, String)>,
    ctx: &ToolCallContext,
) -> Result<Value, NodeError> {
    let a = |k: &str| arg_str(args, k).trim().to_string();
    let (role, kind) = (a("role"), a("type"));
    let mut b = json!({"role": role, "type": kind});
    let person = matches!(kind.as_str(), "user" | "group");
    let needed = match kind.as_str() {
        "user" | "group" => "emailAddress",
        "domain" => "domain",
        "anyone" => "",
        _ => return Err(t.error("type is one of: user, group, domain, anyone")),
    };
    if !needed.is_empty() {
        if a(needed).is_empty() {
            return Err(t.error(format!("{needed} is required for the type {kind}")));
        }
        b[needed] = json!(a(needed));
    }
    if !person && arg_bool(args, "allowFileDiscovery", false) {
        b["allowFileDiscovery"] = json!(true);
    }
    let owner = role == "owner";
    if owner {
        // Google wants to be told that the account loses the file, and always writes to the new owner.
        query.push(("transferOwnership", "true".into()));
    }
    if person {
        let mail = owner || arg_bool(args, "sendNotificationEmail", true);
        query.push(("sendNotificationEmail", mail.to_string()));
        if mail && !a("emailMessage").is_empty() {
            query.push(("emailMessage", a("emailMessage")));
        }
    }
    let url = t.url(&["files", file, "permissions"], &query)?;
    Ok(kept(t.request(Method::POST, url, Some(&b), ctx).await?))
}

fn shown(f: &Value) -> Value {
    let owners: Vec<&Value> = f["owners"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|o| &o["emailAddress"])
        .collect();
    let mut v = json!({
        "id": f["id"], "name": f["name"], "mimeType": f["mimeType"], "description": f["description"],
        "size": f["size"], "parents": f["parents"], "createdTime": f["createdTime"],
        "modifiedTime": f["modifiedTime"], "webViewLink": f["webViewLink"], "owners": owners,
    });
    for k in ["shared", "starred", "trashed"] {
        if f[k] == true {
            v[k] = json!(true);
        }
    }
    kept(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn types_of_text_files() {
        for (mime, ok) in [
            ("text/x-rust", true),
            ("application/json", true),
            ("application/atom+xml", true),
            ("application/pdf", false),
            ("image/png", false),
            (
                "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
                false,
            ),
            ("text/plain\r\nX: y", false),
        ] {
            assert_eq!(textual(mime), ok, "{mime}");
        }
        assert_eq!(by_name("Notes.MD"), "text/markdown");
        assert_eq!(by_name("notes"), "text/plain");
    }
}
