//! The Google Calendar card of Settings. What it shows is `app_core::calendar::CalendarView`.
//! Names of accounts and calendars come from Google: plain text, cut with "...". The client
//! secret is typed into a masked field, cleared when it is sent and never read back.

use crate::connectors::plain;
use crate::ctx::{on_main, signature, Ctx};
use crate::util::*;
use adw::prelude::*;
use app_core::calendar::*;
use app_core::state::AppState;
use app_core::{RpcResult, Secret};
use gtk::pango::EllipsizeMode;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use switchyard_proto::{CalendarAccount, ConnectorState};

const TITLE: &str = "Google Calendar";
const CONSOLE: &str = "https://console.cloud.google.com/";
const PERMISSIONS: &str = "https://myaccount.google.com/connections";
const STEPS: &str = "1. Make a project in Google Cloud.\n\
2. Switch on the Google Calendar API.\n\
3. Set up the consent screen as \u{201c}External\u{201d} and publish it (\u{201c}In production\u{201d}).\n\
4. Create a client of type \u{201c}Desktop app\u{201d}.\n\
5. Paste its ID and secret here.";
const UNVERIFIED: &str = "Google will say it has not verified this app. It is your own project.";
const CHECKED: &str = "Checked every 5 minutes. Read only.";
const WITHDRAW: &str = "Remove and Disconnect delete the login here. To withdraw the \
permission at Google too:";
const REMOVES_SECRET: &str = "Without a secret the stored one is removed.";
const PASTE_AGAIN: &str = "Paste the secret again.";
const NO_BROWSER: &str = "The browser could not be opened.";
const NOT_GOOGLES: &str = "The sign-in address is not Google's, so it was not opened.";
/// Longer than any name is shown; the label cuts what does not fit.
const LONGEST: usize = 200;

pub struct CalendarCard {
    ctx: Rc<Ctx>,
    parent: gtk::Widget,
    pub root: gtk::Box,
    connected: gtk::Label,
    words: gtk::Label,
    steps: gtk::Box,
    client: adw::ActionRow,
    id: adw::EntryRow,
    secret: adw::PasswordEntryRow,
    form: adw::PreferencesGroup,
    form_buttons: gtk::Box,
    keep: gtk::Button,
    save: gtk::Button,
    disconnect: gtk::Button,
    change: gtk::Button,
    hint: gtk::Label,
    /// A save failed and its secret was cleared: none until the field was touched.
    paste_again: Cell<bool>,
    /// A client is there already, so a secret may be stored.
    has_client: Cell<bool>,
    unverified: gtk::Label,
    problem: gtk::Label,
    accounts: gtk::Box,
    switches: adw::PreferencesGroup,
    hold: adw::SwitchRow,
    without_guests: adw::SwitchRow,
    focus_time: adw::SwitchRow,
    before: adw::SwitchRow,
    foot: gtk::Box,
    /// The switches of the calendars: account, calendar, switch.
    calendars: RefCell<Vec<(String, String, gtk::Switch)>>,
    /// The owner asked to enter another client.
    changing: Cell<bool>,
    /// What the last action of this card could not do.
    said: RefCell<Option<String>>,
    /// Set while the card draws, so that its own changes are not taken for the owner's.
    drawing: Cell<bool>,
    last: Cell<u64>,
    listed: Cell<u64>,
}

fn margins(widget: &impl IsA<gtk::Widget>) {
    widget.set_margin_top(8);
    widget.set_margin_bottom(8);
    widget.set_margin_start(12);
    widget.set_margin_end(12);
}

fn row_of(child: &impl IsA<gtk::Widget>) -> adw::PreferencesRow {
    let row = adw::PreferencesRow::new();
    row.set_activatable(false);
    row.set_focusable(false);
    row.set_child(Some(child));
    row
}

fn note(text: &str, name: &str) -> gtk::Label {
    let note = plain(text);
    note.set_widget_name(name);
    note.add_css_class("dim-label");
    note.add_css_class("caption");
    note
}

/// Hides a secret that the owner had shown: the row has no call for it, only its button.
fn conceal(row: &adw::PasswordEntryRow) {
    let text = row.delegate().and_downcast::<gtk::Text>();
    if !text.is_some_and(|t| t.property::<bool>("visibility")) {
        return;
    }
    fn peek(widget: &gtk::Widget) -> Option<gtk::Button> {
        let button = widget.downcast_ref::<gtk::Button>();
        if button
            .and_then(|b| b.icon_name())
            .is_some_and(|n| n.starts_with("view-"))
        {
            return button.cloned();
        }
        let mut child = widget.first_child();
        while let Some(widget) = child {
            if let Some(found) = peek(&widget) {
                return Some(found);
            }
            child = widget.next_sibling();
        }
        None
    }
    if let Some(button) = peek(row.upcast_ref()) {
        button.emit_clicked();
    }
}

/// A name from outside on one line.
fn name_label(text: &str) -> gtk::Label {
    let l = label(&cut(text, LONGEST));
    l.set_ellipsize(EllipsizeMode::End);
    l.set_hexpand(true);
    l.set_tooltip_text(Some(&cut(text, LONGEST)));
    l
}

fn button(words: &str, name: &str) -> gtk::Button {
    let button = gtk::Button::with_label(words);
    button.set_widget_name(name);
    button.set_valign(gtk::Align::Center);
    button
}

fn link(address: &str, words: &str, name: &str) -> gtk::LinkButton {
    let link = gtk::LinkButton::with_label(address, words);
    link.set_widget_name(name);
    link.set_halign(gtk::Align::Start);
    link.add_css_class("sy-link");
    link
}

fn switch_of(title: &str, name: &str) -> adw::SwitchRow {
    let row = adw::SwitchRow::new();
    row.set_title(title);
    row.set_widget_name(name);
    row
}

impl CalendarCard {
    pub fn new(ctx: &Rc<Ctx>, parent: &impl IsA<gtk::Widget>) -> Rc<CalendarCard> {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 12);
        root.set_widget_name("sy-calendar-card");
        let connected = gtk::Label::new(Some("Connected"));
        connected.add_css_class("sy-conn-ok");
        connected.set_widget_name("sy-calendar-connected");

        let head = group(TITLE, "");
        head.set_header_suffix(Some(&connected));
        let words = plain("");
        words.set_widget_name("sy-calendar-words");
        margins(&words);
        let steps = gtk::Box::new(gtk::Orientation::Vertical, 6);
        margins(&steps);
        let said = plain(STEPS);
        said.set_widget_name("sy-calendar-steps");
        steps.append(&said);
        steps.append(&link(CONSOLE, "Open Google Cloud", "sy-calendar-console"));
        let intro = gtk::Box::new(gtk::Orientation::Vertical, 0);
        intro.append(&words);
        intro.append(&steps);
        head.add(&intro);
        root.append(&head);

        let client = adw::ActionRow::new();
        client.set_use_markup(false);
        client.set_title("Client");
        client.set_subtitle_lines(1);
        client.set_widget_name("sy-calendar-client");
        let change = button("Change", "sy-calendar-change");
        client.add_suffix(&change);

        let form = adw::PreferencesGroup::new();
        form.add(&client);
        let id = adw::EntryRow::new();
        id.set_title("Client ID");
        id.set_widget_name("sy-calendar-client-id");
        let secret = adw::PasswordEntryRow::new();
        secret.set_title("Client secret");
        secret.set_widget_name("sy-calendar-client-secret");
        form.add(&id);
        form.add(&secret);
        root.append(&form);

        let form_buttons = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        form_buttons.set_halign(gtk::Align::End);
        let keep = button("Cancel", "sy-calendar-client-keep");
        let save = button("Save", "sy-calendar-client-save");
        save.add_css_class("suggested-action");
        form_buttons.append(&keep);
        form_buttons.append(&save);
        root.append(&form_buttons);

        let hint = note("", "sy-calendar-secret-hint");
        root.append(&hint);
        // Below the form, above its buttons.
        root.reorder_child_after(&hint, Some(&form));

        let unverified = note(UNVERIFIED, "sy-calendar-unverified");
        root.append(&unverified);
        let problem = plain("");
        problem.add_css_class("sy-conn-problem");
        problem.set_widget_name("sy-calendar-said");
        root.append(&problem);

        let accounts = gtk::Box::new(gtk::Orientation::Vertical, 0);
        root.append(&accounts);

        let switches = adw::PreferencesGroup::new();
        let hold = switch_of("Hold notifications during meetings", "sy-calendar-hold");
        let without_guests = switch_of("Also events without guests", "sy-calendar-without-guests");
        let focus_time = switch_of("Also focus time", "sy-calendar-focus-time");
        let before = switch_of(
            "Tell me before a meeting when agents wait",
            "sy-calendar-before",
        );
        for row in [&hold, &without_guests, &focus_time, &before] {
            switches.add(row);
        }
        root.append(&switches);

        let foot = gtk::Box::new(gtk::Orientation::Vertical, 6);
        foot.append(&note(CHECKED, "sy-calendar-checked"));
        foot.append(&note(WITHDRAW, "sy-calendar-withdraw"));
        foot.append(&link(
            PERMISSIONS,
            "myaccount.google.com/connections",
            "sy-calendar-permissions",
        ));
        let disconnect = button("Disconnect", "sy-calendar-disconnect");
        disconnect.add_css_class("destructive-action");
        disconnect.set_halign(gtk::Align::End);
        foot.append(&disconnect);
        root.append(&foot);

        let card = Rc::new(CalendarCard {
            ctx: ctx.clone(),
            parent: parent.clone().upcast(),
            root,
            connected,
            words,
            steps,
            client,
            id,
            secret,
            form,
            form_buttons,
            keep,
            save,
            disconnect,
            change,
            hint,
            paste_again: Cell::new(false),
            has_client: Cell::new(false),
            unverified,
            problem,
            accounts,
            switches,
            hold,
            without_guests,
            focus_time,
            before,
            foot,
            calendars: RefCell::default(),
            changing: Cell::new(false),
            said: RefCell::default(),
            drawing: Cell::new(false),
            last: Cell::new(0),
            listed: Cell::new(0),
        });
        card.connect();
        card
    }

    fn connect(self: &Rc<Self>) {
        // Each time the card comes on screen: Core then asks Google again.
        let ctx = self.ctx.clone();
        self.root.connect_map(move |_| {
            ctx.controller.load_settings();
            ctx.controller.load_calendar_accounts();
        });

        // A secret does not stay, shown or not, on a page that was left.
        let weak = Rc::downgrade(self);
        self.secret.connect_unmap(move |_| {
            if let Some(card) = weak.upgrade() {
                conceal(&card.secret);
                if !card.secret.text().is_empty() {
                    card.secret.set_text("");
                    card.paste_again.set(true);
                }
            }
        });
        let weak = Rc::downgrade(self);
        self.secret.connect_changed(move |_| {
            if let Some(card) = weak.upgrade() {
                card.touched();
            }
        });
        let focus = gtk::EventControllerFocus::new();
        let weak = Rc::downgrade(self);
        focus.connect_enter(move |_| {
            if let Some(card) = weak.upgrade() {
                card.touched();
            }
        });
        self.secret.add_controller(focus);

        let weak = Rc::downgrade(self);
        self.change.connect_clicked(move |_| {
            if let Some(card) = weak.upgrade() {
                card.changing.set(true);
                let known = card.client.subtitle().unwrap_or_default();
                card.id.set_text(&known);
                card.redraw();
            }
        });
        let weak = Rc::downgrade(self);
        self.keep.connect_clicked(move |_| {
            if let Some(card) = weak.upgrade() {
                card.changing.set(false);
                card.secret.set_text("");
                card.paste_again.set(false);
                *card.said.borrow_mut() = None;
                card.redraw();
            }
        });
        let weak = Rc::downgrade(self);
        self.save.connect_clicked(move |_| {
            if let Some(card) = weak.upgrade() {
                card.save_client();
            }
        });
        let weak = Rc::downgrade(self);
        self.disconnect.connect_clicked(move |_| {
            if let Some(card) = weak.upgrade() {
                card.ask_to_disconnect();
            }
        });

        type Change = fn(bool) -> CalendarChange;
        let switches: [(&adw::SwitchRow, Change); 4] = [
            (&self.hold, CalendarChange::Hold),
            (&self.without_guests, CalendarChange::WithoutGuests),
            (&self.focus_time, CalendarChange::FocusTime),
            (&self.before, CalendarChange::BeforeMeeting),
        ];
        for (row, change) in switches {
            let weak = Rc::downgrade(self);
            row.connect_active_notify(move |row| {
                if let Some(card) = weak.upgrade() {
                    card.save(change(row.is_active()));
                }
            });
        }
    }

    fn touched(&self) {
        self.paste_again.set(false);
        self.say_hint();
    }

    fn say_hint(&self) {
        let words = if self.paste_again.get() {
            Some(PASTE_AGAIN)
        } else {
            (self.has_client.get() && self.secret.text().is_empty()).then_some(REMOVES_SECRET)
        };
        self.hint.set_text(words.unwrap_or_default());
        self.hint
            .set_visible(words.is_some() && self.secret.get_visible());
        let saving = self.ctx.controller.snapshot().calendar.saving_client;
        self.save.set_sensitive(!saving && !self.paste_again.get());
        self.save
            .set_label(if saving { "Saving\u{2026}" } else { "Save" });
    }

    fn redraw(self: &Rc<Self>) {
        self.last.set(0);
        self.refresh(&self.ctx.controller.snapshot());
    }

    /// Runs a call of the controller and says on the card what it could not do.
    fn run(self: &Rc<Self>, start: impl FnOnce(Box<dyn FnOnce(RpcResult<()>) + Send>)) {
        *self.said.borrow_mut() = None;
        let card = self.clone();
        on_main(start, move |result: RpcResult<()>| {
            match result {
                Ok(()) => {}
                Err(app_core::RpcError::Disconnected) => {
                    *card.said.borrow_mut() = Some(LOST.to_string())
                }
                Err(e) => *card.said.borrow_mut() = Some(e.user_message()),
            }
            card.redraw();
        });
    }

    fn save(self: &Rc<Self>, change: CalendarChange) {
        if self.drawing.get() {
            return;
        }
        let controller = self.ctx.controller.clone();
        self.run(move |done| controller.save_calendar(change, done));
    }

    fn save_client(self: &Rc<Self>) {
        // A second press would send no secret, and Core would remove the stored one.
        let saving = self.ctx.controller.snapshot().calendar.saving_client;
        if saving || self.paste_again.get() {
            return;
        }
        let id = self.id.text().trim().to_string();
        // An empty id disconnects: that is what "Disconnect" is for.
        if id.is_empty() {
            *self.said.borrow_mut() = Some("Enter the client ID.".into());
            return self.redraw();
        }
        let secret = Secret::new(self.secret.text().trim());
        let had_secret = !secret.is_empty();
        self.secret.set_text("");
        conceal(&self.secret);
        *self.said.borrow_mut() = None;
        let controller = self.ctx.controller.clone();
        let card = self.clone();
        on_main(
            move |done| controller.set_calendar_client(id, secret, done),
            move |result: RpcResult<()>| {
                match result {
                    Ok(()) => {
                        card.changing.set(false);
                        card.id.set_text("");
                    }
                    Err(e) => {
                        card.paste_again.set(had_secret);
                        *card.said.borrow_mut() = Some(match e {
                            app_core::RpcError::Disconnected => LOST.to_string(),
                            e => e.user_message(),
                        });
                    }
                }
                card.redraw();
            },
        );
        self.redraw();
    }

    fn ask_to_disconnect(self: &Rc<Self>) {
        let dialog = adw::AlertDialog::new(
            Some("Disconnect Google Calendar?"),
            Some(&format!(
                "The client, every account and every login are removed here. To withdraw the \
                 permission at Google too, go to {PERMISSIONS}."
            )),
        );
        dialog.add_responses(&[("cancel", "Cancel"), ("disconnect", "Disconnect")]);
        dialog.set_response_appearance("disconnect", adw::ResponseAppearance::Destructive);
        dialog.set_default_response(Some("cancel"));
        dialog.set_close_response("cancel");
        let weak = Rc::downgrade(self);
        dialog.connect_response(Some("disconnect"), move |_, _| {
            let Some(card) = weak.upgrade() else { return };
            let controller = card.ctx.controller.clone();
            card.run(move |done| {
                controller.set_calendar_client(String::new(), Secret::new(""), done)
            });
        });
        dialog.present(Some(&self.parent));
    }

    fn sign_in(self: &Rc<Self>) {
        *self.said.borrow_mut() = None;
        let controller = self.ctx.controller.clone();
        let card = self.clone();
        on_main(
            move |done| controller.sign_in(done),
            move |result: RpcResult<String>| {
                match result {
                    Ok(url) => {
                        // Without a browser nothing would ever end the sign-in.
                        let failed = if !may_open(&url) {
                            Some(NOT_GOOGLES)
                        } else {
                            (!try_open_uri(&url)).then_some(NO_BROWSER)
                        };
                        if let Some(words) = failed {
                            card.ctx.controller.cancel_sign_in();
                            *card.said.borrow_mut() = Some(words.into());
                        }
                    }
                    Err(app_core::RpcError::Disconnected) => {
                        *card.said.borrow_mut() = Some(LOST.to_string())
                    }
                    Err(e) => *card.said.borrow_mut() = Some(e.user_message()),
                }
                card.redraw();
            },
        );
        self.redraw();
    }

    pub fn refresh(self: &Rc<Self>, state: &AppState) {
        let view = CalendarView::of(state);
        self.root.set_visible(view.is_some());
        let Some(view) = view else { return };
        let sig = signature(&(&view, self.changing.get(), &*self.said.borrow()));
        if sig == self.last.replace(sig) {
            return;
        }
        self.drawing.set(true);
        self.draw(&view);
        self.drawing.set(false);
    }

    fn draw(self: &Rc<Self>, view: &CalendarView) {
        let loaded = view.words.is_none();
        let client = view.client_id.as_deref();
        let has_client = client.is_some();
        let changing = has_client && self.changing.get();
        let form = loaded && (!has_client || changing);
        self.words
            .set_text(view.words.as_deref().unwrap_or_default());
        self.words.set_visible(!loaded);
        self.connected.set_text(match view.connected {
            true => "Connected",
            false => "Not connected",
        });
        self.connected.remove_css_class("sy-conn-ok");
        self.connected.remove_css_class("sy-conn-quiet");
        self.connected.add_css_class(match view.connected {
            true => "sy-conn-ok",
            false => "sy-conn-quiet",
        });
        self.steps.set_visible(loaded && !has_client);
        self.client.set_subtitle(client.unwrap_or_default());
        self.client.set_visible(has_client && !changing);
        self.id.set_visible(form);
        self.secret.set_visible(form);
        self.form.set_visible(form || has_client);
        self.form_buttons.set_visible(form);
        self.keep.set_visible(changing);
        self.unverified
            .set_visible(loaded && view.accounts.is_empty());
        let said = self.said.borrow().clone();
        let said = said.or_else(|| view.trouble.clone());
        let said = said.or_else(|| view.failed.clone());
        self.problem.set_text(said.as_deref().unwrap_or_default());
        self.problem.set_visible(said.is_some());
        self.has_client.set(has_client);
        self.change.set_sensitive(!view.saving);
        self.disconnect.set_sensitive(!view.saving);
        self.say_hint();
        self.switches.set_visible(has_client);
        self.foot.set_visible(has_client);

        let settings = &view.settings;
        self.hold.set_active(settings.hold);
        self.without_guests.set_active(settings.without_guests);
        self.focus_time.set_active(settings.focus_time);
        self.before.set_active(settings.before_minutes > 0);
        let minutes = match settings.before_minutes {
            0 => BEFORE_MINUTES,
            n => n,
        };
        self.before.set_subtitle(&format!("{minutes} min"));

        self.accounts.set_visible(has_client);
        // Rebuilt only when the list itself changed: a switch keeps the keyboard.
        let mut listed = view.accounts.clone();
        for calendar in listed.iter_mut().flat_map(|a| &mut a.calendars) {
            calendar.on = false;
        }
        let sig = signature(&(&listed, view.waiting, view.can_cancel, has_client));
        if sig != self.listed.replace(sig) {
            self.list_accounts(view);
        }
        for (account, id, switch) in self.calendars.borrow().iter() {
            let calendar = view
                .accounts
                .iter()
                .filter(|a| &a.account == account)
                .flat_map(|a| &a.calendars)
                .find(|c| &c.id == id);
            if let Some(calendar) = calendar {
                switch.set_active(calendar.on);
            }
        }
    }

    fn list_accounts(self: &Rc<Self>, view: &CalendarView) {
        clear_box(&self.accounts);
        self.calendars.borrow_mut().clear();
        let list = group("Accounts", "");
        for (at, account) in view.accounts.iter().enumerate() {
            // Only this app's own sign-in blocks: a new one replaces another app's.
            list.add(&self.account_row(at, account, view.can_cancel));
        }
        let last = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        margins(&last);
        if view.waiting {
            let words = plain("Waiting for the sign-in in your browser\u{2026}");
            words.set_widget_name("sy-calendar-waiting");
            words.set_hexpand(true);
            last.append(&words);
            if view.can_cancel {
                let cancel = button("Cancel", "sy-calendar-cancel");
                let weak = Rc::downgrade(self);
                cancel.connect_clicked(move |_| {
                    if let Some(card) = weak.upgrade() {
                        card.ctx.controller.cancel_sign_in();
                        card.redraw();
                    }
                });
                last.append(&cancel);
            }
        }
        if !view.can_cancel {
            let add = button("Add account", "sy-calendar-add");
            add.set_hexpand(true);
            add.set_halign(gtk::Align::End);
            let weak = Rc::downgrade(self);
            add.connect_clicked(move |_| {
                if let Some(card) = weak.upgrade() {
                    card.sign_in();
                }
            });
            last.append(&add);
        }
        list.add(&row_of(&last));
        self.accounts.append(&list);
    }

    fn account_row(
        self: &Rc<Self>,
        at: usize,
        account: &CalendarAccount,
        signing_in: bool,
    ) -> adw::PreferencesRow {
        let column = gtk::Box::new(gtk::Orientation::Vertical, 8);
        margins(&column);
        let line = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        let name = name_label(&account.account);
        name.add_css_class("heading");
        name.set_widget_name(&format!("sy-calendar-account-{at}"));
        let state = gtk::Label::new(Some(state_words(account.state)));
        state.set_widget_name(&format!("sy-calendar-state-{at}"));
        state.add_css_class(match account.state {
            ConnectorState::Connected => "sy-conn-ok",
            _ => "sy-conn-problem",
        });
        line.append(&name);
        line.append(&state);
        column.append(&line);
        if let Some(said) = &account.problem {
            let problem = plain(said);
            problem.add_css_class("sy-conn-problem");
            problem.set_widget_name(&format!("sy-calendar-problem-{at}"));
            column.append(&problem);
        }
        for (of, calendar) in account.calendars.iter().enumerate() {
            let line = gtk::Box::new(gtk::Orientation::Horizontal, 12);
            line.set_margin_start(12);
            let name = name_label(&calendar.name);
            let switch = gtk::Switch::new();
            switch.set_valign(gtk::Align::Center);
            switch.set_widget_name(&format!("sy-calendar-on-{at}-{of}"));
            switch.update_property(&[gtk::accessible::Property::Label(&cut(
                &calendar.name,
                LONGEST,
            ))]);
            switch.set_active(calendar.on);
            let (weak, account_of, id) = (
                Rc::downgrade(self),
                account.account.clone(),
                calendar.id.clone(),
            );
            switch.connect_active_notify(move |switch| {
                if let Some(card) = weak.upgrade() {
                    card.save(CalendarChange::Calendar {
                        account: account_of.clone(),
                        id: id.clone(),
                        on: switch.is_active(),
                    });
                }
            });
            line.append(&name);
            line.append(&switch);
            column.append(&line);
            self.calendars.borrow_mut().push((
                account.account.clone(),
                calendar.id.clone(),
                switch,
            ));
        }
        let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        buttons.set_halign(gtk::Align::End);
        let remove = button("Remove", &format!("sy-calendar-remove-{at}"));
        let (weak, of) = (Rc::downgrade(self), account.account.clone());
        remove.connect_clicked(move |_| {
            let Some(card) = weak.upgrade() else { return };
            let (controller, of) = (card.ctx.controller.clone(), of.clone());
            card.run(move |done| controller.remove_calendar_account(&of, done));
        });
        buttons.append(&remove);
        if account.state == ConnectorState::Refused {
            let again = button("Sign in", &format!("sy-calendar-signin-{at}"));
            again.add_css_class("suggested-action");
            again.set_sensitive(!signing_in);
            let weak = Rc::downgrade(self);
            again.connect_clicked(move |_| {
                if let Some(card) = weak.upgrade() {
                    card.sign_in();
                }
            });
            buttons.append(&again);
        }
        column.append(&buttons);
        row_of(&column)
    }
}
