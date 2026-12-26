//! The kinds of agents: taken from Core, kept when unknown, and asked what they can do.

use app_core::agent_kinds::{self, Kind};
use app_core::client::ClientConfig;
use app_core::controller::Controller;
use app_core::forms::NewAgentForm;
use app_core::questions::{AgentAsk, AnswerControls, AskKind};
use app_core::state::{AppState, Programs};
use app_core::testing::{enable_kinds, sample_data, FakeCore, FakeData};
use app_core::viewmodel::{
    agent_kind_label, agent_notes, banner_for, opened_by_line, Banner, ProgramLine,
};
use serde_json::json;
use std::time::{Duration, Instant};
use switchyard_proto::*;

const WAIT: Duration = Duration::from_secs(10);

struct Rig {
    core: FakeCore,
    app: Controller,
    _dir: tempfile::TempDir,
}

impl Drop for Rig {
    fn drop(&mut self) {
        self.app.stop();
    }
}

fn rig(edit: impl FnOnce(&mut FakeData)) -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("core.sock");
    let mut data = sample_data();
    data.direct_terminal = true;
    edit(&mut data);
    let core = FakeCore::start(&socket, data);
    let app = Controller::new(ClientConfig::new(&socket));
    app.start();
    let rig = Rig {
        core,
        app,
        _dir: dir,
    };
    rig.until("the lists", |s| {
        s.loaded_once && s.settings.is_some() && !s.repos.is_empty()
    });
    rig
}

impl Rig {
    fn until(&self, what: &str, done: impl Fn(&AppState) -> bool) -> AppState {
        let start = Instant::now();
        loop {
            let state = self.app.snapshot();
            if done(&state) {
                return state;
            }
            assert!(start.elapsed() < WAIT, "waiting for {what}");
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

fn words(kinds: &[Kind]) -> Vec<&str> {
    kinds.iter().map(|k| k.word()).collect()
}

fn aider() -> kinds::KindOnWire {
    serde_json::from_value(json!({
        "wire": "aider", "name": "Aider", "program": "aider", "rules_file": "AGENTS.md",
        "home": "~/.aider", "abilities": {"answers": "telepathy", "steps": false, "new_one": "x"}
    }))
    .unwrap()
}

#[test]
fn with_three_kinds_three_are_offered_in_the_order_of_the_table() {
    let rig = rig(enable_kinds);
    let state = rig.until("the kinds", |s| agent_kinds::offered(s).len() == 3);
    assert_eq!(
        words(&agent_kinds::offered(&state)),
        ["claude", "codex", "opencode"]
    );
}

#[test]
fn an_older_core_is_not_asked_and_two_kinds_are_offered() {
    let rig = rig(|_| {});
    let state = rig.app.snapshot();
    assert_eq!(words(&agent_kinds::offered(&state)), ["claude", "codex"]);
    assert!(!rig
        .core
        .methods_called()
        .contains(&"agents.kinds".to_string()));
}

#[test]
fn a_session_of_an_unknown_kind_is_listed_under_the_name_core_gave_and_continued() {
    let rig = rig(|data| {
        enable_kinds(data);
        data.kinds.extra = vec![aider()];
        let id = data.sessions[0].id.clone();
        data.kinds.words.insert(id, "aider".into());
        data.sessions[0].state = SessionState::WaitingOnMe;
        data.sessions[0].waiting_reason = Some(WaitingReason::Interrupted);
    });
    let id = rig.core.data().sessions[0].id.clone();
    let state = rig.until("the kinds", |s| agent_kinds::offered(s).len() == 4);
    let session = &state.agents[&id];
    let kind = agent_kinds::kind_of(session);
    assert_eq!(kind.word(), "aider");
    assert_eq!(agent_kind_label(kind), "Aider");

    // An event of it is not lost either.
    let mut changed = serde_json::to_value(&rig.core.data().sessions[0]).unwrap();
    changed["agent"] = json!("aider");
    changed["name"] = json!("still here");
    rig.core
        .push_raw_event(json!({"type": "session_changed", "data": changed}));
    let state = rig.until("the event", |s| s.agents[&id].name == "still here");
    assert_eq!(agent_kinds::kind_of(&state.agents[&id]).word(), "aider");

    let (tx, rx) = std::sync::mpsc::channel();
    rig.app.continue_agent(&id, move |r| {
        let _ = tx.send(r);
    });
    let continued = rx.recv_timeout(WAIT).unwrap().expect("continued");
    assert_eq!(agent_kinds::kind_of(&continued).word(), "aider");
}

#[test]
fn a_new_agent_of_an_unknown_kind_is_sent_by_its_word() {
    let rig = rig(|data| {
        enable_kinds(data);
        data.kinds.extra = vec![aider()];
    });
    let state = rig.until("the kinds", |s| agent_kinds::offered(s).len() == 4);
    let mut form = NewAgentForm::new(state.settings.as_ref().unwrap());
    form.repo_path = "/srv/app".into();
    form.agent = Kind::from_word("aider");
    let request = form.to_request().unwrap();
    assert_eq!(request.remote_control, None);
    let sent = agent_kinds::create_params(&request, form.agent);
    assert_eq!(sent["agent"], "aider");
}

#[test]
fn a_default_agent_of_an_unknown_kind_is_read_and_saved_by_its_word() {
    let rig = rig(|data| {
        enable_kinds(data);
        data.kinds.extra = vec![aider()];
        data.kinds.default_agent = Some("aider".into());
    });
    let state = rig.until("the settings", |s| s.settings.is_some());
    assert_eq!(state.default_agent().word(), "aider");

    let settings = state.settings.clone().unwrap();
    let save = |draft: Settings, agent: Option<Kind>| {
        let (tx, rx) = std::sync::mpsc::channel();
        rig.app
            .save_settings_with_agent(draft, settings.clone(), agent, move |r| {
                let _ = tx.send(r);
            });
        rx.recv_timeout(WAIT).unwrap().expect("saved");
        rig.core.last_params("settings.save").unwrap()
    };
    // Another setting is saved: the default agent stays as it is.
    let mut draft = settings.clone();
    draft.poll_interval_seconds += 30;
    let sent = save(draft.clone(), None);
    assert_eq!(
        sent["settings"],
        json!({"poll_interval_seconds": draft.poll_interval_seconds})
    );
    let sent = save(settings.clone(), Some(Kind::from_word("codex")));
    assert_eq!(sent["settings"], json!({"default_agent": "codex"}));
}

#[test]
fn what_a_kind_cannot_do_comes_from_the_table() {
    assert!(agent_kinds::can(
        Kind::from_word("claude"),
        "remote_control"
    ));
    let open = Kind::from_word("opencode");
    assert!(!agent_kinds::can(open, "remote_control"));
    assert!(!agent_kinds::takes_pictures(open));
    assert_eq!(
        agent_kinds::start_notes(open),
        [
            "OpenCode uses its own default model.",
            "Not yet for OpenCode: limits, search, steps."
        ]
    );
    assert!(agent_kinds::start_notes(Kind::from_word("codex")).is_empty());
    assert_eq!(agent_kind_label(Kind::from_word("nobody")), "nobody");
}

fn permission() -> AgentAsk {
    AgentAsk {
        key: "q1".into(),
        question_id: Some("q1".into()),
        kind: AskKind::Permission,
        title: "Run a command".into(),
        text: None,
        detail: Some("ls".into()),
        questions: vec![],
        yes_no: false,
        asker: None,
        place: None,
        incomplete: false,
        brief: false,
    }
}

#[test]
fn a_permission_of_opencode_is_allowed_or_denied_and_nothing_is_typed() {
    let controls = AnswerControls::of(
        &permission(),
        Kind::from_word("opencode"),
        false,
        false,
        false,
        &Default::default(),
    );
    let answers: Vec<_> = controls
        .buttons
        .iter()
        .map(|b| (b.answer.clone(), b.enabled))
        .collect();
    assert_eq!(
        answers,
        [(Answer::Yes { mode: None }, true), (Answer::No {}, true)]
    );
    // No field: what is written there would have to be typed into the terminal.
    assert!(controls.field.is_none() && controls.reason.is_none());
}

#[test]
fn a_kind_whose_way_of_answering_is_not_known_gets_no_buttons() {
    agent_kinds::learn(&[aider()]);
    let controls = AnswerControls::of(
        &permission(),
        Kind::from_word("aider"),
        true,
        false,
        false,
        &Default::default(),
    );
    assert!(controls.buttons.is_empty() && controls.field.is_none());
}

const BLIND: &str =
    "Switchyard cannot see what this agent does. It runs; answer it in its terminal.";
const UNSENT: &str =
    "Switchyard cannot see what this agent does. Your first message was not sent: type it in its terminal.";

#[test]
fn the_blind_banner_shows_while_core_gives_the_reason() {
    let mut session = sample_data().sessions[0].clone();
    session.state = SessionState::Running;
    session.waiting_reason = None;
    for sentence in [BLIND, UNSENT] {
        session.failure_reason = Some(sentence.into());
        assert_eq!(banner_for(&session), Some(Banner::Blind(sentence.into())));
    }
    session.failure_reason = None;
    assert_eq!(banner_for(&session), None);
}

#[test]
fn a_finished_agent_does_not_show_why_it_once_failed() {
    let mut session = sample_data().sessions[0].clone();
    session.waiting_reason = None;
    session.failure_reason = Some("claude was not found on this host.".into());
    session.state = SessionState::Done;
    assert_eq!(banner_for(&session), None);
    session.state = SessionState::Review;
    session.pr_url = Some("https://example.org/pr/1".into());
    assert!(matches!(banner_for(&session), Some(Banner::Review { .. })));
}

#[test]
fn the_agents_page_has_a_third_row_with_path_version_and_providers() {
    let rig = rig(enable_kinds);
    rig.app.load_programs();
    let state = rig.until("the programs and the check", |s| {
        matches!(s.programs, Programs::Loaded(_)) && s.local_check.is_some()
    });
    let open = Kind::from_word("opencode");
    assert_eq!(
        app_core::viewmodel::program_line(&state.programs, open),
        Some(ProgramLine::Fine(
            "Found: /home/dev/.local/bin/opencode".into()
        ))
    );
    let row = agent_kinds::check_row(state.local_check.as_deref(), open);
    assert_eq!(
        agent_kinds::check_line(open, row),
        Some(ProgramLine::Fine(
            "Version 2.6.7 \u{b7} 2 providers connected: anthropic, openrouter".into()
        ))
    );
}

#[test]
fn the_check_says_no_stored_login_too_old_and_an_older_runner() {
    let open = Kind::from_word("opencode");
    let row = |value: serde_json::Value| -> agent_kinds::CliRow {
        serde_json::from_value(value).unwrap()
    };
    let none = row(json!({"agent": "opencode", "found": true, "providers": []}));
    assert_eq!(
        agent_kinds::check_line(open, Some(&none)),
        Some(ProgramLine::Fine(
            "No stored login. Providers in your OpenCode configuration are not listed.".into()
        ))
    );
    let old = row(json!({"agent": "opencode", "found": true, "too_old": true}));
    assert_eq!(
        agent_kinds::check_line(open, Some(&old)),
        Some(ProgramLine::Problem(
            "This is OpenCode 1. Switchyard needs OpenCode 2.".into()
        ))
    );
    assert_eq!(
        agent_kinds::check_line(open, None),
        Some(ProgramLine::Problem(
            "Update Switchyard on this computer to use OpenCode.".into()
        ))
    );
}

#[test]
fn opencodes_usage_is_counted_under_its_own_name_with_the_note_about_cost() {
    let history: app_core::api_types::UsageHistory = serde_json::from_value(json!({
        "from": "2026-12-20", "to": "2026-12-20",
        "entries": [{"day": "2026-12-20", "session_id": "o", "model": "anthropic/opus",
                     "usage": {"input_tokens": 100, "output_tokens": 20,
                               "cache_read_tokens": 0, "cache_write_tokens": 0,
                               "estimated_cost_usd": 1.5}}],
        "sessions": [{"id": "o", "name": "x", "agent": "opencode", "state": "done"}]
    }))
    .unwrap();
    let report = app_core::usage::UsageReport::new(&history);
    let open = Kind::from_word("opencode");
    assert_eq!(
        report.tool_total(open, app_core::usage::Metric::Cost),
        Some(1.5)
    );
    assert_eq!(words(&report.tools()), ["claude", "codex", "opencode"]);
    assert_eq!(
        report.counted_note().as_deref(),
        Some("As OpenCode counts it.")
    );
    let text = app_core::usage::day_summary(&report.days[0], app_core::usage::Metric::Cost, false);
    assert!(text.contains("OpenCode $1.50"), "{text}");
}

/// A kind of which nothing says how it is answered.
fn mute() -> Kind {
    Kind::from_word("mute")
}

#[test]
fn a_kind_whose_way_of_answering_is_not_known_is_answered_in_its_terminal() {
    for kind in [AskKind::Permission, AskKind::Message, AskKind::Finished] {
        let ask = AgentAsk {
            kind,
            yes_no: true,
            ..permission()
        };
        let controls = AnswerControls::of(&ask, mute(), true, false, false, &Default::default());
        assert!(controls.buttons.is_empty(), "{kind:?}");
        assert!(
            controls.field.is_none() && controls.send.is_none(),
            "{kind:?}"
        );
        assert_eq!(
            controls.reason,
            Some("Answer it in its terminal."),
            "{kind:?}"
        );
    }
}

fn mute_and_asking(data: &mut FakeData) {
    enable_kinds(data);
    let session = &mut data.sessions[0];
    session.state = SessionState::WaitingOnMe;
    session.waiting_reason = Some(WaitingReason::Question);
    let question = serde_json::from_value(json!({
        "id": "q1", "kind": "permission", "title": "Run a command", "text": "",
        "yes_no": true, "position": 1, "count": 1, "asked_at": "2026-12-20T10:00:00Z"
    }))
    .unwrap();
    session.question = Some(question);
    let id = session.id.clone();
    data.kinds.words.insert(id, "mute".into());
}

#[test]
fn nothing_offers_yes_for_a_way_of_answering_that_is_not_known() {
    let rig = rig(mute_and_asking);
    let id = rig.core.data().sessions[0].id.clone();
    let mut state = rig.until("the kinds", |s| agent_kinds::offered(s).len() == 3);
    state.answers_supported = true;
    let session = &state.agents[&id];
    let ask = AgentAsk::of(session).expect("asks");
    let notice = app_core::asknotice::AskNotice::of(session, &ask, "x", true);
    assert!(notice.choices.is_empty(), "{:?}", notice.choices);
    let found = app_core::jump::results(&state, "yes", &[], &[], |_| true);
    let yes = found.iter().filter(|e| e.title.starts_with("Answer Yes"));
    assert!(!yes.into_iter().any(|e| e.title.contains(&session.name)));
}

#[test]
fn a_limit_stop_of_an_unknown_kind_does_not_lose_the_list() {
    let rig = rig(|data| {
        enable_kinds(data);
        data.kinds.extra = vec![aider()];
        data.sessions[0].limit_stop = Some(LimitStop {
            agent: AgentKind::Claude,
            window: None,
            resets_at: None,
            continued: 0,
        });
        let id = data.sessions[0].id.clone();
        data.kinds.words.insert(id, "aider".into());
    });
    let id = rig.core.data().sessions[0].id.clone();
    assert!(rig.app.snapshot().agents.contains_key(&id));
}

#[test]
fn an_interrupted_agent_keeps_continue_and_any_other_reason_is_shown_as_written() {
    let mut session = sample_data().sessions[0].clone();
    session.failure_reason = Some(BLIND.into());
    session.state = SessionState::WaitingOnMe;
    session.waiting_reason = Some(WaitingReason::Interrupted);
    assert_eq!(banner_for(&session), Some(Banner::Interrupted));
    session.state = SessionState::Running;
    session.waiting_reason = None;
    session.failure_reason = Some("Core said it otherwise.".into());
    assert_eq!(
        banner_for(&session),
        Some(Banner::Blind("Core said it otherwise.".into()))
    );
}

#[test]
fn the_blind_banner_goes_with_the_next_event() {
    let rig = rig(|data| {
        data.sessions[0].state = SessionState::Running;
        data.sessions[0].waiting_reason = None;
        data.sessions[0].question = None;
        data.sessions[0].failure_reason = Some(BLIND.into());
    });
    let id = rig.core.data().sessions[0].id.clone();
    let state = rig.app.snapshot();
    assert_eq!(
        banner_for(&state.agents[&id]),
        Some(Banner::Blind(BLIND.into()))
    );
    let mut next = rig.core.data().sessions[0].clone();
    next.failure_reason = None;
    rig.core.push_event(&Event::SessionChanged(next));
    rig.until("the event", |s| banner_for(&s.agents[&id]).is_none());
}

#[test]
fn a_table_that_could_not_be_read_is_asked_for_again() {
    let rig = rig(|data| {
        enable_kinds(data);
        data.failing_methods = vec!["agents.kinds".into()];
    });
    assert_eq!(agent_kinds::offered(&rig.app.snapshot()).len(), 2);
    rig.core.data().failing_methods.clear();
    rig.app.ask_kinds_again();
    rig.until("the kinds", |s| agent_kinds::offered(s).len() == 3);
}

#[test]
fn one_row_that_cannot_be_read_costs_only_itself() {
    let rig = rig(|data| {
        enable_kinds(data);
        data.kinds.raw = vec![json!({"wire": "odd", "name": 7})];
        data.kinds
            .programs
            .push(json!({"agent": "odd", "source": "teleport"}));
        let local = data.kinds.checks.get_mut("local").unwrap();
        local.push(json!({"agent": "odd", "found": "perhaps"}));
    });
    rig.app.load_programs();
    let state = rig.until("the lists", |s| {
        agent_kinds::offered(s).len() == 3
            && matches!(s.programs, Programs::Loaded(_))
            && s.local_check.is_some()
    });
    assert_eq!(state.local_check.unwrap().len(), 3);
}

#[test]
fn a_rule_file_of_an_unknown_kind_does_not_cost_the_others() {
    let rows: agent_kinds::Rows<RuleFile> = serde_json::from_value(json!([
        {"scope": "repo", "path": "/a/CLAUDE.md", "agent": "claude", "content": ""},
        {"scope": "repo", "path": "/a/AIDER.md", "agent": "aider", "content": ""}
    ]))
    .expect("the list reads");
    assert_eq!(rows.0.len(), 1);
}

#[test]
fn a_lane_of_an_unknown_kind_does_not_cost_the_timeline() {
    let answer = app_core::timeline::read(json!({
        "from": "2026-12-20T10:00:00Z", "to": "2026-12-20T11:00:00Z",
        "gaps": [], "at_once": [], "waited": {"seconds": 0, "added_seconds": 0},
        "lanes": [{"session_id": "s", "agent": "aider", "pieces": [], "marks": [],
            "worked_seconds": 0, "waited_seconds": 0, "your_turn_seconds": 0}]
    }));
    assert!(answer.is_ok(), "{:?}", answer.err());
}

const OPENCODE_ASKS_LESS: &str = "OpenCode runs commands and edits files without asking, unless your OpenCode configuration says otherwise.";

fn session_of(agent: AgentKind) -> Session {
    let mut session = sample_data().sessions[0].clone();
    session.agent = agent;
    session.opened_by = None;
    session
}

#[test]
fn the_notes_of_an_opencode_agent_say_that_it_does_not_ask() {
    let open = session_of(AgentKind::OpenCode);
    assert_eq!(agent_notes(&open).as_deref(), Some(OPENCODE_ASKS_LESS));
    assert_eq!(agent_notes(&session_of(AgentKind::Claude)), None);
}

#[test]
fn an_agent_says_who_opened_it() {
    let mut by_agent = session_of(AgentKind::OpenCode);
    by_agent.opened_by = Some(OpenedBy {
        agent: Some("planner".into()),
        host: "local".into(),
    });
    assert_eq!(
        opened_by_line(&by_agent).as_deref(),
        Some("Opened by the agent planner")
    );
    assert_eq!(
        agent_notes(&by_agent),
        Some(format!("{OPENCODE_ASKS_LESS}\nOpened by the agent planner"))
    );

    let mut by_program = session_of(AgentKind::Codex);
    by_program.opened_by = Some(OpenedBy {
        agent: None,
        host: "local".into(),
    });
    assert_eq!(
        opened_by_line(&by_program).as_deref(),
        Some("Not opened in the app")
    );
    assert_eq!(
        agent_notes(&by_program).as_deref(),
        Some("Not opened in the app")
    );

    assert_eq!(opened_by_line(&session_of(AgentKind::Codex)), None);
}

#[test]
fn an_older_cores_row_falls_back_to_the_built_in_sentence() {
    let older: kinds::KindOnWire = serde_json::from_value(json!({
        "wire": "opencode", "name": "OpenCode", "program": "opencode", "rules_file": "AGENTS.md",
        "home": "~/.config/opencode", "abilities": {"answers": "telepathy"}
    }))
    .unwrap();
    agent_kinds::learn(&[older]);
    assert_eq!(
        agent_kinds::asks_less(Kind::OPENCODE).as_deref(),
        Some(OPENCODE_ASKS_LESS)
    );
    assert_eq!(agent_kinds::asks_less(Kind::CLAUDE), None);
}
