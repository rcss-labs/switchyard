//! The connector cards and the one form that connects Jira, GitHub, Slack, 1Password and Yumdrake.
//! The words and rules are in `app_core::connectors`. Text of a service is always plain text.

use crate::ctx::Ctx;
use crate::util::*;
use adw::prelude::*;
use app_core::aws::{CHECKING, COPY_COMMAND};
use app_core::connectors::*;
use app_core::controller::ConnectHandle;
use app_core::state::{AppState, Area, Connectors};
use app_core::{RpcError, RpcResult};
use gtk::glib;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use switchyard_proto::{ConnectorState, ConnectorStatus};

/// A wrapped line of text that is never read as markup.
pub fn plain(text: &str) -> gtk::Label {
    let l = label(text);
    l.set_wrap(true);
    l.set_wrap_mode(gtk::pango::WrapMode::WordChar);
    l
}

fn shape_glyph(shape: Shape) -> (&'static str, &'static str) {
    match shape {
        Shape::Empty => ("○", "sy-conn-quiet"),
        Shape::Filled => ("●", "sy-conn-ok"),
        Shape::Warning => ("▲", "sy-conn-problem"),
    }
}

/// Saves what the card holds and answers, before Core is asked to ask the service.
type BeforeAsking = Rc<dyn Fn(Box<dyn FnOnce(RpcResult<()>)>)>;

/// The words with their commands, written in backticks, in the monospace font.
pub fn set_code(label: &gtk::Label, words: &str) {
    let (text, spans) = app_core::aws::code_spans(words);
    set_mono(label, &text, &spans);
}

pub fn set_mono(label: &gtk::Label, text: &str, spans: &[std::ops::Range<usize>]) {
    let attributes = gtk::pango::AttrList::new();
    for span in spans {
        let mut mono = gtk::pango::AttrString::new_family("monospace");
        mono.set_start_index(span.start as u32);
        mono.set_end_index(span.end as u32);
        attributes.insert(mono);
    }
    label.set_text(text);
    label.set_attributes(Some(&attributes));
}

pub const RUN: &str = "Run ";

/// "Run COMMAND", the command in the monospace font and with no line broken inside an option.
pub fn show_command(label: &gtk::Label, command: Option<&str>) {
    let text = command.map_or_else(String::new, |c| format!("{RUN}{c}"));
    let attributes = gtk::pango::AttrList::new();
    if !text.is_empty() {
        let mut mono = gtk::pango::AttrString::new_family("monospace");
        mono.set_start_index(RUN.len() as u32);
        mono.set_end_index(text.len() as u32);
        attributes.insert(mono);
    }
    for word in text.split(' ').filter(|w| w.starts_with('-')) {
        let start = word.as_ptr() as usize - text.as_ptr() as usize;
        let mut whole = gtk::pango::AttrInt::new_allow_breaks(false);
        whole.set_start_index(start as u32);
        whole.set_end_index((start + word.len()) as u32);
        attributes.insert(whole);
    }
    label.set_text(&text);
    label.set_attributes(Some(&attributes));
}

/// The state of one connector with what can be done about it: the first row of its card.
pub struct CardView {
    ctx: Rc<Ctx>,
    service: Service,
    pub row: adw::PreferencesRow,
    glyph: gtk::Label,
    words: gtk::Label,
    note: gtk::Label,
    info: gtk::Label,
    cli_missing: gtk::Box,
    buttons: gtk::Box,
    parent: gtk::Widget,
    checking: Cell<bool>,
    /// AWS has no form: its "Connect" runs from the card, which says what came of it.
    connecting: RefCell<Option<ConnectHandle>>,
    failed: gtk::Label,
    /// What a refused connect says to run, with the button that copies it.
    to_run: gtk::Box,
    to_run_line: gtk::Label,
    command: Rc<RefCell<Option<String>>>,
    /// Commands the card says elsewhere.
    said_commands: RefCell<Vec<String>>,
    before_asking: RefCell<Option<BeforeAsking>>,
    /// The message is of a save that failed, which a later save can put right.
    failed_to_save: Cell<bool>,
    /// AWS without a profile has nothing to connect.
    no_connect: Cell<bool>,
    last: Cell<u64>,
}

impl CardView {
    pub fn new(ctx: &Rc<Ctx>, parent: &impl IsA<gtk::Widget>, service: Service) -> Rc<CardView> {
        let name = service.name();
        let column = gtk::Box::new(gtk::Orientation::Vertical, 6);
        column.set_margin_top(10);
        column.set_margin_bottom(10);
        column.set_margin_start(12);
        column.set_margin_end(12);
        let line = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let glyph = gtk::Label::new(None);
        glyph.set_valign(gtk::Align::Start);
        let words = plain("Loading...");
        words.set_hexpand(true);
        words.set_widget_name(&format!("sy-conn-words-{name}"));
        line.append(&glyph);
        line.append(&words);
        let note = plain("");
        note.add_css_class("sy-conn-problem");
        note.set_visible(false);
        let info = plain("");
        info.add_css_class("dim-label");
        info.set_widget_name(&format!("sy-conn-info-{name}"));
        info.set_visible(false);
        let failed = plain("");
        failed.add_css_class("sy-conn-problem");
        failed.set_widget_name(&format!("sy-conn-failed-{name}"));
        failed.set_visible(false);
        let command = Rc::<RefCell<Option<String>>>::default();
        let to_run = gtk::Box::new(gtk::Orientation::Vertical, 4);
        let to_run_line = plain("");
        to_run_line.set_widget_name(&format!("sy-conn-command-{name}"));
        let copy = gtk::Button::with_label(COPY_COMMAND);
        copy.set_halign(gtk::Align::Start);
        copy.set_widget_name(&format!("sy-conn-copy-{name}"));
        let (toasts, said) = (ctx.clone(), command.clone());
        copy.connect_clicked(move |button| {
            if let Some(command) = said.borrow().as_ref() {
                button.clipboard().set_text(command);
                toasts.toast("Command copied");
            }
        });
        to_run.append(&to_run_line);
        to_run.append(&copy);
        to_run.set_visible(false);
        let cli_missing = gtk::Box::new(gtk::Orientation::Vertical, 2);
        let missing = plain(CLI_MISSING);
        missing.set_widget_name(&format!("sy-conn-cli-{name}"));
        missing.add_css_class("sy-conn-problem");
        let releases = gtk::LinkButton::with_label(YUMDRAKE_RELEASES, CLI_RELEASES);
        releases.set_widget_name("sy-conn-releases");
        releases.set_halign(gtk::Align::Start);
        releases.add_css_class("sy-link");
        cli_missing.append(&missing);
        cli_missing.append(&releases);
        cli_missing.set_visible(false);
        let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        buttons.set_halign(gtk::Align::End);
        column.append(&line);
        column.append(&note);
        column.append(&info);
        column.append(&failed);
        column.append(&to_run);
        // It goes where the refusal above it goes.
        let hidden = to_run.clone();
        failed.connect_visible_notify(move |failed| {
            if !failed.is_visible() {
                hidden.set_visible(false);
            }
        });
        column.append(&cli_missing);
        column.append(&buttons);
        let row = adw::PreferencesRow::new();
        row.set_activatable(false);
        row.set_focusable(false);
        row.set_child(Some(&column));
        Rc::new(CardView {
            ctx: ctx.clone(),
            service,
            row,
            glyph,
            words,
            note,
            info,
            cli_missing,
            buttons,
            parent: parent.clone().upcast(),
            checking: Cell::new(false),
            connecting: RefCell::default(),
            failed,
            to_run,
            to_run_line,
            command,
            said_commands: RefCell::default(),
            before_asking: RefCell::default(),
            failed_to_save: Cell::new(false),
            no_connect: Cell::new(false),
            last: Cell::new(0),
        })
    }

    fn say(&self, shape: Shape, words: &str, note: Option<&str>) {
        let (glyph, css) = shape_glyph(shape);
        self.glyph.set_text(glyph);
        self.glyph.set_css_classes(&[css]);
        set_code(&self.words, words);
        set_code(&self.note, note.unwrap_or_default());
        self.note.set_visible(note.is_some());
        self.info.set_visible(false);
        self.cli_missing.set_visible(false);
    }

    pub fn refresh(self: &Rc<Self>, state: &AppState) {
        let status = status_of(state, self.service);
        let error = state.load_errors.get(&Area::Connectors);
        let sig = crate::ctx::signature(&(
            &status,
            state.connect_supported,
            state.connectors == Connectors::Unsupported,
            error,
            self.checking.get(),
            self.connecting.borrow().is_some(),
            self.no_connect.get(),
        ));
        if sig == self.last.replace(sig) {
            return;
        }
        clear_box(&self.buttons);
        if let Some(error) = error {
            let words = format!("Could not read the connector list: {error}");
            self.say(Shape::Warning, &words, None);
            return;
        }
        if state.connectors == Connectors::Unsupported {
            self.say(Shape::Empty, "This version of Switchyard Core cannot store connector tokens yet. Update Core to enter them here.", None);
            return;
        }
        let Some(status) = status else {
            self.say(Shape::Empty, "Loading...", None);
            return;
        };
        let now = chrono::Local::now();
        let card = card(self.service, &status, state.connect_supported, &now);
        self.say(card.shape, &card.words, card.note.as_deref());
        if status.is_set && status.state == ConnectorState::Connected {
            self.failed.set_visible(false);
        }
        self.info.set_text(card.info.as_deref().unwrap_or_default());
        self.info.set_visible(card.info.is_some());
        self.cli_missing.set_visible(card.cli_missing);
        let aws = self.service == Service::Aws;
        if aws && self.checking.get() {
            self.words.set_text(CHECKING);
        }
        if self.connecting.borrow().is_some() {
            self.words.set_text(CHECKING);
            let cancel = gtk::Button::with_label("Cancel");
            cancel.set_widget_name(&format!("sy-conn-cancel-{}", self.service.name()));
            let weak = Rc::downgrade(self);
            cancel.connect_clicked(move |_| {
                if let Some(card) = weak.upgrade() {
                    if let Some(handle) = card.connecting.take() {
                        handle.cancel();
                    }
                    card.redraw();
                }
            });
            self.buttons.append(&cancel);
            return;
        }
        for action in card.actions {
            if action == Action::Connect && self.no_connect.get() {
                continue;
            }
            let checking =
                self.checking.get() && matches!(action, Action::CheckAgain | Action::CheckNow);
            let button = gtk::Button::with_label(if checking {
                "Checking…"
            } else if action == Action::Connect && self.service == Service::Aws {
                // No dialog follows, so no dots.
                "Connect"
            } else {
                action.title()
            });
            button.set_sensitive(!checking);
            let what = match action {
                Action::Connect => "connect",
                Action::Edit => "edit",
                Action::Disconnect => "disconnect",
                Action::ReplaceToken => "replace",
                Action::CheckAgain | Action::CheckNow => "check",
            };
            button.set_widget_name(&format!("sy-conn-{what}-{}", self.service.name()));
            if self.service.is_yumdrake() {
                let spoken = action_name(action, self.service);
                button.update_property(&[gtk::accessible::Property::Label(&spoken)]);
            }
            if matches!(action, Action::Connect | Action::ReplaceToken) {
                button.add_css_class("suggested-action");
            }
            let weak = Rc::downgrade(self);
            button.connect_clicked(move |_| {
                let Some(card) = weak.upgrade() else {
                    return;
                };
                match action {
                    Action::Connect if card.service == Service::Aws => {
                        card.after_saving(CardView::connect_aws)
                    }
                    Action::Connect | Action::Edit | Action::ReplaceToken => {
                        open_form(&card.ctx, &card.parent, card.service)
                    }
                    Action::Disconnect => card.confirm_disconnect(),
                    Action::CheckAgain | Action::CheckNow => card.after_saving(CardView::check),
                }
            });
            self.buttons.append(&button);
        }
    }

    pub fn service(&self) -> Service {
        self.service
    }

    /// Gives the keyboard to the card, which also scrolls it into view.
    pub fn focus(&self) {
        if let Some(button) = self.buttons.first_child() {
            button.grab_focus();
        }
    }

    pub fn set_no_connect(&self, none: bool) {
        self.no_connect.set(none);
    }

    /// What a save could not do is done now.
    pub fn clear_save_failure(&self) {
        if self.failed_to_save.replace(false) {
            self.failed.set_visible(false);
        }
    }

    pub fn set_before_asking(&self, save: impl Fn(Box<dyn FnOnce(RpcResult<()>)>) + 'static) {
        *self.before_asking.borrow_mut() = Some(Rc::new(save));
    }

    /// Under the refusal, unless the card says the command already.
    fn show_to_run(&self) {
        let command = self.command.borrow();
        let said = |c: &String| self.said_commands.borrow().contains(c);
        let command = command.as_ref().filter(|c| !said(c));
        show_command(&self.to_run_line, command.map(String::as_str));
        self.to_run
            .set_visible(self.failed.get_visible() && command.is_some());
    }

    pub fn set_said_commands(&self, commands: Vec<String>) {
        *self.said_commands.borrow_mut() = commands;
        self.show_to_run();
    }

    /// Runs `then` once what the card holds is saved; when it cannot be, the card says why.
    fn after_saving(self: &Rc<Self>, then: fn(&Rc<Self>)) {
        self.failed.set_visible(false);
        self.failed_to_save.set(false);
        self.command.take();
        let Some(save) = self.before_asking.borrow().clone() else {
            return then(self);
        };
        self.buttons.set_sensitive(false);
        let card = self.clone();
        save(Box::new(move |result| {
            card.buttons.set_sensitive(true);
            match result {
                Ok(()) => then(&card),
                Err(error) => {
                    set_code(&card.failed, &error.user_message());
                    card.failed.set_visible(true);
                    card.failed_to_save.set(true);
                }
            }
        }));
    }

    fn redraw(self: &Rc<Self>) {
        self.refresh(&self.ctx.controller.snapshot());
    }

    /// `connectors.connect` without a token: Core asks AWS with the owner's SSO profiles.
    fn connect_aws(self: &Rc<Self>) {
        self.failed.set_visible(false);
        let request = ConnectRequest {
            service: self.service,
            token: None,
            site: None,
            email: None,
            unchecked: false,
        };
        let (tx, rx) = async_channel::bounded::<RpcResult<()>>(1);
        let handle = self.ctx.controller.connect(request, move |result| {
            let _ = tx.send_blocking(result);
        });
        *self.connecting.borrow_mut() = Some(handle);
        self.redraw();
        let weak = Rc::downgrade(self);
        // A cancelled check drops the sender, which ends this without an answer.
        glib::spawn_future_local(async move {
            let Ok(result) = rx.recv().await else {
                return;
            };
            let Some(card) = weak.upgrade() else {
                return;
            };
            card.connecting.take();
            *card.command.borrow_mut() = match &result {
                Err(RpcError::RefusedCommand { command, .. }) => Some(command.clone()),
                _ => None,
            };
            if let Some(command) = card.command.borrow().as_ref() {
                let spoken = format!("{COPY_COMMAND}: {command}");
                if let Some(copy) = card.to_run.last_child() {
                    copy.update_property(&[gtk::accessible::Property::Label(&spoken)]);
                }
            }
            if let Err(error) = result {
                set_code(&card.failed, &format!("▲ {}", error.user_message()));
                card.failed.set_visible(true);
                // The profiles say which login it is about, and what to run.
                card.ctx.controller.load_aws();
            }
            card.show_to_run();
            card.redraw();
        });
    }

    fn check(self: &Rc<Self>) {
        self.checking.set(true);
        self.refresh(&self.ctx.controller.snapshot());
        let (service, controller) = (self.service, self.ctx.controller.clone());
        let card = self.clone();
        crate::ctx::on_main(
            move |done| controller.check_connector(service, done),
            move |result: RpcResult<()>| {
                card.checking.set(false);
                card.ctx.handle(result, |_| {});
                card.refresh(&card.ctx.controller.snapshot());
            },
        );
    }

    fn confirm_disconnect(&self) {
        let dialog = adw::AlertDialog::new(
            Some(&disconnect_title(self.service)),
            Some(&disconnect_message(self.service)),
        );
        dialog.add_responses(&[("cancel", "Cancel"), ("disconnect", "Disconnect")]);
        dialog.set_response_appearance("disconnect", adw::ResponseAppearance::Destructive);
        dialog.set_default_response(Some("cancel"));
        dialog.set_close_response("cancel");
        let (ctx, service) = (self.ctx.clone(), self.service);
        dialog.connect_response(Some("disconnect"), move |_, _| {
            let (ctx, controller) = (ctx.clone(), ctx.controller.clone());
            crate::ctx::on_main(
                move |done| controller.disconnect_connector(service, done),
                move |result: RpcResult<()>| ctx.handle(result, |_| {}),
            );
        });
        dialog.present(Some(&self.parent));
    }
}

fn status_of(state: &AppState, service: Service) -> Option<ConnectorStatus> {
    match &state.connectors {
        Connectors::Loaded(list) => list.iter().find(|c| c.name == service.name()).cloned(),
        _ => None,
    }
}

/// A field with a border and a focus ring.
pub fn field_entry() -> gtk::Entry {
    let entry = gtk::Entry::new();
    entry.add_css_class("sy-field");
    entry.set_hexpand(true);
    entry
}

/// A label above an input of the full width; what belongs to it is appended below.
pub fn field_box(title: &str, input: &impl IsA<gtk::Widget>) -> gtk::Box {
    let column = gtk::Box::new(gtk::Orientation::Vertical, 4);
    let heading = plain(title);
    heading.add_css_class("heading");
    column.append(&heading);
    column.append(input);
    column
}

/// The Show button of a hidden value. A click leaves the keyboard where it is, so that the text of
/// the field is not selected.
pub fn show_button(entry: &gtk::Entry) -> gtk::Button {
    entry.set_visibility(false);
    entry.set_input_purpose(gtk::InputPurpose::Password);
    let show = gtk::Button::with_label("Show");
    show.set_focus_on_click(false);
    show.set_valign(gtk::Align::Start);
    show.set_sensitive(!entry.text().is_empty());
    let weak = show.downgrade();
    entry.connect_changed(move |entry| {
        if let Some(show) = weak.upgrade() {
            show.set_sensitive(!entry.text().is_empty());
        }
    });
    show
}

struct FieldView {
    field: Field,
    entry: gtk::Entry,
    error: gtk::Label,
    /// Of a Yumdrake token: the page of the server where it is made.
    cli_link: Option<gtk::LinkButton>,
    /// What a token field may be left at.
    hint: Option<gtk::Label>,
}

struct FormView {
    ctx: Rc<Ctx>,
    state: RefCell<FormState>,
    handle: RefCell<Option<ConnectHandle>>,
    dialog: adw::Dialog,
    content: gtk::Box,
    fields: Vec<FieldView>,
    submit: gtk::Button,
    unchecked: gtk::Button,
    error: gtk::Label,
}

impl FormView {
    fn field(&self, field: Field) -> Option<&FieldView> {
        self.fields.iter().find(|f| f.field == field)
    }

    fn read(&self) {
        let mut state = self.state.borrow_mut();
        for view in &self.fields {
            let text = view.entry.text().to_string();
            match view.field {
                Field::Site => state.form.site = text,
                Field::Email => state.form.email = text,
                Field::Token => state.form.token = text,
                Field::AgentsToken => state.form.agents_token = text,
            }
        }
    }

    fn render(&self) {
        // Copied out: a widget that changes can call back here (the field that loses the keyboard
        // cuts its address), which must find the state free.
        let (failure, checking, offers, can_submit, title, cli_page) = {
            let state = self.state.borrow();
            (
                state.failure.clone(),
                state.checking,
                state.offers_unchecked(),
                state.form.can_submit(),
                state.form.submit_title(),
                cli_page(&state.form.site),
            )
        };
        for view in &self.fields {
            if let Some(label) = &view.hint {
                let hint = self.state.borrow().form.hint(view.field);
                label.set_text(hint.unwrap_or_default());
                label.set_visible(hint.is_some());
            }
            if let Some(link) = &view.cli_link {
                link.set_uri(cli_page.as_deref().unwrap_or_default());
                link.set_visible(cli_page.is_some());
            }
            let message = match &failure {
                Some(Failure::Field(field, message)) if *field == view.field => Some(message),
                _ => None,
            };
            view.error
                .set_text(message.map(String::as_str).unwrap_or_default());
            view.error.set_visible(message.is_some());
            if message.is_some() {
                view.entry.add_css_class("sy-bad");
            } else {
                view.entry.remove_css_class("sy-bad");
            }
        }
        let general = match &failure {
            Some(Failure::Unreachable(m) | Failure::Other(m)) => Some(m.as_str()),
            _ => None,
        };
        self.error.set_text(general.unwrap_or_default());
        self.error.set_visible(general.is_some());
        self.unchecked.set_visible(offers);
        self.unchecked.set_sensitive(!checking);
        self.submit.set_sensitive(!checking && can_submit);
        if checking {
            let busy = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            let spinner = gtk::Spinner::new();
            spinner.set_spinning(true);
            busy.append(&spinner);
            busy.append(&gtk::Label::new(Some("Checking…")));
            self.submit.set_child(Some(&busy));
        } else {
            self.submit.set_label(title);
        }
        // Last: it moves the keyboard, and what follows from that renders again.
        self.content.set_sensitive(!checking);
    }

    fn changed(&self) {
        self.read();
        self.state.borrow_mut().edited();
        self.render();
    }

    fn send(self: &Rc<Self>, unchecked: bool) {
        // Cut before it is sent, also when the keyboard is still in the field: a change to it
        // later would take away what the answer offers.
        let service = self.state.borrow().form.service;
        if let Some(site) = self.field(Field::Site) {
            let host = cleaned_site(service, &site.entry.text());
            if host != site.entry.text() {
                site.entry.set_text(&host);
            }
        }
        self.read();
        let request = self.state.borrow_mut().begin(unchecked);
        // Without one the form may have something to say: a server that is no address.
        self.render();
        if let Some(request) = request {
            self.run(request);
        }
    }

    fn run(self: &Rc<Self>, request: ConnectRequest) {
        let (tx, rx) = async_channel::bounded::<RpcResult<()>>(1);
        let handle = self.ctx.controller.connect(request, move |result| {
            let _ = tx.send_blocking(result);
        });
        *self.handle.borrow_mut() = Some(handle);
        let weak = Rc::downgrade(self);
        // A cancelled check drops the sender, which ends this without an answer.
        glib::spawn_future_local(async move {
            let Ok(result) = rx.recv().await else {
                return;
            };
            if let Some(form) = weak.upgrade() {
                form.answered(result);
            }
        });
    }

    fn answered(self: &Rc<Self>, result: RpcResult<()>) {
        self.handle.borrow_mut().take();
        if let Err(error) = result {
            let token = self.state.borrow().form.token.clone();
            self.state.borrow_mut().failed(&error, &token);
        } else {
            // The Yumdrake form has a second login to send.
            let next = self.state.borrow_mut().succeeded();
            if let Some(request) = next {
                return self.run(request);
            }
            if self.state.borrow().failure.is_none() {
                self.dialog.close();
                return;
            }
        }
        self.render();
        let refused = match &self.state.borrow().failure {
            Some(Failure::Field(field, _)) => Some(*field),
            _ => None,
        };
        if let Some(view) = refused.and_then(|f| self.field(f)) {
            view.entry.grab_focus();
            view.entry.select_region(0, -1);
        }
    }

    /// The dialog is gone: the check is dropped and nothing typed is kept.
    fn closed(&self) {
        if let Some(handle) = self.handle.borrow_mut().take() {
            handle.cancel();
        }
        self.state.borrow_mut().close();
        for view in &self.fields {
            if matches!(view.field, Field::Token | Field::AgentsToken) {
                view.entry.set_text("");
            }
        }
    }
}

/// What the Site field holds once it is left or sent.
fn cleaned_site(service: Service, typed: &str) -> String {
    if service.is_yumdrake() {
        // What is no address stays, for Core to say why.
        clean_server(typed).unwrap_or_else(|| typed.to_string())
    } else {
        clean_site(typed)
    }
}

/// The one form of all services. Both Yumdrake cards open the same one.
pub fn open_form(ctx: &Rc<Ctx>, parent: &impl IsA<gtk::Widget>, service: Service) {
    let snapshot = ctx.controller.snapshot();
    let status = status_of(&snapshot, service);
    let saved = |service| status_of(&snapshot, service).is_some_and(|s| s.is_set);
    let yumdrake = service.is_yumdrake();
    let mode = form_mode(status.as_ref());
    let mut form = Form::new(
        if yumdrake { Service::Yumdrake } else { service },
        mode,
        saved(if yumdrake { Service::Yumdrake } else { service }),
        snapshot.connect_supported,
    );
    if let (Service::Jira, Some(settings)) = (service, &snapshot.settings) {
        form.site = clean_site(&settings.jira_base_url);
        form.email = settings.jira_email.clone();
    }
    if yumdrake {
        form.has_saved_agents = saved(Service::YumdrakeAgents);
        let refused = |service| {
            status_of(&snapshot, service).is_some_and(|s| s.state == ConnectorState::Refused)
        };
        form.token_refused = refused(Service::Yumdrake);
        form.agents_refused = refused(Service::YumdrakeAgents);
        let stale = |service| status_of(&snapshot, service).is_some_and(|s| needs_token(&s));
        form.token_stale = stale(Service::Yumdrake);
        form.agents_stale = stale(Service::YumdrakeAgents);
        if let Some(settings) = &snapshot.settings {
            form.site = settings.yumdrake_url.clone();
            form.saved_site = settings.yumdrake_url.clone();
        }
        if mode != Mode::Edit {
            form.wanted = Some(service.field_of("token"));
        }
    }

    let content = gtk::Box::new(gtk::Orientation::Vertical, 16);
    let mut fields = vec![];
    for &field in form.service.fields() {
        let entry = field_entry();
        entry.set_activates_default(true);
        let (title, name, text) = match field {
            Field::Site if yumdrake => ("Server", "site", form.site.as_str()),
            Field::Site => ("Site", "site", form.site.as_str()),
            Field::Email => ("Email", "email", form.email.as_str()),
            Field::Token if yumdrake => ("Your token", "token", ""),
            Field::Token => ("Token", "token", ""),
            Field::AgentsToken => ("Agents' token", "agents-token", ""),
        };
        entry.set_widget_name(&format!("sy-field-{name}"));
        entry.set_text(text);
        if field == Field::Site {
            entry.set_placeholder_text(Some(if yumdrake {
                "https://yumdrake.example.com"
            } else {
                "team.atlassian.net"
            }));
        }
        let secret = matches!(field, Field::Token | Field::AgentsToken);
        let column = if secret {
            let line = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            let show = show_button(&entry);
            show.set_widget_name(match field {
                Field::AgentsToken => "sy-field-show-agents",
                _ => "sy-field-show",
            });
            let shown = entry.downgrade();
            show.connect_clicked(move |button| {
                if let Some(entry) = shown.upgrade() {
                    let visible = !entry.property::<bool>("visibility");
                    entry.set_visibility(visible);
                    button.set_label(if visible { "Hide" } else { "Show" });
                }
            });
            line.append(&entry);
            line.append(&show);
            field_box(title, &line)
        } else {
            field_box(title, &entry)
        };
        let error = plain("");
        error.add_css_class("sy-conn-problem");
        error.set_widget_name(&format!("sy-error-{name}"));
        error.set_visible(false);
        column.append(&error);
        let mut cli_link = None;
        let mut hint_label = None;
        if secret {
            // Whose token it is: the form of Yumdrake has one for each of its two logins.
            let login = match field {
                Field::AgentsToken => Service::YumdrakeAgents,
                _ => form.service,
            };
            // Filled by `render`: it follows the server that is typed.
            let hint = plain("");
            hint.add_css_class("dim-label");
            hint.set_widget_name(&format!("sy-hint-{name}"));
            column.append(&hint);
            hint_label = Some(hint);
            // Where the token is made, and what it needs, right under the field.
            let link = gtk::LinkButton::with_label(&login.token_page(), login.token_page_title());
            link.set_halign(gtk::Align::Start);
            link.add_css_class("sy-link");
            column.append(&link);
            if yumdrake {
                link.set_widget_name(&format!("sy-link-{}", login.name()));
                cli_link = Some(link);
            }
            let help = plain(login.permissions());
            help.add_css_class("dim-label");
            column.append(&help);
        }
        content.append(&column);
        fields.push(FieldView {
            field,
            entry,
            error,
            cli_link,
            hint: hint_label,
        });
    }

    let height = match (service, form.hint(Field::Token)) {
        _ if yumdrake => 640,
        (Service::Jira, None) => 530,
        (Service::Jira, Some(_)) => 560,
        _ => 360,
    };
    let dialog = form_dialog(&form.title(), form.submit_title(), &content, 520, height);
    dialog.error.set_widget_name("sy-error-form");
    // The offer comes after the error it follows from.
    let unchecked = gtk::Button::with_label("Save without checking");
    unchecked.set_widget_name("sy-connect-unchecked");
    unchecked.set_halign(gtk::Align::Start);
    unchecked.set_visible(false);
    if let Some(column) = dialog.error.parent().and_downcast::<gtk::Box>() {
        column.append(&unchecked);
    }
    dialog.primary.set_widget_name("sy-connect-submit");
    dialog.cancel.set_widget_name("sy-connect-cancel");

    let first = form.first_empty_field();
    let view = Rc::new(FormView {
        ctx: ctx.clone(),
        state: RefCell::new(FormState::new(form)),
        handle: RefCell::new(None),
        dialog: dialog.dialog.clone(),
        content,
        fields,
        submit: dialog.primary.clone(),
        unchecked,
        error: dialog.error.clone(),
    });
    for field in &view.fields {
        let weak = Rc::downgrade(&view);
        let last = RefCell::new(field.entry.text().to_string());
        let kind = field.field;
        let service = view.state.borrow().form.service;
        field.entry.connect_changed(move |entry| {
            let text = entry.text().to_string();
            let old = last.replace(text.clone());
            let cleaned = match kind {
                Field::Site if service.is_yumdrake() => server_after_paste(&old, &text),
                Field::Site => site_after_paste(&old, &text),
                Field::Email | Field::Token | Field::AgentsToken => {
                    Some(clean_token(&text)).filter(|c| *c != text)
                }
            };
            if let Some(cleaned) = cleaned {
                // Not from inside the change itself, which GTK does not take.
                let entry = entry.downgrade();
                glib::idle_add_local_once(move || {
                    if let Some(entry) = entry.upgrade() {
                        entry.set_text(&cleaned);
                        entry.set_position(-1);
                    }
                });
            }
            if let Some(form) = weak.upgrade() {
                form.changed();
            }
        });
        if kind == Field::Site {
            // A typed address is cut when the field is left.
            let leave = gtk::EventControllerFocus::new();
            let entry = field.entry.downgrade();
            leave.connect_leave(move |_| {
                if let Some(entry) = entry.upgrade() {
                    let host = cleaned_site(service, &entry.text());
                    if host != entry.text() {
                        entry.set_text(&host);
                    }
                }
            });
            field.entry.add_controller(leave);
        }
    }
    // The dialog's button owns the form; the other widgets hold it weakly.
    let held = RefCell::new(Some(view.clone()));
    let weak = Rc::downgrade(&view);
    dialog.primary.connect_clicked(move |_| {
        if let Some(form) = weak.upgrade() {
            form.send(false);
        }
    });
    let weak = Rc::downgrade(&view);
    view.unchecked.connect_clicked(move |_| {
        if let Some(form) = weak.upgrade() {
            form.send(true);
        }
    });
    view.dialog.connect_closed(move |_| {
        if let Some(form) = held.borrow_mut().take() {
            form.closed();
        }
    });
    view.render();
    view.dialog.present(Some(parent));
    if let Some(field) = first.and_then(|f| view.field(f)) {
        field.entry.grab_focus();
    }
}

/// The "Test" button of Jira's query, and the row that says what it found.
pub fn jql_test(ctx: &Rc<Ctx>, row: &adw::EntryRow) -> (gtk::Button, adw::PreferencesRow) {
    let button = gtk::Button::with_label("Test");
    button.set_valign(gtk::Align::Center);
    button.set_widget_name("sy-jql-test");
    let found = plain("");
    found.set_widget_name("sy-jql-result");
    found.set_margin_top(8);
    found.set_margin_bottom(8);
    found.set_margin_start(12);
    found.set_margin_end(12);
    let result = adw::PreferencesRow::new();
    result.set_activatable(false);
    result.set_child(Some(&found));
    result.set_visible(false);
    let test = Rc::new(RefCell::new(JqlTest::default()));
    let (asked, shown, idle) = (test.clone(), result.clone(), button.clone());
    row.connect_changed(move |_| {
        asked.borrow_mut().edited();
        idle.set_label("Test");
        shown.set_visible(false);
    });
    let (ctx, row, shown) = (ctx.clone(), row.downgrade(), result.clone());
    button.connect_clicked(move |button| {
        let Some(row) = row.upgrade() else {
            return;
        };
        let ticket = test.borrow_mut().start();
        shown.set_visible(false);
        button.set_label("Testing…");
        let jql = query_or_default(&row.text());
        let controller = ctx.controller.clone();
        let (test, shown, found, button) =
            (test.clone(), shown.clone(), found.clone(), button.clone());
        crate::ctx::on_main(
            move |done| controller.test_query(&jql, done),
            move |result: RpcResult<u64>| {
                if !test.borrow_mut().accepts(ticket) {
                    return;
                }
                button.set_label("Test");
                let (text, css) = match result {
                    Ok(count) => (ticket_count(count), "sy-conn-ok"),
                    Err(e) => (e.user_message(), "sy-conn-problem"),
                };
                found.set_text(&text);
                found.set_css_classes(&[css]);
                shown.set_visible(true);
            },
        );
    });
    (button, result)
}
