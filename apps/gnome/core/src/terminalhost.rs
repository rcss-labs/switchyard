//! What the app does for agents that run directly in its own terminals (docs/direct-terminal.md).
//!
//! Pure decisions, no GTK: which terminal exists for which agent, what a page shows when there is
//! no terminal to show, and what the quit question says. A Core without the `direct_terminal`
//! capability never reaches any of this: every function here answers "the old way" for it.

use crate::state::AppState;
use chrono::{DateTime, Utc};
use std::collections::HashMap;
use std::time::Duration;
use switchyard_proto::{Session, SessionState, TerminalStatus, WaitingReason};

/// `runs.stop_all` answers by itself after 10 seconds; the app does not wait longer than that.
pub const STOP_ALL_LIMIT: Duration = Duration::from_secs(10);

/// What this client holds for one agent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Local {
    /// The terminal exists and `yard run` is running in it.
    Running,
    /// The terminal exists and `yard run` has ended (stopped, taken over, or failed to start).
    Ended,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WantedAction {
    /// No terminal yet: make one, shown or not, and run `yard run` in it.
    Create,
    /// The terminal is there but its `yard run` ended: run it again in the same place.
    Respawn,
    /// A run is already going in it: one terminal per agent, nothing to do.
    Ignore,
}

/// The terminals this client holds, by agent id.
#[derive(Debug, Default)]
pub struct TerminalHost {
    held: HashMap<String, Local>,
}

impl TerminalHost {
    /// Core asked for a terminal for `id` (`terminal_wanted`). Records that one is being started.
    pub fn wanted(&mut self, id: &str) -> WantedAction {
        match self.held.insert(id.to_string(), Local::Running) {
            None => WantedAction::Create,
            Some(Local::Ended) => WantedAction::Respawn,
            Some(Local::Running) => WantedAction::Ignore,
        }
    }

    /// The owner asked to start or take over the agent by hand (a button): same bookkeeping.
    pub fn begin(&mut self, id: &str) -> WantedAction {
        self.wanted(id)
    }

    pub fn ended(&mut self, id: &str) {
        if let Some(local) = self.held.get_mut(id) {
            *local = Local::Ended;
        }
    }

    pub fn forget(&mut self, id: &str) {
        self.held.remove(id);
    }

    pub fn local(&self, id: &str) -> Option<Local> {
        self.held.get(id).copied()
    }

    pub fn count(&self) -> usize {
        self.held.len()
    }
}

/// The words of the terminal's states, the macOS app's letter for letter (`DirectWording` in
/// apps/macos/Sources/SwitchyardKit/DirectPaneState.swift; a test compares them with that file).
pub mod wording {
    pub const STARTING: &str = "Starting…";
    pub const WAITING: &str = "Waiting to start. Other agents are starting first.";
    pub const ELSEWHERE: &str = "This agent is open in another window.";
    pub const BRING_HERE: &str = "Bring it here";
    pub const INTERRUPTED: &str =
        "This agent was stopped while it was working. A step may be half done.";
    pub const CONTINUE: &str = "Continue";
    pub const ASLEEP: &str = "Not used for 3 days.";
    pub const START: &str = "Start";
    pub const CORE_TOO_OLD: &str = "This Switchyard Core is too old to run agents in this app. Update Switchyard, then open the app again.";
    pub const NO_TERMINAL: &str = "This agent has no terminal.";
    /// Under the last screen of a terminal whose program ended. The macOS app only keeps the screen.
    pub const ENDED: &str = "This agent's terminal has ended.";
}

/// The button of a page that has no terminal to show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageAction {
    /// Run `yard run <id>` now: for an agent that is asleep, or whose terminal ended.
    Start,
    /// Run `yard run <id> --take-over`: the agent moves here.
    BringHere,
    /// `sessions.continue`: an interrupted agent goes on with its conversation.
    Continue,
}

/// What an agent's page shows in place of its terminal, or the terminal itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TerminalView {
    /// Core predates the direct terminal: there is no way to run an agent, so the page says to update.
    CoreTooOld { text: String },
    /// The workspace is still being made.
    Preparing,
    /// Our terminal: show it.
    Terminal,
    /// The program in our terminal ended: its last screen stays and the message, with Start unless
    /// the agent is over, sits below it.
    TerminalEnded { text: String, can_start: bool },
    /// A launch is on its way ("Starting…"), or has not come for a while.
    Waiting { text: String, spinner: bool },
    /// Nobody used it for days, so Core does not bring it back: selecting it shows this, Start runs it.
    Asleep { text: String },
    /// A run is live in another window or in the owner's own terminal.
    Elsewhere { text: String },
    /// Cut off in the middle of its work: Continue.
    Interrupted { text: String },
    /// Nothing runs and nothing is expected.
    NoTerminal { text: String },
}

impl TerminalView {
    /// The button under the text, with its caption.
    pub fn action(&self) -> Option<(PageAction, &'static str)> {
        match self {
            TerminalView::Asleep { .. } => Some((PageAction::Start, wording::START)),
            TerminalView::Elsewhere { .. } => Some((PageAction::BringHere, wording::BRING_HERE)),
            TerminalView::Interrupted { .. } => Some((PageAction::Continue, wording::CONTINUE)),
            TerminalView::TerminalEnded {
                can_start: true, ..
            } => Some((PageAction::Start, wording::START)),
            _ => None,
        }
    }
}

/// Whether the banner above the tabs offers Continue: always, unless the terminal tab shows the page
/// with the same button. `pane` is what the terminal tab shows now, None on another tab.
pub fn banner_offers_continue(pane: Option<&TerminalView>) -> bool {
    !matches!(pane, Some(TerminalView::Interrupted { .. }))
}

/// What the page of `session` shows, given what this client holds for it.
/// After this long without a launch the page stops saying "Starting" and says why it waits.
pub const WAITING_LONG: Duration = Duration::from_secs(10);

/// `waited` is how long the agent has been waiting for its terminal to start. The order is the
/// macOS app's (`DirectPaneState.of`).
pub fn terminal_view(
    state: &AppState,
    session: &Session,
    local: Option<Local>,
    waited: Duration,
) -> TerminalView {
    if !state.direct_terminal() {
        return TerminalView::CoreTooOld {
            text: wording::CORE_TOO_OLD.into(),
        };
    }
    if session.state == SessionState::Preparing {
        return TerminalView::Preparing;
    }
    let over = matches!(
        session.state,
        SessionState::Done | SessionState::Failed | SessionState::Review
    );
    // Our run is going: this is the one place the agent can be seen.
    if local == Some(Local::Running) {
        return TerminalView::Terminal;
    }
    if session.waiting_reason == Some(WaitingReason::Interrupted) {
        return TerminalView::Interrupted {
            text: wording::INTERRUPTED.into(),
        };
    }
    if matches!(
        session.terminal,
        TerminalStatus::Live | TerminalStatus::Elsewhere
    ) {
        return TerminalView::Elsewhere {
            text: wording::ELSEWHERE.into(),
        };
    }
    if session.terminal == TerminalStatus::None
        && unused_for_days(session, Utc::now())
        && matches!(
            session.state,
            SessionState::Running | SessionState::WaitingOnMe
        )
    {
        return TerminalView::Asleep {
            text: wording::ASLEEP.into(),
        };
    }
    if local == Some(Local::Ended) {
        return TerminalView::TerminalEnded {
            text: wording::ENDED.into(),
            can_start: !over,
        };
    }
    let working = matches!(
        session.state,
        SessionState::Preparing | SessionState::Running
    );
    if session.terminal == TerminalStatus::Wanted || working {
        return waiting(waited);
    }
    TerminalView::NoTerminal {
        text: wording::NO_TERMINAL.into(),
    }
}

fn waiting(waited: Duration) -> TerminalView {
    if waited < WAITING_LONG {
        TerminalView::Waiting {
            text: wording::STARTING.into(),
            spinner: true,
        }
    } else {
        TerminalView::Waiting {
            text: wording::WAITING.into(),
            spinner: false,
        }
    }
}

/// Core does not bring back an agent that nobody used for three days: the owner starts it.
fn unused_for_days(session: &Session, now: DateTime<Utc>) -> bool {
    let used = session
        .last_event_at
        .unwrap_or(session.created_at)
        .max(session.created_at);
    now - used > chrono::Duration::days(3)
}

/// The argv of the terminal's process: Core's `sessions.attach_command` answer, with `--take-over`
/// when the agent is to move here from another place.
pub fn run_argv(attach: &[String], take_over: bool) -> Vec<String> {
    let mut argv = attach.to_vec();
    if take_over && !argv.iter().any(|a| a == "--take-over") {
        argv.push("--take-over".into());
    }
    argv
}

// ----- the window -----

/// What closing the window does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseAction {
    /// Hide it and keep the app (and its terminals, and so the agents) running. Quitting is a
    /// separate act with its own question.
    Hide,
    /// As before: the window closing is the end of the app unless a tray keeps it.
    AsBefore,
}

pub fn close_action(state: &AppState) -> CloseAction {
    if state.direct_terminal() {
        CloseAction::Hide
    } else {
        CloseAction::AsBefore
    }
}

// ----- quitting -----

/// Why the app is stopping its agents.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuitReason {
    Quit,
    /// The app is replaced by an update and starts again.
    Update,
}

impl QuitReason {
    /// The `reason` of `runs.stop_all`.
    pub fn wire(self) -> &'static str {
        match self {
            QuitReason::Quit => "app_quit",
            QuitReason::Update => "update",
        }
    }
}

/// The question asked before agents are stopped. Two buttons only: Quit and Cancel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuitDialog {
    pub heading: String,
    pub body: String,
    pub quit_label: &'static str,
    pub cancel_label: &'static str,
    /// Names of the working agents, in the order shown.
    pub names: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuitAnswer {
    Quit,
    Cancel,
}

impl QuitAnswer {
    /// Only an explicit "quit" quits. Escape, a click outside, the window closing and a dialog that
    /// goes away by itself all arrive as something else and count as Cancel.
    pub fn from_response(response: &str) -> QuitAnswer {
        if response == "quit" {
            QuitAnswer::Quit
        } else {
            QuitAnswer::Cancel
        }
    }
}

/// The agents that stopping interrupts: running or preparing.
pub fn working_agents(state: &AppState) -> Vec<&Session> {
    let mut working: Vec<&Session> = state
        .agents
        .values()
        .filter(|s| matches!(s.state, SessionState::Running | SessionState::Preparing))
        .collect();
    working.sort_by_key(|s| (s.name.to_lowercase(), s.id.clone()));
    working
}

/// How many names the question lists before it says "and N more".
const NAMES_SHOWN: usize = 5;

/// The question to ask before quitting, or None when nothing would be lost. `shells`: the plain
/// terminals that are open, which quitting closes.
pub fn quit_dialog(state: &AppState, reason: QuitReason, shells: usize) -> Option<QuitDialog> {
    let terminals = shells_words(reason, shells);
    let untold = untold_words(state);
    match stops_agents(state, reason, terminals.as_deref()) {
        Some(mut dialog) => {
            if let Some(untold) = untold {
                dialog.body.push_str(&format!("\n\n{untold}"));
            }
            Some(dialog)
        }
        None => {
            let body: Vec<String> = [terminals, untold].into_iter().flatten().collect();
            (!body.is_empty()).then(|| question_without_names(reason, body.join("\n\n")))
        }
    }
}

/// The question about the open plain terminals alone: when Core is away, no agent is asked about.
pub fn shells_dialog(reason: QuitReason, shells: usize) -> Option<QuitDialog> {
    shells_words(reason, shells).map(|body| question_without_names(reason, body))
}

fn question_without_names(reason: QuitReason, body: String) -> QuitDialog {
    QuitDialog {
        heading: match reason {
            QuitReason::Quit => "Quit Switchyard?".into(),
            QuitReason::Update => "Update now?".into(),
        },
        body,
        quit_label: match reason {
            QuitReason::Quit => "Quit",
            QuitReason::Update => "Update",
        },
        cancel_label: "Cancel",
        names: vec![],
    }
}

fn shells_words(reason: QuitReason, shells: usize) -> Option<String> {
    let does = match reason {
        QuitReason::Quit => "Quitting ends",
        QuitReason::Update => "Updating ends",
    };
    match shells {
        0 => None,
        1 => Some(format!("1 terminal is open. {does} what runs in it.")),
        n => Some(format!("{n} terminals are open. {does} what runs in them.")),
    }
}

/// The bundles whose agents have not heard of them: after a quit nobody tells them.
fn untold_words(state: &AppState) -> Option<String> {
    let lines: Vec<String> = state
        .insight
        .untold()
        .iter()
        .map(|(session, bundle)| {
            let agent = state.agents.get(session).map(|s| s.name.as_str());
            format!(
                "\u{201c}{}\u{201d} was not told of the bundle {}.",
                crate::copies::visible(agent.unwrap_or("An agent")),
                crate::copies::visible(bundle)
            )
        })
        .collect();
    (!lines.is_empty()).then(|| {
        format!(
            "{}\nThe card of a bundle offers \u{201c}Tell the agent\u{201d}.",
            lines.join("\n")
        )
    })
}

fn stops_agents(
    state: &AppState,
    reason: QuitReason,
    terminals: Option<&str>,
) -> Option<QuitDialog> {
    if !state.direct_terminal() {
        return None;
    }
    let working = working_agents(state);
    if working.is_empty() {
        return None;
    }
    let count = working.len();
    let names: Vec<String> = working.iter().map(|s| s.name.clone()).collect();
    let (first, stops) = match reason {
        QuitReason::Quit => ("Quitting", "stops"),
        QuitReason::Update => ("Updating", "stops"),
    };
    let head = if count == 1 {
        format!(
            "\u{201c}{}\u{201d} is working. {first} {stops} it.",
            names[0]
        )
    } else {
        format!("{count} agents are working. {first} {stops} them.")
    };
    let mut body = head;
    if count > 1 {
        let mut listed = names
            .iter()
            .take(NAMES_SHOWN)
            .cloned()
            .collect::<Vec<_>>()
            .join(", ");
        if names.len() > NAMES_SHOWN {
            listed.push_str(&format!(" and {} more", names.len() - NAMES_SHOWN));
        }
        body.push_str(&format!("\n\n{listed}"));
    }
    if let Some(terminals) = terminals {
        body.push_str(&format!("\n\n{terminals}"));
    }
    body.push_str(
        "\n\nWhen you open Switchyard again, they come back with their conversation. Press Continue to let them go on.",
    );
    Some(QuitDialog {
        heading: match reason {
            QuitReason::Quit => "Quit Switchyard?".into(),
            QuitReason::Update => "Update now?".into(),
        },
        body,
        quit_label: match reason {
            QuitReason::Quit => "Quit",
            QuitReason::Update => "Update",
        },
        cancel_label: "Cancel",
        names,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::Connection;
    use crate::testing::sample_data;
    use std::time::Duration;
    use switchyard_proto::WaitingReason;

    fn direct_state(sessions: Vec<Session>) -> AppState {
        let mut state = AppState {
            connection: Connection::Connected {
                version: "0.1.2".into(),
            },
            capabilities: vec!["direct_terminal".into()],
            ..AppState::default()
        };
        state.set_agents(sessions);
        state
    }

    fn agent(name: &str, state: SessionState, terminal: TerminalStatus) -> Session {
        let mut s = sample_data().sessions.remove(0);
        s.id = format!("id-{name}");
        s.name = name.into();
        s.state = state;
        s.waiting_reason = None;
        s.terminal = terminal;
        s
    }

    #[test]
    fn terminal_wanted_creates_one_terminal_per_session() {
        let mut host = TerminalHost::default();
        assert_eq!(host.wanted("a"), WantedAction::Create);
        // Core asking again while the run goes on (a second event, a re-list) makes no second terminal.
        assert_eq!(host.wanted("a"), WantedAction::Ignore);
        assert_eq!(host.wanted("b"), WantedAction::Create);
        assert_eq!(host.count(), 2);
        // Once its run ended, the same place is used again instead of another terminal.
        host.ended("a");
        assert_eq!(host.local("a"), Some(Local::Ended));
        assert_eq!(host.wanted("a"), WantedAction::Respawn);
        assert_eq!(host.local("a"), Some(Local::Running));
        assert_eq!(host.count(), 2);
    }

    #[test]
    fn a_terminal_that_is_dropped_can_be_created_again() {
        let mut host = TerminalHost::default();
        host.wanted("a");
        host.forget("a");
        assert_eq!(host.wanted("a"), WantedAction::Create);
    }

    #[test]
    fn elsewhere_offers_take_over() {
        let s = agent("x", SessionState::Running, TerminalStatus::Elsewhere);
        let state = direct_state(vec![s.clone()]);
        let view = terminal_view(&state, &s, None, Duration::ZERO);
        assert_eq!(
            view,
            TerminalView::Elsewhere {
                text: "This agent is open in another window.".into()
            }
        );
        assert_eq!(
            view.action(),
            Some((PageAction::BringHere, "Bring it here"))
        );
        // A run live in a terminal of another registered window says the same.
        let live = agent("y", SessionState::Running, TerminalStatus::Live);
        assert_eq!(terminal_view(&state, &live, None, Duration::ZERO), view);
        // The same agent in our own terminal is just the terminal.
        assert_eq!(
            terminal_view(&state, &live, Some(Local::Running), Duration::ZERO),
            TerminalView::Terminal
        );
        // Taken away from us: our run ended and Core says it lives elsewhere.
        assert_eq!(
            terminal_view(&state, &live, Some(Local::Ended), Duration::ZERO),
            view
        );
    }

    #[test]
    fn take_over_is_the_attach_command_with_one_flag() {
        let attach = vec!["/opt/yard".to_string(), "run".into(), "ag-1".into()];
        assert_eq!(run_argv(&attach, false), attach);
        assert_eq!(
            run_argv(&attach, true),
            vec!["/opt/yard", "run", "ag-1", "--take-over"]
        );
        // Not added twice.
        assert_eq!(run_argv(&run_argv(&attach, true), true).len(), 4);
    }

    #[test]
    fn a_start_that_waits_says_so_and_has_no_button() {
        let s = agent("w", SessionState::Running, TerminalStatus::Wanted);
        let state = direct_state(vec![s.clone()]);
        // At first the launch is on its way: a spinner and "Starting…".
        assert_eq!(
            terminal_view(&state, &s, None, Duration::from_secs(2)),
            TerminalView::Waiting {
                text: "Starting…".into(),
                spinner: true
            }
        );
        // After 10 seconds it says why it waits. Like the macOS app it offers nothing to press.
        let view = terminal_view(&state, &s, None, WAITING_LONG);
        assert_eq!(
            view,
            TerminalView::Waiting {
                text: "Waiting to start. Other agents are starting first.".into(),
                spinner: false
            }
        );
        assert_eq!(view.action(), None);
        // A terminal that is already running is shown, whatever else Core says meanwhile.
        assert_eq!(
            terminal_view(&state, &s, Some(Local::Running), Duration::ZERO),
            TerminalView::Terminal
        );
    }

    #[test]
    fn an_agent_not_used_for_three_days_shows_start() {
        let mut s = agent("z", SessionState::WaitingOnMe, TerminalStatus::None);
        s.created_at = Utc::now() - chrono::Duration::days(9);
        s.last_event_at = Some(Utc::now() - chrono::Duration::hours(73));
        let state = direct_state(vec![s.clone()]);
        let view = terminal_view(&state, &s, None, Duration::ZERO);
        assert_eq!(
            view,
            TerminalView::Asleep {
                text: "Not used for 3 days.".into()
            }
        );
        assert_eq!(view.action(), Some((PageAction::Start, "Start")));
    }

    /// The agent is waiting for the owner and nothing is expected to start it: the macOS app says
    /// there is no terminal and offers nothing, and so does this one.
    #[test]
    fn an_agent_used_lately_with_no_run_has_no_terminal_and_is_not_called_asleep() {
        let mut s = agent("n", SessionState::WaitingOnMe, TerminalStatus::None);
        s.created_at = Utc::now() - chrono::Duration::days(9);
        s.last_event_at = Some(Utc::now() - chrono::Duration::hours(71));
        let state = direct_state(vec![s.clone()]);
        let view = terminal_view(&state, &s, None, WAITING_LONG);
        assert_eq!(
            view,
            TerminalView::NoTerminal {
                text: "This agent has no terminal.".into()
            }
        );
        assert_eq!(view.action(), None);
        // Made today and never used: not "unused for days" either.
        s.created_at = Utc::now();
        s.last_event_at = None;
        assert_eq!(terminal_view(&state, &s, None, WAITING_LONG), view);
        // Working, with no terminal yet: Core's launch is on its way.
        let working = agent("r", SessionState::Running, TerminalStatus::None);
        assert!(matches!(
            terminal_view(&state, &working, None, Duration::ZERO),
            TerminalView::Waiting { spinner: true, .. }
        ));
    }

    #[test]
    fn an_interrupted_agent_offers_continue_on_its_page_and_the_banner_then_leaves_it_out() {
        let mut s = agent("i", SessionState::WaitingOnMe, TerminalStatus::None);
        s.waiting_reason = Some(WaitingReason::Interrupted);
        let state = direct_state(vec![s.clone()]);
        let view = terminal_view(&state, &s, None, Duration::ZERO);
        assert_eq!(
            view,
            TerminalView::Interrupted {
                text: "This agent was stopped while it was working. A step may be half done."
                    .into()
            }
        );
        assert_eq!(view.action(), Some((PageAction::Continue, "Continue")));
        // The banner has the button unless the terminal tab shows the page that has it.
        assert!(!banner_offers_continue(Some(&view)));
        assert!(banner_offers_continue(None));
        assert!(banner_offers_continue(Some(&TerminalView::Terminal)));
        // Not asleep, however long ago it was used.
        s.last_event_at = Some(Utc::now() - chrono::Duration::days(9));
        assert!(matches!(
            terminal_view(&state, &s, None, Duration::ZERO),
            TerminalView::Interrupted { .. }
        ));
    }

    /// The program ended: the last screen stays, the message and Start sit below it, and Start is
    /// not offered once the agent is over.
    #[test]
    fn a_terminal_that_ended_keeps_its_screen_and_offers_start_unless_the_agent_is_over() {
        let s = agent("e", SessionState::WaitingOnMe, TerminalStatus::None);
        let state = direct_state(vec![s.clone()]);
        let view = terminal_view(&state, &s, Some(Local::Ended), Duration::ZERO);
        assert_eq!(
            view,
            TerminalView::TerminalEnded {
                text: "This agent's terminal has ended.".into(),
                can_start: true
            }
        );
        assert_eq!(view.action(), Some((PageAction::Start, "Start")));
        for over in [
            SessionState::Done,
            SessionState::Failed,
            SessionState::Review,
        ] {
            let done = agent("d", over, TerminalStatus::None);
            let view = terminal_view(&state, &done, Some(Local::Ended), Duration::ZERO);
            assert_eq!(view.action(), None, "{over:?}");
            assert!(matches!(view, TerminalView::TerminalEnded { .. }));
        }
        // An agent that is over and never had a terminal here has none.
        let done = agent("d", SessionState::Done, TerminalStatus::None);
        assert_eq!(
            terminal_view(&state, &done, None, Duration::ZERO),
            TerminalView::NoTerminal {
                text: "This agent has no terminal.".into()
            }
        );
        let preparing = agent("p", SessionState::Preparing, TerminalStatus::None);
        assert_eq!(
            terminal_view(&state, &preparing, None, Duration::ZERO),
            TerminalView::Preparing
        );
    }

    #[test]
    fn old_core_without_capability_is_told_to_update() {
        let s = agent("o", SessionState::Running, TerminalStatus::None);
        let mut state = direct_state(vec![s.clone()]);
        state.capabilities.clear();
        assert!(!state.direct_terminal());
        let too_old = terminal_view(&state, &s, None, Duration::ZERO);
        assert_eq!(
            too_old,
            TerminalView::CoreTooOld {
                text: "This Switchyard Core is too old to run agents in this app. Update Switchyard, then open the app again.".into()
            }
        );
        // Whatever the agent's record says, an old Core cannot run it.
        let mut odd = s.clone();
        odd.terminal = TerminalStatus::Elsewhere;
        assert_eq!(terminal_view(&state, &odd, None, Duration::ZERO), too_old);
        // Nothing runs here, so quitting asks nothing.
        assert!(quit_dialog(&state, QuitReason::Quit, 0).is_none());
    }

    /// The words are the macOS app's: they are looked up in its source, so a change there shows up here.
    #[test]
    fn the_words_are_the_ones_in_the_mac_app() {
        let mac = include_str!("../../../macos/Sources/SwitchyardKit/DirectPaneState.swift");
        for text in [
            wording::STARTING,
            wording::WAITING,
            wording::ELSEWHERE,
            wording::BRING_HERE,
            wording::INTERRUPTED,
            wording::CONTINUE,
            wording::ASLEEP,
            wording::START,
            wording::CORE_TOO_OLD,
        ] {
            assert!(mac.contains(&format!("\"{text}\"")), "{text}");
        }
        let pane = include_str!("../../../macos/Sources/Switchyard/DirectTerminalPane.swift");
        assert!(pane.contains(&format!("\"{}\"", wording::NO_TERMINAL)));
    }

    #[test]
    fn quit_with_working_agents_asks_and_names_them() {
        let state = direct_state(vec![
            agent("Rotate certs", SessionState::Running, TerminalStatus::Live),
            agent(
                "Fix retry test",
                SessionState::Running,
                TerminalStatus::Live,
            ),
            agent("Idle one", SessionState::WaitingOnMe, TerminalStatus::Live),
            agent("Starting up", SessionState::Preparing, TerminalStatus::None),
            agent(
                "In my terminal",
                SessionState::Running,
                TerminalStatus::Elsewhere,
            ),
        ]);
        let dialog = quit_dialog(&state, QuitReason::Quit, 0).expect("asks");
        assert_eq!(dialog.heading, "Quit Switchyard?");
        assert_eq!(dialog.quit_label, "Quit");
        assert_eq!(dialog.cancel_label, "Cancel");
        assert_eq!(
            dialog.names,
            vec![
                "Fix retry test",
                "In my terminal",
                "Rotate certs",
                "Starting up"
            ]
        );
        assert!(
            dialog
                .body
                .starts_with("4 agents are working. Quitting stops them."),
            "{}",
            dialog.body
        );
        assert!(dialog.body.contains(
            "When you open Switchyard again, they come back with their conversation. Press Continue to let them go on."
        ));
        for name in &dialog.names {
            assert!(dialog.body.contains(name.as_str()), "{name} is named");
        }
        assert!(!dialog.body.contains("Idle one"));
    }

    #[test]
    fn one_agent_is_named_in_the_sentence_and_an_update_says_updating() {
        let state = direct_state(vec![agent(
            "Only",
            SessionState::Running,
            TerminalStatus::Live,
        )]);
        let quit = quit_dialog(&state, QuitReason::Quit, 0).unwrap();
        assert!(
            quit.body
                .starts_with("\u{201c}Only\u{201d} is working. Quitting stops it."),
            "{}",
            quit.body
        );
        let update = quit_dialog(&state, QuitReason::Update, 0).unwrap();
        assert_eq!(update.heading, "Update now?");
        assert_eq!(update.quit_label, "Update");
        assert_eq!(update.cancel_label, "Cancel");
        assert!(
            update.body.contains("Updating stops it."),
            "{}",
            update.body
        );
        assert_eq!(QuitReason::Quit.wire(), "app_quit");
        assert_eq!(QuitReason::Update.wire(), "update");
    }

    #[test]
    fn open_terminals_are_counted_apart_from_the_agents_and_ask_alone() {
        let idle = direct_state(vec![agent(
            "Idle",
            SessionState::WaitingOnMe,
            TerminalStatus::Live,
        )]);
        assert!(quit_dialog(&idle, QuitReason::Quit, 0).is_none());
        let two = quit_dialog(&idle, QuitReason::Quit, 2).expect("terminals are lost");
        assert_eq!(
            two.body,
            "2 terminals are open. Quitting ends what runs in them."
        );
        assert_eq!(
            (two.heading.as_str(), two.quit_label),
            ("Quit Switchyard?", "Quit")
        );
        assert!(two.names.is_empty(), "a terminal is no agent");
        let one = quit_dialog(&idle, QuitReason::Quit, 1).unwrap();
        assert_eq!(
            one.body,
            "1 terminal is open. Quitting ends what runs in it."
        );
        let update = quit_dialog(&idle, QuitReason::Update, 1).unwrap();
        assert_eq!(
            update.body,
            "1 terminal is open. Updating ends what runs in it."
        );
        // With agents working, their words come first and their names are the only names.
        let busy = direct_state(vec![agent(
            "Work",
            SessionState::Running,
            TerminalStatus::Live,
        )]);
        let both = quit_dialog(&busy, QuitReason::Quit, 3).unwrap();
        assert!(
            both.body.starts_with("\u{201c}Work\u{201d} is working."),
            "{}",
            both.body
        );
        // After the paragraph on agents, before the line on coming back, which is for agents only.
        let (terminals, back) = (
            both.body
                .find("3 terminals are open. Quitting ends what runs in them.")
                .unwrap(),
            both.body
                .find("they come back with their conversation")
                .unwrap(),
        );
        assert!(terminals < back, "{}", both.body);
        assert!(!two.body.contains("conversation"));
        assert_eq!(both.names, ["Work"]);
        // Without Core the agents are not asked about, and the terminals still are.
        let alone = shells_dialog(QuitReason::Quit, 2).unwrap();
        assert_eq!(alone.body, two.body);
        assert!(shells_dialog(QuitReason::Quit, 0).is_none());
    }

    #[test]
    fn nothing_working_means_no_question() {
        let state = direct_state(vec![
            agent("Idle", SessionState::WaitingOnMe, TerminalStatus::Live),
            agent("Done", SessionState::Done, TerminalStatus::None),
        ]);
        assert!(quit_dialog(&state, QuitReason::Quit, 0).is_none());
        assert!(direct_state(vec![]).agents.is_empty());
    }

    #[test]
    fn a_long_list_of_names_is_cut_with_a_count() {
        let many: Vec<Session> = (0..14)
            .map(|i| {
                agent(
                    &format!("agent {i:02}"),
                    SessionState::Running,
                    TerminalStatus::Live,
                )
            })
            .collect();
        let dialog = quit_dialog(&direct_state(many), QuitReason::Quit, 0).unwrap();
        assert_eq!(dialog.names.len(), 14);
        assert!(dialog.body.contains("and 9 more"), "{}", dialog.body);
        assert!(dialog.body.contains("agent 04"));
        assert!(!dialog.body.contains("agent 05"));
    }

    #[test]
    fn closing_the_window_hides_it_when_agents_run_in_this_app_and_is_as_before_otherwise() {
        let mut state = direct_state(vec![]);
        assert_eq!(close_action(&state), CloseAction::Hide);
        // Even with Core away: the terminals are this app's, and so are the agents in them.
        state.connection = Connection::Disconnected {
            error: "gone".into(),
        };
        assert_eq!(close_action(&state), CloseAction::Hide);
        state.capabilities.clear();
        assert_eq!(close_action(&state), CloseAction::AsBefore);
    }

    #[test]
    fn a_dialog_that_closes_by_itself_is_cancel() {
        assert_eq!(QuitAnswer::from_response("quit"), QuitAnswer::Quit);
        for other in ["cancel", "close", "", "Quit", "quit "] {
            assert_eq!(
                QuitAnswer::from_response(other),
                QuitAnswer::Cancel,
                "{other:?}"
            );
        }
    }

    #[test]
    fn interrupted_is_not_working_so_it_is_not_asked_about() {
        let mut s = agent("Cut", SessionState::WaitingOnMe, TerminalStatus::Live);
        s.waiting_reason = Some(WaitingReason::Interrupted);
        assert!(working_agents(&direct_state(vec![s])).is_empty());
    }
}
