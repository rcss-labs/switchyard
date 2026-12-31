//! Routines: an agent that starts by itself at set times with a set prompt.

mod access;
mod book;
mod folder;
mod propose;
mod run;
mod schedule;

use super::*;
use book::{Book, Entry};
use chrono::Local;
use std::collections::BTreeSet;
use std::path::Path;
use switchyard_proto::{
    AgentKind, EnableRoutine, Routine, RoutineInput, RoutineSchedule, RoutineWorkspace,
    SaveRoutine, LOCAL_HOST,
};

const MOST: usize = 100;
const NOT_FOR_AGENTS: &str = "Only you can change or start a routine.";
const NOT_APPROVED: &str = "This routine waits for your approval.";

pub(super) struct State {
    book: Book,
    /// One run is made at a time, so that two looks never start one occurrence twice.
    starting: tokio::sync::Mutex<()>,
    /// Serialises read-modify-write of the runs.
    runs: Mutex<()>,
    /// The routines that were last told to wait for an app.
    waiting: Mutex<BTreeSet<String>>,
}

impl State {
    pub(super) fn load(data_dir: &Path) -> Self {
        Self {
            book: Book::load(data_dir),
            starting: Default::default(),
            runs: Default::default(),
            waiting: Default::default(),
        }
    }
}

pub(super) async fn routines_loop(engine: Arc<Engine>) {
    loop {
        {
            let _one = engine.routines.starting.lock().await;
            engine.routines_look_once().await;
        }
        tokio::time::sleep(engine.cfg.routine_look_every).await;
    }
}

impl Engine {
    fn routine_entry(&self, id: &str) -> Result<Entry, RpcError> {
        self.routines
            .book
            .get(id)
            .ok_or_else(|| not_found("routine"))
    }

    fn routine_shown(&self, entry: Entry) -> Result<Routine, RpcError> {
        let runs = self.store.routine_runs(entry.id()).map_err(store_err)?;
        let waits_for_app = self.routine_due(&entry).is_some() && !self.an_app_can_host();
        let on = entry.enabled && entry.approved;
        let next_run = on
            .then(|| schedule::next_after(&entry.routine.schedule, &Local, self.now()))
            .flatten();
        let id = entry.id().to_string();
        let routine = entry.routine;
        Ok(Routine {
            id,
            name: routine.name,
            prompt: routine.prompt,
            schedule: routine.schedule,
            agent: routine.agent,
            host: routine.host,
            workspace: routine.workspace,
            connections: routine.connections,
            remote_control: routine.remote_control,
            enabled: entry.enabled,
            approved: entry.approved,
            next_run,
            waits_for_app,
            last_run: runs.into_iter().next(),
            proposal: entry.proposal,
        })
    }

    pub(super) fn routines_list(&self) -> ApiResult {
        let all = self.routines.book.all().into_iter();
        let shown: Result<Vec<_>, _> = all.map(|e| self.routine_shown(e)).collect();
        to_value(&shown?)
    }

    /// `routines.problem`: what is wrong with the routines' file, if anything. Beside
    /// `routines.list`, whose answer is the list alone.
    pub(super) fn routines_problem(&self) -> ApiResult {
        let mut said = json!({});
        if let Some(problem) = self.routines.book.problem() {
            said["problem"] = json!(problem);
        }
        Ok(said)
    }

    pub(super) fn routines_runs(&self, id: &str) -> ApiResult {
        self.routine_entry(id)?;
        to_value(&self.store.routine_runs(id).map_err(store_err)?)
    }

    /// Why a routine cannot be run as it is entered.
    fn check_routine(&self, routine: &RoutineInput) -> Result<(), RpcError> {
        schedule::check(&routine.schedule).map_err(invalid)?;
        if routine.agent == Some(AgentKind::Opencode) {
            return Err(invalid("A routine cannot start OpenCode."));
        }
        let host = routine.host.as_deref().unwrap_or(LOCAL_HOST);
        if host != LOCAL_HOST {
            let known = self
                .links()
                .is_some_and(|l| l.hosts().iter().any(|h| h.name == host));
            if !known {
                return Err(invalid(format!("unknown host {host}")));
            }
            if !routine.connections.is_empty() {
                return Err(invalid(
                    "With connections, a routine runs on this computer.",
                ));
            }
        }
        let path = match &routine.workspace {
            RoutineWorkspace::Worktree { repo_path, .. } => Some(repo_path),
            RoutineWorkspace::Folder { path } => Some(path),
            RoutineWorkspace::Own => None,
        };
        if path.is_some_and(|p| p.trim().is_empty()) {
            return Err(invalid("Choose where the routine works."));
        }
        Ok(())
    }

    /// A `once` must still be to come.
    fn still_to_come(&self, schedule: &RoutineSchedule) -> Result<(), RpcError> {
        let once = matches!(schedule, RoutineSchedule::Once { .. });
        if once && schedule::next_after(schedule, &Local, self.now()).is_none() {
            return Err(invalid("That time has passed."));
        }
        Ok(())
    }

    pub(super) async fn routines_save(&self, p: SaveRoutine) -> ApiResult {
        self.not_an_agent("", NOT_FOR_AGENTS)?;
        let mut routine = p.routine;
        self.check_routine(&routine)?;
        let _one = self.routines.starting.lock().await;
        let entry = match routine.id.as_deref().filter(|id| !id.is_empty()) {
            Some(id) => {
                let mut entry = self.routine_entry(id)?;
                if entry.approved {
                    self.change_routine(&mut entry, routine)?;
                } else {
                    // What the owner saves is theirs, whatever an agent had proposed.
                    self.first_yes(&mut entry, routine)?;
                    entry.proposal = None;
                }
                entry
            }
            None => {
                if self.routines.book.all().len() >= MOST {
                    return Err(invalid(format!("there are {MOST} routines already")));
                }
                self.still_to_come(&routine.schedule)?;
                routine.id = Some(uuid::Uuid::new_v4().to_string());
                Entry {
                    routine,
                    enabled: true,
                    approved: true,
                    handled_until: self.now(),
                    proposal: None,
                    gone: Default::default(),
                    tool_settings: Default::default(),
                    tool_settings_told: None,
                }
            }
        };
        self.routines.book.put(&entry).map_err(internal)?;
        self.bus.publish(&Event::RoutinesChanged {});
        to_value(&self.routine_shown(entry)?)
    }

    /// Puts `routine` in the place of an approved one. The caller writes the book after this: when
    /// that fails, the agents have less than the book says, never more.
    fn change_routine(&self, entry: &mut Entry, routine: RoutineInput) -> Result<(), RpcError> {
        if routine.schedule != entry.routine.schedule {
            self.still_to_come(&routine.schedule)?;
            // A `once` that ran was switched off by that; a new time is a new wish.
            let spent = matches!(entry.routine.schedule, RoutineSchedule::Once { .. })
                && self.still_to_come(&entry.routine.schedule).is_err();
            entry.enabled |= spent;
            // Nothing in the past runs.
            entry.handled_until = self.now();
        }
        self.narrow_routine_access(entry.id(), &routine.connections)
            .map_err(internal)?;
        entry.routine = routine;
        Ok(())
    }

    /// A proposed routine becomes one of the owner's, switched on from now.
    fn first_yes(&self, entry: &mut Entry, routine: RoutineInput) -> Result<(), RpcError> {
        self.still_to_come(&routine.schedule)?;
        entry.routine = routine;
        entry.approved = true;
        entry.enabled = true;
        entry.handled_until = self.now();
        Ok(())
    }

    pub(super) async fn routines_enable(&self, p: EnableRoutine) -> ApiResult {
        self.not_an_agent("", NOT_FOR_AGENTS)?;
        let _one = self.routines.starting.lock().await;
        let mut entry = self.routine_entry(&p.id)?;
        if !entry.approved {
            return Err(conflict(NOT_APPROVED));
        }
        if p.on && !entry.enabled {
            self.still_to_come(&entry.routine.schedule)?;
            entry.handled_until = self.now();
        }
        if !p.on {
            // First, so that a routine is never off while an agent of it keeps the access.
            self.end_routine_access(&p.id, None).map_err(internal)?;
        }
        entry.enabled = p.on;
        self.routines.book.put(&entry).map_err(internal)?;
        self.bus.publish(&Event::RoutinesChanged {});
        to_value(&self.routine_shown(entry)?)
    }

    /// Its folder and the agents of its runs stay.
    pub(super) async fn routines_delete(&self, id: &str) -> ApiResult {
        self.not_an_agent("", NOT_FOR_AGENTS)?;
        let _one = self.routines.starting.lock().await;
        self.routine_entry(id)?;
        // First, so that a routine never goes while an agent of it keeps the access.
        self.end_routine_access(id, None).map_err(internal)?;
        self.routines.book.remove(id).map_err(internal)?;
        self.store.delete_routine_runs(id).map_err(store_err)?;
        self.bus.publish(&Event::RoutinesChanged {});
        Ok(json!({}))
    }

    pub(super) async fn routines_run_now(&self, id: &str) -> ApiResult {
        self.not_an_agent("", NOT_FOR_AGENTS)?;
        let _one = self.routines.starting.lock().await;
        let entry = self.routine_entry(id)?;
        if !entry.approved {
            return Err(conflict(NOT_APPROVED));
        }
        let runs = self.store.routine_runs(id).map_err(store_err)?;
        if self.routine_is_active(&runs) {
            return Err(conflict("The previous run is still active."));
        }
        self.start_routine(&entry, true).await?;
        to_value(&self.routine_shown(entry)?)
    }
}
