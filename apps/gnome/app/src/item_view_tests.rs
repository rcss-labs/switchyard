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

pub(crate) fn the_inbox_page() {
    // With "Unseen only", opening an item makes it seen: it stays, and no other one is opened for it.
    let filter = ViewState {
        inbox_unseen_only: true,
        ..Default::default()
    };
    let screen = Screen::new(filter, |_| {});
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
