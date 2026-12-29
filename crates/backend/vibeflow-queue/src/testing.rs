//! Small server that speaks the protocol of Redis (RESP2), for the tests: only the commands of
//! this crate, without persistence. It never replaces a real Redis.
//!
//! With `VIBEFLOW_TEST_REDIS=127.0.0.1:6379` it only passes the bytes on to that real server, and
//! can still cut the connections. Each test has its own numbered database, **emptied first**: use a
//! server started for the tests, with `--databases 16384`.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::net::SocketAddr;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Notify, mpsc};
use tokio_util::sync::CancellationToken;

enum Data {
    Text(String),
    List(VecDeque<String>),
    Set(HashSet<String>),
    Hash(BTreeMap<String, String>),
    Stream(VecDeque<(u64, String)>, u64),
}

#[derive(Default)]
struct Db {
    keys: HashMap<String, (Data, Option<Instant>)>,
    channels: HashMap<String, HashMap<u64, mpsc::UnboundedSender<String>>>,
}

struct Shared {
    db: Mutex<Db>,
    pushed: Notify,
    password: Option<String>,
}

pub struct SmallRedis {
    pub addr: SocketAddr,
    shared: Arc<Shared>,
    connections: Mutex<CancellationToken>,
    stop: CancellationToken,
    /// Address and number of the database, when a real server answers.
    real: Option<(String, u32)>,
}

/// A number that no other test uses, even in another program running at the same time.
fn free_database() -> u32 {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    std::process::id() % 63 * 256 + NEXT.fetch_add(1, Ordering::Relaxed) % 256
}

fn text(s: &str) -> String {
    format!("${}\r\n{s}\r\n", s.len())
}
fn int(n: impl std::fmt::Display) -> String {
    format!(":{n}\r\n")
}
fn array(v: impl IntoIterator<Item = String>) -> String {
    let v: Vec<String> = v.into_iter().collect();
    format!("*{}\r\n{}", v.len(), v.concat())
}
const NIL: &str = "$-1\r\n";
const OK: &str = "+OK\r\n";

impl SmallRedis {
    pub async fn start() -> Arc<Self> {
        let real = std::env::var("VIBEFLOW_TEST_REDIS").ok();
        let s = Self::open("127.0.0.1:0", None, real.map(|a| (a, free_database()))).await;
        if s.real.is_some() {
            let _: () = s.ask(&redis::cmd("FLUSHDB"));
        }
        s
    }

    pub async fn start_with(addr: &str, password: Option<&str>) -> Arc<Self> {
        Self::open(addr, password, None).await
    }

    async fn open(addr: &str, password: Option<&str>, real: Option<(String, u32)>) -> Arc<Self> {
        let l = TcpListener::bind(addr).await.expect("port of the server");
        let s = Arc::new(Self {
            addr: l.local_addr().expect("address"),
            shared: Arc::new(Shared {
                db: Mutex::default(),
                pushed: Notify::new(),
                password: password.map(String::from),
            }),
            connections: Mutex::new(CancellationToken::new()),
            stop: CancellationToken::new(),
            real,
        });
        let me = s.clone();
        tokio::spawn(async move {
            let mut n = 0;
            loop {
                let c = tokio::select! {
                    () = me.stop.cancelled() => return,
                    c = l.accept() => c,
                };
                let Ok((c, _)) = c else { continue };
                n += 1;
                let cut = me.connections.lock().expect("lock").clone();
                match &me.real {
                    Some((addr, _)) => tokio::spawn(pass_on(c, addr.clone(), cut)),
                    None => tokio::spawn(serve(me.shared.clone(), c, n, cut)),
                };
            }
        });
        s
    }

    pub fn url(&self) -> String {
        match self.real {
            Some((_, db)) => format!("redis://{}/{db}", self.addr),
            None => format!("redis://{}", self.addr),
        }
    }

    /// Asks the real server directly.
    fn ask<T: redis::FromRedisValue>(&self, c: &redis::Cmd) -> T {
        let (addr, db) = self.real.as_ref().expect("real server");
        let client = redis::Client::open(format!("redis://{addr}/{db}")).expect("address");
        let mut con = client.get_connection().expect("real server");
        c.query(&mut con).expect("answer")
    }

    /// Closes every connection; the data stays.
    pub fn cut(&self) {
        let mut c = self.connections.lock().expect("lock");
        std::mem::take(&mut *c).cancel();
    }

    pub fn stop(&self) {
        self.stop.cancel();
        self.cut();
    }

    pub fn keys(&self) -> Vec<String> {
        if self.real.is_some() {
            return self.ask(redis::cmd("KEYS").arg("*"));
        }
        let mut db = self.shared.db();
        db.expire();
        let mut k: Vec<String> = db.keys.keys().cloned().collect();
        k.sort();
        k
    }
}

impl Shared {
    fn db(&self) -> MutexGuard<'_, Db> {
        self.db.lock().unwrap_or_else(|p| p.into_inner())
    }
}

async fn pass_on(mut c: TcpStream, addr: String, cut: CancellationToken) {
    if let Ok(mut real) = TcpStream::connect(addr).await {
        tokio::select! {
            () = cut.cancelled() => {}
            _ = tokio::io::copy_bidirectional(&mut c, &mut real) => {}
        }
    }
}

async fn command(r: &mut BufReader<tokio::net::tcp::OwnedReadHalf>) -> Option<Vec<String>> {
    let mut line = String::new();
    if r.read_line(&mut line).await.ok()? == 0 {
        return None;
    }
    let n: usize = line.trim().strip_prefix('*')?.parse().ok()?;
    let mut out = vec![];
    for _ in 0..n {
        line.clear();
        r.read_line(&mut line).await.ok()?;
        let len: usize = line.trim().strip_prefix('$')?.parse().ok()?;
        let mut b = vec![0; len + 2];
        r.read_exact(&mut b).await.ok()?;
        b.truncate(len);
        out.push(String::from_utf8(b).ok()?);
    }
    Some(out)
}

async fn serve(s: Arc<Shared>, c: TcpStream, n: u64, cut: CancellationToken) {
    let _ = c.set_nodelay(true);
    let (r, mut w) = c.into_split();
    let mut r = BufReader::new(r);
    let (tx, mut rx) = mpsc::unbounded_channel::<String>();
    let write = async {
        while let Some(m) = rx.recv().await {
            if w.write_all(m.as_bytes()).await.is_err() {
                return;
            }
        }
    };
    let read = async {
        let mut allowed = s.password.is_none();
        let mut queued: Option<Vec<Vec<String>>> = None;
        let mut subscribed = false;
        while let Some(c) = command(&mut r).await {
            let name = c.first().map(|c| c.to_uppercase()).unwrap_or_default();
            let a: Vec<&str> = c.iter().skip(1).map(String::as_str).collect();
            let out = match name.as_str() {
                "AUTH" => {
                    allowed = a.last().copied() == s.password.as_deref();
                    match allowed {
                        true => OK.into(),
                        false => "-WRONGPASS invalid password\r\n".into(),
                    }
                }
                _ if !allowed => "-NOAUTH Authentication required.\r\n".into(),
                "MULTI" => {
                    queued = Some(vec![]);
                    OK.into()
                }
                "EXEC" => {
                    let mut db = s.db();
                    let all = queued.take().unwrap_or_default();
                    let out: Vec<String> = all.iter().map(|c| db.run(c)).collect();
                    drop(db);
                    s.pushed.notify_waiters();
                    array(out)
                }
                _ if queued.is_some() => {
                    queued.iter_mut().for_each(|q| q.push(c.clone()));
                    "+QUEUED\r\n".into()
                }
                "PING" if subscribed => array([text("pong"), text("")]),
                "SUBSCRIBE" => {
                    subscribed = true;
                    let mut db = s.db();
                    let mut out = String::new();
                    for (i, ch) in a.iter().enumerate() {
                        let subs = db.channels.entry(ch.to_string()).or_default();
                        subs.insert(n, tx.clone());
                        out += &array([text("subscribe"), text(ch), int(i + 1)]);
                    }
                    out
                }
                "BLMOVE" => {
                    let secs: f64 = a[4].parse().unwrap_or(1.0);
                    let end = tokio::time::Instant::now() + Duration::from_secs_f64(secs);
                    loop {
                        let pushed = s.pushed.notified();
                        tokio::pin!(pushed);
                        pushed.as_mut().enable();
                        let moved = s.db().move_one(a[0], a[1]);
                        if let Some(v) = moved {
                            break text(&v);
                        }
                        if tokio::time::timeout_at(end, pushed).await.is_err() {
                            break NIL.into();
                        }
                    }
                }
                _ => {
                    let out = s.db().run(&c);
                    if name.ends_with("PUSH") {
                        s.pushed.notify_waiters();
                    }
                    out
                }
            };
            if tx.send(out).is_err() {
                return;
            }
        }
    };
    tokio::select! {
        () = cut.cancelled() => {}
        () = read => {}
        () = write => {}
    }
    for c in s.db().channels.values_mut() {
        c.remove(&n);
    }
}

fn range(len: usize, a: &str, b: &str) -> std::ops::Range<usize> {
    let at = |t: &str| {
        let i: i64 = t.parse().unwrap_or(0);
        if i < 0 { len as i64 + i } else { i }
    };
    let (from, to) = (at(a).max(0), (at(b) + 1).clamp(0, len as i64));
    from.min(to) as usize..to as usize
}

macro_rules! kind {
    ($name:ident, $variant:ident, $t:ty) => {
        fn $name(&mut self, k: &str) -> &mut $t {
            let new = || (Data::$variant(Default::default()), None);
            match &mut self.keys.entry(k.into()).or_insert_with(new).0 {
                Data::$variant(v) => v,
                _ => panic!("another type of value is in {k}"),
            }
        }
    };
}

impl Db {
    kind!(text_of, Text, String);
    kind!(list, List, VecDeque<String>);
    kind!(set, Set, HashSet<String>);
    kind!(hash, Hash, BTreeMap<String, String>);

    fn expire(&mut self) {
        let now = Instant::now();
        self.keys.retain(|_, (d, end)| {
            let empty = match d {
                Data::List(l) => l.is_empty(),
                Data::Set(l) => l.is_empty(),
                Data::Hash(l) => l.is_empty(),
                _ => false,
            };
            !empty && end.is_none_or(|e| e > now)
        });
    }

    fn move_one(&mut self, from: &str, to: &str) -> Option<String> {
        self.expire();
        let v = self.list(from).pop_back()?;
        self.list(to).push_front(v.clone());
        Some(v)
    }

    fn run(&mut self, c: &[String]) -> String {
        self.expire();
        let name = c[0].to_uppercase();
        let a: Vec<&str> = c.iter().skip(1).map(String::as_str).collect();
        let has = |o: &str| a.iter().position(|x| x.eq_ignore_ascii_case(o));
        let opt = |v: Option<String>| v.map_or(NIL.to_string(), |v| text(&v));
        let k = a.first().copied().unwrap_or("");
        match name.as_str() {
            "PING" => "+PONG\r\n".into(),
            "CLIENT" | "SELECT" => OK.into(),
            "SET" => {
                if has("NX").is_some_and(|i| i > 1) && self.keys.contains_key(k) {
                    return NIL.into();
                }
                let ms = has("PX").filter(|i| *i > 1);
                let ms = ms.and_then(|i| a[i + 1].parse().ok());
                let end = ms.map(|ms| Instant::now() + Duration::from_millis(ms));
                self.keys.insert(k.into(), (Data::Text(a[1].into()), end));
                OK.into()
            }
            "GET" => match self.keys.contains_key(k) {
                true => text(&self.text_of(k).clone()),
                false => NIL.into(),
            },
            "MGET" => {
                let mut out = vec![];
                for k in &a {
                    out.push(match self.keys.contains_key(*k) {
                        true => text(&self.text_of(k).clone()),
                        false => NIL.into(),
                    });
                }
                array(out)
            }
            "DEL" => int(a.iter().filter(|k| self.keys.remove(**k).is_some()).count()),
            "EXISTS" => int(i32::from(self.keys.contains_key(k))),
            "INCR" => {
                let v = self.text_of(k);
                let n = v.parse::<i64>().unwrap_or(0) + 1;
                *v = n.to_string();
                int(n)
            }
            "PTTL" => match self.keys.get(k) {
                None => int(-2),
                Some((_, None)) => int(-1),
                Some((_, Some(e))) => int(e.saturating_duration_since(Instant::now()).as_millis()),
            },
            "EXPIRE" | "PEXPIRE" => {
                let n: u64 = a[1].parse().unwrap_or(0);
                let d = match name.as_str() {
                    "EXPIRE" => Duration::from_secs(n),
                    _ => Duration::from_millis(n),
                };
                match self.keys.get_mut(k) {
                    Some(v) => {
                        v.1 = Some(Instant::now() + d);
                        int(1)
                    }
                    None => int(0),
                }
            }
            "HSET" => {
                let h = self.hash(k);
                let mut n = 0;
                for p in a[1..].chunks(2) {
                    n += i32::from(h.insert(p[0].into(), p[1].into()).is_none());
                }
                int(n)
            }
            "HSETNX" => {
                let h = self.hash(k);
                let new = !h.contains_key(a[1]);
                if new {
                    h.insert(a[1].into(), a[2].into());
                }
                int(i32::from(new))
            }
            "HGET" => opt(self.hash(k).get(a[1]).cloned()),
            "HGETALL" => array(self.hash(k).iter().flat_map(|(k, v)| [text(k), text(v)])),
            "HDEL" => int(i32::from(self.hash(k).remove(a[1]).is_some())),
            "SADD" => int(i32::from(self.set(k).insert(a[1].into()))),
            "SREM" => int(i32::from(self.set(k).remove(a[1]))),
            "SMEMBERS" => array(self.set(k).iter().map(|v| text(v))),
            "LPUSH" => {
                self.list(k).push_front(a[1].into());
                int(self.list(k).len())
            }
            "RPUSH" => {
                self.list(k).push_back(a[1].into());
                int(self.list(k).len())
            }
            "LLEN" => int(self.list(k).len()),
            "LINDEX" => {
                let l = self.list(k);
                let r = range(l.len(), a[1], a[1]);
                opt(l.range(r).next().cloned())
            }
            "LRANGE" => {
                let l = self.list(k);
                let r = range(l.len(), a[1], a[2]);
                array(l.range(r).map(|v| text(v)))
            }
            "LREM" => {
                let l = self.list(k);
                let before = l.len();
                if a[1] == "0" {
                    l.retain(|v| v != a[2]);
                } else if let Some(i) = l.iter().rposition(|v| v == a[2]) {
                    l.remove(i);
                }
                int(before - l.len())
            }
            "XADD" => {
                let max: usize = a[3].parse().unwrap_or(usize::MAX);
                let new = || (Data::Stream(VecDeque::new(), 0), None);
                let v = self.keys.entry(k.into()).or_insert_with(new);
                let Data::Stream(s, last) = &mut v.0 else {
                    return "-WRONGTYPE\r\n".into();
                };
                *last += 1;
                s.push_back((*last, a[6].into()));
                while s.len() > max {
                    s.pop_front();
                }
                text(&format!("{last}-0"))
            }
            "XRANGE" => {
                let after = a[1].strip_prefix('(').and_then(|t| t.split('-').next());
                let after: u64 = after.and_then(|t| t.parse().ok()).unwrap_or(0);
                match self.keys.get(k) {
                    Some((Data::Stream(s, _), _)) => {
                        array(s.iter().filter(|e| e.0 > after).map(|(id, v)| {
                            array([text(&format!("{id}-0")), array([text("d"), text(v)])])
                        }))
                    }
                    _ => array([]),
                }
            }
            "PUBLISH" => {
                let m = array([text("message"), text(k), text(a[1])]);
                let to = self.channels.get(k);
                int(to.map_or(0, |c| {
                    c.values().filter(|tx| tx.send(m.clone()).is_ok()).count()
                }))
            }
            _ => format!("-ERR unknown command '{name}'\r\n"),
        }
    }
}
