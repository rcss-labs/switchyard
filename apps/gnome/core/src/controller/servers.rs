//! `servers.*` (docs/api.md, "Servers"): the list of the agent whose panel is open, and the calls
//! of its rows.

use super::Controller;
use crate::RpcResult;
use serde_json::{json, Value};
use switchyard_proto::{
    method, Servers, CAPABILITY_SAVED_SERVERS, CAPABILITY_SERVERS, SAVED_OWNER,
};

/// A call about a server, as Core takes it: the connections saved in Settings have methods of
/// their own and name no agent.
fn addressed(method_name: &str, mut params: Value) -> (String, Value) {
    if params["session_id"] != SAVED_OWNER {
        return (method_name.to_string(), params);
    }
    if let Some(named) = params.as_object_mut() {
        named.remove("session_id");
    }
    (format!("saved_{method_name}"), params)
}

impl Controller {
    /// The agent whose "Servers" panel is on screen; `None` when the panel goes.
    pub fn show_servers(&self, session: Option<String>) {
        let mut read = false;
        self.update(|s| read = s.servers.show(session));
        if read {
            self.load_servers();
        }
    }

    /// The list of `owner` goes from the screen; another one that came meanwhile stays.
    pub fn hide_servers(&self, owner: &str) {
        if self.snapshot().servers.shown.as_deref() == Some(owner) {
            self.show_servers(None);
        }
    }

    /// Reads the list of the agent that is shown, from a Core that has it.
    pub fn load_servers(&self) {
        let state = self.snapshot();
        let Some(session) = state.servers.shown.clone() else {
            return;
        };
        let capability = match session == SAVED_OWNER {
            true => CAPABILITY_SAVED_SERVERS,
            false => CAPABILITY_SERVERS,
        };
        if !state.has(capability) {
            return;
        }
        let (this, ticket) = (self.clone(), self.ticket());
        let (name, params) = addressed(method::SERVERS_LIST, json!({"session_id": session}));
        self.request(&name, params, move |result: RpcResult<Servers>| {
            this.update(|s| {
                s.servers.take(ticket, &session, result);
            });
        });
    }

    /// One of the calls that change the list and answer it: `servers.save`, `remove` and
    /// `accept_key`. `params` names the agent. The answer is numbered when it is asked for, so it
    /// does not win over a list that was read later; after one that was overtaken, and after a
    /// refusal, the list is read again.
    pub fn servers_call(
        &self,
        method: &str,
        params: Value,
        done: impl FnOnce(RpcResult<Servers>) + Send + 'static,
    ) {
        let session = params["session_id"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        let (this, ticket) = (self.clone(), self.ticket());
        let (name, params) = addressed(method, params);
        self.request(&name, params, move |result: RpcResult<Servers>| {
            let mut taken = false;
            if let Ok(list) = &result {
                this.update(|s| taken = s.servers.take(ticket, &session, Ok(list.clone())));
            }
            if !taken {
                this.load_servers();
            }
            done(result);
        });
    }

    /// Marks a server as having something under way, so that nothing else is asked about it.
    /// False when it already had.
    pub fn hold_server(&self, session: &str, id: &str) -> bool {
        let mut free = false;
        self.update(|s| {
            free = !s.servers.is_busy(session, id);
            if free {
                s.servers.set_held(session, id, true);
            }
        });
        free
    }

    pub fn release_server(&self, session: &str, id: &str) {
        self.update(|s| s.servers.set_held(session, id, false));
    }

    /// `servers.try`: the server is "Trying…" until Core answers. A try that is under way is not
    /// asked again.
    pub fn try_server(
        &self,
        session: &str,
        id: &str,
        done: impl FnOnce(RpcResult<Servers>) + Send + 'static,
    ) {
        let mut under_way = false;
        self.update(|s| {
            under_way = s.servers.is_busy(session, id);
            if !under_way {
                s.servers.set_trying(session, id, true);
            }
        });
        if under_way {
            return;
        }
        let this = self.clone();
        let (of, server) = (session.to_string(), id.to_string());
        self.servers_call(
            method::SERVERS_TRY,
            json!({"session_id": session, "id": id}),
            move |result| {
                this.update(|s| s.servers.set_trying(&of, &server, false));
                done(result);
            },
        );
    }

    /// `servers.open`: what to run to open the desktop.
    pub fn open_server(
        &self,
        session: &str,
        id: &str,
        done: impl FnOnce(RpcResult<Vec<String>>) + Send + 'static,
    ) {
        self.request(
            method::SERVERS_OPEN,
            json!({"session_id": session, "id": id}),
            move |result: RpcResult<Value>| {
                done(result.and_then(|answer| {
                    serde_json::from_value(answer["argv"].clone())
                        .map_err(|e| crate::RpcError::Decode(e.to_string()))
                }));
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::ClientConfig;
    use crate::testing::{enable_servers, sample_data, FakeCore};
    use crate::RpcError;
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    fn until(what: &str, done: impl Fn() -> bool) {
        let end = Instant::now() + Duration::from_secs(10);
        while !done() {
            assert!(Instant::now() < end, "waited for {what}");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn the_list_of_the_shown_agent_follows_core() {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("core.sock");
        let mut data = sample_data();
        enable_servers(&mut data);
        let id = data.sessions[0].id.clone();
        let other = data.sessions[1].id.clone();
        data.method_delays
            .insert(method::SERVERS_TRY.into(), Duration::from_millis(300));
        let core = FakeCore::start(&socket, data);
        let controller = Controller::new(ClientConfig::new(&socket));
        controller.start();
        until("Core", || controller.snapshot().has(CAPABILITY_SERVERS));
        let read = || {
            let state = controller.snapshot();
            state.servers.list(&id).map(|l| l.servers.len())
        };
        controller.show_servers(Some(id.clone()));
        until("the list", || read() == Some(4));
        // A change of this agent's list is read; one of another agent's is not.
        let lists = || {
            core.methods_called()
                .iter()
                .filter(|m| *m == "servers.list")
                .count()
        };
        let before = lists();
        core.push_event(&switchyard_proto::Event::ServersChanged { session_id: other });
        core.data()
            .servers
            .as_mut()
            .unwrap()
            .lists
            .get_mut(&id)
            .unwrap()
            .servers
            .pop();
        core.push_event(&switchyard_proto::Event::ServersChanged {
            session_id: id.clone(),
        });
        until("the change", || read() == Some(3));
        assert_eq!(lists(), before + 1);
        // Trying until Core answers, and asked once.
        let (tx, rx) = mpsc::channel();
        for _ in 0..2 {
            let tx = tx.clone();
            controller.try_server(&id, "s1", move |r| tx.send(r.map(|_| ())).unwrap());
        }
        assert!(controller.snapshot().servers.is_trying(&id, "s1"));
        rx.recv_timeout(Duration::from_secs(10)).unwrap().unwrap();
        assert!(!controller.snapshot().servers.is_trying(&id, "s1"));
        let tries = core.methods_called();
        assert_eq!(tries.iter().filter(|m| *m == "servers.try").count(), 1);
        // A refusal names its field, whatever its code.
        core.data().servers.as_mut().unwrap().refuse_save =
            Some((Some("port"), -32602, "The port is 1 to 65535.".into()));
        let (tx, rx) = mpsc::channel();
        controller.servers_call(
            method::SERVERS_SAVE,
            json!({"session_id": id, "server": {}}),
            move |r| tx.send(r.map(|_| ())).unwrap(),
        );
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(10)).unwrap(),
            Err(RpcError::Refused {
                field: "port".into(),
                message: "The port is 1 to 65535.".into()
            })
        );
        // A refused change may mean the list is not what it was: it is read again.
        until("the list after the refusal", || lists() == before + 2);
        // An answer that a later list overtook is not taken, and the list is read once more.
        let (tx, rx) = mpsc::channel();
        controller.try_server(&id, "s1", move |r| tx.send(r.map(|_| ())).unwrap());
        // Nothing else is asked about a server while it is tried, and asking leaves no mark.
        assert!(!controller.hold_server(&id, "s1"));
        controller.load_servers();
        rx.recv_timeout(Duration::from_secs(10)).unwrap().unwrap();
        until("the list after the overtaken answer", || {
            lists() == before + 4
        });
        assert!(!controller.snapshot().servers.is_busy(&id, "s1"));
        // Opening answers what to run.
        core.data().servers.as_mut().unwrap().open = vec!["/usr/bin/yard".into()];
        let (tx, rx) = mpsc::channel();
        controller.open_server(&id, "s3", move |r| tx.send(r).unwrap());
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(10)).unwrap(),
            Ok(vec!["/usr/bin/yard".to_string()])
        );
        controller.stop();
    }
}
