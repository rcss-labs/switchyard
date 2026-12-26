//! Telemetry to a collector of the owner (docs/api.md, "Telemetry"): the setting, what
//! `telemetry.status`, `telemetry.preview` and `telemetry.test` answer, and the rule for the
//! collector's address.

use crate::model::AgentKind;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::net::{Ipv4Addr, Ipv6Addr};

/// `Settings.telemetry`. `settings.save` replaces the whole of it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TelemetrySettings {
    pub on: bool,
    /// The collector's address; `/v1/metrics` is added to it.
    pub endpoint: String,
    pub names: TelemetryNames,
    pub own: TelemetryOwn,
}

impl Default for TelemetrySettings {
    fn default() -> Self {
        Self {
            on: false,
            endpoint: "http://localhost:4318".into(),
            names: TelemetryNames::default(),
            own: TelemetryOwn::default(),
        }
    }
}

/// Which names may leave; all off until the owner switches them on.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TelemetryNames {
    pub agents: bool,
    /// The last part of a repository's path.
    pub repositories: bool,
    pub hosts: bool,
    /// Tools and subagent types that are not in Core's list of built-in ones.
    pub custom_tools: bool,
}

/// The overrule of Core's finding for a tool that may send its own telemetry. Kept as words so
/// that one of a newer version is not refused when it is read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TelemetryOwn {
    pub claude: String,
    pub codex: String,
}

/// What Core finds decides.
pub const OWN_AUTO: &str = "auto";
/// "Send anyway": nothing is left out.
pub const OWN_SEND: &str = "send";
/// "Leave out": what the tool could send is left out.
pub const OWN_LEAVE: &str = "leave";

impl Default for TelemetryOwn {
    fn default() -> Self {
        Self {
            claude: OWN_AUTO.into(),
            codex: OWN_AUTO.into(),
        }
    }
}

pub const STATE_OFF: &str = "off";
/// On, and the collector took the last send (or nothing was refused yet).
pub const STATE_OK: &str = "ok";
/// The collector does not answer or asks to wait; Core tries again.
pub const STATE_WAITING: &str = "waiting";
/// The collector refused; Core tries again, but the owner has something to change.
pub const STATE_PROBLEM: &str = "problem";

/// The answer of `telemetry.status`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TelemetryStatus {
    /// One of the `STATE_*` words, or one of a newer version.
    pub state: String,
    /// The sentence to show.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_sent_at: Option<DateTime<Utc>>,
    /// What the collector answered last.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_answer: Option<String>,
    /// How many figures (data points) the last send had.
    pub figures: u32,
    /// The request was too large and left the names of agents out.
    pub without_names: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_try_at: Option<DateTime<Utc>>,
    pub tools: Vec<TelemetryTool>,
}

/// What Core found about one tool's own telemetry, after the overrule.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TelemetryTool {
    pub agent: AgentKind,
    pub sends_itself: bool,
    /// Where Core saw it; never a value of a file or of the environment.
    pub why: String,
    /// What Switchyard leaves out for this tool's agents: `LEAVES_*` words.
    pub leaves: Vec<String>,
}

pub const LEAVES_TOKENS: &str = "tokens";
pub const LEAVES_COST: &str = "cost";
/// Tool calls, and with Claude Code subagents too.
pub const LEAVES_TOOL_CALLS: &str = "tool_calls";

/// The answer of `telemetry.preview`: the next request, with nothing sent.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TelemetryPreview {
    /// Added to the address: `/v1/metrics`.
    pub path: String,
    /// The JSON as it would be sent.
    pub body: String,
}

/// The answer of `telemetry.test`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TelemetryTested {
    pub ok: bool,
    /// The HTTP status and the start of the collector's body, or why there is none.
    pub answer: String,
}

const ADDRESS_NOT_ALLOWED: &str = "Use https, or http to this computer.";

/// Why an address may not be a collector's; `None`: it may. It is `https`, or `http` to
/// `localhost` or a loopback address, without a user name, password, query or fragment.
pub fn endpoint_problem(address: &str) -> Option<&'static str> {
    split_address(address)
        .is_none()
        .then_some(ADDRESS_NOT_ALLOWED)
}

/// The address without a trailing `/` and a trailing `/v1/metrics`; `None` for one that
/// `endpoint_problem` refuses.
pub fn endpoint_base(address: &str) -> Option<String> {
    let (origin, path) = split_address(address)?;
    let path = path.trim_end_matches('/');
    let path = path.strip_suffix("/v1/metrics").unwrap_or(path);
    Some(format!("{origin}{}", path.trim_end_matches('/')))
}

/// An allowed address as scheme, host and port, and the path after them.
fn split_address(address: &str) -> Option<(&str, &str)> {
    // A URL parser drops line breaks and reads `\` as `/`: neither may change what was checked.
    let odd = |c: char| c.is_whitespace() || c.is_control() || matches!(c, '?' | '#' | '\\');
    if address.len() > 2048 || address.chars().any(odd) {
        return None;
    }
    let (scheme, rest) = address.split_once("://")?;
    let secure = scheme.eq_ignore_ascii_case("https");
    if !secure && !scheme.eq_ignore_ascii_case("http") {
        return None;
    }
    let authority = &rest[..rest.find('/').unwrap_or(rest.len())];
    let (local, port) = match authority.strip_prefix('[') {
        Some(bracketed) => {
            let (host, port) = bracketed.split_once(']')?;
            let host: Ipv6Addr = host.parse().ok()?;
            let port = match port {
                "" => None,
                port => Some(port.strip_prefix(':')?),
            };
            (host.is_loopback(), port)
        }
        None => {
            let (host, port) = match authority.split_once(':') {
                Some((host, port)) => (host, Some(port)),
                None => (authority, None),
            };
            // No `@` (a user name) and nothing percent-encoded.
            let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_');
            if host.is_empty() || !host.chars().all(plain) {
                return None;
            }
            let loopback = host.parse::<Ipv4Addr>().is_ok_and(|ip| ip.is_loopback());
            (loopback || host.eq_ignore_ascii_case("localhost"), port)
        }
    };
    let digits = |p: &str| p.bytes().all(|b| b.is_ascii_digit()) && p.parse::<u16>().is_ok();
    if port.is_some_and(|p| !digits(p)) || !(secure || local) {
        return None;
    }
    let origin = scheme.len() + "://".len() + authority.len();
    Some(address.split_at(origin))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Settings;
    use serde_json::{json, Value};

    /// Reads one part of the fixture and writes it back: nothing is lost or added.
    fn round_trip<T: serde::de::DeserializeOwned + serde::Serialize>(part: &str) -> T {
        let text = include_str!("../tests/fixtures/telemetry.json");
        let whole: Value = serde_json::from_str(text).unwrap();
        let read: T = serde_json::from_value(whole[part].clone()).unwrap();
        assert_eq!(serde_json::to_value(&read).unwrap(), whole[part], "{part}");
        read
    }

    #[test]
    fn the_settings_read_as_the_fixture() {
        let settings: TelemetrySettings = round_trip("settings");
        assert!(settings.on && settings.names.agents);
        assert_eq!(settings.own.codex, OWN_LEAVE);
        let status: TelemetryStatus = round_trip("status");
        assert_eq!(status.state, STATE_WAITING);
        assert_eq!(status.tools[0].leaves, [LEAVES_TOKENS, LEAVES_COST]);
        let preview: TelemetryPreview = round_trip("preview");
        assert_eq!(preview.path, "/v1/metrics");
        let tested: TelemetryTested = round_trip("tested");
        assert!(tested.ok);
    }

    #[test]
    fn settings_without_telemetry_have_it_off() {
        let old: Settings = serde_json::from_value(json!({"poll_interval_seconds": 300})).unwrap();
        assert!(!old.telemetry.on);
        assert_eq!(old.telemetry.endpoint, "http://localhost:4318");
        assert_eq!(old.telemetry.names, TelemetryNames::default());
        assert_eq!(old.telemetry.own.claude, OWN_AUTO);
        assert_eq!(old.telemetry.own.codex, OWN_AUTO);
        assert_eq!(Settings::default().telemetry, old.telemetry);
    }

    #[test]
    fn a_word_of_a_newer_version_is_kept() {
        let settings: TelemetrySettings =
            serde_json::from_value(json!({"own": {"claude": "ask"}})).unwrap();
        assert_eq!(settings.own.claude, "ask");
        assert_eq!(settings.own.codex, OWN_AUTO);
        let status: TelemetryStatus = serde_json::from_value(json!({"state": "paused"})).unwrap();
        assert_eq!(status.state, "paused");
    }

    #[test]
    fn an_address_is_https_or_this_computer() {
        for address in [
            "http://localhost:4318",
            "http://127.0.0.1:4318/",
            "http://[::1]:4318",
            "HTTP://LOCALHOST:4318",
            "https://otel.example.com",
            "https://otel.example.com/otlp",
        ] {
            assert_eq!(endpoint_problem(address), None, "{address}");
        }
        let long = format!("https://example.com/{}", "a".repeat(2049 - 20));
        assert_eq!(long.len(), 2049);
        for address in [
            "",
            "http://example.com",
            "http://localhost.evil.example",
            "http://127.0.0.1.evil.example",
            "https://user:pw@host",
            "http://evil.example\\@localhost",
            "http://localhost@evil.example",
            "file:///x",
            "localhost:4318",
            "http://localhost:4318\n",
            "http://local\nhost:4318",
            "https://otel.example.com?x=1",
            "https://otel.example.com#x",
            "https://",
            "http://localhost:port",
            "http://[::1",
            "http://[::ffff:127.0.0.1]:4318",
            "http://127.1",
            "http://2130706433",
            "http://0x7f.0.0.1",
            "http://%6cocalhost",
            "https:///host",
            "https://host:",
            &long,
        ] {
            assert_eq!(
                endpoint_problem(address),
                Some("Use https, or http to this computer."),
                "{address}"
            );
            assert_eq!(endpoint_base(address), None, "{address}");
        }
    }

    #[test]
    fn the_base_ends_before_v1() {
        for (address, base) in [
            ("http://localhost:4318", "http://localhost:4318"),
            ("http://localhost:4318/", "http://localhost:4318"),
            ("http://localhost:4318/v1/metrics", "http://localhost:4318"),
            ("http://localhost:4318/v1/metrics/", "http://localhost:4318"),
            (
                "https://example.com/otlp/v1/metrics",
                "https://example.com/otlp",
            ),
            ("https://example.com/otlp/", "https://example.com/otlp"),
            ("https://v1/metrics", "https://v1/metrics"),
        ] {
            assert_eq!(endpoint_base(address).as_deref(), Some(base), "{address}");
        }
    }
}
