//! The suggested repository of a new agent: when to ask Core and what to do with the answer. Pure
//! state, so the rules are tested without a display.
//!
//! The owner always wins: an answer never replaces something the owner typed or chose, and an
//! answer for text that has changed since is dropped. Creating the agent never waits for it.

use crate::error::RpcResult;
use std::time::Duration;
use switchyard_proto::*;

/// Typed text is only worth a suggestion from this length on.
pub const MIN_TYPED_CHARS: usize = 20;
/// How long typing must pause before the typed text is sent.
pub const TYPING_PAUSE: Duration = Duration::from_millis(1500);
pub const LOOKING: &str = "Finding the right repository\u{2026}";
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

    /// The computer the agent will run on. Another one gets no suggestion. Back on this computer
    /// an inbox item is asked about again if it never was answered.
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

    pub fn view(&self) -> SuggestView {
        let mut view = SuggestView::default();
        if self.remote() {
            return view;
        }
        view.looking = self.outstanding.is_some();
        match &self.outcome {
            Outcome::Nothing => {}
            Outcome::Found { reason } => {
                view.reason = Some(reason.clone()).filter(|r| !r.is_empty())
            }
            Outcome::NotSure { reason, candidates } => {
                view.not_sure = Some(NOT_SURE);
                view.reason = Some(reason.clone()).filter(|r| !r.is_empty());
                view.candidates = Some(candidates.join(", ")).filter(|c| !c.is_empty());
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
    fn a_remote_host_gets_no_question() {
        let mut field = SuggestionField::for_typing();
        field.set_host("build-box");
        let v = field.text_changed("Fix the rounding of invoices").unwrap();
        assert_eq!(field.typing_paused(v), None);
        assert_eq!(SuggestionField::for_item("i").set_host("build-box"), None);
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
