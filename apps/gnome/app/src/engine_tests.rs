//! The tabs of an agent's engines, the sheet of a switch and a paused conversation, in a real window
//! with a real terminal against the fake Core. Called from the one test that owns GTK
//! (`runterm::tests`).

use crate::panel_tests::{all, named, running_terminal, Page};
use crate::runterm::tests::{pump_until, pump_until_idle};
use adw::prelude::*;
use app_core::panel::Panel;
use app_core::testing::{enable_engine_switch, FakeData};
use chrono::{Duration, Utc};
use serde_json::json;
use switchyard_proto::*;
use vte::prelude::*;

/// An agent that works with Claude Code and has had no other engine.
fn one_engine(edit: impl FnOnce(&mut FakeData)) -> Page {
    Page::new(1200, |data| {
        enable_engine_switch(data);
        let s = &mut data.sessions[0];
        s.state = SessionState::Running;
        s.waiting_reason = None;
        s.question = None;
        edit(data);
    })
}

fn tab(value: serde_json::Value) -> EngineTab {
    serde_json::from_value(value).unwrap()
}

/// An agent that works with Codex; Claude Code stopped at its limit and is paused.
fn two_engines(messages: Vec<(MessageKind, String)>, edit: impl FnOnce(&mut FakeData)) -> Page {
    let reset = Utc::now() + Duration::minutes(40);
    one_engine(|data| {
        let s = &mut data.sessions[0];
        s.agent = AgentKind::Codex;
        s.conversation_id = None;
        s.engines = vec![
            tab(json!({"agent": "claude", "conversation_id": "c1",
                       "paused_at": Utc::now(), "limit_resets_at": reset})),
            tab(json!({"agent": "codex"})),
        ];
        data.switch
            .as_mut()
            .unwrap()
            .pages
            .insert("claude:c1".into(), messages);
        edit(data);
    })
}

fn talk() -> Vec<(MessageKind, String)> {
    vec![
        (MessageKind::Owner, "Fix the login timeout.".into()),
        (MessageKind::Command, "cargo test login".into()),
        (
            MessageKind::Output,
            "running 3 tests\ntest login ... FAILED".into(),
        ),
        (MessageKind::Agent, "One test fails.".into()),
    ]
}

fn until(page: &Page, what: &str, mut done: impl FnMut() -> bool) {
    pump_until(what, || {
        page.view.refresh(&page.controller.snapshot());
        done()
    });
    pump_until_idle();
    page.view.refresh(&page.controller.snapshot());
    pump_until_idle();
}

/// Waits out the time in which a new step of the sheet takes no press.
fn armed() {
    let end = std::time::Instant::now() + std::time::Duration::from_millis(600);
    while std::time::Instant::now() < end {
        pump_until_idle();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

fn there(root: &gtk::Widget, name: &str) -> bool {
    all(root, &|w| w.widget_name() == name && w.is_mapped()).len() == 1
}

fn says(root: &gtk::Widget, text: &str) -> bool {
    all(root, &|w| w.is_mapped()).into_iter().any(|w| {
        w.downcast_ref::<gtk::Label>()
            .is_some_and(|l| l.text().contains(text))
    })
}

fn press(root: &gtk::Widget, name: &str) {
    named(root, name)
        .downcast::<gtk::Button>()
        .expect("a button")
        .emit_clicked();
    pump_until_idle();
}

pub(crate) fn sheets() -> Vec<gtk::Widget> {
    gtk::Window::list_toplevels()
        .iter()
        .flat_map(|window| {
            all(window, &|w| {
                w.widget_name() == "sy-switch-sheet" && w.is_mapped()
            })
        })
        .collect()
}

fn sheet(page: &Page) -> gtk::Widget {
    until(page, "the sheet", || sheets().len() == 1);
    sheets().remove(0)
}

fn remark(sheet: &gtk::Widget) -> gtk::Entry {
    named(sheet, "sy-switch-remark").downcast().unwrap()
}

fn sent(page: &Page) -> serde_json::Value {
    page._core
        .last_params(method::SESSIONS_SWITCH_ENGINE)
        .expect("a switch was asked")
}

fn engine_of(page: &Page) -> AgentKind {
    page.controller.snapshot().agents[&page.id].agent
}

/// The page of the paused Claude Code, opened by its tab.
fn look_at_claude(page: &Page) {
    until(page, "the tabs", || {
        there(&page.root(), "sy-engine-tab-claude")
    });
    page.click("sy-engine-tab-claude");
    until(page, "the conversation", || {
        there(&page.root(), "sy-engine-message-0")
    });
}

fn the_bar_has_a_plus_with_the_other_engines() {
    let page = one_engine(|data| {
        let switch = data.switch.as_mut().unwrap();
        switch.unavailable = vec![(
            AgentKind::Opencode,
            "OpenCode is not installed here.".into(),
        )];
        switch.warnings = vec![(AgentKind::Codex, "Codex is signed out.".into())];
        switch.limits = vec![(AgentKind::Codex, None)];
    });
    until(&page, "the bar", || there(&page.root(), "sy-engine-bar"));
    let root = page.root();
    let bar = named(&root, "sy-engine-bar");
    assert!(says(&bar, "Claude Code"));
    assert!(!says(&bar, "Codex"));
    let add: gtk::MenuButton = named(&root, "sy-engine-add").downcast().unwrap();
    assert_eq!(
        add.tooltip_text().as_deref(),
        Some("Continue with another engine")
    );
    add.popup();
    until(&page, "the menu", || {
        there(&page.root(), "sy-engine-add-codex")
    });
    let root = page.root();
    let codex = named(&root, "sy-engine-add-codex");
    assert!(codex.is_sensitive());
    assert!(says(&codex, "Continue with Codex"));
    assert!(says(&root, "Codex is signed out."));
    // An engine at its own limit says so, is offered last and may be chosen.
    assert!(says(&root, "At its limit"));
    let offered: Vec<String> = all(&root, &|w| w.widget_name().starts_with("sy-engine-add-"))
        .iter()
        .map(|w| w.widget_name().to_string())
        .collect();
    assert_eq!(offered, ["sy-engine-add-opencode", "sy-engine-add-codex"]);
    let opencode = named(&root, "sy-engine-add-opencode");
    assert!(!opencode.is_sensitive());
    assert!(says(&root, "OpenCode is not installed here."));
    assert!(all(&root, &|w| w.widget_name() == "sy-engine-add-claude").is_empty());

    press(&root, "sy-engine-add-codex");
    let shown = sheet(&page);
    assert!(says(&shown, "Anything to add for Codex?"));
    press(&shown, "sy-switch-cancel");
    until(&page, "the sheet to go", || sheets().is_empty());
    page.close();

    let page = two_engines(vec![], |data| {
        data.sessions[0]
            .engines
            .push(tab(json!({"agent": "opencode", "paused_at": Utc::now()})));
    });
    until(&page, "three tabs", || {
        there(&page.root(), "sy-engine-tab-opencode")
    });
    assert!(!there(&page.root(), "sy-engine-add"));
    page.close();
}

fn looking_at_a_paused_tab_leaves_the_terminal_running() {
    let page = two_engines(talk(), |_| {});
    let terminal = running_terminal(&page);
    let size = |page: &Page| {
        (
            terminal.column_count(),
            terminal.row_count(),
            page.bounds(&terminal),
        )
    };
    let before = size(&page);
    terminal.grab_focus();
    look_at_claude(&page);
    let root = page.root();
    assert!(there(&root, "sy-paused"));
    assert!(says(&root, "Claude Code is paused."));
    let reset = page.controller.snapshot().agents[&page.id].engines[0]
        .limit_resets_at
        .unwrap();
    let new = format!("New at {}", app_core::limits::clock(reset, Utc::now()));
    assert!(says(&root, &new), "{new}");
    assert!(says(&root, "Fix the login timeout."));
    assert!(terminal.is_mapped(), "the terminal stays");
    assert_eq!(size(&page), before);
    assert_eq!(page.terminals.ended_bar_text(&page.id), None);
    assert!(!page.focus_is_in(&terminal), "it takes no typing");
    // Nor when a panel that was opened over it goes.
    page.view
        .select(&page.id, Some(Panel::Info), &page.controller.snapshot());
    pump_until_idle();
    look_at_claude(&page);
    page.click("sy-panel-close");
    assert!(!page.focus_is_in(&terminal));

    page.click("sy-engine-tab-codex");
    assert!(!there(&page.root(), "sy-paused"));
    assert!(page.focus_is_in(&terminal));
    assert_eq!(size(&page), before);
    page.close();
}

fn a_switch_shows_the_new_tab() {
    let page = two_engines(talk(), |data| {
        data.sessions[0].state = SessionState::WaitingOnMe;
        data.sessions[0].waiting_reason = Some(WaitingReason::Interrupted);
    });
    look_at_claude(&page);
    page.click("sy-continue-here");
    let shown = sheet(&page);
    assert!(!says(&shown, "is working"));
    assert!(says(&shown, "Continue with Claude Code"));
    remark(&shown).set_text("Keep the tests green.");
    press(&shown, "sy-switch-go");
    until(&page, "the switch", || {
        engine_of(&page) == AgentKind::Claude
    });
    until(&page, "the sheet to go", || sheets().is_empty());
    assert_eq!(
        sent(&page),
        json!({"id": page.id, "agent": "claude", "remark": "Keep the tests green."})
    );
    assert!(!there(&page.root(), "sy-paused"), "the new tab is in front");
    let working: gtk::ToggleButton = named(&page.root(), "sy-engine-tab-claude")
        .downcast()
        .unwrap();
    assert!(working.is_active());
    assert!(says(working.upcast_ref(), "Claude Code \u{25cf}"));

    // A switch that was not asked for here, as at a limit, shows its tab too.
    page.click("sy-engine-tab-codex");
    let session = {
        let mut data = page._core.data();
        let s = &mut data.sessions[0];
        s.agent = AgentKind::Codex;
        s.clone()
    };
    page._core.push_event(&Event::SessionChanged(session));
    until(&page, "the other engine in front", || {
        !there(&page.root(), "sy-paused")
    });
    page.close();
}

fn continue_here_opens_the_sheet() {
    let page = two_engines(talk(), |data| {
        data.switch.as_mut().unwrap().unavailable = vec![(AgentKind::Claude, "No.".into())];
    });
    look_at_claude(&page);
    page.click("sy-continue-here");
    let shown = sheet(&page);
    assert!(says(
        &shown,
        "Codex is working. Switching stops it in the middle of its turn."
    ));
    assert!(says(&shown, "Anything to add for Claude Code?"));
    let privacy = "The conversation of this agent is given to Claude Code and its provider.";
    assert!(says(&shown, privacy));
    for (name, words) in [
        ("sy-switch-finished", "When it has finished"),
        ("sy-switch-now", "Switch now"),
        ("sy-switch-cancel", "Cancel"),
    ] {
        let button: gtk::Button = named(&shown, name).downcast().unwrap();
        assert_eq!(button.label().as_deref(), Some(words));
        assert!(button.is_mapped());
    }
    assert!(!there(&shown, "sy-switch-go"));

    // Core refuses: what was typed stays.
    remark(&shown).set_text("Mind port 8080.");
    press(&shown, "sy-switch-now");
    until(&page, "why not", || {
        says(&shown, "The engine cannot start here.")
    });
    assert_eq!(remark(&shown).text(), "Mind port 8080.");
    assert_eq!(sent(&page)["when"], "now");

    page._core
        .data()
        .switch
        .as_mut()
        .unwrap()
        .unavailable
        .clear();
    press(&shown, "sy-switch-finished");
    until(&page, "the sheet to go", || sheets().is_empty());
    assert_eq!(sent(&page)["when"], "finished");

    // The privacy line was read: it is not said for this engine again.
    let session = {
        let mut data = page._core.data();
        data.sessions[0].switching = None;
        data.sessions[0].clone()
    };
    page._core.push_event(&Event::SessionChanged(session));
    until(&page, "no switch to wait", || {
        page.controller.snapshot().agents[&page.id]
            .switching
            .is_none()
    });
    look_at_claude(&page);
    page.click("sy-continue-here");
    let shown = sheet(&page);
    assert!(!says(&shown, privacy));
    press(&shown, "sy-switch-cancel");
    until(&page, "the sheet to go", || sheets().is_empty());
    page.close();
}

fn gaps_are_shown_with_continue_anyway() {
    let gap = "Codex conversation of 2026-11-02";
    let page = two_engines(talk(), |data| {
        data.sessions[0].state = SessionState::Failed;
        data.switch.as_mut().unwrap().gaps = vec![gap.into()];
    });
    look_at_claude(&page);
    page.click("sy-continue-here");
    let shown = sheet(&page);
    remark(&shown).set_text("Go on.");
    let dialog: adw::Dialog = shown.clone().downcast().unwrap();
    named(&shown, "sy-switch-go")
        .downcast::<gtk::Button>()
        .unwrap()
        .emit_clicked();
    assert!(!dialog.can_close(), "Escape waits for the answer");
    assert!(!named(&shown, "sy-switch-cancel").is_sensitive());
    // Pressed as soon as it is there: the time without presses is short.
    pump_until("the gaps", || {
        says(&shown, "Not all of the conversation could be read:")
    });
    // A double click or a held Return does not accept what was not read.
    press(&shown, "sy-switch-anyway");
    armed();
    assert!(says(&shown, gap));
    assert_eq!(sent(&page).get("accept_gaps"), None, "a double click");
    remark(&shown).emit_activate();
    armed();
    assert_eq!(sent(&page).get("accept_gaps"), None, "Return never accepts");
    assert!(says(&shown, gap));
    assert!(there(&shown, "sy-switch-cancel"));
    assert!(!there(&shown, "sy-switch-go"));
    press(&shown, "sy-switch-anyway");
    until(&page, "the switch", || {
        engine_of(&page) == AgentKind::Claude
    });
    assert_eq!(sent(&page)["accept_gaps"], true);
    assert_eq!(sent(&page)["remark"], "Go on.");
    until(&page, "the sheet to go", || sheets().is_empty());

    // Found while the switch was under way: Core waits for the answer.
    let asks = |page: &Page| {
        let session = {
            let mut data = page._core.data();
            data.sessions[0].switching = Some(Switching {
                to: AgentKind::Codex,
                phase: SwitchPhase::Asks,
                gaps: vec![gap.into()],
                by_itself: false,
            });
            data.sessions[0].clone()
        };
        page._core.push_event(&Event::SessionChanged(session));
    };
    asks(&page);
    let shown = sheet(&page);
    assert!(says(&shown, gap));
    // It opened by itself: what Space or Return would press accepts nothing.
    armed();
    let before = sent(&page);
    let focus = shown.root().and_then(|r| r.focus()).expect("a focus");
    assert_ne!(focus.widget_name(), "sy-switch-anyway");
    focus.activate();
    pump_until_idle();
    assert_eq!(sent(&page), before);
    press(&shown, "sy-switch-cancel");
    until(&page, "the switch to be given up", || {
        page._core
            .methods_called()
            .iter()
            .any(|m| m == method::SESSIONS_SWITCH_CANCEL)
    });
    until(&page, "no switch to wait", || {
        page.controller.snapshot().agents[&page.id]
            .switching
            .is_none()
    });
    asks(&page);
    // Left without an answer; a sheet opened after it is not the one that Core's question ends.
    let shown: adw::Dialog = sheet(&page).downcast().unwrap();
    shown.force_close();
    until(&page, "the question to be left", || sheets().is_empty());
    page.click("sy-engine-tab-codex");
    page.click("sy-continue-here");
    let mine = sheet(&page);
    let session = {
        let mut data = page._core.data();
        data.sessions[0].switching = None;
        data.sessions[0].clone()
    };
    page._core.push_event(&Event::SessionChanged(session));
    until(&page, "no switch to wait", || {
        page.controller.snapshot().agents[&page.id]
            .switching
            .is_none()
    });
    assert!(mine.is_mapped(), "the owner's sheet stays");
    press(&mine, "sy-switch-cancel");
    page.click("sy-engine-tab-claude");
    asks(&page);
    let shown = sheet(&page);
    armed();
    press(&shown, "sy-switch-anyway");
    until(&page, "the switch", || engine_of(&page) == AgentKind::Codex);
    until(&page, "the sheet to go", || sheets().is_empty());
    page.close();
}

fn output_is_folded_and_opens() {
    let mut messages = talk();
    messages.extend((4..70).map(|n| (MessageKind::Agent, format!("Message {n}."))));
    let page = two_engines(messages, |_| {});
    until(&page, "the tabs", || {
        there(&page.root(), "sy-engine-tab-claude")
    });
    page.click("sy-engine-tab-claude");
    // The last messages are read first, with "Earlier" on top.
    until(&page, "the end of the conversation", || {
        says(&page.root(), "Message 69.")
    });
    let list: gtk::ListView = all(&page.root(), &|w| w.widget_name() == "sy-paused-list")
        .remove(0)
        .downcast()
        .unwrap();
    let top = || list.scroll_to(0, gtk::ListScrollFlags::NONE, None);
    top();
    until(&page, "the earlier button", || {
        there(&page.root(), "sy-engine-earlier")
    });
    let asked = || {
        let params = page._core.last_params(method::SESSIONS_CONVERSATION);
        let params = params.unwrap();
        (params["from"].as_u64(), params["count"].as_u64())
    };
    // Core gives less than was asked for when it is too large: the end of it.
    page._core.data().switch.as_mut().unwrap().longest = Some(4);
    page.click("sy-engine-earlier");
    until(&page, "a part of what is earlier", || {
        top();
        says(&page.root(), "Message 6.")
    });
    assert_eq!(asked(), (Some(0), Some(10)));
    assert!(!says(&page.root(), "Fix the login timeout."));
    page._core.data().switch.as_mut().unwrap().longest = None;
    page.click("sy-engine-earlier");
    until(&page, "the first message", || {
        top();
        says(&page.root(), "Fix the login timeout.")
    });
    assert!(!there(&page.root(), "sy-engine-earlier"));
    assert_eq!(asked(), (Some(0), Some(6)), "no more than up to the first");

    let root = page.root();
    assert!(says(&root, "cargo test login"));
    assert!(says(&root, "running 3 tests"));
    assert!(!says(&root, "test login ... FAILED"));
    page.click("sy-engine-fold-2");
    until(&page, "the output", || {
        says(&page.root(), "test login ... FAILED")
    });
    page.click("sy-engine-fold-2");
    until(&page, "the output to fold", || {
        !says(&page.root(), "test login ... FAILED")
    });
    page.close();
}

fn show_in_terminal_looks_at_the_working_engine() {
    let question: Question = serde_json::from_value(json!({
        "id": "q1", "kind": "permission", "title": "Wants to run a command", "text": "ls",
        "yes_no": true, "position": 1, "count": 1, "asked_at": "2026-12-28T11:00:00Z"
    }))
    .unwrap();
    let page = two_engines(talk(), |data| {
        data.sessions[0].state = SessionState::WaitingOnMe;
        data.sessions[0].waiting_reason = Some(WaitingReason::Terminal);
        data.sessions[0].question = Some(question);
    });
    let terminal = running_terminal(&page);
    until(&page, "the tabs", || {
        there(&page.root(), "sy-engine-tab-claude")
    });
    page.view.open_question();
    pump_until_idle();
    page.click("sy-engine-tab-claude");
    assert!(there(&page.root(), "sy-paused"));
    press(&page.root(), "sy-ask-show");
    assert!(!there(&page.root(), "sy-paused"));
    assert!(page.focus_is_in(&terminal));
    page.close();
}

fn a_conversation_that_did_not_load_is_tried_again() {
    let page = two_engines(talk(), |_| {});
    let take = || {
        let mut data = page._core.data();
        std::mem::take(&mut data.switch.as_mut().unwrap().pages)
    };
    let give = |pages| page._core.data().switch.as_mut().unwrap().pages = pages;
    let reads = || {
        let called = page._core.methods_called();
        let reads = called
            .iter()
            .filter(|m| *m == method::SESSIONS_CONVERSATION);
        reads.count()
    };
    let pages = take();
    until(&page, "the tabs", || {
        there(&page.root(), "sy-engine-tab-claude")
    });
    page.click("sy-engine-tab-claude");
    until(&page, "the failure", || {
        there(&page.root(), "sy-engine-retry")
    });
    assert!(says(&page.root(), "conversation not found"));
    give(pages);
    page.click("sy-engine-retry");
    until(&page, "the conversation", || {
        there(&page.root(), "sy-engine-message-0")
    });
    assert!(!there(&page.root(), "sy-engine-retry"));

    // What loaded is not read again after Core was away.
    let read = reads();
    let core_comes_back = || {
        page._core.kick_clients();
        pump_until("Core to be lost", || {
            !page.controller.snapshot().is_connected()
        });
        until(&page, "Core to be back", || {
            page.controller.snapshot().is_connected()
        });
    };
    core_comes_back();
    assert_eq!(reads(), read);

    page.click("sy-engine-tab-codex");
    let pages = take();
    page.click("sy-engine-tab-claude");
    until(&page, "the failure", || {
        there(&page.root(), "sy-engine-retry")
    });
    give(pages);
    core_comes_back();
    until(&page, "the conversation by itself", || {
        there(&page.root(), "sy-engine-message-0")
    });
    page.close();
}

fn a_look_that_ends_by_itself_leaves_the_field_the_keyboard() {
    let page = two_engines(talk(), |data| {
        let (first, second) = (data.sessions[0].id.clone(), data.sessions[1].id.clone());
        data.watch = Some(app_core::testing::FakeWatch::sample(&first, &second));
        data.sessions[0].circles = Some(Circles {
            since: Utc::now() - Duration::minutes(23),
            kind: CircleKind::SameError,
            tries: 6,
            calls: None,
            sample: None,
            command: None,
            changed_after_try: None,
        });
    });
    running_terminal(&page);
    look_at_claude(&page);
    until(&page, "the bar of the circles", || {
        there(&page.root(), "sy-circles-tell")
    });
    page.click("sy-circles-tell");
    let field = named(&page.root(), "sy-tell-text");
    assert!(page.focus_is_in(&field));
    let session = {
        let mut data = page._core.data();
        data.sessions[0].agent = AgentKind::Claude;
        data.sessions[0].clone()
    };
    page._core.push_event(&Event::SessionChanged(session));
    until(&page, "the other engine in front", || {
        !there(&page.root(), "sy-paused")
    });
    assert!(page.focus_is_in(&field), "the words go on in the field");
    page.close();
}

fn work_that_began_meanwhile_keeps_the_accepted_gaps() {
    let page = two_engines(talk(), |data| {
        data.sessions[0].state = SessionState::Failed;
        data.switch.as_mut().unwrap().gaps = vec!["A gap".into()];
    });
    look_at_claude(&page);
    page.click("sy-continue-here");
    let shown = sheet(&page);
    press(&shown, "sy-switch-go");
    until(&page, "the gaps", || there(&shown, "sy-switch-anyway"));
    page._core.data().sessions[0].state = SessionState::Running;
    armed();
    press(&shown, "sy-switch-anyway");
    until(&page, "when", || there(&shown, "sy-switch-now"));
    assert!(there(&shown, "sy-switch-finished"));
    armed();
    press(&shown, "sy-switch-now");
    until(&page, "the switch", || {
        engine_of(&page) == AgentKind::Claude
    });
    assert_eq!(sent(&page)["when"], "now");
    assert_eq!(sent(&page)["accept_gaps"], true);
    until(&page, "the sheet to go", || sheets().is_empty());
    page.close();
}

fn a_new_terminal_leaves_the_field_the_keyboard() {
    let page = two_engines(talk(), |data| {
        let (first, second) = (data.sessions[0].id.clone(), data.sessions[1].id.clone());
        data.watch = Some(app_core::testing::FakeWatch::sample(&first, &second));
        data.sessions[0].circles = Some(Circles {
            since: Utc::now() - Duration::minutes(23),
            kind: CircleKind::SameError,
            tries: 6,
            calls: None,
            sample: None,
            command: None,
            changed_after_try: None,
        });
    });
    until(&page, "the bar of the circles", || {
        there(&page.root(), "sy-circles-tell")
    });
    page.click("sy-circles-tell");
    let field = named(&page.root(), "sy-tell-text");
    assert!(page.focus_is_in(&field));
    // A switch from elsewhere, with the working tab in front.
    let session = {
        let mut data = page._core.data();
        data.sessions[0].agent = AgentKind::Claude;
        data.sessions[0].terminal = TerminalStatus::Wanted;
        data.sessions[0].clone()
    };
    page._core.push_event(&Event::SessionChanged(session));
    until(&page, "the switch to be heard of", || {
        engine_of(&page) == AgentKind::Claude
    });
    page.terminals.wanted(&page.id);
    until(&page, "the new terminal", || {
        all(&page.root(), &|w| w.is::<vte::Terminal>() && w.is_mapped()).len() == 1
    });
    assert!(page.focus_is_in(&field), "the words go on in the field");
    page.close();
}

fn a_conversation_without_messages_says_so() {
    let page = two_engines(vec![], |_| {});
    until(&page, "the tabs", || {
        there(&page.root(), "sy-engine-tab-claude")
    });
    page.click("sy-engine-tab-claude");
    until(&page, "the quiet line", || {
        says(&page.root(), "No messages to show.")
    });
    page.close();
}

/// A window that holds no dialogs shows the sheet in a window of its own, and closing it from
/// outside tells nothing: it must not be closed again.
fn a_sheet_closed_from_outside_is_left_alone() {
    let page = two_engines(talk(), |_| {});
    let window = page.window.clone().downcast::<adw::Window>().unwrap();
    window.set_content(None::<&gtk::Widget>);
    let plain = gtk::Window::new();
    plain.set_default_size(1000, 700);
    plain.set_child(Some(&page.view.root));
    plain.present();
    look_at_claude(&page);
    page.click("sy-continue-here");
    let dialog: adw::Dialog = sheet(&page).downcast().unwrap();
    dialog.force_close();
    until(&page, "the sheet to go", || sheets().is_empty());
    page.click("sy-continue-here");
    until(&page, "another sheet", || sheets().len() == 1);
    page.view
        .select(&page.id, None, &page.controller.snapshot());
    until(&page, "it to go", || sheets().is_empty());
    plain.destroy();
    page.close();
}

fn a_late_answer_leaves_the_agent_now_shown() {
    let page = two_engines(talk(), |data| {
        data.sessions[0].state = SessionState::Failed;
        let engines = data.sessions[0].engines.clone();
        let other = &mut data.sessions[1];
        other.agent = AgentKind::Codex;
        other.conversation_id = None;
        other.engines = engines;
        data.method_delays.insert(
            method::SESSIONS_SWITCH_ENGINE.into(),
            std::time::Duration::from_millis(800),
        );
    });
    let other = page._core.data().sessions[1].id.clone();
    let name = {
        let state = page.controller.snapshot();
        app_core::viewmodel::agent_title(&state.agents[&page.id], &state)
    };
    // Sends a switch, then shows the other agent at its paused engine before the answer is here.
    let send_and_leave = || {
        page.view
            .select(&page.id, None, &page.controller.snapshot());
        look_at_claude(&page);
        page.click("sy-continue-here");
        let shown = sheet(&page);
        named(&shown, "sy-switch-go")
            .downcast::<gtk::Button>()
            .unwrap()
            .emit_clicked();
        page.view.select(&other, None, &page.controller.snapshot());
        until(&page, "the other agent's tabs", || {
            there(&page.root(), "sy-engine-tab-claude")
        });
        page.click("sy-engine-tab-claude");
    };
    page._core.data().switch.as_mut().unwrap().unavailable =
        vec![(AgentKind::Claude, "No.".into())];
    send_and_leave();
    until(&page, "the refusal to be said", || {
        page.said()
            .iter()
            .any(|t| t.contains(&name) && t.contains("The engine cannot start here."))
    });
    page._core
        .data()
        .switch
        .as_mut()
        .unwrap()
        .unavailable
        .clear();
    send_and_leave();
    until(&page, "the switch", || {
        engine_of(&page) == AgentKind::Claude
    });
    armed();
    assert!(there(&page.root(), "sy-paused"), "the look stays");
    page.close();
}

fn a_second_switch_to_an_engine() {
    let page = two_engines(talk(), |data| data.sessions[0].state = SessionState::Failed);
    let original = page._core.data().sessions[0].clone();
    for _ in 0..2 {
        look_at_claude(&page);
        page.click("sy-continue-here");
        press(&sheet(&page), "sy-switch-go");
        until(&page, "the switch", || {
            engine_of(&page) == AgentKind::Claude
        });
        until(&page, "the sheet to go", || sheets().is_empty());
        // Back, from elsewhere.
        page._core.data().sessions[0] = original.clone();
        page._core
            .push_event(&Event::SessionChanged(original.clone()));
        until(&page, "Codex again", || {
            engine_of(&page) == AgentKind::Codex
        });
    }
    page.close();
}

fn a_read_that_works_takes_the_retry_away() {
    let messages = (0..70)
        .map(|n| (MessageKind::Agent, format!("Message {n}.")))
        .collect();
    let page = two_engines(messages, |_| {});
    until(&page, "the tabs", || {
        there(&page.root(), "sy-engine-tab-claude")
    });
    page.click("sy-engine-tab-claude");
    until(&page, "the end", || says(&page.root(), "Message 69."));
    let list: gtk::ListView = all(&page.root(), &|w| w.widget_name() == "sy-paused-list")
        .remove(0)
        .downcast()
        .unwrap();
    until(&page, "the earlier button", || {
        list.scroll_to(0, gtk::ListScrollFlags::NONE, None);
        there(&page.root(), "sy-engine-earlier")
    });
    let pages = std::mem::take(&mut page._core.data().switch.as_mut().unwrap().pages);
    page.click("sy-engine-earlier");
    until(&page, "the failure", || {
        there(&page.root(), "sy-engine-retry")
    });
    page._core.data().switch.as_mut().unwrap().pages = pages;
    page.click("sy-engine-earlier");
    until(&page, "the retry to go", || {
        !there(&page.root(), "sy-engine-retry")
    });
    page.close();
}

fn a_button_elsewhere_keeps_the_keyboard() {
    let page = two_engines(talk(), |_| {});
    running_terminal(&page);
    look_at_claude(&page);
    let elsewhere = all(&page.root(), &|w| {
        w.is::<gtk::Button>()
            && w.is_mapped()
            && w.is_sensitive()
            && !["sy-engine-bar", "sy-paused"].iter().any(|name| {
                std::iter::successors(Some(w.clone()), |w| w.parent())
                    .any(|w| w.widget_name() == *name)
            })
    })
    .remove(0);
    assert!(elsewhere.grab_focus());
    let session = {
        let mut data = page._core.data();
        data.sessions[0].agent = AgentKind::Claude;
        data.sessions[0].clone()
    };
    page._core.push_event(&Event::SessionChanged(session));
    until(&page, "the other engine in front", || {
        !there(&page.root(), "sy-paused")
    });
    assert!(page.focus_is_in(&elsewhere));
    page.close();
}

fn the_question_of_core_waits_for_what_is_being_typed() {
    let page = two_engines(talk(), |_| {});
    look_at_claude(&page);
    page.click("sy-continue-here");
    let shown = sheet(&page);
    remark(&shown).set_text("Half a");
    let session = {
        let mut data = page._core.data();
        data.sessions[0].switching = Some(Switching {
            to: AgentKind::Claude,
            phase: SwitchPhase::Asks,
            gaps: vec!["A gap".into()],
            by_itself: false,
        });
        data.sessions[0].clone()
    };
    page._core.push_event(&Event::SessionChanged(session));
    until(&page, "the switch to be heard of", || {
        page.controller.snapshot().agents[&page.id]
            .switching
            .is_some()
    });
    assert!(shown.is_mapped(), "the typed sheet stays");
    assert_eq!(remark(&shown).text(), "Half a");
    press(&shown, "sy-switch-cancel");
    until(&page, "the question of Core", || {
        sheets().len() == 1 && says(&sheets()[0], "A gap")
    });
    page.close();
}

/// While a switch is under way no other one is begun.
fn a_switch_under_way_offers_no_other() {
    let page = two_engines(talk(), |_| {});
    look_at_claude(&page);
    let add = named(&page.root(), "sy-engine-add");
    let go = named(&page.root(), "sy-continue-here");
    assert!(add.is_sensitive() && go.is_sensitive());
    let switching = |switching: Option<Switching>| {
        let session = {
            let mut data = page._core.data();
            data.sessions[0].switching = switching;
            data.sessions[0].clone()
        };
        page._core.push_event(&Event::SessionChanged(session));
    };
    switching(Some(Switching {
        to: AgentKind::Claude,
        phase: SwitchPhase::Finishing,
        gaps: vec![],
        by_itself: false,
    }));
    until(&page, "no other switch", || {
        !add.is_sensitive() && !go.is_sensitive()
    });
    switching(None);
    until(&page, "the switches again", || {
        add.is_sensitive() && go.is_sensitive()
    });
    page.close();
}

fn an_older_core_has_no_bar() {
    let page = Page::new(1200, |data| {
        data.sessions[0].state = SessionState::Running;
    });
    pump_until_idle();
    assert!(!there(&page.root(), "sy-engine-bar"));
    assert!(!there(&page.root(), "sy-paused"));
    page.close();
}

pub(crate) fn the_tabs_of_the_engines() {
    the_bar_has_a_plus_with_the_other_engines();
    looking_at_a_paused_tab_leaves_the_terminal_running();
    a_switch_shows_the_new_tab();
    continue_here_opens_the_sheet();
    gaps_are_shown_with_continue_anyway();
    output_is_folded_and_opens();
    show_in_terminal_looks_at_the_working_engine();
    a_conversation_that_did_not_load_is_tried_again();
    a_look_that_ends_by_itself_leaves_the_field_the_keyboard();
    work_that_began_meanwhile_keeps_the_accepted_gaps();
    a_new_terminal_leaves_the_field_the_keyboard();
    a_conversation_without_messages_says_so();
    a_late_answer_leaves_the_agent_now_shown();
    a_second_switch_to_an_engine();
    a_read_that_works_takes_the_retry_away();
    a_button_elsewhere_keeps_the_keyboard();
    the_question_of_core_waits_for_what_is_being_typed();
    a_sheet_closed_from_outside_is_left_alone();
    a_switch_under_way_offers_no_other();
    an_older_core_has_no_bar();
}
