//! Copy of a whole database into an empty one, whatever their engines.

use crate::schema::{ALL_TABLES, ColKind, LOGIN_SESSIONS, Table};
use crate::{Db, DbError, DbResult, LAST_ORIGINAL_MIGRATION, Query, row_to_json, server};
use serde_json::{Map, Value};
use std::path::Path;

const PAGE: usize = 200;

type Columns = Vec<(&'static str, ColKind)>;

impl Db {
    /// Source of a copy: it is only read. `from` is a SQLite file or the address of a server;
    /// `work` is a folder where the file is first copied.
    pub async fn open_source(from: &str, work: &Path) -> DbResult<Self> {
        if from.contains("://") {
            let pool = server::connect_url(from).await?;
            let db = Self {
                pool,
                adopted: false,
            };
            if db.pool.names("chat_flow").await?.is_empty() {
                return Err(DbError::Copy("The source holds no data of VibeFlow".into()));
            }
            if db.is_original_server().await? {
                let last = format!("SELECT NULL, {} FROM \"migrations\"", db.pool.last());
                let last = db.pool.pairs(&last, &[]).await?;
                if last.first().map_or(0, |(_, n)| *n) < LAST_ORIGINAL_MIGRATION {
                    return Err(DbError::TooOld);
                }
            }
            return Ok(db);
        }
        let from = Path::new(from);
        if !from.is_file() {
            return Err(DbError::Copy(format!("No database in {}", from.display())));
        }
        // The copy takes the migrations and the columns that the source may lack.
        let copy = work.join("source.sqlite");
        Self::copy_file(from, &copy).await?;
        Self::open_sqlite(&copy).await
    }

    /// Copies every table, except the open sessions, and gives the number of rows of each. On
    /// failure the target is empty again.
    pub async fn copy_to(&self, target: &Db) -> DbResult<Vec<(&'static str, u64)>> {
        for t in ALL_TABLES {
            if target.count(t, &Query::new()).await? > 0 {
                return Err(DbError::Copy(format!(
                    "The target must be empty, and its table \"{}\" is not. Nothing was changed.",
                    t.name
                )));
            }
        }
        let mut done = vec![];
        for t in ALL_TABLES {
            if t.name == LOGIN_SESSIONS.name {
                continue;
            }
            match self.copy_table(t, target).await {
                Ok(n) => done.push((t.name, n)),
                Err(e) => {
                    for t in ALL_TABLES {
                        target
                            .execute(&format!("DELETE FROM \"{}\"", t.name), &[])
                            .await?;
                    }
                    return Err(DbError::Copy(format!(
                        "Table \"{}\": {e}. The target is empty again.",
                        t.name
                    )));
                }
            }
        }
        Ok(done)
    }

    async fn copy_table(&self, t: &Table, target: &Db) -> DbResult<u64> {
        let have = if self.pool.is_sqlite() {
            None
        } else {
            Some(self.pool.names(t.name).await?)
        };
        // A database of the original product has neither all our tables nor all our columns.
        let mut columns: Columns = t.columns.to_vec();
        let mut read = self.pool.columns(&columns);
        let mut order = String::from("\"rowid\"");
        if let Some(have) = &have {
            if have.is_empty() {
                return Ok(0);
            }
            let has = |c: &str| have.iter().any(|h| h == c);
            columns.retain(|(c, _)| has(c) || (*c == "sequenceNo" && has("sequence_no")));
            read = self.pool.columns(&columns);
            if !has("sequenceNo") {
                read = read.replace("\"sequenceNo\"", "\"sequence_no\"");
            }
            if !has("rowid") {
                let keys = if t.composite_pk.is_empty() {
                    std::slice::from_ref(&t.pk)
                } else {
                    t.composite_pk
                };
                let by = t.created_cols.iter().filter(|c| has(c)).chain(keys);
                let by: Vec<String> = by.map(|c| format!("\"{}\".\"{c}\"", t.name)).collect();
                order = by.join(", ");
            }
        }
        let mut total = 0;
        loop {
            let sql = format!(
                "SELECT {read} FROM \"{}\" ORDER BY {order} LIMIT {PAGE} OFFSET {total}",
                t.name
            );
            let rows: Vec<Map<String, Value>> = match &self.pool {
                server::Pool::Sqlite(p) => {
                    let rows = sqlx::query(&sql).fetch_all(p).await?;
                    rows.iter().map(|r| row_to_json(t, r)).collect()
                }
                p => p.rows(&columns, &sql, &[]).await?,
            };
            let n = rows.len();
            for mut row in rows {
                // An absent value takes the default of the target.
                row.retain(|_, v| !v.is_null());
                target.write(t, &row).await?;
            }
            total += n as u64;
            if n < PAGE {
                return Ok(total);
            }
        }
    }
}
