//! The tools an agent finds, beside those of the owner's terminal (`sessions.toolbox`). The
//! versions are asked when somebody looks, never by itself.

use super::*;
use std::time::{Duration, Instant};
use switchyard_proto::{
    RefreshPath, SessionToolbox, Toolbox, ToolboxState, VariableRow, LOCAL_HOST,
};
use switchyard_runner::ask::{Ask, Question};
use switchyard_runner::programs::{YUMDRAKE_PAIR, YUMDRAKE_VARIABLES};

/// How long an answer stays good.
const KEPT: Duration = Duration::from_secs(600);

/// How long another computer is waited for before it is said not to answer.
const ANSWER_LIMIT: Duration = Duration::from_millis(11_500);

fn not_connected(host: &str, why: &str) -> String {
    format!("{host} is not connected ({why}); this is what was last read.")
}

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
        let (engine, of) = (self.arc(), session.clone());
        let mut asked = tokio::spawn(async move { engine.ask_toolbox(&of).await });
        let answer = match session.host == LOCAL_HOST {
            // Here every question has its own limit.
            true => (&mut asked).await,
            false => match tokio::time::timeout(ANSWER_LIMIT, &mut asked).await {
                Ok(answer) => answer,
                Err(_) => {
                    let why = format!(
                        "{} did not answer in time; this is what was last read.",
                        session.host
                    );
                    self.keep_toolbox(&session.id, Err(why));
                    // An answer that comes later is still the newest one.
                    (&mut asked).await
                }
            },
        };
        let answer = answer.unwrap_or_else(|e| Err(e.to_string()));
        self.keep_toolbox(&session.id, answer);
    }

    fn keep_toolbox(&self, session_id: &str, answer: Result<Toolbox, String>) {
        let last = self
            .toolboxes
            .lock()
            .get(session_id)
            .map(|looked| looked.toolbox.clone())
            .unwrap_or_default();
        // What was last read stays, with its time.
        let toolbox = answer.unwrap_or_else(|why| Toolbox {
            state: ToolboxState::NotKnown,
            notes: vec![why],
            ..last
        });
        self.toolboxes.lock().insert(
            session_id.to_string(),
            Looked {
                toolbox,
                at: Some(Instant::now()),
                reading: false,
            },
        );
        self.bus.publish(&Event::ToolboxChanged {
            session_id: session_id.to_string(),
        });
    }

    async fn ask_toolbox(&self, session: &Session) -> Result<Toolbox, String> {
        let ws = self.workspace(&session.host).map_err(|e| {
            match e.code == error_code::CONNECTOR_UNREACHABLE {
                true => not_connected(&session.host, &e.message),
                false => e.message,
            }
        })?;
        let env = self.agent_environment(session, &ws).await?;
        let pair = env.env.added.contains_key(YUMDRAKE_PAIR);
        let env_sources = env.sources.clone();
        let ask = Ask {
            cwd: session.path.clone(),
            env: env.env,
            question: Question::Toolbox {
                extra: self.settings().toolbox_names,
                sources: env.sources,
            },
        };
        let answer = ws
            .ask(ask)
            .await
            .map_err(|e| match session.host == LOCAL_HOST {
                true => e.0,
                false => not_connected(&session.host, &e.0),
            })?;
        match answer {
            Some(answer) => {
                let mut toolbox: Toolbox =
                    serde_json::from_value(answer).map_err(|e| e.to_string())?;
                if env.now {
                    let note = "Switchyard was restarted: this is what a start would get now.";
                    toolbox.notes.push(note.into());
                }
                // The Runner there was given no values: a row of the pair is its shell's, and
                // then Switchyard adds neither.
                let theirs = pair
                    && toolbox
                        .variables
                        .iter()
                        .any(|v| YUMDRAKE_VARIABLES.contains(&v.name.as_str()));
                for name in env.unread {
                    if theirs && YUMDRAKE_VARIABLES.contains(&name.as_str()) {
                        continue;
                    }
                    let source = env_sources.get(&name).cloned();
                    toolbox.variables.retain(|v| v.name != name);
                    toolbox.variables.push(VariableRow {
                        name,
                        source,
                        differs: false,
                        only_agent: false,
                    });
                }
                toolbox.variables.sort_by(|a, b| a.name.cmp(&b.name));
                Ok(toolbox)
            }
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
