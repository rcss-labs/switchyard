//! Tunnels to what runs elsewhere: what a row says and does. No GTK.

use crate::plan::{each, plain, replace_unknown, when};
use chrono::{DateTime, FixedOffset};
use serde_json::Value;
use std::collections::HashMap;
use switchyard_proto::tunnels::{Tunnel, TunnelOpen, TunnelState, Tunnels};

/// The most tries Core makes to bring a tunnel back.
const TRIES: u32 = 5;
/// Ports that usually speak HTTP: only for these "Open" is offered.
const WEB: [u16; 15] = [
    80, 443, 3000, 3001, 4000, 4200, 5000, 5173, 8000, 8080, 8081, 8443, 8888, 9000, 9090,
];

pub fn supported(capabilities: &[String]) -> bool {
    let wanted = switchyard_proto::CAPABILITY_TUNNELS;
    capabilities.iter().any(|c| c == wanted)
}

/// The list as the app holds it, with the states of a later Core by their words.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Read {
    tunnels: Tunnels,
    words: HashMap<String, String>,
}

impl std::ops::Deref for Read {
    type Target = Tunnels;
    fn deref(&self) -> &Tunnels {
        &self.tunnels
    }
}

pub fn read(mut value: Value) -> Result<Read, String> {
    let mut words = HashMap::new();
    for list in ["open", "earlier"] {
        for tunnel in each(&mut value, list) {
            if let Some(word) = replace_unknown::<TunnelState>(tunnel, "state", "lost") {
                let id = tunnel["id"].as_str().unwrap_or_default().to_string();
                words.insert(id, word);
            }
        }
    }
    let tunnels =
        serde_json::from_value(value).map_err(|e| format!("The tunnels could not be read: {e}"))?;
    Ok(Read { tunnels, words })
}

impl Read {
    pub fn state_words(&self, tunnel: &Tunnel, now: DateTime<FixedOffset>) -> String {
        if let Some(word) = self.words.get(&tunnel.id) {
            return word.clone();
        }
        let why = tunnel.reason.as_deref().map(|r| plain(r, 160));
        if tunnel.state == TunnelState::Reconnecting && tunnel.tries.is_none() {
            let host = plain(&tunnel.host, 60);
            let said = format!("waits for the connection to {host}");
            return match why {
                Some(why) => format!("{said} \u{b7} {why}"),
                None => said,
            };
        }
        let said = match tunnel.state {
            TunnelState::Connecting => "connecting".into(),
            TunnelState::Open => match tunnel.since {
                Some(since) => format!("open since {}", when(since, now)),
                None => "open".into(),
            },
            TunnelState::Reconnecting => {
                let try_ = tunnel.tries.unwrap_or(1);
                format!("reconnecting, try {try_} of {TRIES}")
            }
            TunnelState::Lost => "lost".into(),
            TunnelState::Closed => "closed".into(),
        };
        match why {
            Some(why) => format!("{said} \u{b7} {why}"),
            None => said,
        }
    }
}

fn target(tunnel: &Tunnel) -> String {
    format!("{}:{}", plain(&tunnel.target_host, 80), tunnel.target_port)
}

pub fn address(tunnel: &Tunnel) -> Option<String> {
    tunnel.local_port.map(|port| format!("127.0.0.1:{port}"))
}

pub fn route(tunnel: &Tunnel) -> String {
    let through = format!("{} through {}", target(tunnel), plain(&tunnel.host, 60));
    match address(tunnel) {
        Some(address) => format!("{address} \u{2192} {through}"),
        None => through,
    }
}

pub fn name(tunnel: &Tunnel) -> String {
    match tunnel.name.as_deref().filter(|n| !n.is_empty()) {
        Some(name) => plain(name, 80),
        None => format!("{} through {}", target(tunnel), plain(&tunnel.host, 60)),
    }
}

/// The row for a target on a host: the open ones first. No target is the host itself.
pub fn find<'a>(read: &'a Read, host: &str, target: Option<&str>, port: u16) -> Option<&'a Tunnel> {
    let target = target.unwrap_or("127.0.0.1");
    let mut rows = read.open.iter().chain(&read.earlier);
    rows.find(|t| t.host == host && t.target_host == target && t.target_port == port)
}

/// The address a browser opens for a tunnel the owner asked to open, whatever its port.
pub fn open_url(tunnel: &Tunnel) -> Option<String> {
    let port = tunnel
        .local_port
        .filter(|_| tunnel.state == TunnelState::Open)?;
    let scheme = match tunnel.target_port {
        443 | 8443 => "https",
        _ => "http",
    };
    Some(format!("{scheme}://127.0.0.1:{port}/"))
}

/// What "Open" opens in the browser.
pub fn web_url(tunnel: &Tunnel) -> Option<String> {
    let port = tunnel.local_port?;
    if tunnel.state != TunnelState::Open || !WEB.contains(&tunnel.target_port) {
        return None;
    }
    let scheme = if [443, 8443].contains(&tunnel.target_port) {
        "https"
    } else {
        "http"
    };
    Some(format!("{scheme}://127.0.0.1:{port}/"))
}

/// What "Tell an agent" puts into the message field.
pub fn telling(tunnel: &Tunnel) -> Option<String> {
    let address = address(tunnel)?;
    Some(format!("{} is reachable at {address}.", name(tunnel)))
}

/// The form of "New tunnel", checked as Core checks it.
pub fn check(
    host: &str,
    target_host: &str,
    target_port: &str,
    local_port: &str,
    name: &str,
) -> Result<TunnelOpen, String> {
    if host.is_empty() {
        return Err("Choose the host.".into());
    }
    let target = target_host.trim();
    let allowed = |c: char| c.is_ascii_alphanumeric() || ".-:_".contains(c);
    if target.len() > 253 || target.starts_with('-') || !target.chars().all(allowed) {
        return Err("The target is a name or an address: letters, digits, . - : _".into());
    }
    let port = |text: &str| text.trim().parse::<u16>().ok().filter(|p| *p > 0);
    let Some(target_port) = port(target_port) else {
        return Err("The port is a number from 1 to 65535.".into());
    };
    let local = local_port.trim();
    let local_port = match local.is_empty() {
        true => None,
        false => Some(port(local).ok_or("The local port is a number from 1 to 65535.")?),
    };
    if name.trim().chars().count() > 100 {
        return Err("The name has at most 100 characters.".into());
    }
    let some = |text: &str| (!text.is_empty()).then(|| text.to_string());
    Ok(TunnelOpen {
        host: host.into(),
        target_host: some(target),
        target_port,
        local_port,
        name: some(name.trim()),
    })
}
