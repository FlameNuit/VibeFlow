//! Files kept by a service (S3, Google Drive), spreadsheets of Google, and files read by
//! Unstructured.

use super::{Choice, Docs, Service, items, lines, part, shown, string};
use crate::formats::{self, Kind};
use crate::{MAX_BYTES, RagError, SourceFile, blocking, document, fail, number};
use serde_json::{Map, Value, json};
use std::collections::{HashSet, VecDeque};
use vibeflow_llm::aws::Aws;
use vibeflow_node_api::Document;

/// The message already says what the service answered: its number is not repeated before it.
fn refused(e: vibeflow_llm::LlmError) -> RagError {
    RagError(match e {
        vibeflow_llm::LlmError::Provider { message, .. } => message,
        e => e.to_string(),
    })
}

/// Reads a file, whose `source` becomes its address in the service.
async fn parse(k: Kind, f: SourceFile, config: Map<String, Value>, source: String) -> Docs {
    let mut docs = blocking(move || formats::read(k, &f, &config)).await?;
    for d in &mut docs {
        d.metadata.insert("source".into(), json!(source));
    }
    Ok(docs)
}

fn file_name(path: &str) -> String {
    path.rsplit('/').next().unwrap_or(path).to_string()
}

// ------------------------------------------------------------------ S3

struct Bucket<'a> {
    aws: Aws,
    server: String,
    name: String,
    config: &'a Map<String, Value>,
}

impl<'a> Bucket<'a> {
    fn new(s: &'a Service<'_>) -> Result<Self, RagError> {
        s.key("awsKey")?;
        Ok(Self {
            aws: Aws::new(s.config, s.secret).map_err(refused)?,
            server: s.cfg("serverUrl"),
            name: s.need("bucketName", "the bucket")?,
            config: s.config,
        })
    }

    async fn get(&self, key: &str, query: &[(&str, &str)]) -> Result<Vec<u8>, RagError> {
        let mut r = self
            .aws
            .s3(&self.server, &self.name, key, query)
            .await
            .map_err(refused)?;
        let mut data = vec![];
        while let Some(c) = r
            .chunk()
            .await
            .map_err(|_| RagError(format!("S3: {key}: the connection was cut")))?
        {
            data.extend_from_slice(&c);
            if data.len() > MAX_BYTES {
                return fail(format!("S3: {key} is larger than 50 MB"));
            }
        }
        Ok(data)
    }

    async fn read(&self, key: &str, kind: Kind) -> Docs {
        let f = SourceFile {
            name: file_name(key),
            data: self.get(key, &[]).await?,
        };
        let mut config = self.config.clone();
        if let Some(u) = config.remove("pdfUsage") {
            config.insert("usage".into(), u);
        }
        parse(kind, f, config, format!("s3://{}/{key}", self.name)).await
    }
}

pub async fn s3_file(s: &Service<'_>) -> Docs {
    let b = Bucket::new(s)?;
    let key = s.need("keyName", "the object key")?;
    let key = key.trim_start_matches('/');
    let Some(kind) = formats::by_extension(key) else {
        return fail(format!("S3: {key}: this type of file is not supported"));
    };
    b.read(key, kind).await
}

/// Files whose name starts with the prefix. The other types of files are ignored.
pub async fn s3_directory(s: &Service<'_>) -> Docs {
    let b = Bucket::new(s)?;
    let prefix = s.cfg("prefix");
    let (mut keys, mut token) = (vec![], String::new());
    loop {
        let mut q = vec![("list-type", "2")];
        if !prefix.is_empty() {
            q.push(("prefix", &prefix));
        }
        if !token.is_empty() {
            q.push(("continuation-token", &token));
        }
        let xml = b.get("", &q).await?;
        let xml = String::from_utf8_lossy(&xml).into_owned();
        keys.extend(tags(&xml, "Key"));
        token = tags(&xml, "NextContinuationToken")
            .pop()
            .unwrap_or_default();
        if token.is_empty() || keys.len() >= super::MAX_ITEMS {
            break;
        }
    }
    let mut out = vec![];
    for k in keys {
        if let Some(kind) = formats::by_extension(&k) {
            out.extend(b.read(&k, kind).await?);
        }
    }
    Ok(out)
}

/// Texts of the elements that have this name.
fn tags(xml: &str, name: &str) -> Vec<String> {
    xml.split(&format!("<{name}>"))
        .skip(1)
        .filter_map(|p| p.split_once(&format!("</{name}>")))
        .map(|(v, _)| {
            quick_xml::escape::unescape(v).map_or_else(|_| v.to_string(), |v| v.into_owned())
        })
        .collect()
}

// ------------------------------------------------------------------ Google Drive

const FOLDER: &str = "application/vnd.google-apps.folder";
const SHEET: &str = "application/vnd.google-apps.spreadsheet";
const OFFICE: &str = "application/vnd.openxmlformats-officedocument.";

/// How the files of Google are taken out: `(type, format asked, extension)`.
fn export(mime: &str) -> Option<(String, &'static str)> {
    Some(match mime {
        "application/vnd.google-apps.document" => ("text/markdown".into(), "md"),
        SHEET => (format!("{OFFICE}spreadsheetml.sheet"), "xlsx"),
        "application/vnd.google-apps.presentation" => {
            (format!("{OFFICE}presentationml.presentation"), "pptx")
        }
        _ => return None,
    })
}

struct Google<'a> {
    s: &'a Service<'a>,
    token: String,
    shared: bool,
}

impl Google<'_> {
    fn new<'a>(s: &'a Service<'a>) -> Result<Google<'a>, RagError> {
        if crate::text(s.secret, "access_token").is_empty() {
            return fail(format!(
                "{}: choose a credential whose account is connected (Authenticate button)",
                s.label
            ));
        }
        Ok(Google {
            token: s.key("access_token")?,
            shared: s.on("includeSharedDrives"),
            s,
        })
    }

    fn drive(&self) -> Result<String, RagError> {
        let base = self.s.address("", "https://www.googleapis.com")?;
        Ok(format!("{base}/drive/v3/files"))
    }

    /// Files that answer a search of Drive, `max` at most.
    async fn search(&self, q: &str, max: usize) -> Result<Vec<Value>, RagError> {
        let url = self.drive()?;
        let (mut out, mut page) = (vec![], String::new());
        loop {
            let mut query = vec![
                ("q", q),
                ("pageSize", "100"),
                (
                    "fields",
                    "nextPageToken,files(id,name,mimeType,webViewLink,modifiedTime)",
                ),
                ("orderBy", "name"),
                ("supportsAllDrives", "true"),
            ];
            if self.shared {
                query.push(("includeItemsFromAllDrives", "true"));
                query.push(("corpora", "allDrives"));
            }
            if !page.is_empty() {
                query.push(("pageToken", &page));
            }
            let v = self
                .s
                .json(|| {
                    self.s
                        .client
                        .get(&url)
                        .query(&query)
                        .bearer_auth(&self.token)
                })
                .await?;
            out.extend(items(&v, "/files").cloned());
            let next = string(&v["nextPageToken"]);
            if next.is_empty() || out.len() >= max {
                out.truncate(max);
                return Ok(out);
            }
            page = next;
        }
    }

    async fn read(&self, f: &Value) -> Docs {
        let (id, name, mime) = (string(&f["id"]), string(&f["name"]), string(&f["mimeType"]));
        let base = format!("{}/{}", self.drive()?, part(&id));
        let (url, query, file) = match export(&mime) {
            Some((to, ext)) => (
                format!("{base}/export"),
                vec![("mimeType", to)],
                format!("{name}.{ext}"),
            ),
            None => {
                // The name of a text file does not always say what it is.
                let file = match (formats::by_extension(&name), mime.as_str()) {
                    (None, "text/plain") => format!("{name}.txt"),
                    (None, "application/pdf") => format!("{name}.pdf"),
                    _ => name.clone(),
                };
                let q = vec![
                    ("alt", "media".to_string()),
                    ("supportsAllDrives", "true".into()),
                ];
                (base, q, file)
            }
        };
        let Some(kind) = formats::by_extension(&file) else {
            return fail(format!(
                "Google Drive: {name}: this type of file is not supported"
            ));
        };
        let a = self
            .s
            .send(|| {
                self.s
                    .client
                    .get(&url)
                    .query(&query)
                    .bearer_auth(&self.token)
            })
            .await?;
        let source = match string(&f["webViewLink"]) {
            l if l.is_empty() => format!("https://drive.google.com/file/d/{id}"),
            l => l,
        };
        let f2 = SourceFile {
            name: file,
            data: a.data,
        };
        let mut docs = parse(kind, f2, Map::new(), source).await?;
        for d in &mut docs {
            d.metadata.insert("fileName".into(), json!(name));
            d.metadata.insert("fileId".into(), json!(id));
            let when = f["modifiedTime"].clone();
            d.metadata.insert("modifiedTime".into(), when);
        }
        Ok(docs)
    }
}

pub async fn drive(s: &Service<'_>) -> Docs {
    let g = Google::new(s)?;
    let max = number(s.config, "maxFiles").filter(|n| *n > 0);
    let max = max.unwrap_or(50).min(super::MAX_ITEMS);
    let chosen = s.list("selectedFiles");
    let mut files = vec![];
    if chosen.is_empty() {
        let first = s.cfg("folderId");
        if first.is_empty() {
            return fail("Google Drive: select files or give the ID of a folder");
        }
        let types = s.list("fileTypes");
        let wanted = |m: &str| {
            types.is_empty()
                || types.iter().any(|t| t == m)
                || (m.starts_with("text/") && types.iter().any(|t| t == "text/plain"))
        };
        let (mut todo, mut seen) = (VecDeque::from([first]), HashSet::new());
        while let Some(id) = todo.pop_front() {
            if files.len() >= max || !seen.insert(id.clone()) {
                continue;
            }
            let id = id.replace('\\', "\\\\").replace('\'', "\\'");
            let q = format!("'{id}' in parents and trashed = false");
            for f in g.search(&q, super::MAX_ITEMS).await? {
                let mime = string(&f["mimeType"]);
                if mime == FOLDER {
                    if s.on("includeSubfolders") {
                        todo.push_back(string(&f["id"]));
                    }
                    continue;
                }
                let known = export(&mime).is_some()
                    || matches!(mime.as_str(), "text/plain" | "application/pdf")
                    || formats::by_extension(f["name"].as_str().unwrap_or("")).is_some();
                if known && wanted(&mime) {
                    files.push(f);
                }
            }
        }
    } else {
        let fields = [
            ("fields", "id,name,mimeType,webViewLink,modifiedTime"),
            ("supportsAllDrives", "true"),
        ];
        for id in chosen.iter().take(max) {
            let url = format!("{}/{}", g.drive()?, part(id));
            files.push(
                s.json(|| s.client.get(&url).query(&fields).bearer_auth(&g.token))
                    .await?,
            );
        }
    }
    files.truncate(max);
    let mut out = vec![];
    for f in &files {
        out.extend(g.read(f).await?);
    }
    Ok(out)
}

/// Lists of the fields « Select Files » and « Select Spreadsheet ».
pub async fn choices(s: &Service<'_>, loader: &str) -> Result<Vec<Choice>, RagError> {
    let g = Google::new(s)?;
    let q = match loader {
        "googleSheets" => format!("mimeType = '{SHEET}' and trashed = false"),
        "googleDrive" => format!("mimeType != '{FOLDER}' and trashed = false"),
        _ => return fail("This loader has no list"),
    };
    let files = g.search(&q, 500).await?;
    Ok(files
        .iter()
        .map(|f| {
            (
                string(&f["name"]),
                string(&f["id"]),
                string(&f["modifiedTime"]),
            )
        })
        .collect())
}

// ------------------------------------------------------------------ Google Sheets

/// One document per row.
pub async fn sheets(s: &Service<'_>) -> Docs {
    let g = Google::new(s)?;
    let base = s.address("", "https://sheets.googleapis.com")?;
    let books = s.list("spreadsheetIds");
    if books.is_empty() {
        return fail("Google Sheets: select a spreadsheet");
    }
    let (names, range) = (s.list("sheetNames"), s.cfg("range"));
    let headers = !s.config.contains_key("includeHeaders") || s.on("includeHeaders");
    let render = match s.cfg("valueRenderOption") {
        v if v.is_empty() => "FORMATTED_VALUE".to_string(),
        v => v,
    };
    let mut out: Vec<Document> = vec![];
    for id in &books {
        let url = format!("{base}/v4/spreadsheets/{}", part(id));
        let q = [(
            "fields",
            "properties.title,sheets.properties(sheetId,title)",
        )];
        let book = s
            .json(|| s.client.get(&url).query(&q).bearer_auth(&g.token))
            .await?;
        let all: Vec<&Value> = items(&book, "/sheets").map(|x| &x["properties"]).collect();
        for n in &names {
            if !all.iter().any(|p| p["title"] == n.as_str()) {
                return fail(format!("Google Sheets: the sheet {n} was not found"));
            }
        }
        for p in all {
            let title = string(&p["title"]);
            if !names.is_empty() && !names.contains(&title) {
                continue;
            }
            let mut place = format!("'{}'", title.replace('\'', "''"));
            if !range.is_empty() {
                place.push_str(&format!("!{range}"));
            }
            let url = format!("{url}/values/{}", part(&place));
            let q = [("valueRenderOption", render.as_str())];
            let v = s
                .json(|| s.client.get(&url).query(&q).bearer_auth(&g.token))
                .await?;
            let rows: Vec<Vec<String>> = items(&v, "/values")
                .map(|r| items(r, "").map(shown).collect())
                .collect();
            let head = if headers {
                rows.first().cloned().unwrap_or_default()
            } else {
                vec![]
            };
            let source = format!(
                "https://docs.google.com/spreadsheets/d/{id}/edit#gid={}",
                p["sheetId"].as_u64().unwrap_or(0)
            );
            // Google gives the range it has read: `Sheet1!B3:E10`.
            let first = v["range"]
                .as_str()
                .and_then(|r| r.rsplit('!').next())
                .map(|r| r.split(':').next().unwrap_or(""))
                .and_then(|c| {
                    c.trim_start_matches(|c: char| !c.is_ascii_digit())
                        .parse()
                        .ok()
                })
                .unwrap_or(1usize);
            for (i, r) in rows.iter().enumerate().skip(usize::from(headers)) {
                let t = if headers {
                    let named = r.iter().enumerate().map(|(x, v)| {
                        let h = head.get(x).map(String::as_str).unwrap_or("");
                        (if h.is_empty() { "-" } else { h }, v.clone())
                    });
                    lines(named)
                } else {
                    r.join(" | ")
                };
                if t.replace('|', "").trim().is_empty() {
                    continue;
                }
                out.push(document(
                    t,
                    [
                        ("source", json!(source)),
                        ("spreadsheet", book["properties"]["title"].clone()),
                        ("sheet", json!(title)),
                        ("row", json!(first + i)),
                    ],
                ));
            }
        }
    }
    Ok(out)
}

// ------------------------------------------------------------------ Unstructured

/// Names of the options in the configuration and in the service.
const OPTIONS: &[(&str, &str)] = &[
    ("strategy", "strategy"),
    ("encoding", "encoding"),
    ("hiResModelName", "hi_res_model_name"),
    ("chunkingStrategy", "chunking_strategy"),
    ("combineUnderNChars", "combine_under_n_chars"),
    ("newAfterNChars", "new_after_n_chars"),
    ("maxCharacters", "max_characters"),
];
const SWITCHES: &[(&str, &str)] = &[
    ("coordinates", "coordinates"),
    ("xmlKeepTags", "xml_keep_tags"),
    ("includePageBreaks", "include_page_breaks"),
    ("multiPageSections", "multipage_sections"),
];

pub async fn unstructured(s: &Service<'_>, files: &[SourceFile]) -> Docs {
    if files.is_empty() {
        return fail("No file to load");
    }
    let url = s.url(&s.need("unstructuredAPIUrl", "the URL of the API")?)?;
    // A server of the user needs no key.
    let key = crate::text(s.secret, "unstructuredAPIKey");
    let mut fields: Vec<(&str, String)> = vec![];
    for (k, name) in OPTIONS {
        let v = s.cfg(k);
        if !v.is_empty() && v != "None" {
            fields.push((name, v));
        }
    }
    for (k, name) in SWITCHES {
        if s.config.contains_key(*k) {
            fields.push((name, s.on(k).to_string()));
        }
    }
    for (k, name) in [
        ("skipInferTableTypes", "skip_infer_table_types"),
        ("ocrLanguages", "languages"),
    ] {
        fields.extend(s.list(k).into_iter().map(|v| (name, v)));
    }
    let id_key = match s.cfg("sourceIdKey") {
        k if k.is_empty() => "source".to_string(),
        k => k,
    };
    let mut out = vec![];
    for f in files {
        let v = s
            .json(|| {
                let file =
                    reqwest::multipart::Part::bytes(f.data.clone()).file_name(f.name.clone());
                let form = fields
                    .iter()
                    .fold(reqwest::multipart::Form::new(), |form, (k, v)| {
                        form.text(k.to_string(), v.clone())
                    })
                    .part("files", file);
                let mut r = s
                    .client
                    .post(url.clone())
                    // The pictures of a long document are slow to read.
                    .timeout(std::time::Duration::from_secs(600))
                    .header("accept", "application/json")
                    .multipart(form);
                if !key.is_empty() {
                    r = r.header("unstructured-api-key", &key);
                }
                r
            })
            .await?;
        for e in items(&v, "") {
            let mut d = document(string(&e["text"]), []);
            d.metadata = e["metadata"].as_object().cloned().unwrap_or_default();
            d.metadata.insert("category".into(), e["type"].clone());
            d.metadata.insert("source".into(), json!(f.name));
            d.metadata.insert(id_key.clone(), json!(f.name));
            out.push(d);
        }
    }
    Ok(out)
}
