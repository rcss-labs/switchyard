//! Host keys and certificates: what was offered, what the owner accepted, and for a database
//! what `yard` verified itself.

use super::super::*;
use super::book::{host_key_problem, settle, FullKey, Stored};
use super::life::finished;
use super::owner::Owner;
use super::secret::changed_since;
use crate::call::{ServersAcceptParams, ServersHostKeyParams};
use base64::Engine as _;
use switchyard_proto::{
    is_database, KeyPrint, Server, Servers, HOST_KEY_ACCEPTED, HOST_KEY_CHANGED, HOST_KEY_OFFERED,
    KEY_TYPE_X509, KEY_TYPE_X509_CA, PROBLEM_HOST_KEY_CHANGED, PROBLEM_HOST_KEY_NEW, TLS_CA,
    TLS_NONE, TLS_PINNED, TLS_PUBLIC, TRUST_AUTHORITY, TRUST_NONE,
};

/// The key type under which the attempt of a database without TLS counts as having shown a key.
const NO_KEY: &str = "none";

/// Who says that the other end is the right one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Verifier {
    /// The owner accepted this very key: `ssh`, RDP and a `pinned` database.
    Owner,
    /// The owner accepted an authority, and `yard` verifies against it: `public` and `ca`.
    Authority,
    /// Nobody: a database without TLS.
    Nobody,
    /// A database that does not say how: nothing is shown and nothing is given.
    Unknown,
}

fn verifier(server: &Server) -> Verifier {
    let mode = server.tls.as_ref().map(|tls| tls.mode.as_str());
    match (is_database(&server.protocol), mode) {
        (false, _) | (true, Some(TLS_PINNED)) => Verifier::Owner,
        (true, Some(TLS_PUBLIC | TLS_CA)) => Verifier::Authority,
        (true, Some(TLS_NONE)) => Verifier::Nobody,
        (true, _) => Verifier::Unknown,
    }
}

/// Whether `shown`, the key an attempt showed, still counts for this server. The caller checks
/// the attempt's revision.
pub(super) fn counts(stored: &Stored, shown: &FullKey) -> bool {
    let database = is_database(&stored.server.protocol);
    let accepted = stored.accepted.as_ref() == Some(shown);
    match verifier(&stored.server) {
        Verifier::Owner => accepted && (!database || shown.key_type == KEY_TYPE_X509),
        // Each connection keeps the certificate it verified itself: another one that was
        // verified meanwhile says nothing about it.
        Verifier::Authority => shown.key_type == KEY_TYPE_X509,
        Verifier::Nobody => accepted && shown.key_type == NO_KEY,
        Verifier::Unknown => false,
    }
}

/// Why nobody but the owner can go on with this server: a key to accept, or a login that is held
/// back. Told without connecting to it.
pub(super) fn waits_for_the_owner(stored: &Stored) -> Option<String> {
    let server = &stored.server;
    let shown = |kind| Some(host_key_problem(kind, server).text);
    match server.host_key.state.as_str() {
        HOST_KEY_OFFERED => shown(PROBLEM_HOST_KEY_NEW),
        HOST_KEY_CHANGED => shown(PROBLEM_HOST_KEY_CHANGED),
        // `yard` verifies these itself, so there is nothing to accept before the first login.
        state
            if state != HOST_KEY_ACCEPTED
                && !matches!(verifier(server), Verifier::Authority | Verifier::Nobody) =>
        {
            Some("Try it in Settings first, and accept its key.".into())
        }
        _ => stored.refused.as_ref().map(|refused| refused.text.clone()),
    }
}

/// Whether the stored accepted key can differ from the one a connection that counts showed.
pub(super) fn accepted_may_change(server: &Server) -> bool {
    verifier(server) == Verifier::Authority
}

impl Engine {
    pub(crate) async fn servers_accept_key(
        &self,
        p: ServersAcceptParams,
    ) -> Result<Servers, RpcError> {
        if finished(self.session(&p.session_id)?.state) {
            return Err(conflict("This agent is finished."));
        }
        self.not_lent(&p.session_id, &p.id)?;
        self.accept_key_of(&Owner::session(&p.session_id), &p.id, &p.fingerprint)?;
        self.servers_list(&p.session_id).await
    }

    pub(super) fn accept_key_of(
        &self,
        owner: &Owner,
        id: &str,
        fingerprint: &str,
    ) -> Result<(), RpcError> {
        let mut another = false;
        let mut accepted = false;
        self.change_own_server(owner, id, |stored| {
            let is = |print: &Option<KeyPrint>| {
                print
                    .as_ref()
                    .is_some_and(|print| print.fingerprint == fingerprint)
            };
            let key = &stored.server.host_key;
            if is(&key.offered) {
                accept(stored);
                accepted = true;
            } else {
                // Accepted before and nothing else shown since: there is nothing to do.
                another = key.offered.is_some() || !is(&key.accepted);
            }
            accepted
        })?;
        if another {
            return Err(conflict("The server shows another key now."));
        }
        if accepted {
            self.server_owner_acted(owner, id);
        }
        Ok(())
    }

    /// `{lines}`.
    pub(crate) async fn servers_host_key(&self, p: ServersHostKeyParams) -> ApiResult {
        let caller = self.servers_caller(&p.session_id)?;
        self.may_speak_for(&caller, &self.server_row(&p.session_id, &p.id)?)?;
        let half_a_key = p.key_type.is_some() || p.key.is_some();
        let offered = match (p.key_type, p.key) {
            (Some(key_type), Some(key)) => {
                let bytes = base64::engine::general_purpose::STANDARD
                    .decode(&key)
                    .map_err(|_| invalid("key is not base64"))?;
                let print = KeyPrint {
                    fingerprint: fingerprint(&key_type, &bytes),
                    key_type: key_type.clone(),
                    at: self.now(),
                };
                Some((FullKey { key_type, key }, print))
            }
            _ => None,
        };
        let trust = p.trust.as_deref();
        let mut shown = offered.as_ref().map(|(key, _)| key.clone());
        let mut stale = false;
        let mut refused = false;
        let row = self.change_server(&p.session_id, &p.id, |stored| {
            stale = stored.server.revision != p.revision;
            if stale {
                return false;
            }
            match (verifier(&stored.server), trust, offered) {
                (Verifier::Owner, None, Some((key, print))) => offer(stored, key, print),
                (Verifier::Authority, Some(TRUST_AUTHORITY), Some((key, print)))
                    if key.key_type == KEY_TYPE_X509 =>
                {
                    believe(stored, key, Some(print))
                }
                // No key at all, not even a part of one.
                (Verifier::Nobody, Some(TRUST_NONE), None) if !half_a_key => {
                    let key = FullKey {
                        key_type: NO_KEY.into(),
                        key: String::new(),
                    };
                    shown = Some(key.clone());
                    believe(stored, key, None)
                }
                (_, None, None) => false,
                _ => {
                    refused = true;
                    false
                }
            }
        })?;
        if stale {
            return Err(changed_since());
        }
        if refused {
            return Err(invalid(
                "This server's certificate is not accepted this way.",
            ));
        }
        let (owner, stored) = (row.owner, row.stored);
        if let Some(key) = shown {
            let is_accepted = stored.accepted.as_ref() == Some(&key);
            let which = (owner, p.id.clone());
            self.server_key_seen(&which, &p.attempt, (&key, p.revision), is_accepted);
            if !is_accepted {
                self.server_tell_owner(&caller, &which.0, &stored.server);
            }
        }
        let line = |key_type: &str, key: &str| format!("{} {key_type} {key}", p.asked);
        let accepted = || {
            let accepted = stored.accepted.iter();
            accepted
                .map(|key| line(&key.key_type, &key.key))
                .collect::<Vec<_>>()
        };
        let lines: Vec<String> = match (verifier(&stored.server), trust) {
            (Verifier::Owner, _) | (Verifier::Authority, Some(_)) => accepted(),
            (Verifier::Authority, None) => {
                let ca = stored.server.tls.as_ref().is_some_and(|t| t.mode == TLS_CA);
                let certificates = stored.ca.iter().filter(|_| ca);
                certificates
                    .map(|der| line(KEY_TYPE_X509_CA, der))
                    .collect()
            }
            (Verifier::Nobody | Verifier::Unknown, _) => Vec::new(),
        };
        Ok(json!({ "lines": lines }))
    }
}

/// What `yard` says it verified, or that there is nothing to verify: it becomes the accepted
/// key without the owner. True when what is stored changed.
fn believe(stored: &mut Stored, key: FullKey, print: Option<KeyPrint>) -> bool {
    let state = stored.server.host_key.state.clone();
    if state == HOST_KEY_ACCEPTED && stored.accepted.as_ref() == Some(&key) {
        return false;
    }
    stored.accepted = Some(key);
    stored.offered = None;
    stored.server.host_key.accepted = print;
    stored.server.host_key.offered = None;
    stored.server.host_key.state = HOST_KEY_ACCEPTED.into();
    // Only a key that waited for the owner changes what the row says.
    if [HOST_KEY_OFFERED, HOST_KEY_CHANGED].contains(&state.as_str()) {
        settle(stored);
    }
    true
}

/// What the server showed. True when what is stored changed.
fn offer(stored: &mut Stored, key: FullKey, print: KeyPrint) -> bool {
    let state = &stored.server.host_key.state;
    if stored.accepted.as_ref() == Some(&key) {
        if state == HOST_KEY_ACCEPTED {
            return false;
        }
        // The accepted one again: the change is over.
        stored.offered = None;
        stored.server.host_key.offered = None;
        stored.server.host_key.state = HOST_KEY_ACCEPTED.into();
    } else {
        if stored.offered.as_ref() == Some(&key) {
            return false;
        }
        stored.server.host_key.state = if stored.accepted.is_some() {
            HOST_KEY_CHANGED
        } else {
            HOST_KEY_OFFERED
        }
        .into();
        stored.server.host_key.offered = Some(print);
        stored.offered = Some(key);
    }
    settle(stored);
    true
}

fn accept(stored: &mut Stored) {
    stored.accepted = stored.offered.take();
    let key = &mut stored.server.host_key;
    key.accepted = key.offered.take();
    key.state = HOST_KEY_ACCEPTED.into();
    stored.server.worked_at = None;
    settle(stored);
}

/// The fingerprint as the programs show it: `SHA256:` for SSH, hex pairs for `x509`.
pub(crate) fn fingerprint(key_type: &str, key: &[u8]) -> String {
    let digest = ring::digest::digest(&ring::digest::SHA256, key);
    if key_type == KEY_TYPE_X509 {
        let pairs: Vec<String> = digest.as_ref().iter().map(|b| format!("{b:02x}")).collect();
        return pairs.join(":");
    }
    let text = base64::engine::general_purpose::STANDARD_NO_PAD.encode(digest.as_ref());
    format!("SHA256:{text}")
}
