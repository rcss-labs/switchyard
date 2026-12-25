//! Several items picked in the Inbox: Ctrl and Shift click, the check box of a row, Space, and
//! what the right side offers while two or more are picked.

use crate::ctx::Ctx;
use crate::util::*;
use adw::prelude::*;
use app_core::startplan::Picks;
use app_core::state::AppState;
use serde_json::{json, Value};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use switchyard_proto::*;

type Changed = Rc<dyn Fn()>;

pub struct Multi {
    ctx: Rc<Ctx>,
    pub picks: RefCell<Picks>,
    /// Stands where the item's page stands while two or more are picked.
    pub pane: gtk::ScrolledWindow,
    column: gtk::Box,
    checks: RefCell<Vec<(String, gtk::CheckButton)>>,
    /// The ids of the list, for Shift.
    listed: RefCell<Vec<String>>,
    /// The item on screen.
    current: RefCell<Option<String>>,
    syncing: Cell<bool>,
    changed: RefCell<Option<Changed>>,
    drawn: Cell<u64>,
}

impl Multi {
    pub fn new(ctx: Rc<Ctx>) -> Rc<Multi> {
        let column = pref_page_box();
        let pane = scrolled(&clamped(&column, 760));
        pane.set_widget_name("sy-picked");
        pane.set_visible(false);
        Rc::new(Multi {
            ctx,
            picks: RefCell::default(),
            pane,
            column,
            checks: RefCell::default(),
            listed: RefCell::default(),
            current: RefCell::default(),
            syncing: Cell::new(false),
            changed: RefCell::default(),
            drawn: Cell::new(0),
        })
    }

    pub fn connect_changed(&self, changed: impl Fn() + 'static) {
        *self.changed.borrow_mut() = Some(Rc::new(changed));
    }

    pub fn many(&self) -> bool {
        self.picks.borrow().len() >= 2
    }

    fn told(&self) {
        let changed = self.changed.borrow().clone();
        if let Some(changed) = changed {
            changed();
        }
    }

    pub fn toggle(&self, id: &str) {
        self.picks.borrow_mut().toggle(id);
        self.told();
    }

    pub fn clear(&self) {
        if !self.picks.borrow().is_empty() {
            self.picks.borrow_mut().clear();
            self.told();
        }
    }

    /// A click with Ctrl or Shift held. False: an ordinary click.
    pub fn click(&self, id: &str, state: gtk::gdk::ModifierType) -> bool {
        let current = self.current.borrow().clone();
        if state.contains(gtk::gdk::ModifierType::SHIFT_MASK) {
            let listed = self.listed.borrow().clone();
            let current = current.as_deref();
            self.picks.borrow_mut().shift(id, current, &listed);
        } else if state.contains(gtk::gdk::ModifierType::CONTROL_MASK) {
            self.picks.borrow_mut().ctrl(id, current.as_deref());
        } else {
            return false;
        }
        self.told();
        true
    }

    /// The rows are about to be made anew.
    pub fn forget_rows(&self) {
        self.checks.borrow_mut().clear();
    }

    /// Puts the check box in front of a row's words.
    pub fn decorate(self: &Rc<Self>, row: &gtk::ListBoxRow, id: &str) {
        let Some(words) = row.child() else {
            return;
        };
        row.set_child(None::<&gtk::Widget>);
        let line = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let check = gtk::CheckButton::new();
        check.add_css_class("sy-pick");
        check.set_widget_name("sy-pick");
        check.set_valign(gtk::Align::Start);
        check.set_tooltip_text(Some("Select"));
        check.update_property(&[gtk::accessible::Property::Label("Select")]);
        check.set_active(self.picks.borrow().contains(id));
        let (weak, of) = (Rc::downgrade(self), id.to_string());
        check.connect_toggled(move |check| {
            let Some(multi) = weak.upgrade() else {
                return;
            };
            let differs = multi.picks.borrow().contains(&of) != check.is_active();
            if !multi.syncing.get() && differs {
                multi.toggle(&of);
            }
        });
        words.set_hexpand(true);
        line.append(&check);
        line.append(&words);
        row.set_child(Some(&line));
        let clicks = gtk::GestureClick::new();
        clicks.set_button(1);
        clicks.set_propagation_phase(gtk::PropagationPhase::Capture);
        let (weak, of) = (Rc::downgrade(self), id.to_string());
        clicks.connect_pressed(move |gesture, _, _, _| {
            let Some(multi) = weak.upgrade() else {
                return;
            };
            if multi.click(&of, gesture.current_event_state()) {
                gesture.set_state(gtk::EventSequenceState::Claimed);
            }
        });
        row.add_controller(clicks);
        self.checks.borrow_mut().push((id.to_string(), check));
    }

    /// Brings the check boxes and the pane in step with the picks and the list.
    pub fn show(
        self: &Rc<Self>,
        state: &AppState,
        items: &[SourceItem],
        current: Option<&str>,
        list: &gtk::ListBox,
    ) {
        let listed: Vec<String> = items.iter().map(|i| i.id.clone()).collect();
        self.picks.borrow_mut().prune(&listed);
        *self.listed.borrow_mut() = listed;
        *self.current.borrow_mut() = current.map(str::to_string);
        if self.picks.borrow().is_empty() {
            list.remove_css_class("sy-picking");
        } else {
            list.add_css_class("sy-picking");
        }
        self.syncing.set(true);
        let checks = self.checks.borrow().clone();
        for (id, check) in checks {
            check.set_active(self.picks.borrow().contains(&id));
        }
        self.syncing.set(false);
        self.pane.set_visible(self.many());
        if self.many() {
            self.draw(state, items);
        }
    }

    fn draw(self: &Rc<Self>, state: &AppState, items: &[SourceItem]) {
        let picked: Vec<&SourceItem> = {
            let picks = self.picks.borrow();
            items.iter().filter(|i| picks.contains(&i.id)).collect()
        };
        let offered = crate::tickets::offered(state);
        let signature = crate::ctx::signature(&(
            picked
                .iter()
                .map(|i| (&i.id, &i.title, &i.session_id, i.dismissed))
                .collect::<Vec<_>>(),
            offered,
            state.is_connected(),
        ));
        if self.drawn.replace(signature) == signature {
            return;
        }
        clear_box(&self.column);
        let title = label(&format!("{} selected", picked.len()));
        title.set_widget_name("sy-picked-title");
        title.add_css_class("title-1");
        self.column.append(&title);
        let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let free = picked.iter().filter(|i| i.session_id.is_none()).count();
        let start = gtk::Button::with_label(&match free {
            0 => "Start agents\u{2026}".to_string(),
            1 => "Start 1 agent".to_string(),
            n => format!("Start {n} agents"),
        });
        start.set_widget_name("sy-start-picked");
        start.add_css_class("suggested-action");
        // An older Core has neither templates nor this.
        start.set_visible(offered);
        let dismiss = gtk::Button::with_label("Dismiss");
        dismiss.set_widget_name("sy-dismiss-picked");
        dismiss.set_sensitive(picked.iter().any(|i| !i.dismissed));
        let clear = gtk::Button::with_label("Clear selection");
        clear.set_widget_name("sy-clear-picked");
        clear.add_css_class("flat");
        buttons.append(&start);
        buttons.append(&dismiss);
        buttons.append(&clear);
        buttons.set_sensitive(state.is_connected());
        self.column.append(&buttons);
        let list = gtk::ListBox::new();
        list.add_css_class("boxed-list");
        list.set_selection_mode(gtk::SelectionMode::None);
        for item in &picked {
            let row = adw::ActionRow::new();
            // Titles come from outside: plain text.
            row.set_use_markup(false);
            row.set_title(&cut(&item.title, 300));
            row.set_title_lines(1);
            let number = crate::item_view::item_number(item).unwrap_or_default();
            row.set_subtitle(&match item.session_id {
                Some(_) => format!("{number} \u{b7} Has an agent"),
                None => number.to_string(),
            });
            let check = gtk::CheckButton::new();
            check.set_active(true);
            check.set_valign(gtk::Align::Center);
            let (weak, id) = (Rc::downgrade(self), item.id.clone());
            check.connect_toggled(move |_| {
                let weak = weak.clone();
                let id = id.clone();
                // Not from inside the row that is about to go.
                gtk::glib::idle_add_local_once(move || {
                    if let Some(multi) = weak.upgrade() {
                        multi.toggle(&id);
                    }
                });
            });
            row.add_prefix(&check);
            list.append(&row);
        }
        self.column.append(&list);

        let ids: Vec<String> = picked.iter().map(|i| i.id.clone()).collect();
        let (ctx, dismissed) = (self.ctx.clone(), ids.clone());
        dismiss.connect_clicked(move |_| {
            let report = ctx.clone();
            ctx.call::<Value>(
                method::INBOX_DISMISS_MANY,
                json!({"ids": dismissed}),
                move |result| report.handle(result, |_| {}),
            );
        });
        let weak = Rc::downgrade(self);
        clear.connect_clicked(move |_| {
            let weak = weak.clone();
            gtk::glib::idle_add_local_once(move || {
                if let Some(multi) = weak.upgrade() {
                    multi.clear();
                }
            });
        });
        let weak = Rc::downgrade(self);
        start.connect_clicked(move |button| {
            let Some(multi) = weak.upgrade() else {
                return;
            };
            let state = multi.ctx.controller.snapshot();
            let items = ids
                .iter()
                .filter_map(|id| crate::tickets::shown_item(&state, id))
                .collect();
            let weak = Rc::downgrade(&multi);
            crate::start_sheet::open(&multi.ctx, button, items, move |started| {
                if let Some(multi) = weak.upgrade() {
                    // A started one is not picked any more; what failed stays.
                    if multi.picks.borrow().contains(started) {
                        multi.toggle(started);
                    }
                }
            });
        });
    }
}
