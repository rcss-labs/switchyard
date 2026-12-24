//! Ports and servers that agents left running (`running.list`, `running.stop`). Nothing is
//! ever stopped by itself.

use super::*;
use std::collections::HashSet;
use std::time::Duration;
use switchyard_proto::{
    error_code, Running, RunningBy, RunningContainer, RunningKind, RunningRow, RunningStop,
    LOCAL_HOST,
};
use switchyard_workspace::running::{Found, StopError};

/// How long a process has to end before "Stop by force" is offered.
const FORCE_AFTER: chrono::TimeDelta = chrono::TimeDelta::seconds(5);
const CONTAINER: &str = "container:";

#[derive(Default)]
pub(crate) struct RunningState {
    /// When a process was asked to end, by row id.
    asked: Mutex<HashMap<String, DateTime<Utc>>>,
    /// Rows with ports of each agent, as of the last reading.
    counts: Mutex<HashMap<String, u32>>,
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
            engine.read_running().await;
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

    /// Looks at this computer and every host, and keeps the counts of the agents.
    async fn read_running(&self) -> Running {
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
        // Every host at once: one that is slow must not hold up the others.
        let mut looks = tokio::task::JoinSet::new();
        for host in hosts {
            let folders: Vec<(String, String)> = sessions
                .values()
                .filter(|s| s.host == host && !s.path.is_empty())
                .map(|s| (s.id.clone(), s.path.clone()))
                .collect();
            let ws = self.workspace(&host);
            looks.spawn(async move {
                let found = match ws {
                    Ok(ws) => ws.running(folders).await.ok().flatten(),
                    Err(_) => None,
                };
                (host, found)
            });
        }
        let mut running = Running {
            rows: Vec::new(),
            not_listed: Vec::new(),
        };
        while let Some(looked) = looks.join_next().await {
            let Ok((host, found)) = looked else { continue };
            let Some(found) = found else {
                running.not_listed.push(host);
                continue;
            };
            running.rows.extend(
                found
                    .into_iter()
                    .filter_map(|found| self.process_row(&host, found, &sessions)),
            );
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
        to_value(&self.read_running().await)
    }

    async fn stop_container(&self, id: &str) -> Result<(), RpcError> {
        let running = self.read_running().await;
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
        let listed = self
            .read_running()
            .await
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
        match p.id.starts_with(CONTAINER) {
            true => self.stop_container(&p.id).await?,
            false => {
                self.stop_process(&p.id, p.force).await?;
                // Most programs are gone by now, and the answer shows it.
                tokio::time::sleep(Duration::from_millis(300)).await;
            }
        }
        to_value(&self.read_running().await)
    }
}
