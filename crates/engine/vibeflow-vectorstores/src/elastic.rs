//! Elasticsearch 8 and OpenSearch 2 or later.

use crate::http::{Http, basic};
use crate::{Database, Hit, OWNER, Point, Result, Settings, fail, hits};
use async_trait::async_trait;
use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use reqwest::Method;
use serde_json::{Value, json};

const FIELD: &str = "embedding";

pub struct Elastic {
    http: Http,
    path: String,
    /// Name of the distance for the product.
    similarity: String,
    /// Search engine of OpenSearch, `None` for Elasticsearch.
    engine: Option<String>,
}

/// Address held by the `Cloud ID` of Elastic Cloud: `name:base64(host$uuid$…)`.
fn cloud_address(id: &str) -> Result<String> {
    if id.contains("://") {
        return Ok(id.into());
    }
    let decoded = id
        .rsplit_once(':')
        .and_then(|(_, b)| BASE64.decode(b).ok())
        .and_then(|b| String::from_utf8(b).ok());
    let mut parts = decoded.as_deref().unwrap_or("").split('$');
    match (parts.next(), parts.next()) {
        (Some(host), Some(es)) if !host.is_empty() && !es.is_empty() => {
            Ok(format!("https://{es}.{host}"))
        }
        _ => fail("The Cloud ID of the credential is neither an address nor a valid Cloud ID"),
    }
}

impl Elastic {
    pub fn elasticsearch(c: &Settings) -> Result<Self> {
        let (address, auth) = match c.secret("endpoint") {
            url if !url.is_empty() => (url, format!("ApiKey {}", c.secret("apiKey"))),
            _ => match c.secret("cloudId") {
                id if id.is_empty() => return fail("Elasticsearch needs a credential"),
                id => (
                    cloud_address(&id)?,
                    basic(&c.secret("username"), &c.secret("password")),
                ),
            },
        };
        Ok(Self {
            http: Http::new("Elasticsearch", &address)?.header("authorization", &auth)?,
            path: Self::path(c)?,
            similarity: c.or("similarity", "cosine"),
            engine: None,
        })
    }

    pub fn opensearch(c: &Settings) -> Result<Self> {
        let address = c.secret("openSearchUrl");
        if address.is_empty() {
            return fail("OpenSearch needs a credential");
        }
        let auth = basic(&c.secret("user"), &c.secret("password"));
        Ok(Self {
            http: Http::new("OpenSearch", &address)?.header("authorization", &auth)?,
            path: Self::path(c)?,
            similarity: c.or("spaceType", "cosinesimil"),
            engine: Some(c.or("engine", "lucene")),
        })
    }

    fn path(c: &Settings) -> Result<String> {
        let name = c.name("indexName", "Index Name")?;
        // `_all`, `*` and lists would reach other indexes.
        if name.starts_with(['_', '-', '+']) || name.contains(['*', ',', '?', '<', '>', ' ', '/']) {
            return fail("Index Name is not valid");
        }
        Ok(format!("/{}", urlencoding::encode(&name)))
    }

    async fn bulk(&self, lines: &[Value]) -> Result<()> {
        let path = format!("{}/_bulk?refresh=true", self.path);
        let v = self.http.lines(&path, lines).await?;
        // Each line has its own state. A missing line to delete is not an error.
        let wrong: Vec<&str> = v["items"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|i| i.as_object()?.values().next()?.get("error"))
            .map(|e| e["reason"].as_str().unwrap_or("unknown error"))
            .collect();
        match wrong.first() {
            Some(e) => fail(format!("The index refused {} chunks: {e}", wrong.len())),
            None => Ok(()),
        }
    }
}

#[async_trait]
impl Database for Elastic {
    async fn dimension(&self) -> Result<Option<usize>> {
        let path = format!("{}/_mapping", self.path);
        let Some(v) = self.http.find(Method::GET, &path, None).await? else {
            return Ok(None);
        };
        // The answer has the real name of the index, which may be behind an alias.
        let index = v.as_object().and_then(|m| m.values().next());
        let f = index.map_or(&Value::Null, |i| &i["mappings"]["properties"][FIELD]);
        if f.is_null() {
            return fail(format!(
                "This index has no vector field named {FIELD}: choose another one"
            ));
        }
        let (size, used) = match self.engine {
            None => (&f["dims"], f["similarity"].as_str().unwrap_or("cosine")),
            Some(_) => {
                let at = f["method"]["space_type"].as_str();
                let at = at.or_else(|| f["space_type"].as_str());
                (&f["dimension"], at.unwrap_or("l2"))
            }
        };
        if used != self.similarity {
            return fail(format!(
                "This index uses the distance {used}: choose it in the configuration"
            ));
        }
        Ok(Some(size.as_u64().unwrap_or(0) as usize))
    }

    async fn create(&self, dimension: usize) -> Result<()> {
        let s = &self.similarity;
        let vector = match &self.engine {
            None => {
                json!({"type": "dense_vector", "dims": dimension, "index": true, "similarity": s})
            }
            Some(e) => {
                let method = json!({"name": "hnsw", "engine": e, "space_type": s});
                json!({"type": "knn_vector", "dimension": dimension, "method": method})
            }
        };
        let mut b = json!({"mappings": {"properties": {
            FIELD: vector,
            "text": {"type": "text"},
            "metadata": {"type": "object"},
            OWNER: {"type": "keyword"},
        }}});
        if self.engine.is_some() {
            b["settings"] = json!({"index.knn": true});
        }
        self.http.call(Method::PUT, &self.path, Some(b)).await?;
        Ok(())
    }

    async fn write(&self, points: &[Point]) -> Result<()> {
        let mut lines = vec![];
        for p in points {
            lines.push(json!({"index": {"_id": p.id}}));
            lines.push(
                json!({FIELD: p.vector, "text": p.content, "metadata": p.metadata, OWNER: p.store}),
            );
        }
        self.bulk(&lines).await
    }

    async fn remove(&self, ids: &[String]) -> Result<()> {
        let lines: Vec<Value> = ids.iter().map(|i| json!({"delete": {"_id": i}})).collect();
        self.bulk(&lines).await
    }

    async fn find(&self, store: &str, vector: &[f32], _: &str, k: usize) -> Result<Vec<Hit>> {
        let mine = json!({"term": {OWNER: store}});
        let more = (k * 10).clamp(100, 10_000);
        let mut b = json!({"size": k, "_source": false});
        match self.engine.as_deref() {
            None => {
                b["knn"] = json!({"field": FIELD, "query_vector": vector, "k": k, "num_candidates": more, "filter": mine});
            }
            // This engine cannot filter by itself.
            Some("nmslib") => {
                let knn = json!({"knn": {FIELD: {"vector": vector, "k": more}}});
                b["query"] = json!({"bool": {"must": [knn], "filter": [mine]}});
            }
            Some(_) => {
                b["query"] = json!({"knn": {FIELD: {"vector": vector, "k": k, "filter": mine}}});
            }
        }
        let path = format!("{}/_search", self.path);
        let v = self.http.post(&path, b).await?;
        // These similarities are given as `(1 + similarity) / 2`.
        let halved = matches!(
            self.similarity.as_str(),
            "cosine" | "dot_product" | "cosinesimil"
        );
        Ok(hits(&v["hits"]["hits"], "_id", |r| {
            let s = r["_score"].as_f64()?;
            Some(if halved { 2.0 * s - 1.0 } else { s })
        }))
    }
}
