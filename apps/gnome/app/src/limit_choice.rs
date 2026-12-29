//! The choice at a limit, in the Info tab of an agent and in Settings: the switch, the engines in
//! order with a tick, and up and down. One view for both places. A change shows at once and is sent
//! to Core by the owner's sender; what is shown until Core answers is `PendingChoices` of app_core.

use crate::util::*;
use adw::prelude::*;
use app_core::agent_kinds::{self, Kind};
use app_core::limit_choice::{self, PendingChoices};
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use switchyard_proto::{AgentKind, OnLimit};

/// Sends the whole choice of the agent with this id, or of "settings", to Core; `done` is told
/// whether Core took it.
pub type Sender = Rc<dyn Fn(String, OnLimit, Box<dyn FnOnce(bool)>)>;

pub struct ChoiceView {
    pub root: gtk::Box,
    switch: adw::SwitchRow,
    /// Whether the agent has its own choice, with "Use the default" under it; Settings has none.
    source: Option<adw::ActionRow>,
    given: gtk::Label,
    order: adw::PreferencesGroup,
    rows: RefCell<Vec<adw::ActionRow>>,
    note: gtk::Label,
    /// The id and the saved choice of the agent shown.
    id: RefCell<String>,
    saved: RefCell<OnLimit>,
    /// The changes not yet answered, per agent, so that another agent shown keeps its own.
    pending: RefCell<PendingChoices<OnLimit>>,
    sender: Sender,
    /// True while the rows are drawn, so that the handlers of the widgets do not send.
    drawing: Cell<bool>,
    me: Weak<ChoiceView>,
}

impl ChoiceView {
    /// `reset` is given for an agent: the button that goes back to the setting. `priority` titles the
    /// order of the engines: "Priority" for an agent, "Default priority" in Settings.
    pub fn new(
        sender: Sender,
        reset: Option<Rc<dyn Fn(String)>>,
        priority: &str,
    ) -> Rc<ChoiceView> {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 6);
        let head = adw::PreferencesGroup::new();
        let switch = adw::SwitchRow::new();
        switch.set_title("Switch engine at a limit");
        switch.set_widget_name("sy-choice-on");
        head.add(&switch);
        let source = reset.is_some().then(|| {
            let row = adw::ActionRow::new();
            row.set_widget_name("sy-choice-source");
            let button = gtk::Button::with_label("Use the default");
            button.set_widget_name("sy-use-default");
            button.set_valign(gtk::Align::Center);
            row.add_suffix(&button);
            head.add(&row);
            (row, button)
        });
        let (source, reset_button) = match source {
            Some((row, button)) => (Some(row), Some(button)),
            None => (None, None),
        };
        root.append(&head);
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

        Rc::new_cyclic(|me| {
            let view = ChoiceView {
                root,
                switch: switch.clone(),
                source,
                given,
                order,
                rows: RefCell::default(),
                note,
                id: RefCell::default(),
                saved: RefCell::default(),
                pending: RefCell::default(),
                sender,
                drawing: Cell::new(false),
                me: me.clone(),
            };
            if let (Some(button), Some(reset)) = (reset_button, reset) {
                let weak = me.clone();
                button.connect_clicked(move |_| {
                    if let Some(this) = weak.upgrade() {
                        let id = this.id.borrow().clone();
                        reset(id);
                    }
                });
            }
            let weak = me.clone();
            switch.connect_active_notify(move |switch| {
                let on = switch.is_active();
                if let Some(this) = weak.upgrade().filter(|this| !this.drawing.get()) {
                    this.edit(move |mut value| {
                        value.on = on;
                        value
                    });
                }
            });
            view
        })
    }

    /// Shows what Core has, or the change that is still on its way. `own` says whether the agent
    /// has its own choice.
    pub fn refresh(self: &Rc<Self>, id: &str, saved: OnLimit, own: bool) {
        *self.id.borrow_mut() = id.to_string();
        *self.saved.borrow_mut() = saved.clone();
        if let Some(source) = &self.source {
            source.set_title(limit_choice::source_words(&own.then(|| saved.clone())));
        }
        let shown = self.pending.borrow().shown(id, &saved);
        self.draw(&shown);
    }

    fn draw(self: &Rc<Self>, shown: &OnLimit) {
        self.drawing.set(true);
        self.switch.set_active(shown.on);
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
            row.set_title(name);
            row.set_widget_name(&format!("sy-choice-{}", kind.word()));
            let tick = gtk::CheckButton::new();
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
                    this.edit(move |mut value| {
                        set_used(&mut value.order, agent, used);
                        value
                    });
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
                        this.edit(move |mut value| {
                            move_engine(&mut value.order, agent, step);
                            value
                        });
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
    }

    /// A change of what is shown: it is drawn at once and sent unless a call is in flight.
    fn edit(self: &Rc<Self>, change: impl FnOnce(OnLimit) -> OnLimit) {
        let id = self.id.borrow().clone();
        let saved = self.saved.borrow().clone();
        let sent = self.pending.borrow_mut().change(&id, &saved, change);
        let shown = self.pending.borrow().shown(&id, &saved);
        self.draw(&shown);
        if let Some(value) = sent {
            self.send(id, value);
        }
    }

    fn send(self: &Rc<Self>, id: String, value: OnLimit) {
        let weak = Rc::downgrade(self);
        let answered_id = id.clone();
        (self.sender)(
            id,
            value,
            Box::new(move |ok| {
                if let Some(this) = weak.upgrade() {
                    this.answered(&answered_id, ok);
                }
            }),
        );
    }

    /// The answer for one agent: the next pending value of that agent is sent, and the rows are
    /// drawn again only when that agent is the one shown.
    fn answered(self: &Rc<Self>, id: &str, ok: bool) {
        let next = self.pending.borrow_mut().answered(id, ok);
        if let Some(value) = next {
            self.send(id.to_string(), value);
        }
        if *self.id.borrow() == id {
            let saved = self.saved.borrow().clone();
            let shown = self.pending.borrow().shown(id, &saved);
            self.draw(&shown);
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
