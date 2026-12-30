//! Finds the web servers started by the commands of an agent, to open them in the integrated browser.

use crate::ToolEnv;
use regex::Regex;
use serde_json::json;
use std::collections::BTreeMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::LazyLock;
use std::time::Duration;
use tokio::net::TcpStream;
use vibeflow_node_api::events::StreamEvent;
use vibeflow_node_api::runtime::ToolCallContext;

static ADDRESS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(https?)://(localhost|127\.0\.0\.1|0\.0\.0\.0|\[::1?\]):(\d{2,5})(/[\w\-./?=&%]*)?").expect("regex")
});
static PORT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:\b(?:port|localhost|127\.0\.0\.1|0\.0\.0\.0)\b|\[::1?\])[\s:=]*(\d{4,5})\b").expect("regex")
});
static COLOURS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new("\x1b\\[[0-9;?]*[A-Za-z]").expect("regex"));
/// Ports written in a command: `-p 8000`, `http.server 8000`, `PORT=3000`.
static NUMBERS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b\d{4,5}\b").expect("regex"));

/// Addresses that a text announces, by port.
pub(crate) fn announced(text: &str) -> BTreeMap<u16, String> {
    let text = COLOURS.replace_all(text, "");
    let mut out = BTreeMap::new();
    let port = |t: &str| t.parse::<u16>().ok().filter(|p| *p >= 80);
    for c in ADDRESS.captures_iter(&text) {
        if let Some(p) = port(&c[3]) {
            let path = c.get(4).map_or("/", |m| m.as_str());
            let path = path.trim_end_matches(['.', '?', '&']);
            let path = if path.is_empty() { "/" } else { path };
            let url = format!("{}://localhost:{p}{path}", &c[1]);
            out.entry(p).or_insert(url);
        }
    }
    for c in PORT.captures_iter(&text) {
        if let Some(p) = port(&c[1]) {
            out.entry(p)
                .or_insert_with(|| format!("http://localhost:{p}/"));
        }
    }
    out
}

async fn answers(port: u16) -> bool {
    for ip in [IpAddr::V4(Ipv4Addr::LOCALHOST), Ipv6Addr::LOCALHOST.into()] {
        let at = SocketAddr::new(ip, port);
        let c = tokio::time::timeout(Duration::from_millis(300), TcpStream::connect(at));
        if matches!(c.await, Ok(Ok(_))) {
            return true;
        }
    }
    false
}

/// Watches one command.
pub(crate) struct Watch {
    /// Ports of the command that nobody used before it.
    candidates: Vec<u16>,
    known: Vec<u16>,
}

impl Watch {
    pub(crate) async fn before(command: &str) -> Self {
        let mut candidates = vec![];
        for m in NUMBERS.find_iter(command).take(20) {
            if let Ok(p) = m.as_str().parse::<u16>()
                && p >= 1024
                && !candidates.contains(&p)
                && !answers(p).await
            {
                candidates.push(p);
            }
        }
        Self {
            candidates,
            known: vec![],
        }
    }

    /// Whether the command names a port that waits for its server.
    pub(crate) fn expects(&self) -> bool {
        !self.candidates.is_empty()
    }

    /// New servers of the command, from what it wrote so far.
    pub(crate) async fn look(&mut self, output: &str) -> Vec<(u16, String)> {
        let mut seen = announced(output);
        for p in &self.candidates {
            seen.entry(*p)
                .or_insert_with(|| format!("http://localhost:{p}/"));
        }
        let mut out = vec![];
        for (port, url) in seen {
            if !self.known.contains(&port) && answers(port).await {
                self.known.push(port);
                out.push((port, url));
            }
        }
        out
    }
}

/// Tells the ChatBot, which opens the side panel at this address.
pub(crate) fn tell(env: &ToolEnv, ctx: &ToolCallContext, port: u16, url: &str) {
    let s = env.browsers.policy(&ctx.chat_id).announce(port, url);
    ctx.emit(StreamEvent::new("localServer", json!({"url": s.url, "port": s.port, "id": s.id})));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_silent_server_is_found_by_the_port_of_its_command() {
        let free = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = free.local_addr().unwrap().port();
        drop(free);
        let mut w = Watch::before(&format!("serve --port {port}")).await;
        assert!(w.look("").await.is_empty());
        let _l = tokio::net::TcpListener::bind(("127.0.0.1", port)).await.unwrap();
        assert_eq!(w.look("").await, [(port, format!("http://localhost:{port}/"))]);
        assert!(w.look("").await.is_empty(), "announced once");
        // Used before the command: it is not its server.
        assert!(Watch::before(&format!("curl localhost:{port}")).await.look("").await.is_empty());
    }

    #[test]
    fn addresses_in_the_output_of_servers() {
        let vite = "  \x1b[32m➜\x1b[39m  Local:   \x1b[36mhttp://localhost:\x1b[1m5173\x1b[22m/\x1b[39m\n  Network: use --host";
        assert_eq!(announced(vite)[&5173], "http://localhost:5173/");
        let py = "Serving HTTP on 0.0.0.0 port 8000 (http://0.0.0.0:8000/) ...";
        assert_eq!(announced(py)[&8000], "http://localhost:8000/");
        assert_eq!(announced("Server listening on port 3000")[&3000], "http://localhost:3000/");
        assert_eq!(announced("Listening on [::]:8080")[&8080], "http://localhost:8080/");
        assert_eq!(announced("docs: http://127.0.0.1:7000/docs.")[&7000], "http://localhost:7000/docs");
        assert!(announced("see https://example.com:8443/ in 2026").is_empty());
    }
}
