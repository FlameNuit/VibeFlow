//! Vectara. It computes its own vectors: only the text is sent, and the question is searched as it
//! is written.

use crate::http::Http;
use crate::{Database, Hit, Point, Result, Settings, fail, flat, hits};
use async_trait::async_trait;
use futures::{StreamExt, TryStreamExt};
use reqwest::Method;
use serde_json::json;

const API: &str = "https://api.vectara.io";
/// Documents sent at the same time: the service takes one at a time.
const AT_ONCE: usize = 4;

pub struct Vectara {
    http: Http,
    corpus: String,
    filter: String,
    lambda: f64,
}

impl Vectara {
    pub fn new(c: &Settings) -> Result<Self> {
        let (key, corpus) = (c.secret("apiKey"), c.secret("corpusID"));
        if key.is_empty() || corpus.is_empty() {
            return fail("Vectara needs a credential with a corpus and a key");
        }
        let lambda = match c.get("lambda").as_str() {
            "" => 0.0,
            l => match l.parse() {
                Ok(l) if (0.0..=1.0).contains(&l) => l,
                _ => return fail("Lambda must be between 0 and 1"),
            },
        };
        Ok(Self {
            http: Http::new("Vectara", &c.or("vectaraUrl", API))?.header("x-api-key", &key)?,
            corpus,
            filter: c.get("filter"),
            lambda,
        })
    }

    fn path(&self) -> String {
        format!("/v2/corpora/{}", urlencoding::encode(&self.corpus))
    }

    async fn delete(&self, id: &str) -> Result<()> {
        let path = format!("{}/documents/{id}", self.path());
        self.http
            .find(Method::DELETE, &path, None)
            .await
            .map(|_| ())
    }

    async fn add(&self, p: &Point) -> Result<()> {
        // A document cannot be replaced.
        self.delete(&p.id).await?;
        let b = json!({
            "id": p.id,
            "type": "core",
            "metadata": flat(&p.metadata, "_"),
            "document_parts": [{"text": p.content}],
        });
        let path = format!("{}/documents", self.path());
        self.http.post(&path, b).await.map(|_| ())
    }
}

#[async_trait]
impl Database for Vectara {
    async fn dimension(&self) -> Result<Option<usize>> {
        // The size of its vectors has no link with the embedding model.
        let found = self.http.find(Method::GET, &self.path(), None).await?;
        Ok(found.map(|_| 0))
    }

    async fn create(&self, _: usize) -> Result<()> {
        fail(format!(
            "Create the corpus {} in Vectara first",
            self.corpus
        ))
    }

    async fn write(&self, points: &[Point]) -> Result<()> {
        let all: Vec<_> = points.iter().map(|p| self.add(p)).collect();
        futures::stream::iter(all)
            .buffer_unordered(AT_ONCE)
            .try_collect()
            .await
    }

    async fn remove(&self, ids: &[String]) -> Result<()> {
        let all: Vec<_> = ids.iter().map(|i| self.delete(i)).collect();
        futures::stream::iter(all)
            .buffer_unordered(AT_ONCE)
            .try_collect()
            .await
    }

    /// The other stores of the corpus are not filtered: the caller ignores the identifiers that it
    /// does not know.
    async fn find(&self, _: &str, _: &[f32], text: &str, k: usize) -> Result<Vec<Hit>> {
        let mut corpus = json!({"corpus_key": self.corpus, "lexical_interpolation": self.lambda});
        if !self.filter.is_empty() {
            corpus["metadata_filter"] = json!(self.filter);
        }
        let b = json!({"query": text, "search": {"corpora": [corpus], "limit": k.min(100)}});
        let v = self.http.post("/v2/query", b).await?;
        Ok(hits(&v["search_results"], "document_id", |r| {
            r["score"].as_f64()
        }))
    }
}
