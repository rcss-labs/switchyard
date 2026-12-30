//! `routines.*` and the saved connections a routine chooses from. The list is read from the start:
//! the sidebar counts the proposals.

use super::Controller;
use crate::RpcResult;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::sync::Arc;
use switchyard_proto::*;

/// The list, and the time of each proposal in Core's own text: a yes or no sends it back as it
/// came.
fn read(rows: Vec<Value>) -> RpcResult<(Vec<Routine>, BTreeMap<String, String>)> {
    let mut times = BTreeMap::new();
    let mut list = Vec::with_capacity(rows.len());
    for row in rows {
        let at = row["proposal"]["at"].as_str().map(String::from);
        let routine: Routine =
            serde_json::from_value(row).map_err(|e| crate::RpcError::Decode(e.to_string()))?;
        if let Some(at) = at {
            times.insert(routine.id.clone(), at);
        }
        list.push(routine);
    }
    Ok((list, times))
}

impl Controller {
    pub fn load_routines(&self) {
        if !self.snapshot().has(CAPABILITY_ROUTINES) {
            return;
        }
        let (this, ticket) = (self.clone(), self.ticket());
        self.request(
            METHOD_ROUTINES_LIST,
            json!({}),
            move |result: RpcResult<Vec<Value>>| {
                let mut opened = Vec::new();
                let result = result.and_then(read);
                this.update(|s| {
                    let part = &mut s.routines;
                    // An older answer does not win over a newer one.
                    if ticket <= part.at {
                        return;
                    }
                    part.at = ticket;
                    match result {
                        Ok((list, times)) => {
                            part.opened.retain(|id| list.iter().any(|r| &r.id == id));
                            opened = part.opened.iter().cloned().collect();
                            part.list = Some(Arc::new(list));
                            part.proposal_at = times;
                            part.error = None;
                        }
                        Err(e) => part.error = Some(e.to_string()),
                    }
                });
                for id in opened {
                    this.load_runs(&id);
                }
            },
        );
        let this = self.clone();
        self.request(
            "routines.problem",
            json!({}),
            move |result: RpcResult<Value>| {
                // An older Core has no such method: there is nothing to say.
                let problem = result
                    .ok()
                    .and_then(|v| v["problem"].as_str().map(String::from));
                this.update(|s| s.routines.file_problem = problem);
            },
        );
    }

    pub fn load_saved_connections(&self) {
        if !self.snapshot().has(CAPABILITY_SAVED_SERVERS) {
            return;
        }
        let (this, ticket) = (self.clone(), self.ticket());
        self.request(
            method::SAVED_SERVERS_LIST,
            json!({}),
            move |result: RpcResult<Servers>| {
                this.update(|s| match result {
                    Ok(list) if ticket > s.routines.saved_at => {
                        s.routines.saved_at = ticket;
                        s.routines.saved = Some(Arc::new(list));
                        s.routines.saved_error = None;
                    }
                    Ok(_) => {}
                    Err(e) => s.routines.saved_error = Some(e.to_string()),
                });
            },
        );
    }

    /// The page "Routines" comes or goes.
    pub fn show_routines(&self, shown: bool) {
        self.update(|s| s.routines.shown = shown);
        if shown {
            self.load_routines();
            self.load_saved_connections();
        }
    }

    pub fn open_runs(&self, id: &str, on: bool) {
        self.update(|s| {
            if on {
                s.routines.opened.insert(id.to_string());
            } else {
                s.routines.opened.remove(id);
            }
        });
        if on {
            self.load_runs(id);
        }
    }

    pub fn load_runs(&self, id: &str) {
        let (this, of) = (self.clone(), id.to_string());
        self.request(
            METHOD_ROUTINES_RUNS,
            json!({ "id": id }),
            move |result: RpcResult<Vec<RoutineRun>>| {
                this.update(|s| match result {
                    Ok(runs) => {
                        s.routines.runs.insert(of, Arc::new(runs));
                    }
                    Err(e) => {
                        s.routines.problems.insert(of, e.to_string());
                    }
                });
            },
        );
    }

    /// One change of a routine at a time; the list is read again whatever Core said.
    pub fn change_routine(&self, id: &str, method_name: &str, params: Value) {
        let mut free = false;
        self.update(|s| {
            free = s.routines.busy.insert(id.to_string());
            if free {
                s.routines.problems.remove(id);
            }
        });
        if !free {
            return;
        }
        let (this, of) = (self.clone(), id.to_string());
        self.request(method_name, params, move |result: RpcResult<Value>| {
            this.update(|s| {
                s.routines.busy.remove(&of);
                if let Err(e) = result {
                    s.routines.problems.insert(of, e.to_string());
                }
            });
            this.load_routines();
        });
    }

    pub fn save_routine(
        &self,
        routine: RoutineInput,
        done: impl FnOnce(RpcResult<()>) + Send + 'static,
    ) {
        let this = self.clone();
        self.request(
            METHOD_ROUTINES_SAVE,
            json!(SaveRoutine { routine }),
            move |result: RpcResult<Value>| {
                if result.is_ok() {
                    this.load_routines();
                }
                done(result.map(|_| ()));
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::ClientConfig;
    use crate::testing::{enable_routines, routine, sample_data, FakeCore, FakeData};
    use std::time::{Duration, Instant};

    fn until(what: &str, done: impl Fn() -> bool) {
        let end = Instant::now() + Duration::from_secs(10);
        while !done() {
            assert!(Instant::now() < end, "waited for {what}");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn rig(edit: impl FnOnce(&mut FakeData)) -> (tempfile::TempDir, FakeCore, Controller) {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("core.sock");
        let mut data = sample_data();
        enable_routines(&mut data);
        edit(&mut data);
        let core = FakeCore::start(&socket, data);
        let controller = Controller::new(ClientConfig::new(&socket));
        controller.start();
        (dir, core, controller)
    }

    #[test]
    fn the_time_of_a_proposal_goes_back_as_core_wrote_it() {
        const WRITTEN: &str = "2027-01-02T10:00:00.100000+00:00";
        let (_dir, _core, controller) = rig(|data| {
            let mut proposed = routine("r1", "nightly");
            proposed.proposal = Some(RoutineProposal {
                by: "fix".into(),
                at: WRITTEN.parse().unwrap(),
                routine: crate::routines::input_of(&proposed),
            });
            let fake = data.routines.as_mut().unwrap();
            fake.list = vec![proposed];
            fake.at_text = Some(WRITTEN.into());
        });
        until("the list", || controller.snapshot().routines.list.is_some());
        let at = controller
            .snapshot()
            .routines
            .proposal_at
            .get("r1")
            .cloned();
        assert_eq!(at.as_deref(), Some(WRITTEN));
    }

    #[test]
    fn what_core_cannot_read_is_said_and_an_older_core_says_nothing() {
        let (_dir, core, controller) = rig(|data| {
            data.routines.as_mut().unwrap().problem =
                Some(Some("routines.json could not be read.".into()));
        });
        let said = || controller.snapshot().routines.file_problem;
        until("the sentence", || said().is_some());
        assert_eq!(said().unwrap(), "routines.json could not be read.");
        core.data().routines.as_mut().unwrap().problem = None;
        core.push_event(&Event::RoutinesChanged {});
        until("nothing", || said().is_none());
        assert_eq!(controller.snapshot().routines.error, None);
    }

    #[test]
    fn a_conflict_is_said_in_cores_own_words() {
        let (_dir, _core, controller) = rig(|data| {
            let mut proposed = routine("r1", "nightly");
            proposed.proposal = Some(RoutineProposal {
                by: "fix".into(),
                at: "2027-01-02T10:00:00Z".parse().unwrap(),
                routine: crate::routines::input_of(&proposed),
            });
            let fake = data.routines.as_mut().unwrap();
            fake.list = vec![proposed];
            fake.refuse_run = Some("It is already running.".into());
        });
        until("the list", || controller.snapshot().routines.list.is_some());
        let problem = || controller.snapshot().routines.problems.get("r1").cloned();
        let params = json!({"id": "r1", "at": "2027-01-01T00:00:00Z"});
        controller.change_routine("r1", METHOD_ROUTINES_APPROVE, params);
        until("the refusal", || problem().is_some());
        assert_eq!(problem().unwrap(), "The proposal has changed.");
        let params = json!({"id": "r1"});
        controller.change_routine("r1", METHOD_ROUTINES_RUN_NOW, params);
        until("the other refusal", || {
            problem().is_some_and(|p| p != "The proposal has changed.")
        });
        assert_eq!(problem().unwrap(), "It is already running.");
    }
}
