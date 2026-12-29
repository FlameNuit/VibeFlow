//! SingleStore, by its Data API (HTTP).

use crate::http::{Http, basic};
use crate::{Database, Hit, OWNER, Point, Result, Settings, fail, hits, unit};
use async_trait::async_trait;
use serde_json::{Value, json};

/// Largest request sent: the server accepts 1 MB.
const MAX_BODY: usize = 800_000;

pub struct SingleStore {
    http: Http,
    database: String,
    table: String,
    /// Names already quoted.
    content: String,
    vector: String,
    metadata: String,
}

fn quote(name: String, label: &str) -> Result<String> {
    let ok = (1..=64).contains(&name.len())
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    match ok {
        true => Ok(format!("`{name}`")),
        false => fail(format!("{label} must only hold letters, digits and _")),
    }
}

impl SingleStore {
    pub fn new(c: &Settings) -> Result<Self> {
        let host = c.need("host", "Host")?;
        let address = match host.contains("://") {
            true => host,
            false => format!("https://{host}"),
        };
        let auth = basic(&c.secret("user"), &c.secret("password"));
        Ok(Self {
            http: Http::new("SingleStore", &address)?.header("authorization", &auth)?,
            database: c.need("database", "Database")?,
            table: quote(c.or("tableName", "embeddings"), "Table Name")?,
            content: quote(c.or("contentColumnName", "content"), "Content Column Name")?,
            vector: quote(c.or("vectorColumnName", "vector"), "Vector Column Name")?,
            metadata: quote(
                c.or("metadataColumnName", "metadata"),
                "Metadata Column Name",
            )?,
        })
    }

    async fn run(&self, kind: &str, sql: String, args: Vec<Value>) -> Result<Value> {
        let b = json!({"sql": sql, "args": args, "database": self.database});
        let v = self.http.post(&format!("/api/v2/{kind}"), b).await?;
        match v["error"]["message"].as_str() {
            Some(e) => fail(format!("SingleStore: {e}")),
            None => Ok(v),
        }
    }

    async fn rows(&self, sql: String, args: Vec<Value>) -> Result<Vec<Value>> {
        let mut v = self.run("query/rows", sql, args).await?;
        Ok(match v["results"][0]["rows"].take() {
            Value::Array(a) => a,
            _ => vec![],
        })
    }

    async fn insert(&self, rows: Vec<[Value; 4]>) -> Result<()> {
        if rows.is_empty() {
            return Ok(());
        }
        let sql = format!(
            "REPLACE INTO {} (id, {}, {}, {}) VALUES {}",
            self.table,
            self.content,
            self.vector,
            self.metadata,
            vec!["(?, ?, JSON_ARRAY_PACK(?), ?)"; rows.len()].join(", ")
        );
        self.run("exec", sql, rows.into_iter().flatten().collect())
            .await
            .map(|_| ())
    }
}

/// Vector of length 1, as the JSON text that the database converts.
fn text(vector: &[f32]) -> String {
    let numbers: Vec<String> = unit(vector).iter().map(f32::to_string).collect();
    format!("[{}]", numbers.join(","))
}

#[async_trait]
impl Database for SingleStore {
    async fn dimension(&self) -> Result<Option<usize>> {
        let sql = "SELECT COLUMN_NAME AS name FROM information_schema.COLUMNS WHERE TABLE_SCHEMA = ? AND TABLE_NAME = ?";
        let args = vec![json!(self.database), json!(self.table.trim_matches('`'))];
        let columns = self.rows(sql.into(), args).await?;
        if columns.is_empty() {
            return Ok(None);
        }
        for wanted in [&self.vector, &self.content, &self.metadata] {
            let wanted = wanted.trim_matches('`');
            if !columns.iter().any(|c| c["name"] == wanted) {
                return fail(format!(
                    "This table has no column named {wanted}: choose another one"
                ));
            }
        }
        let sql = format!(
            "SELECT LENGTH({}) AS size FROM {} LIMIT 1",
            self.vector, self.table
        );
        let first = self.rows(sql, vec![]).await?;
        // Four bytes for each number; an empty table accepts any size.
        let size = first.first().and_then(|r| r["size"].as_u64());
        Ok(Some(size.unwrap_or(0) as usize / 4))
    }

    async fn create(&self, _: usize) -> Result<()> {
        let sql = format!(
            "CREATE TABLE IF NOT EXISTS {} (id CHAR(36) NOT NULL, {} LONGTEXT, {} BLOB, {} JSON, PRIMARY KEY (id))",
            self.table, self.content, self.vector, self.metadata
        );
        self.run("exec", sql, vec![]).await.map(|_| ())
    }

    async fn write(&self, points: &[Point]) -> Result<()> {
        let (mut rows, mut size) = (vec![], 0);
        for p in points {
            let mut m = p.metadata.clone();
            m.insert(OWNER.into(), json!(p.store));
            // Vectors of length 1: their product is then the cosine.
            let row = [
                json!(p.id),
                json!(p.content),
                json!(text(&p.vector)),
                json!(json!(m).to_string()),
            ];
            let more: usize = row.iter().map(|v| v.to_string().len() + 40).sum();
            if size + more > MAX_BODY {
                self.insert(std::mem::take(&mut rows)).await?;
                size = 0;
            }
            rows.push(row);
            size += more;
        }
        self.insert(rows).await
    }

    async fn remove(&self, ids: &[String]) -> Result<()> {
        let sql = format!(
            "DELETE FROM {} WHERE id IN ({})",
            self.table,
            vec!["?"; ids.len()].join(", ")
        );
        let args = ids.iter().map(|i| json!(i)).collect();
        self.run("exec", sql, args).await.map(|_| ())
    }

    async fn find(&self, store: &str, vector: &[f32], _: &str, k: usize) -> Result<Vec<Hit>> {
        let sql = format!(
            "SELECT id, DOT_PRODUCT({}, JSON_ARRAY_PACK(?)) AS score FROM {} \
             WHERE JSON_EXTRACT_STRING({}, '{OWNER}') = ? ORDER BY score DESC LIMIT {k}",
            self.vector, self.table, self.metadata
        );
        let args = vec![json!(text(vector)), json!(store)];
        let rows = self.rows(sql, args).await?;
        Ok(hits(&json!(rows), "id", |r| r["score"].as_f64()))
    }
}
