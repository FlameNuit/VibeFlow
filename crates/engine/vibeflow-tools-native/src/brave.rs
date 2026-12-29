//! Brave Search MCP: the tools of the Brave server, without Node.js. They run in the server and
//! call the Brave Search API.

use crate::web::pick;
use crate::{ToolEnv, arg_bool, arg_str, truncate};
use serde_json::{Map, Value, json};
use std::time::Duration;
use vibeflow_node_api::NodeError;
use vibeflow_node_api::runtime::{Tool, ToolCallContext};

pub const BRAVE_API: &str = "https://api.search.brave.com";
/// The service answers the summary when it is written: number of tries, twice a second.
const SUMMARY_TRIES: usize = 40;
const MAX_PLACES: usize = 20;

/// Name, description, path.
pub(crate) const TOOLS: &[(&str, &str, &str)] = &[
    (
        "brave_web_search",
        "Searches the web. For recent events or unusual subjects. Other kinds of results (news, videos, faq, discussions...) come with result_filter",
        "web/search",
    ),
    (
        "brave_local_search",
        "Searches for places near somewhere (restaurants, shops, services): address, telephone, rating, opening hours. Answers web results when no place is known",
        "web/search",
    ),
    (
        "brave_place_search",
        "Searches for places around coordinates or a named location, within a radius",
        "local/place_search",
    ),
    (
        "brave_video_search",
        "Searches for videos: address, title, description, duration",
        "videos/search",
    ),
    (
        "brave_image_search",
        "Searches for images: page, address and size of each image",
        "images/search",
    ),
    (
        "brave_news_search",
        "Searches the news of the last 24 hours, or of the period given by freshness",
        "news/search",
    ),
    (
        "brave_summarizer",
        "Gives the written summary of a web search. First call brave_web_search with summary set to true, then give the summary_key of its answer",
        "summarizer/search",
    ),
    (
        "brave_llm_context",
        "Searches the web and gives the passages of the pages that answer the question, ready to be read",
        "llm/context",
    ),
];

const PLACE: &[&str] = &[
    "id",
    "title",
    "url",
    "description",
    "postal_address",
    "coordinates",
    "contact",
    "rating",
    "price_range",
    "opening_hours",
    "distance",
    "categories",
    "serves_cuisine",
];

fn whole(min: u32, max: u32, default: Option<u32>, text: &str) -> Value {
    let mut v = json!({"type": "integer", "minimum": min, "maximum": max, "description": text});
    if let Some(d) = default {
        v["default"] = json!(d);
    }
    v
}

fn one_of(values: &[&str], default: Option<&str>, text: &str) -> Value {
    let mut v = json!({"type": "string", "enum": values, "description": text});
    if let Some(d) = default {
        v["default"] = json!(d);
    }
    v
}

/// Properties of the arguments. A default value is sent when the model gives nothing.
fn properties(name: &str) -> Map<String, Value> {
    let mut p = Map::new();
    let mut add = |k: &str, v: Value| {
        p.insert(k.into(), v);
    };
    let text = |d: &str| json!({"type": "string", "description": d});
    let flag = |d: &str| json!({"type": "boolean", "description": d});
    if name == "brave_summarizer" {
        add("key", text("summary_key of a web search"));
        add(
            "entity_info",
            flag("Adds what is known of the people, places and things of the summary"),
        );
        add("inline_references", flag("Adds the sources in the text"));
        return p;
    }
    let web = matches!(name, "brave_web_search" | "brave_local_search");
    let place = name == "brave_place_search";
    let context = name == "brave_llm_context";
    add(
        "query",
        text("What is searched: 400 characters and 50 words at most"),
    );
    add(
        "country",
        text("Country of the results: code of 2 letters, for example US or FR"),
    );
    add(
        "search_lang",
        text("Language of the results, for example en or fr"),
    );
    add(
        "count",
        match name {
            "brave_image_search" => whole(1, 200, Some(50), "Number of results"),
            _ if web => whole(1, 20, Some(10), "Number of results"),
            _ => whole(1, 50, Some(20), "Number of results"),
        },
    );
    add(
        "spellcheck",
        flag("Corrects the spelling of the query (default true)"),
    );
    if !context {
        add(
            "safesearch",
            match name {
                "brave_image_search" => one_of(
                    &["off", "strict"],
                    Some("strict"),
                    "Filter of the adult contents",
                ),
                _ => one_of(
                    &["off", "moderate", "strict"],
                    Some(if place { "strict" } else { "moderate" }),
                    "Filter of the adult contents",
                ),
            },
        );
    }
    if web || matches!(name, "brave_video_search" | "brave_news_search") {
        add("offset", whole(0, 9, None, "Page of results, from 0"));
    }
    if !context && name != "brave_image_search" {
        add(
            "ui_lang",
            text("Language of the interface texts, for example en-US or fr-FR"),
        );
    }
    if !place && name != "brave_image_search" {
        let mut v = text(
            "Age of the pages: pd (24 hours), pw (7 days), pm (31 days), py (a year), or a period 2025-01-01to2025-01-31",
        );
        if name == "brave_news_search" {
            v["default"] = json!("pd");
        }
        add("freshness", v);
    }
    if web || context || name == "brave_news_search" {
        add(
            "goggles",
            json!({"type": "array", "items": {"type": "string"}, "description": "Rules that re-rank the results: addresses of Goggles, or their text"}),
        );
    }
    if web || name == "brave_news_search" {
        add(
            "extra_snippets",
            flag("Adds up to 5 other extracts of each page, with the plans that allow it"),
        );
    }
    if web || place {
        add(
            "units",
            one_of(&["metric", "imperial"], None, "Units of measurement"),
        );
    }
    if web {
        add(
            "text_decorations",
            flag("Keeps the marks around the words found (default false)"),
        );
    }
    if name == "brave_web_search" {
        add(
            "result_filter",
            json!({"type": "array", "items": {"type": "string", "enum": ["discussions", "faq", "infobox", "news", "query", "summarizer", "videos", "web", "locations", "rich"]},
                "default": ["web", "query"], "description": "Kinds of results"}),
        );
        add(
            "summary",
            flag("Asks for a summary, read afterwards with brave_summarizer"),
        );
    }
    if place {
        let number = |min: i32, max: i32, d: &str| json!({"type": "number", "minimum": min, "maximum": max, "description": d});
        add("latitude", number(-90, 90, "Latitude, with longitude"));
        add("longitude", number(-180, 180, "Longitude, with latitude"));
        add(
            "location",
            text(
                "Name of the location, instead of the coordinates, for example: san francisco ca united states",
            ),
        );
        add(
            "radius",
            json!({"type": "number", "minimum": 0, "description": "Distance around the location, in meters"}),
        );
        add("geoloc", text("Position of the user: latitudexlongitude"));
    }
    if context {
        add(
            "maximum_number_of_urls",
            whole(1, 50, None, "Number of pages (default 20)"),
        );
        add(
            "maximum_number_of_tokens",
            whole(1024, 32768, None, "Size of the answer (default 8192)"),
        );
        add(
            "maximum_number_of_tokens_per_url",
            whole(512, 8192, None, "Size for one page (default 4096)"),
        );
        add(
            "context_threshold_mode",
            one_of(
                &["disabled", "strict", "lenient", "balanced"],
                None,
                "How closely the passages must match the question (default lenient)",
            ),
        );
        add("enable_local", flag("Also searches for places"));
        add(
            "enable_source_metadata",
            flag("Adds the site name of each source"),
        );
    }
    p
}

pub(crate) struct BraveTool {
    pub(crate) name: &'static str,
    pub(crate) description: &'static str,
    path: &'static str,
    key: String,
    base: String,
    max: usize,
}

impl BraveTool {
    pub(crate) fn new(
        t: &'static (&'static str, &'static str, &'static str),
        secret: &Map<String, Value>,
        env: &ToolEnv,
    ) -> Self {
        Self {
            name: t.0,
            description: t.1,
            path: t.2,
            key: secret
                .get("braveApiKey")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .into(),
            base: env.brave_api.trim_end_matches('/').into(),
            max: env.max_output,
        }
    }

    fn error(&self, m: impl std::fmt::Display) -> NodeError {
        NodeError::Message(format!("{}: {m}", self.name))
    }

    /// Parameters of the request: the given arguments that the tool declares, and the defaults.
    fn query(&self, args: &Value) -> Result<Vec<(String, String)>, NodeError> {
        let mut out = vec![];
        for (k, p) in properties(self.name) {
            let v = match args.get(&k) {
                None | Some(Value::Null) => p["default"].clone(),
                Some(v) => v.clone(),
            };
            let name = if k == "query" { "q" } else { &k };
            match v {
                Value::Null => {}
                Value::Array(a) => {
                    let all: Vec<String> = a
                        .iter()
                        .map(|v| v.as_str().map_or_else(|| v.to_string(), str::to_string))
                        .collect();
                    if k == "goggles" {
                        out.extend(all.into_iter().map(|g| (name.to_string(), g)));
                    } else if !all.is_empty() {
                        out.push((name.into(), all.join(",")));
                    }
                }
                Value::String(s) if s.trim().is_empty() => {}
                v => out.push((
                    name.into(),
                    v.as_str().map_or_else(|| v.to_string(), str::to_string),
                )),
            }
        }
        let has = |k: &str| out.iter().any(|(n, _)| n == k);
        match self.name {
            "brave_summarizer" if !has("key") => return Err(self.error("key is required")),
            "brave_place_search" if !has("q") && !has("location") && !has("latitude") => {
                return Err(self.error("query, location or latitude and longitude are required"));
            }
            "brave_summarizer" | "brave_place_search" => {}
            _ if !has("q") => return Err(self.error("query is required")),
            _ => {}
        }
        if self.path == "web/search" && !has("text_decorations") {
            out.push(("text_decorations".into(), "false".into()));
        }
        Ok(out)
    }

    async fn get(
        &self,
        path: &str,
        query: &[(String, String)],
        ctx: &ToolCallContext,
    ) -> Result<Value, NodeError> {
        if self.key.is_empty() {
            return Err(self.error("the credential has no API key"));
        }
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(60))
            // The key is never sent to another address.
            .redirect(reqwest::redirect::Policy::none())
            .user_agent(concat!("VibeFlow/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(|e| self.error(e))?;
        let req = http
            .get(format!("{}/res/v1/{path}", self.base))
            .query(query)
            .header("Accept", "application/json")
            .header("X-Subscription-Token", &self.key);
        let work = async {
            let r = req.send().await?;
            Ok::<_, reqwest::Error>((r.status(), r.text().await?))
        };
        let (status, text) = tokio::select! {
            _ = ctx.cancel.cancelled() => return Err(NodeError::Aborted),
            r = work => r.map_err(|e| self.error(format!("Brave Search cannot be reached: {}", e.without_url())))?,
        };
        let body: Value = serde_json::from_str(&text).unwrap_or_default();
        if status.is_success() && body.is_object() {
            return Ok(body);
        }
        let e = &body["error"];
        let reason = ["detail", "code"]
            .iter()
            .find_map(|k| e[*k].as_str())
            .unwrap_or("");
        let reason = truncate(reason.replace(&self.key, "***"), 300);
        Err(self.error(match status.as_u16() {
            429 => "Brave Search refuses for now: too many requests, or the quota of the plan is used up"
                .into(),
            401 | 403 => format!("Brave Search refuses the API key for this search. {reason}"),
            s => format!("Brave Search answered {s}. {reason}"),
        }))
    }

    /// Places of a web search, with their details.
    async fn local(
        &self,
        mut query: Vec<(String, String)>,
        ctx: &ToolCallContext,
    ) -> Result<Value, NodeError> {
        query.push(("result_filter".into(), "web,locations".into()));
        let r = self.get(self.path, &query, ctx).await?;
        let ids: Vec<(String, String)> = r["locations"]["results"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|p| p["id"].as_str())
            .take(MAX_PLACES)
            .map(|id| ("ids".to_string(), id.to_string()))
            .collect();
        if ids.is_empty() {
            return Ok(json!({
                "note": "No place was found: the plan of the API key does not include them, or the question is not precise enough",
                "web": web_results(&r["web"]),
            }));
        }
        let (places, texts) = tokio::join!(
            self.get("local/pois", &ids, ctx),
            self.get("local/descriptions", &ids, ctx)
        );
        // The descriptions are only an addition.
        let texts = texts.unwrap_or_default();
        let mut places = pick(&places?["results"], PLACE);
        for p in &mut places {
            let text = texts["results"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|t| t["id"] == p["id"] && t["description"].is_string());
            if let Some(t) = text {
                p["description"] = t["description"].clone();
            }
        }
        Ok(json!({ "places": places }))
    }

    async fn summary(
        &self,
        query: &[(String, String)],
        ctx: &ToolCallContext,
    ) -> Result<Value, NodeError> {
        for _ in 0..SUMMARY_TRIES {
            let r = self.get(self.path, query, ctx).await?;
            match r["status"].as_str() {
                Some("complete") => {
                    let mut o =
                        json!({"title": r["title"], "summary": summary_text(&r["summary"])});
                    if r["entities_infos"]
                        .as_object()
                        .is_some_and(|m| !m.is_empty())
                    {
                        o["entities"] = r["entities_infos"].clone();
                    }
                    return Ok(o);
                }
                Some("failed") => {
                    return Err(self.error("Brave Search has no summary for this search"));
                }
                _ => {}
            }
            tokio::select! {
                _ = ctx.cancel.cancelled() => return Err(NodeError::Aborted),
                _ = tokio::time::sleep(Duration::from_millis(500)) => {}
            }
        }
        Err(self.error("the summary is not ready: try again later"))
    }
}

fn web_results(section: &Value) -> Vec<Value> {
    pick(
        &section["results"],
        &["title", "url", "description", "age", "extra_snippets"],
    )
}

/// Pieces of a summary, put back into a text.
fn summary_text(parts: &Value) -> String {
    let mut out = String::new();
    // Kind and number of the current list.
    let mut list: Option<(bool, usize)> = None;
    for p in parts.as_array().into_iter().flatten() {
        let d = &p["data"];
        match p["type"].as_str().unwrap_or("") {
            "token" => out.push_str(d.as_str().unwrap_or("")),
            "enum_start" => list = Some((d == "ol", 0)),
            "enum_item" => {
                let mark = match &mut list {
                    Some((true, n)) => {
                        *n += 1;
                        format!("{n}.")
                    }
                    _ => "-".into(),
                };
                let text = ["text", "name"]
                    .iter()
                    .find_map(|k| d[*k].as_str())
                    .or(d.as_str())
                    .unwrap_or("");
                out.push_str(&format!("\n{mark} {text}"));
            }
            "enum_end" => {
                list = None;
                out.push('\n');
            }
            "inline_reference" => {
                if let Some(url) = d["url"].as_str() {
                    out.push_str(&format!(" [{}]({url})", d["number"]));
                }
            }
            _ => {}
        }
    }
    out.trim().into()
}

/// Useful fields of an answer.
fn compact(name: &str, r: &Value) -> Value {
    match name {
        "brave_place_search" => {
            let mut o = json!({ "places": pick(&r["results"], PLACE) });
            if r["location"].is_object() {
                o["location"] = r["location"].clone();
            }
            o
        }
        "brave_image_search" => {
            let mut all = pick(&r["results"], &["title", "url", "source", "confidence"]);
            let images = r["results"].as_array().into_iter().flatten();
            for (o, i) in all.iter_mut().zip(images) {
                let p = &i["properties"];
                o["image"] = json!({"url": p["url"], "width": p["width"], "height": p["height"]});
            }
            json!({ "images": all })
        }
        "brave_video_search" => {
            let mut all = pick(&r["results"], &["title", "url", "description", "age"]);
            let videos = r["results"].as_array().into_iter().flatten();
            for (o, v) in all.iter_mut().zip(videos) {
                for k in ["duration", "views", "creator", "publisher"] {
                    if !v["video"][k].is_null() {
                        o[k] = v["video"][k].clone();
                    }
                }
            }
            json!({ "videos": all })
        }
        "brave_news_search" => json!({ "news": pick(&r["results"], &[
            "title", "url", "description", "age", "page_age", "breaking", "extra_snippets",
        ]) }),
        "brave_llm_context" => json!({"grounding": r["grounding"], "sources": r["sources"]}),
        _ => {
            let mut o = json!({ "web": web_results(&r["web"]) });
            for k in ["news", "videos", "discussions"] {
                let v = web_results(&r[k]);
                if !v.is_empty() {
                    o[k] = json!(v);
                }
            }
            let faq = pick(
                &r["faq"]["results"],
                &["question", "answer", "title", "url"],
            );
            if !faq.is_empty() {
                o["faq"] = json!(faq);
            }
            let info = pick(
                &r["infobox"]["results"],
                &["title", "url", "description", "long_desc"],
            );
            if !info.is_empty() {
                o["infobox"] = json!(info);
            }
            let places = pick(&r["locations"]["results"], PLACE);
            if !places.is_empty() {
                o["places"] = json!(places);
            }
            if r["rich"].is_object() {
                o["rich"] = r["rich"].clone();
            }
            if let Some(k) = r["summarizer"]["key"].as_str() {
                o["summary_key"] = json!(k);
            }
            if r["query"]["more_results_available"].is_boolean() {
                o["more_results"] = r["query"]["more_results_available"].clone();
            }
            o
        }
    }
}

#[async_trait::async_trait]
impl Tool for BraveTool {
    fn name(&self) -> String {
        self.name.into()
    }
    fn description(&self) -> String {
        self.description.into()
    }
    fn schema(&self) -> Value {
        let required: &[&str] = match self.name {
            "brave_summarizer" => &["key"],
            "brave_place_search" => &[],
            _ => &["query"],
        };
        json!({"type": "object", "properties": properties(self.name), "required": required})
    }
    async fn call(&self, args: Value, ctx: &ToolCallContext) -> Result<String, NodeError> {
        // A single text is the question itself.
        let args = match args {
            Value::String(q) => json!({ "query": q }),
            a => a,
        };
        let mut query = self.query(&args)?;
        let out = match self.name {
            "brave_local_search" => self.local(query, ctx).await?,
            "brave_summarizer" => self.summary(&query, ctx).await?,
            _ => {
                if self.name == "brave_web_search"
                    && arg_bool(&args, "summary", false)
                    && arg_str(&args, "result_filter").is_empty()
                {
                    // The default filter would hide the key of the summary.
                    query.retain(|(k, _)| k != "result_filter");
                }
                compact(self.name, &self.get(self.path, &query, ctx).await?)
            }
        };
        let out = serde_json::to_string_pretty(&out).map_err(|e| self.error(e))?;
        Ok(truncate(out, self.max))
    }
}
