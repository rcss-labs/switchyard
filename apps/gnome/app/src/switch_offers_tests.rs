//! The offers of the limit line and the bar of a waiting switch, in a real window against the fake
//! Core. Called from the one test that owns GTK (`runterm::tests`).

use crate::engine_tests::sheets;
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
    switch_now_that_finds_gaps_asks_about_them();
    the_keyboard_stays_on_its_button();
    options_that_fail_are_not_asked_at_every_refresh();
}

fn the_limit_line_offers_the_other_engines() {
    let reset = Utc::now() + Duration::hours(2);
    let page = working(|data| {
        data.sessions[0].limit_stop = Some(stopped_at_limit(reset));
        data.switch.as_mut().unwrap().limits = vec![(AgentKind::Opencode, Some(reset))];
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
    until(&page, "the bar", || there(&page.root(), "sy-waiting-stay"));
    // While a switch is under way the limit line offers no other.
    assert!(!there(&page.root(), "sy-limit-switch-codex"));
    assert!(named(&page.root(), "sy-waiting-stay").has_css_class("suggested-action"));
    assert!(!named(&page.root(), "sy-waiting-now").has_css_class("suggested-action"));
    let keeps = |name: &str| {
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
    };
    keeps("sy-waiting-now");
    // The bar goes and the limit line comes: the keyboard goes to the engine tabs.
    assert!(named(&page.root(), "sy-waiting-stay").grab_focus());
    page.click("sy-waiting-stay");
    until(&page, "the offers", || {
        !there(&page.root(), "sy-waiting-stay") && there(&page.root(), "sy-limit-switch-codex")
    });
    assert!(!page.focus_is_in(&terminal));
    assert!(page.focus_is_in(&named(&page.root(), "sy-engine-bar")));
    keeps("sy-limit-switch-codex");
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

/// "Switch now" that is refused for what cannot be read asks about it in the sheet.
fn switch_now_that_finds_gaps_asks_about_them() {
    let gap = "Claude Code conversation of 2026-11-02";
    let page = working(|data| {
        data.sessions[0].switching = Some(Switching {
            to: AgentKind::Codex,
            phase: SwitchPhase::Finishing,
            gaps: vec![],
            by_itself: false,
        });
        data.switch.as_mut().unwrap().gaps = vec![gap.into()];
    });
    until(&page, "the bar of the waiting switch", || {
        there(&page.root(), "sy-waiting-now")
    });
    page.click("sy-waiting-now");
    // Pressed as soon as it is there: the time without presses is short.
    pump_until("the sheet", || sheets().len() == 1);
    let sheet = sheets().remove(0);
    assert!(says(&sheet, gap));
    assert!(there(&sheet, "sy-switch-cancel"));
    // It opens by itself, maybe under a click.
    let anyway = named(&sheet, "sy-switch-anyway")
        .downcast::<gtk::Button>()
        .unwrap();
    anyway.emit_clicked();
    pump_until_idle();
    let sent = || {
        page._core
            .last_params(method::SESSIONS_SWITCH_ENGINE)
            .unwrap()
    };
    assert_eq!(sent().get("accept_gaps"), None);
    let end = std::time::Instant::now() + std::time::Duration::from_millis(600);
    while std::time::Instant::now() < end {
        pump_until_idle();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    anyway.emit_clicked();
    until(&page, "the switch", || {
        page.controller.snapshot().agents[&page.id].agent == AgentKind::Codex
    });
    assert_eq!(sent()["accept_gaps"], true);
    assert_eq!(sent()["when"], "now");
    page.close();
}
