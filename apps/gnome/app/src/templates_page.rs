//! Settings, Templates: the list at the left, the one chosen at the right. What is edited lives in
//! `Ctx`, so it is still there after another page was shown.

use crate::ctx::Ctx;
use crate::template_editor::Editor;
use crate::util::*;
use adw::prelude::*;
use app_core::api_types::Template;
use app_core::state::AppState;
use app_core::templates::{blank_template, summary, Import, Row};
use gtk::glib;
use serde_json::json;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use switchyard_proto::*;

pub struct TemplatesPage {
    pub root: gtk::Box,
    ctx: Rc<Ctx>,
    list: gtk::ListBox,
    /// The rows on show, so the list is built again only when one of them changed.
    rows: RefCell<Vec<Row>>,
    selecting: Cell<bool>,
    editor: Rc<Editor>,
    editing: gtk::Box,
    none: adw::StatusPage,
    older: adw::StatusPage,
    split: adw::BreakpointBin,
    undo_bar: gtk::Box,
    undo_text: gtk::Label,
    report: gtk::Label,
    problem: gtk::Label,
    save: gtk::Button,
    revert: gtk::Button,
    duplicate: gtk::Button,
    delete: gtk::Button,
    export: gtk::Button,
}

fn named_button(name: &str, button: gtk::Button) -> gtk::Button {
    button.set_widget_name(name);
    button
}

fn status(title: &str, description: &str) -> adw::StatusPage {
    let page = adw::StatusPage::new();
    page.set_icon_name(Some("view-grid-symbolic"));
    page.set_title(title);
    page.set_description(Some(description));
    page.set_hexpand(true);
    page.set_vexpand(true);
    page
}

impl TemplatesPage {
    pub fn new(ctx: Rc<Ctx>) -> Rc<TemplatesPage> {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let split = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        split.set_vexpand(true);

        let side = gtk::Box::new(gtk::Orientation::Vertical, 0);
        side.set_size_request(270, -1);
        // The list keeps its width; the editor takes the rest.
        side.set_hexpand(false);
        let list = gtk::ListBox::new();
        list.set_widget_name("sy-template-list");
        list.add_css_class("navigation-sidebar");
        side.append(&scrolled(&list));
        let undo_bar = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        undo_bar.add_css_class("toolbar");
        let undo_text = label("");
        undo_text.set_hexpand(true);
        undo_text.set_ellipsize(gtk::pango::EllipsizeMode::End);
        let undo = named_button("sy-template-undo", gtk::Button::with_label("Undo"));
        undo_bar.append(&undo_text);
        undo_bar.append(&undo);
        side.append(&undo_bar);
        let report = dim_label("");
        report.set_widget_name("sy-template-report");
        report.set_wrap(true);
        report.set_margin_start(12);
        report.set_margin_end(12);
        report.set_visible(false);
        side.append(&report);
        side.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
        let bar = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        bar.add_css_class("toolbar");
        let add = named_button(
            "sy-template-add",
            icon_button("list-add-symbolic", "Add a template"),
        );
        let duplicate = named_button(
            "sy-template-duplicate",
            icon_button("edit-copy-symbolic", "Duplicate"),
        );
        let delete = named_button(
            "sy-template-delete",
            icon_button("user-trash-symbolic", "Delete"),
        );
        let import = gtk::Button::with_label("Import\u{2026}");
        let export = gtk::Button::with_label("Export\u{2026}");
        let gap = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        gap.set_hexpand(true);
        for w in [
            add.upcast_ref::<gtk::Widget>(),
            duplicate.upcast_ref(),
            delete.upcast_ref(),
            gap.upcast_ref(),
            import.upcast_ref(),
            export.upcast_ref(),
        ] {
            bar.append(w);
        }
        side.append(&bar);
        split.append(&side);
        let between = gtk::Separator::new(gtk::Orientation::Vertical);
        split.append(&between);

        let editor = Editor::new(&ctx);
        let editing = gtk::Box::new(gtk::Orientation::Vertical, 0);
        editing.set_hexpand(true);
        editing.append(&scrolled(&clamped(&editor.root, 760)));
        editing.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
        let footer = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        footer.add_css_class("toolbar");
        let problem = label("");
        problem.set_widget_name("sy-template-problem");
        problem.add_css_class("error");
        problem.set_wrap(true);
        problem.set_hexpand(true);
        let revert = named_button("sy-template-revert", gtk::Button::with_label("Revert"));
        let save = named_button("sy-template-save", gtk::Button::with_label("Save"));
        save.add_css_class("suggested-action");
        footer.append(&problem);
        footer.append(&revert);
        footer.append(&save);
        editing.append(&footer);
        split.append(&editing);
        let none = status("No template chosen", "Choose one, or add one with +.");
        split.append(&none);
        let older = status("No templates", "This needs a newer Switchyard Core.");
        // In a narrow window the list goes above the editor.
        let narrow = adw::Breakpoint::new(adw::BreakpointCondition::new_length(
            adw::BreakpointConditionLengthType::MaxWidth,
            760.0,
            adw::LengthUnit::Px,
        ));
        let (across, down) = (
            gtk::Orientation::Horizontal.to_value(),
            gtk::Orientation::Vertical.to_value(),
        );
        narrow.add_setter(&split, "orientation", Some(&down));
        narrow.add_setter(&between, "orientation", Some(&across));
        narrow.add_setter(&side, "width-request", Some(&(-1).to_value()));
        narrow.add_setter(&side, "height-request", Some(&200.to_value()));
        let bin = adw::BreakpointBin::new();
        bin.set_size_request(320, 200);
        bin.set_vexpand(true);
        bin.set_child(Some(&split));
        bin.add_breakpoint(narrow);
        let split = bin;
        root.append(&split);
        root.append(&older);

        let page = Rc::new(TemplatesPage {
            root,
            ctx,
            list,
            rows: RefCell::default(),
            selecting: Cell::new(false),
            editor,
            editing,
            none,
            older,
            split,
            undo_bar,
            undo_text,
            report,
            problem,
            save,
            revert,
            duplicate,
            delete,
            export,
        });

        page.on(&add, |page| {
            page.ctx.templates.borrow_mut().add(blank_template());
            page.draw();
        });
        page.on(&page.save.clone(), |page| page.save_chosen());
        page.on(&page.revert.clone(), |page| {
            let chosen = page.chosen();
            if let Some(key) = chosen {
                page.ctx.templates.borrow_mut().revert(&key);
            }
            page.draw();
        });
        page.on(&page.delete.clone(), |page| page.delete_chosen());
        page.on(&undo, |page| page.undo());
        page.on(&page.duplicate.clone(), |page| page.duplicate_chosen());
        page.on(&page.export.clone(), |page| page.export_file());
        page.on(&import, |page| page.import_file());
        let weak = Rc::downgrade(&page);
        page.list.connect_row_selected(move |_, row| {
            let (Some(page), Some(row)) = (weak.upgrade(), row) else {
                return;
            };
            if !page.selecting.get() {
                page.ctx.templates.borrow_mut().selection = Some(row.widget_name().to_string());
                page.draw();
            }
        });
        let weak = Rc::downgrade(&page);
        page.editor.connect_edited(move |template| {
            let Some(page) = weak.upgrade() else {
                return;
            };
            let chosen = page.chosen();
            if let Some(key) = chosen {
                page.ctx.templates.borrow_mut().edit(&key, template);
            }
            page.draw();
        });
        page
    }

    fn on(self: &Rc<Self>, button: &gtk::Button, act: impl Fn(&Rc<Self>) + 'static) {
        let weak = Rc::downgrade(self);
        button.connect_clicked(move |_| {
            if let Some(page) = weak.upgrade() {
                act(&page);
            }
        });
    }

    fn chosen(&self) -> Option<String> {
        self.ctx.templates.borrow().selection.clone()
    }

    pub fn refresh(self: &Rc<Self>, state: &AppState) {
        crate::tickets::sync(&self.ctx, state);
        let offered = crate::tickets::offered(state);
        self.split.set_visible(offered);
        self.older.set_visible(!offered);
        let why = match &state.templates {
            app_core::state::Remote::Failed(reason) => {
                format!("The templates could not be read: {reason}")
            }
            _ => "This needs a newer Switchyard Core.".to_string(),
        };
        // The description is markup, and the reason comes from outside.
        self.older
            .set_description(Some(&glib::markup_escape_text(&why)));
        self.draw_with(state);
    }

    fn draw(self: &Rc<Self>) {
        self.draw_with(&self.ctx.controller.snapshot());
    }

    fn draw_with(self: &Rc<Self>, state: &AppState) {
        let (rows, selection, problem, gone, shown, unsaved, saving) = {
            let editing = self.ctx.templates.borrow();
            let selection = editing.selection.clone();
            let key = selection.clone().unwrap_or_default();
            (
                editing.rows(),
                selection,
                editing.problem.clone(),
                editing.undo_name(),
                editing.shown(&key).cloned(),
                editing.is_unsaved(&key),
                editing.is_saving(&key),
            )
        };
        if *self.rows.borrow() != rows {
            self.selecting.set(true);
            let before = self.rows.borrow().clone();
            let same = before
                .iter()
                .map(|r| &r.key)
                .eq(rows.iter().map(|r| &r.key));
            if same {
                // The rows stay, and with them the keyboard: only their words change.
                for (at, row) in rows.iter().enumerate() {
                    let shown = self.list.row_at_index(at as i32);
                    if let Some(shown) = shown.filter(|_| before[at] != *row) {
                        shown.set_child(Some(&self.content(row)));
                    }
                }
            } else {
                let focused = self.list.focus_child().map(|c| c.widget_name());
                clear_list(&self.list);
                for row in &rows {
                    let made = self.row(row);
                    self.list.append(&made);
                    if focused.as_ref() == Some(&made.widget_name()) {
                        made.grab_focus();
                    }
                }
            }
            *self.rows.borrow_mut() = rows.clone();
            self.selecting.set(false);
        }
        let row = rows
            .iter()
            .position(|r| Some(&r.key) == selection.as_ref())
            .and_then(|at| self.list.row_at_index(at as i32));
        self.selecting.set(true);
        self.list.select_row(row.as_ref());
        self.selecting.set(false);

        self.editing.set_visible(shown.is_some());
        self.none.set_visible(shown.is_none());
        if let Some(t) = &shown {
            self.editor.show(t, state);
        }
        self.problem.set_text(problem.as_deref().unwrap_or(""));
        let named = shown.as_ref().is_some_and(|t| !t.name.trim().is_empty());
        self.save.set_sensitive(unsaved && !saving && named);
        self.revert.set_sensitive(unsaved);
        self.duplicate.set_sensitive(shown.is_some());
        self.delete.set_sensitive(shown.is_some() && !saving);
        self.export
            .set_sensitive(!self.ctx.templates.borrow().list().is_empty());
        self.undo_bar.set_visible(gone.is_some());
        if let Some(name) = gone {
            self.undo_text
                .set_text(&format!("Deleted \u{201c}{name}\u{201d}"));
        }
    }

    fn content(&self, row: &Row) -> gtk::Box {
        let line = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        line.append(&swatch(&format!("sy-project-{}", row.template.color)));
        let words = gtk::Box::new(gtk::Orientation::Vertical, 0);
        words.set_hexpand(true);
        let name = match row.template.name.is_empty() {
            true => "New template",
            false => &row.template.name,
        };
        for (text, css) in [(name.to_string(), ""), (summary(&row.template), "caption")] {
            let l = label(&text);
            l.set_ellipsize(gtk::pango::EllipsizeMode::End);
            l.set_max_width_chars(20);
            if !css.is_empty() {
                l.add_css_class(css);
                l.add_css_class("dim-label");
            }
            words.append(&l);
        }
        line.append(&words);
        if row.unsaved {
            let dot = gtk::Box::new(gtk::Orientation::Horizontal, 0);
            dot.add_css_class("sy-dot");
            dot.add_css_class("state-waiting");
            dot.set_valign(gtk::Align::Center);
            dot.set_widget_name("sy-unsaved");
            dot.set_tooltip_text(Some("Not saved"));
            line.append(&dot);
        }
        line
    }

    fn row(self: &Rc<Self>, row: &Row) -> gtk::ListBoxRow {
        let out = gtk::ListBoxRow::new();
        out.set_child(Some(&self.content(row)));
        out.set_widget_name(&row.key);
        // Only saved templates have a place to be moved to.
        if self
            .ctx
            .templates
            .borrow()
            .list()
            .iter()
            .any(|t| t.id == row.key)
        {
            self.sortable(&out, &row.key);
        }
        out
    }

    /// Drag a row to another place; Alt+Up and Alt+Down do the same from the keyboard.
    fn sortable(self: &Rc<Self>, row: &gtk::ListBoxRow, id: &str) {
        let drag = gtk::DragSource::new();
        drag.set_actions(gtk::gdk::DragAction::MOVE);
        let moved = id.to_string();
        drag.connect_prepare(move |_, _, _| {
            Some(gtk::gdk::ContentProvider::for_value(&moved.to_value()))
        });
        row.add_controller(drag);
        let drop = gtk::DropTarget::new(glib::Type::STRING, gtk::gdk::DragAction::MOVE);
        let (weak, onto) = (Rc::downgrade(self), id.to_string());
        drop.connect_drop(move |_, value, _, _| {
            let (Some(page), Ok(moved)) = (weak.upgrade(), value.get::<String>()) else {
                return false;
            };
            let at = page.place(&onto);
            // Not now: the list is rebuilt, and the drag is still on one of its rows.
            glib::idle_add_local_once(move || page.move_to(&moved, at));
            true
        });
        row.add_controller(drop);
        let keys = gtk::EventControllerKey::new();
        let (weak, id) = (Rc::downgrade(self), id.to_string());
        keys.connect_key_pressed(move |_, key, _, mods| {
            let step: isize = match key {
                gtk::gdk::Key::Up => -1,
                gtk::gdk::Key::Down => 1,
                _ => return glib::Propagation::Proceed,
            };
            let Some(page) = weak.upgrade() else {
                return glib::Propagation::Proceed;
            };
            if !mods.contains(gtk::gdk::ModifierType::ALT_MASK) {
                return glib::Propagation::Proceed;
            }
            let at = page.place(&id).saturating_add_signed(step);
            let id = id.clone();
            glib::idle_add_local_once(move || page.move_to(&id, at));
            glib::Propagation::Stop
        });
        row.add_controller(keys);
    }

    fn place(&self, id: &str) -> usize {
        let editing = self.ctx.templates.borrow();
        editing.list().iter().position(|t| t.id == id).unwrap_or(0)
    }

    pub fn move_to(self: &Rc<Self>, id: &str, at: usize) {
        let order = self.ctx.templates.borrow().moved(id, at);
        if let Some(order) = order {
            self.sort(order);
        }
    }

    fn sort(self: &Rc<Self>, ids: Vec<String>) {
        let weak = Rc::downgrade(self);
        self.ctx.call::<Vec<Template>>(
            method::TEMPLATES_SORT,
            json!({"ids": ids}),
            move |result| {
                if let Some(page) = weak.upgrade() {
                    page.ctx.handle(result, |_| {});
                    page.refresh(&page.ctx.controller.snapshot());
                }
            },
        );
    }

    /// `templates.save`, then `done` with the answer in words the page can show.
    fn write(
        self: &Rc<Self>,
        template: &Template,
        done: impl FnOnce(&Rc<Self>, Result<Template, String>) + 'static,
    ) {
        let weak = Rc::downgrade(self);
        self.ctx.call::<Template>(
            method::TEMPLATES_SAVE,
            json!({"template": template}),
            move |result| {
                if let Some(page) = weak.upgrade() {
                    done(&page, result.map_err(|e| e.user_message()));
                    page.refresh(&page.ctx.controller.snapshot());
                }
            },
        );
    }

    fn save_chosen(self: &Rc<Self>) {
        let Some(key) = self.chosen() else {
            return;
        };
        let Some(sent) = self.ctx.templates.borrow_mut().begin_save(&key) else {
            return;
        };
        self.draw();
        self.write(&sent.clone(), move |page, result| {
            page.ctx.templates.borrow_mut().saved(&key, &sent, result);
        });
    }

    fn delete_chosen(self: &Rc<Self>) {
        let Some(key) = self.chosen() else {
            return;
        };
        let id = self.ctx.templates.borrow_mut().begin_delete(&key);
        self.draw();
        let Some(id) = id else {
            return;
        };
        let weak = Rc::downgrade(self);
        self.ctx.call::<serde_json::Value>(
            method::TEMPLATES_DELETE,
            json!({"id": id}),
            move |result| {
                if let Some(page) = weak.upgrade() {
                    let result = result.map(|_| ()).map_err(|e| e.user_message());
                    page.ctx.templates.borrow_mut().deleted(&id, result);
                    page.refresh(&page.ctx.controller.snapshot());
                }
            },
        );
    }

    fn undo(self: &Rc<Self>) {
        let template = self.ctx.templates.borrow_mut().begin_undo();
        self.draw();
        let Some(template) = template else {
            return;
        };
        self.write(&template, |page, result| {
            let order = page.ctx.templates.borrow_mut().undone(result);
            if let Some(order) = order {
                page.sort(order);
            }
        });
    }

    fn duplicate_chosen(self: &Rc<Self>) {
        let copy = self
            .chosen()
            .and_then(|key| self.ctx.templates.borrow().duplicate(&key));
        if let Some(copy) = copy {
            self.write(&copy, |page, result| {
                let mut editing = page.ctx.templates.borrow_mut();
                match result {
                    Ok(saved) => editing.selection = Some(saved.id),
                    Err(problem) => editing.problem = Some(problem),
                }
            });
        }
    }

    fn say(&self, text: &str) {
        self.report.set_text(text);
        self.report.set_visible(true);
    }

    fn window(&self) -> Option<gtk::Window> {
        self.root.root().and_then(|r| r.downcast().ok())
    }

    fn file_dialog(&self, title: &str) -> gtk::FileDialog {
        let dialog = gtk::FileDialog::new();
        dialog.set_title(title);
        let filter = gtk::FileFilter::new();
        filter.set_name(Some("JSON"));
        filter.add_suffix("json");
        let filters = gtk::gio::ListStore::new::<gtk::FileFilter>();
        filters.append(&filter);
        dialog.set_filters(Some(&filters));
        dialog
    }

    fn export_file(self: &Rc<Self>) {
        let dialog = self.file_dialog("Export templates");
        dialog.set_initial_name(Some("switchyard-templates.json"));
        let weak = Rc::downgrade(self);
        dialog.save(
            self.window().as_ref(),
            gtk::gio::Cancellable::NONE,
            move |result| {
                let (Some(page), Ok(file)) = (weak.upgrade(), result) else {
                    return;
                };
                let Some(path) = file.path() else {
                    return;
                };
                let (text, count) = {
                    let editing = page.ctx.templates.borrow();
                    (editing.export(), editing.list().len())
                };
                match std::fs::write(path, text) {
                    Ok(()) => page.say(&format!("Saved {count} templates.")),
                    Err(e) => page.say(&e.to_string()),
                }
            },
        );
    }

    fn import_file(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.file_dialog("Import templates").open(
            self.window().as_ref(),
            gtk::gio::Cancellable::NONE,
            move |result| {
                let (Some(page), Ok(file)) = (weak.upgrade(), result) else {
                    return;
                };
                let Some(path) = file.path() else {
                    return;
                };
                match std::fs::read_to_string(path) {
                    Ok(text) => page.import(&text),
                    Err(e) => page.say(&e.to_string()),
                }
            },
        );
    }

    /// Adds one after the other, then says what happened.
    pub fn import(self: &Rc<Self>, text: &str) {
        let import = self.ctx.templates.borrow().import(text);
        self.add_next(Rc::new(import), 0, 0, String::new());
    }

    fn add_next(self: &Rc<Self>, import: Rc<Import>, at: usize, failed: usize, problem: String) {
        let Some(template) = import.add.get(at).cloned() else {
            self.say(&import.report(failed, &problem));
            return;
        };
        self.write(&template, move |page, result| {
            let (failed, problem) = match result {
                Ok(_) => (failed, problem),
                Err(problem) => (failed + 1, problem),
            };
            page.add_next(import, at + 1, failed, problem);
        });
    }
}
