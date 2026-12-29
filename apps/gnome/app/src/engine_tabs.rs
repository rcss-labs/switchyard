//! The engines of an agent: the tab bar above the terminal with "+", the conversation of a paused
//! engine, which lies over the terminal, and the sheet of a switch. Looking at a tab changes
//! nothing: the terminal of the working engine stays where it is and goes on.

use crate::conversation_list::{draw_message, ConversationList, Drawn};
use crate::ctx::{signature, Ctx};
use crate::util::*;
use adw::prelude::*;
use app_core::agent_kinds::{self, Kind};
use app_core::engine_switch::{add_earlier, folded, tabs, works, Fold, Tab, PAGE};
use app_core::limits;
use app_core::search::{self, Row};
use app_core::state::AppState;
use app_core::switch_offers;
use app_core::viewmodel::agent_title;
use app_core::{RpcError, RpcResult};
use chrono::Utc;
use gtk::{glib, pango};
use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::rc::Rc;
use std::time::{Duration, Instant};
use switchyard_proto::*;

/// As long as the question card takes none: see question.rs.
const ARMING: Duration = Duration::from_millis(500);

const CUT_NOTE: &str = "The rest of this message is not shown.";

/// The conversation of the paused engine that is looked at.
#[derive(Default)]
struct Paused {
    conversation: Option<ConversationView>,
    /// The commands and outputs that were opened.
    opened: BTreeSet<u32>,
    /// An answer to an earlier look is not shown.
    ticket: u64,
    /// The page that did not load, to be asked for again.
    failed: Option<Failed>,
}

#[derive(Clone, Copy)]
struct Failed {
    from: Option<u32>,
    count: Option<u32>,
    /// The connection that was there when it failed.
    connection: u64,
}

/// Told that another tab is looked at; true when the owner did not choose it.
type Looked = Box<dyn Fn(bool)>;

pub struct EngineTabs {
    /// The tab bar.
    pub bar: gtk::Box,
    /// The paused conversation and its bar, to lie over the terminal.
    pub view: gtk::Box,
    ctx: Rc<Ctx>,
    session: RefCell<Option<Session>>,
    /// The paused engine that is looked at; None for the working one.
    looked: Cell<Option<Kind>>,
    /// The engine that worked at the last refresh.
    working: Cell<Option<Kind>>,
    row: gtk::Box,
    bar_sig: Cell<u64>,
    add: gtk::MenuButton,
    note: gtk::Label,
    retry: gtk::Button,
    words: gtk::Label,
    reset: gtk::Label,
    go: gtk::Button,
    list: ConversationList,
    paused: RefCell<Paused>,
    sheet: RefCell<Option<Rc<Sheet>>>,
    /// The switch whose gaps Core asks about, once its sheet was shown.
    asked: Cell<Option<Kind>>,
    on_looked: RefCell<Option<Looked>>,
}

/// Whether the agent is in a state in which its engine can be switched.
fn offered(session: &Session) -> bool {
    matches!(
        session.state,
        SessionState::Running | SessionState::WaitingOnMe | SessionState::Failed
    )
}

impl EngineTabs {
    pub fn new(ctx: Rc<Ctx>) -> Rc<EngineTabs> {
        let bar = gtk::Box::new(gtk::Orientation::Vertical, 0);
        bar.set_widget_name("sy-engine-bar");
        bar.set_visible(false);
        let line = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        line.set_margin_start(8);
        line.set_margin_end(8);
        line.set_margin_top(4);
        line.set_margin_bottom(4);
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        row.add_css_class("linked");
        line.append(&row);
        let add = gtk::MenuButton::new();
        add.set_widget_name("sy-engine-add");
        add.set_icon_name("list-add-symbolic");
        add.add_css_class("flat");
        add.set_tooltip_text(Some("Continue with another engine"));
        add.update_property(&[gtk::accessible::Property::Label(
            "Continue with another engine",
        )]);
        line.append(&add);
        bar.append(&line);
        bar.append(&gtk::Separator::new(gtk::Orientation::Horizontal));

        let view = gtk::Box::new(gtk::Orientation::Vertical, 0);
        view.set_widget_name("sy-paused");
        view.add_css_class("view");
        view.set_focusable(true);
        view.set_visible(false);
        let note = dim_label("");
        note.set_wrap(true);
        note.set_margin_start(12);
        note.set_margin_end(12);
        note.set_margin_top(8);
        view.append(&note);
        let retry = gtk::Button::with_label("Try again");
        retry.set_widget_name("sy-engine-retry");
        retry.set_halign(gtk::Align::Start);
        retry.set_margin_start(12);
        retry.set_margin_top(8);
        retry.set_visible(false);
        view.append(&retry);
        let list = ConversationList::new();
        list.list.set_widget_name("sy-paused-list");
        view.append(&list.scroller);
        view.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
        let foot = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        foot.set_margin_start(12);
        foot.set_margin_end(12);
        foot.set_margin_top(8);
        foot.set_margin_bottom(8);
        let lines = gtk::Box::new(gtk::Orientation::Vertical, 2);
        lines.set_hexpand(true);
        lines.set_valign(gtk::Align::Center);
        let words = label("");
        words.add_css_class("heading");
        words.set_wrap(true);
        lines.append(&words);
        let reset = dim_label("");
        lines.append(&reset);
        foot.append(&lines);
        let go = gtk::Button::with_label("Continue here");
        go.set_widget_name("sy-continue-here");
        go.add_css_class("suggested-action");
        go.set_valign(gtk::Align::Center);
        foot.append(&go);
        view.append(&foot);

        let this = Rc::new(EngineTabs {
            bar,
            view,
            ctx,
            session: RefCell::default(),
            looked: Cell::new(None),
            working: Cell::new(None),
            row,
            bar_sig: Cell::new(0),
            add,
            note,
            retry,
            words,
            reset,
            go,
            list,
            paused: RefCell::default(),
            sheet: RefCell::default(),
            asked: Cell::new(None),
            on_looked: RefCell::default(),
        });
        this.connect();
        this
    }

    fn connect(self: &Rc<Self>) {
        let popover = gtk::Popover::new();
        self.add.set_popover(Some(&popover));
        let weak = Rc::downgrade(self);
        // The engines of the moment the owner asks.
        popover.connect_show(move |popover| {
            if let Some(this) = weak.upgrade() {
                this.fill_menu(popover);
            }
        });
        let weak = Rc::downgrade(self);
        self.retry.connect_clicked(move |_| {
            if let Some(this) = weak.upgrade() {
                this.try_again();
            }
        });
        let weak = Rc::downgrade(self);
        self.go.connect_clicked(move |_| {
            if let Some(this) = weak.upgrade() {
                if let Some(kind) = this.looked.get() {
                    this.ask(kind);
                }
            }
        });
        let weak = Rc::downgrade(self);
        self.list
            .draw_rows(move |holder, (row, fold): &(Row, Fold)| {
                if let Some(this) = weak.upgrade() {
                    this.draw(holder, row, *fold);
                }
            });
    }

    /// Opens the "+" menu of the engines, when the agent has one to offer.
    pub fn open_menu(&self) {
        if self.add.is_visible() && self.add.is_sensitive() {
            self.add.popup();
        }
    }

    /// Told when another tab is looked at.
    pub fn set_on_looked(&self, f: impl Fn(bool) + 'static) {
        *self.on_looked.borrow_mut() = Some(Box::new(f));
    }

    /// Whether a paused engine is looked at, which takes no typing.
    pub fn looking(&self) -> bool {
        self.looked.get().is_some()
    }

    /// Where the keyboard goes when a button above the terminal goes.
    pub fn focus_bar(&self) {
        self.bar.set_focusable(true);
        self.bar.grab_focus();
    }

    /// Another agent is shown, or this one again: it starts at its working engine.
    pub fn restart(self: &Rc<Self>) {
        self.close_sheet();
        self.add.popdown();
        self.asked.set(None);
        self.working.set(None);
        self.session.borrow_mut().take();
        self.bar_sig.set(0);
        self.end_look();
    }

    pub fn refresh(self: &Rc<Self>, state: &AppState, session: &Session) {
        let supported = state.has(CAPABILITY_ENGINE_SWITCH);
        self.bar.set_visible(supported);
        if !supported {
            self.end_look();
            return;
        }
        *self.session.borrow_mut() = Some(session.clone());
        let working = agent_kinds::kind_of(session);
        // A switch brings the tab of the new engine to the front.
        if self
            .working
            .replace(Some(working))
            .is_some_and(|w| w != working)
        {
            self.end_look();
        }
        let shown = tabs(session);
        if self
            .looked
            .get()
            .is_some_and(|k| !shown.iter().any(|t| t.agent == k && t.paused))
        {
            self.end_look();
        }
        let sig = signature(&(&session.id, &shown));
        if sig != self.bar_sig.get() {
            self.bar_sig.set(sig);
            self.draw_tabs(&shown);
        }
        let all_there = AgentKind::ALL
            .iter()
            .all(|&agent| shown.iter().any(|t| t.agent == Kind::from(agent)));
        self.add.set_visible(!all_there && offered(session));
        // While a switch is under way no other one is begun.
        self.add.set_sensitive(session.switching.is_none());
        if session.switching.is_some() {
            self.add.popdown();
        }
        self.draw_foot();
        self.follow_switch(session);
        let failed = self.paused.borrow().failed;
        if failed.is_some_and(|f| state.is_connected() && state.connections > f.connection) {
            self.try_again();
        }
    }

    fn draw_tabs(self: &Rc<Self>, shown: &[Tab]) {
        // The tab that has the keyboard keeps it.
        let focused = self.row.focus_child().map(|w| w.widget_name());
        clear_box(&self.row);
        let mut first: Option<gtk::ToggleButton> = None;
        for tab in shown {
            let (words, name) = if tab.working {
                (
                    format!("{} \u{25cf}", tab.name),
                    format!("{}, working", tab.name),
                )
            } else {
                (
                    format!("{} \u{b7} paused", tab.name),
                    format!("{}, paused", tab.name),
                )
            };
            let text = gtk::Label::new(Some(&words));
            text.set_ellipsize(pango::EllipsizeMode::Middle);
            let button = gtk::ToggleButton::new();
            button.set_child(Some(&text));
            button.set_widget_name(&format!("sy-engine-tab-{}", tab.agent.word()));
            button.set_tooltip_text(Some(&words));
            button.update_property(&[gtk::accessible::Property::Label(&name)]);
            match &first {
                Some(first) => button.set_group(Some(first)),
                None => first = Some(button.clone()),
            }
            button.set_active(match self.looked.get() {
                Some(looked) => looked == tab.agent,
                None => tab.working,
            });
            let (weak, to) = (Rc::downgrade(self), (!tab.working).then_some(tab.agent));
            button.connect_clicked(move |_| {
                if let Some(this) = weak.upgrade() {
                    this.look(to);
                }
            });
            self.row.append(&button);
            if focused.as_deref() == Some(button.widget_name().as_str()) {
                button.grab_focus();
            }
        }
    }

    /// Shows the tab of a paused engine, or with None the working one.
    pub fn look(self: &Rc<Self>, engine: Option<Kind>) {
        self.change_look(engine, false);
    }

    /// The paused tab goes without the owner having chosen another.
    fn end_look(self: &Rc<Self>) {
        self.change_look(None, true);
    }

    fn change_look(self: &Rc<Self>, engine: Option<Kind>, by_itself: bool) {
        if self.looked.replace(engine) == engine {
            return;
        }
        // The pressed tab follows, also when the app chose it.
        let wanted = engine.or(self.working.get()).map(Kind::word);
        let mut child = self.row.first_child();
        while let Some(widget) = child {
            child = widget.next_sibling();
            if let Some(tab) = widget.downcast_ref::<gtk::ToggleButton>() {
                let word = tab.widget_name();
                tab.set_active(word.strip_prefix("sy-engine-tab-") == wanted);
            }
        }
        let ticket = {
            let mut paused = self.paused.borrow_mut();
            paused.conversation = None;
            paused.opened.clear();
            paused.failed = None;
            paused.ticket += 1;
            paused.ticket
        };
        self.list.store.remove_all();
        self.view.set_visible(engine.is_some());
        self.draw_foot();
        self.tell_looked(by_itself);
        self.say(None);
        self.retry.set_visible(false);
        if let Some(agent) = engine.and_then(Kind::shared) {
            self.say(Some("Loading..."));
            self.read(ticket, agent, None, None);
        }
    }

    fn tell_looked(&self, by_itself: bool) {
        if let Some(on_looked) = self.on_looked.borrow().as_ref() {
            on_looked(by_itself);
        }
    }

    fn try_again(self: &Rc<Self>) {
        let (ticket, failed) = {
            let mut paused = self.paused.borrow_mut();
            (paused.ticket, paused.failed.take())
        };
        let agent = self.looked.get().and_then(Kind::shared);
        if let (Some(failed), Some(agent)) = (failed, agent) {
            self.retry.set_visible(false);
            self.say(Some("Loading..."));
            self.read(ticket, agent, failed.from, failed.count);
        }
    }

    fn say(&self, words: Option<&str>) {
        self.note.set_visible(words.is_some());
        self.note.set_text(words.unwrap_or(""));
    }

    fn draw_foot(&self) {
        let session = self.session.borrow();
        let Some(session) = session.as_ref() else {
            return;
        };
        let Some(tab) = tabs(session)
            .into_iter()
            .find(|t| Some(t.agent) == self.looked.get())
        else {
            return;
        };
        let paused = format!("{} is paused.", tab.name);
        self.words.set_text(&paused);
        self.view
            .update_property(&[gtk::accessible::Property::Label(&paused)]);
        let now = Utc::now();
        let reset = tab.resets_at.filter(|at| *at > now);
        self.reset.set_visible(reset.is_some());
        if let Some(at) = reset {
            self.reset
                .set_text(&format!("New at {}", limits::clock(at, now)));
        }
        self.go.set_visible(offered(session));
        self.go.set_sensitive(session.switching.is_none());
    }

    /// `count` messages from `from` of the conversation that is looked at; without them its last
    /// page.
    fn read(self: &Rc<Self>, ticket: u64, agent: AgentKind, from: Option<u32>, count: Option<u32>) {
        let Some(id) = self.session.borrow().as_ref().map(|s| s.id.clone()) else {
            return;
        };
        let weak = Rc::downgrade(self);
        on_answer(
            move |done| {
                self.ctx
                    .controller
                    .conversation(&id, agent, from, count, done)
            },
            move |answer: RpcResult<ConversationView>| {
                let Some(this) = weak.upgrade() else { return };
                if this.paused.borrow().ticket != ticket {
                    return;
                }
                match answer {
                    Ok(view) => {
                        this.retry.set_visible(false);
                        let mut paused = this.paused.borrow_mut();
                        paused.failed = None;
                        match &mut paused.conversation {
                            Some(shown) => add_earlier(shown, view),
                            None => paused.conversation = Some(view),
                        }
                        let shown = paused.conversation.as_ref();
                        let empty = shown.is_none_or(|v| v.messages.is_empty());
                        drop(paused);
                        this.say(empty.then_some("No messages to show."));
                        this.draw_conversation();
                        if from.is_none() {
                            this.to_the_end();
                        }
                    }
                    Err(e) => {
                        this.paused.borrow_mut().failed = Some(Failed {
                            from,
                            count,
                            connection: this.ctx.controller.snapshot().connections,
                        });
                        this.say(Some(&why(&e)));
                        this.retry.set_visible(true);
                    }
                }
            },
        );
    }

    fn draw_conversation(&self) {
        let paused = self.paused.borrow();
        let rows = paused
            .conversation
            .as_ref()
            .map_or(vec![], |view| folded(search::rows(view), &paused.opened));
        drop(paused);
        splice_rows(&self.list.store, rows);
    }

    fn to_the_end(&self) {
        let list = self.list.list.clone();
        glib::idle_add_local_once(move || {
            let rows = list.model().map_or(0, |m| m.n_items());
            if rows > 0 {
                list.scroll_to(rows - 1, gtk::ListScrollFlags::NONE, None);
            }
        });
    }

    fn draw(self: &Rc<Self>, holder: &gtk::Box, row: &Row, fold: Fold) {
        let agent = self.looked.get().map_or("Agent", agent_kinds::name);
        let drawn = Drawn {
            prefix: "sy-engine",
            agent,
            current: false,
            fold,
            cut_note: CUT_NOTE,
        };
        let weak = Rc::downgrade(self);
        let toggle = Rc::downgrade(self);
        // Drawn again after the click: the clicked button goes away with its row.
        let toggle = move |n: u32| {
            let toggle = toggle.clone();
            glib::idle_add_local_once(move || {
                let Some(this) = toggle.upgrade() else { return };
                {
                    let opened = &mut this.paused.borrow_mut().opened;
                    if !opened.remove(&n) {
                        opened.insert(n);
                    }
                }
                this.draw_conversation();
            });
        };
        draw_message(
            holder,
            row,
            drawn,
            move |_| {
                if let Some(this) = weak.upgrade() {
                    this.earlier();
                }
            },
            Rc::new(toggle),
        );
    }

    fn earlier(self: &Rc<Self>) {
        let asked = {
            let paused = self.paused.borrow();
            let first = paused
                .conversation
                .as_ref()
                .and_then(|view| view.messages.first());
            // No more than up to what is shown: a larger page keeps its end, which is there.
            first.map(|m| {
                let from = m.n.saturating_sub(PAGE);
                (paused.ticket, from, m.n - from)
            })
        };
        let agent = self.looked.get().and_then(Kind::shared);
        if let (Some((ticket, from, count)), Some(agent)) = (asked, agent) {
            self.read(ticket, agent, Some(from), Some(count));
        }
    }

    // ----- "+" -----

    fn fill_menu(self: &Rc<Self>, popover: &gtk::Popover) {
        let Some(id) = self.session.borrow().as_ref().map(|s| s.id.clone()) else {
            return;
        };
        let column = gtk::Box::new(gtk::Orientation::Vertical, 2);
        column.append(&dim_label("Loading..."));
        popover.set_child(Some(&column));
        let (weak, popover) = (Rc::downgrade(self), popover.downgrade());
        on_answer(
            move |done| self.ctx.controller.switch_options(&id, done),
            move |answer: RpcResult<Vec<SwitchOption>>| {
                let (Some(this), Some(popover)) = (weak.upgrade(), popover.upgrade()) else {
                    return;
                };
                clear_box(&column);
                match answer {
                    Ok(options) => {
                        for (option, note) in switch_offers::menu_offers(&options, Utc::now()) {
                            column.append(&this.choice(&popover, option, note));
                        }
                    }
                    Err(e) => column.append(&line_under(&why(&e))),
                }
            },
        );
    }

    fn choice(
        self: &Rc<Self>,
        popover: &gtk::Popover,
        option: &SwitchOption,
        note: Option<String>,
    ) -> gtk::Box {
        let kind = Kind::from(option.agent);
        let words = format!("Continue with {}", agent_kinds::name(kind));
        let button = gtk::Button::new();
        button.set_child(Some(&label(&words)));
        button.set_widget_name(&format!("sy-engine-add-{}", kind.word()));
        button.add_css_class("flat");
        button.set_sensitive(option.available);
        let (weak, popover) = (Rc::downgrade(self), popover.downgrade());
        button.connect_clicked(move |_| {
            if let Some(popover) = popover.upgrade() {
                popover.popdown();
            }
            if let Some(this) = weak.upgrade() {
                this.ask(kind);
            }
        });
        // Outside the button: the reason of a disabled one is not greyed with it.
        let entry = gtk::Box::new(gtk::Orientation::Vertical, 0);
        entry.append(&button);
        let under = [
            note.as_ref(),
            option.reason.as_ref(),
            option.warning.as_ref(),
        ];
        let lines: Vec<gtk::Label> = under
            .into_iter()
            .flatten()
            .map(|more| line_under(more))
            .collect();
        for line in &lines {
            line.set_margin_start(10);
            line.set_margin_bottom(4);
            entry.append(line);
        }
        if !lines.is_empty() {
            let described: Vec<&gtk::Accessible> = lines.iter().map(|l| l.upcast_ref()).collect();
            button.update_relation(&[gtk::accessible::Relation::DescribedBy(&described)]);
        }
        entry
    }

    // ----- the sheet -----

    /// The sheet of a switch to `to`, for the agent that is shown.
    pub fn ask(self: &Rc<Self>, to: Kind) {
        let session = self.session.borrow().clone();
        if let (Some(session), Some(agent)) = (session, to.shared()) {
            let step = if works(&session) {
                Step::Working
            } else {
                Step::Ready
            };
            self.open_sheet(&session, agent, step);
        }
    }

    /// "Switch now" was refused because not all can be read: the sheet asks about it. False when
    /// that agent is no longer shown.
    pub fn ask_gaps(self: &Rc<Self>, id: &str, to: AgentKind, gaps: Vec<String>) -> bool {
        let session = self.session.borrow().clone();
        let Some(session) = session.filter(|s| s.id == id) else {
            return false;
        };
        self.open_sheet(&session, to, Step::Gaps(gaps));
        true
    }

    /// Core found while switching that not all can be read, and waits for the owner.
    fn follow_switch(self: &Rc<Self>, session: &Session) {
        let asks = session
            .switching
            .as_ref()
            .filter(|s| s.phase == SwitchPhase::Asks);
        let to = asks.map(|s| Kind::from(s.to));
        if to.is_none() {
            // Answered somewhere else: the question goes.
            let waits = self.sheet.borrow().as_ref().is_some_and(|s| s.waits);
            if self.asked.take().is_some() && waits {
                self.close_sheet();
            }
            return;
        }
        if self.asked.get() == to || !self.bar.is_mapped() {
            return;
        }
        // Words being typed are not thrown away: the question comes when that sheet has gone.
        if self.sheet.borrow().as_ref().is_some_and(|s| s.typed()) {
            return;
        }
        self.asked.set(to);
        if let Some(switching) = asks {
            let step = Step::Asked(switching.gaps.clone());
            self.open_sheet(session, switching.to, step);
        }
    }

    fn close_sheet(&self) {
        let sheet = self.sheet.borrow_mut().take();
        if let Some(sheet) = sheet {
            sheet.close();
        }
    }

    fn open_sheet(self: &Rc<Self>, session: &Session, to: AgentKind, step: Step) {
        self.close_sheet();
        let weak = Rc::downgrade(self);
        let id = session.id.clone();
        let switched = move || {
            if let Some(this) = weak.upgrade() {
                // The answer may come when another agent is shown.
                if this.session.borrow().as_ref().is_none_or(|s| s.id != id) {
                    return;
                }
                this.look(None);
                // Also when the news of the switch came first and the tab is there already.
                this.tell_looked(false);
            }
        };
        let sheet = Sheet::new(self.ctx.clone(), session, to, step, switched);
        let weak = Rc::downgrade(self);
        sheet.dialog.connect_closed(move |_| {
            let weak = weak.clone();
            glib::idle_add_local_once(move || {
                let Some(this) = weak.upgrade() else { return };
                let session = this.session.borrow().clone();
                if let Some(session) = session {
                    this.follow_switch(&session);
                }
            });
        });
        sheet.dialog.present(Some(&self.bar));
        sheet.focus_start();
        *self.sheet.borrow_mut() = Some(sheet);
    }
}

fn line_under(words: &str) -> gtk::Label {
    let line = dim_label(words);
    line.add_css_class("caption");
    line.set_wrap(true);
    line.set_max_width_chars(40);
    line
}

fn why(error: &RpcError) -> String {
    match error {
        RpcError::Rpc { message, .. } | RpcError::SwitchRefused { message, .. } => message.clone(),
        other => other.user_message(),
    }
}

/// Runs a call of the controller and hands its answer back on the thread of the window.
pub(crate) fn on_answer<T: Send + 'static>(
    call: impl FnOnce(Box<dyn FnOnce(RpcResult<T>) + Send>),
    then: impl FnOnce(RpcResult<T>) + 'static,
) {
    let (answer, answered) = async_channel::bounded(1);
    call(Box::new(move |result| {
        let _ = answer.try_send(result);
    }));
    glib::spawn_future_local(async move {
        if let Ok(result) = answered.recv().await {
            then(result);
        }
    });
}

/// Where the sheet is.
enum Step {
    Ready,
    /// The agent works: the owner says when.
    Working,
    /// Core refused: not all can be read.
    Gaps(Vec<String>),
    /// The switch is under way and waits for an answer about what cannot be read.
    Asked(Vec<String>),
}

struct Sheet {
    dialog: adw::Dialog,
    ctx: Rc<Ctx>,
    id: String,
    to: AgentKind,
    entry: gtk::Entry,
    /// Everything under the title, which takes the keyboard when no button should have it.
    body: gtk::Box,
    /// What is asked or was refused.
    said: gtk::Label,
    buttons: gtk::Box,
    /// What was sent last, for "Continue anyway".
    when: Cell<Option<SwitchWhen>>,
    /// The owner read what cannot be read and goes on: said with whatever is sent after.
    accepted: Cell<bool>,
    /// The switch waits in Core, so "Cancel" ends it there.
    waits: bool,
    /// It opens with what cannot be read, maybe under a click.
    unasked: bool,
    switched: Box<dyn Fn()>,
    closed: Cell<bool>,
    /// Until when a new step takes no press: a double click does not answer what was not read.
    armed_at: Cell<Option<Instant>>,
}

impl Sheet {
    fn new(
        ctx: Rc<Ctx>,
        session: &Session,
        to: AgentKind,
        step: Step,
        switched: impl Fn() + 'static,
    ) -> Rc<Sheet> {
        let kind = Kind::from(to);
        let name = agent_kinds::name(kind);
        let column = gtk::Box::new(gtk::Orientation::Vertical, 10);
        column.set_margin_start(18);
        column.set_margin_end(18);
        column.set_margin_top(6);
        column.set_margin_bottom(18);
        let said = text_line("");
        said.set_visible(false);
        column.append(&said);
        let asked = text_line(&format!("Anything to add for {name}?"));
        let entry = gtk::Entry::new();
        entry.set_widget_name("sy-switch-remark");
        asked.set_mnemonic_widget(Some(&entry));
        entry.update_relation(&[gtk::accessible::Relation::LabelledBy(&[asked.upcast_ref()])]);
        let asks = matches!(step, Step::Asked(_));
        let unasked = matches!(step, Step::Gaps(_) | Step::Asked(_));
        if !asks {
            column.append(&asked);
            column.append(&entry);
        }
        let told = ctx
            .view
            .borrow()
            .engines_told
            .iter()
            .any(|w| w == kind.word());
        if !told && !asks {
            let privacy = text_line(&format!(
                "The conversation of this agent is given to {name} and its provider."
            ));
            privacy.add_css_class("dim-label");
            column.append(&privacy);
        }
        let buttons = wrap_box(8, 8);
        buttons.set_halign(gtk::Align::End);
        column.append(&buttons);
        let view = adw::ToolbarView::new();
        view.add_top_bar(&adw::HeaderBar::new());
        view.set_content(Some(&column));
        let dialog = adw::Dialog::new();
        dialog.set_widget_name("sy-switch-sheet");
        dialog.set_title(&format!("Continue with {name}"));
        dialog.set_content_width(460);
        dialog.set_child(Some(&view));

        let sheet = Rc::new(Sheet {
            dialog,
            ctx,
            id: session.id.clone(),
            to,
            entry,
            body: column,
            said,
            buttons,
            when: Cell::new(unasked.then_some(SwitchWhen::Now)),
            accepted: Cell::new(false),
            waits: asks,
            unasked,
            switched: Box::new(switched),
            closed: Cell::new(false),
            armed_at: Cell::new(None),
        });
        let weak = Rc::downgrade(&sheet);
        sheet.dialog.connect_closed(move |_| {
            if let Some(sheet) = weak.upgrade() {
                sheet.closed.set(true);
            }
        });
        let working = agent_kinds::name(agent_kinds::kind_of(session));
        sheet.show(step, working);
        if unasked {
            // The question comes by itself, maybe under a click.
            sheet.arm();
        }
        let weak = Rc::downgrade(&sheet);
        // Return takes the first button, which for a working agent waits for it.
        sheet.entry.connect_activate(move |_| {
            let first = weak.upgrade().and_then(|s| s.buttons.first_child());
            if let Some(button) = first.and_downcast::<gtk::Button>() {
                // Return never goes on without what cannot be read.
                if button.is_sensitive() && button.widget_name() != "sy-switch-anyway" {
                    button.emit_clicked();
                }
            }
        });
        sheet
    }

    /// A question about what cannot be read, which opens by itself, starts with no button under
    /// Space or Return.
    fn focus_start(&self) {
        if self.unasked {
            self.body.set_focusable(true);
            self.body.grab_focus();
        } else {
            self.entry.grab_focus();
        }
    }

    /// The words and the buttons of a step. What was typed stays.
    fn show(self: &Rc<Self>, step: Step, working: &str) {
        clear_box(&self.buttons);
        let kind = Kind::from(self.to);
        let name = agent_kinds::name(kind);
        let gaps = matches!(step, Step::Gaps(_) | Step::Asked(_));
        match step {
            Step::Ready => {
                let words = format!("Continue with {name}");
                self.send_button("sy-switch-go", &words, None, false)
                    .add_css_class("suggested-action");
            }
            Step::Working => {
                self.say(&format!(
                    "{working} is working. Switching stops it in the middle of its turn."
                ));
                self.send_button(
                    "sy-switch-finished",
                    "When it has finished",
                    Some(SwitchWhen::Finished),
                    false,
                )
                .add_css_class("suggested-action");
                self.send_button("sy-switch-now", "Switch now", Some(SwitchWhen::Now), false);
            }
            Step::Gaps(list) | Step::Asked(list) => {
                self.body.set_focusable(true);
                self.body.grab_focus();
                let lines: String = list.iter().map(|g| format!("\n{g}")).collect();
                self.say(&format!(
                    "Not all of the conversation could be read:{lines}"
                ));
                let when = self.when.get();
                self.send_button("sy-switch-anyway", "Continue anyway", when, true);
            }
        }
        let cancel = gtk::Button::with_label("Cancel");
        cancel.set_widget_name("sy-switch-cancel");
        let weak = Rc::downgrade(self);
        cancel.connect_clicked(move |_| {
            let Some(sheet) = weak.upgrade() else { return };
            // Only a switch that Core has begun has to be given up there.
            if gaps && sheet.waits {
                let ctx = sheet.ctx.clone();
                on_answer(
                    |done| sheet.ctx.controller.switch_cancel(&sheet.id, done),
                    move |answer: RpcResult<Session>| ctx.handle(answer, |_| {}),
                );
            }
            sheet.close();
        });
        self.buttons.append(&cancel);
    }

    /// Closing a dialog that has been closed crashes libadwaita. In a window that holds no dialogs
    /// it has one of its own, and closing that one tells nothing: then it has no root.
    fn close(&self) {
        if !self.closed.replace(true) && self.dialog.root().is_some() {
            self.dialog.force_close();
        }
    }

    fn typed(&self) -> bool {
        !self.closed.get() && self.dialog.root().is_some() && !self.entry.text().is_empty()
    }

    fn arm(&self) {
        self.armed_at.set(Some(Instant::now() + ARMING));
    }

    fn say(&self, words: &str) {
        self.said.set_visible(true);
        self.said.set_text(words);
    }

    fn send_button(
        self: &Rc<Self>,
        name: &str,
        words: &str,
        when: Option<SwitchWhen>,
        accept_gaps: bool,
    ) -> gtk::Button {
        let button = gtk::Button::with_label(words);
        button.set_widget_name(name);
        let weak = Rc::downgrade(self);
        button.connect_clicked(move |_| {
            let armed = |s: &Rc<Sheet>| s.armed_at.get().is_none_or(|at| Instant::now() >= at);
            if let Some(sheet) = weak.upgrade().filter(armed) {
                sheet.send(when, accept_gaps);
            }
        });
        self.buttons.append(&button);
        button
    }

    fn send(self: &Rc<Self>, when: Option<SwitchWhen>, accept_gaps: bool) {
        self.when.set(when);
        self.accepted.set(self.accepted.get() || accept_gaps);
        let accept_gaps = self.accepted.get();
        // Until the answer is here the sheet stays: what was sent cannot be taken back.
        self.buttons.set_sensitive(false);
        self.dialog.set_can_close(false);
        let remark = self.entry.text().trim().to_string();
        let remark = (!remark.is_empty()).then_some(remark);
        let sheet = self.clone();
        on_answer(
            |done| {
                self.ctx
                    .controller
                    .switch_to(&self.id, self.to, remark, when, accept_gaps, done)
            },
            move |answer: RpcResult<Session>| sheet.answered(answer),
        );
    }

    fn answered(self: &Rc<Self>, answer: RpcResult<Session>) {
        // Closed while Core was asked: another agent is shown, and only a refusal is still news.
        if self.closed.get() || self.dialog.root().is_none() {
            if let Err(error) = &answer {
                let state = self.ctx.controller.snapshot();
                let agent = state
                    .agents
                    .get(&self.id)
                    .map_or("Agent".to_string(), |s| agent_title(s, &state));
                self.ctx.toast(&format!("{agent}: {}", why(error)));
                return;
            }
        }
        self.buttons.set_sensitive(true);
        if !self.closed.get() {
            self.dialog.set_can_close(true);
        }
        match answer {
            Ok(_) => {
                let word = Kind::from(self.to).word().to_string();
                let told = self.ctx.view.borrow().engines_told.contains(&word);
                if !told {
                    self.ctx.view.borrow_mut().engines_told.push(word);
                    self.ctx.save_view();
                }
                let here = !self.closed.get();
                self.close();
                if here {
                    (self.switched)();
                }
            }
            Err(RpcError::SwitchRefused { why, gaps, message }) => match why.as_str() {
                "working" => {
                    self.arm();
                    let state = self.ctx.controller.snapshot();
                    let working = state
                        .agents
                        .get(&self.id)
                        .map_or("The agent", |s| agent_kinds::name(agent_kinds::kind_of(s)));
                    self.show(Step::Working, working);
                }
                "gaps" => {
                    self.arm();
                    self.show(Step::Gaps(gaps), "");
                }
                _ => self.say(&message),
            },
            Err(e) => self.say(&why(&e)),
        }
    }
}

fn text_line(words: &str) -> gtk::Label {
    let line = label(words);
    line.set_wrap(true);
    line.set_wrap_mode(pango::WrapMode::WordChar);
    line
}
