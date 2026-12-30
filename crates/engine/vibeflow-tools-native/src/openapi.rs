//! OpenAPI Toolkit: every chosen operation of an OpenAPI 3 file becomes a function of the agent.
//!
//! This module reads the file, describes the functions, then prepares and sends their requests.

use base64::Engine;
use serde_json::{Map, Value, json};
use std::time::Duration;

/// Name of the node.
pub const OPENAPI: &str = "openAPIToolkit";

const MAX_FILE: usize = 20 * 1024 * 1024;
/// Size of an answer accepted from the service.
const MAX_ANSWER: usize = 20 * 1024 * 1024;
/// Parts of a description kept for one operation: a file may repeat itself without end.
const MAX_PARTS: usize = 1500;
const METHODS: [&str; 5] = ["get", "post", "put", "delete", "patch"];
/// Argument that holds the parameters of each place.
const PLACES: [(&str, &str); 3] = [
    ("path", "PathParameters"),
    ("query", "QueryParameters"),
    ("header", "HeaderParameters"),
];
const BODY: &str = "RequestBody";
/// Headers that belong to the request itself or to the author of the flow, never to the model.
const RESERVED: [&str; 7] = [
    "accept",
    "content-type",
    "content-length",
    "authorization",
    "cookie",
    "host",
    "transfer-encoding",
];

fn text_of<'a>(config: &'a Map<String, Value>, key: &str) -> &'a str {
    config.get(key).and_then(Value::as_str).unwrap_or("").trim()
}

fn is_on(config: &Map<String, Value>, key: &str) -> bool {
    config.get(key).is_some_and(|v| v == true || v == "true")
}

/// A file read and checked.
#[derive(Debug)]
pub struct Document {
    root: Value,
    /// Address and description.
    pub servers: Vec<(String, String)>,
}

/// Name and description of an operation, as listed in the form.
pub struct Summary {
    pub name: String,
    pub description: String,
}

/// An operation with the item of its path.
struct Found<'a> {
    name: String,
    method: &'static str,
    path: &'a str,
    item: &'a Value,
    op: &'a Value,
}

impl Found<'_> {
    fn description(&self) -> String {
        ["description", "summary"]
            .iter()
            .filter_map(|k| self.op[*k].as_str())
            .map(str::trim)
            .find(|t| !t.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| format!("{} {}", self.method.to_uppercase(), self.path))
    }
}

impl Document {
    /// Reads the file or the link chosen on the node.
    pub async fn read(config: &Map<String, Value>) -> Result<Self, String> {
        let link = text_of(config, "openApiLink");
        if text_of(config, "inputType") == "link" {
            if link.is_empty() {
                return Err("OpenAPI Link is required".into());
            }
            let text = download(link).await?;
            return parse_apart(text, Some(link.to_string())).await;
        }
        // `yamlFile`: first version of the node.
        let file = ["openApiFile", "yamlFile"]
            .iter()
            .map(|k| text_of(config, k))
            .find(|f| !f.is_empty())
            .ok_or("OpenAPI File is required")?;
        parse_apart(stored_file(file)?, None).await
    }

    /// `link`: address of the file, against which its own relative addresses are read.
    pub fn parse(text: &str, link: Option<&str>) -> Result<Self, String> {
        let text = text.trim_start_matches('\u{feff}');
        let root: Value = if text.trim_start().starts_with('{') {
            // YAML also reads JSON, with less precise errors.
            serde_json::from_str(text).map_err(|e| format!("this JSON file cannot be read: {e}"))?
        } else {
            serde_saphyr::from_str(text)
                .map_err(|e| format!("this YAML file cannot be read: {}", first_line(&e)))?
        };
        if !root["swagger"].is_null() {
            return Err(
                "this file follows Swagger 2.0: convert it to OpenAPI 3 before using it".into(),
            );
        }
        let version = match &root["openapi"] {
            Value::String(s) => s.clone(),
            v => v.to_string(),
        };
        if !version.starts_with('3') {
            return Err("this is not an OpenAPI 3 file".into());
        }
        let servers = root["servers"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|s| {
                Some((
                    server_address(s, link)?,
                    s["description"].as_str().unwrap_or("").to_string(),
                ))
            })
            .collect();
        Ok(Self { root, servers })
    }

    fn found(&self) -> impl Iterator<Item = Found<'_>> {
        self.root["paths"]
            .as_object()
            .into_iter()
            .flatten()
            .flat_map(move |(path, item)| {
                let item = self.target(item);
                METHODS.into_iter().filter_map(move |method| {
                    let op = item.get(method).filter(|o| o.is_object())?;
                    let name = op["operationId"].as_str().unwrap_or("").trim();
                    Some(Found {
                        name: if name.is_empty() {
                            name_of(method, path)
                        } else {
                            name.to_string()
                        },
                        method,
                        path,
                        item,
                        op,
                    })
                })
            })
    }

    pub fn list(&self) -> Vec<Summary> {
        self.found()
            .map(|f| Summary {
                description: format!(
                    "{} {} - {}",
                    f.method.to_uppercase(),
                    f.path,
                    f.description()
                ),
                name: f.name,
            })
            .collect()
    }

    /// The chosen operations, or all of them when none is chosen.
    pub fn operations(&self, chosen: &[String]) -> Vec<Operation> {
        self.found()
            .filter(|f| chosen.is_empty() || chosen.contains(&f.name))
            .map(|f| self.operation(&f))
            .collect()
    }

    /// Follows the references inside the file. The others are never read.
    fn target<'a>(&'a self, v: &'a Value) -> &'a Value {
        let mut v = v;
        for _ in 0..20 {
            let Some(r) = v.get("$ref").and_then(Value::as_str) else {
                return v;
            };
            match r
                .strip_prefix('#')
                .and_then(|p| urlencoding::decode(p).ok())
                .and_then(|p| self.root.pointer(&p))
            {
                Some(t) => v = t,
                None => return &Value::Null,
            }
        }
        &Value::Null
    }

    fn operation(&self, f: &Found) -> Operation {
        let mut parts = MAX_PARTS;
        // The parameters of the operation replace those of the path with the same name.
        let mut all: Vec<&Value> = vec![];
        for list in [&f.op["parameters"], &f.item["parameters"]] {
            for p in list.as_array().into_iter().flatten() {
                let p = self.target(p);
                let same = |q: &&Value| q["name"] == p["name"] && q["in"] == p["in"];
                if p["name"].is_string() && !all.iter().any(same) {
                    all.push(p);
                }
            }
        }
        let names: Vec<&str> = holes(f.path).collect();
        let forgotten: Vec<Value> = names
            .iter()
            .filter(|n| !all.iter().any(|p| p["in"] == "path" && p["name"] == **n))
            .map(|n| json!({"name": n, "in": "path", "required": true}))
            .collect();
        all.extend(&forgotten);

        let (mut properties, mut required, mut params) = (Map::new(), vec![], vec![]);
        for (place, argument) in PLACES {
            let (mut fields, mut needed) = (Map::new(), vec![]);
            for p in all.iter().filter(|p| p["in"] == place) {
                let name = p["name"].as_str().unwrap_or("");
                if (place == "header" && RESERVED.contains(&name.to_lowercase().as_str()))
                    || (place == "path" && !names.contains(&name))
                {
                    continue;
                }
                let content = p["content"].as_object().and_then(|c| c.values().next());
                let schema = content.map_or(&p["schema"], |c| &c["schema"]);
                let mut field = self.schema(schema, &mut parts, &mut vec![]);
                if field.is_empty() {
                    field.insert("type".into(), json!("string"));
                }
                if let Some(d) = p["description"].as_str().filter(|d| !d.trim().is_empty()) {
                    field.insert("description".into(), json!(d));
                }
                let must = place == "path" || p["required"] == true;
                if must {
                    needed.push(json!(name));
                }
                fields.insert(name.into(), Value::Object(field));
                params.push(Param {
                    name: name.into(),
                    argument,
                    required: must,
                    json: content.is_some(),
                    style: p["style"].as_str().unwrap_or("form").into(),
                    explode: p["explode"]
                        .as_bool()
                        .unwrap_or(p["style"].as_str().is_none_or(|s| s == "form")),
                });
            }
            if !fields.is_empty() {
                if !needed.is_empty() {
                    required.push(json!(argument));
                }
                properties.insert(
                    argument.into(),
                    json!({"type": "object", "properties": fields, "required": needed}),
                );
            }
        }

        let body = self.target(&f.op["requestBody"]);
        // A GET request has no body.
        let body = (f.method != "get")
            .then(|| best_content(body))
            .flatten()
            .map(|(kind, c)| {
                let must = body["required"] == true;
                let schema = self.schema(&c["schema"], &mut parts, &mut vec![]);
                let is = |kind: &str| schema.get("type").is_some_and(|t| t == kind);
                let (is_text, is_object) = (is("string"), is("object"));
                properties.insert(BODY.into(), Value::Object(schema));
                if must {
                    required.push(json!(BODY));
                }
                Body {
                    kind,
                    required: must,
                    is_text,
                    is_object,
                }
            });
        Operation {
            name: f.name.clone(),
            description: f.description(),
            method: f.method.to_uppercase(),
            path: f.path.to_string(),
            schema: json!({"type": "object", "properties": properties, "required": required}),
            params,
            body,
        }
    }

    /// Schema without references, limited to what every model provider reads.
    fn schema<'a>(
        &'a self,
        v: &'a Value,
        parts: &mut usize,
        open: &mut Vec<&'a str>,
    ) -> Map<String, Value> {
        let mut out = Map::new();
        if *parts == 0 {
            return out;
        }
        *parts -= 1;
        if let Some(r) = v.get("$ref").and_then(Value::as_str) {
            // A type that contains itself is described once.
            if open.contains(&r) || open.len() > 12 {
                out.insert("type".into(), json!("object"));
            } else {
                open.push(r);
                out = self.schema(self.target(v), parts, open);
                open.pop();
            }
            if let Some(d) = v["description"].as_str() {
                out.insert("description".into(), json!(d));
            }
            return out;
        }
        let Some(m) = v.as_object() else {
            return out;
        };
        let kinds: Vec<&Value> = match m.get("type") {
            Some(Value::Array(a)) => a.iter().filter(|t| *t != "null").collect(),
            Some(t) => vec![t],
            None => vec![],
        };
        if let [one] = kinds.as_slice() {
            out.insert("type".into(), (*one).clone());
        }
        for k in ["title", "description"] {
            if let Some(d) = m.get(k).filter(|d| d.is_string()) {
                out.insert("description".into(), d.clone());
            }
        }
        for k in ["format", "minimum", "maximum", "default"] {
            if let Some(x) = m.get(k).filter(|x| !x.is_null()) {
                out.insert(k.into(), x.clone());
            }
        }
        let values = match (m.get("enum"), m.get("const")) {
            (Some(Value::Array(a)), _) => a.iter().filter(|x| !x.is_null()).cloned().collect(),
            (_, Some(c)) => vec![c.clone()],
            _ => vec![],
        };
        if !values.is_empty() {
            out.insert("enum".into(), Value::Array(values));
        }
        let (mut fields, mut required) = (Map::new(), vec![]);
        let mut add = |s: &Map<String, Value>| {
            for (k, x) in s
                .get("properties")
                .and_then(Value::as_object)
                .into_iter()
                .flatten()
            {
                fields.insert(k.clone(), x.clone());
            }
            required.extend(
                s.get("required")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .cloned(),
            );
        };
        for part in m
            .get("allOf")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let s = self.schema(part, parts, open);
            add(&s);
            for (k, x) in s {
                if !matches!(k.as_str(), "properties" | "required") {
                    out.entry(k).or_insert(x);
                }
            }
        }
        let mut own = Map::new();
        for (k, p) in m
            .get("properties")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
        {
            // What the service fills in itself is not asked from the model.
            if *parts > 0 && self.target(p)["readOnly"] != true && p["readOnly"] != true {
                own.insert(k.clone(), Value::Object(self.schema(p, parts, open)));
            }
        }
        add(&Map::from_iter([
            ("properties".to_string(), Value::Object(own)),
            (
                "required".to_string(),
                m.get("required").cloned().unwrap_or_default(),
            ),
        ]));
        if !fields.is_empty() {
            required.retain(|r| r.as_str().is_some_and(|r| fields.contains_key(r)));
            required.dedup();
            out.insert("type".into(), json!("object"));
            out.insert("properties".into(), Value::Object(fields));
            out.insert("required".into(), Value::Array(required));
            return out;
        }
        if let Some(items) = m.get("items") {
            out.insert("type".into(), json!("array"));
            out.insert(
                "items".into(),
                Value::Object(self.schema(items, parts, open)),
            );
        }
        let choices = ["oneOf", "anyOf"]
            .iter()
            .find_map(|k| m.get(*k)?.as_array());
        if let Some(choices) = choices {
            let mut all: Vec<Map<String, Value>> = choices
                .iter()
                .filter(|c| c["type"] != "null")
                .map(|c| self.schema(c, parts, open))
                .collect();
            if all.len() == 1 {
                for (k, x) in all.remove(0) {
                    out.entry(k).or_insert(x);
                }
            } else {
                out.insert("anyOf".into(), json!(all));
            }
        }
        out
    }
}

/// Large files are read apart: the other tasks of the server go on.
async fn parse_apart(text: String, link: Option<String>) -> Result<Document, String> {
    tokio::task::spawn_blocking(move || Document::parse(&text, link.as_deref()))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("OpenAPI: {e}"))
}

fn first_line(e: &dyn std::fmt::Display) -> String {
    e.to_string().lines().next().unwrap_or("").to_string()
}

async fn download(link: &str) -> Result<String, String> {
    if !link.starts_with("http://") && !link.starts_with("https://") {
        return Err("OpenAPI Link must start with http:// or https://".into());
    }
    let failed = |e: reqwest::Error| format!("OpenAPI Link cannot be read: {}", e.without_url());
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()
        .map_err(failed)?;
    let mut r = client.get(link).send().await.map_err(failed)?;
    if !r.status().is_success() {
        return Err(format!("OpenAPI Link answers HTTP {}", r.status()));
    }
    let mut all = vec![];
    while let Some(c) = r.chunk().await.map_err(failed)? {
        if all.len() + c.len() > MAX_FILE {
            return Err("the OpenAPI file is larger than 20 MB".into());
        }
        all.extend_from_slice(&c);
    }
    String::from_utf8(all).map_err(|_| "the OpenAPI file is not UTF-8 text".into())
}

/// Content of a file chosen in the form: `data:<type>;base64,<content>,filename:<name>`, alone or
/// in a list.
fn stored_file(file: &str) -> Result<String, String> {
    if file.starts_with("FILE-STORAGE::") {
        return Err("the OpenAPI file is not in this flow: choose it again".into());
    }
    let list: Vec<String> = serde_json::from_str(file).unwrap_or_else(|_| vec![file.to_string()]);
    list.first()
        .and_then(|f| f.split_once("base64,"))
        .and_then(|(_, d)| {
            let d = d.split(',').next().unwrap_or("");
            base64::engine::general_purpose::STANDARD.decode(d).ok()
        })
        .and_then(|b| String::from_utf8(b).ok())
        .ok_or_else(|| "the OpenAPI file cannot be read: choose it again".into())
}

/// Address of a server, its variables replaced by their default value.
fn server_address(server: &Value, link: Option<&str>) -> Option<String> {
    let mut url = server["url"].as_str()?.trim().to_string();
    for (k, v) in server["variables"].as_object().into_iter().flatten() {
        let value = match &v["default"] {
            Value::String(s) => s.clone(),
            v => v.to_string(),
        };
        url = url.replace(&format!("{{{k}}}"), &value);
    }
    if !url.contains("://")
        && let Some(base) = link.and_then(|l| reqwest::Url::parse(l).ok())
    {
        url = base.join(&url).ok()?.to_string();
    }
    (!url.is_empty()).then_some(url)
}

/// Function name of an operation without identifier: `get_events_id`.
fn name_of(method: &str, path: &str) -> String {
    let words = path
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty());
    std::iter::once(method)
        .chain(words)
        .collect::<Vec<_>>()
        .join("_")
}

/// Names between braces of a path.
fn holes(path: &str) -> impl Iterator<Item = &str> {
    path.split('{')
        .skip(1)
        .filter_map(|p| p.split_once('}').map(|(n, _)| n))
}

fn is_json(kind: &str) -> bool {
    let k = kind.split(';').next().unwrap_or("").trim().to_lowercase();
    k == "application/json" || k.ends_with("+json") || k == "*/*" || k == "application/*"
}

/// Content of a body that this module can write best.
fn best_content(body: &Value) -> Option<(String, &Value)> {
    let all = body["content"].as_object()?;
    let rank = |k: &str| match k {
        k if is_json(k) => 0,
        FORM => 1,
        MULTIPART => 2,
        _ => 3,
    };
    let (kind, content) = all.iter().min_by_key(|(k, _)| rank(k))?;
    let kind = if kind.contains('*') {
        "application/json"
    } else {
        kind
    };
    Some((kind.to_string(), content))
}

const FORM: &str = "application/x-www-form-urlencoded";
const MULTIPART: &str = "multipart/form-data";

#[derive(Debug)]
struct Param {
    name: String,
    argument: &'static str,
    required: bool,
    /// Described by a content: its value is sent as JSON.
    json: bool,
    style: String,
    explode: bool,
}

#[derive(Debug)]
struct Body {
    kind: String,
    required: bool,
    is_text: bool,
    is_object: bool,
}

#[derive(Debug)]
pub struct Operation {
    pub name: String,
    pub description: String,
    pub schema: Value,
    method: String,
    path: String,
    params: Vec<Param>,
    body: Option<Body>,
}

/// Text of a value in an address or a header.
fn plain(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Array(a) => a.iter().map(plain).collect::<Vec<_>>().join(","),
        Value::Object(m) => m
            .iter()
            .map(|(k, v)| format!("{k},{}", plain(v)))
            .collect::<Vec<_>>()
            .join(","),
        Value::Null => String::new(),
        v => v.to_string(),
    }
}

fn pair(k: &str, v: &str) -> String {
    format!("{}={}", urlencoding::encode(k), urlencoding::encode(v))
}

/// One query parameter, written as its description asks.
fn query(p: &Param, v: &Value) -> Vec<String> {
    let name = p.name.as_str();
    if p.json {
        return vec![pair(name, &v.to_string())];
    }
    match v {
        Value::Array(a) if p.explode => a.iter().map(|x| pair(name, &plain(x))).collect(),
        Value::Array(a) => {
            let separator = match p.style.as_str() {
                "spaceDelimited" => "%20",
                "pipeDelimited" => "%7C",
                _ => ",",
            };
            let all: Vec<String> = a
                .iter()
                .map(|x| urlencoding::encode(&plain(x)).into_owned())
                .collect();
            vec![format!(
                "{}={}",
                urlencoding::encode(name),
                all.join(separator)
            )]
        }
        Value::Object(m) if p.style == "deepObject" => m
            .iter()
            .map(|(k, x)| pair(&format!("{name}[{k}]"), &plain(x)))
            .collect(),
        Value::Object(m) if p.explode => m.iter().map(|(k, x)| pair(k, &plain(x))).collect(),
        v => vec![pair(name, &plain(v))],
    }
}

/// Value of a form field: a list or an object is sent as JSON.
fn field(v: &Value) -> String {
    match v {
        Value::Array(_) | Value::Object(_) => v.to_string(),
        v => plain(v),
    }
}

/// Removes the keys without value, and the objects that become empty.
fn remove_nulls(m: &mut Map<String, Value>) {
    m.retain(|_, v| match v {
        Value::Null => false,
        Value::Object(o) => {
            remove_nulls(o);
            !o.is_empty()
        }
        Value::Array(a) => {
            a.iter_mut()
                .filter_map(Value::as_object_mut)
                .for_each(remove_nulls);
            true
        }
        _ => true,
    });
}

impl Operation {
    /// Arguments of a call, each group being an object: `$PathParameters`, `$RequestBody`...
    fn arguments(&self, given: &Value, clean: bool) -> Map<String, Value> {
        let mut out = Map::new();
        for argument in PLACES.iter().map(|p| p.1).chain([BODY]) {
            let keep = argument == BODY && self.body.as_ref().is_some_and(|b| b.is_text);
            let v = match given.get(argument) {
                // Some models write an object as a text.
                Some(Value::String(s)) if !keep => {
                    serde_json::from_str(s).unwrap_or_else(|_| json!(s))
                }
                Some(Value::Null) | None => json!({}),
                Some(v) => v.clone(),
            };
            out.insert(argument.into(), v);
        }
        if clean {
            for v in out.values_mut().filter_map(Value::as_object_mut) {
                remove_nulls(v);
            }
        }
        out
    }

    /// Address and options of the request.
    fn request(
        &self,
        server: &str,
        headers: &Map<String, Value>,
        args: &Map<String, Value>,
    ) -> Result<(String, Value), String> {
        let value = |argument: &str, name: &str| {
            args.get(argument)
                .and_then(|a| a.get(name))
                .filter(|v| !v.is_null())
        };
        let mut path = self.path.clone();
        let (mut queries, mut sent) = (vec![], Map::new());
        for p in &self.params {
            let Some(v) = value(p.argument, &p.name) else {
                if p.required {
                    return Err(format!("{}.{} is required", p.argument, p.name));
                }
                continue;
            };
            match p.argument {
                "PathParameters" => {
                    let t = plain(v);
                    if t.is_empty() {
                        return Err(format!("{}.{} is required", p.argument, p.name));
                    }
                    path = path.replace(&format!("{{{}}}", p.name), &urlencoding::encode(&t));
                }
                "QueryParameters" => queries.extend(query(p, v)),
                _ => {
                    sent.insert(p.name.clone(), json!(plain(v)));
                }
            }
        }
        // `..` is not encoded and would reach another operation.
        if path.split('/').any(|s| s == "." || s == "..") {
            return Err("a path parameter cannot be . or ..".into());
        }

        let mut body = Value::Null;
        if let Some(b) = &self.body {
            let given = args.get(BODY).unwrap_or(&Value::Null);
            let empty = given.as_object().is_some_and(Map::is_empty);
            if empty && b.required && b.is_text {
                return Err(format!("{BODY} is required"));
            }
            if b.is_object && !given.is_object() {
                return Err(format!("{BODY} must be a JSON object"));
            }
            if !empty || b.required {
                let mut kind = b.kind.clone();
                body = json!(match given {
                    v if is_json(&b.kind) => v.to_string(),
                    Value::Object(m) if b.kind == FORM => m
                        .iter()
                        .map(|(k, v)| pair(k, &field(v)))
                        .collect::<Vec<_>>()
                        .join("&"),
                    Value::Object(m) if b.kind == MULTIPART => {
                        let (k, text) = multipart(m)?;
                        kind = k;
                        text
                    }
                    v => field(v),
                });
                sent.insert("Content-Type".into(), json!(kind));
            }
        }
        // The headers of the author replace those of the model.
        for (k, v) in headers {
            sent.retain(|s, _| !s.eq_ignore_ascii_case(k));
            sent.insert(k.clone(), json!(plain(v)));
        }
        let mut url = format!("{}{path}", server.trim_end_matches('/'));
        if !queries.is_empty() {
            url += if url.contains('?') { "&" } else { "?" };
            url += &queries.join("&");
        }
        let mut options = json!({"method": self.method, "headers": sent});
        if !body.is_null() {
            options["body"] = body;
        }
        Ok((url, options))
    }
}

/// Fields as texts: a file cannot be attached.
fn multipart(m: &Map<String, Value>) -> Result<(String, String), String> {
    let mut text = String::new();
    let boundary = "----vibeflow-7d9f2c51e8b04a36";
    for (k, v) in m {
        let v = field(v);
        if k.contains(['"', '\r', '\n']) || v.contains(boundary) {
            return Err(format!("the field {k} cannot be sent"));
        }
        text +=
            &format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{k}\"\r\n\r\n{v}\r\n");
    }
    text += &format!("--{boundary}--\r\n");
    Ok((format!("{MULTIPART}; boundary={boundary}"), text))
}

/// The operations of a node with its settings.
#[derive(Debug)]
pub struct Toolkit {
    pub operations: Vec<Operation>,
    pub return_direct: bool,
    server: String,
    headers: Map<String, Value>,
    remove_nulls: bool,
}

/// Endpoints chosen on the node; the original stores `error` when its list was empty.
pub fn chosen_endpoints(config: &Map<String, Value>) -> Vec<String> {
    let v = config.get("selectedEndpoints").unwrap_or(&Value::Null);
    let list: Vec<String> = match v {
        Value::String(s) => serde_json::from_str(s).unwrap_or_default(),
        v => serde_json::from_value(v.clone()).unwrap_or_default(),
    };
    list.into_iter().filter(|n| n != "error").collect()
}

impl Toolkit {
    pub async fn new(config: &Map<String, Value>) -> Result<Self, String> {
        let headers = match config.get("headers") {
            Some(Value::Object(m)) => m.clone(),
            Some(Value::String(s)) if !s.trim().is_empty() => serde_json::from_str(s)
                .map_err(|_| "OpenAPI: Headers must be a JSON object of names and values")?,
            _ => Map::new(),
        };
        let document = Document::read(config).await?;
        let operations = document.operations(&chosen_endpoints(config));
        if operations.is_empty() {
            return Err("OpenAPI: none of the chosen endpoints is in this file".into());
        }
        let server = match text_of(config, "selectedServer") {
            "" | "error" => document.servers.first().map_or("", |s| s.0.as_str()),
            s => s,
        };
        if !server.starts_with("http://") && !server.starts_with("https://") {
            return Err(format!(
                "OpenAPI: the address of the server must start with http:// or https:// (\"{server}\"): type it in Server"
            ));
        }
        // The first version sent the requests from JavaScript, which a flow could replace.
        let code = text_of(config, "customCode");
        if !code.is_empty() && !(code.contains("fetch(") && code.len() < 600) {
            tracing::warn!("OpenAPI Toolkit: the JavaScript of the node is ignored since 2.0");
        }
        Ok(Self {
            operations,
            return_direct: is_on(config, "returnDirect"),
            server: server.into(),
            headers,
            remove_nulls: is_on(config, "removeNulls"),
        })
    }

    /// Checked arguments, address and options of a call.
    pub(crate) fn prepared(
        &self,
        op: &Operation,
        args: &Value,
    ) -> Result<(Map<String, Value>, String, Value), String> {
        let args = op.arguments(args, self.remove_nulls);
        let (url, options) = op.request(&self.server, &self.headers, &args)?;
        Ok((args, url, options))
    }

    /// Sends the request of an operation. A refusal of the service is a text for the model.
    pub async fn send(
        &self,
        client: &reqwest::Client,
        op: &Operation,
        args: &Value,
        limit: Duration,
    ) -> Result<String, String> {
        let (_, url, options) = self.prepared(op, args)?;
        let method = options["method"].as_str().unwrap_or("GET").to_uppercase();
        let method = reqwest::Method::from_bytes(method.as_bytes()).map_err(|e| e.to_string())?;
        let mut request = client.request(method, url).timeout(limit);
        for (k, v) in options["headers"].as_object().into_iter().flatten() {
            request = request.header(k.as_str(), v.as_str().unwrap_or(""));
        }
        if let Some(body) = options["body"].as_str() {
            request = request.body(body.to_string());
        }
        // The address may hold a key.
        let failed = |e: reqwest::Error| {
            let e = e.without_url();
            let cause = std::error::Error::source(&e).map(|c| format!(": {c}"));
            format!("the request failed: {e}{}", cause.unwrap_or_default())
        };
        let mut r = request.send().await.map_err(failed)?;
        let status = r.status();
        let mut all = vec![];
        while let Some(c) = r.chunk().await.map_err(failed)? {
            if all.len() + c.len() > MAX_ANSWER {
                return Err("the answer is larger than 20 MB".into());
            }
            all.extend_from_slice(&c);
        }
        let text = String::from_utf8_lossy(&all);
        Ok(if status.is_success() {
            text.into_owned()
        } else {
            format!("HTTP {status}\n{text}")
        })
    }
}
