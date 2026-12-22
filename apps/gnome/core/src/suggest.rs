//! The suggested repository of a new agent: when to ask Core, what to do with the answer, and which
//! other folders go along. Pure state, so the rules are tested without a display.
//!
//! The owner always wins: an answer never replaces something the owner typed or chose, and an
//! answer for text that has changed since is dropped. Creating the agent never waits for it.

use crate::error::RpcResult;
use std::collections::HashMap;
use std::time::Duration;
use switchyard_proto::*;

/// Typed text is only worth a suggestion from this length on.
pub const MIN_TYPED_CHARS: usize = 20;
/// How long typing must pause before the typed text is sent.
pub const TYPING_PAUSE: Duration = Duration::from_millis(1500);
pub const LOOKING: &str = "Finding the right repository\u{2026}";
pub const ALSO_ALLOW: &str = "Also allow changes in";
/// Under the switch in Settings: what turning it on sends, and to whom.
pub const SUGGEST_SETTING_NOTE: &str = "Sends the ticket's text and the names, origins and short descriptions of your repositories to Claude Code or Codex";
pub const NOT_SURE: &str = "Not sure which repository this needs";
/// Core cuts the reason at 200 characters; a longer one is cut here as well.
const REASON_LIMIT: usize = 200;

/// What to send to `workspace.suggest`.
#[derive(Debug, Clone, PartialEq)]
pub struct SuggestRequest {
    /// Identifies the question; an answer for another one is dropped.
    pub ticket: u64,
    pub source_item_id: Option<String>,
    pub text: Option<String>,
}

/// What the screen has to do with an answer.
#[derive(Debug, Clone, PartialEq)]
pub enum Answer {
    /// Nothing changes: the owner chose something, the text changed, or the window closed.
    Ignored,
    /// Put this repository path into the field.
    Filled(String),
    /// Only the hint under the field changes.
    Shown,
}

/// One other repository the work may touch, offered with a box that starts unticked.
#[derive(Debug, Clone, PartialEq)]
pub struct AlsoChoice {
    pub path: String,
    pub name: String,
    pub ticked: bool,
}

/// What is shown around the repository field.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SuggestView {
    /// "Finding the right repository..." beside the field.
    pub looking: bool,
    /// Why this repository, one plain line.
    pub reason: Option<String>,
    /// "Not sure which repository this needs".
    pub not_sure: Option<&'static str>,
    /// Names Core thought of when it was not sure.
    pub candidates: Option<String>,
    /// Why there is no suggestion, one quiet line.
    pub problem: Option<String>,
    /// Other repositories offered with a box; empty for a remote host.
    pub also: Vec<AlsoChoice>,
    /// Folders the owner added with "Add folder...".
    pub added: Vec<String>,
    /// The other computer the folders are on. They are typed then: the folder dialog shows only
    /// this one. None for this computer.
    pub typed_on: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
enum Source {
    Item(String),
    Typed,
}

#[derive(Debug, Clone, PartialEq, Default)]
enum Outcome {
    #[default]
    Nothing,
    Found {
        reason: String,
    },
    NotSure {
        reason: String,
        candidates: Vec<String>,
    },
    Problem(String),
}

#[derive(Debug, Clone)]
pub struct SuggestionField {
    source: Source,
    host: String,
    closed: bool,
    owner_chose: bool,
    answered: bool,
    /// What this field put into the repository entry, so that is not taken for the owner's edit.
    filled: Option<String>,
    next_ticket: u64,
    outstanding: Option<u64>,
    typed_version: u64,
    typed_text: String,
    outcome: Outcome,
    also: Vec<AlsoChoice>,
    /// By host: a folder picked on this computer means nothing on another one.
    folders: HashMap<String, HostFolders>,
}

#[derive(Debug, Clone, Default)]
struct HostFolders {
    added: Vec<String>,
    /// What stands in the field. It counts even when the owner did not add it to the list.
    typed: String,
}

impl SuggestionField {
    fn new(source: Source) -> Self {
        SuggestionField {
            source,
            host: LOCAL_HOST.into(),
            closed: false,
            owner_chose: false,
            answered: false,
            filled: None,
            next_ticket: 0,
            outstanding: None,
            typed_version: 0,
            typed_text: String::new(),
            outcome: Outcome::Nothing,
            also: vec![],
            folders: HashMap::new(),
        }
    }

    /// For an inbox item: call `begin` right away.
    pub fn for_item(item_id: &str) -> Self {
        Self::new(Source::Item(item_id.to_string()))
    }

    /// For a new agent with typed text: `text_changed` and `typing_paused` drive it.
    pub fn for_typing() -> Self {
        Self::new(Source::Typed)
    }

    fn ask(&mut self) -> SuggestRequest {
        self.next_ticket += 1;
        self.outstanding = Some(self.next_ticket);
        let (source_item_id, text) = match &self.source {
            Source::Item(id) => (Some(id.clone()), None),
            Source::Typed => (None, Some(self.typed_text.clone())),
        };
        SuggestRequest {
            ticket: self.next_ticket,
            source_item_id,
            text,
        }
    }

    fn remote(&self) -> bool {
        self.host != LOCAL_HOST
    }

    fn may_ask(&self) -> bool {
        !self.closed && !self.remote() && !self.owner_chose
    }

    /// The question for an inbox item, asked at once. None for a remote host.
    pub fn begin(&mut self) -> Option<SuggestRequest> {
        (matches!(self.source, Source::Item(_)) && self.may_ask()).then(|| self.ask())
    }

    /// The text changed. Returns the number to hand to `typing_paused` after `TYPING_PAUSE`, or
    /// None when the text is too short to ask about.
    pub fn text_changed(&mut self, text: &str) -> Option<u64> {
        self.typed_version += 1;
        // An answer for the older text must not arrive in the middle of typing.
        self.outstanding = None;
        self.typed_text = text.trim().to_string();
        (self.typed_text.chars().count() >= MIN_TYPED_CHARS).then_some(self.typed_version)
    }

    /// The pause elapsed. Asks only if the text is still the one `version` stands for.
    pub fn typing_paused(&mut self, version: u64) -> Option<SuggestRequest> {
        let current =
            version == self.typed_version && self.typed_text.chars().count() >= MIN_TYPED_CHARS;
        (matches!(self.source, Source::Typed) && current && self.may_ask()).then(|| self.ask())
    }

    /// The repository entry holds this text now. What the field put there itself is not a choice.
    pub fn repo_field_changed(&mut self, text: &str) {
        if self.filled.as_deref() != Some(text.trim()) {
            self.owner_chose();
        }
    }

    /// The owner picked another kind of workspace or another repository by any other means.
    pub fn owner_chose(&mut self) {
        self.owner_chose = true;
        self.outstanding = None;
    }

    /// The window closed or the agent was created: nothing that arrives later changes anything.
    pub fn close(&mut self) {
        self.closed = true;
        self.outstanding = None;
    }

    /// The computer the agent will run on. Another one gets no suggestion, and only the folders
    /// named for it. Back on this computer an inbox item is asked about again if it never was
    /// answered.
    pub fn set_host(&mut self, host: &str) -> Option<SuggestRequest> {
        self.host = host.to_string();
        if self.remote() {
            self.outstanding = None;
            return None;
        }
        let item = matches!(self.source, Source::Item(_));
        (item && !self.answered && self.outstanding.is_none() && self.may_ask()).then(|| self.ask())
    }

    pub fn answer(&mut self, ticket: u64, result: RpcResult<WorkspaceSuggestion>) -> Answer {
        if self.closed || self.remote() || self.owner_chose || self.outstanding != Some(ticket) {
            return Answer::Ignored;
        }
        self.outstanding = None;
        self.answered = true;
        // An older Core without the method, or any failure: no suggestion and no error.
        let Ok(suggestion) = result else {
            self.outcome = Outcome::Nothing;
            return Answer::Shown;
        };
        let reason = plain_line(&suggestion.reason);
        if let Some(problem) = suggestion
            .problem
            .as_deref()
            .map(plain_line)
            .filter(|p| !p.is_empty())
        {
            self.outcome = Outcome::Problem(problem);
            return Answer::Shown;
        }
        let confident = matches!(
            suggestion.confidence,
            SuggestConfidence::High | SuggestConfidence::Medium
        );
        match suggestion.primary {
            Some(primary) if confident => {
                let mut offered: Vec<AlsoChoice> = vec![];
                for other in suggestion.also {
                    let known =
                        other.path == primary.path || offered.iter().any(|a| a.path == other.path);
                    if !known {
                        let ticked = self.also.iter().any(|a| a.path == other.path && a.ticked);
                        offered.push(AlsoChoice {
                            path: other.path,
                            name: other.name,
                            ticked,
                        });
                    }
                }
                self.also = offered;
                self.filled = Some(primary.path.trim().to_string());
                self.outcome = Outcome::Found { reason };
                Answer::Filled(primary.path)
            }
            primary => {
                let candidates = primary
                    .into_iter()
                    .chain(suggestion.also)
                    .map(|c| plain_line(&c.name))
                    .collect();
                self.outcome = Outcome::NotSure { reason, candidates };
                Answer::Shown
            }
        }
    }

    pub fn toggle_also(&mut self, path: &str, ticked: bool) {
        if let Some(choice) = self.also.iter_mut().find(|a| a.path == path) {
            choice.ticked = ticked;
        }
    }

    /// False for an empty or repeated folder.
    pub fn add_folder(&mut self, path: &str) -> bool {
        let path = path.trim();
        let added = &mut self.folders.entry(self.host.clone()).or_default().added;
        if path.is_empty() || added.iter().any(|a| a == path) {
            return false;
        }
        added.push(path.to_string());
        true
    }

    pub fn remove_folder(&mut self, path: &str) {
        if let Some(folders) = self.folders.get_mut(&self.host) {
            folders.added.retain(|a| a != path);
        }
    }

    /// What stands in the field for a folder on another computer.
    pub fn typed_folder(&self) -> String {
        self.here().typed
    }

    pub fn set_typed_folder(&mut self, text: &str) {
        self.folders.entry(self.host.clone()).or_default().typed = text.to_string();
    }

    /// Puts what was typed on the list and empties the field.
    pub fn add_typed_folder(&mut self) {
        let typed = self.typed_folder();
        self.add_folder(&typed);
        self.set_typed_folder("");
    }

    fn here(&self) -> HostFolders {
        self.folders.get(&self.host).cloned().unwrap_or_default()
    }

    /// Ticked repositories, then added folders, as the owner sees them. The suggested repositories
    /// are on this computer, so another host gets only the folders named for it.
    pub fn chosen_folders(&self) -> Vec<String> {
        let ticked = self
            .also
            .iter()
            .filter(|a| a.ticked && !self.remote())
            .map(|a| a.path.clone());
        let mut chosen: Vec<String> = ticked.collect();
        let mut here = self.here();
        here.added.push(here.typed.trim().to_string());
        for path in here.added {
            if !path.is_empty() && !chosen.contains(&path) {
                chosen.push(path);
            }
        }
        chosen
    }

    pub fn view(&self) -> SuggestView {
        let mut view = SuggestView {
            added: self.here().added,
            typed_on: self.remote().then(|| self.host.clone()),
            ..Default::default()
        };
        if self.remote() {
            return view;
        }
        view.looking = self.outstanding.is_some();
        view.also = self.also.clone();
        match &self.outcome {
            Outcome::Nothing => {}
            Outcome::Found { reason } => {
                view.reason = Some(reason.clone()).filter(|r| !r.is_empty())
            }
            Outcome::NotSure { reason, candidates } => {
                view.not_sure = Some(NOT_SURE);
                view.reason = Some(reason.clone()).filter(|r| !r.is_empty());
                view.candidates = Some(candidates.join(", ")).filter(|c| !c.is_empty());
                view.also.clear();
            }
            Outcome::Problem(problem) => view.problem = Some(problem.clone()),
        }
        view
    }
}

/// Text that came from outside as one plain line: line breaks and control characters become
/// spaces. It is never markup, so nothing is escaped or parsed.
pub fn one_line(text: &str) -> String {
    let spaced: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    spaced.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// `one_line`, cut at the 200 characters Core allows for a reason.
pub fn plain_line(text: &str) -> String {
    one_line(text).chars().take(REASON_LIMIT).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::RpcError;

    fn repo(name: &str) -> RepoCandidate {
        RepoCandidate {
            path: format!("/home/dev/{name}"),
            name: name.into(),
        }
    }

    fn suggestion(confidence: SuggestConfidence, primary: Option<&str>) -> WorkspaceSuggestion {
        WorkspaceSuggestion {
            primary: primary.map(repo),
            also: vec![repo("infra-modules"), repo("docs")],
            confidence,
            reason: "The ticket names the billing service.".into(),
            method: SuggestMethod::Agent,
            problem: None,
        }
    }

    fn asked(field: &mut SuggestionField) -> SuggestRequest {
        field.begin().expect("an inbox item is asked about at once")
    }

    #[test]
    fn an_inbox_item_is_asked_about_at_once_by_its_id() {
        let mut field = SuggestionField::for_item("item-1");
        let request = asked(&mut field);
        assert_eq!(request.source_item_id.as_deref(), Some("item-1"));
        assert_eq!(request.text, None);
        assert!(field.view().looking);
    }

    #[test]
    fn typed_text_is_asked_about_only_after_the_pause_and_from_twenty_characters() {
        let mut field = SuggestionField::for_typing();
        assert_eq!(field.text_changed("too short"), None);
        assert_eq!(field.typing_paused(0), None);
        assert!(!field.view().looking);
        let version = field
            .text_changed("Fix the rounding of invoices")
            .expect("long enough");
        let request = field.typing_paused(version).expect("pause over");
        assert_eq!(
            request.text.as_deref(),
            Some("Fix the rounding of invoices")
        );
        assert_eq!(request.source_item_id, None);
        assert!(field.view().looking);
    }

    #[test]
    fn typing_on_cancels_the_pause_and_an_answer_for_the_older_text() {
        let mut field = SuggestionField::for_typing();
        let v1 = field.text_changed("Fix the rounding of invoices").unwrap();
        let first = field.typing_paused(v1).unwrap();
        let v2 = field
            .text_changed("Fix the rounding of invoices in EU")
            .unwrap();
        assert_eq!(field.typing_paused(v1), None, "the first pause is over");
        assert!(!field.view().looking, "nothing is outstanding while typing");
        let late = field.answer(
            first.ticket,
            Ok(suggestion(SuggestConfidence::High, Some("billing"))),
        );
        assert_eq!(late, Answer::Ignored);
        let second = field.typing_paused(v2).unwrap();
        assert_eq!(
            field.answer(
                second.ticket,
                Ok(suggestion(SuggestConfidence::High, Some("billing")))
            ),
            Answer::Filled("/home/dev/billing".into())
        );
    }

    #[test]
    fn deleting_back_below_the_minimum_stops_asking() {
        let mut field = SuggestionField::for_typing();
        let v = field.text_changed("Fix the rounding of invoices").unwrap();
        let request = field.typing_paused(v).unwrap();
        assert_eq!(field.text_changed("Fix"), None);
        assert_eq!(
            field.answer(
                request.ticket,
                Ok(suggestion(SuggestConfidence::High, Some("billing")))
            ),
            Answer::Ignored
        );
    }

    #[test]
    fn high_and_medium_confidence_fill_the_field_with_the_reason() {
        for confidence in [SuggestConfidence::High, SuggestConfidence::Medium] {
            let mut field = SuggestionField::for_item("i");
            let request = asked(&mut field);
            let answer = field.answer(request.ticket, Ok(suggestion(confidence, Some("billing"))));
            assert_eq!(answer, Answer::Filled("/home/dev/billing".into()));
            let view = field.view();
            assert!(!view.looking);
            assert_eq!(
                view.reason.as_deref(),
                Some("The ticket names the billing service.")
            );
            assert_eq!(view.not_sure, None);
        }
    }

    #[test]
    fn low_or_no_confidence_fills_nothing_and_shows_the_candidates_as_a_hint() {
        for confidence in [SuggestConfidence::Low, SuggestConfidence::None] {
            let mut field = SuggestionField::for_item("i");
            let request = asked(&mut field);
            let answer = field.answer(request.ticket, Ok(suggestion(confidence, Some("billing"))));
            assert_eq!(answer, Answer::Shown);
            let view = field.view();
            assert_eq!(view.not_sure, Some("Not sure which repository this needs"));
            assert_eq!(
                view.candidates.as_deref(),
                Some("billing, infra-modules, docs")
            );
            assert!(view.also.is_empty(), "nothing is offered for a guess");
        }
    }

    #[test]
    fn high_confidence_without_a_repository_is_not_a_suggestion() {
        let mut field = SuggestionField::for_item("i");
        let request = asked(&mut field);
        let answer = field.answer(
            request.ticket,
            Ok(suggestion(SuggestConfidence::High, None)),
        );
        assert_eq!(answer, Answer::Shown);
        assert!(field.view().not_sure.is_some());
    }

    #[test]
    fn a_problem_is_one_quiet_line_and_fills_nothing() {
        let mut field = SuggestionField::for_item("i");
        let request = asked(&mut field);
        let mut answer = suggestion(SuggestConfidence::None, None);
        answer.method = SuggestMethod::None;
        answer.problem = Some("Claude Code did not answer in 25 seconds.".into());
        answer.reason = String::new();
        assert_eq!(field.answer(request.ticket, Ok(answer)), Answer::Shown);
        let view = field.view();
        assert_eq!(
            view.problem.as_deref(),
            Some("Claude Code did not answer in 25 seconds.")
        );
        assert_eq!(view.not_sure, None);
        assert!(!view.looking);
    }

    #[test]
    fn a_core_without_the_method_or_a_failed_call_shows_nothing() {
        for error in [
            RpcError::Rpc {
                code: error_code::METHOD_NOT_FOUND,
                message: "method not found".into(),
            },
            RpcError::Disconnected,
            RpcError::Rpc {
                code: error_code::INTERNAL,
                message: "boom".into(),
            },
        ] {
            let mut field = SuggestionField::for_item("i");
            let request = asked(&mut field);
            assert_eq!(field.answer(request.ticket, Err(error)), Answer::Shown);
            assert_eq!(field.view(), SuggestView::default());
        }
    }

    #[test]
    fn an_answer_after_the_owner_chose_something_changes_nothing() {
        let mut field = SuggestionField::for_item("i");
        let request = asked(&mut field);
        field.repo_field_changed("/home/dev/mine");
        assert!(
            !field.view().looking,
            "no point in looking once the owner chose"
        );
        let answer = field.answer(
            request.ticket,
            Ok(suggestion(SuggestConfidence::High, Some("billing"))),
        );
        assert_eq!(answer, Answer::Ignored);
        assert_eq!(field.view().reason, None);
        assert!(field.view().also.is_empty());
    }

    #[test]
    fn choosing_another_workspace_counts_as_a_choice() {
        let mut field = SuggestionField::for_item("i");
        let request = asked(&mut field);
        field.owner_chose();
        assert_eq!(
            field.answer(
                request.ticket,
                Ok(suggestion(SuggestConfidence::High, Some("billing")))
            ),
            Answer::Ignored
        );
    }

    #[test]
    fn what_the_field_filled_in_is_not_taken_for_the_owners_edit() {
        let mut field = SuggestionField::for_typing();
        let v1 = field.text_changed("Fix the rounding of invoices").unwrap();
        let first = field.typing_paused(v1).unwrap();
        assert_eq!(
            field.answer(
                first.ticket,
                Ok(suggestion(SuggestConfidence::High, Some("billing")))
            ),
            Answer::Filled("/home/dev/billing".into())
        );
        field.repo_field_changed("/home/dev/billing");
        let v2 = field
            .text_changed("Fix the rounding of invoices in EU")
            .unwrap();
        assert!(
            field.typing_paused(v2).is_some(),
            "still the field's own text"
        );
        let v3 = field
            .text_changed("Fix the rounding of invoices in EU!")
            .unwrap();
        field.repo_field_changed("/home/dev/billing-v2");
        assert_eq!(field.typing_paused(v3), None, "the owner edited the field");
    }

    #[test]
    fn typed_text_is_not_sent_once_the_owner_chose_a_repository() {
        let mut field = SuggestionField::for_typing();
        let v = field.text_changed("Fix the rounding of invoices").unwrap();
        field.repo_field_changed("/home/dev/mine");
        assert_eq!(field.typing_paused(v), None);
    }

    #[test]
    fn nothing_arriving_after_the_window_closed_changes_anything() {
        let mut field = SuggestionField::for_item("i");
        let request = asked(&mut field);
        field.close();
        assert_eq!(
            field.answer(
                request.ticket,
                Ok(suggestion(SuggestConfidence::High, Some("billing")))
            ),
            Answer::Ignored
        );
    }

    #[test]
    fn an_answer_to_an_older_question_is_dropped() {
        let mut field = SuggestionField::for_typing();
        let v1 = field.text_changed("Fix the rounding of invoices").unwrap();
        let old = field.typing_paused(v1).unwrap();
        let v2 = field.text_changed("Fix the rounding of invoices!").unwrap();
        let new = field.typing_paused(v2).unwrap();
        assert_ne!(old.ticket, new.ticket);
        assert_eq!(
            field.answer(
                old.ticket,
                Ok(suggestion(SuggestConfidence::High, Some("billing")))
            ),
            Answer::Ignored
        );
        assert!(
            field.view().looking,
            "the newer question is still outstanding"
        );
    }

    #[test]
    fn other_repositories_are_offered_unticked_and_only_ticked_ones_are_chosen() {
        let mut field = SuggestionField::for_item("i");
        let request = asked(&mut field);
        field.answer(
            request.ticket,
            Ok(suggestion(SuggestConfidence::High, Some("billing"))),
        );
        let view = field.view();
        assert_eq!(
            view.also
                .iter()
                .map(|a| (a.name.as_str(), a.ticked))
                .collect::<Vec<_>>(),
            vec![("infra-modules", false), ("docs", false)]
        );
        assert!(field.chosen_folders().is_empty());
        field.toggle_also("/home/dev/docs", true);
        assert_eq!(field.chosen_folders(), vec!["/home/dev/docs".to_string()]);
    }

    #[test]
    fn the_main_repository_is_never_offered_as_another() {
        let mut field = SuggestionField::for_item("i");
        let request = asked(&mut field);
        let mut answer = suggestion(SuggestConfidence::High, Some("billing"));
        answer.also.insert(0, repo("billing"));
        field.answer(request.ticket, Ok(answer));
        assert!(field.view().also.iter().all(|a| a.name != "billing"));
    }

    #[test]
    fn added_folders_are_kept_once_and_follow_the_ticked_ones() {
        let mut field = SuggestionField::for_item("i");
        let request = asked(&mut field);
        field.answer(
            request.ticket,
            Ok(suggestion(SuggestConfidence::High, Some("billing"))),
        );
        field.toggle_also("/home/dev/docs", true);
        assert!(field.add_folder("/srv/shared"));
        assert!(!field.add_folder("/srv/shared"), "twice is once");
        assert!(!field.add_folder("  "));
        assert_eq!(
            field.chosen_folders(),
            vec!["/home/dev/docs".to_string(), "/srv/shared".to_string()]
        );
        field.remove_folder("/srv/shared");
        assert_eq!(field.chosen_folders(), vec!["/home/dev/docs".to_string()]);
    }

    #[test]
    fn a_second_answer_keeps_the_boxes_the_owner_ticked() {
        let mut field = SuggestionField::for_typing();
        let v1 = field.text_changed("Fix the rounding of invoices").unwrap();
        let first = field.typing_paused(v1).unwrap();
        field.answer(
            first.ticket,
            Ok(suggestion(SuggestConfidence::High, Some("billing"))),
        );
        field.toggle_also("/home/dev/docs", true);
        let v2 = field
            .text_changed("Fix the rounding of invoices in EU")
            .unwrap();
        let second = field.typing_paused(v2).unwrap();
        field.answer(
            second.ticket,
            Ok(suggestion(SuggestConfidence::High, Some("billing"))),
        );
        assert_eq!(field.chosen_folders(), vec!["/home/dev/docs".to_string()]);
    }

    #[test]
    fn a_remote_host_gets_no_question_no_boxes_and_only_the_folders_named_for_it() {
        let mut field = SuggestionField::for_item("i");
        let request = asked(&mut field);
        field.answer(
            request.ticket,
            Ok(suggestion(SuggestConfidence::High, Some("billing"))),
        );
        field.toggle_also("/home/dev/docs", true);
        field.add_folder("/home/dev/here");
        assert_eq!(field.set_host("build-box"), None);
        let view = field.view();
        assert_eq!(view.typed_on.as_deref(), Some("build-box"));
        assert!(view.also.is_empty() && view.added.is_empty());
        assert!(field.chosen_folders().is_empty());
        field.set_typed_folder(" ~/other ");
        assert_eq!(field.chosen_folders(), ["~/other"], "typed, not added");
        field.add_typed_folder();
        assert_eq!(
            (field.view().added, field.typed_folder()),
            (vec!["~/other".into()], String::new())
        );
        assert_eq!(field.chosen_folders(), ["~/other"]);
        field.set_host("another-box");
        assert!(field.chosen_folders().is_empty());
        field.set_host(LOCAL_HOST);
        assert_eq!(field.view().typed_on, None);
        assert_eq!(field.chosen_folders(), ["/home/dev/docs", "/home/dev/here"]);
        let mut typed = SuggestionField::for_typing();
        typed.set_host("build-box");
        let v = typed.text_changed("Fix the rounding of invoices").unwrap();
        assert_eq!(typed.typing_paused(v), None);
    }

    #[test]
    fn an_answer_in_flight_when_a_remote_host_is_chosen_is_dropped() {
        let mut field = SuggestionField::for_item("i");
        let request = asked(&mut field);
        field.set_host("build-box");
        assert_eq!(
            field.answer(
                request.ticket,
                Ok(suggestion(SuggestConfidence::High, Some("billing")))
            ),
            Answer::Ignored
        );
        assert!(!field.view().looking);
    }

    #[test]
    fn back_on_this_computer_an_unanswered_item_is_asked_about_again() {
        let mut field = SuggestionField::for_item("i");
        asked(&mut field);
        field.set_host("build-box");
        let again = field.set_host(LOCAL_HOST).expect("asked again");
        assert_eq!(again.source_item_id.as_deref(), Some("i"));
    }

    #[test]
    fn the_reason_is_one_line_of_at_most_two_hundred_characters_and_stays_plain_text() {
        let mut field = SuggestionField::for_item("i");
        let request = asked(&mut field);
        let mut answer = suggestion(SuggestConfidence::High, Some("billing"));
        answer.reason = format!(
            "<b>Bold</b> & <a href=\"x\">link</a>\nsecond line {}",
            "x".repeat(300)
        );
        field.answer(request.ticket, Ok(answer));
        let reason = field.view().reason.unwrap();
        assert!(reason.starts_with("<b>Bold</b> & <a href=\"x\">link</a> second line"));
        assert!(!reason.contains('\n'));
        assert_eq!(reason.chars().count(), 200);
    }
}
