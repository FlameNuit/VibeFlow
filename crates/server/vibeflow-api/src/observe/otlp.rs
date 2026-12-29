//! OpenTelemetry (OTLP) messages: metrics, sent by the server, and traces, sent to Arize, Phoenix
//! and Opik. The protobuf messages are written here from the `opentelemetry-proto` definitions;
//! the JSON form follows the OTLP/HTTP JSON mapping.

use super::metrics::{BUCKETS, Histogram, Snapshot, VERSION_GAUGE};
use serde_json::{Value, json};
use std::sync::LazyLock;
use std::time::Duration;

// ------------------------------------------------------------------ protobuf writer

/// Protobuf encoder of the few field types OTLP needs.
#[derive(Default)]
pub struct Pb(pub Vec<u8>);

impl Pb {
    fn varint(&mut self, mut v: u64) {
        while v >= 0x80 {
            self.0.push((v as u8) | 0x80);
            v >>= 7;
        }
        self.0.push(v as u8);
    }
    fn key(&mut self, field: u32, wire: u8) {
        self.varint(u64::from(field << 3 | u32::from(wire)));
    }
    pub fn uint(&mut self, field: u32, v: u64) {
        self.key(field, 0);
        self.varint(v);
    }
    pub fn bool(&mut self, field: u32, v: bool) {
        self.uint(field, u64::from(v));
    }
    pub fn fixed64(&mut self, field: u32, v: u64) {
        self.key(field, 1);
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    pub fn double(&mut self, field: u32, v: f64) {
        self.fixed64(field, v.to_bits());
    }
    pub fn bytes(&mut self, field: u32, v: &[u8]) {
        self.key(field, 2);
        self.varint(v.len() as u64);
        self.0.extend_from_slice(v);
    }
    pub fn string(&mut self, field: u32, v: &str) {
        self.bytes(field, v.as_bytes());
    }
    pub fn message(&mut self, field: u32, write: impl FnOnce(&mut Pb)) {
        let mut inner = Pb::default();
        write(&mut inner);
        self.bytes(field, &inner.0);
    }
    /// Packed `repeated fixed64` / `repeated double`.
    pub fn packed64(&mut self, field: u32, values: impl Iterator<Item = u64>) {
        let mut inner = Vec::new();
        for v in values {
            inner.extend_from_slice(&v.to_le_bytes());
        }
        self.bytes(field, &inner);
    }
}

// ------------------------------------------------------------------ attributes

/// Value of an attribute.
#[derive(Debug, Clone, PartialEq)]
pub enum Attr {
    Str(String),
    Int(i64),
    Double(f64),
    Bool(bool),
}

impl From<&str> for Attr {
    fn from(v: &str) -> Self {
        Self::Str(v.to_string())
    }
}
impl From<String> for Attr {
    fn from(v: String) -> Self {
        Self::Str(v)
    }
}
impl From<i64> for Attr {
    fn from(v: i64) -> Self {
        Self::Int(v)
    }
}

pub type Attrs = Vec<(String, Attr)>;

/// `common.v1.KeyValue` (field `field` of the parent message).
fn key_values(pb: &mut Pb, field: u32, attrs: &[(String, Attr)]) {
    for (k, v) in attrs {
        pb.message(field, |kv| {
            kv.string(1, k);
            kv.message(2, |any| match v {
                Attr::Str(s) => any.string(1, s),
                Attr::Bool(b) => any.bool(2, *b),
                Attr::Int(i) => any.uint(3, *i as u64),
                Attr::Double(d) => any.double(4, *d),
            });
        });
    }
}

fn attrs_json(attrs: &[(String, Attr)]) -> Value {
    json!(
        attrs
            .iter()
            .map(|(k, v)| {
                let value = match v {
                    Attr::Str(s) => json!({"stringValue": s}),
                    Attr::Bool(b) => json!({"boolValue": b}),
                    Attr::Int(i) => json!({"intValue": i.to_string()}),
                    Attr::Double(d) => json!({"doubleValue": d}),
                };
                json!({"key": k, "value": value})
            })
            .collect::<Vec<_>>()
    )
}

const SCOPE: &str = "vibeflow";

// ------------------------------------------------------------------ metrics

#[derive(Debug, Clone, PartialEq)]
pub enum PointValue {
    Int(i64),
    Double(f64),
    Histogram(Histogram),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Point {
    pub attrs: Attrs,
    pub value: PointValue,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    /// Cumulative sum.
    Sum {
        monotonic: bool,
    },
    Gauge,
    Histogram,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Series {
    pub name: String,
    pub description: String,
    pub unit: &'static str,
    pub kind: Kind,
    pub points: Vec<Point>,
}

fn tag(k: &str, v: impl Into<Attr>) -> (String, Attr) {
    (k.to_string(), v.into())
}

/// The values of the server as OpenTelemetry series.
pub fn series(snap: &Snapshot, version: &str) -> Vec<Series> {
    let mut out = vec![];
    for name in super::metrics::COUNTERS {
        let points = snap
            .counters
            .iter()
            .filter(|c| c.0 == name)
            .map(|(_, status, v)| Point {
                attrs: vec![tag("status", *status)],
                value: PointValue::Int(*v as i64),
            })
            .collect();
        out.push(Series {
            name: name.into(),
            description: format!("Counter for {name}"),
            unit: "",
            kind: Kind::Sum { monotonic: true },
            points,
        });
    }
    out.push(Series {
        name: VERSION_GAUGE.into(),
        description: "VibeFlow version".into(),
        unit: "",
        kind: Kind::Gauge,
        points: vec![Point {
            attrs: vec![tag("version", version)],
            value: PointValue::Int(1),
        }],
    });
    out.push(Series {
        name: "http_request_duration_ms".into(),
        description: "Duration of HTTP requests in ms".into(),
        unit: "ms",
        kind: Kind::Histogram,
        points: snap
            .durations
            .iter()
            .map(|((m, r, c), h)| Point {
                attrs: vec![
                    tag("method", m.as_str()),
                    tag("route", r.as_str()),
                    tag("code", i64::from(*c)),
                ],
                value: PointValue::Histogram(h.clone()),
            })
            .collect(),
    });
    out.push(Series {
        name: "http_requests_total".into(),
        description: "Total number of HTTP requests".into(),
        unit: "",
        kind: Kind::Sum { monotonic: true },
        points: snap
            .requests
            .iter()
            .map(|((m, p, s), v)| Point {
                attrs: vec![
                    tag("method", m.as_str()),
                    tag("path", p.as_str()),
                    tag("status", i64::from(*s)),
                ],
                value: PointValue::Int(*v as i64),
            })
            .collect(),
    });
    if let Some(p) = snap.process {
        let one = |name: &str, desc: &str, unit: &'static str, kind, value| Series {
            name: name.into(),
            description: desc.into(),
            unit,
            kind,
            points: vec![Point {
                attrs: vec![],
                value,
            }],
        };
        out.push(one(
            "vibeflow_process_cpu_seconds_total",
            "Total user and system CPU time spent in seconds.",
            "s",
            Kind::Sum { monotonic: true },
            PointValue::Double(p.cpu_seconds),
        ));
        out.push(one(
            "vibeflow_process_resident_memory_bytes",
            "Resident memory size in bytes.",
            "By",
            Kind::Gauge,
            PointValue::Int(p.resident_bytes as i64),
        ));
    }
    out
}

/// Attributes of the `Resource` of the server.
pub fn service_resource(service: &str, version: &str) -> Attrs {
    vec![
        tag("service.name", service),
        tag("service.version", version),
    ]
}

/// `ExportMetricsServiceRequest` in protobuf.
pub fn metrics_proto(
    resource: &[(String, Attr)],
    series: &[Series],
    start: u64,
    now: u64,
) -> Vec<u8> {
    let mut pb = Pb::default();
    pb.message(1, |rm| {
        rm.message(1, |r| key_values(r, 1, resource));
        rm.message(2, |sm| {
            sm.message(1, |sc| sc.string(1, SCOPE));
            for s in series.iter().filter(|s| !s.points.is_empty()) {
                sm.message(2, |m| {
                    m.string(1, &s.name);
                    m.string(2, &s.description);
                    m.string(3, s.unit);
                    let field = match s.kind {
                        Kind::Gauge => 5,
                        Kind::Sum { .. } => 7,
                        Kind::Histogram => 9,
                    };
                    m.message(field, |data| {
                        for p in &s.points {
                            data.message(1, |dp| match &p.value {
                                PointValue::Histogram(h) => {
                                    dp.fixed64(2, start);
                                    dp.fixed64(3, now);
                                    dp.fixed64(4, h.count);
                                    dp.double(5, h.sum);
                                    dp.packed64(6, h.counts.iter().copied());
                                    dp.packed64(7, BUCKETS.iter().map(|b| b.to_bits()));
                                    key_values(dp, 9, &p.attrs);
                                }
                                v => {
                                    dp.fixed64(2, start);
                                    dp.fixed64(3, now);
                                    match v {
                                        PointValue::Double(d) => dp.double(4, *d),
                                        PointValue::Int(i) => dp.fixed64(6, *i as u64),
                                        PointValue::Histogram(_) => {}
                                    }
                                    key_values(dp, 7, &p.attrs);
                                }
                            });
                        }
                        match s.kind {
                            Kind::Sum { monotonic } => {
                                data.uint(2, 2);
                                data.bool(3, monotonic);
                            }
                            Kind::Histogram => data.uint(2, 2),
                            Kind::Gauge => {}
                        }
                    });
                });
            }
        });
    });
    pb.0
}

/// The same request in the OTLP JSON form.
pub fn metrics_json(resource: &[(String, Attr)], series: &[Series], start: u64, now: u64) -> Value {
    let metrics: Vec<Value> = series
        .iter()
        .filter(|s| !s.points.is_empty())
        .map(|s| {
            let points: Vec<Value> = s
                .points
                .iter()
                .map(|p| {
                    let mut dp = json!({
                        "attributes": attrs_json(&p.attrs),
                        "startTimeUnixNano": start.to_string(),
                        "timeUnixNano": now.to_string(),
                    });
                    match &p.value {
                        PointValue::Int(i) => dp["asInt"] = json!(i.to_string()),
                        PointValue::Double(d) => dp["asDouble"] = json!(d),
                        PointValue::Histogram(h) => {
                            dp["count"] = json!(h.count.to_string());
                            dp["sum"] = json!(h.sum);
                            dp["bucketCounts"] =
                                json!(h.counts.iter().map(u64::to_string).collect::<Vec<_>>());
                            dp["explicitBounds"] = json!(BUCKETS);
                        }
                    }
                    dp
                })
                .collect();
            let mut m = json!({"name": s.name, "description": s.description, "unit": s.unit});
            match s.kind {
                Kind::Gauge => m["gauge"] = json!({"dataPoints": points}),
                Kind::Sum { monotonic } => {
                    m["sum"] = json!({"dataPoints": points, "aggregationTemporality": 2, "isMonotonic": monotonic});
                }
                Kind::Histogram => {
                    m["histogram"] = json!({"dataPoints": points, "aggregationTemporality": 2});
                }
            }
            m
        })
        .collect();
    json!({"resourceMetrics": [{
        "resource": {"attributes": attrs_json(resource)},
        "scopeMetrics": [{"scope": {"name": SCOPE}, "metrics": metrics}],
    }]})
}

// ------------------------------------------------------------------ traces

#[derive(Debug, Clone, PartialEq)]
pub struct OtSpan {
    pub trace_id: [u8; 16],
    pub span_id: [u8; 8],
    pub parent: Option<[u8; 8]>,
    pub name: String,
    pub start_nanos: u64,
    pub end_nanos: u64,
    pub attrs: Attrs,
    /// Message of a failed step (status ERROR).
    pub error: Option<String>,
}

/// `ExportTraceServiceRequest` in protobuf.
pub fn traces_proto(resource: &[(String, Attr)], spans: &[OtSpan]) -> Vec<u8> {
    let mut pb = Pb::default();
    pb.message(1, |rs| {
        rs.message(1, |r| key_values(r, 1, resource));
        rs.message(2, |ss| {
            ss.message(1, |sc| sc.string(1, SCOPE));
            for s in spans {
                ss.message(2, |sp| {
                    sp.bytes(1, &s.trace_id);
                    sp.bytes(2, &s.span_id);
                    if let Some(p) = &s.parent {
                        sp.bytes(4, p);
                    }
                    sp.string(5, &s.name);
                    // SPAN_KIND_INTERNAL
                    sp.uint(6, 1);
                    sp.fixed64(7, s.start_nanos);
                    sp.fixed64(8, s.end_nanos);
                    key_values(sp, 9, &s.attrs);
                    sp.message(15, |st| match &s.error {
                        Some(m) => {
                            st.string(2, m);
                            st.uint(3, 2);
                        }
                        None => st.uint(3, 1),
                    });
                });
            }
        });
    });
    pb.0
}

// ------------------------------------------------------------------ sending

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Protocol {
    /// OTLP/HTTP with JSON.
    Json,
    /// OTLP/HTTP with protobuf.
    Proto,
    /// OTLP/gRPC.
    Grpc,
}

impl Protocol {
    pub fn parse(s: &str) -> Self {
        match s {
            "proto" => Self::Proto,
            "grpc" => Self::Grpc,
            _ => Self::Json,
        }
    }
}

static HTTP: LazyLock<reqwest::Client> = LazyLock::new(|| {
    reqwest::Client::builder()
        .user_agent(concat!("VibeFlow/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(30))
        .build()
        .unwrap_or_default()
});

/// gRPC needs HTTP/2; without TLS there is no negotiation, the server is expected to speak it.
static GRPC: LazyLock<reqwest::Client> = LazyLock::new(|| {
    reqwest::Client::builder()
        .user_agent(concat!("VibeFlow/", env!("CARGO_PKG_VERSION")))
        .http2_prior_knowledge()
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(30))
        .build()
        .unwrap_or_default()
});

pub fn http() -> &'static reqwest::Client {
    &HTTP
}

/// Sends an OTLP request. `body` is the protobuf message, or the JSON text for [`Protocol::Json`];
/// for gRPC, `service` is the method path added to `url`.
pub async fn send(
    url: &str,
    protocol: Protocol,
    service: &str,
    headers: &[(String, String)],
    body: Vec<u8>,
) -> Result<(), String> {
    let (client, url, content_type, body) = match protocol {
        Protocol::Json => (&*HTTP, url.to_string(), "application/json", body),
        Protocol::Proto => (&*HTTP, url.to_string(), "application/x-protobuf", body),
        Protocol::Grpc => {
            // Length-prefixed message: no compression flag, then the size in big-endian.
            let mut framed = Vec::with_capacity(body.len() + 5);
            framed.push(0);
            framed.extend_from_slice(&(body.len() as u32).to_be_bytes());
            framed.extend_from_slice(&body);
            let url = format!("{}/{service}", url.trim_end_matches('/'));
            let client = if url.starts_with("https://") {
                &*HTTP
            } else {
                &*GRPC
            };
            (client, url, "application/grpc", framed)
        }
    };
    let mut req = client
        .post(&url)
        .header(reqwest::header::CONTENT_TYPE, content_type)
        .body(body);
    if protocol == Protocol::Grpc {
        req = req.header("te", "trailers");
    }
    for (k, v) in headers {
        req = req.header(k.as_str(), v.as_str());
    }
    let resp = req.send().await.map_err(|e| format!("{url}: {e}"))?;
    let status = resp.status();
    // A refused gRPC call without a message answers 200 with its status in the headers.
    let grpc = resp
        .headers()
        .get("grpc-status")
        .and_then(|v| v.to_str().ok())
        .filter(|v| *v != "0")
        .map(|code| {
            let msg = resp
                .headers()
                .get("grpc-message")
                .and_then(|v| v.to_str().ok())
                .unwrap_or("");
            format!("gRPC status {code} {msg}")
        });
    if !status.is_success() || grpc.is_some() {
        let text = resp.text().await.unwrap_or_default();
        let detail = grpc.unwrap_or_else(|| text.chars().take(300).collect());
        return Err(format!("{url}: {status} {detail}"));
    }
    Ok(())
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// Minimal protobuf reader for the tests: `(field, value)` with nested bytes.
    pub fn fields(mut b: &[u8]) -> Vec<(u32, Field)> {
        fn varint(b: &mut &[u8]) -> u64 {
            let (mut v, mut shift) = (0u64, 0);
            loop {
                let byte = b[0];
                *b = &b[1..];
                v |= u64::from(byte & 0x7f) << shift;
                if byte < 0x80 {
                    return v;
                }
                shift += 7;
            }
        }
        let mut out = vec![];
        while !b.is_empty() {
            let key = varint(&mut b);
            let (field, wire) = ((key >> 3) as u32, key & 7);
            let v = match wire {
                0 => Field::Int(varint(&mut b)),
                1 => {
                    let v = u64::from_le_bytes(b[..8].try_into().unwrap());
                    b = &b[8..];
                    Field::Fixed(v)
                }
                2 => {
                    let n = varint(&mut b) as usize;
                    let v = b[..n].to_vec();
                    b = &b[n..];
                    Field::Bytes(v)
                }
                w => panic!("wire type {w}"),
            };
            out.push((field, v));
        }
        out
    }

    #[derive(Debug, Clone, PartialEq)]
    pub enum Field {
        Int(u64),
        Fixed(u64),
        Bytes(Vec<u8>),
    }

    impl Field {
        pub fn bytes(&self) -> &[u8] {
            match self {
                Field::Bytes(b) => b,
                f => panic!("not bytes: {f:?}"),
            }
        }
        pub fn text(&self) -> String {
            String::from_utf8(self.bytes().to_vec()).unwrap()
        }
    }

    pub fn get(f: &[(u32, Field)], n: u32) -> Vec<Field> {
        f.iter()
            .filter(|(k, _)| *k == n)
            .map(|(_, v)| v.clone())
            .collect()
    }

    /// Attributes of a message, as `key=value` texts.
    pub fn attr_texts(f: &[(u32, Field)], n: u32) -> Vec<String> {
        get(f, n)
            .iter()
            .map(|kv| {
                let kv = fields(kv.bytes());
                let key = get(&kv, 1)[0].text();
                let value = fields(get(&kv, 2)[0].bytes());
                let v = match &value[0] {
                    (1, b) => b.text(),
                    (2, Field::Int(i)) => (*i == 1).to_string(),
                    (3, Field::Int(i)) => (*i as i64).to_string(),
                    (4, Field::Fixed(d)) => f64::from_bits(*d).to_string(),
                    other => format!("{other:?}"),
                };
                format!("{key}={v}")
            })
            .collect()
    }

    #[test]
    fn varints_and_fields() {
        let mut pb = Pb::default();
        pb.uint(1, 300);
        pb.string(2, "hé");
        pb.fixed64(3, 7);
        assert_eq!(pb.0[..3], [0x08, 0xac, 0x02]);
        let f = fields(&pb.0);
        assert_eq!(f[0], (1, Field::Int(300)));
        assert_eq!(f[1].1.text(), "hé");
        assert_eq!(f[2], (3, Field::Fixed(7)));
    }

    fn snapshot() -> Snapshot {
        let m = super::super::metrics::Metrics::new(true);
        m.count("tool_created", true);
        m.request("POST", "/api/v1/tools", 200, 12.0);
        m.snapshot(None)
    }

    #[test]
    fn metrics_in_protobuf() {
        let series = series(&snapshot(), "0.1.0");
        let res = service_resource("VibeFlow", "0.1.0");
        let pb = metrics_proto(&res, &series, 10, 20);
        let rm = fields(get(&fields(&pb), 1)[0].bytes());
        let resource = fields(get(&rm, 1)[0].bytes());
        assert_eq!(
            attr_texts(&resource, 1),
            ["service.name=VibeFlow", "service.version=0.1.0"]
        );
        let sm = fields(get(&rm, 2)[0].bytes());
        let metrics: Vec<Vec<(u32, Field)>> =
            get(&sm, 2).iter().map(|m| fields(m.bytes())).collect();
        let names: Vec<String> = metrics.iter().map(|m| get(m, 1)[0].text()).collect();
        // Series without a value are left out.
        assert_eq!(
            names,
            [
                "tool_created",
                VERSION_GAUGE,
                "http_request_duration_ms",
                "http_requests_total"
            ]
        );
        let sum = fields(get(&metrics[0], 7)[0].bytes());
        assert_eq!(
            (get(&sum, 2), get(&sum, 3)),
            (vec![Field::Int(2)], vec![Field::Int(1)])
        );
        let dp = fields(get(&sum, 1)[0].bytes());
        assert_eq!(get(&dp, 2), [Field::Fixed(10)]);
        assert_eq!(get(&dp, 6), [Field::Fixed(1)]);
        assert_eq!(attr_texts(&dp, 7), ["status=success"]);
        let hist = fields(get(&metrics[2], 9)[0].bytes());
        let hp = fields(get(&hist, 1)[0].bytes());
        assert_eq!(get(&hp, 4), [Field::Fixed(1)]);
        let counts = get(&hp, 6)[0].bytes().to_vec();
        assert_eq!(counts.len(), 8 * 10);
        // 12 ms falls in the bucket <= 15.
        assert_eq!(u64::from_le_bytes(counts[16..24].try_into().unwrap()), 1);
        assert_eq!(
            attr_texts(&hp, 9),
            ["method=POST", "route=/api/v1/tools", "code=200"]
        );
    }

    #[test]
    fn metrics_in_json() {
        let series = series(&snapshot(), "0.1.0");
        let j = metrics_json(&service_resource("VF", "1"), &series, 10, 20);
        let m = &j["resourceMetrics"][0]["scopeMetrics"][0]["metrics"];
        assert_eq!(m[0]["name"], "tool_created");
        assert_eq!(m[0]["sum"]["isMonotonic"], true);
        assert_eq!(m[0]["sum"]["dataPoints"][0]["asInt"], "1");
        assert_eq!(m[0]["sum"]["dataPoints"][0]["startTimeUnixNano"], "10");
        assert_eq!(
            m[2]["histogram"]["dataPoints"][0]["explicitBounds"][8],
            500.0
        );
        assert_eq!(m[2]["histogram"]["dataPoints"][0]["bucketCounts"][2], "1");
        assert_eq!(
            j["resourceMetrics"][0]["resource"]["attributes"][0],
            json!({"key": "service.name", "value": {"stringValue": "VF"}})
        );
    }

    #[test]
    fn spans_in_protobuf() {
        let span = OtSpan {
            trace_id: [1; 16],
            span_id: [2; 8],
            parent: Some([3; 8]),
            name: "LLM".into(),
            start_nanos: 5,
            end_nanos: 9,
            attrs: vec![
                tag("openinference.span.kind", "LLM"),
                tag("llm.token_count.total", 12i64),
            ],
            error: Some("boom".into()),
        };
        let pb = traces_proto(&[tag("openinference.project.name", "p")], &[span]);
        let rs = fields(get(&fields(&pb), 1)[0].bytes());
        let ss = fields(get(&rs, 2)[0].bytes());
        let sp = fields(get(&ss, 2)[0].bytes());
        assert_eq!(get(&sp, 1)[0].bytes(), [1; 16]);
        assert_eq!(get(&sp, 4)[0].bytes(), [3; 8]);
        assert_eq!(get(&sp, 5)[0].text(), "LLM");
        assert_eq!(
            (get(&sp, 7), get(&sp, 8)),
            (vec![Field::Fixed(5)], vec![Field::Fixed(9)])
        );
        assert_eq!(
            attr_texts(&sp, 9),
            ["openinference.span.kind=LLM", "llm.token_count.total=12"]
        );
        let st = fields(get(&sp, 15)[0].bytes());
        assert_eq!(
            (get(&st, 2)[0].text(), get(&st, 3)),
            ("boom".into(), vec![Field::Int(2)])
        );
    }
}
