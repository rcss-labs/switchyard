//! The kinds of agents on screen: the start form, Settings, a host's check and the blind banner.
//! Called from the one test that owns GTK (`runterm::tests`).

use crate::panel_tests::{all, named, Page};
use crate::runterm::tests::{pump_until, pump_until_idle, rig_with_agent};
use adw::prelude::*;
use app_core::testing::{enable_kinds, FakeData};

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

pub(crate) fn the_kinds_of_agents() {
    the_start_form(3, enable_kinds);
    the_start_form(2, |_| {});
    settings_show_the_third_program();
    a_blind_agent_has_a_banner();
    default_agent_is_sent_only_when_the_owner_changed_it();
}
