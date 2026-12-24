//! The plan screen against the fake Core.

use crate::panel_tests::{all, named, Page};
use crate::plan::PlanView;
use crate::runterm::tests::{pump_until, pump_until_idle};
use adw::prelude::*;
use app_core::testing::{sample_plan, FakeData};
use gtk::glib;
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
    let scroll = all(&s.root(), &|w| w.is::<gtk::ScrolledWindow>())[0]
        .clone()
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
    for width in [1100, 360] {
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
    // What a window of 1360 by 1000 leaves beside the sidebar and under the header.
    let s = sized(1080, 950, |data| sample_plan(data, true));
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

pub(crate) fn the_plan_screen() {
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
