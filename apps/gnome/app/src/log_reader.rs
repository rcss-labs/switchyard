//! The reader for big logs. The list is a column of as many rows as fit, filled again while the
//! owner scrolls: the scrollbar counts lines, not pixels, so ten million lines cost what a screen
//! of them costs. Core keeps the file; only the lines around the screen are held here.

use crate::answering::Answering;
use crate::ctx::Ctx;
use crate::in_line;
use crate::util::*;
use adw::prelude::*;
use app_core::error::{RpcError, RpcResult};
use app_core::logs::{self, Place, Reader};
use app_core::questions::terminal_steps;
use chrono::{DateTime, Utc};
use gtk::{cairo, gdk, gio, glib, pango};
use serde_json::{json, Value};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};
use switchyard_proto::logs::{LogFilterState, LogLevel, LogState, LogsFilter};
use switchyard_proto::{error_code, method, Step};

/// The milliseconds between two looks at a log on screen.
const POLL: u64 = 2000;
/// A drag over the histogram shorter than this is a click.
const DRAG: f64 = 6.0;

const LEVELS: [(LogLevel, &str); 4] = [
    (LogLevel::Error, "Errors"),
    (LogLevel::Warning, "Warnings"),
    (LogLevel::Info, "Info"),
    (LogLevel::Debug, "Debug"),
];

/// A log that Core forgot, with what brings it back as it was.
struct Forgotten {
    place: Place,
    search: Option<LogsFilter>,
    shown: bool,
}

/// Core refused line numbers of a file that it has read anew since.
fn replaced<T>(answer: &RpcResult<T>) -> bool {
    matches!(answer, Err(RpcError::Rpc { code, .. }) if *code == error_code::LOG_REPLACED)
}

/// A path or a name from outside, with what would turn it around written out.
fn written(text: &str) -> String {
    app_core::plan::plain(text, 400)
}

struct Row {
    root: gtk::Box,
    number: gtk::Label,
    time: gtk::Label,
    text: gtk::Label,
}

pub struct LogReader {
    pub root: gtk::Box,
    ctx: Rc<Ctx>,
    answering: Rc<Answering>,
    chooser: gtk::DropDown,
    close: gtk::Button,
    state_line: gtk::Label,
    histogram: gtk::DrawingArea,
    words: gtk::SearchEntry,
    pattern: gtk::CheckButton,
    levels: Vec<gtk::ToggleButton>,
    from: gtk::Entry,
    to: gtk::Entry,
    jump: gtk::Entry,
    follow: gtk::ToggleButton,
    matches: gtk::Label,
    clear: gtk::Button,
    lines: gtk::Box,
    pool: RefCell<Vec<Rc<Row>>>,
    bar: gtk::Scrollbar,
    scale: gtk::Adjustment,
    detail: gtk::TextView,
    detail_title: gtk::Label,
    detail_box: gtk::Box,
    give: gtk::Button,
    copy: gtk::Button,
    empty: adw::StatusPage,
    /// The search of each open log, as it was asked for.
    searches: RefCell<HashMap<String, LogsFilter>>,
    body: gtk::Box,
    stack: gtk::Stack,
    /// The logs in the order they were opened here, with what each has on screen.
    open: RefCell<Vec<(String, Rc<RefCell<Reader>>)>>,
    current: RefCell<Option<String>>,
    row_height: Cell<i32>,
    syncing: Cell<bool>,
    shown: Cell<bool>,
    timer: RefCell<Option<glib::SourceId>>,
    /// The part of a line that a wheel step left over.
    wheel: Cell<f64>,
    me: Weak<LogReader>,
}

fn entry(name: &str, hint: &str, chars: i32) -> gtk::Entry {
    let entry = gtk::Entry::new();
    entry.set_widget_name(name);
    entry.set_placeholder_text(Some(hint));
    entry.set_width_chars(chars);
    entry.set_max_width_chars(chars);
    entry.add_css_class("sy-field");
    entry.update_property(&[gtk::accessible::Property::Label(hint)]);
    entry
}

fn button(name: &str, label: &str) -> gtk::Button {
    let button = gtk::Button::with_label(label);
    button.set_widget_name(name);
    button
}

impl LogReader {
    pub fn new(ctx: Rc<Ctx>, answering: Rc<Answering>) -> Rc<LogReader> {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
        root.set_widget_name("sy-logs");
        let top = wrap_box(8, 6);
        top.set_margin_start(12);
        top.set_margin_end(12);
        top.set_margin_top(8);
        let chooser = gtk::DropDown::from_strings(&[]);
        chooser.set_widget_name("sy-log-chooser");
        chooser.update_property(&[gtk::accessible::Property::Label("The log shown")]);
        let open = button("sy-log-open", "Open a log\u{2026}");
        let close = button("sy-log-close", "Close");
        top.append(&chooser);
        top.append(&open);
        top.append(&close);
        root.append(&top);

        let empty = adw::StatusPage::new();
        empty.set_icon_name(Some("text-x-generic-symbolic"));
        empty.set_title("No log is open");
        empty.set_description(Some(
            "Open a log, or drop one on this page. It may have millions of lines.",
        ));
        let body = gtk::Box::new(gtk::Orientation::Vertical, 6);
        body.set_margin_top(6);

        let state_line = gtk::Label::new(None);
        state_line.set_widget_name("sy-log-state");
        state_line.set_xalign(0.0);
        state_line.set_ellipsize(pango::EllipsizeMode::Middle);
        state_line.add_css_class("dim-label");
        state_line.set_margin_start(12);
        state_line.set_margin_end(12);
        body.append(&state_line);

        let histogram = gtk::DrawingArea::new();
        histogram.set_widget_name("sy-log-histogram");
        histogram.set_content_height(48);
        histogram.set_margin_start(12);
        histogram.set_margin_end(12);
        histogram.set_has_tooltip(true);
        histogram.update_property(&[gtk::accessible::Property::Label(
            "Lines over time. A click goes there, a drag filters.",
        )]);
        body.append(&histogram);

        let filters = wrap_box(8, 6);
        filters.set_margin_start(12);
        filters.set_margin_end(12);
        let words = gtk::SearchEntry::new();
        words.set_widget_name("sy-log-words");
        words.set_placeholder_text(Some("Find lines with these words"));
        words.set_width_chars(24);
        filters.append(&words);
        let pattern = gtk::CheckButton::with_label("Pattern");
        pattern.set_widget_name("sy-log-pattern");
        pattern.set_tooltip_text(Some("Read the words as a regular expression"));
        filters.append(&pattern);
        let linked = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        linked.add_css_class("linked");
        let levels: Vec<gtk::ToggleButton> = LEVELS
            .iter()
            .map(|(level, word)| {
                let toggle = gtk::ToggleButton::with_label(word);
                toggle.set_widget_name(&format!("sy-log-level:{}", logs::level_word(*level)));
                linked.append(&toggle);
                toggle
            })
            .collect();
        filters.append(&linked);
        let from = entry("sy-log-from", "From time", 12);
        let to = entry("sy-log-to", "To time", 12);
        let jump = entry("sy-log-jump", "Go to time or line", 14);
        filters.append(&from);
        filters.append(&to);
        filters.append(&jump);
        let follow = gtk::ToggleButton::with_label("Follow");
        follow.set_widget_name("sy-log-follow");
        follow.set_tooltip_text(Some("Stay at the end while the file grows"));
        filters.append(&follow);
        let clear = button("sy-log-clear", "Clear");
        clear.set_tooltip_text(Some("End the search and show every line"));
        clear.set_visible(false);
        filters.append(&clear);
        body.append(&filters);

        let matches = gtk::Label::new(None);
        matches.set_widget_name("sy-log-matches");
        matches.set_xalign(0.0);
        matches.set_wrap(true);
        matches.set_margin_start(12);
        matches.set_margin_end(12);
        matches.add_css_class("caption");
        body.append(&matches);

        let lines = gtk::Box::new(gtk::Orientation::Vertical, 0);
        lines.set_widget_name("sy-log-lines");
        lines.set_focusable(true);
        lines.add_css_class("sy-reader");
        lines.set_hexpand(true);
        lines.set_overflow(gtk::Overflow::Hidden);
        // The rows never decide the height: it is what the window leaves.
        let frame = gtk::ScrolledWindow::new();
        frame.set_policy(gtk::PolicyType::Never, gtk::PolicyType::External);
        frame.set_child(Some(&lines));
        frame.set_vexpand(true);
        frame.set_hexpand(true);
        frame.set_size_request(-1, 120);
        let scale = gtk::Adjustment::new(1.0, 1.0, 2.0, 1.0, 1.0, 1.0);
        let bar = gtk::Scrollbar::new(gtk::Orientation::Vertical, Some(&scale));
        bar.set_widget_name("sy-log-bar");
        let view = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        view.append(&frame);
        view.append(&bar);
        view.set_vexpand(true);
        body.append(&view);

        let detail_box = gtk::Box::new(gtk::Orientation::Vertical, 4);
        detail_box.set_margin_start(12);
        detail_box.set_margin_end(12);
        detail_box.set_margin_bottom(8);
        let actions = wrap_box(8, 4);
        let detail_title = gtk::Label::new(None);
        detail_title.set_widget_name("sy-log-selected");
        detail_title.add_css_class("heading");
        let copy = button("sy-log-copy", "Copy");
        let give = button("sy-log-give", "Give to an agent");
        actions.append(&detail_title);
        actions.append(&copy);
        actions.append(&give);
        detail_box.append(&actions);
        let detail = gtk::TextView::new();
        detail.set_widget_name("sy-log-detail");
        detail.set_editable(false);
        detail.set_monospace(true);
        detail.set_wrap_mode(gtk::WrapMode::WordChar);
        let scroll = scrolled(&detail);
        scroll.set_min_content_height(64);
        scroll.set_max_content_height(150);
        scroll.set_propagate_natural_height(true);
        detail_box.append(&scroll);
        body.append(&detail_box);

        let stack = gtk::Stack::new();
        stack.add_named(&empty, Some("empty"));
        stack.add_named(&body, Some("log"));
        stack.set_vexpand(true);
        root.append(&stack);

        let view = Rc::new_cyclic(|me| LogReader {
            root,
            ctx,
            answering,
            chooser,
            close,
            state_line,
            histogram,
            words,
            pattern,
            levels,
            from,
            to,
            jump,
            follow,
            matches,
            clear,
            lines,
            pool: RefCell::default(),
            bar,
            scale,
            detail,
            detail_title,
            detail_box,
            give,
            copy,
            empty,
            body,
            stack,
            open: RefCell::default(),
            searches: RefCell::default(),
            current: RefCell::default(),
            row_height: Cell::new(0),
            syncing: Cell::new(false),
            shown: Cell::new(false),
            timer: RefCell::default(),
            wheel: Cell::new(0.0),
            me: me.clone(),
        });
        view.connect(&open, &frame);
        view.draw();
        view
    }

    fn connect(&self, open: &gtk::Button, frame: &gtk::ScrolledWindow) {
        let me = self.me.clone();
        open.connect_clicked(move |_| {
            if let Some(view) = me.upgrade() {
                view.open_dialog("", None);
            }
        });
        let me = self.me.clone();
        self.close.connect_clicked(move |_| {
            if let Some(view) = me.upgrade() {
                view.close_current();
            }
        });
        let me = self.me.clone();
        self.chooser.connect_selected_notify(move |chooser| {
            let Some(view) = me.upgrade().filter(|v| !v.syncing.get()) else {
                return;
            };
            let id = view
                .open
                .borrow()
                .get(chooser.selected() as usize)
                .map(|(id, _)| id.clone());
            if let Some(id) = id {
                view.show(&id);
            }
        });
        let me = self.me.clone();
        self.clear.connect_clicked(move |_| {
            if let Some(view) = me.upgrade() {
                view.clear_search();
            }
        });
        let me = self.me.clone();
        self.words.connect_activate(move |_| {
            if let Some(view) = me.upgrade() {
                view.apply_filter();
            }
        });
        let me = self.me.clone();
        self.words.connect_stop_search(move |entry| {
            entry.set_text("");
            if let Some(view) = me.upgrade() {
                view.apply_filter();
            }
        });
        for toggle in self.levels.iter() {
            let me = self.me.clone();
            toggle.connect_toggled(move |_| {
                if let Some(view) = me.upgrade().filter(|v| !v.syncing.get()) {
                    view.apply_filter();
                }
            });
        }
        let me = self.me.clone();
        self.pattern.connect_toggled(move |_| {
            if let Some(view) = me.upgrade().filter(|v| !v.words.text().is_empty()) {
                view.apply_filter();
            }
        });
        for field in [&self.from, &self.to] {
            let me = self.me.clone();
            field.connect_activate(move |_| {
                if let Some(view) = me.upgrade() {
                    view.apply_filter();
                }
            });
        }
        let me = self.me.clone();
        self.jump.connect_activate(move |field| {
            if let Some(view) = me.upgrade() {
                view.go_to(&field.text());
            }
        });
        let me = self.me.clone();
        self.follow.connect_toggled(move |toggle| {
            let Some(view) = me.upgrade().filter(|v| !v.syncing.get()) else {
                return;
            };
            if let Some(reader) = view.reader() {
                reader.borrow_mut().follow(toggle.is_active());
                view.draw_lines();
            }
        });
        let me = self.me.clone();
        self.scale.connect_value_changed(move |scale| {
            let Some(view) = me.upgrade().filter(|v| !v.syncing.get()) else {
                return;
            };
            view.scroll_to(scale.value().round().max(1.0) as u64);
        });
        let wheel = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::VERTICAL);
        wheel.set_propagation_phase(gtk::PropagationPhase::Capture);
        let me = self.me.clone();
        wheel.connect_scroll(move |controller, _, dy| {
            if let Some(view) = me.upgrade() {
                let by = match controller.unit() {
                    gdk::ScrollUnit::Wheel => dy * 3.0,
                    _ => dy / f64::from(view.row_height.get().max(1)),
                };
                let all = view.wheel.get() + by;
                view.wheel.set(all.fract());
                view.scroll_by(all.trunc() as i64);
            }
            glib::Propagation::Stop
        });
        frame.add_controller(wheel);
        // The height decides how many rows there are.
        let me = self.me.clone();
        frame.vadjustment().connect_changed(move |_| {
            let me = me.clone();
            glib::idle_add_local_once(move || {
                if let Some(view) = me.upgrade() {
                    view.draw_lines();
                }
            });
        });
        let click = gtk::GestureClick::new();
        let me = self.me.clone();
        click.connect_pressed(move |gesture, _, _, y| {
            let Some(view) = me.upgrade() else { return };
            view.lines.grab_focus();
            let extend = gesture
                .current_event_state()
                .contains(gdk::ModifierType::SHIFT_MASK);
            view.click(y, extend);
        });
        self.lines.add_controller(click);
        let keys = gtk::EventControllerKey::new();
        let me = self.me.clone();
        keys.connect_key_pressed(move |_, key, _, modifiers| {
            let Some(view) = me.upgrade() else {
                return glib::Propagation::Proceed;
            };
            view.key(key, modifiers)
        });
        self.lines.add_controller(keys);
        let me = self.me.clone();
        self.give.connect_clicked(move |button| {
            if let Some(view) = me.upgrade() {
                view.choose_agent(button);
            }
        });
        let me = self.me.clone();
        self.copy.connect_clicked(move |_| {
            if let Some(view) = me.upgrade() {
                view.copy_selection();
            }
        });
        let me = self.me.clone();
        self.histogram
            .set_draw_func(move |area, cr, width, height| {
                let Some(reader) = me.upgrade().and_then(|v| v.reader()) else {
                    return;
                };
                draw_histogram(
                    area,
                    cr,
                    reader.borrow().file(),
                    width.into(),
                    height.into(),
                );
            });
        let drag = gtk::GestureDrag::new();
        let me = self.me.clone();
        drag.connect_drag_end(move |gesture, dx, _| {
            let Some(view) = me.upgrade() else { return };
            let Some((start, _)) = gesture.start_point() else {
                return;
            };
            let width = f64::from(view.histogram.width().max(1));
            view.pick_times(start / width, (start + dx) / width, dx.abs() >= DRAG);
        });
        self.histogram.add_controller(drag);
        let drop = gtk::DropTarget::new(gdk::FileList::static_type(), gdk::DragAction::COPY);
        let me = self.me.clone();
        drop.connect_drop(move |_, value, _, _| {
            let Some(view) = me.upgrade() else {
                return false;
            };
            let Ok(files) = value.get::<gdk::FileList>() else {
                return false;
            };
            for file in files.files() {
                if let Some(path) = file.path() {
                    view.open_path(&path.to_string_lossy(), None);
                }
            }
            true
        });
        self.root.add_controller(drop);
    }

    fn reader(&self) -> Option<Rc<RefCell<Reader>>> {
        let current = self.current.borrow().clone()?;
        let open = self.open.borrow();
        let found = open.iter().find(|(id, _)| *id == current);
        found.map(|(_, reader)| reader.clone())
    }

    /// Whether the reader is what the owner sees: nothing is read otherwise.
    pub fn set_shown(&self, shown: bool) {
        if self.shown.replace(shown) == shown {
            return;
        }
        if let Some(old) = self.timer.take() {
            old.remove();
        }
        if shown {
            let me = self.me.clone();
            let every = std::time::Duration::from_millis(POLL);
            *self.timer.borrow_mut() =
                Some(glib::timeout_add_local(every, move || match me.upgrade() {
                    Some(view) => {
                        view.look();
                        glib::ControlFlow::Continue
                    }
                    None => glib::ControlFlow::Break,
                }));
            self.look();
            self.draw_lines();
        }
    }

    fn look(&self) {
        let connected = self.ctx.controller.snapshot().is_connected();
        if let Some(id) = self.current.borrow().clone().filter(|_| connected) {
            self.ctx.controller.refresh_log(&id);
        }
        // An answer that did not come, or a height not yet known then, is made up for here.
        self.draw_lines();
    }

    /// The "Open a log" dialog, with what is already known of it.
    pub fn open_dialog(&self, path: &str, host: Option<String>) {
        let content = gtk::Box::new(gtk::Orientation::Vertical, 8);
        content.set_margin_start(18);
        content.set_margin_end(18);
        content.set_margin_top(12);
        content.set_margin_bottom(18);
        let field = entry("sy-log-path", "Path of the file", 40);
        field.set_text(path);
        field.set_activates_default(true);
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        field.set_hexpand(true);
        row.append(&field);
        let choose = button("sy-log-choose", "Choose\u{2026}");
        row.append(&choose);
        content.append(&row);
        let state = self.ctx.controller.snapshot();
        let mut hosts = vec!["This computer".to_string()];
        let others = state.hosts.iter().map(|h| h.name.clone());
        hosts.extend(others.filter(|h| app_core::otherhosts::elsewhere(h)));
        let names: Vec<&str> = hosts.iter().map(String::as_str).collect();
        let at = gtk::DropDown::from_strings(&names);
        at.set_widget_name("sy-log-host");
        if let Some(i) = host
            .as_ref()
            .and_then(|h| hosts.iter().position(|x| x == h))
        {
            at.set_selected(i as u32);
        }
        at.set_visible(hosts.len() > 1);
        content.append(&at);
        let open = button("sy-log-open-it", "Open");
        open.add_css_class("suggested-action");
        open.set_halign(gtk::Align::End);
        content.append(&open);
        let dialog = adw::Dialog::new();
        dialog.set_title("Open a log");
        dialog.set_content_width(520);
        let toolbar = adw::ToolbarView::new();
        toolbar.add_top_bar(&adw::HeaderBar::new());
        toolbar.set_content(Some(&content));
        dialog.set_child(Some(&toolbar));
        dialog.set_default_widget(Some(&open));
        let parent = self.root.root().and_downcast::<gtk::Window>();
        {
            let (field, at, parent) = (field.clone(), at.clone(), parent.clone());
            choose.connect_clicked(move |_| {
                at.set_selected(0);
                let field = field.clone();
                gtk::FileDialog::new().open(parent.as_ref(), gio::Cancellable::NONE, move |file| {
                    if let Some(path) = file.ok().and_then(|f| f.path()) {
                        field.set_text(&path.to_string_lossy());
                    }
                });
            });
        }
        let (me, closing) = (self.me.clone(), dialog.clone());
        open.connect_clicked(move |_| {
            let path = field.text().trim().to_string();
            let Some(view) = me.upgrade().filter(|_| !path.is_empty()) else {
                return;
            };
            let host = (at.selected() > 0)
                .then(|| hosts.get(at.selected() as usize).cloned())
                .flatten();
            view.open_path(&path, host);
            closing.close();
        });
        dialog.present(Some(&self.root));
    }

    pub fn open_path(&self, path: &str, host: Option<String>) {
        self.open_with(path, host, None);
    }

    fn open_with(&self, path: &str, host: Option<String>, back: Option<Forgotten>) {
        let me = self.me.clone();
        let path = path.to_string();
        let controller = self.ctx.controller.clone();
        crate::ctx::on_main(
            move |done| controller.open_log(&path, host, done),
            move |answer| {
                let Some(view) = me.upgrade() else { return };
                match answer {
                    Ok(id) => view.adopt(&id, back),
                    Err(e) => view.ctx.toast(&e.user_message()),
                }
            },
        );
    }

    fn adopt(&self, id: &str, back: Option<Forgotten>) {
        let state = self.ctx.controller.snapshot();
        let Some(file) = state.logs.get(id) else {
            return;
        };
        let reader = Rc::new(RefCell::new(Reader::new((**file).clone())));
        self.open
            .borrow_mut()
            .push((id.to_string(), reader.clone()));
        let Some(back) = back else {
            self.show(id);
            return;
        };
        reader
            .borrow_mut()
            .restore(back.place, back.search.is_some());
        if back.shown || self.current.borrow().is_none() {
            self.show(id);
        }
        if let Some(mut search) = back.search {
            search.id = id.to_string();
            self.send_search(search);
        }
    }

    /// Makes a log the one that is shown.
    fn show(&self, id: &str) {
        let searched = self.reader().is_some_and(|r| r.borrow().filter().is_some());
        *self.current.borrow_mut() = Some(id.to_string());
        self.syncing.set(true);
        if let Some(reader) = self.reader() {
            let reader = reader.borrow();
            let filter = self.ctx.controller.snapshot().log_filters.get(id).cloned();
            // Words of a search go with their log; words still being typed stay.
            if filter.is_none() && searched {
                self.words.set_text("");
                self.from.set_text("");
                self.to.set_text("");
                for toggle in &self.levels {
                    toggle.set_active(false);
                }
            }
            self.follow.set_active(reader.following());
        }
        self.syncing.set(false);
        self.draw();
        self.look();
    }

    /// Searches for words, as typing them does, and chooses the first line found.
    pub fn search(&self, words: &str) {
        self.words.set_text(words);
        self.apply_filter();
        if let Some(reader) = self.reader() {
            reader.borrow_mut().select(1, false);
        }
    }

    /// Empties the filters and ends the search in Core.
    fn clear_search(&self) {
        self.syncing.set(true);
        self.words.set_text("");
        self.from.set_text("");
        self.to.set_text("");
        for toggle in &self.levels {
            toggle.set_active(false);
        }
        self.syncing.set(false);
        self.words.remove_css_class("sy-bad");
        if let Some(id) = self.current.borrow().clone() {
            self.searches.borrow_mut().remove(&id);
            self.ctx.controller.clear_filter(&id);
        }
    }

    pub fn close_current(&self) {
        let Some(id) = self.current.take() else {
            return;
        };
        self.open.borrow_mut().retain(|(other, _)| *other != id);
        self.searches.borrow_mut().remove(&id);
        self.ctx.controller.close_log(&id);
        let next = self.open.borrow().last().map(|(id, _)| id.clone());
        match next {
            Some(next) => self.show(&next),
            None => self.draw(),
        }
    }

    pub fn refresh(&self, state: &app_core::state::AppState) {
        // A log that Core lost is opened again.
        let gone = self
            .open
            .borrow()
            .iter()
            .find(|(id, _)| state.logs_gone.contains(id))
            .map(|(id, reader)| {
                let reader = reader.borrow();
                (id.clone(), reader.file().clone(), reader.place())
            });
        if let Some((id, file, place)) = gone {
            self.open.borrow_mut().retain(|(other, _)| *other != id);
            let shown = self.current.borrow().as_ref() == Some(&id);
            if shown {
                self.current.replace(None);
            }
            let search = self.searches.borrow_mut().remove(&id);
            self.ctx.controller.close_log(&id);
            let back = Forgotten {
                place,
                search,
                shown,
            };
            self.open_with(&file.path, file.host.clone(), Some(back));
        }
        for (id, reader) in self.open.borrow().iter() {
            let Some(file) = state.logs.get(id) else {
                continue;
            };
            let mut reader = reader.borrow_mut();
            if reader.file() != &**file {
                reader.update((**file).clone());
            }
            let filter = state.log_filters.get(id).map(|f| (**f).clone());
            if reader.filter() != filter.as_ref() {
                reader.set_filter(filter);
            }
        }
        self.draw();
    }

    fn draw(&self) {
        let open = self.open.borrow();
        let names: Vec<String> = open
            .iter()
            .map(|(_, r)| {
                let reader = r.borrow();
                let file = reader.file();
                let name = file.path.rsplit('/').next().unwrap_or(&file.path);
                match &file.host {
                    Some(host) => format!("{} on {}", written(name), written(host)),
                    None => written(name),
                }
            })
            .collect();
        let at = self
            .current
            .borrow()
            .as_ref()
            .and_then(|c| open.iter().position(|(id, _)| id == c));
        drop(open);
        self.syncing.set(true);
        let model = self.chooser.model().and_downcast::<gtk::StringList>();
        if let Some(model) = model {
            let now: Vec<String> = (0..model.n_items())
                .filter_map(|i| model.string(i).map(Into::into))
                .collect();
            if now != names {
                let refs: Vec<&str> = names.iter().map(String::as_str).collect();
                model.splice(0, model.n_items(), &refs);
            }
        }
        if let Some(at) = at {
            self.chooser.set_selected(at as u32);
        }
        self.syncing.set(false);
        self.chooser.set_visible(at.is_some());
        self.close.set_visible(at.is_some());
        let Some(reader) = self.reader() else {
            self.stack.set_visible_child(&self.empty);
            return;
        };
        self.stack.set_visible_child(&self.body);
        self.syncing.set(true);
        self.follow.set_active(reader.borrow().following());
        self.syncing.set(false);
        {
            let reader = reader.borrow();
            let file = reader.file();
            let mut said = vec![written(&file.path)];
            match file.state {
                LogState::Ready if file.bytes == 0 => said.push("empty".into()),
                LogState::Failed => said.push("It could not be read.".into()),
                _ => {
                    said.push(logs::progress(file).unwrap_or_else(|| logs::size(file.bytes)));
                    said.push(format!("{} lines", thousands(file.lines)));
                }
            }
            if let (Some(from), Some(to)) = (file.from, file.to) {
                said.push(format!("{} to {}", logs::clock(from), logs::clock(to)));
            }
            said.extend(file.notes.iter().map(|n| app_core::plan::plain(n, 300)));
            self.state_line.set_text(&said.join(" \u{b7} "));
            self.state_line.set_tooltip_text(Some(&written(&file.path)));
            self.histogram.set_visible(file.buckets.is_some());
            let matches = reader.filter().map(|filter| match filter.state {
                LogFilterState::Searching => format!(
                    "{} matches so far, {} searched",
                    thousands(filter.matches),
                    logs::size(filter.searched_bytes)
                ),
                LogFilterState::TooMany => format!(
                    "Over {} matches: the first of them are here",
                    thousands(filter.matches)
                ),
                LogFilterState::Ready if filter.matches == 0 => "Nothing matches.".into(),
                LogFilterState::Ready => format!("{} matches", thousands(filter.matches)),
            });
            self.clear.set_visible(matches.is_some());
            self.matches.set_visible(matches.is_some());
            self.matches.set_text(&matches.unwrap_or_default());
        }
        self.histogram.queue_draw();
        self.draw_lines();
    }

    fn make_row(&self) -> Rc<Row> {
        let root = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        root.add_css_class("sy-reader-row");
        let number = gtk::Label::new(None);
        number.set_xalign(1.0);
        number.set_width_chars(9);
        number.add_css_class("dim-label");
        number.add_css_class("numeric");
        let time = gtk::Label::new(None);
        time.set_xalign(0.0);
        time.set_width_chars(14);
        time.add_css_class("dim-label");
        time.add_css_class("numeric");
        let text = gtk::Label::new(None);
        text.set_xalign(0.0);
        text.set_hexpand(true);
        text.set_single_line_mode(true);
        text.set_ellipsize(pango::EllipsizeMode::End);
        text.set_width_chars(1);
        root.append(&number);
        root.append(&time);
        root.append(&text);
        self.lines.append(&root);
        Rc::new(Row {
            root,
            number,
            time,
            text,
        })
    }

    /// As many rows as fit, filled with what is at the top now; asks for what is missing.
    pub(crate) fn draw_lines(&self) {
        let Some(reader) = self.reader() else { return };
        if self.row_height.get() == 0 {
            let sample = self.lines.create_pango_layout(Some("Ag"));
            self.row_height.set(sample.pixel_size().1.max(14) + 2);
        }
        let room = self.lines.parent().map_or(0, |p| p.height()).max(0);
        let fit = (room / self.row_height.get()).clamp(1, 160) as u32;
        reader.borrow_mut().set_rows(fit);
        {
            let mut pool = self.pool.borrow_mut();
            while pool.len() < fit as usize {
                let row = self.make_row();
                pool.push(row);
            }
            while pool.len() > fit as usize {
                if let Some(row) = pool.pop() {
                    self.lines.remove(&row.root);
                }
            }
        }
        // A narrow window keeps its width for the text: the line says its time itself.
        let width = self.lines.width();
        let narrow = width > 0 && width < 520;
        let reader_now = reader.borrow();
        let (top, total) = (reader_now.top(), reader_now.total());
        let selection = reader_now.selection();
        let filtered = reader_now.filter().is_some();
        for (i, row) in self.pool.borrow().iter().enumerate() {
            let place = top + i as u64;
            let line = reader_now.line(place);
            row.root.set_visible(place <= total);
            row.root.set_height_request(self.row_height.get());
            row.time.set_visible(!narrow);
            row.number.set_width_chars(if narrow { 6 } else { 9 });
            match line {
                Some(line) => {
                    row.number.set_text(&thousands(line.n));
                    row.time
                        .set_text(&line.at.map(logs::short_clock).unwrap_or_default());
                    row.text.set_text(&logs::row_text(line));
                }
                None => {
                    let number = match filtered {
                        true => String::new(),
                        false => thousands(place),
                    };
                    row.number.set_text(&number);
                    row.time.set_text("");
                    row.text.set_text("\u{2026}");
                }
            }
            for (class, level) in [
                ("sy-reader-error", LogLevel::Error),
                ("sy-reader-warning", LogLevel::Warning),
            ] {
                if line.is_some_and(|l| l.level == Some(level)) {
                    row.root.add_css_class(class);
                } else {
                    row.root.remove_css_class(class);
                }
            }
            if selection.is_some_and(|(a, b)| a <= place && place <= b) {
                row.root.add_css_class("sy-reader-chosen");
            } else {
                row.root.remove_css_class("sy-reader-chosen");
            }
        }
        self.syncing.set(true);
        let rows = f64::from(fit);
        let upper = (total as f64 + 1.0).max(1.0 + rows);
        self.scale
            .configure(top as f64, 1.0, upper, 1.0, rows, rows);
        self.syncing.set(false);
        self.bar.set_visible(total > u64::from(fit));
        self.draw_selection(&reader_now);
        drop(reader_now);
        self.ask(&reader);
    }

    fn draw_selection(&self, reader: &Reader) {
        let selection = reader.selection();
        self.detail_box
            .set_visible(selection.is_some() || reader.filter().is_some());
        let matched = reader.filter().map(|f| f.matched_bytes);
        let title = match selection {
            Some((a, b)) if a != b => format!("{} lines chosen", thousands(b - a + 1)),
            Some((a, _)) => match reader.line(a) {
                Some(line) => format!("Line {}", thousands(line.n)),
                None => "One line chosen".into(),
            },
            None => "All matches".into(),
        };
        if self.detail_title.text() != title {
            self.detail_title.set_text(&title);
        }
        let label = match selection {
            Some(_) => "Give to an agent".to_string(),
            None => logs::give_words(matched),
        };
        if self.give.label().as_deref() != Some(label.as_str()) {
            self.give.set_label(&label);
        }
        self.copy.set_visible(selection.is_some());
        let text = selection
            .and_then(|_| reader.cursor())
            .and_then(|at| reader.line(at))
            .map(logs::whole_text)
            .unwrap_or_default();
        let buffer = self.detail.buffer();
        let (start, end) = buffer.bounds();
        // A line that scrolled out of what is held keeps its words.
        if (!text.is_empty() || selection.is_none()) && buffer.text(&start, &end, true) != text {
            buffer.set_text(&text);
        }
        if let Some(parent) = self.detail.parent() {
            parent.set_visible(selection.is_some());
        }
    }

    /// Asks for the lines that are missing on screen.
    fn ask(&self, reader: &Rc<RefCell<Reader>>) {
        if !self.shown.get() || !self.ctx.controller.snapshot().is_connected() {
            return;
        }
        let Some(id) = self.current.borrow().clone() else {
            return;
        };
        let wanted = reader.borrow_mut().want();
        let Some((from, count, generation)) = wanted else {
            return;
        };
        let mut params = json!({"id": id, "from_line": from, "count": count});
        {
            let reader = reader.borrow();
            if let Some(filter) = reader.filter() {
                params["filter_id"] = json!(filter.filter_id);
            }
            if let Some(of_file) = reader.file_generation() {
                params["generation"] = json!(of_file);
            }
        }
        let (me, reader) = (self.me.clone(), Rc::downgrade(reader));
        self.ctx
            .call::<Value>(method::LOGS_LINES, params, move |answer| {
                let (Some(view), Some(reader)) = (me.upgrade(), reader.upgrade()) else {
                    return;
                };
                let gone = replaced(&answer);
                match answer.map(logs::read_lines) {
                    Ok(Ok(lines)) => {
                        let before = reader.borrow().file_generation();
                        let taken = reader.borrow_mut().take(generation, lines);
                        if reader.borrow().file_generation() != before {
                            view.ctx.controller.refresh_log(&id);
                        }
                        let now = view.reader();
                        if taken && now.is_some_and(|n| Rc::ptr_eq(&n, &reader)) {
                            view.draw_lines();
                        }
                    }
                    // Asked again at the next look.
                    _ => {
                        reader.borrow_mut().failed(generation);
                        if gone {
                            view.ctx.controller.refresh_log(&id);
                        }
                    }
                }
            });
    }

    pub(crate) fn scroll_to(&self, top: u64) {
        let Some(reader) = self.reader() else { return };
        {
            let mut reader = reader.borrow_mut();
            reader.scroll_to(top);
            reader.follow(false);
        }
        self.unfollow();
        self.draw_lines();
    }

    fn unfollow(&self) {
        self.syncing.set(true);
        self.follow.set_active(false);
        self.syncing.set(false);
    }

    fn scroll_by(&self, by: i64) {
        let top = self.reader().map(|r| r.borrow().top());
        if let Some(top) = top.filter(|_| by != 0) {
            self.scroll_to(top.saturating_add_signed(by).max(1));
        }
    }

    fn click(&self, y: f64, extend: bool) {
        let Some(reader) = self.reader() else { return };
        {
            let mut reader = reader.borrow_mut();
            let place = reader.top() + (y.max(0.0) as u64) / self.row_height.get().max(1) as u64;
            if place > reader.total() {
                return;
            }
            reader.select(place, extend);
        }
        self.draw_lines();
    }

    fn key(&self, key: gdk::Key, modifiers: gdk::ModifierType) -> glib::Propagation {
        let Some(reader) = self.reader() else {
            return glib::Propagation::Proceed;
        };
        let extend = modifiers.contains(gdk::ModifierType::SHIFT_MASK);
        let (rows, total) = {
            let reader = reader.borrow();
            (reader.rows() as i64, reader.total() as i64)
        };
        let by = match key {
            gdk::Key::Up => -1,
            gdk::Key::Down => 1,
            gdk::Key::Page_Up => -rows,
            gdk::Key::Page_Down => rows,
            gdk::Key::Home => -total,
            gdk::Key::End => total,
            gdk::Key::c if modifiers.contains(gdk::ModifierType::CONTROL_MASK) => {
                self.copy_selection();
                return glib::Propagation::Stop;
            }
            _ => return glib::Propagation::Proceed,
        };
        reader.borrow_mut().step(by, extend);
        self.unfollow();
        self.draw_lines();
        glib::Propagation::Stop
    }

    fn apply_filter(&self) {
        let (Some(id), Some(reader)) = (self.current.borrow().clone(), self.reader()) else {
            return;
        };
        let base = reader.borrow().file().from;
        let time = |field: &gtk::Entry| -> Result<Option<DateTime<Utc>>, ()> {
            let text = field.text();
            field.remove_css_class("sy-bad");
            if text.trim().is_empty() {
                return Ok(None);
            }
            logs::parse_time(&text, base).map(Some).ok_or_else(|| {
                field.add_css_class("sy-bad");
            })
        };
        let (Ok(from), Ok(to)) = (time(&self.from), time(&self.to)) else {
            self.ctx.toast("Write a time as 14:05 or 2026-12-23 14:05.");
            return;
        };
        let words = self.words.text().trim().to_string();
        let levels: Vec<LogLevel> = self
            .levels
            .iter()
            .zip(LEVELS)
            .filter(|(toggle, _)| toggle.is_active())
            .map(|(_, (level, _))| level)
            .collect();
        self.words.remove_css_class("sy-bad");
        if words.is_empty() && levels.is_empty() && from.is_none() && to.is_none() {
            self.searches.borrow_mut().remove(&id);
            self.ctx.controller.clear_filter(&id);
            return;
        }
        let pattern = self.pattern.is_active() && !words.is_empty();
        let some = |text: String| (!text.is_empty()).then_some(text);
        let filter = LogsFilter {
            id,
            words: some(words.clone()).filter(|_| !pattern),
            pattern: some(words).filter(|_| pattern),
            levels,
            from,
            to,
        };
        self.send_search(filter);
    }

    fn send_search(&self, filter: LogsFilter) {
        let id = filter.id.clone();
        self.searches
            .borrow_mut()
            .insert(id.clone(), filter.clone());
        let me = self.me.clone();
        let controller = self.ctx.controller.clone();
        crate::ctx::on_main(
            move |done| controller.filter_log(filter, done),
            move |answer| {
                let (Err(e), Some(view)) = (answer, me.upgrade()) else {
                    return;
                };
                // A search that cannot be run leaves nothing of the one before it.
                if matches!(e, RpcError::Rpc { code, .. } if code == error_code::INVALID_PARAMS) {
                    view.words.add_css_class("sy-bad");
                    view.searches.borrow_mut().remove(&id);
                    view.ctx.controller.clear_filter(&id);
                }
                view.ctx.toast(&e.user_message());
            },
        );
    }

    /// "1200000" or "14:05".
    fn go_to(&self, text: &str) {
        let (Some(id), Some(reader)) = (self.current.borrow().clone(), self.reader()) else {
            return;
        };
        self.jump.remove_css_class("sy-bad");
        let plain: String = text.chars().filter(|c| !", ".contains(*c)).collect();
        if let Ok(line) = plain.parse::<u64>() {
            let last = reader.borrow().total().max(1);
            reader.borrow_mut().select(line.clamp(1, last), false);
            self.scroll_to(line);
            return;
        }
        let base = reader.borrow().file().from;
        match logs::parse_time(text, base) {
            Some(time) => self.go_to_time(&id, time),
            None => {
                self.jump.add_css_class("sy-bad");
                self.ctx.toast("Write a line number, or a time as 14:05.");
            }
        }
    }

    fn go_to_time(&self, id: &str, time: DateTime<Utc>) {
        let Some(reader) = self.reader() else { return };
        let mut params = json!({"id": id, "time": time});
        if let Some(filter) = reader.borrow().filter() {
            params["filter_id"] = json!(filter.filter_id);
        }
        let (me, id) = (self.me.clone(), id.to_string());
        self.ctx
            .call::<Value>(method::LOGS_AT, params, move |answer| {
                let Some(view) = me
                    .upgrade()
                    .filter(|v| v.current.borrow().as_deref() == Some(id.as_str()))
                else {
                    return;
                };
                match answer {
                    Ok(at) => {
                        if let Some(line) = at["line"].as_u64() {
                            view.scroll_to(line);
                        }
                    }
                    Err(e) => view.ctx.toast(&e.user_message()),
                }
            });
    }

    fn pick_times(&self, a: f64, b: f64, dragged: bool) {
        let (Some(id), Some(reader)) = (self.current.borrow().clone(), self.reader()) else {
            return;
        };
        let Some(buckets) = reader.borrow().file().buckets.clone() else {
            return;
        };
        let (from, to) = logs::bucket_span(&buckets, a, if dragged { b } else { a });
        if !dragged {
            self.go_to_time(&id, from);
            return;
        }
        let file = reader.borrow().file().clone();
        let days = file.from.map(|t| t.date_naive()) != file.to.map(|t| t.date_naive());
        let format = if days { "%m-%d %H:%M:%S" } else { "%H:%M:%S" };
        self.from.set_text(&from.format(format).to_string());
        self.to.set_text(&to.format(format).to_string());
        self.apply_filter();
    }

    /// The chosen lines on the clipboard, up to a megabyte.
    fn copy_selection(&self) {
        let (Some(id), Some(reader)) = (self.current.borrow().clone(), self.reader()) else {
            return;
        };
        let Some((a, b)) = reader.borrow().selection() else {
            return;
        };
        let (held, cut_short): (Vec<String>, bool) = {
            let reader = reader.borrow();
            let lines: Vec<_> = (a..=b.min(a + 500)).map_while(|i| reader.line(i)).collect();
            (
                lines.iter().map(|l| l.text.clone()).collect(),
                lines.iter().any(|l| l.cut.is_some()),
            )
        };
        if held.len() as u64 == b - a + 1 {
            self.put_on_clipboard(&held.join("\n"), cut_short);
            return;
        }
        let count = (b - a + 1).min(500);
        let mut params = json!({"id": id, "from_line": a, "count": count});
        {
            let reader = reader.borrow();
            if let Some(filter) = reader.filter() {
                params["filter_id"] = json!(filter.filter_id);
            }
            if let Some(of_file) = reader.file_generation() {
                params["generation"] = json!(of_file);
            }
        }
        let me = self.me.clone();
        let asked = (reader.borrow().generation(), Rc::downgrade(&reader));
        self.ctx
            .call::<Value>(method::LOGS_LINES, params, move |answer| {
                let Some(view) = me.upgrade() else { return };
                if replaced(&answer) {
                    view.ctx.toast("The file was replaced. Nothing was copied.");
                    view.ctx.controller.refresh_log(&id);
                    return;
                }
                // The file or the search changed: these are not the lines that were chosen.
                let same = asked
                    .1
                    .upgrade()
                    .is_some_and(|r| r.borrow().generation() == asked.0);
                if !same {
                    view.ctx.toast("The log changed. Nothing was copied.");
                    return;
                }
                match answer.map(logs::read_lines) {
                    Ok(Ok(lines)) => {
                        let text: Vec<&str> = lines.lines.iter().map(|l| l.text.as_str()).collect();
                        // Core may answer with less than was asked for, by its size.
                        let cut = (lines.lines.len() as u64) < b - a + 1
                            || lines.lines.iter().any(|l| l.cut.is_some());
                        view.put_on_clipboard(&text.join("\n"), cut);
                    }
                    Ok(Err(why)) => view.ctx.toast(&why),
                    Err(e) => view.ctx.toast(&e.user_message()),
                }
            });
    }

    fn put_on_clipboard(&self, text: &str, cut: bool) {
        let mut end = text.len().min(logs::COPY_BYTES);
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        self.root.clipboard().set_text(&text[..end]);
        self.ctx.toast(if cut || end < text.len() {
            "Copied the first part. Give it to an agent for all of it."
        } else {
            "Copied."
        });
    }

    fn choose_agent(&self, over: &gtk::Button) {
        let list = gtk::Box::new(gtk::Orientation::Vertical, 2);
        let popover = gtk::Popover::new();
        let agents = in_line::agents(&self.answering);
        for (session, title) in &agents {
            let label = gtk::Label::new(Some(title));
            label.set_xalign(0.0);
            label.set_ellipsize(pango::EllipsizeMode::End);
            label.set_max_width_chars(36);
            let pick = gtk::Button::new();
            pick.set_widget_name(&format!("sy-log-to:{session}"));
            pick.set_child(Some(&label));
            pick.add_css_class("flat");
            let (me, id, popover) = (self.me.clone(), session.clone(), popover.downgrade());
            pick.connect_clicked(move |_| {
                if let Some(popover) = popover.upgrade() {
                    popover.popdown();
                }
                if let Some(view) = me.upgrade() {
                    view.give_to(&id);
                }
            });
            list.append(&pick);
        }
        if agents.is_empty() {
            list.append(&dim_label("No agent's terminal is open here."));
        }
        let scroll = scrolled(&list);
        scroll.set_propagate_natural_height(true);
        scroll.set_propagate_natural_width(true);
        scroll.set_max_content_height(320);
        popover.set_child(Some(&scroll));
        popover.set_parent(over);
        popover.connect_closed(|popover| {
            let popover = popover.clone();
            glib::idle_add_local_once(move || popover.unparent());
        });
        popover.popup();
    }

    /// Core writes the lines into the agent's folder; its path is typed there, without Return.
    pub(crate) fn give_to(&self, agent: &str) {
        let (Some(id), Some(reader)) = (self.current.borrow().clone(), self.reader()) else {
            return;
        };
        if let Some(why) = in_line::blocked(&self.answering, agent) {
            let name = in_line::name_of(&self.answering, agent);
            self.ctx.toast(&format!("{name}: {why}"));
            return;
        }
        let terminal = self.answering.terminals().typable(agent);
        let mut params = json!({"id": id, "session_id": agent});
        {
            let reader = reader.borrow();
            // Under a search the numbers count matches.
            if let Some((a, b)) = reader.selection() {
                params["from_line"] = json!(a);
                params["to_line"] = json!(b);
            }
            if let Some(filter) = reader.filter() {
                params["filter_id"] = json!(filter.filter_id);
            }
            if let Some(of_file) = reader.file_generation() {
                params["generation"] = json!(of_file);
            }
        }
        let (me, agent) = (self.me.clone(), agent.to_string());
        self.ctx
            .call::<Value>(method::LOGS_GIVE, params, move |answer| {
                let Some(view) = me.upgrade() else { return };
                if replaced(&answer) {
                    view.ctx.toast("The file was replaced. Nothing was given.");
                    view.ctx.controller.refresh_log(&id);
                    return;
                }
                match answer {
                    Ok(given) => view.type_given(agent, terminal, &given),
                    Err(e) => view.ctx.toast(&e.user_message()),
                }
            });
    }

    fn type_given(&self, agent: String, terminal: Option<vte::Terminal>, given: &Value) {
        let steps = serde_json::from_value::<Vec<Step>>(given["type"].clone())
            .ok()
            .and_then(|steps| terminal_steps(&steps));
        let Some(steps) = steps else {
            self.ctx
                .toast("Core asked for keys that this app does not know.");
            return;
        };
        let cut = match given["cut"].as_bool() {
            Some(true) => " Only the first 25 MB were written.",
            _ => "",
        };
        let name = in_line::name_of(&self.answering, &agent);
        let done = format!("The file is in {name}'s line. Press Return there to send it.{cut}");
        let ctx = self.ctx.clone();
        in_line::put(
            &self.answering,
            terminal,
            &agent,
            steps,
            done,
            move |said| ctx.toast(said),
        );
    }

    #[cfg(test)]
    pub(crate) fn held(&self) -> usize {
        self.reader().map_or(0, |r| r.borrow().held())
    }

    #[cfg(test)]
    pub(crate) fn select(&self, from: u64, to: u64) {
        let Some(reader) = self.reader() else { return };
        reader.borrow_mut().select(from, false);
        reader.borrow_mut().select(to, true);
        self.draw_lines();
    }

    #[cfg(test)]
    pub(crate) fn selection(&self) -> Option<(u64, u64)> {
        self.reader().and_then(|r| r.borrow().selection())
    }

    #[cfg(test)]
    pub(crate) fn top(&self) -> u64 {
        self.reader().map_or(0, |r| r.borrow().top())
    }
}

/// "9 999 961".
fn thousands(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push('\u{2009}');
        }
        out.push(c);
    }
    out
}

fn draw_histogram(
    area: &gtk::DrawingArea,
    cr: &cairo::Context,
    file: &switchyard_proto::logs::LogFile,
    width: f64,
    height: f64,
) {
    let Some(buckets) = &file.buckets else { return };
    let most = buckets
        .counts
        .iter()
        .map(|c| c[0])
        .max()
        .unwrap_or(0)
        .max(1) as f64;
    let each = width / buckets.counts.len().max(1) as f64;
    let ink = area.color();
    for (i, [all, errors, warnings]) in buckets.counts.iter().enumerate() {
        let left = i as f64 * each;
        let bar = |count: u64| match count {
            0 => 0.0,
            count => (count as f64 / most * height).max(2.0),
        };
        cr.set_source_rgba(
            ink.red().into(),
            ink.green().into(),
            ink.blue().into(),
            0.25,
        );
        cr.rectangle(left, height - bar(*all), (each - 1.0).max(1.0), bar(*all));
        let _ = cr.fill();
        cr.set_source_rgba(0.85, 0.62, 0.05, 0.9);
        let warned = bar(errors + warnings);
        cr.rectangle(left, height - warned, (each - 1.0).max(1.0), warned);
        let _ = cr.fill();
        cr.set_source_rgba(0.85, 0.12, 0.16, 0.95);
        cr.rectangle(
            left,
            height - bar(*errors),
            (each - 1.0).max(1.0),
            bar(*errors),
        );
        let _ = cr.fill();
    }
}
