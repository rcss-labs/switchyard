//! The suggested repository in the new agent and send to agent sheets: the hint under the repository
//! field and "Also allow changes in". The rules (what an answer may change, which folders go along)
//! live in `app_core::suggest`; this file only shows them and feeds them what the owner does.
//! Everything that comes from outside (reasons, names, paths) is shown as plain text.

use crate::ctx::{on_main, signature, Ctx};
use crate::util::*;
use adw::prelude::*;
use app_core::suggest::{
    Answer, SuggestRequest, SuggestView, SuggestionField, ALSO_ALLOW, LOOKING, TYPING_PAUSE,
};
use gtk::glib;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use switchyard_proto::*;

pub struct SuggestUi {
    ctx: Rc<Ctx>,
    parent: gtk::Widget,
    field: RefCell<SuggestionField>,
    repo: adw::EntryRow,
    spinner: gtk::Spinner,
    /// Goes below the repository field.
    pub hint: gtk::Box,
    looking: gtk::Box,
    reason: gtk::Label,
    not_sure: gtk::Label,
    candidates: gtk::Label,
    problem: gtk::Label,
    /// "Also allow changes in".
    pub also_group: adw::PreferencesGroup,
    also_rows: RefCell<Vec<gtk::Widget>>,
    also_signature: Cell<u64>,
    /// The agent chosen in the sheet, read when a question is asked.
    agent: RefCell<Option<adw::ComboRow>>,
}

fn quiet(text: &str) -> gtk::Label {
    let l = dim_label(text);
    l.set_wrap(true);
    l.set_wrap_mode(gtk::pango::WrapMode::WordChar);
    l.add_css_class("caption");
    l.set_visible(false);
    l
}

impl SuggestUi {
    pub fn new(
        ctx: &Rc<Ctx>,
        parent: &impl IsA<gtk::Widget>,
        field: SuggestionField,
        repo: &adw::EntryRow,
    ) -> Rc<SuggestUi> {
        let spinner = gtk::Spinner::new();
        spinner.set_valign(gtk::Align::Center);
        spinner.set_visible(false);
        repo.add_suffix(&spinner);

        let hint = gtk::Box::new(gtk::Orientation::Vertical, 4);
        hint.set_margin_start(12);
        hint.set_margin_end(12);
        hint.set_visible(false);
        let looking = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        looking.append(&dim_label(LOOKING));
        looking.set_visible(false);
        let (reason, not_sure, candidates, problem) = (quiet(""), quiet(""), quiet(""), quiet(""));
        for w in [&reason, &not_sure, &candidates, &problem] {
            hint.append(w);
        }
        hint.prepend(&looking);

        let also_group = group(
            ALSO_ALLOW,
            "The agent may change files in these folders as well.",
        );
        let ui = Rc::new(SuggestUi {
            ctx: ctx.clone(),
            parent: parent.clone().upcast(),
            field: RefCell::new(field),
            repo: repo.clone(),
            spinner,
            hint,
            looking,
            reason,
            not_sure,
            candidates,
            problem,
            also_group,
            also_rows: RefCell::new(vec![]),
            also_signature: Cell::new(u64::MAX),
            agent: RefCell::new(None),
        });
        // Whatever the owner types or picks is a choice; what this panel filled in is not.
        let weak = Rc::downgrade(&ui);
        repo.connect_changed(move |row| {
            if let Some(ui) = weak.upgrade() {
                ui.field.borrow_mut().repo_field_changed(&row.text());
                ui.render();
            }
        });
        ui.render();
        ui
    }

    /// The sheet closed: nothing that arrives later changes anything.
    pub fn close(&self) {
        self.field.borrow_mut().close();
    }

    pub fn set_agent_source(&self, agent: &adw::ComboRow) {
        *self.agent.borrow_mut() = Some(agent.clone());
    }

    pub fn chosen_folders(&self) -> Vec<String> {
        self.field.borrow().chosen_folders()
    }

    /// Another kind of workspace is the owner's own decision about where the agent works.
    pub fn owner_chose_workspace(self: &Rc<Self>) {
        self.field.borrow_mut().owner_chose();
        self.render();
    }

    /// Asks at once, for an inbox item.
    pub fn begin(self: &Rc<Self>) {
        let request = self.field.borrow_mut().begin();
        self.send(request);
        self.render();
    }

    /// The text of a new agent changed: ask after the pause.
    pub fn text_changed(self: &Rc<Self>, text: &str) {
        let version = self.field.borrow_mut().text_changed(text);
        self.render();
        if let Some(version) = version {
            let weak = Rc::downgrade(self);
            glib::timeout_add_local_once(TYPING_PAUSE, move || {
                if let Some(ui) = weak.upgrade() {
                    let request = ui.field.borrow_mut().typing_paused(version);
                    ui.send(request);
                    ui.render();
                }
            });
        }
    }

    /// The host changed. `typed` is the text to ask about again for a new agent.
    pub fn host_changed(self: &Rc<Self>, host: &str, typed: Option<String>) {
        let request = self.field.borrow_mut().set_host(host);
        self.send(request);
        self.render();
        if host == LOCAL_HOST {
            if let Some(text) = typed {
                self.text_changed(&text);
            }
        }
    }

    fn send(self: &Rc<Self>, request: Option<SuggestRequest>) {
        let Some(request) = request else { return };
        let agent = self
            .agent
            .borrow()
            .as_ref()
            .map(|c| [AgentKind::Claude, AgentKind::Codex][c.selected() as usize % 2]);
        let controller = self.ctx.controller.clone();
        let ticket = request.ticket;
        let weak = Rc::downgrade(self);
        on_main(
            move |done| {
                controller.suggest_workspace(request.source_item_id, request.text, agent, done)
            },
            move |result| {
                let Some(ui) = weak.upgrade() else { return };
                let answer = ui.field.borrow_mut().answer(ticket, result);
                if let Answer::Filled(path) = answer {
                    // The repository entry reports this change back; it equals what was filled in.
                    ui.repo.set_text(&path);
                }
                ui.render();
            },
        );
    }

    fn render(self: &Rc<Self>) {
        let view: SuggestView = self.field.borrow().view();
        self.spinner.set_visible(view.looking);
        self.spinner.set_spinning(view.looking);
        let show = |label: &gtk::Label, text: Option<String>| {
            label.set_visible(text.is_some());
            label.set_text(&text.unwrap_or_default());
        };
        self.looking.set_visible(view.looking);
        show(&self.reason, view.reason.clone());
        show(&self.not_sure, view.not_sure.map(str::to_string));
        show(
            &self.candidates,
            view.candidates.as_ref().map(|c| format!("Could be: {c}")),
        );
        show(&self.problem, view.problem.clone());
        self.hint.set_visible(
            view.looking
                || view.reason.is_some()
                || view.not_sure.is_some()
                || view.problem.is_some(),
        );
        let sig = signature(&(&view.also, &view.added, &view.typed_on));
        if sig != self.also_signature.get() {
            self.also_signature.set(sig);
            self.rebuild_also(&view);
        }
    }

    fn rebuild_also(self: &Rc<Self>, view: &SuggestView) {
        for row in self.also_rows.borrow_mut().drain(..) {
            self.also_group.remove(&row);
        }
        let mut rows: Vec<gtk::Widget> = vec![];
        for choice in &view.also {
            let row = adw::ActionRow::new();
            row.set_use_markup(false);
            row.set_title(&choice.name);
            row.set_subtitle(&choice.path);
            row.set_subtitle_lines(1);
            let tick = gtk::CheckButton::new();
            tick.set_valign(gtk::Align::Center);
            tick.set_active(choice.ticked);
            row.add_prefix(&tick);
            row.set_activatable_widget(Some(&tick));
            let (weak, path) = (Rc::downgrade(self), choice.path.clone());
            tick.connect_toggled(move |t| {
                if let Some(ui) = weak.upgrade() {
                    ui.field.borrow_mut().toggle_also(&path, t.is_active());
                }
            });
            rows.push(row.upcast());
        }
        for path in &view.added {
            let row = adw::ActionRow::new();
            row.set_use_markup(false);
            row.set_title(path);
            row.set_title_lines(1);
            let remove = icon_button("list-remove-symbolic", "Remove this folder");
            let (weak, path) = (Rc::downgrade(self), path.clone());
            remove.connect_clicked(move |_| {
                if let Some(ui) = weak.upgrade() {
                    ui.field.borrow_mut().remove_folder(&path);
                    ui.render();
                }
            });
            row.add_suffix(&remove);
            rows.push(row.upcast());
        }
        rows.push(match &view.typed_on {
            Some(host) => self.typed_row(host),
            None => self.add_row(),
        });
        for row in &rows {
            self.also_group.add(row);
        }
        *self.also_rows.borrow_mut() = rows;
    }

    /// The folder dialog shows only this computer, so a folder on another one is typed.
    fn typed_row(self: &Rc<Self>, host: &str) -> gtk::Widget {
        let row = adw::EntryRow::new();
        row.set_use_markup(false);
        row.set_title(&format!("Folder on {host}"));
        row.set_text(&self.field.borrow().typed_folder());
        let add = icon_button("list-add-symbolic", "Add this folder");
        row.add_suffix(&add);
        let weak = Rc::downgrade(self);
        row.connect_changed(move |row| {
            if let Some(ui) = weak.upgrade() {
                ui.field.borrow_mut().set_typed_folder(&row.text());
            }
        });
        let weak = Rc::downgrade(self);
        let add_typed = move || {
            // Not while the row handles its own signal: the list, and with it this row, is rebuilt.
            let weak = weak.clone();
            glib::idle_add_local_once(move || {
                if let Some(ui) = weak.upgrade() {
                    ui.field.borrow_mut().add_typed_folder();
                    ui.render();
                }
            });
        };
        add.connect_clicked({
            let add_typed = add_typed.clone();
            move |_| add_typed()
        });
        row.connect_entry_activated(move |_| add_typed());
        row.upcast()
    }

    fn add_row(self: &Rc<Self>) -> gtk::Widget {
        let add = adw::ActionRow::new();
        add.set_title("Add folder\u{2026}");
        add.set_activatable(true);
        add.add_prefix(&gtk::Image::from_icon_name("list-add-symbolic"));
        let weak = Rc::downgrade(self);
        add.connect_activated(move |_| {
            if let Some(ui) = weak.upgrade() {
                ui.choose_folder();
            }
        });
        add.upcast()
    }

    fn choose_folder(self: &Rc<Self>) {
        let dialog = gtk::FileDialog::new();
        dialog.set_title("Choose a folder");
        let window = self
            .parent
            .root()
            .and_then(|r| r.downcast::<gtk::Window>().ok());
        let weak = Rc::downgrade(self);
        dialog.select_folder(
            window.as_ref(),
            gtk::gio::Cancellable::NONE,
            move |result| {
                if let (Ok(file), Some(ui)) = (result, weak.upgrade()) {
                    if let Some(path) = file.path() {
                        ui.field.borrow_mut().add_folder(&path.to_string_lossy());
                        ui.render();
                    }
                }
            },
        );
    }
}
