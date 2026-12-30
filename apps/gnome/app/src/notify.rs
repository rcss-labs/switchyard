//! Native notifications (design 13): waiting for you, finished, failed, a credential that cannot be
//! read. A notification about an open question offers its answers and stays until the question
//! ends; every other one is withdrawn after about five seconds so it never sits on top of the
//! controls, and the sidebar and the tray keep the count.

use crate::answering::{Answering, Outcome};
use crate::ctx::Ctx;
use crate::pull_notices::PullNotices;
use adw::prelude::*;
use app_core::asknotice::{AskNotice, ALREADY_ANSWERED};
use app_core::connectors::Service;
use app_core::questions::AgentAsk;
use app_core::state::Notice;
use app_core::viewmodel::agent_title;
use gtk::{gio, glib};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;
use switchyard_proto::NoticeKind;

const DISMISS_AFTER_SECONDS: u32 = 5;
/// The action of a button: (session id, question key, which button).
pub const ANSWER_ACTION: &str = "answer-notice";

/// What one notification shows and does.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Posted {
    pub title: String,
    pub body: String,
    /// The app action a click on it activates, with its target.
    pub default: Option<(&'static str, Option<glib::Variant>)>,
    /// Label and the target of `ANSWER_ACTION`, or of "ask-agent" for "Open".
    pub buttons: Vec<(String, &'static str, glib::Variant)>,
}

/// Where notifications go: the desktop, or a test.
pub trait Sink {
    fn post(&self, id: &str, posted: &Posted);
    fn withdraw(&self, id: &str);
}

/// The body as the server reads it.
pub(crate) fn body_for(body: &str, reads_markup: bool) -> String {
    if reads_markup {
        glib::markup_escape_text(body).to_string()
    } else {
        body.to_string()
    }
}

/// GLib hands notifications to GNOME Shell's own interface when it is there, which shows the body
/// as it is, and else to the freedesktop one, whose servers may read markup in it.
fn reads_markup(app: &gio::Application) -> bool {
    let Some(bus) = app.dbus_connection() else {
        return false;
    };
    let shells_own = bus.call_sync(
        Some("org.freedesktop.DBus"),
        "/org/freedesktop/DBus",
        "org.freedesktop.DBus",
        "NameHasOwner",
        Some(&("org.gtk.Notifications",).to_variant()),
        None,
        gio::DBusCallFlags::NONE,
        1000,
        gio::Cancellable::NONE,
    );
    !shells_own
        .ok()
        .and_then(|reply| reply.get::<(bool,)>())
        .is_some_and(|(there,)| there)
}

pub struct Desktop(pub gio::Application);

impl Sink for Desktop {
    fn post(&self, id: &str, posted: &Posted) {
        let notification = gio::Notification::new(&posted.title);
        notification.set_body(Some(&body_for(&posted.body, reads_markup(&self.0))));
        notification.set_icon(&gio::ThemedIcon::new("com.rcsslabs.switchyard"));
        match &posted.default {
            Some((action, Some(target))) => notification
                .set_default_action_and_target_value(&format!("app.{action}"), Some(target)),
            Some((action, None)) => notification.set_default_action(&format!("app.{action}")),
            None => {}
        }
        for (label, action, target) in &posted.buttons {
            notification.add_button_with_target_value(
                label,
                &format!("app.{action}"),
                Some(target),
            );
        }
        self.0.send_notification(Some(id), &notification);
    }

    fn withdraw(&self, id: &str) {
        self.0.withdraw_notification(id);
    }
}

/// One per question, so that what is said about an answer takes the place of that question only.
fn ask_id(session: &str, key: &str) -> String {
    format!("ask-{session}-{key}")
}

pub struct Notifications {
    sink: Rc<dyn Sink>,
    ctx: Rc<Ctx>,
    answering: Rc<Answering>,
    /// The questions whose notifications are out: session id to question key.
    out: RefCell<HashMap<String, String>>,
    counter: Cell<u64>,
    pulls: PullNotices,
}

impl Notifications {
    pub fn new(sink: Rc<dyn Sink>, ctx: Rc<Ctx>, answering: Rc<Answering>) -> Rc<Notifications> {
        // Nothing answers the buttons of an earlier run's questions.
        let left = std::mem::take(&mut ctx.view.borrow_mut().question_notifications);
        if !left.is_empty() {
            for id in &left {
                sink.withdraw(id);
            }
            ctx.save_view();
        }
        Rc::new(Notifications {
            sink,
            ctx,
            answering,
            out: RefCell::default(),
            counter: Cell::new(0),
            pulls: PullNotices::default(),
        })
    }

    pub fn show(&self, notice: &Notice, connector: Option<Service>) {
        if !self.pulls.show(notice, &*self.sink) && !self.ask(notice) {
            self.plain(notice, connector);
        }
    }

    /// The notification of an open question or a finished turn; false when the notice is neither.
    fn ask(&self, notice: &Notice) -> bool {
        if notice.kind != NoticeKind::WaitingOnYou {
            return false;
        }
        let state = self.ctx.controller.snapshot();
        let session = notice
            .session_id
            .as_ref()
            .and_then(|id| state.agents.get(id));
        let Some((session, ask)) = session
            .filter(|_| state.answers_supported)
            .and_then(|s| Some((s, AgentAsk::of(s)?)))
            .filter(|(_, ask)| ask.question_id == notice.question_id)
        else {
            return false;
        };
        let name = agent_title(session, &state);
        let asked = AskNotice::of(session, &ask, &name, self.answering.can_type(&session.id));
        let id = ask_id(&session.id, &asked.key);
        let buttons = asked
            .choices
            .iter()
            .enumerate()
            .map(|(at, (label, _))| {
                let target = (session.id.as_str(), asked.key.as_str(), at as u32).to_variant();
                (label.clone(), ANSWER_ACTION, target)
            })
            .chain(
                asked
                    .open
                    .then(|| ("Open".to_string(), "ask-agent", session.id.to_variant())),
            )
            .collect();
        let posted = Posted {
            title: asked.title,
            body: asked.body,
            default: Some(("ask-agent", Some(session.id.to_variant()))),
            buttons,
        };
        if asked.stays {
            let before = self
                .out
                .borrow_mut()
                .insert(session.id.clone(), asked.key.clone());
            if let Some(before) = before.filter(|key| *key != asked.key) {
                self.sink.withdraw(&ask_id(&session.id, &before));
            }
            self.sink.post(&id, &posted);
            self.remember();
        } else {
            self.post_for_a_while(&id, &posted);
        }
        true
    }

    fn plain(&self, notice: &Notice, connector: Option<Service>) {
        self.counter.set(self.counter.get() + 1);
        // Calendar and held notifications
        let calendar = notice.kind == NoticeKind::ConnectorRefused
            && notice.connector.as_deref() == Some("calendar");
        let default = if calendar {
            Some(("open-calendar", None))
        } else if notice.kind == NoticeKind::RoutineProposed {
            // The title is the routine's name; the session is that of the agent that proposes.
            Some(("open-routine", Some(notice.title.to_variant())))
        } else if notice.kind == NoticeKind::HoldSummary {
            Some(("open-waiting", None))
        } else if matches!(
            notice.kind,
            NoticeKind::UpdateAvailable | NoticeKind::MeetingSoon
        ) {
            // Nothing to open but the window: its banner offers the update.
            Some(("show-window", None))
        } else if let Some(service) = connector {
            Some(("open-connector", Some(service.name().to_variant())))
        } else {
            // The agent opens at its terminal, where it is answered or read.
            notice
                .session_id
                .as_ref()
                .map(|session| ("open-agent", Some(session.to_variant())))
        };
        let posted = Posted {
            title: notice.title.clone(),
            body: notice.body.clone(),
            default,
            buttons: vec![],
        };
        self.post_for_a_while(&format!("notice-{}", self.counter.get()), &posted);
    }

    fn post_for_a_while(&self, id: &str, posted: &Posted) {
        self.sink.post(id, posted);
        let (sink, id) = (self.sink.clone(), id.to_string());
        glib::timeout_add_seconds_local_once(DISMISS_AFTER_SECONDS, move || sink.withdraw(&id));
    }

    /// The questions that ended: their notifications go.
    pub fn sync(&self) {
        let state = self.ctx.controller.snapshot();
        // Without Core nothing is known to have ended.
        if !state.is_connected() || !state.loaded_once {
            return;
        }
        self.pulls.sync(&state, &*self.sink);
        let mut ended = vec![];
        self.out.borrow_mut().retain(|id, key| {
            let still = state
                .agents
                .get(id)
                .and_then(AgentAsk::of)
                .is_some_and(|ask| ask.key == *key);
            if !still {
                ended.push(ask_id(id, key));
            }
            still
        });
        for id in &ended {
            self.sink.withdraw(id);
        }
        if !ended.is_empty() {
            self.remember();
        }
    }

    /// Keeps the ids of the questions that are out, for a next run.
    fn remember(&self) {
        let ids: Vec<String> = self
            .out
            .borrow()
            .iter()
            .map(|(session, key)| ask_id(session, key))
            .collect();
        self.ctx.view.borrow_mut().question_notifications = ids;
        self.ctx.save_view();
    }

    pub fn pull_opened(&self, session: &str) {
        self.pulls.opened(session, &*self.sink);
    }

    /// The app goes: nothing could answer them.
    pub fn withdraw_questions(&self) {
        self.pulls.withdraw_all(&*self.sink);
        let out: Vec<(String, String)> = self.out.borrow_mut().drain().collect();
        for (id, key) in out {
            self.sink.withdraw(&ask_id(&id, &key));
        }
        self.remember();
    }

    /// A button of a notification. The answer goes to the question that it showed, or nowhere.
    pub fn answer(self: &Rc<Self>, session: &str, key: &str, button: usize) {
        self.answer_when_loaded(session.to_string(), key.to_string(), button, 0);
    }

    fn answer_when_loaded(self: &Rc<Self>, id: String, key: String, button: usize, tries: u32) {
        let state = self.ctx.controller.snapshot();
        // The app may have been started by this click.
        if (!state.loaded_once || !state.answers_supported) && tries < 100 {
            let this = self.clone();
            glib::timeout_add_local_once(Duration::from_millis(100), move || {
                this.answer_when_loaded(id, key, button, tries + 1)
            });
            return;
        }
        let session = state.agents.get(&id);
        let name = session.map_or_else(|| "Switchyard".into(), |s| agent_title(s, &state));
        let shown = session
            .and_then(|s| Some((s, AgentAsk::of(s)?)))
            .filter(|(_, ask)| ask.key == key);
        let Some((session, ask)) = shown else {
            return self.tell(&id, &key, &name, ALREADY_ANSWERED);
        };
        // Which button means what does not depend on where the terminal is now.
        let asked = AskNotice::of(session, &ask, &name, true);
        let Some((_, answer)) = asked.choices.get(button).cloned() else {
            return;
        };
        // Acted on: the question's end must not take away what is said about it.
        self.out.borrow_mut().remove(&id);
        self.remember();
        self.answering.sync(&self.answering.state());
        let (this, session_id, question) = (self.clone(), id.clone(), key.clone());
        self.answering
            .answer(&id, &key, answer, move |outcome| match outcome {
                Outcome::Sent => this.sink.withdraw(&ask_id(&session_id, &question)),
                Outcome::Over => this.tell(&session_id, &question, &name, ALREADY_ANSWERED),
                Outcome::Failed(sentence) => this.tell(&session_id, &question, &name, &sentence),
            });
    }

    /// Puts a sentence in the place of a question's notification.
    fn tell(&self, session: &str, key: &str, name: &str, sentence: &str) {
        let posted = Posted {
            title: name.to_string(),
            body: sentence.to_string(),
            default: Some(("ask-agent", Some(session.to_variant()))),
            buttons: vec![],
        };
        self.post_for_a_while(&ask_id(session, key), &posted);
    }

    /// The app action of the buttons. A click may be what started the app.
    pub fn action(self: &Rc<Self>) -> gio::SimpleAction {
        let ty = <(String, String, u32)>::static_variant_type();
        let action = gio::SimpleAction::new(ANSWER_ACTION, Some(&ty));
        let this = self.clone();
        action.connect_activate(move |_, parameter| {
            if let Some((session, key, button)) =
                parameter.and_then(|p| p.get::<(String, String, u32)>())
            {
                this.answer(&session, &key, button as usize);
            }
        });
        action
    }
}

#[cfg(test)]
mod tests {
    use super::body_for;

    #[test]
    fn a_body_is_escaped_for_a_server_that_reads_markup() {
        let body = "run <b>this</b> & that_one";
        assert_eq!(
            body_for(body, true),
            "run &lt;b&gt;this&lt;/b&gt; &amp; that_one"
        );
        assert_eq!(body_for(body, false), body, "GNOME shows it as it is");
    }
}
