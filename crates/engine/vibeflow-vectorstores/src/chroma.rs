//! Chroma, 1.0 or later (API v2).

use crate::http::Http;
use crate::{Database, Hit, OWNER, Point, Result, Settings, VectorError, closeness, flat};
use async_trait::async_trait;
use reqwest::Method;
use serde_json::{Value, json};
use tokio::sync::OnceCell;

pub struct Chroma {
    http: Http,
    collections: String,
    name: String,
    filter: Option<Value>,
    /// Identifier and distance of the collection.
    found: OnceCell<(String, String)>,
}

impl Chroma {
    pub fn new(c: &Settings) -> Result<Self> {
        let or = |k: &str, default: &str| match c.secret(k) {
            v if v.is_empty() => default.to_string(),
            v => urlencoding::encode(&v).into_owned(),
        };
        Ok(Self {
            http: Http::new("Chroma", &c.or("chromaURL", "http://localhost:8000"))?
                .header("x-chroma-token", &c.secret("chromaApiKey"))?,
            collections: format!(
                "/api/v2/tenants/{}/databases/{}/collections",
                or("chromaTenant", "default_tenant"),
                or("chromaDatabase", "default_database")
            ),
            name: c.name("collectionName", "Collection Name")?,
            filter: c.object("chromaMetadataFilter", "Chroma Metadata Filter")?,
            found: OnceCell::new(),
        })
    }

    async fn read(&self) -> Result<Option<Value>> {
        let path = format!("{}/{}", self.collections, urlencoding::encode(&self.name));
        self.http.find(Method::GET, &path, None).await
    }

    async fn collection(&self) -> Result<&(String, String)> {
        self.found
            .get_or_try_init(async || {
                let v = self.read().await?.ok_or_else(|| {
                    VectorError(format!(
                        "The Chroma collection {} does not exist",
                        self.name
                    ))
                })?;
                let c = &v["configuration_json"];
                // Chroma Cloud replaces HNSW with SPANN.
                let space = c["hnsw"]["space"]
                    .as_str()
                    .or_else(|| c["spann"]["space"].as_str())
                    .unwrap_or("l2");
                Ok((v["id"].as_str().unwrap_or("").into(), space.into()))
            })
            .await
    }
}

#[async_trait]
impl Database for Chroma {
    async fn dimension(&self) -> Result<Option<usize>> {
        // The size is only known after the first vector.
        let v = self.read().await?;
        Ok(v.map(|v| v["dimension"].as_u64().unwrap_or(0) as usize))
    }

    async fn create(&self, _: usize) -> Result<()> {
        let b = json!({"name": self.name, "get_or_create": true, "configuration": {"hnsw": {"space": "cosine"}}});
        self.http.post(&self.collections, b).await?;
        Ok(())
    }

    async fn write(&self, points: &[Point]) -> Result<()> {
        let of = |f: fn(&Point) -> Value| points.iter().map(f).collect::<Value>();
        let b = json!({
            "ids": of(|p| json!(p.id)),
            "embeddings": of(|p| json!(p.vector)),
            "documents": of(|p| json!(p.content)),
            "metadatas": of(|p| {
                let mut m = flat(&p.metadata, ".");
                m.insert(OWNER.into(), json!(p.store));
                json!(m)
            }),
        });
        let (id, _) = self.collection().await?;
        let path = format!("{}/{id}/upsert", self.collections);
        self.http.post(&path, b).await?;
        Ok(())
    }

    async fn remove(&self, ids: &[String]) -> Result<()> {
        let (id, _) = self.collection().await?;
        let path = format!("{}/{id}/delete", self.collections);
        self.http.post(&path, json!({"ids": ids})).await?;
        Ok(())
    }

    async fn find(&self, store: &str, vector: &[f32], _: &str, k: usize) -> Result<Vec<Hit>> {
        let mine = json!({OWNER: store});
        let filter = match &self.filter {
            Some(f) => json!({"$and": [mine, f]}),
            None => mine,
        };
        let (id, space) = self.collection().await?;
        let b = json!({"query_embeddings": [vector], "n_results": k, "where": filter, "include": ["distances"]});
        let path = format!("{}/{id}/query", self.collections);
        let v = self.http.post(&path, b).await?;
        let list = |k: &str| v[k][0].as_array().cloned().unwrap_or_default();
        Ok(list("ids")
            .iter()
            .zip(list("distances"))
            .filter_map(|(id, d)| {
                let d = d.as_f64()?;
                let score = if space == "l2" { closeness(d) } else { 1.0 - d };
                Some(Hit {
                    id: id.as_str()?.into(),
                    score: score as f32,
                })
            })
            .collect())
    }
}
