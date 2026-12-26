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
/// The server sends a ": heartbeat" line every 15 s. Without any line for this long, the
/// connection counts as cut.
const SILENCE: Duration = Duration::from_secs(45);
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
                let lines = lines_of(BufReader::new(stream));
                let resync = |known: &mut BTreeSet<String>| snapshot(&api, known);
                let again = connected_before.then_some(resync);
                up = follow(&lines, SILENCE, &tx, &mut known, again);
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

/// The lines of a stream, read aside so that silence can be told. The thread ends with the
/// stream, or with its next line once nobody listens.
fn lines_of(mut reader: impl BufRead + Send + 'static) -> Receiver<Option<Vec<u8>>> {
    let (tx, rx) = mpsc::sync_channel(64);
    std::thread::spawn(move || {
        while let Some(line) = read_line(&mut reader) {
            if tx.send(line).is_err() {
                return;
            }
        }
    });
    rx
}

/// One connection, to its end. True when the server said it is connected. `resync` asks for
/// the state, on a connection that is not the first.
fn follow(
    lines: &Receiver<Option<Vec<u8>>>,
    silence: Duration,
    tx: &Sender<Seen>,
    known: &mut BTreeSet<String>,
    mut resync: Option<impl FnMut(&mut BTreeSet<String>) -> Option<Snapshot>>,
) -> bool {
    let mut connected = false;
    // The end of the stream and a silence that is too long end it alike.
    while let Ok(line) = lines.recv_timeout(silence) {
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
                if let Some(resync) = &mut resync {
                    match resync(known) {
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
    fn a_stream_without_a_line_for_too_long_counts_as_cut() {
        let (tx, seen) = mpsc::channel();
        let (send, lines) = mpsc::sync_channel(8);
        let beats = std::thread::spawn(move || {
            send.send(Some(b"data: {\"type\":\"server.connected\"}".to_vec()))
                .unwrap();
            for _ in 0..6 {
                std::thread::sleep(Duration::from_millis(100));
                send.send(Some(b": heartbeat".to_vec())).unwrap();
            }
            // open, and silent from now on
            std::thread::sleep(Duration::from_secs(5));
        });
        let began = Instant::now();
        let none = None::<fn(&mut BTreeSet<String>) -> Option<Snapshot>>;
        let silence = Duration::from_millis(400);
        assert!(follow(&lines, silence, &tx, &mut BTreeSet::new(), none));
        let took = began.elapsed();
        assert!(took >= Duration::from_millis(1000), "beats count: {took:?}");
        assert!(took < Duration::from_secs(3), "{took:?}");
        assert!(matches!(seen.try_recv(), Ok(Seen::Connected)));
        drop(beats);
    }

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
