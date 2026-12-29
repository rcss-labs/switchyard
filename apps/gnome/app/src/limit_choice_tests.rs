//! The choice at a limit in the Info tab of an agent and on the Agents page of Settings, in a real
//! window against the fake Core. Called from the one test that owns GTK (`runterm::tests`).

use crate::ctx::SettingsPage;
use crate::panel_tests::{all, named, Page};
use crate::runterm::tests::{pump_until, pump_until_idle, rig_with_agent};
use adw::prelude::*;
use app_core::panel::Panel;
use app_core::testing::{enable_engine_switch, FakeData};
use serde_json::Value;
use switchyard_proto::*;

fn show_info(page: &Page) {
    page.view
        .select(&page.id, Some(Panel::Info), &page.controller.snapshot());
    pump_until_idle();
}

fn agent_page(edit: impl FnOnce(&mut FakeData)) -> Page {
    Page::new(1200, |data| {
        enable_engine_switch(data);
        let s = &mut data.sessions[0];
        s.state = SessionState::Running;
        s.waiting_reason = None;
        s.question = None;
        edit(data);
    })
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

fn there(root: &gtk::Widget, name: &str) -> bool {
    all(root, &|w| w.widget_name() == name && w.is_mapped()).len() == 1
}

fn says(root: &gtk::Widget, text: &str) -> bool {
    all(root, &|w| w.is_mapped()).into_iter().any(|w| {
        w.downcast_ref::<gtk::Label>()
            .is_some_and(|l| l.text().contains(text))
    })
}

fn switch_row(root: &gtk::Widget) -> adw::SwitchRow {
    named(root, "sy-choice-on").downcast().expect("the switch")
}

fn press(root: &gtk::Widget, name: &str) {
    named(root, name)
        .downcast::<gtk::Button>()
        .expect("a button")
        .emit_clicked();
    pump_until_idle();
}

/// The parameters of the last call of `method`, as the fake Core got them.
fn sent(page: &Page, method: &str) -> Option<Value> {
    page._core.last_params(method)
}

pub(crate) fn the_limit_choice_of_the_agent_and_of_settings() {
    info_says_from_settings_until_it_is_changed();
    a_change_in_info_is_for_this_agent_only();
    use_the_default_goes_back();
    turning_it_on_says_what_is_given_away();
    open_code_not_last_says_that_it_tells_no_limits();
    settings_save_only_this_key();
}

fn info_says_from_settings_until_it_is_changed() {
    let page = agent_page(|_| {});
    show_info(&page);
    until(&page, "the Info tab", || {
        there(&page.root(), "sy-choice-on")
    });
    assert!(says(&page.root(), "From Settings"));
    assert!(!says(&page.root(), "Set for this agent"));
    switch_row(&page.root()).set_active(true);
    until(&page, "the agent's own choice", || {
        says(&page.root(), "Set for this agent")
    });
    assert!(there(&page.root(), "sy-use-default"));
}

fn a_change_in_info_is_for_this_agent_only() {
    let page = agent_page(|_| {});
    show_info(&page);
    until(&page, "the Info tab", || {
        there(&page.root(), "sy-choice-on")
    });
    switch_row(&page.root()).set_active(true);
    until(&page, "the call to Core", || {
        sent(&page, method::SESSIONS_ON_LIMIT).is_some()
    });
    let call = sent(&page, method::SESSIONS_ON_LIMIT).unwrap();
    assert_eq!(call["id"], page.id.as_str());
    assert_eq!(call["on_limit"]["on"], true);
    assert!(
        sent(&page, method::SETTINGS_SAVE).is_none(),
        "Settings are not changed"
    );
}

fn use_the_default_goes_back() {
    let page = agent_page(|data| {
        data.sessions[0].on_limit = Some(OnLimit {
            on: true,
            order: vec![],
        });
    });
    show_info(&page);
    until(&page, "the own choice", || {
        says(&page.root(), "Set for this agent")
    });
    press(&page.root(), "sy-use-default");
    until(&page, "the default", || says(&page.root(), "From Settings"));
    let call = sent(&page, method::SESSIONS_ON_LIMIT).unwrap();
    assert!(call["on_limit"].is_null(), "{call}");
}

fn turning_it_on_says_what_is_given_away() {
    let page = agent_page(|_| {});
    show_info(&page);
    until(&page, "the Info tab", || {
        there(&page.root(), "sy-choice-on")
    });
    assert!(!says(&page.root(), "is given to these engines"));
    switch_row(&page.root()).set_active(true);
    until(&page, "what is given away", || {
        says(
            &page.root(),
            "At a limit the conversation is given to these engines and their providers without a question.",
        )
    });
}

fn open_code_not_last_says_that_it_tells_no_limits() {
    let page = agent_page(|_| {});
    show_info(&page);
    until(&page, "the Info tab", || {
        there(&page.root(), "sy-choice-opencode")
    });
    assert!(!says(&page.root(), "OpenCode tells no limits"));
    // OpenCode goes from last to the top: Codex comes after it, ticked.
    press(&page.root(), "sy-choice-up-opencode");
    press(&page.root(), "sy-choice-up-opencode");
    until(&page, "the note", || {
        says(&page.root(), "OpenCode tells no limits")
    });
}

fn settings_save_only_this_key() {
    let dir = tempfile::tempdir().unwrap();
    let (core, controller, ctx, _) = rig_with_agent(dir.path(), enable_engine_switch);
    pump_until("the settings", || controller.snapshot().settings.is_some());
    let view = crate::settings::SettingsView::new(ctx);
    let window = gtk::Window::new();
    window.set_default_size(900, 800);
    window.set_child(Some(&view.root));
    window.present();
    view.show_page(SettingsPage::Agents);
    pump_until("the default choice", || {
        view.refresh(&controller.snapshot());
        there(view.root.upcast_ref(), "sy-choice-on")
    });
    switch_row(view.root.upcast_ref()).set_active(true);
    pump_until("the save", || {
        core.last_params(method::SETTINGS_SAVE).is_some()
    });
    let params = core.last_params(method::SETTINGS_SAVE).unwrap();
    let keys: Vec<&String> = params["settings"].as_object().unwrap().keys().collect();
    assert_eq!(keys, vec!["on_limit"], "{params}");
    window.destroy();
    controller.stop();
}
