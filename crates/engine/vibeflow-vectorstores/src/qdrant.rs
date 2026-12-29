//! Qdrant, 1.10 or later.

use crate::http::Http;
use crate::{Database, Hit, OWNER, Point, Result, Settings, closeness, fail, hits};
use async_trait::async_trait;
use reqwest::Method;
use serde_json::{Value, json};

pub struct Qdrant {
    http: Http,
    path: String,
    distance: String,
    content_key: String,
    metadata_key: String,
    settings: Option<Value>,
    filter: Option<Value>,
}

impl Qdrant {
    pub fn new(c: &Settings) -> Result<Self> {
        let collection = c.name("qdrantCollection", "Qdrant Collection Name")?;
        Ok(Self {
            http: Http::new("Qdrant", &c.need("qdrantServerUrl", "Qdrant Server URL")?)?
                .header("api-key", &c.secret("qdrantApiKey"))?,
            path: format!("/collections/{}", urlencoding::encode(&collection)),
            distance: c.or("qdrantSimilarity", "Cosine"),
            content_key: c.or("contentPayloadKey", "content"),
            metadata_key: c.or("metadataPayloadKey", "metadata"),
            settings: c.object(
                "qdrantCollectionConfiguration",
                "Additional Collection Configuration",
            )?,
            filter: c.object("qdrantFilter", "Qdrant Search Filter")?,
        })
    }
}

#[async_trait]
impl Database for Qdrant {
    async fn dimension(&self) -> Result<Option<usize>> {
        let Some(v) = self.http.find(Method::GET, &self.path, None).await? else {
            return Ok(None);
        };
        let p = &v["result"]["config"]["params"]["vectors"];
        let Some(size) = p["size"].as_u64() else {
            return fail("This Qdrant collection has named vectors: choose another collection");
        };
        if p["distance"] != json!(self.distance) {
            return fail(format!(
                "This Qdrant collection uses the similarity {}: choose it in the configuration",
                p["distance"].as_str().unwrap_or("?")
            ));
        }
        Ok(Some(size as usize))
    }

    async fn create(&self, dimension: usize) -> Result<()> {
        let mut b = self.settings.clone().unwrap_or_else(|| json!({}));
        b["vectors"] = json!({"size": dimension, "distance": self.distance});
        self.http.call(Method::PUT, &self.path, Some(b)).await?;
        // Makes the searches of a shared collection fast; required by Qdrant Cloud.
        let b = json!({"field_name": OWNER, "field_schema": "keyword"});
        let path = format!("{}/index?wait=true", self.path);
        self.http.call(Method::PUT, &path, Some(b)).await?;
        Ok(())
    }

    async fn write(&self, points: &[Point]) -> Result<()> {
        let points: Vec<Value> = points
            .iter()
            .map(|p| {
                let mut payload = json!({OWNER: p.store});
                payload[&self.content_key] = json!(p.content);
                payload[&self.metadata_key] = json!(p.metadata);
                json!({"id": p.id, "vector": p.vector, "payload": payload})
            })
            .collect();
        let path = format!("{}/points?wait=true", self.path);
        let b = Some(json!({"points": points}));
        self.http.call(Method::PUT, &path, b).await?;
        Ok(())
    }

    async fn remove(&self, ids: &[String]) -> Result<()> {
        let path = format!("{}/points/delete?wait=true", self.path);
        self.http.post(&path, json!({"points": ids})).await?;
        Ok(())
    }

    async fn find(&self, store: &str, vector: &[f32], _: &str, k: usize) -> Result<Vec<Hit>> {
        let mut must = vec![json!({"key": OWNER, "match": {"value": store}})];
        must.extend(self.filter.clone());
        let b =
            json!({"query": vector, "limit": k, "with_payload": false, "filter": {"must": must}});
        let path = format!("{}/points/query", self.path);
        let v = self.http.post(&path, b).await?;
        Ok(hits(&v["result"]["points"], "id", |r| {
            let s = r["score"].as_f64()?;
            Some(if self.distance == "Euclid" {
                closeness(s)
            } else {
                s
            })
        }))
    }
}
