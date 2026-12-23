//! The inbox and the page of one item, in a real window against the fake Core.
//! Called from the one test that owns GTK (`runterm::tests`).

use crate::inbox::InboxView;
use crate::panel_tests::{all, named};
use crate::runterm::tests::{pump_until, pump_until_idle, rig_with_agent};
use adw::prelude::*;
use app_core::testing::FakeData;
use app_core::viewstate::ViewState;
use std::rc::Rc;
use std::time::Instant;

struct Screen {
    core: app_core::testing::FakeCore,
    controller: app_core::controller::Controller,
    view: Rc<InboxView>,
    window: gtk::Window,
    _dir: tempfile::TempDir,
}

impl Screen {
    fn new(filter: ViewState, edit: impl FnOnce(&mut FakeData)) -> Screen {
        let dir = tempfile::tempdir().unwrap();
        let (core, controller, ctx, _) = rig_with_agent(dir.path(), edit);
        *ctx.view.borrow_mut() = filter;
        let view = InboxView::new(ctx);
        let window = gtk::Window::new();
        window.set_default_size(900, 600);
        window.set_child(Some(&view.root));
        window.present();
        pump_until("the inbox to be on screen", || view.root.is_mapped());
        let screen = Screen {
            core,
            controller,
            view,
            window,
            _dir: dir,
        };
        screen.settle();
        screen
    }

    /// Waits for the item the app picked to be read.
    fn read(&self) {
        pump_until("the picked item to be read", || {
            self.view.refresh(&self.controller.snapshot());
            !self.opened().is_empty()
        });
        self.settle();
    }

    fn row(&self, id: &str) -> gtk::ListBoxRow {
        named(&self.root(), id).downcast().unwrap()
    }

    fn row_ids(&self) -> Vec<String> {
        all(&self.root(), &|w| {
            w.is::<gtk::ListBoxRow>() && w.widget_name().starts_with("item-")
        })
        .into_iter()
        .map(|w| w.widget_name().to_string())
        .collect()
    }

    fn selected(&self) -> String {
        self.view.selected_id().unwrap_or_default()
    }

    fn dismiss(&self, id: &str) {
        self.controller.request::<serde_json::Value>(
            switchyard_proto::method::INBOX_DISMISS,
            serde_json::json!({"id": id}),
            |_| {},
        );
        pump_until("the item to leave the list", || {
            self.view.refresh(&self.controller.snapshot());
            !self.row_ids().iter().any(|row| row == id)
        });
    }

    /// Lets this much time pass, drawing as the window does.
    fn pass(&self, millis: u64) {
        let until = Instant::now() + std::time::Duration::from_millis(millis);
        pump_until("time to pass", || Instant::now() >= until);
        self.settle();
    }

    /// As the window does: draws again after whatever Core answered.
    fn settle(&self) {
        for _ in 0..6 {
            self.view.refresh(&self.controller.snapshot());
            pump_until_idle();
        }
    }

    fn root(&self) -> gtk::Widget {
        self.view.root.clone().upcast()
    }

    fn opened(&self) -> Vec<String> {
        let data = self.core.data();
        data.requests
            .iter()
            .filter(|(method, _)| method == "inbox.open")
            .map(|(_, params)| params["id"].as_str().unwrap_or_default().to_string())
            .collect()
    }

    /// The heading that folds the section of this title.
    fn fold(&self, title: &str) -> gtk::ToggleButton {
        all(&self.root(), &|w| w.widget_name() == "sy-section-toggle")
            .into_iter()
            .find(|toggle| {
                !all(toggle, &|w| {
                    w.downcast_ref::<gtk::Label>()
                        .is_some_and(|l| l.text() == title)
                })
                .is_empty()
            })
            .unwrap_or_else(|| panic!("no section {title}"))
            .downcast()
            .unwrap()
    }

    fn text_of(&self, name: &str) -> String {
        named(&self.root(), name)
            .downcast::<gtk::Label>()
            .unwrap()
            .text()
            .to_string()
    }

    fn close(self) {
        self.window.destroy();
        self.controller.stop();
    }
}

/// The app picks an item by itself on opening the inbox and after a dismissal: it is read, and
/// so marked seen, only once it has stayed there.
fn what_the_app_picks_is_read_only_after_a_moment() {
    let started = Instant::now();
    let screen = Screen::new(Default::default(), |_| {});
    let ids = screen.row_ids();
    assert_eq!(screen.selected(), ids[0]);
    screen.read();
    assert!(
        started.elapsed() >= std::time::Duration::from_millis(1_500),
        "not at once"
    );
    assert_eq!(screen.opened(), [ids[0].clone()]);

    // The neighbour of a dismissed item is selected; dismissing on opens nothing in between.
    screen.dismiss(&ids[0]);
    assert_eq!(screen.selected(), ids[1]);
    screen.dismiss(&ids[1]);
    assert_eq!(screen.selected(), ids[2]);
    screen.pass(1_700);
    assert_eq!(screen.opened(), [ids[0].clone(), ids[2].clone()]);

    // A click, or an arrow key, opens at once.
    let list = screen
        .row(&ids[4])
        .parent()
        .and_downcast::<gtk::ListBox>()
        .unwrap();
    list.select_row(Some(&screen.row(&ids[4])));
    pump_until_idle();
    assert_eq!(screen.opened().last(), Some(&ids[4]));

    // The one above, when the last one goes.
    let last = screen.row_ids().pop().unwrap();
    list.select_row(Some(&screen.row(&last)));
    pump_until_idle();
    let before = screen.row_ids();
    screen.dismiss(&last);
    assert_eq!(screen.selected(), before[before.len() - 2]);

    // Leaving the inbox before the moment is over reads nothing.
    let count = screen.opened().len();
    screen.window.set_child(gtk::Widget::NONE);
    screen.pass(1_700);
    assert_eq!(screen.opened().len(), count);
    screen.close();
}

fn long_content_comes_in_parts() {
    let text = format!(
        "{}\n|a|\n|-|\n{}\n```\n{}```\n\n{}",
        "- item\n".repeat(3_000),
        "|b|\n".repeat(3_000),
        "one line of code\n".repeat(20_000),
        "dense words ".repeat(90_000),
    );
    let started = Instant::now();
    let view = crate::markdown_view::view(&text);
    let window = gtk::Window::new();
    window.set_default_size(500, 600);
    let page = crate::util::scrolled(&view);
    window.set_child(Some(&page));
    window.present();
    pump_until("the first part", || page.vadjustment().upper() > 1000.0);
    assert!(started.elapsed().as_secs() < 8, "{:?}", started.elapsed());
    let root: gtk::Widget = view.clone().upcast();
    let count = |name: &str| all(&root, &|w| w.widget_name() == name).len();
    let more = || -> Vec<gtk::Button> {
        all(&root, &|w| w.widget_name() == "sy-md-more")
            .into_iter()
            .map(|w| w.downcast().unwrap())
            .collect()
    };
    let labels = |w: &gtk::Widget| all(w, &|w| w.is::<gtk::Label>()).len();
    let list = named(&root, "sy-md-list");
    // A marker and its words for each, and the button.
    assert!(labels(&list) <= 2 * 125 + 1, "{}", labels(&list));
    let first = more()
        .into_iter()
        .find(|b| b.is_ancestor(&list))
        .expect("more of the list");
    assert_eq!(first.label().unwrap(), "Show more (2875 left)");
    first.emit_clicked();
    assert_eq!(first.label().unwrap(), "Show more (2750 left)");
    assert!(labels(&list) > 2 * 125 + 1);
    // Every part that is left can be had.
    assert!(count("sy-md-more") >= 2, "the list and what follows it");
    for _ in 0..200 {
        match more().first() {
            Some(button) => button.emit_clicked(),
            None => break,
        }
    }
    assert!(more().is_empty());
    assert_eq!(count("sy-md-table"), 1);
    // Leaving it, with everything shown, does not freeze either.
    let leaving = Instant::now();
    window.set_child(gtk::Widget::NONE);
    window.destroy();
    drop((view, page, root));
    pump_until_idle();
    assert!(leaving.elapsed().as_secs() < 4, "{:?}", leaving.elapsed());
}

fn a_very_wide_table_shows_its_first_columns() {
    let text = format!(
        "|{}\n|{}\n{}",
        "c|".repeat(2_000),
        "-|".repeat(2_000),
        "|x|\n".repeat(20)
    );
    let started = Instant::now();
    let view = crate::markdown_view::view(&text);
    let window = gtk::Window::new();
    window.set_child(Some(&crate::util::scrolled(&view)));
    window.present();
    pump_until("the table", || view.is_mapped());
    pump_until_idle();
    assert!(started.elapsed().as_secs() < 4, "{:?}", started.elapsed());
    let root: gtk::Widget = view.upcast();
    let cells = all(&root, &|w| w.has_css_class("sy-cell")).len();
    assert!(cells <= 4_000, "{cells}");
    assert!(
        all(&root, &|w| w
            .downcast_ref::<gtk::Label>()
            .is_some_and(|l| l.text() == "+1940 columns"))
        .len()
            == 1
    );
    window.destroy();
}

fn an_item_that_is_asked_for_shows_although_a_filter_hides_it() {
    let filter = ViewState {
        inbox_source: Some("jira".into()),
        inbox_unseen_only: true,
        ..Default::default()
    };
    let screen = Screen::new(filter, |_| {});
    screen.read();
    screen.view.show_item("item-gh-240");
    screen.settle();
    assert_eq!(screen.selected(), "item-gh-240");
    assert!(screen.row_ids().contains(&"item-gh-240".to_string()));
    let all_sources = all(&screen.root(), &|w| {
        w.downcast_ref::<gtk::ToggleButton>()
            .is_some_and(|b| b.label().is_some_and(|l| l == "All"))
    });
    assert!(all_sources[0]
        .downcast_ref::<gtk::ToggleButton>()
        .unwrap()
        .is_active());
    screen.close();
}

pub(crate) fn the_inbox_page() {
    a_very_wide_table_shows_its_first_columns();
    an_item_that_is_asked_for_shows_although_a_filter_hides_it();
    long_content_comes_in_parts();
    what_the_app_picks_is_read_only_after_a_moment();
    // With "Unseen only", opening an item makes it seen: it stays, and no other one is opened for it.
    let filter = ViewState {
        inbox_unseen_only: true,
        ..Default::default()
    };
    let screen = Screen::new(filter, |_| {});
    screen.read();
    assert_eq!(screen.opened(), ["item-do-4710"]);
    assert_eq!(
        screen.text_of("sy-item-title"),
        "Add alarm for NAT gateway port exhaustion"
    );
    assert!(
        !all(&screen.root(), &|w| w.widget_name() == "sy-md-table").is_empty(),
        "the description is laid out"
    );
    screen.close();

    // The page keeps its place when the same item is drawn again, and a summary stays closed or open.
    let screen = Screen::new(Default::default(), |_| {});
    screen.read();
    let adjustment = screen.view.page_adjustment();
    pump_until("a page longer than the window", || {
        adjustment.upper() > adjustment.page_size() + 300.0
    });
    adjustment.set_value(250.0);
    screen
        .core
        .data()
        .inbox
        .iter_mut()
        .find(|i| i.id == "item-do-4710")
        .unwrap()
        .title = "Renamed while open".into();
    screen.controller.load_inbox();
    pump_until("the new title", || {
        screen.view.refresh(&screen.controller.snapshot());
        screen.text_of("sy-item-title") == "Renamed while open"
    });
    pump_until_idle();
    assert_eq!(adjustment.value(), 250.0);

    screen.view.show_for_screen("item-sl-1", 0.0);
    screen.settle();
    assert_eq!(adjustment.value(), 0.0);
    let toggle = screen.fold("Original conversation");
    assert!(!toggle.is_active(), "the conversation starts closed");
    toggle.set_active(true);
    screen.view.show_for_screen("item-gh-240", 0.0);
    screen.settle();
    screen.view.show_for_screen("item-sl-1", 0.0);
    screen.settle();
    let toggle = screen.fold("Original conversation");
    assert!(toggle.is_active(), "what was opened stays open");
    assert!(screen.fold("Context").is_active(), "the others start open");
    screen.close();

    // A wide table and a long line scroll by themselves; a 100 KB ticket is drawn without a wait.
    let long = format!(
        "```\n{}\n```\n\n|{}\n|{}\n|{}\n\n{}",
        "x".repeat(400),
        " AVeryLongColumnName |".repeat(8),
        " - |".repeat(8),
        " value |".repeat(8),
        "A paragraph with **bold**, `code` and [a link](https://x.test).\n\n".repeat(1_600),
    );
    assert!(long.len() > 100_000);
    let started = Instant::now();
    let window = gtk::Window::new();
    window.set_default_size(420, 600);
    let page = crate::util::scrolled(&crate::markdown_view::view(&long));
    window.set_child(Some(&page));
    window.present();
    pump_until("the long text to be laid out", || {
        page.vadjustment().upper() > 1000.0
    });
    eprintln!("LONGTIME {:?} for {} bytes", started.elapsed(), long.len());
    assert!(started.elapsed().as_secs() < 8, "{:?}", started.elapsed());
    let root: gtk::Widget = page.clone().upcast();
    assert!(page.hadjustment().upper() <= page.hadjustment().page_size());
    for name in ["sy-md-code", "sy-md-table"] {
        let block = named(&root, name);
        let scroll = all(&block, &|w| w.is::<gtk::ScrolledWindow>())
            .remove(0)
            .downcast::<gtk::ScrolledWindow>()
            .unwrap();
        let across = scroll.hadjustment();
        assert!(
            across.upper() > across.page_size(),
            "{name} scrolls sideways"
        );
        let down = scroll.vadjustment();
        assert!(down.upper() <= down.page_size(), "{name} hides no line");
    }
    // Two rows of a table are two rows high, however narrow its columns could be.
    let table = named(&root, "sy-md-table");
    assert!(table.height() < 160, "{}", table.height());
    window.destroy();
}
