//! The jump field: a field in the middle of the window over everything, which finds agents, inbox
//! items, actions and settings. What it finds is `app_core::jump`'s.

use crate::answering::Answering;
use crate::ctx::{Ctx, SettingsPage};
use crate::util::*;
use adw::prelude::*;
use app_core::jump::{preferred, results, JumpAction, JumpEntry};
use gtk::{gdk, glib, pango};
use std::cell::RefCell;
use std::rc::Rc;

type Run = Box<dyn Fn(JumpAction)>;

pub struct Jump {
    /// Over the whole window, hidden until asked for.
    pub root: gtk::Box,
    field: gtk::SearchEntry,
    list: gtk::ListBox,
    scroll: gtk::ScrolledWindow,
    ctx: Rc<Ctx>,
    answering: Rc<Answering>,
    run: Run,
    /// What is listed, and what had the keyboard before.
    entries: RefCell<Vec<JumpEntry>>,
    before: RefCell<Option<glib::WeakRef<gtk::Widget>>>,
}

impl Jump {
    pub fn new(
        ctx: Rc<Ctx>,
        answering: Rc<Answering>,
        run: impl Fn(JumpAction) + 'static,
    ) -> Rc<Jump> {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
        root.add_css_class("sy-jump-shade");
        root.set_visible(false);
        let card = gtk::Box::new(gtk::Orientation::Vertical, 0);
        card.add_css_class("sy-jump");
        card.set_widget_name("sy-jump");
        card.set_valign(gtk::Align::Start);
        card.set_margin_top(72);
        card.set_margin_start(16);
        card.set_margin_end(16);
        let field = gtk::SearchEntry::new();
        field.set_widget_name("sy-jump-field");
        field.set_placeholder_text(Some("Jump to an agent, a ticket or an action…"));
        field.add_css_class("sy-jump-field");
        card.append(&field);
        let list = gtk::ListBox::new();
        list.add_css_class("navigation-sidebar");
        list.set_selection_mode(gtk::SelectionMode::Single);
        let scroll = gtk::ScrolledWindow::new();
        scroll.set_hscrollbar_policy(gtk::PolicyType::Never);
        scroll.set_propagate_natural_height(true);
        scroll.set_max_content_height(440);
        scroll.set_child(Some(&list));
        card.append(&scroll);
        root.append(&clamped(&card, 600));

        let jump = Rc::new(Jump {
            root,
            field,
            list,
            scroll,
            ctx,
            answering,
            run: Box::new(run),
            entries: RefCell::default(),
            before: RefCell::default(),
        });
        let weak = Rc::downgrade(&jump);
        jump.field.connect_changed(move |_| {
            if let Some(jump) = weak.upgrade() {
                jump.fill(None);
            }
        });
        let weak = Rc::downgrade(&jump);
        jump.list.connect_row_activated(move |_, row| {
            if let Some(jump) = weak.upgrade() {
                jump.take(row.index() as usize);
            }
        });
        let keys = gtk::EventControllerKey::new();
        keys.set_name(Some("sy-jump-keys"));
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(&jump);
        keys.connect_key_pressed(move |_, key, _, _| {
            let Some(jump) = weak.upgrade() else {
                return glib::Propagation::Proceed;
            };
            match key {
                gdk::Key::Escape => jump.close(),
                gdk::Key::Down => jump.step(1),
                gdk::Key::Up => jump.step(-1),
                gdk::Key::Return | gdk::Key::KP_Enter => jump.activate(),
                _ => return glib::Propagation::Proceed,
            }
            glib::Propagation::Stop
        });
        jump.root.add_controller(keys);
        // A click beside the field closes it.
        let click = gtk::GestureClick::new();
        let weak = Rc::downgrade(&jump);
        click.connect_released(move |gesture, _, x, y| {
            let Some(jump) = weak.upgrade() else { return };
            let on_shade = gesture.widget().is_some_and(|shade| {
                shade
                    .pick(x, y, gtk::PickFlags::DEFAULT)
                    .is_none_or(|w| w == shade || !w.is_ancestor(&jump.scroll) && !jump.holds(&w))
            });
            if on_shade {
                jump.close();
            }
        });
        jump.root.add_controller(click);
        jump
    }

    /// Whether `widget` is part of the field's card.
    fn holds(&self, widget: &gtk::Widget) -> bool {
        self.field
            .parent()
            .is_some_and(|card| widget == &card || widget.is_ancestor(&card))
    }

    pub fn is_open(&self) -> bool {
        self.root.is_visible()
    }

    pub fn open(&self) {
        if !self.is_open() {
            let focus = self.root.root().and_then(|window| window.focus());
            *self.before.borrow_mut() = focus.map(|widget| widget.downgrade());
            self.root.set_visible(true);
        }
        self.field.set_text("");
        self.fill(None);
        self.field.grab_focus();
    }

    /// For screenshots.
    pub fn type_words(&self, words: &str) {
        self.field.set_text(words);
    }

    /// Gives the keyboard back to what had it.
    pub fn close(&self) {
        if !self.is_open() {
            return;
        }
        let before = self.before.borrow_mut().take().and_then(|w| w.upgrade());
        if let Some(before) = before.filter(|w| w.is_mapped()) {
            before.grab_focus();
        }
        self.root.set_visible(false);
    }

    /// Follows what Core says while the field is open; what was chosen stays chosen.
    pub fn refresh(&self) {
        if self.is_open() {
            self.fill(self.chosen());
        }
    }

    fn chosen(&self) -> Option<String> {
        let at = self.list.selected_row()?.index() as usize;
        self.entries.borrow().get(at).map(|e| e.id.clone())
    }

    fn fill(&self, keep: Option<String>) {
        let state = self.ctx.controller.snapshot();
        let recent = self.ctx.view.borrow().recent_agents.clone();
        let offered = SettingsPage::offered(&state);
        let settings: Vec<(&str, &str)> = offered
            .iter()
            .map(|page| (page.name(), page.title()))
            .collect();
        let found = results(&state, &self.field.text(), &recent, &settings, |id| {
            self.answering.can_type(id)
        });
        if *self.entries.borrow() == found && keep.is_some() {
            return;
        }
        let at = keep
            .and_then(|id| found.iter().position(|e| e.id == id))
            .or_else(|| preferred(&found));
        clear_list(&self.list);
        let mut group = None;
        for entry in &found {
            let row = row(entry);
            if group != Some(entry.group) {
                group = Some(entry.group);
                row.add_css_class("sy-jump-first");
            }
            self.list.append(&row);
        }
        // The heading of each group, over its first row.
        let titles: Vec<&str> = found.iter().map(|e| e.group.title()).collect();
        self.list.set_header_func(move |row, above| {
            let at = row.index() as usize;
            let new = above.is_none_or(|a| titles.get(a.index() as usize) != titles.get(at));
            let header = titles.get(at).filter(|_| new).map(|title| {
                let l = dim_label(title);
                l.add_css_class("caption-heading");
                l.add_css_class("sy-jump-group");
                l
            });
            row.set_header(header.as_ref());
        });
        *self.entries.borrow_mut() = found;
        if let Some(row) = at.and_then(|at| self.list.row_at_index(at as i32)) {
            self.list.select_row(Some(&row));
            self.show_row(&row);
        }
    }

    fn step(&self, by: i32) {
        let count = self.entries.borrow().len() as i32;
        if count == 0 {
            return;
        }
        let at = self.list.selected_row().map_or(0, |r| r.index() + by);
        if let Some(row) = self.list.row_at_index(at.rem_euclid(count)) {
            self.list.select_row(Some(&row));
            self.show_row(&row);
        }
    }

    /// The keyboard stays in the field, so the list is scrolled by hand.
    fn show_row(&self, row: &gtk::ListBoxRow) {
        let adjustment = self.scroll.vadjustment();
        if let Some(bounds) = row.compute_bounds(&self.list) {
            let (top, bottom) = (bounds.y() as f64, (bounds.y() + bounds.height()) as f64);
            adjustment.clamp_page(top - 24.0, bottom);
        }
    }

    pub fn activate(&self) {
        if let Some(row) = self.list.selected_row() {
            self.take(row.index() as usize);
        }
    }

    fn take(&self, at: usize) {
        let action = self.entries.borrow().get(at).map(|e| e.action.clone());
        if let Some(action) = action {
            // First the keyboard goes back: an action that stays on the screen leaves it there.
            self.close();
            (self.run)(action);
        }
    }
}

fn row(entry: &JumpEntry) -> gtk::ListBoxRow {
    let line = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    line.set_margin_top(6);
    line.set_margin_bottom(6);
    let words = gtk::Box::new(gtk::Orientation::Vertical, 2);
    words.set_hexpand(true);
    let title = label(&entry.title);
    title.set_ellipsize(pango::EllipsizeMode::End);
    words.append(&title);
    if let Some(command) = &entry.command {
        let command = label(&command.replace('\n', " "));
        command.add_css_class("monospace");
        command.add_css_class("caption");
        // A permission's command is shown whole, in as many lines as it takes.
        command.set_wrap(true);
        command.set_wrap_mode(pango::WrapMode::WordChar);
        command.set_lines(4);
        command.set_ellipsize(pango::EllipsizeMode::End);
        words.append(&command);
    }
    line.append(&words);
    let detail = dim_label(&entry.detail);
    detail.add_css_class("caption");
    detail.set_ellipsize(pango::EllipsizeMode::Start);
    detail.set_max_width_chars(28);
    line.append(&detail);
    let row = gtk::ListBoxRow::new();
    row.set_child(Some(&line));
    row.set_widget_name(&entry.id);
    row.update_property(&[gtk::accessible::Property::Label(&format!(
        "{} {}",
        entry.title, entry.detail
    ))]);
    row
}
