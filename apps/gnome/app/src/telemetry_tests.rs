//! The "Telemetry" page of Settings in a real window against the fake Core. Called from the one
//! test that owns GTK (`runterm::tests`).

use crate::ctx::SettingsPage;
use crate::panel_tests::{all, named};
use crate::runterm::tests::{pump_until, pump_until_idle, rig_with_agent};
use adw::prelude::*;
use app_core::controller::Controller;
use app_core::testing::{enable_copies, enable_telemetry, FakeCore, FakeData};
use serde_json::json;
use std::rc::Rc;
use std::time::{Duration, Instant};
use switchyard_proto::method;

pub fn the_telemetry_page() {
    the_page_is_offered_only_with_the_capability();
    a_save_sends_telemetry_and_nothing_else();
    a_refused_address_is_said_beside_the_field();
    a_draft_does_not_switch_telemetry_back_on();
    an_unsaved_draft_is_said_to_be_untested();
    a_preview_of_a_megabyte_does_not_freeze();
    a_refused_address_does_not_keep_telemetry_on();
    a_refused_address_stays_while_telemetry_is_off();
    the_settings_are_read_again_when_the_page_is_shown();
    a_failed_status_call_is_said_on_its_own_line();
    the_status_line_says_each_state();
    a_tool_that_sends_its_own_says_what_is_left_out();
    test_shows_the_answer();
    the_preview_is_shown_as_it_came();
    status_is_not_asked_while_the_page_is_hidden();
    a_late_save_answer_keeps_what_was_edited_since();
    the_tabs_make_room_for_every_page_there_is();
    a_test_answer_does_not_outlive_a_save();
    what_was_said_of_the_address_and_the_cursor_stay();
    an_older_status_never_replaces_a_newer_one();
    the_preview_is_asked_once_and_not_shown_on_another_page();
    what_a_newer_core_put_in_the_setting_survives_a_save();
    an_overrule_changed_elsewhere_reaches_the_page();
}

fn pause(milliseconds: u64) {
    let until = Instant::now() + Duration::from_millis(milliseconds);
    pump_until("a while", || Instant::now() > until);
}

/// The next call of `method` is answered this much later, with what is true when it is asked.
fn later(host: &Host, method: &str, milliseconds: u64) {
    let delay = Duration::from_millis(milliseconds);
    host.core.data().later.late.insert(method.into(), delay);
}

fn a_late_save_answer_keeps_what_was_edited_since() {
    // The plain save, and the second try with the saved address.
    for refused in [false, true] {
        let host = Host::open(move |data| data.settings.telemetry.on = refused);
        let on: adw::SwitchRow = host.widget("sy-telemetry-on");
        let agents: adw::SwitchRow = host.widget("sy-telemetry-name-agents");
        let hosts: adw::SwitchRow = host.widget("sy-telemetry-name-hosts");
        if refused {
            on.set_active(false);
            host.widget::<adw::EntryRow>("sy-telemetry-address")
                .set_text("http://example.com");
        } else {
            on.set_active(true);
        }
        agents.set_active(true);
        later(&host, method::SETTINGS_SAVE, 600);
        host.click("sy-settings-save");
        pump_until("the save is under way", || {
            host.asked(method::SETTINGS_SAVE) == 1
        });
        on.set_active(refused);
        hosts.set_active(true);
        pump_until("saved", || host.text("sy-telemetry-saved") == "Saved");
        assert_eq!(on.is_active(), refused, "the newer edit stays");
        assert!(agents.is_active() && hosts.is_active());
        assert_eq!(
            host.text("sy-telemetry-unsaved"),
            "Test and the preview use what is saved."
        );
        host.close();
    }
}

fn the_tabs_make_room_for_every_page_there_is() {
    let host = Host::new(|data| {
        enable_telemetry(data);
        enable_copies(data);
        app_core::testing::enable_routines(data);
    });
    pump_until("the disk page", || {
        SettingsPage::offered(&host.controller.snapshot()).contains(&SettingsPage::Disk)
    });
    host.view.show_page(SettingsPage::Telemetry);
    let strip = || {
        all(&host.root(), &|w| {
            w.downcast_ref::<gtk::ToggleButton>()
                .is_some_and(|b| b.label().as_deref() == Some("Telemetry"))
        })
        .remove(0)
        .parent()
        .unwrap()
    };
    let at = |width: i32| {
        // The view comes out 10 px narrower than the window that is asked for.
        host.window.set_default_size(width + 10, 800);
        let started = Instant::now();
        pump_until("the width", || {
            if started.elapsed() > Duration::from_secs(5) {
                panic!("asked {width}, the view is {}", host.view.root.width());
            }
            host.view.root.width() == width
        });
        pump_until_idle();
        pause(300);
        strip()
    };
    // The eleven tabs are about 1083 px wide.
    assert!(!at(980).is_mapped(), "a drop-down where they would not fit");
    let wide = at(1100);
    assert!(wide.is_mapped(), "tabs where they fit");
    assert!(wide.width() + 16 <= 1100, "{}", wide.width());
    host.close();
}

fn a_test_answer_does_not_outlive_a_save() {
    let host = Host::open(|_| {});
    host.click("sy-telemetry-test");
    pump_until("the answer", || {
        !host.text("sy-telemetry-tested").is_empty()
            && host.text("sy-telemetry-tested") != "Testing\u{2026}"
    });
    host.widget::<adw::SwitchRow>("sy-telemetry-name-agents")
        .set_active(true);
    host.click("sy-settings-save");
    pump_until("saved", || host.text("sy-telemetry-saved") == "Saved");
    assert_eq!(host.text("sy-telemetry-tested"), "");
    // One that is still under way is dropped.
    later(&host, method::TELEMETRY_TEST, 800);
    host.click("sy-telemetry-test");
    host.widget::<adw::SwitchRow>("sy-telemetry-name-hosts")
        .set_active(true);
    host.click("sy-settings-save");
    pump_until("saved", || host.text("sy-telemetry-saved") == "Saved");
    let test: gtk::Button = host.widget("sy-telemetry-test");
    pump_until("the late answer", || test.is_sensitive());
    assert_eq!(host.text("sy-telemetry-tested"), "");
    host.close();
}

fn what_was_said_of_the_address_and_the_cursor_stay() {
    let host = Host::open(|data| data.settings.telemetry.on = true);
    let address: adw::EntryRow = host.widget("sy-telemetry-address");
    address.set_text("http://example.com");
    host.click("sy-settings-save");
    pump_until("the refusal", || {
        !host.text("sy-telemetry-address-error").is_empty()
    });
    address.set_position(4);
    host.core.data().settings.telemetry.names.hosts = true;
    host.controller.load_settings();
    pump_until("the new settings", || {
        host.controller
            .snapshot()
            .settings
            .unwrap()
            .telemetry
            .names
            .hosts
    });
    host.view.refresh(&host.controller.snapshot());
    pump_until_idle();
    assert_eq!(address.position(), 4);
    assert_eq!(
        host.text("sy-telemetry-address-error"),
        "Use https, or http to this computer."
    );
    host.close();
}

fn an_older_status_never_replaces_a_newer_one() {
    let host = Host::open(|_| {});
    let asked = host.asked(method::TELEMETRY_STATUS);
    later(&host, method::TELEMETRY_STATUS, 1500);
    pump_until("the slow look", || {
        host.asked(method::TELEMETRY_STATUS) > asked
    });
    host.status(json!({"state": "paused", "figures": 0, "without_names": false, "tools": []}));
    pump_until("the newer one", || {
        host.text("sy-telemetry-status") == "paused"
    });
    // Everything the line says from now on: a later look would put an old answer right again.
    let said: Rc<std::cell::RefCell<Vec<String>>> = Rc::default();
    let sink = said.clone();
    host.widget::<gtk::Label>("sy-telemetry-status")
        .connect_label_notify(move |label| sink.borrow_mut().push(label.text().into()));
    pause(2000);
    assert!(
        said.borrow().iter().all(|s| s == "paused"),
        "{:?}",
        said.borrow()
    );
    host.close();
}

fn the_preview_is_asked_once_and_not_shown_on_another_page() {
    let host = Host::open(|_| {});
    let show: gtk::Button = host.widget("sy-telemetry-show");
    later(&host, method::TELEMETRY_PREVIEW, 800);
    host.click("sy-telemetry-show");
    assert!(!show.is_sensitive());
    host.view.show_page(SettingsPage::General);
    pause(1200);
    assert!(show.is_sensitive());
    assert!(all(&host.root(), &|w| w.widget_name()
        == "sy-telemetry-preview-text")
    .is_empty());
    host.close();
}

fn an_overrule_changed_elsewhere_reaches_the_page() {
    let host = Host::open(|_| {});
    let claude: adw::ComboRow = host.widget("sy-telemetry-own-claude");
    // A known word, and one of a newer version, which makes the list longer.
    for (word, at) in [("send", 1), ("ask", 3)] {
        host.core.data().settings.telemetry.own.claude = word.into();
        host.controller.load_settings();
        pump_until("the new settings", || {
            let settings = host.controller.snapshot().settings.unwrap();
            settings.telemetry.own.claude == word
        });
        host.view.refresh(&host.controller.snapshot());
        assert_eq!(claude.selected(), at, "{word}");
        assert_eq!(host.text("sy-telemetry-unsaved"), "");
    }
    host.close();
}

fn what_a_newer_core_put_in_the_setting_survives_a_save() {
    let host = Host::open(|data| {
        data.telemetry.as_mut().unwrap().newer =
            json!({"header": "x", "names": {"branches": true}});
    });
    host.widget::<adw::SwitchRow>("sy-telemetry-name-agents")
        .set_active(true);
    host.click("sy-settings-save");
    pump_until("saved", || host.text("sy-telemetry-saved") == "Saved");
    let sent = host.core.last_params(method::SETTINGS_SAVE).unwrap();
    let sent = &sent["settings"]["telemetry"];
    assert_eq!(sent["header"], json!("x"));
    assert_eq!(sent["names"]["branches"], json!(true));
    assert_eq!(sent["names"]["agents"], json!(true));
    host.close();
}

struct Host {
    core: FakeCore,
    controller: Controller,
    view: Rc<crate::settings::SettingsView>,
    window: adw::Window,
    _dir: tempfile::TempDir,
}

impl Host {
    fn new(edit: impl FnOnce(&mut FakeData)) -> Host {
        let dir = tempfile::tempdir().unwrap();
        let (core, controller, ctx, _id) = rig_with_agent(dir.path(), edit);
        pump_until("the settings", || controller.snapshot().settings.is_some());
        let view = crate::settings::SettingsView::new(ctx);
        let window = adw::Window::new();
        window.set_default_size(900, 800);
        window.set_content(Some(&view.root));
        window.present();
        view.show_page(SettingsPage::General);
        pump_until_idle();
        Host {
            core,
            controller,
            view,
            window,
            _dir: dir,
        }
    }

    /// The page, open on a Core that has the feature.
    fn open(edit: impl FnOnce(&mut FakeData)) -> Host {
        let host = Host::new(|data| {
            enable_telemetry(data);
            edit(data);
        });
        host.view.show_page(SettingsPage::Telemetry);
        pump_until("the status", || {
            !host.text("sy-telemetry-status").is_empty()
        });
        host
    }

    fn root(&self) -> gtk::Widget {
        self.window.clone().upcast()
    }

    fn widget<T: IsA<gtk::Widget>>(&self, name: &str) -> T {
        named(&self.root(), name)
            .downcast()
            .unwrap_or_else(|_| panic!("{name} is something else"))
    }

    fn text(&self, name: &str) -> String {
        all(&self.root(), &|w| w.widget_name() == name && w.is_mapped())
            .first()
            .and_then(|w| w.downcast_ref::<gtk::Label>())
            .map(|l| l.text().to_string())
            .unwrap_or_default()
    }

    fn click(&self, name: &str) {
        self.widget::<gtk::Button>(name).emit_clicked();
        pump_until_idle();
    }

    fn asked(&self, method: &str) -> usize {
        let called = self.core.methods_called();
        called.iter().filter(|m| *m == method).count()
    }

    fn status(&self, status: serde_json::Value) {
        self.core.data().telemetry.as_mut().unwrap().status = status;
    }

    /// Leaves the page and comes back, which asks at once.
    fn again(&self) {
        self.view.show_page(SettingsPage::General);
        pump_until_idle();
        self.view.show_page(SettingsPage::Telemetry);
        pump_until_idle();
    }

    fn close(self) {
        self.window.destroy();
        self.controller.stop();
    }
}

fn the_page_is_offered_only_with_the_capability() {
    let older = Host::new(|_| {});
    let offered = |host: &Host| {
        SettingsPage::offered(&host.controller.snapshot()).contains(&SettingsPage::Telemetry)
    };
    assert!(!offered(&older));
    let tab = |host: &Host| {
        all(&host.root(), &|w| {
            w.downcast_ref::<gtk::ToggleButton>()
                .is_some_and(|b| b.label().as_deref() == Some("Telemetry") && b.get_visible())
        })
        .len()
    };
    assert_eq!(tab(&older), 0);
    older.close();
    let newer = Host::new(enable_telemetry);
    assert!(offered(&newer));
    assert_eq!(tab(&newer), 1);
    newer.close();
}

fn a_save_sends_telemetry_and_nothing_else() {
    let host = Host::open(|data| {
        // A stored address that would be refused today does not stop switching off.
        data.settings.telemetry.on = true;
        data.settings.telemetry.endpoint = "http://example.com".into();
        data.settings.telemetry.own.codex = "ask".into();
    });
    assert_eq!(host.asked(method::SETTINGS_SAVE), 0);
    host.widget::<adw::SwitchRow>("sy-telemetry-on")
        .set_active(false);
    host.widget::<adw::SwitchRow>("sy-telemetry-name-agents")
        .set_active(true);
    let before = host.asked(method::TELEMETRY_STATUS);
    host.click("sy-settings-save");
    pump_until("saved", || host.text("sy-telemetry-saved") == "Saved");
    assert_eq!(
        host.core.last_params(method::SETTINGS_SAVE).unwrap(),
        json!({"settings": {"telemetry": {
            "on": false, "endpoint": "http://example.com",
            "names": {"agents": true, "repositories": false, "hosts": false, "custom_tools": false},
            "own": {"claude": "auto", "codex": "ask"},
        }}})
    );
    pump_until("the status again", || {
        host.asked(method::TELEMETRY_STATUS) > before
    });
    host.close();
}

fn a_draft_does_not_switch_telemetry_back_on() {
    // Another app switches off while a name is being edited here: before this app has read the
    // settings again, and after.
    for seen in [false, true] {
        let host = Host::open(|data| data.settings.telemetry.on = true);
        host.widget::<adw::SwitchRow>("sy-telemetry-name-agents")
            .set_active(true);
        host.core.data().settings.telemetry.on = false;
        if seen {
            host.controller.load_settings();
            pump_until("the new settings", || {
                !host.controller.snapshot().settings.unwrap().telemetry.on
            });
            host.view.refresh(&host.controller.snapshot());
            assert!(!host.widget::<adw::SwitchRow>("sy-telemetry-on").is_active());
            assert!(host
                .widget::<adw::SwitchRow>("sy-telemetry-name-agents")
                .is_active());
        }
        host.click("sy-settings-save");
        pump_until("saved", || host.text("sy-telemetry-saved") == "Saved");
        let sent = host.core.last_params(method::SETTINGS_SAVE).unwrap();
        assert_eq!(sent["settings"]["telemetry"]["on"], json!(false));
        assert_eq!(
            sent["settings"]["telemetry"]["names"]["agents"],
            json!(true)
        );
        assert!(!host.widget::<adw::SwitchRow>("sy-telemetry-on").is_active());
        host.close();
    }
}

fn an_unsaved_draft_is_said_to_be_untested() {
    const NOTE: &str = "Test and the preview use what is saved.";
    let host = Host::open(|_| {});
    assert_eq!(host.text("sy-telemetry-unsaved"), "");
    let agents: adw::SwitchRow = host.widget("sy-telemetry-name-agents");
    agents.set_active(true);
    assert_eq!(host.text("sy-telemetry-unsaved"), NOTE);
    host.click("sy-telemetry-show");
    pump_until("the dialog", || {
        host.text("sy-telemetry-preview-unsaved") == NOTE
    });
    agents.set_active(false);
    assert_eq!(host.text("sy-telemetry-unsaved"), "");
    host.widget::<adw::ComboRow>("sy-telemetry-own-codex")
        .set_selected(1);
    assert_eq!(host.text("sy-telemetry-unsaved"), NOTE);
    host.click("sy-settings-save");
    pump_until("saved", || host.text("sy-telemetry-saved") == "Saved");
    assert_eq!(host.text("sy-telemetry-unsaved"), "");
    host.close();
}

fn a_preview_of_a_megabyte_does_not_freeze() {
    let point = r#"{"asInt":"2","timeUnixNano":"1798286710000000000"},"#;
    let body = format!("[{}{{}}]", point.repeat(1_000_000 / point.len()));
    let sent = body.clone();
    let host = Host::open(|data| data.telemetry.as_mut().unwrap().body = sent);
    let started = Instant::now();
    host.click("sy-telemetry-show");
    pump_until("the dialog", || {
        !all(&host.root(), &|w| {
            w.widget_name() == "sy-telemetry-preview-text" && w.is_mapped() && w.height() > 0
        })
        .is_empty()
    });
    pump_until_idle();
    eprintln!("a preview of 1 MB: {:?}", started.elapsed());
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "{:?}",
        started.elapsed()
    );
    let text: gtk::TextView = host.widget("sy-telemetry-preview-text");
    assert_eq!(crate::util::text_of(&text).replace('\n', ""), body);
    // The cursor is at the start, so that a first click does not move the view.
    assert_eq!(text.buffer().cursor_position(), 0);
    assert!(text.is_cursor_visible() && !text.is_editable());
    host.close();
}

fn a_refused_address_does_not_keep_telemetry_on() {
    let host = Host::open(|data| data.settings.telemetry.on = true);
    host.widget::<adw::SwitchRow>("sy-telemetry-on")
        .set_active(false);
    let address: adw::EntryRow = host.widget("sy-telemetry-address");
    address.set_text("http://example.com");
    host.click("sy-settings-save");
    pump_until("saved", || host.text("sy-telemetry-saved") == "Saved");
    let stored = host.core.data().settings.telemetry.clone();
    assert!(!stored.on);
    assert_eq!(stored.endpoint, "http://localhost:4318");
    assert_eq!(address.text(), "http://example.com", "what was typed stays");
    assert_eq!(
        host.text("sy-telemetry-address-error"),
        "Switched off. The address was not saved."
    );
    host.close();
}

fn a_refused_address_stays_while_telemetry_is_off() {
    let host = Host::open(|_| {});
    let address: adw::EntryRow = host.widget("sy-telemetry-address");
    address.set_text("http://example.com");
    host.click("sy-settings-save");
    pump_until("the refusal", || {
        host.text("sy-telemetry-address-error") == "Use https, or http to this computer."
    });
    pump_until_idle();
    assert_eq!(address.text(), "http://example.com");
    assert_eq!(host.text("sy-telemetry-saved"), "");
    assert_eq!(host.asked(method::SETTINGS_SAVE), 1, "no second try");
    host.close();
}

fn the_settings_are_read_again_when_the_page_is_shown() {
    let host = Host::open(|_| {});
    host.widget::<adw::SwitchRow>("sy-telemetry-name-agents")
        .set_active(true);
    host.window.set_visible(false);
    pump_until_idle();
    host.core.data().settings.telemetry.names.hosts = true;
    let asked = host.asked(method::SETTINGS_GET);
    host.window.present();
    pump_until("the settings are read", || {
        host.asked(method::SETTINGS_GET) > asked
            && host
                .controller
                .snapshot()
                .settings
                .unwrap()
                .telemetry
                .names
                .hosts
    });
    host.view.refresh(&host.controller.snapshot());
    for name in ["sy-telemetry-name-agents", "sy-telemetry-name-hosts"] {
        assert!(host.widget::<adw::SwitchRow>(name).is_active(), "{name}");
    }
    host.close();
}

fn a_failed_status_call_is_said_on_its_own_line() {
    let host = Host::open(|data| {
        data.telemetry.as_mut().unwrap().status = json!({"state": "problem", "figures": 0,
            "without_names": false, "problem": "The collector refused.", "tools": []});
    });
    host.core
        .data()
        .failing_methods
        .push(method::TELEMETRY_STATUS.into());
    pump_until("the failure", || {
        host.text("sy-telemetry-unasked") == "Could not ask for the status: injected failure"
    });
    assert_eq!(
        host.text("sy-telemetry-problem"),
        "\u{25b2} The collector refused."
    );
    host.core.data().failing_methods.clear();
    pump_until("asked again", || {
        host.text("sy-telemetry-unasked").is_empty()
    });
    host.close();
}

fn a_refused_address_is_said_beside_the_field() {
    let host = Host::open(|data| data.settings.telemetry.on = true);
    let address: adw::EntryRow = host.widget("sy-telemetry-address");
    assert_eq!(address.text(), "http://localhost:4318");
    address.set_text("http://example.com");
    host.click("sy-settings-save");
    pump_until("the refusal", || {
        host.text("sy-telemetry-address-error") == "Use https, or http to this computer."
    });
    assert_eq!(address.text(), "http://example.com", "what was typed stays");
    assert_eq!(host.text("sy-telemetry-saved"), "");
    address.set_text("https://otel.example.com");
    pump_until_idle();
    assert_eq!(host.text("sy-telemetry-address-error"), "");
    host.close();
}

fn the_status_line_says_each_state() {
    let host = Host::open(|_| {});
    assert_eq!(host.text("sy-telemetry-status"), "Off. Nothing is sent.");
    host.status(
        json!({"state": "ok", "figures": 212, "without_names": false,
        "last_sent_at": "2026-12-26T14:05:10Z", "last_answer": "200", "tools": []}),
    );
    pump_until("the next look", || {
        host.text("sy-telemetry-status")
            .contains("212 figures \u{b7} the collector said 200")
    });
    assert_eq!(host.text("sy-telemetry-problem"), "");
    // What the collector or Core says is never markup.
    let problem = "The collector does not answer. <b>&next</b> try 14:06.";
    host.status(
        json!({"state": "waiting", "figures": 0, "without_names": false,
        "problem": problem, "next_try_at": "2026-12-26T14:06:10Z", "tools": []}),
    );
    host.again();
    pump_until("waiting", || {
        host.text("sy-telemetry-status")
            .starts_with("Waiting to send again \u{b7} next try ")
    });
    assert_eq!(
        host.text("sy-telemetry-problem"),
        format!("\u{25b2} {problem}")
    );
    host.status(
        json!({"state": "problem", "figures": 0, "without_names": false,
        "problem": "The collector refused.", "last_answer": "404", "tools": []}),
    );
    host.again();
    pump_until("a problem", || {
        host.text("sy-telemetry-status") == "Problem \u{b7} the collector said 404"
    });
    host.close();
}

fn a_tool_that_sends_its_own_says_what_is_left_out() {
    let host = Host::open(|data| {
        data.telemetry.as_mut().unwrap().status = json!({"state": "off", "figures": 0,
        "without_names": false, "tools": [
            {"agent": "claude", "sends_itself": true,
             "why": "settings.json: <CLAUDE_CODE_ENABLE_TELEMETRY>", "leaves": ["tokens", "cost"]},
            {"agent": "codex", "sends_itself": false, "why": "", "leaves": []},
            {"agent": "open<code", "sends_itself": false, "why": "", "leaves": []},
        ]});
    });
    let claude: adw::ComboRow = host.widget("sy-telemetry-own-claude");
    assert_eq!(claude.title(), "Claude Code");
    assert_eq!(
        claude.subtitle().unwrap(),
        "Sends its own (settings.json: <CLAUDE_CODE_ENABLE_TELEMETRY>)\nTokens and cost left out"
    );
    assert!(!claude.uses_markup());
    let codex: adw::ComboRow = host.widget("sy-telemetry-own-codex");
    assert_eq!(codex.subtitle().unwrap(), "Does not send its own");
    let other: adw::ActionRow = host.widget("sy-telemetry-tool-open<code");
    assert_eq!(other.title(), "open<code");
    assert!(!other.uses_markup());
    host.close();
}

fn test_shows_the_answer() {
    let host = Host::open(|_| {});
    let before = host.asked(method::TELEMETRY_STATUS);
    host.click("sy-telemetry-test");
    pump_until("the answer", || {
        host.text("sy-telemetry-tested") == "Test: the collector said 200 {}"
    });
    pump_until("the status again", || {
        host.asked(method::TELEMETRY_STATUS) > before
    });
    host.core.data().telemetry.as_mut().unwrap().tested = json!({"ok": false, "answer": "<i>no"});
    // Something is changed and not saved: the test is of what is saved, and says so.
    host.widget::<adw::EntryRow>("sy-telemetry-address")
        .set_text("https://otel.example.com");
    host.click("sy-telemetry-test");
    pump_until("the second answer", || {
        host.text("sy-telemetry-tested") == "The test failed: <i>no"
    });
    host.close();
}

fn the_preview_is_shown_as_it_came() {
    let body = "{\"resourceMetrics\":[{\"x\":\"<b>& \u{5e9}\"}]}";
    let host = Host::open(|data| data.telemetry.as_mut().unwrap().body = body.into());
    host.click("sy-telemetry-show");
    pump_until("the dialog", || {
        !all(&host.root(), &|w| {
            w.widget_name() == "sy-telemetry-preview-text" && w.is_mapped()
        })
        .is_empty()
    });
    let text: gtk::TextView = host.widget("sy-telemetry-preview-text");
    assert_eq!(crate::util::text_of(&text), body);
    assert!(!text.is_editable() && text.is_monospace());
    host.close();
}

fn status_is_not_asked_while_the_page_is_hidden() {
    let host = Host::open(|_| {});
    let asked = host.asked(method::TELEMETRY_STATUS);
    pump_until("the next look", || {
        host.asked(method::TELEMETRY_STATUS) > asked + 1
    });
    let pause = || {
        let until = Instant::now() + Duration::from_millis(1200);
        pump_until("a while", || Instant::now() > until);
    };
    host.view.show_page(SettingsPage::General);
    pump_until_idle();
    let asked = host.asked(method::TELEMETRY_STATUS);
    pause();
    assert_eq!(host.asked(method::TELEMETRY_STATUS), asked, "another page");
    host.view.show_page(SettingsPage::Telemetry);
    pump_until_idle();
    host.window.set_visible(false);
    pump_until_idle();
    let asked = host.asked(method::TELEMETRY_STATUS);
    pause();
    assert_eq!(host.asked(method::TELEMETRY_STATUS), asked, "no window");
    host.close();
}
