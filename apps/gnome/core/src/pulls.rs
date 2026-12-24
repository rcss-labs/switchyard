//! Following an agent's pull request (`pulls.*`, docs/api.md "Pull requests"): what the panel says
//! and what it keeps between two answers. No GTK and no I/O.

use crate::questions::{AgentAsk, AskKind};
use crate::state::AppState;
use std::collections::{BTreeSet, HashMap, HashSet};
use switchyard_proto::*;

pub const LOST_ANSWER: &str = "No answer arrived. Look at the pull request before trying again.";
pub const ASKS_SOMETHING: &str = "The agent asks something. Answer that first.";
pub const NOT_OPEN_HERE: &str =
    "This agent's terminal is not open here. Open the agent, then send.";
pub const TEXT_IN_INPUT: &str = "There is text in the agent's input line. Send or clear it first.";
pub const NOT_AN_ADDRESS: &str = "That is not the address of a GitHub pull request.";

/// What is drawn of a log: this many lines at most, each at most this long.
const LOG_LINES: usize = 200;
const LOG_LINE: usize = 2000;

/// Core can follow pull requests.
pub fn supported(state: &AppState) -> bool {
    state.capabilities.iter().any(|c| c == CAPABILITY_PULLS)
}

/// Whether the strip of this agent has "Pull request".
pub fn offered(state: &AppState, session: &Session) -> bool {
    // What Core says now counts: "Stop following" answers with none.
    supported(state) && session.pr_url.is_some()
}

/// False for an answer that was read before what is shown.
pub fn replaces(shown: Option<&PullView>, new: &PullView) -> bool {
    let read_at = |view: &PullView| view.pull.as_ref().map(|p| (p.url.clone(), p.fetched_at));
    match (shown.and_then(read_at), read_at(new)) {
        (Some((old, then)), Some((url, now))) => old != url || now >= then,
        _ => true,
    }
}

/// An agent with no run to type into: Core continues it with the message.
pub fn has_ended(session: &Session) -> bool {
    matches!(
        session.state,
        SessionState::Done | SessionState::Failed | SessionState::Review
    ) || session.waiting_reason == Some(WaitingReason::Interrupted)
}

/// Why "Send to agent" cannot be used now.
pub fn send_block(session: &Session, can_type: bool, has_text: bool) -> Option<&'static str> {
    if has_ended(session) {
        None
    } else if AgentAsk::of(session).is_some_and(|ask| ask.kind != AskKind::Finished) {
        Some(ASKS_SOMETHING)
    } else if !can_type {
        Some(NOT_OPEN_HERE)
    } else {
        has_text.then_some(TEXT_IN_INPUT)
    }
}

/// The pull request waits for the owner: checks failed, changes asked, or ready to merge.
pub fn needs_owner(pull: &PullRequest) -> bool {
    [
        NoticeKind::PullRequestChecks,
        NoticeKind::PullRequestReview,
        NoticeKind::PullRequestReady,
    ]
    .into_iter()
    .any(|kind| still_so(kind, pull))
}

/// Whether the strip is marked. Before the pull request was read here, the agent says what Core
/// last saw.
pub fn waits(session: &Session, view: Option<&PullView>) -> bool {
    match view.and_then(|v| v.pull.as_ref()) {
        Some(pull) => needs_owner(pull),
        None => session.pull_needs_you,
    }
}

/// A single line of outside text: a label of megabytes would freeze the app.
pub fn cut(text: &str, most: usize) -> std::borrow::Cow<'_, str> {
    match text.char_indices().nth(most) {
        Some((at, _)) => format!("{}…", &text[..at]).into(),
        None => text.into(),
    }
}

/// What a notification of this kind says is still so.
pub fn still_so(kind: NoticeKind, pull: &PullRequest) -> bool {
    let open = matches!(pull.state, PullState::Open | PullState::Draft);
    match kind {
        NoticeKind::PullRequestChecks => {
            open && pull.checks.iter().any(|c| c.state == CheckState::Failed)
        }
        NoticeKind::PullRequestReview => {
            open && (!pull.threads.is_empty() || pull.changes_requested)
        }
        NoticeKind::PullRequestReady => {
            pull.state == PullState::Open && pull.merge_state == Some(MergeState::Ready)
        }
        NoticeKind::PullRequestMerged => pull.state == PullState::Merged,
        _ => false,
    }
}

/// What the pull request waits for, and its tone.
pub fn chip(pull: &PullRequest) -> Option<(String, &'static str)> {
    let chip = |words: &str, tone| Some((words.to_string(), tone));
    match pull.state {
        PullState::Merged => chip("Merged", "good"),
        PullState::Closed => chip("Closed", "neutral"),
        // Said before what GitHub says of merging, and of a draft too: it is what the owner has
        // to do.
        PullState::Open | PullState::Draft if pull.changes_requested => {
            chip("Changes requested", "attention")
        }
        PullState::Draft => chip("Draft", "neutral"),
        PullState::Open => match pull.merge_state? {
            MergeState::Ready => chip("Ready to merge", "good"),
            MergeState::Conflicts => chip("Conflicts", "bad"),
            MergeState::Behind => chip(&format!("Behind {}", pull.base_branch), "attention"),
            MergeState::ReviewMissing => chip("Review missing", "attention"),
            MergeState::Blocked => chip("Blocked", "attention"),
            MergeState::Checking => chip("GitHub is checking", "neutral"),
        },
    }
}

pub fn state_word(state: PullState) -> &'static str {
    match state {
        PullState::Draft => "draft",
        PullState::Open => "open",
        PullState::Merged => "merged",
        PullState::Closed => "closed",
    }
}

pub fn check_words(check: &PullCheck) -> String {
    let time = check.duration_seconds.map(|s| match s {
        0..=59 => format!("{s} s"),
        _ => format!("{} min", s / 60),
    });
    match (check.state, time) {
        (CheckState::Failed, Some(time)) => format!("failed after {time}"),
        (CheckState::Failed, None) => "failed".into(),
        (CheckState::Passed, Some(time)) => format!("passed, {time}"),
        (CheckState::Passed, None) => "passed".into(),
        (CheckState::Running, _) => "running".into(),
        (CheckState::Queued, _) => "queued".into(),
        (CheckState::Skipped, _) => "skipped".into(),
    }
}

pub fn method_label(method: MergeMethod) -> &'static str {
    match method {
        MergeMethod::Merge => "Merge commit",
        MergeMethod::Squash => "Squash and merge",
        MergeMethod::Rebase => "Rebase and merge",
    }
}

/// The last lines of a log, very long ones cut. A NUL would end the text for GTK.
pub fn shown_log(text: &str) -> String {
    let mut lines: Vec<&str> = text
        .trim_end_matches('\n')
        .rsplit('\n')
        .take(LOG_LINES)
        .collect();
    lines.reverse();
    let cut: Vec<String> = lines
        .iter()
        .map(|line| {
            let line = line.replace('\0', "");
            match line.char_indices().nth(LOG_LINE) {
                Some((at, _)) => format!("{} …", &line[..at]),
                None => line,
            }
        })
        .collect();
    cut.join("\n")
}

/// Heading and text of the question before a merge: what is merged into what.
pub fn merge_question(pull: &PullRequest, method: MergeMethod) -> (String, String) {
    (
        format!("Merge {} into {}?", pull.branch, pull.base_branch),
        format!(
            "{} #{}: {}. {}.",
            pull.repo,
            pull.number,
            pull.title,
            method_label(method)
        ),
    )
}

/// Pango markup of outside text with its links taken out: the words stay.
pub fn without_links(markup: &str) -> String {
    let mut out = String::with_capacity(markup.len());
    let mut rest = markup;
    // Text is escaped in markup, so a `<` is always a tag, and an attribute has no `>` of its own.
    while let Some(at) = rest.find('<') {
        out.push_str(&rest[..at]);
        let end = rest[at..].find('>').map_or(rest.len(), |e| at + e + 1);
        let tag = &rest[at..end];
        if !(tag.starts_with("<a ") || tag == "</a>") {
            out.push_str(tag);
        }
        rest = &rest[end..];
    }
    out.push_str(rest);
    out
}

#[derive(Debug, Clone, PartialEq)]
pub enum Log {
    Loading,
    Loaded(CheckLog),
    Failed(String),
}

/// What the owner did in the panels, kept while the app runs. By agent, logs also by commit.
#[derive(Debug, Default)]
pub struct Panels {
    pub open: HashSet<String>,
    pub logs: HashMap<String, Log>,
    /// Checks and comments marked for "Send to agent".
    pub selected: HashMap<String, BTreeSet<String>>,
    /// A request of this agent's panel is on its way.
    pub busy: HashSet<String>,
    /// What did not work when the owner asked for something.
    pub notes: HashMap<String, String>,
    /// Why the last `pulls.get` failed; a good one clears it.
    pub get_notes: HashMap<String, String>,
    /// The method the owner chose.
    pub methods: HashMap<String, MergeMethod>,
}

impl Panels {
    /// A log belongs to the commit it was read for.
    pub fn log_key(id: &str, head_sha: &str, check: &str) -> String {
        format!("{id}/{head_sha}/{check}")
    }

    /// Opens or closes a log. True when it has to be read now.
    pub fn toggle_log(&mut self, key: &str) -> bool {
        if self.open.remove(key) {
            return false;
        }
        self.open.insert(key.to_string());
        !matches!(self.logs.get(key), Some(Log::Loaded(_) | Log::Loading))
    }

    pub fn mark(&mut self, id: &str, of: &str, on: bool) {
        let marked = self.selected.entry(id.to_string()).or_default();
        if on {
            marked.insert(of.to_string());
        } else {
            marked.remove(of);
        }
    }

    /// The marked checks and comments that the pull request still has.
    pub fn chosen(&self, id: &str, pull: &PullRequest) -> (Vec<String>, Vec<String>) {
        let marked = self.selected.get(id);
        let has = |of: &str| marked.is_some_and(|m| m.contains(of));
        (
            pull.checks
                .iter()
                .filter(|c| c.state == CheckState::Failed && has(&c.id))
                .map(|c| c.id.clone())
                .collect(),
            pull.threads
                .iter()
                .filter(|t| has(&t.id))
                .map(|t| t.id.clone())
                .collect(),
        )
    }

    /// The method to merge with: the owner's if the repository allows it, else its first.
    pub fn method(&self, id: &str, pull: &PullRequest) -> Option<MergeMethod> {
        self.methods
            .get(id)
            .filter(|m| pull.merge_methods.contains(m))
            .or(pull.merge_methods.first())
            .copied()
    }

    /// Takes away a note whose cause is gone. True when one went.
    pub fn settle(&mut self, id: &str, block: Option<&str>) -> bool {
        // Only what says how the agent is now: an answer of GitHub or Core stays.
        let passing = [ASKS_SOMETHING, NOT_OPEN_HERE, TEXT_IN_INPUT];
        let gone = self
            .notes
            .get(id)
            .is_some_and(|note| passing.contains(&note.as_str()) && block != Some(note.as_str()));
        if gone {
            self.notes.remove(id);
        }
        gone
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{sample_data, sample_pull};

    fn pull() -> PullRequest {
        sample_pull("a", true).pull.unwrap()
    }

    fn session(state: SessionState, reason: Option<WaitingReason>) -> Session {
        let mut s = sample_data().sessions.remove(0);
        s.state = state;
        s.waiting_reason = reason;
        s.question = None;
        s.pr_url = None;
        s
    }

    #[test]
    fn the_strip_has_it_once_one_is_known_and_never_with_an_older_core() {
        let mut state = AppState::default();
        let mut s = session(SessionState::Running, None);
        s.pr_url = Some("https://github.com/acme/shop-api/pull/1".into());
        assert!(!offered(&state, &s), "an older Core");
        state.capabilities = vec![CAPABILITY_PULLS.into()];
        assert!(offered(&state, &s));
        s.pr_url = None;
        assert!(!offered(&state, &s));
        // Core keeps the address with the agent: what was read before does not count without it.
        state.pulls.insert(s.id.clone(), sample_pull(&s.id, false));
        assert!(!offered(&state, &s));
    }

    #[test]
    fn an_answer_read_earlier_does_not_replace_a_newer_one() {
        let new = sample_pull("a", true);
        let mut old = new.clone();
        old.pull.as_mut().unwrap().fetched_at -= chrono::Duration::seconds(5);
        assert!(!replaces(Some(&new), &old));
        assert!(replaces(Some(&old), &new));
        assert!(replaces(None, &old));
        // Another pull request, or none, is taken whatever its time.
        old.pull.as_mut().unwrap().url.push('9');
        assert!(replaces(Some(&new), &old));
        old.pull = None;
        assert!(replaces(Some(&new), &old));
    }

    #[test]
    fn a_message_needs_an_empty_input_line_unless_the_agent_has_ended() {
        let running = session(SessionState::Running, None);
        assert_eq!(send_block(&running, true, false), None);
        assert_eq!(send_block(&running, false, false), Some(NOT_OPEN_HERE));
        assert_eq!(send_block(&running, true, true), Some(TEXT_IN_INPUT));
        let asks = session(SessionState::WaitingOnMe, Some(WaitingReason::Terminal));
        assert_eq!(send_block(&asks, true, false), Some(ASKS_SOMETHING));
        let finished = session(SessionState::WaitingOnMe, Some(WaitingReason::Question));
        assert_eq!(
            send_block(&finished, true, false),
            None,
            "a finished turn asks nothing"
        );
        for ended in [
            session(SessionState::Done, None),
            session(SessionState::Failed, None),
            session(SessionState::Review, None),
            session(SessionState::WaitingOnMe, Some(WaitingReason::Interrupted)),
        ] {
            assert_eq!(send_block(&ended, false, true), None, "Core continues it");
        }
    }

    #[test]
    fn a_note_goes_with_its_cause_and_others_stay() {
        let mut panels = Panels::default();
        panels.notes.insert("a".into(), ASKS_SOMETHING.into());
        assert!(!panels.settle("a", Some(ASKS_SOMETHING)));
        assert!(panels.settle("a", None) && panels.notes.is_empty());
        panels
            .notes
            .insert("a".into(), "the pull request has another commit now".into());
        assert!(!panels.settle("a", None));
    }

    #[test]
    fn it_needs_the_owner_when_checks_failed_changes_are_asked_or_it_is_ready() {
        let mut p = pull();
        assert!(needs_owner(&p));
        assert!(still_so(NoticeKind::PullRequestChecks, &p));
        assert!(still_so(NoticeKind::PullRequestReview, &p));
        assert!(!still_so(NoticeKind::PullRequestReady, &p));
        p.threads.clear();
        p.checks.retain(|c| c.state != CheckState::Failed);
        assert!(!needs_owner(&p), "running checks ask nothing");
        assert!(!still_so(NoticeKind::PullRequestChecks, &p));
        p.merge_state = Some(MergeState::Ready);
        assert!(needs_owner(&p));
        p.state = PullState::Merged;
        assert!(!needs_owner(&p));
        assert!(still_so(NoticeKind::PullRequestMerged, &p));
        assert!(!still_so(NoticeKind::PullRequestReady, &p));
    }

    #[test]
    fn the_panel_says_what_is_waited_for() {
        let mut p = pull();
        let words = |p: &PullRequest| chip(p).map(|c| c.0);
        p.merge_state = Some(MergeState::Behind);
        assert_eq!(words(&p).as_deref(), Some("Behind main"));
        p.merge_state = Some(MergeState::ReviewMissing);
        assert_eq!(words(&p).as_deref(), Some("Review missing"));
        p.merge_state = None;
        assert_eq!(words(&p), None);
        p.state = PullState::Draft;
        assert_eq!(words(&p).as_deref(), Some("Draft"));
        p.state = PullState::Merged;
        assert_eq!(chip(&p), Some(("Merged".into(), "good")));

        let mut check = p.checks[0].clone();
        check.duration_seconds = Some(41);
        assert_eq!(check_words(&check), "failed after 41 s");
        check.state = CheckState::Passed;
        check.duration_seconds = Some(191);
        assert_eq!(check_words(&check), "passed, 3 min");
        check.state = CheckState::Running;
        assert_eq!(check_words(&check), "running");
    }

    #[test]
    fn a_log_of_a_very_long_line_is_cut_for_drawing() {
        let text = format!("{}\nerror: here\0", "x".repeat(5_000_000));
        let shown = shown_log(&text);
        assert!(
            shown.len() < 3000 && shown.ends_with("error: here"),
            "{}",
            shown.len()
        );
        let many: String = (0..1000).map(|n| format!("line {n}\n")).collect();
        let shown = shown_log(&many);
        assert!(shown.starts_with("line 800\n") && shown.lines().count() == 200);
    }

    #[test]
    fn a_merge_is_asked_about_with_what_goes_into_what() {
        let (heading, body) = merge_question(&pull(), MergeMethod::Squash);
        assert_eq!(heading, "Merge switchyard/shop-61-upload-parts into main?");
        assert_eq!(
            body,
            "acme/shop-api #415: Send large files in parts. Squash and merge."
        );
    }

    #[test]
    fn links_of_outside_text_are_taken_out() {
        assert_eq!(
            without_links(
                "see <a href=\"https://x.test/?a=1&amp;b=&gt;2\">the <b>log</b></a> &lt;a&gt;"
            ),
            "see the <b>log</b> &lt;a&gt;"
        );
    }

    #[test]
    fn what_is_marked_and_chosen_follows_the_pull_request() {
        let mut panels = Panels::default();
        let mut p = pull();
        panels.mark("a", "c1", true);
        panels.mark("a", "t1", true);
        panels.mark("a", "gone", true);
        assert_eq!(
            panels.chosen("a", &p),
            (vec!["c1".into()], vec!["t1".into()])
        );
        p.checks[0].state = CheckState::Passed;
        assert_eq!(
            panels.chosen("a", &p).0,
            Vec::<String>::new(),
            "only failed checks are sent"
        );

        assert_eq!(panels.method("a", &p), Some(MergeMethod::Squash));
        panels.methods.insert("a".into(), MergeMethod::Merge);
        assert_eq!(panels.method("a", &p), Some(MergeMethod::Merge));
        p.merge_methods = vec![MergeMethod::Rebase];
        assert_eq!(panels.method("a", &p), Some(MergeMethod::Rebase));

        assert!(panels.toggle_log("k"), "read when first opened");
        panels.logs.insert(
            "k".into(),
            Log::Loaded(CheckLog {
                check_id: "c".into(),
                step: None,
                text: "t".into(),
                truncated: false,
            }),
        );
        assert!(!panels.toggle_log("k") && !panels.open.contains("k"));
        assert!(
            !panels.toggle_log("k") && panels.open.contains("k"),
            "not read again"
        );
        panels.logs.insert("k".into(), Log::Failed("no".into()));
        panels.open.remove("k");
        assert!(panels.toggle_log("k"), "a failed read is tried again");
    }

    #[test]
    fn changes_asked_for_are_said_and_waited_for() {
        let mut pull = sample_pull("a", false).pull.unwrap();
        pull.merge_state = Some(MergeState::Blocked);
        assert!(!needs_owner(&pull));
        pull.changes_requested = true;
        assert!(needs_owner(&pull) && still_so(NoticeKind::PullRequestReview, &pull));
        assert_eq!(chip(&pull).unwrap().0, "Changes requested");
        // Also of a draft: the line above the chip says that it is one.
        pull.state = PullState::Draft;
        assert_eq!(chip(&pull).unwrap().0, "Changes requested");
    }

    #[test]
    fn before_it_is_read_here_the_agent_says_whether_it_waits() {
        let mut s = session(SessionState::Running, None);
        assert!(!waits(&s, None));
        s.pull_needs_you = true;
        assert!(waits(&s, None));
        let mut quiet = sample_pull("a", false);
        quiet.pull.as_mut().unwrap().merge_state = Some(MergeState::Blocked);
        assert!(!waits(&s, Some(&quiet)), "what was read here is newer");
    }

    #[test]
    fn an_answer_older_than_a_change_is_dropped() {
        let mut state = AppState::default();
        let asked = state.pull_version("a");
        let mut none = sample_pull("a", true);
        none.pull = None;
        state.take_pull(none);
        state.take_pull_answer(sample_pull("a", true), asked);
        assert!(
            state.pulls["a"].pull.is_none(),
            "stopped since it was asked"
        );
        let asked = state.pull_version("a");
        state.take_pull_answer(sample_pull("a", true), asked);
        assert!(state.pulls["a"].pull.is_some());
    }

    #[test]
    fn a_single_line_from_outside_is_cut() {
        assert_eq!(cut("short", 10), "short");
        assert_eq!(cut(&"é".repeat(5000), 10), format!("{}…", "é".repeat(10)));
    }
}
