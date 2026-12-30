//! The page "Jira boards" and the boards of the Jira card against the fake Core.
//! Called from the one test that owns GTK (`runterm::tests`).

use crate::boards_page::BoardsPage;
use crate::panel_tests::{all, named};
use crate::runterm::tests::{pump_until, pump_until_idle, rig_with_agent};
use adw::prelude::*;
use app_core::testing::{enable_boards, FakeData};
use gtk::glib;
use std::rc::Rc;
use switchyard_proto::*;

struct Screen {
    core: app_core::testing::FakeCore,
    controller: app_core::controller::Controller,
    ctx: Rc<crate::ctx::Ctx>,
    page: Rc<BoardsPage>,
    window: gtk::Window,
    agent: String,
    _dir: tempfile::TempDir,
}

fn screen(edit: impl FnOnce(&mut FakeData)) -> Screen {
    let dir = tempfile::tempdir().unwrap();
    let (core, controller, ctx, agent) = rig_with_agent(dir.path(), |data| {
        enable_boards(data);
        edit(data);
    });
    let page = BoardsPage::new(ctx.clone());
    let window = gtk::Window::new();
    window.set_default_size(1100, 700);
    window.set_child(Some(&page.root));
    window.present();
    page.set_shown(true);
    let screen = Screen {
        core,
        controller,
        ctx,
        page,
        window,
        agent,
        _dir: dir,
    };
    screen.until("the board", |s| s.there("sy-board-send"));
    screen
}

impl Screen {
    fn settle(&self) {
        for _ in 0..4 {
            self.page.refresh(&self.controller.snapshot());
            pump_until_idle();
        }
    }

    fn until(&self, what: &str, done: impl Fn(&Screen) -> bool) {
        pump_until(what, || {
            self.page.refresh(&self.controller.snapshot());
            done(self)
        });
        self.settle();
    }

    fn root(&self) -> gtk::Widget {
        self.page.root.clone().upcast()
    }

    fn all(&self, name: &str) -> Vec<gtk::Widget> {
        all(&self.root(), &|w| w.widget_name() == name)
    }

    fn there(&self, name: &str) -> bool {
        !self.all(name).is_empty()
    }

    fn click(&self, name: &str) {
        let button: gtk::Button = named(&self.root(), name).downcast().unwrap();
        button.emit_clicked();
        self.settle();
    }

    fn menu(&self, key: &str) -> gtk::MenuButton {
        named(&self.root(), &format!("sy-ticket-menu-{key}"))
            .downcast()
            .unwrap()
    }

    fn open_menu(&self, key: &str) {
        self.menu(key).popup();
        self.settle();
    }

    fn sent(&self, method: &str) -> Vec<serde_json::Value> {
        let data = self.core.data();
        data.requests
            .iter()
            .filter(|(m, _)| m == method)
            .map(|(_, p)| p.clone())
            .collect()
    }

    /// What the owner's hand does at the end of a drag.
    fn drop_on(&self, column: &gtk::Widget, value: &str) -> bool {
        let target = drop_target(column).expect("a drop target");
        let value = glib::BoxedValue(value.to_value());
        target.emit_by_name::<bool>("drop", &[&value, &0f64, &0f64])
    }

    fn push(&self, edit: impl FnOnce(&mut FakeData)) {
        edit(&mut self.core.data());
        self.core.push_event(&Event::BoardsChanged { id: 1 });
    }

    fn close(self) {
        self.window.destroy();
        self.controller.stop();
    }
}

fn drop_target(widget: &gtk::Widget) -> Option<gtk::DropTarget> {
    let controllers = widget.observe_controllers();
    (0..controllers.n_items())
        .filter_map(|at| controllers.item(at))
        .find_map(|c| c.downcast::<gtk::DropTarget>().ok())
}

fn a_drop_sends_the_ticket_once() {
    let screen = screen(|_| {});
    let column = named(&screen.root(), "sy-board-send");
    // Twice before Core has answered.
    assert!(screen.drop_on(&column, "sy-ticket:1:FIX-1"));
    screen.drop_on(&column, "sy-ticket:1:FIX-1");
    screen.until("the ticket on its way", |s| s.there("sy-send-FIX-1"));
    // And once more while it runs.
    screen.drop_on(&named(&screen.root(), "sy-board-send"), "sy-ticket:1:FIX-1");
    screen.settle();
    assert_eq!(
        screen.sent("boards.send"),
        [serde_json::json!({"board_id": 1, "key": "FIX-1"})]
    );
    assert!(!screen.there("sy-ticket-FIX-1"), "it left its column");
    assert!(!screen.drop_on(&named(&screen.root(), "sy-board-send"), "something else"));
    screen.close();
}

fn only_send_to_agent_takes_a_drop() {
    let screen = screen(|_| {});
    let columns = screen.all("sy-board-column");
    assert_eq!(columns.len(), 2);
    for column in &columns {
        let takes = all(column, &|w| drop_target(w).is_some());
        assert!(takes.is_empty() && drop_target(column).is_none());
    }
    assert!(screen.sent("boards.send").is_empty());
    screen.close();
}

fn a_failed_step_shows_its_reason_and_retry() {
    let screen = screen(|data| {
        let view = &mut data.boards.as_mut().unwrap().views[0];
        view.sends.push(BoardSend {
            key: "FIX-2".into(),
            title: "Rotate keys".into(),
            step: SendStep::Move,
            state: SendState::Failed,
            problem: Some(PROBLEM_CHOOSE_IN_PROGRESS.into()),
            session_id: None,
            suggestion: None,
        });
    });
    let words = all(&named(&screen.root(), "sy-send-FIX-2"), &|w| {
        w.downcast_ref::<gtk::Label>()
            .is_some_and(|l| l.text() == PROBLEM_CHOOSE_IN_PROGRESS)
    });
    assert_eq!(words.len(), 1);
    screen.click("sy-send-meaning-FIX-2");
    assert!(screen
        .ctx
        .commanded
        .borrow()
        .iter()
        .any(|c| c.contains("OpenConnector(Jira)")));
    screen.click("sy-send-retry-FIX-2");
    screen.until("the retry", |s| !s.there("sy-send-retry-FIX-2"));
    assert_eq!(
        screen.sent("boards.retry"),
        [serde_json::json!({"board_id": 1, "key": "FIX-2"})]
    );
    screen.close();
}

fn a_missing_repository_is_chosen_in_a_dialog() {
    let screen = screen(|data| {
        let view = &mut data.boards.as_mut().unwrap().views[0];
        view.sends.push(BoardSend {
            key: "FIX-2".into(),
            title: "Rotate keys".into(),
            step: SendStep::Repository,
            state: SendState::NeedsYou,
            problem: None,
            session_id: None,
            suggestion: app_core::testing::sample_suggestion("found"),
        });
    });
    screen.click("sy-send-choose-FIX-2");
    let dialog = screen.page.chooser().expect("the dialog");
    let repo: adw::EntryRow = named(dialog.upcast_ref(), "sy-board-repo")
        .downcast()
        .unwrap();
    let suggested = app_core::testing::sample_suggestion("found")
        .unwrap()
        .primary
        .unwrap()
        .path;
    assert_eq!(repo.text(), suggested);
    let send: gtk::Button = named(dialog.upcast_ref(), "sy-board-repo-send")
        .downcast()
        .unwrap();
    send.emit_clicked();
    send.emit_clicked();
    screen.until("the send", |s| !s.there("sy-send-choose-FIX-2"));
    assert_eq!(
        screen.sent("boards.send"),
        [serde_json::json!({"board_id": 1, "key": "FIX-2", "repo_path": suggested})]
    );
    screen.close();
}

fn two_boards_can_be_switched_and_a_ticket_leads_to_jira_and_its_agent() {
    let screen = screen(|data| {
        let id = data.sessions[0].id.clone();
        let view = &mut data.boards.as_mut().unwrap().views[0];
        view.columns[0].tickets[1].session_id = Some(id);
    });
    assert!(screen.there("sy-ticket-FIX-1"));
    let choice: gtk::DropDown = named(&screen.root(), "sy-board-choice").downcast().unwrap();
    choice.set_selected(1);
    screen.until("the other board", |s| s.there("sy-ticket-WEB-1"));
    assert!(!screen.there("sy-ticket-FIX-1"));
    screen.until("the other board read from Jira", |s| {
        s.sent("boards.refresh")
            .contains(&serde_json::json!({"id": 2}))
    });
    choice.set_selected(0);
    screen.settle();

    let row: gtk::ListBoxRow = named(&screen.root(), "sy-ticket-FIX-1").downcast().unwrap();
    let list = row.parent().and_downcast::<gtk::ListBox>().unwrap();
    list.emit_by_name::<()>("row-activated", &[&row]);
    screen.click("sy-ticket-agent-FIX-2");
    let commanded = screen.ctx.commanded.borrow().clone();
    assert!(commanded.contains(&"url https://jira.example.com/browse/FIX-1".to_string()));
    assert!(commanded.iter().any(|c| c.contains(&screen.agent)));
    screen.close();
}

fn a_ticket_with_an_agent_opens_it_and_a_change_is_read_again() {
    let screen = screen(|_| {});
    let agent = screen.agent.clone();
    screen.core.data().boards.as_mut().unwrap().existing_agent = Some(agent.clone());
    screen.open_menu("FIX-1");
    screen.click("sy-ticket-send-FIX-1");
    screen.until("the agent to be opened", |s| {
        s.ctx
            .commanded
            .borrow()
            .iter()
            .any(|c| c.starts_with("OpenAgent") && c.contains(&agent))
    });
    assert_eq!(screen.sent("boards.send").len(), 1);
    screen.push(|data| {
        let view = &mut data.boards.as_mut().unwrap().views[0];
        view.problem = Some("Jira cannot be reached.".into());
    });
    screen.until("the problem", |s| {
        s.page.problem_words() == "Jira cannot be reached."
    });
    assert!(screen.there("sy-ticket-FIX-2"), "the old picture stays");
    screen.close();
}

fn the_page_is_hidden_without_the_capability() {
    let dir = tempfile::tempdir().unwrap();
    let (_core, controller, ctx, _) = rig_with_agent(dir.path(), |data| {
        enable_boards(data);
        data.boards = None;
    });
    pump_until("the settings", || controller.snapshot().settings.is_some());
    let sidebar = crate::sidebar::Sidebar::new(ctx);
    sidebar.refresh(&controller.snapshot());
    let has = |sidebar: &crate::sidebar::Sidebar| {
        !all(sidebar.root.upcast_ref(), &|w| w.widget_name() == "boards").is_empty()
    };
    assert!(!has(&sidebar));
    controller.stop();

    let screen = screen(|_| {});
    let sidebar = crate::sidebar::Sidebar::new(screen.ctx.clone());
    sidebar.refresh(&screen.controller.snapshot());
    assert!(has(&sidebar));
    screen.close();
}

fn the_boards_of_the_jira_card_are_chosen_and_saved() {
    let dir = tempfile::tempdir().unwrap();
    let (core, controller, ctx, _) = rig_with_agent(dir.path(), |data| {
        enable_boards(data);
        data.settings.jira_boards.truncate(1);
    });
    pump_until("the settings", || controller.snapshot().settings.is_some());
    let settings = crate::settings::SettingsView::new(ctx);
    let window = gtk::Window::new();
    window.set_default_size(900, 700);
    window.set_child(Some(&settings.root));
    window.present();
    settings.show_page(crate::ctx::SettingsPage::Sources);
    settings.refresh(&controller.snapshot());
    pump_until_idle();
    let root: gtk::Widget = settings.root.clone().upcast();
    let choose: gtk::Button = named(&root, "sy-boards-choose").downcast().unwrap();
    choose.emit_clicked();
    let dialog = settings.board_dialog().expect("the list of boards");
    pump_until("the boards", || {
        !all(dialog.upcast_ref(), &|w| w.widget_name() == "sy-board-3").is_empty()
    });
    let check: gtk::CheckButton = named(dialog.upcast_ref(), "sy-board-3").downcast().unwrap();
    check.set_active(true);
    let done: gtk::Button = named(dialog.upcast_ref(), "sy-boards-done")
        .downcast()
        .unwrap();
    done.emit_clicked();
    let meaning = |id: u64| {
        let name = format!("sy-board-meaning-{id}");
        all(&root, &|w| w.widget_name() == name.as_str())
            .first()
            .and_then(|w| w.clone().downcast::<adw::ComboRow>().ok())
    };
    pump_until("the statuses", || {
        meaning(3).is_some_and(|row| row.model().is_some_and(|m| m.n_items() == 2))
    });
    meaning(3).unwrap().set_selected(1);
    named(&root, "sy-settings-save")
        .downcast::<gtk::Button>()
        .unwrap()
        .emit_clicked();
    pump_until("the save", || core.data().settings.jira_boards.len() == 2);
    let saved = core.data().settings.jira_boards.clone();
    assert_eq!(saved[1].name, "Ops board");
    assert_eq!(saved[1].in_progress.as_deref(), Some("31"));
    window.destroy();
    controller.stop();
}

const MARKUP: &str = "<a href=\"https://x.example.com\">Fix</a> & <b>more";

fn needs_repository(title: &str) -> BoardSend {
    BoardSend {
        key: "FIX-2".into(),
        title: title.into(),
        step: SendStep::Repository,
        state: SendState::NeedsYou,
        problem: None,
        session_id: None,
        suggestion: None,
    }
}

fn says(root: &gtk::Widget, words: &str) -> bool {
    !all(root, &|w| {
        w.downcast_ref::<gtk::Label>()
            .is_some_and(|l| l.text().contains(words))
    })
    .is_empty()
}

fn a_title_with_markup_is_shown_as_text_in_both_dialogs() {
    let screen = screen(|data| {
        let view = &mut data.boards.as_mut().unwrap().views[0];
        view.sends.push(needs_repository(MARKUP));
        data.inbox[0].title = MARKUP.into();
    });
    screen.click("sy-send-choose-FIX-2");
    let dialog = screen.page.chooser().expect("the dialog");
    assert!(says(dialog.upcast_ref(), MARKUP), "the board's dialog");
    dialog.force_close();
    screen.until("the inbox", |s| !s.controller.snapshot().inbox.is_empty());
    let id = screen.core.data().inbox[0].id.clone();
    let dialog = crate::dialogs::send_to_agent(&screen.ctx, &screen.window, &id).unwrap();
    pump_until_idle();
    assert!(says(dialog.upcast_ref(), MARKUP), "the Inbox's dialog");
    dialog.force_close();
    screen.close();
}

fn without_a_suggestion_no_repository_is_chosen() {
    let screen = screen(|data| {
        let view = &mut data.boards.as_mut().unwrap().views[0];
        view.sends.push(needs_repository("Rotate keys"));
    });
    let first = screen.controller.snapshot().repos[0].path.clone();
    screen.click("sy-send-choose-FIX-2");
    let dialog = screen.page.chooser().expect("the dialog");
    let repo: adw::EntryRow = named(dialog.upcast_ref(), "sy-board-repo")
        .downcast()
        .unwrap();
    let picker: adw::ComboRow = named(dialog.upcast_ref(), "sy-repo-picker")
        .downcast()
        .unwrap();
    assert_eq!(repo.text(), "");
    assert_eq!(picker.selected(), gtk::INVALID_LIST_POSITION);
    picker.set_selected(0);
    assert_eq!(repo.text(), first);
    dialog.force_close();
    screen.close();
}

fn a_board_that_was_never_read_says_that_it_is_read() {
    let screen = screen(|data| {
        let view = &mut data.boards.as_mut().unwrap().views[0];
        view.read_at = None;
    });
    assert!(says(&screen.root(), "Reading the board..."));
    screen.close();
}

fn a_change_leaves_the_other_columns_and_their_open_menu() {
    let screen = screen(|_| {});
    assert!(screen.menu("FIX-3").popover().is_none(), "made on demand");
    let done = screen.all("sy-board-column")[1].clone();
    screen.open_menu("FIX-3");
    screen.push(|data| {
        let view = &mut data.boards.as_mut().unwrap().views[0];
        view.columns[0].tickets[0].title = "Renamed".into();
    });
    screen.until("the new title", |s| says(&s.root(), "Renamed"));
    assert_eq!(screen.all("sy-board-column")[1], done);
    let popover = screen.menu("FIX-3").popover().unwrap();
    assert!(popover.is_visible(), "the menu stayed open");
    assert_eq!(screen.all("sy-board-column").len(), 2);
    screen.close();
}

fn send_to_agent_does_not_scroll_away_sideways() {
    let screen = screen(|_| {});
    let sideways = |name: &str| {
        let mut widget = screen.all(name)[0].clone();
        while let Some(parent) = widget.parent() {
            if let Some(scroller) = parent.downcast_ref::<gtk::ScrolledWindow>() {
                if scroller.hscrollbar_policy() != gtk::PolicyType::Never {
                    return true;
                }
            }
            widget = parent;
        }
        false
    };
    assert!(sideways("sy-board-column"));
    assert!(!sideways("sy-board-send"));
    screen.close();
}

fn five_hundred_tickets_are_drawn_once() {
    let screen = screen(|data| {
        let view = &mut data.boards.as_mut().unwrap().views[0];
        let ticket = view.columns[0].tickets[0].clone();
        view.columns[0].tickets = (0..500)
            .map(|n| BoardTicket {
                key: format!("BIG-{n}"),
                ..ticket.clone()
            })
            .collect();
    });
    screen.page.forget_drawn();
    let state = screen.controller.snapshot();
    let started = std::time::Instant::now();
    screen.page.refresh(&state);
    let drawn = started.elapsed();
    let started = std::time::Instant::now();
    screen.page.refresh(&state);
    let again = started.elapsed();
    let big = screen.all("sy-board-column")[0].clone();
    screen.push(|data| {
        let view = &mut data.boards.as_mut().unwrap().views[0];
        view.columns[1].tickets[0].title = "Renamed".into();
    });
    screen.until("the new title", |s| {
        says(&s.all("sy-board-column")[1], "Renamed")
    });
    assert_eq!(screen.all("sy-board-column")[0], big);
    eprintln!("500 tickets: drawn in {drawn:?}, unchanged again in {again:?}");
    screen.close();
}

fn the_card_keeps_what_in_progress_means_and_shows_errors_as_text() {
    let dir = tempfile::tempdir().unwrap();
    let (_core, controller, ctx, _) = rig_with_agent(dir.path(), |data| {
        enable_boards(data);
        data.settings.jira_boards.truncate(1);
        data.settings.jira_boards[0].in_progress = Some("31".into());
        data.boards.as_mut().unwrap().statuses_error = Some("<b> & more".into());
    });
    pump_until("the settings", || controller.snapshot().settings.is_some());
    let settings = crate::settings::SettingsView::new(ctx);
    let window = gtk::Window::new();
    window.set_child(Some(&settings.root));
    window.present();
    settings.show_page(crate::ctx::SettingsPage::Sources);
    settings.refresh(&controller.snapshot());
    let root: gtk::Widget = settings.root.clone().upcast();
    let meaning = || {
        named(&root, "sy-board-meaning-1")
            .downcast::<adw::ComboRow>()
            .unwrap()
    };
    pump_until("the error", || {
        meaning().subtitle().is_some_and(|s| !s.is_empty())
    });
    assert!(meaning().subtitle().unwrap().contains("<b> & more"));
    named(&root, "sy-boards-choose")
        .downcast::<gtk::Button>()
        .unwrap()
        .emit_clicked();
    let dialog = settings.board_dialog().expect("the list of boards");
    pump_until("the boards", || {
        !all(dialog.upcast_ref(), &|w| w.widget_name() == "sy-board-1").is_empty()
    });
    let check: gtk::CheckButton = named(dialog.upcast_ref(), "sy-board-1").downcast().unwrap();
    check.set_active(false);
    check.set_active(true);
    named(dialog.upcast_ref(), "sy-boards-done")
        .downcast::<gtk::Button>()
        .unwrap()
        .emit_clicked();
    pump_until_idle();
    // "Find it by itself" is first; the stored status is the other one.
    assert_eq!(meaning().selected(), 1);
    window.destroy();
    controller.stop();
}

pub fn the_jira_boards() {
    a_drop_sends_the_ticket_once();
    only_send_to_agent_takes_a_drop();
    a_failed_step_shows_its_reason_and_retry();
    a_missing_repository_is_chosen_in_a_dialog();
    two_boards_can_be_switched_and_a_ticket_leads_to_jira_and_its_agent();
    a_ticket_with_an_agent_opens_it_and_a_change_is_read_again();
    the_page_is_hidden_without_the_capability();
    the_boards_of_the_jira_card_are_chosen_and_saved();
    a_title_with_markup_is_shown_as_text_in_both_dialogs();
    without_a_suggestion_no_repository_is_chosen();
    a_board_that_was_never_read_says_that_it_is_read();
    a_change_leaves_the_other_columns_and_their_open_menu();
    send_to_agent_does_not_scroll_away_sideways();
    five_hundred_tickets_are_drawn_once();
    the_card_keeps_what_in_progress_means_and_shows_errors_as_text();
}
