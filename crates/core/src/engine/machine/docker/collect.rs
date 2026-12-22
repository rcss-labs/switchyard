//! One look at Docker: the list of running containers, what each of them uses, and which agent
//! each belongs to. Blocking: it runs on its own thread, never on the sampler's.

use super::history::CpuHistory;
use super::http::{DockerSocket, Endpoint, GetError, Limits};
use super::locate::Located;
use super::measure::{self, CpuSample};
use super::read;
use super::relate::{self, AgentFolder};
use chrono::{DateTime, Utc};
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use switchyard_proto::{
    ContainerHealth, ContainerRelation, DockerState, DockerStatus, Load, MachineContainer,
};

pub const MAX_CONTAINERS: usize = 200;
pub const MAX_TEXT: usize = 300;
const MAX_LIST_ITEMS: usize = 20;
const WORKERS: usize = 8;
/// How many looks in a row may fail before the last status is given up.
const KEEP_AFTER_FAILED_LOOKS: u32 = 3;
/// What reading the details of containers may use, after their stats were read.
const INSPECT_BUDGET: Duration = Duration::from_secs(3);
/// A cycle does not start new reads after this, so one that hangs does not hold up the rest.
const CYCLE_BUDGET: Duration = Duration::from_secs(8);
/// A counter older than this tells nothing about now.
const STALE: Duration = Duration::from_secs(90);
const INSPECT_EVERY: Duration = Duration::from_secs(60);
const ENGINE_EVERY: Duration = Duration::from_secs(300);
const DISK_USAGE_EVERY: Duration = Duration::from_secs(600);
const DISK_USAGE_LIMIT: Duration = Duration::from_secs(60);
/// How long the histories of containers that are gone are kept.
const FORGET_AFTER: Duration = Duration::from_secs(900);

pub type Clock = Arc<dyn Fn() -> (Instant, DateTime<Utc>) + Send + Sync>;

pub fn system_clock() -> Clock {
    Arc::new(|| (Instant::now(), Utc::now()))
}

#[derive(Default)]
pub struct DiskUsageCache {
    pub images_bytes: Option<u64>,
    pub volumes_bytes: Option<u64>,
    pub read_at: Option<Instant>,
    pub running: bool,
    /// Reads that failed in a row.
    pub failures: u32,
}

/// What a cycle publishes and the status call reads.
#[derive(Default)]
pub struct Shared {
    /// `None` until the first look.
    pub status: Option<DockerStatus>,
    pub histories: HashMap<String, CpuHistory>,
    pub disk_usage: DiskUsageCache,
}

pub struct Inputs<'a> {
    pub socket: Located,
    pub host_cores: u32,
    pub home: &'a Path,
    pub agents: &'a [AgentFolder],
    /// Only the containers and what they use; what changes slowly is taken from the last look.
    pub light: bool,
}

pub struct Cycle {
    /// Some container has been read for the first time: a second reading soon gives its rates.
    pub read_again_soon: bool,
}

struct Previous {
    at: Instant,
    cpu: CpuSample,
    wall: DateTime<Utc>,
    disk: Option<u64>,
    network: Option<u64>,
}

struct Known {
    at: Instant,
    started_at: Option<DateTime<Utc>>,
    restarts: u32,
    memory_limit: Option<u64>,
}

struct Engine {
    at: Instant,
    name: String,
    version: String,
    cpus: Option<u32>,
}

pub struct Collector {
    shared: Arc<Mutex<Shared>>,
    clock: Clock,
    pub limits: Limits,
    pub budget: Duration,
    pub inspect_budget: Duration,
    previous: HashMap<String, Previous>,
    known: HashMap<String, Known>,
    engine: Option<Engine>,
    failed_looks: u32,
    seen: HashMap<String, Instant>,
}

impl Collector {
    pub fn new(shared: Arc<Mutex<Shared>>, clock: Clock) -> Self {
        Self {
            shared,
            clock,
            limits: Limits::QUICK,
            budget: CYCLE_BUDGET,
            inspect_budget: INSPECT_BUDGET,
            previous: HashMap::new(),
            known: HashMap::new(),
            engine: None,
            failed_looks: 0,
            seen: HashMap::new(),
        }
    }

    pub fn cycle(&mut self, input: Inputs<'_>) -> Cycle {
        let socket = match &input.socket {
            Located::NotInstalled => return self.publish_state(DockerState::NotInstalled),
            Located::NoAccess => return self.publish_state(DockerState::NoAccess),
            Located::Socket(path) => DockerSocket::new(path.clone()),
        };
        let (now, _) = (self.clock)();
        let mut items = match self.list(&socket) {
            Ok(items) => {
                self.failed_looks = 0;
                items
            }
            Err(Failed::Hard(state)) => {
                self.failed_looks = 0;
                return self.publish_state(state);
            }
            // one slow or broken answer is not "not running": the last look stands for a while
            Err(Failed::Soft) => {
                self.failed_looks += 1;
                let was_running = self
                    .shared
                    .lock()
                    .unwrap()
                    .status
                    .as_ref()
                    .is_some_and(|s| s.state == DockerState::Running);
                if was_running && self.failed_looks <= KEEP_AFTER_FAILED_LOOKS {
                    return Cycle {
                        read_again_soon: false,
                    };
                }
                return self.publish_state(DockerState::NotRunning);
            }
        };
        if !input.light
            && self
                .engine
                .as_ref()
                .is_none_or(|e| e.at + ENGINE_EVERY <= now)
        {
            self.read_engine(&socket, now);
        }
        let desktop = self
            .engine
            .as_ref()
            .is_some_and(|e| e.name.starts_with("Docker Desktop"));
        let engine_cpus = self.engine.as_ref().and_then(|e| e.cpus);

        items.sort_by(|a, b| (name_of(a), &a.id).cmp(&(name_of(b), &b.id)));
        items.truncate(MAX_CONTAINERS);
        let budget = Instant::now() + self.budget;
        let limits = self.limits;

        let mut gone: Vec<String> = Vec::new();
        let clock = self.clock.clone();
        let stats_of: Vec<&str> = items
            .iter()
            .filter(|i| !gone.contains(&i.id))
            .map(|i| i.id.as_str())
            .collect();
        let answers = par_map(&stats_of, budget, |id| {
            let got = socket.get(Endpoint::Stats(id), limits);
            let (at, wall) = clock();
            match got {
                Ok(body) => match serde_json::from_slice::<read::Stats>(&body) {
                    Ok(stats) => Reading::Got(Box::new(stats), at, wall),
                    Err(_) => Reading::Failed,
                },
                Err(GetError::Status(404)) => Reading::Gone,
                Err(_) => Reading::Failed,
            }
        });

        let inspect_until = Instant::now() + self.inspect_budget;
        if !input.light {
            let wanted: Vec<&str> = items
                .iter()
                .filter(|i| {
                    self.known
                        .get(&i.id)
                        .is_none_or(|k| k.at + INSPECT_EVERY <= now)
                })
                .map(|i| i.id.as_str())
                .collect();
            let answers = par_map(&wanted, inspect_until, |id| {
                match socket.get(Endpoint::Inspect(id), limits) {
                    Ok(body) => serde_json::from_slice::<read::Inspected>(&body)
                        .map(Some)
                        .map_err(|_| ()),
                    Err(GetError::Status(404)) => Ok(None),
                    Err(_) => Err(()),
                }
            });
            for (id, answer) in wanted.iter().zip(answers) {
                match answer {
                    Some(Ok(Some(i))) => {
                        let started = chrono::DateTime::parse_from_rfc3339(&i.state.started_at)
                            .ok()
                            .map(|d| d.with_timezone(&Utc))
                            .filter(|d| d.timestamp() > 0);
                        self.known.insert(
                            id.to_string(),
                            Known {
                                at: now,
                                started_at: started,
                                restarts: i.restart_count.min(u64::from(u32::MAX)) as u32,
                                memory_limit: u64::try_from(i.host_config.memory)
                                    .ok()
                                    .filter(|m| *m > 0),
                            },
                        );
                    }
                    Some(Ok(None)) => gone.push(id.to_string()),
                    _ => {}
                }
            }
        }

        let mut read_again_soon = false;
        let mut containers = Vec::new();
        let mut recorded: Vec<(String, DateTime<Utc>, DateTime<Utc>, f64)> = Vec::new();
        let mut readings: HashMap<&str, Reading> = stats_of
            .iter()
            .copied()
            .zip(answers.into_iter().map(|a| a.unwrap_or(Reading::Failed)))
            .collect();
        for item in &items {
            if gone.contains(&item.id) {
                continue;
            }
            let reading = readings.remove(item.id.as_str()).unwrap_or(Reading::Failed);
            let mut load = Load::default();
            match reading {
                Reading::Gone => continue,
                Reading::Failed => {}
                Reading::Got(stats, at, wall) => {
                    let sample = CpuSample {
                        container_ns: stats.cpu_stats.cpu_usage.total_usage,
                        system_ns: stats.cpu_stats.system_cpu_usage,
                        online_cpus: stats.cpu_stats.online_cpus.or(engine_cpus),
                    };
                    let (disk, net) = (stats.disk_bytes(), stats.network_bytes());
                    load.memory_bytes = measure::memory_without_cache(
                        stats.memory_stats.usage,
                        stats.memory_stats.stats.inactive_file,
                        stats.memory_stats.stats.total_inactive_file,
                    );
                    let before = self
                        .previous
                        .get(&item.id)
                        .filter(|p| at > p.at && at.duration_since(p.at) <= STALE);
                    match before {
                        Some(p) => {
                            let elapsed = at.duration_since(p.at);
                            load.cpu_percent =
                                measure::cpu_percent(&p.cpu, &sample, elapsed, input.host_cores);
                            let rate = |a: Option<u64>, b: Option<u64>| {
                                measure::per_second(a?, b?, elapsed)
                            };
                            load.disk_bytes_per_second = rate(p.disk, disk);
                            load.network_bytes_per_second = rate(p.network, net);
                            if let Some(percent) = load.cpu_percent {
                                recorded.push((short_id(&item.id), p.wall, wall, percent));
                            }
                        }
                        None => read_again_soon = true,
                    }
                    self.previous.insert(
                        item.id.clone(),
                        Previous {
                            at,
                            cpu: sample,
                            wall,
                            disk,
                            network: net,
                        },
                    );
                }
            }
            containers.push(self.container(item, load, desktop, input.home, input.agents));
        }

        let listed: Vec<&String> = items.iter().map(|i| &i.id).collect();
        self.previous.retain(|id, _| listed.contains(&id));
        self.known.retain(|id, _| listed.contains(&id));

        let mut shared = self.shared.lock().unwrap();
        for (id, from, to, percent) in recorded {
            shared
                .histories
                .entry(id)
                .or_default()
                .record(from, to, percent);
        }
        for item in &items {
            self.seen.insert(short_id(&item.id), now);
        }
        let forgotten: Vec<String> = self
            .seen
            .iter()
            .filter(|(_, at)| **at + FORGET_AFTER < now)
            .map(|(id, _)| id.clone())
            .collect();
        for id in forgotten {
            self.seen.remove(&id);
            shared.histories.remove(&id);
        }
        let usage = &shared.disk_usage;
        let status = DockerStatus {
            state: DockerState::Running,
            name: self.engine.as_ref().map(|e| e.name.clone()),
            version: self.engine.as_ref().map(|e| e.version.clone()),
            images_bytes: usage.images_bytes,
            volumes_bytes: usage.volumes_bytes,
            containers,
        };
        shared.status = Some(status);
        drop(shared);
        if !input.light {
            self.start_disk_usage(socket, now);
        }
        Cycle { read_again_soon }
    }

    fn publish_state(&mut self, state: DockerState) -> Cycle {
        self.previous.clear();
        self.known.clear();
        self.engine = None;
        self.shared.lock().unwrap().status = Some(DockerStatus {
            state,
            ..DockerStatus::default()
        });
        Cycle {
            read_again_soon: false,
        }
    }

    fn list(&self, socket: &DockerSocket) -> Result<Vec<read::ListItem>, Failed> {
        let body = socket.get(Endpoint::Containers, self.limits).map_err(|e| {
            tracing::debug!(error = ?e, "docker: the list of containers was not read");
            match e {
                GetError::Denied => Failed::Hard(DockerState::NoAccess),
                // nothing there, or nothing that takes a connection
                GetError::Missing | GetError::Refused => Failed::Hard(DockerState::NotRunning),
                _ => Failed::Soft,
            }
        })?;
        let mut items: Vec<read::ListItem> = serde_json::from_slice(&body).map_err(|e| {
            tracing::debug!(error = %e, "docker: the list of containers is not understood");
            Failed::Soft
        })?;
        items.retain(|i| {
            i.state == "running" && !i.id.is_empty() && i.id.bytes().all(|b| b.is_ascii_hexdigit())
        });
        Ok(items)
    }

    fn read_engine(&mut self, socket: &DockerSocket, now: Instant) {
        let version = socket
            .get(Endpoint::Version, self.limits)
            .ok()
            .and_then(|b| serde_json::from_slice::<read::Version>(&b).ok());
        let info = socket
            .get(Endpoint::Info, self.limits)
            .ok()
            .and_then(|b| serde_json::from_slice::<read::Info>(&b).ok());
        let Some(version) = version else {
            // keep what was known, and ask again at the next full look
            if let Some(engine) = &mut self.engine {
                engine.at = now - ENGINE_EVERY + Duration::from_secs(30);
            }
            return;
        };
        self.engine = Some(Engine {
            at: now,
            name: measure::engine_name(&version.platform.name),
            version: measure::clean(&version.version, MAX_TEXT),
            cpus: info.map(|i| i.ncpu).filter(|n| *n > 0),
        });
    }

    fn container(
        &self,
        item: &read::ListItem,
        load: Load,
        desktop: bool,
        home: &Path,
        agents: &[AgentFolder],
    ) -> MachineContainer {
        let label = |name: &str| {
            item.labels
                .as_ref()
                .and_then(|l| l.get(name))
                .map(|v| measure::clean(v, MAX_TEXT))
                .filter(|v| !v.is_empty())
        };
        let id = short_id(&item.id);
        let name = name_of(item);
        let folder = item
            .labels
            .as_ref()
            .and_then(|l| l.get("com.docker.compose.project.working_dir"))
            .and_then(|f| relate::host_path(f, desktop));
        let binds: Vec<(std::path::PathBuf, &read::MountItem)> = item
            .mounts
            .iter()
            .filter(|m| m.kind == "bind")
            .take(50)
            .filter_map(|m| Some((relate::host_path(&m.source, desktop)?, m)))
            .collect();
        let paths: Vec<std::path::PathBuf> = folder
            .iter()
            .cloned()
            .chain(binds.iter().map(|(p, _)| p.clone()))
            .collect();
        let related = relate::relate(&paths, home, agents);
        let mut ports: Vec<String> = Vec::new();
        for p in &item.ports {
            let Some(public) = p.public_port else {
                continue;
            };
            let udp = if p.kind == "udp" { "/udp" } else { "" };
            let text = format!("{public} -> {}{udp}", p.private_port);
            if !ports.contains(&text) {
                ports.push(text);
            }
        }
        ports.truncate(MAX_LIST_ITEMS);
        let mut volumes: Vec<String> = Vec::new();
        for m in item.mounts.iter().filter(|m| m.kind == "volume") {
            let name = measure::clean(m.name.as_deref().unwrap_or(""), MAX_TEXT);
            if !name.is_empty() && !volumes.contains(&name) {
                volumes.push(name);
            }
        }
        volumes.truncate(MAX_LIST_ITEMS);
        let known = self.known.get(&item.id);
        MachineContainer {
            id: id.clone(),
            name: if name.is_empty() { id } else { name },
            image: measure::clean(&item.image, MAX_TEXT),
            project: label("com.docker.compose.project"),
            service: label("com.docker.compose.service"),
            session_id: related.as_ref().map(|(s, _)| s.clone()),
            relation: related.map_or(ContainerRelation::None, |(_, r)| r),
            health: match item.health.status.as_str() {
                "healthy" => ContainerHealth::Healthy,
                "unhealthy" => ContainerHealth::Unhealthy,
                "starting" => ContainerHealth::Starting,
                _ => measure::health_of(&item.status),
            },
            load,
            memory_limit_bytes: known.and_then(|k| k.memory_limit),
            cpu_history: Vec::new(),
            ports,
            folder: folder.map(|f| measure::clean(&f.to_string_lossy(), MAX_TEXT)),
            mounts: binds
                .iter()
                .take(MAX_LIST_ITEMS)
                .map(|(src, m)| {
                    measure::clean(
                        &format!("{} -> {}", src.to_string_lossy(), m.destination),
                        MAX_TEXT,
                    )
                })
                .collect(),
            volumes,
            started_at: known.and_then(|k| k.started_at),
            restarts: known.map_or(0, |k| k.restarts),
        }
    }

    /// Sizes of images and volumes take Docker long to work out: read in the background, at
    /// most every ten minutes.
    fn start_disk_usage(&self, socket: DockerSocket, now: Instant) {
        {
            let mut shared = self.shared.lock().unwrap();
            let usage = &mut shared.disk_usage;
            let due = usage.read_at.is_none_or(|at| at + DISK_USAGE_EVERY <= now);
            if usage.running || !due {
                return;
            }
            usage.running = true;
        }
        let (shared, clock) = (self.shared.clone(), self.clock.clone());
        std::thread::spawn(move || {
            let got = socket
                .get(
                    Endpoint::DiskUsage,
                    Limits {
                        time: DISK_USAGE_LIMIT,
                        body_bytes: 32 << 20,
                    },
                )
                .ok()
                .and_then(|b| serde_json::from_slice::<read::DiskUsage>(&b).ok());
            let at = clock().0;
            let mut shared = shared.lock().unwrap();
            let usage = &mut shared.disk_usage;
            usage.running = false;
            match got {
                Some(df) => {
                    usage.images_bytes = df.images_bytes();
                    usage.volumes_bytes = df.volumes_bytes();
                    usage.read_at = Some(at);
                    usage.failures = 0;
                }
                // try again later each time, 2 minutes at first and never later than ten
                None => {
                    usage.failures = usage.failures.saturating_add(1);
                    let wait =
                        Duration::from_secs(60 << usage.failures.min(4)).min(DISK_USAGE_EVERY);
                    usage.read_at = Some(at + wait - DISK_USAGE_EVERY);
                }
            }
        });
    }
}

enum Failed {
    /// The socket is not there or refuses: it is so now.
    Hard(DockerState),
    /// No answer in time, an error or something not understood: it may pass.
    Soft,
}

enum Reading {
    Got(Box<read::Stats>, Instant, DateTime<Utc>),
    Gone,
    Failed,
}

fn short_id(id: &str) -> String {
    id.chars().take(12).collect()
}

fn name_of(item: &read::ListItem) -> String {
    let name = item.names.first().map_or("", |n| n.trim_start_matches('/'));
    measure::clean(name, MAX_TEXT)
}

/// Runs `f` for every item on a few threads. Items not started before `until` stay `None`.
fn par_map<T: Sync, R: Send>(
    items: &[T],
    until: Instant,
    f: impl Fn(&T) -> R + Sync,
) -> Vec<Option<R>> {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let results: Mutex<Vec<Option<R>>> = Mutex::new((0..items.len()).map(|_| None).collect());
    let next = AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for _ in 0..WORKERS.min(items.len()) {
            scope.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::SeqCst);
                if i >= items.len() || Instant::now() > until {
                    break;
                }
                let r = f(&items[i]);
                results.lock().unwrap()[i] = Some(r);
            });
        }
    });
    results.into_inner().unwrap()
}

#[cfg(test)]
mod tests {
    use super::super::fake::{Answer, FakeDocker};
    use super::*;
    use chrono::TimeZone;
    use serde_json::{json, Value};

    fn id(n: u32) -> String {
        format!("{n:064x}")
    }

    struct Rig {
        d: FakeDocker,
        c: Collector,
        shared: Arc<Mutex<Shared>>,
        now: Arc<Mutex<(Instant, DateTime<Utc>)>>,
        agents: Vec<AgentFolder>,
        host_cores: u32,
    }

    fn rig() -> Rig {
        let d = FakeDocker::start();
        let now = Arc::new(Mutex::new((
            Instant::now(),
            Utc.with_ymd_and_hms(2026, 3, 4, 12, 0, 0).unwrap(),
        )));
        let n = now.clone();
        let clock: Clock = Arc::new(move || *n.lock().unwrap());
        let shared = Arc::new(Mutex::new(Shared::default()));
        d.route(
            "/version",
            Answer::json(
                r#"{"Version":"29.3.1","Platform":{"Name":"Docker Desktop 4.52.0 (210994)"}}"#,
            ),
        );
        d.route("/info", Answer::json(r#"{"NCPU":4}"#));
        d.route(
            "/system/df",
            Answer::json(r#"{"LayersSize":5000,"Images":[],"Volumes":[]}"#),
        );
        Rig {
            c: Collector::new(shared.clone(), clock),
            d,
            shared,
            now,
            agents: Vec::new(),
            host_cores: 8,
        }
    }

    impl Rig {
        fn socket(&self) -> Located {
            Located::Socket(self.d.socket.clone())
        }

        fn run(&mut self, light: bool) -> (DockerStatus, Cycle) {
            let socket = self.socket();
            let home = PathBuf::from("/home/nobody");
            let cycle = self.c.cycle(Inputs {
                socket,
                host_cores: self.host_cores,
                home: &home,
                agents: &self.agents,
                light,
            });
            let status = self.shared.lock().unwrap().status.clone().unwrap();
            (status, cycle)
        }

        fn tick(&self, seconds: u64) {
            let mut now = self.now.lock().unwrap();
            now.0 += Duration::from_secs(seconds);
            now.1 += chrono::Duration::seconds(seconds as i64);
        }

        fn list(&self, items: Vec<Value>) {
            self.d.route(
                "/containers/json",
                Answer::json(&Value::Array(items).to_string()),
            );
        }

        fn stats(&self, n: u32, cpu_s: f64, system_s: f64, net: u64, disk: u64) {
            let body = json!({
                "read": "2026-03-04T12:00:00Z",
                "cpu_stats": {"cpu_usage": {"total_usage": (cpu_s * 1e9) as u64, "usage_in_kernelmode": 1},
                              "system_cpu_usage": (system_s * 1e9) as u64, "online_cpus": 4},
                "memory_stats": {"usage": 500_000_000u64, "limit": 8_000_000_000u64,
                                 "stats": {"inactive_file": 92_000_000u64, "active_file": 1, "anon": 5}},
                "networks": {"eth0": {"rx_bytes": net / 2, "tx_bytes": net - net / 2}},
                "blkio_stats": {"io_service_bytes_recursive": [
                    {"major": 8, "minor": 0, "op": "read", "value": disk / 4},
                    {"major": 8, "minor": 0, "op": "write", "value": disk - disk / 4},
                    {"major": 8, "minor": 0, "op": "total", "value": 99999999}]},
                "precpu_stats": {}
            });
            self.d.route(
                &format!("/containers/{}/stats", id(n)),
                Answer::json(&body.to_string()),
            );
        }

        fn inspect(&self, n: u32) {
            let body = json!({
                "Id": id(n),
                "State": {"Status": "running", "StartedAt": "2026-03-04T10:00:00.5Z"},
                "RestartCount": 3,
                "HostConfig": {"Memory": 1073741824u64},
                "Config": {"Env": ["DB_PASSWORD=SUPERSECRET", "TOKEN=SUPERSECRET2"],
                           "Cmd": ["sh", "-c", "run --key SECRETCMD"]}
            });
            self.d.route(
                &format!("/containers/{}/json", id(n)),
                Answer::json(&body.to_string()),
            );
        }
    }

    fn item(n: u32, name: &str) -> Value {
        json!({"Id": id(n), "Names": [format!("/{name}")], "Image": "img:1", "Command": "sh -c SECRETCMD",
               "State": "running", "Status": "Up 3 hours", "Labels": {}, "Ports": [], "Mounts": []})
    }

    fn agent(session: &str, folder: &str, repo: Option<&str>) -> AgentFolder {
        AgentFolder {
            session_id: session.into(),
            folder: folder.into(),
            repository: repo.map(Into::into),
            live: true,
            created_at: Utc.with_ymd_and_hms(2026, 3, 1, 0, 0, 0).unwrap(),
        }
    }

    use std::path::PathBuf;

    #[test]
    fn a_container_is_read_with_its_rates_its_agent_and_nothing_secret() {
        let mut r = rig();
        r.agents.push(agent("s1", "/work/retry", Some("/work")));
        let mut c = item(1, "retry-api-1");
        c["Image"] = json!("retry-api:dev");
        c["Status"] = json!("Up 3 hours (unhealthy)");
        c["Labels"] = json!({"com.docker.compose.project": "retry", "com.docker.compose.service": "api",
            "com.docker.compose.project.working_dir": "/work/retry", "secret.label": "x"});
        c["Ports"] = json!([
            {"IP": "0.0.0.0", "PrivatePort": 8080, "PublicPort": 8081, "Type": "tcp"},
            {"IP": "::", "PrivatePort": 8080, "PublicPort": 8081, "Type": "tcp"},
            {"PrivatePort": 5432, "Type": "tcp"}]);
        c["Mounts"] = json!([
            {"Type": "bind", "Source": "/host_mnt/work/retry/api", "Destination": "/app"},
            {"Type": "volume", "Name": "pgdata", "Source": "/var/lib/docker/volumes/pgdata/_data", "Destination": "/var/lib/pg"}]);
        r.list(vec![c]);
        r.inspect(1);
        r.stats(1, 100.0, 1000.0, 1_000_000, 4_000_000);
        let (first, cycle) = r.run(false);
        assert_eq!(first.state, DockerState::Running);
        assert!(cycle.read_again_soon);
        let c = &first.containers[0];
        assert_eq!(c.load.cpu_percent, None, "one reading is no rate");
        assert_eq!(c.load.memory_bytes, Some(408_000_000));
        r.tick(10);
        r.stats(1, 105.0, 1040.0, 5_000_000, 24_000_000);
        let (second, cycle) = r.run(false);
        assert!(!cycle.read_again_soon);
        assert_eq!(second.name.as_deref(), Some("Docker Desktop"));
        assert_eq!(second.version.as_deref(), Some("29.3.1"));
        let c = &second.containers[0];
        assert_eq!(c.id, &id(1)[..12]);
        assert_eq!(c.name, "retry-api-1");
        assert_eq!(c.image, "retry-api:dev");
        assert_eq!(
            (c.project.as_deref(), c.service.as_deref()),
            (Some("retry"), Some("api"))
        );
        assert_eq!(c.session_id.as_deref(), Some("s1"));
        assert_eq!(c.relation, ContainerRelation::OwnFolder);
        assert_eq!(c.health, ContainerHealth::Unhealthy);
        // 5 s of a 4-core engine in 40 s of its time: half a core of 8
        assert!(
            (c.load.cpu_percent.unwrap() - 6.25).abs() < 1e-9,
            "{:?}",
            c.load
        );
        assert_eq!(c.load.disk_bytes_per_second, Some(2_000_000.0));
        assert_eq!(c.load.network_bytes_per_second, Some(400_000.0));
        assert_eq!(c.memory_limit_bytes, Some(1_073_741_824));
        assert_eq!(c.ports, ["8081 -> 8080"]);
        assert_eq!(c.folder.as_deref(), Some("/work/retry"));
        assert_eq!(c.mounts, ["/work/retry/api -> /app"]);
        assert_eq!(c.volumes, ["pgdata"]);
        assert_eq!(c.restarts, 3);
        assert_eq!(
            c.started_at,
            Some(
                Utc.with_ymd_and_hms(2026, 3, 4, 10, 0, 0).unwrap()
                    + chrono::Duration::milliseconds(500)
            )
        );
        // nothing that can hold a secret is anywhere in what is published, not even by accident
        let json = serde_json::to_string(&second).unwrap();
        for secret in ["SUPERSECRET", "SECRETCMD", "DB_PASSWORD", "secret.label"] {
            assert!(!json.contains(secret), "{secret} in {json}");
        }
        assert!(
            r.d.asked().iter().all(|l| l.starts_with("GET ")),
            "{:?}",
            r.d.asked()
        );
    }

    #[test]
    fn a_slow_container_does_not_hold_up_the_others_and_a_vanished_one_is_left_out() {
        let mut r = rig();
        r.c.limits.time = Duration::from_millis(600);
        r.list((1..=5).map(|n| item(n, &format!("c{n}"))).collect());
        for n in 1..=5 {
            r.inspect(n);
            r.stats(n, 1.0, 10.0, 10, 10);
        }
        r.d.route(
            &format!("/containers/{}/stats", id(2)),
            Answer::json("{}").after(Duration::from_secs(3)),
        );
        r.d.route(&format!("/containers/{}/json", id(4)), Answer::status(404));
        let began = Instant::now();
        let (status, _) = r.run(false);
        assert!(
            began.elapsed() < Duration::from_millis(1800),
            "{:?}",
            began.elapsed()
        );
        let names: Vec<&str> = status.containers.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["c1", "c2", "c3", "c5"], "c4 vanished");
        let slow = &status.containers[1];
        assert_eq!(slow.load, Load::default(), "not read: not known");
        assert!(status.containers[0].load.memory_bytes.is_some());
    }

    #[test]
    fn a_counter_that_goes_backwards_is_not_known_and_then_it_recovers() {
        let mut r = rig();
        r.list(vec![item(1, "a")]);
        r.inspect(1);
        r.stats(1, 100.0, 1000.0, 9_000_000, 9_000_000);
        r.run(false);
        r.tick(10);
        // the container restarted: its counters begin again
        r.stats(1, 1.0, 1040.0, 100, 100);
        let c = r.run(false).0.containers.remove(0);
        assert_eq!(c.load.cpu_percent, None);
        assert_eq!(c.load.disk_bytes_per_second, None);
        assert_eq!(c.load.network_bytes_per_second, None);
        assert!(c.load.memory_bytes.is_some());
        r.tick(10);
        r.stats(1, 3.0, 1080.0, 1100, 1100);
        let c = r.run(false).0.containers.remove(0);
        assert!(c.load.cpu_percent.unwrap() > 0.0);
        assert_eq!(c.load.network_bytes_per_second, Some(100.0));
    }

    #[test]
    fn the_state_tells_why_there_are_no_containers() {
        let mut r = rig();
        let socket = r.d.socket.clone();
        let state = |r: &mut Rig, located: Located| {
            let home = PathBuf::from("/h");
            r.c.cycle(Inputs {
                socket: located,
                host_cores: 4,
                home: &home,
                agents: &[],
                light: false,
            });
            let s = r.shared.lock().unwrap().status.clone().unwrap();
            assert!(s.containers.is_empty() && s.name.is_none());
            s.state
        };
        assert_eq!(
            state(&mut r, Located::NotInstalled),
            DockerState::NotInstalled
        );
        assert_eq!(state(&mut r, Located::NoAccess), DockerState::NoAccess);
        // garbage where the list should be
        r.d.route("/containers/json", Answer::json("<html>not docker</html>"));
        assert_eq!(
            state(&mut r, Located::Socket(socket.clone())),
            DockerState::NotRunning
        );
        r.d.route("/containers/json", Answer::status(500));
        assert_eq!(
            state(&mut r, Located::Socket(socket)),
            DockerState::NotRunning
        );
        // a socket file nobody listens on
        let dead = tempfile::tempdir().unwrap();
        let path = dead.path().join("x.sock");
        drop(std::os::unix::net::UnixListener::bind(&path).unwrap());
        assert_eq!(
            state(&mut r, Located::Socket(path)),
            DockerState::NotRunning
        );
    }

    #[test]
    fn counts_and_texts_are_capped_and_cleaned() {
        let mut r = rig();
        let mut items: Vec<Value> = (1..=230).map(|n| item(n, &format!("c{n:03}"))).collect();
        items[0]["Names"] = json!([format!("/{}\u{1b}[2J\n{}", "a".repeat(10), "x".repeat(500))]);
        r.list(items);
        // no inspect or stats: they are not found, so those containers vanish; give 1 answers
        for n in 1..=230 {
            r.d.route(&format!("/containers/{}/", id(n)), Answer::json("{}"));
        }
        let (status, _) = r.run(true);
        assert_eq!(status.containers.len(), MAX_CONTAINERS);
        let long = status
            .containers
            .iter()
            .find(|c| c.name.starts_with("aaaaaaaaaa"))
            .unwrap();
        assert_eq!(long.name.chars().count(), MAX_TEXT);
        assert!(!long.name.contains('\u{1b}') && !long.name.contains('\n'));
    }

    #[test]
    fn a_light_look_asks_only_for_the_list_and_the_stats() {
        let mut r = rig();
        r.list(vec![item(1, "a")]);
        r.inspect(1);
        r.stats(1, 1.0, 10.0, 1, 1);
        r.run(true);
        let asked = r.d.asked();
        assert!(
            asked.iter().all(|l| l.contains("/containers/")),
            "{asked:?}"
        );
        assert!(
            !asked
                .iter()
                .any(|l| l.contains("/json HTTP") && l.contains(&id(1))),
            "{asked:?}"
        );
        // the full look adds what changes slowly
        r.run(false);
        std::thread::sleep(Duration::from_millis(300));
        let asked = r.d.asked();
        for want in ["/version", "/info", "/system/df"] {
            assert!(
                asked.iter().any(|l| l.contains(want)),
                "{want} in {asked:?}"
            );
        }
    }

    #[test]
    fn images_and_volumes_come_from_a_background_read_that_is_not_waited_for() {
        let mut r = rig();
        r.list(vec![item(1, "a")]);
        r.inspect(1);
        r.stats(1, 1.0, 10.0, 1, 1);
        r.d.route(
            "/system/df",
            Answer::json(r#"{"LayersSize":7000,"Images":[{"Size":1}],"Volumes":[{"UsageData":{"Size":300}},{"UsageData":{"Size":-1}},{"UsageData":{"Size":50}}]}"#)
                .after(Duration::from_millis(400)),
        );
        let began = Instant::now();
        let (first, _) = r.run(false);
        assert!(
            began.elapsed() < Duration::from_millis(300),
            "{:?}",
            began.elapsed()
        );
        assert_eq!(first.images_bytes, None);
        for _ in 0..100 {
            if r.shared.lock().unwrap().disk_usage.images_bytes.is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let (second, _) = r.run(false);
        assert_eq!(
            (second.images_bytes, second.volumes_bytes),
            (Some(7000), Some(350))
        );
        // not again within ten minutes
        let reads = |r: &Rig| {
            r.d.asked()
                .iter()
                .filter(|l| l.contains("/system/df"))
                .count()
        };
        assert_eq!(reads(&r), 1);
        r.tick(601);
        r.run(false);
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(reads(&r), 2);
    }

    #[test]
    fn docker_may_say_null_where_a_list_is_expected_and_names_the_health_itself() {
        let mut r = rig();
        let mut a = item(1, "a");
        a["Ports"] = Value::Null;
        a["Mounts"] = Value::Null;
        a["Labels"] = Value::Null;
        // newer engines say it in a field of its own, the text then has no mark
        a["Status"] = json!("Up 2 minutes");
        a["Health"] = json!({"Status": "unhealthy", "FailingStreak": 4});
        let mut b = item(2, "b");
        b["Names"] = Value::Null;
        r.list(vec![a, b]);
        r.inspect(1);
        r.inspect(2);
        r.stats(1, 1.0, 10.0, 1, 1);
        r.stats(2, 1.0, 10.0, 1, 1);
        let (status, _) = r.run(false);
        assert_eq!(status.state, DockerState::Running);
        let named: Vec<(&str, ContainerHealth)> = status
            .containers
            .iter()
            .map(|c| (c.name.as_str(), c.health))
            .collect();
        // a container without a name is shown by its id
        assert_eq!(
            named,
            [
                (&id(2)[..12], ContainerHealth::None),
                ("a", ContainerHealth::Unhealthy)
            ]
        );
    }

    #[test]
    fn one_slow_or_broken_answer_does_not_say_not_running() {
        let mut r = rig();
        r.c.limits.time = Duration::from_millis(150);
        r.list(vec![item(1, "a")]);
        r.inspect(1);
        r.stats(1, 1.0, 10.0, 1, 1);
        assert_eq!(r.run(false).0.state, DockerState::Running);
        let body = Value::Array(vec![item(1, "a")]).to_string();
        for broken in [
            Answer::json(&body).after(Duration::from_millis(400)),
            Answer::status(503),
            Answer::json("<html>"),
        ] {
            r.d.route("/containers/json", broken);
            let (s, _) = r.run(true);
            assert_eq!((s.state, s.containers.len()), (DockerState::Running, 1));
        }
        // the fourth look in a row that fails is an answer
        r.d.route("/containers/json", Answer::status(500));
        assert_eq!(r.run(true).0.state, DockerState::NotRunning);
        // one that works starts the count again
        r.d.route("/containers/json", Answer::json(&body));
        assert_eq!(r.run(true).0.state, DockerState::Running);
        r.d.route("/containers/json", Answer::status(500));
        assert_eq!(r.run(true).0.state, DockerState::Running);
    }

    #[test]
    fn hung_inspects_do_not_use_up_the_time_of_the_stats() {
        let mut r = rig();
        r.c.limits.time = Duration::from_millis(400);
        r.c.budget = Duration::from_millis(1000);
        r.c.inspect_budget = Duration::from_millis(600);
        r.list((1..=60).map(|n| item(n, &format!("c{n:02}"))).collect());
        for n in 1..=60 {
            r.stats(n, 1.0, 10.0, 10, 10);
            r.d.route(
                &format!("/containers/{}/json", id(n)),
                Answer::json("{}").after(Duration::from_secs(3)),
            );
        }
        let (s, _) = r.run(false);
        assert_eq!(s.containers.len(), 60);
        let read = s
            .containers
            .iter()
            .filter(|c| c.load.memory_bytes.is_some())
            .count();
        assert_eq!(read, 60, "every container has its stats");
    }

    #[test]
    fn a_failing_disk_usage_read_is_repeated_less_and_less_often() {
        let mut r = rig();
        r.list(vec![item(1, "a")]);
        r.inspect(1);
        r.stats(1, 1.0, 10.0, 1, 1);
        r.d.route("/system/df", Answer::status(500));
        let reads = |r: &Rig| {
            r.d.asked()
                .iter()
                .filter(|l| l.contains("/system/df"))
                .count()
        };
        let mut seen = vec![];
        let mut waited = 0u64;
        // look every 30 s for an hour and note when a read was made
        for _ in 0..120 {
            r.run(false);
            std::thread::sleep(Duration::from_millis(40));
            if reads(&r) > seen.len() {
                seen.push(waited);
            }
            r.tick(30);
            waited += 30;
        }
        let gaps: Vec<u64> = seen.windows(2).map(|w| w[1] - w[0]).collect();
        assert!(gaps.len() >= 3, "{seen:?}");
        assert!(gaps.windows(2).all(|g| g[1] >= g[0]), "{gaps:?}");
        assert!(gaps[2] > gaps[0], "{gaps:?}");
        assert!(gaps.iter().all(|g| *g <= 600), "{gaps:?}");
    }
}
