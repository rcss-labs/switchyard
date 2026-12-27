//! The server's event stream, read on a thread of its own. It is cut now and then, and what
//! happens while it is away is not sent again: after each new connection the state is asked for.

use super::server::Api;
use super::translate::{is_id, Seen, SessionNow, Snapshot};
use serde_json::Value;
use std::collections::BTreeSet;
use std::io::{BufRead, BufReader};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender, TrySendError};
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
const MAX_EVENT: usize = 1 << 20;
/// Most entries waiting between the reader and `yard run`.
const QUEUE_EVENTS: usize = 256;
/// Most bytes waiting in that queue. The reader waits before it adds an entry that would pass it.
const QUEUE_BYTES: usize = 16 << 20;
/// What a state from the server counts for in the queue.
const RESYNC_CHARGE: usize = 4 << 20;
/// How often a waiting reader looks again whether there is room, or whether the run stops.
const WAIT_STEP: Duration = Duration::from_millis(10);
const RETRY: Duration = Duration::from_secs(5);
/// The server sends a ": heartbeat" line every 15 s. Without any line for this long, the
/// connection counts as cut.
const SILENCE: Duration = Duration::from_secs(45);
/// Sessions asked about after a new connection, at most.
const MAX_SESSIONS: usize = 200;
/// Connections in a row that are given up because a list cannot be read. At `RETRY` apart this
/// is past the time after which Core hears that nothing can be seen. The last one is taken as it
/// is, so that a list that is never given does not leave the agent without events for good.
const UNREAD_TRIES: u32 = 8;

/// The producing end of the queue. Only the reader thread puts, so a check of the byte count
/// followed by the add cannot be overtaken.
pub struct Queue {
    tx: SyncSender<(usize, Seen)>,
    queued: Arc<AtomicUsize>,
    stop: Arc<AtomicBool>,
    gone: Arc<AtomicBool>,
}

/// The consuming end. Dropping it tells a waiting reader that nobody listens.
pub struct Events {
    rx: Receiver<(usize, Seen)>,
    queued: Arc<AtomicUsize>,
    gone: Arc<AtomicBool>,
}

fn queue(stop: Arc<AtomicBool>) -> (Queue, Events) {
    let (tx, rx) = mpsc::sync_channel(QUEUE_EVENTS);
    let queued = Arc::new(AtomicUsize::new(0));
    let gone = Arc::new(AtomicBool::new(false));
    (
        Queue {
            tx,
            queued: queued.clone(),
            stop,
            gone: gone.clone(),
        },
        Events { rx, queued, gone },
    )
}

impl Queue {
    fn ended(&self) -> bool {
        self.stop.load(Ordering::SeqCst) || self.gone.load(Ordering::SeqCst)
    }

    /// Adds an entry of `size` bytes, waiting while the queue is full. False when the run
    /// stops or nobody listens; the entry is then not in the queue.
    pub fn put(&self, size: usize, seen: Seen) -> bool {
        loop {
            if self.ended() {
                return false;
            }
            let queued = self.queued.load(Ordering::SeqCst);
            if queued == 0 || queued + size <= QUEUE_BYTES {
                break;
            }
            std::thread::sleep(WAIT_STEP);
        }
        self.queued.fetch_add(size, Ordering::SeqCst);
        let mut item = (size, seen);
        loop {
            match self.tx.try_send(item) {
                Ok(()) => return true,
                Err(TrySendError::Full(back)) if !self.ended() => {
                    item = back;
                    std::thread::sleep(WAIT_STEP);
                }
                Err(_) => {
                    self.queued.fetch_sub(size, Ordering::SeqCst);
                    return false;
                }
            }
        }
    }
}

impl Events {
    pub fn recv_timeout(&self, limit: Duration) -> Result<Seen, RecvTimeoutError> {
        let (size, seen) = self.rx.recv_timeout(limit)?;
        self.queued.fetch_sub(size, Ordering::SeqCst);
        Ok(seen)
    }

    pub fn queued(&self) -> usize {
        self.queued.load(Ordering::SeqCst)
    }
}

impl Drop for Events {
    fn drop(&mut self) {
        self.gone.store(true, Ordering::SeqCst);
    }
}

/// Reads until `stop` is set or nobody listens. The first thing sent is `Connected`.
pub fn read(api: Api, root: String, stop: Arc<AtomicBool>) -> Events {
    let (out, events) = queue(stop.clone());
    std::thread::spawn(move || {
        let path = format!("/api/event?types={}", TYPES.join("&types="));
        let mut known = BTreeSet::from([root]);
        let mut connected_before = false;
        let mut up = false;
        let mut unread = 0;
        while !stop.load(Ordering::SeqCst) {
            let began = Instant::now();
            if let Some(stream) = api.stream(&path) {
                let lines = lines_of(BufReader::new(stream));
                let resync = |known: &mut BTreeSet<String>| {
                    let now = snapshot(&api, known)?;
                    unread = if now.unread { unread + 1 } else { 0 };
                    match unread {
                        0 => Some(now),
                        UNREAD_TRIES.. => {
                            unread = 0;
                            Some(now)
                        }
                        _ => None,
                    }
                };
                up = follow(&lines, SILENCE, &out, &mut known, !connected_before, resync);
                connected_before |= up;
            }
            if std::mem::take(&mut up) && !out.put(0, Seen::Cut) {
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
    events
}

/// The lines of a stream, read aside so that silence can be told. The thread ends with the
/// stream, or with its next line once nobody listens.
fn lines_of(mut reader: impl BufRead + Send + 'static) -> Receiver<Option<Vec<u8>>> {
    let (tx, rx) = mpsc::sync_channel(4);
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
/// the state when the connection is not the first, and after a line that was too long.
fn follow(
    lines: &Receiver<Option<Vec<u8>>>,
    silence: Duration,
    out: &Queue,
    known: &mut BTreeSet<String>,
    first: bool,
    mut resync: impl FnMut(&mut BTreeSet<String>) -> Option<Snapshot>,
) -> bool {
    let mut connected = false;
    // The end of the stream and a silence that is too long end it alike.
    while let Ok(line) = lines.recv_timeout(silence) {
        let Some(line) = line else {
            // The event in a line that was too long is lost: the state is asked again.
            if !out.put(0, Seen::Unreadable) {
                break;
            }
            let Some(snapshot) = resync(known) else { break };
            if !out.put(RESYNC_CHARGE, Seen::Resync(snapshot)) {
                break;
            }
            continue;
        };
        // Comments and the blank lines between events carry nothing.
        let Some(data) = line.strip_prefix(b"data:") else {
            continue;
        };
        let size = line.len();
        let (size, seen) = match serde_json::from_slice::<Value>(data) {
            Ok(event) if event["type"] == "server.connected" => {
                connected = true;
                if first {
                    (0, Seen::Connected)
                } else {
                    match resync(known) {
                        Some(snapshot) => (RESYNC_CHARGE, Seen::Resync(snapshot)),
                        // The state is unknown: connect once more and ask again.
                        None => break,
                    }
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
                (size, Seen::Event(event))
            }
            Err(_) => (0, Seen::Unreadable),
        };
        if !out.put(size, seen) {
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
    // The active ones first, so that they are asked before the limit is reached.
    let mut ask: Vec<String> = active.iter().cloned().collect();
    ask.extend(known.iter().filter(|id| !active.contains(*id)).cloned());
    let mut sessions = Vec::new();
    let mut at = 0;
    let mut unread = false;
    while at < ask.len().min(MAX_SESSIONS) {
        let id = ask[at].clone();
        at += 1;
        let base = format!("/api/session/{id}");
        let now = SessionNow {
            info: data_of(api, &base),
            permissions: list_of(api, &format!("{base}/permission")),
            forms: list_of(api, &format!("{base}/form")),
            id: id.clone(),
        };
        // Only a session that runs can have something open.
        unread |= active.contains(&id) && (now.permissions.is_none() || now.forms.is_none());
        sessions.push(now);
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
    Some(Snapshot {
        active,
        sessions,
        unread,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    fn none(_known: &mut BTreeSet<String>) -> Option<Snapshot> {
        None
    }

    fn empty_state(_known: &mut BTreeSet<String>) -> Option<Snapshot> {
        Some(Snapshot {
            active: BTreeSet::new(),
            sessions: Vec::new(),
            unread: false,
        })
    }

    #[test]
    fn a_stream_without_a_line_for_too_long_counts_as_cut() {
        let (out, events) = queue(Arc::new(AtomicBool::new(false)));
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
        let silence = Duration::from_millis(400);
        assert!(follow(
            &lines,
            silence,
            &out,
            &mut BTreeSet::new(),
            true,
            none
        ));
        let took = began.elapsed();
        assert!(took >= Duration::from_millis(1000), "beats count: {took:?}");
        assert!(took < Duration::from_secs(3), "{took:?}");
        assert!(matches!(
            events.recv_timeout(Duration::from_millis(100)),
            Ok(Seen::Connected)
        ));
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

    #[test]
    fn a_line_over_one_mebibyte_is_left_out() {
        let mut exact = vec![b'a'; 1 << 20];
        exact.push(b'\n');
        assert_eq!(
            read_line(&mut BufReader::new(&exact[..])),
            Some(Some(vec![b'a'; 1 << 20]))
        );
        let mut over = vec![b'a'; (1 << 20) + 1];
        over.push(b'\n');
        assert_eq!(read_line(&mut BufReader::new(&over[..])), Some(None));
    }

    #[test]
    fn a_full_queue_makes_the_reader_wait() {
        let (feed, lines) = mpsc::sync_channel(4);
        let sent = Arc::new(AtomicUsize::new(0));
        let counted = sent.clone();
        std::thread::spawn(move || {
            for _ in 0..1000 {
                let line = Some(b"data: {\"type\":\"session.created\"}".to_vec());
                if feed.send(line).is_err() {
                    return;
                }
                counted.fetch_add(1, Ordering::SeqCst);
            }
        });
        let (out, events) = queue(Arc::new(AtomicBool::new(false)));
        std::thread::spawn(move || {
            follow(&lines, SILENCE, &out, &mut BTreeSet::new(), true, none);
        });
        std::thread::sleep(Duration::from_millis(300));
        let count = sent.load(Ordering::SeqCst);
        assert!(count >= QUEUE_EVENTS, "{count} lines went through");
        assert!(count <= QUEUE_EVENTS + 4 + 1, "{count} lines went through");
        drop(events);
    }

    #[test]
    fn the_queue_holds_at_most_sixteen_mebibytes() {
        let (out, events) = queue(Arc::new(AtomicBool::new(false)));
        let size = (1 << 20) - 1024;
        let feeder = std::thread::spawn(move || {
            (0..100).filter(|_| out.put(size, Seen::Unreadable)).count()
        });
        std::thread::sleep(Duration::from_millis(300));
        assert!(events.queued() <= QUEUE_BYTES, "{}", events.queued());
        assert!(events.queued() > 0);
        for _ in 0..100 {
            assert!(events.recv_timeout(Duration::from_secs(1)).is_ok());
        }
        assert_eq!(feeder.join().unwrap(), 100);
        assert_eq!(events.queued(), 0);
    }

    #[test]
    fn a_put_waiting_for_room_ends_when_the_run_stops_and_gives_its_bytes_back() {
        let stop = Arc::new(AtomicBool::new(false));
        let (out, events) = queue(stop.clone());
        for _ in 0..QUEUE_EVENTS {
            assert!(out.put(3, Seen::Unreadable));
        }
        let before = events.queued();
        let (done, result) = mpsc::channel();
        std::thread::spawn(move || {
            done.send(out.put(5, Seen::Unreadable)).unwrap();
        });
        std::thread::sleep(Duration::from_millis(50));
        stop.store(true, Ordering::SeqCst);
        let answer = result.recv_timeout(Duration::from_secs(2));
        assert_eq!(answer, Ok(false));
        assert_eq!(events.queued(), before);
    }

    #[test]
    fn a_put_waiting_for_bytes_ends_when_nobody_listens() {
        let (out, events) = queue(Arc::new(AtomicBool::new(false)));
        assert!(out.put(QUEUE_BYTES - 1, Seen::Unreadable));
        let (done, result) = mpsc::channel();
        std::thread::spawn(move || {
            done.send(out.put(2, Seen::Unreadable)).unwrap();
        });
        std::thread::sleep(Duration::from_millis(50));
        drop(events);
        assert_eq!(result.recv_timeout(Duration::from_secs(2)), Ok(false));
    }

    #[test]
    fn after_a_dropped_line_the_state_is_asked_again() {
        let (feed, lines) = mpsc::sync_channel(4);
        feed.send(None).unwrap();
        drop(feed);
        let (out, events) = queue(Arc::new(AtomicBool::new(false)));
        let mut calls = 0;
        let resync = |known: &mut BTreeSet<String>| {
            calls += 1;
            empty_state(known)
        };
        follow(&lines, SILENCE, &out, &mut BTreeSet::new(), true, resync);
        assert_eq!(calls, 1);
        assert!(matches!(
            events.recv_timeout(Duration::from_millis(100)),
            Ok(Seen::Unreadable)
        ));
        assert!(matches!(
            events.recv_timeout(Duration::from_millis(100)),
            Ok(Seen::Resync(_))
        ));
    }
}
