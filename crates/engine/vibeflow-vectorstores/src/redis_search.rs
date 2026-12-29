//! Redis 8, or Redis Stack: the vectors are kept in hashes, searched by an index.

use crate::{Database, Hit, OWNER, Point, Result, Settings, VectorError, fail};
use async_trait::async_trait;
use redis::aio::MultiplexedConnection;
use redis::{AsyncConnectionConfig, Client, Cmd, RedisError, Value as Reply, cmd};
use serde_json::json;
use std::time::Duration;
use tokio::sync::OnceCell;

pub struct RedisSearch {
    client: Client,
    connection: OnceCell<MultiplexedConnection>,
    index: String,
    content: String,
    metadata: String,
    vector: String,
}

/// The address, which can hold a password, never appears in an error.
fn problem(e: RedisError) -> VectorError {
    let detail = e.detail().unwrap_or_default().to_string();
    VectorError(if e.kind() == redis::ErrorKind::AuthenticationFailed {
        "Redis refused the credential".into()
    } else if detail.contains("unknown command") {
        "This Redis server has no search: use Redis 8 or Redis Stack".into()
    } else if e.is_io_error() || e.is_timeout() {
        "Redis is unavailable: it does not answer".into()
    } else {
        let code = e.code().unwrap_or_default();
        format!("Redis: {code} {detail}")
    })
}

/// Any answer as a text; empty for a list.
fn text(v: &Reply) -> String {
    match v {
        Reply::BulkString(b) => String::from_utf8_lossy(b).into_owned(),
        Reply::SimpleString(s) => s.clone(),
        Reply::Int(n) => n.to_string(),
        Reply::Double(n) => n.to_string(),
        Reply::VerbatimString { text, .. } => text.clone(),
        _ => String::new(),
    }
}

fn list(v: &Reply) -> &[Reply] {
    match v {
        Reply::Array(a) => a,
        _ => &[],
    }
}

/// Value that follows a name in a flat list.
fn after<'a>(l: &'a [Reply], name: &str) -> Option<&'a Reply> {
    let at = l.iter().position(|v| text(v).eq_ignore_ascii_case(name))?;
    l.get(at + 1)
}

fn bytes(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

/// Tag of a query, where the punctuation has a meaning.
fn tag(s: &str) -> String {
    s.chars()
        .flat_map(|c| {
            (!c.is_alphanumeric())
                .then_some('\\')
                .into_iter()
                .chain([c])
        })
        .collect()
}

impl RedisSearch {
    pub fn new(c: &Settings) -> Result<Self> {
        let url = match c.secret("redisUrl") {
            u if !u.is_empty() => u,
            _ => {
                let host = c.secret("redisCacheHost");
                if host.is_empty() {
                    return fail("Redis needs a credential");
                }
                let tls = c.secret("redisCacheSslEnabled") == "true";
                let port = match c.secret("redisCachePort") {
                    p if p.is_empty() => "6379".into(),
                    p => p,
                };
                format!(
                    "redis{}://{}:{}@{host}:{port}",
                    if tls { "s" } else { "" },
                    urlencoding::encode(&c.secret("redisCacheUser")),
                    urlencoding::encode(&c.secret("redisCachePwd")),
                )
            }
        };
        let client = Client::open(url)
            .map_err(|_| VectorError("The address of Redis is not valid".into()))?;
        let field = |k: &str, default: &str, label: &str| {
            let v = c.or(k, default);
            let ok = v.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
            match ok && v != OWNER {
                true => Ok(v),
                false => fail(format!("{label} must only hold letters, digits and _")),
            }
        };
        Ok(Self {
            client,
            connection: OnceCell::new(),
            index: c.need("indexName", "Index Name")?,
            content: field("contentKey", "content", "Content Field")?,
            metadata: field("metadataKey", "metadata", "Metadata Field")?,
            vector: field("vectorKey", "content_vector", "Vector Field")?,
        })
    }

    async fn connection(&self) -> Result<MultiplexedConnection> {
        let open = async || {
            let config = AsyncConnectionConfig::new()
                .set_connection_timeout(Some(Duration::from_secs(10)))
                .set_response_timeout(Some(Duration::from_secs(60)));
            self.client
                .get_multiplexed_async_connection_with_config(&config)
                .await
                .map_err(problem)
        };
        self.connection.get_or_try_init(open).await.cloned()
    }

    async fn run(&self, c: &Cmd) -> Result<Reply> {
        c.query_async(&mut self.connection().await?)
            .await
            .map_err(problem)
    }

    fn key(&self, id: &str) -> String {
        format!("doc:{}:{id}", self.index)
    }
}

#[async_trait]
impl Database for RedisSearch {
    async fn dimension(&self) -> Result<Option<usize>> {
        let info = match self.run(cmd("FT.INFO").arg(&self.index)).await {
            Ok(v) => v,
            Err(e) => {
                let said = e.0.to_lowercase();
                let missing = ["unknown index", "no such index", "not found"];
                return match missing.iter().any(|m| said.contains(m)) {
                    true => Ok(None),
                    false => Err(e),
                };
            }
        };
        let fields = after(list(&info), "attributes").map_or(&[][..], list);
        let named =
            |f: &&Reply, name: &str| after(list(f), "attribute").is_some_and(|a| text(a) == name);
        if !fields.iter().any(|f| named(&f, OWNER)) {
            return fail("This index was not made by VibeFlow: choose another one");
        }
        let vector = fields.iter().find(|f| named(f, &self.vector));
        match vector.and_then(|f| after(list(f), "dim")) {
            Some(d) => Ok(Some(text(d).parse().unwrap_or(0))),
            None => fail(format!(
                "This index has no vector field named {}: choose another one",
                self.vector
            )),
        }
    }

    async fn create(&self, dimension: usize) -> Result<()> {
        let mut c = cmd("FT.CREATE");
        c.arg(&self.index)
            .arg(&["ON", "HASH", "PREFIX", "1"])
            .arg(self.key(""))
            .arg("SCHEMA")
            .arg(&[&self.content, "TEXT"])
            .arg(&[OWNER, "TAG"])
            .arg(&[&self.vector, "VECTOR", "HNSW", "6", "TYPE", "FLOAT32"])
            .arg(&["DIM", &dimension.to_string(), "DISTANCE_METRIC", "COSINE"]);
        self.run(&c).await.map(|_| ())
    }

    async fn write(&self, points: &[Point]) -> Result<()> {
        let mut all = redis::pipe();
        for p in points {
            all.cmd("HSET")
                .arg(self.key(&p.id))
                .arg(&self.content)
                .arg(&p.content)
                .arg(&self.metadata)
                .arg(json!(p.metadata).to_string())
                .arg(OWNER)
                .arg(&p.store)
                .arg(&self.vector)
                .arg(bytes(&p.vector))
                .ignore();
        }
        all.query_async(&mut self.connection().await?)
            .await
            .map_err(problem)
    }

    async fn remove(&self, ids: &[String]) -> Result<()> {
        let keys: Vec<String> = ids.iter().map(|i| self.key(i)).collect();
        self.run(cmd("DEL").arg(keys)).await.map(|_| ())
    }

    async fn find(&self, store: &str, vector: &[f32], _: &str, k: usize) -> Result<Vec<Hit>> {
        let query = format!(
            "(@{OWNER}:{{{}}})=>[KNN $k @{} $vector AS distance]",
            tag(store),
            self.vector
        );
        let mut c = cmd("FT.SEARCH");
        c.arg(&self.index)
            .arg(query)
            .arg(&["PARAMS", "4", "k"])
            .arg(k)
            .arg("vector")
            .arg(bytes(vector))
            .arg(&[
                "SORTBY", "distance", "RETURN", "1", "distance", "LIMIT", "0",
            ])
            .arg(k)
            .arg(&["DIALECT", "2"]);
        let v = self.run(&c).await?;
        let start = self.key("");
        // The number of results, then a key and its fields for each one.
        let rows = list(&v).get(1..).unwrap_or_default();
        Ok(rows
            .chunks_exact(2)
            .filter_map(|r| {
                let distance: f32 = text(after(list(&r[1]), "distance")?).parse().ok()?;
                Some(Hit {
                    id: text(&r[0]).strip_prefix(&start)?.into(),
                    score: 1.0 - distance,
                })
            })
            .collect())
    }
}
