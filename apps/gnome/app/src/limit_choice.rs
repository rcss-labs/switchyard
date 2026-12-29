//! The choice at a limit, in the Info tab of an agent and in Settings: the switch, the engines in
//! order with a tick, and up and down. One view for both places. A change shows at once and is sent
//! to Core by the owner's sender; what is shown until Core answers is `PendingChoices` of app_core.

use crate::ctx::signature;
use crate::util::*;
use adw::prelude::*;
use app_core::agent_kinds::{self, Kind};
use app_core::limit_choice::{self, PendingChoices};
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use switchyard_proto::{AgentKind, OnLimit};

/// Sends the whole choice of the agent with this id, or of "settings", to Core; None goes back to
/// the setting. `done` is told whether Core took it.
pub type Sender = Rc<dyn Fn(String, Option<OnLimit>, Box<dyn FnOnce(bool)>)>;

pub struct ChoiceView {
    pub root: gtk::Box,
    switch: adw::SwitchRow,
    /// Whether the agent has its own choice, with "Use the default" beside it; Settings has none.
    source: Option<(gtk::Label, gtk::Button)>,
    given: gtk::Label,
    order: adw::PreferencesGroup,
    rows: RefCell<Vec<adw::ActionRow>>,
    note: gtk::Label,
    /// The id of what is shown, its own saved choice and the one of Settings.
    id: RefCell<String>,
    own: RefCell<Option<OnLimit>>,
    default: RefCell<OnLimit>,
    /// The changes not yet answered, per agent, so that another agent shown keeps its own.
    pending: RefCell<PendingChoices<Option<OnLimit>>>,
    sender: Sender,
    /// What the rows show: news that changes nothing draws nothing again.
    drawn: Cell<u64>,
    /// True while the rows are drawn, so that the handlers of the widgets do not send.
    drawing: Cell<bool>,
    me: Weak<ChoiceView>,
}

impl ChoiceView {
    /// `for_agent` adds where the choice comes from and the button that goes back to the setting.
    /// `priority` titles the order of the engines: "Priority" for an agent, "Default priority" in
    /// Settings.
    pub fn new(sender: Sender, for_agent: bool, priority: &str) -> Rc<ChoiceView> {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 6);
        let head = adw::PreferencesGroup::new();
        head.set_title("At a limit");
        let switch = adw::SwitchRow::new();
        switch.set_title("Switch engine at a limit");
        switch.set_widget_name("sy-choice-on");
        head.add(&switch);
        root.append(&head);
        let source = for_agent.then(|| {
            let line = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            let words = dim_label("");
            words.set_widget_name("sy-choice-source");
            words.set_hexpand(true);
            let button = gtk::Button::with_label("Use the default");
            button.set_widget_name("sy-use-default");
            line.append(&words);
            line.append(&button);
            root.append(&line);
            (words, button)
        });
        let given = dim_label("");
        given.set_wrap(true);
        given.set_widget_name("sy-choice-given");
        root.append(&given);
        let order = adw::PreferencesGroup::new();
        order.set_title(priority);
        root.append(&order);
        let note = dim_label("");
        note.set_wrap(true);
        note.set_widget_name("sy-choice-note");
        root.append(&note);

        Rc::new_cyclic(|me: &Weak<ChoiceView>| {
            if let Some((_, button)) = &source {
                let weak = me.clone();
                button.connect_clicked(move |_| {
                    if let Some(this) = Weak::upgrade(&weak) {
                        this.edit(|_| None);
                    }
                });
            }
            let weak = me.clone();
            switch.connect_active_notify(move |switch| {
                let on = switch.is_active();
                let this: Option<Rc<ChoiceView>> = weak.upgrade();
                if let Some(this) = this.filter(|this| !this.drawing.get()) {
                    this.change(move |value| value.on = on);
                }
            });
            ChoiceView {
                root,
                switch,
                source,
                given,
                order,
                rows: RefCell::default(),
                note,
                id: RefCell::default(),
                own: RefCell::default(),
                default: RefCell::default(),
                pending: RefCell::default(),
                sender,
                drawn: Cell::new(0),
                drawing: Cell::new(false),
                me: me.clone(),
            }
        })
    }

    /// Shows what Core has, or the change that is still on its way. `own` is the choice of the
    /// agent itself, if it has one, and `default` the one of Settings.
    pub fn refresh(self: &Rc<Self>, id: &str, own: Option<OnLimit>, default: OnLimit) {
        *self.id.borrow_mut() = id.to_string();
        *self.own.borrow_mut() = own;
        *self.default.borrow_mut() = default;
        self.draw();
    }

    fn draw(self: &Rc<Self>) {
        let id = self.id.borrow().clone();
        let own = self.pending.borrow().shown(&id, &self.own.borrow());
        let shown = own.clone().unwrap_or_else(|| self.default.borrow().clone());
        let sig = signature(&(&id, own.is_some(), &shown));
        if sig == self.drawn.replace(sig) {
            return;
        }
        let focused = focused_name(&self.root);
        self.drawing.set(true);
        self.switch.set_active(shown.on);
        if let Some((words, button)) = &self.source {
            words.set_text(limit_choice::source_words(&own));
            button.set_visible(own.is_some());
        }
        let lines = limit_choice::given_away(&shown.order);
        self.given.set_visible(shown.on);
        self.given.set_text(&lines.join("\n"));
        for row in self.rows.borrow_mut().drain(..) {
            self.order.remove(&row);
        }
        let last = shown.order.len().saturating_sub(1);
        for (position, choice) in shown.order.iter().enumerate() {
            let kind = Kind::from(choice.agent);
            let name = agent_kinds::name(kind);
            let row = adw::ActionRow::new();
            row.set_title(&format!("{}. {name}", position + 1));
            row.set_widget_name(&format!("sy-choice-{}", kind.word()));
            let tick = gtk::CheckButton::new();
            tick.set_widget_name(&format!("sy-choice-tick-{}", kind.word()));
            tick.set_active(choice.used);
            tick.set_valign(gtk::Align::Center);
            tick.update_property(&[gtk::accessible::Property::Label(&format!(
                "Use {name} at a limit"
            ))]);
            let weak = self.me.clone();
            let agent = choice.agent;
            tick.connect_toggled(move |tick| {
                if let Some(this) = weak.upgrade().filter(|this| !this.drawing.get()) {
                    let used = tick.is_active();
                    this.change(move |value| set_used(&mut value.order, agent, used));
                }
            });
            row.add_prefix(&tick);
            for (step, words, sensitive) in [
                (-1, format!("Move {name} up"), position > 0),
                (1, format!("Move {name} down"), position < last),
            ] {
                let button = gtk::Button::from_icon_name(if step < 0 {
                    "go-up-symbolic"
                } else {
                    "go-down-symbolic"
                });
                button.set_widget_name(&format!(
                    "sy-choice-{}-{}",
                    if step < 0 { "up" } else { "down" },
                    kind.word()
                ));
                button.add_css_class("flat");
                button.set_valign(gtk::Align::Center);
                button.set_tooltip_text(Some(&words));
                button.update_property(&[gtk::accessible::Property::Label(&words)]);
                button.set_sensitive(sensitive);
                let weak = self.me.clone();
                button.connect_clicked(move |_| {
                    if let Some(this) = weak.upgrade() {
                        this.change(move |value| move_engine(&mut value.order, agent, step));
                    }
                });
                row.add_suffix(&button);
            }
            self.order.add(&row);
            self.rows.borrow_mut().push(row);
        }
        self.note
            .set_visible(limit_choice::opencode_note(&shown.order).is_some());
        self.note
            .set_text(limit_choice::opencode_note(&shown.order).unwrap_or(""));
        self.drawing.set(false);
        if let Some(name) = focused {
            self.focus_again(&name);
        }
    }

    /// The control that had the keyboard before its row was drawn again takes it back; one that
    /// is gone or cannot be used leaves it to its row's tick, else to the switch.
    fn focus_again(&self, name: &str) {
        let root: &gtk::Widget = self.root.upcast_ref();
        let usable =
            |name: &str| find_named(root, name).filter(|w| w.is_sensitive() && w.is_visible());
        let tick = name
            .rsplit('-')
            .next()
            .map(|word| format!("sy-choice-tick-{word}"));
        let again = usable(name).or_else(|| tick.and_then(|tick| usable(&tick)));
        if !again.is_some_and(|w| w.grab_focus()) {
            self.switch.grab_focus();
        }
    }

    /// A change of what is shown, which makes it the agent's own.
    fn change(self: &Rc<Self>, change: impl FnOnce(&mut OnLimit)) {
        let default = self.default.borrow().clone();
        self.edit(move |own| {
            let mut value = own.unwrap_or(default);
            change(&mut value);
            Some(value)
        });
    }

    /// A change of the agent's choice: it is drawn at once and sent unless a call is in flight.
    fn edit(self: &Rc<Self>, change: impl FnOnce(Option<OnLimit>) -> Option<OnLimit>) {
        let id = self.id.borrow().clone();
        let own = self.own.borrow().clone();
        let sent = self.pending.borrow_mut().change(&id, &own, change);
        self.draw();
        if let Some(value) = sent {
            self.send(id, value);
        }
    }

    fn send(self: &Rc<Self>, id: String, value: Option<OnLimit>) {
        let weak = Rc::downgrade(self);
        let (answered_id, sent) = (id.clone(), value.clone());
        (self.sender)(
            id,
            value,
            Box::new(move |ok| {
                if let Some(this) = weak.upgrade() {
                    this.answered(&answered_id, sent, ok);
                }
            }),
        );
    }

    /// The answer for one agent: the next pending value of that agent is sent, and the rows are
    /// drawn again only when that agent is the one shown.
    fn answered(self: &Rc<Self>, id: &str, sent: Option<OnLimit>, ok: bool) {
        let next = self.pending.borrow_mut().answered(id, ok);
        if let Some(value) = next {
            self.send(id.to_string(), value);
        }
        if *self.id.borrow() == id {
            // What Core took is what it has, until the next refresh says it in its own words.
            if ok {
                *self.own.borrow_mut() = sent;
            }
            self.draw();
        }
    }
}

fn set_used(order: &mut [switchyard_proto::EngineChoice], agent: AgentKind, used: bool) {
    if let Some(choice) = order.iter_mut().find(|choice| choice.agent == agent) {
        choice.used = used;
    }
}

/// Moves an engine one place up (-1) or down (1), if there is one.
fn move_engine(order: &mut [switchyard_proto::EngineChoice], agent: AgentKind, step: isize) {
    let Some(position) = order.iter().position(|choice| choice.agent == agent) else {
        return;
    };
    let target = position as isize + step;
    if (0..order.len() as isize).contains(&target) {
        order.swap(position, target as usize);
    }
}
