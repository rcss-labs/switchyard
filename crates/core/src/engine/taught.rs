//! What an agent is told about Switchyard and the tools it has there: a few short parts, each on
//! its own condition. It is guidance; nothing is checked or limited by it.

use super::*;

/// The parts that an agent is told.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(in crate::engine) struct Taught {
    /// How to state its plan.
    pub plan: bool,
    /// How to open and list other agents.
    pub open_agents: bool,
    /// That the `yumdrake` command is signed in.
    pub yumdrake: bool,
}

/// The whole text, with the `yard` of the agent's computer; `None` when there is nothing to tell.
pub(in crate::engine) fn taught_text(parts: &Taught, yard: &str) -> Option<String> {
    let told = [
        parts.plan.then(|| super::plan::plan_text(yard)),
        parts.open_agents.then(|| open_agents_text(yard)),
        parts.yumdrake.then(|| YUMDRAKE_TEXT.to_string()),
    ];
    let told: Vec<String> = told.into_iter().flatten().collect();
    (!told.is_empty()).then(|| told.join("\n\n"))
}

fn open_agents_text(yard: &str) -> String {
    let yard = super::plan::quoted(yard);
    format!(
        "Switchyard can open other agents. `{yard} new --repo PATH --name NAME --prompt TEXT` \
         opens one in a new worktree of that repository, and `{yard} list` lists them. The new \
         agent knows only what the prompt says. Open one when the user asks for it."
    )
}

const YUMDRAKE_TEXT: &str =
    "The `yumdrake` command here is signed in to the user's Yumdrake, where \
    deploys run. Use `yumdrake` with `runs list`, `runs show`, `runs log`, `versions running`, \
    `plan` or `run`, each with `-o json`; `-h` shows the rest. Read freely, but start, cancel, \
    restore, approve or reject only when the user asks.";

impl Engine {
    /// What an agent started on `host` now would be told.
    pub(in crate::engine) async fn taught_on(&self, host: &str) -> Taught {
        let has_login = self.yumdrake_env(host).await.gap.is_none();
        self.taught(host, has_login).await
    }

    /// The same, for a launch that is being built: `has_login` says whether it got Switchyard's
    /// Yumdrake variables.
    pub(in crate::engine) async fn taught(&self, host: &str, has_login: bool) -> Taught {
        let settings = self.settings();
        // The computer is asked only when there is a login to tell of.
        let yumdrake = match self.workspace(host) {
            Ok(ws) if has_login => ws.takes_yumdrake().await,
            _ => false,
        };
        Taught {
            plan: settings.plan_reports && self.runner_keeps_plans(host),
            open_agents: settings.teach_open_agents && self.runner_opens_agents(host),
            yumdrake,
        }
    }
}
