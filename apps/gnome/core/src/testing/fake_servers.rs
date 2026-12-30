//! `servers.*` of the fake Core (docs/api.md, "Servers"): a stand-in for what Core keeps and
//! answers. No password is kept; a list only says that there is one.

use super::fake_core::{FakeData, Outcome, FIELD_MARK};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use switchyard_proto::*;

/// What a try leaves behind.
#[derive(Debug, Clone)]
pub struct Tried {
    pub state: &'static str,
    pub problem: Option<(&'static str, &'static str)>,
    pub offered: Option<&'static str>,
}

#[derive(Debug, Default)]
pub struct FakeServers {
    /// By agent. An agent that is not here has no servers yet.
    pub lists: BTreeMap<String, Servers>,
    /// What `servers.open` answers.
    pub open: Vec<String>,
    /// What the next `servers.save` is refused with: the field, if any, and the sentence.
    pub refuse_save: Option<(Option<&'static str>, i64, String)>,
    /// What a try of the server with this id finds; else it is ready.
    pub tries: BTreeMap<String, Tried>,
    next: u32,
    /// Core says the capability `databases`.
    pub databases: bool,
}

pub const FINGERPRINT: &str = "SHA256:Bta5dGXHsid8pl8wqy/jg5nNDGLrGsAQqbt5u+yc1w0";
pub const OTHER_FINGERPRINT: &str = "SHA256:47DEQpj8HBSa+/TImW+5JCeuQeRkm5NMpJWZG3hSuFU";

/// An empty list as Core answers it for an agent on this computer.
pub fn no_servers() -> Servers {
    Servers {
        servers: vec![],
        protocols: PROTOCOLS.iter().map(|p| p.to_string()).collect(),
        computer: "this computer".into(),
        secret_store: "your keyring".into(),
        usable: true,
        note: None,
        update_command: None,
        rdp_program: Some(RdpProgram {
            name: "FreeRDP".into(),
            takes_password: true,
        }),
        database_protocols: Vec::new(),
        database_howto: BTreeMap::new(),
    }
}

fn print(key_type: &str, fingerprint: &str) -> KeyPrint {
    KeyPrint {
        key_type: key_type.into(),
        fingerprint: fingerprint.into(),
        at: chrono::Utc::now(),
    }
}

/// A server that was never tried, with a password.
pub fn server(id: &str, name: &str, protocol: &str, address: &str) -> Server {
    Server {
        id: id.into(),
        name: name.into(),
        protocol: protocol.into(),
        address: address.into(),
        port: None,
        user: None,
        auth: AUTH_PASSWORD.into(),
        key_file: None,
        has_secret: true,
        host_key: HostKey {
            state: HOST_KEY_NONE.into(),
            accepted: None,
            offered: None,
        },
        state: STATE_NEW.into(),
        problem: None,
        worked_at: None,
        revision: 1,
        database: None,
        tls: None,
        through: None,
        aws: None,
        limits: None,
        hide: Vec::new(),
        access: None,
        saved: false,
    }
}

fn problem(kind: &str, text: &str) -> Option<ServerProblem> {
    Some(ServerProblem {
        kind: kind.into(),
        text: text.into(),
    })
}

/// The list of the design's sketch, with invented machines.
pub fn sample_servers() -> Servers {
    let mut db = server("s1", "db1", PROTOCOL_SSH, "db1.example");
    db.user = Some("deploy".into());
    db.state = STATE_READY.into();
    db.worked_at = Some(chrono::Utc::now());
    db.host_key.state = HOST_KEY_ACCEPTED.into();
    db.host_key.accepted = Some(print("ssh-ed25519", FINGERPRINT));
    let mut build = server("s2", "build", PROTOCOL_SSH, "192.0.2.17");
    build.port = Some(2222);
    build.auth = AUTH_KEY_FILE.into();
    build.key_file = Some("~/.ssh/id_deploy".into());
    build.has_secret = false;
    build.state = STATE_NEEDS_YOU.into();
    build.problem = problem(PROBLEM_HOST_KEY_NEW, "Check the server's key.");
    build.host_key.state = HOST_KEY_OFFERED.into();
    build.host_key.offered = Some(print("ssh-ed25519", FINGERPRINT));
    let mut desk = server("s3", "win-desk", PROTOCOL_RDP, "win1.example");
    desk.user = Some("CORP\\sam".into());
    desk.state = STATE_READY.into();
    let mut legacy = server("s4", "legacy", PROTOCOL_SSH, "legacy.example");
    legacy.user = Some("root".into());
    legacy.state = STATE_NEEDS_YOU.into();
    legacy.problem = problem(PROBLEM_REFUSED, "The server refused the password.");
    Servers {
        servers: vec![db, build, desk, legacy],
        ..no_servers()
    }
}

/// Core says it can do databases too, and the first agent has the rows of the design: `db1`, the
/// Postgres `orders` through it and the MongoDB `events`, whose login can write.
pub fn enable_databases(data: &mut FakeData) {
    enable_servers(data);
    let Some(fake) = data.servers.as_mut() else {
        return;
    };
    fake.databases = true;
    for list in fake.lists.values_mut() {
        *list = database_servers();
    }
}

/// The three rows of the design, with invented machines.
pub fn database_servers() -> Servers {
    let db = sample_servers().servers.remove(0);
    let now = chrono::Utc::now();
    let limits = Some(databases::Limits::default());
    let mut orders = server("d1", "orders", PROTOCOL_POSTGRES, "orders.internal");
    orders.user = Some("agent_ro".into());
    orders.database = Some("shop".into());
    orders.state = STATE_READY.into();
    orders.worked_at = Some(now);
    orders.host_key.state = HOST_KEY_ACCEPTED.into();
    orders.tls = Some(Tls {
        mode: TLS_CA.into(),
        ca: Some(CaPrint {
            name: "global-bundle.pem".into(),
            certificates: 108,
            sha256: "0f".repeat(32),
        }),
    });
    orders.through = Some(db.id.clone());
    orders.limits = limits;
    orders.hide = ["email", "phone", "*name*"].map(String::from).to_vec();
    orders.access = Some(Access {
        checked_at: now,
        reads_only: true,
        findings: Vec::new(),
    });
    let finding = "It may insert and remove in \"events\".";
    let mut events = server("d2", "events", PROTOCOL_MONGODB, "10.0.4.9");
    events.user = Some("reader".into());
    events.database = Some("events".into());
    events.state = STATE_NEEDS_YOU.into();
    events.problem = problem(
        PROBLEM_CAN_WRITE,
        "This login can write: It may insert and remove in \"events\". \
         Use a login that can only read.",
    );
    events.tls = Some(Tls {
        mode: TLS_PINNED.into(),
        ca: None,
    });
    events.limits = limits;
    events.access = Some(Access {
        checked_at: now,
        reads_only: false,
        findings: vec![finding.into()],
    });
    let howto = [
        (
            PROTOCOL_POSTGRES,
            "CREATE ROLE LOGIN LOGIN PASSWORD '...';\nGRANT pg_read_all_data TO LOGIN;\n\
             REVOKE CREATE ON SCHEMA public FROM PUBLIC;",
        ),
        (
            PROTOCOL_MONGODB,
            "db.getSiblingDB(\"admin\").createUser({user: \"LOGIN\", pwd: passwordPrompt(), \
             roles: [{role: \"read\", db: \"DATABASE\"}]})",
        ),
    ];
    Servers {
        servers: vec![db, orders, events],
        database_protocols: DATABASE_PROTOCOLS.iter().map(|p| p.to_string()).collect(),
        database_howto: howto.map(|(k, v)| (k.to_string(), v.to_string())).into(),
        ..no_servers()
    }
}

/// A server whose key is not the accepted one.
pub fn changed_key_server() -> Server {
    let mut old = server("s9", "legacy", PROTOCOL_SSH, "legacy.example");
    old.state = STATE_NEEDS_YOU.into();
    old.problem = problem(
        PROBLEM_HOST_KEY_CHANGED,
        "The server's key has changed. Nothing is sent to it until you accept the new key.",
    );
    old.host_key = HostKey {
        state: HOST_KEY_CHANGED.into(),
        accepted: Some(print("ssh-ed25519", FINGERPRINT)),
        offered: Some(print("ssh-rsa", OTHER_FINGERPRINT)),
    };
    old
}

/// Core says it can do servers, and the first agent has the list of the sketch.
pub fn enable_servers(data: &mut FakeData) {
    let mut fake = FakeServers::default();
    if let Some(first) = data.sessions.first() {
        fake.lists.insert(first.id.clone(), sample_servers());
    }
    data.servers = Some(fake);
}

fn refuse(field: Option<&str>, code: i64, sentence: &str) -> (i64, String) {
    match field {
        Some(field) => (code, format!("{field}{FIELD_MARK}{sentence}")),
        None => (code, sentence.into()),
    }
}

fn unknown() -> (i64, String) {
    (error_code::NOT_FOUND, "server not found".into())
}

pub(super) fn answer(
    data: &mut FakeData,
    name: &str,
    params: &Value,
    events: &mut Vec<Event>,
) -> Option<Outcome> {
    if !name.starts_with("servers.") {
        return None;
    }
    let fake = data.servers.as_mut()?;
    Some(fake.answer(name, params, events))
}

impl FakeServers {
    fn answer(&mut self, name: &str, params: &Value, events: &mut Vec<Event>) -> Outcome {
        let session = params["session_id"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        let id = params["id"].as_str().unwrap_or_default().to_string();
        let list = self.lists.entry(session.clone()).or_insert_with(no_servers);
        match name {
            method::SERVERS_LIST => return Ok(json!(list)),
            method::SERVERS_OPEN => return Ok(json!({ "argv": self.open })),
            method::SERVERS_SAVE => {
                if let Some((field, code, sentence)) = self.refuse_save.take() {
                    return Err(refuse(field, code, &sentence));
                }
                let input: ServerInput = serde_json::from_value(params["server"].clone())
                    .map_err(|e| (error_code::INVALID_PARAMS, e.to_string()))?;
                let same = |s: &Server| {
                    s.name.eq_ignore_ascii_case(&input.name) && Some(&s.id) != input.id.as_ref()
                };
                if let Some(other) = list.servers.iter().find(|s| same(s)) {
                    let sentence = format!("This agent already has a server named {}.", other.name);
                    return Err(refuse(Some("name"), error_code::CONFLICT, &sentence));
                }
                let at = match &input.id {
                    Some(id) => list
                        .servers
                        .iter()
                        .position(|s| &s.id == id)
                        .ok_or_else(unknown)?,
                    None => {
                        self.next += 1;
                        let id = format!("n{}", self.next);
                        let mut new = server(&id, &input.name, &input.protocol, &input.address);
                        new.has_secret = false;
                        list.servers.push(new);
                        list.servers.len() - 1
                    }
                };
                let kept = &mut list.servers[at];
                if kept.auth != input.auth || params["forget_secret"] == true {
                    kept.has_secret = false;
                }
                kept.has_secret |= params["secret"].is_string();
                kept.name = input.name;
                kept.protocol = input.protocol;
                kept.address = input.address;
                kept.port = input.port;
                kept.user = input.user;
                kept.auth = input.auth;
                kept.key_file = input.key_file;
                let saved = kept.tls.take().and_then(|t| t.ca);
                kept.tls = input.tls.map(|tls| {
                    let new = tls.ca.map(|text| CaPrint {
                        name: input.ca_name.clone().unwrap_or_default(),
                        certificates: pem_certificates(&text).map_or(0, |c| c.len() as u32),
                        sha256: "0f".repeat(32),
                    });
                    Tls {
                        ca: new.or(saved).filter(|_| tls.mode == TLS_CA),
                        mode: tls.mode,
                    }
                });
                kept.database = input.database;
                kept.through = input.through;
                kept.aws = input.aws;
                kept.limits = input.limits;
                kept.hide = input.hide;
                kept.revision += 1;
            }
            method::SERVERS_REMOVE => list.servers.retain(|s| s.id != id),
            method::SERVERS_ACCEPT_KEY => {
                let kept = list
                    .servers
                    .iter_mut()
                    .find(|s| s.id == id)
                    .ok_or_else(unknown)?;
                let offered = kept.host_key.offered.take();
                if offered.as_ref().map(|k| k.fingerprint.as_str())
                    != params["fingerprint"].as_str()
                {
                    kept.host_key.offered = offered;
                    let sentence = "The server shows another key now.";
                    return Err((error_code::CONFLICT, sentence.into()));
                }
                kept.host_key.accepted = offered;
                kept.host_key.state = HOST_KEY_ACCEPTED.into();
                kept.problem = None;
                kept.state = STATE_NEW.into();
            }
            method::SERVERS_TRY => {
                let kept = list
                    .servers
                    .iter_mut()
                    .find(|s| s.id == id)
                    .ok_or_else(unknown)?;
                match self.tries.get(&id) {
                    None => {
                        kept.state = STATE_READY.into();
                        kept.problem = None;
                        kept.worked_at = Some(chrono::Utc::now());
                    }
                    Some(found) => {
                        kept.state = found.state.into();
                        kept.problem = found.problem.and_then(|(k, t)| problem(k, t));
                        if let Some(fingerprint) = found.offered {
                            kept.host_key.state = HOST_KEY_OFFERED.into();
                            kept.host_key.offered = Some(print("ssh-ed25519", fingerprint));
                        }
                    }
                }
            }
            _ => return Err((error_code::METHOD_NOT_FOUND, "method not found".into())),
        }
        events.push(Event::ServersChanged {
            session_id: session,
        });
        Ok(json!(list))
    }
}
