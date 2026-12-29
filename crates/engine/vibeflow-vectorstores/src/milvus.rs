//! Milvus and Zilliz Cloud, by the REST interface v2 (Milvus 2.4 or later).

use crate::http::Http;
use crate::{Database, Hit, OWNER, Point, Result, Settings, fail, flat, hits};
use async_trait::async_trait;
use serde_json::{Value, json};

const ID: &str = "id";
const VECTOR: &str = "vector";

pub struct Milvus {
    http: Http,
    collection: String,
    partition: String,
    text_field: String,
    filter: String,
}

impl Milvus {
    pub fn new(c: &Settings) -> Result<Self> {
        let url = c.need("milvusServerUrl", "Milvus Server URL")?;
        let url = match url.contains("://") {
            true => url,
            false => format!("http://{url}"),
        };
        let (user, password) = (c.secret("milvusUser"), c.secret("milvusPassword"));
        // Zilliz Cloud gives a single key.
        let token = match (user.is_empty(), password.is_empty()) {
            (true, true) => String::new(),
            (true, false) => format!("Bearer {password}"),
            _ => format!("Bearer {user}:{password}"),
        };
        let text_field = c.or("milvusTextField", "langchain_text");
        if [ID, VECTOR, OWNER].contains(&text_field.as_str()) {
            return fail(format!("Milvus Text Field cannot be {text_field}"));
        }
        Ok(Self {
            http: Http::new("Milvus", &url)?.header("authorization", &token)?,
            collection: c.need("milvusCollection", "Milvus Collection Name")?,
            partition: c.or("milvusPartition", "_default"),
            text_field,
            filter: c.get("milvusFilter"),
        })
    }

    /// The errors come with the status 200.
    async fn call(&self, path: &str, mut b: Value) -> Result<Value> {
        b["collectionName"] = json!(self.collection);
        let mut v = self.http.post(&format!("/v2/vectordb/{path}"), b).await?;
        if v["code"].as_i64() != Some(0) {
            return fail(format!(
                "Milvus: {}",
                v["message"].as_str().unwrap_or("unknown answer")
            ));
        }
        Ok(v["data"].take())
    }

    async fn make_partition(&self) -> Result<()> {
        if self.partition == "_default" {
            return Ok(());
        }
        let b = json!({"partitionName": self.partition});
        if self.call("partitions/has", b.clone()).await?["has"] != true {
            self.call("partitions/create", b).await?;
        }
        Ok(())
    }
}

#[async_trait]
impl Database for Milvus {
    async fn dimension(&self) -> Result<Option<usize>> {
        if self.call("collections/has", json!({})).await?["has"] != true {
            return Ok(None);
        }
        let v = self.call("collections/describe", json!({})).await?;
        let metric = v["indexes"][0]["metricType"].as_str();
        if let Some(m) = metric.filter(|m| *m != "COSINE") {
            return fail(format!(
                "This Milvus collection uses the metric {m} instead of COSINE: choose another one"
            ));
        }
        let field = v["fields"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|f| f["name"] == VECTOR);
        let Some(field) = field else {
            return fail(format!(
                "This Milvus collection has no field named {VECTOR}: choose another one"
            ));
        };
        let size = field["params"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|p| p["key"] == "dim")
            .and_then(|p| p["value"].as_str()?.parse().ok());
        Ok(Some(size.unwrap_or(0)))
    }

    async fn create(&self, dimension: usize) -> Result<()> {
        // This short form also makes the index and loads the collection. A search made just
        // after a writing must see it.
        let b = json!({
            "dimension": dimension, "metricType": "COSINE", "idType": "VarChar", "autoID": false,
            "primaryFieldName": ID, "vectorFieldName": VECTOR,
            "params": {"max_length": "64", "consistencyLevel": "Strong"},
        });
        self.call("collections/create", b).await?;
        Ok(())
    }

    async fn write(&self, points: &[Point]) -> Result<()> {
        self.make_partition().await?;
        let data: Vec<Value> = points
            .iter()
            .map(|p| {
                let mut m = flat(&p.metadata, "_");
                for (k, v) in [
                    (ID, json!(p.id)),
                    (VECTOR, json!(p.vector)),
                    (OWNER, json!(p.store)),
                    (self.text_field.as_str(), json!(p.content)),
                ] {
                    m.insert(k.into(), v);
                }
                json!(m)
            })
            .collect();
        let b = json!({"data": data, "partitionName": self.partition});
        self.call("entities/upsert", b).await?;
        Ok(())
    }

    async fn remove(&self, ids: &[String]) -> Result<()> {
        self.make_partition().await?;
        let filter = format!("{ID} in {}", json!(ids));
        let b = json!({"filter": filter, "partitionName": self.partition});
        self.call("entities/delete", b).await?;
        Ok(())
    }

    async fn find(&self, store: &str, vector: &[f32], _: &str, k: usize) -> Result<Vec<Hit>> {
        let mut filter = format!("{OWNER} == {}", json!(store));
        if !self.filter.is_empty() {
            filter = format!("{filter} and ({})", self.filter);
        }
        let b = json!({
            "data": [vector], "annsField": VECTOR, "limit": k, "filter": filter,
            "outputFields": [ID], "partitionNames": [self.partition], "consistencyLevel": "Strong",
        });
        let v = self.call("entities/search", b).await?;
        // With the cosine metric, this field holds the similarity.
        Ok(hits(&v, ID, |r| r["distance"].as_f64()))
    }
}
