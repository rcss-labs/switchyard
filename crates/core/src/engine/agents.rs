//! Agents that open and list agents (`agents.open`, `agents.list`), and who opened each new
//! agent. Over a host's link `agents.*` is the only way to Core's sessions, so it gives that
//! computer nothing but agents of itself.

use super::askers::Asker;
use super::*;
use crate::peer::{self, Peer};
use chrono::TimeDelta;
use switchyard_proto::process::parent;
use switchyard_proto::{
    kinds, AgentKind, CreateSession, NoticeKind, OpenAgent, OpenedBy, LOCAL_HOST,
};
use switchyard_runner::caller;

/// The version that brought the relay of these two methods.
const BROUGHT_IN: (u32, u32, u32) = (0, 1, 20);

/// The most agents of one host that are not over, when the host asks for one more.
const AGENTS_OF_A_HOST: usize = 20;
/// The most agents that one host opens in `OPENED_WITHIN`.
const OPENED_BY_A_HOST: usize = 10;
const OPENED_WITHIN: TimeDelta = TimeDelta::minutes(10);

/// The most agents that agents on Core's computer may have open, opened by agents. These are
/// constants on purpose, not a setting: an agent runs as the owner and could change a setting.
/// The owner's own agents are never counted here.
const OPEN_BY_AGENTS_HERE: usize = 20;
/// The most agents that agents on Core's computer open in `OPENED_WITHIN`.
const OPENED_BY_AGENTS_HERE: usize = 10;

const NO_OPENCODE_FOR_AGENTS: &str = "An agent cannot open an OpenCode agent. Name another \
     one with --agent, or ask the owner to open it in Switchyard.";

/// The times at which one host had agents opened.
type Opened = Arc<tokio::sync::Mutex<Vec<DateTime<Utc>>>>;

/// When each host had agents opened. A host's lock is held from the count to the new session, so
/// that calls that come together cannot pass together.
#[derive(Default)]
pub(super) struct Openings(Mutex<HashMap<String, Opened>>);

impl Openings {
    pub(super) fn of(&self, host: &str) -> Opened {
        let mut hosts = self.0.lock().unwrap();
        hosts.entry(host.to_string()).or_default().clone()
    }
}

/// Whether an agent was opened by an agent on Core's computer.
fn opened_here_by_agent(session: &Session) -> bool {
    session
        .opened_by
        .as_ref()
        .is_some_and(|by| by.agent.is_some() && by.host == LOCAL_HOST)
}

/// What a host cannot ask for: all but the agent's own computer is Core's.
fn kept_to_host(session: &CreateSession, host: &str) -> Result<(), RpcError> {
    if session.host.as_ref().is_some_and(|named| named != host) {
        return Err(invalid("from a host, agents are opened on that host only"));
    }
    // Attachments and bundles are files of Core's computer.
    if session.source_item_id.is_some()
        || !session.attachments.is_empty()
        || !session.bundles.is_empty()
    {
        return Err(invalid(
            "an inbox item, attachments and bundles cannot be named from a host",
        ));
    }
    Ok(())
}

impl Engine {
    /// Whether the Runner of a computer relays `agents.*`.
    pub(in crate::engine) fn runner_opens_agents(&self, host: &str) -> bool {
        self.runner_is_new_enough(host, BROUGHT_IN)
    }

    /// The session that asks. Over a host's link it must be running, as for its credentials
    /// (`creds.*`), or a session that is over would get them back through a new agent. The
    /// dispatcher has checked that it is on that host.
    fn opener(&self, scope: &Scope, id: &str) -> Result<Session, RpcError> {
        let opener = self.session(id)?;
        if matches!(scope, Scope::Host(_)) && !super::runs::is_live(opener.state) {
            return Err(conflict("the agent that asks is not running"));
        }
        Ok(opener)
    }

    pub(super) async fn agents_open(&self, scope: &Scope, asked: OpenAgent) -> ApiResult {
        let OpenAgent {
            mut opener,
            mut session,
        } = asked;
        // What a process of an agent asks for, that agent asks for, whatever the call names.
        if *scope == Scope::Local {
            match self.asker() {
                Asker::Below(below) => opener = below,
                _ => {
                    // A shell of the owner may keep the id of an agent that is over: that is an
                    // ordinary opening of the owner, on the computer that agent was on.
                    let finished = self
                        .session(&opener)
                        .ok()
                        .filter(|s| !super::runs::is_live(s.state));
                    if let Some(finished) = finished {
                        session.host.get_or_insert_with(|| finished.host.clone());
                        return self.create_for_caller(scope, session, None).await;
                    }
                }
            }
        }
        let opener = self.opener(scope, &opener)?;
        self.open_for_agent(scope, &opener, session, None).await
    }

    /// A new agent asked for with `sessions.create` or `search.continue`: by an agent when a
    /// process of one asks, else by the owner in an app, else by some other program.
    pub(super) async fn create_for_caller(
        &self,
        scope: &Scope,
        session: CreateSession,
        resume: Option<String>,
    ) -> ApiResult {
        // No number stands for a process that the kernel cannot name, as one in a container.
        let pid = match peer::current() {
            Peer::Process(pid) if pid != 0 => Some(pid),
            _ => None,
        };
        // Every app subscribes to events; an app of an older version does not register.
        let of_an_app =
            pid.is_some_and(|pid| self.is_an_app(pid) || self.bus.has_subscriber_of(pid));
        let opened_by = match self.asker() {
            // Also when it registered as an app.
            Asker::Below(id) => {
                let opener = self.opener(scope, &id)?;
                return self.open_for_agent(scope, &opener, session, resume).await;
            }
            Asker::Inside => None,
            // Its parents are gone with it, so nothing says any more whose process it was.
            Asker::Unreadable if pid.is_some_and(|pid| parent(pid).is_none()) => {
                return Err(conflict("The program that asked for this agent has ended."));
            }
            _ if of_an_app => None,
            Asker::Outside | Asker::Run(_) | Asker::Unreadable => Some(OpenedBy {
                agent: None,
                host: LOCAL_HOST.to_string(),
            }),
        };
        self.sessions_create_resuming(session, resume, opened_by)
            .await
    }

    /// Opens what the agent `opener` asked for, by the same rules however it asked.
    async fn open_for_agent(
        &self,
        scope: &Scope,
        opener: &Session,
        mut session: CreateSession,
        resume: Option<String>,
    ) -> ApiResult {
        let asked_from = match scope {
            Scope::Host(host) => {
                kept_to_host(&session, host)?;
                session.host = Some(host.clone());
                host.clone()
            }
            Scope::Local => {
                session.host.get_or_insert_with(|| opener.host.clone());
                LOCAL_HOST.to_string()
            }
        };
        let kind = self.kind_to_start(&session)?;
        if kind == AgentKind::Opencode {
            return Err(conflict(NO_OPENCODE_FOR_AGENTS));
        }
        // What was checked is what starts, also if a default changes meanwhile.
        session.agent = Some(kind);
        let opened_by = Some(OpenedBy {
            agent: Some(opener.name.clone()),
            host: asked_from,
        });
        let answer = match scope {
            Scope::Host(host) => {
                self.open_for_host(scope, host, &opener.id, session, resume, opened_by)
                    .await?
            }
            Scope::Local => {
                self.open_for_agents_here(session, resume, opened_by)
                    .await?
            }
        };
        let opened: Session = serde_json::from_value(answer.clone()).map_err(internal)?;
        self.notice(
            NoticeKind::AgentOpened,
            &opened,
            "Opened by an agent",
            &format!(
                "{} opened the {} agent {}",
                opener.name,
                kinds::of(opened.agent).name,
                opened.name
            ),
        );
        Ok(answer)
    }

    /// Whether a retry asked for by a process below an agent's run counts toward the agents of
    /// this computer: an agent that agents opened here is retried by one of them.
    pub(super) fn counts_toward_agents_here(&self, session: &Session) -> bool {
        matches!(self.asker(), Asker::Below(_)) && opened_here_by_agent(session)
    }

    /// Refuses when agents on this computer already have their 20 open agents that they opened.
    /// The caller holds the lock of `Openings` for this computer.
    pub(super) fn check_room_for_agents_here(&self) -> Result<(), RpcError> {
        let sessions = self.store.list_sessions().map_err(store_err)?;
        let open = sessions
            .iter()
            .filter(|s| !is_over(s.state) && opened_here_by_agent(s))
            .count();
        if open >= OPEN_BY_AGENTS_HERE {
            return Err(conflict(format!(
                "Agents on this computer already have {OPEN_BY_AGENTS_HERE} open agents that \
                 they opened. Go on with those, or ask the owner to open one in Switchyard."
            )));
        }
        Ok(())
    }

    /// A new agent that an agent on Core's computer asked for, within what such agents may have.
    /// The lock is held from the count to the new session, so calls that come together cannot
    /// pass together. A refused call is not counted.
    async fn open_for_agents_here(
        &self,
        session: CreateSession,
        resume: Option<String>,
        opened_by: Option<OpenedBy>,
    ) -> ApiResult {
        let openings = self.openings.of(LOCAL_HOST);
        let mut opened = openings.lock().await;
        // The caller has given up while it waited: it must not get an agent it will not see.
        if caller::is_gone() {
            return Err(conflict("the caller went away before the agent was opened"));
        }
        self.check_room_for_agents_here()?;
        let now = self.now();
        opened.retain(|at| now - *at < OPENED_WITHIN);
        if opened.len() >= OPENED_BY_AGENTS_HERE {
            return Err(conflict(format!(
                "Agents on this computer opened {OPENED_BY_AGENTS_HERE} agents in the last {} \
                 minutes. Go on without a new one, or ask the owner to open it in Switchyard.",
                OPENED_WITHIN.num_minutes()
            )));
        }
        let answer = self
            .sessions_create_resuming(session, resume, opened_by)
            .await?;
        opened.push(now);
        Ok(answer)
    }

    /// A new agent asked for over a host's link, within what one host may have.
    async fn open_for_host(
        &self,
        scope: &Scope,
        host: &str,
        opener: &str,
        session: CreateSession,
        resume: Option<String>,
        opened_by: Option<OpenedBy>,
    ) -> ApiResult {
        let openings = self.openings.of(host);
        let mut opened = openings.lock().await;
        // It may have ended while others of its host were being opened.
        self.opener(scope, opener)?;
        let sessions = self.store.list_sessions().map_err(store_err)?;
        let not_over = |s: &&Session| s.host == host && !is_over(s.state);
        if sessions.iter().filter(not_over).count() >= AGENTS_OF_A_HOST {
            return Err(conflict(format!(
                "this host already has {AGENTS_OF_A_HOST} agents"
            )));
        }
        let now = self.now();
        opened.retain(|at| now - *at < OPENED_WITHIN);
        if opened.len() >= OPENED_BY_A_HOST {
            return Err(conflict(format!(
                "{OPENED_BY_A_HOST} agents were opened from this host in the last {} minutes; \
                 try again later",
                OPENED_WITHIN.num_minutes()
            )));
        }
        let answer = self
            .sessions_create_resuming(session, resume, opened_by)
            .await?;
        opened.push(now);
        Ok(answer)
    }

    pub(super) fn agents_list(&self, scope: &Scope, opener: &str) -> ApiResult {
        self.opener(scope, opener)?;
        match scope {
            Scope::Host(host) => self.sessions_list(Some(host)),
            Scope::Local => self.sessions_list(None),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    use std::time::Duration;
    use switchyard_runner::server::{NotIntegrated, Runner, RunnerConfig};

    struct NoCommands;
    impl switchyard_secrets::CommandRunner for NoCommands {
        fn run(
            &self,
            _: &switchyard_secrets::CommandSpec,
        ) -> std::io::Result<switchyard_secrets::CommandOutput> {
            Err(std::io::ErrorKind::Unsupported.into())
        }
    }

    #[tokio::test]
    async fn an_opener_that_ends_while_its_host_is_waited_for_opens_nothing() {
        let dir = private_tempdir();
        let engine = engine_in(dir.path());
        let mut opener: Session = serde_json::from_value(json!({
            "id": "opener", "name": "first", "agent": "claude", "host": "box",
            "workspace_kind": "scratch", "path": "/tmp/x", "tmux_target": "",
            "state": "running", "created_at": "2026-01-02T03:04:05Z"
        }))
        .unwrap();
        engine.store.upsert_session(&opener).unwrap();
        let openings = engine.openings.of("box");
        let held = openings.lock().await;
        let asking = engine.clone();
        let asked = tokio::spawn(async move {
            let session = serde_json::from_value(json!({"workspace": {"kind": "scratch"}}));
            let asked = OpenAgent {
                opener: "opener".into(),
                session: session.unwrap(),
            };
            asking.agents_open(&Scope::Host("box".into()), asked).await
        });
        // It has passed the first check and waits for the host.
        tokio::task::yield_now().await;
        opener.state = switchyard_proto::SessionState::Done;
        engine.store.upsert_session(&opener).unwrap();
        drop(held);
        let refused = asked.await.unwrap().unwrap_err();
        assert_eq!(refused.message, "the agent that asks is not running");
        assert_eq!(engine.store.list_sessions().unwrap().len(), 1);
    }

    fn private_tempdir() -> tempfile::TempDir {
        let dir = tempfile::Builder::new()
            .prefix("sc")
            .tempdir_in("/tmp")
            .unwrap();
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        dir
    }

    fn engine_in(dir: &std::path::Path) -> Arc<Engine> {
        let mut cfg = CoreConfig::from_env().unwrap();
        cfg.home = dir.to_path_buf();
        cfg.data_dir = dir.to_path_buf();
        let store = Store::open(dir.join("db")).unwrap();
        let http = switchyard_intake::FakeHttp::new(|_| {
            switchyard_intake::HttpResponse::json(200, &json!({}))
        });
        Engine::new(
            cfg,
            Arc::new(store),
            Arc::new(Broker::new(Arc::new(NoCommands))),
            Arc::new(http),
            EventBus::new(),
        )
    }

    #[tokio::test]
    async fn a_caller_whose_process_is_unknown_is_served_as_the_owner() {
        let dir = private_tempdir();
        let engine = engine_in(dir.path());
        let session = serde_json::from_value(json!({"workspace": {"kind": "scratch"}})).unwrap();
        let answer = peer::serve(None, engine.create_for_caller(&Scope::Local, session, None))
            .await
            .unwrap();
        let opened: Session = serde_json::from_value(answer).unwrap();
        assert_eq!(
            opened.opened_by,
            Some(OpenedBy {
                agent: None,
                host: LOCAL_HOST.into()
            })
        );
    }

    #[tokio::test]
    async fn a_runner_opens_agents_from_the_version_that_relays_them() {
        let dir = private_tempdir();
        let engine = engine_in(dir.path());
        let bus = engine.bus.clone();
        let dispatcher = crate::dispatch::Dispatcher::new(engine.clone(), bus, "test".into());
        let links = Arc::new(HostLinks::new(
            Arc::new(dispatcher),
            Default::default(),
            Default::default(),
        ));
        engine.set_links(links.clone());
        let mut running = Vec::new();
        for (name, version) in [("old", "0.1.18"), ("new", "0.1.20")] {
            let run_dir = dir.path().join(name);
            std::fs::create_dir(&run_dir).unwrap();
            std::fs::set_permissions(&run_dir, std::fs::Permissions::from_mode(0o700)).unwrap();
            let mut config = RunnerConfig::in_dir(&run_dir);
            config.version = version.into();
            let runner = Runner::bind(config, Arc::new(NotIntegrated)).unwrap();
            let (stop, stopped) = watch::channel(false);
            tokio::spawn(runner.run(stopped));
            running.push(stop);
            let link = switchyard_runner::ssh::UnixConnector {
                path: run_dir.join("control.sock"),
            };
            links
                .add_with_connector(name, "u@box", Arc::new(link))
                .unwrap();
        }
        for _ in 0..400 {
            if links.hosts().iter().all(|h| h.daemon_version.is_some()) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }

        assert!(engine.runner_opens_agents(switchyard_proto::LOCAL_HOST));
        assert!(engine.runner_opens_agents("new"));
        assert!(!engine.runner_opens_agents("old"));
        assert!(!engine.runner_opens_agents("nowhere"));
    }
}
