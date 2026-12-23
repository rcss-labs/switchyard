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
fn all(root: &gtk::Widget, wanted: &dyn Fn(&gtk::Widget) -> bool) -> Vec<gtk::Widget> {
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

fn named(root: &gtk::Widget, name: &str) -> gtk::Widget {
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

struct Page {
    _core: app_core::testing::FakeCore,
    controller: app_core::controller::Controller,
    view: Rc<AgentView>,
    terminals: Rc<Terminals>,
    window: gtk::Window,
    id: String,
    _dir: tempfile::TempDir,
}

impl Page {
    fn new(width: i32, edit: impl FnOnce(&mut FakeData)) -> Page {
        let dir = tempfile::tempdir().unwrap();
        let (core, controller, ctx, id) = rig_with_agent(dir.path(), edit);
        let terminals = Terminals::new(ctx.clone());
        let view = AgentView::new(ctx, terminals.clone());
        let window = gtk::Window::new();
        window.set_default_size(width, 700);
        window.set_child(Some(&view.root));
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
            id,
            _dir: dir,
        }
    }

    fn root(&self) -> gtk::Widget {
        self.view.root.clone().upcast()
    }

    fn show(&self, panel: Option<Panel>) {
        self.view
            .select(&self.id, panel, &self.controller.snapshot());
        pump_until_idle();
    }

    fn click(&self, name: &str) {
        named(&self.root(), name)
            .downcast::<gtk::Button>()
            .expect("a button")
            .emit_clicked();
        pump_until_idle();
    }

    fn card(&self) -> gtk::Widget {
        named(&self.root(), "sy-panel")
    }

    /// Left edge, top, width and height of `widget` in the page.
    fn bounds(&self, widget: &impl IsA<gtk::Widget>) -> (i32, i32, i32, i32) {
        let r = widget.compute_bounds(&self.view.root).expect("in the page");
        (
            r.x().round() as i32,
            r.y().round() as i32,
            r.width().round() as i32,
            r.height().round() as i32,
        )
    }

    fn focus_is_in(&self, widget: &impl IsA<gtk::Widget>) -> bool {
        gtk::prelude::GtkWindowExt::focus(&self.window)
            .is_some_and(|f| &f == widget.upcast_ref() || f.is_ancestor(widget))
    }

    fn close(self) {
        self.window.destroy();
        self.controller.stop();
    }
}

fn running_terminal(page: &Page) -> vte::Terminal {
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
    let page = Page::new(1200, |_| {});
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
        let s = &mut data.sessions[0];
        s.state = SessionState::WaitingOnMe;
        s.waiting_reason = Some(WaitingReason::Question);
        s.terminal = TerminalStatus::None;
        s.branch = Some("DO-1-a-branch".into());
        s.source_item_id = None;
    });
    let root = page.root();
    assert!(all(&root, &|w| w.is::<gtk::StackSwitcher>()).is_empty());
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
