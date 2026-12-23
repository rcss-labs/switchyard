//! macOS Keychain access through `/usr/bin/security`.
//!
//! macOS ties the owner's "Always Allow" to the program that asks. Switchyard's signature changes
//! with every version, that of the system's own tool does not, so entries made by it are read
//! without a question after every update. Any program of the owner can read them the same way.
//!
//! An entry that an earlier version made in process asks once. It is then saved again through the
//! tool, so the answer does not have to be "Always Allow".
//!
//! Values never appear in argv: they go to `security -i` on stdin. Calls can block on the owner's
//! answer, so callers run them under `tokio::task::spawn_blocking` with a timeout.

use crate::{CommandOutput, CommandRunner, CommandSpec, Secret};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::sync::{Arc, Mutex, MutexGuard, TryLockError};
use std::time::{Duration, Instant};
use zeroize::Zeroizing;

/// A failed keychain operation (denied, cancelled, locked, missing keychain, ...).
/// The message never contains secret values.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeychainError(pub String);

/// Generic-password access, behind a trait so tests never touch a real keychain.
pub trait KeychainBackend: Send + Sync {
    /// `Ok(None)` only when the item does not exist.
    fn get(&self, service: &str, account: &str) -> Result<Option<Secret>, KeychainError>;
    /// Whether the item exists, without reading its value: this never asks the owner.
    fn exists(&self, service: &str, account: &str) -> Result<bool, KeychainError>;
    /// Creates the item, or updates its value if it exists.
    fn set(&self, service: &str, account: &str, value: &Secret) -> Result<(), KeychainError>;
    /// Removes the item. One that is not there is no error.
    fn delete(&self, service: &str, account: &str) -> Result<(), KeychainError>;
}

/// Used where there is no macOS Keychain (Linux builds).
pub struct UnavailableKeychain;

impl KeychainBackend for UnavailableKeychain {
    fn get(&self, _: &str, _: &str) -> Result<Option<Secret>, KeychainError> {
        Err(KeychainError(
            "the macOS Keychain is not available here".into(),
        ))
    }
    fn exists(&self, _: &str, _: &str) -> Result<bool, KeychainError> {
        Err(KeychainError(
            "the macOS Keychain is not available here".into(),
        ))
    }
    fn set(&self, _: &str, _: &str, _: &Secret) -> Result<(), KeychainError> {
        Err(KeychainError(
            "the macOS Keychain is not available here".into(),
        ))
    }
    fn delete(&self, _: &str, _: &str) -> Result<(), KeychainError> {
        Err(KeychainError(
            "the macOS Keychain is not available here".into(),
        ))
    }
}

const TOOL: &str = "/usr/bin/security";
/// The kind of the entries made here; it tells them from those of earlier versions.
const KIND: &str = "Switchyard secret";
/// `security -i` reads lines of at most 4096 bytes, and the value is written in hex.
const PART_BYTES: usize = 1500;
const PARTS_MARK: &str = "switchyard-parts:";
/// How long the owner has to answer a question of macOS.
const ANSWER_TIME: Duration = Duration::from_secs(60 * 60);
/// How long another reader waits while the owner is being asked.
const TURN_TIME: Duration = Duration::from_secs(5);

const NOT_FOUND: i32 = 44;
const CANCELLED: i32 = 128;
const DENIED: i32 = 51;

/// The user's default keychain, or an explicit keychain file (tests).
pub struct SystemKeychain {
    runner: Arc<dyn CommandRunner>,
    path: Option<String>,
    /// One call at a time, so macOS never shows two questions at once.
    turn: Mutex<()>,
    turn_time: Duration,
    /// Entries the owner refused to open. They are not asked for again until Core restarts or a
    /// new value is saved.
    refused: Mutex<HashSet<(String, String)>>,
}

struct Found {
    value: Secret,
    /// Made in process by an earlier version, with nothing the owner added.
    from_earlier_version: bool,
}

impl SystemKeychain {
    pub fn new(runner: Arc<dyn CommandRunner>) -> Self {
        SystemKeychain {
            runner,
            path: None,
            turn: Mutex::new(()),
            turn_time: TURN_TIME,
            refused: Mutex::default(),
        }
    }
    pub fn at_path(mut self, path: &str) -> Self {
        self.path = Some(path.into());
        self
    }
    pub fn with_turn_time(mut self, time: Duration) -> Self {
        self.turn_time = time;
        self
    }

    fn my_turn(&self) -> Result<MutexGuard<'_, ()>, KeychainError> {
        let deadline = Instant::now() + self.turn_time;
        loop {
            match self.turn.try_lock() {
                Ok(guard) => return Ok(guard),
                Err(TryLockError::Poisoned(e)) => return Ok(e.into_inner()),
                Err(TryLockError::WouldBlock) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(20));
                }
                Err(TryLockError::WouldBlock) => {
                    return Err(KeychainError(
                        "macOS is waiting for your answer in its keychain window".into(),
                    ))
                }
            }
        }
    }

    fn run(&self, args: &[&str], input: Option<Secret>) -> Result<CommandOutput, KeychainError> {
        let mut args: Vec<String> = args.iter().map(|a| (*a).into()).collect();
        if input.is_none() {
            args.extend(self.path.clone());
        }
        let mut spec = CommandSpec::new(TOOL, args).with_timeout(ANSWER_TIME);
        if let Some(input) = input {
            spec = spec.with_stdin(input);
        }
        self.runner
            .run(&spec)
            .map_err(|e| KeychainError(format!("the security tool failed ({})", e.kind())))
    }

    fn read(&self, service: &str, account: &str) -> Result<Option<Found>, KeychainError> {
        let args = ["find-generic-password", "-s", service, "-a", account, "-g"];
        let out = self.run(&args, None)?;
        // With -g the value is on stderr.
        let shown = Secret::new(out.stderr);
        match out.code {
            Some(0) => {}
            Some(NOT_FOUND) => return Ok(None),
            code => {
                if matches!(code, Some(CANCELLED | DENIED)) {
                    let key = (service.to_string(), account.to_string());
                    self.refused.lock().unwrap().insert(key);
                }
                return Err(describe(code));
            }
        }
        let null = |name: &str| {
            let line = format!("\"{name}\"<blob>=<NULL>");
            out.stdout.expose().lines().any(|l| l.trim() == line)
        };
        let label = format!("0x00000007 <blob>=\"{service}\"");
        let plain_label = out.stdout.expose().lines().any(|l| l.trim() == label);
        Ok(Some(Found {
            value: shown_value(shown.expose())?,
            from_earlier_version: null("desc") && null("icmt") && plain_label,
        }))
    }

    fn add(&self, service: &str, account: &str, value: &str) -> Result<(), KeychainError> {
        let keychain = self.path.as_deref().map(quoted).unwrap_or_default();
        let hex: String = value.bytes().map(|b| format!("{b:02X}")).collect();
        let line = Secret::new(format!(
            "add-generic-password -U -s {} -a {} -D {} -X \"{hex}\" {keychain}\n",
            quoted(service),
            quoted(account),
            quoted(KIND),
        ));
        match self.run(&["-i"], Some(line))?.code {
            Some(0) => Ok(()),
            code => Err(describe(code)),
        }
    }

    fn remove(&self, service: &str, account: &str) -> Result<bool, KeychainError> {
        let args = ["delete-generic-password", "-s", service, "-a", account];
        match self.run(&args, None)?.code {
            Some(0) => Ok(true),
            Some(NOT_FOUND) => Ok(false),
            code => Err(describe(code)),
        }
    }

    /// Replaces the entry: a changed one would keep the list of programs that may read it.
    fn replace(&self, service: &str, account: &str, value: &Secret) -> Result<(), KeychainError> {
        let parts = parts_of(value.expose());
        if parts.len() <= 1 {
            self.remove(service, account)?;
            self.add(service, account, value.expose())?;
        } else {
            for (i, part) in parts.iter().enumerate() {
                self.remove(service, &part_name(account, i))?;
                self.add(service, &part_name(account, i), part)?;
            }
            let head = format!("{PARTS_MARK}{}:{}", parts.len(), digest(value.expose()));
            self.remove(service, account)?;
            self.add(service, account, &head)?;
        }
        // What a longer value left behind.
        let mut i = if parts.len() <= 1 { 0 } else { parts.len() };
        while self.remove(service, &part_name(account, i))? {
            i += 1;
        }
        Ok(())
    }

    /// Puts a value together that was saved in parts.
    fn joined(&self, service: &str, account: &str, head: Secret) -> Result<Secret, KeychainError> {
        let Some((count, sum)) = head
            .expose()
            .strip_prefix(PARTS_MARK)
            .and_then(|r| r.split_once(':'))
            .and_then(|(n, sum)| Some((n.parse::<usize>().ok()?, sum)))
        else {
            return Ok(head);
        };
        let broken = || KeychainError("the stored value is incomplete; save it again".into());
        let mut value = Zeroizing::new(String::new());
        for i in 0..count {
            let part = self
                .read(service, &part_name(account, i))?
                .ok_or_else(broken)?;
            value.push_str(part.value.expose());
        }
        if digest(&value) != sum {
            return Err(broken());
        }
        Ok(Secret::new(value.to_string()))
    }
}

/// Cut between characters, so every part is text.
fn parts_of(mut value: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    while !value.is_empty() {
        let mut end = value.len().min(PART_BYTES);
        while !value.is_char_boundary(end) {
            end -= 1;
        }
        let (part, rest) = value.split_at(end);
        parts.push(part);
        value = rest;
    }
    parts
}

fn part_name(account: &str, i: usize) -> String {
    format!("{account} (part {})", i + 1)
}

fn digest(value: &str) -> String {
    let sum = Sha256::digest(value.as_bytes());
    sum.iter().map(|b| format!("{b:02x}")).collect()
}

/// A word of a `security -i` line. Callers have refused control characters.
fn quoted(word: &str) -> String {
    format!("\"{}\"", word.replace('\\', "\\\\").replace('"', "\\\""))
}

/// The value in what `-g` prints: `password: "text"`, or `password: 0x7465  "te"` for a value with
/// a backslash or anything that is not printable ASCII.
fn shown_value(shown: &str) -> Result<Secret, KeychainError> {
    let line = shown.lines().find_map(|l| l.strip_prefix("password: "));
    let unreadable = || KeychainError("the security tool's answer was not understood".into());
    let line = line.ok_or_else(unreadable)?;
    if let Some(text) = line.strip_prefix('"').and_then(|l| l.strip_suffix('"')) {
        return Ok(Secret::new(text.into()));
    }
    if line.trim().is_empty() {
        return Ok(Secret::new(String::new()));
    }
    let hex = line
        .strip_prefix("0x")
        .and_then(|l| l.split_whitespace().next())
        .ok_or_else(unreadable)?;
    let bytes = (0..hex.len())
        .step_by(2)
        .map(|i| {
            hex.get(i..i + 2)
                .and_then(|h| u8::from_str_radix(h, 16).ok())
        })
        .collect::<Option<Vec<u8>>>()
        .ok_or_else(unreadable)?;
    String::from_utf8(bytes)
        .map(Secret::new)
        .map_err(|_| KeychainError("stored value is not UTF-8".into()))
}

/// The tool exits with the low byte of the macOS error. Its own text could hold a value.
fn describe(code: Option<i32>) -> KeychainError {
    let hint = match code {
        Some(CANCELLED) => "the keychain prompt was cancelled",
        Some(DENIED) => "keychain access was denied",
        Some(36) => "the keychain is locked and cannot prompt",
        Some(37) => "no default keychain",
        _ => "keychain error",
    };
    KeychainError(format!("{hint} (exit {})", code.unwrap_or(-1)))
}

impl KeychainBackend for SystemKeychain {
    fn get(&self, service: &str, account: &str) -> Result<Option<Secret>, KeychainError> {
        let _turn = self.my_turn()?;
        let key = (service.to_string(), account.to_string());
        if self.refused.lock().unwrap().contains(&key) {
            return Err(KeychainError(
                "you refused access; restart Switchyard to be asked again, or save the value again"
                    .into(),
            ));
        }
        let Some(found) = self.read(service, account)? else {
            return Ok(None);
        };
        if found.from_earlier_version {
            // Tried twice: between deleting and adding, the only copy is the one in memory.
            let _ = self
                .replace(service, account, &found.value)
                .or_else(|_| self.replace(service, account, &found.value));
        }
        self.joined(service, account, found.value).map(Some)
    }

    fn exists(&self, service: &str, account: &str) -> Result<bool, KeychainError> {
        // Without -g nothing secret is read, so this neither asks nor waits for its turn.
        let args = ["find-generic-password", "-s", service, "-a", account];
        match self.run(&args, None)?.code {
            Some(0) => Ok(true),
            Some(NOT_FOUND) => Ok(false),
            code => Err(describe(code)),
        }
    }

    fn set(&self, service: &str, account: &str, value: &Secret) -> Result<(), KeychainError> {
        let _turn = self.my_turn()?;
        self.replace(service, account, value)?;
        let key = (service.to_string(), account.to_string());
        self.refused.lock().unwrap().remove(&key);
        Ok(())
    }

    fn delete(&self, service: &str, account: &str) -> Result<(), KeychainError> {
        let _turn = self.my_turn()?;
        self.remove(service, account)?;
        let mut i = 0;
        while self.remove(service, &part_name(account, i))? {
            i += 1;
        }
        let key = (service.to_string(), account.to_string());
        self.refused.lock().unwrap().remove(&key);
        Ok(())
    }
}
