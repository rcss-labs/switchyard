//! The server's event stream, read on a thread of its own. It is cut now and then, and what
//! happens while it is away is not sent again: after each new connection the state is asked for.

use super::server::Api;
use super::translate::{is_id, Seen, SessionNow, Snapshot};
use serde_json::Value;
use std::collections::BTreeSet;
use std::io::{BufRead, BufReader};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// The kinds that are read. Each is named on its own: a comma does not work. `server.connected`
/// comes first all the same, and the real server refuses a request that names it.
const TYPES: &[&str] = &[
    "session.created",
    "session.execution.started",
    "session.execution.succeeded",
    "session.execution.failed",
    "session.execution.interrupted",
    "session.tool.input.started",
    "session.tool.called",
    "session.tool.success",
    "session.tool.failed",
    "session.text.ended",
    "session.step.started",
    "session.usage.updated",
    "permission.asked",
    "permission.replied",
    "form.created",
    "form.replied",
    "form.cancelled",
];
/// Longest line of the stream. A longer one is left out.
const MAX_EVENT: usize = 16 << 20;
const RETRY: Duration = Duration::from_secs(5);
/// Sessions asked about after a new connection, at most.
const MAX_SESSIONS: usize = 200;

/// Reads until `stop` is set or nobody listens. The first thing sent is `Connected`.
pub fn read(api: Api, root: String, stop: Arc<AtomicBool>) -> Receiver<Seen> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let path = format!("/api/event?types={}", TYPES.join("&types="));
        let mut known = BTreeSet::from([root]);
        let mut connected_before = false;
        let mut up = false;
        while !stop.load(Ordering::SeqCst) {
            let began = Instant::now();
            if let Some(stream) = api.stream(&path) {
                let mut lines = BufReader::new(stream);
                up = follow(&api, &mut lines, &tx, &mut known, connected_before);
                connected_before |= up;
            }
            if std::mem::take(&mut up) && tx.send(Seen::Cut).is_err() {
                return;
            }
            // Until the first connection the server is only starting.
            let pause = if connected_before {
                RETRY
            } else {
                Duration::from_millis(100)
            };
            while began.elapsed() < pause && !stop.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(50));
            }
        }
    });
    rx
}

/// One connection, to its end. True when the server said it is connected.
fn follow(
    api: &Api,
    lines: &mut impl BufRead,
    tx: &Sender<Seen>,
    known: &mut BTreeSet<String>,
    again: bool,
) -> bool {
    let mut connected = false;
    while let Some(line) = read_line(lines) {
        // Comments and the blank lines between events carry nothing.
        let Some(data) = line.as_deref().map(|l| l.strip_prefix(b"data:")) else {
            if tx.send(Seen::Unreadable).is_err() {
                break;
            }
            continue;
        };
        let Some(data) = data else { continue };
        let seen = match serde_json::from_slice::<Value>(data) {
            Ok(event) if event["type"] == "server.connected" => {
                connected = true;
                if again {
                    match snapshot(api, known) {
                        Some(snapshot) => Seen::Resync(snapshot),
                        // The state is unknown: connect once more and ask again.
                        None => break,
                    }
                } else {
                    Seen::Connected
                }
            }
            Ok(event) => {
                let data = &event["data"];
                let session = data["sessionID"]
                    .as_str()
                    .or_else(|| data["form"]["sessionID"].as_str());
                if let Some(session) = session.filter(|s| is_id(s)) {
                    known.insert(session.to_string());
                }
                Seen::Event(event)
            }
            Err(_) => Seen::Unreadable,
        };
        if tx.send(seen).is_err() {
            break;
        }
    }
    connected
}

/// The next line without its end; `Some(None)` for one that was too long, `None` at the end.
fn read_line(reader: &mut impl BufRead) -> Option<Option<Vec<u8>>> {
    let mut line = Vec::new();
    let mut long = false;
    loop {
        let buf = match reader.fill_buf() {
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            other => other.ok()?,
        };
        if buf.is_empty() {
            return None;
        }
        let end = buf.iter().position(|b| *b == b'\n');
        let take = end.unwrap_or(buf.len());
        long |= line.len() + take > MAX_EVENT;
        if !long {
            line.extend_from_slice(&buf[..take]);
        }
        reader.consume(take + usize::from(end.is_some()));
        if end.is_some() {
            if line.last() == Some(&b'\r') {
                line.pop();
            }
            return Some((!long).then_some(line));
        }
    }
}

/// The body of a successful answer's `data`.
fn data_of(api: &Api, path: &str) -> Option<Value> {
    match api.get(path) {
        Some((200, mut body)) => Some(body["data"].take()),
        _ => None,
    }
}

fn list_of(api: &Api, path: &str) -> Option<Vec<Value>> {
    match data_of(api, path)? {
        Value::Array(list) => Some(list),
        _ => None,
    }
}

/// What runs now, and of every known session and its children what it asks and has used. `None`
/// when the server did not say what runs.
pub fn snapshot(api: &Api, known: &mut BTreeSet<String>) -> Option<Snapshot> {
    let active: BTreeSet<String> = data_of(api, "/api/session/active")?
        .as_object()?
        .keys()
        .filter(|id| is_id(id))
        .cloned()
        .collect();
    known.extend(active.iter().cloned());
    let mut ask: Vec<String> = known.iter().cloned().collect();
    let mut sessions = Vec::new();
    let mut at = 0;
    while at < ask.len().min(MAX_SESSIONS) {
        let id = ask[at].clone();
        at += 1;
        let base = format!("/api/session/{id}");
        sessions.push(SessionNow {
            info: data_of(api, &base),
            permissions: list_of(api, &format!("{base}/permission")),
            forms: list_of(api, &format!("{base}/form")),
            id: id.clone(),
        });
        let children = list_of(api, &format!("/api/session?parentID={id}")).unwrap_or_default();
        for child in children {
            // Only what says it is a child of this one: the query may not be heeded.
            if child["parentID"] != id.as_str() {
                continue;
            }
            if let Some(child) = child["id"].as_str().filter(|c| is_id(c)) {
                if known.insert(child.to_string()) {
                    ask.push(child.to_string());
                }
            }
        }
    }
    Some(Snapshot { active, sessions })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_that_is_too_long_is_left_out_and_the_next_one_is_read() {
        let mut text = vec![b'a'; MAX_EVENT + 1];
        text.extend_from_slice(b"\ndata: 1\r\n");
        let mut reader = BufReader::new(&text[..]);
        assert_eq!(read_line(&mut reader), Some(None));
        assert_eq!(read_line(&mut reader), Some(Some(b"data: 1".to_vec())));
        assert_eq!(read_line(&mut reader), None);
    }
}
