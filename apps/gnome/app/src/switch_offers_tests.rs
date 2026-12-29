//! The offers of the limit line and the bar of a waiting switch, in a real window against the fake
//! Core. Called from the one test that owns GTK (`runterm::tests`).

use crate::panel_tests::{all, named, running_terminal, Page};
use crate::runterm::tests::{pump_until, pump_until_idle};
use adw::prelude::*;
use app_core::testing::{enable_engine_switch, FakeData};
use chrono::{DateTime, Duration, Utc};
use switchyard_proto::*;

/// An agent that works with Claude Code and has no other engine.
fn working(edit: impl FnOnce(&mut FakeData)) -> Page {
    Page::new(1200, |data| {
        enable_engine_switch(data);
        let s = &mut data.sessions[0];
        s.agent = AgentKind::Claude;
        s.state = SessionState::Running;
        s.waiting_reason = None;
        s.question = None;
        s.engines = vec![];
        edit(data);
    })
}

fn stopped_at_limit(reset: DateTime<Utc>) -> LimitStop {
    LimitStop {
        agent: AgentKind::Claude,
        window: Some(LimitWindowId::FiveHours),
        resets_at: Some(reset),
        continued: 0,
    }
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

pub(crate) fn the_limit_line_and_the_waiting_switch() {
    the_limit_line_offers_the_other_engines();
    the_waiting_switch_shows_its_bar_and_stay_cancels();
    switch_now_is_one_call_and_no_cancel();
    the_keyboard_stays_on_its_button();
    options_that_fail_are_not_asked_at_every_refresh();
}

fn the_limit_line_offers_the_other_engines() {
    let reset = Utc::now() + Duration::hours(2);
    let page = working(|data| {
        data.sessions[0].limit_stop = Some(stopped_at_limit(reset));
        data.switch.as_mut().unwrap().limits = vec![(AgentKind::Opencode, reset)];
    });
    until(&page, "the offers of the limit line", || {
        there(&page.root(), "sy-limit-switch-codex")
    });
    let root = page.root();
    assert!(there(&root, "sy-limit-switch-opencode"));
    assert!(says(&root, "New at "));
    assert!(!there(&root, "sy-limit-switch-claude"));
    // An engine at its own limit is offered last, and the owner may choose it all the same.
    assert!(named(&root, "sy-limit-switch-opencode").is_sensitive());
    assert!(named(&root, "sy-limit-switch-codex").is_sensitive());
    page.close();
}

/// News that changes nothing shown draws nothing again: the keyboard stays on its button. A button
/// that goes leaves the keyboard outside the terminal.
fn the_keyboard_stays_on_its_button() {
    let page = working(|data| {
        data.sessions[0].limit_stop = Some(stopped_at_limit(Utc::now() + Duration::hours(2)));
        data.sessions[0].switching = Some(Switching {
            to: AgentKind::Codex,
            phase: SwitchPhase::Finishing,
            gaps: vec![],
            by_itself: false,
        });
    });
    let terminal = running_terminal(&page);
    until(&page, "the offers and the bar", || {
        there(&page.root(), "sy-limit-switch-codex") && there(&page.root(), "sy-waiting-stay")
    });
    assert!(named(&page.root(), "sy-waiting-stay").has_css_class("suggested-action"));
    assert!(!named(&page.root(), "sy-waiting-now").has_css_class("suggested-action"));
    for name in ["sy-waiting-now", "sy-limit-switch-codex"] {
        let button = named(&page.root(), name);
        assert!(button.grab_focus(), "{name}");
        let session = {
            let mut data = page._core.data();
            data.sessions[0].name = format!("renamed for {name}");
            data.sessions[0].clone()
        };
        page._core.push_event(&Event::SessionChanged(session));
        until(&page, "the news", || {
            page.controller.snapshot().agents[&page.id]
                .name
                .ends_with(name)
        });
        assert!(page.focus_is_in(&button), "{name} keeps the keyboard");
    }
    // The bar goes while the limit line stays.
    assert!(named(&page.root(), "sy-waiting-stay").grab_focus());
    page.click("sy-waiting-stay");
    until(&page, "the bar to go", || {
        !there(&page.root(), "sy-waiting-stay")
    });
    assert!(there(&page.root(), "sy-limit-switch-codex"));
    assert!(!page.focus_is_in(&terminal));
    // It goes to the engine tabs.
    assert!(page.focus_is_in(&named(&page.root(), "sy-engine-bar")));
    assert!(named(&page.root(), "sy-limit-switch-codex").grab_focus());
    let session = {
        let mut data = page._core.data();
        data.sessions[0].limit_stop = None;
        data.sessions[0].switching = None;
        data.sessions[0].clone()
    };
    page._core.push_event(&Event::SessionChanged(session));
    until(&page, "the buttons to go", || {
        !there(&page.root(), "sy-limit-switch-codex")
    });
    assert!(!page.focus_is_in(&terminal));
    page.close();
}

fn options_that_fail_are_not_asked_at_every_refresh() {
    let page = working(|data| {
        data.sessions[0].limit_stop = Some(stopped_at_limit(Utc::now() + Duration::hours(2)));
        data.failing_methods
            .push(method::SESSIONS_SWITCH_OPTIONS.into());
    });
    let asked = || {
        page._core
            .methods_called()
            .iter()
            .filter(|m| *m == method::SESSIONS_SWITCH_OPTIONS)
            .count()
    };
    until(&page, "the first question", || asked() == 1);
    let wait = |millis: u64| {
        let end = std::time::Instant::now() + std::time::Duration::from_millis(millis);
        while std::time::Instant::now() < end {
            page.view.refresh(&page.controller.snapshot());
            pump_until_idle();
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    };
    wait(2000);
    assert_eq!(asked(), 1, "not at every refresh");
    pump_until("the second question", || asked() == 2);
    pump_until_idle();
    // A hidden line asks nothing. Shown again as it was, it is asked for again.
    let stop = page._core.data().sessions[0].limit_stop.clone();
    let stopped = |stop: Option<LimitStop>| {
        let session = {
            let mut data = page._core.data();
            data.sessions[0].limit_stop = stop;
            data.sessions[0].clone()
        };
        page._core.push_event(&Event::SessionChanged(session));
    };
    stopped(None);
    until(&page, "the line to be hidden", || {
        !there(&page.root(), "sy-limit-offers")
    });
    // Longer than the pause after two failures.
    wait(11_000);
    assert_eq!(asked(), 2, "not while the line is hidden");
    stopped(stop);
    until(&page, "the third question", || asked() == 3);
    page.close();
}

fn the_waiting_switch_shows_its_bar_and_stay_cancels() {
    let page = working(|data| {
        data.sessions[0].switching = Some(Switching {
            to: AgentKind::Codex,
            phase: SwitchPhase::Finishing,
            gaps: vec![],
            by_itself: false,
        });
    });
    until(&page, "the bar of the waiting switch", || {
        there(&page.root(), "sy-waiting-stay")
    });
    let root = page.root();
    assert!(says(&root, "is finishing its task, then"));
    assert!(there(&root, "sy-waiting-now"));
    page.click("sy-waiting-stay");
    until(&page, "the switch to be given up", || {
        page.controller.snapshot().agents[&page.id]
            .switching
            .is_none()
    });
    assert!(!there(&page.root(), "sy-waiting-stay"));
}

/// "Switch now" is one call that asks for the switch now; the switch is not given up first.
fn switch_now_is_one_call_and_no_cancel() {
    let page = working(|data| {
        data.sessions[0].switching = Some(Switching {
            to: AgentKind::Codex,
            phase: SwitchPhase::Finishing,
            gaps: vec![],
            by_itself: false,
        });
    });
    until(&page, "the bar of the waiting switch", || {
        there(&page.root(), "sy-waiting-now")
    });
    page.click("sy-waiting-now");
    pump_until("the call of the switch", || {
        page._core
            .methods_called()
            .iter()
            .any(|m| *m == method::SESSIONS_SWITCH_ENGINE)
    });
    pump_until_idle();
    let calls = |wanted: &str| {
        page._core
            .methods_called()
            .iter()
            .filter(|m| *m == wanted)
            .count()
    };
    assert_eq!(calls(method::SESSIONS_SWITCH_ENGINE), 1);
    assert_eq!(calls(method::SESSIONS_SWITCH_CANCEL), 0);
    assert_eq!(
        page._core
            .last_params(method::SESSIONS_SWITCH_ENGINE)
            .unwrap()["when"],
        "now"
    );
    page.close();
}
