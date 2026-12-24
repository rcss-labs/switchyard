//! Freeing the disk (docs/api.md, "Copies").

use super::*;
use crate::copies::Disk;
use switchyard_proto::Copies;

/// Git may take long over a large copy.
const ANSWERS_WITHIN: Duration = Duration::from_secs(120);

impl Controller {
    /// Changes what is only this app's: the confirmation, a dismissed result.
    pub fn edit_disk(&self, f: impl FnOnce(&mut Disk)) {
        self.update(|s| f(&mut s.disk));
    }

    /// A step of the model that may give a call to make.
    fn begin<T>(&self, f: impl FnOnce(&mut Disk) -> Option<T>) -> Option<T> {
        let mut begun = None;
        self.edit_disk(|d| begun = f(d));
        begun
    }

    /// Makes the call, hands the answer to the model, and reads the list again when it says so.
    fn ask_copies(
        &self,
        method: &str,
        params: Value,
        take: impl FnOnce(&mut Disk, RpcResult<Copies>) -> bool + Send + 'static,
    ) {
        let this = self.clone();
        self.inner
            .client
            .call_within(method, params, ANSWERS_WITHIN, move |result| {
                let answer = result.and_then(|value| {
                    serde_json::from_value(value).map_err(|e| RpcError::Decode(e.to_string()))
                });
                let lost = matches!(answer, Err(RpcError::Disconnected));
                let mut again = false;
                this.edit_disk(|d| {
                    again = take(d, answer);
                    d.read_owed |= again && lost;
                });
                if again && !lost {
                    this.load_copies(false);
                }
            });
    }

    /// The Disk page came on screen or left it. Each time it comes, the list is read anew.
    pub fn show_disk(&self, shown: bool) {
        let came = self.begin(|d| {
            let came = shown && !d.shown;
            d.shown = shown;
            came.then_some(())
        });
        if came.is_some() {
            self.load_copies(false);
        }
    }

    /// A new connection: what nobody looks at is not read.
    pub(super) fn read_copies_again(&self) {
        let wanted = self.begin(|d| {
            let owed = std::mem::take(&mut d.read_owed);
            (owed || d.shown).then_some(())
        });
        if wanted.is_some() {
            self.load_copies(false);
        }
    }

    pub fn load_copies(&self, measure: bool) {
        let Some(number) = self.begin(|d| d.supported.then(|| d.begin_load())) else {
            return;
        };
        let params = if measure {
            json!({"measure": true})
        } else {
            json!({})
        };
        self.ask_copies(method::COPIES_LIST, params, move |d, result| {
            d.loaded(number, result)
        });
    }

    pub(super) fn copies_changed(&self, copies: Copies) {
        let mut again = false;
        self.edit_disk(|d| again = d.take(copies) && d.shown);
        if again {
            self.load_copies(false);
        }
    }

    /// Sends what the confirmation shows and has ticked.
    pub fn free_copies(&self) {
        let Some((ids, number)) = self.begin(Disk::begin_free) else {
            return;
        };
        self.ask_copies(
            method::COPIES_FREE,
            json!({"ids": ids}),
            move |d, result| d.freed(number, result),
        );
    }

    pub fn stop_freeing(&self) {
        let Some(number) = self.begin(Disk::begin_stop) else {
            return;
        };
        self.ask_copies(method::COPIES_STOP, json!({}), move |d, result| {
            d.stopped(number, result)
        });
    }

    pub fn restore_copy(&self, id: &str) {
        let Some(number) = self.begin(|d| d.begin_restore(id)) else {
            return;
        };
        let owned = id.to_string();
        self.ask_copies(
            method::COPIES_RESTORE,
            json!({"id": id}),
            move |d, result| d.restored(&owned, number, result),
        );
    }

    /// "Bring back" on an agent's page.
    pub fn restore_copy_of(&self, session_id: &str) {
        let state = self.snapshot();
        let Some(session) = state.agents.get(session_id).cloned() else {
            return;
        };
        if state.disk.removed_copy(&session).is_some() {
            if let Some(id) = self.begin(|d| d.restore_of(&session)) {
                self.restore_copy(&id);
            }
            return;
        }
        let Some(number) = self.begin(|d| d.supported.then(|| d.begin_load())) else {
            return;
        };
        let this = self.clone();
        self.ask_copies(method::COPIES_LIST, json!({}), move |d, result| {
            let again = d.loaded(number, result);
            if let Some(id) = d.restore_of(&session) {
                // Off this thread's lock: `restore_copy` takes it again.
                let this = this.clone();
                std::thread::spawn(move || this.restore_copy(&id));
            }
            again
        });
    }

    pub fn count_as_build(&self, path: &str, project: &str) {
        let Some((names, number)) = self.begin(|d| d.begin_count_as_build(path, project)) else {
            return;
        };
        let params = json!({"project": project, "names": names});
        self.ask_copies(method::COPIES_BUILD_NAMES, params, move |d, result| {
            d.counted_as_build(number, result)
        });
    }
}
