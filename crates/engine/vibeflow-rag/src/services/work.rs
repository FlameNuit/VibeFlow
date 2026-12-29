//! Records and pages of the work services: Airtable, Confluence, Figma, GitHub, Jira, Notion.

use super::{Docs, MAX_ITEMS, Service, items, lines, part, shown, string};
use crate::formats::{self, Kind};
use crate::{RagError, SourceFile, blocking, document, fail, flag, html, number};
use futures::{StreamExt, TryStreamExt};
use reqwest::RequestBuilder;
use serde_json::{Map, Value, json};
use std::collections::{HashSet, VecDeque};
use vibeflow_node_api::Document;

fn add(d: &mut Document, meta: impl IntoIterator<Item = (&'static str, String)>) {
    for (k, v) in meta {
        if !v.is_empty() {
            d.metadata.insert(k.into(), json!(v));
        }
    }
}

// ------------------------------------------------------------------ Airtable

/// One document per record.
pub async fn airtable(s: &Service<'_>) -> Docs {
    let key = s.key("accessToken")?;
    let (base, table) = (
        s.need("baseId", "the base id")?,
        s.need("tableId", "the table id")?,
    );
    let url = format!(
        "{}/v0/{}/{}",
        s.address("", "https://api.airtable.com")?,
        part(&base),
        part(&table)
    );
    let mut query: Vec<(&str, String)> = vec![];
    for (name, k) in [("view", "viewId"), ("filterByFormula", "filterByFormula")] {
        let v = s.cfg(k);
        if !v.is_empty() {
            query.push((name, v));
        }
    }
    query.extend(s.list("fields").into_iter().map(|f| ("fields[]", f)));
    let all = !s.config.contains_key("returnAll") || flag(s.config, "returnAll");
    let max = match number(s.config, "limit") {
        Some(n) if !all && n > 0 => n,
        None if !all => 100,
        _ => MAX_ITEMS,
    };
    let view = s.cfg("viewId");
    let source = format!("https://airtable.com/{base}/{table}/{view}");
    let source = source.trim_end_matches('/');
    let mut out: Vec<Document> = vec![];
    let mut offset = String::new();
    loop {
        let mut q = query.clone();
        q.push(("pageSize", (max - out.len()).min(100).to_string()));
        if !offset.is_empty() {
            q.push(("offset", offset));
        }
        let v = s
            .json(|| s.client.get(&url).query(&q).bearer_auth(&key))
            .await?;
        for r in items(&v, "/records") {
            let fields = r["fields"].as_object().cloned().unwrap_or_default();
            out.push(document(
                lines(fields.iter().map(|(k, v)| (k.as_str(), shown(v)))),
                [("source", json!(source)), ("recordId", r["id"].clone())],
            ));
        }
        offset = string(&v["offset"]);
        if offset.is_empty() || out.len() >= max {
            out.truncate(max);
            return Ok(out);
        }
    }
}

// ------------------------------------------------------------------ Confluence

/// Text of a page in the storage format. The blocks of code are in CDATA sections, which HTML
/// does not know.
fn storage(xml: &str) -> Result<String, RagError> {
    let mut out = String::new();
    let mut rest = xml;
    while let Some((before, after)) = rest.split_once("<![CDATA[") {
        let (code, next) = after.split_once("]]>").unwrap_or((after, ""));
        out.push_str(before);
        let code = code.replace('&', "&amp;").replace('<', "&lt;");
        out.push_str(&format!("<pre>{code}</pre>"));
        rest = next;
    }
    out.push_str(rest);
    Ok(html::plain(&out)?.text)
}

/// Pages of a space: version 2 of the API for Confluence Cloud, version 1 for the servers.
pub async fn confluence(s: &Service<'_>) -> Docs {
    let mut site = s.address(&s.need("baseUrl", "the base URL")?, "")?;
    let space = s.need("spaceKey", "the space key")?;
    let max = number(s.config, "limit")
        .filter(|n| *n > 0)
        .unwrap_or(MAX_ITEMS);
    let personal = crate::text(s.secret, "personalAccessToken");
    let cloud = personal.is_empty();
    let (user, token) = if cloud {
        (s.key("username")?, s.key("accessToken")?)
    } else {
        (String::new(), personal)
    };
    let get = async |u: &reqwest::Url| {
        s.json(|| {
            let r = s.client.get(u.clone()).header("accept", "application/json");
            if cloud {
                r.basic_auth(&user, Some(&token))
            } else {
                r.bearer_auth(&token)
            }
        })
        .await
    };
    let first = if cloud {
        if s.url(&site)?.path() == "/" {
            site.push_str("/wiki");
        }
        let u = s.url(&format!("{site}/api/v2/spaces?keys={}", part(&space)))?;
        let v = get(&u).await?;
        let id = shown(&v["results"][0]["id"]);
        if id.is_empty() {
            return fail(format!("Confluence: the space {space} was not found"));
        }
        format!(
            "{site}/api/v2/spaces/{}/pages?body-format=storage&limit={}",
            part(&id),
            max.min(100)
        )
    } else {
        format!(
            "{site}/rest/api/content?type=page&spaceKey={}&limit={}&expand=body.storage,version",
            part(&space),
            max.min(50)
        )
    };
    let (mut url, mut seen, mut out) = (s.url(&first)?, HashSet::new(), vec![]);
    while seen.insert(url.to_string()) {
        let v = get(&url).await?;
        for p in items(&v, "/results") {
            let title = shown(&p["title"]);
            let text = storage(p["body"]["storage"]["value"].as_str().unwrap_or(""))?;
            let link = p["_links"]["webui"].as_str().unwrap_or("");
            let mut d = document(
                format!("# {title}\n\n{text}"),
                [
                    ("source", json!(format!("{site}{link}"))),
                    ("title", json!(title)),
                    ("pageId", p["id"].clone()),
                    ("space", json!(space)),
                ],
            );
            if !p["version"]["number"].is_null() {
                let n = p["version"]["number"].clone();
                d.metadata.insert("version".into(), n);
            }
            out.push(d);
        }
        if out.len() >= max {
            break;
        }
        let Some(next) = v["_links"]["next"].as_str() else {
            break;
        };
        // Only the parameters are taken from the answer: the key stays on this server.
        let query = next.split_once('?').map_or("", |(_, q)| q);
        url.set_query(Some(query));
    }
    out.truncate(max);
    Ok(out)
}

// ------------------------------------------------------------------ Figma

/// Names and texts of a drawing, one line per element.
fn outline(n: &Value, depth: usize, recursive: bool, out: &mut String) {
    let name = shown(&n["name"]);
    let line = match n["characters"].as_str() {
        Some(t) if t == name => t.to_string(),
        Some(t) => format!("{name}: {t}"),
        None => format!("[{}] {name}", string(&n["type"])),
    };
    out.push_str(&"  ".repeat(depth.min(40)));
    out.push_str(&format!("- {}\n", line.replace('\n', " ")));
    if recursive || depth == 0 {
        for c in items(n, "/children") {
            outline(c, depth + 1, recursive, out);
        }
    }
}

pub async fn figma(s: &Service<'_>) -> Docs {
    let token = s.key("accessToken")?;
    let file = s.need("fileKey", "the file key")?;
    // The address of a page writes `1-2` for the element `1:2`.
    let ids: Vec<String> = s
        .list("nodeIds")
        .iter()
        .map(|i| i.replace('-', ":"))
        .collect();
    if ids.is_empty() {
        return fail("Figma: at least one node ID is required");
    }
    let url = format!(
        "{}/v1/files/{}/nodes",
        s.address("", "https://api.figma.com")?,
        part(&file)
    );
    let v = s
        .json(|| {
            s.client
                .get(&url)
                .query(&[("ids", ids.join(","))])
                .header("x-figma-token", &token)
        })
        .await?;
    let mut out = vec![];
    for id in &ids {
        let node = &v["nodes"][id]["document"];
        if node.is_null() {
            return fail(format!("Figma: the node {id} was not found"));
        }
        let mut t = String::new();
        outline(node, 0, s.on("recursive"), &mut t);
        let link = id.replace(':', "-");
        let mut d = document(
            t,
            [(
                "source",
                json!(format!(
                    "https://www.figma.com/file/{file}?node-id={}",
                    part(&link)
                )),
            )],
        );
        add(
            &mut d,
            [
                ("title", shown(&node["name"])),
                ("file", shown(&v["name"])),
                ("type", shown(&node["type"])),
                ("lastModified", shown(&v["lastModified"])),
            ],
        );
        out.push(d);
    }
    Ok(out)
}

// ------------------------------------------------------------------ GitHub

/// Files without a text, not downloaded.
const BINARY: &str = " png jpg jpeg gif bmp ico webp avif tif tiff psd mp3 wav ogg flac m4a mp4 mov avi mkv webm zip gz tgz tar bz2 xz zst 7z rar jar war exe dll so dylib a o obj lib bin dat class pyc wasm woff woff2 ttf otf eot db sqlite sqlite3 pdb iso dmg msi apk doc xls ppt xlsb ";
const MAX_FILES: usize = 5000;
/// A longer file is data, not something to read.
const MAX_FILE: u64 = 10 * 1024 * 1024;

pub async fn github(s: &Service<'_>) -> Docs {
    let link = s.url(&s.need("repoLink", "the link of the repository")?)?;
    let mut parts = link.path_segments().into_iter().flatten();
    let mut next = || parts.next().unwrap_or("").to_string();
    let (owner, repo) = (next(), next().trim_end_matches(".git").to_string());
    if owner.is_empty() || repo.is_empty() {
        return fail("GitHub: the link must look like https://github.com/owner/repository");
    }
    // https://github.com/owner/repository/tree/branch/folder
    let from_link = (next() == "tree").then(&mut next).unwrap_or_default();
    let folder: Vec<String> = parts
        .filter(|p| !p.is_empty())
        .map(|p| urlencoding::decode(p).map_or_else(|_| p.into(), |v| v.into_owned()))
        .collect();
    let mut folder = folder.join("/");
    let branch = if !from_link.is_empty() {
        from_link
    } else {
        match s.cfg("branch") {
            b if b.is_empty() => "HEAD".to_string(),
            b => b,
        }
    };
    if !folder.is_empty() {
        folder.push('/');
    }
    let site = match s.cfg("githubBaseUrl") {
        b if b.is_empty() => link.origin().ascii_serialization(),
        b => b.trim_end_matches('/').to_string(),
    };
    // A server of a company has its API under its own address.
    let default = if site.ends_with("//github.com") || site.ends_with("//www.github.com") {
        "https://api.github.com".to_string()
    } else {
        format!("{site}/api/v3")
    };
    let api = format!(
        "{}/repos/{}/{}/git",
        s.address(&s.cfg("githubInstanceApi"), &default)?,
        part(&owner),
        part(&repo)
    );
    let mut ignored = ignore::gitignore::GitignoreBuilder::new("");
    for p in s.list("ignorePath") {
        ignored
            .add_line(None, &p)
            .map_err(|_| RagError(format!("GitHub: the path to ignore {p} is not valid")))?;
    }
    let ignored = ignored
        .build()
        .map_err(|e| RagError(format!("GitHub: {e}")))?;
    let service = Service {
        retries: number(s.config, "maxRetries").unwrap_or(2).min(10) as u32,
        client: s.client.clone(),
        ..*s
    };
    // A public repository needs no key.
    let token = crate::text(s.secret, "accessToken");
    let get = |url: String, accept: &'static str| -> RequestBuilder {
        let r = s
            .client
            .get(url)
            .header("accept", accept)
            .header("x-github-api-version", "2022-11-28");
        if token.is_empty() {
            r
        } else {
            r.bearer_auth(&token)
        }
    };
    let tree = format!("{api}/trees/{}?recursive=1", part(&branch));
    let v = service
        .json(|| get(tree.clone(), "application/vnd.github+json"))
        .await?;
    if v["truncated"] == true {
        return fail("GitHub: this repository has too many files to be listed at once");
    }
    let recursive = s.on("recursive");
    let files: Vec<(String, String)> = items(&v, "/tree")
        .filter(|f| f["type"] == "blob" && f["size"].as_u64().unwrap_or(0) <= MAX_FILE)
        .filter_map(|f| {
            let path = f["path"].as_str()?;
            let inside = path.strip_prefix(folder.as_str())?;
            let ext = path.rsplit_once('.').map_or("", |(_, e)| e).to_lowercase();
            let kept = (recursive || !inside.contains('/'))
                && !BINARY.contains(&format!(" {ext} "))
                && !ignored.matched_path_or_any_parents(path, false).is_ignore();
            kept.then(|| (path.to_string(), string(&f["sha"])))
        })
        .collect();
    if files.len() > MAX_FILES {
        return fail(format!(
            "GitHub: {} files to read, {MAX_FILES} at most. Choose a folder or paths to ignore.",
            files.len()
        ));
    }
    let at_once = number(s.config, "maxConcurrency").unwrap_or(4).clamp(1, 16);
    let (service, get, api) = (&service, &get, &api);
    let (site, owner, repo, branch) = (&site, &owner, &repo, &branch);
    let read = async |(path, sha): (String, String)| -> Docs {
        let url = format!("{api}/blobs/{}", part(&sha));
        let a = service
            .send(|| get(url.clone(), "application/vnd.github.raw+json"))
            .await?;
        let mut docs = match formats::by_extension(&path) {
            Some(k @ (Kind::Pdf | Kind::Docx | Kind::Xlsx | Kind::Pptx | Kind::Epub)) => {
                let f = SourceFile {
                    name: path.clone(),
                    data: a.data,
                };
                blocking(move || formats::read(k, &f, &Map::new())).await?
            }
            _ if a.data.contains(&0) => vec![],
            _ => vec![document(a.text(), [])],
        };
        for d in &mut docs {
            add(
                d,
                [
                    (
                        "source",
                        format!("{site}/{owner}/{repo}/blob/{branch}/{path}"),
                    ),
                    ("repository", format!("{owner}/{repo}")),
                    ("branch", branch.clone()),
                    ("path", path.clone()),
                ],
            );
        }
        Ok(docs)
    };
    let all: Vec<Vec<Document>> = futures::stream::iter(files)
        .map(read)
        .buffered(at_once)
        .try_collect()
        .await?;
    Ok(all.into_iter().flatten().collect())
}

// ------------------------------------------------------------------ Jira

/// Text of the « Atlassian Document Format ».
fn adf(n: &Value, out: &mut String) {
    let children = |out: &mut String| items(n, "/content").for_each(|c| adf(c, out));
    match n["type"].as_str().unwrap_or("") {
        "text" => out.push_str(n["text"].as_str().unwrap_or("")),
        "hardBreak" => out.push('\n'),
        "mention" | "emoji" | "status" | "date" => {
            let a = &n["attrs"];
            let t = [&a["text"], &a["shortName"], &a["timestamp"]]
                .iter()
                .map(|v| shown(v))
                .find(|t| !t.is_empty());
            out.push_str(&t.unwrap_or_default());
        }
        "inlineCard" | "blockCard" => out.push_str(&shown(&n["attrs"]["url"])),
        "heading" => {
            let l = n["attrs"]["level"].as_u64().unwrap_or(1).clamp(1, 6) as usize;
            out.push_str(&format!("\n\n{} ", "#".repeat(l)));
            children(out);
            out.push_str("\n\n");
        }
        "listItem" | "taskItem" => {
            let mut t = String::new();
            children(&mut t);
            out.push_str(&format!("\n- {}", html::tidy(&t).trim()));
        }
        "tableRow" => {
            out.push_str("\n|");
            for c in items(n, "/content") {
                let mut t = String::new();
                items(c, "/content").for_each(|x| adf(x, &mut t));
                out.push_str(&format!(
                    " {} |",
                    t.split_whitespace().collect::<Vec<_>>().join(" ")
                ));
            }
        }
        "codeBlock" => {
            out.push_str("\n\n```\n");
            children(out);
            out.push_str("\n```\n\n");
        }
        "paragraph" | "bulletList" | "orderedList" | "table" | "blockquote" | "panel" => {
            out.push_str("\n\n");
            children(out);
            out.push_str("\n\n");
        }
        _ => children(out),
    }
}

/// A text of Jira: a document (Cloud) or a plain text (servers).
pub fn rich(v: &Value) -> String {
    if v.is_object() {
        let mut t = String::new();
        adf(v, &mut t);
        html::tidy(&t).trim().to_string()
    } else {
        shown(v)
    }
}

/// One document per issue of a project.
pub async fn jira(s: &Service<'_>) -> Docs {
    let host = s.address(&s.need("host", "the host")?, "")?;
    let project = s.need("projectKey", "the project key")?;
    let bearer = crate::text(s.secret, "bearerToken");
    let (user, token) = if bearer.is_empty() {
        (s.key("username")?, s.key("accessToken")?)
    } else {
        (String::new(), bearer)
    };
    let quoted = project.replace('\\', "\\\\").replace('"', "\\\"");
    let mut jql = format!("project = \"{quoted}\"");
    let after = s.cfg("createdAfter");
    if !after.is_empty() {
        let day = after.get(..10).unwrap_or("");
        let valid = day.len() == 10
            && day.char_indices().all(|(i, c)| {
                if i == 4 || i == 7 {
                    c == '-'
                } else {
                    c.is_ascii_digit()
                }
            });
        if !valid {
            return fail("Jira: Created after must be a date like 2026-01-31");
        }
        jql.push_str(&format!(" AND created >= \"{day}\""));
    }
    jql.push_str(" ORDER BY created ASC");
    const FIELDS: &str = "summary,description,issuetype,status,priority,project,assignee,reporter,creator,created,updated,duedate,resolution,labels,components,parent,comment";
    let size = number(s.config, "limitPerRequest")
        .unwrap_or(100)
        .clamp(1, 100)
        .to_string();
    let get = async |path: &str, page: (&str, String)| {
        let url = format!("{host}{path}");
        let mut q = vec![
            ("jql", jql.clone()),
            ("maxResults", size.clone()),
            ("fields", FIELDS.to_string()),
        ];
        if !page.1.is_empty() {
            q.push(page);
        }
        s.json(|| {
            let r = s
                .client
                .get(&url)
                .query(&q)
                .header("accept", "application/json");
            if user.is_empty() {
                r.bearer_auth(&token)
            } else {
                r.basic_auth(&user, Some(&token))
            }
        })
        .await
    };
    let mut out: Vec<Document> = vec![];
    let (mut cloud, mut page) = (true, String::new());
    loop {
        let v = if cloud {
            match get("/rest/api/3/search/jql", ("nextPageToken", page.clone())).await {
                // Jira Server and Data Center only know version 2.
                Err(e) if out.is_empty() && matches!(e.status, 404 | 405) => {
                    cloud = false;
                    continue;
                }
                r => r?,
            }
        } else {
            get("/rest/api/2/search", ("startAt", out.len().to_string())).await?
        };
        let n = items(&v, "/issues").len();
        out.extend(items(&v, "/issues").map(|i| issue(&host, i)));
        page = string(&v["nextPageToken"]);
        let end = if cloud {
            page.is_empty() || v["isLast"] == true
        } else {
            v["total"].as_u64().is_none_or(|t| out.len() as u64 >= t)
        };
        if n == 0 || end || out.len() >= MAX_ITEMS {
            return Ok(out);
        }
    }
}

fn issue(host: &str, i: &Value) -> Document {
    let (key, f) = (shown(&i["key"]), &i["fields"]);
    let title = shown(&f["summary"]);
    let mut t = format!("# {key}: {title}\n\n");
    t.push_str(&lines(
        [
            ("Type", "issuetype"),
            ("Status", "status"),
            ("Priority", "priority"),
            ("Resolution", "resolution"),
            ("Assignee", "assignee"),
            ("Reporter", "reporter"),
            ("Labels", "labels"),
            ("Components", "components"),
            ("Due date", "duedate"),
        ]
        .into_iter()
        .map(|(l, k)| (l, shown(&f[k]))),
    ));
    t.push_str(&format!("\n\n{}", rich(&f["description"])));
    for c in items(f, "/comment/comments") {
        let who = shown(&c["author"]);
        t.push_str(&format!("\n\n## Comment of {who}\n\n{}", rich(&c["body"])));
    }
    let mut d = document(html::tidy(&t), []);
    add(
        &mut d,
        [
            ("source", format!("{host}/browse/{key}")),
            ("title", title),
            ("id", shown(&i["id"])),
            ("key", key),
            ("project", shown(&f["project"])),
            ("type", shown(&f["issuetype"])),
            ("status", shown(&f["status"])),
            ("priority", shown(&f["priority"])),
            ("assignee", shown(&f["assignee"])),
            ("reporter", shown(&f["reporter"])),
            ("created", shown(&f["created"])),
            ("updated", shown(&f["updated"])),
            ("parent", shown(&f["parent"]["key"])),
        ],
    );
    d
}

// ------------------------------------------------------------------ Notion

/// Identifier of a page, taken from its address when a link is given.
fn notion_id(s: &str) -> Result<String, RagError> {
    let path = s.split(['?', '#']).next().unwrap_or("");
    let last = path.trim_end_matches('/').rsplit('/').next().unwrap_or("");
    let hex: String = last.chars().filter(|c| *c != '-').collect();
    hex.len()
        .checked_sub(32)
        .and_then(|i| hex.get(i..))
        .filter(|h| h.bytes().all(|b| b.is_ascii_hexdigit()))
        .map(String::from)
        .ok_or_else(|| {
            RagError(format!(
                "Notion: {s} is not the ID of a page or of a database"
            ))
        })
}

fn words(v: &Value) -> String {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|t| t["plain_text"].as_str())
        .collect()
}

/// Value of a property of a page.
fn property(p: &Value) -> String {
    let kind = p["type"].as_str().unwrap_or("");
    let v = &p[kind];
    match kind {
        "title" | "rich_text" => words(v),
        "date" => [&v["start"], &v["end"]]
            .iter()
            .map(|d| shown(d))
            .filter(|d| !d.is_empty())
            .collect::<Vec<_>>()
            .join(" → "),
        "formula" => shown(&v[v["type"].as_str().unwrap_or("")]),
        "rollup" => match v["type"].as_str().unwrap_or("") {
            "array" => {
                let l: Vec<String> = items(v, "/array").map(property).collect();
                l.join(", ")
            }
            k => shown(&v[k]),
        },
        "relation" => {
            let l: Vec<String> = items(v, "").map(|r| shown(&r["id"])).collect();
            l.join(", ")
        }
        "unique_id" => match shown(&v["prefix"]) {
            x if x.is_empty() => shown(&v["number"]),
            x => format!("{x}-{}", shown(&v["number"])),
        },
        "button" | "verification" => String::new(),
        _ => shown(v),
    }
}

struct Notion<'a> {
    s: &'a Service<'a>,
    key: String,
    base: String,
}

impl Notion<'_> {
    fn new<'a>(s: &'a Service<'a>) -> Result<Notion<'a>, RagError> {
        Ok(Notion {
            key: s.key("notionIntegrationToken")?,
            base: format!("{}/v1", s.address("", "https://api.notion.com")?),
            s,
        })
    }

    async fn call(&self, path: &str, body: Option<&Value>) -> Result<Value, RagError> {
        let url = format!("{}/{path}", self.base);
        let make = || {
            let r = match body {
                Some(b) => self.s.client.post(&url).json(b),
                None => self.s.client.get(&url),
            };
            // Last version where the rows are asked to the database itself.
            r.bearer_auth(&self.key)
                .header("notion-version", "2022-06-28")
        };
        Ok(self.s.json(make).await?)
    }

    async fn blocks(&self, id: &str) -> Result<Vec<Value>, RagError> {
        let (mut out, mut cursor) = (vec![], String::new());
        loop {
            let mut path = format!("blocks/{}/children?page_size=100", part(id));
            if !cursor.is_empty() {
                path.push_str(&format!("&start_cursor={}", part(&cursor)));
            }
            let v = self.call(&path, None).await?;
            out.extend(items(&v, "/results").cloned());
            cursor = string(&v["next_cursor"]);
            if cursor.is_empty() || out.len() >= MAX_ITEMS {
                return Ok(out);
            }
        }
    }

    /// Markdown of the blocks of a page. `pages` receives the child pages.
    fn text<'b>(
        &'b self,
        id: &'b str,
        depth: usize,
        pages: &'b mut Vec<String>,
    ) -> futures::future::BoxFuture<'b, Result<String, RagError>> {
        Box::pin(async move {
            let mut out = String::new();
            let pad = "  ".repeat(depth);
            let mut number = 0;
            for b in self.blocks(id).await? {
                let kind = b["type"].as_str().unwrap_or("");
                let v = &b[kind];
                let t = words(&v["rich_text"]);
                number = if kind == "numbered_list_item" {
                    number + 1
                } else {
                    0
                };
                let id = string(&b["id"]);
                let line = match kind {
                    "child_page" => {
                        pages.push(id);
                        format!("\n\n{pad}{}\n\n", shown(&v["title"]))
                    }
                    "child_database" => format!("\n\n{pad}{}\n\n", shown(&v["title"])),
                    "heading_1" => format!("\n\n# {t}\n\n"),
                    "heading_2" => format!("\n\n## {t}\n\n"),
                    "heading_3" => format!("\n\n### {t}\n\n"),
                    "bulleted_list_item" => format!("\n{pad}- {t}"),
                    "numbered_list_item" => format!("\n{pad}{number}. {t}"),
                    "to_do" => {
                        let x = if v["checked"] == true { "x" } else { " " };
                        format!("\n{pad}- [{x}] {t}")
                    }
                    "quote" => format!("\n\n{pad}> {t}\n\n"),
                    "code" => format!("\n\n```{}\n{t}\n```\n\n", shown(&v["language"])),
                    "equation" => format!("\n\n{pad}{}\n\n", shown(&v["expression"])),
                    "divider" => "\n\n---\n\n".into(),
                    "table_row" => {
                        let l: Vec<String> = items(v, "/cells").map(words).collect();
                        format!("\n| {} |", l.join(" | "))
                    }
                    "bookmark" | "embed" | "link_preview" => {
                        format!("\n\n{pad}{} {}\n\n", shown(&v["url"]), words(&v["caption"]))
                    }
                    "image" | "video" | "file" | "pdf" | "audio" => {
                        format!("\n\n{pad}{}\n\n", words(&v["caption"]))
                    }
                    _ if t.is_empty() => String::new(),
                    _ => format!("\n\n{pad}{t}\n\n"),
                };
                out.push_str(&line);
                // The blocks of a child page belong to its own document.
                let own = matches!(kind, "child_page" | "child_database");
                if b["has_children"] == true && !own && depth < 10 {
                    let id = string(&b["id"]);
                    let deeper = depth + usize::from(kind.ends_with("_item") || kind == "to_do");
                    out.push_str(&self.text(&id, deeper, pages).await?);
                }
            }
            Ok(out)
        })
    }

    /// Document of a page, and its child pages.
    async fn page(&self, p: &Value) -> Result<(Document, Vec<String>), RagError> {
        let (id, mut pages) = (string(&p["id"]), vec![]);
        let body = self.text(&id, 0, &mut pages).await?;
        let mut title = String::new();
        let mut own = Map::new();
        for (k, v) in p["properties"].as_object().into_iter().flatten() {
            let t = property(v);
            if v["type"] == "title" {
                title.clone_from(&t);
            }
            if !t.is_empty() {
                own.insert(k.clone(), json!(t));
            }
        }
        let text = html::tidy(&format!("# {title}\n\n{body}"));
        let mut d = document(text, []);
        // A property cannot take the name of the fields below.
        d.metadata.extend(own);
        add(
            &mut d,
            [
                ("source", string(&p["url"])),
                ("title", title),
                ("pageId", id),
                ("lastEditedTime", string(&p["last_edited_time"])),
            ],
        );
        Ok((d, pages))
    }
}

/// A page and all the pages it contains, each in its own document.
pub async fn notion_page(s: &Service<'_>) -> Docs {
    let n = Notion::new(s)?;
    let first = notion_id(&s.need("pageId", "the page ID")?)?;
    let (mut todo, mut seen, mut out) = (VecDeque::from([first]), HashSet::new(), vec![]);
    while let Some(id) = todo.pop_front() {
        if !seen.insert(id.replace('-', "")) || out.len() >= MAX_ITEMS {
            continue;
        }
        let p = n.call(&format!("pages/{}", part(&id)), None).await?;
        let (d, pages) = n.page(&p).await?;
        out.push(d);
        todo.extend(pages);
    }
    Ok(out)
}

/// One document per row of a database: its properties, then the text of its page.
pub async fn notion_database(s: &Service<'_>) -> Docs {
    let n = Notion::new(s)?;
    let id = notion_id(&s.need("databaseId", "the database ID")?)?;
    let (mut out, mut cursor) = (vec![], Value::Null);
    loop {
        let mut b = json!({"page_size": 100});
        if !cursor.is_null() {
            b["start_cursor"] = cursor;
        }
        let v = n
            .call(&format!("databases/{}/query", part(&id)), Some(&b))
            .await?;
        for p in items(&v, "/results") {
            let mut d = n.page(p).await?.0;
            let props = p["properties"].as_object().cloned().unwrap_or_default();
            let table = lines(props.iter().map(|(k, v)| (k.as_str(), property(v))));
            d.page_content = html::tidy(&format!("{table}\n\n{}", d.page_content));
            out.push(d);
        }
        cursor = v["next_cursor"].clone();
        if cursor.is_null() || out.len() >= MAX_ITEMS {
            return Ok(out);
        }
    }
}
