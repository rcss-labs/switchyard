//! Starting `yard run` in a VTE terminal, and the proof that it does not need to be on screen.
//!
//! With the direct terminal the terminal widget is the agent's parent: the pty lives in it, and the
//! CLI draws into it. So a terminal must keep running its program and keep reading its output while
//! it is not shown (another agent is selected, another page is open, the window is closed). VTE
//! reads the pty from its own main-loop source, independent of the widget being mapped; the test at
//! the bottom checks that with a real VTE.

use gtk::{gio, glib};
use vte::prelude::*;

/// The environment of the terminal's process (`yard run`). `yard run` itself passes the CLI only
/// what Core sent plus the terminal variables below, so the app's own environment stops there.
/// What an outer terminal that started the app left behind is replaced by this widget's own.
pub fn environment(client_id: &str) -> Vec<String> {
    const OUTER_TERMINAL: [&str; 8] = [
        "TERM",
        "COLORTERM",
        "TERM_PROGRAM",
        "TERM_PROGRAM_VERSION",
        "VTE_VERSION",
        "KONSOLE_VERSION",
        "COLORFGBG",
        "SWITCHYARD_CLIENT_ID",
    ];
    let mut env: Vec<String> = std::env::vars()
        .filter(|(k, _)| !OUTER_TERMINAL.contains(&k.as_str()))
        .map(|(k, v)| format!("{k}={v}"))
        .collect();
    env.push("TERM=xterm-256color".into());
    env.push("COLORTERM=truecolor".into());
    env.push(format!("VTE_VERSION={}", vte_version_number()));
    env.push(format!("SWITCHYARD_CLIENT_ID={client_id}"));
    env
}

/// The number terminals put in `VTE_VERSION`: major, minor and micro as 7603 for 0.76.3.
fn vte_version_number() -> u32 {
    // Plain C getters of the loaded library, no pointers involved.
    let (minor, micro) = unsafe {
        (
            vte::ffi::vte_get_minor_version(),
            vte::ffi::vte_get_micro_version(),
        )
    };
    minor * 100 + micro
}

/// Runs `argv` in `terminal`, in the home folder, with `env`. `started` gets the result of the
/// spawn; the exit of the process is reported through the terminal's `child-exited` signal.
pub fn spawn(
    terminal: &vte::Terminal,
    argv: &[String],
    env: &[String],
    started: impl FnOnce(Result<glib::Pid, glib::Error>) + 'static,
) {
    let env_refs: Vec<&str> = env.iter().map(String::as_str).collect();
    let argv_refs: Vec<&str> = argv.iter().map(String::as_str).collect();
    let home = glib::home_dir();
    terminal.spawn_async(
        vte::PtyFlags::DEFAULT,
        home.to_str(),
        &argv_refs,
        &env_refs,
        glib::SpawnFlags::SEARCH_PATH,
        || {},
        -1,
        gio::Cancellable::NONE,
        started,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;
    use std::time::{Duration, Instant};

    fn pump_until(what: &str, mut done: impl FnMut() -> bool) {
        let context = glib::MainContext::default();
        let deadline = Instant::now() + Duration::from_secs(30);
        while !done() {
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            while context.iteration(false) {}
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Lets everything that is queued on the main loop run.
    fn pump_until_idle() {
        let context = glib::MainContext::default();
        for _ in 0..20 {
            while context.iteration(false) {}
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// A program that prints far more than a pty holds (so it can only finish if somebody reads),
    /// then writes a marker file. `argv[1]` is the file.
    fn noisy_program(marker_file: &std::path::Path) -> Vec<String> {
        let script = r#"
i=0
while [ $i -lt 4000 ]; do
  echo "line $i ----------------------------------------------------------------"
  i=$((i+1))
done
echo THE-LAST-LINE
: > "$1"
"#;
        vec![
            "sh".into(),
            "-c".into(),
            script.into(),
            "noisy".into(),
            marker_file.display().to_string(),
        ]
    }

    /// Runs the program in `terminal` and checks that it finished (it cannot, unless its output is
    /// being read) and that VTE parsed what it printed.
    fn runs_and_is_read(terminal: &vte::Terminal, what: &str) {
        let dir = tempfile::tempdir().unwrap();
        let marker = dir.path().join("done");
        terminal.set_scrollback_lines(20_000);
        let exited = Rc::new(Cell::new(None));
        let sink = exited.clone();
        terminal.connect_child_exited(move |_, status| sink.set(Some(status)));
        let result = Rc::new(RefCell::new(None));
        let started = result.clone();
        spawn(
            terminal,
            &noisy_program(&marker),
            &environment("test-client"),
            move |r| *started.borrow_mut() = Some(r.map(|_| ())),
        );
        pump_until(&format!("{what}: the program to start"), || {
            result.borrow().is_some()
        });
        result.borrow().as_ref().unwrap().as_ref().expect("spawned");
        pump_until(&format!("{what}: the program to finish"), || {
            marker.exists()
        });
        pump_until(&format!("{what}: the exit to be reported"), || {
            exited.get().is_some()
        });
        assert_eq!(exited.get(), Some(0), "{what}: clean exit");
        // The exit can be reported while VTE is still parsing the last of the output. The text is read
        // from the end of what was printed: a terminal that was never shown does not scroll its view.
        let end_row = || terminal.cursor_position().1;
        let tail = || {
            let end = end_row();
            terminal
                .text_range_format(vte::Format::Text, (end - 5).max(0), 0, end, 0)
                .0
                .map(|t| t.to_string())
                .unwrap_or_default()
        };
        pump_until(
            &format!("{what}: the terminal to show the last line"),
            || tail().contains("THE-LAST-LINE"),
        );
        assert!(
            end_row() >= 4000,
            "{what}: all 4000 lines were read, cursor is at {}",
            end_row()
        );
    }

    /// One test for everything that needs GTK: it has to run on the thread that initialised it.
    #[test]
    fn a_terminal_that_is_not_shown_still_runs_its_program_and_its_output_is_read() {
        gtk::init().expect(
            "this test needs a display: run it under xvfb-run (apps/gnome/scripts/container-test.sh does)",
        );
        adw::init().unwrap();
        // Dialogs answer when their closing animation ends, which needs a frame clock; not needed here.
        gtk::Settings::default()
            .unwrap()
            .set_gtk_enable_animations(false);

        // 1. A terminal that was never put on any window.
        runs_and_is_read(&vte::Terminal::new(), "never shown");

        // 2. In the product's layout: a stack page that is not the visible one, in a window that is
        //    open but showing another page.
        let window = gtk::Window::new();
        let stack = gtk::Stack::new();
        stack.add_named(&gtk::Label::new(Some("another agent")), Some("front"));
        let behind = vte::Terminal::new();
        let holder = gtk::ScrolledWindow::new();
        holder.set_child(Some(&behind));
        stack.add_named(&holder, Some("behind"));
        stack.set_visible_child_name("front");
        window.set_child(Some(&stack));
        window.present();
        pump_until("the window to be on screen", || window.is_mapped());
        runs_and_is_read(&behind, "on a page that is not in front");

        // 3. After the window was closed (hidden): the app keeps running with its window gone.
        let after_close = vte::Terminal::new();
        let holder = gtk::ScrolledWindow::new();
        holder.set_child(Some(&after_close));
        stack.add_named(&holder, Some("after-close"));
        window.set_visible(false);
        pump_until("the window to be hidden", || !window.is_visible());
        runs_and_is_read(&after_close, "with the window closed");

        // 4. Answering the quit question: only "quit" quits, and a dialog that goes away by itself
        //    is Cancel, delivered once.
        window.present();
        pump_until("the window to be shown again", || window.is_visible());
        let window_for_dialog = adw::Window::new();
        window_for_dialog.present();
        pump_until("the parent to be on screen", || {
            window_for_dialog.is_mapped()
        });
        let answers = Rc::new(RefCell::new(vec![]));
        let sink = answers.clone();
        let dialog = crate::quit::present(
            &window_for_dialog,
            &app_core::terminalhost::QuitDialog {
                heading: "Quit Switchyard?".into(),
                body: "1 agent is working.".into(),
                quit_label: "Quit",
                cancel_label: "Cancel",
                names: vec!["Only".into()],
            },
            move |answer| sink.borrow_mut().push(answer),
        );
        pump_until("the dialog to be on screen", || dialog.is_mapped());
        // Libadwaita's own closing needs a window manager's frame clock, which this display lacks, so
        // the signals are emitted as the library does when the dialog goes away by itself.
        dialog.emit_by_name::<()>("closed", &[]);
        dialog.emit_by_name::<()>("closed", &[]);
        pump_until("the dialog that went away to count as Cancel", || {
            !answers.borrow().is_empty()
        });
        pump_until_idle();
        assert_eq!(
            *answers.borrow(),
            vec![app_core::terminalhost::QuitAnswer::Cancel]
        );

        // Quit is only the Quit button. (Libadwaita emits `closed` BEFORE `response` when a button is
        // pressed; a hand-emitted `closed` makes it answer Cancel itself, so that real order is
        // covered by scripts/e2e-direct.sh with a real click, not here.)
        let answers = Rc::new(RefCell::new(vec![]));
        let sink = answers.clone();
        let dialog = crate::quit::present(
            &window_for_dialog,
            &app_core::terminalhost::QuitDialog {
                heading: "Quit Switchyard?".into(),
                body: "x".into(),
                quit_label: "Quit",
                cancel_label: "Cancel",
                names: vec![],
            },
            move |answer| sink.borrow_mut().push(answer),
        );
        dialog.emit_by_name::<()>("response", &[&"quit"]);
        dialog.emit_by_name::<()>("closed", &[]);
        pump_until_idle();
        assert_eq!(
            *answers.borrow(),
            vec![app_core::terminalhost::QuitAnswer::Quit]
        );

        // 5. An agent that slept: its page has Start, and only Start opens a terminal for it.
        selecting_a_sleeping_agent_shows_start_and_start_opens_its_terminal();

        // 6. The real `yard run` in a real VTE that is not on screen, against the fake Core, with a
        //    small script as the CLI. Quitting (`runs.stop_all`) ends it, and Core hears `stopped`.
        real_yard_run_is_stopped_by_quit();

        // 7. The right-click menu of a terminal offers Copy and Paste.
        the_terminal_menu_offers_copy_and_paste();

        // 8. A terminal whose program ended keeps its screen and says so below it.
        a_terminal_that_ended_says_so_below_its_last_screen();

        // 10. On Machine, the chosen container survives a refresh, goes when it stops, and the filter works.
        a_chosen_container_survives_a_refresh_and_the_filter_works();

        // 9. An approval banner leaves the terminal most of a 960x640 window, with every button whole.
        an_approval_banner_leaves_the_terminal_most_of_the_smallest_window();
    }

    fn a_chosen_container_survives_a_refresh_and_the_filter_works() {
        use app_core::containers::Filter;
        use app_core::state::Remote;
        use std::sync::Arc;
        let dir = tempfile::tempdir().unwrap();
        let (_core, controller, ctx, _id) = rig_with_agent(dir.path(), |_| {});
        let view = crate::machine::MachineView::new(ctx);
        let window = gtk::Window::new();
        window.set_default_size(1200, 900);
        window.set_child(Some(&view.root));
        window.present();
        let mut state = controller.snapshot();
        let mut status = app_core::testing::sample_machine(
            switchyard_proto::MachinePeriod::Hour,
            chrono::Utc::now(),
        );
        status.docker = Some(app_core::testing::sample_docker(status.history.len()));
        state.machine = Remote::Loaded(Arc::new(status.clone()));
        view.preselect_container("a81d55e0c9f2");
        view.refresh(&state);
        pump_until_idle();
        let (chosen, listed) = view.containers_for_test();
        assert_eq!(chosen.as_deref(), Some("a81d55e0c9f2"));
        assert_eq!(listed.len(), 8);
        assert_eq!(
            view.selected_row_for_test().as_deref(),
            Some("a81d55e0c9f2")
        );

        // The next answer has the same containers: the choice stays, on screen too.
        state.machine = Remote::Loaded(Arc::new(status.clone()));
        view.refresh(&state);
        pump_until_idle();
        assert_eq!(
            view.selected_row_for_test().as_deref(),
            Some("a81d55e0c9f2")
        );

        // "Others" lists only the containers no agent started: the choice is not among them.
        view.set_filter_for_test(Filter::Others);
        let (_, listed) = view.containers_for_test();
        assert_eq!(listed.len(), 2);
        assert!(listed.iter().all(|id| id != "a81d55e0c9f2"));
        view.set_filter_for_test(Filter::FromAgents);
        assert_eq!(view.containers_for_test().1.len(), 6);
        view.set_filter_for_test(Filter::All);

        // The container stops: the choice goes cleanly, nothing else is chosen in its place.
        let mut without = status.clone();
        if let Some(docker) = without.docker.as_mut() {
            docker.containers.retain(|c| c.id != "a81d55e0c9f2");
        }
        state.machine = Remote::Loaded(Arc::new(without));
        view.refresh(&state);
        pump_until_idle();
        let (chosen, listed) = view.containers_for_test();
        assert_eq!(chosen, None);
        assert_eq!(listed.len(), 7);
        assert_eq!(view.selected_row_for_test(), None);
        window.destroy();
        controller.stop();
    }

    fn an_approval_banner_leaves_the_terminal_most_of_the_smallest_window() {
        use switchyard_proto::*;
        let dir = tempfile::tempdir().unwrap();
        for with_folder in [false, true] {
            let (_core, controller, ctx, id) = rig_with_agent(dir.path(), |data| {
                let session_id = data.sessions[0].id.clone();
                data.sessions[0].state = SessionState::WaitingOnMe;
                data.sessions[0].waiting_reason = Some(WaitingReason::Approval);
                let mut approval = data.approvals.first().cloned().unwrap_or_else(|| {
                    serde_json::from_value(serde_json::json!({
                        "id": "ap-1", "session_id": session_id, "capability": "local_commands",
                        "detail": "x", "requested_at": "2026-12-22T10:00:00Z"
                    }))
                    .unwrap()
                });
                approval.session_id = session_id;
                approval.decision = None;
                approval.detail = "cargo test --workspace --all-targets -- --nocapture && git push origin a-very-long-branch-name-for-the-feature-under-review".into();
                approval.warning =
                    Some("Allowing this lets the agent reach any address on the internet.".into());
                approval.folder = with_folder.then(|| ApprovalFolder {
                    path: "/home/sam/projects/shared-notes".into(),
                    name: "shared-notes".into(),
                    shown_path: "/home/sam/projects/shared-notes".into(),
                    access: "Read and write".into(),
                    about: None,
                    is_repo: false,
                    dirty: false,
                    other_agents: vec![],
                    only_whole_folder: false,
                    no_dialog: false,
                });
                data.approvals = vec![approval];
            });
            pump_until("the approval to be known", || {
                controller.snapshot().pending_for(&id).count() > 0
            });
            let terminals = crate::terminal::Terminals::new(ctx.clone());
            let view = crate::agent::AgentView::new(ctx, terminals.clone());
            let window = gtk::Window::new();
            window.set_default_size(960, 640);
            window.set_child(Some(&view.root));
            window.present();
            view.select(&id, Some(crate::ctx::Tab::Terminal), &controller.snapshot());
            pump_until("the window to be on screen", || window.is_mapped());
            pump_until_idle();
            let share = terminals.root.height() as f64 / window.height() as f64;
            fn outline(w: &gtk::Widget, depth: usize, out: &mut Vec<String>) {
                out.push(format!(
                    "{}{}:{}x{}",
                    " ".repeat(depth),
                    w.type_().name(),
                    w.width(),
                    w.height()
                ));
                let mut child = w.first_child();
                while let Some(c) = child {
                    if depth < 4 {
                        outline(&c, depth + 1, out);
                    }
                    child = c.next_sibling();
                }
            }
            // The widgets that ask for more than the window is wide, deepest first: who makes the page wide.
            fn too_wide(w: &gtk::Widget, limit: i32, out: &mut Vec<String>) {
                let (minimum, _, _, _) = w.measure(gtk::Orientation::Horizontal, -1);
                if minimum > limit {
                    let mut child = w.first_child();
                    while let Some(c) = child {
                        too_wide(&c, limit, out);
                        child = c.next_sibling();
                    }
                    let mut kids = vec![];
                    let mut child = w.first_child();
                    while let Some(c) = child {
                        let (m, _, _, _) = c.measure(gtk::Orientation::Horizontal, -1);
                        let label = c
                            .downcast_ref::<gtk::Label>()
                            .map(|l| l.text().to_string())
                            .or_else(|| {
                                c.downcast_ref::<gtk::Button>()
                                    .and_then(|b| b.label())
                                    .map(|l| l.to_string())
                            })
                            .unwrap_or_default();
                        kids.push(format!("{}[{}]:{}", c.type_().name(), label, m));
                        child = c.next_sibling();
                    }
                    out.push(format!(
                        "{}:{} children {:?}",
                        w.type_().name(),
                        minimum,
                        kids
                    ));
                }
            }
            let mut wide = vec![];
            too_wide(view.root.upcast_ref(), 960, &mut wide);
            let mut parts = vec![];
            if let Some(banner) = view.root.first_child().and_then(|c| c.next_sibling()) {
                outline(&banner, 0, &mut parts);
            }
            assert!(
                share >= 0.70,
                "folder={with_folder}: the terminal has {:.0} % of the window ({parts:?}, wider than 960: {wide:?}, window {})",
                share * 100.0,
                window.height()
            );
            // No button is wider than the window or cut at its edge.
            let mut buttons = vec![];
            collect_buttons(view.root.upcast_ref(), &mut buttons);
            // The page must fit the smallest window: it asked for 1021 px once.
            assert!(
                window.width() <= 960 && view.root.width() <= 960,
                "folder={with_folder}: the page is {} px wide in a window {} px wide; wider than 960: {wide:?}",
                view.root.width(),
                window.width()
            );
            assert!(
                buttons.len() >= if with_folder { 2 } else { 4 },
                "the banner has its buttons (folder={with_folder}, banner visible: {:?}, mapped: {}, pending: {})",
                view.root.first_child().and_then(|c| c.next_sibling()).map(|b| (b.is_visible(), b.is_mapped(), b.width(), b.height())),
                view.root.is_mapped(),
                controller.snapshot().pending_for(&id).count()
            );
            for button in buttons {
                if let Some(bounds) = button.compute_bounds(&window) {
                    assert!(
                        bounds.x() >= 0.0
                            && bounds.x() + bounds.width() <= window.width() as f32 + 1.0,
                        "a button is cut off: {:?} at {:?} in a window {} wide (content {})",
                        button.label(),
                        bounds,
                        window.width(),
                        view.root.width()
                    );
                }
            }
            window.destroy();
            controller.stop();
        }
    }

    fn collect_buttons(widget: &gtk::Widget, out: &mut Vec<gtk::Button>) {
        if let Some(button) = widget.downcast_ref::<gtk::Button>() {
            let label = button.label().unwrap_or_default();
            let ours = matches!(
                label.as_str(),
                "Allow once" | "Allow for this agent" | "Always" | "Deny..." | "Only this file"
            ) || (label.starts_with("Allow ") && label.ends_with("for this session"));
            if ours && button.is_mapped() {
                out.push(button.clone());
            }
        }
        let mut child = widget.first_child();
        while let Some(c) = child {
            collect_buttons(&c, out);
            child = c.next_sibling();
        }
    }

    fn the_terminal_menu_offers_copy_and_paste() {
        let terminal = vte::Terminal::new();
        let popover = crate::terminal::context_menu(&terminal);
        let model = popover.menu_model().expect("a menu");
        let labels: Vec<String> = (0..model.n_items())
            .filter_map(|i| {
                model
                    .item_attribute_value(i, "label", None)
                    .and_then(|v| v.get::<String>())
            })
            .collect();
        assert_eq!(labels, ["Copy", "Paste"]);
        assert_eq!(popover.parent().as_ref(), Some(terminal.upcast_ref()));
    }

    fn rig_with_agent(
        dir: &std::path::Path,
        edit: impl FnOnce(&mut app_core::testing::FakeData),
    ) -> (
        app_core::testing::FakeCore,
        app_core::controller::Controller,
        Rc<crate::ctx::Ctx>,
        String,
    ) {
        use app_core::client::ClientConfig;
        use app_core::controller::Controller;
        use app_core::testing::{sample_data, FakeCore};
        let socket = dir.join("core.sock");
        let mut data = sample_data();
        data.direct_terminal = true;
        edit(&mut data);
        let id = data.sessions[0].id.clone();
        let core = FakeCore::start(&socket, data);
        let controller = Controller::new(ClientConfig::new(&socket));
        controller.start();
        pump_until("the app to know the agent", || {
            controller.snapshot().direct_terminal()
                && controller.snapshot().agents.contains_key(&id)
                && controller.snapshot().loaded_once
        });
        let (commands, _keep) = async_channel::unbounded();
        let ctx = Rc::new(crate::ctx::Ctx::new(
            controller.clone(),
            commands,
            adw::ToastOverlay::new(),
            Default::default(),
            dir.join("view.json"),
        ));
        std::mem::forget(_keep);
        (core, controller, ctx, id)
    }

    fn a_terminal_that_ended_says_so_below_its_last_screen() {
        use switchyard_proto::*;
        let dir = tempfile::tempdir().unwrap();
        let (_core, controller, ctx, id) = rig_with_agent(dir.path(), |data| {
            data.sessions[0].state = SessionState::WaitingOnMe;
            data.sessions[0].waiting_reason = None;
            data.sessions[0].terminal = TerminalStatus::None;
        });
        let terminals = crate::terminal::Terminals::new(ctx);
        let session = controller.snapshot().agents[&id].clone();
        controller.set_on_screen(Some(id.clone()));
        terminals.show(&session, false);
        terminals.run_for_test(&id, vec!["true".into()]);
        pump_until("the program to end and the bar to say so", || {
            terminals.ended_bar_text(&id).is_some()
        });
        assert_eq!(
            terminals.ended_bar_text(&id).as_deref(),
            Some("This agent's terminal has ended.")
        );
        assert!(terminals.shows_terminal(&id), "the last screen stays");
        controller.stop();
    }

    fn selecting_a_sleeping_agent_shows_start_and_start_opens_its_terminal() {
        use app_core::client::ClientConfig;
        use app_core::controller::Controller;
        use app_core::testing::{sample_data, FakeCore};
        use switchyard_proto::{SessionState, TerminalStatus};

        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("core.sock");
        let mut data = sample_data();
        data.direct_terminal = true;
        let id = data.sessions[0].id.clone();
        {
            let s = &mut data.sessions[0];
            s.state = SessionState::WaitingOnMe;
            s.waiting_reason = None;
            s.terminal = TerminalStatus::None;
            s.created_at = chrono::Utc::now() - chrono::Duration::days(9);
            s.last_event_at = Some(chrono::Utc::now() - chrono::Duration::days(4));
        }
        let core = FakeCore::start(&socket, data);
        let controller = Controller::new(ClientConfig::new(&socket));
        controller.start();
        pump_until("the app to know the agent", || {
            controller.snapshot().direct_terminal()
                && controller.snapshot().agents.contains_key(&id)
        });
        let session = controller.snapshot().agents[&id].clone();
        let (commands, _keep) = async_channel::unbounded();
        let ctx = Rc::new(crate::ctx::Ctx::new(
            controller.clone(),
            commands,
            adw::ToastOverlay::new(),
            Default::default(),
            dir.path().join("view.json"),
        ));
        let terminals = crate::terminal::Terminals::new(ctx);
        let asked = || {
            core.methods_called()
                .iter()
                .filter(|m| *m == "sessions.attach_command")
                .count()
        };

        controller.set_on_screen(Some(id.clone()));
        terminals.show(&session, false);
        pump_until("Core to hear what is on screen", || {
            core.last_params("terminals.register")
                .is_some_and(|p| p["on_screen"] == id.as_str())
        });
        pump_until_idle();
        assert_eq!(asked(), 0, "selecting it opens no terminal");
        let start = terminals.page_button(&id).expect("a button");
        assert_eq!(start.label().as_deref(), Some("Start"));

        start.emit_clicked();
        pump_until("Start to open a terminal", || {
            asked() == 1 && terminals.shows_terminal(&id)
        });
        controller.stop();
    }

    fn real_yard_run_is_stopped_by_quit() {
        use app_core::client::ClientConfig;
        use app_core::controller::{Controller, StopAll};
        use app_core::terminalhost::{QuitReason, STOP_ALL_LIMIT};
        use app_core::testing::{FakeCore, FakeData};

        let yard = std::env::var("SWITCHYARD_YARD").expect(
            "SWITCHYARD_YARD must name the built `yard` (container-test.sh builds it and sets it)",
        );
        let dir = tempfile::tempdir().unwrap();
        let started_file = dir.path().join("cli-started");
        let cli = dir.path().join("cli.sh");
        std::fs::write(
            &cli,
            format!(
                "#!/bin/sh\n: > '{}'\necho CLI-IS-RUNNING\nwhile :; do sleep 0.1; done\n",
                started_file.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&cli, std::os::unix::fs::PermissionsExt::from_mode(0o755))
            .unwrap();

        let mut data = FakeData::default();
        data.direct_terminal = true;
        data.launches.insert(
            "ag-1".into(),
            switchyard_proto::Launch {
                run_id: "run-1".into(),
                generation: 1,
                kind: switchyard_proto::LaunchKind::Local,
                argv: vec![cli.display().to_string()],
                env: [("PATH".to_string(), "/usr/bin:/bin".to_string())].into(),
                cwd: dir.path().display().to_string(),
                stop: switchyard_proto::StopPlan::default(),
            },
        );
        let socket = dir.path().join("core.sock");
        let core = FakeCore::start(&socket, data);
        let controller = Controller::new(ClientConfig::new(&socket));
        controller.start();
        pump_until("the app to be connected", || {
            controller.snapshot().is_connected() && controller.snapshot().direct_terminal()
        });

        // The terminal is not in any window.
        let terminal = vte::Terminal::new();
        let ended = Rc::new(Cell::new(None));
        let sink = ended.clone();
        terminal.connect_child_exited(move |_, status| sink.set(Some(status)));
        let mut env = environment(&controller.client_id());
        env.retain(|e| !e.starts_with("SWITCHYARD_SOCKET="));
        env.push(format!("SWITCHYARD_SOCKET={}", socket.display()));
        spawn(&terminal, &[yard, "run".into(), "ag-1".into()], &env, |r| {
            r.expect("yard run started");
        });
        pump_until("the CLI to start under yard run", || started_file.exists());
        pump_until("Core to hear the run started", || {
            core.methods_called().iter().any(|m| m == "runs.started")
        });
        let claim = core.last_params("runs.claim").unwrap();
        assert_eq!(claim["session_id"], "ag-1");
        assert_eq!(claim["client_id"], controller.client_id().as_str());
        pump_until("the CLI's output to be read", || {
            terminal
                .text_format(vte::Format::Text)
                .is_some_and(|t| t.contains("CLI-IS-RUNNING"))
        });

        let answer = Rc::new(RefCell::new(None));
        let sink = answer.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        controller.stop_all_runs(QuitReason::Quit, STOP_ALL_LIMIT, move |a| {
            let _ = tx.send(a);
        });
        pump_until("Core to answer runs.stop_all", || {
            if let Ok(a) = rx.try_recv() {
                *sink.borrow_mut() = Some(a);
            }
            answer.borrow().is_some()
        });
        assert_eq!(
            *answer.borrow(),
            Some(StopAll::Stopped {
                stopped: 1,
                remaining: 0
            })
        );
        let exited = core.last_params("runs.exited").expect("yard run reported");
        assert_eq!(exited["run_id"], "run-1");
        assert_eq!(exited["cause"], "stopped");
        pump_until("the terminal's process to end", || ended.get().is_some());
        controller.stop();
    }
}
