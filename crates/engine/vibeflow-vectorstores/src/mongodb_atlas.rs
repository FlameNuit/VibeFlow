//! MongoDB Atlas, with its Vector Search.

use crate::{Database, Hit, OWNER, Point, Result, Settings, VectorError, fail, uncentred};
use async_trait::async_trait;
use mongodb::bson::{Bson, Document, doc};
use mongodb::options::ClientOptions;
use mongodb::{Client, bson};
use serde_json::{Map, Value};
use std::time::Duration;
use tokio::sync::OnceCell;

/// Longest wait for a new index.
const PATIENCE: usize = 120;

pub struct Atlas {
    url: String,
    client: OnceCell<Client>,
    database: String,
    collection: String,
    index: String,
    text: String,
    vector: String,
    filter: Option<Map<String, Value>>,
}

/// The address and the password never appear in an error.
fn unavailable(e: mongodb::error::Error) -> VectorError {
    use mongodb::error::ErrorKind;
    VectorError(match *e.kind {
        ErrorKind::Command(c) => format!("MongoDB: {}", c.message),
        ErrorKind::Authentication { .. } => "MongoDB refused the credential".into(),
        ErrorKind::ServerSelection { .. } => {
            "MongoDB is unavailable: no server answers (check the address, and the IP access list of Atlas)".into()
        }
        ErrorKind::InvalidArgument { .. } | ErrorKind::DnsResolve { .. } => {
            "The connection URL of MongoDB is not valid, or its servers cannot be found".into()
        }
        _ => "MongoDB is unavailable".into(),
    })
}

fn to_bson(v: &Map<String, Value>) -> Result<Document> {
    bson::serialize_to_document(v)
        .map_err(|_| VectorError("MongoDB cannot keep these metadata".into()))
}

fn floats(v: &[f32]) -> Bson {
    Bson::Array(v.iter().map(|x| Bson::Double(f64::from(*x))).collect())
}

/// Number written in any type.
fn number(d: &Document, k: &str) -> Option<f64> {
    match d.get(k)? {
        Bson::Double(n) => Some(*n),
        Bson::Int32(n) => Some(f64::from(*n)),
        Bson::Int64(n) => Some(*n as f64),
        _ => None,
    }
}

fn documents<'a>(d: &'a Document, k: &str) -> impl Iterator<Item = &'a Document> {
    let all = d.get_array(k).ok();
    all.into_iter().flatten().filter_map(Bson::as_document)
}

impl Atlas {
    pub fn new(c: &Settings) -> Result<Self> {
        let url = c.secret("mongoDBConnectUrl");
        if url.is_empty() {
            return fail("MongoDB Atlas needs a credential");
        }
        let filter = c.object("mongoMetadataFilter", "Mongodb Metadata Filter")?;
        Ok(Self {
            url,
            client: OnceCell::new(),
            database: c.need("databaseName", "Database")?,
            collection: c.need("collectionName", "Collection Name")?,
            index: c.need("indexName", "Index Name")?,
            text: c.or("textKey", "text"),
            vector: c.or("embeddingKey", "embedding"),
            filter: filter.and_then(|f| f.as_object().cloned()),
        })
    }

    async fn run(&self, command: Document) -> Result<Document> {
        let client = self
            .client
            .get_or_try_init(async || {
                let mut o = ClientOptions::parse(&self.url).await.map_err(unavailable)?;
                o.app_name = Some("vibeflow".into());
                o.server_selection_timeout = Some(Duration::from_secs(15));
                o.max_pool_size = Some(4);
                Client::with_options(o).map_err(unavailable)
            })
            .await?;
        let database = client.database(&self.database);
        let v = database.run_command(command).await.map_err(unavailable)?;
        // A refused writing comes with a successful command.
        if let Some(e) = documents(&v, "writeErrors").next() {
            let why = e.get_str("errmsg").unwrap_or("the writing was refused");
            return fail(format!("MongoDB: {why}"));
        }
        Ok(v)
    }

    async fn aggregate(&self, pipeline: Vec<Document>, size: i64) -> Result<Vec<Document>> {
        let c = doc! {"aggregate": &self.collection, "pipeline": pipeline, "cursor": {"batchSize": size}};
        let v = self.run(c).await?;
        let first = v.get_document("cursor").ok();
        Ok(first
            .into_iter()
            .flat_map(|c| documents(c, "firstBatch"))
            .cloned()
            .collect())
    }

    async fn described(&self) -> Result<Option<Document>> {
        let list = doc! {"$listSearchIndexes": {"name": &self.index}};
        Ok(self.aggregate(vec![list], 10).await?.pop())
    }

    /// Fields that a search filters.
    fn filtered(&self) -> impl Iterator<Item = &str> {
        let mine = self.filter.iter().flat_map(Map::keys).map(String::as_str);
        std::iter::once(OWNER).chain(mine.filter(|k| !k.starts_with('$')))
    }
}

#[async_trait]
impl Database for Atlas {
    async fn dimension(&self) -> Result<Option<usize>> {
        let Some(index) = self.described().await? else {
            return Ok(None);
        };
        let definition = index.get_document("latestDefinition").ok();
        let fields: Vec<&Document> = definition
            .into_iter()
            .flat_map(|d| documents(d, "fields"))
            .collect();
        let named = |f: &&&Document, name: &str| f.get_str("path").is_ok_and(|p| p == name);
        let Some(vector) = fields.iter().find(|f| named(f, &self.vector)) else {
            return fail(format!(
                "This index has no vector field named {}: choose another one",
                self.vector
            ));
        };
        if let Some(k) = self
            .filtered()
            .find(|k| !fields.iter().any(|f| named(&f, k)))
        {
            return fail(format!(
                "Add the field {k} to this index with the type filter, or choose another index"
            ));
        }
        Ok(Some(number(vector, "numDimensions").unwrap_or(0.0) as usize))
    }

    async fn create(&self, dimension: usize) -> Result<()> {
        // An index needs an existing collection.
        let there = doc! {"listCollections": 1, "filter": {"name": &self.collection}};
        let v = self.run(there).await?;
        let none = v
            .get_document("cursor")
            .is_ok_and(|c| documents(c, "firstBatch").next().is_none());
        if none {
            self.run(doc! {"create": &self.collection}).await?;
        }
        let mut fields = vec![doc! {
            "type": "vector", "path": &self.vector,
            "numDimensions": dimension as i64, "similarity": "cosine",
        }];
        fields.extend(self.filtered().map(|k| doc! {"type": "filter", "path": k}));
        self.run(doc! {"createSearchIndexes": &self.collection, "indexes": [
            {"name": &self.index, "type": "vectorSearch", "definition": {"fields": fields}},
        ]})
        .await?;
        // A search in an unfinished index finds nothing and gives no error.
        for _ in 0..PATIENCE {
            let ready = |d: Document| d.get_bool("queryable").unwrap_or(false);
            if self.described().await?.is_some_and(ready) {
                return Ok(());
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
        fail("MongoDB Atlas is still building the index: try again later")
    }

    async fn write(&self, points: &[Point]) -> Result<()> {
        let mut updates = vec![];
        for p in points {
            let mut d = to_bson(&p.metadata)?;
            d.insert(&self.text, &p.content);
            d.insert(&self.vector, floats(&p.vector));
            d.insert(OWNER, &p.store);
            d.remove("_id");
            updates.push(doc! {"q": {"_id": &p.id}, "u": d, "upsert": true});
        }
        self.run(doc! {"update": &self.collection, "updates": updates})
            .await
            .map(|_| ())
    }

    async fn remove(&self, ids: &[String]) -> Result<()> {
        let q = doc! {"q": {"_id": {"$in": ids.to_vec()}}, "limit": 0};
        self.run(doc! {"delete": &self.collection, "deletes": [q]})
            .await
            .map(|_| ())
    }

    async fn find(&self, store: &str, vector: &[f32], _: &str, k: usize) -> Result<Vec<Hit>> {
        let mine = doc! {OWNER: store};
        let filter = match &self.filter {
            Some(f) => doc! {"$and": [mine, to_bson(f)?]},
            None => mine,
        };
        let search = doc! {"$vectorSearch": {
            "index": &self.index, "path": &self.vector, "queryVector": floats(vector),
            "numCandidates": (k * 20).clamp(100, 10_000) as i64, "limit": k.min(10_000) as i64, "filter": filter,
        }};
        let shown = doc! {"$project": {"_id": 1, "score": {"$meta": "vectorSearchScore"}}};
        let found = self.aggregate(vec![search, shown], k as i64 + 1).await?;
        Ok(found
            .iter()
            .filter_map(|d| {
                Some(Hit {
                    id: d.get_str("_id").ok()?.into(),
                    score: uncentred(number(d, "score")?) as f32,
                })
            })
            .collect())
    }
}
