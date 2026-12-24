//! Two agents, one file: the card of one, both patches side by side, and the list of all of them.
//! Nothing is held back by any of it. Paths, names and patches are plain text.

use crate::ctx::{Ctx, UiCommand};
use crate::util::*;
use adw::prelude::*;
use app_core::collisions;
use app_core::pulls::cut;
use app_core::state::AppState;
use serde_json::{json, Value};
use std::rc::Rc;
use switchyard_proto::*;

pub const FOOTNOTE: &str =
    "Lines that do not touch can still break each other. Agents on different computers are not compared.";

fn text(value: &str) -> gtk::Label {
    let l = label(&cut(value, 600));
    l.set_wrap(true);
    l.set_wrap_mode(gtk::pango::WrapMode::WordChar);
    l
}

fn button(name: &str, words: &str) -> gtk::Button {
    let b = gtk::Button::with_label(words);
    b.set_widget_name(name);
    b.set_valign(gtk::Align::Center);
    b
}

fn quiet(ctx: &Rc<Ctx>, card: &str, scope: &'static str) {
    let report = ctx.clone();
    ctx.call::<Value>(
        method::COLLISIONS_QUIET,
        json!({"id": card, "scope": scope}),
        move |result| report.handle(result, |_| {}),
    );
}

/// The card. `tell` opens the field for the second agent.
pub fn card(ctx: &Rc<Ctx>, state: &AppState, card: &Collision, tell: Rc<dyn Fn()>) -> gtk::Box {
    let outer = gtk::Box::new(gtk::Orientation::Vertical, 6);
    outer.set_widget_name(&format!("sy-collision-{}", card.id));
    outer.add_css_class("card");
    outer.add_css_class("sy-collision");
    let inner = gtk::Box::new(gtk::Orientation::Vertical, 4);
    inner.set_margin_start(12);
    inner.set_margin_end(12);
    inner.set_margin_top(8);
    inner.set_margin_bottom(8);
    outer.append(&inner);
    let grey = card.quiet || card.generated;
    let small = dim_label("Two agents, one file");
    small.add_css_class("caption");
    inner.append(&small);
    let headline = text(&collisions::headline(card));
    headline.add_css_class("heading");
    if grey {
        headline.add_css_class("dim-label");
    }
    inner.append(&headline);
    for side in &card.sides {
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        let name = gtk::Button::new();
        let words = label(&cut(&side.name, 100));
        words.set_ellipsize(gtk::pango::EllipsizeMode::End);
        name.set_child(Some(&words));
        name.add_css_class("flat");
        name.add_css_class("link");
        name.set_hexpand(true);
        name.set_halign(gtk::Align::Start);
        let (open, id) = (ctx.clone(), side.session_id.clone());
        name.connect_clicked(move |_| open.command(UiCommand::OpenAgent(id.clone(), None)));
        row.append(&name);
        row.append(&label(&collisions::lines(side)));
        row.append(&dim_label(collisions::state_word(side)));
        inner.append(&row);
    }
    let verdict = if card.generated {
        "A generated file: no notice is made of it."
    } else {
        collisions::verdict(card)
    };
    let verdict = text(verdict);
    verdict.add_css_class("dim-label");
    inner.append(&verdict);
    for note in &card.notes {
        let note = text(note);
        note.add_css_class("dim-label");
        note.add_css_class("caption");
        inner.append(&note);
    }

    let actions = wrap_box(8, 6);
    let diff = button("sy-collision-diff", "Show both changes");
    let (open, shown) = (ctx.clone(), card.clone());
    diff.connect_clicked(move |b| show_both(&open, b, &shown));
    actions.append(&diff);
    if !grey {
        let second = state.agents.get(&card.second);
        let interrupted = second.is_some_and(|s| {
            s.state == SessionState::WaitingOnMe
                && s.waiting_reason == Some(WaitingReason::Interrupted)
        });
        let ended =
            second.is_none_or(|s| matches!(s.state, SessionState::Done | SessionState::Failed));
        if ended {
            let words = dim_label("The second agent has ended.");
            actions.append(&words);
        } else if interrupted {
            let go = button("sy-collision-continue", "Continue the second one");
            let (ctx, id) = (ctx.clone(), card.second.clone());
            go.connect_clicked(move |_| crate::agent::continue_agent(&ctx, &id));
            actions.append(&go);
        } else {
            let say = button("sy-collision-tell", "Tell the second one");
            say.add_css_class("suggested-action");
            say.connect_clicked(move |_| tell());
            actions.append(&say);
        }
    }
    if card.quiet {
        let undo = button("sy-collision-undo", "Undo");
        let (ctx, id) = (ctx.clone(), card.id.clone());
        undo.connect_clicked(move |_| quiet(&ctx, &id, "undo"));
        actions.append(&undo);
    } else if !card.generated {
        let fine = button("sy-collision-fine", "It is fine");
        let (to, id) = (ctx.clone(), card.id.clone());
        fine.connect_clicked(move |_| quiet(&to, &id, "pair"));
        actions.append(&fine);
        let never = button("sy-collision-never", "Never for this file in this project");
        never.add_css_class("flat");
        let (to, id) = (ctx.clone(), card.id.clone());
        never.connect_clicked(move |_| quiet(&to, &id, "file"));
        actions.append(&never);
    }
    inner.append(&actions);
    outer
}

fn patch_column(name: &str, patch: &CollisionPatch) -> gtk::Box {
    let column = gtk::Box::new(gtk::Orientation::Vertical, 6);
    column.set_hexpand(true);
    let title = text(name);
    title.add_css_class("heading");
    column.append(&title);
    let view = gtk::TextView::new();
    view.set_editable(false);
    view.set_cursor_visible(false);
    view.set_monospace(true);
    view.set_left_margin(8);
    view.set_top_margin(6);
    view.set_direction(gtk::TextDirection::Ltr);
    view.buffer().set_text(&patch.patch);
    let scroll = scrolled(&view);
    scroll.set_hscrollbar_policy(gtk::PolicyType::Automatic);
    scroll.add_css_class("card");
    column.append(&scroll);
    if patch.cut {
        column.append(&dim_label("The rest of this change is not shown."));
    }
    column
}

fn dialog(title: &str, width: i32, content: &impl IsA<gtk::Widget>) -> adw::Dialog {
    let view = adw::ToolbarView::new();
    view.add_top_bar(&adw::HeaderBar::new());
    view.set_content(Some(content));
    let dialog = adw::Dialog::new();
    dialog.set_title(title);
    dialog.set_content_width(width);
    dialog.set_content_height(560);
    dialog.set_child(Some(&view));
    dialog
}

pub fn show_both(ctx: &Rc<Ctx>, over: &impl IsA<gtk::Widget>, card: &Collision) {
    let columns = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    columns.set_homogeneous(true);
    columns.set_margin_start(12);
    columns.set_margin_end(12);
    columns.set_margin_bottom(12);
    let shown = dialog(&cut(&card.path, 120), 1000, &columns);
    shown.set_widget_name("sy-collision-both");
    shown.present(Some(over));
    let (report, card) = (ctx.clone(), card.clone());
    ctx.call::<CollisionDiff>(
        method::COLLISIONS_DIFF,
        json!({"id": card.id}),
        move |result| match result {
            Ok(diff) => {
                for patch in &diff.sides {
                    let side = card.sides.iter().find(|s| s.session_id == patch.session_id);
                    let name = side.map_or("Another agent", |s| s.name.as_str());
                    columns.append(&patch_column(name, patch));
                }
            }
            Err(e) => report.report(&e),
        },
    );
}

/// The list of all of them: also the quiet ones and generated files.
pub struct AllFiles {
    dialog: adw::Dialog,
    list: gtk::Box,
    ctx: Rc<Ctx>,
    shown: std::cell::Cell<u64>,
}

impl AllFiles {
    pub fn open(ctx: Rc<Ctx>, over: &impl IsA<gtk::Widget>) -> Rc<AllFiles> {
        let list = gtk::Box::new(gtk::Orientation::Vertical, 10);
        list.set_margin_start(16);
        list.set_margin_end(16);
        list.set_margin_top(8);
        list.set_margin_bottom(16);
        let dialog = dialog("Two agents, one file", 700, &scrolled(&list));
        dialog.set_widget_name("sy-collisions");
        dialog.present(Some(over));
        let all = Rc::new(AllFiles {
            dialog,
            list,
            ctx,
            shown: Default::default(),
        });
        all.refresh(&all.ctx.controller.snapshot());
        all
    }

    #[cfg(test)]
    pub(crate) fn widget(&self) -> gtk::Widget {
        self.dialog.clone().upcast()
    }

    pub fn refresh(&self, state: &AppState) {
        let states: Vec<_> = state
            .agents
            .values()
            .map(|s| (&s.id, s.state, s.waiting_reason))
            .collect();
        let sig = crate::ctx::signature(&(&state.collisions, &state.collision_notes, states));
        if self.shown.replace(sig) == sig {
            return;
        }
        clear_box(&self.list);
        if state.collisions.is_empty() {
            self.list
                .append(&dim_label("No file is changed by two agents."));
        }
        for shown in &state.collisions {
            let (ctx, dialog) = (self.ctx.clone(), self.dialog.clone());
            let (key, second) = (
                collisions::tell_key(&shown.id, &shown.second),
                shown.second.clone(),
            );
            // The words are written on the second agent's own page.
            let tell: Rc<dyn Fn()> = Rc::new(move || {
                ctx.tells.borrow_mut().open(&key);
                dialog.close();
                ctx.command(UiCommand::OpenAgent(second.clone(), None));
            });
            self.list.append(&card(&self.ctx, state, shown, tell));
        }
        for note in &state.collision_notes {
            let note = text(note);
            note.add_css_class("dim-label");
            self.list.append(&note);
        }
        let footnote = text(FOOTNOTE);
        footnote.add_css_class("dim-label");
        footnote.add_css_class("caption");
        self.list.append(&footnote);
    }
}
