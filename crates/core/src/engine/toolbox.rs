//! The tools an agent finds, beside those of the owner's terminal (`sessions.toolbox`). The
//! versions are asked when somebody looks, never by itself.

use super::*;
use std::time::{Duration, Instant};
use switchyard_proto::{RefreshPath, SessionToolbox, Toolbox, ToolboxState, LOCAL_HOST};
use switchyard_runner::ask::{Ask, Question};

/// How long an answer stays good.
const KEPT: Duration = Duration::from_secs(600);

#[derive(Default)]
pub(crate) struct Toolboxes(Mutex<HashMap<String, Looked>>);

#[derive(Clone, Default)]
struct Looked {
    toolbox: Toolbox,
    at: Option<Instant>,
    reading: bool,
}

impl Toolboxes {
    pub(super) fn forget(&self, session_id: &str) {
        self.lock().remove(session_id);
    }

    /// Everything is read again at the next look.
    fn all_old(&self) {
        for looked in self.lock().values_mut() {
            looked.at = None;
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, Looked>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl Engine {
    /// Answers at once with what is kept; `toolbox_changed` follows a read.
    pub(crate) fn sessions_toolbox(&self, p: SessionToolbox) -> ApiResult {
        let session = self.session(&p.id)?;
        let mut all = self.toolboxes.lock();
        let looked = all.entry(p.id.clone()).or_default();
        let fresh = looked.at.is_some_and(|at| at.elapsed() < KEPT);
        // Of an agent that ended, the last answer is shown until the owner asks again.
        let ended = !super::runs::is_live(session.state) && looked.toolbox.read_at.is_some();
        if !looked.reading && (p.refresh || !fresh && !ended) {
            looked.reading = true;
            let engine = self.arc();
            tokio::spawn(async move { engine.read_toolbox(&session).await });
        }
        let mut answer = looked.toolbox.clone();
        if looked.reading {
            answer.state = ToolboxState::Reading;
        }
        to_value(&answer)
    }

    async fn read_toolbox(&self, session: &Session) {
        let toolbox = self
            .ask_toolbox(session)
            .await
            .unwrap_or_else(|why| Toolbox {
                state: ToolboxState::NotKnown,
                notes: vec![why],
                ..Default::default()
            });
        self.toolboxes.lock().insert(
            session.id.clone(),
            Looked {
                toolbox,
                at: Some(Instant::now()),
                reading: false,
            },
        );
        self.bus.publish(&Event::ToolboxChanged {
            session_id: session.id.clone(),
        });
    }

    async fn ask_toolbox(&self, session: &Session) -> Result<Toolbox, String> {
        let ws = self.workspace(&session.host).map_err(|e| e.message)?;
        let env = self.agent_environment(session, &ws).await?;
        let ask = Ask {
            cwd: session.path.clone(),
            env: env.env,
            question: Question::Toolbox {
                extra: self.settings().toolbox_names,
                sources: env.sources,
            },
        };
        match ws.ask(ask).await.map_err(|e| e.0)? {
            Some(answer) => serde_json::from_value(answer).map_err(|e| e.to_string()),
            None => Err(format!(
                "Update Switchyard on {} to see its tools.",
                session.host
            )),
        }
    }

    /// Asks the owner's shell again. A Runner asks its own at every start.
    pub(crate) async fn agents_refresh_path(&self, p: RefreshPath) -> ApiResult {
        if p.host.is_none_or(|h| h == LOCAL_HOST) {
            let programs = self.cfg.programs.clone();
            tokio::task::spawn_blocking(move || programs.refresh())
                .await
                .map_err(internal)?;
        }
        self.toolboxes.all_old();
        Ok(json!({}))
    }
}
