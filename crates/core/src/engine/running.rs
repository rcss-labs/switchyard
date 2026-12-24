//! Ports and servers that agents left running (`running.list`, `running.stop`). Nothing is
//! ever stopped by itself.

use super::*;
use std::collections::HashSet;
use std::time::{Duration, Instant};
use switchyard_proto::{
    error_code, Running, RunningBy, RunningContainer, RunningKind, RunningRow, RunningStop,
    LOCAL_HOST,
};
use switchyard_workspace::running::{Found, StopError};
use tokio::sync::watch;

/// How long a process has to end before "Stop by force" is offered.
const FORCE_AFTER: chrono::TimeDelta = chrono::TimeDelta::seconds(5);
const CONTAINER: &str = "container:";
/// What `running.list` waits for the computers.
const LIST_WAIT: Duration = Duration::from_millis(2_800);
/// What a stop waits for the one computer it is about.
const STOP_WAIT: Duration = Duration::from_secs(10);
/// An answer of another computer is shown this long without asking again.
const HOST_FRESH: Duration = Duration::from_secs(5);

/// The last look at one computer.
#[derive(Default)]
struct Look {
    /// `Some(None)`: it cannot be listed. `None`: no answer yet.
    found: Option<Option<Vec<Found>>>,
    at: Option<Instant>,
    /// Becomes true when the look that runs now is over.
    running: Option<watch::Receiver<bool>>,
    /// A list was answered without it.
    late: bool,
}

#[derive(Default)]
pub(crate) struct RunningState {
    /// When a process was asked to end, by row id.
    asked: Mutex<HashMap<String, DateTime<Utc>>>,
    /// Rows with ports of each agent, as of the last reading.
    counts: Mutex<HashMap<String, u32>>,
    hosts: Mutex<HashMap<String, Look>>,
}

impl RunningState {
    pub(crate) fn count(&self, session_id: &str) -> u32 {
        let counts = self.counts.lock().unwrap();
        counts.get(session_id).copied().unwrap_or(0)
    }

    pub(super) fn forget(&self, session_id: &str) {
        self.counts.lock().unwrap().remove(session_id);
    }
}

pub(super) async fn running_loop(engine: Arc<Engine>) {
    let Some(interval) = engine.cfg.running_interval else {
        return;
    };
    loop {
        tokio::time::sleep(interval).await;
        // With no agent there is no row to put a count on.
        if engine
            .store
            .list_sessions()
            .is_ok_and(|sessions| !sessions.is_empty())
        {
            engine.read_running(LIST_WAIT, None).await;
        }
    }
}

fn gone() -> RpcError {
    rpc(error_code::NOT_FOUND, "It already ended.")
}

/// Fills in whose it is.
fn owned_by(row: &mut RunningRow, session_id: &str, session: Option<&Session>) {
    row.session_id = Some(session_id.to_string());
    if let Some(session) = session {
        row.session_name = Some(session.name.clone());
        row.session_state = Some(session.state);
        if !super::runs::is_live(session.state) {
            row.ended_at = session.ended_at;
        }
    }
}

impl Engine {
    fn process_row(
        &self,
        host: &str,
        found: Found,
        sessions: &HashMap<String, Session>,
    ) -> Option<RunningRow> {
        let session = sessions.get(&found.session_id);
        // A mark that this Core never gave, as that of another Switchyard, is not its business.
        if session.is_none() && !self.store.knows_session(&found.session_id).unwrap_or(false) {
            return None;
        }
        let over = session.is_none_or(|s| !super::runs::is_live(s.state));
        // Without a port only what an agent that is over left behind: nobody expects it.
        // One that was asked to end stays until it has, for "Stop by force".
        let id = format!("{host}:{}:{}", found.pid, found.start);
        let asked = self.running.asked.lock().unwrap().get(&id).copied();
        if found.ports.is_empty() && !(found.by == RunningBy::Mark && over) && asked.is_none() {
            return None;
        }
        let mut row = RunningRow {
            can_force: asked.is_some_and(|at| self.now() - at >= FORCE_AFTER),
            id,
            host: (host != LOCAL_HOST).then(|| host.to_string()),
            kind: RunningKind::Process,
            name: found.name,
            chain: found.chain,
            ports: found.ports,
            folder: found.folder,
            since: found.since,
            memory_bytes: found.memory_bytes,
            session_id: None,
            session_name: None,
            session_state: None,
            ended_at: None,
            by: found.by,
            below: (found.below > 0).then_some(found.below),
            container: None,
        };
        owned_by(&mut row, &found.session_id, session);
        Some(row)
    }

    async fn container_rows(&self, sessions: &HashMap<String, Session>) -> Vec<RunningRow> {
        let (docker, home) = (self.machine.docker.clone(), self.cfg.home.clone());
        let own = tokio::task::spawn_blocking(move || docker.own_containers(&home))
            .await
            .unwrap_or_default();
        own.into_iter()
            .map(|own| {
                let c = own.container;
                let mut row = RunningRow {
                    id: format!("{CONTAINER}{}", c.id),
                    host: None,
                    kind: RunningKind::Container,
                    name: c.name.clone(),
                    chain: Vec::new(),
                    ports: own.ports,
                    folder: c.folder,
                    since: c.started_at,
                    memory_bytes: c.load.memory_bytes,
                    session_id: None,
                    session_name: None,
                    session_state: None,
                    ended_at: None,
                    by: RunningBy::Container,
                    below: None,
                    can_force: false,
                    container: Some(RunningContainer {
                        name: c.name,
                        image: c.image,
                    }),
                };
                if let Some(id) = c.session_id {
                    owned_by(&mut row, &id, sessions.get(&id));
                }
                row
            })
            .collect()
    }

    /// Starts a look at a computer, or joins the one that runs at another computer. `None` when
    /// the last answer is new enough.
    fn look_at(
        &self,
        host: &str,
        sessions: &HashMap<String, Session>,
        fresh: bool,
    ) -> Option<watch::Receiver<bool>> {
        let mut hosts = self.running.hosts.lock().unwrap();
        let look = hosts.entry(host.to_string()).or_default();
        if host != LOCAL_HOST {
            if let Some(running) = &look.running {
                return Some(running.clone());
            }
            if !fresh && look.at.is_some_and(|at| at.elapsed() < HOST_FRESH) {
                return None;
            }
        }
        let folders: Vec<(String, String)> = sessions
            .values()
            .filter(|s| s.host == host && !s.path.is_empty())
            .map(|s| (s.id.clone(), s.path.clone()))
            .collect();
        let ws = self.workspace(host);
        let (over, running) = watch::channel(false);
        look.running = Some(running.clone());
        let (engine, host) = (self.arc(), host.to_string());
        tokio::spawn(async move {
            let found = match ws {
                Ok(ws) => ws.running(folders).await.ok().flatten(),
                Err(_) => None,
            };
            let late = {
                let mut hosts = engine.running.hosts.lock().unwrap();
                let look = hosts.entry(host).or_default();
                look.found = Some(found);
                look.at = Some(Instant::now());
                look.running = None;
                std::mem::take(&mut look.late)
            };
            let _ = over.send(true);
            if late {
                engine.bus.publish(&Event::RunningChanged {});
            }
        });
        Some(running)
    }

    /// Looks at this computer and every host, or at `only` one, and keeps the counts of the
    /// agents. What has not answered within `wait` is shown as last read, and said.
    async fn read_running(&self, wait: Duration, only: Option<&str>) -> Running {
        let sessions: HashMap<String, Session> = self
            .store
            .list_sessions()
            .unwrap_or_default()
            .into_iter()
            .map(|s| (s.id.clone(), s))
            .collect();
        let mut hosts = vec![LOCAL_HOST.to_string()];
        hosts.extend(
            self.store
                .list_hosts()
                .unwrap_or_default()
                .into_iter()
                .map(|h| h.name),
        );
        // Every computer at once, and one that is slow holds up none of the others.
        let looks: Vec<(&String, watch::Receiver<bool>)> = hosts
            .iter()
            .filter(|host| only.is_none_or(|only| only == host.as_str()))
            .filter_map(|host| Some((host, self.look_at(host, &sessions, only.is_some())?)))
            .collect();
        let until = tokio::time::Instant::now() + wait;
        for (host, mut running) in looks {
            let over = tokio::time::timeout_at(until, running.wait_for(|over| *over)).await;
            if over.is_err() {
                let mut hosts = self.running.hosts.lock().unwrap();
                if let Some(look) = hosts.get_mut(host) {
                    look.late = look.running.is_some();
                }
            }
        }
        let mut running = Running {
            rows: Vec::new(),
            not_listed: Vec::new(),
            notes: Vec::new(),
        };
        for host in &hosts {
            let (found, late) = {
                let hosts = self.running.hosts.lock().unwrap();
                let look = hosts.get(host);
                (
                    look.and_then(|l| l.found.clone()),
                    look.is_some_and(|l| l.late),
                )
            };
            if late {
                running.notes.push(format!("{host} has not answered."));
            }
            match found {
                Some(Some(found)) => running.rows.extend(
                    found
                        .into_iter()
                        .filter_map(|found| self.process_row(host, found, &sessions)),
                ),
                Some(None) => running.not_listed.push(host.clone()),
                None => {}
            }
        }
        running.not_listed.sort();
        running
            .rows
            .sort_by(|a, b| (&a.host, &a.session_id, &a.id).cmp(&(&b.host, &b.session_id, &b.id)));
        running.rows.extend(self.container_rows(&sessions).await);

        let listed: HashSet<&str> = running.rows.iter().map(|r| r.id.as_str()).collect();
        self.running
            .asked
            .lock()
            .unwrap()
            .retain(|id, _| listed.contains(id.as_str()));
        let mut counts: HashMap<String, u32> = HashMap::new();
        for row in running.rows.iter().filter(|r| !r.ports.is_empty()) {
            if let Some(id) = &row.session_id {
                *counts.entry(id.clone()).or_default() += 1;
            }
        }
        let changed: Vec<String> = {
            let mut kept = self.running.counts.lock().unwrap();
            let changed = sessions
                .keys()
                .filter(|id| kept.get(*id) != counts.get(*id))
                .cloned()
                .collect();
            *kept = counts;
            changed
        };
        for id in changed {
            if let Some(session) = sessions.get(&id) {
                self.emit_session(session);
            }
        }
        running
    }

    pub(crate) async fn running_list(&self) -> ApiResult {
        // Docker is looked at only while somebody does.
        self.machine.docker.looked_at();
        to_value(&self.read_running(LIST_WAIT, None).await)
    }

    async fn stop_container(&self, id: &str) -> Result<(), RpcError> {
        let running = self.read_running(LIST_WAIT, Some(LOCAL_HOST)).await;
        if !running
            .rows
            .iter()
            .any(|r| r.kind == RunningKind::Container && r.id == id)
        {
            return Err(gone());
        }
        let (docker, home) = (self.machine.docker.clone(), self.cfg.home.clone());
        let container = id.trim_start_matches(CONTAINER).to_string();
        let stopped = tokio::task::spawn_blocking(move || docker.stop_container(&home, &container))
            .await
            .map_err(internal)?
            .map_err(|why| rpc(error_code::CONFLICT, why))?;
        stopped.then_some(()).ok_or_else(gone)
    }

    async fn stop_process(&self, id: &str, force: bool) -> Result<(), RpcError> {
        // `host:pid:start`
        let mut parts = id.rsplitn(3, ':');
        let (Some(Ok(start)), Some(Ok(pid)), Some(host)) = (
            parts.next().map(str::parse::<u64>),
            parts.next().map(str::parse::<u32>),
            parts.next(),
        ) else {
            return Err(gone());
        };
        let ws = self.workspace(host)?;
        // Only what is a row now is signalled. For the rest, a start time that no process has
        // leaves the Runner only to say whether it may be signalled at all.
        let now = self.read_running(STOP_WAIT, Some(host)).await;
        let silent = format!("{host} has not answered.");
        if now.notes.contains(&silent) {
            return Err(rpc(error_code::CONNECTOR_UNREACHABLE, silent));
        }
        let listed = now
            .rows
            .iter()
            .any(|r| r.kind == RunningKind::Process && r.id == id);
        let start = if listed { start } else { u64::MAX };
        let refused = ws
            .stop_running(pid, start, force)
            .await
            .map_err(|e| rpc(error_code::CONNECTOR_UNREACHABLE, e.0))?;
        match refused {
            None => {
                let mut asked = self.running.asked.lock().unwrap();
                asked.entry(id.to_string()).or_insert_with(|| self.now());
                Ok(())
            }
            Some(StopError::Gone) => Err(gone()),
            Some(StopError::Refused(why)) => Err(rpc(error_code::CONFLICT, why)),
        }
    }

    pub(crate) async fn running_stop(&self, p: RunningStop) -> ApiResult {
        // Only the computer the row is on is looked at; the others are shown as last read.
        let host = match p.id.starts_with(CONTAINER) {
            true => {
                self.stop_container(&p.id).await?;
                LOCAL_HOST
            }
            false => {
                self.stop_process(&p.id, p.force).await?;
                // Most programs are gone by now, and the answer shows it.
                tokio::time::sleep(Duration::from_millis(300)).await;
                p.id.rsplitn(3, ':').nth(2).unwrap_or(LOCAL_HOST)
            }
        };
        to_value(&self.read_running(LIST_WAIT, Some(host)).await)
    }
}
