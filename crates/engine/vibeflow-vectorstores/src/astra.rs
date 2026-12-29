//! Astra DB, by its Data API.

use crate::http::Http;
use crate::{Database, Hit, OWNER, Point, Result, Settings, fail, flat, hits, uncentred};
use async_trait::async_trait;
use serde_json::{Value, json};

const KEYSPACE: &str = "/api/json/v1/default_keyspace";
/// Largest number of documents of an insertion, and of identifiers of a filter.
const AT_ONCE: usize = 100;

pub struct Astra {
    http: Http,
    name: String,
    metric: String,
}

impl Astra {
    pub fn new(c: &Settings) -> Result<Self> {
        let name = c.need("astraCollection", "Collection")?;
        let ok = name.len() <= 48 && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
        if !ok {
            return fail("Collection must only hold letters, digits and _ (48 at most)");
        }
        let metric = c.or("similarityMetric", "cosine");
        if !["cosine", "euclidean", "dot_product"].contains(&metric.as_str()) {
            return fail("Similarity Metric must be cosine, euclidean or dot_product");
        }
        let (address, token) = (c.secret("dbEndPoint"), c.secret("applicationToken"));
        if address.is_empty() || token.is_empty() {
            return fail("Astra needs a credential with an address and a token");
        }
        Ok(Self {
            http: Http::new("Astra DB", &address)?.header("token", &token)?,
            name,
            metric,
        })
    }

    /// The errors come with the state 200.
    async fn run(&self, path: &str, command: Value) -> Result<Value> {
        let v = self.http.post(path, command).await?;
        match v["errors"].get(0) {
            None => Ok(v),
            Some(e) => fail(format!(
                "Astra DB: {}",
                e["message"].as_str().unwrap_or("unknown error")
            )),
        }
    }

    async fn on(&self, command: Value) -> Result<Value> {
        self.run(&format!("{KEYSPACE}/{}", self.name), command)
            .await
    }
}

#[async_trait]
impl Database for Astra {
    async fn dimension(&self) -> Result<Option<usize>> {
        let c = json!({"findCollections": {"options": {"explain": true}}});
        let v = self.run(KEYSPACE, c).await?;
        let all = v["status"]["collections"].as_array();
        let Some(c) = all.into_iter().flatten().find(|c| c["name"] == self.name) else {
            return Ok(None);
        };
        let vector = &c["options"]["vector"];
        let Some(size) = vector["dimension"].as_u64() else {
            return fail("This collection holds no vector: choose another one");
        };
        let used = vector["metric"].as_str().unwrap_or("cosine");
        if used != self.metric {
            return fail(format!(
                "This collection uses the metric {used}: choose it in the configuration"
            ));
        }
        Ok(Some(size as usize))
    }

    async fn create(&self, dimension: usize) -> Result<()> {
        // An indexed text is limited to 8000 bytes: only the owner is indexed.
        let options = json!({
            "vector": {"dimension": dimension, "metric": self.metric},
            "indexing": {"allow": [OWNER]},
        });
        let c = json!({"createCollection": {"name": self.name, "options": options}});
        self.run(KEYSPACE, c).await.map(|_| ())
    }

    async fn write(&self, points: &[Point]) -> Result<()> {
        for part in points.chunks(AT_ONCE) {
            // An insertion does not replace: what a cut writing left is deleted first.
            let ids: Vec<String> = part.iter().map(|p| p.id.clone()).collect();
            self.remove(&ids).await?;
            let documents: Vec<Value> = part
                .iter()
                .map(|p| {
                    json!({"_id": p.id, "$vector": p.vector, "content": p.content,
                           "metadata": flat(&p.metadata, "_"), OWNER: p.store})
                })
                .collect();
            let c = json!({"insertMany": {"documents": documents, "options": {"ordered": false}}});
            self.on(c).await?;
        }
        Ok(())
    }

    async fn remove(&self, ids: &[String]) -> Result<()> {
        for part in ids.chunks(AT_ONCE) {
            let c = json!({"deleteMany": {"filter": {"_id": {"$in": part}}}});
            // Each call deletes a few documents, and tells when some remain.
            while self.on(c.clone()).await?["status"]["moreData"] == true {}
        }
        Ok(())
    }

    async fn find(&self, store: &str, vector: &[f32], _: &str, k: usize) -> Result<Vec<Hit>> {
        let c = json!({"find": {
            "filter": {OWNER: store},
            "sort": {"$vector": vector},
            "projection": {"_id": 1},
            "options": {"limit": k.min(1000), "includeSimilarity": true},
        }});
        let v = self.on(c).await?;
        Ok(hits(&v["data"]["documents"], "_id", |r| {
            let s = r["$similarity"].as_f64()?;
            Some(match self.metric.as_str() {
                "euclidean" => s,
                _ => uncentred(s),
            })
        }))
    }
}
