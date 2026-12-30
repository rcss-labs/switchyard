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

fn yumdrake_connected(data: &mut FakeData) {
    data.settings.enabled_sources = vec![SourceKind::Yumdrake];
    data.settings.yumdrake_url = "https://yum.acme.example".into();
    for entry in data.connectors.as_mut().unwrap() {
        if entry.name.starts_with("yumdrake") {
            entry.is_set = true;
            entry.state = ConnectorState::Connected;
            entry.account = Some("Sam Example".into());
        }
    }
}

fn mapped(host: &Host, name: &str) -> bool {
    all(&host.root(), &|w| w.widget_name() == name && w.is_mapped()).len() == 1
}

fn the_yumdrake_card_tells_the_two_logins() {
    let host = Host::new(|data| {
        yumdrake_connected(data);
        for entry in data.connectors.as_mut().unwrap() {
            if entry.name == "yumdrake_agents" {
                entry.access = Some(switchyard_proto::ConnectorAccess::Changes);
                entry.note = Some("Runs that agents start count as yours.".into());
                entry.cli_missing = Some(true);
            }
        }
    });
    let view = crate::settings::SettingsView::new(host.ctx.clone());
    host.window.set_content(Some(&view.root));
    view.show_page(SettingsPage::Sources);
    pump_until_idle();
    assert_eq!(
        host.shown("sy-conn-words-yumdrake").unwrap(),
        "Inbox: connected as Sam Example"
    );
    assert_eq!(
        host.shown("sy-conn-words-yumdrake_agents").unwrap(),
        "Agents: connected as Sam Example, may change things"
    );
    assert_eq!(
        host.shown("sy-conn-info-yumdrake_agents").unwrap(),
        "Runs that agents start count as yours."
    );
    assert_eq!(
        host.shown("sy-conn-cli-yumdrake_agents").unwrap(),
        "The yumdrake command isn't installed here, so agents can't use it"
    );
    assert!(mapped(&host, "sy-conn-releases"));
    assert!(mapped(&host, "sy-conn-disconnect-yumdrake"));
    assert!(mapped(&host, "sy-conn-disconnect-yumdrake_agents"));
    let switch = named(&host.root(), "sy-source-yumdrake")
        .downcast::<adw::SwitchRow>()
        .unwrap();
    assert_eq!(switch.title(), "Failed runs in the Inbox");
    assert!(host
        .shown("sy-yumdrake-help")
        .unwrap()
        .starts_with("Agents can read every log"));
    assert!(switch.is_active());
    host.close();
}

fn the_yumdrake_form_takes_both_tokens_and_says_which_was_refused() {
    let host = Host::new(|data| data.settings.yumdrake_url = String::new());
    host.open(Service::Yumdrake);
    let (site, token, agents) = (
        host.entry("sy-field-site"),
        host.entry("sy-field-token"),
        host.entry("sy-field-agents-token"),
    );
    let link = |name: &str| {
        named(&host.root(), name)
            .downcast::<gtk::LinkButton>()
            .expect("a link")
    };
    let (mine, theirs) = (link("sy-link-yumdrake"), link("sy-link-yumdrake_agents"));
    assert!(!mine.is_mapped() && !theirs.is_mapped(), "no server yet");
    site.set_text("http://yum.acme.example");
    pump_until_idle();
    assert!(!mine.is_mapped(), "plain http to another computer");
    token.set_text("mine");
    pump_until_idle();
    host.button("sy-connect-submit").emit_clicked();
    pump_until_idle();
    assert_eq!(
        host.shown("sy-error-site").unwrap(),
        "Use an https address. http works only for localhost."
    );
    site.set_text("https://yum.acme.example/runs/12");
    pump_until_idle();
    assert_eq!(site.text(), "https://yum.acme.example");
    for link in [&mine, &theirs] {
        assert!(link.is_mapped());
        assert_eq!(link.uri(), "https://yum.acme.example/cli");
    }
    assert!(!agents.property::<bool>("visibility"), "hidden");
    token.set_text("same-token");
    agents.set_text("same-token");
    pump_until_idle();
    host.button("sy-connect-submit").emit_clicked();
    pump_until("the refusal", || {
        host.shown("sy-error-agents-token").is_some()
    });
    pump_until_idle();
    assert_eq!(
        host.shown("sy-error-agents-token").unwrap(),
        "Agents: Agents need a token of their own."
    );
    assert_eq!(
        (token.text().as_str(), agents.text().as_str()),
        ("same-token", "same-token")
    );
    assert!(host.focus_is_in(&agents));
    agents.set_text("another-token");
    pump_until_idle();
    host.button("sy-connect-submit").emit_clicked();
    pump_until("the form to close", || host.form_is_closed());
    let called: Vec<String> = host
        .core
        .data()
        .requests
        .iter()
        .filter(|(method, _)| method == "connectors.connect")
        .filter_map(|(_, params)| params["name"].as_str().map(str::to_string))
        .collect();
    // The first is the app's probe of Core; the owner's login is not sent twice.
    assert_eq!(
        &called[called.len() - 3..],
        ["yumdrake", "yumdrake_agents", "yumdrake_agents"]
    );
    host.close();
}

fn a_new_server_asks_for_the_saved_tokens_again() {
    let host = Host::new(yumdrake_connected);
    host.open(Service::Yumdrake);
    let site = host.entry("sy-field-site");
    let hint = || host.shown("sy-hint-token").unwrap_or_default();
    assert_eq!(hint(), "Leave empty to keep the present token");
    site.set_text("https://other.example");
    pump_until_idle();
    assert_eq!(hint(), "Enter this token again for the new server");
    assert!(!host.button("sy-connect-submit").is_sensitive());
    host.entry("sy-field-token").set_text("mine");
    pump_until_idle();
    host.button("sy-connect-submit").emit_clicked();
    pump_until("the agents' missing token", || {
        host.shown("sy-error-agents-token").is_some()
    });
    assert_eq!(
        host.shown("sy-error-agents-token").unwrap(),
        "Agents: Enter this token again for the new server"
    );
    assert!(!host.form_is_closed(), "one token is still missing");
    assert!(host.focus_is_in(&host.entry("sy-field-agents-token")));
    let sent: Vec<String> = host
        .core
        .data()
        .requests
        .iter()
        .filter(|(method, params)| method == "connectors.connect" && params["site"] != "")
        .filter_map(|(_, params)| params["name"].as_str().map(str::to_string))
        .collect();
    assert_eq!(
        sent.last().map(String::as_str),
        Some("yumdrake"),
        "{sent:?}"
    );
    assert!(!sent.iter().any(|n| n == "yumdrake_agents"), "{sent:?}");
    host.close();
}

fn a_login_that_needs_its_token_again_says_so_on_the_card_and_in_the_form() {
    let why = "Enter the token again: it was given for another server.";
    let host = Host::new(|data| {
        yumdrake_connected(data);
        for entry in data.connectors.as_mut().unwrap() {
            if entry.name == "yumdrake_agents" {
                entry.state = ConnectorState::Unchecked;
                entry.problem = Some(why.into());
            }
        }
    });
    let view = crate::settings::SettingsView::new(host.ctx.clone());
    host.window.set_content(Some(&view.root));
    view.show_page(SettingsPage::Sources);
    pump_until_idle();
    assert_eq!(
        host.shown("sy-conn-words-yumdrake_agents").unwrap(),
        "Agents: saved, not checked yet"
    );
    assert!(
        all(&host.root(), &|w| w.has_css_class("sy-conn-problem")
            && w.is_mapped()
            && w.downcast_ref::<gtk::Label>()
                .is_some_and(|l| l.text() == why))
        .len()
            == 1
    );
    host.open(Service::Yumdrake);
    assert_eq!(
        host.shown("sy-hint-agents-token").unwrap(),
        "Enter this token again for the new server"
    );
    assert!(!host.button("sy-connect-submit").is_sensitive());
    host.close();
}

fn a_login_that_core_refused_is_not_offered_to_be_kept_by_the_form() {
    for (refused, hint, other) in [
        ("yumdrake", "sy-hint-token", "sy-hint-agents-token"),
        ("yumdrake_agents", "sy-hint-agents-token", "sy-hint-token"),
    ] {
        let host = Host::new(|data| {
            yumdrake_connected(data);
            for entry in data.connectors.as_mut().unwrap() {
                if entry.name == refused {
                    entry.state = ConnectorState::Refused;
                }
            }
        });
        // Opened from the card of the login that still works.
        host.open(if refused == "yumdrake" {
            Service::YumdrakeAgents
        } else {
            Service::Yumdrake
        });
        let keep = "Leave empty to keep the present token";
        assert_eq!(host.shown(other).unwrap_or_default(), keep);
        assert_ne!(host.shown(hint).unwrap_or_default(), keep, "{refused}");
        host.close();
    }
}

fn the_empty_inbox_names_yumdrake_only_for_a_core_that_has_it() {
    for (has, on, sentence) in [
        (true, false, "Enable Jira, GitHub, Slack or Yumdrake in Settings to see assigned tickets, review requests, marked Slack messages and failed runs here."),
        (true, true, "New Jira tickets, GitHub review requests, marked Slack messages and failed Yumdrake runs show up here. Nothing starts until you send an item to an agent."),
        (false, false, "Turn on Jira, GitHub or Slack to get tickets, pull requests and marked Slack messages here."),
        (false, true, "New tickets, review requests and marked Slack messages appear here as the sources are polled."),
    ] {
        let host = Host::new(|data| {
            data.inbox.clear();
            data.settings.enabled_sources = if on {
                vec![SourceKind::Jira]
            } else {
                vec![]
            };
            if !has {
                let list = data.connectors.as_mut().unwrap();
                list.retain(|c| !c.name.starts_with("yumdrake"));
            }
        });
        let view = crate::inbox::InboxView::new(host.ctx.clone());
        host.window.set_content(Some(&view.root));
        view.refresh(&host.controller.snapshot());
        pump_until_idle();
        let page = all(&host.root(), &|w| w.is::<adw::StatusPage>() && w.is_mapped());
        let words = page[0]
            .downcast_ref::<adw::StatusPage>()
            .unwrap()
            .description()
            .unwrap_or_default();
        assert_eq!(words, sentence);
        host.close();
    }
}

fn nothing_names_yumdrake_to_an_older_core() {
    let host = Host::new(|data| {
        let list = data.connectors.as_mut().unwrap();
        list.retain(|c| !c.name.starts_with("yumdrake"));
    });
    let texts = |host: &Host| -> Vec<String> {
        all(&host.root(), &|w| w.is_mapped())
            .into_iter()
            .filter_map(|w| {
                if let Some(label) = w.downcast_ref::<gtk::Label>() {
                    Some(label.text().to_string())
                } else {
                    let row = w.downcast_ref::<adw::PreferencesRow>()?;
                    Some(row.title().to_string())
                }
            })
            .collect()
    };
    let inbox = crate::inbox::InboxView::new(host.ctx.clone());
    host.window.set_content(Some(&inbox.root));
    inbox.refresh(&host.controller.snapshot());
    pump_until_idle();
    let shown = texts(&host);
    assert!(shown.iter().any(|t| t == "Slack"), "the filters are there");
    assert!(shown.iter().all(|t| t != "Yumdrake"), "the filter button");
    let view = crate::settings::SettingsView::new(host.ctx.clone());
    host.window.set_content(Some(&view.root));
    for page in [
        SettingsPage::Sources,
        SettingsPage::Agents,
        SettingsPage::General,
    ] {
        view.show_page(page);
        pump_until_idle();
        let shown = texts(&host);
        assert!(
            shown.iter().all(|t| !t.contains("Yumdrake")),
            "{page:?}: {shown:?}"
        );
        let switch = all(&host.root(), &|w| {
            w.widget_name() == "sy-setting-open-agents"
        });
        assert!(switch.is_empty(), "{page:?}: no switch for opening agents");
    }
    let poll = all(&host.root(), &|w| {
        w.downcast_ref::<adw::SpinRow>()
            .is_some_and(|r| r.title() == "Check sources every")
    });
    let poll = poll[0].downcast_ref::<adw::SpinRow>().unwrap();
    assert_eq!(
        poll.subtitle().unwrap_or_default(),
        "Seconds between polls of Jira, GitHub and Slack"
    );
    host.close();
}

fn a_saved_filter_of_runs_waits_for_the_list_of_connectors() {
    use app_core::state::Connectors;
    for has in [true, false] {
        let host = Host::new(|data| {
            yumdrake_connected(data);
            if !has {
                let list = data.connectors.as_mut().unwrap();
                list.retain(|c| !c.name.starts_with("yumdrake"));
            }
        });
        host.ctx.view.borrow_mut().inbox_source = Some("yumdrake".into());
        let view = crate::inbox::InboxView::new(host.ctx.clone());
        host.window.set_content(Some(&view.root));
        let loaded = host.controller.snapshot();
        let mut unknown = loaded.clone();
        unknown.connectors = Connectors::Unknown;
        let kept = |host: &Host| host.ctx.view.borrow().inbox_source.clone();
        view.refresh(&unknown);
        pump_until_idle();
        assert_eq!(kept(&host).as_deref(), Some("yumdrake"), "not known yet");
        view.refresh(&loaded);
        pump_until_idle();
        assert_eq!(kept(&host).as_deref(), has.then_some("yumdrake"), "{has}");
        host.close();
    }
}

fn a_failed_run_is_shown_by_its_number_with_nothing_to_write() {
    let host = Host::new(|data| {
        yumdrake_connected(data);
        data.inbox.retain(|i| i.source == SourceKind::Yumdrake);
    });
    let view = crate::inbox::InboxView::new(host.ctx.clone());
    host.window.set_content(Some(&view.root));
    pump_until("the run", || {
        view.refresh(&host.controller.snapshot());
        !all(&host.root(), &|w| w.widget_name() == "sy-item-open").is_empty()
    });
    pump_until_idle();
    let texts: Vec<String> = all(&host.root(), &|w| w.is::<gtk::Label>() && w.is_mapped())
        .into_iter()
        .map(|w| w.downcast::<gtk::Label>().unwrap().text().to_string())
        .collect();
    assert!(
        texts.iter().any(|t| t == "#4812 \u{b7} Deploy"),
        "{texts:?}"
    );
    assert!(texts.iter().all(|t| !t.contains("yum.acme.example/7")));
    assert!(texts.iter().any(|t| t == "Open in Yumdrake"));
    assert!(texts.iter().any(|t| t == "Yumdrake"), "the filter");
    assert!(!mapped(&host, "sy-act-draft"));
    assert!(all(&host.root(), &|w| w.widget_name() == "sy-act-text"
        && w.is_mapped())
    .is_empty());
    // A run takes no comment when its agent is finished.
    let mut agent = host
        .controller
        .snapshot()
        .agents
        .values()
        .next()
        .unwrap()
        .clone();
    agent.source_item_id = Some("item-yd-4812".into());
    crate::dialogs::finish(&host.ctx, &host.root(), &agent);
    pump_until_idle();
    let comment = all(&host.root(), &|w| {
        w.downcast_ref::<adw::SwitchRow>()
            .is_some_and(|r| r.title() == "Comment back on the source")
    });
    let comment = comment
        .first()
        .and_then(|w| w.downcast_ref::<adw::SwitchRow>())
        .expect("the switch");
    assert!(!comment.is_sensitive());
    assert_eq!(
        comment.subtitle().unwrap_or_default(),
        "Yumdrake runs take no comments."
    );
    host.close();
}

fn the_switch_that_tells_agents_to_open_agents_is_saved() {
    let host = Host::new(|_| {});
    let view = crate::settings::SettingsView::new(host.ctx.clone());
    host.window.set_content(Some(&view.root));
    view.show_page(SettingsPage::Agents);
    pump_until_idle();
    let switch = named(&host.root(), "sy-setting-open-agents")
        .downcast::<adw::SwitchRow>()
        .unwrap();
    assert_eq!(switch.title(), "Tell agents how to open other agents");
    assert!(switch.is_active(), "on at first");
    switch.set_active(false);
    host.button("sy-settings-save").emit_clicked();
    pump_until("the save", || !host.core.data().settings.teach_open_agents);
    host.close();
}

const TOLD: &str = "State your plan with `yard plan set`.\n\nOther agents: <yard new> & `yard list`.\n\nFailed runs: use the yumdrake CLI.";

fn what_agents_are_told_has_its_own_block() {
    use switchyard_proto::Event;
    let host = Host::new(|data| {
        app_core::testing::sample_plan(data, false);
        data.plan.as_mut().unwrap().taught_text = TOLD.into();
    });
    let view = crate::settings::SettingsView::new(host.ctx.clone());
    host.window.set_content(Some(&view.root));
    view.show_page(SettingsPage::Agents);
    let block = || {
        view.refresh(&host.controller.snapshot());
        all(&host.root(), &|w| {
            w.widget_name() == "sy-taught-text" && w.is_mapped()
        })
        .first()
        .and_then(|w| w.downcast_ref::<gtk::Label>())
        .map(|l| (l.text().to_string(), l.is_selectable(), l.wraps()))
    };
    let told = |text: &str| Some((text.to_string(), true, true));
    pump_until("the text", || block() == told(TOLD));
    let title = all(&host.root(), &|w| {
        w.downcast_ref::<gtk::Label>()
            .is_some_and(|l| l.text() == "What agents are told" && w.is_mapped())
    });
    assert_eq!(title.len(), 1);
    let plan = named(&host.root(), "sy-setting-plan")
        .downcast::<adw::SwitchRow>()
        .unwrap();
    assert_eq!(
        plan.subtitle().unwrap_or_default(),
        "An agent is told how to state its plan, and the Plan screen shows it."
    );

    let change = |text: &str| {
        host.core.data().plan.as_mut().unwrap().taught_text = text.into();
        host.core.push_event(&Event::PlanChanged {});
    };
    let wait = |what: &str, want: Option<(String, bool, bool)>| {
        pump_until(what, || block() == want);
    };
    // An older Core tells of the plan only.
    change("State your plan.");
    wait("the plan part alone", told("State your plan."));
    change("");
    wait("no block", None);
    let title = all(&host.root(), &|w| {
        w.downcast_ref::<gtk::Label>()
            .is_some_and(|l| l.text() == "What agents are told" && w.is_mapped())
    });
    assert!(title.is_empty(), "nor its title");
    change(TOLD);
    wait("it is back", told(TOLD));

    // What changed while another page showed is read when this one appears.
    view.show_page(SettingsPage::Sources);
    pump_until_idle();
    host.core.data().plan.as_mut().unwrap().taught_text = "Since then.".into();
    view.show_page(SettingsPage::Agents);
    wait("the text of now", told("Since then."));

    // A read that failed is made again.
    host.core.data().failing_methods = vec!["plan.get".into()];
    change("After a failure.");
    pump_until("the failure", || {
        host.controller.snapshot().plan_error.is_some()
    });
    host.core.data().failing_methods.clear();
    host.controller.plan_tick(std::time::Instant::now());
    wait("the next read", told("After a failure."));
    host.close();
}

fn open_sources(host: &Host) {
    let view = crate::settings::SettingsView::new(host.ctx.clone());
    host.window.set_content(Some(&view.root));
    view.show_page(SettingsPage::Sources);
    pump_until_idle();
}

fn runs_choice(host: &Host) -> adw::ComboRow {
    named(&host.root(), "sy-yumdrake-everyone")
        .downcast::<adw::ComboRow>()
        .unwrap()
}

/// The arguments of the last `settings.save` that Core was sent.
fn last_settings_save(host: &Host) -> serde_json::Value {
    host.core
        .data()
        .requests
        .iter()
        .rev()
        .find(|(method, _)| method == "settings.save")
        .map(|(_, params)| params["settings"].clone())
        .expect("a settings.save")
}

fn the_runs_choice_is_shown_only_to_a_core_that_has_the_setting() {
    for has in [true, false] {
        let host = Host::new(|data| {
            yumdrake_connected(data);
            data.settings_without_yumdrake_everyone = !has;
        });
        open_sources(&host);
        assert_eq!(mapped(&host, "sy-yumdrake-everyone"), has, "{has}");
        host.close();
    }
}

fn the_runs_choice_is_off_while_failed_runs_are_not_in_the_inbox() {
    let host = Host::new(|data| {
        yumdrake_connected(data);
        data.settings.enabled_sources = vec![];
    });
    open_sources(&host);
    let choice = runs_choice(&host);
    assert!(!choice.is_sensitive(), "the source is off");
    let runs = named(&host.root(), "sy-source-yumdrake")
        .downcast::<adw::SwitchRow>()
        .unwrap();
    runs.set_active(true);
    pump_until_idle();
    assert!(choice.is_sensitive(), "the source is on");
    host.close();
}

fn a_runs_choice_is_saved_with_its_value_and_no_other_field() {
    let host = Host::new(yumdrake_connected);
    open_sources(&host);
    let choice = runs_choice(&host);
    assert_eq!(choice.selected(), 0, "only the owner's failures at first");
    choice.set_selected(1);
    host.button("sy-settings-save").emit_clicked();
    pump_until("the save", || host.core.data().settings.yumdrake_everyone);
    let sent = last_settings_save(&host);
    assert_eq!(sent["yumdrake_everyone"], serde_json::json!(true));
    assert!(sent.get("yumdrake_everyone_since").is_none(), "{sent}");
    host.close();
}

fn saving_another_setting_sends_no_runs_field_an_older_core_did_not_send() {
    let host = Host::new(|data| {
        yumdrake_connected(data);
        data.settings_without_yumdrake_everyone = true;
    });
    open_sources(&host);
    let jql = named(&host.root(), "sy-jql")
        .downcast::<adw::EntryRow>()
        .unwrap();
    jql.set_text("project = OPS");
    host.button("sy-settings-save").emit_clicked();
    pump_until("the save", || {
        host.core.data().settings.jira_jql == "project = OPS"
    });
    let sent = last_settings_save(&host);
    assert_eq!(sent["jira_jql"], serde_json::json!("project = OPS"));
    assert!(sent.get("yumdrake_everyone").is_none(), "{sent}");
    host.close();
}

fn a_refused_runs_choice_goes_back_and_says_why() {
    let host = Host::new(yumdrake_connected);
    open_sources(&host);
    host.core.data().failing_methods = vec!["settings.save".into()];
    let choice = runs_choice(&host);
    choice.set_selected(1);
    host.button("sy-settings-save").emit_clicked();
    pump_until("the refusal", || {
        host.button("sy-settings-save").is_sensitive()
    });
    assert_eq!(choice.selected(), 0, "the old value is shown again");
    assert!(!host.core.data().settings.yumdrake_everyone);
    assert!(
        all(&host.root(), &|w| w.is::<gtk::Label>() && w.is_mapped())
            .iter()
            .any(|w| w
                .downcast_ref::<gtk::Label>()
                .is_some_and(|l| l.text().contains("injected failure"))),
        "the reason is shown"
    );
    host.close();
}

pub(crate) fn the_connector_screens() {
    what_agents_are_told_has_its_own_block();
    the_yumdrake_card_tells_the_two_logins();
    the_yumdrake_form_takes_both_tokens_and_says_which_was_refused();
    a_login_that_core_refused_is_not_offered_to_be_kept_by_the_form();
    the_empty_inbox_names_yumdrake_only_for_a_core_that_has_it();
    nothing_names_yumdrake_to_an_older_core();
    a_saved_filter_of_runs_waits_for_the_list_of_connectors();
    a_new_server_asks_for_the_saved_tokens_again();
    a_login_that_needs_its_token_again_says_so_on_the_card_and_in_the_form();
    a_failed_run_is_shown_by_its_number_with_nothing_to_write();
    the_switch_that_tells_agents_to_open_agents_is_saved();
    unsaved_edits_survive_a_change_of_the_connectors();
    the_offer_to_save_unchecked_stays_when_the_site_field_is_left();
    return_in_the_site_field_reduces_the_address_and_connects();
    a_credential_value_keeps_its_lines();
    the_form_is_filled_refused_and_saved();
    an_unreachable_service_offers_to_save_without_checking_and_cancel_drops_a_check();
    the_cards_follow_core_without_losing_what_was_typed();
    a_problem_is_a_row_above_an_empty_inbox();
    the_runs_choice_is_shown_only_to_a_core_that_has_the_setting();
    the_runs_choice_is_off_while_failed_runs_are_not_in_the_inbox();
    a_runs_choice_is_saved_with_its_value_and_no_other_field();
    saving_another_setting_sends_no_runs_field_an_older_core_did_not_send();
    a_refused_runs_choice_goes_back_and_says_why();
}
