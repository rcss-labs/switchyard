//! Settings, Disk: the old copies of the code, and freeing the disk from them. This is the only
//! screen from which the owner deletes folders: what is offered, what is sent and what is said
//! afterwards is `app_core::copies`'s. Names and paths come from outside and are shown as text.

use crate::ctx::{signature, Ctx, UiCommand};
use crate::util::*;
use adw::prelude::*;
use app_core::copies::{
    build_name, finishing, free_label, removed_label, size_text, summary, total, visible,
    Confirmation, Disk, RowState,
};
use app_core::state::{AppState, Connection};
use app_core::viewmodel::relative_time;
use chrono::{DateTime, Duration, Local, Utc};
use gtk::glib;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use switchyard_proto::*;

/// Removed copies can be brought back this long.
const BACK_FOR_DAYS: i64 = 7;

pub struct DiskPage {
    pub root: gtk::Box,
    ctx: Rc<Ctx>,
    column: gtk::Box,
    copies: gtk::Box,
    /// The card of the copies: what is above the rows, the rows, what is below them.
    head: gtk::Box,
    list: gtk::Box,
    tail: gtk::Box,
    removed: gtk::Box,
    /// The rows on screen by copy id: they stay, and only what differs is drawn again.
    rows: RefCell<BTreeMap<String, Row>>,
    /// What the page was built from.
    built: Cell<u64>,
    all: Cell<bool>,
    /// The rows whose names are shown.
    named: RefCell<BTreeSet<String>>,
    asking: RefCell<Option<Rc<Asking>>>,
}

struct Row {
    /// The separator and the line.
    root: gtk::Box,
    words: gtk::Box,
    size: gtk::Label,
    end: gtk::Box,
    words_built: u64,
    menu_built: u64,
    /// "Free this copy\u{2026}" of the menu.
    free: Option<gtk::Button>,
}

fn named<W: IsA<gtk::Widget>>(name: &str, widget: W) -> W {
    widget.set_widget_name(name);
    widget
}

fn wrapped(label: gtk::Label) -> gtk::Label {
    label.set_wrap(true);
    label.set_wrap_mode(gtk::pango::WrapMode::WordChar);
    label.set_xalign(0.0);
    label
}

fn text(words: &str) -> gtk::Label {
    wrapped(label(words))
}

fn quiet(words: &str) -> gtk::Label {
    wrapped(dim_label(words))
}

fn button(name: &str, words: &str) -> gtk::Button {
    let button = named(name, gtk::Button::with_label(words));
    button.set_valign(gtk::Align::Center);
    button
}

fn line() -> gtk::Box {
    gtk::Box::new(gtk::Orientation::Horizontal, 8)
}

fn stack(spacing: i32) -> gtk::Box {
    gtk::Box::new(gtk::Orientation::Vertical, spacing)
}

fn card() -> gtk::Box {
    let card = stack(10);
    card.add_css_class("card");
    card.add_css_class("sy-panel");
    card
}

fn day(at: DateTime<Utc>) -> String {
    at.with_timezone(&Local).format("%-d %B").to_string()
}

fn connected(state: &AppState) -> bool {
    matches!(state.connection, Connection::Connected { .. })
}

impl DiskPage {
    pub fn new(ctx: Rc<Ctx>) -> Rc<DiskPage> {
        let root = stack(0);
        let column = stack(18);
        column.set_margin_top(18);
        column.set_margin_bottom(18);
        column.set_margin_start(12);
        column.set_margin_end(12);
        let copies = card();
        let title = text("Old copies of the code");
        title.add_css_class("heading");
        copies.append(&title);
        let (head, list, tail) = (stack(10), stack(10), stack(10));
        copies.append(&head);
        copies.append(&list);
        copies.append(&tail);
        let removed = stack(0);
        let scroller = scrolled(&clamped(&column, 860));
        scroller.set_vexpand(true);
        root.append(&scroller);
        let page = Rc::new(DiskPage {
            root,
            ctx,
            column,
            copies,
            head,
            list,
            tail,
            removed,
            rows: RefCell::default(),
            built: Cell::new(0),
            all: Cell::new(false),
            named: RefCell::default(),
            asking: RefCell::new(None),
        });
        // The list is read for who looks at it.
        let ctx = page.ctx.clone();
        page.root
            .connect_map(move |_| ctx.controller.show_disk(true));
        // Another page was chosen: nothing stays asked behind the owner's back.
        let weak = Rc::downgrade(&page);
        page.root.connect_unmap(move |_| {
            if let Some(page) = weak.upgrade() {
                page.ctx.controller.show_disk(false);
                page.ctx.controller.edit_disk(Disk::cancel);
                page.close_dialog();
            }
        });
        page
    }

    /// The confirmation on screen.
    pub fn dialog(&self) -> Option<adw::Dialog> {
        self.asking.borrow().as_ref().map(|a| a.dialog.clone())
    }

    /// For `--screen disk:all`: every row, with its names.
    pub fn show_everything(self: &Rc<Self>) {
        self.all.set(true);
        let disk = self.ctx.controller.snapshot().disk;
        let rows = disk.rows().into_iter().map(|c| c.id.clone());
        self.named.replace(rows.collect());
        self.redraw();
    }

    /// Draws again after something changed only here.
    fn redraw(self: &Rc<Self>) {
        self.built.set(0);
        self.refresh(&self.ctx.controller.snapshot());
    }

    fn edit(self: &Rc<Self>, f: impl FnOnce(&mut Disk)) {
        self.ctx.controller.edit_disk(f);
        self.redraw();
    }

    fn close_dialog(&self) {
        let asking = self.asking.borrow_mut().take();
        if let Some(asking) = asking {
            asking.dialog.force_close();
        }
    }

    pub fn refresh(self: &Rc<Self>, state: &AppState) {
        let disk = &state.disk;
        let now = Utc::now();
        // Which agents there are decides which rows open one.
        let agents: Vec<&String> = state.agents.keys().collect();
        let measured = measured_ago(disk, now);
        let sig = signature(&(disk, &agents, connected(state), measured)).max(1);
        if self.built.replace(sig) != sig {
            self.build(state, now);
        }
        self.ask(state);
    }

    fn build(self: &Rc<Self>, state: &AppState, now: DateTime<Utc>) {
        // Only now: a page that was never drawn says nothing.
        if self.copies.parent().is_none() {
            let heading = label("Disk");
            heading.add_css_class("title-2");
            self.column.append(&heading);
            self.column.append(&self.copies);
            self.column.append(&self.removed);
        }
        self.build_head(state, now);
        self.build_rows(state, now);
        self.build_tail(state);
        clear_box(&self.removed);
        if !state.disk.removed.is_empty() {
            self.removed.append(&self.removed_card(state));
        }
        self.removed.set_visible(!state.disk.removed.is_empty());
    }

    fn build_head(self: &Rc<Self>, state: &AppState, now: DateTime<Utc>) {
        let disk = &state.disk;
        let above = &self.head;
        clear_box(above);
        let rows = disk.rows();
        if !rows.is_empty() {
            let head = wrap_box(12, 6);
            let sum = named("sy-disk-total", text(&total(&rows)));
            sum.add_css_class("title-4");
            head.append(&sum);
            match disk.freeable().len() {
                0 => {}
                1 => head.append(&quiet("1 is merged and has no changes")),
                n => head.append(&quiet(&format!("{n} are merged and have no changes"))),
            }
            if disk.measuring {
                let spinner = gtk::Spinner::new();
                spinner.start();
                head.append(&spinner);
                head.append(&dim_label("Measuring\u{2026}"));
            } else {
                if let Some(ago) = measured_ago(disk, now) {
                    head.append(&dim_label(&format!("measured {ago}")));
                }
                let again = button("sy-disk-measure", "Measure again");
                again.add_css_class("flat");
                again.set_sensitive(!disk.busy() && !disk.loading() && connected(state));
                let ctx = self.ctx.clone();
                again.connect_clicked(move |_| ctx.controller.load_copies(true));
                head.append(&again);
            }
            above.append(&head);
        }
        if let Some(notice) = &disk.notice {
            above.append(&named("sy-disk-notice", text(notice)));
        }
        if let Some(error) = &disk.error {
            let row = line();
            let words = text(&visible(error));
            words.add_css_class("error");
            words.set_hexpand(true);
            row.append(&words);
            let retry = button("sy-disk-retry", "Try again");
            let ctx = self.ctx.clone();
            retry.connect_clicked(move |_| ctx.controller.load_copies(false));
            row.append(&retry);
            above.append(&row);
        }
        if let Some(result) = disk.result_text() {
            let row = line();
            let words = named("sy-disk-result", text(&result));
            words.set_hexpand(true);
            row.append(&words);
            let ok = button("sy-disk-result-ok", "OK");
            let weak = Rc::downgrade(self);
            ok.connect_clicked(move |_| {
                if let Some(page) = weak.upgrade() {
                    page.edit(Disk::dismiss_result);
                }
            });
            row.append(&ok);
            above.append(&row);
        }
        for host in &disk.not_listed {
            above.append(&quiet(&format!("Not listed: {}", visible(host))));
        }
        if disk.list.is_none() {
            if disk.error.is_none() {
                above.append(&quiet("Looking at the copies\u{2026}"));
            }
        } else if rows.is_empty() {
            above.append(&quiet("There is no old copy of the code."));
        }
        above.set_visible(above.first_child().is_some());
    }

    fn build_rows(self: &Rc<Self>, state: &AppState, now: DateTime<Utc>) {
        let shown = state.disk.shown_rows(self.all.get());
        let mut rows = self.rows.borrow_mut();
        rows.retain(|id, row| {
            let stays = shown.iter().any(|c| c.id == *id);
            if !stays {
                self.list.remove(&row.root);
            }
            stays
        });
        let mut before: Option<gtk::Box> = None;
        for copy in &shown {
            let row = rows.entry(copy.id.clone()).or_insert_with(|| {
                let row = Row::new(&copy.id);
                self.list.append(&row.root);
                row
            });
            self.update_row(row, state, copy, now);
            self.list.reorder_child_after(&row.root, before.as_ref());
            before = Some(row.root.clone());
        }
        self.list.set_visible(!shown.is_empty());
    }

    fn build_tail(self: &Rc<Self>, state: &AppState) {
        let disk = &state.disk;
        clear_box(&self.tail);
        let rows = disk.rows();
        let shown = disk.shown_rows(self.all.get());
        if rows.len() > shown.len() {
            let more = button(
                "sy-disk-more",
                &format!("Show {} more", rows.len() - shown.len()),
            );
            more.add_css_class("flat");
            more.add_css_class("sy-flush");
            more.add_css_class("accent");
            more.set_halign(gtk::Align::Start);
            let weak = Rc::downgrade(self);
            more.connect_clicked(move |_| {
                if let Some(page) = weak.upgrade() {
                    page.all.set(true);
                    page.redraw();
                }
            });
            self.tail.append(&more);
        }
        if !rows.is_empty() {
            self.tail
                .append(&gtk::Separator::new(gtk::Orientation::Horizontal));
            self.tail.append(&self.foot(state));
        }
        self.tail.set_visible(!rows.is_empty());
    }

    fn foot(self: &Rc<Self>, state: &AppState) -> gtk::Box {
        let disk = &state.disk;
        let foot = line();
        if let Some(job) = disk.job.as_ref().filter(|j| j.current.is_some()) {
            let bar = gtk::ProgressBar::new();
            bar.set_fraction(f64::from(job.done) / f64::from(job.total.max(1)));
            bar.set_hexpand(true);
            bar.set_valign(gtk::Align::Center);
            foot.append(&bar);
            foot.append(&label(&format!("{} of {}", job.done, job.total)));
            let stop = button(
                "sy-disk-stop",
                if job.stopping {
                    "Stopping after this copy\u{2026}"
                } else {
                    "Stop"
                },
            );
            stop.set_sensitive(!job.stopping && connected(state));
            let ctx = self.ctx.clone();
            stop.connect_clicked(move |_| ctx.controller.stop_freeing());
            foot.append(&stop);
            return foot;
        }
        let words = quiet("Kept: everything with work that exists only here");
        words.set_hexpand(true);
        foot.append(&words);
        let freeable = disk.freeable();
        if !freeable.is_empty() {
            let free = button(
                "sy-disk-free",
                &format!("{}\u{2026}", free_label(&freeable)),
            );
            free.add_css_class("suggested-action");
            free.set_sensitive(!disk.busy() && connected(state));
            let weak = Rc::downgrade(self);
            free.connect_clicked(move |_| {
                if let Some(page) = weak.upgrade() {
                    page.edit(|d| d.ask_free(None));
                }
            });
            foot.append(&free);
        }
        foot
    }

    fn update_row(
        self: &Rc<Self>,
        row: &mut Row,
        state: &AppState,
        copy: &WorkCopy,
        now: DateTime<Utc>,
    ) {
        let disk = &state.disk;
        let agent = copy
            .session_id
            .as_ref()
            .filter(|id| state.agents.contains_key(*id))
            .cloned();
        row.size.set_text(&size_text(copy));
        let names: Vec<String> = copy
            .only_here
            .iter()
            .flat_map(|r| r.names.iter().map(|n| visible(n)))
            .collect();
        let named_here = !names.is_empty()
            && copy
                .only_here
                .iter()
                .any(|r| r.kind != ReasonKind::InProgress);
        let open = self.named.borrow().contains(&copy.id);
        let state_words = disk.row_state(&copy.id).map(|s| match s {
            RowState::Removing => "Removing\u{2026}".to_string(),
            RowState::Waiting => "Waiting its turn".into(),
            RowState::Unknown => "Not known whether it was removed".into(),
            RowState::Kept(reason) => format!("Kept: {reason}"),
        });
        let title = label_of(copy);
        let summary = summary(copy, now);
        let sig = signature(&(
            &title,
            &agent,
            &summary,
            &names,
            named_here,
            open,
            &state_words,
            copy.removable,
        ))
        .max(1);
        if row.words_built != sig {
            row.words_built = sig;
            clear_box(&row.words);
            let words = &row.words;
            let title = text(&title);
            match &agent {
                // By id: the rows may move under the pointer.
                Some(id) => {
                    let go = gtk::Button::new();
                    go.add_css_class("flat");
                    go.add_css_class("sy-flush");
                    go.set_halign(gtk::Align::Start);
                    go.set_tooltip_text(Some("Open the agent"));
                    go.set_child(Some(&title));
                    let (ctx, id) = (self.ctx.clone(), id.clone());
                    go.connect_clicked(move |_| {
                        ctx.command(UiCommand::OpenAgent(id.clone(), None))
                    });
                    words.append(&go);
                }
                None => words.append(&title),
            }
            if !copy.removable {
                title.add_css_class("dim-label");
            }
            let summary = quiet(&summary);
            summary.set_lines(2);
            summary.set_ellipsize(gtk::pango::EllipsizeMode::End);
            words.append(&summary);
            if named_here {
                let show = button(
                    &format!("sy-disk-names-{}", copy.id),
                    if open { "Hide names" } else { "Show names" },
                );
                show.add_css_class("flat");
                show.add_css_class("sy-flush");
                show.add_css_class("accent");
                show.set_halign(gtk::Align::Start);
                let (weak, id) = (Rc::downgrade(self), copy.id.clone());
                show.connect_clicked(move |_| {
                    if let Some(page) = weak.upgrade() {
                        let had = page.named.borrow_mut().remove(&id);
                        if !had {
                            page.named.borrow_mut().insert(id.clone());
                        }
                        page.redraw();
                    }
                });
                words.append(&show);
                if open {
                    let list = text(&names.join("\n"));
                    list.add_css_class("monospace");
                    list.set_selectable(true);
                    words.append(&list);
                }
            }
            if let Some(words_of) = state_words {
                let line = named(&format!("sy-disk-state-{}", copy.id), text(&words_of));
                line.add_css_class("warning");
                words.append(&line);
            }
        }
        // The menu is drawn again only when its items differ, so that an open one stays.
        let ignored: Vec<&String> = copy
            .only_here
            .iter()
            .filter(|r| r.kind == ReasonKind::Ignored)
            .flat_map(|r| &r.names)
            .collect();
        let sig = signature(&(&agent, &copy.project, &copy.path, &ignored, copy.removable)).max(1);
        if row.menu_built != sig {
            row.menu_built = sig;
            clear_box(&row.end);
            let (menu, free) = self.menu(copy, agent);
            row.end.append(&menu);
            row.free = free;
        }
        if let Some(free) = &row.free {
            let can = disk.freeable().iter().any(|c| c.id == copy.id);
            free.set_visible(can && !disk.busy() && connected(state));
        }
    }

    fn menu(
        self: &Rc<Self>,
        copy: &WorkCopy,
        agent: Option<String>,
    ) -> (gtk::MenuButton, Option<gtk::Button>) {
        let menu = named(&format!("sy-disk-menu-{}", copy.id), gtk::MenuButton::new());
        menu.set_icon_name("view-more-symbolic");
        menu.set_tooltip_text(Some("More"));
        menu.add_css_class("flat");
        menu.set_valign(gtk::Align::Center);
        let popover = gtk::Popover::new();
        let items = stack(2);
        let item = |name: &str, words: &str, act: Box<dyn Fn()>| {
            let item = named(name, gtk::Button::with_label(words));
            item.add_css_class("flat");
            if let Some(label) = item.child().and_downcast::<gtk::Label>() {
                label.set_xalign(0.0);
                label.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
                label.set_max_width_chars(60);
            }
            let popover = popover.downgrade();
            item.connect_clicked(move |_| {
                if let Some(popover) = popover.upgrade() {
                    popover.popdown();
                }
                act();
            });
            items.append(&item);
            item
        };
        let (weak, id) = (Rc::downgrade(self), copy.id.clone());
        // Shown only while it can be freed right now: see `update_row`.
        let free = copy.removable.then(|| {
            item(
                &format!("sy-copy-free-{}", copy.id),
                "Free this copy\u{2026}",
                Box::new(move || {
                    if let Some(page) = weak.upgrade() {
                        page.edit(|d| d.ask_free(Some(&id)));
                    }
                }),
            )
        });
        if let Some(id) = agent {
            let ctx = self.ctx.clone();
            item(
                "sy-copy-agent",
                "Open agent",
                Box::new(move || ctx.command(UiCommand::OpenAgent(id.clone(), None))),
            );
        }
        let ignored = copy
            .only_here
            .iter()
            .filter(|r| r.kind == ReasonKind::Ignored)
            .flat_map(|r| &r.names);
        for path in ignored {
            let Some(base) = build_name(path).filter(|_| !copy.project.is_empty()) else {
                continue;
            };
            let (weak, path, project) = (Rc::downgrade(self), path.clone(), copy.project.clone());
            item(
                "sy-copy-build",
                &format!(
                    "Count \u{201c}{}\u{201d} as build output here\u{2026}",
                    visible(&base)
                ),
                Box::new(move || {
                    if let Some(page) = weak.upgrade() {
                        page.ask_build_output(&path, &project);
                    }
                }),
            );
        }
        let (ctx, path) = (self.ctx.clone(), copy.path.clone());
        item(
            "sy-copy-path",
            "Copy path",
            Box::new(move || {
                if let Some(display) = gtk::gdk::Display::default() {
                    display.clipboard().set_text(&path);
                    ctx.toast("Path copied");
                }
            }),
        );
        popover.set_child(Some(&items));
        menu.set_popover(Some(&popover));
        (menu, free)
    }

    /// Files of this name stop keeping copies, so the owner says so once more.
    pub fn ask_build_output(self: &Rc<Self>, path: &str, project: &str) {
        let Some(name) = build_name(path) else {
            return;
        };
        let folder = project.rsplit('/').next().unwrap_or(project);
        let dialog = adw::AlertDialog::new(
            Some(&format!(
                "Count \u{201c}{}\u{201d} as build output in {}?",
                visible(&name),
                visible(folder)
            )),
            Some(
                "Every ignored file or folder of this name, in every copy of this project, no \
                 longer keeps a copy. It is deleted with a freed copy and cannot be brought back.",
            ),
        );
        dialog.add_response("cancel", "Cancel");
        dialog.add_response("count", "Count as build output");
        dialog.set_response_appearance("count", adw::ResponseAppearance::Destructive);
        dialog.set_close_response("cancel");
        dialog.set_default_response(Some("cancel"));
        let (ctx, path, project) = (self.ctx.clone(), path.to_string(), project.to_string());
        dialog.connect_response(Some("count"), move |_, _| {
            ctx.controller.count_as_build(&path, &project);
        });
        dialog.present(Some(&self.root));
    }

    fn removed_card(self: &Rc<Self>, state: &AppState) -> gtk::Box {
        let disk = &state.disk;
        let card = card();
        let title = label("Removed in the last 7 days");
        title.add_css_class("heading");
        card.append(&title);
        for copy in &disk.removed {
            card.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
            let row = line();
            let words = stack(2);
            words.set_hexpand(true);
            words.append(&text(&removed_label(copy)));
            if copy.not_known {
                words.append(&quiet("Not known yet whether it was removed"));
            } else {
                words.append(&quiet(&format!("removed {}", day(copy.removed_at))));
            }
            if let Some(problem) = disk.problems.get(&copy.id) {
                let problem = text(problem);
                problem.add_css_class("error");
                words.append(&problem);
            }
            row.append(&words);
            if !copy.not_known {
                let restoring = disk.restoring.contains(&copy.id);
                let back = button(
                    &format!("sy-disk-back-{}", copy.id),
                    if restoring {
                        "Bringing back\u{2026}"
                    } else {
                        "Bring back"
                    },
                );
                back.set_tooltip_text(Some(
                    "Makes the folder again on its branch. Build files are built again.",
                ));
                back.set_sensitive(!restoring && !disk.running() && connected(state));
                let (ctx, id) = (self.ctx.clone(), copy.id.clone());
                back.connect_clicked(move |_| ctx.controller.restore_copy(&id));
                row.append(&back);
            }
            card.append(&row);
        }
        card
    }

    /// Opens, updates or closes the confirmation as the model has it.
    fn ask(self: &Rc<Self>, state: &AppState) {
        let Some(confirmation) = &state.disk.confirmation else {
            return self.close_dialog();
        };
        if !self.root.is_mapped() {
            return;
        }
        let open = self.asking.borrow().clone();
        let asking = open.unwrap_or_else(|| {
            let asking = Asking::new(self, confirmation);
            self.asking.replace(Some(asking.clone()));
            asking.dialog.present(Some(&self.root));
            asking.cancel.grab_focus();
            asking
        });
        asking.update(self, state, confirmation);
    }
}

impl Row {
    fn new(id: &str) -> Row {
        let root = stack(10);
        root.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
        let across = named(&format!("sy-disk-row-{id}"), line());
        let words = stack(2);
        words.set_hexpand(true);
        across.append(&words);
        let size = label("");
        size.add_css_class("numeric");
        size.set_valign(gtk::Align::Center);
        across.append(&size);
        let end = line();
        across.append(&end);
        root.append(&across);
        Row {
            root,
            words,
            size,
            end,
            words_built: 0,
            menu_built: 0,
            free: None,
        }
    }
}

/// `label` is taken by the widget helper.
fn label_of(copy: &WorkCopy) -> String {
    app_core::copies::label(copy)
}

/// "3 h ago" for the oldest measurement, once it is not of just now.
fn measured_ago(disk: &Disk, now: DateTime<Utc>) -> Option<String> {
    let oldest = disk.rows().iter().filter_map(|c| c.measured_at).min()?;
    (now - oldest > Duration::seconds(300)).then(|| relative_time(oldest, now))
}

/// The confirmation: every folder that goes, and nothing that Return could set off.
struct Asking {
    dialog: adw::Dialog,
    warning: gtk::Label,
    list: gtk::Box,
    finishing: gtk::Label,
    changed: gtk::Box,
    cancel: gtk::Button,
    confirm: gtk::Button,
    /// The rows the list was built from.
    built: RefCell<Vec<WorkCopy>>,
    /// The lines that are dimmed when their row is taken out.
    lines: RefCell<Vec<(String, gtk::Box)>>,
}

impl Asking {
    fn new(page: &Rc<DiskPage>, confirmation: &Confirmation) -> Rc<Asking> {
        let dialog = adw::Dialog::new();
        dialog.set_title(if confirmation.only.is_some() {
            "Free this copy"
        } else {
            "Free disk space"
        });
        dialog.set_content_width(620);
        dialog.set_content_height(560);
        let toolbar = adw::ToolbarView::new();
        toolbar.add_top_bar(&adw::HeaderBar::new());

        let body = stack(10);
        body.set_margin_start(18);
        body.set_margin_end(18);
        body.set_margin_bottom(12);
        let warning = text("");
        body.append(&warning);
        let list = stack(8);
        body.append(&list);
        let scroller = scrolled(&body);
        scroller.set_vexpand(true);
        toolbar.set_content(Some(&scroller));

        let bottom = stack(8);
        bottom.set_margin_start(18);
        bottom.set_margin_end(18);
        bottom.set_margin_top(8);
        bottom.set_margin_bottom(12);
        let finishing = text("");
        bottom.append(&finishing);
        let changed = named("sy-copy-changed", line());
        let words = text("The list changed while you were looking.");
        words.add_css_class("warning");
        words.set_hexpand(true);
        changed.append(&words);
        let again = button("sy-copy-shownew", "Show the new list");
        changed.append(&again);
        bottom.append(&changed);
        let buttons = line();
        buttons.set_halign(gtk::Align::End);
        let cancel = button("sy-copy-cancel", "Cancel");
        buttons.append(&cancel);
        let confirm = button("sy-copy-confirm", "Free");
        confirm.add_css_class("destructive-action");
        let keys = gtk::EventControllerKey::new();
        keys.set_name(Some("sy-no-return"));
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        keys.connect_key_pressed(|_, key, _, _| {
            use gtk::gdk::Key;
            if matches!(key, Key::Return | Key::KP_Enter | Key::ISO_Enter) {
                glib::Propagation::Stop
            } else {
                glib::Propagation::Proceed
            }
        });
        confirm.add_controller(keys);
        buttons.append(&confirm);
        bottom.append(&buttons);
        toolbar.add_bottom_bar(&bottom);
        dialog.set_child(Some(&toolbar));

        let weak = Rc::downgrade(page);
        again.connect_clicked(move |_| {
            if let Some(page) = weak.upgrade() {
                page.edit(Disk::show_new_list);
            }
        });
        let weak = Rc::downgrade(page);
        cancel.connect_clicked(move |_| {
            if let Some(page) = weak.upgrade() {
                page.edit(Disk::cancel);
            }
        });
        let weak = Rc::downgrade(page);
        confirm.connect_clicked(move |_| {
            if let Some(page) = weak.upgrade() {
                page.ctx.controller.free_copies();
                page.redraw();
            }
        });
        // Escape and the header's close button.
        let weak = Rc::downgrade(page);
        dialog.connect_closed(move |closed| {
            if let Some(page) = weak.upgrade() {
                // The page forgets a dialog before it closes it itself.
                let ours = page.dialog().is_some_and(|d| d == *closed);
                if ours {
                    page.asking.take();
                    page.ctx.controller.edit_disk(Disk::cancel);
                }
            }
        });
        Rc::new(Asking {
            dialog,
            warning,
            list,
            finishing,
            changed,
            cancel,
            confirm,
            built: RefCell::default(),
            lines: RefCell::default(),
        })
    }

    fn update(&self, page: &Rc<DiskPage>, state: &AppState, confirmation: &Confirmation) {
        let disk = &state.disk;
        if *self.built.borrow() != confirmation.rows {
            self.fill(page, confirmation);
        }
        for (id, line) in self.lines.borrow().iter() {
            line.set_opacity(if confirmation.excluded.contains(id) {
                0.5
            } else {
                1.0
            });
        }
        let chosen = confirmation.chosen();
        self.warning.set_text(&confirmation.warning());
        let words = finishing(&chosen);
        self.finishing.set_visible(words.is_some());
        self.finishing.set_text(&words.unwrap_or_default());
        let changed = disk.confirmation_changed();
        self.changed.set_visible(changed);
        self.confirm.set_label(&if chosen.is_empty() {
            "Free".into()
        } else {
            free_label(&chosen)
        });
        self.confirm
            .set_sensitive(!chosen.is_empty() && !changed && !disk.busy() && connected(state));
    }

    fn fill(&self, page: &Rc<DiskPage>, confirmation: &Confirmation) {
        let new = !self.built.borrow().is_empty();
        self.built.replace(confirmation.rows.clone());
        clear_box(&self.list);
        self.lines.borrow_mut().clear();
        for copy in &confirmation.rows {
            let row = line();
            if confirmation.only.is_none() {
                let check = named(
                    &format!("sy-copy-check-{}", copy.id),
                    gtk::CheckButton::new(),
                );
                check.set_active(!confirmation.excluded.contains(&copy.id));
                check.set_valign(gtk::Align::Start);
                let (weak, id) = (Rc::downgrade(page), copy.id.clone());
                check.connect_toggled(move |_| {
                    if let Some(page) = weak.upgrade() {
                        page.edit(|d| d.toggle(&id));
                    }
                });
                row.append(&check);
            }
            let words = stack(2);
            words.set_hexpand(true);
            words.append(&text(&label_of(copy)));
            let path = named(
                &format!("sy-copy-path-{}", copy.id),
                quiet(&visible(&copy.path)),
            );
            path.add_css_class("monospace");
            path.set_selectable(true);
            path.set_focusable(false);
            words.append(&path);
            if copy.kind == CopyKind::Scratch {
                words.append(&quiet("A scratch folder: it cannot be brought back"));
            }
            if copy.finishes_agent {
                words.append(&quiet("Its agent will be finished"));
            }
            row.append(&words);
            let size = label(&size_text(copy));
            size.set_valign(gtk::Align::Start);
            row.append(&size);
            self.list.append(&row);
            self.lines.borrow_mut().push((copy.id.clone(), row));
        }
        // A new list under the pointer: the keyboard starts again at Cancel.
        if new {
            self.cancel.grab_focus();
        }
    }
}

/// The line of an agent's page whose copy was removed.
pub struct RemovedBar {
    pub root: gtk::Box,
    words: gtk::Label,
    note: gtk::Label,
    back: gtk::Button,
    session: Rc<RefCell<String>>,
}

impl RemovedBar {
    pub fn new(ctx: Rc<Ctx>) -> RemovedBar {
        let root = named("sy-copy-bar", line());
        root.add_css_class("sy-banner");
        root.set_visible(false);
        let column = stack(2);
        column.set_hexpand(true);
        let words = text("");
        let note = quiet("");
        column.append(&words);
        column.append(&note);
        root.append(&column);
        let back = button("sy-copy-bar-back", "Bring back");
        root.append(&back);
        let session: Rc<RefCell<String>> = Rc::default();
        let id = session.clone();
        back.connect_clicked(move |_| ctx.controller.restore_copy_of(&id.borrow()));
        RemovedBar {
            root,
            words,
            note,
            back,
            session,
        }
    }

    pub fn update(&self, state: &AppState, session: &Session) {
        let Some(at) = session.copy_removed_at else {
            self.root.set_visible(false);
            return;
        };
        self.root.set_visible(true);
        self.session.replace(session.id.clone());
        self.words
            .set_text(&format!("Its copy was removed on {}", day(at)));
        let disk = &state.disk;
        let scratch = session.workspace_kind == WorkspaceKind::Scratch;
        let entry = disk.removed_copy(session);
        let note = if scratch {
            Some("A scratch folder cannot be brought back.".to_string())
        } else {
            disk.problem_of(session).map(str::to_string)
        };
        self.note.set_visible(note.is_some());
        self.note.set_text(&note.unwrap_or_default());
        self.back.set_visible(
            disk.supported
                && !scratch
                && Utc::now() - at < Duration::days(BACK_FOR_DAYS)
                && !entry.is_some_and(|e| e.not_known),
        );
        let restoring = entry.is_some_and(|e| disk.restoring.contains(&e.id));
        self.back.set_label(if restoring {
            "Bringing back\u{2026}"
        } else {
            "Bring back"
        });
        self.back
            .set_sensitive(!restoring && !disk.running() && connected(state));
    }
}
