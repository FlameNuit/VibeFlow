//! Pinecone. The index is made by its owner, who chooses the region.

use crate::http::Http;
use crate::{
    Database, Hit, OWNER, Point, Result, Settings, VectorError, closeness, fail, flat, hits,
};
use async_trait::async_trait;
use reqwest::Method;
use serde_json::{Value, json};
use tokio::sync::OnceCell;

pub struct Pinecone {
    control: Http,
    key: String,
    index: String,
    namespace: String,
    text_key: String,
    filter: Option<Value>,
    /// Server of the index and its metric.
    data: OnceCell<(Http, String)>,
}

fn http(base: &str, key: &str) -> Result<Http> {
    Http::new("Pinecone", base)?
        .header("api-key", key)?
        .header("x-pinecone-api-version", "2025-04")
}

impl Pinecone {
    pub fn new(c: &Settings) -> Result<Self> {
        let key = c.secret("pineconeApiKey");
        Ok(Self {
            control: http(&c.or("pineconeUrl", "https://api.pinecone.io"), &key)?,
            key,
            index: c.name("pineconeIndex", "Pinecone Index")?,
            namespace: c.get("pineconeNamespace"),
            text_key: c.or("pineconeTextKey", "text"),
            filter: c.object("pineconeMetadataFilter", "Pinecone Metadata Filter")?,
            data: OnceCell::new(),
        })
    }

    async fn read(&self) -> Result<Option<Value>> {
        let path = format!("/indexes/{}", urlencoding::encode(&self.index));
        self.control.find(Method::GET, &path, None).await
    }

    async fn data(&self) -> Result<&(Http, String)> {
        self.data
            .get_or_try_init(async || {
                let v = self.read().await?.ok_or_else(|| {
                    VectorError(format!("The Pinecone index {} does not exist", self.index))
                })?;
                let host = v["host"].as_str().unwrap_or("");
                let host = match host.contains("://") {
                    true => host.to_string(),
                    // The local server of Pinecone has no certificate.
                    false if host.starts_with("localhost") => format!("http://{host}"),
                    false => format!("https://{host}"),
                };
                let metric = v["metric"].as_str().unwrap_or("cosine").to_string();
                Ok((http(&host, &self.key)?, metric))
            })
            .await
    }
}

#[async_trait]
impl Database for Pinecone {
    async fn dimension(&self) -> Result<Option<usize>> {
        let v = self.read().await?;
        Ok(v.map(|v| v["dimension"].as_u64().unwrap_or(0) as usize))
    }

    async fn create(&self, dimension: usize) -> Result<()> {
        fail(format!(
            "The Pinecone index {} does not exist: create it in Pinecone with {dimension} dimensions and the cosine metric",
            self.index
        ))
    }

    async fn write(&self, points: &[Point]) -> Result<()> {
        let vectors: Vec<Value> = points
            .iter()
            .map(|p| {
                let mut m = flat(&p.metadata, ".");
                m.insert(self.text_key.clone(), json!(p.content));
                m.insert(OWNER.into(), json!(p.store));
                json!({"id": p.id, "values": p.vector, "metadata": m})
            })
            .collect();
        let b = json!({"vectors": vectors, "namespace": self.namespace});
        self.data().await?.0.post("/vectors/upsert", b).await?;
        Ok(())
    }

    async fn remove(&self, ids: &[String]) -> Result<()> {
        let b = json!({"ids": ids, "namespace": self.namespace});
        // A namespace that does not exist holds nothing to remove.
        let (http, _) = self.data().await?;
        http.find(Method::POST, "/vectors/delete", Some(b)).await?;
        Ok(())
    }

    async fn find(&self, store: &str, vector: &[f32], _: &str, k: usize) -> Result<Vec<Hit>> {
        let mine = json!({OWNER: {"$eq": store}});
        let filter = match &self.filter {
            Some(f) => json!({"$and": [mine, f]}),
            None => mine,
        };
        let b = json!({"vector": vector, "topK": k, "namespace": self.namespace, "filter": filter, "includeMetadata": false, "includeValues": false});
        let (http, metric) = self.data().await?;
        let v = http.post("/query", b).await?;
        Ok(hits(&v["matches"], "id", |r| {
            let s = r["score"].as_f64()?;
            Some(if metric == "euclidean" {
                closeness(s)
            } else {
                s
            })
        }))
    }
}
