//! The sidebar by project, with pins and colours, against the fake Core. Called from the one test
//! that owns GTK (`runterm::tests`).

use crate::panel_tests::{all, named};
use crate::runterm::tests::{pump_until, pump_until_idle, rig_with_agent};
use crate::sidebar::Sidebar;
use adw::prelude::*;
use app_core::controller::Controller;
use app_core::testing::{FakeCore, FakeData};
use std::rc::Rc;
use switchyard_proto::ProjectColor;

const INFRA: &str = "/home/dev/IdeaProjects/infra";

struct Rig {
    core: FakeCore,
    controller: Controller,
    ctx: Rc<crate::ctx::Ctx>,
    sidebar: Rc<Sidebar>,
    window: gtk::Window,
    _dir: tempfile::TempDir,
}

impl Rig {
    fn new(edit: impl FnOnce(&mut FakeData)) -> Rig {
        let dir = tempfile::tempdir().unwrap();
        let (core, controller, ctx, _) = rig_with_agent(dir.path(), edit);
        pump_until("the projects to be answered", || {
            core.data()
                .requests
                .iter()
                .any(|(m, _)| m == "projects.list")
        });
        pump_until_idle();
        let sidebar = Sidebar::new(ctx.clone());
        let window = gtk::Window::new();
        window.set_default_size(320, 900);
        window.set_child(Some(&sidebar.root));
        window.present();
        let rig = Rig {
            core,
            controller,
            ctx,
            sidebar,
            window,
            _dir: dir,
        };
        rig.refresh();
        rig
    }

    fn refresh(&self) {
        self.sidebar.refresh(&self.controller.snapshot());
        pump_until_idle();
    }

    fn follow(&self, what: &str, mut done: impl FnMut(&Rig) -> bool) {
        pump_until(what, || {
            self.sidebar.refresh(&self.controller.snapshot());
            done(self)
        });
        self.sidebar.refresh(&self.controller.snapshot());
        pump_until_idle();
    }

    fn root(&self) -> gtk::Widget {
        self.sidebar.root.clone().upcast()
    }

    /// The rows of the list, top to bottom: a group's title, or an agent's id.
    fn rows(&self) -> Vec<String> {
        all(&self.root(), &|w| {
            w.widget_name().starts_with("agent:") || w.widget_name() == "sy-group"
        })
        .into_iter()
        .map(|w| match w.downcast_ref::<gtk::Label>() {
            Some(title) => title.text().to_string(),
            None => w.widget_name().replace("agent:", ""),
        })
        .collect()
    }

    fn row(&self, id: &str) -> gtk::Widget {
        named(&self.root(), &format!("agent:{id}"))
    }

    fn bar_of(&self, id: &str) -> Vec<String> {
        all(&self.row(id), &|w| w.has_css_class("sy-project-bar"))
            .iter()
            .flat_map(|w| w.css_classes())
            .map(|c| c.to_string())
            .filter(|c| c.starts_with("sy-project-") && c != "sy-project-bar")
            .collect()
    }

    /// A right click, and what the menu offers.
    fn menu_of(&self, widget: &gtk::Widget) -> Option<gtk::Popover> {
        let controllers = widget.observe_controllers();
        let click = (0..controllers.n_items())
            .filter_map(|i| controllers.item(i))
            .find_map(|c| c.downcast::<gtk::GestureClick>().ok())?;
        click.emit_by_name::<()>("pressed", &[&1i32, &4f64, &4f64]);
        pump_until_idle();
        all(widget, &|w| w.is::<gtk::Popover>() && w.is_visible())
            .pop()
            .and_downcast()
    }

    fn click(&self, menu: &gtk::Popover, name: &str) {
        named(menu.upcast_ref(), name)
            .downcast::<gtk::Button>()
            .expect("a button")
            .emit_clicked();
        pump_until_idle();
    }

    fn close(self) {
        self.window.destroy();
        self.controller.stop();
    }
}

pub(crate) fn the_sidebar() {
    agents_are_grouped_as_chosen_with_pins_on_top_and_colour_bars();
    a_menu_pins_an_agent_and_colours_its_project();
    an_older_core_offers_neither();
    questions_has_an_entry_above_the_inbox_while_something_is_open();
    an_open_menu_stays_while_agents_change();
}

fn an_open_menu_stays_while_agents_change() {
    let rig = Rig::new(|_| {});
    let change = |id: &str, edit: fn(&mut switchyard_proto::Session)| {
        let mut data = rig.core.data();
        let session = data.sessions.iter_mut().find(|s| s.id == id).unwrap();
        edit(session);
        let event = switchyard_proto::Event::SessionChanged(session.clone());
        rig.core.push_event(&event);
    };
    let row = rig.row("ag-docdb");
    let menu = rig.menu_of(&row).expect("a menu");
    // What no row shows.
    change("ag-flaky", |s| s.last_event_at = Some(chrono::Utc::now()));
    rig.follow("the change", |r| {
        r.controller.snapshot().agents["ag-flaky"]
            .last_event_at
            .is_some()
    });
    assert!(menu.is_visible() && rig.row("ag-docdb") == row);
    // What a row shows waits for the menu.
    change("ag-flaky", |s| s.name = "Renamed meanwhile".into());
    rig.follow("the change", |r| {
        r.controller.snapshot().agents["ag-flaky"].name == "Renamed meanwhile"
    });
    assert!(menu.is_visible() && rig.row("ag-docdb") == row);
    menu.popdown();
    pump_until("the rows to follow", || {
        all(&rig.row("ag-flaky"), &|w| {
            w.downcast_ref::<gtk::Label>()
                .is_some_and(|l| l.text() == "Renamed meanwhile")
        })
        .len()
            == 1
    });
    rig.close();
}

fn questions_has_an_entry_above_the_inbox_while_something_is_open() {
    let entry = |rig: &Rig| {
        all(&rig.root(), &|w| w.widget_name() == "questions")
            .into_iter()
            .map(|row| {
                all(&row, &|w| w.is::<gtk::Label>())
                    .into_iter()
                    .map(|l| l.downcast::<gtk::Label>().unwrap().text().to_string())
                    .collect::<Vec<_>>()
            })
            .next()
    };
    let rig = Rig::new(app_core::testing::enable_questions);
    let open = app_core::questions::screen::open_questions(&rig.controller.snapshot()).len();
    assert_eq!(
        entry(&rig),
        Some(vec!["Questions".to_string(), open.to_string()])
    );
    rig.close();
    let rig = Rig::new(|data| {
        for s in &mut data.sessions {
            s.state = switchyard_proto::SessionState::Running;
            s.waiting_reason = None;
        }
    });
    assert_eq!(entry(&rig), None);
    rig.close();
}

fn agents_are_grouped_as_chosen_with_pins_on_top_and_colour_bars() {
    let rig = Rig::new(|data| {
        data.project_colors.insert(INFRA.into(), ProjectColor::Blue);
        data.sessions[3].pinned = true;
    });
    assert_eq!(rig.rows()[..3], ["Pinned", "ag-certs", "Waiting on me"]);
    rig.root()
        .activate_action("sidebar.grouping", Some(&"project".to_variant()))
        .expect("the choice of grouping");
    rig.refresh();
    assert_eq!(
        rig.rows()[..5],
        ["Pinned", "ag-certs", "infra", "ag-docdb", "ag-flaky"]
    );
    assert_eq!(rig.rows().iter().filter(|r| *r == "ag-certs").count(), 1);
    assert_eq!(
        rig.ctx.view.borrow().agent_grouping.as_deref(),
        Some("project")
    );
    assert_eq!(rig.bar_of("ag-docdb"), ["sy-project-blue"]);
    assert_eq!(
        rig.bar_of("ag-certs"),
        ["sy-project-blue"],
        "also when pinned"
    );
    assert!(rig.bar_of("ag-scratch").is_empty());
    rig.close();
}

fn a_menu_pins_an_agent_and_colours_its_project() {
    let rig = Rig::new(|_| {});
    let menu = rig.menu_of(&rig.row("ag-docdb")).expect("a menu");
    rig.click(&menu, "sy-pin");
    rig.follow("the agent to be pinned", |r| {
        r.rows()[..2] == ["Pinned", "ag-docdb"]
    });
    let menu = rig.menu_of(&rig.row("ag-docdb")).expect("a menu");
    rig.click(&menu, "sy-color-purple");
    rig.follow("the colour to show", |r| {
        r.bar_of("ag-docdb") == ["sy-project-purple"]
    });
    assert_eq!(
        rig.core.data().project_colors.get(INFRA),
        Some(&ProjectColor::Purple)
    );
    let menu = rig.menu_of(&rig.row("ag-docdb")).expect("a menu");
    rig.click(&menu, "sy-color-none");
    rig.follow("the colour to go", |r| r.bar_of("ag-docdb").is_empty());
    rig.close();
}

fn an_older_core_offers_neither() {
    let rig = Rig::new(|data| data.projects_supported = false);
    let offered = rig.menu_of(&rig.row("ag-docdb"));
    assert!(offered.is_none(), "nothing to offer for a waiting agent");
    let menu = rig.menu_of(&rig.row("ag-done")).expect("it can be removed");
    assert!(all(menu.upcast_ref(), &|w| {
        w.widget_name() == "sy-pin" || w.widget_name().starts_with("sy-color")
    })
    .is_empty());
    menu.popdown();
    rig.close();
}
