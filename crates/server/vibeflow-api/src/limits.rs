//! Rate limit of an agentflow (`apiConfig.rateLimit`): a number of calls per client address in a fixed window,
//! as in the original. The settings are read at each call: a change applies at once.

use crate::state::AppState;
use axum::extract::{ConnectInfo, FromRequestParts};
use axum::http::request::Parts;
use axum::http::{HeaderMap, StatusCode, header::RETRY_AFTER};
use axum::response::{IntoResponse, Response};
use serde_json::{Map, Value};
use std::collections::HashMap;
use std::convert::Infallible;
use std::net::{IpAddr, Ipv6Addr, SocketAddr};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use vibeflow_config::TrustProxy;
use vibeflow_db::{json_col, str_col};

/// Windows kept in memory: beyond, the callers that are not known yet share one.
const MAX_WINDOWS: usize = 50_000;

struct Window {
    start: Instant,
    length: Duration,
    calls: u64,
}

/// Calls counted by flow and client.
#[derive(Default)]
pub struct Quotas(Mutex<HashMap<(String, String), Window>>);

impl Quotas {
    /// Counts a call; time left before the next window when the limit is passed.
    fn count(&self, flow: &str, client: &str, max: u64, length: Duration) -> Option<Duration> {
        let mut m = self.0.lock().unwrap_or_else(|p| p.into_inner());
        let mut key = (flow.to_string(), client.to_string());
        if m.len() >= MAX_WINDOWS && !m.contains_key(&key) {
            m.retain(|_, w| w.start.elapsed() < w.length);
            if m.len() >= MAX_WINDOWS {
                key.1.clear();
            }
        }
        let w = m.entry(key).or_insert_with(|| Window {
            start: Instant::now(),
            length,
            calls: 0,
        });
        w.length = length;
        if w.start.elapsed() >= length {
            (w.start, w.calls) = (Instant::now(), 0);
        }
        w.calls += 1;
        (w.calls > max).then(|| length.saturating_sub(w.start.elapsed()))
    }
}

/// Positive whole number, written as a number or as a text.
fn number(v: &Value) -> Option<u64> {
    let n = v.as_u64().or_else(|| v.as_str()?.trim().parse().ok())?;
    (n > 0).then_some(n)
}

/// Limit of a flow: calls, window, message. Only applied when the three are given.
fn settings(flow: &Map<String, Value>) -> Option<(u64, Duration, String)> {
    let c = json_col(flow, "apiConfig")?["rateLimit"].take();
    let message = c["limitMsg"].as_str().unwrap_or("").trim().to_string();
    if c["status"] != true || message.is_empty() {
        return None;
    }
    let seconds = number(&c["limitDuration"])?;
    Some((
        number(&c["limitMax"])?,
        Duration::from_secs(seconds),
        message,
    ))
}

/// Refusal of a call beyond the limit of the flow; its text is the message of the settings.
pub async fn refused(s: &AppState, flow: &Map<String, Value>, caller: &Caller) -> Option<Response> {
    let (max, length, message) = settings(flow)?;
    let id = str_col(flow, "id");
    let shared = match &s.queue {
        None => None,
        Some(q) => {
            // One count for every server. Another length starts another window.
            let key = format!("rl:{id}:{}:{}", length.as_secs(), caller.0);
            q.hit(&key, length)
                .await
                .inspect_err(|e| tracing::warn!("call counted by this server only: {e}"))
                .ok()
        }
    };
    let wait = match shared {
        Some((n, left)) => (n > max).then_some(left),
        None => s.quotas.count(id, &caller.0, max, length),
    }?;
    let wait = wait.as_secs().max(1).to_string();
    Some(
        (
            StatusCode::TOO_MANY_REQUESTS,
            [(RETRY_AFTER, wait)],
            message,
        )
            .into_response(),
    )
}

/// Client of a request, for the count of its calls. Never fails.
pub struct Caller(String);

impl FromRequestParts<AppState> for Caller {
    type Rejection = Infallible;

    async fn from_request_parts(p: &mut Parts, s: &AppState) -> Result<Self, Infallible> {
        let peer = p.extensions.get::<ConnectInfo<SocketAddr>>();
        let peer = peer.map(|c| c.0.ip().to_canonical());
        let ip = client(s.cfg.trust_proxy, &p.headers, peer);
        Ok(Self(ip.map(group).unwrap_or_default()))
    }
}

fn is_local(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(a) => a.is_loopback() || a.is_private() || a.is_link_local(),
        IpAddr::V6(a) => {
            let first = a.segments()[0];
            a.is_loopback() || first & 0xfe00 == 0xfc00 || first & 0xffc0 == 0xfe80
        }
    }
}

/// Address of the client, through the proxies that the settings trust.
fn client(trust: TrustProxy, h: &HeaderMap, peer: Option<IpAddr>) -> Option<IpAddr> {
    let mut path: Vec<IpAddr> = (h.get_all("x-forwarded-for").iter())
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(','))
        .filter_map(|a| {
            let a = a.trim();
            let ip = a.parse().ok();
            ip.or_else(|| a.parse::<SocketAddr>().ok().map(|s| s.ip()))
        })
        .map(|ip| ip.to_canonical())
        .collect();
    path.extend(peer);
    match trust {
        TrustProxy::No => peer,
        TrustProxy::All => path.first().copied(),
        TrustProxy::Hops(n) => path.iter().rev().nth(n).or(path.first()).copied(),
        // The nearest address that is not a machine of this network.
        TrustProxy::Local => {
            let far = path.iter().rev().find(|ip| !is_local(**ip));
            far.or(path.first()).copied()
        }
    }
}

/// A client owns a whole IPv6 network of 64 bits: its addresses count as one.
fn group(ip: IpAddr) -> String {
    match ip {
        IpAddr::V4(a) => a.to_string(),
        IpAddr::V6(a) => {
            let s = a.segments();
            Ipv6Addr::new(s[0], s[1], s[2], s[3], 0, 0, 0, 0).to_string()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn calls_are_counted_by_client_in_a_window() {
        let q = Quotas::default();
        let one = |flow: &str, who: &str, ms| q.count(flow, who, 2, Duration::from_millis(ms));
        assert!(one("f", "a", 60_000).is_none() && one("f", "a", 60_000).is_none());
        assert!(one("f", "a", 60_000).is_some());
        assert!(one("f", "b", 60_000).is_none() && one("g", "a", 60_000).is_none());
        // The window is over with the new length.
        std::thread::sleep(Duration::from_millis(5));
        assert!(one("f", "a", 1).is_none());
    }

    #[test]
    fn the_three_settings_are_needed() {
        let flow = |c: Value| {
            let mut m = Map::new();
            m.insert(
                "apiConfig".into(),
                json!(json!({"rateLimit": c}).to_string()),
            );
            settings(&m)
        };
        let c = json!({"status": true, "limitMax": "5", "limitDuration": 60, "limitMsg": "Stop"});
        let ok = flow(c.clone()).unwrap();
        assert_eq!(ok, (5, Duration::from_secs(60), "Stop".to_string()));
        for (k, v) in [
            ("status", json!(false)),
            ("limitMax", json!("")),
            ("limitDuration", json!(0)),
            ("limitMsg", json!(" ")),
        ] {
            let mut c = c.clone();
            c[k] = v;
            assert!(flow(c).is_none(), "{k}");
        }
    }

    #[test]
    fn the_client_is_found_through_the_proxies() {
        let ip = |t: &str| t.parse::<IpAddr>().unwrap();
        let mut h = HeaderMap::new();
        h.insert(
            "x-forwarded-for",
            "9.9.9.9, 203.0.113.7, 10.0.0.2".parse().unwrap(),
        );
        let find = |t, peer: &str| client(t, &h, Some(ip(peer))).unwrap();
        // The first address is written by the client itself: it is not believed by default.
        assert_eq!(find(TrustProxy::Local, "127.0.0.1"), ip("203.0.113.7"));
        assert_eq!(find(TrustProxy::Local, "198.51.100.1"), ip("198.51.100.1"));
        assert_eq!(find(TrustProxy::No, "127.0.0.1"), ip("127.0.0.1"));
        assert_eq!(find(TrustProxy::All, "127.0.0.1"), ip("9.9.9.9"));
        assert_eq!(find(TrustProxy::Hops(2), "127.0.0.1"), ip("203.0.113.7"));
        assert_eq!(client(TrustProxy::Local, &HeaderMap::new(), None), None);
        assert_eq!(group(ip("2001:db8:1:2:3::9")), "2001:db8:1:2::");
    }
}
