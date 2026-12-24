//! Docker on this computer, for `machine.status` (docs/api.md, "Containers").
//!
//! Core only reads, over the local socket (`http`: a client that can send nothing but GET).
//! A background task looks every 10 seconds while somebody has the machine screen open, then
//! keeps a light look going once a minute for as long as containers run, so their history has
//! no holes. It never looks while Docker is stopped or has nothing running: a call is activity
//! for Docker Desktop's resource saver, which would wake its virtual machine.

mod collect;
#[cfg(test)]
mod fake;
mod history;
mod http;
mod locate;
mod measure;
mod read;
mod relate;

use super::super::Engine;
use crate::config::{DockerConfig, DockerSocketChoice};
use chrono::{DateTime, Utc};
use collect::{Collector, Inputs, Shared};
use http::{DockerSocket, Endpoint, GetError, Limits};
use locate::{Env, Located};
use relate::AgentFolder;
use std::net::IpAddr;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use switchyard_proto::{
    ContainerRelation, DockerState, DockerStatus, MachineContainer, MachinePeriod, Port, LOCAL_HOST,
};
use tokio::sync::Notify;

/// A second reading this soon after the first gives the rates of new containers.
const SOON: Duration = Duration::from_secs(2);
/// Docker gives a container ten seconds before it kills it.
const STOP_LIMIT: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Phase {
    /// Somebody looked within `linger`: full looks at the rhythm.
    Looking,
    /// Nobody looks, but containers run: a light look now and then, for their history.
    Afterwards,
    Asleep,
}

pub(super) fn phase(since_look: Option<Duration>, linger: Duration, containers_run: bool) -> Phase {
    match since_look {
        None => Phase::Asleep,
        Some(t) if t < linger => Phase::Looking,
        Some(_) if containers_run => Phase::Afterwards,
        Some(_) => Phase::Asleep,
    }
}

/// What `machine.status` knows of Docker, and when to look again.
pub(crate) struct DockerWatch {
    cfg: DockerConfig,
    shared: Arc<Mutex<Shared>>,
    looked: Mutex<Option<Instant>>,
    wake: Notify,
}

impl DockerWatch {
    pub(crate) fn new(cfg: DockerConfig) -> Self {
        Self {
            cfg,
            shared: Arc::default(),
            looked: Mutex::new(None),
            wake: Notify::new(),
        }
    }

    fn enabled(&self) -> bool {
        self.cfg.socket != DockerSocketChoice::Off
    }

    /// The owner asked for the machine. Wakes the background task unless it is looking already.
    pub(crate) fn looked_at(&self) {
        if !self.enabled() {
            return;
        }
        let was_looking = {
            let mut looked = self.looked.lock().unwrap();
            let was = looked.is_some_and(|t| t.elapsed() < self.cfg.linger);
            *looked = Some(Instant::now());
            was
        };
        if !was_looking {
            self.wake.notify_one();
        }
    }

    fn located(&self, home: &Path) -> Located {
        match &self.cfg.socket {
            DockerSocketChoice::Discover => locate::locate(&Env::from_process(home)),
            DockerSocketChoice::Only(path) => Located::Socket(path.clone()),
            DockerSocketChoice::Off => Located::NotInstalled,
        }
    }

    /// Before the first look: a computer without Docker is answered at once. Blocking (it
    /// looks at files).
    pub(crate) fn prime(&self, home: &Path) {
        if self.enabled() && self.shared.lock().unwrap().status.is_none() {
            self.prime_with(self.located(home));
        }
    }

    fn prime_with(&self, located: Located) {
        let state = match located {
            Located::NotInstalled => DockerState::NotInstalled,
            Located::NoAccess => DockerState::NoAccess,
            Located::Socket(_) => return,
        };
        let mut shared = self.shared.lock().unwrap();
        shared.status.get_or_insert(DockerStatus {
            state,
            ..DockerStatus::default()
        });
    }

    /// The last look, with `cpu_history` matched to `points` by time. `None` until the first
    /// look.
    pub(crate) fn answer(
        &self,
        points: &[DateTime<Utc>],
        period: MachinePeriod,
    ) -> Option<DockerStatus> {
        let shared = self.shared.lock().unwrap();
        let mut status = shared.status.clone()?;
        for c in &mut status.containers {
            c.cpu_history = match shared.histories.get(&c.id) {
                Some(h) => h.align(points, period),
                None => vec![None; points.len()],
            };
        }
        Some(status)
    }

    fn phase(&self) -> Phase {
        let running = self
            .shared
            .lock()
            .unwrap()
            .status
            .as_ref()
            .is_some_and(|s| s.state == DockerState::Running && !s.containers.is_empty());
        let since = self.looked.lock().unwrap().map(|t| t.elapsed());
        phase(since, self.cfg.linger, running)
    }

    async fn pause(&self, how_long: Duration) {
        tokio::select! {
            _ = tokio::time::sleep(how_long) => {}
            _ = self.wake.notified() => {}
        }
    }
}

/// A running container that stands in an agent's folder, with the ports it publishes.
pub(in super::super) struct OwnContainer {
    pub container: MachineContainer,
    pub ports: Vec<Port>,
}

impl DockerWatch {
    /// The containers of agents' folders as of the last look. Asks Docker for the addresses of
    /// their ports only when there is such a container. Blocking.
    pub(in super::super) fn own_containers(&self, home: &Path) -> Vec<OwnContainer> {
        let own: Vec<MachineContainer> = self
            .shared
            .lock()
            .unwrap()
            .status
            .iter()
            .flat_map(|s| &s.containers)
            .filter(|c| c.relation == ContainerRelation::OwnFolder)
            .cloned()
            .collect();
        let Located::Socket(path) = self.located(home) else {
            return Vec::new();
        };
        if own.is_empty() {
            return Vec::new();
        }
        let Some(list) = DockerSocket::new(path)
            .get(Endpoint::Containers, Limits::QUICK)
            .ok()
            .and_then(|body| serde_json::from_slice::<Vec<read::ListItem>>(&body).ok())
        else {
            return Vec::new();
        };
        own.into_iter()
            .filter_map(|container| {
                // Not in the list: it has stopped since the last look.
                let item = list.iter().find(|i| i.id.starts_with(&container.id))?;
                let mut ports: Vec<Port> = item
                    .ports
                    .iter()
                    .filter(|p| p.kind != "udp")
                    .filter_map(|p| {
                        let address: IpAddr = p.ip.as_deref()?.parse().ok()?;
                        Some(Port {
                            port: u16::try_from(p.public_port?).ok()?,
                            address: address.to_string(),
                            open_to_network: !address.is_loopback(),
                        })
                    })
                    .collect();
                ports.sort_by(|a, b| (a.port, &a.address).cmp(&(b.port, &b.address)));
                Some(OwnContainer { container, ports })
            })
            .collect()
    }

    /// The owner's "Stop". `Ok(false)`: it was not running any more. Blocking.
    pub(in super::super) fn stop_container(&self, home: &Path, id: &str) -> Result<bool, String> {
        let Located::Socket(path) = self.located(home) else {
            return Err("Docker is not reachable".into());
        };
        let limits = Limits {
            time: STOP_LIMIT,
            ..Limits::QUICK
        };
        match DockerSocket::new(path).stop_container(id, limits) {
            Ok(()) => Ok(true),
            Err(GetError::Status(304 | 404)) => Ok(false),
            Err(GetError::Status(code)) => Err(format!("Docker answered with status {code}")),
            Err(e) => Err(format!("Docker did not stop it: {e:?}")),
        }
    }
}

fn agent_folders(engine: &Engine) -> Vec<AgentFolder> {
    let canonical = |p: &str| std::fs::canonicalize(p).ok();
    engine
        .store
        .list_sessions()
        .unwrap_or_default()
        .into_iter()
        .filter(|s| s.host == LOCAL_HOST && !s.path.is_empty())
        .filter_map(|s| {
            // a folder that is gone (a discarded session) relates to nothing
            let folder = canonical(&s.path)?;
            Some(AgentFolder {
                session_id: s.id,
                folder,
                repository: s.repo_path.as_deref().and_then(canonical),
                live: super::super::runs::is_live(s.state),
                created_at: s.created_at,
            })
        })
        .collect()
}

pub(in super::super) async fn docker_loop(engine: Arc<Engine>) {
    let watch = &engine.machine.docker;
    if !watch.enabled() {
        return;
    }
    let collector = Arc::new(Mutex::new(Collector::new(
        watch.shared.clone(),
        collect::system_clock(),
    )));
    loop {
        let (light, rhythm) = match watch.phase() {
            Phase::Asleep => {
                watch.wake.notified().await;
                continue;
            }
            Phase::Looking => (false, watch.cfg.rhythm),
            Phase::Afterwards => (true, watch.cfg.idle_every),
        };
        let (e, c) = (engine.clone(), collector.clone());
        let looked = tokio::task::spawn_blocking(move || {
            let home = e.cfg.home.clone();
            let socket = e.machine.docker.located(&home);
            let agents = agent_folders(&e);
            let home = std::fs::canonicalize(&home).unwrap_or(home);
            let mut collector = c.lock().unwrap_or_else(|p| p.into_inner());
            collector.cycle(Inputs {
                socket,
                host_cores: super::system_cores(),
                home: &home,
                agents: &agents,
                light,
            })
        })
        .await;
        let wait = match looked {
            Ok(cycle) if cycle.read_again_soon && !light => SOON.min(rhythm),
            _ => rhythm,
        };
        watch.pause(wait).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nobody_looks_nothing_is_read_and_after_the_last_look_only_running_containers_are() {
        let two_minutes = Duration::from_secs(120);
        let s = Duration::from_secs;
        assert_eq!(phase(None, two_minutes, true), Phase::Asleep);
        assert_eq!(phase(Some(s(5)), two_minutes, false), Phase::Looking);
        assert_eq!(phase(Some(s(119)), two_minutes, true), Phase::Looking);
        assert_eq!(phase(Some(s(121)), two_minutes, true), Phase::Afterwards);
        // Docker stopped, or nothing running in it: no call that could wake a resting engine
        assert_eq!(phase(Some(s(121)), two_minutes, false), Phase::Asleep);
    }

    #[test]
    fn a_computer_without_docker_is_answered_before_any_look_and_one_with_it_is_not() {
        let watch = DockerWatch::new(DockerConfig::standard());
        assert_eq!(watch.answer(&[], MachinePeriod::Hour), None);
        // there is a socket: nothing is known until it has been read
        watch.prime_with(Located::Socket("/x/docker.sock".into()));
        assert_eq!(watch.answer(&[], MachinePeriod::Hour), None);
        watch.prime_with(Located::NotInstalled);
        let status = watch.answer(&[], MachinePeriod::Hour).unwrap();
        assert_eq!(status.state, DockerState::NotInstalled);
        assert!(status.containers.is_empty());
        // what a look found is not overwritten by a quick answer
        watch.prime_with(Located::NoAccess);
        assert_eq!(
            watch.answer(&[], MachinePeriod::Hour).unwrap().state,
            DockerState::NotInstalled
        );
    }

    #[test]
    fn off_means_no_look_is_ever_asked_for() {
        let off = DockerWatch::new(DockerConfig::off());
        off.looked_at();
        assert!(off.looked.lock().unwrap().is_none());
        let on = DockerWatch::new(DockerConfig::standard());
        on.looked_at();
        assert!(on.looked.lock().unwrap().is_some());
    }
}
