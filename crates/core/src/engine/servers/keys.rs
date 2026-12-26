//! Host keys and certificates: what was offered, what the owner accepted.

use super::super::*;
use super::book::{settle, FullKey, Stored};
use super::life::finished;
use super::secret::changed_since;
use crate::call::{ServersAcceptParams, ServersHostKeyParams};
use base64::Engine as _;
use switchyard_proto::{
    KeyPrint, Servers, HOST_KEY_ACCEPTED, HOST_KEY_CHANGED, HOST_KEY_OFFERED, KEY_TYPE_X509,
};

impl Engine {
    pub(crate) async fn servers_accept_key(
        &self,
        p: ServersAcceptParams,
    ) -> Result<Servers, RpcError> {
        if finished(self.session(&p.session_id)?.state) {
            return Err(conflict("This agent is finished."));
        }
        let mut another = false;
        let mut accepted = false;
        self.change_server(&p.session_id, &p.id, |stored| {
            let is = |print: &Option<KeyPrint>| {
                print
                    .as_ref()
                    .is_some_and(|print| print.fingerprint == p.fingerprint)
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
            self.server_owner_acted(&p.session_id, &p.id);
        }
        self.servers_list(&p.session_id).await
    }

    /// `{lines}`.
    pub(crate) async fn servers_host_key(&self, p: ServersHostKeyParams) -> ApiResult {
        let session = self.session(&p.session_id)?;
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
        let shown = offered.as_ref().map(|(key, _)| key.clone());
        let mut stale = false;
        let stored = self.change_server(&p.session_id, &p.id, |stored| {
            stale = stored.server.revision != p.revision;
            !stale && offered.is_some_and(|(key, print)| offer(stored, key, print))
        })?;
        if stale {
            return Err(changed_since());
        }
        if let Some(key) = shown {
            let is_accepted = stored.accepted.as_ref() == Some(&key);
            self.server_key_seen(
                &p.session_id,
                &p.id,
                &p.attempt,
                (&key, p.revision),
                is_accepted,
            );
            if !is_accepted {
                self.server_tell_owner(&session, &stored.server);
            }
        }
        let lines: Vec<String> = stored
            .accepted
            .iter()
            .map(|key| format!("{} {} {}", p.asked, key.key_type, key.key))
            .collect();
        Ok(json!({ "lines": lines }))
    }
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
