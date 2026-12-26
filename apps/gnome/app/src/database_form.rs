//! The form of a database, for a new one and for "Edit". What is offered and what is sent are in
//! `app_core::servers`. The password is in its field until it is sent; the text of a CA file is in
//! the draft until the form is gone. Neither is shown.

use crate::ctx::on_main;
use crate::insight_ui::text;
use crate::servers_tab::ServersTab;
use crate::util::scrolled;
use adw::prelude::*;
use app_core::copies::visible;
use app_core::servers::{self, CaFile, DatabaseDraft, DatabaseField as Field};
use app_core::{RpcError, RpcResult, Secret};
use gtk::{gio, glib};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use switchyard_proto::*;

const DIRECTLY: &str = "Directly";

/// A title, its control, what helps, and what is wrong with it.
struct Block {
    root: gtk::Box,
    help: gtk::Label,
    error: gtk::Label,
}

impl Block {
    fn new(field: Field, title: &str, control: &impl IsA<gtk::Widget>) -> Block {
        let name = format!("sy-database-form-{}", field.word());
        let root = gtk::Box::new(gtk::Orientation::Vertical, 4);
        let help = text("", "sy-conn-quiet caption");
        help.set_widget_name(&format!("{name}-help"));
        help.set_visible(false);
        let error = text("", "sy-conn-problem caption");
        error.set_widget_name(&format!("sy-database-form-error-{}", field.word()));
        error.set_visible(false);
        root.append(&text(title, "caption-heading"));
        root.append(control);
        root.append(&help);
        root.append(&error);
        Block { root, help, error }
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

fn entry(name: &str, label: &str) -> gtk::Entry {
    let entry = gtk::Entry::new();
    entry.set_widget_name(&format!("sy-database-form-{name}"));
    entry.set_width_chars(1);
    entry.set_hexpand(true);
    entry.set_activates_default(true);
    entry.update_property(&[gtk::accessible::Property::Label(label)]);
    entry
}

fn button(label: &str, name: &str) -> gtk::Button {
    let button = gtk::Button::with_label(label);
    button.set_widget_name(&format!("sy-database-form-{name}"));
    button.set_valign(gtk::Align::Center);
    button
}

fn dropdown(field: Field, label: &str) -> gtk::DropDown {
    let dropdown = gtk::DropDown::from_strings(&[]);
    dropdown.set_widget_name(&format!("sy-database-form-{}", field.word()));
    dropdown.update_property(&[gtk::accessible::Property::Label(label)]);
    dropdown
}

/// Puts `words` into a dropdown, when they are not there yet, and chooses the one at `at`.
fn offer(dropdown: &gtk::DropDown, words: &[String], at: usize) {
    let model = dropdown.model().and_downcast::<gtk::StringList>();
    let Some(model) = model else { return };
    let has: Vec<String> = (0..model.n_items())
        .filter_map(|at| model.string(at).map(|s| s.to_string()))
        .collect();
    if has != words {
        let words: Vec<&str> = words.iter().map(String::as_str).collect();
        model.splice(0, model.n_items(), &words);
    }
    dropdown.set_selected(at as u32);
}

/// Two controls side by side, each with what it is.
fn pair(first: (&str, &gtk::Entry), second: (&str, &gtk::Entry)) -> gtk::Box {
    let line = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    for (words, entry) in [first, second] {
        let part = gtk::Box::new(gtk::Orientation::Vertical, 4);
        part.set_hexpand(true);
        part.append(&text(words, "sy-conn-quiet caption"));
        part.append(entry);
        line.append(&part);
    }
    line.set_homogeneous(true);
    line
}

struct Form {
    tab: Rc<ServersTab>,
    session: String,
    store: String,
    usable: bool,
    /// The kinds of the dropdown, as their words on the wire.
    protocols: Vec<String>,
    /// The id and name of the SSH servers of this list.
    ssh: Vec<(String, String)>,
    howto_texts: std::collections::BTreeMap<String, String>,
    draft: RefCell<DatabaseDraft>,
    /// The form is closed: a late answer to its save is dropped.
    gone: Cell<bool>,
    /// The CA file that was chosen last could not be read or is too big.
    bad_ca: Cell<bool>,
    saving: Cell<bool>,
    /// Set while the form is drawn, so that its own changes are not taken for the owner's.
    drawing: Cell<bool>,
    dialog: adw::Dialog,
    name: gtk::Entry,
    protocol: gtk::DropDown,
    address: gtk::Entry,
    port: gtk::Entry,
    database: gtk::Entry,
    user: gtk::Entry,
    auths: Vec<(&'static str, gtk::ToggleButton)>,
    secret: gtk::PasswordEntry,
    saved: gtk::Label,
    saved_line: gtk::Box,
    replace: gtk::Button,
    forget: gtk::Button,
    keep: gtk::Button,
    profile: gtk::Entry,
    region: gtk::Entry,
    through: gtk::DropDown,
    tls: gtk::DropDown,
    ca_line: gtk::Box,
    ca: gtk::Label,
    seconds: gtk::Entry,
    rows: gtk::Entry,
    hide: gtk::Entry,
    howto: gtk::Button,
    howto_box: gtk::Box,
    howto_text: gtk::Label,
    blocks: Vec<(Field, Block)>,
    error: gtk::Label,
    save: gtk::Button,
}

/// Opens the form over the panel: `server` is the database to change, none for a new one.
/// `protocols` are the kinds that are offered.
pub fn present(
    tab: &Rc<ServersTab>,
    session: &str,
    list: &Servers,
    mut protocols: Vec<String>,
    server: Option<&Server>,
) {
    let draft = match server {
        Some(server) => DatabaseDraft::of(server),
        None => DatabaseDraft::new(protocols.first().map_or(PROTOCOL_POSTGRES, String::as_str)),
    };
    if !protocols.contains(&draft.protocol) {
        protocols.push(draft.protocol.clone());
    }
    let ssh: Vec<(String, String)> = list
        .servers
        .iter()
        .filter(|s| s.protocol == PROTOCOL_SSH)
        .map(|s| (s.id.clone(), visible(&s.name)))
        .collect();

    let name = entry("name", "Name");
    let protocol = dropdown(Field::Protocol, "Kind");
    let address = entry("address", "Address");
    let port = entry("port", "Port");
    port.set_input_purpose(gtk::InputPurpose::Digits);
    let database = entry("database", "Database");
    let user = entry("user", "User name");

    let radios = crate::util::wrap_box(0, 4);
    radios.add_css_class("linked");
    let mut auths: Vec<(&str, gtk::ToggleButton)> = vec![];
    for (word, label) in servers::sign_in_ways(PROTOCOL_POSTGRES) {
        let radio = gtk::ToggleButton::with_label(label);
        radio.set_widget_name(&format!("sy-database-form-auth-{word}"));
        radio.set_group(auths.first().map(|first| &first.1));
        radios.append(&radio);
        auths.push((word, radio));
    }

    let secret_column = gtk::Box::new(gtk::Orientation::Vertical, 4);
    let secret = gtk::PasswordEntry::new();
    secret.set_widget_name("sy-database-form-secret");
    secret.set_show_peek_icon(true);
    secret.set_activates_default(true);
    // Shown with the eye, a field would keep what was typed for "Undo".
    secret.set_enable_undo(false);
    secret.update_property(&[gtk::accessible::Property::Label("Password")]);
    let saved_line = crate::util::wrap_box(8, 4);
    let saved = gtk::Label::new(None);
    saved.set_widget_name("sy-database-form-saved");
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

    let profile = entry("profile", "Profile");
    let region = entry("region", "Region");
    let aws = pair(("Profile", &profile), ("Region", &region));

    let through = dropdown(Field::Through, "Reach it");
    let certificate = gtk::Box::new(gtk::Orientation::Vertical, 6);
    let tls = dropdown(Field::Tls, "Certificate");
    let ca_line = crate::util::wrap_box(8, 4);
    let ca = gtk::Label::new(None);
    ca.set_widget_name("sy-database-form-ca");
    ca.set_wrap(true);
    ca.set_wrap_mode(gtk::pango::WrapMode::WordChar);
    ca.set_xalign(0.0);
    let choose = button("Choose\u{2026}", "ca-choose");
    ca_line.append(&ca);
    ca_line.append(&choose);
    certificate.append(&tls);
    certificate.append(&ca_line);

    let seconds = entry("seconds", "Limit in seconds");
    let rows = entry("rows", "Limit in rows");
    let limits = pair(("seconds", &seconds), ("rows", &rows));
    let hide = entry("hide", "Hide columns");

    let howto = button(servers::HOWTO, "howto");
    howto.add_css_class("flat");
    howto.add_css_class("sy-link");
    howto.set_halign(gtk::Align::Start);
    if let Some(label) = howto.child().and_downcast::<gtk::Label>() {
        label.set_wrap(true);
        label.set_xalign(0.0);
        // Underlined: it reads as a link, in the colour of the text.
        let underlined = gtk::pango::AttrList::new();
        underlined.insert(gtk::pango::AttrInt::new_underline(
            gtk::pango::Underline::Single,
        ));
        label.set_attributes(Some(&underlined));
    }
    let howto_box = gtk::Box::new(gtk::Orientation::Vertical, 6);
    howto_box.set_visible(false);
    let howto_text = text("", "sy-mono caption");
    howto_text.set_widget_name("sy-database-form-howto-text");
    howto_text.set_selectable(true);
    let copy = button("Copy", "howto-copy");
    copy.set_halign(gtk::Align::Start);
    howto_box.append(&howto_text);
    howto_box.append(&copy);
    let said = howto_text.clone();
    copy.connect_clicked(move |button| button.clipboard().set_text(&said.text()));

    let blocks = vec![
        (Field::Name, Block::new(Field::Name, "Name", &name)),
        (
            Field::Protocol,
            Block::new(Field::Protocol, "Kind", &protocol),
        ),
        (
            Field::Address,
            Block::new(Field::Address, "Address", &address),
        ),
        (Field::Port, Block::new(Field::Port, "Port", &port)),
        (
            Field::Database,
            Block::new(Field::Database, "Database", &database),
        ),
        (Field::User, Block::new(Field::User, "User name", &user)),
        (
            Field::Auth,
            Block::new(Field::Auth, "Sign in with", &radios),
        ),
        (
            Field::Secret,
            Block::new(Field::Secret, "Password", &secret_column),
        ),
        (Field::Aws, Block::new(Field::Aws, "AWS login", &aws)),
        (
            Field::Through,
            Block::new(Field::Through, "Reach it", &through),
        ),
        (
            Field::Tls,
            Block::new(Field::Tls, "Certificate", &certificate),
        ),
        (Field::Limits, Block::new(Field::Limits, "Limits", &limits)),
        (Field::Hide, Block::new(Field::Hide, "Hide columns", &hide)),
    ];
    let content = gtk::Box::new(gtk::Orientation::Vertical, 14);
    content.set_margin_start(18);
    content.set_margin_end(18);
    content.set_margin_top(8);
    content.set_margin_bottom(18);
    crate::aws_card::wraps_like_a_column(&content);
    content.add_css_class("sy-servers-column");
    for (_, block) in &blocks {
        content.append(&block.root);
    }
    content.append(&howto);
    content.append(&howto_box);

    // Below the fields and always on screen: what none of them is about, and the buttons.
    let foot = gtk::Box::new(gtk::Orientation::Vertical, 8);
    foot.set_margin_start(18);
    foot.set_margin_end(18);
    foot.set_margin_top(10);
    foot.set_margin_bottom(14);
    let error = text("", "sy-conn-problem");
    error.set_widget_name("sy-database-form-error");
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
    dialog.set_widget_name("sy-database-form");
    dialog.add_css_class("sy-servers-form");
    dialog.set_title(match server {
        Some(_) => servers::EDIT_DATABASE,
        None => servers::ADD_DATABASE,
    });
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
        store: visible(&list.secret_store),
        usable: list.usable,
        protocols,
        ssh,
        howto_texts: list.database_howto.clone(),
        draft: RefCell::new(draft),
        gone: Cell::new(false),
        bad_ca: Cell::new(false),
        saving: Cell::new(false),
        drawing: Cell::new(false),
        dialog,
        name,
        protocol,
        address,
        port,
        database,
        user,
        auths,
        secret,
        saved,
        saved_line,
        replace,
        forget,
        keep,
        profile,
        region,
        through,
        tls,
        ca_line,
        ca,
        seconds,
        rows,
        hide,
        howto,
        howto_box,
        howto_text,
        blocks,
        error,
        save,
    });
    form.fill();
    form.connect(&cancel, &choose);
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
        &self.blocks[self.blocks.iter().position(|b| b.0 == field).unwrap_or(0)].1
    }

    fn fill(&self) {
        let draft = self.draft.borrow().clone();
        self.name.set_text(&draft.name);
        self.address.set_text(&draft.address);
        self.port.set_text(&draft.port);
        self.database.set_text(&draft.database);
        self.user.set_text(&draft.user);
        self.profile.set_text(&draft.profile);
        self.region.set_text(&draft.region);
        self.seconds.set_text(&draft.seconds);
        self.rows.set_text(&draft.rows);
        self.hide.set_text(&draft.hide);
    }

    fn name_help(&self) {
        let name = self.name.text();
        let name = match name.trim() {
            "" => "NAME".to_string(),
            typed => visible(typed),
        };
        self.block(Field::Name)
            .help(&format!("The agent uses this name: yard query {name}"));
    }

    /// Shows what the kind, the way of signing in, the way there and a stored password call for.
    fn draw(&self) {
        self.drawing.set(true);
        let draft = self.draft.borrow().clone();
        self.name_help();
        let kinds: Vec<String> = self
            .protocols
            .iter()
            .map(|p| servers::database_word(p))
            .collect();
        let kind = self.protocols.iter().position(|p| *p == draft.protocol);
        offer(&self.protocol, &kinds, kind.unwrap_or(0));
        let port = default_port(&draft.protocol).map(|p| p.to_string());
        self.port.set_placeholder_text(port.as_deref());

        let ways = servers::sign_in_ways(&draft.protocol);
        for (word, radio) in &self.auths {
            radio.set_visible(ways.iter().any(|w| w.0 == *word));
            radio.set_active(*word == draft.auth);
        }
        let aws = draft.auth == AUTH_AWS_SSO;
        self.block(Field::Aws).root.set_visible(aws);
        self.block(Field::Secret)
            .root
            .set_visible(draft.auth == AUTH_PASSWORD);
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
        let help = match draft.replace && draft.has_saved() && !draft.forget {
            true => "Left empty, the saved password stays.".to_string(),
            false => format!("Kept in {}. The agent is not shown it.", self.store),
        };
        self.block(Field::Secret)
            .help(match draft.shows_secret_field() {
                true => &help,
                false => "",
            });

        let mut reach = vec![DIRECTLY.to_string()];
        reach.extend(self.ssh.iter().map(|(_, name)| format!("through {name}")));
        let at = draft
            .through
            .as_ref()
            .and_then(|id| self.ssh.iter().position(|s| &s.0 == id));
        offer(&self.through, &reach, at.map_or(0, |at| at + 1));

        let ways = servers::certificate_ways(draft.through.is_some(), &draft.auth);
        let words: Vec<String> = ways.iter().map(|w| w.1.to_string()).collect();
        let at = ways.iter().position(|w| w.0 == draft.mode);
        offer(&self.tls, &words, at.unwrap_or(0));
        self.ca_line.set_visible(draft.mode == TLS_CA);
        let file = match (&draft.ca, &draft.saved_ca) {
            (Some(chosen), _) => visible(&chosen.name),
            (None, Some(saved)) => servers::ca_words(saved),
            (None, None) => String::new(),
        };
        self.ca.set_visible(!file.is_empty());
        self.ca.set_text(&file);

        self.block(Field::Limits).help(servers::REPLICA_HELP);
        self.block(Field::Hide).help(servers::HIDE_HELP);
        let howto = self.howto_texts.get(&draft.protocol);
        self.howto.set_visible(howto.is_some());
        self.howto_text
            .set_text(howto.map(String::as_str).unwrap_or_default());
        if howto.is_none() {
            self.howto_box.set_visible(false);
        }
        self.gate();
        self.drawing.set(false);
    }

    /// "Save and try" is off while a save is under way, and while the CA file that would be
    /// sent is one that could not be taken.
    fn gate(&self) {
        let bad = self.bad_ca.get() && self.draft.borrow().mode == TLS_CA;
        self.save.set_sensitive(!self.saving.get() && !bad);
    }

    /// Takes a change of the owner's into the draft and draws what follows from it.
    fn edit(&self, change: impl FnOnce(&mut DatabaseDraft)) {
        if self.drawing.get() {
            return;
        }
        change(&mut self.draft.borrow_mut());
        self.draw();
    }

    /// The CA file's refusal goes from the field's label and from what a screen reader is told.
    fn clear_ca_refusal(&self) {
        self.block(Field::Tls).wrong(None);
        self.tls
            .reset_property(gtk::AccessibleProperty::Description);
    }

    /// The CA file the owner chose: read now, shown by its name.
    fn take_ca(&self, path: &std::path::Path) {
        match CaFile::read(path) {
            Ok(file) => {
                self.bad_ca.set(false);
                self.clear_ca_refusal();
                self.edit(|draft| draft.ca = Some(file));
            }
            Err(why) => {
                self.bad_ca.set(true);
                self.gate();
                self.show_refusal(Some(Field::Tls), &why);
            }
        }
    }

    fn connect(self: &Rc<Self>, cancel: &gtk::Button, choose: &gtk::Button) {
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
        self.name.connect_changed(move |_| {
            if let Some(form) = weak.upgrade() {
                form.name_help();
            }
        });

        let weak = Rc::downgrade(self);
        self.protocol.connect_selected_notify(move |dropdown| {
            if let Some(form) = weak.upgrade().filter(|f| !f.drawing.get()) {
                if let Some(word) = form.protocols.get(dropdown.selected() as usize) {
                    // What was typed for one kind is not sent to another.
                    form.secret.set_text("");
                    form.edit(|draft| draft.set_protocol(word));
                }
            }
        });
        let weak = Rc::downgrade(self);
        self.through.connect_selected_notify(move |dropdown| {
            if let Some(form) = weak.upgrade().filter(|f| !f.drawing.get()) {
                let at = (dropdown.selected() as usize).checked_sub(1);
                let id = at.and_then(|at| form.ssh.get(at)).map(|s| s.0.clone());
                form.edit(|draft| draft.set_through(id));
            }
        });
        let weak = Rc::downgrade(self);
        self.tls.connect_selected_notify(move |dropdown| {
            if let Some(form) = weak.upgrade().filter(|f| !f.drawing.get()) {
                // The longest list: a shorter one is its beginning.
                let ways = servers::certificate_ways(true, AUTH_PASSWORD);
                if let Some((mode, _)) = ways.get(dropdown.selected() as usize) {
                    // What was wrong with a CA file is nothing to another way.
                    if *mode != TLS_CA && form.bad_ca.replace(false) {
                        form.clear_ca_refusal();
                    }
                    form.edit(|draft| draft.mode = mode.to_string());
                }
            }
        });
        for (word, radio) in &self.auths {
            let (weak, word) = (Rc::downgrade(self), *word);
            radio.connect_toggled(move |radio| {
                let Some(form) = weak.upgrade() else { return };
                if radio.is_active() && !form.drawing.get() {
                    // What was typed does not stay in a field that is no longer shown.
                    form.secret.set_text("");
                    form.edit(|draft| draft.set_auth(word));
                }
            });
        }
        type Change = fn(&mut DatabaseDraft);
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
        self.howto.connect_clicked(move |_| {
            if let Some(form) = weak.upgrade() {
                form.howto_box.set_visible(!form.howto_box.is_visible());
            }
        });

        // The chooser answers with a path, through an action of the certificate's dropdown.
        let action = gio::SimpleAction::new("ca-file", Some(glib::VariantTy::STRING));
        let weak = Rc::downgrade(self);
        action.connect_activate(move |_, path| {
            let path = path.and_then(|p| p.get::<String>());
            if let (Some(form), Some(path)) = (weak.upgrade(), path) {
                form.take_ca(std::path::Path::new(&path));
            }
        });
        let actions = gio::SimpleActionGroup::new();
        actions.add_action(&action);
        self.tls.insert_action_group("database", Some(&actions));
        let weak = Rc::downgrade(self);
        choose.connect_clicked(move |button| {
            let Some(form) = weak.upgrade() else { return };
            let dialog = gtk::FileDialog::new();
            dialog.set_title("Choose the CA file");
            let window = button.root().and_downcast::<gtk::Window>();
            let weak = Rc::downgrade(&form);
            dialog.open(window.as_ref(), gio::Cancellable::NONE, move |file| {
                let form = weak.upgrade().filter(|f| !f.gone.get());
                // One without a path here cannot be read: that is said, not passed over.
                if let (Some(form), Ok(file)) = (form, file) {
                    form.take_ca(&file.path().unwrap_or_default());
                }
            });
        });
    }

    /// The form is done with: the password and the CA text go, and nothing that is still on its
    /// way reaches it.
    fn forget(&self) {
        self.gone.set(true);
        self.secret.set_text("");
        if let Ok(mut draft) = self.draft.try_borrow_mut() {
            draft.ca = None;
        }
    }

    /// What a screen reader is told beside a field, when Core refuses it.
    fn input(&self, field: Field) -> gtk::Widget {
        match field {
            Field::Name => self.name.clone().upcast(),
            Field::Protocol => self.protocol.clone().upcast(),
            Field::Address => self.address.clone().upcast(),
            Field::Port => self.port.clone().upcast(),
            Field::Database => self.database.clone().upcast(),
            Field::User => self.user.clone().upcast(),
            Field::Auth => self.auths[0].1.clone().upcast(),
            Field::Secret => self.secret.clone().upcast(),
            Field::Aws => self.profile.clone().upcast(),
            Field::Through => self.through.clone().upcast(),
            Field::Tls => self.tls.clone().upcast(),
            Field::Limits => self.seconds.clone().upcast(),
            Field::Hide => self.hide.clone().upcast(),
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
            // Scrolls to it.
            self.input(field).grab_focus();
        }
    }

    fn send(self: &Rc<Self>) {
        let mut draft = self.draft.borrow().clone();
        draft.name = self.name.text().to_string();
        draft.address = self.address.text().to_string();
        draft.port = self.port.text().to_string();
        draft.database = self.database.text().to_string();
        draft.user = self.user.text().to_string();
        draft.profile = self.profile.text().to_string();
        draft.region = self.region.text().to_string();
        draft.seconds = self.seconds.text().to_string();
        draft.rows = self.rows.text().to_string();
        draft.hide = self.hide.text().to_string();
        let secret = Secret::new(self.secret.text().to_string());
        self.show_refusal(None, "");
        let params = match draft.save_params(&self.session, Some(&secret)) {
            Ok(params) => params,
            Err((field, why)) => return self.show_refusal(Some(field), &why),
        };
        let controller = self.tab.ctx.controller.clone();
        // Nothing else is asked about a database while it is saved.
        if let Some(id) = &draft.id {
            if !controller.hold_server(&self.session, id) {
                return self.show_refusal(None, "Wait for what is under way for this server.");
            }
        }
        self.saving.set(true);
        self.gate();
        let release = controller.clone();
        let form = self.clone();
        let (id, name) = (draft.id, draft.name);
        on_main(
            move |done| controller.servers_call(method::SERVERS_SAVE, params, done),
            move |result: RpcResult<Servers>| {
                if let Some(id) = &id {
                    release.release_server(&form.session, id);
                }
                if form.gone.get() {
                    return;
                }
                form.saving.set(false);
                form.gate();
                match result {
                    Ok(list) => form.saved_as(id.as_deref(), &name, &list),
                    Err(RpcError::Refused { field, message }) => {
                        form.show_refusal(Field::from_word(&field), &message)
                    }
                    Err(e) => form.show_refusal(None, &e.to_string()),
                }
            },
        );
    }

    /// Core took it: the form goes, and what was saved is tried.
    fn saved_as(&self, id: Option<&str>, name: &str, list: &Servers) {
        self.forget();
        self.dialog.close();
        if !self.usable {
            return;
        }
        let saved = list.servers.iter().find(|s| match id {
            Some(id) => s.id == id,
            None => s.name.eq_ignore_ascii_case(name.trim()),
        });
        if let Some(server) = saved {
            self.tab.try_server(&self.session, &server.id);
        }
    }
}
