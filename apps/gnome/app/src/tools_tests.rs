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
    a_small_log_shows_its_lines_and_two_stay_open();
    a_timeline_of_many_lanes_is_drawn_quickly();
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
    pump_until("the address of a port without a page", || {
        page.said()
            .iter()
            .any(|s| s.contains("reachable at 127.0.0.1:15432."))
    });
    assert!(card.browsed.borrow().is_empty(), "a database has no page");
    // A lost tunnel is opened again with one call: nothing is closed before it.
    card.refresh(&page.controller.snapshot());
    let again: gtk::Button = all(&root, &|w| {
        w.widget_name() == "sy-tunnel-again" && w.is_visible() && w.is_mapped()
    })[0]
        .clone()
        .downcast()
        .unwrap();
    let before = page._core.methods_called().len();
    again.emit_clicked();
    pump_until("the tunnel asked for again", || {
        page._core.methods_called()[before..]
            .iter()
            .any(|m| m == "tunnels.open")
    });
    assert!(!page._core.methods_called()[before..]
        .iter()
        .any(|m| m == "tunnels.close"));
    // This computer is no host to tunnel through.
    click(&root, "sy-tunnel-new");
    pump_until_idle();
    // The dialog of a plain window is a window of its own.
    let host: gtk::DropDown = gtk::Window::list_toplevels()
        .iter()
        .flat_map(|top| all(top, &|w| w.widget_name() == "sy-tunnel-host"))
        .next()
        .expect("the dialog")
        .downcast()
        .unwrap();
    let names = host.model().and_downcast::<gtk::StringList>().unwrap();
    assert!((0..names.n_items()).all(|i| names.string(i).as_deref() != Some("local")));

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

fn a_small_log_shows_its_lines_and_two_stay_open() {
    let page = Page::new(900, |data| {
        working(data);
        data.tools.as_mut().unwrap().lines = 7;
    });
    let (view, window) = reader(&page);
    let root: gtk::Widget = view.root.clone().upcast();
    view.open_path("/var/log/small.log", None);
    pump_until("all seven lines", || {
        shows(&root, "request 4 served") && shows(&root, "request 7 served")
    });
    view.open_path("/var/log/other.log", None);
    pump_until("the second log", || shows(&root, "/var/log/other.log"));
    let chooser: gtk::DropDown = named(&root, "sy-log-chooser").downcast().unwrap();
    assert_eq!(chooser.model().unwrap().n_items(), 2);
    chooser.set_selected(0);
    pump_until("the first log again", || shows(&root, "/var/log/small.log"));
    window.close();
}

fn timeline_of(lanes: usize, pieces: usize, shift: i64) -> switchyard_proto::timeline::Timeline {
    use chrono::{Duration, TimeZone, Utc};
    let from = Utc.with_ymd_and_hms(2026, 12, 23, 0, 0, 0).unwrap() + Duration::seconds(shift);
    let at = |i: usize| from + Duration::seconds((i * 86_400 / pieces) as i64);
    let lanes: Vec<serde_json::Value> = (0..lanes)
        .map(|lane| {
            let pieces: Vec<serde_json::Value> = (0..pieces)
                .map(|i| {
                    let kind = ["worked", "waited", "your_turn"][i % 3];
                    serde_json::json!({"from": at(i), "to": at(i + 1), "kind": kind})
                })
                .collect();
            serde_json::json!({"session_id": format!("s{lane}"), "name": format!("agent {lane}"),
                "pieces": pieces, "marks": [], "worked_seconds": 100, "waited_seconds": 100,
                "your_turn_seconds": 100})
        })
        .collect();
    app_core::timeline::read(
        serde_json::json!({"from": from, "to": from + Duration::days(1),
        "gaps": [], "lanes": lanes, "at_once": [],
        "waited": {"seconds": 100, "added_seconds": 100}}),
    )
    .unwrap()
}

fn a_timeline_of_many_lanes_is_drawn_quickly() {
    let page = Page::new(900, sample_tools);
    let view = TimelineView::new(page.ctx.clone());
    let window = window(&view.root, 1000);
    let root: gtk::Widget = view.root.clone().upcast();
    let context = gtk::glib::MainContext::default();
    for (lanes, pieces, limit) in [(60, 150, 200), (200, 600, 1000)] {
        view.put(timeline_of(lanes, pieces, 0));
        pump_until_idle();
        // What a refresh costs: the span moved on by half a minute.
        let data = timeline_of(lanes, pieces, 30);
        let started = std::time::Instant::now();
        view.put(data);
        while context.iteration(false) {}
        let took = started.elapsed().as_millis();
        eprintln!("timeline of {lanes} lanes of {pieces} pieces: {took} ms");
        // The aim is `limit` (measured 73 ms and 882 ms in a debug build); three times that fails, so
        // that a busy computer does not.
        assert!(took < 3 * limit, "{took} ms for {lanes} lanes");
        let canvases = all(&root, &|w| w.widget_name().starts_with("sy-timeline-lane:"));
        assert_eq!(canvases.len(), lanes);
        assert!(canvases[0].first_child().is_none(), "one widget a lane");
    }
    window.close();
}
