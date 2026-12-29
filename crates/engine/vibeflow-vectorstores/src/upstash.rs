//! Upstash Vector. The index is made on the site of Upstash.

use crate::http::Http;
use crate::{Database, Hit, OWNER, Point, Result, Settings, fail, hits, uncentred};
use async_trait::async_trait;
use reqwest::Method;
use serde_json::{Value, json};
use tokio::sync::OnceCell;

pub struct Upstash {
    http: Http,
    filter: String,
    info: OnceCell<Value>,
}

impl Upstash {
    pub fn new(c: &Settings) -> Result<Self> {
        let address = c.secret("UPSTASH_VECTOR_REST_URL");
        if address.is_empty() {
            return fail("Upstash needs a credential");
        }
        let auth = format!("Bearer {}", c.secret("UPSTASH_VECTOR_REST_TOKEN"));
        Ok(Self {
            http: Http::new("Upstash", &address)?.header("authorization", &auth)?,
            filter: c.get("upstashMetadataFilter"),
            info: OnceCell::new(),
        })
    }

    async fn call(&self, method: Method, path: &str, body: Option<Value>) -> Result<Value> {
        let mut v = self.http.call(method, path, body).await?;
        Ok(match v.get_mut("result") {
            Some(r) => r.take(),
            None => v,
        })
    }

    async fn info(&self) -> Result<&Value> {
        self.info
            .get_or_try_init(|| self.call(Method::GET, "/info", None))
            .await
    }
}

#[async_trait]
impl Database for Upstash {
    async fn dimension(&self) -> Result<Option<usize>> {
        let i = self.info().await?;
        match i["dimension"].as_u64() {
            Some(n) if n > 0 => Ok(Some(n as usize)),
            _ => fail("This Upstash index holds no dense vectors: choose another one"),
        }
    }

    async fn create(&self, dimension: usize) -> Result<()> {
        fail(format!(
            "Create the index in Upstash with {dimension} dimensions first"
        ))
    }

    async fn write(&self, points: &[Point]) -> Result<()> {
        let all: Vec<Value> = points
            .iter()
            .map(|p| {
                let mut m = p.metadata.clone();
                m.insert(OWNER.into(), json!(p.store));
                json!({"id": p.id, "vector": p.vector, "metadata": m, "data": p.content})
            })
            .collect();
        self.call(Method::POST, "/upsert", Some(json!(all)))
            .await
            .map(|_| ())
    }

    async fn remove(&self, ids: &[String]) -> Result<()> {
        self.call(Method::DELETE, "/delete", Some(json!({"ids": ids})))
            .await
            .map(|_| ())
    }

    async fn find(&self, store: &str, vector: &[f32], _: &str, k: usize) -> Result<Vec<Hit>> {
        let mut filter = format!("{OWNER} = '{}'", store.replace('\'', ""));
        if !self.filter.is_empty() {
            filter.push_str(&format!(" AND ({})", self.filter));
        }
        let b = json!({"vector": vector, "topK": k.min(1000), "filter": filter});
        let v = self.call(Method::POST, "/query", Some(b)).await?;
        let euclidean = self.info().await?["similarityFunction"] == "EUCLIDEAN";
        Ok(hits(&v, "id", |r| {
            let s = r["score"].as_f64()?;
            Some(if euclidean { s } else { uncentred(s) })
        }))
    }
}
