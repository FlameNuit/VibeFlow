//! Persistence layer.
//!
//! Rows are exchanged as JSON objects whose keys are the **original column names**
//! (`chatflowid`, `flowData`, …). Column names used in SQL always come from the static
//! [`schema`] definitions, never from user input, so the dynamic SQL built here cannot be
//! injected. Values are always bound as parameters.

mod copy;
pub mod schema;
mod server;

use chrono::{NaiveDateTime, SecondsFormat, TimeZone, Utc};
use schema::{ColKind, Table};
use serde_json::{Map, Value};
use sqlx::sqlite::{
    SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteRow, SqliteSynchronous,
};
use sqlx::{Column, Row, SqlitePool, TypeInfo, ValueRef};
use std::collections::HashMap;
use std::path::Path;
use std::str::FromStr;
use std::time::Duration;
use vibeflow_config::DatabaseServer;

pub use server::Pool;

#[derive(Debug, thiserror::Error)]
pub enum DbError {
    #[error("Database error: {0}")]
    Sql(#[from] sqlx::Error),
    #[error("Migration error: {0}")]
    Migrate(#[from] sqlx::migrate::MigrateError),
    #[error("Unknown column {column} on table {table}")]
    UnknownColumn { table: String, column: String },
    #[error(
        "This database was created by an older version of Flowise. Start it once with Flowise 3.1.4, then open it again here. Nothing was changed."
    )]
    TooOld,
    #[error("{0}")]
    Takeover(String),
    #[error("Unable to open the database: {0}")]
    Connect(String),
    #[error(
        "This database belongs to Flowise and was not changed. Give VibeFlow an empty database, then run `vibeflow copy-database --from` with the address of this one."
    )]
    Original,
    #[error("{0}")]
    Copy(String),
}

impl From<DbError> for vibeflow_core::DomainError {
    fn from(e: DbError) -> Self {
        vibeflow_core::DomainError::Internal(e.to_string())
    }
}

pub type DbResult<T> = Result<T, DbError>;

#[derive(Clone)]
pub struct Db {
    pub pool: Pool,
    /// The database has just been taken over from a Flowise installation.
    pub adopted: bool,
}

/// Last migration of Flowise 3.1.4.
const LAST_ORIGINAL_MIGRATION: i64 = 1_776_240_000_000;

static SQLITE: sqlx::migrate::Migrator = sqlx::migrate!("./migrations/sqlite");
static POSTGRES: sqlx::migrate::Migrator = sqlx::migrate!("./migrations/postgres");
static MYSQL: sqlx::migrate::Migrator = sqlx::migrate!("./migrations/mysql");

/// Filter condition on a column.
#[derive(Debug, Clone)]
pub enum Cond {
    Eq(&'static str, Value),
    Ne(&'static str, Value),
    IsNull(&'static str),
    In(&'static str, Vec<Value>),
    /// Case-insensitive substring match.
    Like(&'static str, String),
    Gte(&'static str, Value),
    Lte(&'static str, Value),
}

#[derive(Debug, Clone, Default)]
pub struct Query {
    pub conds: Vec<Cond>,
    pub order_by: Vec<(&'static str, bool)>,
    pub limit: Option<i64>,
    pub offset: Option<i64>,
    /// Columns to read; empty for all of them.
    pub only: &'static [&'static str],
}

impl Query {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn eq(mut self, col: &'static str, v: impl Into<Value>) -> Self {
        self.conds.push(Cond::Eq(col, v.into()));
        self
    }
    /// Adds `col = v` only when `v` is `Some`.
    pub fn eq_opt(self, col: &'static str, v: Option<impl Into<Value>>) -> Self {
        match v {
            Some(v) => self.eq(col, v),
            None => self,
        }
    }
    pub fn cond(mut self, c: Cond) -> Self {
        self.conds.push(c);
        self
    }
    pub fn order(mut self, col: &'static str, desc: bool) -> Self {
        self.order_by.push((col, desc));
        self
    }
    pub fn page(mut self, page: Option<i64>, limit: Option<i64>) -> Self {
        if let (Some(p), Some(l)) = (page, limit)
            && p > 0
            && l > 0
        {
            self.limit = Some(l);
            self.offset = Some((p - 1) * l);
        }
        self
    }
    pub fn only(mut self, columns: &'static [&'static str]) -> Self {
        self.only = columns;
        self
    }
    pub fn limit(mut self, l: i64) -> Self {
        self.limit = Some(l);
        self
    }
}

/// Current UTC time in the storage format.
pub fn now_db() -> String {
    Utc::now().format("%Y-%m-%d %H:%M:%S%.3f").to_string()
}

/// Storage text → JS `Date.toJSON()` format (`2024-01-01T10:00:00.000Z`).
pub fn date_to_json(s: &str) -> String {
    let s = s.trim();
    for fmt in [
        "%Y-%m-%d %H:%M:%S%.f",
        "%Y-%m-%d %H:%M:%S",
        "%Y-%m-%dT%H:%M:%S%.fZ",
        "%Y-%m-%dT%H:%M:%S%.f",
        "%Y-%m-%dT%H:%M:%SZ",
    ] {
        if let Ok(dt) = NaiveDateTime::parse_from_str(s, fmt) {
            return Utc
                .from_utc_datetime(&dt)
                .to_rfc3339_opts(SecondsFormat::Millis, true);
        }
    }
    if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(s) {
        return dt
            .with_timezone(&Utc)
            .to_rfc3339_opts(SecondsFormat::Millis, true);
    }
    s.to_string()
}

/// Any accepted input date (ISO / RFC 3339 / storage text / epoch ms) → storage text.
pub fn date_to_db(v: &Value) -> Option<String> {
    match v {
        Value::Null => None,
        Value::Number(n) => n
            .as_i64()
            .and_then(|ms| Utc.timestamp_millis_opt(ms).single())
            .map(|d| d.format("%Y-%m-%d %H:%M:%S%.3f").to_string()),
        Value::String(s) => {
            if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(s) {
                return Some(
                    dt.with_timezone(&Utc)
                        .format("%Y-%m-%d %H:%M:%S%.3f")
                        .to_string(),
                );
            }
            Some(s.clone())
        }
        other => Some(other.to_string()),
    }
}

impl Db {
    /// Opens the database of a PostgreSQL, MySQL or MariaDB server and applies migrations.
    pub async fn open_server(s: &DatabaseServer) -> DbResult<Self> {
        let db = Self {
            pool: server::connect(s).await?,
            adopted: false,
        };
        if db.is_original_server().await? {
            return Err(DbError::Original);
        }
        db.migrate().await?;
        Ok(db)
    }

    /// `true` for a server database of the original product.
    async fn is_original_server(&self) -> DbResult<bool> {
        for (table, there) in [
            ("chat_flow", true),
            ("migrations", true),
            ("_sqlx_migrations", false),
        ] {
            if self.pool.names(table).await?.is_empty() == there {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Opens (creating if needed) the SQLite file and applies migrations.
    pub async fn open_sqlite(file: &Path) -> DbResult<Self> {
        if let Some(dir) = file.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let opts = SqliteConnectOptions::from_str(&format!("sqlite://{}", file.display()))?
            .create_if_missing(true)
            .journal_mode(SqliteJournalMode::Wal)
            .synchronous(SqliteSynchronous::Normal)
            .busy_timeout(Duration::from_secs(10))
            .foreign_keys(false);
        let connect = || {
            SqlitePoolOptions::new()
                .max_connections(8)
                .connect_with(opts.clone())
        };
        let pool = connect().await?;
        let adopted = Self::is_original(&pool).await?;
        if adopted {
            Self::adopt(&pool, file).await?;
        }
        let mut db = Self {
            pool: Pool::Sqlite(pool),
            adopted,
        };
        db.migrate().await?;
        // A connection opened before a migration remembers the former columns, and its first
        // "SELECT *" would then fail: all of them are replaced.
        db.pool.close().await;
        db.pool = Pool::Sqlite(connect().await?);
        Ok(db)
    }

    /// Consistent copy of a database that another program may be using; the source is only read.
    pub async fn copy_file(from: &Path, to: &Path) -> DbResult<()> {
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(
                SqliteConnectOptions::new()
                    .filename(from)
                    .read_only(true)
                    .busy_timeout(Duration::from_secs(10)),
            )
            .await?;
        let r = sqlx::query("VACUUM INTO ?")
            .bind(to.display().to_string())
            .execute(&pool)
            .await;
        pool.close().await;
        r?;
        Ok(())
    }

    async fn columns(
        pool: &SqlitePool,
        table: &str,
    ) -> DbResult<Vec<(String, String, Option<String>)>> {
        Ok(
            sqlx::query_as("SELECT name, type, dflt_value FROM pragma_table_info(?)")
                .bind(table)
                .fetch_all(pool)
                .await?,
        )
    }

    /// `true` for a database of the original product that VibeFlow never opened.
    async fn is_original(pool: &SqlitePool) -> DbResult<bool> {
        let names: Vec<String> = sqlx::query_scalar(
            "SELECT name FROM sqlite_master WHERE type = 'table' AND name IN ('migrations', 'chat_flow', '_sqlx_migrations')",
        )
        .fetch_all(pool)
        .await?;
        let has = |n: &str| names.iter().any(|x| x == n);
        Ok(has("migrations") && has("chat_flow") && !has("_sqlx_migrations"))
    }

    /// Prepares a Flowise 3.1.4 database: a copy is kept next to it, then the columns that only
    /// VibeFlow knows are added. No table, column or row is removed.
    async fn adopt(pool: &SqlitePool, file: &Path) -> DbResult<()> {
        let last: Option<i64> =
            sqlx::query_scalar("SELECT MAX(CAST(timestamp AS INTEGER)) FROM migrations")
                .fetch_one(pool)
                .await?;
        if last.unwrap_or(0) < LAST_ORIGINAL_MIGRATION {
            return Err(DbError::TooOld);
        }
        let mut backup = file.as_os_str().to_owned();
        backup.push(".before-vibeflow");
        let backup = std::path::PathBuf::from(backup);
        if !backup.exists() {
            Self::copy_file(file, &backup).await.map_err(|e| {
                DbError::Takeover(format!(
                    "The database was not changed because its copy {} could not be written: {e}",
                    backup.display()
                ))
            })?;
        }
        // Later migrations apply to both kinds of databases: only the first schema is compared.
        let model = SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await?;
        sqlx::raw_sql(include_str!("../migrations/sqlite/20260101000001_init.sql"))
            .execute(&model)
            .await?;
        let tables: Vec<String> = sqlx::query_scalar(
            "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%'",
        )
        .fetch_all(&model)
        .await?;
        let mut tx = pool.begin().await?;
        for t in tables {
            let have = Self::columns(pool, &t).await?;
            if have.is_empty() {
                continue;
            }
            for (name, kind, default) in Self::columns(&model, &t).await? {
                if have.iter().any(|(h, ..)| *h == name) {
                    continue;
                }
                // SQLite only accepts a constant default on an added column.
                let default = default
                    .filter(|d| !d.contains('('))
                    .map(|d| format!(" DEFAULT {d}"))
                    .unwrap_or_default();
                sqlx::query(&format!(
                    "ALTER TABLE \"{t}\" ADD COLUMN \"{name}\" {kind}{default}"
                ))
                .execute(&mut *tx)
                .await?;
            }
        }
        sqlx::query("UPDATE dataset_row SET \"sequenceNo\" = sequence_no")
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }

    /// In-memory database (tests).
    pub async fn open_memory() -> DbResult<Self> {
        let opts = SqliteConnectOptions::from_str("sqlite::memory:")?;
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .idle_timeout(None)
            .max_lifetime(None)
            .connect_with(opts)
            .await?;
        let db = Self {
            pool: Pool::Sqlite(pool),
            adopted: false,
        };
        db.migrate().await?;
        Ok(db)
    }

    pub async fn migrate(&self) -> DbResult<()> {
        self.run_migrations(match self.pool {
            Pool::Sqlite(_) => &SQLITE,
            Pool::Postgres(_) => &POSTGRES,
            Pool::MySql(_) => &MYSQL,
        })
        .await
    }

    /// Each migration runs in its own transaction: a failure undoes that one only and is reported.
    /// MySQL cannot undo a change of the schema: the next start then says which one is incomplete.
    async fn run_migrations(&self, m: &sqlx::migrate::Migrator) -> DbResult<()> {
        match &self.pool {
            Pool::Sqlite(p) => m.run(p).await?,
            Pool::Postgres(p) => m.run(p).await?,
            Pool::MySql(p) => m.run(p).await?,
        }
        Ok(())
    }

    fn kind(t: &Table, col: &str) -> DbResult<ColKind> {
        t.kind(col).ok_or_else(|| DbError::UnknownColumn {
            table: t.name.into(),
            column: col.into(),
        })
    }

    fn where_clause(&self, t: &Table, q: &Query, binds: &mut Vec<Value>) -> DbResult<String> {
        let mut parts = Vec::new();
        for c in &q.conds {
            let (Cond::Eq(col, _)
            | Cond::Ne(col, _)
            | Cond::IsNull(col)
            | Cond::In(col, _)
            | Cond::Like(col, _)
            | Cond::Gte(col, _)
            | Cond::Lte(col, _)) = c;
            let kind = Self::kind(t, col)?;
            let p = self.pool.param(kind);
            // SQLite compares the value as it was given, except the bounds of a period.
            let value = |v: &Value, bound: bool| {
                if self.pool.is_sqlite() && !(bound && kind == ColKind::Date) {
                    v.clone()
                } else {
                    self.stored(kind, v)
                }
            };
            match c {
                Cond::Eq(_, v) if !v.is_null() => {
                    parts.push(format!("\"{col}\" = {p}"));
                    binds.push(value(v, false));
                }
                Cond::Eq(..) | Cond::IsNull(_) => parts.push(format!("\"{col}\" IS NULL")),
                Cond::Ne(_, v) => {
                    parts.push(format!("(\"{col}\" IS NULL OR \"{col}\" != {p})"));
                    binds.push(value(v, false));
                }
                Cond::In(_, vs) if vs.is_empty() => parts.push("1 = 0".into()),
                Cond::In(_, vs) => {
                    parts.push(format!("\"{col}\" IN ({})", vec![p; vs.len()].join(",")));
                    binds.extend(vs.iter().map(|v| value(v, false)));
                }
                Cond::Like(_, s) => {
                    parts.push(format!("LOWER(\"{col}\") LIKE {p} ESCAPE '!'"));
                    let esc = s
                        .to_lowercase()
                        .replace('!', "!!")
                        .replace('%', "!%")
                        .replace('_', "!_");
                    binds.push(Value::String(format!("%{esc}%")));
                }
                Cond::Gte(_, v) => {
                    parts.push(format!("\"{col}\" >= {p}"));
                    binds.push(value(v, true));
                }
                Cond::Lte(_, v) => {
                    parts.push(format!("\"{col}\" <= {p}"));
                    binds.push(value(v, true));
                }
            }
        }
        Ok(if parts.is_empty() {
            String::new()
        } else {
            format!(" WHERE {}", parts.join(" AND "))
        })
    }

    /// Value stored in a column. A server refuses an empty date and a number with decimals in a
    /// column of integers, which SQLite keeps.
    fn stored(&self, kind: ColKind, v: &Value) -> Value {
        match (kind, to_db_value(kind, v)) {
            (_, v) if self.pool.is_sqlite() => v,
            (ColKind::Date, Value::String(s)) if s.trim().is_empty() => Value::Null,
            (ColKind::Int, Value::Number(n)) if !n.is_i64() => n
                .as_f64()
                .map(|f| f as i64)
                .map_or(Value::Null, Value::from),
            (_, v) => v,
        }
    }

    pub async fn find(&self, t: &Table, q: &Query) -> DbResult<Vec<Map<String, Value>>> {
        let mut binds = Vec::new();
        for col in q.only {
            Self::kind(t, col)?;
        }
        let mut columns = t.columns.to_vec();
        columns.retain(|(c, _)| q.only.is_empty() || q.only.contains(c));
        let what = match &self.pool {
            Pool::Sqlite(_) if !q.only.is_empty() => format!("\"{}\"", q.only.join("\", \"")),
            p => p.columns(&columns),
        };
        let mut sql = format!(
            "SELECT {what} FROM \"{}\"{}",
            t.name,
            self.where_clause(t, q, &mut binds)?
        );
        for (col, _) in &q.order_by {
            Self::kind(t, col)?;
        }
        let single = q
            .conds
            .iter()
            .any(|c| t.composite_pk.is_empty() && matches!(c, Cond::Eq(col, _) if *col == t.pk));
        sql.push_str(&self.pool.order(t, &q.order_by, single));
        if let Some(l) = q.limit {
            sql.push_str(&format!(" LIMIT {l}"));
            if let Some(o) = q.offset {
                sql.push_str(&format!(" OFFSET {o}"));
            }
        }
        let Pool::Sqlite(pool) = &self.pool else {
            return self.pool.rows(&columns, &sql, &binds).await;
        };
        let mut query = sqlx::query(&sql);
        for b in &binds {
            query = bind_value(query, b);
        }
        let rows = query.fetch_all(pool).await?;
        Ok(rows.iter().map(|r| row_to_json(t, r)).collect())
    }

    /// First column (or nothing) and number of rows of each group.
    async fn numbers(
        &self,
        t: &Table,
        col: Option<&'static str>,
        q: &Query,
    ) -> DbResult<Vec<(Option<String>, i64)>> {
        let mut binds = Vec::new();
        let wc = self.where_clause(t, q, &mut binds)?;
        let (what, group) = match col {
            Some(c) => {
                let kind = Self::kind(t, c)?;
                let what = match &self.pool {
                    Pool::Sqlite(_) => format!("\"{c}\""),
                    p => p.columns(&[(c, kind)]),
                };
                (what, format!(" GROUP BY \"{c}\""))
            }
            None => ("NULL".into(), String::new()),
        };
        let number = self.pool.number();
        let sql = format!("SELECT {what}, {number} FROM \"{}\"{wc}{group}", t.name);
        let Pool::Sqlite(pool) = &self.pool else {
            return self.pool.pairs(&sql, &binds).await;
        };
        let mut query = sqlx::query_as::<_, (Option<String>, i64)>(&sql);
        for b in &binds {
            query = match b {
                Value::Null => query.bind(None::<String>),
                Value::Bool(v) => query.bind(*v),
                Value::Number(n) if n.is_i64() => query.bind(n.as_i64()),
                Value::Number(n) => query.bind(n.as_f64()),
                Value::String(s) => query.bind(s.clone()),
                other => query.bind(other.to_string()),
            };
        }
        Ok(query.fetch_all(pool).await?)
    }

    pub async fn count(&self, t: &Table, q: &Query) -> DbResult<i64> {
        let r = self.numbers(t, None, q).await?;
        Ok(r.first().map_or(0, |(_, n)| *n))
    }

    /// Number of rows for each value of `col` (`COUNT … GROUP BY` in one query).
    pub async fn count_by(
        &self,
        t: &Table,
        col: &'static str,
        q: &Query,
    ) -> DbResult<HashMap<String, i64>> {
        let r = self.numbers(t, Some(col), q).await?;
        Ok(r.into_iter().filter_map(|(k, n)| Some((k?, n))).collect())
    }

    /// Runs a query that changes rows and gives the number of rows it concerns.
    async fn execute(&self, sql: &str, binds: &[Value]) -> DbResult<u64> {
        let sql = self.pool.sql(sql);
        Ok(match &self.pool {
            Pool::Sqlite(p) => {
                let q = binds.iter().fold(sqlx::query(&sql), bind_value);
                q.execute(p).await?.rows_affected()
            }
            Pool::Postgres(p) => {
                let q = binds
                    .iter()
                    .fold(sqlx::query(&sql), |q, b| q.bind(server::to_text(b)));
                q.execute(p).await?.rows_affected()
            }
            Pool::MySql(p) => {
                let q = binds
                    .iter()
                    .fold(sqlx::query(&sql), |q, b| q.bind(server::to_text(b)));
                q.execute(p).await?.rows_affected()
            }
        })
    }

    pub async fn find_one(&self, t: &Table, q: &Query) -> DbResult<Option<Map<String, Value>>> {
        let mut q = q.clone();
        q.limit = Some(1);
        Ok(self.find(t, &q).await?.into_iter().next())
    }

    pub async fn get(&self, t: &Table, id: &str) -> DbResult<Option<Map<String, Value>>> {
        self.find_one(t, &Query::new().eq(t.pk, id)).await
    }

    /// Inserts a row. Missing `id` (uuid tables) and create/update dates are filled in.
    /// Unknown keys are ignored. Returns the stored row.
    pub async fn insert(
        &self,
        t: &Table,
        mut row: Map<String, Value>,
    ) -> DbResult<Map<String, Value>> {
        let now = now_db();
        if t.generated_id
            && row
                .get(t.pk)
                .is_none_or(|v| v.is_null() || v.as_str() == Some(""))
        {
            row.insert(t.pk.into(), Value::String(vibeflow_core::new_id()));
        }
        for c in t.created_cols {
            row.entry(c.to_string())
                .or_insert_with(|| Value::String(now.clone()));
        }
        for c in t.updated_cols {
            row.entry(c.to_string())
                .or_insert_with(|| Value::String(now.clone()));
        }
        self.write(t, &row).await?;
        let key = row.get(t.pk).cloned().unwrap_or(Value::Null);
        let q = if t.composite_pk.is_empty() {
            Query::new().cond(Cond::Eq(t.pk, key))
        } else {
            t.composite_pk.iter().fold(Query::new(), |q, c| {
                q.cond(Cond::Eq(c, row.get(*c).cloned().unwrap_or(Value::Null)))
            })
        };
        Ok(self.find_one(t, &q).await?.unwrap_or(row))
    }

    /// Writes a row as it is given.
    async fn write(&self, t: &Table, row: &Map<String, Value>) -> DbResult<()> {
        let cols: Vec<(&str, ColKind)> = t
            .columns
            .iter()
            .filter(|(c, _)| row.contains_key(*c))
            .copied()
            .collect();
        let names: Vec<String> = cols.iter().map(|(c, _)| format!("\"{c}\"")).collect();
        let places: Vec<&str> = cols.iter().map(|(_, k)| self.pool.param(*k)).collect();
        let sql = format!(
            "INSERT INTO \"{}\" ({}) VALUES ({})",
            t.name,
            names.join(","),
            places.join(",")
        );
        let binds: Vec<Value> = cols
            .iter()
            .map(|(c, k)| self.stored(*k, &row[*c]))
            .collect();
        self.execute(&sql, &binds).await?;
        Ok(())
    }

    /// Updates the given columns of rows matching `q`; updated-date columns are refreshed.
    pub async fn update_where(
        &self,
        t: &Table,
        q: &Query,
        mut changes: Map<String, Value>,
    ) -> DbResult<u64> {
        for c in t.updated_cols {
            changes.insert(c.to_string(), Value::String(now_db()));
        }
        let cols: Vec<(&str, ColKind)> = t
            .columns
            .iter()
            .filter(|(c, _)| changes.contains_key(*c) && *c != t.pk)
            .copied()
            .collect();
        if cols.is_empty() {
            return Ok(0);
        }
        let mut binds: Vec<Value> = cols
            .iter()
            .map(|(c, k)| self.stored(*k, &changes[*c]))
            .collect();
        let wc = self.where_clause(t, q, &mut binds)?;
        let set: Vec<String> = cols
            .iter()
            .map(|(c, k)| format!("\"{c}\" = {}", self.pool.param(*k)))
            .collect();
        let sql = format!("UPDATE \"{}\" SET {}{wc}", t.name, set.join(","));
        self.execute(&sql, &binds).await
    }

    /// Updates by primary key and returns the updated row.
    pub async fn update(
        &self,
        t: &Table,
        id: &str,
        changes: Map<String, Value>,
    ) -> DbResult<Option<Map<String, Value>>> {
        self.update_where(t, &Query::new().eq(t.pk, id), changes)
            .await?;
        self.get(t, id).await
    }

    pub async fn delete_where(&self, t: &Table, q: &Query) -> DbResult<u64> {
        let mut binds = Vec::new();
        let wc = self.where_clause(t, q, &mut binds)?;
        if wc.is_empty() {
            // Refuse unconditional deletes through the generic API.
            return Ok(0);
        }
        let sql = format!("DELETE FROM \"{}\"{}", t.name, wc);
        self.execute(&sql, &binds).await
    }

    pub async fn delete(&self, t: &Table, id: &str) -> DbResult<u64> {
        self.delete_where(t, &Query::new().eq(t.pk, id)).await
    }
}

type SqliteQuery<'q> = sqlx::query::Query<'q, sqlx::Sqlite, sqlx::sqlite::SqliteArguments<'q>>;

fn bind_value<'q>(q: SqliteQuery<'q>, v: &Value) -> SqliteQuery<'q> {
    match v {
        Value::Null => q.bind(None::<String>),
        Value::Bool(b) => q.bind(*b),
        Value::Number(n) if n.is_i64() => q.bind(n.as_i64()),
        Value::Number(n) => q.bind(n.as_f64()),
        Value::String(s) => q.bind(s.clone()),
        other => q.bind(other.to_string()),
    }
}

/// JSON input → value stored for a column kind.
fn to_db_value(kind: ColKind, v: &Value) -> Value {
    match (kind, v) {
        (_, Value::Null) => Value::Null,
        (ColKind::Bool, Value::Bool(_)) => v.clone(),
        (ColKind::Bool, Value::String(s)) => Value::Bool(s == "true" || s == "1"),
        (ColKind::Bool, Value::Number(n)) => Value::Bool(n.as_f64().unwrap_or(0.0) != 0.0),
        (ColKind::Bool, _) => Value::Bool(true),
        (ColKind::Int, Value::String(s)) => {
            s.parse::<i64>().map(Value::from).unwrap_or(Value::Null)
        }
        (ColKind::Int, _) => v.clone(),
        (ColKind::Date, _) => date_to_db(v).map(Value::String).unwrap_or(Value::Null),
        // Text columns: objects/arrays are serialized (JSON stored as text).
        (ColKind::Text, Value::Array(_) | Value::Object(_)) => Value::String(v.to_string()),
        (ColKind::Text, Value::Bool(b)) => Value::String(b.to_string()),
        (ColKind::Text, Value::Number(n)) => Value::String(n.to_string()),
        (ColKind::Text, _) => v.clone(),
    }
}

fn row_to_json(t: &Table, row: &SqliteRow) -> Map<String, Value> {
    let mut m = Map::new();
    for col in row.columns() {
        let name = col.name();
        let kind = t.kind(name).unwrap_or(ColKind::Text);
        let raw = row.try_get_raw(col.ordinal());
        let is_null = raw.as_ref().map(|r| r.is_null()).unwrap_or(true);
        let ty = raw
            .as_ref()
            .map(|r| r.type_info().name().to_string())
            .unwrap_or_default();
        let v = if is_null {
            Value::Null
        } else {
            match kind {
                ColKind::Bool => row
                    .try_get::<i64, _>(col.ordinal())
                    .map(|i| Value::Bool(i != 0))
                    .or_else(|_| {
                        row.try_get::<String, _>(col.ordinal())
                            .map(|s| Value::Bool(s == "true" || s == "1"))
                    })
                    .unwrap_or(Value::Null),
                ColKind::Int => row
                    .try_get::<i64, _>(col.ordinal())
                    .map(Value::from)
                    .or_else(|_| row.try_get::<f64, _>(col.ordinal()).map(Value::from))
                    .unwrap_or(Value::Null),
                ColKind::Date => row
                    .try_get::<String, _>(col.ordinal())
                    .map(|s| Value::String(date_to_json(&s)))
                    .unwrap_or(Value::Null),
                ColKind::Text => match ty.as_str() {
                    "INTEGER" => row
                        .try_get::<i64, _>(col.ordinal())
                        .map(Value::from)
                        .unwrap_or(Value::Null),
                    "REAL" => row
                        .try_get::<f64, _>(col.ordinal())
                        .map(Value::from)
                        .unwrap_or(Value::Null),
                    _ => row
                        .try_get::<String, _>(col.ordinal())
                        .map(Value::String)
                        .unwrap_or(Value::Null),
                },
            }
        };
        m.insert(name.to_string(), v);
    }
    m
}

/// Parses a JSON-in-text column (`flowData`, `apiConfig`…), tolerant to invalid content.
pub fn json_col(row: &Map<String, Value>, col: &str) -> Option<Value> {
    match row.get(col)? {
        Value::String(s) if !s.trim().is_empty() => serde_json::from_str(s).ok(),
        Value::Null => None,
        Value::String(_) => None,
        other => Some(other.clone()),
    }
}

pub fn str_col<'a>(row: &'a Map<String, Value>, col: &str) -> &'a str {
    row.get(col).and_then(Value::as_str).unwrap_or("")
}

#[cfg(test)]
#[path = "server_tests.rs"]
mod server_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use schema::*;
    use serde_json::json;

    fn obj(v: Value) -> Map<String, Value> {
        v.as_object().unwrap().clone()
    }

    #[tokio::test]
    async fn crud_roundtrip() {
        let db = Db::open_memory().await.unwrap();
        let row = db.insert(&CHAT_FLOW, obj(json!({"name": "A", "flowData": "{}", "type": "AGENTFLOW", "deployed": false, "workspaceId": "w1", "bogus": 1}))).await.unwrap();
        let id = row["id"].as_str().unwrap().to_string();
        assert_eq!(id.len(), 36);
        assert_eq!(row["deployed"], json!(false));
        assert!(row["createdDate"].as_str().unwrap().ends_with('Z'));
        let upd = db
            .update(&CHAT_FLOW, &id, obj(json!({"name": "B", "isPublic": true})))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(upd["name"], "B");
        assert_eq!(upd["isPublic"], json!(true));
        let list = db
            .find(
                &CHAT_FLOW,
                &Query::new()
                    .eq("workspaceId", "w1")
                    .cond(Cond::Like("name", "b".into())),
            )
            .await
            .unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(
            db.count(&CHAT_FLOW, &Query::new().eq("type", "AGENTFLOW"))
                .await
                .unwrap(),
            1
        );
        assert!(
            db.find(&CHAT_FLOW, &Query::new().eq("nope", "x"))
                .await
                .is_err()
        );
        assert_eq!(db.delete(&CHAT_FLOW, &id).await.unwrap(), 1);
        assert!(db.get(&CHAT_FLOW, &id).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn composite_and_json() {
        let db = Db::open_memory().await.unwrap();
        db.insert(
            &WORKSPACE_USER,
            obj(json!({"workspaceId": "w", "userId": "u", "roleId": "r", "status": "active"})),
        )
        .await
        .unwrap();
        let r = db
            .find_one(
                &WORKSPACE_USER,
                &Query::new().eq("workspaceId", "w").eq("userId", "u"),
            )
            .await
            .unwrap()
            .unwrap();
        assert_eq!(r["roleId"], "r");
        let k = db.insert(&APIKEY, obj(json!({"id": "abc", "apiKey": "k", "apiSecret": "s", "keyName": "n", "permissions": ["a"]}))).await.unwrap();
        assert_eq!(json_col(&k, "permissions"), Some(json!(["a"])));
        let page = db
            .find(&APIKEY, &Query::new().page(Some(1), Some(10)))
            .await
            .unwrap();
        assert_eq!(page.len(), 1);
    }

    async fn original(dir: &Path) -> std::path::PathBuf {
        let file = dir.join("database.sqlite");
        let pool = SqlitePoolOptions::new()
            .connect_with(
                SqliteConnectOptions::new()
                    .filename(&file)
                    .foreign_keys(false)
                    .create_if_missing(true),
            )
            .await
            .unwrap();
        sqlx::raw_sql(include_str!("../tests/fixtures/original_3_1_4.sql"))
            .execute(&pool)
            .await
            .unwrap();
        sqlx::raw_sql(
            "INSERT INTO chat_flow (id, name, flowData, type, workspaceId) VALUES ('f1', 'Old flow', '{\"nodes\":[]}', 'AGENTFLOW', 'w1');
             INSERT INTO chat_message (id, role, chatflowid, content, chatType, chatId) VALUES ('m1', 'userMessage', 'f1', 'Bonjour', 'INTERNAL', 'c1');
             INSERT INTO login_sessions (sid, expired, sess) VALUES ('s1', 1, '{}');
             INSERT INTO credential (id, name, credentialName, encryptedData) VALUES ('k1', 'Key', 'openAIApi', 'x');",
        )
        .execute(&pool)
        .await
        .unwrap();
        pool.close().await;
        file
    }

    #[tokio::test]
    async fn takeover_of_an_original_database() {
        let dir = tempfile::tempdir().unwrap();
        let file = original(dir.path()).await;
        let db = Db::open_sqlite(&file).await.unwrap();
        assert!(db.adopted);
        assert!(dir.path().join("database.sqlite.before-vibeflow").is_file());
        let flow = db.get(&CHAT_FLOW, "f1").await.unwrap().unwrap();
        assert_eq!(
            (&flow["name"], &flow["workspaceId"]),
            (&json!("Old flow"), &json!("w1"))
        );
        assert_eq!(
            db.get(&CHAT_MESSAGE, "m1").await.unwrap().unwrap()["content"],
            "Bonjour"
        );
        assert!(db.get(&CREDENTIAL, "k1").await.unwrap().is_some());
        // Every column that VibeFlow uses exists: each table can be read and filtered on them.
        for t in ALL_TABLES {
            for (c, _) in t.columns {
                db.find(t, &Query::new().cond(Cond::IsNull(c)))
                    .await
                    .unwrap_or_else(|e| panic!("{}.{c}: {e}", t.name));
            }
        }
        // Rows written by VibeFlow respect the constraints of the original tables.
        db.insert(
            &LOGIN_SESSIONS,
            obj(json!({"sid": "s2", "sess": {"userId": "u"}, "expire": 5})),
        )
        .await
        .unwrap();
        db.insert(
            &CHAT_FLOW,
            obj(json!({"name": "New", "flowData": "{}", "type": "AGENTFLOW"})),
        )
        .await
        .unwrap();
        db.pool.close().await;
        // The second start is an ordinary one.
        let db = Db::open_sqlite(&file).await.unwrap();
        assert!(!db.adopted);
        assert_eq!(db.count(&CHAT_FLOW, &Query::new()).await.unwrap(), 2);
    }

    #[tokio::test]
    async fn an_older_database_is_refused_untouched() {
        let dir = tempfile::tempdir().unwrap();
        let file = original(dir.path()).await;
        let pool = SqlitePool::connect_with(SqliteConnectOptions::new().filename(&file))
            .await
            .unwrap();
        sqlx::query("DELETE FROM migrations WHERE timestamp >= 1776240000000")
            .execute(&pool)
            .await
            .unwrap();
        assert!(matches!(Db::open_sqlite(&file).await, Err(DbError::TooOld)));
        let n: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM sqlite_master WHERE name IN ('skill', '_sqlx_migrations')",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(n, 0);
    }

    #[tokio::test]
    async fn a_failed_migration_undoes_itself_only() {
        let dir = tempfile::tempdir().unwrap();
        let write = |n: &str, sql: &str| std::fs::write(dir.path().join(n), sql).unwrap();
        write("1_good.sql", "CREATE TABLE good (id text);");
        write(
            "2_bad.sql",
            "CREATE TABLE half (id text); INSERT INTO nowhere VALUES (1);",
        );
        write("3_later.sql", "CREATE TABLE later (id text);");
        let opts = SqliteConnectOptions::from_str("sqlite::memory:").unwrap();
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(opts)
            .await
            .unwrap();
        let db = Db {
            pool: Pool::Sqlite(pool.clone()),
            adopted: false,
        };
        let m = sqlx::migrate::Migrator::new(dir.path()).await.unwrap();
        let e = db.run_migrations(&m).await.unwrap_err().to_string();
        assert!(
            e.contains("Migration error") && e.contains("nowhere"),
            "{e}"
        );
        let tables: Vec<String> = sqlx::query_scalar(
            "SELECT name FROM sqlite_master WHERE type = 'table' AND name IN ('good', 'half', 'later')",
        )
        .fetch_all(&pool)
        .await
        .unwrap();
        assert_eq!(tables, ["good"]);
    }

    #[test]
    fn dates() {
        assert_eq!(
            date_to_json("2024-01-02 03:04:05"),
            "2024-01-02T03:04:05.000Z"
        );
        assert_eq!(
            date_to_db(&json!("2024-01-02T03:04:05.000Z")).unwrap(),
            "2024-01-02 03:04:05.000"
        );
    }
}
