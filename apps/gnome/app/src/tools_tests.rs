//! The timeline, the log reader and the tunnels in a real window against the fake Core, with a
//! made-up log of ten million lines. Called from the one test that owns GTK (`runterm::tests`).

use crate::log_reader::LogReader;
use crate::panel_tests::{all, named, running_terminal, Page};
use crate::runterm::tests::{pump_until, pump_until_idle};
use crate::timeline::TimelineView;
use crate::tunnels::TunnelsCard;
use adw::prelude::*;
use app_core::testing::{sample_tools, FakeData};
use std::rc::Rc;
use switchyard_proto::SessionState;
use vte::prelude::*;

fn window(child: &impl IsA<gtk::Widget>, width: i32) -> gtk::Window {
    let window = gtk::Window::new();
    window.set_default_size(width, 700);
    window.set_child(Some(child));
    window.present();
    pump_until_idle();
    window
}

fn entry(root: &gtk::Widget, name: &str) -> gtk::Entry {
    named(root, name).downcast().unwrap()
}

fn click(root: &gtk::Widget, name: &str) {
    named(root, name)
        .downcast::<gtk::Button>()
        .unwrap()
        .emit_clicked();
}

fn shows(root: &gtk::Widget, text: &str) -> bool {
    !all(root, &|w| {
        w.downcast_ref::<gtk::Label>()
            .is_some_and(|l| l.is_mapped() && l.text().contains(text))
    })
    .is_empty()
}

pub(crate) fn the_timeline_the_log_reader_and_the_tunnels() {
    the_log_reader();
    the_timeline();
    the_tunnels();
}

fn reader(page: &Page) -> (Rc<LogReader>, gtk::Window) {
    let view = LogReader::new(page.ctx.clone(), page.answering.clone());
    let window = window(&view.root, 1000);
    view.set_shown(true);
    let state = page.controller.clone();
    let weak = Rc::downgrade(&view);
    let refresh = gtk::glib::timeout_add_local(std::time::Duration::from_millis(20), move || {
        match weak.upgrade() {
            Some(view) => {
                view.refresh(&state.snapshot());
                gtk::glib::ControlFlow::Continue
            }
            None => gtk::glib::ControlFlow::Break,
        }
    });
    let _ = refresh;
    (view, window)
}

/// The first agent is working and asks nothing.
fn working(data: &mut FakeData) {
    sample_tools(data);
    data.sessions[0].state = SessionState::Running;
    data.sessions[0].waiting_reason = None;
    data.sessions[0].question = None;
}

fn the_log_reader() {
    let page = Page::new(900, working);
    let terminal = running_terminal(&page);
    let (view, window) = reader(&page);
    let root: gtk::Widget = view.root.clone().upcast();
    assert!(shows(&root, "No log is open"));

    view.open_path("/var/log/api.log", None);
    pump_until("the first lines", || shows(&root, "start"));
    assert!(shows(&root, "10\u{2009}000\u{2009}000 lines"));
    // Only what is around the screen is held, and only as many rows as fit exist.
    let rows = || {
        all(&root, &|w| {
            w.has_css_class("sy-reader-row") && w.is_mapped()
        })
        .len()
    };
    assert!((10..80).contains(&rows()), "{} rows", rows());
    assert!(view.held() <= 500, "{} held", view.held());
    // Markup is shown as it was written.
    assert!(shows(&root, "<b>start</b>"));

    // To the far end, as the scrollbar does it.
    let bar: gtk::Scrollbar = named(&root, "sy-log-bar").downcast().unwrap();
    let scale = bar.adjustment();
    scale.set_value(scale.upper() - scale.page_size());
    pump_until("the last line", || shows(&root, "request 10000000 failed"));
    assert!(view.held() <= 500);
    assert!(view.top() > 9_999_900);

    // Errors only.
    named(&root, "sy-log-level:error")
        .downcast::<gtk::ToggleButton>()
        .unwrap()
        .set_active(true);
    pump_until("the matches", || shows(&root, "100\u{2009}000 matches"));
    pump_until("the first match", || shows(&root, "request 100 failed"));
    // "Clear" ends the search, and every line is there again.
    click(&root, "sy-log-clear");
    pump_until("every line", || !shows(&root, "matches"));
    named(&root, "sy-log-level:error")
        .downcast::<gtk::ToggleButton>()
        .unwrap()
        .set_active(true);
    pump_until("the matches again", || {
        shows(&root, "100\u{2009}000 matches")
    });
    // Everything that matches, without a selection.
    let give: gtk::Button = named(&root, "sy-log-give").downcast().unwrap();
    assert_eq!(give.label().as_deref(), Some("Give to an agent"));

    // A half-typed line in the agent's terminal is left alone.
    terminal.feed_child(b"half a");
    let id = page.id.clone();
    pump_until("the line to be seen", || page.terminals.input_has_text(&id));
    view.give_to(&id);
    pump_until("why nothing was given", || {
        page.said().iter().any(|s| s.contains("input line"))
    });
    assert!(!page._core.methods_called().iter().any(|m| m == "logs.give"));
    terminal.feed_child(b"\x15");
    pump_until("the line to be cleared", || {
        !page.terminals.input_has_text(&id)
    });
    view.give_to(&id);
    pump_until("the path typed", || {
        page.said().iter().any(|s| s.contains("Press Return there"))
    });

    // A line number, and the keyboard from there.
    let jump = entry(&root, "sy-log-jump");
    jump.set_text("500");
    jump.emit_activate();
    pump_until("the place asked for", || view.top() == 500);
    pump_until("the chosen line", || shows(&root, "Line 50\u{2009}000"));

    // A time that cannot be read is said, and nothing moves.
    jump.set_text("noon");
    jump.emit_activate();
    pump_until_idle();
    assert_eq!(view.top(), 500);
    assert!(jump.has_css_class("sy-bad"));

    click(&root, "sy-log-close");
    pump_until("the log closed", || shows(&root, "No log is open"));
    window.close();
}

fn the_timeline() {
    let page = Page::new(900, sample_tools);
    let view = TimelineView::new(page.ctx.clone());
    let window = window(&view.root, 1000);
    let root: gtk::Widget = view.root.clone().upcast();
    assert!(!page
        ._core
        .methods_called()
        .iter()
        .any(|m| m == "timeline.get"));
    view.set_shown(true);
    pump_until("the sentence", || {
        shows(&root, "Agents waited for you") && shows(&root, "waited for you ")
    });
    assert!(shows(&root, "your turn 40 min"));
    assert!(shows(&root, "Finished, your turn"));
    let lanes = all(&root, &|w| w.widget_name().starts_with("sy-timeline-lane:"));
    assert!(!lanes.is_empty());
    // The keyboard goes through a lane and opens a piece.
    let lane = lanes[0].clone();
    lane.grab_focus();
    let keys = lane
        .observe_controllers()
        .into_iter()
        .filter_map(|c| c.ok()?.downcast::<gtk::EventControllerKey>().ok())
        .next()
        .unwrap();
    for key in [gtk::gdk::Key::Right, gtk::gdk::Key::Return] {
        keys.emit_by_name::<bool>(
            "key-pressed",
            &[
                &gtk::glib::translate::IntoGlib::into_glib(key),
                &0u32,
                &gtk::gdk::ModifierType::empty(),
            ],
        );
    }
    let piece = view.piece_popover().expect("a piece over the lane");
    assert!(!all(&piece, &|w| w
        .downcast_ref::<gtk::Label>()
        .is_some_and(|l| l.text().contains(" to ")))
    .is_empty());
    // Reading again keeps the rows that are there.
    named(&root, "sy-timeline-span:7 days")
        .downcast::<gtk::ToggleButton>()
        .unwrap()
        .emit_clicked();
    pump_until_idle();
    assert_eq!(
        all(&root, &|w| w.widget_name() == lane.widget_name())[0],
        lane
    );
    view.set_shown(false);
    window.close();
}

fn the_tunnels() {
    let page = Page::new(900, working);
    let terminal = running_terminal(&page);
    let card = TunnelsCard::new(page.ctx.clone(), page.answering.clone());
    let window = window(&card.root, 500);
    let root: gtk::Widget = card.root.clone().upcast();
    pump_until("the tunnels", || {
        page.controller.snapshot().tunnels.is_some()
    });
    card.refresh(&page.controller.snapshot());
    pump_until_idle();
    assert!(shows(&root, "127.0.0.1:15432"));
    // "Open here": a tunnel to a port of a host, and the browser once it answers.
    card.open_here("build-box".into(), Some("db.internal".into()), 5432);
    pump_until("the browser", || !card.browsed.borrow().is_empty());
    assert_eq!(card.browsed.borrow()[0], "http://127.0.0.1:15432/");

    let closes = all(&root, &|w| w.widget_name() == "sy-tunnel-close");
    assert!(!closes.is_empty());
    let count = closes.len();
    // A second answer of the same moves and replaces nothing.
    card.refresh(&page.controller.snapshot());
    assert_eq!(
        all(&root, &|w| w.widget_name() == "sy-tunnel-close"),
        closes
    );

    closes[0]
        .clone()
        .downcast::<gtk::Button>()
        .unwrap()
        .emit_clicked();
    pump_until("one tunnel fewer", || {
        card.refresh(&page.controller.snapshot());
        all(&root, &|w| w.widget_name() == "sy-tunnel-close").len() == count - 1
    });
    // "Tell an agent" leaves a half-typed line alone.
    let id = page.id.clone();
    terminal.feed_child(b"half a");
    pump_until("the line to be seen", || page.terminals.input_has_text(&id));
    let tell: gtk::MenuButton = all(&root, &|w| {
        w.widget_name() == "sy-tunnel-tell" && w.is_visible()
    })[0]
        .clone()
        .downcast()
        .unwrap();
    tell.popup();
    pump_until_idle();
    let list = tell.popover().expect("the agents");
    click(list.upcast_ref(), &format!("sy-tunnel-to:{id}"));
    pump_until("why nothing was typed", || {
        page.said().iter().any(|s| s.contains("input line"))
    });
    window.close();
}
