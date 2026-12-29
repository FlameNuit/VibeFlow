//! Weaviate, by its REST and GraphQL interfaces.

use crate::http::Http;
use crate::{Database, Hit, OWNER, Point, Result, Settings, fail, flat, hits};
use async_trait::async_trait;
use reqwest::Method;
use serde_json::{Map, Value, json};

pub struct Weaviate {
    http: Http,
    class: String,
    text_key: String,
    filter: Option<Value>,
}

fn is_name(s: &str) -> bool {
    !s.is_empty()
        && !s.starts_with(|c: char| c.is_ascii_digit())
        && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Property name accepted by Weaviate.
fn property(k: &str) -> String {
    let k: String = k
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    let bad = matches!(k.as_str(), "id" | "vector") || k.starts_with(|c: char| c.is_ascii_digit());
    if bad { format!("_{k}") } else { k }
}

impl Weaviate {
    pub fn new(c: &Settings) -> Result<Self> {
        let host = c.need("weaviateHost", "Weaviate Host/URL")?;
        let url = match (host.contains("://"), c.flag("weaviateHttpSecure", true)) {
            (true, _) => host,
            (_, true) => format!("https://{host}"),
            (_, false) => format!("http://{host}"),
        };
        let key = match c.secret("weaviateApiKey") {
            k if k.is_empty() => k,
            k => format!("Bearer {k}"),
        };
        let class = c.need("weaviateIndex", "Weaviate Index")?;
        if !is_name(&class) || !class.starts_with(|c: char| c.is_ascii_uppercase()) {
            return fail(
                "Weaviate Index must start with a capital letter and only hold letters, digits and _",
            );
        }
        Ok(Self {
            http: Http::new("Weaviate", &url)?.header("authorization", &key)?,
            class,
            text_key: property(&c.or("weaviateTextKey", "text")),
            filter: c.object("weaviateFilter", "Weaviate Search Filter")?,
        })
    }
}

/// Value written in the GraphQL syntax: the keys and the operators have no quotes.
fn literal(v: &Value) -> Result<String> {
    Ok(match v {
        Value::Object(m) => {
            let mut parts = vec![];
            for (k, v) in m {
                if !is_name(k) {
                    return fail(format!("Weaviate Search Filter: unknown key {k}"));
                }
                let v = match v.as_str() {
                    Some(o) if k == "operator" && is_name(o) => o.to_string(),
                    _ => literal(v)?,
                };
                parts.push(format!("{k}: {v}"));
            }
            format!("{{{}}}", parts.join(", "))
        }
        Value::Array(a) => {
            let parts: Result<Vec<String>> = a.iter().map(literal).collect();
            format!("[{}]", parts?.join(", "))
        }
        v => v.to_string(),
    })
}

#[async_trait]
impl Database for Weaviate {
    async fn dimension(&self) -> Result<Option<usize>> {
        let path = format!("/v1/schema/{}", self.class);
        let Some(v) = self.http.find(Method::GET, &path, None).await? else {
            return Ok(None);
        };
        match v["vectorIndexConfig"]["distance"].as_str() {
            Some("cosine") => Ok(Some(0)),
            d => fail(format!(
                "The Weaviate index {} does not use the cosine distance ({}): choose another one",
                self.class,
                d.unwrap_or("named vectors")
            )),
        }
    }

    async fn create(&self, _: usize) -> Result<()> {
        let b = json!({
            "class": self.class,
            "vectorizer": "none",
            "vectorIndexConfig": {"distance": "cosine"},
            "properties": [
                {"name": self.text_key, "dataType": ["text"]},
                {"name": OWNER, "dataType": ["text"], "tokenization": "field"},
            ],
        });
        self.http.post("/v1/schema", b).await?;
        Ok(())
    }

    async fn write(&self, points: &[Point]) -> Result<()> {
        let objects: Vec<Value> = points
            .iter()
            .map(|p| {
                let mut m: Map<String, Value> = flat(&p.metadata, "_")
                    .into_iter()
                    .map(|(k, v)| (property(&k), v))
                    .collect();
                m.insert(self.text_key.clone(), json!(p.content));
                m.insert(OWNER.into(), json!(p.store));
                json!({"class": self.class, "id": p.id, "vector": p.vector, "properties": m})
            })
            .collect();
        let v = self
            .http
            .post("/v1/batch/objects", json!({"objects": objects}))
            .await?;
        // Each object has its own state.
        let rows = v.as_array().map(Vec::as_slice).unwrap_or_default();
        let wrong: Vec<&str> = rows
            .iter()
            .filter_map(|o| o["result"]["errors"]["error"][0]["message"].as_str())
            .collect();
        match wrong.first() {
            Some(e) => fail(format!("Weaviate refused {} chunks: {e}", wrong.len())),
            None => Ok(()),
        }
    }

    async fn remove(&self, ids: &[String]) -> Result<()> {
        let chosen = json!({"path": ["id"], "operator": "ContainsAny", "valueTextArray": ids});
        let b = json!({"match": {"class": self.class, "where": chosen}});
        let v = self
            .http
            .call(Method::DELETE, "/v1/batch/objects", Some(b))
            .await?;
        match v["results"]["failed"].as_u64() {
            Some(n) if n > 0 => fail(format!("Weaviate did not delete {n} chunks")),
            _ => Ok(()),
        }
    }

    async fn find(&self, store: &str, vector: &[f32], _: &str, k: usize) -> Result<Vec<Hit>> {
        let mine = json!({"path": [OWNER], "operator": "Equal", "valueText": store});
        let filter = match &self.filter {
            Some(f) => json!({"operator": "And", "operands": [mine, f]}),
            None => mine,
        };
        let query = format!(
            "{{ Get {{ {}(nearVector: {{vector: {}}}, limit: {k}, where: {}) {{ _additional {{ id distance }} }} }} }}",
            self.class,
            json!(vector),
            literal(&filter)?
        );
        let v = self
            .http
            .post("/v1/graphql", json!({"query": query}))
            .await?;
        if let Some(e) = v["errors"][0]["message"].as_str() {
            return fail(format!("Weaviate: {e}"));
        }
        let rows: Value = v["data"]["Get"][&self.class]
            .as_array()
            .into_iter()
            .flatten()
            .map(|r| r["_additional"].clone())
            .collect();
        Ok(hits(&rows, "id", |r| Some(1.0 - r["distance"].as_f64()?)))
    }
}
