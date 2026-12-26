//! A MongoDB of the tests: it answers what is written to the stream, and logs in by SCRAM with
//! the server's half of the sums.

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use bson::spec::BinarySubtype;
use bson::{doc, Binary, Bson, Document};
use hmac::{Hmac, Mac};
use sha1::Sha1;
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::sync::{Arc, Mutex};

pub const USER: &str = "agent_ro";
pub const PASSWORD: &str = "pencil-of-the-test";

type Answer = Box<dyn FnMut(&Document) -> Document + Send>;
/// The salted password, the HMAC and the hash of one mechanism.
type Sums = (Vec<u8>, fn(&[u8], &[u8]) -> Vec<u8>, fn(&[u8]) -> Vec<u8>);

/// How the server's last word of a login is wrong.
#[derive(Clone, Copy, PartialEq)]
pub enum Cheat {
    No,
    Signature,
    Nonce,
    /// Says "done" without a signature.
    Silent,
}

pub struct Fake {
    /// What `saslSupportedMechs` answers.
    pub mechanisms: Vec<&'static str>,
    /// No login is needed.
    pub open: bool,
    pub iterations: u32,
    pub cheat: Cheat,
    /// What the server holds for the user: SASLprep's form of the password.
    pub password: &'static str,
    /// The login takes one exchange more, as without `skipEmptyExchange`.
    pub unfinished: bool,
    /// How the probe for a login is refused.
    pub refusal: (i32, &'static str),
    pub wire: i32,
    /// The answer of a command that is not part of the login.
    pub answer: Answer,
}

impl Default for Fake {
    fn default() -> Self {
        Fake {
            mechanisms: vec!["SCRAM-SHA-1", "SCRAM-SHA-256"],
            open: false,
            iterations: 4096,
            cheat: Cheat::No,
            password: PASSWORD,
            unfinished: false,
            refusal: (13, "Unauthorized"),
            wire: 25,
            answer: Box::new(|_| doc! {"ok": 1.0}),
        }
    }
}

/// What `yard` sent.
#[derive(Default)]
pub struct Log {
    pub bytes: Vec<u8>,
    pub requests: Vec<Document>,
}

impl Log {
    /// The names of the commands, in order.
    pub fn names(&self) -> Vec<String> {
        self.requests
            .iter()
            .map(|request| request.keys().next().cloned().unwrap_or_default())
            .collect()
    }
}

struct Exchange {
    sha256: bool,
    first_bare: String,
    server_first: String,
}

struct Server {
    fake: Fake,
    log: Arc<Mutex<Log>>,
    incoming: Vec<u8>,
    outgoing: std::collections::VecDeque<u8>,
    exchange: Option<Exchange>,
    logged_in: bool,
}

pub fn connect(fake: Fake) -> (Box<Scripted>, Arc<Mutex<Log>>) {
    let log = Arc::new(Mutex::new(Log::default()));
    let server = Server {
        fake,
        log: log.clone(),
        incoming: Vec::new(),
        outgoing: Default::default(),
        exchange: None,
        logged_in: false,
    };
    (Box::new(Scripted(server)), log)
}

/// One `OP_MSG` of an answer.
pub fn message(response_to: i32, body: &Document) -> Vec<u8> {
    let body = body.to_vec().unwrap();
    let mut out = Vec::new();
    for word in [21 + body.len() as i32, 1, response_to, 2013, 0] {
        out.extend_from_slice(&word.to_le_bytes());
    }
    out.push(0);
    out.extend(body);
    out
}

pub struct Scripted(Server);

impl Write for Scripted {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        let server = &mut self.0;
        server.log.lock().unwrap().bytes.extend_from_slice(data);
        server.incoming.extend_from_slice(data);
        while server.incoming.len() >= 4 {
            let length = i32::from_le_bytes(server.incoming[..4].try_into().unwrap()) as usize;
            if server.incoming.len() < length {
                break;
            }
            let message_bytes: Vec<u8> = server.incoming.drain(..length).collect();
            let id = i32::from_le_bytes(message_bytes[4..8].try_into().unwrap());
            assert_eq!(&message_bytes[12..16], &2013i32.to_le_bytes(), "not OP_MSG");
            assert_eq!(message_bytes[20], 0, "not one body");
            let request = Document::from_reader(&message_bytes[21..]).unwrap();
            server.log.lock().unwrap().requests.push(request.clone());
            let reply = server.reply(&request);
            server.outgoing.extend(message(id, &reply));
        }
        Ok(data.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Read for Scripted {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        self.0.outgoing.read(out)
    }
}

fn failure(code: i32, name: &str, message: &str) -> Document {
    doc! {"ok": 0.0, "code": code, "codeName": name, "errmsg": message}
}

fn binary(text: &str) -> Bson {
    Bson::Binary(Binary {
        subtype: BinarySubtype::Generic,
        bytes: text.as_bytes().to_vec(),
    })
}

fn hmac256(key: &[u8], data: &[u8]) -> Vec<u8> {
    let mut mac = Hmac::<Sha256>::new_from_slice(key).unwrap();
    mac.update(data);
    mac.finalize().into_bytes().to_vec()
}

fn hmac1(key: &[u8], data: &[u8]) -> Vec<u8> {
    let mut mac = Hmac::<Sha1>::new_from_slice(key).unwrap();
    mac.update(data);
    mac.finalize().into_bytes().to_vec()
}

pub fn md5_password() -> String {
    let digest = md5::Md5::digest(format!("{USER}:mongo:{PASSWORD}"));
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

const SALT: &[u8] = b"salt of the test";

impl Server {
    fn reply(&mut self, request: &Document) -> Document {
        match request.keys().next().map(String::as_str) {
            Some("hello") => doc! {
                "ok": 1.0,
                "maxWireVersion": self.fake.wire,
                "saslSupportedMechs": self.fake.mechanisms.clone(),
            },
            Some("saslStart") => self.sasl_start(request),
            Some("saslContinue") => self.sasl_continue(request),
            _ if !self.fake.open && !self.logged_in => {
                let (code, name) = self.fake.refusal;
                failure(code, name, "command requires authentication")
            }
            _ => (self.fake.answer)(request),
        }
    }

    fn sasl_start(&mut self, request: &Document) -> Document {
        let mechanism = request.get_str("mechanism").unwrap();
        let payload = String::from_utf8(request.get_binary_generic("payload").unwrap().clone());
        let first_bare = payload.unwrap().strip_prefix("n,,").unwrap().to_owned();
        let (name, nonce) = first_bare.split_once(",r=").unwrap();
        assert_eq!(name, format!("n={USER}"));
        let nonce = match self.fake.cheat {
            Cheat::Nonce => "another".to_owned(),
            _ => nonce.to_owned(),
        };
        let server_first = format!(
            "r={nonce}server,s={},i={}",
            STANDARD.encode(SALT),
            self.fake.iterations
        );
        self.exchange = Some(Exchange {
            sha256: mechanism == "SCRAM-SHA-256",
            first_bare,
            server_first: server_first.clone(),
        });
        doc! {"ok": 1.0, "conversationId": 1, "done": false, "payload": binary(&server_first)}
    }

    fn sasl_continue(&mut self, request: &Document) -> Document {
        if self.logged_in {
            assert!(request.get_binary_generic("payload").unwrap().is_empty());
            return doc! {"ok": 1.0, "conversationId": 1, "done": true, "payload": binary("")};
        }
        let exchange = self.exchange.take().unwrap();
        let payload = String::from_utf8(request.get_binary_generic("payload").unwrap().clone());
        let payload = payload.unwrap();
        let (without_proof, proof) = payload.split_once(",p=").unwrap();
        let proof = STANDARD.decode(proof).unwrap();
        let auth = format!(
            "{},{},{without_proof}",
            exchange.first_bare, exchange.server_first
        );
        let iterations = self.fake.iterations;
        let (salted, mac, hash): Sums = if exchange.sha256 {
            let mut salted = vec![0; 32];
            let password = self.fake.password.as_bytes();
            pbkdf2::pbkdf2_hmac::<Sha256>(password, SALT, iterations, &mut salted);
            (salted, hmac256, |data| Sha256::digest(data).to_vec())
        } else {
            let mut salted = vec![0; 20];
            let password = md5_password();
            pbkdf2::pbkdf2_hmac::<Sha1>(password.as_bytes(), SALT, iterations, &mut salted);
            (salted, hmac1, |data| Sha1::digest(data).to_vec())
        };
        let client_key = mac(&salted, b"Client Key");
        let signature = mac(&hash(&client_key), auth.as_bytes());
        let used: Vec<u8> = proof.iter().zip(&signature).map(|(a, b)| a ^ b).collect();
        if used != client_key {
            return failure(18, "AuthenticationFailed", "Authentication failed.");
        }
        self.logged_in = true;
        let mut server = mac(&mac(&salted, b"Server Key"), auth.as_bytes());
        match self.fake.cheat {
            Cheat::Signature => server[0] ^= 1,
            Cheat::Silent => {
                return doc! {"ok": 1.0, "conversationId": 1, "done": true, "payload": binary("")}
            }
            _ => {}
        }
        let last = format!("v={}", STANDARD.encode(server));
        let done = !self.fake.unfinished;
        doc! {"ok": 1.0, "conversationId": 1, "done": done, "payload": binary(&last)}
    }
}
