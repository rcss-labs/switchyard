//! `tunnels.*` and `logs.*`: read at the connection and after a change, never while the window is
//! closed or suspended. What an answer and an event say about a log is taken only for a log that
//! this app has open.

use super::Controller;
use crate::error::{RpcError, RpcResult};
use serde_json::{json, Value};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use switchyard_proto::logs::{LogsFilter, LogsOpen};
use switchyard_proto::{error_code, method};

impl Controller {
    /// What `set_away` does for the tunnels and the logs.
    pub(super) fn tools_away(&self, away: bool) {
        if self.inner.away.swap(away, Ordering::SeqCst) == away {
            return;
        }
        self.plan_pause(away);
        if !away {
            if self.inner.tunnels_stale.load(Ordering::SeqCst) {
                self.load_tunnels();
            }
            self.refresh_logs();
        }
    }

    pub(super) fn tools_after_connect(&self) {
        if crate::tunnels::supported(&self.snapshot().capabilities) {
            self.load_tunnels();
        } else {
            self.update(|s| s.tunnels = None);
        }
        self.refresh_logs();
    }

    pub fn load_tunnels(&self) {
        if !crate::tunnels::supported(&self.snapshot().capabilities) {
            return;
        }
        let away = self.inner.away.load(Ordering::SeqCst);
        self.inner.tunnels_stale.store(away, Ordering::SeqCst);
        if !away {
            self.tunnels_call(method::TUNNELS_LIST, json!({}), |_| {});
        }
    }

    /// Any of `tunnels.*`: each answers with the list.
    pub fn tunnels_call(
        &self,
        method: &str,
        params: Value,
        done: impl FnOnce(RpcResult<()>) + Send + 'static,
    ) {
        let this = self.clone();
        self.request::<Value>(method, params, move |answer| {
            done(answer.and_then(|value| {
                let read = crate::tunnels::read(value).map_err(RpcError::Local)?;
                if this.snapshot().tunnels.as_deref() != Some(&read) {
                    this.update(|s| s.tunnels = Some(Arc::new(read)));
                }
                Ok(())
            }));
        });
    }

    /// `timeline.get`. The answer may be large: it is read here, off the thread of the window.
    pub fn timeline_get(
        &self,
        params: Value,
        done: impl FnOnce(RpcResult<switchyard_proto::timeline::Timeline>) + Send + 'static,
    ) {
        self.request::<Value>(method::TIMELINE_GET, params, move |answer| {
            done(answer.and_then(|value| crate::timeline::read(value).map_err(RpcError::Local)));
        });
    }

    /// Opens a log; `done` gets its id.
    pub fn open_log(
        &self,
        path: &str,
        host: Option<String>,
        done: impl FnOnce(RpcResult<String>) + Send + 'static,
    ) {
        let open = LogsOpen {
            path: path.into(),
            host,
        };
        let params = serde_json::to_value(open).unwrap_or_default();
        let this = self.clone();
        self.request::<Value>(method::LOGS_OPEN, params, move |answer| {
            done(answer.and_then(|value| {
                let file = crate::logs::read_file(value).map_err(RpcError::Local)?;
                let id = file.id.clone();
                this.update(|s| {
                    s.logs.insert(file.id.clone(), Arc::new(file));
                });
                // An event may have come before the answer: what there is now is asked once.
                this.refresh_log(&id);
                Ok(id)
            }));
        });
    }

    fn refresh_logs(&self) {
        if self.inner.away.load(Ordering::SeqCst) {
            return;
        }
        let ids: Vec<String> = self.snapshot().logs.keys().cloned().collect();
        for id in ids {
            self.refresh_log(&id);
        }
    }

    /// `logs.get`: what the events carry.
    pub fn refresh_log(&self, id: &str) {
        if self.inner.away.load(Ordering::SeqCst) {
            return;
        }
        let filter = self.snapshot().log_filters.get(id).cloned();
        let mut params = json!({"id": id});
        if let Some(filter) = filter {
            params["filter_id"] = json!(filter.filter_id);
        }
        let (this, id) = (self.clone(), id.to_string());
        self.request::<Value>(method::LOGS_GET, params, move |answer| match answer {
            Ok(mut value) => {
                let file = crate::logs::read_file(value["file"].take());
                let filter = value.get_mut("filter").map(Value::take);
                let filter = filter.and_then(|f| crate::logs::read_filter(f).ok());
                let Ok(file) = file else { return };
                let state = this.snapshot();
                let same = state.logs.get(&id).is_some_and(|k| **k == file)
                    && filter
                        .as_ref()
                        .is_none_or(|f| state.log_filters.get(&id).is_some_and(|k| **k == *f));
                if !same {
                    this.update(|s| {
                        s.take_log(file);
                        if let Some(filter) = filter {
                            s.take_log_filter(&id, filter);
                        }
                    });
                }
            }
            Err(RpcError::Rpc { code, .. }) if code == error_code::NOT_FOUND => {
                if this.snapshot().logs.contains_key(&id) {
                    this.update(|s| {
                        s.logs_gone.insert(id.clone());
                    });
                }
            }
            Err(_) => {}
        });
    }

    /// Starts a search, which ends the one before it.
    pub fn filter_log(
        &self,
        filter: LogsFilter,
        done: impl FnOnce(RpcResult<()>) + Send + 'static,
    ) {
        let id = filter.id.clone();
        let params = serde_json::to_value(filter).unwrap_or_default();
        let asked = self.inner.filters_asked.fetch_add(1, Ordering::SeqCst) + 1;
        let this = self.clone();
        self.request::<Value>(method::LOGS_FILTER, params, move |answer| {
            done(answer.and_then(|value| {
                let filter = crate::logs::read_filter(value).map_err(RpcError::Local)?;
                // A later search was asked for while this one was answered.
                if this.inner.filters_asked.load(Ordering::SeqCst) == asked {
                    this.update(|s| {
                        let mut filter = filter;
                        let of_file = s.logs.get(&id).map_or(0, |f| f.generation);
                        if filter.generation != 0 && filter.generation < of_file {
                            crate::logs::outdate(&mut filter, of_file);
                        }
                        s.log_filters.insert(id.clone(), Arc::new(filter));
                    });
                    this.refresh_log(&id);
                }
                Ok(())
            }));
        });
    }

    pub fn unfilter_log(&self, id: &str) {
        self.inner.filters_asked.fetch_add(1, Ordering::SeqCst);
        self.update(|s| {
            s.log_filters.remove(id);
        });
    }

    /// Ends the search of a log, here and in Core.
    pub fn clear_filter(&self, id: &str) {
        self.unfilter_log(id);
        self.request::<Value>(method::LOGS_FILTER, json!({"id": id}), |_| {});
    }

    /// Ends every open log when the app goes, and waits a moment: the process ends next.
    pub fn close_logs_now(&self) {
        let ids: Vec<String> = self.snapshot().logs.keys().cloned().collect();
        let (tx, rx) = std::sync::mpsc::channel();
        for id in &ids {
            let tx = tx.clone();
            self.request::<Value>(method::LOGS_CLOSE, json!({"id": id}), move |_| {
                let _ = tx.send(());
            });
        }
        let until = std::time::Instant::now() + std::time::Duration::from_secs(1);
        for _ in &ids {
            let left = until.saturating_duration_since(std::time::Instant::now());
            if rx.recv_timeout(left).is_err() {
                break;
            }
        }
    }

    pub fn close_log(&self, id: &str) {
        self.update(|s| {
            s.logs.remove(id);
            s.log_filters.remove(id);
            s.logs_gone.remove(id);
        });
        self.request::<Value>(method::LOGS_CLOSE, json!({"id": id}), |_| {});
    }
}
