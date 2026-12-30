//! Addresses that the integrated browser may open.

use std::collections::HashSet;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::sync::Mutex;
use std::time::{Duration, SystemTime};
use url::Url;

/// Web server started by an agent.
#[derive(Debug, Clone)]
pub struct Server {
    /// Different at each start, even at the same address.
    pub id: String,
    pub port: u16,
    pub url: String,
    at: SystemTime,
}

/// On a server shared by several people, the browser runs in the network of the server: its private
/// addresses stay closed, except the ports opened by the agents of the conversation.
#[derive(Debug, Default)]
pub struct Policy {
    pub private_allowed: bool,
    ports: Mutex<HashSet<u16>>,
    /// Last server started by an agent.
    last: Mutex<Option<Server>>,
}

fn private(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(a) => private4(a),
        IpAddr::V6(a) => match a.to_ipv4_mapped() {
            Some(v4) => private4(v4),
            None => private6(a),
        },
    }
}

fn private4(a: Ipv4Addr) -> bool {
    let shared = a.octets()[0] == 100 && a.octets()[1] & 0xc0 == 64;
    a.is_loopback()
        || a.is_private()
        || a.is_link_local()
        || a.is_unspecified()
        || a.is_broadcast()
        || a.is_multicast()
        || shared
}

fn private6(a: Ipv6Addr) -> bool {
    let first = a.segments()[0];
    a.is_loopback()
        || a.is_unspecified()
        || a.is_multicast()
        || first & 0xfe00 == 0xfc00
        || first & 0xffc0 == 0xfe80
}

/// Whether an address designates this computer.
pub(crate) fn local(url: &Url) -> bool {
    match url.host() {
        Some(url::Host::Domain(d)) => d == "localhost" || d.ends_with(".localhost"),
        Some(url::Host::Ipv4(a)) => a.is_loopback() || a.is_unspecified(),
        Some(url::Host::Ipv6(a)) => a.is_loopback() || a.is_unspecified(),
        None => false,
    }
}

impl Policy {
    pub fn new(private_allowed: bool) -> Self {
        Self {
            private_allowed,
            ports: Mutex::default(),
            last: Mutex::default(),
        }
    }

    /// Opens a port of this computer: an agent started a server there.
    pub fn open_port(&self, port: u16) {
        let mut p = self.ports.lock().unwrap_or_else(|e| e.into_inner());
        p.insert(port);
    }

    /// An agent started a server: its port is opened, and its address is kept for the persons who
    /// come after the event.
    pub fn announce(&self, port: u16, url: &str) -> Server {
        self.open_port(port);
        let at = SystemTime::now();
        let ms = at.duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default().as_millis();
        let new = Server {
            id: format!("{port}-{ms}"),
            port,
            url: url.into(),
            at,
        };
        *self.last.lock().unwrap_or_else(|e| e.into_inner()) = Some(new.clone());
        new
    }

    /// Server started during the last two minutes.
    pub fn recent_server(&self) -> Option<Server> {
        let last = self.last.lock().unwrap_or_else(|e| e.into_inner());
        let recent = |s: &&Server| s.at.elapsed().is_ok_and(|t| t < Duration::from_secs(120));
        last.as_ref().filter(recent).cloned()
    }

    pub async fn check(&self, address: &str) -> Result<(), String> {
        let url = Url::parse(address).map_err(|_| format!("Invalid address: {address}"))?;
        match url.scheme() {
            "http" | "https" | "ws" | "wss" => {}
            // Made by the page itself.
            "data" | "blob" => return Ok(()),
            "about" if address == "about:blank" => return Ok(()),
            s => return Err(format!("The browser does not open {s}: addresses")),
        }
        if self.private_allowed {
            return Ok(());
        }
        let port = url.port_or_known_default().unwrap_or(0);
        let opened = |p| {
            let ports = self.ports.lock().unwrap_or_else(|e| e.into_inner());
            ports.contains(&p)
        };
        if local(&url) && opened(port) {
            return Ok(());
        }
        let refused = || {
            Err(format!(
                "{} is a private address of the server",
                url.host_str().unwrap_or("")
            ))
        };
        let host = match url.host() {
            Some(url::Host::Ipv4(a)) if private4(a) => return refused(),
            Some(url::Host::Ipv6(a)) if private(IpAddr::V6(a)) => return refused(),
            Some(url::Host::Domain(d)) => d.to_string(),
            Some(_) => return Ok(()),
            None => return Err(format!("Invalid address: {address}")),
        };
        let found = tokio::net::lookup_host((host.as_str(), port)).await;
        if found.is_ok_and(|mut all| all.any(|a| private(a.ip()))) {
            return refused();
        }
        Ok(())
    }
}
