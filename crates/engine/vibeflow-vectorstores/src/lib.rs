//! External vector databases of the document stores.
//!
//! VibeFlow keeps in its own database the list of what it wrote (one identifier per chunk): the
//! servers only receive the vectors with their text and metadata, and give identifiers back. Each
//! point carries the identifier of its document store, so that several stores can share a
//! collection.

mod astra;
mod chroma;
mod couchbase;
mod elastic;
mod http;
mod meilisearch;
mod milvus;
mod mongodb_atlas;
#[cfg(test)]
mod more_tests;
mod pinecone;
mod postgres;
mod qdrant;
mod redis_search;
mod singlestore;
mod supabase;
#[cfg(test)]
mod tests;
mod upstash;
mod vectara;
mod weaviate;

use async_trait::async_trait;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

/// Metadata that holds the identifier of the document store.
const OWNER: &str = "vibeflow_store";
/// Vectors sent at once, unless the configuration says otherwise.
const BATCH: usize = 100;
const MAX_BATCH: usize = 1000;

#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct VectorError(pub String);

type Result<T> = std::result::Result<T, VectorError>;

fn fail<T>(m: impl Into<String>) -> Result<T> {
    Err(VectorError(m.into()))
}

/// Chunk written in a database. `id` is a UUID.
#[derive(Debug, Clone)]
pub struct Point {
    pub id: String,
    pub store: String,
    pub vector: Vec<f32>,
    pub content: String,
    pub metadata: Map<String, Value>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Hit {
    pub id: String,
    /// The higher, the closer. Cosine similarity with the cosine distance.
    pub score: f32,
}

#[async_trait]
trait Database: Send + Sync {
    /// Size of the vectors of the collection: `None` when it does not exist, 0 when unknown.
    /// Fails when the collection cannot be used with this configuration.
    async fn dimension(&self) -> Result<Option<usize>>;
    async fn create(&self, dimension: usize) -> Result<()>;
    /// Adds or replaces points.
    async fn write(&self, points: &[Point]) -> Result<()>;
    async fn remove(&self, ids: &[String]) -> Result<()>;
    /// Closest points of a document store. `text` is the question of the vector.
    async fn find(&self, store: &str, vector: &[f32], text: &str, k: usize) -> Result<Vec<Hit>>;
}

/// Collection of a database.
pub struct Collection {
    db: Box<dyn Database>,
    batch: usize,
}

/// Fields of the configuration that change neither the place nor the form of the vectors.
fn search_only(field: &str) -> bool {
    matches!(
        field,
        "topK" | "minScore" | "batchSize" | "filter" | "lambda" | "semanticRatio" | "certificate"
    ) || field.ends_with("Filter")
}

/// Identity of a collection: the vectors are written again when it changes.
pub fn identity(name: &str, config: &Map<String, Value>) -> String {
    let mut fields: Vec<(&String, &Value)> = config
        .iter()
        .filter(|(k, v)| !search_only(k) && !v.is_null() && **v != json!(""))
        .collect();
    fields.sort_by_key(|f| f.0);
    hex::encode(Sha256::digest(json!([name, fields]).to_string()))
}

/// Prepares the connection to a collection. Nothing is sent yet.
pub fn open(
    name: &str,
    config: &Map<String, Value>,
    credential: &Map<String, Value>,
) -> Result<Collection> {
    let c = Settings { config, credential };
    let db: Box<dyn Database> = match name {
        "qdrant" => Box::new(qdrant::Qdrant::new(&c)?),
        "chroma" => Box::new(chroma::Chroma::new(&c)?),
        "postgres" => Box::new(postgres::Postgres::new(&c)?),
        "pinecone" => Box::new(pinecone::Pinecone::new(&c)?),
        "weaviate" => Box::new(weaviate::Weaviate::new(&c)?),
        "milvus" => Box::new(milvus::Milvus::new(&c)?),
        "elasticsearch" => Box::new(elastic::Elastic::elasticsearch(&c)?),
        "openSearch" => Box::new(elastic::Elastic::opensearch(&c)?),
        "Astra" => Box::new(astra::Astra::new(&c)?),
        "couchbase" => Box::new(couchbase::Couchbase::new(&c)?),
        "meilisearch" => Box::new(meilisearch::Meilisearch::new(&c)?),
        "mongoDBAtlas" => Box::new(mongodb_atlas::Atlas::new(&c)?),
        "redis" => Box::new(redis_search::RedisSearch::new(&c)?),
        "singlestore" => Box::new(singlestore::SingleStore::new(&c)?),
        "supabase" => Box::new(supabase::Supabase::new(&c)?),
        "upstash" => Box::new(upstash::Upstash::new(&c)?),
        "vectara" => Box::new(vectara::Vectara::new(&c)?),
        _ => return fail(format!("Unknown vector store {name}")),
    };
    let batch = c.number("batchSize").unwrap_or(BATCH).clamp(1, MAX_BATCH);
    Ok(Collection { db, batch })
}

impl Collection {
    /// Whether the collection exists. Also proves that the database answers.
    pub async fn exists(&self) -> Result<bool> {
        Ok(self.db.dimension().await?.is_some())
    }

    /// Creates the collection when needed, and checks the size of its vectors.
    pub async fn prepare(&self, dimension: usize) -> Result<()> {
        match self.db.dimension().await? {
            None => self.db.create(dimension).await,
            Some(d) if d != 0 && d != dimension => fail(format!(
                "The collection holds vectors of {d} dimensions and the embedding model gives {dimension}: choose another collection or another model"
            )),
            Some(_) => Ok(()),
        }
    }

    pub async fn write(&self, points: &[Point]) -> Result<()> {
        for p in points.chunks(self.batch) {
            self.db.write(p).await?;
        }
        Ok(())
    }

    /// Removes points. Those that do not exist are ignored, and so is a missing collection.
    pub async fn remove(&self, ids: &[String]) -> Result<()> {
        if ids.is_empty() || !self.exists().await? {
            return Ok(());
        }
        for i in ids.chunks(500) {
            self.db.remove(i).await?;
        }
        Ok(())
    }

    /// Closest points of a document store, best first.
    pub async fn find(
        &self,
        store: &str,
        vector: &[f32],
        text: &str,
        k: usize,
    ) -> Result<Vec<Hit>> {
        let mut hits = self.db.find(store, vector, text, k).await?;
        hits.sort_by(|a, b| b.score.total_cmp(&a.score));
        Ok(hits)
    }
}

// ------------------------------------------------------------------ configuration

struct Settings<'a> {
    config: &'a Map<String, Value>,
    credential: &'a Map<String, Value>,
}

fn string(m: &Map<String, Value>, k: &str) -> String {
    match m.get(k) {
        Some(Value::String(s)) => s.trim().to_string(),
        None | Some(Value::Null) => String::new(),
        Some(v) => v.to_string(),
    }
}

impl Settings<'_> {
    fn get(&self, k: &str) -> String {
        string(self.config, k)
    }
    fn or(&self, k: &str, default: &str) -> String {
        Some(self.get(k))
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| default.into())
    }
    fn need(&self, k: &str, label: &str) -> Result<String> {
        match self.get(k) {
            v if v.is_empty() => fail(format!("{label} is required")),
            v => Ok(v),
        }
    }
    /// Name that becomes a part of a path.
    fn name(&self, k: &str, label: &str) -> Result<String> {
        let v = self.need(k, label)?;
        if v == "." || v == ".." {
            return fail(format!("{label} is not valid"));
        }
        Ok(v)
    }
    fn secret(&self, k: &str) -> String {
        string(self.credential, k)
    }
    fn number(&self, k: &str) -> Option<usize> {
        self.get(k).parse().ok()
    }
    fn flag(&self, k: &str, default: bool) -> bool {
        match self.get(k).as_str() {
            "" => default,
            v => v == "true",
        }
    }
    /// Filter or settings written in JSON.
    fn object(&self, k: &str, label: &str) -> Result<Option<Value>> {
        let v = match self.config.get(k) {
            None | Some(Value::Null) => return Ok(None),
            Some(Value::String(s)) if s.trim().is_empty() => return Ok(None),
            Some(Value::String(s)) => serde_json::from_str(s)
                .map_err(|e| VectorError(format!("{label} is not valid JSON: {e}")))?,
            Some(v) => v.clone(),
        };
        match &v {
            Value::Object(m) if m.is_empty() => Ok(None),
            Value::Object(_) => Ok(Some(v)),
            _ => fail(format!("{label} must be a JSON object")),
        }
    }
}

/// Metadata without nested objects, for the databases that refuse them: `loc.lines.from`.
fn flat(m: &Map<String, Value>, separator: &str) -> Map<String, Value> {
    fn add(out: &mut Map<String, Value>, key: String, v: &Value, separator: &str) {
        match v {
            Value::Null => {}
            Value::Object(m) => {
                for (k, v) in m {
                    add(out, format!("{key}{separator}{k}"), v, separator);
                }
            }
            Value::Array(_) => {
                out.insert(key, json!(v.to_string()));
            }
            v => {
                out.insert(key, v.clone());
            }
        }
    }
    let mut out = Map::new();
    for (k, v) in m {
        add(&mut out, k.clone(), v, separator);
    }
    out
}

/// Similarity between -1 and 1 of a score given as `(1 + similarity) / 2`.
fn uncentred(score: f64) -> f64 {
    2.0 * score - 1.0
}

/// Same direction, with the length 1.
fn unit(v: &[f32]) -> Vec<f32> {
    let length = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    match length > 0.0 {
        true => v.iter().map(|x| x / length).collect(),
        false => v.to_vec(),
    }
}

/// Similarity drawn from a distance that starts at 0.
fn closeness(distance: f64) -> f64 {
    1.0 / (1.0 + distance.max(0.0))
}

/// Reads the results of an answer.
fn hits(rows: &Value, id: &str, score: impl Fn(&Value) -> Option<f64>) -> Vec<Hit> {
    let rows = rows.as_array().map(Vec::as_slice).unwrap_or_default();
    rows.iter()
        .filter_map(|r| {
            Some(Hit {
                id: r[id].as_str()?.to_string(),
                score: score(r)? as f32,
            })
        })
        .collect()
}
