//! The page "Routines": each routine, its runs and what an agent proposes. The words are in
//! `app_core::routines`. Names and prompts can come from an agent: plain text, never markup.

use crate::connectors::plain;
use crate::ctx::{Ctx, UiCommand};
use crate::insight_ui::{button, column, text, while_shown, Rows};
use crate::routine_form;
use crate::util::{clamped, scrolled, wrap_box};
use adw::prelude::*;
use app_core::routines::*;
use app_core::state::AppState;
use chrono::{Local, Utc};
use gtk::glib;
use serde_json::json;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};
use switchyard_proto::*;

/// "Approve" and "Reject" wait this long after a proposal first showed, changed or moved, so that
/// a click meant for what was there before does not answer it.
const ANSWER_WAITS: Duration = Duration::from_secs(1);

/// A proposal as its card shows it.
struct Held {
    proposal: RoutineProposal,
    rows: Vec<Row>,
    /// Its time as Core wrote it.
    at: String,
    since: Instant,
}

pub struct RoutinesPage {
    pub root: gtk::Box,
    ctx: Rc<Ctx>,
    add: gtk::Button,
    error: gtk::Label,
    /// What Core could not read of its file.
    file: gtk::Label,
    none: gtk::Label,
    rows: Rows,
    /// The proposals on screen, by routine: a button sends what its card showed.
    shown: RefCell<HashMap<String, Held>>,
    /// The routines and their proposals, in order: a change of these moves the cards.
    order: RefCell<Vec<(String, Option<String>)>>,
    /// The routine that a notice asked for, until its card is there.
    wanted: RefCell<Option<String>>,
    dialog: RefCell<glib::WeakRef<adw::Dialog>>,
    me: Weak<RoutinesPage>,
}

#[derive(Debug)]
struct Run {
    words: String,
    detail: Option<String>,
    needs_you: bool,
    /// The agent of the run, and whether it is still listed.
    agent: Option<(String, bool)>,
}

/// Everything a card shows: it is drawn again when this changes.
#[derive(Debug)]
struct Card {
    routine: Routine,
    status: String,
    what: String,
    reach: String,
    last: Option<Run>,
    open: bool,
    runs: Option<Vec<Run>>,
    problem: Option<String>,
    proposal: Vec<Row>,
    busy: bool,
    can_approve: bool,
    can_reject: bool,
    /// Why the connections of the proposal cannot be named.
    unread: Option<String>,
}

fn quiet(words: &str, name: &str) -> gtk::Label {
    let label = text(words, "sy-conn-quiet");
    label.set_widget_name(name);
    label
}

impl RoutinesPage {
    pub fn new(ctx: Rc<Ctx>) -> Rc<RoutinesPage> {
        let content = gtk::Box::new(gtk::Orientation::Vertical, 12);
        content.set_margin_top(16);
        content.set_margin_bottom(16);
        content.set_margin_start(16);
        content.set_margin_end(16);
        let top = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        top.append(&text(INTRO, "sy-conn-quiet"));
        let add = gtk::Button::with_label("New routine");
        add.set_widget_name("sy-routines-add");
        add.set_valign(gtk::Align::Start);
        top.append(&add);
        content.append(&top);
        let error = text("", "sy-conn-problem");
        error.set_widget_name("sy-routines-error");
        error.set_visible(false);
        content.append(&error);
        let file = text("", "sy-conn-problem");
        file.set_widget_name("sy-routines-file-problem");
        file.set_visible(false);
        content.append(&file);
        let none = quiet(NONE_YET, "sy-routines-none");
        none.set_visible(false);
        content.append(&none);
        let rows = Rows::new(12);
        content.append(&rows.root);
        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let scroller = scrolled(&clamped(&content, 900));
        scroller.set_vexpand(true);
        root.append(&scroller);

        let page = Rc::new_cyclic(|me| RoutinesPage {
            root,
            ctx: ctx.clone(),
            add,
            error,
            file,
            none,
            rows,
            shown: RefCell::default(),
            order: RefCell::default(),
            wanted: RefCell::default(),
            dialog: RefCell::default(),
            me: me.clone(),
        });
        let weak = page.me.clone();
        page.add.connect_clicked(move |_| {
            if let Some(page) = weak.upgrade() {
                page.open_form(None);
            }
        });
        let weak = page.me.clone();
        while_shown(
            &page.root,
            &ctx,
            move |controller, shown| {
                if let Some(page) = weak.upgrade().filter(|_| !shown) {
                    page.shown.borrow_mut().clear();
                }
                controller.show_routines(shown);
            },
            // The times are said from today's point of view.
            None,
        );
        page
    }

    /// The card of the routine of this name, which a notice about a proposal asks for.
    pub fn show_proposal(&self, name: &str) {
        let state = self.ctx.controller.snapshot();
        if let Some(routine) = state.routines.proposed(name) {
            self.shown.borrow_mut().remove(&routine.id);
        }
        self.wanted.replace(Some(name.to_string()));
        if let Some(page) = self.me.upgrade() {
            page.refresh(&self.ctx.controller.snapshot());
        }
    }

    pub fn refresh(self: &Rc<Self>, state: &AppState) {
        let part = &state.routines;
        self.add.set_sensitive(state.is_connected());
        self.error.set_visible(part.error.is_some());
        self.error
            .set_text(&shown(part.error.as_deref().unwrap_or_default()));
        self.file.set_visible(part.file_problem.is_some());
        self.file
            .set_text(&shown(part.file_problem.as_deref().unwrap_or_default()));
        // Said only after a good reading.
        let empty = part.list.as_ref().is_some_and(|l| l.is_empty());
        self.none.set_visible(empty && part.error.is_none());
        let now = Utc::now();
        let order: Vec<(String, Option<String>)> = part
            .list
            .iter()
            .flat_map(|l| l.iter())
            .map(|r| (r.id.clone(), part.proposal_at.get(&r.id).cloned()))
            .collect();
        if *self.order.borrow() != order {
            self.shown.borrow_mut().clear();
            self.order.replace(order);
        }
        let list = part.list.iter().flat_map(|l| l.iter());
        let cards: Vec<(String, Card)> = list
            .map(|routine| (routine.id.clone(), self.card_of(state, routine, now)))
            .collect();
        self.shown.borrow_mut().retain(|id, _| {
            cards
                .iter()
                .any(|(of, c)| of == id && !c.proposal.is_empty())
        });
        self.rows.set(&cards, |card| self.card(card).upcast());
        self.focus_wanted(state);
    }

    fn focus_wanted(&self, state: &AppState) {
        let Some(name) = self.wanted.borrow().clone() else {
            return;
        };
        let Some(routine) = state.routines.proposed(&name) else {
            return;
        };
        let wanted = format!("sy-routine:{}", routine.id);
        let found = std::iter::successors(self.rows.root.first_child(), |w| w.next_sibling())
            .filter_map(|holder| holder.first_child())
            .find(|card| card.widget_name() == wanted);
        if let Some(card) = found.filter(|c| c.is_mapped()) {
            self.wanted.replace(None);
            // Once it has its place, so that the page can scroll to it.
            glib::idle_add_local_once(move || {
                card.grab_focus();
            });
        }
    }

    fn card_of(
        self: &Rc<Self>,
        state: &AppState,
        routine: &Routine,
        now: chrono::DateTime<Utc>,
    ) -> Card {
        let part = &state.routines;
        let saved = part.saved.as_deref();
        let run = |run: &RoutineRun| Run {
            words: run_words(run, now),
            detail: run_detail(run),
            needs_you: run.state == RunState::NeedsYou,
            agent: run
                .session_id
                .as_ref()
                .map(|id| (id.clone(), state.agents.contains_key(id))),
        };
        let input = input_of(routine);
        let proposal = routine.proposal.as_ref().map_or_else(Vec::new, |p| {
            let approved = Some(&input).filter(|_| routine.approved);
            approval(&p.routine, approved, saved)
        });
        let needs = routine
            .proposal
            .as_ref()
            .is_some_and(|p| !p.routine.connections.is_empty());
        let settled = routine.proposal.as_ref().is_some_and(|p| {
            let at = part.proposal_at.get(&routine.id);
            at.is_some_and(|at| self.settled(&routine.id, p, &proposal, at))
        });
        Card {
            status: status_words(routine, now),
            what: format!(
                "{} \u{b7} {}",
                schedule_words(&routine.schedule),
                place_words(&input)
            ),
            reach: reach_words(&routine.connections, saved),
            last: routine.last_run.as_ref().map(run),
            open: part.opened.contains(&routine.id),
            runs: part
                .runs
                .get(&routine.id)
                .map(|runs| runs.iter().take(50).map(run).collect()),
            problem: part.problems.get(&routine.id).map(|p| shown(p)),
            proposal,
            busy: part.busy.contains(&routine.id),
            can_approve: settled && (!needs || saved.is_some()),
            can_reject: settled,
            unread: part
                .saved_error
                .as_ref()
                .filter(|_| needs && saved.is_none())
                .map(|why| shown(why)),
            routine: routine.clone(),
        }
    }

    /// True once this very proposal, in these words, was on screen long enough; draws again when
    /// it has been.
    fn settled(
        self: &Rc<Self>,
        id: &str,
        proposal: &RoutineProposal,
        rows: &[Row],
        at: &str,
    ) -> bool {
        // What is not on screen has not been looked at.
        if !self.root.is_mapped() {
            return false;
        }
        let mut held = self.shown.borrow_mut();
        match held.get(id) {
            Some(before) if before.proposal == *proposal && before.rows == rows => {
                before.since.elapsed() >= ANSWER_WAITS
            }
            _ => {
                let kept = Held {
                    proposal: proposal.clone(),
                    rows: rows.to_vec(),
                    at: at.to_string(),
                    since: Instant::now(),
                };
                held.insert(id.to_string(), kept);
                let weak = self.me.clone();
                glib::timeout_add_local_once(ANSWER_WAITS, move || {
                    if let Some(page) = weak.upgrade() {
                        page.refresh(&page.ctx.controller.snapshot());
                    }
                });
                false
            }
        }
    }

    fn run_line(&self, run: &Run, heading: &str, name: &str) -> gtk::Box {
        let root = column(2, []);
        root.set_widget_name(name);
        let head = wrap_box(8, 4);
        let words = gtk::Label::new(Some(&format!("{heading}{}", run.words)));
        words.set_widget_name("sy-routine-run");
        words.set_xalign(0.0);
        words.set_wrap(true);
        head.append(&words);
        match &run.agent {
            Some((id, true)) => {
                let (ctx, id) = (self.ctx.clone(), id.clone());
                let name = format!("sy-routine-open:{id}");
                head.append(&button("Open agent", &name, move |_| {
                    ctx.command(UiCommand::OpenAgent(id.clone(), None));
                }));
            }
            Some((_, false)) => {
                let gone = gtk::Label::new(Some("Its agent is gone"));
                gone.add_css_class("sy-conn-quiet");
                head.append(&gone);
            }
            None => {}
        }
        root.append(&head);
        if let Some(detail) = &run.detail {
            let css = match run.needs_you {
                true => "sy-conn-problem caption",
                false => "sy-conn-quiet caption",
            };
            let label = text(detail, css);
            label.set_selectable(true);
            label.set_lines(6);
            label.set_ellipsize(gtk::pango::EllipsizeMode::End);
            root.append(&label);
        }
        root
    }

    fn card(self: &Rc<Self>, card: &Card) -> gtk::Box {
        let routine = &card.routine;
        let id = &routine.id;
        let name = shown(&routine.name);
        let root = column(6, []);
        root.set_widget_name(&format!("sy-routine:{id}"));
        root.add_css_class("card");
        root.add_css_class("sy-insight-card");
        root.set_focusable(true);
        root.update_property(&[gtk::accessible::Property::Label(&name)]);

        let head = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let title = plain(&name);
        title.add_css_class("heading");
        title.set_hexpand(true);
        title.set_widget_name("sy-routine-name");
        head.append(&title);
        if routine.approved {
            let on = gtk::Switch::new();
            on.set_widget_name(&format!("sy-routine-on:{id}"));
            on.set_valign(gtk::Align::Center);
            on.set_active(routine.enabled);
            on.set_sensitive(!card.busy);
            on.set_tooltip_text(Some("On"));
            on.update_property(&[gtk::accessible::Property::Label(&format!("On, {name}"))]);
            let (controller, of) = (self.ctx.controller.clone(), id.clone());
            on.connect_active_notify(move |on| {
                let params = json!({"id": of, "on": on.is_active()});
                controller.change_routine(&of, METHOD_ROUTINES_ENABLE, params);
            });
            head.append(&on);
        }
        root.append(&head);
        let status = text(&card.status, "heading");
        status.set_widget_name("sy-routine-status");
        root.append(&status);
        if routine.approved {
            root.append(&quiet(&card.what, "sy-routine-what"));
            root.append(&quiet(&card.reach, "sy-routine-reach"));
            if let Some(run) = &card.last {
                root.append(&self.run_line(run, "Last run: ", "sy-routine-last"));
            }
        }
        if let Some(problem) = &card.problem {
            let label = text(problem, "sy-conn-problem");
            label.set_widget_name("sy-routine-problem");
            root.append(&label);
        }
        if let Some(proposal) = &routine.proposal {
            root.append(&self.proposal(card, proposal));
        }
        if !routine.approved {
            return root;
        }
        let runs = gtk::Expander::new(Some("Runs"));
        runs.set_widget_name(&format!("sy-routine-runs:{id}"));
        runs.set_expanded(card.open);
        let list = column(6, []);
        match &card.runs {
            Some(runs) if !runs.is_empty() => {
                for run in runs {
                    list.append(&self.run_line(run, "", "sy-routine-past"));
                }
            }
            Some(_) => list.append(&quiet(NO_RUNS, "sy-routine-no-runs")),
            None => {}
        }
        runs.set_child(Some(&list));
        let (controller, of) = (self.ctx.controller.clone(), id.clone());
        runs.connect_expanded_notify(move |runs| controller.open_runs(&of, runs.is_expanded()));
        root.append(&runs);

        let actions = wrap_box(6, 4);
        actions.set_halign(gtk::Align::End);
        for (label, word, enabled) in [
            ("Run now", "run", !card.busy),
            ("Edit", "edit", true),
            ("Delete", "delete", !card.busy),
        ] {
            let button = self.action(label, word, id, &name);
            button.set_sensitive(enabled);
            actions.append(&button);
        }
        root.append(&actions);
        root
    }

    fn proposal(&self, card: &Card, proposal: &RoutineProposal) -> gtk::Box {
        let id = &card.routine.id;
        let name = shown(&card.routine.name);
        let root = column(6, []);
        root.set_widget_name(&format!("sy-routine-proposal:{id}"));
        let what = match card.routine.approved {
            true => "A change proposed",
            false => "Proposed",
        };
        let head = text(
            &format!("{what} by the agent {}. Not in use.", shown(&proposal.by)),
            "heading sy-conn-problem",
        );
        head.set_widget_name("sy-routine-proposed-by");
        root.append(&head);
        for row in &card.proposal {
            let block = column(1, []);
            let label = match row.before {
                Some(_) => format!("{} \u{b7} changed", row.label),
                None => row.label.to_string(),
            };
            block.append(&text(&label, "caption-heading sy-conn-quiet"));
            match &row.before {
                Some(before) => {
                    block.append(&text(&format!("Now: {before}"), "sy-conn-quiet"));
                    block.append(&text(&format!("Proposed: {}", row.after), ""));
                }
                None => block.append(&text(&row.after, "")),
            }
            root.append(&block);
        }
        if let Some(why) = &card.unread {
            let words = format!(
                "The saved connections could not be read, so this cannot be approved yet: {why}"
            );
            let label = text(&words, "sy-conn-problem");
            label.set_widget_name("sy-routine-unread");
            root.append(&label);
            let controller = self.ctx.controller.clone();
            let retry = button("Try again", &format!("sy-routine-retry:{id}"), move |_| {
                controller.load_saved_connections();
            });
            retry.set_halign(gtk::Align::Start);
            root.append(&retry);
        }
        let actions = wrap_box(6, 4);
        actions.set_halign(gtk::Align::End);
        let reject = self.action("Reject", "reject", id, &name);
        reject.set_sensitive(!card.busy && card.can_reject);
        actions.append(&reject);
        let approve = self.action("Approve", "approve", id, &name);
        approve.set_sensitive(!card.busy && card.can_approve);
        actions.append(&approve);
        root.append(&actions);
        root
    }

    fn action(&self, label: &str, word: &'static str, id: &str, name: &str) -> gtk::Button {
        let (weak, id) = (self.me.clone(), id.to_string());
        let widget = format!("sy-routine-{word}:{id}");
        let button = button(label, &widget, move |_| {
            if let Some(page) = weak.upgrade() {
                page.act(word, &id);
            }
        });
        button.remove_css_class("flat");
        // A screen reader hears which routine the button is about.
        let of = format!("{label}, {name}");
        button.update_property(&[gtk::accessible::Property::Label(&of)]);
        button
    }

    fn act(&self, word: &str, id: &str) {
        let state = self.ctx.controller.snapshot();
        let Some(routine) = state.routines.get(id) else {
            return;
        };
        let controller = &self.ctx.controller;
        match word {
            "run" => controller.change_routine(id, METHOD_ROUTINES_RUN_NOW, json!({ "id": id })),
            "edit" => self.open_form(Some(input_of(routine))),
            "delete" => self.ask_delete(&state, routine),
            // What the card showed is answered, not what Core has by now.
            "approve" | "reject" => {
                let held = self.shown.borrow().get(id).map(|h| (h.at.clone(), h.since));
                let Some((at, since)) = held else {
                    return;
                };
                if since.elapsed() < ANSWER_WAITS {
                    return;
                }
                let method = match word {
                    "approve" => METHOD_ROUTINES_APPROVE,
                    _ => METHOD_ROUTINES_REJECT,
                };
                // The time as Core wrote it.
                let params = json!({"id": id, "at": at});
                controller.change_routine(id, method, params);
            }
            _ => {}
        }
    }

    fn ask_delete(&self, state: &AppState, routine: &Routine) {
        let root = state.settings.as_ref().map(|s| s.scratch_root.clone());
        let (heading, body) = delete_question(routine, root.as_deref().unwrap_or_default());
        let dialog = adw::AlertDialog::new(Some(&heading), Some(&body));
        dialog.add_responses(&[("cancel", "Cancel"), ("confirm", "Delete")]);
        dialog.set_response_appearance("confirm", adw::ResponseAppearance::Destructive);
        dialog.set_default_response(Some("cancel"));
        dialog.set_close_response("cancel");
        let (controller, id) = (self.ctx.controller.clone(), routine.id.clone());
        dialog.connect_response(None, move |_, response| {
            if response == "confirm" {
                controller.change_routine(&id, METHOD_ROUTINES_DELETE, json!({ "id": id }));
            }
        });
        dialog.present(Some(&self.root));
    }

    fn open_form(&self, input: Option<RoutineInput>) {
        let state = self.ctx.controller.snapshot();
        let now = Local::now();
        let draft = match &input {
            Some(input) => Draft::of(input, now),
            None => Draft::new(state.default_agent(), now),
        };
        let dialog = routine_form::present(&self.ctx, &self.root, &state, draft);
        self.dialog.borrow().set(Some(&dialog));
    }
}
