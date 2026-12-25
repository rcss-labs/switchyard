//! How an agent hears of the plan screen: a short text that names the command and its shape, at
//! the start of its program, or typed in when the owner asks. It says nothing about how to work,
//! and nothing is written into the tools' own folders.

use super::*;
use switchyard_proto::{PlanAsked, Step, TerminalStatus, WaitingReason};

/// What an agent is told, with the `yard` of its computer.
pub(in crate::engine) fn plan_text(yard: &str) -> String {
    let yard = quoted(yard);
    format!(
        "Switchyard, the app that runs you, has a screen that shows the plan of each agent. To \
         state yours, send it as JSON on stdin to `{yard} plan set`: \
         {{\"groups\":[{{\"id\":\"\",\"title\":\"\",\"goals\":[{{\"id\":\"\",\"title\":\"\",\
         \"steps\":[{{\"id\":\"\",\"title\":\"\",\"state\":\"todo\"}}]}}]}}]}}\n\
         state: todo, running, waiting, done, failed or skipped. A step may also have by (the \
         subagent), waiting_for, note, pull (number), tag, release. Sending it again replaces it; \
         `{yard} plan step ID STATE` changes one step. The screen is current when you call this \
         as your plan is made and when a step changes. When a step waits for the user, set \
         \"waiting_for\":\"you\"."
    )
}

/// Whether a step's `waiting_for` names the owner, in the ways an agent puts it.
pub(super) fn means_owner(whom: &str) -> bool {
    let whom = whom.to_lowercase().replace('\u{2019}', "'");
    let whom = whom.split_whitespace().collect::<Vec<_>>().join(" ");
    const ALONE: [&str; 8] = [
        "you",
        "user",
        "the user",
        "me",
        "human",
        "the human",
        "owner",
        "the owner",
    ];
    const ASKED: [&str; 9] = [
        "answer",
        "approval",
        "review",
        "decision",
        "input",
        "reply",
        "confirmation",
        "go-ahead",
        "ok",
    ];
    let theirs = ["the owner's ", "owner's ", "the user's ", "user's "];
    let of = ["your ", "user ", "the user ", "owner ", "the owner "];
    ALONE.contains(&whom.as_str())
        || theirs.iter().any(|start| whom.starts_with(start))
        || of
            .iter()
            .filter_map(|start| whom.strip_prefix(start))
            .any(|asked| ASKED.contains(&asked))
}

/// As a shell takes it.
fn quoted(path: &str) -> String {
    let plain = |c: char| c.is_ascii_alphanumeric() || "_@%+=:,./-".contains(c);
    match !path.is_empty() && path.chars().all(plain) {
        true => path.to_string(),
        false => format!("'{}'", path.replace('\'', "'\\''")),
    }
}

/// The version that brought `yard plan`.
const BROUGHT_IN: (u32, u32, u32) = (0, 1, 18);

fn version(text: &str) -> Option<(u32, u32, u32)> {
    let mut parts = text.split(['.', '-']).map(|p| p.parse().ok());
    Some((parts.next()??, parts.next()??, parts.next()??))
}

#[cfg(test)]
fn keeps_plans(runner: &str, core: &str) -> bool {
    new_enough(runner, core, BROUGHT_IN)
}

fn new_enough(runner: &str, core: &str, brought_in: (u32, u32, u32)) -> bool {
    let own = version(core).unwrap_or(brought_in);
    version(runner).is_some_and(|theirs| theirs >= own.min(brought_in))
}

impl Engine {
    /// Whether the Runner of a computer is new enough to take a plan. An older one can speak the
    /// same link protocol, so its version is asked.
    pub(in crate::engine) fn runner_keeps_plans(&self, host: &str) -> bool {
        self.runner_is_new_enough(host, BROUGHT_IN)
    }

    /// Whether the Runner of a computer has what a version brought.
    pub(in crate::engine) fn runner_is_new_enough(
        &self,
        host: &str,
        brought_in: (u32, u32, u32),
    ) -> bool {
        if host == LOCAL_HOST {
            return true;
        }
        let hosts = self.links().map(|l| l.hosts()).unwrap_or_default();
        let theirs = hosts.into_iter().find(|h| h.name == host);
        let Some(theirs) = theirs.and_then(|h| h.daemon_version) else {
            return false;
        };
        new_enough(&theirs, env!("CARGO_PKG_VERSION"), brought_in)
    }

    pub(in crate::engine) async fn plan_ask(&self, id: &str) -> ApiResult {
        let session = self.session(id)?;
        let live = matches!(
            session.terminal,
            TerminalStatus::Live | TerminalStatus::Elsewhere
        );
        if !live {
            return Err(conflict("the agent's program is not running"));
        }
        // A dialog would take the words as its answer.
        if self.questions.dialog_is_open(id)
            || session.waiting_reason == Some(WaitingReason::Terminal)
        {
            return Err(conflict("the agent asks something in its terminal"));
        }
        let yard = match session.host == LOCAL_HOST {
            true => self.cfg.yard_binary.to_string_lossy().into_owned(),
            false if !self.runner_keeps_plans(&session.host) => {
                return Err(conflict(format!(
                    "to ask this agent for its plan, update Switchyard on {}",
                    session.host
                )))
            }
            false => {
                let ws = self.workspace(&session.host)?;
                ws.yard_path().await.map_err(|e| internal(e.0))?
            }
        };
        let steps = vec![Step::Paste(plan_text(&yard)), Step::Key("enter".into())];
        to_value(&PlanAsked { steps })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_runner_from_before_the_plan_is_not_told_of_it() {
        // As shipped: the version that brings the plan is 0.1.18.
        assert!(!keeps_plans("0.1.17", "0.1.18"));
        assert!(!keeps_plans("0.1.1", "0.1.18"));
        assert!(keeps_plans("0.1.18", "0.1.18"));
        assert!(keeps_plans("0.1.18", "0.1.20"));
        // Before the version is bumped, Core's own Runner keeps plans.
        assert!(keeps_plans("0.1.17", "0.1.17"));
        assert!(!keeps_plans("what", "0.1.18"));
    }

    #[test]
    fn a_path_with_a_space_stays_one_word_for_the_shell() {
        let text = plan_text("/Applications/My Apps/yard");
        assert!(
            text.contains("`'/Applications/My Apps/yard' plan set`"),
            "{text}"
        );
        assert!(plan_text("/usr/bin/yard").contains("`/usr/bin/yard plan set`"));
    }

    #[test]
    fn the_text_says_how_to_wait_for_the_user_and_the_docs_show_it() {
        let text = plan_text("yard");
        assert!(text.contains("\"waiting_for\":\"you\""), "{text}");
        let docs = include_str!("../../../../../docs/api.md");
        assert!(docs.contains(&text), "docs/api.md does not show: {text}");
    }
}
