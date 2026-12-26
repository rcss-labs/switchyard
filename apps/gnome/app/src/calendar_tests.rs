//! The calendar card, the row above the Inbox, the tray entry and the notices, against the fake
//! Core. Called from the one test that owns GTK (`runterm::tests`).

use crate::answering::Answering;
use crate::ctx::SettingsPage;
use crate::notify::{Notifications, Posted, Sink};
use crate::panel_tests::{all, named};
use crate::runterm::tests::{pump_until, pump_until_idle, rig_with_agent};
use crate::util::browser::{BROKEN, OPENED};
use adw::prelude::*;
use app_core::calendar::tray_entry;
use app_core::controller::Controller;
use app_core::state::Notice;
use app_core::testing::{enable_calendar, FakeCore, FakeData};
use std::cell::RefCell;
use std::rc::Rc;
use switchyard_proto::{CalendarAccounts, Hold, NoticeKind, SignInState, SignInStep};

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
            enable_calendar(data);
            edit(data);
        });
        pump_until("the settings and the calendar", || {
            let s = controller.snapshot();
            let read = s.calendar.accounts.is_some() && s.calendar.hold.is_some();
            s.settings.is_some() && (read || !s.has(switchyard_proto::CAPABILITY_CALENDAR))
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

    fn sources(&self) -> Rc<crate::settings::SettingsView> {
        let view = crate::settings::SettingsView::new(self.ctx.clone());
        self.window.set_content(Some(&view.root));
        view.show_page(SettingsPage::Sources);
        pump_until_idle();
        view
    }

    fn widget<T: IsA<gtk::Widget>>(&self, name: &str) -> T {
        named(&self.root(), name)
            .downcast()
            .unwrap_or_else(|_| panic!("{name} is something else"))
    }

    fn there(&self, name: &str) -> bool {
        !all(&self.root(), &|w| w.widget_name() == name && w.is_mapped()).is_empty()
    }

    fn text(&self, name: &str) -> String {
        self.widget::<gtk::Label>(name).text().to_string()
    }

    fn click(&self, name: &str) {
        self.widget::<gtk::Button>(name).emit_clicked();
        pump_until_idle();
    }

    fn asked(&self, method: &str) -> bool {
        self.core.methods_called().iter().any(|m| m == method)
    }

    fn close(self) {
        self.window.destroy();
        self.controller.stop();
    }
}

fn the_card_without_a_client_shows_the_steps() {
    let host = Host::new(|data| {
        let calendar = data.calendar.as_mut().unwrap();
        calendar.accounts = CalendarAccounts::default();
    });
    let _view = host.sources();
    for name in [
        "sy-calendar-steps",
        "sy-calendar-console",
        "sy-calendar-client-id",
        "sy-calendar-client-secret",
        "sy-calendar-unverified",
    ] {
        assert!(host.there(name), "{name}");
    }
    assert!(!host.there("sy-calendar-disconnect") && !host.there("sy-calendar-hold"));
    let secret = host.widget::<adw::PasswordEntryRow>("sy-calendar-client-secret");
    let id = host.widget::<adw::EntryRow>("sy-calendar-client-id");
    // Nothing typed: an empty id would disconnect, so nothing is sent.
    host.click("sy-calendar-client-save");
    assert!(!host.asked("calendar.set_client"));
    id.set_text("  1-example.apps.googleusercontent.com ");
    secret.set_text(" made-up-secret ");
    host.click("sy-calendar-client-save");
    assert_eq!(secret.text(), "", "cleared as soon as it is sent");
    // A second press would send it without the secret, and Core would remove the stored one.
    host.click("sy-calendar-client-save");
    pump_until("the client", || host.asked("calendar.set_client"));
    assert_eq!(
        host.core.last_params("calendar.set_client").unwrap(),
        serde_json::json!({
            "client_id": "1-example.apps.googleusercontent.com",
            "secret": "made-up-secret",
        })
    );
    let calls = host.core.methods_called();
    assert_eq!(
        calls.iter().filter(|m| *m == "calendar.set_client").count(),
        1
    );
    host.close();
}

fn a_refused_save_asks_for_the_secret_again() {
    let host = Host::new(|_| {});
    let _view = host.sources();
    host.click("sy-calendar-change");
    let secret = host.widget::<adw::PasswordEntryRow>("sy-calendar-client-secret");
    let id = host.widget::<adw::EntryRow>("sy-calendar-client-id");
    assert_eq!(
        host.text("sy-calendar-secret-hint"),
        "Without a secret the stored one is removed."
    );
    id.set_text("not-a-client-id");
    secret.set_text("made-up-secret");
    host.click("sy-calendar-client-save");
    pump_until("the refusal", || {
        host.text("sy-calendar-secret-hint") == "Paste the secret again."
    });
    let sent = || {
        let calls = host.core.methods_called();
        calls.iter().filter(|m| *m == "calendar.set_client").count()
    };
    id.set_text("1-example.apps.googleusercontent.com");
    host.click("sy-calendar-client-save");
    assert_eq!(sent(), 1);
    secret.set_text("made-up-secret");
    host.click("sy-calendar-client-save");
    pump_until("the second save", || sent() == 2);
    host.close();
}

/// The button of a password row that shows the text, and the text itself.
fn peek(row: &adw::PasswordEntryRow) -> (gtk::Button, gtk::Text) {
    let button = all(row.upcast_ref(), &|w| {
        w.downcast_ref::<gtk::Button>()
            .and_then(|b| b.icon_name())
            .is_some_and(|n| n.starts_with("view-"))
    })
    .remove(0);
    let text = row.delegate().and_downcast::<gtk::Text>().unwrap();
    (button.downcast().unwrap(), text)
}

fn a_secret_shown_is_hidden_when_the_page_is_left() {
    let host = Host::new(|data| {
        data.calendar.as_mut().unwrap().accounts = CalendarAccounts::default();
    });
    let _view = host.sources();
    let secret = host.widget::<adw::PasswordEntryRow>("sy-calendar-client-secret");
    let (button, text) = peek(&secret);
    secret.set_text("made-up-secret");
    button.emit_clicked();
    assert!(text.property::<bool>("visibility"));
    host.window.set_content(gtk::Widget::NONE);
    pump_until_idle();
    assert!(!text.property::<bool>("visibility"));
    assert_eq!(secret.text(), "");
    host.close();
}

fn an_expired_account_offers_sign_in() {
    let host = Host::new(|_| {});
    let _view = host.sources();
    assert_eq!(host.text("sy-calendar-state-0"), "Connected");
    assert_eq!(host.text("sy-calendar-state-1"), "Sign in again");
    assert_eq!(
        host.text("sy-calendar-problem-1"),
        "A Google login has expired. Sign in again."
    );
    assert!(host.there("sy-calendar-signin-1") && !host.there("sy-calendar-signin-0"));
    assert!(host.there("sy-calendar-remove-0") && host.there("sy-calendar-disconnect"));
    assert!(!host.there("sy-calendar-client-secret"));
    host.click("sy-calendar-signin-1");
    pump_until("the sign-in", || host.asked("calendar.sign_in"));
    pump_until("Cancel", || host.there("sy-calendar-cancel"));
    host.click("sy-calendar-cancel");
    pump_until("no waiting", || {
        !host.controller.snapshot().calendar.signing_in
    });
    // Disconnect asks first.
    host.click("sy-calendar-disconnect");
    assert!(!host.asked("calendar.set_client"));
    host.close();
}

fn a_switch_of_the_card_saves() {
    let host = Host::new(|_| {});
    let _view = host.sources();
    let team = host.widget::<gtk::Switch>("sy-calendar-on-0-1");
    assert!(!team.is_active());
    team.set_active(true);
    pump_until("the save", || host.asked("settings.save"));
    let sent = host.core.last_params("settings.save").unwrap();
    assert_eq!(sent["settings"]["calendar"]["hold"], true);
    assert_eq!(
        sent["settings"]["calendar"]["calendars"][0]["id"],
        "team@group.calendar.google.com"
    );
    host.close();
}

#[derive(Default)]
struct Recorded(RefCell<Vec<Posted>>);

impl Sink for Recorded {
    fn post(&self, _id: &str, posted: &Posted) {
        self.0.borrow_mut().push(posted.clone());
    }
    fn withdraw(&self, _id: &str) {}
}

fn a_title_with_markup_is_plain_in_a_notification() {
    let host = Host::new(|_| {});
    let terminals = crate::terminal::Terminals::new(host.ctx.clone());
    let answering = Answering::new(host.ctx.clone(), terminals);
    let desktop = Rc::new(Recorded::default());
    let notifications = Notifications::new(desktop.clone(), host.ctx.clone(), answering);
    let title = "<b>Sprint</b> & review in 10 minutes";
    let body = "1 agent waits for you: <i>x</i>.";
    for (kind, connector, action) in [
        (NoticeKind::MeetingSoon, None, "show-window"),
        (NoticeKind::HoldSummary, None, "open-waiting"),
        (
            NoticeKind::ConnectorRefused,
            Some("calendar"),
            "open-calendar",
        ),
    ] {
        notifications.show(
            &Notice {
                kind,
                title: title.into(),
                body: body.into(),
                session_id: None,
                connector: connector.map(str::to_string),
                question_id: None,
            },
            None,
        );
        let posted = desktop.0.borrow().last().cloned().unwrap();
        // The summary of a notification reads no markup; the body is escaped where it is read.
        assert_eq!(posted.title, title);
        assert_eq!(posted.default.map(|d| d.0), Some(action), "{kind:?}");
        assert_eq!(
            crate::notify::body_for(&posted.body, true),
            "1 agent waits for you: &lt;i&gt;x&lt;/i&gt;."
        );
    }
    host.close();
}

fn the_row_shows_plain_words_and_goes_as_the_clock_moves() {
    let host = Host::new(|data| {
        let calendar = data.calendar.as_mut().unwrap();
        calendar.hold = Hold::default();
        calendar.now.problem = None;
        calendar.now.next = None;
        calendar.now.meeting.as_mut().unwrap().title = "<b>Review</b>".into();
    });
    pump_until("now", || host.controller.snapshot().calendar.now.is_some());
    let row = crate::hold_row::HoldRow::new(host.ctx.clone());
    host.window.set_content(Some(&row.root));
    let state = host.controller.snapshot();
    let until = state
        .calendar
        .now
        .as_ref()
        .unwrap()
        .meeting
        .as_ref()
        .unwrap()
        .until;
    let at = |minutes| (until + chrono::Duration::minutes(minutes)).with_timezone(&chrono::Local);
    row.refresh_at(&state, &at(-1));
    pump_until_idle();
    assert!(host.text("sy-hold-words").ends_with(": <b>Review</b>"));
    assert!(!host.there("sy-hold-button"));
    row.refresh_at(&state, &at(1));
    assert!(!row.root.is_visible(), "the meeting is over");
    host.close();
}

fn the_tray_entry_starts_and_ends_a_hold() {
    let host = Host::new(|data| data.calendar.as_mut().unwrap().hold = Hold::default());
    let entry = || tray_entry(&host.controller.snapshot()).unwrap();
    assert_eq!(entry().label, "Hold notifications for an hour");
    let (tx, rx) = async_channel::unbounded();
    let choose = |label: &str| {
        crate::tray::choose(Some(entry()), tx.clone(), label);
        let command = rx.try_recv().expect("a command of the menu");
        let crate::tray::TrayCommand::Hold(release) = command else {
            panic!("{command:?}");
        };
        crate::hold_row::hold(&host.ctx, release);
    };
    choose("Hold notifications for an hour");
    pump_until("the hold", || entry().release);
    assert_eq!(entry().label, "Show held notifications (0)");
    assert_eq!(
        host.core.last_params("hold.start").unwrap(),
        serde_json::json!({"minutes": 60})
    );
    choose("Show held notifications (0)");
    pump_until("the end", || !entry().release);
    assert!(host.asked("hold.release"));
    host.close();
}

fn without_the_capability_nothing_is_shown() {
    let host = Host::new(|data| data.calendar = None);
    let _view = host.sources();
    assert!(!host.there("sy-calendar-card"));
    assert!(tray_entry(&host.controller.snapshot()).is_none());
    let row = crate::hold_row::HoldRow::new(host.ctx.clone());
    host.window.set_content(Some(&row.root));
    row.refresh(&host.controller.snapshot());
    pump_until_idle();
    assert!(!row.root.is_visible());
    let called = host.core.methods_called();
    assert!(!called
        .iter()
        .any(|m| m.starts_with("calendar.") || m.starts_with("hold.")));
    host.close();
}

fn disconnect_sends_an_empty_client_id() {
    let host = Host::new(|_| {});
    let _view = host.sources();
    host.click("sy-calendar-disconnect");
    let dialog = host.window.visible_dialog().expect("the question");
    let said = gtk::glib::Quark::from_str("disconnect");
    dialog.emit_by_name_with_details::<()>("response", said, &[&"disconnect"]);
    pump_until("the request", || host.asked("calendar.set_client"));
    assert_eq!(
        host.core.last_params("calendar.set_client").unwrap(),
        serde_json::json!({"client_id": ""})
    );
    host.close();
}

fn an_address_that_is_not_googles_is_not_opened() {
    let host = Host::new(|data| {
        let calendar = data.calendar.as_mut().unwrap();
        calendar.sign_in_url = "https://accounts.google.com.example/auth".into();
    });
    let _view = host.sources();
    OPENED.with_borrow_mut(Vec::clear);
    host.click("sy-calendar-add");
    pump_until("the words", || {
        host.there("sy-calendar-said")
            && host
                .text("sy-calendar-said")
                .ends_with("it was not opened.")
    });
    assert_eq!(OPENED.with_borrow(Vec::clone), Vec::<String>::new());
    assert!(!host.controller.snapshot().calendar.signing_in);
    host.close();
}

fn a_browser_that_cannot_be_started_ends_the_sign_in() {
    let host = Host::new(|_| {});
    let _view = host.sources();
    BROKEN.set(true);
    host.click("sy-calendar-add");
    pump_until("the sign-in", || host.asked("calendar.sign_in"));
    pump_until("the words", || {
        host.there("sy-calendar-said")
            && host.text("sy-calendar-said") == "The browser could not be opened."
    });
    assert!(!host.controller.snapshot().calendar.signing_in);
    BROKEN.set(false);
    host.close();
}

fn another_apps_sign_in_can_be_replaced() {
    let host = Host::new(|data| {
        let calendar = data.calendar.as_mut().unwrap();
        calendar.accounts.sign_in = Some(SignInState {
            state: SignInStep::Waiting,
            problem: None,
        });
    });
    let _view = host.sources();
    assert!(host.there("sy-calendar-waiting") && !host.there("sy-calendar-cancel"));
    assert!(host.there("sy-calendar-add"), "no Add account");
    let again = host.widget::<gtk::Button>("sy-calendar-signin-1");
    assert!(again.is_sensitive());
    host.click("sy-calendar-add");
    pump_until("Cancel", || host.there("sy-calendar-cancel"));
    assert!(!host.there("sy-calendar-add"));
    assert!(!host
        .widget::<gtk::Button>("sy-calendar-signin-1")
        .is_sensitive());
    host.close();
}

pub fn the_calendar_screens() {
    disconnect_sends_an_empty_client_id();
    an_address_that_is_not_googles_is_not_opened();
    a_browser_that_cannot_be_started_ends_the_sign_in();
    another_apps_sign_in_can_be_replaced();
    the_card_without_a_client_shows_the_steps();
    an_expired_account_offers_sign_in();
    a_switch_of_the_card_saves();
    a_refused_save_asks_for_the_secret_again();
    a_secret_shown_is_hidden_when_the_page_is_left();
    a_title_with_markup_is_plain_in_a_notification();
    the_row_shows_plain_words_and_goes_as_the_clock_moves();
    the_tray_entry_starts_and_ends_a_hold();
    without_the_capability_nothing_is_shown();
}
