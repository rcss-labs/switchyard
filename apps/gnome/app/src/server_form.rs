//! The form of a server, for a new one and for "Edit". What is sent and when the password goes
//! along are in `app_core::servers`. The password is in its field until it is sent, and nowhere
//! else in the app.

use crate::ctx::on_main;
use crate::insight_ui::text;
use crate::servers_tab::ServersTab;
use crate::util::scrolled;
use adw::prelude::*;
use app_core::copies::visible;
use app_core::servers::{self, Draft, Field};
use app_core::{RpcError, RpcResult, Secret};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use switchyard_proto::*;

/// A title, its control, what helps, and what is wrong with it.
struct Block {
    root: gtk::Box,
    title: gtk::Label,
    help: gtk::Label,
    error: gtk::Label,
}

impl Block {
    fn new(field: Field, title: &str, control: &impl IsA<gtk::Widget>) -> Block {
        let name = format!("sy-server-form-{}", field.word());
        let root = gtk::Box::new(gtk::Orientation::Vertical, 4);
        let heading = text(title, "caption-heading");
        heading.set_widget_name(&format!("{name}-title"));
        let help = text("", "sy-conn-quiet caption");
        help.set_widget_name(&format!("{name}-help"));
        help.set_visible(false);
        let error = text("", "sy-conn-problem caption");
        error.set_widget_name(&format!("sy-server-form-error-{}", field.word()));
        error.set_visible(false);
        root.append(&heading);
        root.append(control);
        root.append(&help);
        root.append(&error);
        Block {
            root,
            title: heading,
            help,
            error,
        }
    }

    fn help(&self, words: &str) {
        self.help.set_text(words);
        self.help.set_visible(!words.is_empty());
    }

    fn wrong(&self, words: Option<&str>) {
        self.error.set_text(&visible(words.unwrap_or_default()));
        self.error.set_visible(words.is_some());
    }
}

fn entry(field: Field, label: &str) -> gtk::Entry {
    let entry = gtk::Entry::new();
    entry.set_widget_name(&format!("sy-server-form-{}", field.word()));
    entry.set_width_chars(1);
    entry.set_hexpand(true);
    entry.set_activates_default(true);
    entry.update_property(&[gtk::accessible::Property::Label(label)]);
    entry
}

fn button(label: &str, name: &str) -> gtk::Button {
    let button = gtk::Button::with_label(label);
    button.set_widget_name(&format!("sy-server-form-{name}"));
    button.set_valign(gtk::Align::Center);
    button
}

struct Form {
    tab: Rc<ServersTab>,
    session: String,
    computer: String,
    store: String,
    elsewhere: bool,
    usable: bool,
    /// The protocols of the dropdown, as their words on the wire.
    protocols: Vec<String>,
    /// What the form holds beside its fields.
    draft: RefCell<Draft>,
    /// The form is closed: a late answer to its save is dropped.
    gone: Cell<bool>,
    /// Set while the form is drawn, so that its own changes are not taken for the owner's.
    drawing: Cell<bool>,
    dialog: adw::Dialog,
    name: gtk::Entry,
    protocol: gtk::DropDown,
    address: gtk::Entry,
    port: gtk::Entry,
    user: gtk::Entry,
    auths: Vec<(&'static str, gtk::ToggleButton)>,
    key_file: gtk::Entry,
    choose: gtk::Button,
    secret: gtk::PasswordEntry,
    saved: gtk::Label,
    saved_line: gtk::Box,
    replace: gtk::Button,
    forget: gtk::Button,
    keep: gtk::Button,
    own: gtk::Label,
    blocks: Vec<(Field, Block)>,
    error: gtk::Label,
    save: gtk::Button,
}

/// Opens the form over the panel: `server` is the one to change, none for a new one.
pub fn present(tab: &Rc<ServersTab>, session: &str, list: &Servers, server: Option<&Server>) {
    let draft = server.map_or_else(Draft::new, Draft::of);
    let mut protocols = servers::offered_protocols(list);
    let mut draft = draft;
    // An agent cannot work with a desktop: no saved connection is one.
    if session == SAVED_OWNER {
        protocols.retain(|p| p != PROTOCOL_RDP);
    }
    if let (None, Some(first)) = (server, protocols.first()) {
        draft.set_protocol(first);
    }
    // A server keeps its own word, also one that is not offered.
    if server.is_some() && !protocols.contains(&draft.protocol) {
        protocols.push(draft.protocol.clone());
    }

    let name = entry(Field::Name, "Name");
    let words: Vec<String> = protocols
        .iter()
        .map(|p| servers::protocol_word(p))
        .collect();
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    let protocol = gtk::DropDown::from_strings(&words);
    protocol.set_widget_name("sy-server-form-protocol");
    protocol.update_property(&[gtk::accessible::Property::Label("Protocol")]);
    let address = entry(Field::Address, "Address");
    let port = entry(Field::Port, "Port");
    port.set_input_purpose(gtk::InputPurpose::Digits);
    let user = entry(Field::User, "User name");

    let radios = gtk::Box::new(gtk::Orientation::Vertical, 4);
    // Segments, as `util::segmented` draws them.
    let segments = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    segments.add_css_class("linked");
    segments.set_halign(gtk::Align::Start);
    radios.append(&segments);
    let mut auths: Vec<(&str, gtk::ToggleButton)> = vec![];
    for (word, label) in servers::auths(PROTOCOL_SSH) {
        let radio = gtk::ToggleButton::with_label(label);
        radio.set_widget_name(&format!("sy-server-form-auth-{word}"));
        radio.set_group(auths.first().map(|first| &first.1));
        segments.append(&radio);
        auths.push((word, radio));
    }
    let own = text("", "sy-conn-quiet caption");
    own.set_widget_name("sy-server-form-own-note");
    radios.append(&own);

    let file_line = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    let key_file = entry(Field::KeyFile, "Key file");
    let choose = button("Choose\u{2026}", "choose");
    file_line.append(&key_file);
    file_line.append(&choose);

    let secret_column = gtk::Box::new(gtk::Orientation::Vertical, 4);
    let secret = gtk::PasswordEntry::new();
    secret.set_widget_name("sy-server-form-secret");
    secret.set_show_peek_icon(true);
    secret.set_activates_default(true);
    // Shown with the eye, a field would keep what was typed for "Undo".
    secret.set_enable_undo(false);
    let saved_line = crate::util::wrap_box(8, 4);
    let saved = gtk::Label::new(None);
    saved.set_widget_name("sy-server-form-saved");
    saved.set_wrap(true);
    saved.set_valign(gtk::Align::Center);
    let replace = button("Replace", "replace");
    let forget = button("Forget", "forget");
    let keep = button("Keep", "keep");
    saved_line.append(&saved);
    for button in [&replace, &forget, &keep] {
        saved_line.append(button);
    }
    secret_column.append(&saved_line);
    secret_column.append(&secret);

    let blocks = vec![
        (Field::Name, Block::new(Field::Name, "Name", &name)),
        (
            Field::Protocol,
            Block::new(Field::Protocol, "Protocol", &protocol),
        ),
        (
            Field::Address,
            Block::new(Field::Address, "Address", &address),
        ),
        (Field::Port, Block::new(Field::Port, "Port", &port)),
        (Field::User, Block::new(Field::User, "User name", &user)),
        (
            Field::Auth,
            Block::new(Field::Auth, "Sign in with", &radios),
        ),
        (
            Field::KeyFile,
            Block::new(Field::KeyFile, "Key file", &file_line),
        ),
        (
            Field::Secret,
            Block::new(Field::Secret, "Password", &secret_column),
        ),
    ];
    let content = gtk::Box::new(gtk::Orientation::Vertical, 14);
    content.set_margin_start(18);
    content.set_margin_end(18);
    content.set_margin_top(8);
    content.set_margin_bottom(18);
    crate::aws_card::wraps_like_a_column(&content);
    content.add_css_class("sy-servers-column");
    // Name and protocol share a line, as in the other apps.
    let first = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    for (field, block) in &blocks {
        match field {
            Field::Name => {
                block.root.set_hexpand(true);
                first.append(&block.root);
                content.append(&first);
            }
            Field::Protocol => first.append(&block.root),
            _ => content.append(&block.root),
        }
    }

    // Below the fields and always on screen: what none of them is about, and the buttons.
    let foot = gtk::Box::new(gtk::Orientation::Vertical, 8);
    foot.set_margin_start(18);
    foot.set_margin_end(18);
    foot.set_margin_top(10);
    foot.set_margin_bottom(14);
    let error = text("", "sy-conn-problem");
    error.set_widget_name("sy-server-form-error");
    error.set_visible(false);
    foot.append(&error);
    let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    buttons.set_halign(gtk::Align::End);
    let cancel = button("Cancel", "cancel");
    let save = button(if list.usable { "Save and try" } else { "Save" }, "save");
    save.add_css_class("suggested-action");
    buttons.append(&cancel);
    buttons.append(&save);
    foot.append(&buttons);

    let dialog = adw::Dialog::new();
    dialog.set_widget_name("sy-server-form");
    dialog.add_css_class("sy-servers-form");
    match server {
        Some(_) => dialog.set_title("Edit server"),
        None => dialog.set_title(servers::ADD),
    }
    dialog.set_content_width(460);
    dialog.set_content_height(720);
    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&adw::HeaderBar::new());
    toolbar.add_bottom_bar(&foot);
    toolbar.set_content(Some(&scrolled(&content)));
    dialog.set_child(Some(&toolbar));
    dialog.set_default_widget(Some(&save));

    let form = Rc::new(Form {
        tab: tab.clone(),
        session: session.to_string(),
        computer: visible(&list.computer),
        store: visible(&list.secret_store),
        elsewhere: tab.elsewhere(session),
        usable: list.usable,
        protocols,
        draft: RefCell::new(draft),
        gone: Cell::new(false),
        drawing: Cell::new(false),
        dialog,
        name,
        protocol,
        address,
        port,
        user,
        auths,
        key_file,
        choose,
        secret,
        saved,
        saved_line,
        replace,
        forget,
        keep,
        own,
        blocks,
        error,
        save,
    });
    form.fill();
    form.connect(&cancel);
    form.draw();
    let open = form.clone();
    tab.opened(move || {
        open.forget();
        open.dialog.force_close();
    });
    form.dialog.present(Some(&tab.root));
    form.name.grab_focus();
}

impl Form {
    fn block(&self, field: Field) -> &Block {
        &self.blocks[Field::ALL.iter().position(|f| f.0 == field).unwrap_or(0)].1
    }

    fn fill(&self) {
        let draft = self.draft.borrow().clone();
        self.name.set_text(&draft.name);
        let at = self.protocols.iter().position(|p| *p == draft.protocol);
        self.protocol.set_selected(at.unwrap_or(0) as u32);
        self.address.set_text(&draft.address);
        self.port.set_text(&draft.port);
        self.user.set_text(&draft.user);
        self.key_file.set_text(&draft.key_file);
        for (word, radio) in &self.auths {
            radio.set_active(*word == draft.auth);
        }
    }

    /// Shows what the protocol, the way of signing in and a stored secret call for.
    fn draw(&self) {
        self.drawing.set(true);
        let draft = self.draft.borrow().clone();
        let protocol = draft.protocol.as_str();
        let rdp = protocol == PROTOCOL_RDP;
        self.block(Field::Name).help("The agent uses this name.");
        self.block(Field::Address)
            .help(servers::address_help(protocol));
        self.block(Field::Port).help(servers::port_help(protocol));
        self.block(Field::User).help(servers::user_help(protocol));

        for (word, radio) in &self.auths {
            let offered = servers::auths(protocol).iter().find(|a| a.0 == *word);
            radio.set_visible(offered.is_some());
            if let Some((_, label)) = offered {
                radio.set_label(label);
            }
        }
        self.own.set_visible(draft.auth == AUTH_OWN);
        self.own.set_text(match rdp {
            true => "The RDP program asks for the password itself when you open the desktop.",
            false => {
                "The agent's computer logs in as ssh does in a terminal there: \
                 your configuration and ssh-agent."
            }
        });

        let file = draft.auth == AUTH_KEY_FILE;
        let block = self.block(Field::KeyFile);
        block.root.set_visible(file);
        self.choose.set_visible(!self.elsewhere);
        if self.elsewhere {
            block.help(&format!(
                "The file is on {}, where this agent runs.",
                self.computer
            ));
            block.help.set_widget_name("sy-server-form-there");
        }

        let block = self.block(Field::Secret);
        let takes = matches!(draft.auth.as_str(), AUTH_PASSWORD | AUTH_KEY_FILE);
        block.root.set_visible(takes);
        let word = if file { "Passphrase" } else { "Password" };
        block.title.set_text(word);
        self.secret
            .update_property(&[gtk::accessible::Property::Label(word)]);
        self.secret.set_visible(draft.shows_secret_field());
        self.saved_line.set_visible(draft.has_saved());
        self.saved.set_text(match (draft.forget, draft.replace) {
            (true, _) => "Forgotten when you save.",
            (false, true) => "",
            (false, false) => "Saved",
        });
        let asked = draft.replace || draft.forget;
        self.replace.set_visible(!asked);
        self.forget.set_visible(!asked);
        self.keep.set_visible(asked);
        self.saved.set_visible(!draft.replace || draft.forget);
        self.keep.set_label(match draft.forget {
            true => "Keep",
            false => "Keep the saved one",
        });
        let kept = format!("Kept in {}. The agent is not shown it.", self.store);
        let help = match (draft.replace && !draft.forget, file) {
            (true, _) => format!("Left empty, the saved {} stays.", word.to_lowercase()),
            (false, true) => {
                format!("Empty when the key has none, or your ssh-agent holds it. {kept}")
            }
            (false, false) => kept,
        };
        block.help(match draft.shows_secret_field() {
            true => &help,
            false => "",
        });
        self.drawing.set(false);
    }

    /// Takes a change of the owner's into the draft and draws what follows from it.
    fn edit(&self, change: impl FnOnce(&mut Draft)) {
        if self.drawing.get() {
            return;
        }
        change(&mut self.draft.borrow_mut());
        self.draw();
    }

    fn connect(self: &Rc<Self>, cancel: &gtk::Button) {
        let form = Rc::downgrade(self);
        self.save.connect_clicked(move |_| {
            if let Some(form) = form.upgrade() {
                form.send();
            }
        });
        let form = Rc::downgrade(self);
        cancel.connect_clicked(move |_| {
            if let Some(form) = form.upgrade() {
                form.forget();
                form.dialog.close();
            }
        });
        let weak = Rc::downgrade(self);
        self.dialog.connect_closed(move |_| {
            if let Some(form) = weak.upgrade() {
                form.forget();
            }
        });

        let weak = Rc::downgrade(self);
        self.protocol.connect_selected_notify(move |dropdown| {
            if let Some(form) = weak.upgrade() {
                let word = form.protocols.get(dropdown.selected() as usize).cloned();
                if let Some(word) = word {
                    let before = form.draft.borrow().auth.clone();
                    form.edit(|draft| draft.set_protocol(&word));
                    let auth = form.draft.borrow().auth.clone();
                    // A passphrase is not saved as a password.
                    if auth != before {
                        form.secret.set_text("");
                    }
                    for (word, radio) in &form.auths {
                        radio.set_active(*word == auth);
                    }
                }
            }
        });
        for (word, radio) in &self.auths {
            let (weak, word) = (Rc::downgrade(self), *word);
            radio.connect_toggled(move |radio| {
                let Some(form) = weak.upgrade() else { return };
                if radio.is_active() && !form.drawing.get() {
                    // What was typed as a password is not sent as a passphrase.
                    if form.draft.borrow().auth != word {
                        form.secret.set_text("");
                    }
                    form.edit(|draft| draft.auth = word.to_string());
                }
            });
        }
        type Change = fn(&mut Draft);
        let changes: [(&gtk::Button, Change); 3] = [
            (&self.replace, |d| d.replace = true),
            (&self.forget, |d| d.forget = true),
            (&self.keep, |d| {
                d.replace = false;
                d.forget = false;
            }),
        ];
        for (button, change) in changes {
            let weak = Rc::downgrade(self);
            button.connect_clicked(move |_| {
                if let Some(form) = weak.upgrade() {
                    form.secret.set_text("");
                    form.edit(change);
                }
            });
        }
        let weak = Rc::downgrade(self);
        self.choose.connect_clicked(move |button| {
            let Some(form) = weak.upgrade() else { return };
            let dialog = gtk::FileDialog::new();
            dialog.set_title("Choose the key file");
            let window = button.root().and_downcast::<gtk::Window>();
            let field = form.key_file.clone();
            dialog.open(window.as_ref(), gtk::gio::Cancellable::NONE, move |file| {
                if let Some(path) = file.ok().and_then(|f| f.path()) {
                    field.set_text(&path.to_string_lossy());
                }
            });
        });
    }

    /// The form is done with: the password goes, and nothing that is still on its way reaches it.
    fn forget(&self) {
        self.gone.set(true);
        self.secret.set_text("");
    }

    /// What a screen reader is told beside a field, when Core refuses it.
    fn input(&self, field: Field) -> gtk::Widget {
        match field {
            Field::Name => self.name.clone().upcast(),
            Field::Protocol => self.protocol.clone().upcast(),
            Field::Address => self.address.clone().upcast(),
            Field::Port => self.port.clone().upcast(),
            Field::User => self.user.clone().upcast(),
            Field::Auth => self.auths[0].1.clone().upcast(),
            Field::KeyFile => self.key_file.clone().upcast(),
            Field::Secret => self.secret.clone().upcast(),
        }
    }

    fn show_refusal(&self, field: Option<Field>, words: &str) {
        for (of, block) in &self.blocks {
            let wrong = Some(words).filter(|w| Some(*of) == field && !w.is_empty());
            block.wrong(wrong);
            let said = visible(wrong.unwrap_or_default());
            self.input(*of)
                .update_property(&[gtk::accessible::Property::Description(&said)]);
        }
        // A field that is not on screen cannot say it.
        let hidden = field.is_none_or(|field| !self.block(field).root.is_visible());
        self.error.set_text(&visible(words));
        self.error.set_visible(hidden && !words.is_empty());
        if let Some(field) = field.filter(|_| !hidden) {
            self.block(field)
                .root
                .child_focus(gtk::DirectionType::TabForward);
        }
    }

    fn send(self: &Rc<Self>) {
        let mut draft = self.draft.borrow().clone();
        draft.name = self.name.text().to_string();
        draft.address = self.address.text().to_string();
        draft.port = self.port.text().to_string();
        draft.user = self.user.text().to_string();
        draft.key_file = self.key_file.text().to_string();
        let secret = Secret::new(self.secret.text().to_string());
        self.show_refusal(None, "");
        let params = match draft.save_params(&self.session, Some(&secret)) {
            Ok(params) => params,
            Err((field, why)) => return self.show_refusal(Some(field), &why),
        };
        let controller = self.tab.ctx.controller.clone();
        // Nothing else is asked about a server while it is saved.
        if let Some(id) = &draft.id {
            if !controller.hold_server(&self.session, id) {
                return self.show_refusal(None, "Wait for what is under way for this server.");
            }
        }
        self.save.set_sensitive(false);
        let release = controller.clone();
        let form = self.clone();
        on_main(
            move |done| controller.servers_call(method::SERVERS_SAVE, params, done),
            move |result: RpcResult<Servers>| {
                if let Some(id) = &draft.id {
                    release.release_server(&form.session, id);
                }
                if form.gone.get() {
                    return;
                }
                form.save.set_sensitive(true);
                match result {
                    Ok(list) => form.saved_as(&draft, &list),
                    Err(RpcError::Refused { field, message }) => {
                        form.show_refusal(Field::from_word(&field), &message)
                    }
                    Err(e) => form.show_refusal(None, &e.to_string()),
                }
            },
        );
    }

    /// Core took it: the form goes, and what was saved is tried.
    fn saved_as(&self, draft: &Draft, list: &Servers) {
        self.secret.set_text("");
        self.dialog.close();
        if !self.usable {
            return;
        }
        let saved = list.servers.iter().find(|s| match &draft.id {
            Some(id) => &s.id == id,
            None => s.name.eq_ignore_ascii_case(draft.name.trim()),
        });
        if let Some(server) = saved.filter(|s| servers::known_protocol(&s.protocol)) {
            self.tab.try_server(&self.session, &server.id);
        }
    }
}
