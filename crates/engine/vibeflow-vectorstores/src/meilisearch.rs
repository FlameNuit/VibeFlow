//! Meilisearch 1.13 or later. The vectors are given by VibeFlow (`userProvided`).

use crate::http::Http;
use crate::{Database, Hit, OWNER, Point, Result, Settings, fail, hits, uncentred};
use async_trait::async_trait;
use reqwest::Method;
use serde_json::{Value, json};
use std::time::Duration;
use tokio::time::Instant;

const EMBEDDER: &str = "vibeflow";
/// Longest wait for a change, which the server makes after its answer.
const PATIENCE: Duration = Duration::from_secs(300);

pub struct Meilisearch {
    http: Http,
    path: String,
    /// Part of the vectors in the search, the rest being the words.
    ratio: f64,
    filter: String,
}

impl Meilisearch {
    pub fn new(c: &Settings) -> Result<Self> {
        let index = c.need("indexUid", "Index Uid")?;
        let ok = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_');
        if !index.chars().all(ok) {
            return fail("Index Uid must only hold letters, digits, - and _");
        }
        let ratio = match c.get("semanticRatio").as_str() {
            "" => 1.0,
            r => match r.parse() {
                Ok(r) if (0.0..=1.0).contains(&r) => r,
                _ => return fail("Semantic Ratio must be between 0 and 1"),
            },
        };
        // The search key can neither write nor follow a change.
        let key = match c.secret("meilisearchAdminApiKey") {
            k if k.is_empty() => c.secret("meilisearchSearchApiKey"),
            k => k,
        };
        let auth = match key.is_empty() {
            true => key,
            false => format!("Bearer {key}"),
        };
        Ok(Self {
            http: Http::new("Meilisearch", &c.need("host", "Host")?)?
                .header("authorization", &auth)?,
            path: format!("/indexes/{index}"),
            ratio,
            filter: c.get("searchFilter"),
        })
    }

    /// Waits for the end of a change.
    async fn done(&self, task: Value) -> Result<()> {
        let Some(id) = task["taskUid"].as_u64() else {
            return fail("Meilisearch: unexpected answer");
        };
        let start = Instant::now();
        let mut pause = 20;
        loop {
            let t = self
                .http
                .call(Method::GET, &format!("/tasks/{id}"), None)
                .await?;
            match t["status"].as_str() {
                Some("succeeded") => return Ok(()),
                Some("failed" | "canceled") => {
                    let why = t["error"]["message"].as_str().unwrap_or("canceled");
                    return fail(format!("Meilisearch: {why}"));
                }
                _ if start.elapsed() > PATIENCE => {
                    return fail("Meilisearch is still busy: try again later");
                }
                _ => {}
            }
            tokio::time::sleep(Duration::from_millis(pause)).await;
            pause = (pause * 2).min(1000);
        }
    }
}

#[async_trait]
impl Database for Meilisearch {
    async fn dimension(&self) -> Result<Option<usize>> {
        let path = format!("{}/settings/embedders", self.path);
        let Some(v) = self.http.find(Method::GET, &path, None).await? else {
            return Ok(None);
        };
        match v[EMBEDDER]["dimensions"].as_u64() {
            Some(n) => Ok(Some(n as usize)),
            None => fail("This index was not made by VibeFlow: choose another one"),
        }
    }

    async fn create(&self, dimension: usize) -> Result<()> {
        // The settings of a missing index create it.
        let b = json!({
            "embedders": {EMBEDDER: {"source": "userProvided", "dimensions": dimension}},
            "filterableAttributes": [OWNER, "metadata"],
            "searchableAttributes": ["content"],
        });
        let path = format!("{}/settings", self.path);
        let task = self.http.call(Method::PATCH, &path, Some(b)).await?;
        self.done(task).await
    }

    async fn write(&self, points: &[Point]) -> Result<()> {
        let all: Vec<Value> = points
            .iter()
            .map(|p| {
                json!({"id": p.id, "_vectors": {EMBEDDER: p.vector}, "content": p.content,
                       "metadata": p.metadata, OWNER: p.store})
            })
            .collect();
        let path = format!("{}/documents?primaryKey=id", self.path);
        let task = self.http.post(&path, json!(all)).await?;
        self.done(task).await
    }

    async fn remove(&self, ids: &[String]) -> Result<()> {
        let path = format!("{}/documents/delete-batch", self.path);
        let task = self.http.post(&path, json!(ids)).await?;
        self.done(task).await
    }

    async fn find(&self, store: &str, vector: &[f32], text: &str, k: usize) -> Result<Vec<Hit>> {
        let mut filter = vec![format!("{OWNER} = \"{}\"", store.replace('"', ""))];
        filter.extend(Some(self.filter.clone()).filter(|f| !f.is_empty()));
        let mut b = json!({
            "vector": vector,
            "hybrid": {"embedder": EMBEDDER, "semanticRatio": self.ratio},
            "filter": filter,
            "limit": k,
            "showRankingScore": true,
            "attributesToRetrieve": ["id"],
        });
        if self.ratio < 1.0 {
            b["q"] = json!(text);
        }
        let v = self.http.post(&format!("{}/search", self.path), b).await?;
        Ok(hits(&v["hits"], "id", |r| {
            let s = r["_rankingScore"].as_f64()?;
            // With words, the score is no longer a similarity.
            Some(if self.ratio < 1.0 { s } else { uncentred(s) })
        }))
    }
}
