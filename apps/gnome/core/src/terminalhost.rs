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

/// The button of a page that has no terminal to show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageAction {
    /// Run `yard run <id>` now: before Core's turn for it comes, or for an agent that is asleep.
    StartNow,
    /// Run `yard run <id> --take-over`: the agent moves here.
    BringHere,
    /// Run `yard run <id>` again.
    StartAgain,
}

/// What an agent's page shows in place of its terminal, or the terminal itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TerminalView {
    /// Core predates the direct terminal: there is no way to run an agent, so the page says to update.
    CoreTooOld { title: String, text: String },
    /// The workspace is still being made.
    Preparing,
    /// Our terminal: show it.
    Terminal,
    /// A start is waiting for Core (resumes go two at a time) or for a terminal.
    Waiting {
        title: String,
        text: String,
        /// The launch is on its way: show a spinner.
        spinner: bool,
    },
    /// Nobody used it for days, so Core does not bring it back: selecting it shows this, Start runs it.
    Asleep { text: String },
    /// A run is live in another window or in the owner's own terminal.
    Elsewhere { title: String, text: String },
    /// The run here ended and nothing is offered.
    Stopped { text: String },
    /// Cut off in the middle of its work: the banner above has Continue, nothing here to press.
    Interrupted { text: String },
    /// The agent is over; its last message is what is left.
    Ended { text: String },
}

impl TerminalView {
    /// The button under the text, with its caption.
    pub fn action(&self) -> Option<(PageAction, &'static str)> {
        match self {
            TerminalView::Waiting { .. } => Some((PageAction::StartNow, "Start now")),
            TerminalView::Asleep { .. } => Some((PageAction::StartNow, "Start")),
            TerminalView::Elsewhere { .. } => Some((PageAction::BringHere, "Bring it here")),
            TerminalView::Stopped { .. } => Some((PageAction::StartAgain, "Start again")),
            _ => None,
        }
    }
}

/// What the page of `session` shows, given what this client holds for it.
/// After this long without a launch the page stops saying "Starting" and says why it waits.
pub const WAITING_LONG: Duration = Duration::from_secs(10);

/// `waited` is how long the agent has been waiting for its terminal to start.
pub fn terminal_view(
    state: &AppState,
    session: &Session,
    local: Option<Local>,
    waited: Duration,
) -> TerminalView {
    if !state.direct_terminal() {
        return TerminalView::CoreTooOld {
            title: "Update Switchyard's Core".into(),
            text: "This version of Switchyard opens agents in its own terminals, and the Core it is talking to cannot do that yet. Update Switchyard.".into(),
        };
    }
    if session.state == SessionState::Preparing {
        return TerminalView::Preparing;
    }
    let over = matches!(
        session.state,
        SessionState::Done | SessionState::Failed | SessionState::Review
    );
    match (local, session.terminal) {
        // Our run is going: this is the one place the agent can be seen.
        (Some(Local::Running), _) => TerminalView::Terminal,
        // The agent is over: what it printed stays readable while this app runs.
        (Some(Local::Ended), _) if over => TerminalView::Terminal,
        (_, TerminalStatus::Live) => TerminalView::Elsewhere {
            title: "Open in another window".into(),
            text: "This agent is open in another window.".into(),
        },
        (_, TerminalStatus::Elsewhere) => TerminalView::Elsewhere {
            title: "Open in another window".into(),
            text: "This agent is open in another window.".into(),
        },
        (_, TerminalStatus::Wanted) => waiting(waited),
        (None, TerminalStatus::None) if over => TerminalView::Ended {
            text: session
                .last_message
                .clone()
                .filter(|m| !m.trim().is_empty())
                .unwrap_or_else(|| "The agent has ended.".into()),
        },
        (Some(Local::Ended), TerminalStatus::None) => TerminalView::Stopped {
            text: "The agent stopped. Its conversation is kept.".into(),
        },
        (_, TerminalStatus::None) if session.waiting_reason == Some(WaitingReason::Interrupted) => {
            TerminalView::Interrupted {
                text: "Press Continue above to let it go on.".into(),
            }
        }
        (None, TerminalStatus::None) if unused_for_days(session, Utc::now()) => {
            TerminalView::Asleep {
                text: "Not used for 3 days.".into(),
            }
        }
        // Core brings these back by itself, two at a time.
        (None, TerminalStatus::None) => waiting(waited),
    }
}

fn waiting(waited: Duration) -> TerminalView {
    if waited < WAITING_LONG {
        TerminalView::Waiting {
            title: "Starting…".into(),
            text: String::new(),
            spinner: true,
        }
    } else {
        TerminalView::Waiting {
            title: "Waiting to start".into(),
            text: "Waiting to start. Other agents are starting first.".into(),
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

/// The agents that stopping interrupts: running, planning or preparing.
pub fn working_agents(state: &AppState) -> Vec<&Session> {
    let mut working: Vec<&Session> = state
        .agents
        .values()
        .filter(|s| {
            matches!(
                s.state,
                SessionState::Running | SessionState::Planning | SessionState::Preparing
            )
        })
        .collect();
    working.sort_by_key(|s| (s.name.to_lowercase(), s.id.clone()));
    working
}

/// How many names the question lists before it says "and N more".
const NAMES_SHOWN: usize = 5;

/// The question to ask before quitting, or None when nothing would be interrupted (or when Core
/// predates the direct terminal: nothing runs here).
pub fn quit_dialog(state: &AppState, reason: QuitReason) -> Option<QuitDialog> {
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
        assert!(matches!(view, TerminalView::Elsewhere { .. }));
        assert_eq!(
            view.action(),
            Some((PageAction::BringHere, "Bring it here"))
        );
        // A run live in a terminal of another registered window says so in the contract's words.
        let live = agent("y", SessionState::Running, TerminalStatus::Live);
        match terminal_view(&state, &live, None, Duration::ZERO) {
            TerminalView::Elsewhere { title, text } => {
                assert_eq!(title, "Open in another window");
                assert_eq!(text, "This agent is open in another window.");
            }
            other => panic!("{other:?}"),
        }
        // The same agent in our own terminal is just the terminal.
        assert_eq!(
            terminal_view(&state, &live, Some(Local::Running), Duration::ZERO),
            TerminalView::Terminal
        );
        // Taken away from us: our run ended and Core says it lives elsewhere.
        assert!(matches!(
            terminal_view(&state, &live, Some(Local::Ended), Duration::ZERO),
            TerminalView::Elsewhere { .. }
        ));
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
    fn a_start_that_waits_says_so_and_can_be_forced() {
        let s = agent("w", SessionState::Running, TerminalStatus::Wanted);
        let state = direct_state(vec![s.clone()]);
        // At first the launch is on its way: a spinner and "Starting…".
        match terminal_view(&state, &s, None, Duration::from_secs(2)) {
            TerminalView::Waiting { title, spinner, .. } => {
                assert_eq!(title, "Starting…");
                assert!(spinner);
            }
            other => panic!("{other:?}"),
        }
        // After 10 seconds it says why it waits, and can be forced.
        let view = terminal_view(&state, &s, None, WAITING_LONG);
        match &view {
            TerminalView::Waiting { text, spinner, .. } => {
                assert_eq!(text, "Waiting to start. Other agents are starting first.");
                assert!(!spinner);
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(view.action(), Some((PageAction::StartNow, "Start now")));
        // A terminal that is already running is shown, whatever else Core says meanwhile.
        assert_eq!(
            terminal_view(&state, &s, Some(Local::Running), Duration::ZERO),
            TerminalView::Terminal
        );
    }

    #[test]
    fn an_agent_not_used_for_three_days_shows_start_and_one_whose_run_ended_is_stopped() {
        let mut s = agent("z", SessionState::WaitingOnMe, TerminalStatus::None);
        s.created_at = Utc::now() - chrono::Duration::days(9);
        s.last_event_at = Some(Utc::now() - chrono::Duration::hours(73));
        let state = direct_state(vec![s.clone()]);
        let view = terminal_view(&state, &s, None, Duration::ZERO);
        match &view {
            TerminalView::Asleep { text } => {
                assert_eq!(text, "Not used for 3 days.")
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(view.action(), Some((PageAction::StartNow, "Start")));
        assert!(matches!(
            terminal_view(&state, &s, Some(Local::Ended), Duration::ZERO),
            TerminalView::Stopped { .. }
        ));
    }

    /// Core brings it back by itself, two at a time: this one waits for its turn.
    #[test]
    fn an_agent_used_lately_that_has_no_run_yet_is_waiting_and_not_called_asleep() {
        let mut s = agent("n", SessionState::WaitingOnMe, TerminalStatus::None);
        s.created_at = Utc::now() - chrono::Duration::days(9);
        s.last_event_at = Some(Utc::now() - chrono::Duration::hours(71));
        let state = direct_state(vec![s.clone()]);
        let view = terminal_view(&state, &s, None, WAITING_LONG);
        assert!(matches!(view, TerminalView::Waiting { .. }), "{view:?}");
        // Made today and never used: not "unused for days" either.
        s.created_at = Utc::now();
        s.last_event_at = None;
        let view = terminal_view(&state, &s, None, WAITING_LONG);
        assert!(matches!(view, TerminalView::Waiting { .. }), "{view:?}");
    }

    #[test]
    fn an_interrupted_agent_is_not_called_asleep() {
        let mut s = agent("i", SessionState::WaitingOnMe, TerminalStatus::None);
        s.waiting_reason = Some(WaitingReason::Interrupted);
        let state = direct_state(vec![s.clone()]);
        let view = terminal_view(&state, &s, None, Duration::ZERO);
        assert!(matches!(view, TerminalView::Interrupted { .. }), "{view:?}");
        assert_eq!(view.action(), None);
    }

    #[test]
    fn a_finished_agent_shows_its_last_message_and_keeps_its_old_terminal() {
        let mut s = agent("d", SessionState::Done, TerminalStatus::None);
        s.last_message = Some("All three files are updated.".into());
        let state = direct_state(vec![s.clone()]);
        match terminal_view(&state, &s, None, Duration::ZERO) {
            TerminalView::Ended { text } => assert_eq!(text, "All three files are updated."),
            other => panic!("{other:?}"),
        }
        // The screen it left behind stays readable while this app runs.
        assert_eq!(
            terminal_view(&state, &s, Some(Local::Ended), Duration::ZERO),
            TerminalView::Terminal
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
        assert!(
            matches!(too_old, TerminalView::CoreTooOld { .. }),
            "{too_old:?}"
        );
        // Whatever the agent's record says, an old Core cannot run it.
        let mut odd = s.clone();
        odd.terminal = TerminalStatus::Elsewhere;
        assert_eq!(terminal_view(&state, &odd, None, Duration::ZERO), too_old);
        // Nothing runs here, so quitting asks nothing.
        assert!(quit_dialog(&state, QuitReason::Quit).is_none());
    }

    #[test]
    fn quit_with_working_agents_asks_and_names_them() {
        let state = direct_state(vec![
            agent("Rotate certs", SessionState::Running, TerminalStatus::Live),
            agent(
                "Fix retry test",
                SessionState::Planning,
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
        let dialog = quit_dialog(&state, QuitReason::Quit).expect("asks");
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
        let quit = quit_dialog(&state, QuitReason::Quit).unwrap();
        assert!(
            quit.body
                .starts_with("\u{201c}Only\u{201d} is working. Quitting stops it."),
            "{}",
            quit.body
        );
        let update = quit_dialog(&state, QuitReason::Update).unwrap();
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
    fn nothing_working_means_no_question() {
        let state = direct_state(vec![
            agent("Idle", SessionState::WaitingOnMe, TerminalStatus::Live),
            agent("Done", SessionState::Done, TerminalStatus::None),
        ]);
        assert!(quit_dialog(&state, QuitReason::Quit).is_none());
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
        let dialog = quit_dialog(&direct_state(many), QuitReason::Quit).unwrap();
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
