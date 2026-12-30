//! A run of a routine: when it is due, how its agent is started and what became of it.

use super::super::sessions::RoutineStart;
use super::super::*;
use super::book::Entry;
use super::schedule::latest_between;
use chrono::Local;
use switchyard_proto::{
    AgentKind, CreateSession, RoutineRun, RoutineSchedule, RoutineWorkspace, RunState, Session,
    SessionRoutine, SessionState, WaitingReason, WorkspaceRequest, LOCAL_HOST,
};

const RUNS_KEPT: usize = 50;
const SAID_MOST: usize = 300;
const PREVIOUS_ACTIVE: &str = "The previous run is still active.";
const STOPPED_WHILE_BEGINNING: &str = "Switchyard stopped while this run began.";
const AT_A_LIMIT: &str = "It stopped at a limit of the plan.";

/// Puts a run into `state`, with what the session says about it.
fn put_into(run: &mut RoutineRun, state: RunState, reason: Option<String>, session: &Session) {
    // Why it waits is kept while it goes on waiting.
    let kept = run.state == state && reason.is_none();
    run.state = state;
    if !kept {
        run.reason = reason;
    }
    let said = session.last_message.as_deref();
    run.said = said
        .filter(|_| state == RunState::Finished)
        .map(|said| said.chars().take(SAID_MOST).collect());
}

/// What a change of the session says about its run; `None` when it says nothing new. A turn that
/// ended is not told from here: only a `Stop` that Core heard finishes a run.
fn told_by(session: &Session, now: RunState) -> Option<(RunState, Option<String>)> {
    match session.state {
        SessionState::Failed => Some((RunState::Failed, session.failure_reason.clone())),
        SessionState::Done | SessionState::Review => Some((RunState::Finished, None)),
        SessionState::Preparing => None,
        _ if session.limit_stop.is_some() => Some((RunState::Waiting, Some(AT_A_LIMIT.into()))),
        SessionState::WaitingOnMe => {
            let cut_off = session.waiting_reason == Some(WaitingReason::Interrupted)
                && session.interruption.as_ref().is_some_and(|i| i.was_working);
            let asks = session.question.is_some()
                || session.waiting_reason == Some(WaitingReason::Terminal);
            (asks || cut_off).then_some((RunState::Waiting, None))
        }
        // After a finished turn only the agent's own word says that it works again.
        SessionState::Running => matches!(now, RunState::Starting | RunState::Waiting)
            .then_some((RunState::Running, None)),
    }
}

impl Engine {
    /// Changes the stored row of a run, and tells the apps when it changed.
    pub(super) fn change_routine_run(&self, id: &str, change: impl FnOnce(&mut RoutineRun)) {
        let changed = {
            let _one = self.routines.runs.lock().unwrap();
            let Ok(Some(mut run)) = self.store.routine_run(id) else {
                return;
            };
            let before = run.clone();
            change(&mut run);
            run != before && self.store.put_routine_run(&run).is_ok()
        };
        if changed {
            self.bus.publish(&Event::RoutinesChanged {});
        }
    }

    /// Every change of a session comes by here.
    pub(in crate::engine) fn routine_session_changed(&self, session: &Session) {
        let Some(routine) = &session.routine else {
            return;
        };
        self.change_routine_run(&routine.run_id, |run| {
            run.session_id = Some(session.id.clone());
            if let Some((state, reason)) = told_by(session, run.state) {
                put_into(run, state, reason, session);
            }
        });
    }

    /// What the agent itself reported, after Core has taken it in.
    pub(in crate::engine) fn routine_agent_reported(&self, id: &str, event: &str) {
        let Ok(session) = self.session(id) else {
            return;
        };
        let session = self.shown(session);
        let Some(routine) = &session.routine else {
            return;
        };
        if super::super::is_over(session.state) {
            return;
        }
        let asks = self.questions.is_open(id);
        let limited = session.limit_stop.is_some();
        let (state, reason) = match event {
            "UserPromptSubmit" | "PostToolUse" | "PostToolUseFailure" if !asks && !limited => {
                (RunState::Running, None)
            }
            "Stop" if !asks && !limited => (RunState::Finished, None),
            "Stop" | "StopFailure" if limited => (RunState::Waiting, Some(AT_A_LIMIT.into())),
            "Stop" => (RunState::Waiting, None),
            // The words of the error.
            "StopFailure" => (RunState::Waiting, session.last_message.clone()),
            "Interrupt" => (RunState::Waiting, Some("Interrupted.".into())),
            _ => return,
        };
        self.change_routine_run(&routine.run_id, |run| {
            put_into(run, state, reason, &session)
        });
    }

    /// May the next run not start yet?
    pub(super) fn routine_is_active(&self, runs: &[RoutineRun]) -> bool {
        runs.iter().any(|run| {
            matches!(
                run.state,
                RunState::Starting | RunState::Running | RunState::Waiting
            ) && run.session_id.as_deref().is_some_and(|id| {
                self.session(id)
                    .is_ok_and(|s| !super::super::is_over(s.state))
            })
        })
    }

    fn new_routine_run(&self, routine_id: &str, by_hand: bool) -> RoutineRun {
        RoutineRun {
            id: uuid::Uuid::new_v4().to_string(),
            routine_id: routine_id.into(),
            at: self.now(),
            by_hand,
            state: RunState::Starting,
            reason: None,
            session_id: None,
            said: None,
        }
    }

    fn keep_routine_run(&self, run: &RoutineRun) -> Result<(), RpcError> {
        self.store.put_routine_run(run).map_err(store_err)?;
        let _ = self.store.trim_routine_runs(&run.routine_id, RUNS_KEPT);
        self.bus.publish(&Event::RoutinesChanged {});
        Ok(())
    }

    /// The occurrences up to `now` are dealt with; a `once` is over with its one.
    fn occurrence_handled(&self, id: &str) {
        let Some(mut entry) = self.routines.book.get(id) else {
            return;
        };
        entry.handled_until = self.now();
        if matches!(entry.routine.schedule, RoutineSchedule::Once { .. }) {
            entry.enabled = false;
        }
        // The run is there already, so its occurrence is not started again.
        if let Err(e) = self.routines.book.put(&entry) {
            tracing::warn!("routines.json was not written: {e}");
        }
        self.bus.publish(&Event::RoutinesChanged {});
    }

    /// The occurrence that waits to be run.
    pub(super) fn routine_due(&self, entry: &Entry) -> Option<chrono::DateTime<chrono::Utc>> {
        if !entry.enabled || !entry.approved {
            return None;
        }
        let schedule = &entry.routine.schedule;
        latest_between(schedule, &Local, entry.handled_until, self.now())
    }

    /// One look at the clock. The caller holds `routines.starting`.
    pub(super) async fn routines_look_once(&self) {
        let mut waiting = std::collections::BTreeSet::new();
        for entry in self.routines.book.all() {
            let Some(due) = self.routine_due(&entry) else {
                continue;
            };
            let id = entry.id().to_string();
            let Ok(runs) = self.store.routine_runs(&id) else {
                continue;
            };
            if runs.iter().any(|run| !run.by_hand && run.at >= due) {
                // Core was stopped before it noted that this one ran.
                self.occurrence_handled(&id);
            } else if !self.an_app_can_host() {
                waiting.insert(id);
            } else if self.routine_is_active(&runs) {
                let mut run = self.new_routine_run(&id, false);
                run.state = RunState::Skipped;
                run.reason = Some(PREVIOUS_ACTIVE.into());
                if self.keep_routine_run(&run).is_ok() {
                    self.occurrence_handled(&id);
                }
            } else if let Err(e) = self.start_routine(&entry, false).await {
                tracing::warn!(routine = id, "no run was made: {}", e.message);
            }
        }
        let changed = {
            let mut told = self.routines.waiting.lock().unwrap();
            let changed = *told != waiting;
            *told = waiting;
            changed
        };
        if changed {
            self.bus.publish(&Event::RoutinesChanged {});
        }
    }

    /// Makes a run and its agent. The order is: the run's row, `handled_until`, the session, so
    /// that a stop of Core at any point never gives a second agent.
    pub(super) async fn start_routine(&self, entry: &Entry, by_hand: bool) -> Result<(), RpcError> {
        let run = self.new_routine_run(entry.id(), by_hand);
        self.keep_routine_run(&run)?;
        if !by_hand {
            self.occurrence_handled(entry.id());
        }
        let end = |state: RunState, why: String| {
            self.change_routine_run(&run.id, |run| {
                run.state = state;
                run.reason = Some(why);
            })
        };
        if let Err(why) = self.routine_connections_ready(entry) {
            end(RunState::NeedsYou, why);
        } else if let Err(why) = self.start_routine_agent(entry, &run).await {
            end(RunState::Failed, why);
        }
        Ok(())
    }

    async fn start_routine_agent(&self, entry: &Entry, run: &RoutineRun) -> Result<(), String> {
        let routine = &entry.routine;
        let workspace = self.routine_workspace(entry).await?;
        let mut request = CreateSession {
            name: Some(routine.name.clone()),
            workspace,
            source_item_id: None,
            agent: routine.agent,
            host: routine.host.clone(),
            first_prompt: Some(routine.prompt.clone()),
            remote_control: routine.remote_control,
            attachments: Vec::new(),
            bundles: Vec::new(),
        };
        // Routines do not offer OpenCode, also when it is the default.
        if request.agent.is_none() {
            let default = self.kind_to_start(&request).map_err(|e| e.message)?;
            request.agent = Some(match default {
                AgentKind::Opencode => AgentKind::Claude,
                other => other,
            });
        }
        let start = RoutineStart {
            session: SessionRoutine {
                id: entry.id().into(),
                name: routine.name.clone(),
                run_id: run.id.clone(),
            },
            connections: routine.connections.clone(),
        };
        self.create_session(request, None, None, Some(start), |_| {})
            .await
            .map(|_| ())
            .map_err(|e| e.message)
    }

    async fn routine_workspace(&self, entry: &Entry) -> Result<WorkspaceRequest, String> {
        Ok(match &entry.routine.workspace {
            RoutineWorkspace::Worktree {
                repo_path,
                base_branch,
            } => WorkspaceRequest::Worktree {
                repo_path: repo_path.clone(),
                branch: None,
                base_branch: base_branch.clone(),
            },
            RoutineWorkspace::Folder { path } => WorkspaceRequest::Folder { path: path.clone() },
            // A folder, never a scratch folder: discarding a scratch agent deletes it.
            RoutineWorkspace::Own => {
                let host = entry.routine.host.as_deref().unwrap_or(LOCAL_HOST);
                let path = self.routine_folder(host, entry.id()).await?;
                let ws = self.workspace(host).map_err(|e| e.message)?;
                // Writing a file there is what makes the folder, on every computer.
                let note = format!("{path}/.switchyard/routine.md");
                let text = format!("The folder of the routine {}.\n", entry.routine.name);
                ws.write_file(&note, &text, 0o600).await.map_err(|e| e.0)?;
                WorkspaceRequest::Folder { path }
            }
        })
    }

    /// The folder of a routine's own, the same for each of its runs.
    async fn routine_folder(&self, host: &str, id: &str) -> Result<String, String> {
        let ws = self.workspace(host).map_err(|e| e.message)?;
        let home = ws.home().await.map_err(|e| e.0)?;
        let root = switchyard_workspace::expand_tilde(
            &self.settings().scratch_root,
            std::path::Path::new(&home),
        );
        Ok(root
            .join("routines")
            .join(id)
            .to_string_lossy()
            .into_owned())
    }

    /// What a stop of Core left of runs that were beginning.
    pub(in crate::engine) fn settle_routine_runs(&self) {
        let (Ok(runs), Ok(sessions)) = (self.store.all_routine_runs(), self.store.list_sessions())
        else {
            return;
        };
        for run in runs.iter().filter(|r| r.state == RunState::Starting) {
            let made = sessions
                .iter()
                .find(|s| s.routine.as_ref().is_some_and(|r| r.run_id == run.id));
            match made {
                Some(session) => {
                    // The stop may have been before its connections were lent.
                    let entry = self.routines.book.get(&run.routine_id);
                    if let Some(entry) = entry.filter(|_| !super::super::is_over(session.state)) {
                        let connections = &entry.routine.connections;
                        let lent = self.grant_routine_connections(
                            &session.id,
                            &run.routine_id,
                            connections,
                        );
                        if let Err(why) = lent {
                            tracing::warn!(session = %session.id, "nothing was lent: {why}");
                        }
                    }
                    self.routine_session_changed(session)
                }
                None => self.change_routine_run(&run.id, |run| {
                    run.state = RunState::Failed;
                    run.reason = Some(STOPPED_WHILE_BEGINNING.into());
                }),
            }
        }
    }
}
