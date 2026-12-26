//! The calls about the calendar and the hold. Nothing is asked of a Core without the capability.

use super::Controller;
use crate::calendar::{CalendarChange, Edit};
use crate::client::{Client, ClientConfig, ClientEvent};
use crate::error::{RpcError, RpcResult};
use crate::secret::Secret;
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;
use switchyard_proto::*;

/// Core's error for `calendar.set_client` while a sign-in waits.
const BUSY: i64 = -32005;
/// How often, a tenth of a second apart, a sign-in that was closed is waited for.
const TRIES: u32 = 50;

/// The switches waiting to be stored; the first is on its way.
pub(super) type Saves = VecDeque<(u64, CalendarChange, super::Done)>;

type Answer = Box<dyn FnOnce(RpcResult<String>) + Send>;

/// One `calendar.sign_in` and the connection it keeps open while Core waits.
pub(super) struct SignIn {
    client: Client,
    done: Mutex<Option<Answer>>,
    /// Core's address came: an answer of `calendar.accounts` asked after this number says
    /// whether it still waits. 0 before.
    since: AtomicU64,
}

/// Closing joins the connection thread, so it is never done on that thread or the main loop.
fn close(sign_in: Arc<SignIn>) {
    std::thread::spawn(move || sign_in.client.stop());
}

impl Controller {
    fn can(&self, capability: &str) -> bool {
        self.inner.state.lock().unwrap().has(capability)
    }

    pub fn load_calendar(&self) {
        self.load_calendar_accounts();
        if !self.can(CAPABILITY_CALENDAR) {
            return;
        }
        let (this, ticket) = (self.clone(), self.ticket());
        self.inner
            .client
            .call_typed("calendar.now", json!({}), move |result| {
                this.update(|s| s.calendar.take_now(ticket, result));
            });
    }

    pub fn load_calendar_accounts(&self) {
        if !self.can(CAPABILITY_CALENDAR) {
            return;
        }
        let (this, ticket) = (self.clone(), self.ticket());
        self.inner
            .client
            .call_typed("calendar.accounts", json!({}), move |result| {
                this.took_accounts(ticket, result);
            });
    }

    pub fn load_hold(&self) {
        if !self.can(CAPABILITY_HOLD) {
            return;
        }
        let (this, ticket) = (self.clone(), self.ticket());
        self.inner
            .client
            .call_typed("hold.get", json!({}), move |result| {
                this.update(|s| s.calendar.take_hold(ticket, result));
            });
    }

    fn took_accounts(&self, ticket: u64, result: RpcResult<CalendarAccounts>) {
        let mut over = false;
        self.update(|s| over = s.calendar.take_accounts(ticket, result) && !s.calendar.waits());
        if !over {
            return;
        }
        let ended = {
            let mut slot = self.inner.sign_in.lock().unwrap();
            let asked_after = |a: &Arc<SignIn>| {
                let since = a.since.load(Ordering::SeqCst);
                since != 0 && ticket > since
            };
            slot.take_if(|a| asked_after(a))
        };
        if let Some(sign_in) = ended {
            close(sign_in);
            let signing_in = self.signing_in();
            self.update(|s| s.calendar.signing_in = signing_in);
        }
    }

    /// Whether a sign-in is held now: another may have started since one was taken out. Read
    /// before `update`, which holds the state.
    fn signing_in(&self) -> bool {
        self.inner.sign_in.lock().unwrap().is_some()
    }

    /// `calendar.sign_in` on a connection of its own, which stays open while Core waits. A second
    /// one replaces the first. `done` gets the address, or is dropped when the owner cancels.
    pub fn sign_in(&self, done: impl FnOnce(RpcResult<String>) + Send + 'static) {
        if !self.can(CAPABILITY_CALENDAR) {
            return;
        }
        self.update(|s| s.calendar.lost = false);
        let config = ClientConfig::new(self.inner.client.socket_path());
        let this = self.clone();
        let asked = std::sync::atomic::AtomicBool::new(false);
        let sign_in = Arc::new_cyclic(|weak: &Weak<SignIn>| {
            let weak = weak.clone();
            let handler = Arc::new(move |event: ClientEvent| {
                let Some(sign_in) = weak.upgrade() else {
                    return;
                };
                match event {
                    ClientEvent::Ready { .. } if !asked.swap(true, Ordering::SeqCst) => {
                        let (this, weak) = (this.clone(), weak.clone());
                        sign_in
                            .client
                            .call_typed("calendar.sign_in", json!({}), move |result| {
                                this.signed_in(&weak, result)
                            });
                    }
                    ClientEvent::Disconnected { .. } => {
                        this.signed_in(&weak, Err(RpcError::Disconnected));
                    }
                    _ => {}
                }
            });
            SignIn {
                client: Client::new(config, handler),
                done: Mutex::new(Some(Box::new(done))),
                since: AtomicU64::new(0),
            }
        });
        let before = self.inner.sign_in.lock().unwrap().replace(sign_in.clone());
        if let Some(before) = before {
            before.done.lock().unwrap().take();
            close(before);
        }
        self.update(|s| s.calendar.signing_in = true);
        sign_in.client.start();
    }

    /// The answer of a sign-in, or the loss of its connection. Nothing when it was cancelled.
    fn signed_in(&self, sign_in: &Weak<SignIn>, result: RpcResult<SignInAnswer>) {
        let Some(sign_in) = sign_in.upgrade() else {
            return;
        };
        let done = sign_in.done.lock().unwrap().take();
        match result {
            Ok(answer) => {
                let Some(done) = done else { return };
                sign_in.since.store(self.ticket(), Ordering::SeqCst);
                done(Ok(answer.url));
                self.load_calendar_accounts();
            }
            Err(e) => {
                let held = self
                    .inner
                    .sign_in
                    .lock()
                    .unwrap()
                    .take_if(|a| Arc::ptr_eq(a, &sign_in));
                if let Some(held) = held {
                    close(held);
                    // With the address given, nobody else hears that the sign-in is gone.
                    let unheard = done.is_none() && e == RpcError::Disconnected;
                    let signing_in = self.signing_in();
                    self.update(|s| {
                        s.calendar.signing_in = signing_in;
                        s.calendar.lost |= unheard;
                    });
                    if let Some(done) = done {
                        done(Err(e));
                    }
                }
            }
        }
    }

    /// Closes the connection of the sign-in: that cancels it in Core.
    pub fn cancel_sign_in(&self) {
        let held = self.inner.sign_in.lock().unwrap().take();
        if let Some(sign_in) = held {
            sign_in.done.lock().unwrap().take();
            close(sign_in);
            self.update(|s| s.calendar.signing_in = false);
            self.load_calendar_accounts();
        }
    }

    /// The connection to Core was lost: whoever waits for the address hears it.
    pub(super) fn lose_sign_in(&self) {
        let held = self.inner.sign_in.lock().unwrap().take();
        if let Some(sign_in) = held {
            let done = sign_in.done.lock().unwrap().take();
            close(sign_in);
            if let Some(done) = done {
                done(Err(RpcError::Disconnected));
            }
        }
    }

    /// For tests: the pause between two looks at a sign-in that was closed.
    pub fn set_sign_in_step(&self, step: Duration) {
        *self.inner.sign_in_step.lock().unwrap() = step;
    }

    /// `calendar.set_client`; an empty id disconnects. A sign-in that waits is cancelled first,
    /// and Core is asked until it is gone.
    pub fn set_calendar_client(
        &self,
        client_id: String,
        secret: Secret,
        done: impl FnOnce(RpcResult<()>) + Send + 'static,
    ) {
        if !self.can(CAPABILITY_CALENDAR) {
            return done(Ok(()));
        }
        let mut busy = false;
        self.update(|s| {
            busy = s.calendar.saving_client;
            s.calendar.saving_client = true;
            s.calendar.lost = false;
        });
        // A second one would carry no secret, and Core would remove the stored one.
        if busy {
            return done(Err(RpcError::Local(
                "The client is still being saved.".into(),
            )));
        }
        self.cancel_sign_in();
        let this = self.clone();
        let done = move |result: RpcResult<()>| {
            this.update(|s| s.calendar.saving_client = false);
            done(result);
        };
        self.set_client_when_free(client_id, secret, 0, Box::new(done));
    }

    fn set_client_when_free(
        &self,
        client_id: String,
        secret: Secret,
        tries: u32,
        done: super::Done,
    ) {
        let this = self.clone();
        let again = move |this: Controller, client_id, secret, done| {
            let step = *this.inner.sign_in_step.lock().unwrap();
            std::thread::spawn(move || {
                std::thread::sleep(step);
                this.set_client_when_free(client_id, secret, tries + 1, done);
            });
        };
        self.inner.client.call_typed(
            "calendar.accounts",
            json!({}),
            move |result: RpcResult<CalendarAccounts>| {
                if let Err(RpcError::Disconnected) = result {
                    return done(Err(RpcError::Disconnected));
                }
                let waits = result.as_ref().ok().and_then(|a| a.sign_in.as_ref());
                if waits.is_some_and(|s| s.state == SignInStep::Waiting) && tries < TRIES {
                    return again(this, client_id, secret, done);
                }
                let mut params = json!({"client_id": client_id});
                if !secret.expose().is_empty() {
                    params["secret"] = secret.expose().into();
                }
                let (after, ticket) = (this.clone(), this.ticket());
                this.inner.client.call_typed(
                    "calendar.set_client",
                    params,
                    move |result: RpcResult<CalendarAccounts>| match result {
                        Err(RpcError::Rpc { code: BUSY, .. }) if tries < TRIES => {
                            again(after, client_id, secret, done)
                        }
                        Ok(accounts) => {
                            after.took_accounts(ticket, Ok(accounts));
                            after.load_calendar();
                            after.load_hold();
                            done(Ok(()));
                        }
                        Err(e) => done(Err(e)),
                    },
                );
            },
        );
    }

    pub fn remove_calendar_account(
        &self,
        account: &str,
        done: impl FnOnce(RpcResult<()>) + Send + 'static,
    ) {
        if !self.can(CAPABILITY_CALENDAR) {
            return done(Ok(()));
        }
        self.update(|s| s.calendar.lost = false);
        let (this, ticket) = (self.clone(), self.ticket());
        self.inner.client.call_typed(
            "calendar.remove_account",
            json!({"account": account}),
            move |result: RpcResult<CalendarAccounts>| match result {
                Ok(accounts) => {
                    this.took_accounts(ticket, Ok(accounts));
                    done(Ok(()));
                }
                Err(e) => done(Err(e)),
            },
        );
    }

    /// Saves one change of `Settings.calendar`: Core replaces the whole object, so it is read
    /// anew, changed and sent whole, and nothing else with it. One at a time, so that a second
    /// switch does not undo the first.
    pub fn save_calendar(
        &self,
        change: CalendarChange,
        done: impl FnOnce(RpcResult<()>) + Send + 'static,
    ) {
        if !self.can(CAPABILITY_CALENDAR) {
            return done(Ok(()));
        }
        let id = self.ticket();
        self.update(|s| {
            s.calendar.lost = false;
            s.calendar.edits.push(Edit {
                id,
                change: change.clone(),
                saved_at: None,
            });
        });
        let first = {
            let mut saves = self.inner.calendar_saves.lock().unwrap();
            saves.push_back((id, change, Box::new(done)));
            saves.len() == 1
        };
        if first {
            self.next_calendar_save();
        }
    }

    fn next_calendar_save(&self) {
        let front = {
            let saves = self.inner.calendar_saves.lock().unwrap();
            saves.front().map(|(_, change, _)| change.clone())
        };
        let Some(change) = front else { return };
        let this = self.clone();
        self.inner.client.call(
            method::SETTINGS_GET,
            json!({}),
            move |result: RpcResult<Value>| {
                let read = result.and_then(|mut all| match all.get_mut("calendar") {
                    Some(calendar) => serde_json::from_value::<CalendarSettings>(calendar.take())
                        .map_err(|e| RpcError::Decode(e.to_string())),
                    None => Ok(CalendarSettings::default()),
                });
                let mut calendar = match read {
                    Ok(calendar) => calendar,
                    Err(e) => return this.saved_calendar(Err(e)),
                };
                change.apply(&mut calendar);
                let after = this.clone();
                this.inner.client.call(
                    method::SETTINGS_SAVE,
                    json!({"settings": {"calendar": &calendar}}),
                    move |result: RpcResult<Value>| {
                        after.saved_calendar(result.map(|_| calendar));
                    },
                );
            },
        );
    }

    fn saved_calendar(&self, result: RpcResult<CalendarSettings>) {
        // Under the one lock: a switch pressed after it, with nothing left, starts itself.
        let (front, more) = {
            let mut saves = self.inner.calendar_saves.lock().unwrap();
            (saves.pop_front(), !saves.is_empty())
        };
        let Some((id, _, done)) = front else { return };
        let ticket = self.ticket();
        self.update(|s| match &result {
            Ok(stored) => {
                if let Some(settings) = &mut s.settings {
                    settings.calendar = stored.clone();
                }
                for edit in s.calendar.edits.iter_mut().filter(|e| e.id == id) {
                    edit.saved_at = Some(ticket);
                }
            }
            // What was not stored does not stay on the screen.
            Err(_) => s.calendar.edits.retain(|e| e.id != id),
        });
        if result.is_ok() {
            self.load_calendar_accounts();
        }
        done(result.map(|_| ()));
        if more {
            self.next_calendar_save();
        }
    }

    pub fn hold_start(&self, minutes: u32, done: impl FnOnce(RpcResult<()>) + Send + 'static) {
        self.hold_call("hold.start", json!({"minutes": minutes}), done);
    }

    pub fn hold_release(&self, done: impl FnOnce(RpcResult<()>) + Send + 'static) {
        self.hold_call("hold.release", json!({}), done);
    }

    fn hold_call(
        &self,
        method: &str,
        params: Value,
        done: impl FnOnce(RpcResult<()>) + Send + 'static,
    ) {
        if !self.can(CAPABILITY_HOLD) {
            return done(Ok(()));
        }
        let (this, ticket) = (self.clone(), self.ticket());
        self.inner.client.call_typed(
            method,
            params,
            move |result: RpcResult<Hold>| match result {
                Ok(hold) => {
                    this.update(|s| s.calendar.take_hold(ticket, Ok(hold)));
                    done(Ok(()));
                }
                Err(e) => done(Err(e)),
            },
        );
    }
}
