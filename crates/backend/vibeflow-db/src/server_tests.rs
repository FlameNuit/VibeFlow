//! The same checks on every engine. SQLite is always tested; the servers are those of
//! `VIBEFLOW_TEST_DATABASES`, addresses separated by spaces, with the right to create databases:
//! `postgres://user:password@127.0.0.1:5544/postgres mysql://root@127.0.0.1:3344/mysql`.

use super::*;
use crate::schema::*;
use base64::Engine as _;
use serde_json::json;
use vibeflow_config::{DatabaseServer, DatabaseTls, Secret};

fn obj(v: Value) -> Map<String, Value> {
    v.as_object().unwrap().clone()
}

fn servers() -> Vec<String> {
    let v = std::env::var("VIBEFLOW_TEST_DATABASES").unwrap_or_default();
    v.split_whitespace().map(String::from).collect()
}

/// Creates an empty database on a server.
async fn create(url: &str) -> DatabaseServer {
    let name = format!("vf_{}", vibeflow_core::new_id().replace('-', ""));
    let sql = format!("CREATE DATABASE {name}");
    let admin = server::connect_url(url).await.unwrap();
    match &admin {
        Pool::Postgres(p) => drop(sqlx::raw_sql(&sql).execute(p).await.unwrap()),
        Pool::MySql(p) => drop(sqlx::raw_sql(&sql).execute(p).await.unwrap()),
        Pool::Sqlite(_) => unreachable!(),
    }
    admin.close().await;
    let (scheme, rest) = url.split_once("://").unwrap();
    let (user, place) = rest.rsplit_once('@').unwrap();
    let (user, password) = user.split_once(':').unwrap_or((user, ""));
    let (host, port) = place.split_once('/').unwrap().0.split_once(':').unwrap();
    DatabaseServer {
        postgres: scheme.starts_with("postgres"),
        host: host.into(),
        port: port.parse().unwrap(),
        user: user.into(),
        password: Secret::new(password),
        name,
        tls: DatabaseTls::IfOffered,
    }
}

async fn every_engine() -> Vec<(String, Db)> {
    let mut all = vec![("sqlite".into(), Db::open_memory().await.unwrap())];
    for url in servers() {
        let s = create(&url).await;
        let engine = url.split("://").next().unwrap().to_string();
        all.push((engine, Db::open_server(&s).await.unwrap()));
    }
    all
}

async fn raw(db: &Db, sql: &str) {
    match &db.pool {
        Pool::Postgres(p) => drop(sqlx::raw_sql(sql).execute(p).await.unwrap()),
        Pool::MySql(p) => drop(sqlx::raw_sql(sql).execute(p).await.unwrap()),
        Pool::Sqlite(p) => drop(sqlx::raw_sql(sql).execute(p).await.unwrap()),
    }
}

#[tokio::test]
async fn the_schema_is_the_same_everywhere() {
    for (engine, db) in every_engine().await {
        for t in ALL_TABLES {
            // Every column exists and can be read, sorted and compared.
            for (c, k) in t.columns {
                let v = match k {
                    ColKind::Text => json!("x"),
                    ColKind::Bool => json!(true),
                    ColKind::Int => json!(1),
                    ColKind::Date => json!("2025-01-02T03:04:05.678Z"),
                };
                let q = Query::new().eq(c, v.clone()).cond(Cond::In(c, vec![v]));
                let r = db.find(t, &q.order(c, true).limit(3)).await;
                assert!(
                    r.unwrap_or_else(|e| panic!("{engine} {}.{c}: {e}", t.name))
                        .is_empty()
                );
            }
            if !db.pool.is_sqlite() {
                let mut got = db.pool.names(t.name).await.unwrap();
                got.retain(|c| c != "rowid");
                got.sort();
                let mut want: Vec<&str> = t.columns.iter().map(|(c, _)| *c).collect();
                want.sort();
                assert_eq!(got, want, "{engine} {}", t.name);
            }
        }
        // A second start changes nothing.
        db.migrate().await.unwrap();
    }
}

#[tokio::test]
async fn rows_are_the_same_everywhere() {
    for (engine, db) in every_engine().await {
        let e = engine.as_str();
        let long = "é😀\n\"'?\\%$1 ".repeat(100_000);
        let row = obj(
            json!({"name": "Ünï_1 100% a!b", "flowData": long, "type": "AGENTFLOW", "deployed": true, "isPublic": false, "apiConfig": {"a": [1, null]}, "workspaceId": "w1"}),
        );
        let r = db.insert(&CHAT_FLOW, row).await.unwrap();
        assert_eq!(r["flowData"], json!(long), "{e}");
        assert_eq!(
            (&r["deployed"], &r["isPublic"]),
            (&json!(true), &json!(false))
        );
        assert_eq!(r["webhookSecretConfigured"], json!(false), "{e}: default");
        assert_eq!(json_col(&r, "apiConfig"), Some(json!({"a": [1, null]})));
        assert_eq!(r["analytic"], Value::Null);
        let made = r["createdDate"].as_str().unwrap();
        assert!(made.ends_with('Z') && made.len() == 24, "{e}: {made}");

        let id = r["id"].as_str().unwrap();
        let count = async |t: &Table, c: Cond| db.count(t, &Query::new().cond(c)).await.unwrap();
        for (text, n) in [
            ("ünï_1 100%", 1),
            ("1_1", 0),
            ("0%", 1),
            ("0%x", 0),
            ("A!B", 1),
            ("\\", 0),
        ] {
            // SQLite only ignores the case of the letters without accent.
            let text = if e == "sqlite" {
                text.replace("ünï", "")
            } else {
                text.into()
            };
            assert_eq!(
                count(&CHAT_FLOW, Cond::Like("name", text.clone())).await,
                n,
                "{e} {text}"
            );
        }
        // Comparisons are exact.
        for (v, n) in [("AGENTFLOW", 1), ("agentflow", 0), ("AGENTFLÖW", 0)] {
            assert_eq!(
                count(&CHAT_FLOW, Cond::Eq("type", v.into())).await,
                n,
                "{e} {v}"
            );
        }
        assert_eq!(
            count(&CHAT_FLOW, Cond::Eq("deployed", true.into())).await,
            1
        );
        assert_eq!(
            count(&CHAT_FLOW, Cond::Eq("deployed", false.into())).await,
            0
        );
        assert_eq!(count(&CHAT_FLOW, Cond::Ne("analytic", "x".into())).await, 1);
        assert_eq!(
            count(&CHAT_FLOW, Cond::Ne("type", "AGENTFLOW".into())).await,
            0
        );
        assert_eq!(count(&CHAT_FLOW, Cond::In("id", vec![])).await, 0);
        assert_eq!(
            count(&CHAT_FLOW, Cond::In("id", vec![id.into(), "x".into()])).await,
            1
        );
        assert_eq!(
            count(&CHAT_FLOW, Cond::Eq("id", "'; DROP TABLE x --".into())).await,
            0
        );

        // The same values again still count as a changed row.
        let same = obj(json!({"name": "B", "deployed": Value::Null}));
        for _ in 0..2 {
            let q = Query::new().eq("id", id);
            assert_eq!(
                db.update_where(&CHAT_FLOW, &q, same.clone()).await.unwrap(),
                1,
                "{e}"
            );
        }
        let r = db.get(&CHAT_FLOW, id).await.unwrap().unwrap();
        assert_eq!((&r["name"], &r["deployed"]), (&json!("B"), &Value::Null));
        assert_eq!(r["createdDate"], made, "{e}");
        assert_eq!(db.delete_where(&CHAT_FLOW, &Query::new()).await.unwrap(), 0);
        assert_eq!(db.delete(&CHAT_FLOW, id).await.unwrap(), 1);
        assert!(db.get(&CHAT_FLOW, id).await.unwrap().is_none());

        // Unique and composite keys.
        let member = |role: &str| obj(json!({"workspaceId": "w", "userId": "u", "roleId": role}));
        db.insert(&WORKSPACE_USER, member("a")).await.unwrap();
        assert!(
            db.insert(&WORKSPACE_USER, member("b")).await.is_err(),
            "{e}"
        );
        let text = "pdf\0text";
        let lead = obj(json!({"name": text, "chatflowid": "f", "chatId": "c"}));
        let r = db.insert(&LEAD, lead).await.unwrap();
        assert!(r["name"].as_str().unwrap().starts_with("pdf"), "{e}");
        let job = obj(
            json!({"triggerType": "SCHEDULE", "targetId": "f", "cronExpression": "* * * * *", "endDate": "", "nextRunAt": 1_735_689_600_000_i64}),
        );
        let r = db.insert(&SCHEDULE_RECORD, job).await.unwrap();
        assert_eq!(r["nextRunAt"], "2025-01-01T00:00:00.000Z", "{e}");
    }
}

#[tokio::test]
async fn order_is_the_same_everywhere() {
    for (engine, db) in every_engine().await {
        let e = engine.as_str();
        // Same date for all: the order of writing decides, even after a change.
        for (i, (no, end)) in [
            (10, None),
            (9, Some("2025-03-01")),
            (2, None),
            (10, Some("2025-01-01T00:00:00Z")),
        ]
        .into_iter()
        .enumerate()
        {
            db.insert(&LOGIN_ACTIVITY, obj(json!({"username": format!("u{i}"), "activityCode": no, "message": "m", "attemptedDateTime": "2025-01-01T00:00:00Z"}))).await.unwrap();
            db.insert(&SCHEDULE_RECORD, obj(json!({"targetId": format!("u{i}"), "triggerType": "t", "cronExpression": "", "endDate": end}))).await.unwrap();
        }
        let names = async |t: &Table, col: &str, q: Query| -> String {
            let rows = db.find(t, &q).await.unwrap();
            rows.iter()
                .map(|r| str_col(r, col))
                .collect::<Vec<_>>()
                .join(" ")
        };
        let q = Query::new;
        let a = &LOGIN_ACTIVITY;
        let change = obj(json!({"message": "changed"}));
        db.update_where(a, &q().eq("username", "u0"), change)
            .await
            .unwrap();
        assert_eq!(names(a, "username", q()).await, "u0 u1 u2 u3", "{e}");
        assert_eq!(
            names(a, "username", q().order("attemptedDateTime", true)).await,
            "u0 u1 u2 u3",
            "{e}"
        );
        assert_eq!(
            names(a, "username", q().order("activityCode", false)).await,
            "u2 u1 u0 u3",
            "{e}"
        );
        assert_eq!(
            names(
                a,
                "username",
                q().order("activityCode", true).page(Some(2), Some(2))
            )
            .await,
            "u1 u2",
            "{e}"
        );
        for name in ["b", "a-b", "É", "B_c", "ab", "a"] {
            let v = obj(json!({"name": name, "type": "static"}));
            db.insert(&VARIABLE, v).await.unwrap();
        }
        let v = names(&VARIABLE, "name", q().order("name", false)).await;
        assert_eq!(v, "B_c a a-b ab b É", "{e}");
        let s = &SCHEDULE_RECORD;
        assert_eq!(
            names(s, "targetId", q().order("endDate", false)).await,
            "u0 u2 u3 u1",
            "{e}"
        );
        assert_eq!(
            names(s, "targetId", q().order("endDate", true)).await,
            "u1 u3 u0 u2",
            "{e}"
        );
        let from = Cond::Gte("endDate", json!("2025-01-01T01:00:00+01:00"));
        let to = Cond::Lte("endDate", json!("2025-02-01"));
        assert_eq!(
            names(s, "targetId", q().cond(from).cond(to)).await,
            "u3",
            "{e}"
        );
        let by = db
            .count_by(a, "message", &q().cond(Cond::Gte("activityCode", json!(9))))
            .await
            .unwrap();
        assert_eq!((by["changed"], by["m"], by.len()), (1, 2, 2), "{e}");
    }
}

/// Rows larger than the memory that MySQL gives to a sort by default.
#[tokio::test]
async fn large_rows_are_sorted() {
    for (engine, db) in every_engine().await {
        let flow = "0123456789é".repeat(90_000);
        for i in 0..30 {
            let f = json!({"name": format!("{:02}", (i * 7) % 30), "flowData": flow, "type": "AGENTFLOW"});
            db.insert(&CHAT_FLOW, obj(f)).await.unwrap();
        }
        let q = Query::new().order("name", true);
        let r = db.find(&CHAT_FLOW, &q).await;
        let r = r.unwrap_or_else(|e| panic!("{engine}: {e}"));
        let names: Vec<&str> = r.iter().map(|r| str_col(r, "name")).collect();
        let want: Vec<String> = (0..30).rev().map(|i| format!("{i:02}")).collect();
        assert_eq!(names, want, "{engine}");
        assert!(r.iter().all(|r| str_col(r, "flowData").len() == flow.len()));
    }
}

#[tokio::test]
async fn a_copy_keeps_everything() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("database.sqlite");
    let source = Db::open_sqlite(&file).await.unwrap();
    for i in 0..450 {
        let m = json!({"role": "userMessage", "chatflowid": "f", "chatId": "c", "content": format!("m{i}"), "createdDate": "2025-01-01T00:00:00Z"});
        source.insert(&CHAT_MESSAGE, obj(m)).await.unwrap();
    }
    source.insert(&SKILL, obj(json!({"name": "s", "description": "d", "source": "x", "enabled": false, "dir_path": "p", "checksum": "c", "size_bytes": 5_000_000_000_i64}))).await.unwrap();
    source
        .insert(
            &LOGIN_SESSIONS,
            obj(json!({"sid": "s", "sess": {}, "expire": 1})),
        )
        .await
        .unwrap();
    let all = async |db: &Db, t: &Table| db.find(t, &Query::new()).await.unwrap();
    for (engine, target) in every_engine().await {
        let work = tempfile::tempdir().unwrap();
        let from = Db::open_source(&file.display().to_string(), work.path())
            .await
            .unwrap();
        let done = from.copy_to(&target).await.unwrap();
        assert!(done.contains(&("chat_message", 450)), "{engine}");
        for t in [&CHAT_MESSAGE, &SKILL] {
            assert_eq!(
                all(&target, t).await,
                all(&source, t).await,
                "{engine} {}",
                t.name
            );
        }
        assert!(all(&target, &LOGIN_SESSIONS).await.is_empty());
        let e = from.copy_to(&target).await.unwrap_err().to_string();
        assert!(
            e.contains("must be empty") && e.contains("chat_message"),
            "{e}"
        );
        // The way back, from a server to a file.
        let back = Db::open_memory().await.unwrap();
        target.copy_to(&back).await.unwrap();
        assert_eq!(
            all(&back, &CHAT_MESSAGE).await,
            all(&source, &CHAT_MESSAGE).await
        );
        from.pool.close().await;
    }
    let e = Db::open_source("nowhere.sqlite", dir.path())
        .await
        .err()
        .unwrap();
    assert!(e.to_string().contains("No database in nowhere.sqlite"));
}

/// Database of the original product on a server: types of its own, tables and columns missing.
#[tokio::test]
async fn an_original_database_is_only_read() {
    for url in servers() {
        let s = create(&url).await;
        let source = Db {
            pool: server::connect(&s).await.unwrap(),
            adopted: false,
        };
        let id = "0b7c4f0e-54a5-4f0c-9d65-1f1a7a0d2b11";
        let (uuid, now, q) = if s.postgres {
            ("uuid", "timestamp", '"')
        } else {
            ("varchar(36)", "datetime(6)", '`')
        };
        let sql = format!(
            "CREATE TABLE migrations (id int, \"timestamp\" bigint, name varchar(255));
             INSERT INTO migrations VALUES (1, 1776240000001, 'last');
             CREATE TABLE chat_flow (id {uuid} PRIMARY KEY, name varchar(255), \"flowData\" text, deployed bool, type text, \"createdDate\" {now}, \"updatedDate\" {now});
             INSERT INTO chat_flow VALUES ('{id}', 'Old', '{{}}', true, 'AGENTFLOW', '2024-05-06 07:08:09.123456', '2024-05-06 07:08:09');
             CREATE TABLE dataset_row (id {uuid} PRIMARY KEY, \"datasetId\" varchar(255), input text, output text, sequence_no int);
             INSERT INTO dataset_row VALUES ('{id}', 'd', 'i', NULL, 7);"
        );
        raw(&source, &sql.replace('"', &q.to_string())).await;
        let e = Db::open_server(&s).await.err().unwrap();
        assert!(matches!(e, DbError::Original), "{e}");
        assert!(source.pool.names("skill").await.unwrap().is_empty());

        let base = url.rsplit_once('/').unwrap().0;
        let from = format!("{base}/{}", s.name);
        let from = Db::open_source(&from, Path::new(".")).await.unwrap();
        let target = Db::open_memory().await.unwrap();
        from.copy_to(&target).await.unwrap();
        let f = target.get(&CHAT_FLOW, id).await.unwrap().unwrap();
        assert_eq!((&f["name"], &f["deployed"]), (&json!("Old"), &json!(true)));
        assert_eq!(f["createdDate"], "2024-05-06T07:08:09.123Z");
        let r = target.get(&DATASET_ROW, id).await.unwrap().unwrap();
        assert_eq!(r["sequenceNo"], 7);

        raw(&source, "UPDATE migrations SET timestamp = 1").await;
        let e = Db::open_source(&format!("{base}/{}", s.name), Path::new(".")).await;
        assert!(matches!(e.err().unwrap(), DbError::TooOld));
    }
}

#[tokio::test]
async fn a_refused_connection_is_explained() {
    // Nobody listens on this port: it was just freed.
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    drop(l);
    for postgres in [true, false] {
        let mut s = DatabaseServer {
            postgres,
            host: "127.0.0.1".into(),
            port,
            user: "ada".into(),
            password: Secret::new("very-secret"),
            name: "flows".into(),
            tls: DatabaseTls::IfOffered,
        };
        let e = Db::open_server(&s).await.err().unwrap().to_string();
        assert!(e.contains(&format!("at 127.0.0.1:{port}")), "{e}");
        assert!(!e.contains("very-secret"));
        s.tls = DatabaseTls::Authority {
            pem: "not base64".into(),
            verify: true,
        };
        let e = Db::open_server(&s).await.err().unwrap().to_string();
        assert!(e.contains("DATABASE_SSL_KEY_BASE64"), "{e}");
    }
    for url in servers() {
        let s = DatabaseServer {
            password: Secret::new("very-secret"),
            user: "nobody".into(),
            ..create(&url).await
        };
        let e = Db::open_server(&s).await.err().unwrap().to_string();
        assert!(e.contains(&s.host) && !e.contains("very-secret"), "{e}");
        assert!(!e.contains("UTF-8"), "{e}");
    }
    let e = Db::open_source("postgres://ada:very-secret@", Path::new(".")).await;
    assert!(!e.err().unwrap().to_string().contains("very-secret"));
}

/// `VIBEFLOW_TEST_CA`: authority (PEM file) that signed the certificate of the servers for the name
/// `localhost`.
#[tokio::test]
async fn encrypted_connections() {
    let Ok(ca) = std::env::var("VIBEFLOW_TEST_CA") else {
        return;
    };
    let encoded = |pem: &[u8]| base64::engine::general_purpose::STANDARD.encode(pem);
    let ca = encoded(&std::fs::read(ca).unwrap());
    let authority = |verify| DatabaseTls::Authority {
        pem: ca.clone(),
        verify,
    };
    for url in servers() {
        let s = create(&url).await;
        let open = async |host: &str, tls: DatabaseTls| {
            let s = DatabaseServer {
                host: host.into(),
                tls,
                ..s.clone()
            };
            let db = Db::open_server(&s).await.map_err(|e| e.to_string())?;
            let sql = if s.postgres {
                "SELECT CASE WHEN ssl THEN 'yes' ELSE '' END FROM pg_stat_ssl WHERE pid = pg_backend_pid()"
            } else {
                "SELECT CAST(variable_value AS CHAR) FROM performance_schema.session_status WHERE variable_name = 'Ssl_cipher'"
            };
            let sql = if url.starts_with("mariadb") {
                "SELECT CAST(variable_value AS CHAR) FROM information_schema.session_status WHERE variable_name = 'Ssl_cipher'"
            } else {
                sql
            };
            let r = db
                .pool
                .texts(sql, &[], 1)
                .await
                .map_err(|e| e.to_string())?;
            let encrypted = r[0][0].as_deref().is_some_and(|c| !c.is_empty());
            Ok::<bool, String>(encrypted)
        };
        assert_eq!(open("localhost", authority(true)).await, Ok(true), "{url}");
        assert_eq!(open("127.0.0.1", authority(false)).await, Ok(true));
        assert_eq!(open("127.0.0.1", DatabaseTls::IfOffered).await, Ok(true));
        // Another name than the one of the certificate, then an unknown authority.
        let e = open("127.0.0.1", authority(true)).await.unwrap_err();
        assert!(e.to_lowercase().contains("certificate"), "{e}");
        let e = open("localhost", DatabaseTls::Public).await.unwrap_err();
        assert!(e.to_lowercase().contains("certificate"), "{e}");
    }
}
