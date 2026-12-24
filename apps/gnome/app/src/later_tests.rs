//! Progress, the ticket check, what agents should know and attachments on screen, against the
//! fake Core. Called from the one test that owns GTK (`runterm::tests`).

use crate::item_actions_tests::Screen;
use crate::panel_tests::{all, named, running_terminal, Page};
use crate::runterm::tests::{pump_until, pump_until_idle, rig_with_agent};
use crate::teach_dialog::TeachDialog;
use adw::prelude::*;
use app_core::panel::Panel;
use app_core::testing::FakeData;
use chrono::Utc;
use gtk::{gdk, gio, glib};
use switchyard_proto::*;
use vte::prelude::*;

const JIRA: &str = "item-do-4710";
const OTHER: &str = "item-gh-240";
/// Below `JIRA` in the list.
const NEXT: &str = "item-gh-218";

fn texts(root: &impl IsA<gtk::Widget>) -> Vec<String> {
    all(root.upcast_ref(), &|w| {
        w.is::<gtk::Label>() && w.is_mapped()
    })
    .into_iter()
    .filter_map(|w| w.downcast::<gtk::Label>().ok())
    .map(|l| l.text().to_string())
    .collect()
}

fn says(root: &impl IsA<gtk::Widget>, text: &str) -> bool {
    texts(root).iter().any(|t| t.contains(text))
}

fn there(root: &impl IsA<gtk::Widget>, name: &str) -> bool {
    !all(root.upcast_ref(), &|w| {
        w.widget_name() == name && w.is_mapped()
    })
    .is_empty()
}

fn button(root: &impl IsA<gtk::Widget>, name: &str) -> gtk::Button {
    named(root.upcast_ref(), name).downcast().unwrap()
}

fn sent(data: &FakeData, method: &str) -> Vec<serde_json::Value> {
    data.requests
        .iter()
        .filter(|(m, _)| m == method)
        .map(|(_, p)| p.clone())
        .collect()
}

fn steps(data: &mut FakeData) {
    data.later.on = true;
    let id = data.sessions[0].id.clone();
    let session = &mut data.sessions[0];
    session.state = SessionState::Running;
    session.waiting_reason = None;
    session.question = None;
    session.progress = Some(Progress {
        working_since: Some(Utc::now() - chrono::TimeDelta::minutes(18)),
        done: 1,
        total: 3,
        current: Some("Writing <b>the</b> test".into()),
        activity: None,
        activity_at: None,
        has_list: true,
    });
    let step = |text: &str, state| ProgressStep {
        text: text.into(),
        state,
    };
    data.later.progress.insert(
        id,
        SessionProgress {
            lists: vec![ProgressList {
                worker: "main".into(),
                role: None,
                steps: vec![
                    step("Read the code", StepState::Done),
                    step("Writing <b>the</b> test", StepState::InProgress),
                    step("Run it", StepState::Pending),
                ],
                updated_at: Utc::now(),
            }],
            activity: None,
        },
    );
}

fn the_row_and_info_say_how_far_an_agent_is() {
    let dir = tempfile::tempdir().unwrap();
    let (core, controller, ctx, id) = rig_with_agent(dir.path(), steps);
    let sidebar = crate::sidebar::Sidebar::new(ctx);
    let window = gtk::Window::new();
    window.set_default_size(320, 700);
    window.set_child(Some(&sidebar.root));
    window.present();
    pump_until("the row", || {
        sidebar.refresh(&controller.snapshot());
        there(&sidebar.root, "sy-progress-count")
    });
    // Outside text stays plain text.
    assert!(says(&sidebar.root, "18 min \u{b7} Writing <b>the</b> test"));
    assert!(says(&sidebar.root, "1 of 3"));
    // The next action changes the words of the row and leaves the row where it is.
    let name = format!("agent:{id}");
    let row = named(sidebar.root.upcast_ref(), &name);
    let mut session = controller.snapshot().agents[&id].clone();
    let progress = session.progress.as_mut().unwrap();
    progress.done = 2;
    progress.current = Some("Running the tests".into());
    core.push_event(&Event::SessionChanged(session.clone()));
    pump_until("the next step", || {
        sidebar.refresh(&controller.snapshot());
        says(&sidebar.root, "Running the tests")
    });
    assert!(says(&sidebar.root, "2 of 3"));
    assert!(
        named(sidebar.root.upcast_ref(), &name) == row,
        "the row is kept"
    );
    session.progress = None;
    core.push_event(&Event::SessionChanged(session));
    pump_until("no progress", || {
        sidebar.refresh(&controller.snapshot());
        !there(&sidebar.root, "sy-progress-count") && !says(&sidebar.root, "Running the tests")
    });
    assert!(named(sidebar.root.upcast_ref(), &name) == row);
    window.destroy();
    controller.stop();
    drop(core);

    let page = Page::new(1100, steps);
    let show = || {
        page.view
            .select(&id, Some(Panel::Info), &page.controller.snapshot())
    };
    show();
    pump_until("the steps", || {
        page.view.refresh(&page.controller.snapshot());
        says(&page.view.root, "Run it")
    });
    let shown = texts(&page.view.root);
    let at = |text: &str| shown.iter().position(|t| t.contains(text));
    assert!(at("Read the code") < at("Run it"));
    assert!(at("Run it") < at("Host"), "the steps come first");
    page.close();
}

fn check(id: &str) -> TicketCheck {
    TicketCheck {
        item_id: id.into(),
        state: ReadyState::Ready,
        found: vec!["Steps to reproduce".into()],
        missing: vec!["The region".into()],
        question: Some("Which region?".into()),
        ask: Some(ReadyAsk {
            whom: Some("Dana".into()),
            action: Some("comment".into()),
            blocked: None,
        }),
        asked_at: None,
        checked_at: None,
        problem: None,
    }
}

fn a_question_to_a_ticket_stays_with_it_and_is_sent_once() {
    let screen = Screen::new(Default::default(), |data| {
        data.later.on = true;
        data.later.checks.insert(JIRA.into(), check(JIRA));
        data.tickets.act_delay = std::time::Duration::from_millis(300);
    });
    screen.open(JIRA);
    screen.until("the card", |s| there(&s.root(), "sy-ready"));
    assert!(says(&screen.root(), "1 thing missing"));
    let text: gtk::TextView = named(&screen.root(), "sy-ready-text").downcast().unwrap();
    text.buffer().set_text("Which region, please?");
    pump_until_idle();
    assert!(crate::leaving::unsaved(&screen.ctx)
        .iter()
        .any(|s| s.contains("question for")));
    screen.open(OTHER);
    screen.settle();
    assert!(
        !there(&screen.root(), "sy-ready"),
        "no card of another ticket"
    );
    screen.open(JIRA);
    screen.settle();
    assert_eq!(crate::util::text_of(&text), "Which region, please?");
    let ask = screen.button("sy-ready-ask");
    ask.emit_clicked();
    ask.emit_clicked();
    screen.until("the question to be asked", |s| says(&s.root(), "Asked on"));
    let acts = screen.sent("inbox.act");
    assert_eq!(acts.len(), 1);
    assert_eq!(acts[0]["value"], "Which region, please?");
    assert_eq!(acts[0]["asks"], true);
    assert!(!ask.is_sensitive());
    assert!(crate::leaving::unsaved(&screen.ctx).is_empty());
    screen.close();
}

/// The keyboard is in `name` or on a part of it.
fn keyboard_on(root: &impl IsA<gtk::Widget>, name: &str) -> bool {
    let widget = named(root.upcast_ref(), name);
    let focus = root.upcast_ref().root().and_then(|r| r.focus());
    focus.is_some_and(|f| f == widget || f.is_ancestor(&widget))
}

fn leaves(screen: &Screen, id: &str) {
    screen.core.data().inbox.retain(|i| i.id != id);
    screen.controller.load_inbox();
    screen.until("the item to leave Core's list", |s| {
        !s.controller.snapshot().inbox.iter().any(|i| i.id == id)
    });
}

fn a_half_written_question_keeps_its_ticket_on_screen() {
    for typed in [true, false] {
        let screen = Screen::new(Default::default(), |data| {
            data.later.on = true;
            data.later.checks.insert(JIRA.into(), check(JIRA));
            data.later.checks.insert(NEXT.into(), check(NEXT));
        });
        // The neighbour was read already, so its card is there at once.
        screen.open(NEXT);
        screen.settle();
        screen.open(JIRA);
        screen.until("the card", |s| there(&s.root(), "sy-ready-text"));
        let text: gtk::TextView = named(&screen.root(), "sy-ready-text").downcast().unwrap();
        text.grab_focus();
        if typed {
            text.buffer().set_text("Which region, please?");
        }
        pump_until_idle();
        assert!(keyboard_on(&screen.root(), "sy-ready-text"));
        leaves(&screen, JIRA);
        if !typed {
            assert_ne!(screen.view.selected_id().as_deref(), Some(JIRA));
            assert!(!keyboard_on(&screen.root(), "sy-ready-text"));
            screen.close();
            continue;
        }
        assert_eq!(screen.view.selected_id().as_deref(), Some(JIRA));
        assert_eq!(crate::util::text_of(&text), "Which region, please?");
        assert!(there(&screen.root(), "sy-act-gone"));
        assert!(says(&screen.root(), "No longer in the Inbox"));
        let lost = crate::leaving::unsaved(&screen.ctx);
        assert!(
            lost.iter()
                .any(|s| s.contains("question for") && s.contains("NAT gateway")),
            "names the ticket: {lost:?}"
        );
        screen.button("sy-act-discard").emit_clicked();
        screen.until("the item to go", |s| {
            s.view.selected_id().as_deref() != Some(JIRA)
        });
        assert!(crate::leaving::unsaved(&screen.ctx).is_empty());
        screen.close();
    }
}

fn a_redraw_of_what_agents_should_know_keeps_the_keyboard() {
    let dir = tempfile::tempdir().unwrap();
    let (core, controller, ctx, _) = rig_with_agent(dir.path(), |data| {
        data.later.on = true;
        data.later.teach.insert("/p".into(), view());
    });
    let window = gtk::Window::new();
    window.set_default_size(900, 800);
    window.present();
    let teach = TeachDialog::open(&ctx, &window, "/p");
    let shows = |what: &str, done: &dyn Fn(&adw::Dialog) -> bool| {
        pump_until(what, || {
            teach.sync(&controller.snapshot());
            done(&teach.dialog)
        });
        pump_until_idle();
    };
    // Another entry arrives: all of it is drawn again.
    let redraw = |said: &str| {
        let mut changed = view();
        let mut more = changed.entries[0].clone();
        more.id = "e2".into();
        more.said = said.into();
        changed.entries.push(more);
        core.data().later.teach.insert("/p".into(), changed);
        controller.load_teach("/p", false);
        shows("the other entry", &|d| says(d, said));
    };
    shows("the entry", &|d| there(d, "sy-teach-entry-e1"));
    named(teach.dialog.upcast_ref(), "sy-teach-no-e1").grab_focus();
    pump_until_idle();
    assert!(keyboard_on(&teach.dialog, "sy-teach-no-e1"));
    redraw("first");
    assert!(
        keyboard_on(&teach.dialog, "sy-teach-no-e1"),
        "on the button"
    );

    let edit = button(&teach.dialog, "sy-teach-edit-e1");
    edit.grab_focus();
    edit.emit_clicked();
    pump_until_idle();
    assert!(
        keyboard_on(&teach.dialog, "sy-teach-line-e1"),
        "Edit puts it into the field"
    );
    let field = || {
        named(teach.dialog.upcast_ref(), "sy-teach-line-e1")
            .downcast::<gtk::Entry>()
            .unwrap()
    };
    field().set_position(3);
    redraw("second");
    assert!(
        keyboard_on(&teach.dialog, "sy-teach-line-e1"),
        "in the field"
    );
    assert_eq!(field().position(), 3, "where it was");
    assert_eq!(field().selection_bounds(), None, "typing replaces nothing");
    teach.dialog.force_close();
    window.destroy();
    controller.stop();
}

fn view() -> TeachView {
    TeachView {
        project: "/p".into(),
        state: TeachState::Idle,
        looked_at: Some(Utc::now()),
        days: 30,
        problem: None,
        notes: vec![],
        entries: vec![TeachEntry {
            id: "e1".into(),
            said: "use the <i>dev</i> profile".into(),
            conversations: 4,
            line: "Use --profile dev.".into(),
            state: TeachEntryState::Open,
            files: vec![],
            branch: None,
            pull_url: None,
        }],
    }
}

fn what_agents_should_know_is_changed_added_and_refused() {
    let dir = tempfile::tempdir().unwrap();
    let (core, controller, ctx, _) = rig_with_agent(dir.path(), |data| {
        data.later.on = true;
        data.later.teach.insert("/p".into(), view());
    });
    let window = gtk::Window::new();
    window.set_default_size(900, 800);
    window.present();
    let teach = TeachDialog::open(&ctx, &window, "/p");
    let shows = |what: &str, done: &dyn Fn(&adw::Dialog) -> bool| {
        pump_until(what, || {
            teach.sync(&controller.snapshot());
            done(&teach.dialog)
        });
        pump_until_idle();
    };
    shows("the entry", &|d| there(d, "sy-teach-entry-e1"));
    assert!(says(&teach.dialog, "use the <i>dev</i> profile"));
    assert!(says(&teach.dialog, "4 agents"));
    button(&teach.dialog, "sy-teach-edit-e1").emit_clicked();
    pump_until_idle();
    let line: gtk::Entry = named(teach.dialog.upcast_ref(), "sy-teach-line-e1")
        .downcast()
        .unwrap();
    line.set_text("Always --profile dev.");
    assert!(crate::leaving::unsaved(&ctx)
        .iter()
        .any(|s| s.contains("line you changed")));
    let add = button(&teach.dialog, "sy-teach-add-e1");
    add.emit_clicked();
    add.emit_clicked();
    shows("the branch", &|d| says(d, "merge it"));
    assert_eq!(sent(&core.data(), "teach.add").len(), 1);
    assert_eq!(
        sent(&core.data(), "teach.add")[0]["line"],
        "Always --profile dev."
    );
    assert!(crate::leaving::unsaved(&ctx).is_empty());

    // A branch that could not be pushed is added again.
    core.data().later.teach.insert("/p".into(), view());
    button(&teach.dialog, "sy-teach-look").emit_clicked();
    shows("the entry back", &|d| there(d, "sy-teach-add-e1"));
    core.data().later.teach_failure = Some((-32012, "GitHub is not reachable.".into()));
    button(&teach.dialog, "sy-teach-add-e1").emit_clicked();
    shows("the reason", &|d| says(d, "GitHub is not reachable."));
    {
        let mut data = core.data();
        data.later.teach_failure = None;
        data.later.teach.get_mut("/p").unwrap().entries[0].state = TeachEntryState::Branch;
    }
    core.push_event(&Event::TeachChanged {
        project: "/p".into(),
        open: 0,
    });
    shows("to push it again", &|d| there(d, "sy-teach-push-e1"));
    button(&teach.dialog, "sy-teach-push-e1").emit_clicked();
    shows("it to be pushed", &|d| {
        !there(d, "sy-teach-push-e1") && !says(d, "not reachable")
    });

    core.data().later.teach.insert("/p".into(), view());
    button(&teach.dialog, "sy-teach-look").emit_clicked();
    shows("the entry again", &|d| there(d, "sy-teach-no-e1"));
    core.data().later.teach.get_mut("/p").unwrap().state = TeachState::Idle;
    button(&teach.dialog, "sy-teach-no-e1").emit_clicked();
    shows("it to go", &|d| !there(d, "sy-teach-entry-e1"));
    button(&teach.dialog, "sy-teach-refused").emit_clicked();
    shows("the refused", &|d| there(d, "sy-teach-again-e1"));
    button(&teach.dialog, "sy-teach-again-e1").emit_clicked();
    shows("it to come back", &|d| there(d, "sy-teach-entry-e1"));
    teach.dialog.force_close();
    window.destroy();
    controller.stop();
}

fn copy(widget: &impl IsA<gtk::Widget>, paths: &[&std::path::Path]) {
    let files: Vec<gio::File> = paths.iter().map(gio::File::for_path).collect();
    let value = gdk::FileList::from_array(&files).to_value();
    widget
        .clipboard()
        .set_content(Some(&gdk::ContentProvider::for_value(&value)))
        .unwrap();
}

/// Ctrl+V as the form's own key controller gets it.
fn press_paste(form: &impl IsA<gtk::Widget>) {
    let controllers = form.observe_controllers();
    let took = (0..controllers.n_items())
        .filter_map(|i| controllers.item(i))
        .filter_map(|c| c.downcast::<gtk::EventControllerKey>().ok())
        .any(|keys| {
            keys.emit_by_name::<bool>(
                "key-pressed",
                &[
                    &glib::translate::IntoGlib::into_glib(gdk::Key::v),
                    &0u32,
                    &gdk::ModifierType::CONTROL_MASK,
                ],
            )
        });
    assert!(took, "the form takes a paste of files");
}

fn files_go_with_a_new_agent_and_an_old_runner_is_asked_about() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("notes.txt");
    std::fs::write(&file, "one\ntwo\n").unwrap();
    let (core, controller, ctx, _) = rig_with_agent(dir.path(), |data| {
        data.later.on = true;
        data.later.attach_failure = Some((-32005, "Update Switchyard on builder".into()));
    });
    let window = gtk::Window::new();
    window.set_default_size(900, 800);
    window.present();
    let dialog = crate::dialogs::new_agent(&ctx, &window, "Look at this", None);
    pump_until_idle();
    let workspace = all(dialog.upcast_ref(), &|w| w.is::<adw::ComboRow>());
    workspace[0]
        .downcast_ref::<adw::ComboRow>()
        .unwrap()
        .set_selected(2);
    copy(&window, &[&file]);
    press_paste(&dialog);
    pump_until("the chip", || there(&dialog, "sy-file"));
    assert!(says(&dialog, "notes.txt") && says(&dialog, "2 lines"));
    assert!(crate::leaving::unsaved(&ctx)
        .iter()
        .any(|s| s.contains("Files you added")));
    button(&dialog, "sy-start").emit_clicked();
    pump_until("the refusal", || there(&dialog, "sy-files-without"));
    assert!(there(&dialog, "sy-file"), "the files are kept");
    button(&dialog, "sy-files-without").emit_clicked();
    pump_until("the agent", || {
        sent(&core.data(), "sessions.create").len() == 2
    });
    pump_until_idle();
    let creates = sent(&core.data(), "sessions.create");
    assert_eq!(creates[0]["attachments"][0], file.to_str().unwrap());
    assert!(creates[1]["attachments"]
        .as_array()
        .is_none_or(|a| a.is_empty()));
    assert!(crate::leaving::unsaved(&ctx).is_empty());
    window.destroy();
    controller.stop();
}

fn what_is_pasted_on_a_terminal_is_copied_and_typed_without_return() {
    let page = Page::new(1100, |data| {
        data.later.on = true;
        let session = &mut data.sessions[0];
        session.state = SessionState::Running;
        session.waiting_reason = None;
        session.question = None;
    });
    let terminal = running_terminal(&page);
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("shot.png");
    std::fs::write(&file, "x").unwrap();
    copy(&terminal, &[&file]);
    terminal.activate_action("files.paste", None).unwrap();
    pump_until("the path in the terminal", || {
        terminal
            .text_format(vte::Format::Text)
            .is_some_and(|t| t.contains("'/work/.switchyard/attachments/shot.png'"))
    });
    assert!(!there(&page.root(), "sy-files-bar"));
    // The program may show a picture as words of its own: the line still has it.
    terminal.reset(true, true);
    pump_until_idle();
    assert!(page.terminals.input_has_text(&page.id));

    // Copying may take long: by then the owner types somewhere else, and keeps the keyboard.
    let other = dir.path().join("late.png");
    std::fs::write(&other, "x").unwrap();
    let elsewhere = named(&page.root(), "sy-panel-pull");
    page._core.data().later.late.insert(
        "sessions.attach".into(),
        std::time::Duration::from_millis(600),
    );
    copy(&terminal, &[&other]);
    terminal.activate_action("files.paste", None).unwrap();
    pump_until_idle();
    elsewhere.grab_focus();
    pump_until("the late path", || {
        terminal
            .text_format(vte::Format::Text)
            .is_some_and(|t| t.contains("attachments/late.png'"))
    });
    pump_until_idle();
    assert!(elsewhere.has_focus(), "the keyboard stays where it is");

    // A folder is pasted as the terminal pastes it: nothing is copied.
    copy(&terminal, &[dir.path()]);
    terminal.activate_action("files.paste", None).unwrap();
    pump_until_idle();
    assert_eq!(sent(&page._core.data(), "sessions.attach").len(), 2);

    copy(&terminal, &[&file]);
    page._core.data().later.attach_failure = Some((-32602, "shot.png: too large".into()));
    terminal.activate_action("files.paste", None).unwrap();
    pump_until("the reason", || says(&page.root(), "shot.png: too large"));
    assert_eq!(sent(&page._core.data(), "sessions.attach").len(), 3);

    // A picture is written first and then copied like a file.
    page._core.data().later.attach_failure = None;
    let pixels = glib::Bytes::from_owned(vec![0u8; 16]);
    let picture = gdk::MemoryTexture::new(2, 2, gdk::MemoryFormat::R8g8b8a8, &pixels, 8);
    crate::attach_ui::give(
        &page.ctx,
        &page.terminals,
        &page.id,
        crate::attach_ui::Given::Picture(picture.upcast()),
    );
    pump_until("the picture in the terminal", || {
        terminal
            .text_format(vte::Format::Text)
            .is_some_and(|t| t.contains("attachments/picture-"))
    });
    assert_eq!(sent(&page._core.data(), "sessions.attach").len(), 4);

    // The agent shows a dialog: what is pasted would answer it.
    {
        let mut data = page._core.data();
        data.later.attach_failure = None;
        let session = data.sessions.iter_mut().find(|s| s.id == page.id).unwrap();
        session.state = SessionState::WaitingOnMe;
        session.waiting_reason = Some(WaitingReason::Terminal);
        let session = session.clone();
        drop(data);
        page._core.push_event(&Event::SessionChanged(session));
    }
    pump_until("the dialog to be known", || {
        page.controller.snapshot().agents[&page.id].state == SessionState::WaitingOnMe
    });
    terminal.activate_action("files.paste", None).unwrap();
    pump_until("to be told", || says(&page.root(), "Answer that first."));
    assert_eq!(sent(&page._core.data(), "sessions.attach").len(), 4);
    page.close();
}

fn a_dragged_folder_is_not_taken_by_a_terminal() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("a.txt");
    std::fs::write(&file, "a").unwrap();
    let list =
        |path: &std::path::Path| gdk::FileList::from_array(&[gio::File::for_path(path)]).to_value();
    assert!(crate::attach_ui::takes(&list(&file), true));
    assert!(!crate::attach_ui::takes(&list(dir.path()), true));
    // A form says what is wrong with it.
    assert!(crate::attach_ui::takes(&list(dir.path()), false));
}

fn a_large_picture_is_written_aside_and_only_for_the_owner() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let (core, controller, ctx, _) = rig_with_agent(dir.path(), |data| data.later.on = true);
    let part = crate::attach_ui::FilesPart::new(&ctx).unwrap();
    let picture = || -> gdk::Texture {
        let (width, height) = (1500, 1500);
        let pixels = glib::Bytes::from_owned(vec![128u8; width * height * 4]);
        gdk::MemoryTexture::new(
            width as i32,
            height as i32,
            gdk::MemoryFormat::R8g8b8a8,
            &pixels,
            width * 4,
        )
        .upcast()
    };
    assert!(part.take(crate::attach_ui::Given::Picture(picture())));
    assert!(part.set.borrow().is_empty(), "not written on the main loop");
    pump_until("the chip", || !part.set.borrow().is_empty());
    // A start pressed before it is written waits for it.
    assert!(part.take(crate::attach_ui::Given::Picture(picture())));
    let paths = part.take_paths();
    assert_eq!(paths.len(), 2);
    for path in &paths {
        let meta = std::fs::metadata(path).unwrap();
        assert_eq!(meta.permissions().mode() & 0o777, 0o600);
        assert!(meta.len() > 0);
    }
    part.sent(None);
    part.closed();
    controller.stop();
    drop(core);
}

/// The files are kept while a line still has to start, and "without" also holds for the lines the
/// sheet sends after it has looked at the agents again.
fn several_starts_keep_the_files_until_started_and_can_leave_them_out() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("notes.txt");
    std::fs::write(&file, "x\n").unwrap();
    let screen = Screen::new(Default::default(), |data| {
        data.later.on = true;
        data.later.attach_failure = Some((-32005, "Update Switchyard on builder".into()));
        for item in &mut data.inbox {
            item.session_id = None;
        }
    });
    let state = screen.controller.snapshot();
    let items: Vec<SourceItem> = [JIRA, OTHER]
        .iter()
        .filter_map(|id| crate::tickets::shown_item(&state, id))
        .collect();
    screen.ctx.screen_files.borrow_mut().push(file);
    let sheet = crate::start_sheet::open(&screen.ctx, &screen.window, items, |_| {});
    pump_until("the repositories", || {
        button(&sheet, "sy-start-all").is_sensitive()
    });
    button(&sheet, "sy-start-all").emit_clicked();
    pump_until("the refusal", || there(&sheet, "sy-files-without"));
    pump_until_idle();
    assert!(there(&sheet, "sy-file"), "the files are kept");
    let refused = screen.sent("sessions.create").len();
    button(&sheet, "sy-files-without").emit_clicked();
    pump_until("both agents", || {
        screen.sent("sessions.create").len() == refused + 2
    });
    pump_until("nothing left to lose", || {
        crate::leaving::unsaved(&screen.ctx).is_empty()
    });
    for create in &screen.sent("sessions.create")[refused..] {
        assert!(create["attachments"]
            .as_array()
            .is_none_or(|a| a.is_empty()));
    }
    sheet.force_close();
    screen.close();
}

pub(crate) fn progress_tickets_lessons_and_files() {
    a_dragged_folder_is_not_taken_by_a_terminal();
    a_large_picture_is_written_aside_and_only_for_the_owner();
    several_starts_keep_the_files_until_started_and_can_leave_them_out();
    the_row_and_info_say_how_far_an_agent_is();
    a_half_written_question_keeps_its_ticket_on_screen();
    a_redraw_of_what_agents_should_know_keeps_the_keyboard();
    a_question_to_a_ticket_stays_with_it_and_is_sent_once();
    what_agents_should_know_is_changed_added_and_refused();
    files_go_with_a_new_agent_and_an_old_runner_is_asked_about();
    what_is_pasted_on_a_terminal_is_copied_and_typed_without_return();
}
