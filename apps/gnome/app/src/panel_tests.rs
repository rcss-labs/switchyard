//! The agent page with its panels, in a real window with a real terminal against the fake Core.
//! Called from the one test that owns GTK (`runterm::tests`).

use crate::agent::AgentView;
use crate::runterm::tests::{pump_until, pump_until_idle, rig_with_agent};
use crate::terminal::Terminals;
use adw::prelude::*;
use app_core::panel::Panel;
use app_core::testing::FakeData;
use gtk::{gdk, glib};
use std::rc::Rc;
use switchyard_proto::{SessionState, TerminalStatus, WaitingReason};
use vte::prelude::*;

/// Every widget under `root` that `wanted` says yes to, hidden ones included.
pub(crate) fn all(root: &gtk::Widget, wanted: &dyn Fn(&gtk::Widget) -> bool) -> Vec<gtk::Widget> {
    let mut found = vec![];
    let mut child = root.first_child();
    while let Some(widget) = child {
        if wanted(&widget) {
            found.push(widget.clone());
        }
        found.extend(all(&widget, wanted));
        child = widget.next_sibling();
    }
    found
}

pub(crate) fn named(root: &gtk::Widget, name: &str) -> gtk::Widget {
    all(root, &|w| w.widget_name() == name)
        .into_iter()
        .next()
        .unwrap_or_else(|| panic!("no widget named {name}"))
}

fn buttons(root: &gtk::Widget, label: &str) -> usize {
    all(root, &|w| {
        w.downcast_ref::<gtk::Button>()
            .is_some_and(|b| b.label().as_deref() == Some(label))
    })
    .len()
}

pub(crate) struct Page {
    pub(crate) _core: app_core::testing::FakeCore,
    pub(crate) controller: app_core::controller::Controller,
    pub(crate) view: Rc<AgentView>,
    pub(crate) terminals: Rc<Terminals>,
    pub(crate) window: gtk::Window,
    pub(crate) ctx: Rc<crate::ctx::Ctx>,
    pub(crate) answering: Rc<crate::answering::Answering>,
    pub(crate) id: String,
    _dir: tempfile::TempDir,
}

impl Page {
    pub(crate) fn new(width: i32, edit: impl FnOnce(&mut FakeData)) -> Page {
        let dir = tempfile::tempdir().unwrap();
        let (core, controller, ctx, id) = rig_with_agent(dir.path(), edit);
        let terminals = Terminals::new(ctx.clone());
        let answering = crate::answering::Answering::new(ctx.clone(), terminals.clone());
        let view = AgentView::new(ctx.clone(), answering.clone());
        // A window that holds dialogs, as the app's does.
        let window = adw::Window::new();
        window.set_default_size(width, 700);
        window.set_content(Some(&view.root));
        let window: gtk::Window = window.upcast();
        window.present();
        controller.set_on_screen(Some(id.clone()));
        view.select(&id, None, &controller.snapshot());
        pump_until("the page to be on screen", || view.root.is_mapped());
        pump_until_idle();
        Page {
            _core: core,
            controller,
            view,
            terminals,
            window,
            ctx,
            answering,
            id,
            _dir: dir,
        }
    }

    /// The toasts so far.
    pub(crate) fn said(&self) -> Vec<String> {
        self.ctx.said.borrow().clone()
    }

    pub(crate) fn root(&self) -> gtk::Widget {
        self.view.root.clone().upcast()
    }

    fn show(&self, panel: Option<Panel>) {
        self.view
            .select(&self.id, panel, &self.controller.snapshot());
        pump_until_idle();
    }

    pub(crate) fn click(&self, name: &str) {
        named(&self.root(), name)
            .downcast::<gtk::Button>()
            .expect("a button")
            .emit_clicked();
        pump_until_idle();
    }

    pub(crate) fn card(&self) -> gtk::Widget {
        named(&self.root(), "sy-panel")
    }

    /// Left edge, top, width and height of `widget` in the page.
    pub(crate) fn bounds(&self, widget: &impl IsA<gtk::Widget>) -> (i32, i32, i32, i32) {
        let r = widget.compute_bounds(&self.view.root).expect("in the page");
        (
            r.x().round() as i32,
            r.y().round() as i32,
            r.width().round() as i32,
            r.height().round() as i32,
        )
    }

    pub(crate) fn focus_is_in(&self, widget: &impl IsA<gtk::Widget>) -> bool {
        gtk::prelude::GtkWindowExt::focus(&self.window)
            .is_some_and(|f| &f == widget.upcast_ref() || f.is_ancestor(widget))
    }

    pub(crate) fn close(self) {
        self.window.destroy();
        self.controller.stop();
    }
}

pub(crate) fn running_terminal(page: &Page) -> vte::Terminal {
    page.terminals
        .run_for_test(&page.id, vec!["sleep".into(), "60".into()]);
    pump_until("the terminal to be shown", || {
        all(&page.root(), &|w| w.is::<vte::Terminal>() && w.is_mapped()).len() == 1
    });
    pump_until_idle();
    all(&page.root(), &|w| w.is::<vte::Terminal>())[0]
        .clone()
        .downcast()
        .unwrap()
}

fn press_escape(card: &gtk::Widget, modifiers: gdk::ModifierType) -> bool {
    let controllers = card.observe_controllers();
    let keys = (0..controllers.n_items())
        .filter_map(|i| controllers.item(i))
        .find_map(|c| c.downcast::<gtk::EventControllerKey>().ok())
        .expect("the panel listens for Escape");
    keys.emit_by_name::<bool>(
        "key-pressed",
        &[
            &glib::translate::IntoGlib::into_glib(gdk::Key::Escape),
            &0u32,
            &modifiers,
        ],
    )
}

pub(crate) fn a_panel_lies_over_the_terminal_which_never_changes_size() {
    // With an agent that has a pull request and a Core with every instrument, so the strip has
    // every icon.
    let page = Page::new(1200, |data| {
        app_core::testing::enable_insight(data);
        app_core::testing::enable_servers(data);
        data.sessions[0].pr_url = Some("https://github.com/acme/shop-api/pull/415".into());
        data.pulls = Some(app_core::testing::FakePulls::default());
    });
    let terminal = running_terminal(&page);
    let size = || {
        (
            terminal.column_count(),
            terminal.row_count(),
            page.bounds(&terminal),
        )
    };
    let before = size();
    assert!(before.0 > 80, "a wide terminal: {before:?}");

    for panel in Panel::ALL.into_iter().chain([Panel::Diff, Panel::Brief]) {
        page.show(Some(panel));
        assert!(terminal.is_mapped(), "{panel:?}: the terminal stays");
        assert_eq!(size(), before, "{panel:?}: the terminal keeps its size");
        let card = page.card();
        assert!(card.is_mapped(), "{panel:?} is open");
        let area = page.bounds(&page.terminals.root);
        let (x, _, width, height) = page.bounds(&card);
        assert_eq!(width, panel.width(area.2), "{panel:?}: width");
        assert_eq!(x + width, area.0 + area.2, "{panel:?}: at the right");
        assert_eq!(height, area.3, "{panel:?}: as high as the terminal area");
        let strip = page.bounds(&named(&page.root(), "sy-panel-strip"));
        assert!(strip.0 >= area.0 + area.2, "{panel:?}: beside the strip");
    }
    page.show(None);
    assert!(!page.card().is_mapped());
    assert_eq!(size(), before);

    // The strip: one button for each panel, named for the pointer and marked while open.
    terminal.grab_focus();
    let marked = |wanted: Option<Panel>| {
        for panel in Panel::ALL {
            let button = named(&page.root(), &format!("sy-panel-{}", panel.name()))
                .downcast::<gtk::ToggleButton>()
                .expect("a toggle button");
            assert_eq!(button.tooltip_text().as_deref(), Some(panel.title()));
            assert_eq!(button.is_active(), wanted == Some(panel), "{panel:?}");
        }
    };
    marked(None);
    page.click("sy-panel-info");
    marked(Some(Panel::Info));
    assert!(page.card().is_mapped());
    assert!(page.focus_is_in(&terminal), "opening takes no keyboard");
    page.click("sy-panel-diff");
    marked(Some(Panel::Diff));
    page.click("sy-panel-diff");
    marked(None);
    assert!(!page.card().is_mapped(), "the same icon closes it");
    page.click("sy-panel-brief");
    page.click("sy-panel-close");
    marked(None);
    assert!(!page.card().is_mapped(), "the close button closes it");
    assert!(page.focus_is_in(&terminal));
    assert_eq!(size(), before);

    // Escape is heard by the panel only: the terminal is not inside it, so there it is the agent's.
    page.show(Some(Panel::Info));
    let card = page.card();
    assert!(!terminal.is_ancestor(&card));
    assert!(card.grab_focus(), "the panel takes the keyboard");
    // A terminal whose program starts again does not take the keyboard out of the panel.
    let again = running_terminal(&page);
    assert!(page.focus_is_in(&card), "the keyboard stays in the panel");
    assert!(!press_escape(&card, gdk::ModifierType::SHIFT_MASK));
    assert!(card.is_mapped());
    assert!(press_escape(&card, gdk::ModifierType::empty()));
    pump_until_idle();
    assert!(!card.is_mapped(), "Escape closes it");
    marked(None);
    assert!(page.focus_is_in(&again), "typing goes to the agent again");

    // Choosing an agent (or a notification) ends at the terminal.
    page.show(Some(Panel::Rules));
    page.show(None);
    assert!(!page.card().is_mapped());
    page.show(Some(Panel::Rules));
    let other = page
        .controller
        .snapshot()
        .agents
        .keys()
        .find(|id| **id != page.id)
        .cloned()
        .expect("a second agent");
    page.view.select(&other, None, &page.controller.snapshot());
    pump_until_idle();
    assert!(
        !page.card().is_mapped(),
        "another agent starts at its terminal"
    );

    // A narrow window: the panel is never wider than the terminal area.
    page.show(None);
    page.window.set_default_size(420, 700);
    pump_until("the window to be narrow", || page.view.root.width() <= 420);
    for panel in Panel::ALL {
        page.show(Some(panel));
        let area = page.bounds(&page.terminals.root);
        let (x, _, width, _) = page.bounds(&page.card());
        assert!(area.2 < 440, "narrow: {area:?}");
        assert_eq!(
            (x, width),
            (area.0, area.2),
            "{panel:?}: all of it, no more"
        );
    }
    page.close();
}

pub(crate) fn the_agent_page_without_a_tab_row() {
    let page = Page::new(1200, |data| {
        app_core::testing::enable_engine_switch(data);
        let s = &mut data.sessions[0];
        s.state = SessionState::WaitingOnMe;
        s.waiting_reason = Some(WaitingReason::Question);
        s.terminal = TerminalStatus::None;
        s.branch = Some("DO-1-a-branch".into());
        s.source_item_id = None;
    });
    let root = page.root();
    assert!(all(&root, &|w| w.is::<gtk::StackSwitcher>()).is_empty());
    assert!(named(&root, "sy-engine-bar").is_mapped(), "the engines");
    assert_eq!(buttons(&root, "Open terminal"), 0, "the terminal is there");

    // Branch and ticket link are at the top of Info.
    page.show(Some(Panel::Info));
    let card = page.card();
    let rows: Vec<String> = all(&card, &|w| w.is::<adw::ActionRow>())
        .into_iter()
        .map(|w| w.downcast::<adw::ActionRow>().unwrap().title().to_string())
        .collect();
    assert_eq!(rows[..2], ["Branch", "Source"], "{rows:?}");
    assert_eq!(buttons(&card, "Link to ticket..."), 1);

    // A card on the terminal area (Start) moves beside the panel, so it can still be pressed.
    let status = all(&page.terminals.root.clone().upcast(), &|w| {
        w.is::<adw::StatusPage>() && w.is_mapped()
    });
    assert_eq!(status.len(), 1, "no terminal yet");
    let area = page.terminals.root.width();
    assert_eq!(status[0].margin_end(), Panel::Info.card_inset(area));
    assert!(status[0].margin_end() > 0);
    page.show(None);
    assert_eq!(status[0].margin_end(), 0);
    page.close();
}

fn labels(root: &gtk::Widget) -> Vec<String> {
    all(root, &|w| w.is::<gtk::Label>() && w.is_mapped())
        .into_iter()
        .map(|w| w.downcast::<gtk::Label>().unwrap().text().to_string())
        .collect()
}

fn says(root: &gtk::Widget, text: &str) -> bool {
    labels(root).iter().any(|l| l == text)
}

/// The boxes of the diagram that are on screen.
fn worker_boxes(page: &Page) -> usize {
    all(&page.root(), &|w| {
        w.widget_name().starts_with("sy-worker-") && w.is_mapped()
    })
    .len()
}

fn pump_for(duration: std::time::Duration) {
    let end = std::time::Instant::now() + duration;
    while std::time::Instant::now() < end {
        pump_until_idle();
    }
}

pub(crate) fn the_workers_panel() {
    use std::time::{Duration, Instant};
    let page = Page::new(1200, |_| {});
    page.view.set_workers_interval(Duration::from_millis(100));
    let terminal = running_terminal(&page);
    let size = || {
        (
            terminal.column_count(),
            terminal.row_count(),
            page.bounds(&terminal),
        )
    };
    let before = size();
    let asked = || {
        page._core
            .methods_called()
            .iter()
            .filter(|m| *m == "sessions.workers")
            .count()
    };
    pump_for(Duration::from_millis(300));
    assert_eq!(asked(), 0, "Core is not asked while the panel is closed");

    page.click("sy-panel-workers");
    pump_until("the diagram", || worker_boxes(&page) == 5);
    assert_eq!(size(), before, "the terminal keeps its size");
    let area = page.bounds(&page.terminals.root);
    assert_eq!(page.bounds(&page.card()).2, 720.min(area.2));
    let root = page.root();
    assert!(says(&root, "Main agent") && says(&root, "Check pictures"));
    let main = named(&root, "sy-worker-main");
    assert_eq!(main.tooltip_text().as_deref(), Some("Main agent"));
    let (top, child) = (
        page.bounds(&main),
        page.bounds(&named(&root, "sy-worker-a1")),
    );
    assert_eq!((top.2, top.3), (208, 66), "at its own size");
    assert!(child.1 >= top.1 + top.3, "the main agent is on top");

    // The same answer again draws nothing again.
    let (drawn, questions) = (page.view.workers_redraws(), asked());
    pump_until("Core to be asked again", || asked() >= questions + 3);
    assert_eq!(page.view.workers_redraws(), drawn);

    // A changed one does. Once the owner has zoomed, the box that was there stays where it was.
    page.click("sy-workers-zoom-out");
    let held = page.bounds(&main);
    assert!(held.2 < top.2, "zoomed out");
    {
        let mut data = page._core.data();
        let workers = &mut data.workers.get_mut(&page.id).unwrap().workers;
        let mut one = workers[1].clone();
        one.id = "new".into();
        one.title = "A new one".into();
        workers.push(one);
    }
    pump_until("the new box", || worker_boxes(&page) == 6);
    assert_eq!(page.view.workers_redraws(), drawn + 1);
    assert_eq!(page.bounds(&main), held);

    // A click shows the task and the steps; Escape closes those first.
    page._core
        .data()
        .workers
        .get_mut(&page.id)
        .unwrap()
        .workers
        .iter_mut()
        .find(|w| w.id == "a1")
        .unwrap()
        .title = format!("Side panel{}", " and all that goes with it".repeat(9));
    pump_until("the longer title", || {
        page.view.workers_redraws() > drawn + 1
    });
    page.click("sy-worker-a1");
    pump_until("the details", || says(&page.root(), "Latest steps"));
    assert!(says(&page.root(), "Read the plan"));
    assert_eq!(size(), before);

    // What is read stays where it is while the worker goes on: the scroll position, the selection
    // and the focus.
    let scroller = || {
        named(&page.root(), "sy-workers-details-scroll")
            .downcast::<gtk::ScrolledWindow>()
            .expect("a scrolled window")
    };
    let read = scroller();
    let task = all(read.upcast_ref(), &|w| {
        w.downcast_ref::<gtk::Label>()
            .is_some_and(|l| l.text().starts_with("Side panel"))
    })
    .remove(0)
    .downcast::<gtk::Label>()
    .unwrap();
    assert!(task.grab_focus());
    task.select_region(0, 4);
    pump_until_idle();
    let position = read.vadjustment();
    assert!(
        position.upper() - position.page_size() >= 40.0,
        "there is something to scroll"
    );
    position.set_value(40.0);
    pump_until_idle();
    page._core
        .data()
        .workers
        .get_mut(&page.id)
        .unwrap()
        .workers
        .iter_mut()
        .find(|w| w.id == "a1")
        .unwrap()
        .activity = Some("Writing the report".into());
    pump_until("the new step", || {
        labels(scroller().upcast_ref())
            .iter()
            .any(|l| l == "Writing the report")
    });
    pump_until_idle();
    assert_eq!(scroller(), read, "the same scrolled window");
    assert_eq!(read.vadjustment().value(), 40.0);
    assert_eq!(task.selection_bounds(), Some((0, 4)));
    assert!(task.has_focus());
    assert!(!labels(read.upcast_ref())
        .iter()
        .any(|l| l == "Editing a file"));
    assert!(press_escape(&page.card(), gdk::ModifierType::empty()));
    pump_until_idle();
    assert!(!says(&page.root(), "Latest steps"));
    assert!(page.card().is_mapped(), "the panel stays");

    // Filled, it covers the whole terminal area, and the terminal keeps its size.
    page.click("sy-panel-fill");
    assert_eq!(page.bounds(&page.card()).2, area.2);
    assert_eq!(size(), before);
    page.click("sy-panel-fill");
    assert_eq!(page.bounds(&page.card()).2, 720.min(area.2));
    page.click("sy-panel-info");
    assert!(!named(&page.root(), "sy-panel-fill").is_visible());

    // Closed, nothing is asked.
    page.click("sy-panel-workers");
    page.click("sy-panel-workers");
    assert!(!page.card().is_mapped());
    pump_until_idle();
    let questions = asked();
    pump_for(Duration::from_millis(500));
    assert_eq!(asked(), questions);

    let open = |id: &str| {
        page.view
            .select(id, Some(Panel::Workers), &page.controller.snapshot());
        pump_until_idle();
    };
    open("ag-scratch");
    pump_until("the agent alone", || {
        says(&page.root(), "No subagents or background work yet.")
    });
    assert_eq!(worker_boxes(&page), 1);
    open("ag-done");
    pump_until("the sentence about the logs", || {
        says(&page.root(), "Switchyard cannot show the workers of this agent: its logs are missing or in a format it does not know.")
    });
    assert_eq!(worker_boxes(&page), 0);

    // A thousand: folded, quick to appear, and quick to move about.
    let started = Instant::now();
    open("ag-flaky");
    pump_until("the thousand", || worker_boxes(&page) > 5);
    assert!(
        started.elapsed() < Duration::from_secs(60),
        "{:?}",
        started.elapsed()
    );
    assert!(worker_boxes(&page) <= 30);
    let main = named(&page.root(), "sy-worker-main");
    let button = |name: &str| {
        named(&page.root(), name)
            .downcast::<gtk::Button>()
            .expect("a button")
    };
    let (zoom_in, zoom_out) = (button("sy-workers-zoom-in"), button("sy-workers-zoom-out"));
    let context = gtk::glib::MainContext::default();
    let started = Instant::now();
    for step in 0..40 {
        let wide = page.bounds(&main).2;
        if step % 2 == 0 { &zoom_in } else { &zoom_out }.emit_clicked();
        // Until the picture has been laid out anew.
        while page.bounds(&main).2 == wide && started.elapsed() < Duration::from_secs(60) {
            context.iteration(false);
        }
    }
    println!(
        "40 zoom steps over a thousand workers: {:?}",
        started.elapsed()
    );
    assert!(
        started.elapsed() < Duration::from_secs(60),
        "{:?}",
        started.elapsed()
    );
    page.click("sy-workers-fit");
    page.close();

    let old = Page::new(1200, |data| data.workers_supported = false);
    old.view.set_workers_interval(Duration::from_millis(100));
    old.show(Some(Panel::Workers));
    pump_until("the sentence about Core", || {
        says(
            &old.root(),
            "This version of Core does not report workers. Update Switchyard to see them.",
        )
    });
    pump_for(Duration::from_millis(500));
    let asked = old
        ._core
        .methods_called()
        .iter()
        .filter(|m| *m == "sessions.workers")
        .count();
    assert_eq!(asked, 1, "and it does not ask again");
    old.close();
}
