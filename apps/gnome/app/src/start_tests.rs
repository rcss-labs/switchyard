//! Picking tickets and starting several agents, against the fake Core.
//! Called from the one test that owns GTK (`runterm::tests`).

use crate::item_actions_tests::Screen;
use crate::panel_tests::{all, named};
use crate::runterm::tests::pump_until_idle;
use adw::prelude::*;
use app_core::testing::FakeData;

const TICKETS: [&str; 3] = ["item-do-4710", "item-gh-231", "item-gh-240"];

fn screen(edit: impl FnOnce(&mut FakeData)) -> Screen {
    let screen = Screen::new(Default::default(), |data| {
        for item in &mut data.inbox {
            if TICKETS.contains(&item.id.as_str()) {
                item.session_id = None;
            }
        }
        edit(data);
    });
    screen.until("the templates", |s| {
        s.controller.snapshot().templates.loaded().is_some()
    });
    crate::tickets::sync(&screen.ctx, &screen.controller.snapshot());
    screen
}

fn open_sheet(screen: &Screen) -> adw::Dialog {
    let state = screen.controller.snapshot();
    let items = TICKETS
        .iter()
        .filter_map(|id| crate::tickets::shown_item(&state, id))
        .collect();
    let dialog = crate::start_sheet::open(&screen.ctx, &screen.window, items, |_| {});
    pump_until_idle();
    dialog
}

fn many(root: &impl IsA<gtk::Widget>, name: &str) -> Vec<gtk::Widget> {
    all(root.upcast_ref(), &|w| w.widget_name() == name)
}

fn button(root: &impl IsA<gtk::Widget>, name: &str) -> gtk::Button {
    named(root.upcast_ref(), name).downcast().unwrap()
}

fn picking_shows_what_can_be_done_with_several() {
    let screen = screen(|_| {});
    screen.open(TICKETS[0]);
    let picked = named(&screen.root(), "sy-picked");
    assert!(!picked.is_visible());
    screen.view.pick(&TICKETS[..2]);
    screen.settle();
    assert!(picked.is_visible());
    assert_eq!(
        button(&screen.view.root, "sy-start-picked")
            .label()
            .as_deref(),
        Some("Start 2 agents")
    );
    button(&screen.view.root, "sy-clear-picked").emit_clicked();
    screen.settle();
    assert!(!picked.is_visible());
    screen.close();
}

/// One fails: the others show their agent, it stays, and "Try again" sends only that one.
fn each_line_says_how_it_went_and_a_failed_one_is_tried_again() {
    let screen = screen(|data| {
        let failing = &mut data.tickets.create_failures;
        failing.insert(TICKETS[1].into(), "no worktree".into());
        let lost = &mut data.tickets.create_lost;
        lost.insert(TICKETS[2].into(), "the answer was lost".into());
    });
    let dialog = open_sheet(&screen);
    button(&dialog, "sy-start-all").emit_clicked();
    button(&dialog, "sy-start-all").emit_clicked();
    let retries = || {
        many(&dialog, "sy-line-retry")
            .into_iter()
            .filter(|w| w.is_visible())
            .collect::<Vec<_>>()
    };
    screen.until("the answers", |_| retries().len() == 2);
    assert_eq!(screen.sent("sessions.create").len(), 3);
    let state = screen.controller.snapshot();
    let started = state.inbox.iter().find(|i| i.id == TICKETS[0]).unwrap();
    assert!(started.session_id.is_some(), "its agent at once");

    // The lost one has an agent: it is taken, not started twice.
    let lost: gtk::Button = retries()[1].clone().downcast().unwrap();
    lost.emit_clicked();
    screen.until("the agent to be found", |_| retries().len() == 1);
    assert_eq!(screen.sent("sessions.create").len(), 3);
    let failed: gtk::Button = retries()[0].clone().downcast().unwrap();
    failed.emit_clicked();
    screen.until("the second start", |_| retries().is_empty());
    assert_eq!(screen.sent("sessions.create").len(), 4);
    dialog.force_close();
    screen.close();
}

/// Choosing a template, typing, choosing "None" and it again: fields and words agree, and the
/// lists filled from code are not the owner's choices.
fn the_template_and_the_blanks_agree() {
    let screen = screen(|_| {});
    let dialog = open_sheet(&screen);
    let template: gtk::DropDown = named(dialog.upcast_ref(), "sy-start-template")
        .downcast()
        .unwrap();
    let start = button(&dialog, "sy-start-all");
    // "Write tests" is the last of the five.
    template.set_selected(5);
    pump_until_idle();
    assert!(!start.is_sensitive());
    let blank = || -> gtk::Entry {
        named(dialog.upcast_ref(), "sy-blank-what to test")
            .downcast()
            .unwrap()
    };
    blank().set_text("the parser");
    assert!(start.is_sensitive());
    template.set_selected(0);
    pump_until_idle();
    assert!(many(&dialog, "sy-blank-what to test").is_empty());
    template.set_selected(5);
    pump_until_idle();
    assert_eq!(blank().text(), "the parser");
    assert!(start.is_sensitive());
    start.emit_clicked();
    screen.until("the agents to be asked for", |s| {
        s.sent("sessions.create").len() == 3
    });
    for sent in screen.sent("sessions.create") {
        let prompt = sent["first_prompt"].as_str().unwrap();
        assert!(
            prompt.starts_with("Write tests for the parser."),
            "{prompt}"
        );
    }
    dialog.force_close();
    screen.close();
}

/// One place for all the agents of the sheet: a scratch folder needs no repository, a shared folder
/// is asked for once, and every ticket stays linked.
fn all_the_agents_work_in_the_chosen_place() {
    let screen = screen(|_| {});
    let dialog = open_sheet(&screen);
    let place: gtk::DropDown = named(dialog.upcast_ref(), "sy-start-place")
        .downcast()
        .unwrap();
    let start = button(&dialog, "sy-start-all");
    assert_eq!(place.selected(), 0, "it starts with worktrees");
    assert!(many(&dialog, "sy-line-repo").iter().all(|w| w.is_visible()));
    place.set_selected(1);
    pump_until_idle();
    let folder: gtk::Entry = named(dialog.upcast_ref(), "sy-start-folder")
        .downcast()
        .unwrap();
    assert!(gtk::prelude::WidgetExt::is_visible(&folder));
    assert!(many(&dialog, "sy-line-repo")
        .iter()
        .all(|w| !w.is_visible()));
    assert!(!start.is_sensitive(), "the folder is missing");
    folder.set_text("/srv/shared");
    assert!(start.is_sensitive());
    place.set_selected(2);
    pump_until_idle();
    assert!(!gtk::prelude::WidgetExt::is_visible(&folder));
    assert!(start.is_sensitive(), "a scratch folder needs nothing");
    start.emit_clicked();
    screen.until("the agents to be asked for", |s| {
        s.sent("sessions.create").len() == 3
    });
    for (sent, ticket) in screen.sent("sessions.create").iter().zip(TICKETS) {
        assert_eq!(sent["workspace"]["kind"], "scratch");
        assert_eq!(sent["source_item_id"], ticket);
    }
    dialog.force_close();
    screen.close();
}

/// A template edited in Settings and not saved is not what a start uses.
fn a_start_uses_the_saved_template() {
    let screen = screen(|_| {});
    let mut edited = screen.ctx.templates.borrow().list()[2].clone();
    edited.first_prompt = "not saved".into();
    let id = edited.id.clone();
    screen.ctx.templates.borrow_mut().edit(&id, edited);
    let dialog = open_sheet(&screen);
    let template: gtk::DropDown = named(dialog.upcast_ref(), "sy-start-template")
        .downcast()
        .unwrap();
    template.set_selected(3);
    pump_until_idle();
    button(&dialog, "sy-start-all").emit_clicked();
    screen.until("the agents to be asked for", |s| {
        s.sent("sessions.create").len() == 3
    });
    assert!(screen.sent("sessions.create")[0]["first_prompt"]
        .as_str()
        .unwrap()
        .starts_with("Upgrade the dependencies"));
    dialog.force_close();
    screen.close();
}

/// Core answers a start at once; a worktree that cannot be made fails afterwards.
fn an_agent_that_fails_later_is_not_called_started() {
    let screen = screen(|data| {
        let failing = &mut data.tickets.setup_failures;
        failing.insert(
            TICKETS[1].into(),
            "the branch is checked out elsewhere".into(),
        );
    });
    let dialog = open_sheet(&screen);
    button(&dialog, "sy-start-all").emit_clicked();
    let said = || {
        many(&dialog, "sy-line-note")
            .into_iter()
            .map(|w| w.downcast::<gtk::Label>().unwrap().text().to_string())
            .collect::<Vec<_>>()
    };
    screen.until("the reason", |_| {
        said().iter().any(|n| n.contains("checked out elsewhere"))
    });
    assert!(many(&dialog, "sy-line-retry")[1].is_visible());
    let retry: gtk::Button = many(&dialog, "sy-line-retry")[1]
        .clone()
        .downcast()
        .unwrap();
    retry.emit_clicked();
    screen.until("it to be tried again", |s| {
        !s.sent("sessions.retry").is_empty()
    });
    screen.until("it to be started", |_| said()[1] == "Started");
    assert_eq!(screen.sent("sessions.create").len(), 3);
    dialog.force_close();
    screen.close();
}

/// A window may be 360 wide.
fn a_narrow_window_shows_the_picked_and_fits_the_sheet() {
    let screen = screen(|_| {});
    screen.open(TICKETS[0]);
    let split = screen.view.split_view();
    split.set_collapsed(true);
    split.set_show_content(false);
    screen.settle();
    screen.view.pick(&TICKETS[..2]);
    screen.settle();
    assert!(split.shows_content());
    let dialog = open_sheet(&screen);
    let line = named(dialog.upcast_ref(), "sy-line-include")
        .parent()
        .unwrap();
    let (narrowest, ..) = line.measure(gtk::Orientation::Horizontal, -1);
    assert!(narrowest <= 320, "a line needs {narrowest}");
    let whole = dialog
        .child()
        .unwrap()
        .measure(gtk::Orientation::Horizontal, -1)
        .0;
    assert!(whole <= 360, "the sheet needs {whole}");
    dialog.force_close();
    screen.close();
}

pub(crate) fn starting_several() {
    an_agent_that_fails_later_is_not_called_started();
    a_narrow_window_shows_the_picked_and_fits_the_sheet();
    picking_shows_what_can_be_done_with_several();
    each_line_says_how_it_went_and_a_failed_one_is_tried_again();
    the_template_and_the_blanks_agree();
    all_the_agents_work_in_the_chosen_place();
    a_start_uses_the_saved_template();
}
