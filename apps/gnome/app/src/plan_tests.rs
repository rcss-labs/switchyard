//! The plan screen against the fake Core.

use crate::panel_tests::{all, named, Page};
use crate::plan::PlanView;
use crate::runterm::tests::{pump_until, pump_until_idle};
use adw::prelude::*;
use app_core::tell::NOT_OPEN;
use app_core::testing::{sample_plan, FakeData};
use gtk::glib;
use gtk::glib::translate::IntoGlib;
use std::rc::Rc;
use switchyard_proto::{method, Event, SessionState};

struct Screen {
    page: Page,
    plan: Rc<PlanView>,
    window: gtk::Window,
}

fn screen(width: i32, edit: impl FnOnce(&mut FakeData)) -> Screen {
    sized(width, 700, edit)
}

fn sized(width: i32, height: i32, edit: impl FnOnce(&mut FakeData)) -> Screen {
    let page = Page::new(1200, |data| {
        data.sessions[0].id = "s-upload".into();
        sample_plan(data, false);
        edit(data);
    });
    page.ctx.view.borrow_mut().plan_agent = Some("all".into());
    let plan = PlanView::new(page.ctx.clone(), page.answering.clone());
    let window = gtk::Window::new();
    window.set_default_size(width, height);
    window.set_child(Some(&plan.root));
    window.present();
    plan.set_shown(true);
    let screen = Screen { page, plan, window };
    screen.until("the plan", |s| s.says("Everything that is ordered"));
    screen
}

impl Screen {
    fn until(&self, what: &str, done: impl Fn(&Screen) -> bool) {
        pump_until(what, || {
            self.plan.refresh(&self.page.controller.snapshot());
            done(self)
        });
        pump_until_idle();
        self.plan.refresh(&self.page.controller.snapshot());
        pump_until_idle();
    }

    fn root(&self) -> gtk::Widget {
        self.plan.root.clone().upcast()
    }

    fn all(&self, name: &str) -> Vec<gtk::Widget> {
        all(&self.root(), &|w| w.widget_name() == name && w.is_mapped())
    }

    fn says(&self, text: &str) -> bool {
        all(&self.root(), &|w| w.is_mapped()).into_iter().any(|w| {
            w.downcast_ref::<gtk::Label>()
                .is_some_and(|l| l.text().contains(text))
        })
    }

    fn click(&self, name: &str) {
        named(&self.root(), name)
            .downcast::<gtk::Button>()
            .expect("a button")
            .emit_clicked();
        pump_until_idle();
    }

    /// Picks from the menu of the group or goal with this id.
    fn pick(&self, id: &str, label: &str) {
        let menu = named(&self.root(), &format!("sy-plan-menu:{id}"))
            .downcast::<gtk::MenuButton>()
            .unwrap();
        menu.popup();
        pump_until_idle();
        let item = all(menu.upcast_ref(), &|w| {
            w.downcast_ref::<gtk::Button>().is_some_and(|_| {
                !all(w, &|l| {
                    l.downcast_ref::<gtk::Label>()
                        .is_some_and(|l| l.text() == label)
                })
                .is_empty()
            })
        });
        item.first()
            .unwrap_or_else(|| panic!("no {label} in the menu of {id}"))
            .downcast_ref::<gtk::Button>()
            .unwrap()
            .emit_clicked();
        pump_until_idle();
    }

    fn step(&self, goal: &str, step: &str) -> gtk::Widget {
        named(&self.root(), &format!("sy-plan-step:{goal}:{step}"))
    }

    fn commanded(&self, what: &str) -> bool {
        self.page.ctx.commanded.borrow().iter().any(|c| c == what)
    }

    fn edited(&self) -> serde_json::Value {
        self.page
            ._core
            .last_params(method::PLAN_EDIT)
            .unwrap_or_default()
    }

    fn change_plan(&self, edit: impl FnOnce(&mut switchyard_proto::Plan)) {
        edit(self.page._core.data().plan.as_mut().unwrap());
        self.page._core.push_event(&Event::PlanChanged {});
    }

    fn close(self) {
        self.plan.set_shown(false);
        self.window.destroy();
        self.page.close();
    }
}

const UPLOAD: &str = "s:s-release:upload";

fn every_state_and_source_is_shown_and_no_percentage() {
    let s = screen(1100, |data| {
        let plan = data.plan.as_mut().unwrap();
        plan.groups[0].goals[0].steps[0].title = "<b>Design</b> **x** [y](https://z)\nnext".into();
    });
    s.click(&format!("sy-plan-done:{UPLOAD}"));
    for words in [
        "Everything that is ordered",
        "Version 4.14",
        "Upload large files in parts",
        "3 of 8",
        "<b>Design</b> **x** [y](https://z) next",
        "running \u{b7} test writer",
        "waits for you since",
        "unit tests (linux) failed",
        "the agent said done",
        "to come",
        "skipped",
        "said running at",
        "stated",
        "step list",
        "subagent",
        "pull request",
        "check",
        "tag",
        "release",
        "set by you",
        "Waits for you",
        "Since you looked",
        "The tags of shop-web could not be read.",
    ] {
        assert!(s.says(words), "{words}");
    }
    assert!(!s.says("%"));
    assert!(!s.says("Old idea"), "a hidden goal");
    s.click("sy-plan-hidden");
    assert!(s.says("Old idea"));
    // A finished goal is one line until it is asked for.
    assert!(s.all("sy-plan-step:a:s-scratch:work").is_empty());
    s.click("sy-plan-finished");
    assert_eq!(s.all("sy-plan-step:a:s-scratch:work").len(), 1);
    s.close();
}

fn what_is_unchanged_stays_where_it_is() {
    let s = screen(1100, |_| {});
    s.click(&format!("sy-plan-done:{UPLOAD}"));
    let row = s.step(UPLOAD, "design");
    let other = s.step(UPLOAD, "docs");
    let button = named(&row, "sy-plan-open");
    s.window.present();
    button.grab_focus();
    pump_until_idle();
    // A goal the owner closed stays closed.
    s.click("sy-plan-toggle:a:s-certs");
    let scroll = row
        .ancestor(gtk::ScrolledWindow::static_type())
        .expect("the page scrolls")
        .downcast::<gtk::ScrolledWindow>()
        .unwrap();
    scroll.vadjustment().set_value(40.0);
    pump_until_idle();
    s.change_plan(|p| {
        p.groups[0].goals[0].steps[0].title = "Design, again".into();
        let step = p.groups[0].goals[0].steps.remove(6);
        p.groups[0].goals[0].steps.insert(1, step);
    });
    s.until("the new title", |s| s.says("Design, again"));
    assert!(s.step(UPLOAD, "design") == row, "the same row");
    assert!(s.step(UPLOAD, "docs") == other, "moved, not made again");
    assert!(gtk::prelude::GtkWindowExt::focus(&s.window).as_ref() == Some(&button));
    assert_eq!(scroll.vadjustment().value(), 40.0);
    assert!(s.all("sy-plan-step:a:s-certs:rel").is_empty());
    s.close();
}

fn a_click_leads_to_what_it_stands_for() {
    let s = screen(1100, |data| {
        data.pulls = Some(app_core::testing::FakePulls::default());
        for session in &mut data.sessions {
            session.pr_url = Some("https://github.com/acme/shop-api/pull/415".into());
        }
    });
    s.click(&format!("sy-plan-done:{UPLOAD}"));
    let click = |goal: &str, step: &str| {
        named(&s.step(goal, step), "sy-plan-open")
            .downcast::<gtk::Button>()
            .unwrap()
            .emit_clicked();
        pump_until_idle();
    };
    click(UPLOAD, "design");
    assert!(s.commanded("OpenAgent(\"s-release\", None)"));
    click(UPLOAD, "checks");
    assert!(s.commanded("OpenAgent(\"s-release\", Some(PullRequest))"));
    click(UPLOAD, "tests");
    assert!(s.commanded("OpenWorker(\"s-release\", \"a-12\")"));
    // "Answer" of an open question, under "Waits for you".
    s.click("sy-plan-wait:question:s-upload");
    assert!(s.commanded("AskAgent(\"s-upload\")"));
    // A step that waits leads to the step, also in a closed goal.
    s.click(&format!("sy-plan-toggle:{UPLOAD}"));
    assert!(s.all(&format!("sy-plan-step:{UPLOAD}:review")).is_empty());
    s.click("sy-plan-wait:step:s-release");
    let row = s.step(UPLOAD, "review");
    assert!(row.is_mapped());
    let focus = gtk::prelude::GtkWindowExt::focus(&s.window).expect("the keyboard");
    assert!(focus.is_ancestor(&row), "the keyboard is on the step");
    // The changes since the look are a list, each a link.
    s.click("sy-plan-since");
    assert!(s.says("new, waiting") || s.says("waiting \u{b7}"));
    s.close();
}

fn the_owner_adds_a_goal_gives_it_an_agent_and_undoes_both() {
    let s = screen(1100, |_| {});
    s.pick("o:3", "Add a goal\u{2026}");
    s.plan.answer_title("Certificates for <all>");
    s.until("the goal", |s| s.says("Certificates for <all>"));
    assert_eq!(s.edited()["op"], "add_goal");
    let goal = s.page._core.data().plan.as_ref().unwrap().groups[2].goals[0]
        .id
        .clone();

    // Drag the agent's goal onto it.
    let target = named(&s.root(), &format!("sy-plan-goal:{goal}"));
    let drop = target
        .observe_controllers()
        .into_iter()
        .flatten()
        .find_map(|c| c.downcast::<gtk::DropTarget>().ok())
        .expect("goals can be dropped on");
    let value = "sy-goal:a:s-upload".to_value();
    assert!(drop.emit_by_name::<bool>("drop", &[&glib::BoxedValue(value), &0f64, &0f64]));
    s.until("the agent there", |s| {
        s.edited()["op"] == "assign" && s.edited()["goal"] == *goal
    });
    s.until("the menu to know", |_| true);
    let name = app_core::viewmodel::agent_title(
        &s.page.controller.snapshot().agents["s-upload"],
        &s.page.controller.snapshot(),
    );
    s.pick(&goal, &format!("Take {name} off this goal"));
    s.until("taken off", |s| s.edited()["op"] == "unassign");
    s.pick(&goal, "Delete");
    s.until("the goal to go", |s| !s.says("Certificates for <all>"));
    // The same without a mouse.
    s.pick("a:s-upload", "Works for: Release notes");
    s.until("assigned", |s| s.edited()["goal"] == "o:1");
    s.close();
}

fn the_owners_word_about_a_step_is_set_from_its_menu() {
    let s = screen(1100, |_| {});
    s.click(&format!("sy-plan-done:{UPLOAD}"));
    let open = named(&s.step(UPLOAD, "design"), "sy-plan-open");
    let keys = open
        .observe_controllers()
        .into_iter()
        .flatten()
        .find_map(|c| c.downcast::<gtk::EventControllerKey>().ok())
        .expect("the menu key is heard");
    let none = gtk::gdk::ModifierType::empty();
    let menu = glib::translate::IntoGlib::into_glib(gtk::gdk::Key::Menu);
    keys.emit_by_name::<bool>("key-pressed", &[&menu, &0u32, &none]);
    pump_until_idle();
    let item = all(&open, &|w| {
        w.downcast_ref::<gtk::Label>()
            .is_some_and(|l| l.text() == "Set to \u{201c}failed\u{201d}")
    });
    let button = item[0]
        .ancestor(gtk::Button::static_type())
        .and_downcast::<gtk::Button>()
        .unwrap();
    button.emit_clicked();
    s.until("the word", |s| s.edited()["op"] == "set_step");
    assert_eq!(s.edited()["goal"], UPLOAD);
    assert_eq!(s.edited()["step"], "design");
    assert_eq!(s.edited()["state"], "failed");
    s.close();
}

fn a_count_leads_to_its_steps() {
    let s = screen(1100, |_| {});
    assert!(s.says("1 said running, its agent stopped"));
    s.click(&format!("sy-plan-toggle:{UPLOAD}"));
    assert!(s.says("1 failed \u{b7} 1 waits for you"));
    s.window.present();
    s.click("sy-plan-count:failed");
    let row = s.step(UPLOAD, "checks");
    assert!(row.is_mapped(), "its goal is opened");
    assert!(row.has_css_class("sy-plan-marked"));
    let focus = gtk::prelude::GtkWindowExt::focus(&s.window).expect("the keyboard");
    assert!(focus.is_ancestor(&row));
    pump_until("the mark to go", || !row.has_css_class("sy-plan-marked"));
    // Again and again goes on to the next.
    s.click("sy-plan-count:running");
    assert!(s.step(UPLOAD, "tests").has_css_class("sy-plan-marked"));
    s.click("sy-plan-count:running");
    assert!(s.step("a:s-upload", "work").has_css_class("sy-plan-marked"));
    s.click("sy-plan-stale");
    assert!(s
        .step("a:s-certs", "list-1")
        .has_css_class("sy-plan-marked"));
    for name in ["sy-plan-count:failed", "sy-plan-stale"] {
        assert!(named_for_readers(&named(&s.root(), name)), "{name}");
    }
    assert!(named_for_readers(&named(
        &s.step(UPLOAD, "checks"),
        "sy-plan-action"
    )));
    assert!(named_for_readers(&named(
        &s.root(),
        "sy-plan-wait:question:s-upload"
    )));
    s.close();
}

fn named_for_readers(widget: &gtk::Widget) -> bool {
    gtk::test_accessible_has_property(widget, gtk::AccessibleProperty::Label)
}

fn long_names_never_push_out_who_since_when_and_why() {
    // Beside the list of agents, what a window of 1100 had before it.
    for width in [1372, 360] {
        let s = screen(width, |data| {
            let steps = &mut data.plan.as_mut().unwrap().groups[0].goals[0].steps;
            steps[1].title = "w".repeat(200);
            steps[1].by = Some("n".repeat(200));
            steps[5].title = "t ".repeat(100);
        });
        pump_until_idle();
        for (step, words) in [
            ("tests", " \u{b7} "),
            ("checks", "unit tests (linux) failed"),
        ] {
            let row = s.step(UPLOAD, step);
            let detail = all(&row, &|w| {
                w.downcast_ref::<gtk::Label>()
                    .is_some_and(|l| l.text().contains(words))
            })
            .remove(0)
            .downcast::<gtk::Label>()
            .unwrap();
            assert!(detail.is_mapped(), "{width}: {step}");
            assert_eq!(detail.ellipsize(), gtk::pango::EllipsizeMode::None);
            let at = detail.compute_bounds(&s.plan.root).unwrap();
            assert!(at.width() >= 80.0, "{width}: {step} is {} wide", at.width());
            assert!(at.x() + at.width() <= width as f32, "{width}: {step}");
        }
        s.close();
    }
}

fn what_leads_nowhere_has_no_button_and_a_hidden_goal_is_shown() {
    let s = screen(1100, |data| {
        let plan = data.plan.as_mut().unwrap();
        plan.groups[0].goals[0].hidden = true;
        let mut gone = plan.waits[1].clone();
        gone.step = Some("gone".into());
        gone.session_id = "nobody".into();
        plan.waits.push(gone);
        plan.changes[0].step = "gone".into();
    });
    assert!(s.all("sy-plan-wait:step:nobody").is_empty());
    s.click("sy-plan-since");
    assert_eq!(s.all("sy-plan-change").len(), 1);
    s.click("sy-plan-wait:step:s-release");
    let row = s.step(UPLOAD, "review");
    assert!(row.is_mapped() && row.has_css_class("sy-plan-marked"));
    s.close();
}

fn another_pull_request_opens_in_the_browser() {
    let s = screen(1100, |data| {
        data.pulls = Some(app_core::testing::FakePulls::default());
        for session in &mut data.sessions {
            session.pr_url = Some("https://github.com/acme/shop-api/pull/500".into());
        }
    });
    named(&s.step(UPLOAD, "checks"), "sy-plan-open")
        .downcast::<gtk::Button>()
        .unwrap()
        .emit_clicked();
    s.click("sy-plan-wait:pull:s-release");
    assert!(s.commanded("url https://github.com/acme/shop-api/pull/415/checks"));
    assert!(s.commanded("url https://github.com/acme/shop-api/pull/415"));
    s.close();
}

fn a_notice_clicked_elsewhere_does_not_mark_it_seen() {
    let s = screen(1100, |_| {});
    s.plan.leaving_by_notice(false);
    s.plan.set_shown(false);
    pump_until_idle();
    pump_until_idle();
    assert!(!s
        .page
        ._core
        .methods_called()
        .iter()
        .any(|m| m == method::PLAN_SEEN));
    s.close();
}

fn asking_for_a_plan_types_the_text() {
    let s = screen(1100, |data| {
        data.sessions[0].state = SessionState::Running;
        data.sessions[0].waiting_reason = None;
        data.sessions[0].question = None;
    });
    let terminal = crate::panel_tests::running_terminal(&s.page);
    s.pick("a:s-upload", "Ask for its plan");
    pump_until("the text in the terminal", || {
        crate::answering::screen_of(&terminal)
            .to_string()
            .contains("yard")
    });
    s.close();
}

fn leaving_the_screen_marks_it_seen() {
    let s = screen(1100, |_| {});
    let asked = |s: &Screen| {
        s.page
            ._core
            .methods_called()
            .iter()
            .filter(|m| *m == method::PLAN_SEEN)
            .count()
    };
    assert_eq!(asked(&s), 0);
    s.click("sy-plan-seen");
    s.until("marked", |s| !s.says("waits for you."));
    assert_eq!(asked(&s), 1);
    s.plan.set_shown(false);
    s.until("seen on leaving", |s| asked(s) == 2);
    s.close();
}

fn the_screen_fits_a_narrow_window_and_shows_what_waits_first() {
    let s = screen(360, |data| {
        let plan = data.plan.as_mut().unwrap();
        plan.groups[0].goals[0].steps[0].title = "w".repeat(200);
        plan.waits[0].text = Some("x".repeat(400));
    });
    pump_until_idle();
    let (min, ..) = s.plan.content().measure(gtk::Orientation::Horizontal, -1);
    assert!(min <= 360, "{min} wide");
    let top = |w: &gtk::Widget| w.compute_bounds(&s.plan.root).unwrap().y();
    let waits = named(&s.root(), "sy-plan-waits");
    let goal = named(&s.root(), &format!("sy-plan-goal:{UPLOAD}"));
    assert!(top(&waits) < top(&goal));
    s.close();
}

fn a_long_plan_is_drawn_once_and_then_only_what_changes() {
    let s = screen(1100, |data| {
        let plan = data.plan.as_mut().unwrap();
        let goal = plan.groups[0].goals[0].clone();
        plan.groups[0].goals = (0..50)
            .map(|n| {
                let mut goal = goal.clone();
                goal.id = format!("g{n}");
                goal.steps = (0..40)
                    .map(|k| {
                        let mut step = goal.steps[0].clone();
                        step.id = format!("k{k}");
                        step
                    })
                    .collect();
                goal
            })
            .chain([plan.groups[0].goals[1].clone()])
            .collect();
    });
    let row = s.step("g49", "k39");
    s.change_plan(|p| p.groups[0].goals[10].steps[5].title = "Changed".into());
    s.until("the change", |s| s.says("Changed"));
    assert!(s.step("g49", "k39") == row);
    s.close();
}

/// The mark of the sidebar, and no entry for an older Core.
fn the_sidebar_leads_there() {
    for old in [false, true] {
        let page = Page::new(1200, |data| {
            data.sessions[0].state = SessionState::Running;
            if !old {
                sample_plan(data, false);
            }
        });
        let sidebar = crate::sidebar::Sidebar::new(page.ctx.clone());
        sidebar.refresh(&page.controller.snapshot());
        let rows = all(sidebar.root.upcast_ref(), &|w| w.widget_name() == "plan");
        assert_eq!(rows.len(), usize::from(!old));
        page.close();
    }
}

fn present_work_of_several_versions_is_on_the_first_screen() {
    // What a window of 1640 by 1000 leaves beside the sidebar and under the header: the list of
    // agents takes its part, and the whole plan stands beside it.
    let s = sized(1360, 950, |data| sample_plan(data, true));
    pump_until_idle();
    let plan = s.page._core.data().plan.clone().unwrap();
    let working = plan
        .groups
        .iter()
        .flat_map(|g| &g.goals)
        .filter(|g| !g.folded);
    let mut seen = 0;
    for goal in working {
        for step in goal.steps.iter().filter(|step| {
            use switchyard_proto::PlanState::*;
            matches!(step.state, Running | Waiting | Failed) && !step.stale
        }) {
            let row = s.step(&goal.id, &step.id);
            let at = row.compute_bounds(&s.plan.root).unwrap();
            assert!(
                at.y() + at.height() <= 950.0,
                "{} {} at {}",
                goal.id,
                step.id,
                at.y()
            );
            // One line a step.
            assert!(at.height() <= 40.0, "{} is {} high", step.id, at.height());
            seen += 1;
        }
    }
    assert_eq!(seen, 6);
    s.close();
}

fn done_steps_of_a_goal_in_work_are_one_row() {
    let s = screen(1100, |_| {});
    let fold = format!("sy-plan-done:{UPLOAD}");
    assert!(s.says("3 done"));
    assert!(s.all(&format!("sy-plan-step:{UPLOAD}:design")).is_empty());
    s.click(&fold);
    assert_eq!(s.all(&format!("sy-plan-step:{UPLOAD}:design")).len(), 1);
    s.click(&fold);
    assert!(s.all(&format!("sy-plan-step:{UPLOAD}:design")).is_empty());
    // A count that leads to one opens them.
    s.window.present();
    s.click("sy-plan-count:done");
    assert!(s.step(UPLOAD, "design").is_mapped());
    s.close();
}

fn a_step_of_an_agent_that_is_gone_leads_nowhere() {
    let s = screen(1100, |data| {
        let steps = &mut data.plan.as_mut().unwrap().groups[0].goals[0].steps;
        steps[5].session_id = Some("nobody".into());
        steps[5].link = None;
    });
    let row = s.step(UPLOAD, "checks");
    assert!(!named(&row, "sy-plan-action").is_visible());
    named(&row, "sy-plan-open")
        .downcast::<gtk::Button>()
        .unwrap()
        .emit_clicked();
    pump_until_idle();
    assert!(s.page.ctx.commanded.borrow().is_empty());
    s.close();
}

fn working(data: &mut FakeData) {
    data.sessions[0].state = SessionState::Running;
    data.sessions[0].waiting_reason = None;
    data.sessions[0].question = None;
    let delay = std::time::Duration::from_millis(1200);
    data.method_delays.insert(method::PLAN_ASK.into(), delay);
}

fn asked_for(s: &Screen) -> usize {
    let called = s.page._core.methods_called();
    called.iter().filter(|m| *m == method::PLAN_ASK).count()
}

fn wait_a_second() {
    let until = std::time::Instant::now() + std::time::Duration::from_millis(1500);
    pump_until("a while", || std::time::Instant::now() >= until);
}

fn asked_twice_for_a_plan_it_asks_once() {
    let s = screen(1100, working);
    let _terminal = crate::panel_tests::running_terminal(&s.page);
    s.pick("a:s-upload", "Ask for its plan");
    s.pick("a:s-upload", "Ask for its plan");
    wait_a_second();
    assert_eq!(asked_for(&s), 1);
    // The typing has ended: it may be asked again.
    s.pick("a:s-upload", "Ask for its plan");
    pump_until("asked again", || asked_for(&s) == 2);
    wait_a_second();
    s.close();
}

fn nothing_is_typed_when_the_agent_has_come_to_ask() {
    let s = screen(1100, working);
    let terminal = crate::panel_tests::running_terminal(&s.page);
    s.pick("a:s-upload", "Ask for its plan");
    {
        let mut data = s.page._core.data();
        let session = data
            .sessions
            .iter_mut()
            .find(|x| x.id == "s-upload")
            .unwrap();
        session.state = SessionState::WaitingOnMe;
        session.waiting_reason = Some(switchyard_proto::WaitingReason::Terminal);
        let session = session.clone();
        s.page._core.push_event(&Event::SessionChanged(session));
    }
    wait_a_second();
    assert!(!crate::answering::screen_of(&terminal)
        .to_string()
        .contains("yard"));
    let why = app_core::pulls::ASKS_SOMETHING;
    assert!(s.page.said().iter().any(|t| t.contains(why)));
    s.close();
}

fn a_plan_that_cannot_be_read_is_said_on_the_page() {
    let page = Page::new(1200, |data| {
        sample_plan(data, false);
        data.failing_methods.push(method::PLAN_GET.into());
    });
    let plan = PlanView::new(page.ctx.clone(), page.answering.clone());
    let window = gtk::Window::new();
    window.set_child(Some(&plan.root));
    window.present();
    plan.set_shown(true);
    let screen = Screen { page, plan, window };
    screen.until("why", |s| s.says("could not be read"));
    screen.close();
}

fn a_half_typed_line_is_not_sent_along() {
    use vte::prelude::*;
    let why = "There is a line in its terminal. Nothing was sent.";
    for while_core_answers in [false, true] {
        let s = screen(1100, working);
        let terminal = crate::panel_tests::running_terminal(&s.page);
        if !while_core_answers {
            terminal.feed_child(b"half a thought");
        }
        pump_until_idle();
        s.pick("a:s-upload", "Ask for its plan");
        if while_core_answers {
            terminal.feed_child(b"half a thought");
        }
        pump_until("why nothing was sent", || {
            s.page.said().iter().any(|t| t.contains(why))
        });
        wait_a_second();
        let shown = crate::answering::screen_of(&terminal).to_string();
        assert!(shown.contains("half a thought"), "{shown}");
        assert!(!shown.contains("yard"), "{shown}");
        assert_eq!(asked_for(&s), usize::from(while_core_answers));
        s.close();
    }
}

/// The busy plan of a working day, on the screen as the app opens it.
fn busy(width: i32, saved: Option<&str>, edit: impl FnOnce(&mut FakeData)) -> Screen {
    busy_sized(width, 800, saved, edit)
}

fn busy_sized(
    width: i32,
    height: i32,
    saved: Option<&str>,
    edit: impl FnOnce(&mut FakeData),
) -> Screen {
    let page = Page::new(width, |data| {
        app_core::testing::busy_plan(data);
        edit(data);
    });
    page.ctx.view.borrow_mut().plan_agent = saved.map(str::to_string);
    let plan = PlanView::new(page.ctx.clone(), page.answering.clone());
    let window = gtk::Window::new();
    window.set_default_size(width, height);
    window.set_child(Some(&plan.root));
    window.present();
    plan.set_shown(true);
    let screen = Screen { page, plan, window };
    screen.until("the agents", |s| !s.all("sy-plan-agent:all").is_empty());
    screen
}

/// The screen opened while the plan cannot be read.
fn busy_unread(saved: Option<&str>) -> Screen {
    let page = Page::new(1200, |data| {
        app_core::testing::busy_plan(data);
        data.failing_methods.push("plan.get".into());
    });
    page.ctx.view.borrow_mut().plan_agent = saved.map(str::to_string);
    let plan = PlanView::new(page.ctx.clone(), page.answering.clone());
    let window = gtk::Window::new();
    window.set_default_size(1200, 800);
    window.set_child(Some(&plan.root));
    window.present();
    plan.set_shown(true);
    let screen = Screen { page, plan, window };
    pump_until_idle();
    screen
}

impl Screen {
    /// Everything the labels under the widget of this name say, in their order.
    fn words(&self, name: &str) -> Vec<String> {
        all(&named(&self.root(), name), &|w| {
            w.is::<gtk::Label>() && w.is_mapped()
        })
        .into_iter()
        .map(|w| w.downcast::<gtk::Label>().unwrap().text().to_string())
        .filter(|t| !t.is_empty())
        .collect()
    }

    fn called(&self, method: &str) -> usize {
        let called = self.page._core.methods_called();
        called.iter().filter(|m| *m == method).count()
    }

    fn list_scroll(&self) -> gtk::Adjustment {
        self.list()
            .ancestor(gtk::ScrolledWindow::static_type())
            .and_downcast::<gtk::ScrolledWindow>()
            .expect("the list scrolls")
            .vadjustment()
    }

    fn list(&self) -> gtk::ListBox {
        named(&self.root(), "sy-plan-agents").downcast().unwrap()
    }

    fn choose(&self, id: &str) {
        let row = named(&self.root(), &format!("sy-plan-agent:{id}"))
            .downcast::<gtk::ListBoxRow>()
            .unwrap();
        self.list().select_row(Some(&row));
        pump_until_idle();
        self.plan.refresh(&self.page.controller.snapshot());
        pump_until_idle();
    }

    fn chosen(&self) -> String {
        let row = self.list().selected_row().expect("a row");
        row.widget_name()
            .trim_start_matches("sy-plan-agent:")
            .to_string()
    }

    fn saved(&self) -> Option<String> {
        self.page.ctx.view.borrow().plan_agent.clone()
    }
}

fn the_screen_opens_on_the_agent_that_needs_you() {
    let s = busy(1200, None, |_| {});
    assert_eq!(s.chosen(), "helper");
    assert_eq!(s.saved(), None, "a fallback is not a pick");
    assert_eq!(s.words("sy-plan-agent:helper")[1..], ["1/3", "2"]);
    // Where they stand, from the top: headings are no rows.
    let list = s.list();
    let at = |word: &str| {
        let found = all(list.upcast_ref(), &|w| {
            w.is_mapped()
                && w.downcast_ref::<gtk::Label>()
                    .is_some_and(|l| l.text() == word)
        });
        let label = found.first().unwrap_or_else(|| panic!("no {word}"));
        label.compute_bounds(&list).expect("on screen").y()
    };
    let order = [
        "All agents",
        "Needs you",
        "Jenkins agent image fails one build in five",
        "Working",
        "Terraform state move",
        "Finished",
        "No agent",
    ]
    .map(at);
    assert!(order.windows(2).all(|w| w[0] < w[1]), "{order:?}");
    let page = s.words("sy-plan-agent-page");
    for word in [
        "Codex \u{b7} switchyard \u{b7} waits for you",
        "Release notes",
        "Waits for you 2",
        "Asks you",
        "Two wordings are ready.",
        "Next",
        "Publish with the release",
        "Done 1",
    ] {
        assert!(page.iter().any(|w| w == word), "{word}: {page:?}");
    }
    assert!(!page
        .iter()
        .any(|w| w == "Draft from the merged pull requests"));
    assert!(s.says("Since you looked"));
    s.click("sy-plan-wait-action:question");
    assert!(s.commanded("AskAgent(\"helper\")"));
    s.click("sy-plan-wait-action:step");
    assert!(s.commanded("OpenAgent(\"helper\", None)"));
    let said = page
        .iter()
        .filter(|w| *w == "Two wordings are ready.")
        .count();
    assert_eq!(said, 1, "{page:?}");
    s.click("sy-plan-open-agent");
    // The footer leads to all agents, with the changes listed.
    s.click("sy-plan-show-changes");
    assert_eq!(s.chosen(), "all");
    assert!(s.says("Everything that is ordered"));
    assert_eq!(s.all("sy-plan-change").len(), 2);
    assert_eq!(s.saved(), None, "the changes are looked at, not picked");
    s.close();
}

fn an_agent_is_picked_and_its_page_says_only_its_own() {
    let s = busy(1200, Some("yum"), |_| {});
    assert_eq!(s.chosen(), "yum");
    let page = s.words("sy-plan-agent-page");
    assert!(
        page.iter()
            .any(|w| w == "running \u{b7} Core reviewer \u{b7} 12 min"),
        "{page:?}"
    );
    assert!(
        !page.iter().any(|w| w == "stated" || w == "to come"),
        "{page:?}"
    );
    assert!(s.all("sy-plan-own:api:types").is_empty(), "done is folded");
    s.click("sy-plan-section:done");
    assert_eq!(s.all("sy-plan-own:api:types").len(), 1);
    // The keyboard goes through the rows, without going round, and each is a pick.
    let down = |by: i32| {
        s.list().emit_by_name::<()>(
            "move-cursor",
            &[&gtk::MovementStep::DisplayLines, &by, &false, &false],
        );
        pump_until_idle();
    };
    s.list().selected_row().unwrap().grab_focus();
    down(1);
    assert_eq!(
        (s.chosen().as_str(), s.saved().as_deref()),
        ("timeline", Some("timeline"))
    );
    s.choose("jenkins");
    let page = s.words("sy-plan-agent-page");
    assert!(
        page.iter()
            .any(|w| w == "The agent's terminal ended with status 1."),
        "{page:?}"
    );
    assert!(page.iter().any(|w| w == "Failed 1"), "{page:?}");
    assert!(
        s.all("sy-plan-ask-agent").is_empty(),
        "nothing to ask a failed one"
    );
    // Folding is kept for each agent while the app runs.
    s.choose("yum");
    assert_eq!(s.all("sy-plan-own:api:types").len(), 1);
    // What changes while it is open leaves the choice.
    s.change_plan(|p| p.groups[0].goals[1].steps[3].title = "Last look".into());
    s.until("the new title", |s| s.says("Last look"));
    assert_eq!(s.chosen(), "yum");
    // The menus keep out of the way until the pointer or the keyboard is there.
    s.choose("helper");
    let menu = all(&named(&s.root(), "sy-plan-agent-page"), &|w| {
        w.is::<gtk::MenuButton>() && w.is_mapped()
    });
    assert!(!menu.is_empty() && menu.iter().all(|m| m.has_css_class("sy-plan-more")));
    s.close();
}

fn a_narrow_page_picks_the_agent_from_a_drop_down() {
    let s = busy(600, Some("yum"), |_| {});
    let drop = named(&s.root(), "sy-plan-agent-choice")
        .downcast::<gtk::DropDown>()
        .unwrap();
    assert!(drop.is_mapped());
    assert!(!s.list().is_mapped());
    let entry = |at: u32| {
        drop.model()
            .and_downcast::<gtk::StringList>()
            .and_then(|m| m.string(at))
            .map(|s| s.to_string())
    };
    assert_eq!(
        entry(drop.selected()).as_deref(),
        Some("Yumdrake in Switchyard \u{b7} working")
    );
    assert_eq!(entry(0).as_deref(), Some("All agents"));
    drop.set_selected(0);
    pump_until_idle();
    s.until("all", |s| s.says("Everything that is ordered"));
    assert_eq!(s.saved().as_deref(), Some("all"));
    let (min, ..) = s.plan.root.measure(gtk::Orientation::Horizontal, -1);
    assert!(min <= 600, "{min} wide");
    s.close();
}

fn looking_at_single_agents_marks_nothing_as_seen() {
    let s = busy(1200, Some("yum"), |_| {});
    let seen = |s: &Screen| s.called(method::PLAN_SEEN);
    s.until("the look", |s| s.called(method::PLAN_GET) >= 2);
    let footer = named(&s.root(), "sy-plan-agent-seen")
        .downcast::<gtk::Button>()
        .unwrap();
    assert_eq!(footer.label().as_deref(), Some("Mark all as seen"));
    s.plan.set_shown(false);
    pump_until_idle();
    s.plan.set_shown(true);
    s.until("the look", |s| s.called(method::PLAN_GET) >= 3);
    s.plan.set_shown(false);
    pump_until_idle();
    assert_eq!(seen(&s), 0);
    s.plan.set_shown(true);
    s.until("the look", |s| s.called(method::PLAN_GET) >= 4);
    s.choose("all");
    // And back to an agent: the whole plan was shown in this visit.
    s.choose("yum");
    s.plan.set_shown(false);
    s.until("seen on leaving", |s| seen(s) == 1);
    s.close();
}

fn the_list_scrolls_to_the_choice_only_when_it_changes_or_the_screen_opens() {
    let s = busy_sized(1200, 260, Some("ami"), |_| {});
    let scroll = s.list_scroll();
    s.until("the chosen row in view", |s| s.list_scroll().value() > 0.0);
    scroll.set_value(0.0);
    pump_until_idle();
    // Another agent needs you now, so rows move, the chosen one among them.
    s.change_plan(|p| p.waits[0].session_id = "docdb".into());
    s.until("the new order", |s| {
        s.words("sy-plan-agent:docdb").contains(&"1".to_string())
    });
    assert_eq!(s.chosen(), "ami");
    assert_eq!(scroll.value(), 0.0);
    s.choose("state");
    s.until("scrolled to the new choice", |s| {
        s.list_scroll().value() > 0.0
    });
    s.close();
}

/// Another agent's step fails while one agent is shown: that was not seen.
fn a_change_brought_while_one_agent_is_shown_is_not_marked_seen() {
    let s = busy(1200, Some("yum"), |_| {});
    s.until("the look", |s| s.called(method::PLAN_GET) >= 2);
    s.choose("all");
    s.choose("yum");
    s.change_plan(|p| {
        let mut change = p.changes[1].clone();
        change.title = "Another step".into();
        p.changes.push(change);
    });
    s.until("the change", |s| {
        let plan = s.page.controller.snapshot().plan.unwrap();
        plan.changes.len() == 3
    });
    s.plan.set_shown(false);
    pump_until_idle();
    assert_eq!(s.called(method::PLAN_SEEN), 0);
    s.close();
}

/// "All agents" stood in only until the reading named an agent.
fn a_reading_that_moves_the_choice_off_all_agents_marks_nothing() {
    let s = busy(1200, None, |data| {
        data.plan.as_mut().unwrap().waits.clear();
        for session in &mut data.sessions {
            session.state = SessionState::Done;
            (session.question, session.waiting_reason) = (None, None);
        }
    });
    s.until("the look", |s| s.called(method::PLAN_GET) >= 2);
    assert_eq!(s.chosen(), "all");
    s.change_plan(|p| {
        let mut change = p.changes[1].clone();
        change.title = "Another step".into();
        p.changes.push(change);
        p.waits.push(
            serde_json::from_value(serde_json::json!({"kind": "step", "session_id": "yum",
                "title": "Look at it", "since": "2026-12-25T10:00:00Z"}))
            .unwrap(),
        );
    });
    s.until("the choice", |s| s.chosen() == "yum");
    s.plan.set_shown(false);
    pump_until_idle();
    assert_eq!(s.called(method::PLAN_SEEN), 0);
    s.close();
}

fn calm(data: &mut FakeData) {
    data.plan.as_mut().unwrap().waits.clear();
    for session in &mut data.sessions {
        session.state = SessionState::Done;
        (session.question, session.waiting_reason) = (None, None);
    }
}

fn step_wait(p: &mut switchyard_proto::Plan, session: &str) {
    p.waits.push(
        serde_json::from_value(serde_json::json!({"kind": "step", "session_id": session,
            "title": "Look at it", "since": "2026-12-25T10:00:00Z"}))
        .unwrap(),
    );
}

fn a_click_on_the_chosen_row_is_a_pick_too() {
    let s = busy(1200, None, calm);
    assert_eq!(s.chosen(), "all");
    let row = named(&s.root(), "sy-plan-agent:all")
        .downcast::<gtk::ListBoxRow>()
        .unwrap();
    s.list().emit_by_name::<()>("row-activated", &[&row]);
    pump_until_idle();
    assert_eq!(s.saved().as_deref(), Some("all"));
    s.change_plan(|p| step_wait(p, "yum"));
    s.until("the wait", |s| s.says("Look at it"));
    assert_eq!(s.chosen(), "all");
    s.close();
}

impl Screen {
    fn focus(&self) -> gtk::Widget {
        gtk::prelude::GtkWindowExt::focus(&self.window).expect("the focus")
    }

    fn on_page(&self, name: &str) -> gtk::Widget {
        named(&named(&self.root(), "sy-plan-agent-page"), name)
    }

    /// The button that opens the step of this line.
    fn own(&self, goal: &str, step: &str) -> gtk::Widget {
        named(
            &self.on_page(&format!("sy-plan-own:{goal}:{step}")),
            "sy-plan-open",
        )
    }

    fn grab(&self, widget: &gtk::Widget) {
        assert!(widget.grab_focus(), "{}", widget.widget_name());
        pump_until_idle();
    }
}

/// The menu key, on the widget that has the keyboard.
fn menu_key(from: &gtk::Widget) {
    let mut widget = Some(from.clone());
    while let Some(at) = widget {
        let controllers = at.observe_controllers();
        for i in 0..controllers.n_items() {
            let keys = controllers
                .item(i)
                .and_downcast::<gtk::EventControllerKey>();
            let taken = keys.is_some_and(|keys| {
                keys.emit_by_name::<bool>(
                    "key-pressed",
                    &[
                        &gtk::gdk::Key::Menu.into_glib(),
                        &0u32,
                        &gtk::gdk::ModifierType::empty(),
                    ],
                )
            });
            if taken {
                pump_until_idle();
                return;
            }
        }
        widget = at.parent();
    }
    panic!("no menu");
}

fn the_arrows_go_from_line_to_line() {
    let s = busy(1200, Some("helper"), |_| {});
    let answer = s.on_page("sy-plan-wait-action:question");
    let open = s.on_page("sy-plan-wait-action:step");
    let publish = s.own("notes", "final");
    let card = open
        .parent()
        .and_then(|holder| holder.parent())
        .expect("the card");
    let menu = all(&card, &|w| w.is::<gtk::MenuButton>() && w.is_mapped());
    let menu = menu[0].first_child().expect("its button");
    // From a button inside a line, on from that line.
    s.grab(&menu);
    assert!(s.plan.move_line(1));
    assert_eq!(s.focus(), publish);
    s.grab(&menu);
    assert!(s.plan.move_line(-1));
    assert_eq!(s.focus(), answer);
    // The menu key on a wait's card opens its menu.
    s.grab(&open);
    menu_key(&open);
    assert!(!all(&card, &|w| w.is::<gtk::Popover>() && w.is_mapped()).is_empty());
    s.close();
    // A card without a button is a line too.
    let s = busy(1200, Some("helper"), |data| {
        data.sessions[1].question = None;
        data.sessions[1].waiting_reason = Some(switchyard_proto::WaitingReason::Terminal);
    });
    s.grab(&s.on_page("sy-plan-wait-action:step"));
    assert!(s.plan.move_line(-1));
    assert!(s.focus().has_css_class("sy-plan-wait-card"));
    assert!(s.plan.move_line(1));
    assert_eq!(s.focus(), s.on_page("sy-plan-wait-action:step"));
    s.close();
}

fn the_menu_of_the_single_goal_has_its_goals_name() {
    let s = busy(1200, Some("helper"), |_| {});
    s.on_page("sy-plan-menu:notes");
    s.choose("timeline");
    s.on_page("sy-plan-menu:timeline");
    s.close();
}

fn focus_and_an_open_menu_stay_over_a_reading() {
    let s = busy(1200, Some("timeline"), |_| {});
    let line = s.own("timeline", "dark");
    s.grab(&line);
    menu_key(&line);
    let popover = all(&line, &|w| w.is::<gtk::Popover>());
    assert_eq!(popover.len(), 1);
    let popover = popover[0].clone().downcast::<gtk::Popover>().unwrap();
    s.change_plan(|p| p.groups[0].goals[4].steps[3].title = "Narrower".into());
    s.until("the new title", |s| s.says("Narrower"));
    assert!(popover.is_mapped(), "the menu stays open");
    popover.popdown();
    s.grab(&line);
    s.change_plan(|p| p.groups[0].goals[4].steps[3].title = "Narrowest".into());
    s.until("the newer title", |s| s.says("Narrowest"));
    assert_eq!(s.focus(), line);
    // The row and its menu go with the agent's page, and readings come on.
    menu_key(&line);
    s.choose("yum");
    s.change_plan(|p| p.groups[0].goals[1].steps[3].title = "Look once more".into());
    s.until("the next reading", |s| s.says("Look once more"));
    s.close();
}

fn a_long_plan_is_folded_and_unfolds_whole() {
    let s = busy(1200, Some("yum"), |data| {
        let goal = &mut data.plan.as_mut().unwrap().groups[0].goals[2];
        let step = goal.steps[0].clone();
        goal.steps = (0..300)
            .map(|i| {
                let mut step = step.clone();
                (step.id, step.title) = (format!("n{i}"), format!("Step {i}"));
                step
            })
            .collect();
    });
    assert!(s.says("297 more to come"));
    assert!(s.all("sy-plan-own:ship:n299").is_empty());
    s.click("sy-plan-more-next");
    assert_eq!(s.all("sy-plan-own:ship:n299").len(), 1);
    s.close();
}

fn the_keyboard_comes_to_the_list_when_the_plan_is_read() {
    let s = busy_unread(Some("yum"));
    s.page._core.data().failing_methods.clear();
    s.page.controller.load_plan();
    s.until("the agents", |s| !s.all("sy-plan-agent:yum").is_empty());
    assert_eq!(s.focus().widget_name(), "sy-plan-agent:yum");
    s.close();
}

fn all_agents_starts_at_the_top() {
    let s = busy_sized(1200, 300, Some("all"), |_| {});
    let top = s
        .plan
        .content()
        .ancestor(gtk::ScrolledWindow::static_type())
        .and_downcast::<gtk::ScrolledWindow>()
        .unwrap()
        .vadjustment();
    pump_until_idle();
    top.set_value(200.0);
    s.choose("yum");
    s.choose("all");
    assert_eq!(top.value(), 0.0);
    top.set_value(200.0);
    s.choose("yum");
    s.click("sy-plan-show-changes");
    assert_eq!(top.value(), 0.0);
    s.close();
}

fn words_beside_the_buttons_go_when_the_agent_is_left() {
    let s = busy(1200, Some("yum"), |_| {});
    let beside = |s: &Screen| s.words("sy-plan-agent-page").iter().any(|w| w == NOT_OPEN);
    s.click("sy-plan-ask-agent");
    assert!(beside(&s));
    s.choose("timeline");
    s.choose("yum");
    assert!(!beside(&s));
    s.click("sy-plan-ask-agent");
    s.plan.set_shown(false);
    s.plan.set_shown(true);
    s.until("shown again", |s| !s.all("sy-plan-agent:yum").is_empty());
    assert!(!beside(&s));
    s.close();
}

fn the_hidden_whole_plan_is_not_drawn_over_and_over() {
    let s = busy(1200, Some("yum"), |_| {});
    let drawn = |s: &Screen| {
        !all(&s.plan.content(), &|w| {
            w.downcast_ref::<gtk::Label>()
                .is_some_and(|l| l.text() == "Renamed")
        })
        .is_empty()
    };
    s.change_plan(|p| p.groups[0].goals[4].title = "Renamed".into());
    s.until("the reading", |s| {
        let plan = s.page.controller.snapshot().plan.unwrap();
        plan.groups[0].goals[4].title == "Renamed"
    });
    s.choose("timeline");
    assert!(!drawn(&s));
    s.choose("all");
    assert!(drawn(&s));
    s.close();
}

fn the_waits_buttons_line_up_and_the_footer_is_one_line() {
    let s = busy(1200, Some("helper"), |_| {});
    let answer = s.on_page("sy-plan-wait-action:question");
    let open = s.on_page("sy-plan-wait-action:step");
    let right = |w: &gtk::Widget| {
        let at = w.compute_bounds(&s.plan.root).unwrap();
        at.x() + at.width()
    };
    assert_eq!(right(&answer), right(&open));
    assert!(answer.has_css_class("suggested-action"));
    assert!(!open.has_css_class("suggested-action"));
    let middle = |w: &gtk::Widget| {
        let at = w.compute_bounds(&s.plan.root).unwrap();
        at.y() + at.height() / 2.0
    };
    let since = all(&s.root(), &|w| {
        w.is_mapped()
            && w.downcast_ref::<gtk::Label>()
                .is_some_and(|l| l.text().starts_with("Since you looked"))
    });
    let seen = named(&s.root(), "sy-plan-agent-seen");
    assert!(
        (middle(&since[0]) - middle(&seen)).abs() <= 1.0,
        "{} {}",
        middle(&since[0]),
        middle(&seen)
    );
    s.close();
}

fn a_card_that_takes_the_keyboard_has_a_name() {
    let s = busy(1200, Some("helper"), |data| {
        data.sessions[1].question = None;
        data.sessions[1].waiting_reason = Some(switchyard_proto::WaitingReason::Terminal);
    });
    s.grab(&s.on_page("sy-plan-wait-action:step"));
    assert!(s.plan.move_line(-1));
    assert!(named_for_readers(&s.focus()));
    s.close();
}

pub(crate) fn the_plan_screen() {
    the_waits_buttons_line_up_and_the_footer_is_one_line();
    a_card_that_takes_the_keyboard_has_a_name();
    a_click_on_the_chosen_row_is_a_pick_too();
    the_arrows_go_from_line_to_line();
    the_menu_of_the_single_goal_has_its_goals_name();
    focus_and_an_open_menu_stay_over_a_reading();
    a_long_plan_is_folded_and_unfolds_whole();
    the_keyboard_comes_to_the_list_when_the_plan_is_read();
    all_agents_starts_at_the_top();
    words_beside_the_buttons_go_when_the_agent_is_left();
    the_hidden_whole_plan_is_not_drawn_over_and_over();
    a_change_brought_while_one_agent_is_shown_is_not_marked_seen();
    a_reading_that_moves_the_choice_off_all_agents_marks_nothing();
    looking_at_single_agents_marks_nothing_as_seen();
    the_list_scrolls_to_the_choice_only_when_it_changes_or_the_screen_opens();
    the_screen_opens_on_the_agent_that_needs_you();
    an_agent_is_picked_and_its_page_says_only_its_own();
    a_narrow_page_picks_the_agent_from_a_drop_down();
    a_half_typed_line_is_not_sent_along();
    present_work_of_several_versions_is_on_the_first_screen();
    done_steps_of_a_goal_in_work_are_one_row();
    a_step_of_an_agent_that_is_gone_leads_nowhere();
    asked_twice_for_a_plan_it_asks_once();
    nothing_is_typed_when_the_agent_has_come_to_ask();
    a_plan_that_cannot_be_read_is_said_on_the_page();
    every_state_and_source_is_shown_and_no_percentage();
    what_is_unchanged_stays_where_it_is();
    a_click_leads_to_what_it_stands_for();
    the_owner_adds_a_goal_gives_it_an_agent_and_undoes_both();
    the_owners_word_about_a_step_is_set_from_its_menu();
    asking_for_a_plan_types_the_text();
    a_count_leads_to_its_steps();
    long_names_never_push_out_who_since_when_and_why();
    what_leads_nowhere_has_no_button_and_a_hidden_goal_is_shown();
    another_pull_request_opens_in_the_browser();
    a_notice_clicked_elsewhere_does_not_mark_it_seen();
    leaving_the_screen_marks_it_seen();
    the_screen_fits_a_narrow_window_and_shows_what_waits_first();
    a_long_plan_is_drawn_once_and_then_only_what_changes();
    the_sidebar_leads_there();
}
