//! Notifications of questions, against the fake Core. Called from the one test that owns GTK
//! (`runterm::tests`).

use crate::answering::Answering;
use crate::notify::{Notifications, Posted, Sink, ANSWER_ACTION};
use crate::runterm::tests::{pump_until, pump_until_idle, rig_with_agent};
use crate::terminal::Terminals;
use adw::prelude::*;
use app_core::asknotice::ALREADY_ANSWERED;
use app_core::controller::Controller;
use app_core::state::Notice;
use app_core::testing::{enable_questions, FakeCore, FakeData};
use std::cell::RefCell;
use std::rc::Rc;
use switchyard_proto::NoticeKind;

/// What is on the desktop now, and every post in order.
#[derive(Default)]
pub(crate) struct Recorded {
    pub(crate) posts: RefCell<Vec<(String, Posted)>>,
    out: RefCell<Vec<String>>,
}

impl Sink for Recorded {
    fn post(&self, id: &str, posted: &Posted) {
        self.posts
            .borrow_mut()
            .push((id.to_string(), posted.clone()));
        let mut out = self.out.borrow_mut();
        out.retain(|o| o != id);
        out.push(id.to_string());
    }

    fn withdraw(&self, id: &str) {
        self.out.borrow_mut().retain(|o| o != id);
    }
}

struct Rig {
    ctx: Rc<crate::ctx::Ctx>,
    answering: Rc<Answering>,
    core: FakeCore,
    controller: Controller,
    desktop: Rc<Recorded>,
    notifications: Rc<Notifications>,
    _dir: tempfile::TempDir,
}

fn rig(edit: impl FnOnce(&mut FakeData)) -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let (core, controller, ctx, _) = rig_with_agent(dir.path(), |data| {
        enable_questions(data);
        data.wanted_on_register = vec![];
        edit(data);
    });
    pump_until("the answers to be offered", || {
        controller.snapshot().answers_supported
    });
    let terminals = Terminals::new(ctx.clone());
    let answering = Answering::new(ctx.clone(), terminals);
    let desktop = Rc::new(Recorded::default());
    let notifications = Notifications::new(desktop.clone(), ctx.clone(), answering.clone());
    Rig {
        ctx,
        answering,
        core,
        controller,
        desktop,
        notifications,
        _dir: dir,
    }
}

impl Rig {
    fn waits(&self, id: &str) {
        let session = self.controller.snapshot().agents[id].clone();
        self.notifications.show(
            &Notice {
                kind: NoticeKind::WaitingOnYou,
                title: session.name.clone(),
                body: "Waits".into(),
                session_id: Some(id.into()),
                connector: None,
                question_id: session.question.map(|q| q.id),
            },
            None,
        );
    }

    fn last(&self) -> (String, Posted) {
        self.desktop
            .posts
            .borrow()
            .last()
            .cloned()
            .expect("a notification")
    }

    /// Clicks button `at` of the latest notification, as the desktop does.
    fn click(&self, at: usize) {
        let (_, posted) = self.last();
        let (_, action, target) = posted.buttons[at].clone();
        assert_eq!(action, ANSWER_ACTION);
        self.notifications.action().activate(Some(&target));
        pump_until_idle();
    }

    fn answers(&self) -> usize {
        self.core.data().answers.len()
    }
}

fn the_notice_of_an_opened_agent_opens_it() {
    let rig = rig(|_| {});
    rig.notifications.show(
        &Notice {
            kind: NoticeKind::AgentOpened,
            title: "infra opened the agent fix".into(),
            body: String::new(),
            session_id: Some("new-agent".into()),
            connector: None,
            question_id: None,
        },
        None,
    );
    let (_, posted) = rig.last();
    let (action, target) = posted.default.expect("it opens something");
    assert_eq!(action, "open-agent");
    assert_eq!(target.unwrap().get::<String>().unwrap(), "new-agent");
}

fn the_notice_of_a_server_shows_its_words_and_opens_the_agent() {
    let rig = rig(|_| {});
    rig.notifications.show(
        &Notice {
            kind: NoticeKind::ServerNeedsYou,
            title: "infra".into(),
            body: "db1: The server refused the password.".into(),
            session_id: Some("ag-1".into()),
            connector: None,
            question_id: None,
        },
        None,
    );
    let (_, posted) = rig.last();
    assert_eq!(posted.title, "infra");
    assert_eq!(posted.body, "db1: The server refused the password.");
    let (action, target) = posted.default.expect("it opens something");
    assert_eq!(action, "open-agent");
    assert_eq!(target.unwrap().get::<String>().unwrap(), "ag-1");
}

pub fn the_notifications_of_questions() {
    the_notice_of_a_server_shows_its_words_and_opens_the_agent();
    the_notice_of_an_opened_agent_opens_it();
    a_button_answers_the_question_shown_and_the_notification_goes();
    a_question_that_ends_takes_its_notification_and_its_buttons_send_nothing();
    a_failure_is_said();
    questions_are_withdrawn_at_quit_and_what_an_earlier_run_left_at_start();
}

fn questions_are_withdrawn_at_quit_and_what_an_earlier_run_left_at_start() {
    let rig = rig(|_| {});
    rig.waits("q-command");
    rig.notifications.withdraw_questions();
    assert!(rig.desktop.out.borrow().is_empty());
    // A run that ended without quitting leaves them on the desktop.
    rig.waits("q-command");
    let left = rig.desktop.out.borrow().clone();
    assert_eq!(left.len(), 1);
    let desktop = Rc::new(Recorded::default());
    *desktop.out.borrow_mut() = left;
    let _next = Notifications::new(desktop.clone(), rig.ctx.clone(), rig.answering.clone());
    assert!(desktop.out.borrow().is_empty());
}

fn a_button_answers_the_question_shown_and_the_notification_goes() {
    let rig = rig(|_| {});
    rig.waits("q-tests");
    let (id, posted) = rig.last();
    let labels: Vec<&str> = posted.buttons.iter().map(|b| b.0.as_str()).collect();
    assert_eq!(labels, ["Yes", "No"]);
    assert_eq!(posted.default.as_ref().map(|d| d.0), Some("ask-agent"));
    assert_eq!(rig.desktop.out.borrow().as_slice(), [id]);
    rig.click(0);
    pump_until("the answer", || rig.answers() == 1);
    assert_eq!(rig.core.data().answers[0].0, "q-tests");
    pump_until("the notification to go", || {
        rig.desktop.out.borrow().is_empty()
    });
}

fn a_question_that_ends_takes_its_notification_and_its_buttons_send_nothing() {
    let rig = rig(|_| {});
    rig.waits("q-command");
    let (_, first) = rig.last();
    {
        let mut data = rig.core.data();
        let session = data
            .sessions
            .iter_mut()
            .find(|s| s.id == "q-command")
            .unwrap();
        session.question.as_mut().unwrap().id = "the-next-one".into();
        rig.core
            .push_event(&switchyard_proto::Event::SessionChanged(session.clone()));
    }
    pump_until("the next question", || {
        rig.controller.snapshot().agents["q-command"]
            .question
            .as_ref()
            .is_some_and(|q| q.id == "the-next-one")
    });
    rig.notifications.sync();
    assert!(rig.desktop.out.borrow().is_empty());
    // The desktop may still show it: its button answers nothing.
    rig.notifications
        .action()
        .activate(Some(&first.buttons[0].2));
    pump_until_idle();
    assert_eq!(rig.last().1.body, ALREADY_ANSWERED);
    assert_eq!(rig.answers(), 0);
}

fn a_failure_is_said() {
    let rig = rig(|data| data.failing_answers = vec!["q-tests".into()]);
    rig.waits("q-tests");
    rig.click(0);
    pump_until("the failure", || rig.desktop.posts.borrow().len() == 2);
    let (_, told) = rig.last();
    assert!(told.buttons.is_empty() && told.body != ALREADY_ANSWERED);
    assert_eq!(told.default.as_ref().map(|d| d.0), Some("ask-agent"));
}
