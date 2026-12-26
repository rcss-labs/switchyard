//! A stand-in for the owner's collector, for what a real one does not do on demand: a chosen
//! answer, no answer at all, a redirect. It listens on this computer only.

use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

#[derive(Debug, Clone)]
pub struct Received {
    /// `POST /v1/metrics HTTP/1.1`.
    pub line: String,
    /// The header lines, in lower case.
    pub headers: String,
    pub body: String,
}

#[derive(Clone)]
struct Reply {
    status: u16,
    headers: Vec<(String, String)>,
    body: String,
}

#[derive(Default)]
struct Seen {
    connections: usize,
    requests: Vec<Received>,
    /// None: it never answers.
    reply: Option<Reply>,
    /// How long it takes to answer.
    delay: Duration,
}

pub struct Collector {
    pub url: String,
    seen: Arc<Mutex<Seen>>,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for Collector {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Collector {
    /// Answers 200 `{}` until it is told otherwise.
    pub async fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let seen = Arc::new(Mutex::new(Seen::default()));
        let shared = seen.clone();
        let task = tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                shared.lock().unwrap().connections += 1;
                tokio::spawn(serve(stream, shared.clone()));
            }
        });
        let collector = Self { url, seen, task };
        collector.answer(200, "{}");
        collector
    }

    pub fn answer(&self, status: u16, body: &str) {
        self.answer_with(status, &[], body);
    }

    pub fn answer_with(&self, status: u16, headers: &[(&str, &str)], body: &str) {
        self.seen.lock().unwrap().reply = Some(Reply {
            status,
            headers: headers
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
            body: body.into(),
        });
    }

    pub fn answer_after(&self, delay: Duration) {
        self.seen.lock().unwrap().delay = delay;
    }

    pub fn never_answer(&self) {
        self.seen.lock().unwrap().reply = None;
    }

    pub fn connections(&self) -> usize {
        self.seen.lock().unwrap().connections
    }

    pub fn requests(&self) -> Vec<Received> {
        self.seen.lock().unwrap().requests.clone()
    }
}

async fn serve(mut stream: TcpStream, seen: Arc<Mutex<Seen>>) {
    let mut read = Vec::new();
    let mut chunk = [0; 4096];
    let request = loop {
        if let Some(request) = parse(&read) {
            break request;
        }
        match stream.read(&mut chunk).await {
            Ok(0) | Err(_) => return,
            Ok(n) => read.extend_from_slice(&chunk[..n]),
        }
    };
    let (reply, delay) = {
        let mut seen = seen.lock().unwrap();
        seen.requests.push(request);
        (seen.reply.clone(), seen.delay)
    };
    let Some(reply) = reply else {
        std::future::pending::<()>().await;
        return;
    };
    tokio::time::sleep(delay).await;
    let mut answer = format!(
        "HTTP/1.1 {} X\r\ncontent-length: {}\r\nconnection: close\r\n",
        reply.status,
        reply.body.len()
    );
    for (name, value) in &reply.headers {
        answer.push_str(&format!("{name}: {value}\r\n"));
    }
    answer.push_str("\r\n");
    answer.push_str(&reply.body);
    let _ = stream.write_all(answer.as_bytes()).await;
}

/// The request, once it is read whole.
fn parse(read: &[u8]) -> Option<Received> {
    let end = read.windows(4).position(|w| w == b"\r\n\r\n")?;
    let head = String::from_utf8_lossy(&read[..end]);
    let (line, headers) = head.split_once("\r\n")?;
    let headers = headers.to_lowercase();
    let length: usize = headers
        .lines()
        .find_map(|l| l.strip_prefix("content-length:"))
        .and_then(|n| n.trim().parse().ok())
        .unwrap_or(0);
    let body = read.get(end + 4..end + 4 + length)?;
    Some(Received {
        line: line.into(),
        headers,
        body: String::from_utf8_lossy(body).into_owned(),
    })
}
