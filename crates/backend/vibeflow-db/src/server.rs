//! PostgreSQL, MySQL and MariaDB: connection, and what differs from SQLite in the SQL.
//!
//! The schema only has four kinds of columns. A value is always sent as text and converted by the
//! server to the type of its column, and read back as text: the same code serves the three engines
//! and the databases of the original product, whose identifiers have the type `uuid`.

use crate::schema::{ColKind, Table};
use crate::{DbError, DbResult, date_to_json};
use base64::Engine as _;
use serde_json::{Map, Value};
use sqlx::mysql::{MySqlConnectOptions, MySqlPoolOptions, MySqlRow, MySqlSslMode};
use sqlx::postgres::{PgConnectOptions, PgPoolOptions, PgRow, PgSslMode};
use sqlx::{Executor, MySqlPool, PgPool, Row, SqlitePool};
use std::str::FromStr;
use std::time::Duration;
use vibeflow_config::{DatabaseServer, DatabaseTls};

#[derive(Clone)]
pub enum Pool {
    Sqlite(SqlitePool),
    Postgres(PgPool),
    MySql(MySqlPool),
}

const CONNECTIONS: u32 = 10;
/// Connections kept open: a new one takes time, above all when it is encrypted.
const READY: u32 = 2;
const CONNECT_WITHIN: Duration = Duration::from_secs(20);

fn refused(engine: &str, place: &str, e: &sqlx::Error) -> DbError {
    let mut why = e.to_string();
    // Before the sign-in, a server that does not speak English may answer in its own encoding.
    if why.contains("non-UTF-8 string for its error message") {
        why = "the server refused the account, the password or the name of the database (its log says which)".into();
    }
    DbError::Connect(format!("{engine} {place}: {why}"))
}

pub(crate) async fn connect(s: &DatabaseServer) -> DbResult<Pool> {
    let place = format!("at {}:{}", s.host, s.port);
    let ca = |pem: &str| {
        let text: String = pem.split_whitespace().collect();
        base64::engine::general_purpose::STANDARD
            .decode(text)
            .ok()
            .filter(|b| b.windows(11).any(|w| w == b"-----BEGIN "))
            .ok_or_else(|| {
                DbError::Connect(
                    "DATABASE_SSL_KEY_BASE64 must be a PEM certificate encoded in base64".into(),
                )
            })
    };
    if s.postgres {
        let o = PgConnectOptions::new_without_pgpass()
            .host(&s.host)
            .port(s.port)
            .username(&s.user)
            .password(s.password.expose())
            .database(&s.name);
        let o = match &s.tls {
            DatabaseTls::IfOffered => o.ssl_mode(PgSslMode::Prefer),
            DatabaseTls::Public => o.ssl_mode(PgSslMode::VerifyFull),
            DatabaseTls::Authority { pem, verify } => {
                o.ssl_root_cert_from_pem(ca(pem)?).ssl_mode(if *verify {
                    PgSslMode::VerifyFull
                } else {
                    PgSslMode::Require
                })
            }
        };
        postgres(o, &place).await
    } else {
        let o = MySqlConnectOptions::new()
            .host(&s.host)
            .port(s.port)
            .username(&s.user)
            .password(s.password.expose())
            .database(&s.name);
        let o = match &s.tls {
            DatabaseTls::IfOffered => o.ssl_mode(MySqlSslMode::Preferred),
            DatabaseTls::Public => o.ssl_mode(MySqlSslMode::VerifyIdentity),
            DatabaseTls::Authority { pem, verify } => {
                o.ssl_ca_from_pem(ca(pem)?).ssl_mode(if *verify {
                    MySqlSslMode::VerifyIdentity
                } else {
                    MySqlSslMode::Required
                })
            }
        };
        mysql(o, &place).await
    }
}

/// `postgres://…`, `mysql://…` or `mariadb://…`.
pub(crate) async fn connect_url(url: &str) -> DbResult<Pool> {
    // The address may hold a password: it is never repeated in a message.
    let bad = |_| DbError::Connect("the address of the database is not valid".into());
    if url.starts_with("postgres") {
        let o = PgConnectOptions::from_str(url).map_err(bad)?;
        return postgres(o, "of the source").await;
    }
    let url = url.replacen("mariadb://", "mysql://", 1);
    let o = MySqlConnectOptions::from_str(&url).map_err(bad)?;
    mysql(o, "of the source").await
}

async fn postgres(o: PgConnectOptions, place: &str) -> DbResult<Pool> {
    let o = o.application_name("VibeFlow");
    // A first connection tells why the server refuses.
    let one = <PgConnectOptions as sqlx::ConnectOptions>::connect(&o);
    let one = tokio::time::timeout(CONNECT_WITHIN, one).await;
    close(one, "PostgreSQL", place).await?;
    PgPoolOptions::new()
        .min_connections(READY)
        .max_connections(CONNECTIONS)
        .idle_timeout(Duration::from_secs(120))
        .connect_with(o)
        .await
        .map(Pool::Postgres)
        .map_err(|e| refused("PostgreSQL", place, &e))
}

async fn mysql(o: MySqlConnectOptions, place: &str) -> DbResult<Pool> {
    let one = <MySqlConnectOptions as sqlx::ConnectOptions>::connect(&o);
    let one = tokio::time::timeout(CONNECT_WITHIN, one).await;
    close(one, "MySQL", place).await?;
    MySqlPoolOptions::new()
        .min_connections(READY)
        .max_connections(CONNECTIONS)
        .idle_timeout(Duration::from_secs(120))
        .after_connect(|c, _| {
            Box::pin(async move {
                // Rows hold whole flows: with its own setting (256 KB), MySQL 8.0.20 to 8.0.27 refuses
                // to sort them.
                let _ = c.execute("SET SESSION sort_buffer_size = 67108864").await;
                Ok(())
            })
        })
        .connect_with(o)
        .await
        .map(Pool::MySql)
        .map_err(|e| refused("MySQL", place, &e))
}

async fn close<C: sqlx::Connection>(
    one: Result<Result<C, sqlx::Error>, tokio::time::error::Elapsed>,
    engine: &str,
    place: &str,
) -> DbResult<()> {
    match one {
        Ok(Ok(c)) => {
            let _ = c.close().await;
            Ok(())
        }
        Ok(Err(e)) => Err(refused(engine, place, &e)),
        Err(_) => Err(DbError::Connect(format!("{engine} {place}: no answer"))),
    }
}

/// Text sent to a server.
pub(crate) fn to_text(v: &Value) -> Option<String> {
    match v {
        Value::Null => None,
        Value::Bool(b) => Some(if *b { "1" } else { "0" }.into()),
        Value::Number(n) => Some(n.to_string()),
        // PostgreSQL cannot store this character, which some PDF files give.
        Value::String(s) if s.contains('\0') => Some(s.replace('\0', "")),
        Value::String(s) => Some(s.clone()),
        other => Some(other.to_string()),
    }
}

fn from_text(kind: ColKind, s: Option<String>) -> Value {
    let Some(s) = s else {
        return Value::Null;
    };
    match kind {
        ColKind::Text => Value::String(s),
        ColKind::Bool => Value::Bool(matches!(s.as_str(), "1" | "t" | "true")),
        ColKind::Int => s.parse::<i64>().map(Value::from).unwrap_or(Value::Null),
        ColKind::Date => Value::String(date_to_json(&s)),
    }
}

impl Pool {
    pub(crate) fn is_sqlite(&self) -> bool {
        matches!(self, Pool::Sqlite(_))
    }

    /// Place of a value, in the type of its column.
    pub(crate) fn param(&self, kind: ColKind) -> &'static str {
        match (self, kind) {
            (Pool::Postgres(_), ColKind::Text) => "?::text",
            (Pool::Postgres(_), ColKind::Bool) => "?::text::boolean",
            (Pool::Postgres(_), ColKind::Int) => "?::text::bigint",
            (Pool::Postgres(_), ColKind::Date) => "?::text::timestamp",
            _ => "?",
        }
    }

    /// Columns to read. SQLite gives them all, with their own types.
    pub(crate) fn columns(&self, columns: &[(&str, ColKind)]) -> String {
        let one = |(c, k): &(&str, ColKind)| match (self, k) {
            (Pool::Postgres(_), _) => format!("\"{c}\"::text"),
            (Pool::MySql(_), ColKind::Text) => format!("\"{c}\""),
            _ => format!("CAST(\"{c}\" AS CHAR)"),
        };
        if self.is_sqlite() {
            return "*".into();
        }
        columns.iter().map(one).collect::<Vec<_>>().join(", ")
    }

    /// SQL of the engine, from a text with `"names"` and `?` for the values. The names come from the
    /// schema: they hold neither of these two characters.
    pub(crate) fn sql(&self, sql: &str) -> String {
        match self {
            Pool::Sqlite(_) => sql.into(),
            Pool::MySql(_) => sql.replace('"', "`"),
            Pool::Postgres(_) => {
                let mut out = String::with_capacity(sql.len() + 32);
                for (i, part) in sql.split('?').enumerate() {
                    if i > 0 {
                        out.push_str(&format!("${i}"));
                    }
                    out.push_str(part);
                }
                out
            }
        }
    }

    /// Text values of the rows, in the order of the columns asked. Not for SQLite.
    pub(crate) async fn texts(
        &self,
        sql: &str,
        binds: &[Value],
        width: usize,
    ) -> Result<Vec<Vec<Option<String>>>, sqlx::Error> {
        let sql = self.sql(sql);
        match self {
            Pool::Postgres(p) => {
                let mut q = sqlx::query(&sql);
                for b in binds {
                    q = q.bind(to_text(b));
                }
                let read = |r: &PgRow| (0..width).map(|i| r.try_get(i)).collect();
                q.fetch_all(p).await?.iter().map(read).collect()
            }
            Pool::MySql(p) => {
                let mut q = sqlx::query(&sql);
                for b in binds {
                    q = q.bind(to_text(b));
                }
                // A text with a binary collation is announced as bytes.
                let text = |b: Vec<u8>| String::from_utf8_lossy(&b).into_owned();
                let read = |r: &MySqlRow| {
                    (0..width)
                        .map(|i| Ok(r.try_get_unchecked::<Option<Vec<u8>>, _>(i)?.map(text)))
                        .collect()
                };
                q.fetch_all(p).await?.iter().map(read).collect()
            }
            Pool::Sqlite(_) => Err(sqlx::Error::Protocol("not a database server".into())),
        }
    }

    /// Rows of a query that starts with [`Pool::columns`].
    pub(crate) async fn rows(
        &self,
        columns: &[(&'static str, ColKind)],
        sql: &str,
        binds: &[Value],
    ) -> DbResult<Vec<Map<String, Value>>> {
        let rows = self.texts(sql, binds, columns.len()).await?;
        Ok(rows
            .into_iter()
            .map(|r| {
                let named = columns.iter().zip(r);
                named
                    .map(|((c, k), v)| (c.to_string(), from_text(*k, v)))
                    .collect()
            })
            .collect())
    }

    /// Number of rows, as text for the servers.
    pub(crate) fn number(&self) -> &'static str {
        match self {
            Pool::Sqlite(_) => "COUNT(*)",
            Pool::Postgres(_) => "COUNT(*)::text",
            Pool::MySql(_) => "CAST(COUNT(*) AS CHAR)",
        }
    }

    /// Last migration of the original product, as text.
    pub(crate) fn last(&self) -> &'static str {
        match self {
            Pool::MySql(_) => "CAST(MAX(\"timestamp\") AS CHAR)",
            _ => "MAX(\"timestamp\")::text",
        }
    }

    /// Names and numbers of a query with two columns.
    pub(crate) async fn pairs(
        &self,
        sql: &str,
        binds: &[Value],
    ) -> DbResult<Vec<(Option<String>, i64)>> {
        let rows = self.texts(sql, binds, 2).await?;
        Ok(rows
            .into_iter()
            .filter_map(|mut r| {
                let n = r.pop()??.parse().ok()?;
                Some((r.pop()?, n))
            })
            .collect())
    }

    /// Names of the columns of a table, empty when there is no such table. Not for SQLite.
    pub(crate) async fn names(&self, table: &str) -> DbResult<Vec<String>> {
        let sql = match self {
            Pool::Postgres(_) => {
                "SELECT column_name::text FROM information_schema.columns WHERE table_schema = current_schema() AND table_name = ?::text"
            }
            _ => {
                "SELECT CAST(column_name AS CHAR) FROM information_schema.columns WHERE table_schema = DATABASE() AND table_name = ?"
            }
        };
        let rows = self.texts(sql, &[table.into()], 1).await?;
        Ok(rows.into_iter().filter_map(|mut r| r.pop()?).collect())
    }

    /// End of a sort. SQLite puts the empty values first and, for equal values, keeps the order in
    /// which the rows were written; the servers must be told to.
    pub(crate) fn order(&self, t: &Table, order: &[(&'static str, bool)], single: bool) -> String {
        if order.is_empty() && (self.is_sqlite() || single) {
            return String::new();
        }
        let mut parts: Vec<String> = order
            .iter()
            .map(|(c, desc)| {
                let way = match (self, desc) {
                    (Pool::Postgres(_), true) => "DESC NULLS LAST",
                    (Pool::Postgres(_), false) => "ASC NULLS FIRST",
                    (_, true) => "DESC",
                    (_, false) => "ASC",
                };
                // PostgreSQL sorts texts by the language of the server, SQLite by their characters.
                let exact = match (self, t.kind(c)) {
                    (Pool::Postgres(_), Some(ColKind::Text)) => " COLLATE \"C\"",
                    _ => "",
                };
                // With its table, the name is the column and not its text in the answer.
                format!("\"{}\".\"{c}\"{exact} {way}", t.name)
            })
            .collect();
        if !self.is_sqlite() {
            parts.push(format!("\"{}\".\"rowid\"", t.name));
        }
        format!(" ORDER BY {}", parts.join(", "))
    }

    pub async fn close(&self) {
        match self {
            Pool::Sqlite(p) => p.close().await,
            Pool::Postgres(p) => p.close().await,
            Pool::MySql(p) => p.close().await,
        }
    }
}
