//! A scripted PostgreSQL server on one end of a socket pair, as the protocol's description writes
//! the messages. It keeps every byte that it was sent.

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use hmac::{Hmac, Mac};
use sha2::Sha256;
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::thread::JoinHandle;
use std::time::Duration;

pub struct Script {
    stream: UnixStream,
    pub received: Vec<u8>,
}

/// The client's end, and the thread that plays the server and gives back what it was sent.
pub fn serve(play: impl FnOnce(&mut Script) + Send + 'static) -> (UnixStream, JoinHandle<Vec<u8>>) {
    let (client, server) = UnixStream::pair().unwrap();
    client
        .set_read_timeout(Some(Duration::from_millis(500)))
        .unwrap();
    server
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    let thread = std::thread::spawn(move || {
        let mut script = Script {
            stream: server,
            received: Vec::new(),
        };
        play(&mut script);
        // Whatever the client still sends, until it closes.
        let mut rest = Vec::new();
        let _ = script.stream.read_to_end(&mut rest);
        script.received.extend(rest);
        script.received
    });
    (client, thread)
}

impl Script {
    fn take(&mut self, length: usize) -> Vec<u8> {
        let mut bytes = vec![0; length];
        self.stream.read_exact(&mut bytes).expect("the client sent");
        self.received.extend_from_slice(&bytes);
        bytes
    }

    /// The startup message, without its length.
    pub fn startup(&mut self) -> Vec<u8> {
        let length = u32::from_be_bytes(self.take(4).try_into().unwrap());
        self.take(length as usize - 4)
    }

    /// The next message, which must have this tag.
    pub fn expect(&mut self, tag: u8) -> Vec<u8> {
        let head = self.take(5);
        assert_eq!(head[0] as char, tag as char, "another message");
        let length = u32::from_be_bytes(head[1..].try_into().unwrap());
        self.take(length as usize - 4)
    }

    pub fn raw(&mut self, bytes: &[u8]) {
        // The client may have left already.
        let _ = self.stream.write_all(bytes);
    }

    /// The server leaves; what it has sent can still be read.
    pub fn close(&mut self) {
        let _ = self.stream.shutdown(std::net::Shutdown::Both);
    }

    /// Notices, one after another, until the client leaves or the time is up.
    pub fn trickle(&mut self) {
        let started = std::time::Instant::now();
        while started.elapsed() < Duration::from_secs(8) {
            if self.stream.write_all(b"N\0\0\0\x05\0").is_err() {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    pub fn send(&mut self, tag: u8, body: &[u8]) {
        let mut message = vec![tag];
        message.extend((body.len() as u32 + 4).to_be_bytes());
        message.extend(body);
        self.raw(&message);
    }

    pub fn auth(&mut self, code: u32, data: &[u8]) {
        let mut body = code.to_be_bytes().to_vec();
        body.extend(data);
        self.send(b'R', &body);
    }

    pub fn ready(&mut self, status: u8) {
        self.send(b'Z', &[status]);
    }

    /// The rest of a login that succeeded.
    pub fn welcome(&mut self) {
        self.auth(0, &[]);
        self.send(b'S', b"server_version\x0019.0\x00");
        let mut key = 4321u32.to_be_bytes().to_vec();
        key.extend(8765u32.to_be_bytes());
        self.send(b'K', &key);
        self.ready(b'I');
    }

    pub fn error(&mut self, code: &str, message: &str) {
        let body = format!("SERROR\0VERROR\0C{code}\0M{message}\0\0");
        self.send(b'E', body.as_bytes());
    }

    /// `BEGIN READ ONLY` and `SELECT 1`, each answered.
    pub fn begin(&mut self) {
        assert_eq!(self.expect(b'Q'), b"BEGIN READ ONLY\0");
        self.send(b'C', b"BEGIN\0");
        self.ready(b'T');
        assert_eq!(self.expect(b'Q'), b"SELECT 1\0");
        self.row_description(&["?column?"]);
        self.data_row(&[Some("1")]);
        self.send(b'C', b"SELECT 1\0");
        self.ready(b'T');
    }

    /// `Parse`, `Bind`, `Describe`, `Execute`, `Sync`; gives back the statement and the row count.
    pub fn extended(&mut self) -> (String, u32) {
        let parse = self.expect(b'P');
        assert_eq!(parse[0], 0, "the statement is unnamed");
        assert_eq!(&parse[parse.len() - 3..], [0, 0, 0], "no types");
        let statement = String::from_utf8(parse[1..parse.len() - 3].to_vec()).unwrap();
        assert_eq!(self.expect(b'B'), [0; 8], "no values, text results");
        assert_eq!(self.expect(b'D'), b"P\0");
        let execute = self.expect(b'E');
        assert_eq!(execute[0], 0);
        let rows = u32::from_be_bytes(execute[1..].try_into().unwrap());
        assert!(self.expect(b'S').is_empty());
        (statement, rows)
    }

    pub fn parsed(&mut self) {
        self.send(b'1', &[]);
        self.send(b'2', &[]);
    }

    pub fn row_description(&mut self, names: &[&str]) {
        let mut body = (names.len() as u16).to_be_bytes().to_vec();
        for name in names {
            body.extend(name.as_bytes());
            body.push(0);
            body.extend([0; 18]);
        }
        self.send(b'T', &body);
    }

    pub fn data_row(&mut self, values: &[Option<&str>]) {
        let mut body = (values.len() as u16).to_be_bytes().to_vec();
        for value in values {
            match value {
                Some(value) => {
                    body.extend((value.len() as u32).to_be_bytes());
                    body.extend(value.as_bytes());
                }
                None => body.extend(u32::MAX.to_be_bytes()),
            }
        }
        self.send(b'D', &body);
    }

    /// `ROLLBACK` answered, then `Terminate`.
    pub fn end(&mut self) {
        assert_eq!(self.expect(b'Q'), b"ROLLBACK\0");
        self.send(b'C', b"ROLLBACK\0");
        self.ready(b'I');
        assert!(self.expect(b'X').is_empty());
    }

    /// The server's side of SCRAM-SHA-256. `proof_of` is the password it believes in, so that a
    /// server that does not know the client's can be played. Gives back nothing after the final
    /// message: the caller says what follows.
    pub fn scram(&mut self, proof_of: &str, iterations: u32) {
        self.auth(10, b"SCRAM-SHA-256-PLUS\0SCRAM-SHA-256\0\0");
        let initial = self.expect(b'p');
        let mechanism = b"SCRAM-SHA-256\0";
        assert!(initial.starts_with(mechanism));
        let first = String::from_utf8(initial[mechanism.len() + 4..].to_vec()).unwrap();
        let bare = first.strip_prefix("n,,").expect("no channel binding");
        let nonce = bare.split("r=").nth(1).unwrap();
        let salt = b"a salt of sixteen";
        let server_first = format!("r={nonce}server,s={},i={iterations}", STANDARD.encode(salt));
        self.auth(11, server_first.as_bytes());
        let last = String::from_utf8(self.expect(b'p')).unwrap();
        let without_proof = last.split(",p=").next().unwrap();
        let mut salted = [0; 32];
        pbkdf2::pbkdf2_hmac::<Sha256>(proof_of.as_bytes(), salt, iterations, &mut salted);
        let server_key = hmac(&salted, b"Server Key");
        let signed = format!("{bare},{server_first},{without_proof}");
        let signature = hmac(&server_key, signed.as_bytes());
        let done = format!("v={}", STANDARD.encode(signature));
        self.auth(12, done.as_bytes());
    }
}

fn hmac(key: &[u8], data: &[u8]) -> [u8; 32] {
    let mut mac = Hmac::<Sha256>::new_from_slice(key).unwrap();
    mac.update(data);
    mac.finalize().into_bytes().into()
}
