//! The kinds of agents on screen: the start form, Settings, a host's check and the blind banner.
//! Called from the one test that owns GTK (`runterm::tests`).

use crate::panel_tests::{all, named, Page};
use crate::runterm::tests::{pump_until, pump_until_idle, rig_with_agent};
use adw::prelude::*;
use app_core::testing::{enable_kinds, enable_questions, found, FakeData};
use serde_json::json;
use switchyard_proto::kinds::KindOnWire;

/// The words of every label and row under `root` that is on show.
fn shown(root: &impl IsA<gtk::Widget>) -> String {
    all(root.upcast_ref(), &|w| {
        w.is::<gtk::Label>() && w.is_visible() && w.parent().is_some_and(|p| p.is_visible())
    })
    .into_iter()
    .filter_map(|w| w.downcast::<gtk::Label>().ok())
    .map(|l| l.text().to_string())
    .collect::<Vec<_>>()
    .join("\n")
}

fn options(row: &adw::ComboRow) -> Vec<String> {
    let model = row.model().expect("a list");
    (0..model.n_items())
        .filter_map(|at| model.item(at))
        .filter_map(|i| i.downcast::<gtk::StringObject>().ok())
        .map(|i| i.string().to_string())
        .collect()
}

fn combo(root: &impl IsA<gtk::Widget>, name: &str) -> adw::ComboRow {
    named(root.upcast_ref(), name).downcast().expect("a list")
}

fn switch(root: &impl IsA<gtk::Widget>, title: &str) -> Option<adw::SwitchRow> {
    all(root.upcast_ref(), &|w| {
        w.downcast_ref::<adw::SwitchRow>()
            .is_some_and(|r| r.title() == title)
    })
    .into_iter()
    .next()
    .and_then(|w| w.downcast().ok())
}

fn the_start_form(kinds: usize, edit: impl FnOnce(&mut FakeData)) {
    let dir = tempfile::tempdir().unwrap();
    let (core, controller, ctx, _) = rig_with_agent(dir.path(), edit);
    pump_until("the kinds", || {
        kinds == 2 || controller.snapshot().agent_kinds.len() == 3
    });
    let window = gtk::Window::new();
    window.set_default_size(900, 800);
    window.present();
    let dialog = crate::dialogs::new_agent(&ctx, &window, "", None);
    pump_until_idle();
    let agent = combo(&dialog, "sy-new-agent-tool");
    assert_eq!(options(&agent).len(), kinds);
    if kinds == 3 {
        assert_eq!(options(&agent), ["Claude Code", "Codex", "OpenCode"]);
        let notes = named(dialog.upcast_ref(), "sy-kind-notes");
        assert!(!notes.is_visible());
        agent.set_selected(2);
        pump_until_idle();
        let said = shown(&dialog);
        for words in [
            "OpenCode uses its own default model.",
            "Not yet for OpenCode: limits, search, steps.",
            app_core::agent_kinds::ASKS_LESS,
        ] {
            assert!(said.contains(words), "{words} in {said}");
        }
        let remote = switch(&dialog, app_core::forms::REMOTE_CONTROL);
        assert!(remote.is_none_or(|r| !r.is_visible()));
        named(dialog.upcast_ref(), "sy-new-repo")
            .downcast::<adw::EntryRow>()
            .unwrap()
            .set_text("/home/sam/code/infra");
        named(dialog.upcast_ref(), "sy-start")
            .downcast::<gtk::Button>()
            .unwrap()
            .emit_clicked();
        pump_until("the start to be answered", || {
            ctx.view.borrow().opencode_told
        });
        let sent = core.data().requests.clone();
        let sent = sent.iter().find(|(m, _)| m == "sessions.create").unwrap();
        assert_eq!(sent.1["agent"], "opencode");
        // Said once.
        let again = crate::dialogs::new_agent(&ctx, &window, "", None);
        pump_until_idle();
        combo(&again, "sy-new-agent-tool").set_selected(2);
        pump_until_idle();
        assert!(!shown(&again).contains(app_core::agent_kinds::ASKS_LESS));
        again.force_close();
    }
    // The start closed the first form itself.
    if kinds == 2 {
        dialog.force_close();
    }
    window.destroy();
    controller.stop();
}

fn settings_show_the_third_program() {
    let dir = tempfile::tempdir().unwrap();
    let (_core, controller, ctx, _) = rig_with_agent(dir.path(), enable_kinds);
    pump_until("the kinds", || controller.snapshot().agent_kinds.len() == 3);
    let view = crate::settings::SettingsView::new(ctx);
    let window = gtk::Window::new();
    window.set_default_size(900, 800);
    window.set_child(Some(&view.root));
    window.present();
    view.show_page(crate::ctx::SettingsPage::Agents);
    pump_until("what was found", || {
        view.refresh(&controller.snapshot());
        shown(&view.root).contains("2 providers connected: anthropic, openrouter")
    });
    named(view.root.upcast_ref(), "sy-program-opencode");
    let said = shown(&view.root);
    assert!(said.contains("Version 2.6.7"), "{said}");
    window.destroy();
    controller.stop();
}

fn a_blind_agent_has_a_banner() {
    const WORDS: &str = "Switchyard cannot see what this agent does. \
                         It runs; answer it in its terminal.";
    let page = Page::new(900, |data| {
        enable_kinds(data);
        data.sessions[0].state = switchyard_proto::SessionState::Running;
        data.sessions[0].waiting_reason = None;
        data.sessions[0].question = None;
        data.sessions[0].failure_reason = Some(WORDS.into());
    });
    pump_until("the banner", || shown(&page.root()).contains(WORDS));
    assert!(!shown(&page.root()).contains("This agent failed"));
    page.close();
}

fn has_banner_class(page: &Page, class: &str) -> bool {
    all(&page.root(), &|w| {
        w.has_css_class("sy-banner") && w.has_css_class(class)
    })
    .len()
        == 1
}

/// The colour of a banner is taken off before the next one is drawn: after the blind banner, a
/// failed agent has no warning colour.
fn a_later_banner_of_the_page_has_no_warning_colour() {
    const WORDS: &str = "Switchyard cannot see what this agent does. \
                         It runs; answer it in its terminal.";
    let page = Page::new(900, |data| {
        enable_kinds(data);
        data.sessions[0].state = switchyard_proto::SessionState::Running;
        data.sessions[0].waiting_reason = None;
        data.sessions[0].question = None;
        data.sessions[0].failure_reason = Some(WORDS.into());
    });
    pump_until("the blind banner", || has_banner_class(&page, "warning"));
    set_session(&page, |s| {
        s.state = switchyard_proto::SessionState::Failed;
        s.failure_reason = Some("The agent stopped".into());
    });
    pump_until("the failed banner", || has_banner_class(&page, "error"));
    assert!(
        !has_banner_class(&page, "warning"),
        "a failed banner is not warning"
    );
    page.close();
}

fn set_session(page: &Page, change: impl FnOnce(&mut switchyard_proto::Session)) {
    let session = {
        let mut data = page._core.data();
        change(&mut data.sessions[0]);
        data.sessions[0].clone()
    };
    page._core
        .push_event(&switchyard_proto::Event::SessionChanged(session));
    pump_until_idle();
}

/// Settings sends the default agent only when the owner changed it: with the kinds not loaded
/// (the list has no OpenCode), another setting saved must not send `default_agent`.
fn default_agent_is_sent_only_when_the_owner_changed_it() {
    let dir = tempfile::tempdir().unwrap();
    let (core, controller, ctx, _) = rig_with_agent(dir.path(), |data| {
        data.kinds.default_agent = Some("opencode".into());
    });
    pump_until("the settings", || controller.snapshot().settings.is_some());
    let view = crate::settings::SettingsView::new(ctx);
    let window = gtk::Window::new();
    window.set_default_size(900, 800);
    window.set_child(Some(&view.root));
    window.present();
    view.show_page(crate::ctx::SettingsPage::General);
    pump_until_idle();
    let poll = all(view.root.upcast_ref(), &|w| {
        w.downcast_ref::<adw::SpinRow>()
            .is_some_and(|r| r.title() == "Check sources every")
    })
    .into_iter()
    .next()
    .and_then(|w| w.downcast::<adw::SpinRow>().ok())
    .expect("the poll row");
    poll.set_value(poll.value() + 30.0);
    pump_until_idle();
    named(view.root.upcast_ref(), "sy-settings-save")
        .downcast::<gtk::Button>()
        .unwrap()
        .emit_clicked();
    pump_until("the save", || core.last_params("settings.save").is_some());
    let sent = core.last_params("settings.save").unwrap();
    assert!(
        sent["settings"].get("poll_interval_seconds").is_some(),
        "{sent}"
    );
    assert!(sent["settings"].get("default_agent").is_none(), "{sent}");
    window.destroy();
    controller.stop();
}

/// The page of the demo's agent that asks for a permission. `word` names its kind when the
/// shared types do not list it; `extra` are the kinds of a Core newer than the app.
fn asking_page(word: Option<&str>, extra: Vec<KindOnWire>, kinds: usize) -> Page {
    let page = Page::new(1200, |data| {
        enable_kinds(data);
        enable_questions(data);
        data.wanted_on_register = vec![];
        let at = data
            .sessions
            .iter()
            .position(|s| s.id == "q-command")
            .expect("a session");
        data.sessions.swap(0, at);
        data.kinds.extra = extra;
        if let Some(word) = word {
            data.kinds.words.insert("q-command".into(), word.into());
        }
    });
    pump_until("the kinds", || {
        app_core::agent_kinds::offered(&page.controller.snapshot()).len() == kinds
    });
    page.view.refresh(&page.controller.snapshot());
    pump_until_idle();
    page
}

fn shown_buttons(page: &Page) -> Vec<String> {
    all(&page.root(), &|w| {
        w.widget_name().starts_with("sy-ask-answer-") && w.is_mapped()
    })
    .into_iter()
    .map(|w| w.widget_name().to_string())
    .collect()
}

fn an_opencode_permission_is_answered_yes_or_no_with_no_field() {
    for (button, sent) in [(0, json!({"yes": {}})), (1, json!({"no": {}}))] {
        let page = asking_page(Some("opencode"), vec![], 3);
        page.click("sy-ask-bar");
        pump_until("the dropdown", || {
            all(&page.root(), &|w| {
                w.widget_name() == "sy-ask-card" && w.is_mapped()
            })
            .len()
                == 1
        });
        assert_eq!(shown_buttons(&page).len(), 2, "{:?}", shown_buttons(&page));
        let field = all(&page.root(), &|w| {
            w.widget_name() == "sy-ask-field" && w.is_mapped()
        });
        assert!(field.is_empty(), "an OpenCode permission has no field");
        page.click(&format!("sy-ask-answer-{button}"));
        pump_until("the answer", || !page._core.data().answers.is_empty());
        let answers = page._core.data().answers.clone();
        assert_eq!(answers[0].0, "q-command");
        assert_eq!(answers[0].2, sent);
        page.close();
    }
}

fn a_host_dialog_says_what_the_host_did_not_answer_for() {
    let dir = tempfile::tempdir().unwrap();
    let (_core, controller, ctx, _) = rig_with_agent(dir.path(), |data| {
        enable_kinds(data);
        data.kinds.checks.insert(
            "old-box".into(),
            vec![
                found("claude", "/usr/bin/claude", "2.1.0"),
                found("codex", "/usr/bin/codex", "0.50.0"),
            ],
        );
        data.hosts.push(switchyard_proto::Host {
            name: "old-box".into(),
            ssh_target: "old-box".into(),
            daemon_version: Some("0.1.0".into()),
            status: switchyard_proto::HostStatus::Connected,
            update_command: None,
            claude_path: Some("/usr/bin/claude".into()),
            codex_path: Some("/usr/bin/codex".into()),
            opencode_path: None,
        });
    });
    pump_until("the host", || {
        controller
            .snapshot()
            .hosts
            .iter()
            .any(|h| h.name == "old-box")
    });
    let host = controller
        .snapshot()
        .hosts
        .iter()
        .find(|h| h.name == "old-box")
        .cloned()
        .unwrap();
    let view = crate::settings::SettingsView::new(ctx.clone());
    let window = gtk::Window::new();
    window.set_default_size(900, 800);
    window.set_child(Some(&view.root));
    window.present();
    let dialog = crate::settings::host_programs_dialog(&ctx, &view.root, &host);
    let check_row = |kind: &str| {
        named(dialog.upcast_ref(), &format!("sy-host-check-{kind}"))
            .downcast::<adw::ActionRow>()
            .expect("a row")
    };
    pump_until("what the host found", || {
        check_row("claude")
            .subtitle()
            .is_some_and(|s| s.contains("Version 2.1.0"))
    });
    let rows = all(dialog.upcast_ref(), &|w| {
        w.widget_name().starts_with("sy-host-check-")
    });
    assert_eq!(rows.len(), 3, "one row for each kind");
    let codex = check_row("codex").subtitle().unwrap_or_default();
    assert!(codex.contains("Version 0.50.0"), "{codex}");
    let missing = check_row("opencode").subtitle().unwrap_or_default();
    assert!(
        missing.contains("Update Switchyard on this computer"),
        "{missing}"
    );
    named(dialog.upcast_ref(), "sy-host-opencode");
    dialog.force_close();
    window.destroy();
    controller.stop();
}

fn the_page_of_an_agent_of_an_unknown_kind_opens() {
    let mute: KindOnWire = serde_json::from_value(json!({
        "wire": "mute", "name": "Mute", "program": "mute", "rules_file": "AGENTS.md",
        "home": "~/.mute", "abilities": {"answers": "telepathy", "steps": false}
    }))
    .unwrap();
    let page = asking_page(Some("mute"), vec![mute], 4);
    page.click("sy-ask-bar");
    pump_until("the note", || {
        all(&page.root(), &|w| {
            w.is::<gtk::Label>()
                && w.is_mapped()
                && w.downcast_ref::<gtk::Label>()
                    .is_some_and(|l| l.text() == "Answer it in its terminal.")
        })
        .len()
            == 1
    });
    assert!(
        shown_buttons(&page).is_empty(),
        "{:?}",
        shown_buttons(&page)
    );
    page.close();
}

/// The sentence that says OpenCode acts without asking stays on the page of every OpenCode agent,
/// also after the first-time notice has been read.
fn the_page_of_every_opencode_agent_says_that_it_does_not_ask() {
    const WORDS: &str = "OpenCode runs commands and edits files without asking, \
                         unless your OpenCode configuration says otherwise.";
    let page = Page::new(900, |data| {
        data.sessions[0].agent = switchyard_proto::AgentKind::OpenCode;
    });
    page.ctx.view.borrow_mut().opencode_told = true;
    set_session(&page, |s| s.agent = switchyard_proto::AgentKind::OpenCode);
    pump_until("the note of the page", || {
        shown(&page.root()).contains(WORDS)
    });
    page.close();
}

pub(crate) fn the_kinds_of_agents() {
    the_start_form(3, enable_kinds);
    the_start_form(2, |_| {});
    settings_show_the_third_program();
    a_blind_agent_has_a_banner();
    a_later_banner_of_the_page_has_no_warning_colour();
    default_agent_is_sent_only_when_the_owner_changed_it();
    an_opencode_permission_is_answered_yes_or_no_with_no_field();
    a_host_dialog_says_what_the_host_did_not_answer_for();
    the_page_of_an_agent_of_an_unknown_kind_opens();
    the_page_of_every_opencode_agent_says_that_it_does_not_ask();
}
