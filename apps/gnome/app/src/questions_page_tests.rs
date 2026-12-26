//! The Questions page in a real window with a real terminal, against the fake Core. Called from the
//! one test that owns GTK (`runterm::tests`).

use crate::answering::Answering;
use crate::ctx::Ctx;
use crate::panel_tests::{all, named};
use crate::questions_page::QuestionsPage;
use crate::runterm::tests::{pump_until, pump_until_idle, rig_with_agent};
use crate::terminal::Terminals;
use adw::prelude::*;
use app_core::controller::Controller;
use app_core::testing::{enable_questions, FakeCore, FakeData};
use gtk::{gdk, glib};
use std::rc::Rc;
use std::time::Duration;
use switchyard_proto::AgentKind;

struct Rig {
    core: FakeCore,
    controller: Controller,
    _ctx: Rc<Ctx>,
    terminals: Rc<Terminals>,
    page: Rc<QuestionsPage>,
    window: gtk::Window,
    dir: tempfile::TempDir,
}

/// The page with these agents of the demo's questions, asked in this order.
fn rig(ids: &[&str], edit: impl FnOnce(&mut FakeData)) -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let wanted: Vec<String> = ids.iter().map(|id| id.to_string()).collect();
    let (core, controller, ctx, _) = rig_with_agent(dir.path(), |data| {
        enable_questions(data);
        data.wanted_on_register = vec![];
        let mut sessions = vec![];
        for (at, id) in wanted.iter().enumerate() {
            let mut s = data
                .sessions
                .iter()
                .find(|s| &s.id == id)
                .expect("a session")
                .clone();
            if let Some(q) = &mut s.question {
                q.asked_at = chrono::Utc::now() - chrono::Duration::minutes(60 - at as i64);
            }
            sessions.push(s);
        }
        data.sessions = sessions;
        edit(data);
    });
    pump_until("the answers to be offered", || {
        controller.snapshot().answers_supported
    });
    let terminals = Terminals::new(ctx.clone());
    let answering = Answering::new(ctx.clone(), terminals.clone());
    let page = QuestionsPage::new(ctx.clone(), answering);
    let window = gtk::Window::new();
    window.set_default_size(1000, 800);
    window.set_child(Some(&page.root));
    page.attach_keys(&window);
    window.present();
    page.refresh(&controller.snapshot());
    page.entered();
    pump_until("the page to be on screen", || page.root.is_mapped());
    pump_until_idle();
    Rig {
        core,
        controller,
        _ctx: ctx,
        terminals,
        page,
        window,
        dir,
    }
}

impl Rig {
    fn root(&self) -> gtk::Widget {
        self.page.root.clone().upcast()
    }

    fn follow(&self, what: &str, mut done: impl FnMut(&Rig) -> bool) {
        pump_until(what, || {
            self.page.refresh(&self.controller.snapshot());
            done(self)
        });
        // Core's news can arrive between the drawing and the look: draw what was seen.
        self.page.refresh(&self.controller.snapshot());
        pump_until_idle();
    }

    fn says(&self, text: &str) -> bool {
        all(&self.root(), &|w| w.is::<gtk::Label>() && w.is_mapped())
            .into_iter()
            .any(|w| w.downcast::<gtk::Label>().unwrap().text() == text)
    }

    fn mapped(&self, name: &str) -> Vec<gtk::Widget> {
        all(&self.root(), &|w| w.widget_name() == name && w.is_mapped())
    }

    /// The agent whose question is open.
    fn open_one(&self) -> String {
        let cards = self.mapped("sy-q-open");
        assert_eq!(cards.len(), 1, "one question is open");
        named(&cards[0], "sy-q-name")
            .downcast::<gtk::Label>()
            .unwrap()
            .text()
            .to_string()
    }

    fn lines(&self) -> usize {
        self.mapped("sy-q-line").len()
    }

    fn keys(&self) -> gtk::EventControllerKey {
        let controllers = self.window.observe_controllers();
        (0..controllers.n_items())
            .filter_map(|i| controllers.item(i))
            .filter_map(|c| c.downcast::<gtk::EventControllerKey>().ok())
            .find(|c| c.name().as_deref() == Some("sy-questions-keys"))
            .expect("the page's keys")
    }

    fn key_down(&self, key: gdk::Key, code: u32) -> bool {
        self.keys().emit_by_name::<bool>(
            "key-pressed",
            &[
                &glib::translate::IntoGlib::into_glib(key),
                &code,
                &gdk::ModifierType::empty(),
            ],
        )
    }

    fn key_up(&self, key: gdk::Key, code: u32) {
        self.keys().emit_by_name::<()>(
            "key-released",
            &[
                &glib::translate::IntoGlib::into_glib(key),
                &code,
                &gdk::ModifierType::empty(),
            ],
        );
    }

    fn tap(&self, key: gdk::Key, code: u32) {
        self.key_down(key, code);
        self.key_up(key, code);
        pump_until_idle();
    }

    fn answered(&self) -> Vec<String> {
        self.core
            .data()
            .answers
            .iter()
            .map(|a| a.0.clone())
            .collect()
    }

    /// Long enough for a question that came up by itself to take keys.
    fn settle(&self) {
        let until = std::time::Instant::now() + Duration::from_millis(650);
        pump_until("the question to settle", || {
            std::time::Instant::now() >= until
        });
    }

    fn close(self) {
        self.window.destroy();
        self.controller.stop();
    }
}

const Y: u32 = 29;
const N: u32 = 57;

pub(crate) fn the_questions_page() {
    the_oldest_is_open_the_others_are_lines_and_finished_turns_wait_closed();
    y_answers_and_a_key_held_down_does_not_answer_the_next();
    an_agent_whose_terminal_is_not_shown_is_typed_into();
    where_typing_is_needed_and_no_terminal_runs_here_the_agent_is_opened();
    words_typed_for_a_question_that_ended_answer_nothing_and_are_kept();
    a_terminal_that_starts_later_brings_the_field();
    a_key_released_elsewhere_is_not_held_for_ever();
    the_command_box_is_left_to_right_whatever_its_first_letter();
}

fn the_command_box_is_left_to_right_whatever_its_first_letter() {
    let detail = "שלום && ls -la";
    let rig = rig(&["q-command"], |data| {
        let session = data
            .sessions
            .iter_mut()
            .find(|s| s.id == "q-command")
            .expect("a session");
        session.question.as_mut().expect("a question").detail = Some(detail.into());
    });
    let boxes = all(&rig.root(), &|w| {
        w.has_css_class("sy-ask-box") && w.is_mapped()
    });
    assert_eq!(boxes.len(), 1, "the command box is on screen");
    let label = boxes[0].clone().downcast::<gtk::Label>().unwrap();
    assert_eq!(label.text(), detail, "the copied text is the text");
    assert_eq!(label.xalign(), 0.0, "aligned left");
    // Left to right: the first letter sits left of the Latin words after it.
    let layout = label.layout();
    let first = layout.index_to_pos(0).x();
    let latin = layout.index_to_pos(detail.find("ls").unwrap() as i32).x();
    assert!(first < latin, "laid out left to right: {first} < {latin}");
    rig.close();
}

fn a_key_released_elsewhere_is_not_held_for_ever() {
    let rig = rig(&["q-command"], |_| {});
    rig.settle();
    // Down here; the window loses the keyboard before it comes up.
    assert!(rig.key_down(gdk::Key::s, 39));
    let other = gtk::Window::new();
    other.present();
    pump_until("the other window", || !rig.window.is_active());
    other.destroy();
    rig.window.present();
    pump_until("this window again", || rig.window.is_active());
    rig.settle();
    rig.tap(gdk::Key::y, 39);
    pump_until("the answer", || rig.answered() == ["q-command"]);
    rig.close();
}

fn a_terminal_that_starts_later_brings_the_field() {
    let rig = rig(&["q-command"], |_| {});
    assert!(rig.mapped("sy-ask-field").is_empty());
    let session = rig.controller.snapshot().agents["q-command"].clone();
    rig.terminals.show(&session, false);
    rig.terminals.run_for_test("q-command", vec!["cat".into()]);
    // Nothing new comes from Core: the start of the program alone has to show it.
    pump_until("the field", || !rig.mapped("sy-ask-field").is_empty());
    rig.close();
}

fn words_typed_for_a_question_that_ended_answer_nothing_and_are_kept() {
    let rig = rig(&["q-message"], |_| {});
    let session = rig.controller.snapshot().agents["q-message"].clone();
    rig.terminals.show(&session, false);
    rig.terminals.run_for_test("q-message", vec!["cat".into()]);
    rig.follow("the program", |r| {
        r.terminals.typable("q-message").is_some()
    });
    rig.settle();
    rig.tap(gdk::Key::t, 28);
    let field = || {
        named(&rig.root(), "sy-ask-field")
            .downcast::<gtk::TextView>()
            .unwrap()
    };
    assert!(field().has_focus());
    rig.tap(gdk::Key::a, 38);
    field().buffer().set_text("use the small one");
    pump_until_idle();

    // It ends elsewhere, and another takes its place.
    {
        let mut data = rig.core.data();
        let session = data
            .sessions
            .iter_mut()
            .find(|s| s.id == "q-message")
            .unwrap();
        session.question.as_mut().unwrap().id = "another".into();
        rig.core
            .push_event(&switchyard_proto::Event::SessionChanged(session.clone()));
    }
    rig.follow("the next question", |r| {
        r.controller.snapshot().agents["q-message"]
            .question
            .as_ref()
            .is_some_and(|q| q.id == "another")
    });
    rig.settle();
    assert!(!field().has_focus(), "it takes no text by itself");
    // The words go on: none of them does anything, the ones that lead into the field included.
    // The last one was typed a moment ago, however long the drawing took.
    rig.page.typed_now();
    assert!(rig.key_down(gdk::Key::t, 28));
    rig.key_up(gdk::Key::t, 28);
    assert!(rig.key_down(gdk::Key::Tab, 23));
    rig.key_up(gdk::Key::Tab, 23);
    rig.tap(gdk::Key::y, Y);
    assert!(!field().has_focus() && rig.answered().is_empty());
    let until = std::time::Instant::now() + Duration::from_millis(2_200);
    pump_until("the pause to pass", || std::time::Instant::now() >= until);
    rig.tap(gdk::Key::t, 28);
    assert!(field().has_focus());
    // What was typed waits under the finished turn, not under this question.
    let buffer = field().buffer();
    assert_eq!(buffer.char_count(), 0);
    rig.close();
}

fn the_oldest_is_open_the_others_are_lines_and_finished_turns_wait_closed() {
    let rig = rig(&["q-command", "q-choice", "q-finished", "q-plan"], |_| {});
    assert!(rig.says("3 questions for you") && rig.says("1 of 3"));
    assert_eq!(rig.open_one(), "Create the dev DocumentDB cluster");
    assert_eq!(rig.lines(), 2);
    assert_eq!(rig.mapped("sy-ask-answer-0").len(), 1, "yes");
    // What has to be typed is not offered: no terminal runs here.
    assert!(rig.mapped("sy-ask-field").is_empty());
    assert!(rig.says("Finished, your turn"));
    named(&rig.root(), "sy-q-finished")
        .downcast::<gtk::Button>()
        .unwrap()
        .emit_clicked();
    pump_until_idle();
    assert_eq!(rig.mapped("sy-q-done").len(), 1);
    assert_eq!(
        rig.mapped("sy-q-open-agent-here").len(),
        1,
        "typing needs it"
    );

    // A line opens its question.
    rig.mapped("sy-q-line")[0]
        .clone()
        .downcast::<gtk::Button>()
        .unwrap()
        .emit_clicked();
    pump_until_idle();
    assert_eq!(rig.open_one(), "Move dev Mongo");
    rig.close();

    let empty = self::rig(&["q-finished"], |_| {});
    assert!(empty.says("Nobody asks you anything."));
    empty.close();
}

fn y_answers_and_a_key_held_down_does_not_answer_the_next() {
    let rig = rig(&["q-command", "q-edit", "q-plan"], |_| {});
    rig.settle();
    assert!(rig.key_down(gdk::Key::y, Y), "the page takes it");
    rig.follow("the next question", |r| {
        r.open_one() == "Raise the node group size"
    });
    // Still down, long after the next one came.
    rig.settle();
    rig.key_down(gdk::Key::y, Y);
    pump_until_idle();
    assert_eq!(rig.answered(), ["q-command"]);
    rig.key_up(gdk::Key::y, Y);
    rig.tap(gdk::Key::n, N);
    rig.follow("the plan", |r| {
        r.open_one() == "Rotate the Jenkins certificates"
    });
    assert_eq!(rig.answered(), ["q-command", "q-edit"]);
    // At once after it came: not yet.
    rig.tap(gdk::Key::y, Y);
    assert_eq!(rig.answered().len(), 2);
    rig.settle();
    rig.tap(gdk::Key::y, Y);
    rig.follow("the plan answered", |r| r.answered().len() == 3);
    assert_eq!(
        rig.core.data().answers[2].2,
        serde_json::json!({"yes": {}}),
        "asking about edits"
    );
    rig.close();
}

fn an_agent_whose_terminal_is_not_shown_is_typed_into() {
    let rig = rig(&["q-message"], |_| {});
    let file = rig.dir.path().join("typed");
    let script = format!(
        "printf '\\033[?2004h'; stty raw -echo; printf ready; exec cat > '{}'",
        file.display()
    );
    let session = rig.controller.snapshot().agents["q-message"].clone();
    rig.terminals.show(&session, false);
    rig.terminals
        .run_for_test("q-message", vec!["bash".into(), "-c".into(), script]);
    rig.follow("the program", |_| file.exists());
    assert!(!rig.terminals.typable("q-message").unwrap().is_mapped());

    // T goes to the field, where letters are text.
    rig.settle();
    rig.tap(gdk::Key::t, 28);
    let field = named(&rig.root(), "sy-ask-field")
        .downcast::<gtk::TextView>()
        .unwrap();
    assert!(field.has_focus());
    assert!(!rig.key_down(gdk::Key::y, Y), "a letter is text there");
    rig.key_up(gdk::Key::y, Y);
    field.buffer().set_text("apply it");
    pump_until_idle();
    named(&rig.root(), "sy-ask-send")
        .downcast::<gtk::Button>()
        .unwrap()
        .emit_clicked();
    rig.follow("the answer in the terminal", |_| {
        std::fs::read_to_string(&file).is_ok_and(|t| t.contains("apply it") && t.ends_with('\r'))
    });
    assert_eq!(rig.answered(), ["q-message"]);
    rig.close();
}

fn where_typing_is_needed_and_no_terminal_runs_here_the_agent_is_opened() {
    let rig = rig(&["q-command"], |data| {
        data.sessions[0].agent = AgentKind::Codex;
    });
    assert_eq!(rig.mapped("sy-q-open-agent-here").len(), 1);
    assert!(rig.mapped("sy-ask-answer-0").is_empty());
    assert!(rig.mapped("sy-ask-field").is_empty());
    rig.settle();
    rig.tap(gdk::Key::y, Y);
    assert!(rig.answered().is_empty());
    rig.close();

    // Claude's waiting hook takes yes and no without a terminal.
    let rig = self::rig(&["q-command"], |_| {});
    assert!(rig.mapped("sy-q-open-agent-here").is_empty());
    assert!(rig.mapped("sy-ask-answer-0")[0].is_sensitive());
    rig.close();
}
