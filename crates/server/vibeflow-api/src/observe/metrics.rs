//! Counters of the server, read in the Prometheus text format or sent by OpenTelemetry
//! (`ENABLE_METRICS`).

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

/// Counters with a `status` label, `success` or `failure`.
pub const COUNTERS: [&str; 10] = [
    "chatflow_created",
    "agentflow_created",
    "assistant_created",
    "tool_created",
    "vector_upserted",
    "chatflow_prediction_internal",
    "chatflow_prediction_external",
    "agentflow_prediction_internal",
    "agentflow_prediction_external",
    "custom_mcp_server_created",
];

/// Upper bounds of the buckets of `http_request_duration_ms`.
pub const BUCKETS: [f64; 9] = [1.0, 5.0, 15.0, 50.0, 100.0, 200.0, 300.0, 400.0, 500.0];

pub const VERSION_GAUGE: &str = "vibeflow_version_info";

/// Requests of one method, route and status: one count per bucket, then the slower ones.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Histogram {
    pub counts: [u64; BUCKETS.len() + 1],
    pub sum: f64,
    pub count: u64,
}

impl Histogram {
    fn add(&mut self, ms: f64) {
        let i = BUCKETS
            .iter()
            .position(|b| ms <= *b)
            .unwrap_or(BUCKETS.len());
        self.counts[i] += 1;
        self.sum += ms;
        self.count += 1;
    }
}

/// `(method, route, status)` of a request.
pub type RequestKey = (String, String, u16);

/// Values at one moment.
#[derive(Debug, Default, Clone)]
pub struct Snapshot {
    /// `(counter, status, value)`.
    pub counters: Vec<(&'static str, &'static str, u64)>,
    pub requests: Vec<(RequestKey, u64)>,
    pub durations: Vec<(RequestKey, Histogram)>,
    pub process: Option<Process>,
}

/// Memory and CPU time of the server process.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Process {
    pub cpu_seconds: f64,
    pub resident_bytes: u64,
    pub start_time_seconds: u64,
}

#[derive(Default)]
struct Data {
    counters: BTreeMap<(&'static str, &'static str), u64>,
    requests: BTreeMap<RequestKey, u64>,
    durations: BTreeMap<RequestKey, Histogram>,
}

pub struct Metrics {
    /// Counting is off unless `ENABLE_METRICS` and a known provider are set.
    pub on: bool,
    /// Start of the counts, in nanoseconds since 1970 (OpenTelemetry cumulative sums).
    pub started_nanos: u64,
    data: Mutex<Data>,
}

pub fn now_nanos() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos() as u64)
}

impl Metrics {
    pub fn new(on: bool) -> Self {
        Self {
            on,
            started_nanos: now_nanos(),
            data: Mutex::default(),
        }
    }

    fn data(&self) -> std::sync::MutexGuard<'_, Data> {
        self.data.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Adds one to a counter of [`COUNTERS`].
    pub fn count(&self, name: &'static str, ok: bool) {
        if !self.on {
            return;
        }
        debug_assert!(COUNTERS.contains(&name), "unknown counter {name}");
        let status = if ok { "success" } else { "failure" };
        *self.data().counters.entry((name, status)).or_default() += 1;
    }

    /// One HTTP request, `route` being the route of the router (`/api/v1/chatflows/{id}`).
    pub fn request(&self, method: &str, route: &str, status: u16, ms: f64) {
        if !self.on {
            return;
        }
        let key = (method.to_string(), route.to_string(), status);
        let mut d = self.data();
        *d.requests.entry(key.clone()).or_default() += 1;
        d.durations.entry(key).or_default().add(ms);
    }

    pub fn snapshot(&self, process: Option<Process>) -> Snapshot {
        let d = self.data();
        Snapshot {
            counters: d.counters.iter().map(|((n, s), v)| (*n, *s, *v)).collect(),
            requests: d.requests.iter().map(|(k, v)| (k.clone(), *v)).collect(),
            durations: d
                .durations
                .iter()
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect(),
            process,
        }
    }
}

/// Reads the memory and CPU time of this process.
pub fn process(system: &Mutex<sysinfo::System>) -> Option<Process> {
    let pid = sysinfo::get_current_pid().ok()?;
    let mut sys = system.lock().unwrap_or_else(|p| p.into_inner());
    sys.refresh_processes(sysinfo::ProcessesToUpdate::Some(&[pid]), false);
    let p = sys.process(pid)?;
    Some(Process {
        cpu_seconds: p.accumulated_cpu_time() as f64 / 1000.0,
        resident_bytes: p.memory(),
        start_time_seconds: p.start_time(),
    })
}

/// `Chatflow Created` for `chatflow_created`.
fn title(name: &str) -> String {
    name.split('_')
        .map(|w| {
            let mut c = w.chars();
            c.next()
                .map(|f| f.to_uppercase().chain(c).collect::<String>())
                .unwrap_or_default()
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Value of a label, escaped as the text format requires.
fn label(v: &str) -> String {
    v.replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
}

fn number(v: f64) -> String {
    if v.fract() == 0.0 && v.abs() < 1e15 {
        format!("{}", v as i64)
    } else {
        format!("{v}")
    }
}

/// Text exposition format of Prometheus, every series carrying `app="<service name>"`.
pub fn prometheus(snap: &Snapshot, app: &str, version: &str) -> String {
    let app = label(app);
    let mut out = String::new();
    for name in COUNTERS {
        let _ = writeln!(out, "# HELP {name} Total number of {}", title(name));
        let _ = writeln!(out, "# TYPE {name} counter");
        for (n, status, v) in snap.counters.iter().filter(|c| c.0 == name) {
            let _ = writeln!(out, "{n}{{status=\"{status}\",app=\"{app}\"}} {v}");
        }
    }
    let _ = writeln!(out, "# HELP {VERSION_GAUGE} VibeFlow version");
    let _ = writeln!(out, "# TYPE {VERSION_GAUGE} gauge");
    let _ = writeln!(
        out,
        "{VERSION_GAUGE}{{version=\"{}\",app=\"{app}\"}} 1",
        label(version)
    );
    out.push_str("# HELP http_request_duration_ms Duration of HTTP requests in ms\n");
    out.push_str("# TYPE http_request_duration_ms histogram\n");
    for ((method, route, code), h) in &snap.durations {
        let tags = format!(
            "method=\"{}\",route=\"{}\",code=\"{code}\",app=\"{app}\"",
            label(method),
            label(route)
        );
        let mut total = 0;
        for (i, bound) in BUCKETS.iter().enumerate() {
            total += h.counts[i];
            let _ = writeln!(
                out,
                "http_request_duration_ms_bucket{{le=\"{}\",{tags}}} {total}",
                number(*bound)
            );
        }
        let _ = writeln!(
            out,
            "http_request_duration_ms_bucket{{le=\"+Inf\",{tags}}} {}",
            h.count
        );
        let _ = writeln!(
            out,
            "http_request_duration_ms_sum{{{tags}}} {}",
            number(h.sum)
        );
        let _ = writeln!(out, "http_request_duration_ms_count{{{tags}}} {}", h.count);
    }
    out.push_str("# HELP http_requests_total Total number of HTTP requests\n");
    out.push_str("# TYPE http_requests_total counter\n");
    for ((method, path, status), v) in &snap.requests {
        let _ = writeln!(
            out,
            "http_requests_total{{method=\"{}\",path=\"{}\",status=\"{status}\",app=\"{app}\"}} {v}",
            label(method),
            label(path)
        );
    }
    if let Some(p) = snap.process {
        let series = [
            (
                "vibeflow_process_cpu_seconds_total",
                "counter",
                "Total user and system CPU time spent in seconds.",
                number(p.cpu_seconds),
            ),
            (
                "vibeflow_process_resident_memory_bytes",
                "gauge",
                "Resident memory size in bytes.",
                p.resident_bytes.to_string(),
            ),
            (
                "vibeflow_process_start_time_seconds",
                "gauge",
                "Start time of the process since unix epoch in seconds.",
                p.start_time_seconds.to_string(),
            ),
        ];
        for (name, kind, help, v) in series {
            let _ = writeln!(out, "# HELP {name} {help}");
            let _ = writeln!(out, "# TYPE {name} {kind}");
            let _ = writeln!(out, "{name}{{app=\"{app}\"}} {v}");
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prometheus_text_has_every_counter() {
        let m = Metrics::new(true);
        m.count("agentflow_prediction_internal", true);
        m.count("agentflow_prediction_internal", false);
        m.count("agentflow_prediction_internal", false);
        m.request("GET", "/api/v1/chatflows", 200, 3.0);
        m.request("GET", "/api/v1/chatflows", 200, 700.0);
        let text = prometheus(&m.snapshot(None), "Vibe\"Flow", "0.1.0");
        for name in COUNTERS {
            assert!(text.contains(&format!("# TYPE {name} counter")), "{name}");
        }
        assert!(text.contains("# HELP chatflow_created Total number of Chatflow Created"));
        assert!(
            text.contains(
                "agentflow_prediction_internal{status=\"failure\",app=\"Vibe\\\"Flow\"} 2"
            )
        );
        assert!(text.contains("vibeflow_version_info{version=\"0.1.0\",app=\"Vibe\\\"Flow\"} 1"));
        let tags = "method=\"GET\",route=\"/api/v1/chatflows\",code=\"200\",app=\"Vibe\\\"Flow\"";
        assert!(text.contains(&format!(
            "http_request_duration_ms_bucket{{le=\"1\",{tags}}} 0"
        )));
        assert!(text.contains(&format!(
            "http_request_duration_ms_bucket{{le=\"5\",{tags}}} 1"
        )));
        assert!(text.contains(&format!(
            "http_request_duration_ms_bucket{{le=\"500\",{tags}}} 1"
        )));
        assert!(text.contains(&format!(
            "http_request_duration_ms_bucket{{le=\"+Inf\",{tags}}} 2"
        )));
        assert!(text.contains(&format!("http_request_duration_ms_sum{{{tags}}} 703")));
        assert!(text.contains("http_requests_total{method=\"GET\",path=\"/api/v1/chatflows\",status=\"200\",app=\"Vibe\\\"Flow\"} 2"));
        assert!(
            !text.contains("process_cpu"),
            "no process series without a measure"
        );
    }

    #[test]
    fn nothing_is_counted_when_off() {
        let m = Metrics::new(false);
        m.count("tool_created", true);
        m.request("GET", "/x", 200, 1.0);
        let s = m.snapshot(None);
        assert!(s.counters.is_empty() && s.requests.is_empty());
    }

    #[test]
    fn the_process_is_measured() {
        let p = process(&Mutex::new(sysinfo::System::new())).expect("this process");
        assert!(p.resident_bytes > 0 && p.start_time_seconds > 0);
    }
}
