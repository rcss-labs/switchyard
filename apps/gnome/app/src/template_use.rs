//! The templates where an agent is started: the cards, "Empty" first, a field for every blank the
//! ticket did not fill, and the message as it will be sent.

use crate::ctx::Ctx;
use crate::template_editor::{message_label, show_message};
use crate::util::*;
use adw::prelude::*;
use app_core::api_types::Template;
use app_core::templates::{parts, summary, Fill};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use switchyard_proto::*;

type Picked = Rc<dyn Fn(Option<&Template>)>;

pub struct TemplatePart {
    /// The cards.
    pub cards: gtk::Grid,
    /// The blanks and the message, shown while a template is chosen.
    pub filled: gtk::Box,
    list: Vec<Template>,
    item: Option<SourceItem>,
    buttons: Vec<(Option<String>, gtk::ToggleButton)>,
    blanks: gtk::Box,
    preview: gtk::Label,
    message_title: gtk::Label,
    chosen: Cell<bool>,
    /// The chosen template's, or the last one's while "Empty" is chosen: what was typed stays.
    fill: RefCell<Option<Fill>>,
    picked: RefCell<Option<Picked>>,
    changed: RefCell<Option<Rc<dyn Fn()>>>,
}

fn card(name: &str, line: &str, color: Option<&str>) -> gtk::ToggleButton {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let dot = swatch(&format!("sy-project-{}", color.unwrap_or("none")));
    dot.set_valign(gtk::Align::Start);
    dot.set_margin_top(4);
    row.append(&dot);
    let words = gtk::Box::new(gtk::Orientation::Vertical, 0);
    for (text, css) in [(name, "heading"), (line, "caption")] {
        let l = label(text);
        l.set_ellipsize(gtk::pango::EllipsizeMode::End);
        l.set_max_width_chars(18);
        l.add_css_class(css);
        words.append(&l);
    }
    row.append(&words);
    let button = gtk::ToggleButton::new();
    button.set_child(Some(&row));
    button.set_hexpand(true);
    button.set_tooltip_text(Some(name));
    button.update_property(&[gtk::accessible::Property::Label(name)]);
    button
}

impl TemplatePart {
    /// None when there is nothing to offer: an older Core, or no templates.
    pub fn new(ctx: &Rc<Ctx>, item: Option<SourceItem>) -> Option<Rc<TemplatePart>> {
        let state = ctx.controller.snapshot();
        let list = state.templates.loaded()?.to_vec();
        if list.is_empty() {
            return None;
        }
        let cards = gtk::Grid::new();
        cards.set_column_spacing(8);
        cards.set_row_spacing(8);
        cards.set_column_homogeneous(true);
        let mut buttons: Vec<(Option<String>, gtk::ToggleButton)> = vec![];
        let empty = card("Empty", "Start from nothing", None);
        empty.set_widget_name("sy-card-empty");
        empty.set_active(true);
        buttons.push((None, empty));
        for t in &list {
            let button = card(&t.name, &summary(t), Some(&t.color));
            button.set_widget_name(&format!("sy-card-{}", t.id));
            button.set_group(Some(&buttons[0].1));
            buttons.push((Some(t.id.clone()), button));
        }
        for (at, (_, button)) in buttons.iter().enumerate() {
            cards.attach(button, at as i32 % 3, at as i32 / 3, 1, 1);
        }
        let filled = gtk::Box::new(gtk::Orientation::Vertical, 8);
        let blanks = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let message_title = dim_label("First message");
        message_title.add_css_class("caption-heading");
        let preview = message_label();
        filled.append(&blanks);
        filled.append(&message_title);
        filled.append(&preview);
        filled.set_visible(false);

        let part = Rc::new(TemplatePart {
            cards,
            filled,
            list,
            item,
            buttons,
            blanks,
            preview,
            message_title,
            chosen: Cell::new(false),
            fill: RefCell::default(),
            picked: RefCell::default(),
            changed: RefCell::default(),
        });
        for (id, button) in &part.buttons {
            let (weak, id) = (Rc::downgrade(&part), id.clone());
            button.connect_toggled(move |b| {
                if let Some(part) = weak.upgrade().filter(|_| b.is_active()) {
                    part.apply(id.as_deref());
                }
            });
        }
        Some(part)
    }

    /// Runs when another card is chosen: the sheet takes over what the template says.
    pub fn connect_picked(&self, picked: impl Fn(Option<&Template>) + 'static) {
        *self.picked.borrow_mut() = Some(Rc::new(picked));
    }

    /// Runs after a card was chosen and after a blank was typed into.
    pub fn connect_changed(&self, changed: impl Fn() + 'static) {
        *self.changed.borrow_mut() = Some(Rc::new(changed));
    }

    pub fn choose(&self, id: &str) {
        let button = self
            .buttons
            .iter()
            .find(|(i, _)| i.as_deref() == Some(id))
            .map(|(_, b)| b.clone());
        if let Some(button) = button {
            button.set_active(true);
        }
    }

    /// What the chosen template sends; None for "Empty".
    pub fn fill(&self) -> Option<Fill> {
        self.fill.borrow().clone().filter(|_| self.chosen.get())
    }

    pub fn is_complete(&self) -> bool {
        self.fill().is_none_or(|f| f.is_complete())
    }

    fn apply(self: &Rc<Self>, id: Option<&str>) {
        let template = self.list.iter().find(|t| Some(t.id.as_str()) == id);
        self.chosen.set(template.is_some());
        if let Some(t) = template {
            let next = Fill::new(t, self.item.as_ref(), self.fill.borrow().as_ref());
            *self.fill.borrow_mut() = Some(next);
        }
        self.build_blanks();
        self.filled.set_visible(template.is_some());
        let picked = self.picked.borrow().clone();
        if let Some(picked) = picked {
            picked(template);
        }
        self.changed();
    }

    /// A field per blank, holding what was typed for that name before.
    fn build_blanks(self: &Rc<Self>) {
        clear_box(&self.blanks);
        let Some(fill) = self.fill() else {
            return;
        };
        let names = fill.blanks();
        if names.is_empty() {
            return;
        }
        let fields = group("", "");
        for name in names {
            let mut title = name.chars();
            let title: String = title
                .next()
                .map(|c| c.to_uppercase().chain(title).collect())
                .unwrap_or_default();
            let row = adw::EntryRow::new();
            row.set_use_markup(false);
            row.set_title(&title);
            row.set_text(fill.values.get(&name).map_or("", String::as_str));
            row.set_widget_name(&format!("sy-blank-{name}"));
            let weak = Rc::downgrade(self);
            row.connect_changed(move |row| {
                let Some(part) = weak.upgrade() else {
                    return;
                };
                if let Some(fill) = part.fill.borrow_mut().as_mut() {
                    fill.values.insert(name.clone(), row.text().to_string());
                }
                part.changed();
            });
            fields.add(&row);
        }
        self.blanks.append(&fields);
    }

    /// The preview, once per change.
    fn changed(&self) {
        if let Some(fill) = self.fill() {
            let message = parts(&fill.template.first_prompt, &fill.filled());
            let written = !fill.template.first_prompt.is_empty();
            self.message_title.set_visible(written);
            self.preview.set_visible(written);
            show_message(&self.preview, &message);
        }
        let changed = self.changed.borrow().clone();
        if let Some(changed) = changed {
            changed();
        }
    }
}
