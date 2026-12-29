//! PostgreSQL with the pgvector extension. The search is exact: no index is made.

use crate::{Database, Hit, OWNER, Point, Result, Settings, VectorError, closeness, fail};
use async_trait::async_trait;
use serde_json::{Value, json};
use sqlx::Row;
use sqlx::postgres::{PgConnectOptions, PgPool, PgPoolOptions, PgSslMode};
use std::time::Duration;

pub struct Postgres {
    pool: PgPool,
    /// Names already quoted.
    table: String,
    content: String,
    distance: String,
    filter: Option<Value>,
}

/// Quotes a name. Only simple names are accepted.
fn quote(name: &str, label: &str) -> Result<String> {
    let ok = (1..=63).contains(&name.len())
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    match ok {
        true => Ok(format!("\"{name}\"")),
        false => fail(format!("{label} must only hold letters, digits and _")),
    }
}

fn unavailable(e: sqlx::Error) -> VectorError {
    VectorError(match &e {
        sqlx::Error::Database(d) => format!("PostgreSQL: {}", d.message()),
        sqlx::Error::PoolTimedOut => "PostgreSQL is unavailable: it does not answer in time".into(),
        e => format!("PostgreSQL is unavailable: {e}"),
    })
}

/// PostgreSQL refuses the null character in a text.
fn clean(s: &str) -> String {
    s.replace('\0', "")
}

fn without_null(v: &mut Value) {
    match v {
        Value::String(s) => *s = clean(s),
        Value::Array(a) => a.iter_mut().for_each(without_null),
        Value::Object(m) => m.values_mut().for_each(without_null),
        _ => {}
    }
}

impl Postgres {
    pub fn new(c: &Settings) -> Result<Self> {
        let table = c.or("tableName", "documents");
        let parts: Result<Vec<String>> = table.split('.').map(|p| quote(p, "Table Name")).collect();
        let parts = parts?;
        if parts.len() > 2 {
            return fail("Table Name must be a table or schema.table");
        }
        let port = match c.get("port").as_str() {
            "" => 5432,
            p => p
                .parse()
                .map_err(|_| VectorError("Port is not valid".into()))?,
        };
        let mut o = PgConnectOptions::new_without_pgpass()
            .host(&c.need("host", "Host")?)
            .port(port)
            .database(&c.need("database", "Database")?)
            .username(&c.secret("user"))
            .application_name("vibeflow")
            .ssl_mode(match c.flag("ssl", false) {
                true => PgSslMode::VerifyFull,
                false => PgSslMode::Prefer,
            });
        let password = c.secret("password");
        if !password.is_empty() {
            o = o.password(&password);
        }
        Ok(Self {
            pool: PgPoolOptions::new()
                .max_connections(4)
                .acquire_timeout(Duration::from_secs(15))
                .connect_lazy_with(o),
            table: parts.join("."),
            content: quote(
                &c.or("contentColumnName", "pageContent"),
                "Content Column Name",
            )?,
            distance: c.or("distanceStrategy", "cosine"),
            filter: c.object("pgMetadataFilter", "Postgres Metadata Filter")?,
        })
    }
}

#[async_trait]
impl Database for Postgres {
    async fn dimension(&self) -> Result<Option<usize>> {
        let exists: bool = sqlx::query_scalar("SELECT to_regclass($1) IS NOT NULL")
            .bind(&self.table)
            .fetch_one(&self.pool)
            .await
            .map_err(unavailable)?;
        if !exists {
            return Ok(None);
        }
        // pgvector keeps the size in the modifier of the type, -1 without size.
        let size: Option<i32> = sqlx::query_scalar(
            "SELECT atttypmod FROM pg_attribute WHERE attrelid = to_regclass($1) AND attname = 'embedding'",
        )
        .bind(&self.table)
        .fetch_optional(&self.pool)
        .await
        .map_err(unavailable)?;
        match size {
            Some(n) => Ok(Some(n.max(0) as usize)),
            None => fail("This table has no column named embedding: choose another one"),
        }
    }

    async fn create(&self, dimension: usize) -> Result<()> {
        let ready: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM pg_extension WHERE extname = 'vector')",
        )
        .fetch_one(&self.pool)
        .await
        .map_err(unavailable)?;
        if !ready {
            sqlx::query("CREATE EXTENSION IF NOT EXISTS vector")
                .execute(&self.pool)
                .await
                .map_err(|e| {
                    VectorError(format!(
                        "{}. The pgvector extension must be installed on the server",
                        unavailable(e)
                    ))
                })?;
        }
        let sql = format!(
            "CREATE TABLE IF NOT EXISTS {} (id uuid PRIMARY KEY, {} text, metadata jsonb, embedding vector({dimension}))",
            self.table, self.content
        );
        sqlx::query(&sql)
            .execute(&self.pool)
            .await
            .map_err(unavailable)?;
        Ok(())
    }

    async fn write(&self, points: &[Point]) -> Result<()> {
        let sql = format!(
            "INSERT INTO {} (id, {c}, metadata, embedding) VALUES ($1::uuid, $2, $3::jsonb, $4::vector) \
             ON CONFLICT (id) DO UPDATE SET {c} = EXCLUDED.{c}, metadata = EXCLUDED.metadata, embedding = EXCLUDED.embedding",
            self.table,
            c = self.content
        );
        let mut t = self.pool.begin().await.map_err(unavailable)?;
        for p in points {
            let mut m = json!(p.metadata);
            without_null(&mut m);
            m[OWNER] = json!(p.store);
            sqlx::query(&sql)
                .bind(&p.id)
                .bind(clean(&p.content))
                .bind(m.to_string())
                .bind(json!(p.vector).to_string())
                .execute(&mut *t)
                .await
                .map_err(unavailable)?;
        }
        t.commit().await.map_err(unavailable)
    }

    async fn remove(&self, ids: &[String]) -> Result<()> {
        let sql = format!("DELETE FROM {} WHERE id = ANY($1::uuid[])", self.table);
        sqlx::query(&sql)
            .bind(format!("{{{}}}", ids.join(",")))
            .execute(&self.pool)
            .await
            .map_err(unavailable)?;
        Ok(())
    }

    async fn find(&self, store: &str, vector: &[f32], _: &str, k: usize) -> Result<Vec<Hit>> {
        let mut filter = self.filter.clone().unwrap_or_else(|| json!({}));
        filter[OWNER] = json!(store);
        let operator = match self.distance.as_str() {
            "euclidean" => "<->",
            "innerProduct" => "<#>",
            _ => "<=>",
        };
        let sql = format!(
            "SELECT id::text, (embedding {operator} $1::vector)::float8 AS distance FROM {} \
             WHERE metadata @> $2::jsonb ORDER BY distance LIMIT $3",
            self.table
        );
        let rows = sqlx::query(&sql)
            .bind(json!(vector).to_string())
            .bind(filter.to_string())
            .bind(k as i64)
            .fetch_all(&self.pool)
            .await
            .map_err(unavailable)?;
        rows.iter()
            .map(|r| {
                let d: f64 = r.try_get(1).map_err(unavailable)?;
                let score = match operator {
                    "<->" => closeness(d),
                    "<#>" => -d,
                    _ => 1.0 - d,
                };
                Ok(Hit {
                    id: r.try_get(0).map_err(unavailable)?,
                    score: score as f32,
                })
            })
            .collect()
    }
}
