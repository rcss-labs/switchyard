//! The card of the limits: how much of each plan is used, when it is new, and the two switches. A
//! figure that no tool told is not shown. Used on Usage and at the foot of the sidebar.

use crate::ctx::{on_main, Ctx};
use crate::util::*;
use adw::prelude::*;
use app_core::limits::{self, CONTINUE_SWITCH, SUGGEST_SWITCH};
use app_core::pulls::cut;
use app_core::state::AppState;
use app_core::viewmodel::agent_kind_label;
use chrono::Utc;
use std::cell::Cell;
use std::rc::Rc;
use switchyard_proto::*;

const NEVER_OVER_WORDS: &str = "Nothing is typed into a terminal you typed in since the agent's \
     last message; you are told that it waits.";

pub struct LimitsCard {
    pub root: gtk::Box,
    ctx: Rc<Ctx>,
    rows: gtk::Box,
    keep_going: gtk::Switch,
    suggest: gtk::Switch,
    waiting: gtk::Label,
    by_itself: gtk::Label,
    now: gtk::Label,
    shown: Cell<u64>,
    /// Saves on their way: until they are answered the switches say what the owner chose.
    saving: Cell<u32>,
    setting: Cell<bool>,
}

fn wrapped(words: &str, css: &[&str]) -> gtk::Label {
    let l = label(words);
    l.set_wrap(true);
    l.set_wrap_mode(gtk::pango::WrapMode::WordChar);
    l.set_max_width_chars(60);
    for class in css {
        l.add_css_class(class);
    }
    l
}

fn switch_line(name: &str, words: &str) -> (gtk::Box, gtk::Switch) {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    let text = wrapped(words, &[]);
    text.set_hexpand(true);
    row.append(&text);
    let switch = gtk::Switch::new();
    switch.set_widget_name(name);
    switch.set_valign(gtk::Align::Center);
    switch.update_property(&[gtk::accessible::Property::Label(words)]);
    row.append(&switch);
    (row, switch)
}

impl LimitsCard {
    pub fn new(ctx: Rc<Ctx>) -> Rc<LimitsCard> {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 8);
        root.set_widget_name("sy-limits-card");
        root.add_css_class("card");
        let inner = gtk::Box::new(gtk::Orientation::Vertical, 8);
        inner.set_margin_start(14);
        inner.set_margin_end(14);
        inner.set_margin_top(10);
        inner.set_margin_bottom(12);
        root.append(&inner);
        inner.append(&wrapped("Limits", &["heading"]));
        let rows = gtk::Box::new(gtk::Orientation::Vertical, 10);
        inner.append(&rows);
        inner.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
        let (line, keep_going) = switch_line("sy-limit-continue", CONTINUE_SWITCH);
        inner.append(&line);
        let waiting = wrapped("", &["caption"]);
        waiting.set_widget_name("sy-limits-waiting");
        inner.append(&waiting);
        inner.append(&wrapped(NEVER_OVER_WORDS, &["dim-label", "caption"]));
        let by_itself = wrapped(
            "Claude Code continues by itself. Switchyard types only when it does not.",
            &["dim-label", "caption"],
        );
        inner.append(&by_itself);
        let (line, suggest) = switch_line("sy-limit-suggest", SUGGEST_SWITCH);
        inner.append(&line);
        let now = wrapped("", &["dim-label", "caption"]);
        inner.append(&now);

        let card = Rc::new(LimitsCard {
            root,
            ctx,
            rows,
            keep_going,
            suggest,
            waiting,
            by_itself,
            now,
            shown: Cell::new(0),
            saving: Cell::new(0),
            setting: Cell::new(false),
        });
        let weak = Rc::downgrade(&card);
        card.keep_going.connect_active_notify(move |switch| {
            if let Some(this) = weak.upgrade() {
                let on = switch.is_active();
                this.save(switch, |s| s.continue_after_limit = on);
            }
        });
        let weak = Rc::downgrade(&card);
        card.suggest.connect_active_notify(move |switch| {
            if let Some(this) = weak.upgrade() {
                let on = switch.is_active();
                this.save(switch, |s| s.suggest_agent_by_limits = on);
            }
        });
        card
    }

    /// Saved at once, and only the switch that changed. It cannot be turned again until the save is
    /// answered: a second save would not see the first and could end as the first turned it.
    fn save(self: &Rc<Self>, switch: &gtk::Switch, change: impl FnOnce(&mut Settings)) {
        if self.setting.get() {
            return;
        }
        let Some(before) = self.ctx.controller.snapshot().settings else {
            return;
        };
        let mut draft = before.clone();
        change(&mut draft);
        self.saving.set(self.saving.get() + 1);
        switch.set_sensitive(false);
        let (controller, this) = (self.ctx.controller.clone(), self.clone());
        let switch = switch.clone();
        on_main(
            move |done| controller.save_settings(draft, before, done),
            move |result: app_core::RpcResult<()>| {
                this.saving.set(this.saving.get() - 1);
                switch.set_sensitive(true);
                if let Err(e) = result {
                    this.ctx.report(&e);
                }
                this.shown.set(0);
                this.refresh(&this.ctx.controller.snapshot());
            },
        );
    }

    pub fn refresh(&self, state: &AppState) {
        let empty = Limits::default();
        let told = state.limits.as_ref().unwrap_or(&empty);
        let now = Utc::now();
        if self.saving.get() == 0 {
            if let Some(settings) = &state.settings {
                self.setting.set(true);
                self.keep_going.set_active(settings.continue_after_limit);
                self.suggest.set_active(settings.suggest_agent_by_limits);
                self.setting.set(false);
            }
        }
        let on = self.keep_going.is_active();
        self.waiting.set_text(&limits::waiting_line(told, now, on));
        self.by_itself
            .set_visible(told.tools.iter().any(|t| t.continues_itself));
        let next = told.suggested_agent;
        self.now.set_visible(next.is_some());
        self.now
            .set_text(&next.map_or(String::new(), |a| format!("now: {}", agent_kind_label(a))));
        // Drawn again when the figures or a minute changed.
        let sig = crate::ctx::signature(&(told, now.timestamp() / 60));
        if self.shown.replace(sig) == sig {
            return;
        }
        clear_box(&self.rows);
        for tool in &told.tools {
            self.tool(tool, now);
        }
    }

    fn tool(&self, tool: &ToolLimits, now: chrono::DateTime<Utc>) {
        let name = limits::tool_name(tool);
        let said = tool
            .windows
            .iter()
            .any(|w| w.used_percent.is_some() || w.resets_at.is_some());
        if !said {
            self.rows.append(&wrapped(
                &format!("{name} does not tell how much is left"),
                &["dim-label"],
            ));
        }
        // A stop with no figure and no reset time has a window too.
        for window in &tool.windows {
            let row = gtk::Box::new(gtk::Orientation::Vertical, 3);
            let head = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            // "Claude Code, 5 hours", with the computer after it.
            let title = match tool.host.as_deref().filter(|h| *h != LOCAL_HOST) {
                Some(host) => format!(
                    "{}, {} on {}",
                    agent_kind_label(tool.agent),
                    limits::length(window),
                    cut(host, 60)
                ),
                None => format!("{name}, {}", limits::length(window)),
            };
            let title = wrapped(&title, &[]);
            title.set_hexpand(true);
            head.append(&title);
            let used = limits::used(window, now);
            if let Some(used) = used {
                head.append(&label(&format!("{:.0}%", used.floor())));
            }
            row.append(&head);
            if let Some(used) = used {
                let bar = gtk::ProgressBar::new();
                bar.set_fraction((used / 100.0).clamp(0.0, 1.0));
                if !limits::tone(window, now).is_empty() {
                    bar.add_css_class("sy-limit-high");
                }
                row.append(&bar);
            }
            row.append(&wrapped(
                &limits::line(window, now),
                &["dim-label", "caption"],
            ));
            self.rows.append(&row);
        }
        if let Some(problem) = &tool.problem {
            self.rows.append(&wrapped(&cut(problem, 300), &["warning"]));
        }
        if let Some(credits) = tool.credits {
            let words = if credits { "yes" } else { "no" };
            self.rows.append(&wrapped(
                &format!("Credits left: {words}"),
                &["dim-label", "caption"],
            ));
        }
    }
}
