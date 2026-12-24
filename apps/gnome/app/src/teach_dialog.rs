//! "What agents should know: PROJECT" (docs/api.md, "Say it once"): what the owner said more than
//! once, and the line that would tell every agent. Drawn again when the view changes; what is
//! changed of a line is kept in `Ctx`. Every text is outside text: plain, never markup.

use crate::ctx::{on_main, signature, Ctx};
use crate::util::*;
use adw::prelude::*;
use app_core::grouping::project_title;
use app_core::state::AppState;
use app_core::teach::{agents, state_words};
use app_core::RpcResult;
use gtk::pango;
use serde_json::{json, Value};
use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::rc::Rc;
use switchyard_proto::*;

/// The keyboard's place across a drawing.
struct Held {
    name: String,
    place: Option<(i32, i32)>,
}

fn find(root: &gtk::Widget, name: &str) -> Option<gtk::Widget> {
    let mut child = root.first_child();
    while let Some(widget) = child {
        if widget.widget_name() == name {
            return Some(widget);
        }
        if let Some(found) = find(&widget, name) {
            return Some(found);
        }
        child = widget.next_sibling();
    }
    None
}

pub struct TeachDialog {
    ctx: Rc<Ctx>,
    pub dialog: adw::Dialog,
    pub project: String,
    body: gtk::Box,
    /// The entries whose line is being changed.
    editing: RefCell<BTreeSet<String>>,
    refused: Cell<bool>,
    drawn: Cell<u64>,
    /// Where the keyboard goes with the next drawing.
    wanted: RefCell<Option<String>>,
}

fn words(text: &str) -> gtk::Label {
    let l = label(text);
    l.set_wrap(true);
    l.set_wrap_mode(pango::WrapMode::WordChar);
    l.set_selectable(true);
    l
}

fn quiet(text: &str) -> gtk::Label {
    let l = words(text);
    l.add_css_class("dim-label");
    l
}

impl TeachDialog {
    pub fn open(ctx: &Rc<Ctx>, parent: &impl IsA<gtk::Widget>, project: &str) -> Rc<TeachDialog> {
        let dialog = adw::Dialog::new();
        dialog.set_title("What agents should know");
        dialog.set_content_width(560);
        dialog.set_content_height(620);
        let toolbar = adw::ToolbarView::new();
        toolbar.add_top_bar(&adw::HeaderBar::new());
        let body = gtk::Box::new(gtk::Orientation::Vertical, 12);
        body.set_margin_top(12);
        body.set_margin_bottom(18);
        body.set_margin_start(18);
        body.set_margin_end(18);
        toolbar.set_content(Some(&scrolled(&body)));
        dialog.set_child(Some(&toolbar));
        let teach = Rc::new(TeachDialog {
            ctx: ctx.clone(),
            dialog,
            project: project.to_string(),
            body,
            editing: RefCell::default(),
            refused: Cell::new(false),
            drawn: Cell::new(0),
            wanted: RefCell::default(),
        });
        ctx.controller.load_teach(project, false);
        teach.sync(&ctx.controller.snapshot());
        teach.dialog.present(Some(parent));
        teach
    }

    /// Draws again when something of the project changed.
    pub fn sync(self: &Rc<Self>, state: &AppState) {
        let view = state.teach.get(&self.project);
        let problem = state.teach_problems.get(&self.project);
        let drafts: Vec<(bool, Option<String>)> = {
            let model = self.ctx.teach.borrow();
            view.iter()
                .flat_map(|v| &v.entries)
                .map(|e| {
                    let error = model.error(&self.project, &e.id).map(str::to_string);
                    (model.is_busy(&self.project, &e.id), error)
                })
                .collect()
        };
        let sig = signature(&(
            view,
            problem,
            drafts,
            &*self.editing.borrow(),
            self.refused.get(),
        ));
        if sig == self.drawn.get() {
            return;
        }
        self.drawn.set(sig);
        let held = self.held();
        // Let go first: GTK keeps a removed widget as the focus and then drops the next one.
        if let Some(root) = self.dialog.root().filter(|_| held.is_some()) {
            root.set_focus(None::<&gtk::Widget>);
        }
        self.draw(state, view, problem);
        let held = self
            .wanted
            .take()
            .map(|name| Held { name, place: None })
            .or(held);
        if let Some(held) = held {
            self.give_back(held);
        }
    }

    /// Where the keyboard is: the name of the widget, and the cursor of a field.
    fn held(&self) -> Option<Held> {
        let mut widget = self.dialog.root()?.focus()?;
        if !widget.is_ancestor(&self.body) {
            return None;
        }
        loop {
            let name = widget.widget_name();
            if name.starts_with("sy-teach-") {
                let place = widget.downcast_ref::<gtk::Entry>().map(|field| {
                    let at = field.position();
                    field.selection_bounds().unwrap_or((at, at))
                });
                return Some(Held {
                    name: name.to_string(),
                    place,
                });
            }
            widget = widget.parent()?;
        }
    }

    /// To the widget of the same name; without one that takes it, to its entry.
    fn give_back(&self, held: Held) {
        let body: gtk::Widget = self.body.clone().upcast();
        let took = find(&body, &held.name).is_some_and(|widget| {
            match widget.downcast_ref::<gtk::Entry>() {
                Some(field) => {
                    let took = field.grab_focus_without_selecting();
                    let (from, to) = held.place.unwrap_or((-1, -1));
                    match from == to {
                        true => field.set_position(from),
                        false => field.select_region(from, to),
                    }
                    took
                }
                None => widget.is_sensitive() && widget.grab_focus(),
            }
        });
        let entry = held.name.splitn(4, '-').nth(3);
        if let Some(card) = entry
            .filter(|_| !took)
            .and_then(|id| find(&body, &format!("sy-teach-entry-{id}")))
        {
            card.child_focus(gtk::DirectionType::TabForward);
        }
    }

    fn draw(self: &Rc<Self>, state: &AppState, view: Option<&TeachView>, problem: Option<&String>) {
        clear_box(&self.body);

        let head = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let title = words(&format!(
            "What agents should know: {}",
            project_title(state, &self.project)
        ));
        title.set_widget_name("sy-teach-title");
        title.add_css_class("title-4");
        // Selectable text takes the keyboard when the dialog opens, and shows as selected.
        title.set_selectable(false);
        title.set_hexpand(true);
        head.append(&title);
        let looking = view.is_some_and(|v| v.state == TeachState::Looking);
        let again = gtk::Button::with_label("Look again");
        again.set_widget_name("sy-teach-look");
        again.set_valign(gtk::Align::Start);
        again.set_sensitive(!looking && state.is_connected());
        let (ctx, project) = (self.ctx.clone(), self.project.clone());
        again.connect_clicked(move |_| ctx.controller.load_teach(&project, true));
        head.append(&again);
        self.body.append(&head);
        self.body.append(&quiet(
            "Conversations are read on this computer; the short messages chosen go, through \
             your own login, to the provider that already has them.",
        ));
        let days = view.map(|v| v.days).filter(|d| *d > 0).unwrap_or(30);
        let heading = dim_label(&format!(
            "You said this more than once \u{b7} last {days} days"
        ));
        heading.add_css_class("caption-heading");
        self.body.append(&heading);
        for reason in [problem, view.and_then(|v| v.problem.as_ref())]
            .into_iter()
            .flatten()
        {
            let line = words(reason);
            line.add_css_class("error");
            self.body.append(&line);
        }
        for note in view.iter().flat_map(|v| &v.notes) {
            self.body.append(&quiet(note));
        }

        let entries = view.map_or(&[][..], |v| v.entries.as_slice());
        let (refused, shown): (Vec<&TeachEntry>, Vec<&TeachEntry>) = entries
            .iter()
            .partition(|e| e.state == TeachEntryState::Refused);
        if shown.is_empty() {
            let empty = quiet(match view.map(|v| v.state) {
                None | Some(TeachState::Looking) => "Looking\u{2026}",
                Some(TeachState::Failed) => "The last look did not work.",
                Some(TeachState::Idle) => "Nothing you said more than once.",
            });
            empty.set_widget_name("sy-teach-empty");
            self.body.append(&empty);
        }
        for entry in shown {
            self.body.append(&self.card(entry));
        }

        let show = gtk::Button::with_label(match self.refused.get() {
            true => "Hide refused",
            false => "Show refused",
        });
        show.set_widget_name("sy-teach-refused");
        show.add_css_class("flat");
        show.set_halign(gtk::Align::Start);
        let weak = Rc::downgrade(self);
        show.connect_clicked(move |_| {
            if let Some(teach) = weak.upgrade() {
                teach.refused.set(!teach.refused.get());
                teach.sync(&teach.ctx.controller.snapshot());
            }
        });
        self.body.append(&show);
        if !self.refused.get() {
            return;
        }
        if refused.is_empty() {
            self.body.append(&quiet("Nothing was refused."));
        }
        for entry in refused {
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            let line = words(&entry.line);
            line.set_hexpand(true);
            row.append(&line);
            let again = gtk::Button::with_label("Propose again");
            again.set_widget_name(&format!("sy-teach-again-{}", entry.id));
            again.set_sensitive(!self.ctx.teach.borrow().is_busy(&self.project, &entry.id));
            let (weak, id) = (Rc::downgrade(self), entry.id.clone());
            again.connect_clicked(move |_| {
                if let Some(teach) = weak.upgrade() {
                    teach.refuse(&id, true);
                }
            });
            row.append(&again);
            self.body.append(&row);
        }
    }

    fn card(self: &Rc<Self>, entry: &TeachEntry) -> gtk::Box {
        let card = gtk::Box::new(gtk::Orientation::Vertical, 6);
        card.set_widget_name(&format!("sy-teach-entry-{}", entry.id));
        card.add_css_class("sy-writing");
        let (line, busy, error) = {
            let model = self.ctx.teach.borrow();
            (
                model.line(&self.project, entry),
                model.is_busy(&self.project, &entry.id),
                model.error(&self.project, &entry.id).map(str::to_string),
            )
        };
        let top = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let said = words(&format!("\u{201c}{}\u{201d}", entry.said));
        said.set_hexpand(true);
        top.append(&said);
        let who = dim_label(&agents(entry.conversations));
        who.set_valign(gtk::Align::Start);
        top.append(&who);
        card.append(&top);

        let open = entry.state == TeachEntryState::Open;
        let editing = open && self.editing.borrow().contains(&entry.id);
        let add = gtk::Button::with_label(if busy {
            "Adding\u{2026}"
        } else {
            "Add to CLAUDE.md and AGENTS.md"
        });
        add.set_widget_name(&format!("sy-teach-add-{}", entry.id));
        add.add_css_class("suggested-action");
        add.set_sensitive(!busy && !line.trim().is_empty());
        if editing {
            let field = gtk::Entry::new();
            field.set_widget_name(&format!("sy-teach-line-{}", entry.id));
            field.set_max_length(200);
            field.add_css_class("monospace");
            field.set_text(&line);
            field.update_property(&[gtk::accessible::Property::Label("Line for the files")]);
            let (weak, of, add) = (Rc::downgrade(self), entry.clone(), add.clone());
            field.connect_changed(move |field| {
                if let Some(teach) = weak.upgrade() {
                    let typed = field.text();
                    add.set_sensitive(!typed.trim().is_empty());
                    teach
                        .ctx
                        .teach
                        .borrow_mut()
                        .set_line(&teach.project, &of, &typed);
                }
            });
            card.append(&field);
        } else {
            let text = words(&format!("+ {line}"));
            text.add_css_class("monospace");
            card.append(&text);
        }
        if let Some(said) = state_words(entry) {
            let state = words(&said);
            state.add_css_class("heading");
            card.append(&state);
        }
        if matches!(
            entry.state,
            TeachEntryState::PullRequest | TeachEntryState::Branch
        ) {
            card.append(&quiet("Agents started after the merge know the line."));
        }
        // The commit is there and the push or the pull request is not: adding again does those.
        let unpushed = entry.state == TeachEntryState::Branch && error.is_some();
        if let Some(error) = error {
            let line = words(&error);
            line.add_css_class("error");
            card.append(&line);
        }

        let buttons = wrap_box(8, 8);
        if unpushed {
            let push = gtk::Button::with_label("Push and open a pull request");
            push.set_widget_name(&format!("sy-teach-push-{}", entry.id));
            push.set_sensitive(!busy);
            let (weak, of) = (Rc::downgrade(self), entry.clone());
            push.connect_clicked(move |_| {
                if let Some(teach) = weak.upgrade() {
                    teach.add(&of);
                }
            });
            buttons.append(&push);
        }
        if open {
            let (weak, of) = (Rc::downgrade(self), entry.clone());
            add.connect_clicked(move |_| {
                if let Some(teach) = weak.upgrade() {
                    teach.add(&of);
                }
            });
            buttons.append(&add);
            if !editing {
                let edit = gtk::Button::with_label("Edit");
                edit.set_widget_name(&format!("sy-teach-edit-{}", entry.id));
                edit.set_sensitive(!busy);
                let (weak, id) = (Rc::downgrade(self), entry.id.clone());
                edit.connect_clicked(move |_| {
                    if let Some(teach) = weak.upgrade() {
                        teach.editing.borrow_mut().insert(id.clone());
                        teach.wanted.replace(Some(format!("sy-teach-line-{id}")));
                        teach.sync(&teach.ctx.controller.snapshot());
                    }
                });
                buttons.append(&edit);
            }
            let no = gtk::Button::with_label("No");
            no.set_widget_name(&format!("sy-teach-no-{}", entry.id));
            no.add_css_class("flat");
            no.set_sensitive(!busy);
            let (weak, id) = (Rc::downgrade(self), entry.id.clone());
            no.connect_clicked(move |_| {
                if let Some(teach) = weak.upgrade() {
                    teach.refuse(&id, false);
                }
            });
            buttons.append(&no);
        }
        if let Some(url) = entry.pull_url.clone().filter(|u| u.starts_with("https://")) {
            let see = gtk::Button::with_label("Open pull request");
            see.set_widget_name(&format!("sy-teach-pull-{}", entry.id));
            see.add_css_class("flat");
            see.set_tooltip_text(Some(&url));
            see.connect_clicked(move |_| open_uri(&url));
            buttons.append(&see);
        }
        card.append(&buttons);
        card
    }

    fn add(self: &Rc<Self>, entry: &TeachEntry) {
        if !self.ctx.controller.snapshot().is_connected() {
            return;
        }
        let params = self.ctx.teach.borrow_mut().begin_add(&self.project, entry);
        if let Some(params) = params {
            self.change(method::TEACH_ADD, &entry.id, json!(params));
        }
    }

    fn refuse(self: &Rc<Self>, id: &str, undo: bool) {
        if !self.ctx.controller.snapshot().is_connected() {
            return;
        }
        let params = self
            .ctx
            .teach
            .borrow_mut()
            .begin_refuse(&self.project, id, undo);
        if let Some(params) = params {
            self.change(method::TEACH_REFUSE, id, json!(params));
        }
    }

    fn change(self: &Rc<Self>, method: &'static str, id: &str, params: Value) {
        self.sync(&self.ctx.controller.snapshot());
        let (controller, ctx, weak) = (
            self.ctx.controller.clone(),
            self.ctx.clone(),
            Rc::downgrade(self),
        );
        let (project, id) = (self.project.clone(), id.to_string());
        on_main(
            move |done| controller.change_teach(method, params, done),
            move |result: RpcResult<()>| {
                ctx.teach
                    .borrow_mut()
                    .done(&project, &id, result.as_ref().map(|_| ()));
                if let Some(teach) = weak.upgrade() {
                    if result.is_ok() {
                        teach.editing.borrow_mut().remove(&id);
                    }
                    teach.sync(&ctx.controller.snapshot());
                }
            },
        );
    }
}
