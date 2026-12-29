use crate::testing::SmallRedis;
use crate::*;
use futures::FutureExt;
use futures::future::BoxFuture;
use std::collections::HashMap as Map;
use std::sync::atomic::AtomicUsize;
use vibeflow_config::AppConfig;

fn settings(url: &str, more: &[(&str, &str)]) -> QueueConfig {
    let vars: Map<String, String> = [("MODE", "queue"), ("REDIS_URL", url), ("QUEUE_NAME", "t")]
        .iter()
        .chain(more)
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    AppConfig::from_source(&vars).unwrap().queue.unwrap()
}

async fn member(r: &SmallRedis, role: &str) -> Arc<Queue> {
    let c = settings(&r.url(), &[]);
    Queue::connect(&c, role).await.unwrap().0
}

static START: std::sync::LazyLock<Instant> = std::sync::LazyLock::new(Instant::now);

/// `echo` sends two events and gives its content back; `slow` waits to be cancelled.
#[derive(Default)]
struct Echo(AtomicUsize);

struct Shared(Arc<Echo>);

impl Handler for Shared {
    fn run(&self, job: Job) -> BoxFuture<'static, std::result::Result<Value, Value>> {
        self.0.0.fetch_add(1, Ordering::SeqCst);
        async move {
            match job.kind.as_str() {
                "echo" => {
                    job.events.emit(json!("one"));
                    job.events.emit(json!("two"));
                    Ok(job.data)
                }
                "slow" => {
                    job.events.emit(json!("started"));
                    job.cancel.cancelled().await;
                    Err(json!({"status": 499, "message": "Aborted"}))
                }
                "clock" => {
                    for _ in 0..300 {
                        job.events.emit(json!(START.elapsed().as_micros() as u64));
                        tokio::time::sleep(Duration::from_millis(2)).await;
                    }
                    Ok(json!(null))
                }
                "panic" => panic!("wanted by the test"),
                _ => Err(json!({"status": 400, "message": "refused"})),
            }
        }
        .boxed()
    }
}

struct Worker {
    q: Arc<Queue>,
    done: Arc<Echo>,
    stop: CancellationToken,
    task: tokio::task::JoinHandle<()>,
}

async fn worker(q: Arc<Queue>) -> Worker {
    let (done, stop) = (Arc::new(Echo::default()), CancellationToken::new());
    let h = Arc::new(Shared(done.clone()));
    let patience = Duration::from_millis(300);
    let w = q
        .clone()
        .work(QueueName::Prediction, h, stop.clone(), patience);
    let task = tokio::spawn(w);
    Worker {
        q,
        done,
        stop,
        task,
    }
}

fn job(kind: &str, data: Value) -> NewJob {
    NewJob {
        id: None,
        queue: QueueName::Prediction,
        kind: kind.into(),
        label: "Flow".into(),
        workspace: "w".into(),
        data,
    }
}

async fn call(q: &Queue, kind: &str, data: Value) -> std::result::Result<Value, Value> {
    let c = CancellationToken::new();
    let r = q.call(job(kind, data), &c, &|_| {});
    let r = tokio::time::timeout(Duration::from_secs(20), r).await;
    r.expect("no answer").unwrap()
}

#[tokio::test]
async fn jobs_events_and_errors() {
    let r = SmallRedis::start().await;
    let (a, b) = (member(&r, "server").await, member(&r, "server").await);
    let w = worker(member(&r, "worker").await).await;
    let seen = Mutex::new(vec![]);
    let c = CancellationToken::new();
    let on = |e| seen.lock().unwrap().push(e);
    let client = redis::Client::open(r.url()).unwrap();
    let mut others = client.get_async_pubsub().await.unwrap();
    let place = b.key(format!("to:{}", b.id));
    others.subscribe(&[place, b.key("all")]).await.unwrap();
    let out = a.call(job("echo", json!({"é": [1]})), &c, &on).await;
    assert_eq!(out.unwrap(), Ok(json!({"é": [1]})));
    assert_eq!(*seen.lock().unwrap(), [json!("one"), json!("two")]);
    // T-SSE-05: nothing goes to the other server.
    let mut others = others.into_on_message();
    let wait = tokio::time::timeout(Duration::from_millis(300), others.next());
    assert!(wait.await.is_err());
    assert_eq!(call(&b, "bad", json!(1)).await.unwrap_err()["status"], 400);
    let e = call(&b, "panic", json!(1)).await.unwrap_err();
    assert_eq!(e["status"], 500);
    let o = a.overview(10).await.unwrap();
    assert_eq!(o["queues"][0]["finished"], 3);
    assert_eq!(o["members"].as_array().unwrap().len(), 3);
    assert!(!o.to_string().contains('é'), "{o}");
    // The contents and the results are not kept.
    let keys = r.keys();
    let left = |k: &str| keys.iter().any(|x| x.contains(k));
    assert!(!left(":data:") && !left(":result:"), "{keys:?}");
    w.stop.cancel();
    w.task.await.unwrap();
    w.q.leave().await;
    assert_eq!(a.alive().await.unwrap().len(), 2);
}

/// CA-SSE-3, without the network and the time of the real Redis.
#[tokio::test]
async fn events_arrive_in_less_than_a_tenth_of_a_second() {
    let r = SmallRedis::start().await;
    let a = member(&r, "server").await;
    worker(member(&r, "worker").await).await;
    let took = Mutex::new(vec![]);
    let on = |e: Value| {
        let now = START.elapsed().as_micros() as u64;
        took.lock().unwrap().push(now - e.as_u64().unwrap());
    };
    let c = CancellationToken::new();
    a.call(job("clock", json!(1)), &c, &on)
        .await
        .unwrap()
        .unwrap();
    let mut t = took.into_inner().unwrap();
    assert_eq!(t.len(), 300);
    t.sort();
    println!("p50 {} us, p95 {} us", t[150], t[285]);
    assert!(t[285] < 100_000, "{} us", t[285]);
}

/// T-Q-01.
#[tokio::test]
async fn a_hundred_jobs_for_two_workers() {
    let r = SmallRedis::start().await;
    let a = member(&r, "server").await;
    let one = worker(member(&r, "worker").await).await;
    let two = worker(member(&r, "worker").await).await;
    let all = (0..100).map(|i| {
        let a = a.clone();
        async move { call(&a, "echo", json!(i)).await }
    });
    let out = futures::future::join_all(all).await;
    for (i, r) in out.into_iter().enumerate() {
        assert_eq!(r, Ok(json!(i)));
    }
    let (n, m) = (
        one.done.0.load(Ordering::SeqCst),
        two.done.0.load(Ordering::SeqCst),
    );
    assert_eq!(n + m, 100, "{n} {m}");
    assert!(n > 0 && m > 0, "{n} {m}");
}

/// CA-Q-4.
#[tokio::test]
async fn cancelled_before_and_during() {
    let r = SmallRedis::start().await;
    let a = member(&r, "server").await;
    let cancel = CancellationToken::new();
    // Nobody works: the job is removed from the list.
    let early = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(50)).await;
        early.cancel();
    });
    let r1 = a.call(job("echo", json!(1)), &cancel, &|_| {}).await;
    assert_eq!(r1.unwrap().unwrap_err()["status"], 499);
    let (w, other) = (
        worker(member(&r, "worker").await).await,
        worker(member(&r, "worker").await).await,
    );
    let cancel = CancellationToken::new();
    let stop = |_| cancel.cancel();
    let r2 = a.call(job("slow", json!(1)), &cancel, &stop);
    assert_eq!(r2.await.unwrap().unwrap_err()["status"], 499);
    let n = w.done.0.load(Ordering::SeqCst) + other.done.0.load(Ordering::SeqCst);
    assert_eq!(n, 1);
}

/// CA-Q-2.
#[tokio::test]
async fn a_worker_that_disappears() {
    let r = SmallRedis::start().await;
    let lease = Duration::from_millis(500);
    let c = settings(&r.url(), &[]);
    let a = Queue::connect_with(&c, "server", lease).await.unwrap().0;
    let w = worker(Queue::connect_with(&c, "worker", lease).await.unwrap().0).await;
    w.q.own("execution", "e1").await.unwrap();
    let lock = w.q.try_lock("store", "x").await.unwrap().unwrap();
    let (tx, mut started) = mpsc::unbounded_channel();
    let b = a.clone();
    let run = tokio::spawn(async move {
        let c = CancellationToken::new();
        b.call(job("slow", json!(1)), &c, &|_| tx.send(()).unwrap_or(()))
            .await
    });
    started.recv().await.unwrap();
    // As a process that is killed: no more news, nothing is given back.
    w.q.stop.cancel();
    w.task.abort();
    // Received but not started: it will be done by another worker.
    let id = a.submit(job("echo", json!(2))).await.unwrap();
    let mine = a.list(QueueName::Prediction, format!("taken:{}", w.q.id));
    let wait = a.list(QueueName::Prediction, "wait");
    // The last request of the dead worker may have received it already.
    let mut c = redis::cmd("BLMOVE");
    c.arg(wait).arg(&mine).arg("RIGHT").arg("LEFT").arg(1);
    a.run::<Option<String>>(&c).await.unwrap();
    let mut c = redis::cmd("LLEN");
    assert_eq!(a.run::<i64>(c.arg(&mine)).await.unwrap(), 2);
    let dead = loop {
        tokio::time::sleep(Duration::from_millis(100)).await;
        if let Some(d) = a.dead().await.unwrap().pop() {
            break d;
        }
    };
    assert_eq!(dead.owned, [("execution".to_string(), "e1".to_string())]);
    let e = run.await.unwrap().unwrap().unwrap_err();
    assert_eq!(
        (e["status"].clone(), e["message"].as_str().unwrap()),
        (json!(500), "The worker stopped during the job")
    );
    assert!(a.holder("store").await.unwrap().is_none());
    assert!(a.dead().await.unwrap().is_empty());
    a.bury(&dead.member).await.unwrap();
    assert!(a.alone().await.unwrap());
    let other = worker(member(&r, "worker").await).await;
    for _ in 0..50 {
        tokio::time::sleep(Duration::from_millis(50)).await;
        let o = a.overview(10).await.unwrap();
        let jobs = o["jobs"].as_array().unwrap();
        if jobs
            .iter()
            .any(|j| j["id"] == id.as_str() && j["state"] == "completed")
        {
            assert_eq!(other.done.0.load(Ordering::SeqCst), 1);
            std::mem::forget(lock);
            return;
        }
    }
    panic!("the job was not given back");
}

/// CA-Q-3.
#[tokio::test]
async fn finished_jobs_are_limited() {
    let r = SmallRedis::start().await;
    let c = settings(&r.url(), &[("REMOVE_ON_COUNT", "10")]);
    let a = Queue::connect(&c, "server").await.unwrap().0;
    let w = worker(Queue::connect(&c, "worker").await.unwrap().0).await;
    for i in 0..15 {
        call(&a, "echo", json!(i)).await.unwrap();
    }
    w.stop.cancel();
    w.task.await.unwrap();
    let o = a.overview(50).await.unwrap();
    assert_eq!(o["queues"][0]["finished"], 10);
    let jobs = r.keys().iter().filter(|k| k.contains(":job:")).count();
    assert_eq!(jobs, 10);
}

#[tokio::test]
async fn connections_that_break_lose_nothing() {
    let r = SmallRedis::start().await;
    let a = member(&r, "server").await;
    let w = worker(member(&r, "worker").await).await;
    let b = a.clone();
    let calls = tokio::spawn(async move {
        let mut ok = 0;
        for i in 0..40 {
            // A request may be refused during the outage; an accepted one has its result.
            let c = CancellationToken::new();
            let r = b.call(job("echo", json!(i)), &c, &|_| {});
            let r = tokio::time::timeout(Duration::from_secs(20), r).await;
            match r.expect("lost") {
                Ok(v) => {
                    assert_eq!(v, Ok(json!(i)));
                    ok += 1;
                }
                Err(_) => tokio::time::sleep(Duration::from_millis(100)).await,
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        ok
    });
    for _ in 0..3 {
        tokio::time::sleep(Duration::from_millis(120)).await;
        r.cut();
    }
    let ok = calls.await.unwrap();
    assert!(ok >= 30, "{ok}");
    assert!(w.done.0.load(Ordering::SeqCst) >= ok);
    let o = a.overview(50).await.unwrap();
    assert_eq!(o["queues"][0]["active"], 0, "{o}");
}

#[tokio::test]
async fn stopping_a_worker_cancels_the_long_jobs() {
    let r = SmallRedis::start().await;
    let a = member(&r, "server").await;
    let w = worker(member(&r, "worker").await).await;
    let stop = w.stop.clone();
    let c = CancellationToken::new();
    let stop = |_| stop.cancel();
    let run = a.call(job("slow", json!(1)), &c, &stop);
    assert_eq!(run.await.unwrap().unwrap_err()["status"], 499);
    w.task.await.unwrap();
}

#[tokio::test]
async fn shared_values() {
    let r = SmallRedis::start().await;
    let (a, mut inbox) = Queue::connect(&settings(&r.url(), &[]), "server")
        .await
        .unwrap();
    let b = member(&r, "server").await;
    b.broadcast("hello", json!({"n": 1})).await.unwrap();
    b.send(&a.id, "mine", json!(2)).await.unwrap();
    b.send(&b.id, "other", json!(3)).await.unwrap();
    let m = [inbox.recv().await.unwrap(), inbox.recv().await.unwrap()];
    assert_eq!((m[0].topic.as_str(), &m[0].data["n"]), ("hello", &json!(1)));
    assert_eq!(m[1].topic, "mine");

    let l = a.try_lock("x", "note").await.unwrap().unwrap();
    let names = ["x".to_string(), "y".to_string()];
    assert_eq!(b.held(&names).await.unwrap(), [true, false]);
    assert!(a.agree("k", "1").await.unwrap() && b.agree("k", "1").await.unwrap());
    assert!(!b.agree("k", "2").await.unwrap());
    assert!(b.try_lock("x", "").await.unwrap().is_none());
    assert_eq!(b.holder("x").await.unwrap().as_deref(), Some("note"));
    let wait = b.lock("x");
    let (_, l2) = tokio::join!(l.release(), wait);
    drop(l2.unwrap());
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(a.holder("x").await.unwrap().is_none());

    let w = Duration::from_millis(200);
    assert_eq!(a.hit("n", w).await.unwrap().0, 1);
    let (n, left) = b.hit("n", w).await.unwrap();
    assert!(n == 2 && left > Duration::ZERO && left <= w);
    assert!(a.once("tick", w).await.unwrap() && !b.once("tick", w).await.unwrap());
    a.put("v", "secret", w).await.unwrap();
    assert_eq!(b.peek("v").await.unwrap().as_deref(), Some("secret"));
    assert_eq!(b.take("v").await.unwrap().as_deref(), Some("secret"));
    assert!(a.take("v").await.unwrap().is_none());
    tokio::time::sleep(w).await;
    assert_eq!(b.hit("n", w).await.unwrap().0, 1);

    a.journal_add("j", &json!([1]), w).await.unwrap();
    let mut last = String::new();
    assert_eq!(b.journal_read("j", &mut last).await.unwrap(), [json!([1])]);
    a.journal_add("j", &json!([2, 3]), w).await.unwrap();
    let more = b.journal_read("j", &mut last).await.unwrap();
    assert_eq!(more, [json!([2, 3])]);
    assert!(b.journal_read("j", &mut last).await.unwrap().is_empty());
}

#[tokio::test]
async fn wrong_settings_are_explained() {
    let r = SmallRedis::start_with("127.0.0.1:0", Some("pw-7")).await;
    let port = r.addr.port().to_string();
    let base = [("REDIS_HOST", "127.0.0.1"), ("REDIS_PORT", port.as_str())];
    let read = |more: &[(&str, &str)]| settings("", &[&base, more].concat());
    let ok = read(&[("REDIS_PASSWORD", "pw-7"), ("REDIS_USERNAME", "u")]);
    assert!(Queue::connect(&ok, "server").await.is_ok());
    let failed = async |c: &QueueConfig| Queue::connect(c, "server").await.err().unwrap();
    let e = failed(&read(&[("REDIS_PASSWORD", "wrong-pw")])).await;
    assert!(!e.to_string().contains("wrong-pw"), "{e}");
    let e = failed(&settings("nowhere://u:hidden@h", &[])).await;
    assert!(e.to_string().contains("REDIS_URL") && !e.to_string().contains("hidden"));
    let e = failed(&read(&[("REDIS_TLS", "true"), ("REDIS_CA", "?")])).await;
    assert!(e.to_string().contains("REDIS_CA"), "{e}");
    // The server does not speak TLS: refused, without any stop of the program.
    failed(&read(&[("REDIS_TLS", "true")])).await;
    r.stop();
}
