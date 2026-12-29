//! Locks, counters and small values shared by the processes.

use crate::{Queue, Result, new_id};
use serde_json::Value;
use std::sync::Arc;
use std::time::Duration;

/// Lock held by this process. It is released when it is dropped, or when the process stops.
pub struct Lock {
    queue: Arc<Queue>,
    name: String,
    token: String,
    held: bool,
}

impl Lock {
    pub async fn release(mut self) {
        self.held = false;
        if let Err(e) = self
            .queue
            .unlock(&self.queue.id, &self.name, &self.token)
            .await
        {
            tracing::warn!("lock {} not released: {e}", self.name);
        }
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        if !self.held {
            return;
        }
        let (q, name, token) = (self.queue.clone(), self.name.clone(), self.token.clone());
        if let Ok(rt) = tokio::runtime::Handle::try_current() {
            rt.spawn(async move {
                if let Err(e) = q.unlock(&q.id, &name, &token).await {
                    tracing::warn!("lock {name} not released: {e}");
                }
            });
        }
    }
}

impl Queue {
    /// Takes a lock when it is free. `note` can be read by the other processes.
    pub async fn try_lock(self: &Arc<Self>, name: &str, note: &str) -> Result<Option<Lock>> {
        let token = new_id();
        let held = format!("{token}|{name}");
        let mine = self.key(format!("held:{}", self.id));
        // Written first: a lock is never taken without a trace of its owner.
        self.run::<i64>(redis::cmd("SADD").arg(&mine).arg(&held))
            .await?;
        let mut c = redis::cmd("SET");
        c.arg(self.key(format!("lock:{name}")))
            .arg(format!("{token}|{note}"))
            .arg("NX");
        let taken = self.run::<Option<String>>(&c).await;
        if !matches!(taken, Ok(Some(_))) {
            // Also when the answer has been lost: the lock may have been taken.
            self.unlock(&self.id, name, &token).await?;
            taken?;
            return Ok(None);
        }
        Ok(Some(Lock {
            queue: self.clone(),
            name: name.into(),
            token,
            held: true,
        }))
    }

    /// Waits for a lock.
    pub async fn lock(self: &Arc<Self>, name: &str) -> Result<Lock> {
        let mut wait = 10;
        loop {
            if let Some(l) = self.try_lock(name, "").await? {
                return Ok(l);
            }
            tokio::time::sleep(Duration::from_millis(wait)).await;
            wait = (wait * 2).min(250);
        }
    }

    /// Note of the owner of a lock.
    pub async fn holder(&self, name: &str) -> Result<Option<String>> {
        let mut c = redis::cmd("GET");
        c.arg(self.key(format!("lock:{name}")));
        let v = self.run::<Option<String>>(&c).await?;
        Ok(v.and_then(|v| v.split_once('|').map(|(_, n)| n.to_string())))
    }

    /// Which of these locks are held, by any process.
    pub async fn held(&self, names: &[String]) -> Result<Vec<bool>> {
        if names.is_empty() {
            return Ok(vec![]);
        }
        let mut c = redis::cmd("MGET");
        for n in names {
            c.arg(self.key(format!("lock:{n}")));
        }
        let v = self.run::<Vec<Option<String>>>(&c).await?;
        Ok(v.into_iter().map(|v| v.is_some()).collect())
    }

    /// Whether every process has the same value. One that is alone imposes its own.
    pub async fn agree(&self, name: &str, value: &str) -> Result<bool> {
        let key = self.key(format!("same:{name}"));
        let mut c = redis::cmd("SET");
        c.arg(&key).arg(value);
        if !self.alone().await? {
            c.arg("NX");
        }
        self.run::<Option<String>>(&c).await?;
        let v = self
            .run::<Option<String>>(redis::cmd("GET").arg(&key))
            .await?;
        Ok(v.as_deref() == Some(value))
    }

    /// Only the process that holds a lock, or the one that closes it, comes here.
    pub(crate) async fn unlock(&self, member: &str, name: &str, token: &str) -> Result<()> {
        let key = self.key(format!("lock:{name}"));
        let v = self
            .run::<Option<String>>(redis::cmd("GET").arg(&key))
            .await?;
        let mut p = redis::pipe();
        if v.is_some_and(|v| v.split_once('|').is_some_and(|(t, _)| t == token)) {
            p.cmd("DEL").arg(&key).ignore();
        }
        p.cmd("SREM")
            .arg(self.key(format!("held:{member}")))
            .arg(format!("{token}|{name}"))
            .ignore();
        self.all::<()>(&p).await
    }

    /// `true` for the first process that asks, until the end of `ttl`.
    pub async fn once(&self, name: &str, ttl: Duration) -> Result<bool> {
        let mut c = redis::cmd("SET");
        c.arg(self.key(format!("once:{name}")))
            .arg(&self.id)
            .arg("NX")
            .arg("PX")
            .arg(ttl.as_millis() as u64);
        Ok(self.run::<Option<String>>(&c).await?.is_some())
    }

    /// Counts one more `name` in a fixed window: total, and time left before the next window.
    pub async fn hit(&self, name: &str, window: Duration) -> Result<(u64, Duration)> {
        let key = self.key(name);
        let mut p = redis::pipe();
        p.atomic();
        p.cmd("SET")
            .arg(&key)
            .arg(0)
            .arg("NX")
            .arg("PX")
            .arg(window.as_millis().max(1) as u64)
            .ignore();
        p.cmd("INCR").arg(&key);
        p.cmd("PTTL").arg(&key);
        let (n, left): (u64, i64) = self.all(&p).await?;
        Ok((n, Duration::from_millis(left.max(0) as u64)))
    }

    pub async fn count(&self, name: &str) -> Result<u64> {
        let v = self
            .run::<Option<u64>>(redis::cmd("GET").arg(self.key(name)))
            .await?;
        Ok(v.unwrap_or(0))
    }

    pub async fn forget(&self, name: &str) -> Result<()> {
        self.run::<i64>(redis::cmd("DEL").arg(self.key(name)))
            .await
            .map(|_| ())
    }

    pub async fn put(&self, name: &str, value: &str, ttl: Duration) -> Result<()> {
        let mut c = redis::cmd("SET");
        c.arg(self.key(name))
            .arg(value)
            .arg("PX")
            .arg(ttl.as_millis() as u64);
        self.run(&c).await
    }

    pub async fn peek(&self, name: &str) -> Result<Option<String>> {
        self.run(redis::cmd("GET").arg(self.key(name))).await
    }

    /// Reads a value and removes it: only one process receives it.
    pub async fn take(&self, name: &str) -> Result<Option<String>> {
        let key = self.key(name);
        let mut p = redis::pipe();
        p.atomic();
        p.cmd("GET").arg(&key);
        p.cmd("DEL").arg(&key).ignore();
        let (v,): (Option<String>,) = self.all(&p).await?;
        Ok(v)
    }

    // -------------------------------------------------------------- owned things

    /// Something in the database that must be closed if this process stops suddenly.
    pub async fn own(&self, kind: &str, id: &str) -> Result<()> {
        let mut c = redis::cmd("SADD");
        c.arg(self.key(format!("owned:{}", self.id)))
            .arg(format!("{kind}|{id}"));
        self.run::<i64>(&c).await.map(|_| ())
    }

    pub async fn disown(&self, kind: &str, id: &str) -> Result<()> {
        let mut c = redis::cmd("SREM");
        c.arg(self.key(format!("owned:{}", self.id)))
            .arg(format!("{kind}|{id}"));
        self.run::<i64>(&c).await.map(|_| ())
    }

    // -------------------------------------------------------------- small tables

    pub async fn table_set(&self, table: &str, field: &str, v: &str, ttl: Duration) -> Result<()> {
        let key = self.key(table);
        let mut p = redis::pipe();
        p.atomic();
        p.cmd("HSET").arg(&key).arg(field).arg(v).ignore();
        p.cmd("PEXPIRE")
            .arg(&key)
            .arg(ttl.as_millis() as u64)
            .ignore();
        self.all::<()>(&p).await
    }

    pub async fn table_remove(&self, table: &str, field: &str) -> Result<()> {
        self.run::<i64>(redis::cmd("HDEL").arg(self.key(table)).arg(field))
            .await
            .map(|_| ())
    }

    pub async fn table(&self, table: &str) -> Result<Vec<(String, String)>> {
        let mut c = redis::cmd("HGETALL");
        c.arg(self.key(table));
        self.run(&c).await
    }

    // -------------------------------------------------------------- journals

    /// Adds lines to a journal that any process can read again from its beginning.
    pub async fn journal_add(&self, name: &str, lines: &Value, ttl: Duration) -> Result<()> {
        let key = self.key(format!("journal:{name}"));
        let mut p = redis::pipe();
        p.atomic();
        p.cmd("XADD")
            .arg(&key)
            .arg("MAXLEN")
            .arg("~")
            .arg(self.cfg.events_max)
            .arg("*")
            .arg("d")
            .arg(lines.to_string())
            .ignore();
        p.cmd("PEXPIRE")
            .arg(&key)
            .arg(ttl.as_millis() as u64)
            .ignore();
        self.all::<()>(&p).await
    }

    /// Lines after `last` (empty: from the beginning), and the new `last`.
    pub async fn journal_read(&self, name: &str, last: &mut String) -> Result<Vec<Value>> {
        let from = match last.is_empty() {
            true => "-".to_string(),
            false => format!("({last}"),
        };
        let mut c = redis::cmd("XRANGE");
        c.arg(self.key(format!("journal:{name}")))
            .arg(from)
            .arg("+");
        let rows = self.run::<Vec<(String, Vec<String>)>>(&c).await?;
        let mut out = vec![];
        for (id, fields) in rows {
            *last = id;
            out.extend(fields.get(1).and_then(|v| serde_json::from_str(v).ok()));
        }
        Ok(out)
    }
}
