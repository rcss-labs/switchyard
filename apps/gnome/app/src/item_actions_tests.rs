//! Changing an item from its page, in a real window against the fake Core.
//! Called from the one test that owns GTK (`runterm::tests`).

use crate::inbox::InboxView;
use crate::panel_tests::named;
use crate::runterm::tests::{pump_until, pump_until_idle, rig_with_agent};
use adw::prelude::*;
use app_core::testing::{enable_tickets, FakeData};
use app_core::viewstate::ViewState;
use std::rc::Rc;

const JIRA: &str = "item-do-4710";
const PULL: &str = "item-gh-240";

pub(crate) struct Screen {
    pub(crate) core: app_core::testing::FakeCore,
    pub(crate) controller: app_core::controller::Controller,
    pub(crate) ctx: Rc<crate::ctx::Ctx>,
    pub(crate) view: Rc<InboxView>,
    pub(crate) window: gtk::Window,
    _dir: tempfile::TempDir,
}

impl Screen {
    pub(crate) fn new(filter: ViewState, edit: impl FnOnce(&mut FakeData)) -> Screen {
        let dir = tempfile::tempdir().unwrap();
        let (core, controller, ctx, _) = rig_with_agent(dir.path(), |data| {
            enable_tickets(data);
            edit(data);
        });
        *ctx.view.borrow_mut() = filter;
        let view = InboxView::new(ctx.clone());
        let window = gtk::Window::new();
        window.set_default_size(1100, 700);
        window.set_child(Some(&view.root));
        window.present();
        pump_until("the inbox to be on screen", || view.root.is_mapped());
        let screen = Screen {
            core,
            controller,
            ctx,
            view,
            window,
            _dir: dir,
        };
        screen.settle();
        screen
    }

    /// As the window does: draws again after whatever Core answered.
    pub(crate) fn settle(&self) {
        for _ in 0..4 {
            self.view.refresh(&self.controller.snapshot());
            pump_until_idle();
        }
    }

    pub(crate) fn until(&self, what: &str, mut done: impl FnMut(&Screen) -> bool) {
        pump_until(what, || {
            self.view.refresh(&self.controller.snapshot());
            done(self)
        });
        self.settle();
    }

    pub(crate) fn root(&self) -> gtk::Widget {
        self.view.root.clone().upcast()
    }

    /// Opens the item and waits for its actions.
    pub(crate) fn open(&self, id: &str) {
        self.view.show_for_screen(id, 0.0);
        self.until("the item to be read", |s| {
            s.controller.snapshot().readings.get(id).is_some_and(|r| {
                !r.opening && r.detail.as_ref().is_some_and(|d| !d.actions.is_empty())
            })
        });
    }

    pub(crate) fn button(&self, name: &str) -> gtk::Button {
        named(&self.root(), name).downcast().unwrap()
    }

    pub(crate) fn field(&self) -> gtk::TextBuffer {
        named(&self.root(), "sy-act-text")
            .downcast::<gtk::TextView>()
            .unwrap()
            .buffer()
    }

    pub(crate) fn typed(&self) -> String {
        let b = self.field();
        b.text(&b.start_iter(), &b.end_iter(), true).to_string()
    }

    pub(crate) fn sent(&self, method: &str) -> Vec<serde_json::Value> {
        let data = self.core.data();
        data.requests
            .iter()
            .filter(|(m, _)| m == method)
            .map(|(_, p)| p.clone())
            .collect()
    }

    pub(crate) fn close(self) {
        self.window.destroy();
        self.controller.stop();
    }
}

fn a_comment_is_sent_once_and_the_field_is_cleared() {
    let screen = Screen::new(Default::default(), |data| {
        data.tickets.act_delay = std::time::Duration::from_millis(400);
    });
    screen.open(JIRA);
    pump_until("the field to be on screen", || {
        named(&screen.root(), "sy-act-text").is_mapped()
    });
    let comment = screen.button("sy-act-comment");
    assert!(!comment.is_sensitive(), "nothing is typed");
    screen.field().set_text("On its way.");
    pump_until_idle();
    assert!(comment.is_sensitive());
    comment.emit_clicked();
    comment.emit_clicked();
    assert!(!screen.button("sy-act-draft").is_sensitive());
    screen.until("the comment to be sent", |s| s.typed().is_empty());
    assert_eq!(screen.sent("inbox.act").len(), 1);
    assert_eq!(screen.sent("inbox.act")[0]["value"], "On its way.");
    screen.close();
}

fn typed_words_stay_with_their_item_and_a_draft_goes_where_it_was_asked() {
    let screen = Screen::new(Default::default(), |data| {
        data.tickets.draft_delay = std::time::Duration::from_millis(600);
    });
    screen.open(JIRA);
    screen.field().set_text("For the ticket");
    screen.button("sy-act-draft").emit_clicked();
    assert!(
        !screen.button("sy-act-comment").is_sensitive(),
        "a draft is on its way"
    );
    screen.open(PULL);
    assert_eq!(screen.typed(), "");
    screen.until("the draft to arrive", |s| {
        !s.ctx.actions.borrow().is_drafting(JIRA)
    });
    assert_eq!(screen.typed(), "", "not into the item on screen");
    screen.open(JIRA);
    assert!(screen
        .typed()
        .starts_with("For the ticket\n\nI looked into it"));
    screen.close();
}

fn done_moves_on_to_the_neighbour() {
    let filter = ViewState {
        inbox_unseen_only: true,
        ..Default::default()
    };
    let screen = Screen::new(filter, |_| {});
    screen.open("item-sl-1");
    screen.field().set_text("Noted");
    screen.settle();
    assert_eq!(
        screen.view.selected_id().as_deref(),
        Some("item-sl-1"),
        "it stays"
    );
    screen.button("sy-act-done").emit_clicked();
    screen.until("the item to go", |s| {
        s.view.selected_id().as_deref() != Some("item-sl-1")
    });
    assert_eq!(screen.sent("inbox.act")[0]["action"], "done");
    assert!(screen.view.selected_id().is_some(), "its neighbour");
    screen.close();
}

/// The list belongs to the item it was opened for, also after another one came on screen.
fn an_open_status_list_acts_on_its_own_item() {
    let screen = Screen::new(Default::default(), |_| {});
    screen.open(JIRA);
    let done: gtk::Button = screen.button("sy-option-31");
    screen.open(PULL);
    done.emit_clicked();
    screen.until("the change to be sent", |s| !s.sent("inbox.act").is_empty());
    assert_eq!(screen.sent("inbox.act")[0]["id"], JIRA);
    screen.close();
}

fn the_search_for_people_shows_only_what_is_typed_now() {
    let screen = Screen::new(Default::default(), |_| {});
    screen.open(JIRA);
    let entry: gtk::SearchEntry = named(&screen.root(), "sy-person-search")
        .downcast()
        .unwrap();
    entry.set_text("da");
    screen.until("the people", |s| {
        !crate::panel_tests::all(&s.root(), &|w| w.widget_name() == "sy-person").is_empty()
    });
    entry.set_text("zz");
    assert!(
        crate::panel_tests::all(&screen.root(), &|w| w.widget_name() == "sy-person").is_empty(),
        "gone as soon as the text changes"
    );
    // Return with nobody shown picks nobody.
    entry.emit_activate();
    screen.settle();
    assert!(screen.sent("inbox.act").is_empty());
    screen.close();
}

fn typed_words_are_asked_about_before_the_app_goes() {
    let screen = Screen::new(Default::default(), |_| {});
    let leaving = crate::leaving::Leaving::new();
    let said: Rc<std::cell::RefCell<Vec<bool>>> = Rc::default();
    let ask = || {
        let said = said.clone();
        leaving.ask(&screen.ctx, &screen.window, move |go| {
            said.borrow_mut().push(go)
        })
    };
    assert!(ask().is_none(), "nothing typed, nothing asked");
    screen.open(JIRA);
    screen.field().set_text("Half a thought");
    let dialog = ask().expect("a question");
    assert!(ask().is_none(), "one question at a time");
    dialog.emit_by_name::<()>("response", &[&"keep"]);
    assert_eq!(*said.borrow(), [true, false]);
    assert_eq!(screen.typed(), "Half a thought");
    dialog.force_close();
    screen.close();
}

pub(crate) fn changing_items() {
    typed_words_are_asked_about_before_the_app_goes();
    a_comment_is_sent_once_and_the_field_is_cleared();
    typed_words_stay_with_their_item_and_a_draft_goes_where_it_was_asked();
    done_moves_on_to_the_neighbour();
    an_open_status_list_acts_on_its_own_item();
    the_search_for_people_shows_only_what_is_typed_now();
}
