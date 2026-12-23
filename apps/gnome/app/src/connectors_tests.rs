//! The connector cards, their form and the Inbox rows in a real window against the fake Core.
//! Called from the one test that owns GTK (`runterm::tests`).

use crate::connectors::open_form;
use crate::ctx::SettingsPage;
use crate::panel_tests::{all, named};
use crate::runterm::tests::{pump_until, pump_until_idle, rig_with_agent};
use adw::prelude::*;
use app_core::connectors::Service;
use app_core::controller::Controller;
use app_core::testing::{FakeCore, FakeData};
use std::time::Duration;
use switchyard_proto::{ConnectorState, SourceKind};

struct Host {
    core: FakeCore,
    controller: Controller,
    ctx: std::rc::Rc<crate::ctx::Ctx>,
    window: adw::Window,
    _dir: tempfile::TempDir,
}

impl Host {
    fn new(edit: impl FnOnce(&mut FakeData)) -> Host {
        let dir = tempfile::tempdir().unwrap();
        let (core, controller, ctx, _id) = rig_with_agent(dir.path(), |data| {
            for entry in data.connectors.as_mut().unwrap() {
                entry.is_set = false;
                entry.state = ConnectorState::NotSet;
            }
            data.settings.enabled_sources = vec![];
            data.settings.jira_base_url = String::new();
            data.settings.jira_email = String::new();
            edit(data);
        });
        pump_until("the settings and connectors", || {
            let s = controller.snapshot();
            s.settings.is_some() && s.connectors != app_core::state::Connectors::Unknown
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

    fn entry(&self, name: &str) -> gtk::Entry {
        named(&self.root(), name).downcast().expect("an entry")
    }

    fn button(&self, name: &str) -> gtk::Button {
        named(&self.root(), name).downcast().expect("a button")
    }

    fn shown(&self, name: &str) -> Option<String> {
        all(&self.root(), &|w| w.widget_name() == name && w.is_mapped())
            .into_iter()
            .next()
            .map(|w| w.downcast::<gtk::Label>().map(|l| l.text().to_string()))
            .and_then(Result::ok)
    }

    fn open(&self, service: Service) {
        open_form(&self.ctx, &self.root(), service);
        pump_until("the form", || {
            !all(&self.root(), &|w| w.widget_name() == "sy-field-token").is_empty()
        });
        pump_until_idle();
    }

    fn focus_is_in(&self, widget: &impl IsA<gtk::Widget>) -> bool {
        gtk::prelude::GtkWindowExt::focus(&self.window)
            .is_some_and(|f| &f == widget.upcast_ref() || f.is_ancestor(widget))
    }

    fn form_is_closed(&self) -> bool {
        !all(&self.root(), &|w| w.widget_name() == "sy-field-token")
            .iter()
            .any(|w| w.is_mapped())
    }

    fn close(self) {
        self.window.destroy();
        self.controller.stop();
    }
}

fn the_form_is_filled_refused_and_saved() {
    let host = Host::new(|_| {});
    host.open(Service::Jira);
    let (site, email, token) = (
        host.entry("sy-field-site"),
        host.entry("sy-field-email"),
        host.entry("sy-field-token"),
    );
    assert!(
        host.focus_is_in(&site),
        "the first empty field has the keyboard"
    );
    let show = host.button("sy-field-show");
    let submit = host.button("sy-connect-submit");
    assert!(!show.is_sensitive() && !submit.is_sensitive());
    site.set_text("https://acme.atlassian.net/jira/your-work");
    email.set_text("sam@example.com");
    token.set_text(" bad-token\u{200B}");
    pump_until_idle();
    assert_eq!(site.text(), "acme.atlassian.net", "a pasted address is cut");
    assert_eq!(token.text(), "bad-token");
    assert!(!token.property::<bool>("visibility"), "hidden");
    token.set_position(-1);
    assert!(!show.gets_focus_on_click(), "a click would select the text");
    show.emit_clicked();
    assert!(token.property::<bool>("visibility"));
    assert_eq!(token.selection_bounds(), None);
    assert!(submit.is_sensitive());

    submit.emit_clicked();
    pump_until("the refusal", || host.shown("sy-error-token").is_some());
    pump_until_idle();
    assert_eq!(
        host.shown("sy-error-token").unwrap(),
        "Jira did not accept this email and token."
    );
    assert!(token.has_css_class("sy-bad") && !site.has_css_class("sy-bad"));
    assert!(host.focus_is_in(&token));
    assert_eq!(
        token.selection_bounds(),
        Some((0, 9)),
        "its text is selected"
    );
    assert_eq!(email.text(), "sam@example.com", "what was typed stays");

    token.set_text("good-token");
    pump_until_idle();
    assert_eq!(host.shown("sy-error-token"), None, "editing clears it");
    assert!(!token.has_css_class("sy-bad"));
    submit.emit_clicked();
    pump_until("the form to close", || host.form_is_closed());
    assert_eq!(token.text(), "", "the token is wiped");
    assert_eq!(
        host.core.data().settings.enabled_sources,
        [SourceKind::Jira]
    );
    host.close();
}

fn an_unreachable_service_offers_to_save_without_checking_and_cancel_drops_a_check() {
    let host = Host::new(|data| data.connect_delay = Duration::from_millis(300));
    host.open(Service::Github);
    let token = host.entry("sy-field-token");
    token.set_text("offline");
    pump_until_idle();
    let unchecked = host.button("sy-connect-unchecked");
    assert!(!unchecked.is_mapped());
    host.button("sy-connect-submit").emit_clicked();
    assert!(!token.is_sensitive(), "nothing changes during a check");
    pump_until("the offer", || unchecked.is_mapped());
    pump_until_idle();
    assert_eq!(
        host.shown("sy-error-form").unwrap(),
        "GitHub cannot be reached."
    );
    token.set_text("good");
    pump_until_idle();
    host.button("sy-connect-submit").emit_clicked();
    pump_until("a connection of its own", || {
        host.core.open_connections() == 2
    });
    host.button("sy-connect-cancel").emit_clicked();
    pump_until("the form to close", || host.form_is_closed());
    pump_until("the check to be dropped", || {
        host.core.open_connections() == 1
    });
    assert_eq!(token.text(), "");
    assert!(!host
        .core
        .data()
        .connectors
        .as_ref()
        .unwrap()
        .iter()
        .any(|c| c.is_set));
    host.close();
}

fn the_cards_follow_core_without_losing_what_was_typed() {
    let host = Host::new(|_| {});
    let view = crate::settings::SettingsView::new(host.ctx.clone());
    host.window.set_content(Some(&view.root));
    view.show_page(SettingsPage::Sources);
    pump_until_idle();
    assert_eq!(host.shown("sy-conn-words-github").unwrap(), "Not connected");
    let jql = named(&host.root(), "sy-jql")
        .downcast::<adw::EntryRow>()
        .unwrap();
    jql.set_text("project = TYPED");
    let result = named(&host.root(), "sy-jql-result");
    host.button("sy-jql-test").emit_clicked();
    pump_until("the count", || result.is_mapped());
    {
        // Disconnected elsewhere: what the query found was found with that login.
        host.core.data().connectors.as_mut().unwrap()[0].is_set = false;
    }
    {
        let mut data = host.core.data();
        let entry = &mut data.connectors.as_mut().unwrap()[1];
        entry.is_set = true;
        entry.state = ConnectorState::Refused;
        data.settings.enabled_sources = vec![SourceKind::Github];
    }
    host.core
        .push_event(&switchyard_proto::Event::ConnectorsChanged {});
    pump_until("the card and the switch", || {
        view.refresh(&host.controller.snapshot());
        host.shown("sy-conn-words-github").as_deref()
            == Some("GitHub no longer accepts this token.")
            && named(&host.root(), "sy-source-github")
                .downcast::<adw::SwitchRow>()
                .unwrap()
                .is_active()
    });
    assert_eq!(jql.text(), "project = TYPED");
    assert!(!result.is_mapped(), "the count of a login that is gone");
    assert!(named(&host.root(), "sy-conn-disconnect-github").is_mapped());
    host.button("sy-conn-replace-github").emit_clicked();
    pump_until("its form", || !host.form_is_closed());
    host.close();
}

fn a_problem_is_a_row_above_an_empty_inbox() {
    let host = Host::new(|data| {
        data.inbox.clear();
        let entry = &mut data.connectors.as_mut().unwrap()[1];
        entry.is_set = true;
        entry.state = ConnectorState::Refused;
        data.settings.enabled_sources = vec![SourceKind::Github];
    });
    let view = crate::inbox::InboxView::new(host.ctx.clone());
    host.window.set_content(Some(&view.root));
    view.refresh(&host.controller.snapshot());
    pump_until_idle();
    assert_eq!(
        host.shown("sy-problem-github").unwrap(),
        "GitHub no longer accepts this token."
    );
    assert!(named(&host.root(), "sy-problem-open-github").is_mapped());
    host.close();
}

fn a_credential_value_keeps_its_lines() {
    let host = Host::new(|data| data.credentials.clear());
    let parent = gtk::Box::new(gtk::Orientation::Vertical, 0);
    host.window.set_content(Some(&parent));
    crate::settings::credential_dialog(&host.ctx, &parent, None);
    pump_until("the dialog", || {
        !all(&host.root(), &|w| w.widget_name() == "sy-cred-name").is_empty()
    });
    pump_until_idle();
    let name = host.entry("sy-cred-name");
    assert!(host.focus_is_in(&name), "a new one is named first");
    let show = host.button("sy-cred-show");
    let value = host.entry("sy-cred-value");
    let lines = named(&host.root(), "sy-cred-lines")
        .downcast::<gtk::TextView>()
        .unwrap();
    let typed = |view: &gtk::TextView| {
        let b = view.buffer();
        b.text(&b.start_iter(), &b.end_iter(), false).to_string()
    };
    assert!(!show.is_sensitive() && !show.gets_focus_on_click());
    name.set_text("deploy-key");
    host.entry("sy-cred-env").set_text("DEPLOY_KEY");
    value.set_text("\nBEGIN\n abc\nEND\n");
    pump_until_idle();
    show.emit_clicked();
    assert!(lines.is_mapped(), "shown with its lines");
    assert_eq!(typed(&lines), "\nBEGIN\n abc\nEND\n");
    show.emit_clicked();
    assert!(value.is_mapped() && !value.property::<bool>("visibility"));
    assert_eq!(value.text(), "\nBEGIN\n abc\nEND\n");
    host.button("sy-cred-save").emit_clicked();
    pump_until("the save", || {
        host.core.last_params("credentials.save").is_some()
    });
    assert_eq!(
        host.core.last_params("credentials.save").unwrap()["secret"],
        "BEGIN\n abc\nEND"
    );
    host.close();
}

/// The focus is in the field when the form goes insensitive, and the field is left with it.
fn return_in_the_site_field_reduces_the_address_and_connects() {
    let host = Host::new(|_| {});
    host.open(Service::Jira);
    let (site, email, token) = (
        host.entry("sy-field-site"),
        host.entry("sy-field-email"),
        host.entry("sy-field-token"),
    );
    email.set_text("sam@example.com");
    token.set_text("good-token");
    site.grab_focus();
    // Typed, not pasted: it is cut only when the field is left or sent.
    let mut at = 0;
    for letter in ["a", "c", "m", "e"] {
        site.insert_text(letter, &mut at);
    }
    pump_until_idle();
    assert_eq!(site.text(), "acme");
    assert!(host.focus_is_in(&site));
    // GTK 4.14 moves the focus later; newer ones leave the field from within set_sensitive, which
    // is done here for it.
    let form = site
        .parent()
        .and_then(|column| column.parent())
        .expect("the form");
    let left = site.downgrade();
    form.connect_sensitive_notify(move |form| {
        let Some(site) = left.upgrade().filter(|_| !form.is_sensitive()) else {
            return;
        };
        let controllers = site.observe_controllers();
        for leave in (0..controllers.n_items())
            .filter_map(|i| controllers.item(i))
            .filter_map(|c| c.downcast::<gtk::EventControllerFocus>().ok())
        {
            leave.emit_by_name::<()>("leave", &[]);
        }
    });
    // What Return does: the text inside the entry activates the default button.
    site.delegate()
        .and_downcast::<gtk::Text>()
        .expect("the text")
        .emit_by_name::<()>("activate", &[]);
    pump_until("the form to close", || host.form_is_closed());
    let sent = host.core.data().settings.jira_base_url.clone();
    assert_eq!(sent, "https://acme.atlassian.net");
    host.close();
}

/// The offer to save without checking must not leave the form under the click that takes it: the
/// click takes the keyboard from the Site field, which must have nothing left to cut.
fn the_offer_to_save_unchecked_stays_when_the_site_field_is_left() {
    let host = Host::new(|_| {});
    host.open(Service::Jira);
    let (site, email, token) = (
        host.entry("sy-field-site"),
        host.entry("sy-field-email"),
        host.entry("sy-field-token"),
    );
    email.set_text("sam@example.com");
    token.set_text("offline");
    site.grab_focus();
    let mut at = 0;
    for letter in ["a", "c", "m", "e"] {
        site.insert_text(letter, &mut at);
    }
    site.delegate()
        .and_downcast::<gtk::Text>()
        .expect("the text")
        .emit_by_name::<()>("activate", &[]);
    let offer = host.button("sy-connect-unchecked");
    pump_until("the offer", || offer.is_mapped());
    assert_eq!(site.text(), "acme.atlassian.net", "what was sent is shown");
    host.close();
}

/// Connecting and disconnecting reload the connectors and the settings; no page is filled anew for
/// that.
fn unsaved_edits_survive_a_change_of_the_connectors() {
    let host = Host::new(|data| {
        data.connectors.as_mut().unwrap()[1].is_set = true;
    });
    let view = crate::settings::SettingsView::new(host.ctx.clone());
    host.window.set_content(Some(&view.root));
    for page in [
        SettingsPage::General,
        SettingsPage::Sources,
        SettingsPage::Agents,
        SettingsPage::FinishDefaults,
        SettingsPage::Obsidian,
    ] {
        view.show_page(page);
        pump_until_idle();
        let rows = |root: &gtk::Widget| {
            all(root, &|w| {
                w.is_mapped() && (w.is::<adw::EntryRow>() || w.is::<adw::SwitchRow>())
            })
        };
        let row = rows(&host.root()).into_iter().next().expect("a row");
        let edit = |row: &gtk::Widget| match row.downcast_ref::<adw::EntryRow>() {
            Some(entry) => entry.text().to_string(),
            None => row
                .downcast_ref::<adw::SwitchRow>()
                .unwrap()
                .is_active()
                .to_string(),
        };
        match row.downcast_ref::<adw::EntryRow>() {
            Some(entry) => entry.set_text("typed and not saved"),
            None => {
                let switch = row.downcast_ref::<adw::SwitchRow>().unwrap();
                switch.set_active(!switch.is_active());
            }
        }
        let typed = edit(&row);
        let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let told = done.clone();
        host.controller
            .disconnect_connector(Service::Github, move |_| {
                told.store(true, std::sync::atomic::Ordering::SeqCst)
            });
        host.core
            .push_event(&switchyard_proto::Event::ConnectorsChanged {});
        pump_until("the change", || {
            done.load(std::sync::atomic::Ordering::SeqCst)
        });
        let end = std::time::Instant::now() + Duration::from_millis(300);
        pump_until("what follows", || {
            view.refresh(&host.controller.snapshot());
            std::time::Instant::now() >= end
        });
        assert!(row.is_mapped(), "{page:?} was filled anew");
        assert_eq!(edit(&row), typed, "{page:?}");
    }
    host.close();
}

pub(crate) fn the_connector_screens() {
    unsaved_edits_survive_a_change_of_the_connectors();
    the_offer_to_save_unchecked_stays_when_the_site_field_is_left();
    return_in_the_site_field_reduces_the_address_and_connects();
    a_credential_value_keeps_its_lines();
    the_form_is_filled_refused_and_saved();
    an_unreachable_service_offers_to_save_without_checking_and_cancel_drops_a_check();
    the_cards_follow_core_without_losing_what_was_typed();
    a_problem_is_a_row_above_an_empty_inbox();
}
