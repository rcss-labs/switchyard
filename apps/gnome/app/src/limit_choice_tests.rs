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
    settings_show_and_save_what_was_chosen_last();
    use_the_default_waits_for_the_call_before_it();
    a_refused_choice_is_said_and_taken_back();
    the_keyboard_stays_in_the_rows();
}

fn info_says_from_settings_until_it_is_changed() {
    let page = agent_page(|_| {});
    show_info(&page);
    until(&page, "the Info tab", || {
        there(&page.root(), "sy-choice-on")
    });
    assert!(says(&page.root(), "From Settings"));
    assert!(says(&page.root(), "At a limit"));
    assert!(
        !there(&page.root(), "sy-use-default"),
        "it follows Settings"
    );
    let first: adw::ActionRow = named(&page.root(), "sy-choice-claude").downcast().unwrap();
    assert_eq!(first.title(), "1. Claude Code");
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

/// Changes made while Core is slow: what is shown is what was chosen, and Core stores the same,
/// also when the page is left meanwhile.
fn settings_show_and_save_what_was_chosen_last() {
    let dir = tempfile::tempdir().unwrap();
    let (core, controller, ctx, _) = rig_with_agent(dir.path(), |data| {
        enable_engine_switch(data);
        data.method_delays.insert(
            method::SETTINGS_SAVE.into(),
            std::time::Duration::from_millis(300),
        );
    });
    pump_until("the settings", || controller.snapshot().settings.is_some());
    let view = crate::settings::SettingsView::new(ctx);
    let window = adw::Window::new();
    window.set_default_size(900, 800);
    window.set_content(Some(&view.root));
    window.present();
    view.show_page(SettingsPage::Agents);
    let root: gtk::Widget = view.root.clone().upcast();
    let follow = |what: &str, done: &dyn Fn() -> bool| {
        pump_until(what, || {
            view.refresh(&controller.snapshot());
            done()
        });
        pump_until_idle();
    };
    follow("the default choice", &|| there(&root, "sy-choice-on"));
    let tick = || -> gtk::CheckButton { named(&root, "sy-choice-tick-codex").downcast().unwrap() };
    switch_row(&root).set_active(true);
    switch_row(&root).set_active(false);
    tick().set_active(false);
    view.show_page(SettingsPage::General);
    view.show_page(SettingsPage::Agents);
    follow("the page again", &|| there(&root, "sy-choice-on"));
    let shows = || !switch_row(&root).is_active() && !tick().is_active();
    assert!(shows(), "the change on its way is shown");
    let stored = || {
        let settings = core.data().settings.clone();
        let codex = settings
            .on_limit
            .order
            .iter()
            .find(|c| c.agent == AgentKind::Codex)
            .unwrap()
            .used;
        (settings.on_limit.on, codex)
    };
    follow("Core to store it", &|| stored() == (false, false));
    let end = std::time::Instant::now() + std::time::Duration::from_millis(900);
    follow("no more calls", &|| std::time::Instant::now() > end);
    assert_eq!(stored(), (false, false));
    assert!(shows());
    window.destroy();
    controller.stop();
}

fn use_the_default_waits_for_the_call_before_it() {
    let page = agent_page(|data| {
        data.method_delays.insert(
            method::SESSIONS_ON_LIMIT.into(),
            std::time::Duration::from_millis(300),
        );
    });
    show_info(&page);
    until(&page, "the Info tab", || {
        there(&page.root(), "sy-choice-on")
    });
    switch_row(&page.root()).set_active(true);
    press(&page.root(), "sy-use-default");
    assert!(says(&page.root(), "From Settings"), "shown at once");
    assert!(!switch_row(&page.root()).is_active());
    until(&page, "both calls", || {
        sent(&page, method::SESSIONS_ON_LIMIT).is_some_and(|c| c["on_limit"].is_null())
    });
    let end = std::time::Instant::now() + std::time::Duration::from_millis(900);
    until(&page, "the answers", || std::time::Instant::now() > end);
    assert!(says(&page.root(), "From Settings"));
    assert!(page._core.data().sessions[0].on_limit.is_none());
    page.close();
}

fn a_refused_choice_is_said_and_taken_back() {
    let page = agent_page(|data| {
        data.failing_methods.push(method::SESSIONS_ON_LIMIT.into());
    });
    show_info(&page);
    until(&page, "the Info tab", || {
        there(&page.root(), "sy-choice-on")
    });
    switch_row(&page.root()).set_active(true);
    until(&page, "the refusal to be said", || !page.said().is_empty());
    assert!(!switch_row(&page.root()).is_active());
    assert!(says(&page.root(), "From Settings"));
    page.close();
}

fn the_keyboard_stays_in_the_rows() {
    let page = agent_page(|_| {});
    show_info(&page);
    until(&page, "the Info tab", || {
        there(&page.root(), "sy-choice-down-claude")
    });
    let button = named(&page.root(), "sy-choice-down-claude");
    assert!(button.grab_focus());
    page.view.refresh(&page.controller.snapshot());
    pump_until_idle();
    assert!(page.focus_is_in(&button), "nothing changed, nothing drawn");
    press(&page.root(), "sy-choice-down-claude");
    until(&page, "the new order", || {
        sent(&page, method::SESSIONS_ON_LIMIT).is_some()
    });
    assert!(
        page.focus_is_in(&named(&page.root(), "sy-choice-down-claude")),
        "the button moved with its row and keeps the keyboard"
    );
    page.close();
}
