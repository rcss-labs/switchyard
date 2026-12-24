//! The words of "Left running".

use crate::copies::visible;
use crate::machine::format_bytes;
use crate::viewmodel::{relative_time, state_label};
use chrono::{DateTime, Utc};
use switchyard_proto::*;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub id: String,
    pub title: String,
    pub facts: String,
    pub whose: String,
    pub session: Option<String>,
    /// Words and address of a button for each port, on this computer only.
    pub open: Vec<(String, String)>,
    /// For a row of another computer: what to copy.
    pub address: Option<String>,
    /// For a row of a host: the host, the target as the host sees it (none: itself) and the port
    /// that "Open here" brings to this computer.
    pub here: Option<(String, Option<String>, u16)>,
    pub force: bool,
}

fn port_words(port: &Port) -> String {
    match port.open_to_network {
        true => format!(
            "port {}, all addresses: reachable from the network",
            port.port
        ),
        false => format!("{}:{}", visible(&port.address), port.port),
    }
}

fn whose(row: &RunningRow) -> String {
    let who = match (&row.session_id, &row.session_name) {
        (None, _) => return "no agent".into(),
        (Some(_), None) => "an agent that was removed".into(),
        (Some(_), Some(name)) => {
            let state = row
                .session_state
                .map(|s| format!(", {}", state_label(s).to_lowercase()));
            format!("{}{}", visible(name), state.unwrap_or_default())
        }
    };
    let who = match row.ended_at {
        Some(at) => {
            let day = at.with_timezone(&chrono::Local).format("%-d %B");
            format!("{who} \u{b7} it ended on {day}")
        }
        None => who,
    };
    match row.by {
        // Without the mark, the folder is all that says so.
        RunningBy::Folder => format!("stands in the folder of {who}"),
        _ => who,
    }
}

fn open_buttons(ports: &[Port]) -> Vec<(String, String)> {
    let several = ports.len() > 1;
    ports
        .iter()
        .map(|p| {
            let address = visible(&p.address);
            // What listens on every address, or on this computer, is reached by its name.
            let at = match address.as_str() {
                "" | "*" | "0.0.0.0" | "::" | "127.0.0.1" | "::1" => "localhost".into(),
                v6 if v6.contains(':') => format!("[{v6}]"),
                _ => address,
            };
            let words = match several {
                true => format!("Open :{}", p.port),
                false => "Open".into(),
            };
            (words, format!("http://{at}:{}", p.port))
        })
        .collect()
}

pub fn rows(running: &Running, now: DateTime<Utc>) -> Vec<Row> {
    running
        .rows
        .iter()
        .map(|row| {
            let mut title = vec![visible(&row.name)];
            title.extend(row.ports.iter().map(port_words));
            if row.ports.is_empty() {
                title.push("no port".into());
            }
            let mut facts = vec![];
            if let Some(host) = &row.host {
                facts.push(format!("on {}", visible(host)));
            }
            if let Some(container) = &row.container {
                facts.push(format!("container of {}", visible(&container.image)));
            }
            if !row.chain.is_empty() {
                let chain: Vec<String> = row.chain.iter().map(|c| visible(c)).collect();
                facts.push(chain.join(" > "));
            }
            if let Some(since) = row.since {
                facts.push(format!("started {}", relative_time(since, now)));
            }
            if let Some(bytes) = row.memory_bytes {
                facts.push(format_bytes(bytes as f64));
            }
            match row.below {
                Some(1) => facts.push("1 process below it will go on".into()),
                Some(n) if n > 1 => facts.push(format!("{n} processes below it will go on")),
                _ => {}
            }
            let port = row.ports.first();
            let local = row.host.is_none();
            Row {
                id: row.id.clone(),
                title: title.join(" \u{b7} "),
                facts: facts.join(" \u{b7} "),
                whose: whose(row),
                session: row
                    .session_name
                    .is_some()
                    .then(|| row.session_id.clone())
                    .flatten(),
                open: match local {
                    true => open_buttons(&row.ports),
                    false => vec![],
                },
                address: port
                    .filter(|_| !local)
                    .map(|p| format!("{}:{}", visible(&p.address), p.port)),
                here: port.zip(row.host.clone()).map(|(p, host)| {
                    let own = matches!(
                        p.address.as_str(),
                        "" | "*" | "0.0.0.0" | "::" | "127.0.0.1" | "::1"
                    );
                    (host, (!own).then(|| p.address.clone()), p.port)
                }),
                force: row.can_force,
            }
        })
        .collect()
}

/// What an agent's row says of its servers.
pub fn count(running: u32) -> Option<String> {
    match running {
        0 => None,
        1 => Some("1 server".into()),
        n => Some(format!("{n} servers")),
    }
}

pub fn not_listed(running: &Running) -> Vec<String> {
    running
        .not_listed
        .iter()
        .map(|h| format!("Not listed: {}. Update Switchyard there.", visible(h)))
        .chain(running.notes.iter().map(|n| visible(n)))
        .collect()
}

/// The rows while the pointer is over them: those of `before` keep their place, so that no other
/// comes under it. True: the row is gone and only holds its place. New rows go last.
pub fn held(before: &[Row], now: Vec<Row>) -> Vec<(Row, bool)> {
    let mut rest = now;
    let mut held: Vec<(Row, bool)> = before
        .iter()
        .map(|row| match rest.iter().position(|r| r.id == row.id) {
            Some(at) => (rest.remove(at), false),
            None => (row.clone(), true),
        })
        .collect();
    held.extend(rest.into_iter().map(|row| (row, false)));
    held
}
