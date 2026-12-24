//! The calls of the six instruments on agents. A screen says what it shows; only that is read.

use super::*;
use crate::copies::visible;
use crate::files_seen::FilesKey;
use crate::insight::{Insight, Watched};
use crate::RpcError;
use serde::de::DeserializeOwned;

/// Git, a program's `--version` or AWS may take long.
const ANSWERS_WITHIN: Duration = Duration::from_secs(120);

type Part<K, T> = fn(&mut Insight) -> &mut Watched<K, T>;

impl Controller {
    fn edit_insight<R>(&self, f: impl FnOnce(&mut Insight) -> R) -> R {
        let mut out = None;
        self.update(|s| out = Some(f(&mut s.insight)));
        out.expect("the closure runs")
    }

    fn call_insight<T: DeserializeOwned + 'static>(
        &self,
        method: &str,
        params: Value,
        done: impl FnOnce(RpcResult<T>) + Send + 'static,
    ) {
        self.inner
            .client
            .call_within(method, params, ANSWERS_WITHIN, move |result| {
                done(result.and_then(|value| {
                    serde_json::from_value(value).map_err(|e| RpcError::Decode(e.to_string()))
                }))
            });
    }

    fn offers(&self, capability: &str) -> bool {
        self.inner.state.lock().unwrap().has(capability)
    }

    fn reads(&self, capability: &str) -> bool {
        let state = self.inner.state.lock().unwrap();
        state.has(capability) && !state.insight.away
    }

    /// The window went out of sight, or came back and what it shows is read again.
    pub fn set_away(&self, away: bool) {
        let before = {
            let mut state = self.inner.state.lock().unwrap();
            std::mem::replace(&mut state.insight.away, away)
        };
        if before && !away {
            self.read_insight_again();
        }
        self.tools_away(away);
    }

    /// Reads what `part` shows now, if anything.
    fn read<K, T>(&self, capability: &str, method: &str, part: Part<K, T>, params: fn(&K) -> Value)
    where
        K: Clone + PartialEq + Send + 'static,
        T: DeserializeOwned + Send + 'static,
    {
        if !self.reads(capability) {
            return;
        }
        let Some((key, number)) = self.edit_insight(|i| part(i).begin()) else {
            return;
        };
        let this = self.clone();
        self.call_insight::<T>(method, params(&key), move |result| {
            this.edit_insight(|i| part(i).take(number, &key, result));
        });
    }

    pub fn show_branches(&self, shown: bool) {
        if self.edit_insight(|i| i.branches.show(shown.then_some(()))) {
            self.load_branches();
        }
    }

    pub fn load_branches(&self) {
        if !self.reads(CAPABILITY_BRANCHES) {
            return;
        }
        let Some(((), number)) = self.edit_insight(|i| i.branches.begin()) else {
            return;
        };
        let this = self.clone();
        self.call_insight::<Branches>(method::BRANCHES_LIST, json!({}), move |result| {
            this.edit_insight(|i| i.branches_read(number, result));
        });
    }

    pub fn fetch_branches(&self, repo: &str, host: Option<&str>) {
        let key = (repo.to_string(), host.map(str::to_string));
        let number = self.edit_insight(|i| {
            if !i.begin_fetch(&key) {
                return None;
            }
            i.fetch_problems.remove(&key);
            i.branches.begin()
        });
        let Some(((), number)) = number else { return };
        let mut params = json!({"repo": repo});
        if let Some(host) = host {
            params["host"] = json!(host);
        }
        let this = self.clone();
        self.call_insight::<Branches>(method::BRANCHES_FETCH, params, move |result| {
            this.edit_insight(|i| {
                i.end_fetch(&key);
                match result {
                    Ok(branches) => i.branches.take(number, &(), Ok(branches)),
                    Err(e) => {
                        i.fetch_problems.insert(key, visible(&e.user_message()));
                    }
                }
            });
        });
    }

    pub fn show_running(&self, shown: bool) {
        if self.edit_insight(|i| i.running.show(shown.then_some(()))) {
            self.load_running();
        }
    }

    pub fn load_running(&self) {
        if !self.reads(CAPABILITY_RUNNING) {
            return;
        }
        let Some(((), number)) = self.edit_insight(|i| i.running.begin()) else {
            return;
        };
        let this = self.clone();
        self.call_insight::<Running>(method::RUNNING_LIST, json!({}), move |result| {
            this.edit_insight(|i| i.running_read(number, result));
        });
    }

    /// Ends exactly that row, on the owner's click.
    pub fn stop_running(&self, id: &str, force: bool) {
        if !self.offers(CAPABILITY_RUNNING) {
            return;
        }
        let number = self.edit_insight(|i| {
            i.set_stop_note(id, None);
            i.running.begin()
        });
        let Some(((), number)) = number else { return };
        let mut params = json!({"id": id});
        if force {
            params["force"] = json!(true);
        }
        let (this, id) = (self.clone(), id.to_string());
        self.call_insight::<Running>(method::RUNNING_STOP, params, move |result| {
            let gone = matches!(&result, Err(RpcError::Rpc { code, .. }) if *code == error_code::NOT_FOUND);
            this.edit_insight(|i| match result {
                Ok(running) => i.running.take(number, &(), Ok(running)),
                Err(e) => i.set_stop_note(
                    &id,
                    Some(match gone {
                        true => "It already ended.".into(),
                        false => visible(&e.user_message()),
                    }),
                ),
            });
        });
    }

    pub fn show_files(&self, key: Option<FilesKey>) {
        if self.edit_insight(|i| i.files.show(key)) {
            self.load_files();
        }
    }

    pub fn load_files(&self) {
        self.read(
            CAPABILITY_FILES_SEEN,
            method::SESSIONS_FILES,
            |i| &mut i.files,
            |key: &FilesKey| {
                let mut params = json!({"id": key.id, "against": key.against});
                if !key.query.is_empty() {
                    params["query"] = json!(key.query);
                }
                params
            },
        );
    }

    pub fn show_toolbox(&self, id: Option<String>) {
        if self.edit_insight(|i| i.toolbox.show(id)) {
            self.load_toolbox(false);
        }
    }

    pub fn load_toolbox(&self, refresh: bool) {
        let params: fn(&String) -> Value = match refresh {
            true => |id| json!({"id": id, "refresh": true}),
            false => |id| json!({"id": id}),
        };
        self.read(
            CAPABILITY_TOOLBOX,
            method::SESSIONS_TOOLBOX,
            |i| &mut i.toolbox,
            params,
        );
    }

    /// "Use my terminal's PATH from now".
    pub fn refresh_path(
        &self,
        host: Option<&str>,
        done: impl FnOnce(RpcResult<()>) + Send + 'static,
    ) {
        let params = match host {
            Some(host) => json!({"host": host}),
            None => json!({}),
        };
        let this = self.clone();
        self.call_insight::<Value>(method::AGENTS_REFRESH_PATH, params, move |result| {
            this.load_toolbox(true);
            done(result.map(|_| ()));
        });
    }

    pub fn show_account(&self, id: Option<String>) {
        if self.edit_insight(|i| i.account.show(id)) {
            self.load_account(false, false);
        }
    }

    pub fn load_account(&self, refresh: bool, ask_aws: bool) {
        // A read on the way of a question to AWS would pass its answer.
        if self
            .inner
            .state
            .lock()
            .unwrap()
            .insight
            .asking_aws()
            .is_some()
        {
            return;
        }
        if ask_aws {
            return self.ask_aws();
        }
        let params: fn(&String) -> Value = match refresh {
            true => |id| json!({"id": id, "refresh": true}),
            false => |id| json!({"id": id}),
        };
        self.read(
            CAPABILITY_ACCOUNT,
            method::SESSIONS_ACCOUNT,
            |i| &mut i.account,
            params,
        );
    }

    fn ask_aws(&self) {
        if !self.reads(CAPABILITY_ACCOUNT) {
            return;
        }
        let Some((id, number)) = self.edit_insight(|i| {
            let asked = i.account.begin();
            i.set_asking_aws(asked.as_ref().map(|a| a.0.clone()));
            asked
        }) else {
            return;
        };
        let params = json!({"id": id, "refresh": true, "ask_aws": true});
        let this = self.clone();
        self.call_insight::<Account>(method::SESSIONS_ACCOUNT, params, move |result| {
            this.edit_insight(|i| {
                i.set_asking_aws(None);
                i.account.take(number, &id, result);
            });
        });
    }

    pub fn show_bundles(&self, id: Option<String>) {
        if self.edit_insight(|i| i.show_bundles(id)) {
            self.load_bundles();
        }
    }

    pub fn load_bundles(&self) {
        self.read(
            CAPABILITY_BUNDLES,
            method::BUNDLES_LIST,
            |i| &mut i.bundles,
            |id: &String| json!({"session_id": id}),
        );
    }

    /// A bundle for a running agent: it is told when it is ready.
    fn take_bundle(&self, session: &str, method: &str, params: Value) {
        if !self.offers(CAPABILITY_BUNDLES) {
            return;
        }
        self.edit_insight(|i| i.set_bundle_problem(session, None));
        let (this, session) = (self.clone(), session.to_string());
        self.call_insight::<Bundle>(method, params, move |result| {
            this.edit_insight(|i| match result {
                Ok(answer) => {
                    let bundle = i.newest(&session, answer);
                    i.tell_later(&session, &bundle.id);
                    i.bundle_changed(&session, bundle);
                }
                Err(e) => i.set_bundle_problem(&session, Some(visible(&e.user_message()))),
            });
            // It may be ready already.
            this.tell_waiting(&session);
        });
    }

    pub fn add_bundle(&self, session: &str, path: &str, on_host: bool) {
        let mut params = json!({"session_id": session, "path": path});
        if on_host {
            params["on_host"] = json!(true);
        }
        self.take_bundle(session, method::BUNDLES_ADD, params);
    }

    pub fn bundle_from_ticket(&self, session: &str, item: &str, attachment: &str) {
        let params = json!({"session_id": session, "item_id": item, "attachment_id": attachment});
        self.take_bundle(session, method::BUNDLES_FROM_TICKET, params);
    }

    /// "Cancel" and "Remove".
    pub fn drop_bundle(&self, session: &str, id: &str, cancel: bool) {
        let method = match cancel {
            true => method::BUNDLES_CANCEL,
            false => method::BUNDLES_REMOVE,
        };
        let number = self.edit_insight(|i| i.bundles.begin());
        let Some((of, number)) = number.filter(|n| n.0 == session) else {
            return;
        };
        let (this, session) = (self.clone(), session.to_string());
        self.call_insight::<Vec<Bundle>>(
            method,
            json!({"session_id": session, "id": id}),
            move |result| {
                this.edit_insight(|i| {
                    if result.is_ok() {
                        i.set_bundle_problem(&session, None);
                    }
                    i.bundles.take(number, &of, result)
                });
            },
        );
    }

    /// Emits what this agent is to be told of now.
    pub(super) fn tell_waiting(&self, session: &str) {
        if !self
            .inner
            .state
            .lock()
            .unwrap()
            .insight
            .to_tell_of()
            .contains(session)
        {
            return;
        }
        let blocked = {
            let state = self.inner.state.lock().unwrap();
            let agent = state.agents.get(session);
            agent.and_then(crate::attach::block).is_some()
        };
        for id in self.edit_insight(|i| i.take_ready(session, blocked)) {
            self.emit(Change::TellBundle {
                session_id: session.into(),
                id,
            });
        }
    }

    /// A `bundle_changed` may have been missed: the lists of those still to be told of are read.
    fn hear_missed_bundles(&self) {
        if !self.offers(CAPABILITY_BUNDLES) {
            return;
        }
        let sessions = self.inner.state.lock().unwrap().insight.to_tell_of();
        for session in sessions {
            let this = self.clone();
            self.call_insight::<Vec<Bundle>>(
                method::BUNDLES_LIST,
                json!({"session_id": session}),
                move |result| {
                    let Ok(list) = result else { return };
                    this.edit_insight(|i| {
                        for bundle in list {
                            i.bundle_event(&session, bundle);
                        }
                    });
                    this.tell_waiting(&session);
                },
            );
        }
    }

    /// Nothing could be typed for this bundle.
    pub fn bundle_not_told(&self, session: &str, id: &str) {
        self.edit_insight(|i| i.hold_back(session, id));
    }

    /// The paste that tells a running agent about a bundle.
    pub fn bundle_told(
        &self,
        session: &str,
        id: &str,
        done: impl FnOnce(RpcResult<BundleTold>) + Send + 'static,
    ) {
        self.edit_insight(|i| i.told(session, id));
        self.call_insight::<BundleTold>(
            method::BUNDLES_TOLD,
            json!({"session_id": session, "id": id}),
            done,
        );
    }

    /// A new connection: what is on screen is read again, nothing else.
    pub(super) fn read_insight_again(&self) {
        self.load_branches();
        self.load_running();
        self.load_files();
        self.load_toolbox(false);
        self.load_account(false, false);
        self.load_bundles();
        self.hear_missed_bundles();
    }
}
