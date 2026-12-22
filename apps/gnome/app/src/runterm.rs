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
    use adw::prelude::*;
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
        assert_eq!(
            *answers.borrow(),
            vec![app_core::terminalhost::QuitAnswer::Cancel]
        );

        // Quit is only the Quit button, and an answer is delivered once even if the dialog then closes.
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
        assert_eq!(
            *answers.borrow(),
            vec![app_core::terminalhost::QuitAnswer::Quit]
        );
    }
}
