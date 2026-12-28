//! The suggested repository in the new agent and send to agent sheets: the hint under the repository
//! field. The rules (what an answer may change) live in `app_core::suggest`; this file only shows
//! them and feeds them what the owner does.
//! Everything that comes from outside (reasons, names, paths) is shown as plain text.

use crate::ctx::{on_main, Ctx};
use crate::util::*;
use adw::prelude::*;
use app_core::agent_kinds::Kind;
use app_core::suggest::{
    Answer, SuggestRequest, SuggestView, SuggestionField, LOOKING, TYPING_PAUSE,
};
use gtk::glib;
use std::cell::RefCell;
use std::rc::Rc;
use switchyard_proto::*;

pub struct SuggestUi {
    ctx: Rc<Ctx>,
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
    /// The agent chosen in the sheet, read when a question is asked.
    agent: RefCell<Option<(adw::ComboRow, Vec<Kind>)>>,
    /// The repository row is on show: the hint under it goes with it.
    row_shown: std::cell::Cell<bool>,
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
    pub fn new(ctx: &Rc<Ctx>, field: SuggestionField, repo: &adw::EntryRow) -> Rc<SuggestUi> {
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

        let ui = Rc::new(SuggestUi {
            ctx: ctx.clone(),
            field: RefCell::new(field),
            repo: repo.clone(),
            spinner,
            hint,
            looking,
            reason,
            not_sure,
            candidates,
            problem,
            agent: RefCell::new(None),
            row_shown: std::cell::Cell::new(true),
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

    /// The repository row is shown or hidden with the place the agent works in.
    pub fn show_for_place(self: &Rc<Self>, shown: bool) {
        self.row_shown.set(shown);
        self.render();
    }

    /// The sheet closed: nothing that arrives later changes anything.
    pub fn close(&self) {
        self.field.borrow_mut().close();
    }

    pub fn set_agent_source(&self, agent: &adw::ComboRow, choices: &[Kind]) {
        *self.agent.borrow_mut() = Some((agent.clone(), choices.to_vec()));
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
            .map(|(row, choices)| crate::kind_notes::chosen(choices, row.selected()));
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
            self.row_shown.get()
                && (view.looking
                    || view.reason.is_some()
                    || view.not_sure.is_some()
                    || view.problem.is_some()),
        );
    }
}
