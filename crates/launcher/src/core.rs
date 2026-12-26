//! What the helper asks Core: one method, on one connection, within 300 ms.

use std::io::ErrorKind;
use std::path::PathBuf;
use std::time::Duration;

use switchyard_proto::rpc::{error_code, Request, Response};
use switchyard_proto::{
    clean_text, LauncherEntries, LauncherEntry, LauncherQuery, KIND_OPEN, LAUNCHER_WORDS_MOST,
    METHOD_LAUNCHER_QUERY,
};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;
use tokio::sync::Mutex;

/// For the whole of a question: waiting for the one before it, connecting and the answer.
const ANSWER_WITHIN: Duration = Duration::from_millis(300);
/// Bytes of one line from Core; twenty short entries are far below it.
const LINE_MOST: u64 = 1 << 20;

#[derive(Debug, PartialEq)]
pub enum Answer {
    Entries(Vec<LauncherEntry>),
    /// Nothing listens on Core's socket.
    Stopped,
    /// A Core without the method.
    Old,
    Silent,
}

pub struct Asker {
    socket: Option<PathBuf>,
    link: Mutex<Link>,
}

#[derive(Default)]
struct Link {
    /// `None` until the first question and after a failure.
    stream: Option<BufReader<UnixStream>>,
    last_id: u64,
}

enum Failure {
    /// Could not connect, and nothing listens.
    Stopped,
    /// The connection ended or could not be used.
    Broken,
    /// Anything else; the connection is not used again.
    Silent,
}

impl Asker {
    pub fn new(socket: Option<PathBuf>) -> Self {
        Self {
            socket,
            link: Mutex::default(),
        }
    }

    pub async fn query(&self, words: &str, limit: u32) -> Answer {
        let words = words.trim_start().chars().take(LAUNCHER_WORDS_MOST);
        let query = LauncherQuery {
            words: words.collect(),
            limit: Some(limit),
        };
        let asked = tokio::time::timeout(ANSWER_WITHIN, self.ask(&query));
        asked.await.unwrap_or(Answer::Silent)
    }

    async fn ask(&self, query: &LauncherQuery) -> Answer {
        let mut link = self.link.lock().await;
        // a connection of before may be to a Core that has ended since: one more try
        let again = link.stream.is_some();
        let mut result = self.exchange(&mut link, query).await;
        if again && matches!(result, Err(Failure::Broken)) {
            result = self.exchange(&mut link, query).await;
        }
        match result {
            Ok(answer) => answer,
            Err(Failure::Stopped) => Answer::Stopped,
            Err(Failure::Broken | Failure::Silent) => Answer::Silent,
        }
    }

    /// The connection is taken out and put back only after its answer was read, so that one
    /// given up on (also by the timeout) can never answer the next question.
    async fn exchange(&self, link: &mut Link, query: &LauncherQuery) -> Result<Answer, Failure> {
        let mut stream = match link.stream.take() {
            Some(stream) => stream,
            None => {
                let socket = self.socket.as_ref().ok_or(Failure::Silent)?;
                let stream = UnixStream::connect(socket).await;
                BufReader::new(stream.map_err(|e| match e.kind() {
                    ErrorKind::NotFound | ErrorKind::ConnectionRefused => Failure::Stopped,
                    _ => Failure::Silent,
                })?)
            }
        };
        link.last_id += 1;
        let params = serde_json::to_value(query).map_err(|_| Failure::Silent)?;
        let request = Request::new(link.last_id, METHOD_LAUNCHER_QUERY, params);
        let mut line = serde_json::to_vec(&request).map_err(|_| Failure::Silent)?;
        line.push(b'\n');
        stream.write_all(&line).await.map_err(|_| Failure::Broken)?;
        let response = loop {
            let mut line = Vec::new();
            let mut limited = (&mut stream).take(LINE_MOST);
            let read = limited.read_until(b'\n', &mut line).await;
            if read.map_err(|_| Failure::Broken)? == 0 {
                return Err(Failure::Broken);
            }
            let value: serde_json::Value =
                serde_json::from_slice(&line).map_err(|_| bad_answer())?;
            // an event of Core, not an answer
            if value.get("method").is_none() {
                break serde_json::from_value::<Response>(value).map_err(|_| bad_answer())?;
            }
        };
        if response.id != Some(link.last_id) {
            return Err(bad_answer());
        }
        let answer = match (response.error, response.result) {
            (Some(e), _) if e.code == error_code::METHOD_NOT_FOUND => Answer::Old,
            (Some(e), _) => {
                eprintln!(
                    "switchyard-launcher: Core refused the query (code {})",
                    e.code
                );
                Answer::Silent
            }
            (None, Some(result)) => {
                let found: LauncherEntries =
                    serde_json::from_value(result).map_err(|_| bad_answer())?;
                Answer::Entries(found.entries)
            }
            (None, None) => return Err(bad_answer()),
        };
        link.stream = Some(stream);
        Ok(answer)
    }
}

/// Says nothing of what Core sent: it may hold titles.
fn bad_answer() -> Failure {
    eprintln!("switchyard-launcher: Core's answer could not be read");
    Failure::Silent
}

pub fn is_trigger(word: &str) -> bool {
    matches!(word.to_lowercase().as_str(), "yard" | "agent")
}

/// The text for a New agent form: what was typed after the trigger.
pub fn new_text(typed: &str) -> Option<String> {
    let (first, rest) = typed.trim_start().split_once(char::is_whitespace)?;
    let text = clean_text(rest);
    (is_trigger(first) && !text.is_empty()).then_some(text)
}

fn open_line(title: &str) -> LauncherEntry {
    LauncherEntry {
        kind: KIND_OPEN.into(),
        id: None,
        title: title.into(),
        note: String::new(),
        waiting: false,
    }
}

/// What the search shows for an answer.
pub fn lines(answer: Answer, words: &str) -> Vec<LauncherEntry> {
    let yard = words
        .split_whitespace()
        .next()
        .is_some_and(|w| w.to_lowercase() == "yard");
    match answer {
        Answer::Entries(entries) => entries,
        Answer::Stopped if yard => vec![open_line("Switchyard Core is not running")],
        Answer::Old if yard => vec![open_line("Open Switchyard")],
        Answer::Stopped | Answer::Old | Answer::Silent => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use switchyard_proto::{KIND_AGENT, KIND_OPEN};

    #[test]
    fn core_stopped_says_so_only_after_yard() {
        for words in ["yard", " YARD login"] {
            let got = lines(Answer::Stopped, words);
            assert_eq!(got.len(), 1, "{words}");
            assert_eq!(got[0].kind, KIND_OPEN);
            assert_eq!(got[0].title, "Switchyard Core is not running");
        }
        for words in ["", "login", "agent x", "yardstick", "a yard"] {
            assert!(lines(Answer::Stopped, words).is_empty(), "{words}");
        }
    }

    #[test]
    fn an_older_core_offers_only_open() {
        let got = lines(Answer::Old, "yard login");
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].kind, KIND_OPEN);
        assert_eq!(got[0].title, "Open Switchyard");
        assert!(lines(Answer::Old, "login").is_empty());
    }

    #[test]
    fn silence_is_no_line() {
        assert!(lines(Answer::Silent, "yard").is_empty());
        let entry = LauncherEntry {
            kind: KIND_AGENT.into(),
            id: Some("a".into()),
            title: "t".into(),
            note: String::new(),
            waiting: false,
        };
        assert_eq!(
            lines(Answer::Entries(vec![entry.clone()]), "t"),
            vec![entry]
        );
    }
}
