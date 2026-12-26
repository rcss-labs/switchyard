//! The AWS card, the rows of expired logins and the AWS items in a real window against the fake
//! Core. Called from the one test that owns GTK (`runterm::tests`).

use crate::ctx::SettingsPage;
use crate::panel_tests::{all, named};
use crate::runterm::tests::{pump_until, pump_until_idle, rig_with_agent};
use adw::prelude::*;
use app_core::controller::Controller;
use app_core::testing::{enable_aws, FakeCore, FakeData};
use std::rc::Rc;
use switchyard_proto::{AwsProfile, ConnectorState};

struct Host {
    core: FakeCore,
    controller: Controller,
    ctx: Rc<crate::ctx::Ctx>,
    window: adw::Window,
    _dir: tempfile::TempDir,
}

impl Host {
    fn new(edit: impl FnOnce(&mut FakeData)) -> Host {
        let dir = tempfile::tempdir().unwrap();
        let (core, controller, ctx, _id) = rig_with_agent(dir.path(), |data| {
            enable_aws(data);
            edit(data);
        });
        pump_until("the settings, connectors and profiles", || {
            let s = controller.snapshot();
            s.settings.is_some()
                && s.connectors != app_core::state::Connectors::Unknown
                && (s.aws.is_some()
                    || s.aws_error.is_some()
                    || !s.has(switchyard_proto::CAPABILITY_AWS_INBOX))
        });
        let window = adw::Window::new();
        window.set_default_size(900, 800);
        window.present();
        Host {
            core,
            controller,
            ctx,
            window,
            _dir: dir,
        }
    }

    fn root(&self) -> gtk::Widget {
        self.window.clone().upcast()
    }

    /// The Sources page of Settings, followed as the window follows it.
    fn sources(&self) -> Rc<crate::settings::SettingsView> {
        let view = crate::settings::SettingsView::new(self.ctx.clone());
        self.window.set_content(Some(&view.root));
        view.show_page(SettingsPage::Sources);
        pump_until_idle();
        view
    }

    fn follow(&self, view: &Rc<crate::settings::SettingsView>) {
        view.refresh(&self.controller.snapshot());
        pump_until_idle();
    }

    fn widget<T: IsA<gtk::Widget>>(&self, name: &str) -> T {
        named(&self.root(), name)
            .downcast()
            .unwrap_or_else(|_| panic!("{name} is something else"))
    }

    fn there(&self, name: &str) -> bool {
        all(&self.root(), &|w| w.widget_name() == name && w.is_mapped())
            .into_iter()
            .next()
            .is_some()
    }

    fn text(&self, name: &str) -> String {
        self.widget::<gtk::Label>(name).text().to_string()
    }

    fn saved(&self, count: usize) -> serde_json::Value {
        pump_until("the save", || self.core.data().aws_saved.len() >= count);
        pump_until_idle();
        self.core.data().aws_saved[count - 1].clone()
    }

    /// The Save of the Sources page.
    fn save(&self) {
        self.widget::<gtk::Button>("sy-settings-save")
            .emit_clicked();
    }

    /// Whether a mapped label says exactly this.
    fn says(&self, words: &str) -> bool {
        !all(&self.root(), &|w| {
            w.is_mapped()
                && w.downcast_ref::<gtk::Label>()
                    .is_some_and(|l| l.text() == words)
        })
        .is_empty()
    }

    fn close(self) {
        self.window.destroy();
        self.controller.stop();
    }
}

fn the_card_lists_the_profiles_and_save_sends_only_the_owners_choices() {
    let host = Host::new(|_| {});
    let view = host.sources();
    let row = |name: &str| host.widget::<gtk::Switch>(&format!("sy-aws-profile-{name}"));
    assert!(row("production").is_active() && row("staging").is_active());
    assert!(!row("production-admin").is_active() && !row("sandbox").is_active());
    assert_eq!(
        host.text("sy-aws-detail-production-admin"),
        "1111\u{2026}1111 \u{b7} Same account as production"
    );
    // A problem stands out, and its command is in its row, ready to copy.
    let problem: gtk::Label = host.widget("sy-aws-problem-staging");
    assert_eq!(problem.text(), "\u{25b2} The SSO login is expired.");
    assert!(problem.has_css_class("sy-conn-problem"));
    assert!(!host.there("sy-aws-problem-production"));
    let command: gtk::Label = host.widget("sy-aws-command-staging");
    assert_eq!(command.text(), "Run aws sso login --profile staging");
    assert!(host.there("sy-aws-copy-of-staging"));
    assert!(host.text("sy-conn-words-aws").starts_with("Connected"));
    // The four headings are headings.
    let headings: Vec<String> = all(&host.root(), &|w| w.is::<adw::PreferencesGroup>())
        .into_iter()
        .filter_map(|w| w.downcast::<adw::PreferencesGroup>().ok())
        .map(|g| g.title().to_string())
        .collect();
    for title in [
        "Profiles",
        "Regions",
        "Alarms in the Inbox",
        "Unusual costs in the Inbox",
    ] {
        assert!(headings.iter().any(|h| h == title), "{title}: {headings:?}");
    }
    row("staging").set_active(false);
    // The second profile of an account takes over from the first.
    row("production-admin").set_active(true);
    assert!(!row("production").is_active());
    pump_until_idle();
    assert!(host.core.data().aws_saved.is_empty(), "nothing before Save");
    // What Core says of the others still counts.
    host.core.data().aws.as_mut().unwrap().profiles[3].on = true;
    host.controller.load_aws();
    pump_until("Core's answer", || {
        host.follow(&view);
        row("sandbox").is_active()
    });
    assert!(!row("staging").is_active() && row("production-admin").is_active());
    host.save();
    assert_eq!(
        host.saved(1)["profiles"],
        serde_json::json!([
            {"name": "sandbox", "on": false},
            {"name": "staging", "on": false},
            {"name": "production-admin", "on": true},
            {"name": "production", "on": false}
        ])
    );
    pump_until("saved", || host.says("Saved"));
    // After saving Core's answer counts again.
    host.core.data().aws.as_mut().unwrap().profiles[1].on = true;
    host.controller.load_aws();
    pump_until("Core's answer", || {
        host.follow(&view);
        row("staging").is_active()
    });
    host.close();
}

fn the_card_says_what_alarms_and_costs_need_and_takes_an_amount() {
    let host = Host::new(|data| data.settings.aws.tag_key = String::new());
    let view = host.sources();
    assert_eq!(
        host.text("sy-aws-alarm-line"),
        "Set a tag to see alarms. Checked about every 2 minutes"
    );
    assert!(host
        .text("sy-aws-cost-line")
        .starts_with("Once a day: about $0.60 a month. Next: "));
    let regions: adw::EntryRow = host.widget("sy-aws-regions");
    assert_eq!(regions.text(), "eu-west-1, eu-central-1, us-east-1");
    let value: adw::EntryRow = host.widget("sy-aws-value");
    assert!(value.text().is_empty() && host.there("sy-aws-any"));
    let from: adw::EntryRow = host.widget("sy-aws-from");
    assert_eq!(from.text(), "5");
    host.widget::<adw::EntryRow>("sy-aws-tag")
        .set_text("switchyard");
    for wrong in ["five", "-1", "1,000"] {
        from.set_text(wrong);
        pump_until_idle();
        assert_eq!(
            host.text("sy-aws-from-error"),
            "Enter an amount in US dollars, 0 or more.",
            "{wrong}"
        );
        host.save();
        pump_until_idle();
        assert!(host.says("Enter an amount in US dollars, 0 or more."));
    }
    assert!(host.core.data().aws_saved.is_empty(), "nothing is saved");
    from.set_text("2.5");
    pump_until_idle();
    assert!(!host.there("sy-aws-from-error"));
    let tick: gtk::CheckButton = host.widget("sy-aws-cost-staging");
    assert!(tick.is_active());
    tick.set_active(false);
    host.widget::<gtk::Switch>("sy-aws-costs").set_active(false);
    host.save();
    let saved = host.saved(1);
    assert_eq!(saved["tag_key"], "switchyard");
    assert_eq!(saved["cost_min_usd"], 2.5);
    assert_eq!(saved["cost_profiles"], serde_json::json!(["production"]));
    assert_eq!(saved["costs"], false);
    pump_until("what Core made of it", || {
        host.follow(&view);
        host.text("sy-aws-alarm-line") == "Checked about every 2 minutes"
    });
    host.close();
}

fn connect_saves_what_the_card_shows_first() {
    let host = Host::new(|data| {
        data.connectors
            .as_mut()
            .unwrap()
            .retain(|c| c.name != "aws");
        data.connectors
            .as_mut()
            .unwrap()
            .push(switchyard_proto::ConnectorStatus {
                name: "aws".into(),
                state: ConnectorState::NotSet,
                ..Default::default()
            });
    });
    let view = host.sources();
    let from: adw::EntryRow = host.widget("sy-aws-from");
    let connect = || {
        host.widget::<gtk::Button>("sy-conn-connect-aws")
            .emit_clicked()
    };
    let connected = || {
        let data = host.core.data();
        data.settings
            .enabled_sources
            .contains(&switchyard_proto::SourceKind::Aws)
    };
    host.core.data().settings.enabled_sources.clear();
    from.set_text("five");
    connect();
    pump_until("the reason", || host.there("sy-conn-failed-aws"));
    assert_eq!(
        host.text("sy-conn-failed-aws"),
        "Enter an amount in US dollars, 0 or more."
    );
    assert!(!connected());
    from.set_text("7");
    host.core
        .data()
        .failing_methods
        .push("settings.save".into());
    connect();
    pump_until("the failure", || {
        host.text("sy-conn-failed-aws") == "injected failure"
    });
    assert!(!connected(), "nothing is asked of what was not saved");
    host.core.data().failing_methods.clear();
    connect();
    assert_eq!(host.saved(1)["cost_min_usd"], 7.0);
    pump_until("connected", || {
        host.follow(&view);
        host.there("sy-conn-disconnect-aws")
    });
    assert!(connected() && !host.there("sy-conn-failed-aws"));
    host.close();
}

fn a_core_that_does_not_answer_leaves_the_list() {
    let host = Host::new(|_| {});
    let view = host.sources();
    host.core.data().failing_methods.push("aws.profiles".into());
    host.controller.load_aws();
    pump_until("the words", || {
        host.follow(&view);
        host.there("sy-aws-again")
    });
    assert_eq!(host.text("sy-aws-none"), "Core did not answer.");
    assert!(host.there("sy-aws-profile-production"), "the list stays");
    let again: gtk::Button = host.widget("sy-aws-again");
    assert_eq!(again.label().unwrap(), "Try again");
    host.core.data().failing_methods.clear();
    again.emit_clicked();
    pump_until("the answer", || {
        host.follow(&view);
        !host.there("sy-aws-again") && !host.there("sy-aws-none")
    });
    host.close();
}

fn connecting_needs_no_token_and_a_refusal_is_said_on_the_card() {
    let host = Host::new(|data| {
        data.connectors
            .as_mut()
            .unwrap()
            .retain(|c| c.name != "aws");
        data.connectors
            .as_mut()
            .unwrap()
            .push(switchyard_proto::ConnectorStatus {
                name: "aws".into(),
                state: ConnectorState::NotSet,
                ..Default::default()
            });
        data.aws.as_mut().unwrap().profiles.clear();
    });
    let view = host.sources();
    assert_eq!(
        host.text("sy-aws-none"),
        "No SSO profile found. Run aws configure sso."
    );
    assert!(!host.there("sy-conn-connect-aws"), "nothing to connect");
    let mut expired = app_core::testing::aws_profiles();
    expired.profiles.truncate(2);
    expired.profiles[0].problem = expired.profiles[1].problem.clone();
    expired.profiles[0].command = expired.profiles[1].command.clone();
    host.core.data().aws = Some(expired);
    host.controller.load_aws();
    pump_until("the profiles", || {
        host.follow(&view);
        host.there("sy-conn-connect-aws")
    });
    let connect: gtk::Button = host.widget("sy-conn-connect-aws");
    assert_eq!(connect.label().unwrap(), "Connect");
    connect.emit_clicked();
    pump_until("the refusal", || host.there("sy-conn-failed-aws"));
    assert_eq!(
        host.text("sy-conn-failed-aws"),
        "\u{25b2} The SSO login is expired."
    );
    // One command for the login, on the first profile that has it.
    assert!(host.there("sy-aws-command-production"));
    assert!(!host.there("sy-aws-command-staging"));
    host.core.data().aws = Some(app_core::testing::aws_profiles());
    host.widget::<gtk::Button>("sy-conn-connect-aws")
        .emit_clicked();
    pump_until("connected", || {
        host.follow(&view);
        host.there("sy-conn-disconnect-aws")
    });
    assert!(!host.there("sy-conn-failed-aws"));
    host.close();
}

fn a_saved_switch_stays_and_what_is_put_right_is_no_longer_said() {
    let host = Host::new(|_| {});
    let view = host.sources();
    let from: adw::EntryRow = host.widget("sy-aws-from");
    from.set_text("five");
    host.widget::<gtk::Button>("sy-conn-check-aws")
        .emit_clicked();
    pump_until("the reason", || host.there("sy-conn-failed-aws"));
    host.save();
    pump_until_idle();
    assert!(host.says("Enter an amount in US dollars, 0 or more."));
    from.set_text("5");
    pump_until_idle();
    assert!(!host.there("sy-conn-failed-aws"), "corrected");
    assert!(!host.says("Enter an amount in US dollars, 0 or more."));
    // Core takes the save and then cannot say what it made of the profiles.
    host.core.data().failing_methods.push("aws.profiles".into());
    let staging: gtk::Switch = host.widget("sy-aws-profile-staging");
    staging.set_active(false);
    host.save();
    pump_until("saved", || host.says("Saved"));
    host.follow(&view);
    assert!(!staging.is_active(), "the saved choice stays");
    host.core.data().failing_methods.clear();
    host.controller.load_aws();
    pump_until("Core's answer", || {
        host.follow(&view);
        !host.there("sy-aws-again")
    });
    assert!(!staging.is_active());
    host.close();
}

fn costs_without_a_chosen_profile_that_is_on_say_so() {
    let host = Host::new(|data| data.settings.aws.cost_profiles = vec!["sandbox".into()]);
    let view = host.sources();
    let check: adw::ExpanderRow = host.widget("sy-aws-check-with");
    let words = "None of these profiles is on, so costs are not checked.";
    assert_eq!(check.subtitle(), words);
    host.widget::<gtk::Switch>("sy-aws-costs").set_active(false);
    host.follow(&view);
    assert_ne!(check.subtitle(), words, "costs are off");
    host.close();
}

fn long_names_and_many_profiles_fit_the_smallest_window() {
    let host = Host::new(|data| {
        let aws = data.aws.as_mut().unwrap();
        aws.profiles = (0..12)
            .map(|i| AwsProfile {
                name: format!("{i:02}-{}", "very-long-profile-name-".repeat(3))[..60].into(),
                account_id: "111111111111".into(),
                on: true,
                ..AwsProfile::default()
            })
            .collect();
    });
    let view = host.sources();
    let card: gtk::Widget = host.widget("sy-aws-card");
    let (least, ..) = card.measure(gtk::Orientation::Horizontal, -1);
    assert!(least <= 328, "{least} pixels wide at the least");
    // Every control can be reached by keyboard and has a name.
    for name in ["sy-aws-alarms", "sy-aws-costs"] {
        assert!(host.widget::<gtk::Switch>(name).is_focusable(), "{name}");
    }
    for name in ["sy-aws-tag", "sy-aws-from"] {
        let row: adw::PreferencesRow = host.widget(name);
        assert!(
            row.is_focusable() || row.child_focus(gtk::DirectionType::TabForward),
            "{name}"
        );
        assert!(!row.title().is_empty(), "{name}");
    }
    drop(view);
    host.close();
}

fn an_older_core_has_no_card() {
    let dir = tempfile::tempdir().unwrap();
    let (_core, controller, ctx, _id) = rig_with_agent(dir.path(), |_| {});
    pump_until("the settings", || controller.snapshot().settings.is_some());
    let view = crate::settings::SettingsView::new(ctx);
    let window = adw::Window::new();
    window.set_content(Some(&view.root));
    window.present();
    view.show_page(SettingsPage::Sources);
    pump_until_idle();
    let root: gtk::Widget = window.clone().upcast();
    assert!(all(&root, &|w| w.widget_name() == "sy-aws-card").is_empty());
    window.destroy();
    controller.stop();
}

fn each_expired_login_is_a_row_with_its_command_to_copy() {
    let host = Host::new(|data| {
        let aws = data.aws.as_mut().unwrap();
        aws.profiles[3].on = true;
        aws.profiles[3].command = Some("aws sso login --profile sandbox".into());
    });
    let view = crate::inbox::InboxView::new(host.ctx.clone());
    host.window.set_content(Some(&view.root));
    view.refresh(&host.controller.snapshot());
    pump_until_idle();
    assert_eq!(
        host.text("sy-aws-login-0"),
        "Your AWS login has expired. Run aws sso login --profile staging"
    );
    assert_eq!(
        host.text("sy-aws-login-1"),
        "Your AWS login has expired. Run aws sso login --profile sandbox"
    );
    assert!(!host.there("sy-aws-login-2"));
    let copy: gtk::Button = host.widget("sy-aws-copy-1");
    assert_eq!(copy.label().unwrap(), "Copy command");
    copy.emit_clicked();
    let read = Rc::new(std::cell::RefCell::new(None));
    let into = read.clone();
    host.window
        .clipboard()
        .read_text_async(None::<&gtk::gio::Cancellable>, move |text| {
            *into.borrow_mut() = text.ok().flatten().map(|t| t.to_string());
        });
    pump_until("the clipboard", || read.borrow().is_some());
    assert_eq!(
        read.borrow().as_deref(),
        Some("aws sso login --profile sandbox")
    );

    // The alarm and the cost, with their chip and no status of their own.
    let row = |id: &str| named(&host.root(), id);
    for (id, chip) in [("item-aws-alarm", "Alarm"), ("item-aws-cost", "$42.10")] {
        let said: Vec<String> = all(&row(id), &|w| w.is::<gtk::Label>())
            .into_iter()
            .filter_map(|w| w.downcast::<gtk::Label>().ok())
            .map(|l| l.text().to_string())
            .collect();
        assert!(said.iter().any(|t| t == chip), "{said:?}");
        assert!(
            said.iter().any(|t| t.starts_with("AWS \u{b7} ")),
            "{said:?}"
        );
        assert!(
            !said.iter().any(|t| t == "ALARM" || t == "open"),
            "{said:?}"
        );
        assert_eq!(
            all(&row(id), &|w| w.widget_name() == "sy-aws-icon").len(),
            1
        );
    }
    host.close();
}

fn a_saved_filter_of_aws_falls_back_to_all_when_it_is_no_source() {
    let host = Host::new(|data| data.settings.enabled_sources.clear());
    host.ctx.view.borrow_mut().inbox_source = Some("aws".into());
    let view = crate::inbox::InboxView::new(host.ctx.clone());
    host.window.set_content(Some(&view.root));
    view.refresh(&host.controller.snapshot());
    pump_until_idle();
    let button = |text: &str| {
        all(&host.root(), &|w| {
            w.downcast_ref::<gtk::ToggleButton>()
                .is_some_and(|b| b.label().as_deref() == Some(text))
        })
        .remove(0)
        .downcast::<gtk::ToggleButton>()
        .unwrap()
    };
    assert!(button("All").is_active() && !button("AWS").is_visible());
    host.close();
}

fn every_fact_of_an_alarm_is_drawn_whole() {
    let long = "Fires when more than one request in a hundred fails. ".repeat(8);
    let rule = "ALARM(\"orders-".to_string() + &"5xx-".repeat(60) + "rate\")";
    let host = Host::new(|data| {
        let alarm = data
            .inbox
            .iter_mut()
            .find(|i| i.id == "item-aws-alarm")
            .unwrap();
        let detail = alarm.detail.as_mut().unwrap();
        for (label, text) in [("Description", &long), ("Rule", &rule)] {
            detail.facts.push(switchyard_proto::ItemFact {
                label: label.into(),
                text: text.clone(),
            });
        }
        alarm.seen = false;
    });
    let view = crate::inbox::InboxView::new(host.ctx.clone());
    host.window.set_content(Some(&view.root));
    view.show_for_screen("item-aws-alarm", 0.0);
    pump_until("the facts", || {
        view.refresh(&host.controller.snapshot());
        host.there("sy-facts")
    });
    // The header says "AWS · Alarm" and no number: an alarm has none a person knows.
    assert!(host.says("AWS \u{b7} Alarm"));
    let keys = all(&host.root(), &|w| {
        w.has_css_class("sy-key") && w.is_mapped()
    });
    assert!(!keys.iter().any(|w| w
        .downcast_ref::<gtk::Label>()
        .is_some_and(|l| l.text() == "AWS")));
    let facts: gtk::Widget = host.widget("sy-facts");
    for text in ["production", "eu-west-1", long.as_str(), rule.as_str()] {
        let label = all(&facts, &|w| {
            w.downcast_ref::<gtk::Label>()
                .is_some_and(|l| l.text() == text)
        });
        assert_eq!(label.len(), 1, "{text}");
        let label = label[0].downcast_ref::<gtk::Label>().unwrap();
        assert!(label.wraps() && label.ellipsize() == gtk::pango::EllipsizeMode::None);
    }
    let (least, ..) = facts.measure(gtk::Orientation::Horizontal, -1);
    assert!(least <= 328, "{least} pixels wide at the least");
    host.close();
}

fn bounds(host: &Host, widget: &impl IsA<gtk::Widget>) -> gtk::graphene::Rect {
    widget.compute_bounds(&host.root()).unwrap()
}

fn the_card_says_that_only_sso_profiles_are_used() {
    let host = Host::new(|_| {});
    let _view = host.sources();
    assert_eq!(
        host.text("sy-aws-only-sso"),
        "Switchyard only uses your SSO profiles. An agent can do whatever the profile it uses can do."
    );
    let y = |name: &str| bounds(&host, &host.widget::<gtk::Widget>(name)).y();
    assert!(y("sy-aws-only-sso") > y("sy-aws-profile-sandbox"));
    assert!(y("sy-aws-only-sso") < y("sy-aws-regions"));
    host.close();
}

fn three_logins_show_two_and_how_many_more() {
    let host = Host::new(|data| {
        let aws = data.aws.as_mut().unwrap();
        for (at, name) in [(0, "production"), (1, "staging"), (3, "sandbox")] {
            aws.profiles[at].on = true;
            aws.profiles[at].problem = Some("The SSO login is expired.".into());
            aws.profiles[at].command = Some(format!("aws sso login --profile {name}"));
        }
    });
    host.window.set_default_size(360, 900);
    let view = crate::inbox::InboxView::new(host.ctx.clone());
    host.window.set_content(Some(&view.root));
    view.refresh(&host.controller.snapshot());
    pump_until_idle();
    assert_eq!(host.text("sy-aws-login-more"), "1 more: see Settings");
    assert!(!host.there("sy-aws-login-2"));
    for name in ["sy-aws-login-0", "sy-aws-login-1"] {
        let words: gtk::Label = host.widget(name);
        // Not in a scroller, which gives a row that wraps less than it needs.
        assert!(words.ancestor(gtk::ScrolledWindow::static_type()).is_none());
        let needs = words.measure(gtk::Orientation::Vertical, words.width()).0;
        assert!(words.height() >= needs, "{} of {needs}", words.height());
    }
    host.close();
}

fn cleared_regions_show_the_regions_in_use_after_the_save() {
    let in_use = "eu-west-1, eu-central-1, us-east-1";
    for stored in [vec![], vec!["eu-west-1".to_string()]] {
        let host = Host::new(|data| data.settings.aws.regions = stored);
        let view = host.sources();
        let regions: adw::EntryRow = host.widget("sy-aws-regions");
        assert_eq!(regions.text(), in_use);
        regions.set_text("");
        host.save();
        pump_until("saved", || host.says("Saved"));
        host.follow(&view);
        assert_eq!(regions.text(), in_use);
        host.close();
    }
}

fn each_copy_button_is_named_with_its_command() {
    use gtk::glib::translate::ToGlibPtr;
    let host = Host::new(|_| {});
    let _view = host.sources();
    let copy: gtk::Button = host.widget("sy-aws-copy-of-staging");
    let name = std::ffi::CString::new("Copy command: aws sso login --profile staging").unwrap();
    // SAFETY: a button is an accessible, and the label property takes one string.
    let other = unsafe {
        let accessible: *mut gtk::ffi::GtkButton = copy.to_glib_none().0;
        gtk::ffi::gtk_test_accessible_check_property(
            accessible.cast(),
            gtk::ffi::GTK_ACCESSIBLE_PROPERTY_LABEL,
            name.as_ptr(),
        )
    };
    assert!(other.is_null(), "the button is named otherwise");
    host.close();
}

fn the_pencils_line_up_and_the_quiet_words_can_be_read() {
    crate::theme::install();
    let host = Host::new(|_| {});
    let _view = host.sources();
    let pencil = |row: &str| {
        let row: gtk::Widget = host.widget(row);
        let icon = all(&row, &|w| {
            w.downcast_ref::<gtk::Image>()
                .is_some_and(|i| i.icon_name().as_deref() == Some("document-edit-symbolic"))
        })
        .remove(0);
        bounds(&host, &icon).x()
    };
    assert_eq!(pencil("sy-aws-value"), pencil("sy-aws-tag"));
    let any: gtk::Widget = host.widget("sy-aws-any");
    assert!(bounds(&host, &any).x() < pencil("sy-aws-value"));

    // On a white card at least 4.5 to 1: no see-through ink.
    let luminance = |c: gtk::gdk::RGBA| {
        let part = |v: f32| {
            let v = f64::from(v);
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * part(c.red()) + 0.7152 * part(c.green()) + 0.0722 * part(c.blue())
    };
    let detail: gtk::Widget = host.widget("sy-aws-detail-production-admin");
    let note: gtk::Widget = host.widget("sy-aws-only-sso");
    for widget in [detail, note, any] {
        let colour = widget.color();
        let contrast = 1.05 / (luminance(colour) + 0.05);
        assert!(colour.alpha() == 1.0 && contrast >= 4.5, "{colour}");
    }
    host.close();
}

fn without_a_profile_the_regions_are_not_said_to_come_from_one() {
    let host = Host::new(|data| {
        data.settings.aws.regions.clear();
        let aws = data.aws.as_mut().unwrap();
        aws.profiles.clear();
        aws.regions.clear();
    });
    let _view = host.sources();
    let regions: adw::EntryRow = host.widget("sy-aws-regions");
    assert_eq!(regions.title(), "Region names");
    host.close();
}

fn a_narrow_card_puts_the_button_below_the_command() {
    for (width, below) in [(360, true), (900, false)] {
        let host = Host::new(|_| {});
        host.window.set_default_size(width, 800);
        let _view = host.sources();
        let command: gtk::Label = host.widget("sy-aws-command-staging");
        let copy: gtk::Button = host.widget("sy-aws-copy-of-staging");
        let (said, button) = (bounds(&host, &command), bounds(&host, &copy));
        assert_eq!(
            button.y() >= said.y() + said.height(),
            below,
            "{width}: {said:?} {button:?}"
        );
        // No line starts inside "--profile".
        let text = command.text();
        let token = text.find("--profile").unwrap();
        let layout = command.layout();
        for at in 0..layout.line_count() {
            let start = layout.line_readonly(at).unwrap().start_index() as usize;
            assert!(
                !(token + 1..token + "--profile".len()).contains(&start),
                "{width}: a line starts at {start} of {text}"
            );
        }
        host.close();
    }
}

/// From the usual window to the smallest one. The window measures its pages before they have
/// their size, as here before the rows are there: that must not decide their height for good.
fn narrowing_leaves_the_list_below_the_logins() {
    for run in 0..20 {
        let host = Host::new(|data| {
            let aws = data.aws.as_mut().unwrap();
            for (at, name) in [(0, "production"), (1, "staging"), (3, "sandbox")] {
                aws.profiles[at].on = true;
                aws.profiles[at].command = Some(format!("aws sso login --profile {name}"));
            }
        });
        let view = crate::inbox::InboxView::new(host.ctx.clone());
        let logins = named(view.root.upcast_ref(), "sy-aws-logins");
        assert!(
            logins.first_child().is_none(),
            "asked while there is no row"
        );
        // GTK may keep this answer for the rows that come later: what they wrap to depends on
        // the width, so the empty box has to say that already.
        assert_eq!(
            logins.request_mode(),
            gtk::SizeRequestMode::HeightForWidth,
            "run {run}"
        );
        view.refresh(&host.controller.snapshot());
        // No window manager resizes a window here: the page is narrowed inside it.
        let page = adw::Clamp::new();
        page.set_maximum_size(1440);
        page.set_tightening_threshold(1440);
        page.set_child(Some(&view.root));
        host.window.set_default_size(1440, 900);
        host.window.set_content(Some(&page));
        pump_until_idle();
        let split = all(&host.root(), &|w| w.is::<adw::NavigationSplitView>()).remove(0);
        split.set_property("collapsed", true);
        page.set_tightening_threshold(360);
        page.set_maximum_size(360);
        pump_until("the narrow page", || view.root.width() <= 360);
        pump_until_idle();
        let more = bounds(&host, &host.widget::<gtk::Widget>("sy-aws-login-more"));
        let list = all(&host.root(), &|w| w.is::<gtk::ListBox>() && w.is_mapped()).remove(0);
        let list = list.ancestor(gtk::ScrolledWindow::static_type()).unwrap();
        assert!(
            bounds(&host, &list).y() >= more.y() + more.height(),
            "run {run}: {:?} under {more:?}",
            bounds(&host, &list)
        );
        host.close();
    }
}

fn a_refused_connect_shows_the_command_to_run() {
    let host = Host::new(|data| {
        // The profiles cannot be read, so no row of theirs says the command.
        data.failing_methods.push("aws.profiles".into());
        let entry = data.connectors.as_mut().unwrap();
        entry.retain(|c| c.name != "aws");
        entry.push(switchyard_proto::ConnectorStatus {
            name: "aws".into(),
            state: ConnectorState::NotSet,
            ..Default::default()
        });
        let aws = data.aws.as_mut().unwrap();
        aws.profiles.truncate(2);
        aws.profiles[0].command = aws.profiles[1].command.clone();
    });
    let view = host.sources();
    host.widget::<gtk::Button>("sy-conn-connect-aws")
        .emit_clicked();
    pump_until("the command", || host.there("sy-conn-command-aws"));
    let command = "aws sso login --profile staging";
    assert_eq!(host.text("sy-conn-command-aws"), format!("Run {command}"));
    let copy: gtk::Button = host.widget("sy-conn-copy-aws");
    assert_eq!(copy.label().unwrap(), "Copy command");
    copy.emit_clicked();
    let read = Rc::new(std::cell::RefCell::new(None));
    let into = read.clone();
    host.window
        .clipboard()
        .read_text_async(None::<&gtk::gio::Cancellable>, move |text| {
            *into.borrow_mut() = text.ok().flatten().map(|t| t.to_string());
        });
    pump_until("the clipboard", || read.borrow().is_some());
    assert_eq!(read.borrow().as_deref(), Some(command));
    // Once a profile's row says it, it is said there only.
    host.core.data().failing_methods.clear();
    host.controller.load_aws();
    pump_until("the profiles", || {
        host.follow(&view);
        host.there("sy-aws-command-production")
    });
    assert!(!host.there("sy-conn-command-aws"));
    assert_eq!(
        host.text("sy-aws-command-production"),
        format!("Run {command}")
    );
    host.close();
}

fn no_cost_line_leaves_no_row() {
    let host = Host::new(|data| data.failing_methods.push("aws.profiles".into()));
    let _view = host.sources();
    pump_until("the words", || host.there("sy-aws-again"));
    assert!(!host.there("sy-aws-cost-line"));
    host.close();
}

/// The captions of the fields, and what "Check with" says under itself.
fn the_captions_are_not_faint() {
    crate::theme::install();
    let host = Host::new(|_| {});
    let _view = host.sources();
    let card: gtk::Widget = host.widget("sy-aws-card");
    for text in ["Tag", "Value", "From", "production, staging"] {
        let labels = all(&card, &|w| {
            w.is_mapped()
                && w.downcast_ref::<gtk::Label>()
                    .is_some_and(|l| l.text() == text)
        });
        assert!(!labels.is_empty(), "{text}");
        for label in labels {
            let colour = label.color();
            assert_eq!(colour.alpha(), 1.0, "{text}");
        }
    }
    host.close();
}

pub(crate) fn the_aws_screens() {
    narrowing_leaves_the_list_below_the_logins();
    a_refused_connect_shows_the_command_to_run();
    no_cost_line_leaves_no_row();
    the_captions_are_not_faint();
    the_card_lists_the_profiles_and_save_sends_only_the_owners_choices();
    the_card_says_that_only_sso_profiles_are_used();
    three_logins_show_two_and_how_many_more();
    cleared_regions_show_the_regions_in_use_after_the_save();
    each_copy_button_is_named_with_its_command();
    the_pencils_line_up_and_the_quiet_words_can_be_read();
    without_a_profile_the_regions_are_not_said_to_come_from_one();
    a_narrow_card_puts_the_button_below_the_command();
    the_card_says_what_alarms_and_costs_need_and_takes_an_amount();
    connect_saves_what_the_card_shows_first();
    connecting_needs_no_token_and_a_refusal_is_said_on_the_card();
    a_saved_switch_stays_and_what_is_put_right_is_no_longer_said();
    costs_without_a_chosen_profile_that_is_on_say_so();
    a_core_that_does_not_answer_leaves_the_list();
    long_names_and_many_profiles_fit_the_smallest_window();
    an_older_core_has_no_card();
    each_expired_login_is_a_row_with_its_command_to_copy();
    a_saved_filter_of_aws_falls_back_to_all_when_it_is_no_source();
    every_fact_of_an_alarm_is_drawn_whole();
}
