//! Supabase, by its REST interface. It cannot make a table: the user runs the SQL of [`SETUP`].

use crate::http::Http;
use crate::{Database, Hit, OWNER, Point, Result, Settings, fail, hits};
use async_trait::async_trait;
use reqwest::Method;
use serde_json::{Value, json};

const SETUP: &str = "in the SQL editor of Supabase, enable the vector extension, create the table with the columns id uuid primary key, content text, metadata jsonb and embedding vector(SIZE), and the function match_documents (see the guide of VibeFlow)";

pub struct Supabase {
    http: Http,
    table: String,
    query: String,
    filter: Option<Value>,
}

impl Supabase {
    pub fn new(c: &Settings) -> Result<Self> {
        let key = c.secret("supabaseApiKey");
        if key.is_empty() {
            return fail("Supabase needs a credential");
        }
        let name =
            |v: String, label: &str| match v.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
            {
                true => Ok(v),
                false => fail(format!("{label} must only hold letters, digits and _")),
            };
        Ok(Self {
            http: Http::new(
                "Supabase",
                &c.need("supabaseProjUrl", "Supabase Project URL")?,
            )?
            .header("apikey", &key)?
            .header("authorization", &format!("Bearer {key}"))?
            .header("prefer", "resolution=merge-duplicates,return=minimal")?,
            table: name(c.or("tableName", "documents"), "Table Name")?,
            query: name(c.or("queryName", "match_documents"), "Query Name")?,
            filter: c.object("supabaseMetadataFilter", "Supabase Metadata Filter")?,
        })
    }
}

#[async_trait]
impl Database for Supabase {
    async fn dimension(&self) -> Result<Option<usize>> {
        let path = format!("/rest/v1/{}?select=id&limit=1", self.table);
        let found = self.http.find(Method::GET, &path, None).await?;
        // The interface does not tell the size of the vectors.
        Ok(found.map(|_| 0))
    }

    async fn create(&self, dimension: usize) -> Result<()> {
        fail(format!(
            "The table {} does not exist: {}",
            self.table,
            SETUP.replace("SIZE", &dimension.to_string())
        ))
    }

    async fn write(&self, points: &[Point]) -> Result<()> {
        let rows: Vec<Value> = points
            .iter()
            .map(|p| {
                let mut m = p.metadata.clone();
                m.insert(OWNER.into(), json!(p.store));
                // PostgreSQL refuses the null character.
                json!({"id": p.id, "content": p.content.replace('\0', ""), "metadata": m, "embedding": p.vector})
            })
            .collect();
        let path = format!("/rest/v1/{}?on_conflict=id", self.table);
        self.http.post(&path, json!(rows)).await.map(|_| ())
    }

    async fn remove(&self, ids: &[String]) -> Result<()> {
        // The list is in the address, whose length is limited.
        for part in ids.chunks(100) {
            let path = format!("/rest/v1/{}?id=in.({})", self.table, part.join(","));
            self.http.call(Method::DELETE, &path, None).await?;
        }
        Ok(())
    }

    async fn find(&self, store: &str, vector: &[f32], _: &str, k: usize) -> Result<Vec<Hit>> {
        let mut filter = self.filter.clone().unwrap_or_else(|| json!({}));
        filter[OWNER] = json!(store);
        let b = json!({"query_embedding": vector, "match_count": k, "filter": filter});
        let path = format!("/rest/v1/rpc/{}", self.query);
        let v = self.http.post(&path, b).await?;
        Ok(hits(&v, "id", |r| r["similarity"].as_f64()))
    }
}
