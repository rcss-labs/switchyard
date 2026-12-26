//! The cases of `QuestionModelTests`, `ScrollbackSearchTests` and the typing cases of
//! `QuestionStoreTests` of the Mac app.

use super::*;
use chrono::Utc;
use switchyard_proto::{AgentKind, Question, QuestionOption};

fn question(id: &str, kind: QuestionKind, title: &str, text: &str) -> Question {
    Question {
        id: id.into(),
        kind,
        title: title.into(),
        text: text.into(),
        detail: None,
        yes_no: false,
        questions: vec![],
        from: None,
        dialog: None,
        dialog_command: None,
        incomplete: false,
        brief: false,
        position: 1,
        count: 1,
        asked_at: Utc::now(),
    }
}

fn permission() -> Question {
    Question {
        detail: Some("ls -la".into()),
        yes_no: true,
        ..question(
            "q1",
            QuestionKind::Permission,
            "Wants to run a command",
            "Lists the files",
        )
    }
}

fn plan() -> Question {
    question("q2", QuestionKind::Plan, "Has a plan for you", "1. Do it")
}

fn asked(text: &str, multi: bool, options: &[&str]) -> AskedQuestion {
    AskedQuestion {
        question: text.into(),
        header: String::new(),
        multi,
        options: options
            .iter()
            .map(|o| QuestionOption {
                label: o.to_string(),
                description: String::new(),
            })
            .collect(),
    }
}

fn one() -> Question {
    Question {
        questions: vec![asked("Which database?", false, &["DocumentDB", "Mongo"])],
        ..question(
            "q3",
            QuestionKind::Choice,
            "Which database?",
            "Which database?",
        )
    }
}

fn two() -> Question {
    Question {
        questions: vec![
            asked("Which region?", false, &["eu-west-1", "us-east-1"]),
            asked("What to add?", true, &["Alarms", "Backups", "Logs"]),
        ],
        ..question("q4", QuestionKind::Choice, "Which region?", "Which region?")
    }
}

fn message() -> Question {
    Question {
        yes_no: true,
        ..question(
            "q5",
            QuestionKind::Message,
            "Should I apply it?",
            "Should I apply it?",
        )
    }
}

fn session(question: Option<Question>, reason: Option<WaitingReason>) -> Session {
    let mut s = crate::testing::sample_data().sessions[0].clone();
    s.id = "s".into();
    s.agent = AgentKind::Claude;
    s.state = SessionState::WaitingOnMe;
    s.waiting_reason = reason;
    s.question = question;
    s.last_message = None;
    s
}

fn waiting(q: Question) -> Session {
    let reason = if q.kind == QuestionKind::Message {
        WaitingReason::Question
    } else {
        WaitingReason::Terminal
    };
    session(Some(q), Some(reason))
}

fn ask(q: Question) -> AgentAsk {
    AgentAsk::of(&waiting(q)).expect("something is asked")
}

fn controls(ask: &AgentAsk, can_type: bool, draft: &AnswerDraft) -> AnswerControls {
    AnswerControls::of(ask, AgentKind::Claude, can_type, false, false, draft)
}

fn typed(text: &str) -> AnswerDraft {
    AnswerDraft {
        text: text.into(),
        ..Default::default()
    }
}

fn titles(c: &AnswerControls) -> Vec<&str> {
    c.buttons.iter().map(|b| b.title).collect()
}

fn answers(c: &AnswerControls) -> Vec<Answer> {
    c.buttons.iter().map(|b| b.answer.clone()).collect()
}

const YES: Answer = Answer::Yes { mode: None };

fn auto() -> Answer {
    Answer::Yes {
        mode: Some("auto".into()),
    }
}

#[test]
fn the_bar_says_what_the_agent_wants() {
    for q in [permission(), plan(), one(), message()] {
        let title = q.title.clone();
        assert_eq!(ask(q).title, title);
    }
    use WaitingReason::*;
    assert_eq!(words(&waiting(permission())), "Wants to run a command");
    assert_eq!(words(&session(None, Some(Question))), "Finished, your turn");
    assert_eq!(
        words(&session(None, Some(Terminal))),
        "Asks something in its terminal"
    );
    assert_eq!(
        words(&session(None, Some(Interrupted))),
        "Stopped in the middle of its work"
    );
    assert_eq!(words(&session(None, None)), "Waiting for you");
    assert_eq!(short_words(&waiting(one())), "Asks you");
    assert_eq!(short_words(&waiting(message())), "Asks you");
    assert_eq!(short_words(&waiting(plan())), "Has a plan for you");
    assert_eq!(AgentAsk::of(&session(None, Some(Interrupted))), None);
    let mut running = session(None, None);
    running.state = SessionState::Running;
    assert_eq!(AgentAsk::of(&running), None);
}

#[test]
fn the_dropdown_shows_what_is_asked_once() {
    let mut q = Question {
        from: Some("Explore".into()),
        position: 2,
        count: 3,
        ..permission()
    };
    let a = ask(q.clone());
    assert_eq!(a.text.as_deref(), Some("Lists the files"));
    assert_eq!(a.detail.as_deref(), Some("ls -la"));
    assert_eq!(a.place.as_deref(), Some("2 of 3"));
    assert_eq!(a.asker.as_deref(), Some("Explore"));
    q.text = q.title.clone();
    assert_eq!(ask(q).text, None);
    assert_eq!(ask(permission()).place, None);
    assert_eq!(ask(one()).text, None, "each question has its options");
    assert_eq!(ask(one()).questions, one().questions);
    let mut s = session(None, Some(WaitingReason::Question));
    s.last_message = Some("All done.".into());
    let finished = AgentAsk::of(&s).unwrap();
    assert_eq!(
        (
            finished.kind,
            finished.text.as_deref(),
            finished.question_id
        ),
        (AskKind::Finished, Some("All done."), None)
    );
    assert_eq!(finished.key, "finished");
    let terminal = AgentAsk::of(&session(None, Some(WaitingReason::Terminal))).unwrap();
    assert_eq!(terminal.kind, AskKind::Terminal);
    assert_eq!(ask(permission()).key, "q1");
}

#[test]
fn a_permission_offers_yes_no_and_another_way() {
    let c = controls(&ask(permission()), true, &AnswerDraft::default());
    assert_eq!(titles(&c), ["Yes", "No"]);
    assert_eq!(answers(&c), [YES, Answer::No {}]);
    assert!(c.buttons[0].primary && !c.buttons[1].primary);
    assert!(c.buttons.iter().all(|b| b.enabled));
    assert_eq!(
        c.field.as_ref().unwrap().placeholder,
        "No, do this instead…"
    );
    assert!(!c.send.unwrap().enabled);
    let c = controls(
        &ask(permission()),
        true,
        &typed("  use ls\u{1b}[31m\r\nplease \n"),
    );
    let send = c.send.unwrap();
    assert!(send.enabled);
    assert_eq!(send.answer, Answer::Text("use ls[31m\nplease".into()));
}

fn incomplete() -> Question {
    Question {
        incomplete: true,
        ..permission()
    }
}

#[test]
fn an_incomplete_permission_offers_no_yes_and_says_so() {
    let a = ask(incomplete());
    assert!(a.incomplete);
    for can_type in [true, false] {
        let c = controls(&a, can_type, &AnswerDraft::default());
        assert_eq!(titles(&c), ["No"]);
        assert_eq!(answers(&c), [Answer::No {}]);
    }
    let c = controls(&a, true, &AnswerDraft::default());
    assert_eq!(c.reason, Some("Answer Yes in the terminal."));
}

#[test]
fn an_ordinary_permission_keeps_yes_whatever_yes_no_says() {
    let q = Question {
        yes_no: false,
        ..permission()
    };
    let a = ask(q);
    assert!(!a.incomplete);
    let c = controls(&a, true, &AnswerDraft::default());
    assert_eq!(titles(&c), ["Yes", "No"]);
}

#[test]
fn a_plan_offers_the_two_ways_to_go_on() {
    let c = controls(&ask(plan()), true, &AnswerDraft::default());
    assert_eq!(titles(&c), ["Yes, auto mode", "Yes, ask me about edits"]);
    assert_eq!(answers(&c), [auto(), YES]);
    assert_eq!(c.field.unwrap().placeholder, "What should change?");
}

#[test]
fn a_message_has_yes_and_no_only_when_they_answer_it() {
    let c = controls(&ask(message()), true, &AnswerDraft::default());
    assert_eq!(titles(&c), ["Yes", "No"]);
    let open = Question {
        yes_no: false,
        ..message()
    };
    let c = controls(&ask(open), true, &AnswerDraft::default());
    assert!(c.buttons.is_empty());
    assert_eq!(c.field.unwrap().placeholder, "Your answer…");
    let finished = AgentAsk::of(&session(None, Some(WaitingReason::Question))).unwrap();
    let c = controls(&finished, true, &AnswerDraft::default());
    assert_eq!(c.field.unwrap().placeholder, "Write the next message…");
    let terminal = AgentAsk::of(&session(None, Some(WaitingReason::Terminal))).unwrap();
    assert_eq!(
        controls(&terminal, true, &AnswerDraft::default()),
        AnswerControls::default()
    );
}

#[test]
fn one_question_with_one_choice_is_sent_by_the_click() {
    let a = ask(one());
    let c = controls(&a, true, &AnswerDraft::default());
    assert!(c.sends_on_pick && c.choices_enabled && c.field.is_none() && c.buttons.is_empty());
    assert!(!c.send.unwrap().enabled);
    let mut d = AnswerDraft::default();
    d.pick("DocumentDB", 0, false);
    d.set_own("Aurora instead", 0, false);
    let chosen = |d: &AnswerDraft| d.choices(&one().questions).unwrap()["Which database?"].clone();
    assert_eq!(
        chosen(&d),
        "Aurora instead",
        "an own answer takes the choice's place"
    );
    d.pick("Mongo", 0, false);
    assert_eq!(chosen(&d), "Mongo");
}

#[test]
fn several_questions_are_sent_when_all_are_answered() {
    let a = ask(two());
    assert!(!controls(&a, true, &AnswerDraft::default()).sends_on_pick);
    let mut d = AnswerDraft::default();
    d.pick("eu-west-1", 0, false);
    assert!(!controls(&a, true, &d).send.unwrap().enabled);
    for label in ["Logs", "Alarms", "Backups", "Backups"] {
        d.pick(label, 1, true);
    }
    d.set_own(" dashboards ", 1, true);
    // The options' own order, however they were clicked.
    let send = controls(&a, true, &d).send.unwrap();
    assert!(send.enabled);
    assert_eq!(
        send.answer,
        Answer::Choices(BTreeMap::from([
            ("Which region?".into(), "eu-west-1".into()),
            ("What to add?".into(), "Alarms, Logs, dashboards".into()),
        ]))
    );
}

#[test]
fn with_the_terminal_elsewhere_only_what_needs_no_typing_works() {
    let x = typed("x");
    let claude = controls(&ask(permission()), false, &x);
    assert!(claude.buttons.iter().all(|b| b.enabled));
    assert!(!claude.field.unwrap().enabled && !claude.send.unwrap().enabled);
    assert!(claude.reason.is_some());
    let codex = AnswerControls::of(
        &ask(permission()),
        AgentKind::Codex,
        false,
        false,
        false,
        &x,
    );
    assert!(codex.buttons.iter().all(|b| !b.enabled));
    assert!(!codex.field.unwrap().enabled && codex.reason.is_some());
    assert!(controls(&ask(one()), false, &x).choices_enabled);
    let m = controls(&ask(message()), false, &x);
    assert!(m.buttons.iter().all(|b| !b.enabled) && !m.field.unwrap().enabled);
    assert_eq!(controls(&ask(permission()), true, &x).reason, None);
}

#[test]
fn nothing_can_be_clicked_twice_or_without_a_hook() {
    let a = ask(permission());
    let x = typed("x");
    for (terminal_only, busy) in [(false, true), (true, false)] {
        let c = AnswerControls::of(&a, AgentKind::Claude, true, terminal_only, busy, &x);
        assert!(c.buttons.iter().all(|b| !b.enabled));
        assert!(!c.field.is_some_and(|f| f.enabled) && !c.send.is_some_and(|s| s.enabled));
        assert!(!c.choices_enabled);
    }
    let c = AnswerControls::of(&a, AgentKind::Claude, true, true, false, &x);
    assert!(c.buttons.is_empty(), "only Show in terminal is offered");
}

#[test]
fn a_step_this_app_does_not_know_stops_all_of_them() {
    let steps = [
        Step::Key("escape".into()),
        Step::Wait("prompt".into()),
        Step::Paste("do this\ninstead".into()),
        Step::Key("enter".into()),
        Step::Key("y".into()),
    ];
    assert_eq!(
        terminal_steps(&steps),
        Some(vec![
            TerminalStep::Key(TerminalKey::Escape),
            TerminalStep::WaitForPrompt,
            TerminalStep::Paste("do this\ninstead".into()),
            TerminalStep::Key(TerminalKey::Enter),
            TerminalStep::Key(TerminalKey::Y),
        ])
    );
    for bad in [Step::Key("tab".into()), Step::Wait("moon".into())] {
        assert_eq!(terminal_steps(&[Step::Key("y".into()), bad]), None);
    }
}

const HERE: Facts = Facts {
    here: true,
    dialog: false,
    at_prompt: true,
};

fn text_steps() -> Vec<TerminalStep> {
    vec![
        TerminalStep::WaitForPrompt,
        TerminalStep::Paste("use find\ninstead".into()),
        TerminalStep::Key(TerminalKey::Enter),
    ]
}

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

fn failed(act: Act) -> String {
    match act {
        Act::Failed(why) => why,
        other => panic!("{other:?}"),
    }
}

#[test]
fn text_is_typed_after_the_agent_is_back_at_its_prompt_and_enter_a_little_later() {
    let mut t = Typing::new(text_steps());
    let busy = Facts {
        at_prompt: false,
        ..HERE
    };
    assert_eq!(t.next(ms(0), busy), Act::Sleep(ms(50)));
    assert_eq!(t.next(ms(400), busy), Act::Sleep(ms(50)));
    assert_eq!(
        t.next(ms(450), HERE),
        Act::Paste("use find\ninstead".into())
    );
    assert_eq!(t.next(ms(450), HERE), Act::Sleep(ms(120)));
    assert_eq!(t.next(ms(570), HERE), Act::Press(TerminalKey::Enter));
    assert_eq!(t.next(ms(570), HERE), Act::Done);
}

#[test]
fn nothing_is_typed_when_the_prompt_does_not_come() {
    let mut t = Typing::new(text_steps());
    let busy = Facts {
        at_prompt: false,
        ..HERE
    };
    assert_eq!(t.next(ms(100), busy), Act::Sleep(ms(50)));
    let why = failed(t.next(ms(5100), busy));
    assert!(
        why.starts_with("The text was not sent. The agent did not come back"),
        "{why}"
    );
}

/// Enter in a dialog that opened meanwhile would accept it.
#[test]
fn text_is_not_typed_into_another_question() {
    let dialog = Facts {
        dialog: true,
        ..HERE
    };
    let mut t = Typing::new(vec![
        TerminalStep::Paste("go on".into()),
        TerminalStep::Key(TerminalKey::Enter),
    ]);
    assert_eq!(t.next(ms(0), HERE), Act::Paste("go on".into()));
    assert_eq!(t.next(ms(0), HERE), Act::Sleep(ms(120)));
    let why = failed(t.next(ms(120), dialog));
    assert_eq!(
        why,
        "The text was not sent: the agent asks something else now."
    );
    let mut t = Typing::new(vec![TerminalStep::Paste("go on".into())]);
    failed(t.next(ms(0), dialog));
    // Codex's own dialog is answered with its keys.
    let mut t = Typing::new(vec![TerminalStep::Key(TerminalKey::Y)]);
    assert_eq!(t.next(ms(0), dialog), Act::Press(TerminalKey::Y));
}

#[test]
fn nothing_is_typed_into_another_terminal() {
    let gone = Facts {
        here: false,
        ..HERE
    };
    let mut t = Typing::new(vec![
        TerminalStep::Paste("yes".into()),
        TerminalStep::Key(TerminalKey::Enter),
    ]);
    assert_eq!(t.next(ms(0), HERE), Act::Paste("yes".into()));
    assert_eq!(t.next(ms(0), HERE), Act::Sleep(ms(120)));
    let why = failed(t.next(ms(120), gone));
    assert_eq!(
        why,
        "The text was not sent. This agent's terminal is not the one it was."
    );
    let mut t = Typing::new(vec![TerminalStep::Key(TerminalKey::Y)]);
    assert!(failed(t.next(ms(0), gone)).starts_with("The answer was not sent"));
}

#[test]
fn a_dialog_and_a_prompt_are_told_apart() {
    assert!(dialog_open(&waiting(permission())) && !at_prompt(&waiting(permission())));
    assert!(!dialog_open(&waiting(message())) && at_prompt(&waiting(message())));
    assert!(at_prompt(&session(None, Some(WaitingReason::Question))));
    assert!(!at_prompt(&session(None, Some(WaitingReason::Terminal))));
    let mut running = session(None, Some(WaitingReason::Question));
    running.state = SessionState::Running;
    assert!(!at_prompt(&running));
}

#[test]
fn core_says_why_an_answer_was_not_taken() {
    let rpc = |code| RpcError::Rpc {
        code,
        message: "the answer does not fit".into(),
    };
    assert_eq!(
        refusal(&rpc(-32009)),
        Refusal::Gone("That question was already answered. Nothing was sent.")
    );
    assert_eq!(
        refusal(&rpc(-32010)),
        Refusal::TerminalOnly(
            "Switchyard can no longer answer this one. Answer it in the terminal."
        )
    );
    assert_eq!(
        refusal(&rpc(-32602)),
        Refusal::Failed("The answer was not sent: the answer does not fit".into())
    );
}

#[test]
fn what_was_typed_stays_with_its_question() {
    let mut q = Questions::default();
    q.set_draft("s1", "p1", typed("half a sentence"));
    assert_eq!(q.draft("s1", "p1").text, "half a sentence");
    assert!(q.draft("s1", "p2").text.is_empty() && q.draft("s2", "p1").text.is_empty());
    q.set_draft("s1", "p1", AnswerDraft::default());
    assert!(q.draft("s1", "p1").text.is_empty());
}

#[test]
fn an_answer_is_busy_until_it_ends_and_a_failure_outlives_its_question() {
    let mut q = Questions::default();
    q.began("s1", "p1");
    assert!(q.is_busy("s1") && !q.is_busy("s2"));
    assert_eq!(q.phase("s1", "p1"), Phase::Sending);
    q.ended("s1", "p1", Phase::Sent);
    assert!(!q.is_busy("s1"));
    assert_eq!(q.phase("s1", "p1"), Phase::Sent);
    q.report(
        "s1",
        None,
        "The text was not sent.",
        &Answer::Text("use find".into()),
    );
    assert_eq!(q.draft("s1", "finished").text, "use find", "not lost");
    assert_eq!(
        q.phase("s1", "finished"),
        Phase::Failed("The text was not sent.".into())
    );
    q.seen("s1");
    assert_eq!(q.phase("s1", "finished"), Phase::Ready);
}

#[test]
fn another_question_starts_anew() {
    let mut q = Questions::default();
    let mut s = waiting(permission());
    assert!(q.note(&[&s]).is_empty(), "the first sight changes nothing");
    q.ended("s", "q1", Phase::Sent);
    assert!(q.note(&[&s]).is_empty());
    s.question = Some(plan());
    assert_eq!(q.note(&[&s]), ["s"]);
    assert_eq!(q.phase("s", "q1"), Phase::Ready);
    s.state = SessionState::Running;
    s.question = None;
    assert_eq!(q.note(&[&s]), ["s"]);
}

#[test]
fn a_key_in_the_terminal_ends_only_a_dialog_core_cannot_see() {
    for (q, told) in [
        (permission(), true),
        (plan(), true),
        (one(), false),
        (message(), false),
    ] {
        let mut questions = Questions::default();
        let s = waiting(q.clone());
        assert_eq!(questions.answered_in_terminal(&s, ""), told.then_some(q.id));
        assert_eq!(questions.answered_in_terminal(&s, ""), None, "once");
    }
}

/// A terminal of these rows: the screen to show can start at the last screen at the latest.
fn row(needle: &str, rows: &[&str], height: usize) -> Option<usize> {
    find_row(needle, rows.len(), height, |first, count| {
        rows[first..(first + count).min(rows.len())].join("\n")
    })
}

const SCREEN: [&str; 9] = [
    "> fix the alarm",
    "⏺ I changed the module. Should I apply it to dev now?",
    "  (that was the first time)",
    "",
    "⏺ Both plans are clean.",
    "  Should I apply it to",
    "  dev now?",
    "",
    "> ",
];

#[test]
fn a_question_is_found_where_it_last_begins() {
    for height in 1..=3 {
        assert_eq!(
            row("Should I apply it to dev now?", &SCREEN, height),
            Some(5)
        );
    }
}

#[test]
fn wrapping_indentation_and_markdown_do_not_hide_it() {
    let needle = "Both **plans** are `clean`. Should I apply it to dev now?";
    assert_eq!(row(needle, &SCREEN, 3), Some(4));
}

/// The CLI may print the end of a sentence another way (a link with its address, a table).
#[test]
fn the_beginning_is_enough() {
    let needle =
        "Both plans are clean. Should I apply it to [the dev account](https://example.com/x) now?";
    assert_eq!(row(needle, &SCREEN, 3), Some(4));
}

#[test]
fn what_is_on_the_last_screen_is_at_the_bottom() {
    assert_eq!(row("Should I apply it to dev now?", &SCREEN, 6), Some(3));
    assert_eq!(row("Should I apply it to dev now?", &SCREEN, 40), Some(0));
}

#[test]
fn what_is_not_there_is_not_found() {
    assert_eq!(row("Which region do you want?", &SCREEN, 3), None);
    assert_eq!(row("??", &SCREEN, 3), None);
    assert_eq!(row("Both plans", &[""], 3), None);
}

#[test]
fn a_long_scrollback_is_read_a_piece_at_a_time() {
    let mut rows: Vec<String> = (0..20_000).map(|i| format!("line {i}")).collect();
    rows[12_345] = "Is this the row?".into();
    let mut longest = 0;
    let found = find_row("Is this the row?", rows.len(), 50, |first, count| {
        longest = longest.max(count);
        rows[first..(first + count).min(rows.len())].join("\n")
    });
    assert_eq!(found, Some(12_345));
    assert!(longest <= 1000, "{longest}");
}

#[test]
fn an_answer_that_ends_a_question_is_followed_by_the_agents_next_one() {
    let mut q = Questions::default();
    let first = waiting(permission());
    let next = waiting(plan());
    let finished = session(None, Some(WaitingReason::Question));
    let key = ask(permission()).key;
    q.note(&[&first]);
    // Answered in the terminal or somewhere else: closed, as ever.
    assert!(!q.advances(&next));
    q.began("s", &key);
    assert!(!q.advances(&first), "still the same question");
    assert!(q.advances(&next), "while it is sent");
    q.ended("s", &key, Phase::Sent);
    assert!(q.advances(&next), "and after it was");
    // A turn that ended is not a question that was waiting.
    assert!(!q.advances(&finished));
}

const DIALOG: &str = "esc to cancel";

fn up(screen: &str) -> bool {
    screen_shows(screen, DIALOG)
}

#[test]
fn a_dialog_is_seen_in_the_last_five_lines_that_say_something() {
    assert!(up("Run it?\n  y yes   Esc to cancel\n\n\n\n\n\n\n"));
    assert!(up("  Press enter to confirm or esc to\n  cancel\n"));
    assert!(up("a\nESC TO CANCEL\nb\nc\n\nd\ne"));
    assert!(!up("esc to cancel\n1\n2\n\n3\n4\n5\n"), "only further up");
    assert!(!up("> \n"));
}

#[test]
fn a_key_waits_for_the_dialog_fifteen_seconds() {
    let there = Waiting {
        open: true,
        here: true,
        up: true,
    };
    let not_yet = Waiting { up: false, ..there };
    // Already there, and after some seconds.
    assert_eq!(dialog_wait(Duration::ZERO, there), Wait::Go);
    assert!(matches!(dialog_wait(ms(0), not_yet), Wait::Sleep(_)));
    assert!(matches!(dialog_wait(ms(14_900), not_yet), Wait::Sleep(_)));
    assert_eq!(dialog_wait(ms(9_000), there), Wait::Go);
    assert_eq!(
        dialog_wait(ms(15_000), not_yet),
        Wait::GiveUp("The question has not appeared in the terminal yet. Nothing was sent.")
    );
    // The question ended, or the owner left for another agent: nothing, and nothing to say.
    for gone in [
        Waiting {
            open: false,
            ..there
        },
        Waiting {
            here: false,
            ..there
        },
    ] {
        assert_eq!(dialog_wait(ms(100), gone), Wait::Drop);
    }
}

#[test]
fn a_key_of_the_owner_counts_only_while_the_dialog_is_up() {
    let mut q = Questions::default();
    let mut asked = permission();
    asked.dialog = Some(DIALOG.into());
    let s = waiting(asked);
    assert_eq!(q.answered_in_terminal(&s, "> run the tests"), None);
    assert_eq!(
        q.answered_in_terminal(&s, "1. Yes\nEsc to cancel"),
        Some("q1".into())
    );
    assert_eq!(q.answered_in_terminal(&s, "Esc to cancel"), None, "once");
}

#[test]
fn a_question_that_ends_while_the_key_waits_is_not_followed() {
    let mut q = Questions::default();
    let first = waiting(permission());
    let key = ask(permission()).key;
    q.note(&[&first]);
    q.wait("s", &key);
    assert!(q.is_busy("s"));
    assert_eq!(q.phase("s", &key), Phase::Waiting);
    // Nothing was sent, so this answer did not end it.
    assert!(!q.advances(&waiting(plan())));
}

fn codex(command: Option<&str>) -> Question {
    Question {
        dialog: Some(DIALOG.into()),
        dialog_command: command.map(str::to_string),
        // What is shown is not what is compared.
        detail: Some("/home/dev/main.tf".into()),
        ..permission()
    }
}

fn fits(screen: &str, command: Option<&str>) -> bool {
    dialog_is_up(screen, &codex(command))
}

fn dialog_of(command: &str) -> String {
    format!("  Would you like to run the following command?\n\n  $ {command}\n\n  y yes\n  Press enter to confirm or esc to cancel\n")
}

#[test]
fn the_dialog_is_the_one_of_the_questions_command() {
    let asked = Some("kubectl -n ci rollout restart deploy/runner");
    assert!(!fits(&dialog_of("rm -rf build"), asked), "another command");
    assert!(fits(
        &dialog_of("kubectl -n ci rollout restart deploy/runner"),
        asked
    ));
    // Wrapped: the line and those below it hold the command.
    assert!(fits(
        &dialog_of("kubectl -n ci rollout\n  restart deploy/runner"),
        asked
    ));
    // Core sends the first line of a command of several lines.
    assert!(fits(&dialog_of("set -e\n  make all"), Some("set -e")));
    assert!(!fits(&dialog_of("set -x"), Some("set -e")));
    // An edit has no command: an old `$ ` line on the screen is nothing to it.
    let edit = "  $ ls -la\n  Would you like to edit main.tf?\n  esc to cancel\n";
    assert!(fits(edit, None));
    // A command's header without such a line: not the dialog of a command that can be told apart.
    assert!(!fits(
        "  Would you like to run the following command?\n  esc to cancel\n",
        asked
    ));
    // The first rule still counts.
    assert!(!fits(
        "  $ kubectl -n ci rollout restart deploy/runner\n> ",
        asked
    ));
}

#[test]
fn a_key_under_another_questions_dialog_ends_nothing() {
    let mut q = Questions::default();
    let s = waiting(codex(Some("aws eks list-clusters")));
    assert_eq!(q.answered_in_terminal(&s, &dialog_of("ls -la")), None);
    assert_eq!(
        q.answered_in_terminal(&s, &dialog_of("aws eks list-clusters")),
        Some("q1".into())
    );
}

#[test]
fn two_commands_with_one_beginning_are_not_taken_for_each_other() {
    let (short, long) = ("rm -rf build", "rm -rf build/cache");
    assert!(!fits(&dialog_of(long), Some(short)), "more than was asked");
    assert!(!fits(&dialog_of(short), Some(long)), "less than was asked");
    assert!(fits(&dialog_of(short), Some(short)));
    assert!(fits(&dialog_of(long), Some(long)));
}

#[test]
fn only_the_last_command_on_the_screen_is_the_dialogs() {
    let screen = format!("  $ rm -rf build\n  done\n{}", dialog_of("ls -la"));
    assert!(!fits(&screen, Some("rm -rf build")), "an older line");
    assert!(fits(&screen, Some("ls -la")));
}

#[test]
fn a_long_wrapped_command_is_compared_by_its_beginning() {
    let command = format!("echo {}", "abcdefghij ".repeat(30));
    let wrapped = format!("echo {}", "abcdefghij\n  ".repeat(30));
    assert!(fits(&dialog_of(&wrapped), Some(&command)));
    // Only its first 120 letters and digits have to show.
    let cut = format!("echo {}…", "abcdefghij\n  ".repeat(13));
    assert!(fits(&dialog_of(&cut), Some(&command)));
}

#[test]
fn an_edit_is_not_answered_in_a_commands_dialog() {
    let command = "  Would you like to run the following command?\n\n  $ ls\n  esc to cancel\n";
    assert!(!fits(command, None));
    // Said long ago, above the last twelve lines: not the dialog that is up.
    let old = format!(
        "  Would you like to run the following command?\n{}  Would you like to edit main.tf?\n  esc to cancel\n",
        "  line\n".repeat(12)
    );
    assert!(fits(&old, None));
    let mut q = Questions::default();
    assert_eq!(q.answered_in_terminal(&waiting(codex(None)), command), None);
}

#[test]
fn an_answer_is_for_the_question_that_was_clicked() {
    let first = waiting(permission());
    let key = ask(permission()).key;
    assert!(still_asks(Some(&first), &key));
    assert!(!still_asks(Some(&waiting(plan())), &key), "another one");
    assert!(!still_asks(None, &key), "the agent is gone");
}

#[test]
fn an_answer_that_got_no_reply_may_have_arrived() {
    for (error, why) in [
        (
            RpcError::TimedOut,
            "Switchyard Core did not answer in time.",
        ),
        (
            RpcError::Disconnected,
            "The connection to Switchyard Core was lost.",
        ),
    ] {
        assert_eq!(
            refusal(&error),
            Refusal::Failed(format!(
                "{why} It is not known whether the answer arrived: look in the terminal."
            ))
        );
    }
}

#[test]
fn drafts_of_ended_sessions_are_dropped() {
    let mut q = Questions::default();
    let mut done = waiting(permission());
    done.id = "done".into();
    done.state = SessionState::Done;
    done.question = None;
    let open = waiting(permission());
    for id in ["s", "done", "gone"] {
        q.set_draft(id, "k", typed("half a sentence"));
    }
    q.note(&[&open, &done]);
    assert_eq!(q.draft("s", "k").text, "half a sentence");
    assert!(q.draft("done", "k").text.is_empty());
    assert!(q.draft("gone", "k").text.is_empty());
}

#[test]
fn the_latest_message_is_found_without_reading_the_whole_scrollback() {
    let mut rows: Vec<String> = (0..100_000).map(|i| format!("line {i}")).collect();
    rows[99_700] = "Is this the row?".into();
    rows[10] = "Is this the row?".into();
    let mut read = 0;
    let found = find_row("Is this the row?", rows.len(), 50, |first, count| {
        read += count;
        rows[first..(first + count).min(rows.len())].join("\n")
    });
    assert_eq!(found, Some(99_700));
    assert!(read <= 2000, "{read} rows read");
}

#[test]
fn a_message_across_two_pieces_of_the_scrollback_is_found() {
    let mut rows: Vec<String> = (0..3000).map(|i| format!("line {i}")).collect();
    // Pieces are counted from the end: this one is cut in two.
    rows[1999] = "Should I apply it".into();
    rows[2000] = "to the dev account now?".into();
    let found = find_row(
        "Should I apply it to the dev account now?",
        rows.len(),
        50,
        |first, count| rows[first..(first + count).min(rows.len())].join("\n"),
    );
    assert_eq!(found, Some(1999));
}

fn edit_dialog() -> String {
    "  Would you like to make the following edits?\n\n  main.tf (+1 -1)\n\n  esc to cancel\n".into()
}

#[test]
fn a_commands_answer_never_goes_to_an_edits_dialog() {
    assert!(!fits(&edit_dialog(), Some("ls -la")));
    let below_an_old_command = format!("  $ ls -la\n  done\n{}", edit_dialog());
    assert!(!fits(&below_an_old_command, Some("ls -la")));
}

#[test]
fn an_edits_answer_never_goes_to_a_commands_dialog() {
    assert!(!fits(&dialog_of("ls -la"), None));
    assert!(fits(&edit_dialog(), None));
}

#[test]
fn every_character_but_white_space_counts() {
    assert!(!fits(&dialog_of("rm -rf ./tmp"), Some("rm -rf /tmp")));
    assert!(!fits(&dialog_of("rm -rf /tmp"), Some("rm -rf ./tmp")));
    assert!(!fits(&dialog_of("make A"), Some("make a")));
    assert!(fits(&dialog_of("rm  -rf\n  ./tmp"), Some("rm -rf ./tmp")));
}

#[test]
fn a_command_above_the_header_is_an_old_one() {
    let screen =
        "  $ make all\n  done\n  Would you like to run the following command?\n\n  esc to cancel\n";
    assert!(!fits(screen, Some("make all")));
}

#[test]
fn a_long_command_that_pushed_its_head_off_the_screen_fits() {
    let screen = "  abcdefghij abcdefghij\n  abcdefghij\n  y yes\n  Press enter to confirm or esc to cancel\n";
    assert!(fits(screen, Some("echo abcdefghij abcdefghij abcdefghij")));
}

#[test]
fn a_wrapped_header_is_still_a_commands() {
    let screen = "  Would you like to run the\n  following command?\n\n  $ ls\n  esc to cancel\n";
    assert!(fits(screen, Some("ls")));
    assert!(!fits(screen, None));
}

#[test]
fn a_report_that_core_did_not_take_is_made_again_at_the_next_key() {
    let mut q = Questions::default();
    let s = waiting(permission());
    assert_eq!(q.answered_in_terminal(&s, ""), Some("q1".into()));
    q.not_told("q1");
    assert_eq!(q.answered_in_terminal(&s, ""), Some("q1".into()));
}

#[test]
fn what_is_remembered_of_an_ended_session_is_dropped() {
    let mut q = Questions::default();
    let open = waiting(permission());
    q.note(&[&open]);
    assert_eq!(q.answered_in_terminal(&open, ""), Some("q1".into()));
    q.note(&[]);
    // Neither what it asked nor that Core was told.
    assert!(q.note(&[&waiting(plan())]).is_empty());
    assert_eq!(q.answered_in_terminal(&open, ""), Some("q1".into()));
}

#[test]
fn what_core_sends_and_the_app_cannot_follow_may_have_arrived() {
    let lost = "It is not known whether the answer arrived: look in the terminal.";
    for refused in [refusal(&RpcError::Decode("x".into())), unknown_step()] {
        let Refusal::Failed(why) = &refused else {
            panic!("{refused:?}");
        };
        assert!(why.ends_with(lost), "{why}");
    }
}

#[test]
fn what_was_typed_for_a_question_that_ended_waits_for_the_finished_turn() {
    let mut data = crate::testing::sample_data();
    crate::testing::enable_questions(&mut data);
    let mut session = data
        .sessions
        .into_iter()
        .find(|s| s.id == "q-message")
        .unwrap();
    let id = session.id.clone();
    let key = AgentAsk::of(&session).unwrap().key;
    let mut questions = Questions::default();
    questions.note(&[&session]);
    questions.set_draft(
        &id,
        &key,
        AnswerDraft {
            text: "use the small one".into(),
            ..AnswerDraft::default()
        },
    );
    session.question.as_mut().unwrap().id = "another".into();
    questions.note(&[&session]);
    assert_eq!(questions.draft(&id, "another"), AnswerDraft::default());
    assert_eq!(questions.draft(&id, "finished").text, "use the small one");
}
