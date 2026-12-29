//! The switch at a limit and the bar of a switch that waits, under the limit line of the agent. What
//! is offered comes from `app_core::switch_offers`; the options of the engines are asked of Core
//! again when the agent, its engines or the connection change, and after a failure.

use crate::ctx::{signature, Ctx};
use crate::engine_tabs::{on_answer, EngineTabs};
use crate::util::*;
use adw::prelude::*;
use app_core::agent_kinds::{self, Kind};
use app_core::state::AppState;
use app_core::switch_offers::{self, BarAction, LimitOffer, SwitchBar};
use app_core::{RpcError, RpcResult};
use chrono::Utc;
use gtk::glib;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use switchyard_proto::*;

pub struct SwitchOffers {
    /// Under the limit line; hidden while neither a limit nor a waiting switch is shown.
    pub root: gtk::Box,
    ctx: Rc<Ctx>,
    engines: Rc<EngineTabs>,
    /// The engines that the limit line offers.
    line: gtk::Box,
    /// The bar of a switch that is under way.
    bar: gtk::Box,
    words: gtk::Label,
    gaps: gtk::Label,
    buttons: gtk::Box,
    options: RefCell<Vec<SwitchOption>>,
    /// What the options were asked for; 0 when they must be asked again.
    asked_for: Cell<u64>,
    /// The agent whose options these are.
    options_for: RefCell<String>,
    /// How often in a row the options could not be asked for.
    failures: Cell<u32>,
    /// The timer after which the options are asked for again.
    retry: RefCell<Option<glib::SourceId>>,
    /// What the line and the bar show: news that changes neither draws nothing again.
    line_sig: Cell<u64>,
    bar_sig: Cell<u64>,
    /// The session of the last refresh, for a redraw when the options come in.
    shown: RefCell<Option<Session>>,
}

impl SwitchOffers {
    pub fn new(ctx: Rc<Ctx>, engines: Rc<EngineTabs>) -> Rc<SwitchOffers> {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 4);
        root.set_widget_name("sy-switch-offers");
        root.set_margin_start(12);
        root.set_margin_end(12);
        root.set_visible(false);
        let line = wrap_box(8, 6);
        line.set_widget_name("sy-limit-offers");
        root.append(&line);
        let bar = gtk::Box::new(gtk::Orientation::Vertical, 4);
        bar.set_widget_name("sy-waiting-switch");
        bar.add_css_class("sy-banner");
        bar.set_visible(false);
        let words = label("");
        words.set_wrap(true);
        words.add_css_class("heading");
        let gaps = dim_label("");
        gaps.set_wrap(true);
        gaps.set_visible(false);
        let buttons = wrap_box(8, 6);
        bar.append(&words);
        bar.append(&gaps);
        bar.append(&buttons);
        root.append(&bar);
        Rc::new(SwitchOffers {
            root,
            ctx,
            engines,
            line,
            bar,
            words,
            gaps,
            buttons,
            options: RefCell::default(),
            asked_for: Cell::new(0),
            options_for: RefCell::default(),
            failures: Cell::new(0),
            retry: RefCell::default(),
            line_sig: Cell::new(0),
            bar_sig: Cell::new(0),
            shown: RefCell::default(),
        })
    }

    pub fn refresh(self: &Rc<Self>, state: &AppState, session: &Session) {
        let supported = state.has(CAPABILITY_ENGINE_SWITCH);
        *self.shown.borrow_mut() = Some(session.clone());
        let visible = supported && (self.line_shown(session) || session.switching.is_some());
        if *self.options_for.borrow() != session.id {
            *self.options_for.borrow_mut() = session.id.clone();
            self.options.borrow_mut().clear();
            self.asked_for.set(0);
        }
        if !supported {
            self.root.set_visible(false);
            return;
        }
        if self.line_shown(session) {
            let sig = signature(&(
                &session.id,
                &session.state,
                &session.engines,
                &session.limit_stop,
                &state.limits,
                state.connections,
            ));
            if self.asked_for.get() != sig {
                self.failures.set(0);
                self.load(session.id.clone(), sig);
            }
        }
        self.keeping_focus(|| {
            self.root.set_visible(visible);
            self.draw_line(session);
            self.draw_bar(session);
        });
    }

    /// The button that has the keyboard keeps it through a redraw. When it goes, the keyboard goes
    /// to the engine tabs, never to the terminal by itself.
    fn keeping_focus(&self, draw: impl FnOnce()) {
        let had = focused_name(&self.root);
        draw();
        let Some(name) = had else { return };
        // Mapped: a button of a hidden part keeps the focus until GTK moves it, maybe to the terminal.
        let focus = self.root.root().and_then(|root| root.focus());
        if focus.is_some_and(|w| w.widget_name() == name && w.is_mapped()) {
            return;
        }
        let again =
            find_named(self.root.upcast_ref(), &name).filter(|w| w.is_sensitive() && w.is_mapped());
        if !again.is_some_and(|w| w.grab_focus()) {
            self.engines.focus_bar();
        }
    }

    fn line_shown(&self, session: &Session) -> bool {
        // While a switch is under way no other one is offered.
        session.limit_stop.is_some()
            && session.switching.is_none()
            && switch_offers::can_switch(session)
    }

    /// Asks Core for the options; the answer counts only while the session has not changed since.
    fn load(self: &Rc<Self>, id: String, sig: u64) {
        self.asked_for.set(sig);
        if let Some(timer) = self.retry.take() {
            timer.remove();
        }
        let weak = Rc::downgrade(self);
        let ctx = self.ctx.clone();
        on_answer(
            move |done| ctx.controller.switch_options(&id, done),
            move |answer: RpcResult<Vec<SwitchOption>>| {
                let Some(this) = weak.upgrade() else { return };
                if this.asked_for.get() != sig {
                    return;
                }
                match answer {
                    Ok(options) => {
                        this.failures.set(0);
                        *this.options.borrow_mut() = options;
                    }
                    Err(_) => {
                        this.options.borrow_mut().clear();
                        this.ask_again_later(sig);
                    }
                }
                let shown = this.shown.borrow().clone();
                if let Some(session) = shown {
                    this.keeping_focus(|| this.draw_line(&session));
                }
            },
        );
    }

    /// Asked again after a pause that grows, unless something new was asked meanwhile.
    fn ask_again_later(self: &Rc<Self>, sig: u64) {
        self.failures.set(self.failures.get() + 1);
        let weak = Rc::downgrade(self);
        let pause = switch_offers::retry_pause(self.failures.get());
        let timer = glib::timeout_add_local_once(pause, move || {
            let Some(this) = weak.upgrade() else { return };
            // Fired, so it must not be removed any more.
            this.retry.take();
            if this.asked_for.get() != sig {
                return;
            }
            let shown = this.shown.borrow().clone();
            match shown.filter(|s| this.line_shown(s)) {
                Some(session) => this.load(session.id, sig),
                // Hidden: the next time the line is shown it asks anew.
                None => this.asked_for.set(0),
            }
        });
        if let Some(earlier) = self.retry.replace(Some(timer)) {
            earlier.remove();
        }
    }

    fn draw_line(self: &Rc<Self>, session: &Session) {
        let shown = self.line_shown(session);
        self.line.set_visible(shown);
        let offers = if shown {
            switch_offers::limit_offers(session, &self.options.borrow(), Utc::now())
        } else {
            vec![]
        };
        let sig = signature(&(&session.id, &offers));
        if sig == self.line_sig.replace(sig) {
            return;
        }
        clear_box(&self.line);
        for offer in &offers {
            self.line.append(&self.offer(offer));
        }
    }

    fn offer(self: &Rc<Self>, offer: &LimitOffer) -> gtk::Box {
        let kind = Kind::from(offer.agent);
        let words = format!("Continue with {}", agent_kinds::name(kind));
        let button = gtk::Button::with_label(&words);
        button.set_widget_name(&format!("sy-limit-switch-{}", kind.word()));
        button.set_valign(gtk::Align::Center);
        let weak = Rc::downgrade(self);
        button.connect_clicked(move |_| {
            if let Some(this) = weak.upgrade() {
                this.engines.ask(kind);
            }
        });
        let pair = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        pair.append(&button);
        if let Some(note) = &offer.note {
            let caption = dim_label(note);
            caption.set_valign(gtk::Align::Center);
            pair.append(&caption);
        }
        pair
    }

    fn draw_bar(self: &Rc<Self>, session: &Session) {
        let bar = switch_offers::switch_bar(session);
        self.bar.set_visible(bar.is_some());
        let Some(bar) = bar else { return };
        let Some(switching) = session.switching.as_ref() else {
            return;
        };
        self.show_bar(&session.id, switching.to, &bar);
    }

    fn show_bar(self: &Rc<Self>, id: &str, to: AgentKind, bar: &SwitchBar) {
        let sig = signature(&(id, to, bar));
        if sig == self.bar_sig.replace(sig) {
            return;
        }
        // While the switch waits, staying is the suggested choice.
        let waits = bar.buttons.iter().any(|b| b.action == BarAction::SwitchNow);
        self.words.set_text(&bar.words);
        self.gaps.set_visible(!bar.gaps.is_empty());
        self.gaps.set_text(&bar.gaps.join("\n"));
        clear_box(&self.buttons);
        for button in &bar.buttons {
            let widget = gtk::Button::with_label(&button.words);
            widget.set_widget_name(&format!("sy-waiting-{}", action_name(button.action)));
            widget.set_valign(gtk::Align::Center);
            if waits && button.action == BarAction::Cancel {
                widget.add_css_class("suggested-action");
            }
            let (weak, id) = (Rc::downgrade(self), id.to_string());
            let action = button.action;
            widget.connect_clicked(move |_| {
                if let Some(this) = weak.upgrade() {
                    this.act(id.clone(), to, action);
                }
            });
            self.buttons.append(&widget);
        }
    }

    /// Sends the button's call to Core; a refusal is shown as a toast, as for any change.
    fn act(&self, id: String, to: AgentKind, action: BarAction) {
        let ctx = self.ctx.clone();
        let report = self.ctx.clone();
        let then = {
            let report = report.clone();
            move |answer: RpcResult<Session>| report.handle(answer, |_| {})
        };
        match action {
            BarAction::SwitchNow => {
                let (engines, asked) = (Rc::downgrade(&self.engines), id.clone());
                on_answer(
                    move |done| {
                        ctx.controller
                            .switch_to(&id, to, None, Some(SwitchWhen::Now), false, done)
                    },
                    move |answer: RpcResult<Session>| match answer {
                        // What cannot be read is asked about in the sheet.
                        Err(RpcError::SwitchRefused { why, gaps, message }) if why == "gaps" => {
                            let engines = engines.upgrade();
                            if !engines.is_some_and(|e| e.ask_gaps(&asked, to, gaps)) {
                                report.toast(&message);
                            }
                        }
                        answer => report.handle(answer, |_| {}),
                    },
                )
            }
            BarAction::ContinueAnyway => on_answer(
                move |done| {
                    ctx.controller
                        .switch_to(&id, to, None, Some(SwitchWhen::Now), true, done)
                },
                then,
            ),
            BarAction::Cancel => {
                on_answer(move |done| ctx.controller.switch_cancel(&id, done), then)
            }
        }
    }
}

fn action_name(action: BarAction) -> &'static str {
    match action {
        BarAction::SwitchNow => "now",
        BarAction::ContinueAnyway => "anyway",
        BarAction::Cancel => "stay",
    }
}
