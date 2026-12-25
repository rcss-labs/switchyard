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
    a_replaced_log_is_neither_given_nor_copied();
    chosen_matches_are_given_as_matches();
    a_refused_pattern_leaves_no_old_matches();
    names_are_written_out_an_empty_file_says_so_and_a_cut_copy_too();
    a_log_that_core_forgot_comes_back_as_it_was();
    a_new_tunnel_stays_until_core_answered();
    open_here_pressed_twice_opens_one_page();
    the_timeline_fits_and_asks_as_it_should();
    the_largest_timeline_never_holds_the_window();
    the_timeline();
    the_timeline_names_the_short_ones_on_demand();
    the_timeline_keeps_its_place();
    the_timeline_holds_still();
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

fn a_replaced_log_is_neither_given_nor_copied() {
    let page = Page::new(900, working);
    let terminal = running_terminal(&page);
    let (view, window) = reader(&page);
    let root: gtk::Widget = view.root.clone().upcast();
    view.open_path("/var/log/api.log", None);
    pump_until("the first lines", || shows(&root, "start"));
    let replace = || page._core.data().tools.as_mut().unwrap().generation += 1;
    let sent = |method: &str| page._core.last_params(method).unwrap()["generation"].clone();
    assert_eq!(sent("logs.lines"), 1);
    let id = page.id.clone();

    // More than is on screen, so Core is asked for it.
    view.select(1, 400);
    replace();
    view.give_to(&id);
    pump_until("why nothing was given", || {
        page.said()
            .iter()
            .any(|s| s == "The file was replaced. Nothing was given.")
    });
    assert_eq!(sent("logs.give"), 1);
    assert!(!terminal
        .text_format(vte::Format::Text)
        .is_some_and(|t| t.contains("lines.log")));
    pump_until("read anew", || {
        view.selection().is_none() && sent("logs.lines") == 2 && view.held() > 0
    });

    view.select(1, 400);
    replace();
    click(&root, "sy-log-copy");
    pump_until("why nothing was copied", || {
        page.said()
            .iter()
            .any(|s| s == "The file was replaced. Nothing was copied.")
    });
    // The refusal is followed by a read of the new file, which may have gone out already: the
    // copy's own question, for all that was chosen, is the one to look at.
    let copy = page
        ._core
        .data()
        .requests
        .iter()
        .rfind(|(method, params)| method == "logs.lines" && params["count"] == 400)
        .map(|(_, params)| params["generation"].clone());
    assert_eq!(copy, Some(2.into()));
    pump_until("read anew again", || {
        sent("logs.lines") == 3 && view.held() > 0
    });
    window.close();
}

fn toggle(root: &gtk::Widget, name: &str) -> gtk::ToggleButton {
    named(root, name).downcast().unwrap()
}

/// A log on screen with its first lines.
fn opened(edit: impl FnOnce(&mut FakeData)) -> (Page, Rc<LogReader>, gtk::Window) {
    let page = Page::new(900, |data| {
        working(data);
        edit(data);
    });
    let (view, window) = reader(&page);
    view.open_path("/var/log/api.log", None);
    let root: gtk::Widget = view.root.clone().upcast();
    pump_until("the first lines", || shows(&root, "start"));
    (page, view, window)
}

fn chosen_matches_are_given_as_matches() {
    let (page, view, window) = opened(|_| {});
    let _terminal = running_terminal(&page);
    let root: gtk::Widget = view.root.clone().upcast();
    let given = || page._core.data().tools.as_ref().unwrap().given.clone();
    toggle(&root, "sy-log-level:error").set_active(true);
    pump_until("the matches", || shows(&root, "request 300 failed"));
    view.select(2, 3);
    view.give_to(&page.id);
    pump_until("the matches given", || !given().is_empty());
    assert_eq!(given(), [[200, 300]]);
    click(&root, "sy-log-clear");
    pump_until("every line", || !shows(&root, "matches"));
    view.select(2, 3);
    view.give_to(&page.id);
    pump_until("the lines given", || given().len() == 2);
    assert_eq!(given()[1], [2, 3]);
    window.close();
}

fn a_refused_pattern_leaves_no_old_matches() {
    let (_page, view, window) = opened(|_| {});
    let root: gtk::Widget = view.root.clone().upcast();
    let words: gtk::SearchEntry = named(&root, "sy-log-words").downcast().unwrap();
    words.set_text("request");
    words.emit_activate();
    pump_until("the matches", || shows(&root, "matches"));
    named(&root, "sy-log-pattern")
        .downcast::<gtk::CheckButton>()
        .unwrap()
        .set_active(true);
    words.set_text("*x");
    words.emit_activate();
    pump_until("the field marked", || words.has_css_class("sy-bad"));
    pump_until("the old matches gone", || !shows(&root, "matches"));
    words.set_text("x");
    words.emit_activate();
    pump_until("the mark gone", || !words.has_css_class("sy-bad"));
    window.close();
}

fn names_are_written_out_an_empty_file_says_so_and_a_cut_copy_too() {
    let (page, view, window) = opened(|_| {});
    let root: gtk::Widget = view.root.clone().upcast();
    // Line 3 is longer than what is shown of it.
    view.select(3, 3);
    click(&root, "sy-log-copy");
    pump_until("that it was cut", || {
        page.said()
            .iter()
            .any(|s| s.starts_with("Copied the first part"))
    });
    view.open_path("/var/log/\u{202e}gol.log", None);
    pump_until("the name written out", || shows(&root, "\\u{202e}gol.log"));
    assert!(!shows(&root, "\u{202e}"));
    page._core.data().tools.as_mut().unwrap().lines = 0;
    view.open_path("/var/log/zero", None);
    pump_until("that it is empty", || {
        shows(&root, "/var/log/zero \u{b7} empty")
    });
    window.close();
}

fn a_log_that_core_forgot_comes_back_as_it_was() {
    let (page, view, window) = opened(|_| {});
    let root: gtk::Widget = view.root.clone().upcast();
    toggle(&root, "sy-log-level:error").set_active(true);
    pump_until("the matches", || shows(&root, "100\u{2009}000 matches"));
    view.scroll_to(500);
    view.select(502, 503);
    {
        let mut data = page._core.data();
        let tools = data.tools.as_mut().unwrap();
        tools.logs.clear();
        tools.filters.clear();
    }
    let opens = || {
        let called = page._core.methods_called();
        called.iter().filter(|m| *m == "logs.open").count()
    };
    pump_until("opened again", || opens() == 2);
    pump_until("as it was", || {
        shows(&root, "100\u{2009}000 matches")
            && view.top() == 500
            && view.selection() == Some((502, 503))
    });
    assert!(toggle(&root, "sy-log-level:error").is_active());
    let asked = page._core.last_params("logs.filter").unwrap();
    assert_eq!(asked["levels"], serde_json::json!(["error"]));
    window.close();
}

fn a_new_tunnel_stays_until_core_answered() {
    let page = Page::new(900, |data| {
        working(data);
        let mut other = data.hosts[0].clone();
        other.name = "gpu-box".into();
        other.status = switchyard_proto::HostStatus::Disconnected;
        data.hosts.push(other);
    });
    let card = TunnelsCard::new(page.ctx.clone(), page.answering.clone());
    let window = window(&card.root, 500);
    let root: gtk::Widget = card.root.clone().upcast();
    pump_until("the hosts", || {
        page.controller.snapshot().hosts.len() > 1 && page.controller.snapshot().tunnels.is_some()
    });
    card.refresh(&page.controller.snapshot());
    click(&root, "sy-tunnel-new");
    pump_until_idle();
    let find = |name: &str| {
        gtk::Window::list_toplevels()
            .iter()
            .flat_map(|top| all(top, &|w| w.widget_name() == name && w.is_mapped()))
            .next()
    };
    let field = |name: &str| find(name).unwrap().downcast::<gtk::Entry>().unwrap();
    let host: gtk::DropDown = find("sy-tunnel-host").unwrap().downcast().unwrap();
    let names = host.model().and_downcast::<gtk::StringList>().unwrap();
    let said: Vec<String> = (0..names.n_items())
        .filter_map(|i| names.string(i).map(Into::into))
        .collect();
    assert!(
        said.iter().any(|n| n == "gpu-box (not connected)"),
        "{said:?}"
    );
    let open: gtk::Button = find("sy-tunnel-open-it").unwrap().downcast().unwrap();
    let problem: gtk::Label = gtk::Window::list_toplevels()
        .iter()
        .flat_map(|top| all(top, &|w| w.widget_name() == "sy-tunnel-problem"))
        .next()
        .unwrap()
        .downcast()
        .unwrap();
    field("sy-tunnel-port").set_text("5432");
    field("sy-tunnel-other").set_text("-bad");
    open.emit_clicked();
    assert!(problem.text().contains("SSH host"));
    field("sy-tunnel-other").set_text("nowhere");
    open.emit_clicked();
    assert!(!open.is_sensitive(), "off while Core is asked");
    pump_until("why it did not open", || {
        problem.is_visible() && problem.text().contains("no such host")
    });
    assert!(open.is_sensitive());
    field("sy-tunnel-other").set_text("build-box");
    open.emit_clicked();
    pump_until("the dialog closed", || find("sy-tunnel-open-it").is_none());
    window.close();
}

fn open_here_pressed_twice_opens_one_page() {
    let page = Page::new(900, |data| {
        working(data);
        data.tools.as_mut().unwrap().tunnels["open"][1]["state"] = "open".into();
    });
    let card = TunnelsCard::new(page.ctx.clone(), page.answering.clone());
    let window = window(&card.root, 500);
    pump_until("the tunnels", || {
        page.controller.snapshot().tunnels.is_some()
    });
    card.open_here("build-box".into(), None, 3000);
    card.open_here("build-box".into(), None, 3000);
    pump_until("the page", || !card.browsed.borrow().is_empty());
    for _ in 0..20 {
        std::thread::sleep(std::time::Duration::from_millis(20));
        pump_until_idle();
    }
    assert_eq!(card.browsed.borrow().len(), 1);
    // Later it opens again.
    card.open_here("build-box".into(), None, 3000);
    pump_until("the page again", || card.browsed.borrow().len() == 2);
    window.close();
}

fn the_timeline_fits_and_asks_as_it_should() {
    let page = Page::new(900, sample_tools);
    let view = TimelineView::new(page.ctx.clone());
    let window = window(&view.root, 360);
    let root: gtk::Widget = view.root.clone().upcast();
    pump_until("connected", || page.controller.snapshot().is_connected());
    let gets = || {
        let called = page._core.methods_called();
        called.iter().filter(|m| *m == "timeline.get").count()
    };
    view.set_shown(true);
    pump_until("the sentence", || shows(&root, "Agents waited for you"));
    let inner = all(&root, &|w| w.widget_name() == "sy-timeline-page")[0].clone();
    let min = inner.measure(gtk::Orientation::Horizontal, -1).0;
    assert!(min <= 360, "{min} px at the least");
    let params = page._core.last_params("timeline.get").unwrap();
    let seconds = params["resolution_seconds"].as_u64().unwrap();
    assert!(seconds > 250, "one pixel of a narrow ruler: {seconds} s");
    assert_eq!(params["fit"], true);

    let mut away = page.controller.snapshot();
    let back = away.clone();
    away.connection = app_core::state::Connection::Connecting;
    view.refresh(&away);
    let before = gets();
    view.load();
    pump_until_idle();
    assert_eq!(gets(), before, "nothing is asked while Core is away");
    view.refresh(&back);
    pump_until("asked as soon as it is back", || gets() > before);

    let mut without = back.clone();
    without.capabilities.clear();
    view.refresh(&without);
    let before = gets();
    view.load();
    pump_until_idle();
    assert_eq!(gets(), before, "nor of a Core without it");
    window.close();
}

/// The longest the main loop was held in one go, over the next second and a half.
fn longest_hold(mut start: impl FnMut()) -> u128 {
    let context = gtk::glib::MainContext::default();
    let began = std::time::Instant::now();
    start();
    let mut longest = began.elapsed().as_millis();
    let mut quiet = std::time::Instant::now();
    while quiet.elapsed().as_millis() < 500 {
        let one = std::time::Instant::now();
        if context.iteration(false) {
            let took = one.elapsed().as_millis();
            longest = longest.max(took);
            if took > 1 {
                quiet = std::time::Instant::now();
            }
        } else {
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert!(began.elapsed().as_secs() < 90, "it never ends");
    }
    longest
}

/// The most the contract allows: 200 lanes of 2000 pieces, 500 marks in each.
fn the_largest_timeline_never_holds_the_window() {
    let page = Page::new(900, sample_tools);
    let view = TimelineView::new(page.ctx.clone());
    let window = window(&view.root, 1000);
    let root: gtk::Widget = view.root.clone().upcast();
    // A fitted answer of real size, and the most an older Core sends: the aim for both is
    // 300 ms in a debug build, and the second may take three times that.
    for (pieces, fit, limit) in [(110, true, 300), (2000, false, 900)] {
        let full = |shift| {
            let mut data = timeline_of(200, pieces, shift);
            data.fit = fit;
            let from = data.from;
            for lane in &mut data.lanes {
                lane.marks = (0..500)
                    .map(|i| switchyard_proto::timeline::LaneMark {
                        at: from + chrono::Duration::seconds(i * 170),
                        end: None,
                        kind: switchyard_proto::timeline::LaneMarkKind::Step,
                        text: None,
                        count: None,
                    })
                    .collect();
            }
            data
        };
        window.set_default_size(1000, 700);
        pump_until_idle();
        for (what, shift) in [("first", 0), ("a refresh", 30)] {
            let mut data = Some(full(shift));
            let longest = longest_hold(|| view.put(data.take().unwrap()));
            eprintln!("{pieces} pieces, {what}: held {longest} ms at the most");
            assert!(longest <= limit, "{longest} ms at {what}");
            assert_eq!(lanes_of(&root).len(), 200);
        }
        // Another width draws every lane again at once.
        let longest = longest_hold(|| window.set_default_size(820, 700));
        eprintln!("{pieces} pieces, resized: held {longest} ms at the most");
        assert!(longest <= limit, "{longest} ms at a resize");
    }
    window.close();
}

fn lanes_of(root: &gtk::Widget) -> Vec<gtk::Widget> {
    all(root, &|w| w.widget_name().starts_with("sy-timeline-lane:"))
}

fn press(widget: &gtk::Widget, key: gtk::gdk::Key) {
    let keys = widget
        .observe_controllers()
        .into_iter()
        .filter_map(|c| c.ok()?.downcast::<gtk::EventControllerKey>().ok())
        .next()
        .unwrap();
    keys.emit_by_name::<bool>(
        "key-pressed",
        &[
            &gtk::glib::translate::IntoGlib::into_glib(key),
            &0u32,
            &gtk::gdk::ModifierType::empty(),
        ],
    );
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
    assert!(shows(&root, "Reading\u{2026}"));
    view.set_shown(true);
    pump_until("the sentence", || {
        shows(&root, "Agents waited for you 48 min") && shows(&root, "Longest: 48 min (retry-api,")
    });
    pump_until_idle();
    assert!(shows(&root, "waited for you 48 min"));
    assert!(shows(&root, "did not wait"));
    let legend = named(&root, "sy-timeline-legend");
    for word in [
        "worked",
        "waited for you",
        "finished, idle",
        "at a limit",
        "in review",
    ] {
        assert!(shows(&legend, word), "{word} in the legend");
    }
    let lanes = lanes_of(&root);
    assert_eq!(lanes.len(), 2);
    assert_eq!(lanes[0].accessible_role(), gtk::AccessibleRole::Img);
    // A bar lies under its times.
    let axis = named(&root, "sy-timeline-axis");
    assert_eq!(lanes[0].width(), axis.width());
    // The keyboard goes through a bar and keeps what it says under the rows.
    let lane = lanes[0].clone();
    lane.grab_focus();
    press(&lane, gtk::gdk::Key::Right);
    let piece = named(&root, "sy-timeline-piece");
    assert!(piece.is_visible());
    assert!(shows(&piece, " to ") && shows(&piece, "): worked"));
    // Down goes to the next agent and up back; the words can be put away.
    press(&lane, gtk::gdk::Key::Down);
    pump_until_idle();
    assert!(lanes_of(&root)[1].has_focus());
    press(&lanes_of(&root)[1], gtk::gdk::Key::Up);
    pump_until_idle();
    assert!(lane.has_focus());
    click(&piece, "sy-timeline-close");
    assert!(!piece.is_visible());
    press(&lane, gtk::gdk::Key::Right);
    // Reading again keeps the rows that are there.
    named(&root, "sy-timeline-span:7 days")
        .downcast::<gtk::ToggleButton>()
        .unwrap()
        .emit_clicked();
    assert!(!piece.is_visible(), "another span, other pieces");
    pump_until_idle();
    assert_eq!(lanes_of(&root)[0], lane);

    // A reading nobody asked for does not move what the pointer is on.
    view.put(timeline_of(3, 4, 0));
    pump_until_idle();
    view.put_under_the_pointer(timeline_of(5, 4, 0));
    pump_until_idle();
    assert_eq!(lanes_of(&root).len(), 3);
    view.pointer_leaves();
    pump_until_idle();
    assert_eq!(lanes_of(&root).len(), 5);
    view.set_shown(false);
    window.close();
}

/// An answer of a fitting Core with one agent, its pieces given in hours of a day.
fn timeline_day(
    pieces: &[(u32, u32, &str)],
    more: serde_json::Value,
) -> app_core::timeline::Answer {
    use chrono::{Duration, TimeZone, Utc};
    let from = Utc.with_ymd_and_hms(2026, 12, 23, 0, 0, 0).unwrap();
    let at = |hour: u32| from + Duration::hours(hour.into());
    let pieces: Vec<serde_json::Value> = pieces
        .iter()
        .map(|&(a, b, kind)| serde_json::json!({"from": at(a), "to": at(b), "kind": kind}))
        .collect();
    let waited = if pieces.iter().any(|p| p["kind"] == "waited") {
        100
    } else {
        0
    };
    let mut value = serde_json::json!({"from": from, "to": at(24), "fit": true, "gaps": [],
        "lanes": [{"session_id": "s0", "name": "agent 0", "pieces": pieces, "marks": [],
            "worked_seconds": 100, "waited_seconds": waited, "your_turn_seconds": 100}],
        "at_once": [], "waited": {"seconds": 100, "added_seconds": 100}});
    for (key, more) in more.as_object().into_iter().flatten() {
        value[key] = more.clone();
    }
    app_core::timeline::read(value).unwrap()
}

/// The keyboard's row is seen, and the chosen piece stays chosen when the answer changes.
fn the_timeline_keeps_its_place() {
    let page = Page::new(900, sample_tools);
    let view = TimelineView::new(page.ctx.clone());
    let window = window(&view.root, 1000);
    let root: gtk::Widget = view.root.clone().upcast();
    view.put(timeline_day(
        &[(0, 6, "worked"), (6, 7, "waited"), (7, 24, "review")],
        serde_json::json!({}),
    ));
    pump_until_idle();
    let lane = lanes_of(&root)[0].clone();
    let row = lane.parent().unwrap();
    assert!(!row.has_css_class("sy-timeline-focused"));
    lane.grab_focus();
    pump_until_idle();
    assert!(row.has_css_class("sy-timeline-focused"));
    press(&lane, gtk::gdk::Key::Right);
    press(&lane, gtk::gdk::Key::Right);
    let piece = named(&root, "sy-timeline-piece");
    assert!(shows(&piece, "waited for you"));
    view.put(timeline_day(
        &[
            (0, 2, "worked"),
            (2, 4, "your_turn"),
            (4, 6, "failed"),
            (6, 7, "waited"),
            (7, 24, "review"),
        ],
        serde_json::json!({}),
    ));
    pump_until_idle();
    press(&lane, gtk::gdk::Key::Right);
    assert!(shows(&piece, "): in review"));
    // A reading writes the words under the rows again.
    assert!(shows(&piece, "(17 h)"));
    view.put(timeline_day(
        &[(0, 7, "worked"), (7, 20, "review")],
        serde_json::json!({}),
    ));
    pump_until_idle();
    assert!(shows(&piece, "(13 h)"), "the words are of the old answer");
    window.close();
}

/// Nothing moves under a drag or the pointer, and what a key lands on is told.
fn the_timeline_holds_still() {
    let page = Page::new(900, sample_tools);
    let view = TimelineView::new(page.ctx.clone());
    let window = window(&view.root, 1000);
    let root: gtk::Widget = view.root.clone().upcast();
    view.put(timeline_of(3, 4, 0));
    pump_until_idle();

    // A reading somebody asked for waits for the end of a drag too.
    view.drag_begins();
    view.put(timeline_of(5, 4, 0));
    pump_until_idle();
    assert_eq!(lanes_of(&root).len(), 3);
    view.drag_ends();
    pump_until_idle();
    assert_eq!(lanes_of(&root).len(), 5);

    // What was held for one span is not shown for another.
    view.put_under_the_pointer(timeline_of(2, 4, 0));
    named(&root, "sy-timeline-span:7 days")
        .downcast::<gtk::ToggleButton>()
        .unwrap()
        .emit_clicked();
    view.pointer_leaves();
    assert_eq!(lanes_of(&root).len(), 5);

    // A failed reading is said once the pointer is gone.
    view.fail_under_the_pointer("Core is away");
    pump_until_idle();
    assert!(!shows(&root, "Core is away"));
    view.pointer_leaves();
    assert!(shows(&root, "Core is away"));

    // Keys land on a piece across a break, and on a hole nothing was said about.
    view.put(timeline_day(
        &[(0, 2, "worked"), (20, 21, "review"), (22, 24, "failed")],
        serde_json::json!({"breaks": [{"from": "2026-12-23T01:00:00Z",
            "to": "2026-12-23T19:00:00Z"}]}),
    ));
    pump_until_idle();
    let lane = lanes_of(&root)[0].clone();
    lane.grab_focus();
    press(&lane, gtk::gdk::Key::Right);
    let piece = named(&root, "sy-timeline-piece");
    assert!(piece.is_visible() && shows(&piece, "): worked"));
    press(&lane, gtk::gdk::Key::Right);
    assert!(!piece.is_visible(), "no empty box");
    press(&lane, gtk::gdk::Key::Right);
    assert!(piece.is_visible() && shows(&piece, "): in review"));
    window.close();
}

/// Removed agents that ran for a moment are one line until they are asked for.
fn the_timeline_names_the_short_ones_on_demand() {
    let page = Page::new(900, sample_tools);
    let view = TimelineView::new(page.ctx.clone());
    let window = window(&view.root, 1000);
    let root: gtk::Widget = view.root.clone().upcast();
    let mut data = timeline_of(3, 4, 0);
    for lane in &mut data.lanes[1..] {
        lane.removed = true;
        lane.short = true;
    }
    view.put(data);
    pump_until_idle();
    assert_eq!(lanes_of(&root).len(), 1);
    assert!(shows(&root, "2 agents ran for under a minute."));
    click(&root, "sy-timeline-show");
    pump_until_idle();
    assert_eq!(lanes_of(&root).len(), 3);
    // One with nothing left on the axis is a row that says when it was, not a short one.
    view.put(timeline_day(
        &[(0, 1, "your_turn")],
        serde_json::json!({"from": "2026-12-23T02:00:00Z"}),
    ));
    pump_until_idle();
    assert_eq!(lanes_of(&root).len(), 1);
    assert!(shows(&root, "23 Dec "), "its date");
    assert!(!shows(&root, "did not wait"));
    assert!(!shows(&root, "ran for under a minute"));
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

fn timeline_of(lanes: usize, pieces: usize, shift: i64) -> app_core::timeline::Answer {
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
