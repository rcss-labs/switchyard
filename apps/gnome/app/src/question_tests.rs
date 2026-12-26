//! The orange bar and its dropdown on the agent page, in a real window with a real terminal against
//! the fake Core. Called from the one test that owns GTK (`runterm::tests`).

use crate::panel_tests::{all, named, running_terminal, Page};
use crate::runterm::tests::{pump_until, pump_until_idle};
use adw::prelude::*;
use app_core::panel::Panel;
use app_core::testing::{enable_questions, FakeData};
use gtk::{gdk, glib};
use std::cell::RefCell;
use std::time::Duration;
use switchyard_proto::Question;
use vte::prelude::*;

/// The page of one agent of the demo's questions.
fn page(id: &str, width: i32, edit: impl FnOnce(&mut FakeData)) -> Page {
    let page = Page::new(width, |data| {
        enable_questions(data);
        data.wanted_on_register = vec![];
        let at = data
            .sessions
            .iter()
            .position(|s| s.id == id)
            .expect("a session");
        data.sessions.swap(0, at);
        edit(data);
    });
    pump_until("the answers to be offered", || {
        page.controller.snapshot().answers_supported
    });
    page.view.refresh(&page.controller.snapshot());
    pump_until_idle();
    page
}

/// Follows Core as the window does, until `done`.
fn follow(page: &Page, what: &str, mut done: impl FnMut() -> bool) {
    pump_until(what, || {
        page.view.refresh(&page.controller.snapshot());
        done()
    });
    pump_until_idle();
}

fn mapped(page: &Page, name: &str) -> Option<gtk::Widget> {
    all(&page.root(), &|w| w.widget_name() == name && w.is_mapped())
        .into_iter()
        .next()
}

fn says(page: &Page, text: &str) -> bool {
    all(&page.root(), &|w| w.is::<gtk::Label>() && w.is_mapped())
        .into_iter()
        .any(|w| w.downcast::<gtk::Label>().unwrap().text() == text)
}

fn open(page: &Page) {
    page.click("sy-ask-bar");
    assert!(
        mapped(page, "sy-ask-card").is_some(),
        "the dropdown is open"
    );
}

fn text_of(page: &Page, name: &str) -> gtk::TextBuffer {
    named(&page.root(), name)
        .downcast::<gtk::TextView>()
        .expect("a field")
        .buffer()
}

fn contents_of(page: &Page, name: &str) -> String {
    let buffer = text_of(page, name);
    let (start, end) = buffer.bounds();
    buffer.text(&start, &end, false).to_string()
}

fn answers(page: &Page) -> Vec<(String, Option<String>, serde_json::Value)> {
    page._core.data().answers.clone()
}

fn press(widget: &impl IsA<gtk::Widget>, key: gdk::Key) {
    let controllers = widget.observe_controllers();
    for keys in (0..controllers.n_items())
        .filter_map(|i| controllers.item(i))
        .filter_map(|c| c.downcast::<gtk::EventControllerKey>().ok())
    {
        keys.emit_by_name::<bool>(
            "key-pressed",
            &[
                &glib::translate::IntoGlib::into_glib(key),
                &0u32,
                &gdk::ModifierType::empty(),
            ],
        );
    }
}

/// A program like a CLI at its prompt: it asks for bracketed pastes and keeps what it is given.
fn keeping(page: &Page, id: &str, file: &std::path::Path) -> vte::Terminal {
    let script = format!(
        "printf '\\033[?2004h'; stty raw -echo; printf ready; exec cat > '{}'",
        file.display()
    );
    page.terminals
        .run_for_test(id, vec!["bash".into(), "-c".into(), script]);
    pump_until("the program to be ready", || file.exists());
    pump_until_idle();
    page.terminals.typable(id).expect("a terminal")
}

fn read(file: &std::path::Path) -> String {
    String::from_utf8_lossy(&std::fs::read(file).unwrap_or_default()).into_owned()
}

pub(crate) fn the_orange_bar_and_its_dropdown() {
    the_dropdown_lies_over_the_terminal();
    a_field_of_the_dropdown_is_freed_with_it();
    the_keyboard_goes_to_the_bar_when_the_question_ends_elsewhere();
    a_failed_answer_does_not_open_a_closed_dropdown();
    an_answer_does_not_go_to_the_question_that_took_its_place();
    a_codex_key_is_not_sent_for_the_question_that_took_its_place();
    an_own_answer_has_a_field_to_type_in();
    a_short_dropdown_shows_all_it_says();
    the_field_below_the_question_grows_with_its_lines();
    what_is_clicked_and_typed_reaches_core_and_the_terminal();
    nothing_is_typed_into_another_terminal();
    the_next_question_follows_an_answer();
    a_codex_key_waits_for_its_dialog();
    return_sends_and_shift_return_does_not();
    show_in_terminal_finds_the_question();
    an_older_core_has_the_words_only();
    a_finished_turn_is_teal_until_the_agent_asks_again();
}

fn the_dropdown_lies_over_the_terminal() {
    let page = page("q-long", 1200, |data| {
        let q = data.sessions[0].question.as_mut().unwrap();
        q.title = "Wants to <b>run</b> & more".into();
        q.text = "<span size='99999'>not markup</span>".into();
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
    assert!(says(&page, "Wants to <b>run</b> & more"), "plain text");
    assert!(
        mapped(&page, "sy-ask-card").is_none(),
        "not opened by itself"
    );
    open(&page);
    assert!(says(&page, "<span size='99999'>not markup</span>"));
    assert_eq!(size(), before, "the terminal keeps its size");
    let area = page.bounds(&page.terminals.root);
    let card = page.bounds(&mapped(&page, "sy-ask-card").unwrap());
    assert_eq!(
        (card.0, card.1, card.2),
        (area.0, area.1, area.2),
        "from the bar down"
    );
    assert!(
        card.3 <= area.3 * 60 / 100 && card.3 > area.3 / 2,
        "{card:?} in {area:?}"
    );
    for name in ["sy-ask-answer-0", "sy-ask-field", "sy-ask-show"] {
        let at = page.bounds(&named(&page.root(), name));
        assert!(
            at.1 + at.3 <= card.1 + card.3,
            "{name} stays in view: {at:?}"
        );
    }

    // Never together with the side panel.
    page.click("sy-panel-info");
    assert!(mapped(&page, "sy-ask-card").is_none());
    assert!(page.card().is_mapped());
    open(&page);
    pump_until("the panel to go", || !page.card().is_mapped());
    assert_eq!(size(), before);

    // Escape in the dropdown closes it; what was typed stays with the question.
    text_of(&page, "sy-ask-field").set_text("half a sentence");
    press(&mapped(&page, "sy-ask-card").unwrap(), gdk::Key::Escape);
    pump_until_idle();
    assert!(mapped(&page, "sy-ask-card").is_none());
    assert!(
        page.focus_is_in(&terminal),
        "typing goes to the agent again"
    );
    open(&page);
    let field = text_of(&page, "sy-ask-field");
    let (from, to) = field.bounds();
    assert_eq!(field.text(&from, &to, false), "half a sentence");

    // Another agent: closed.
    page.view
        .select("q-plan", None, &page.controller.snapshot());
    pump_until_idle();
    assert!(mapped(&page, "sy-ask-card").is_none());
    assert!(says(&page, "Has a plan for you"));
    page.close();
}

fn what_is_clicked_and_typed_reaches_core_and_the_terminal() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("typed");
    let first: RefCell<Option<Question>> = RefCell::new(None);
    let page = page("q-command", 1200, |data| {
        *first.borrow_mut() = data.sessions[0].question.clone();
    });
    let terminal = keeping(&page, "q-command", &file);

    // Enter in the terminal answers a permission there, and Core is told once.
    press(&terminal, gdk::Key::a);
    press(&terminal, gdk::Key::Return);
    press(&terminal, gdk::Key::y);
    follow(&page, "Core to be told", || !answers(&page).is_empty());
    assert_eq!(answers(&page).len(), 1);
    assert_eq!(answers(&page)[0].2, serde_json::json!({"in_terminal": {}}));
    follow(&page, "the bar to go", || {
        mapped(&page, "sy-ask-bar").is_none()
    });

    // Asked again: a click is answered through the hook, nothing is typed.
    let ask = |id: &str| {
        let mut data = page._core.data();
        let s = data
            .sessions
            .iter_mut()
            .find(|s| s.id == "q-command")
            .unwrap();
        s.state = switchyard_proto::SessionState::WaitingOnMe;
        s.waiting_reason = Some(switchyard_proto::WaitingReason::Terminal);
        let mut q = first.borrow().clone().unwrap();
        q.id = id.into();
        s.question = Some(q);
        let event = switchyard_proto::Event::SessionChanged(s.clone());
        drop(data);
        page._core.push_event(&event);
    };
    ask("again");
    follow(&page, "the next question", || {
        mapped(&page, "sy-ask-bar").is_some()
    });
    open(&page);
    page.click("sy-ask-answer-0");
    follow(&page, "the answer", || answers(&page).len() == 2);
    assert_eq!(answers(&page)[1].1.as_deref(), Some("again"));
    assert_eq!(answers(&page)[1].2, serde_json::json!({"yes": {}}));
    follow(&page, "the dropdown to close", || {
        mapped(&page, "sy-ask-card").is_none()
    });
    assert_eq!(read(&file), "", "Claude is answered through its hook");

    // Text: typed as one paste once the agent is at its prompt, then Enter; and no key press of the
    // owner as far as Core is told.
    ask("third");
    follow(&page, "the third question", || {
        mapped(&page, "sy-ask-bar").is_some()
    });
    open(&page);
    text_of(&page, "sy-ask-field").set_text("use find\ninstead");
    page.click("sy-ask-send");
    follow(&page, "the text to be typed", || {
        read(&file).ends_with('\r') && read(&file).contains("instead")
    });
    assert_eq!(read(&file), "\x1b[200~use find\rinstead\x1b[201~\r");
    pump_for(&page, Duration::from_millis(200));
    assert_eq!(answers(&page).len(), 3, "{:?}", answers(&page));
    page.close();
}

fn pump_for(page: &Page, long: Duration) {
    let end = std::time::Instant::now() + long;
    follow(page, "a moment", || std::time::Instant::now() >= end);
}

fn nothing_is_typed_into_another_terminal() {
    let dir = tempfile::tempdir().unwrap();
    let (asked, other) = (dir.path().join("asked"), dir.path().join("other"));
    let page = page("q-message", 1200, |_| {});
    keeping(&page, "q-message", &asked);
    // The owner looks at another agent at once, before Core has answered.
    page.view
        .select("q-plan", None, &page.controller.snapshot());
    pump_until_idle();
    keeping(&page, "q-plan", &other);
    page.view
        .select("q-message", None, &page.controller.snapshot());
    pump_until_idle();
    open(&page);
    named(&page.root(), "sy-ask-answer-0")
        .downcast::<gtk::Button>()
        .unwrap()
        .emit_clicked();
    page.view
        .select("q-plan", None, &page.controller.snapshot());
    follow(&page, "the answer to be typed", || {
        read(&asked).ends_with('\r')
    });
    assert_eq!(read(&asked), "\x1b[200~yes\x1b[201~\r");
    assert_eq!(read(&other), "");
    page.close();
}

fn show_in_terminal_finds_the_question() {
    let page = page("q-message", 1200, |_| {});
    let title = "Should I apply it to the dev account now?";
    let script = String::from(
        "for i in $(seq 200); do echo line $i; done; printf '  Should I apply it to the dev\\n  account now?\\n'; for i in $(seq 200); do echo later $i; done; exec sleep 60"
    );
    page.terminals
        .run_for_test("q-message", vec!["bash".into(), "-c".into(), script]);
    pump_until("the terminal", || {
        page.terminals.typable("q-message").is_some()
    });
    let terminal = page.terminals.typable("q-message").unwrap();
    let adjustment = terminal.vadjustment().unwrap();
    pump_until("the output", || {
        adjustment.upper() - adjustment.lower() >= 400.0
    });
    pump_until_idle();
    assert!(says(&page, title));
    open(&page);
    page.click("sy-ask-show");
    assert!(mapped(&page, "sy-ask-card").is_none());
    assert!(page.focus_is_in(&terminal));
    assert_eq!(
        adjustment.value() - adjustment.lower(),
        200.0,
        "the line it begins on"
    );

    // A dialog is on the last screen.
    adjustment.set_value(adjustment.lower());
    {
        let mut data = page._core.data();
        let s = data
            .sessions
            .iter_mut()
            .find(|s| s.id == "q-message")
            .unwrap();
        let q = s.question.as_mut().unwrap();
        q.kind = switchyard_proto::QuestionKind::Permission;
        q.id = "dialog".into();
        let event = switchyard_proto::Event::SessionChanged(s.clone());
        drop(data);
        page._core.push_event(&event);
    }
    follow(&page, "the dialog", || {
        page.controller.snapshot().agents["q-message"]
            .question
            .as_ref()
            .is_some_and(|q| q.id == "dialog")
    });
    open(&page);
    page.click("sy-ask-show");
    assert_eq!(
        adjustment.value(),
        adjustment.upper() - adjustment.page_size()
    );
    page.close();
}

fn an_older_core_has_the_words_only() {
    let old = Page::new(1200, |data| {
        enable_questions(data);
        data.wanted_on_register = vec![];
        data.answers_supported = false;
    });
    old.view.refresh(&old.controller.snapshot());
    pump_until_idle();
    let bar = mapped(&old, "sy-ask-bar").expect("the bar");
    assert!(!bar.is::<gtk::Button>(), "nothing to press");
    assert!(says(&old, "Wants to run a command"));
    old.view.open_question();
    pump_until_idle();
    assert!(mapped(&old, "sy-ask-card").is_none());
    old.view
        .select(&old.id, Some(Panel::Info), &old.controller.snapshot());
    pump_until_idle();
    old.close();
}

fn the_next_question_follows_an_answer() {
    let permission = |id: &str, position: u32| Question {
        id: id.into(),
        position,
        count: 3,
        ..enabled_question("q-command")
    };
    let page = page("q-command", 1200, |data| {
        data.sessions[0].question = Some(permission("first", 1));
        data.queued_questions.insert(
            "q-command".into(),
            vec![permission("second", 2), permission("third", 3)],
        );
    });
    let terminal = running_terminal(&page);
    open(&page);
    assert!(says(&page, "1 of 3"));
    text_of(&page, "sy-ask-field").set_text("only for the first");

    // Return is down while the next question appears.
    let card = mapped(&page, "sy-ask-card").unwrap();
    assert!(!key_down(&card, gdk::Key::Return));
    page.click("sy-ask-answer-0");
    // Not `follow`, which lets time pass: what comes next is a double click's second click.
    pump_until("the next question", || {
        page.view.refresh(&page.controller.snapshot());
        says(&page, "2 of 3")
    });
    named(&page.root(), "sy-ask-answer-0")
        .downcast::<gtk::Button>()
        .unwrap()
        .emit_clicked();
    pump_until_idle();
    assert!(mapped(&page, "sy-ask-card").is_some(), "the dropdown stays");
    let field = text_of(&page, "sy-ask-field");
    assert_eq!(field.char_count(), 0, "nothing typed is carried over");

    // The second click of a double click, and a Return that is still held, answer nothing.
    assert_eq!(answers(&page).len(), 1);
    pump_for(&page, Duration::from_millis(600));
    assert!(
        key_down(&card, gdk::Key::Return),
        "held since before: swallowed"
    );
    key_up(&card, gdk::Key::Return);
    assert!(!key_down(&card, gdk::Key::Return), "a new press works");
    key_up(&card, gdk::Key::Return);

    // A failure that was read in the dropdown does not follow to the next question.
    page._core.data().answer_failure = Some((-32603, "Core is not connected".into()));
    page.click("sy-ask-answer-0");
    follow(&page, "the failure", || {
        mapped(&page, "sy-ask-note").is_some()
    });
    page._core.data().answer_failure = None;
    page.click("sy-ask-answer-0");
    follow(&page, "the last question", || says(&page, "3 of 3"));
    assert!(mapped(&page, "sy-ask-note").is_none(), "no old sentence");

    // After the last one it closes, and a later question does not open it.
    pump_for(&page, Duration::from_millis(600));
    page.click("sy-ask-answer-0");
    follow(&page, "the dropdown to close", || {
        mapped(&page, "sy-ask-card").is_none()
    });
    assert!(page.focus_is_in(&terminal));
    ask_again(&page, permission("later", 1));
    follow(&page, "the later question", || {
        mapped(&page, "sy-ask-bar").is_some()
    });
    assert!(mapped(&page, "sy-ask-card").is_none());

    // A question that goes without an answer from here closes it, next one waiting or not.
    open(&page);
    ask_again(&page, permission("another", 1));
    follow(&page, "the dropdown to close", || {
        mapped(&page, "sy-ask-card").is_none()
    });
    page.close();
}

/// The bar and, once opened, the dropdown: teal with a check mark, or not.
fn looks_finished(page: &Page, finished: bool) {
    let bar = mapped(page, "sy-ask-bar").expect("the bar");
    assert_eq!(bar.has_css_class("finished"), finished, "the bar");
    let icon = all(&bar, &|w| w.is::<gtk::Image>())
        .into_iter()
        .next()
        .and_downcast::<gtk::Image>()
        .expect("its icon");
    assert_eq!(
        icon.icon_name().as_deref(),
        Some(if finished {
            "object-select-symbolic"
        } else {
            "dialog-question-symbolic"
        })
    );
    open(page);
    let card = mapped(page, "sy-ask-card").unwrap();
    assert_eq!(card.has_css_class("finished"), finished, "the dropdown");
    page.click("sy-ask-bar");
}

fn a_finished_turn_is_teal_until_the_agent_asks_again() {
    let page = page("q-finished", 1200, |_| {});
    looks_finished(&page, true);

    ask_again(&page, enabled_question("q-command"));
    follow(&page, "the question", || {
        says(&page, "Wants to run a command")
    });
    looks_finished(&page, false);

    let mut data = page._core.data();
    let s = data.sessions.iter_mut().find(|s| s.id == page.id).unwrap();
    s.waiting_reason = Some(switchyard_proto::WaitingReason::Question);
    s.question = None;
    let event = switchyard_proto::Event::SessionChanged(s.clone());
    drop(data);
    page._core.push_event(&event);
    follow(&page, "the finished turn", || {
        says(&page, "Finished, your turn")
    });
    looks_finished(&page, true);
    page.close();
}

fn enabled_question(id: &str) -> Question {
    let mut data = app_core::testing::sample_data();
    enable_questions(&mut data);
    let session = data.sessions.into_iter().find(|s| s.id == id).unwrap();
    session.question.unwrap()
}

fn ask_again(page: &Page, question: Question) {
    let mut data = page._core.data();
    let s = data.sessions.iter_mut().find(|s| s.id == page.id).unwrap();
    s.state = switchyard_proto::SessionState::WaitingOnMe;
    s.waiting_reason = Some(switchyard_proto::WaitingReason::Terminal);
    s.question = Some(question);
    let event = switchyard_proto::Event::SessionChanged(s.clone());
    drop(data);
    page._core.push_event(&event);
}

/// A key going down on `widget`; true when it was swallowed there.
fn key_down(widget: &impl IsA<gtk::Widget>, key: gdk::Key) -> bool {
    key_events(widget, |keys| {
        keys.emit_by_name::<bool>(
            "key-pressed",
            &[
                &glib::translate::IntoGlib::into_glib(key),
                &0u32,
                &gdk::ModifierType::empty(),
            ],
        )
    })
}

fn key_up(widget: &impl IsA<gtk::Widget>, key: gdk::Key) {
    key_events(widget, |keys| {
        keys.emit_by_name::<()>(
            "key-released",
            &[
                &glib::translate::IntoGlib::into_glib(key),
                &0u32,
                &gdk::ModifierType::empty(),
            ],
        );
        false
    });
}

fn key_events(
    widget: &impl IsA<gtk::Widget>,
    mut send: impl FnMut(&gtk::EventControllerKey) -> bool,
) -> bool {
    let controllers = widget.observe_controllers();
    let mut stopped = false;
    for keys in (0..controllers.n_items())
        .filter_map(|i| controllers.item(i))
        .filter_map(|c| c.downcast::<gtk::EventControllerKey>().ok())
    {
        stopped |= send(&keys);
    }
    stopped
}

/// A Codex agent: it asks, and its dialog comes when `dialog` exists.
fn codex_asking(id: &str, dir: &std::path::Path) -> (Page, vte::Terminal) {
    let page = page(id, 1200, |data| {
        data.sessions[0].agent = switchyard_proto::AgentKind::Codex;
        data.sessions[0].question.as_mut().unwrap().dialog = Some("esc to cancel".into());
        data.sessions[0].question.as_mut().unwrap().dialog_command =
            Some("aws docdb create-db-cluster --db-cluster-identifier dev-docdb".into());
    });
    let script = format!(
        "stty raw -echo; printf 'Esc to cancel\\r\\n1\\r\\n2\\r\\n3\\r\\n4\\r\\n5\\r\\n'; : > '{0}/ready'; (while [ ! -e '{0}/other' ] && [ ! -e '{0}/dialog' ]; do sleep 0.05; done; [ -e '{0}/other' ] && printf '$ rm -rf build\\r\\nesc to cancel\\r\\n'; while [ ! -e '{0}/dialog' ]; do sleep 0.05; done; printf '\\033[2J\\033[H$ aws docdb create-db-cluster --db-cluster\\r\\n-identifier dev-docdb (esc to\\r\\ncancel)\\r\\n') & exec cat > '{0}/typed'",
        dir.display()
    );
    page.terminals
        .run_for_test(id, vec!["bash".into(), "-c".into(), script]);
    pump_until("the program", || dir.join("ready").exists());
    pump_until_idle();
    let terminal = page.terminals.typable(id).expect("a terminal");
    (page, terminal)
}

fn a_codex_key_waits_for_its_dialog() {
    let dir = tempfile::tempdir().unwrap();
    let (page, terminal) = codex_asking("q-command", dir.path());
    let typed = dir.path().join("typed");
    // A key before the dialog answers nothing.
    press(&terminal, gdk::Key::y);
    open(&page);
    page.click("sy-ask-answer-0");
    pump_for(&page, Duration::from_millis(800));
    assert!(answers(&page).is_empty(), "{:?}", answers(&page));
    assert!(says(&page, "Sending…"));
    assert_eq!(read(&typed), "");
    // Another question's dialog first: not this answer's, and no key of the owner counts there.
    std::fs::write(dir.path().join("other"), "").unwrap();
    pump_for(&page, Duration::from_millis(500));
    press(&terminal, gdk::Key::y);
    pump_for(&page, Duration::from_millis(300));
    assert!(answers(&page).is_empty(), "{:?}", answers(&page));
    assert_eq!(read(&typed), "");
    std::fs::write(dir.path().join("dialog"), "").unwrap();
    follow(&page, "the key", || read(&typed) == "y");
    assert_eq!(answers(&page).len(), 1);
    assert_eq!(answers(&page)[0].2, serde_json::json!({"yes": {}}));
    page.close();

    // Leaving for another agent while it waits: nothing is sent.
    let dir = tempfile::tempdir().unwrap();
    let (page, terminal) = codex_asking("q-command", dir.path());
    open(&page);
    page.click("sy-ask-answer-0");
    page.view
        .select("q-plan", None, &page.controller.snapshot());
    std::fs::write(dir.path().join("dialog"), "").unwrap();
    pump_for(&page, Duration::from_millis(600));
    assert!(answers(&page).is_empty(), "{:?}", answers(&page));
    assert_eq!(read(&dir.path().join("typed")), "");
    // With the dialog up, a key of the owner is one that answers there.
    press(&terminal, gdk::Key::y);
    follow(&page, "Core to be told", || !answers(&page).is_empty());
    assert_eq!(answers(&page)[0].2, serde_json::json!({"in_terminal": {}}));
    page.close();
}

/// The question changes between the click and the call, before the window has followed.
fn an_answer_does_not_go_to_the_question_that_took_its_place() {
    let page = page("q-command", 1200, |_| {});
    running_terminal(&page);
    open(&page);
    pump_for(&page, Duration::from_millis(700));
    ask_again(&page, enabled_question("q-choice"));
    let id = enabled_question("q-choice").id;
    // Core's news is taken in, and the window does not look yet.
    let end = std::time::Instant::now() + Duration::from_secs(5);
    while page.controller.snapshot().agents[&page.id]
        .question
        .as_ref()
        .map(|q| &q.id)
        != Some(&id)
    {
        assert!(std::time::Instant::now() < end, "the news");
        std::thread::sleep(Duration::from_millis(10));
    }
    page.click("sy-ask-answer-0");
    pump_for(&page, Duration::from_millis(500));
    // The call with nothing in it asks whether Core can take answers at all.
    let sent = page
        ._core
        .data()
        .requests
        .iter()
        .any(|(method, params)| method == "sessions.answer" && params.get("id").is_some());
    assert!(!sent, "Core was asked");
    page.close();
}

/// Another question takes its place while the key waits for the dialog, which then comes.
fn a_codex_key_is_not_sent_for_the_question_that_took_its_place() {
    let dir = tempfile::tempdir().unwrap();
    let (page, _terminal) = codex_asking("q-command", dir.path());
    open(&page);
    page.click("sy-ask-answer-0");
    ask_again(&page, enabled_question("q-choice"));
    std::fs::write(dir.path().join("dialog"), "").unwrap();
    pump_for(&page, Duration::from_millis(800));
    let sent = page
        ._core
        .data()
        .requests
        .iter()
        .any(|(method, params)| method == "sessions.answer" && params.get("id").is_some());
    assert!(!sent, "Core was asked");
    assert_eq!(read(&dir.path().join("typed")), "");
    page.close();
}

fn ended_elsewhere(page: &Page) {
    let mut data = page._core.data();
    let s = data.sessions.iter_mut().find(|s| s.id == page.id).unwrap();
    s.state = switchyard_proto::SessionState::Running;
    s.waiting_reason = None;
    s.question = None;
    let event = switchyard_proto::Event::SessionChanged(s.clone());
    drop(data);
    page._core.push_event(&event);
}

fn parked(page: &Page) -> bool {
    all(&page.root(), &|w| w.widget_name() == "sy-ask-parked")
        .first()
        .is_some_and(|w| w.is_focus())
}

/// The rest of a sentence, with its Return, must not reach the terminal and the next dialog there.
fn the_keyboard_goes_to_the_bar_when_the_question_ends_elsewhere() {
    // Nothing follows.
    let asked = page("q-command", 1200, |_| {});
    let terminal = running_terminal(&asked);
    open(&asked);
    assert!(!asked.focus_is_in(&terminal));
    ended_elsewhere(&asked);
    follow(&asked, "the dropdown to close", || {
        mapped(&asked, "sy-ask-card").is_none()
    });
    assert!(
        !asked.focus_is_in(&terminal),
        "typing lands in the terminal"
    );
    assert!(parked(&asked));
    asked.close();

    // Another question follows: its bar does not take what is still being typed.
    let asked = page("q-command", 1200, |_| {});
    let terminal = running_terminal(&asked);
    open(&asked);
    ask_again(&asked, enabled_question("q-choice"));
    follow(&asked, "the dropdown to close", || {
        mapped(&asked, "sy-ask-card").is_none()
    });
    assert!(
        !asked.focus_is_in(&terminal),
        "typing lands in the terminal"
    );
    assert!(parked(&asked), "not on a button, which Return would press");
    pump_for(&asked, Duration::from_millis(300));
    assert!(parked(&asked));
    // The owner's own close gives the terminal the keyboard.
    open(&asked);
    asked.click("sy-ask-bar");
    assert!(asked.focus_is_in(&terminal));
    asked.close();

    // The answer was given here: back to the terminal.
    let asked = page("q-command", 1200, |_| {});
    let terminal = running_terminal(&asked);
    open(&asked);
    asked.click("sy-ask-answer-0");
    follow(&asked, "the dropdown to close", || {
        mapped(&asked, "sy-ask-card").is_none()
    });
    assert!(asked.focus_is_in(&terminal));
    asked.close();
}

/// A failure does not come back over what the owner does now.
fn a_failed_answer_does_not_open_a_closed_dropdown() {
    let asked = page("q-command", 1200, |data| {
        data.answer_failure = Some((-32603, "Core is not connected".into()));
    });
    let terminal = running_terminal(&asked);
    open(&asked);
    text_of(&asked, "sy-ask-field").set_text("do it another way");
    named(&asked.root(), "sy-ask-send")
        .downcast::<gtk::Button>()
        .unwrap()
        .emit_clicked();
    // Closed before Core's reply is taken in.
    named(&asked.root(), "sy-ask-bar")
        .downcast::<gtk::Button>()
        .unwrap()
        .emit_clicked();
    follow(&asked, "the bar to say so", || {
        says(&asked, "The answer was not sent")
    });
    assert!(mapped(&asked, "sy-ask-card").is_none(), "opened by itself");
    assert!(asked.focus_is_in(&terminal), "the keyboard was taken");
    open(&asked);
    assert!(says(
        &asked,
        "The answer was not sent: Core is not connected"
    ));
    assert_eq!(contents_of(&asked, "sy-ask-field"), "do it another way");
    asked.close();
}

/// A field that is gone is freed: nothing of its own holds it.
fn a_field_of_the_dropdown_is_freed_with_it() {
    let page = page("q-command", 1200, |_| {});
    running_terminal(&page);
    open(&page);
    let field = named(&page.root(), "sy-ask-field")
        .downcast::<gtk::TextView>()
        .unwrap()
        .downgrade();
    page.click("sy-ask-answer-0");
    follow(&page, "the dropdown to close", || {
        mapped(&page, "sy-ask-card").is_none()
    });
    ask_again(&page, enabled_question("q-choice"));
    follow(&page, "the next question", || {
        mapped(&page, "sy-ask-bar").is_some()
    });
    open(&page);
    pump_for(&page, Duration::from_millis(400));
    assert!(field.upgrade().is_none(), "the old field is still held");
    page.close();
}

/// Also when there is more to show than the dropdown is high.
fn an_own_answer_has_a_field_to_type_in() {
    let page = page("q-choices", 1200, |_| {});
    running_terminal(&page);
    open(&page);
    for name in ["sy-ask-own-0", "sy-ask-own-1"] {
        let height = page.bounds(&named(&page.root(), name)).3;
        assert!(height >= 28, "{name} is {height} high");
    }
    // A few lines fit without the first one sliding out of the field.
    let view = named(&page.root(), "sy-ask-own-0")
        .downcast::<gtk::TextView>()
        .unwrap();
    view.buffer().set_text("one\ntwo\nthree");
    pump_for(&page, Duration::from_millis(300));
    let scroll = view.vadjustment().expect("a scrolled field");
    let hidden = scroll.upper() - scroll.page_size();
    assert!(hidden < 1.0, "{hidden} of the text is out of the field");
    page.close();
}

/// One question: all of it is in view while the dropdown has room to grow.
fn a_short_dropdown_shows_all_it_says() {
    let page = page("q-command", 1200, |_| {});
    running_terminal(&page);
    // A shorter one first, closed by its answer: its height must not be kept for the next.
    open(&page);
    page.click("sy-ask-answer-0");
    follow(&page, "the dropdown to close", || {
        mapped(&page, "sy-ask-card").is_none()
    });
    ask_again(&page, enabled_question("q-choice"));
    follow(&page, "the next question", || {
        mapped(&page, "sy-ask-bar").is_some()
    });
    open(&page);
    let area = page.bounds(&page.terminals.root);
    let card = page.bounds(&mapped(&page, "sy-ask-card").unwrap());
    assert!(
        card.3 < area.3 * 60 / 100,
        "there is room: {card:?} in {area:?}"
    );
    let view = page.bounds(&named(&page.root(), "sy-ask-scroll"));
    let field = page.bounds(&named(&page.root(), "sy-ask-own-0"));
    assert!(
        field.1 + field.3 <= view.1 + view.3,
        "the field {field:?} is below what shows {view:?}"
    );
    page.close();
}

fn the_field_below_the_question_grows_with_its_lines() {
    let page = page("q-command", 1200, |_| {});
    running_terminal(&page);
    open(&page);
    let view = named(&page.root(), "sy-ask-field")
        .downcast::<gtk::TextView>()
        .unwrap();
    // Typed line by line, as by the owner: the view follows the cursor each time.
    for line in ["one", "\ntwo", "\nthree", "\nfour"] {
        view.emit_insert_at_cursor(line);
        pump_for(&page, Duration::from_millis(300));
        let scroll = view.vadjustment().expect("a scrolled field");
        assert!(
            scroll.value() < 1.0 && scroll.upper() - scroll.page_size() < 1.0,
            "after {line:?}: at {} of {} in {}",
            scroll.value(),
            scroll.upper(),
            scroll.page_size()
        );
    }
    page.close();
}

/// True when the field's own rule kept the key from doing what it does in a text. Only that rule is
/// asked: the text view's own controllers take every Return.
fn key_in_field(view: &gtk::TextView, key: gdk::Key, modifiers: gdk::ModifierType) -> bool {
    let controllers = view.observe_controllers();
    (0..controllers.n_items())
        .filter_map(|i| controllers.item(i))
        .filter_map(|c| c.downcast::<gtk::EventControllerKey>().ok())
        .find(|c| c.name().as_deref() == Some("sy-ask-send-keys"))
        .expect("the field's keys")
        .emit_by_name::<bool>(
            "key-pressed",
            &[
                &glib::translate::IntoGlib::into_glib(key),
                &0u32,
                &modifiers,
            ],
        )
}

fn return_sends_and_shift_return_does_not() {
    let page = page("q-message", 1200, |_| {});
    running_terminal(&page);
    open(&page);
    let view = named(&page.root(), "sy-ask-field")
        .downcast::<gtk::TextView>()
        .unwrap();
    let none = gdk::ModifierType::empty();
    let enter = gdk::Key::Return;
    assert!(
        key_in_field(&view, enter, none),
        "no new line in an empty field"
    );
    view.buffer().set_text("go on");
    assert!(
        !key_in_field(&view, enter, gdk::ModifierType::SHIFT_MASK),
        "Shift+Return is a new line"
    );
    // While an input method composes, Return belongs to it.
    view.emit_by_name::<()>("preedit-changed", &[&"ni"]);
    assert!(!key_in_field(&view, enter, none));
    view.emit_by_name::<()>("preedit-changed", &[&""]);
    pump_until_idle();
    assert!(answers(&page).is_empty(), "{:?}", answers(&page));
    assert!(key_in_field(&view, enter, none));
    follow(&page, "the answer", || !answers(&page).is_empty());
    assert_eq!(answers(&page)[0].2, serde_json::json!({"text": "go on"}));
    page.close();
}

#[test]
fn the_card_starts_right_below_the_bar() {
    gtk::init().expect("this test needs a display: run it under xvfb-run");
    adw::init().unwrap();
    gtk::Settings::default()
        .unwrap()
        .set_gtk_enable_animations(false);
    let page = page("q-command", 1200, |_| {});
    running_terminal(&page);
    open(&page);
    let bar = page.bounds(&mapped(&page, "sy-ask-bar").unwrap());
    let card = page.bounds(&mapped(&page, "sy-ask-card").unwrap());
    let bar_bottom = bar.1 + bar.3;
    for widget in all(&page.root(), &|w| w.is_mapped()) {
        if let Some(r) = widget.compute_bounds(&page.root()) {
            let top = r.y().round() as i32;
            if top >= bar_bottom && top < card.1 {
                eprintln!(
                    "BETWEEN type={} name={:?} y={} h={}",
                    widget.type_(),
                    widget.widget_name(),
                    top,
                    r.height().round() as i32
                );
            }
        }
    }
    assert!(
        card.1 - bar_bottom <= 2,
        "the card {card:?} starts {} px below the bar {bar:?}",
        card.1 - bar_bottom
    );
    page.close();
}
