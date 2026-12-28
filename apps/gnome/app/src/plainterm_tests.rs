//! Plain terminals with a real VTE and a real shell, and their rows in the sidebar, against the fake Core.
//! Called from the one test that owns GTK (`runterm::tests`).

use crate::panel_tests::{all, named};
use crate::plainterm::PlainTerminals;
use crate::runterm::tests::{pump_until, pump_until_idle, rig_with_agent};
use crate::sidebar::Sidebar;
use adw::prelude::*;
use app_core::plainterm::{self, Run};
use std::rc::Rc;
use vte::prelude::*;

fn alive(pid: i32) -> bool {
    std::path::Path::new(&format!("/proc/{pid}")).exists()
}

fn rig(dir: &std::path::Path) -> (Rc<crate::ctx::Ctx>, Rc<PlainTerminals>, adw::Window) {
    let (_core, _controller, ctx, _) = rig_with_agent(dir, |_| {});
    let plain = PlainTerminals::new(ctx.clone());
    let window = adw::Window::new();
    // The smallest window the app has.
    window.set_default_size(360, 400);
    window.set_content(Some(&plain.root));
    window.present();
    pump_until("the window", || plain.root.is_mapped());
    (ctx, plain, window)
}

fn open(ctx: &Rc<crate::ctx::Ctx>, folder: &str) -> String {
    let added = plainterm::add(&mut ctx.view.borrow_mut().terminals, folder, "/nowhere");
    added.id
}

/// The owner's shell runs in the folder of the row without anything of an agent in its environment, ends
/// by itself and starts again; closing it ends what runs in it.
fn a_shell_runs_in_its_folder_ends_and_starts_again_and_close_ends_it() {
    let dir = tempfile::tempdir().unwrap();
    let (ctx, plain, window) = rig(dir.path());
    let work = tempfile::tempdir().unwrap();
    let folder = work.path().canonicalize().unwrap();
    let id = open(&ctx, folder.to_str().unwrap());
    assert_eq!(
        plain.open_count(),
        0,
        "nothing starts before the row is opened"
    );
    // As if the app had been started from an agent's terminal.
    std::env::set_var("SWITCHYARD_SESSION_ID", "an-agent");
    plain.show(&id);
    pump_until("the shell", || plain.pid_of(&id).is_some());
    assert_eq!(plain.open_count(), 1);
    let (here, env) = (work.path().join("here"), work.path().join("env"));
    let line = format!("pwd > {}; env > {}; exit\n", here.display(), env.display());
    plain.terminal_of(&id).unwrap().feed_child(line.as_bytes());
    pump_until("the shell to have written", || env.exists());
    pump_until("the shell to end", || plain.run_of(&id) == Some(Run::Ended));
    assert_eq!(
        std::fs::read_to_string(&here).unwrap().trim(),
        folder.to_str().unwrap()
    );
    let environment = std::fs::read_to_string(&env).unwrap();
    std::env::remove_var("SWITCHYARD_SESSION_ID");
    assert!(!environment.contains("SWITCHYARD_"), "{environment}");
    // The terminal's own, also when the app was opened from an agent's terminal.
    let line_of = |name: &str| environment.lines().filter(|l| l.starts_with(name)).count();
    let has = |line: &str| environment.lines().any(|l| l == line);
    assert!(has("TERM=xterm-256color"), "{environment}");
    assert!(has("COLORTERM=truecolor"), "{environment}");
    assert_eq!((line_of("TERM="), line_of("COLORTERM=")), (1, 1));
    assert_eq!(plain.open_count(), 0);
    let again: gtk::Button = named(plain.root.upcast_ref(), "sy-term-again")
        .downcast()
        .unwrap();
    assert!(
        again.is_visible(),
        "the row stays and offers to start again"
    );
    again.emit_clicked();
    pump_until("the new shell", || plain.run_of(&id) == Some(Run::Running));
    let terminal = plain.terminal_of(&id).unwrap();
    assert!(terminal.is_focus(), "the keyboard is in the new terminal");
    // Files pasted or dropped on it are not attachments: Core does not know this terminal.
    assert!(terminal.activate_action("files.paste", None).is_err());

    window.destroy();
}

/// The pids of the processes that run `sleep <seconds>`.
fn sleepers(seconds: &str) -> Vec<i32> {
    let wanted = format!("sleep\0{seconds}\0");
    std::fs::read_dir("/proc")
        .unwrap()
        .flatten()
        .filter_map(|e| {
            let pid = e.file_name().to_string_lossy().parse::<i32>().ok()?;
            let text = std::fs::read(e.path().join("cmdline")).ok()?;
            String::from_utf8_lossy(&text)
                .starts_with(&wanted)
                .then_some(pid)
        })
        .collect()
}

/// Presses the button of the question that has this label.
pub(crate) fn press(dialog: &adw::Dialog, label: &str) {
    let buttons = all(dialog.upcast_ref(), &|w| {
        w.downcast_ref::<gtk::Button>()
            .is_some_and(|b| b.label().as_deref() == Some(label))
    });
    buttons[0]
        .downcast_ref::<gtk::Button>()
        .unwrap()
        .emit_clicked();
}

/// Does `click`, which asks a question, and presses `label` on the question that comes. The dialog may be
/// fading out for a while after: its answer is what counts.
fn ask_and_press(window: &adw::Window, click: impl FnOnce(), label: &str) {
    let before = window.visible_dialog();
    click();
    pump_until("the question", || {
        window.visible_dialog().is_some() && window.visible_dialog() != before
    });
    press(&window.visible_dialog().unwrap(), label);
}

/// Close asks while a program runs in front or behind, and then ends the shell and all of its session.
fn close_asks_and_ends_the_shell_and_what_runs_in_its_session() {
    let dir = tempfile::tempdir().unwrap();
    let (ctx, plain, window) = rig(dir.path());
    let work = tempfile::tempdir().unwrap();
    let id = open(&ctx, work.path().to_str().unwrap());
    // A child in front, and one that was put in the background with job control.
    let program = "set -m; sleep 300 & sleep 301";
    plain.start_with(&id, vec!["sh".into(), "-c".into(), program.into()]);
    plain.show(&id);
    pump_until("both programs", || {
        !sleepers("300").is_empty() && !sleepers("301").is_empty()
    });
    let (behind, front) = (sleepers("300")[0], sleepers("301")[0]);
    let close: gtk::Button = named(plain.root.upcast_ref(), "sy-term-close")
        .downcast()
        .unwrap();
    ask_and_press(&window, || close.emit_clicked(), "Cancel");
    assert!(alive(behind) && alive(front), "Cancel ends nothing");
    assert_eq!(ctx.view.borrow().terminals.len(), 1, "and the row stays");
    ask_and_press(&window, || close.emit_clicked(), "Close");
    pump_until("them to be gone", || !alive(behind) && !alive(front));
    assert!(ctx.view.borrow().terminals.is_empty(), "the row is removed");
    pump_until_idle();
    window.destroy();
}

/// What a shell that ended by itself left running goes when its terminal is closed.
fn close_after_exit_ends_what_the_shell_left_running() {
    let dir = tempfile::tempdir().unwrap();
    let (ctx, plain, window) = rig(dir.path());
    let id = open(&ctx, dir.path().to_str().unwrap());
    plain.start_with(
        &id,
        vec![
            "sh".into(),
            "-c".into(),
            "set -m; sleep 302 & exit 0".into(),
        ],
    );
    plain.show(&id);
    pump_until("the shell to end", || plain.run_of(&id) == Some(Run::Ended));
    pump_until("the program", || !sleepers("302").is_empty());
    let left = sleepers("302")[0];
    named(plain.root.upcast_ref(), "sy-term-close")
        .downcast::<gtk::Button>()
        .unwrap()
        .emit_clicked();
    pump_until("it to be gone", || !alive(left));
    pump_until_idle();
    window.destroy();
}

/// A shell that comes up after its terminal was closed is ended at once.
fn a_shell_that_starts_after_close_is_ended() {
    let dir = tempfile::tempdir().unwrap();
    let (ctx, plain, window) = rig(dir.path());
    let work = tempfile::tempdir().unwrap();
    let id = open(&ctx, work.path().to_str().unwrap());
    plain.start_with(&id, vec!["sh".into(), "-c".into(), "exec sleep 303".into()]);
    // Before the shell is there, nothing is known about it: closing asks, and the answer is yes.
    let close: gtk::Button = named(plain.root.upcast_ref(), "sy-term-close")
        .downcast()
        .unwrap();
    ask_and_press(&window, || close.emit_clicked(), "Close");
    let began = std::time::Instant::now();
    while began.elapsed() < std::time::Duration::from_secs(3) {
        pump_until_idle();
    }
    assert!(sleepers("303").iter().all(|p| !alive(*p)));
    assert!(ctx.said.borrow().is_empty(), "no toast: {:?}", ctx.said);
    window.destroy();
}

/// The closures of a terminal's controllers do not keep the terminal alive.
fn a_terminal_that_is_let_go_of_is_freed() {
    let terminal = vte::Terminal::new();
    crate::terminal::prepare(&terminal);
    crate::terminal::clipboard_keys(&terminal);
    let popover = crate::terminal::context_menu(&terminal);
    let weak = terminal.downgrade();
    drop(popover);
    drop(terminal);
    pump_until_idle();
    assert!(weak.upgrade().is_none());
}

/// A folder that is gone: the page says so, nothing is created, and the home folder is offered.
fn a_folder_that_is_gone_is_said_and_the_home_folder_is_offered() {
    let dir = tempfile::tempdir().unwrap();
    let (ctx, plain, window) = rig(dir.path());
    let gone = dir.path().join("gone");
    let id = open(&ctx, gone.to_str().unwrap());
    plain.show(&id);
    pump_until_idle();
    assert_eq!(plain.run_of(&id), Some(Run::NotStarted));
    assert!(!gone.exists());
    let home: gtk::Button = named(plain.root.upcast_ref(), "sy-term-home")
        .downcast()
        .unwrap();
    assert!(home.is_mapped());
    home.emit_clicked();
    pump_until("the shell", || plain.run_of(&id) == Some(Run::Running));
    assert_eq!(
        ctx.view.borrow().terminals[0].folder,
        crate::plainterm::home_folder()
    );
    assert!(!gone.exists());
    window.destroy();
}

/// A name with a dollar sign, spaces, quotes and a leading dash is the folder, exactly.
fn a_strange_folder_name_opens_that_folder() {
    let dir = tempfile::tempdir().unwrap();
    let (ctx, plain, window) = rig(dir.path());
    let work = tempfile::tempdir().unwrap();
    let strange = work
        .path()
        .canonicalize()
        .unwrap()
        .join("-a $HOME 'b' \"c\"");
    std::fs::create_dir(&strange).unwrap();
    let id = open(&ctx, strange.to_str().unwrap());
    let here = work.path().join("here");
    plain.start_with(
        &id,
        vec![
            "sh".into(),
            "-c".into(),
            format!("pwd > {}; exec sleep 300", here.display()),
        ],
    );
    pump_until("the folder", || here.exists());
    pump_until("what was written", || {
        std::fs::read_to_string(&here).is_ok_and(|t| t.ends_with('\n'))
    });
    assert_eq!(
        std::fs::read_to_string(&here)
            .unwrap()
            .trim_end_matches('\n'),
        strange.to_str().unwrap()
    );
    plain.close(&id, &window);
    pump_until_idle();
    window.destroy();
}

/// Start again with the folder gone says so, and makes no shell.
fn start_again_after_the_folder_went_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let (ctx, plain, window) = rig(dir.path());
    let work = tempfile::tempdir().unwrap();
    let folder = work.path().join("here");
    std::fs::create_dir(&folder).unwrap();
    let id = open(&ctx, folder.to_str().unwrap());
    plain.start_with(&id, vec!["sh".into(), "-c".into(), "exit 0".into()]);
    plain.show(&id);
    pump_until("the shell to end", || plain.run_of(&id) == Some(Run::Ended));
    std::fs::remove_dir(&folder).unwrap();
    let again: gtk::Button = named(plain.root.upcast_ref(), "sy-term-again")
        .downcast()
        .unwrap();
    again.emit_clicked();
    pump_until_idle();
    assert_eq!(plain.run_of(&id), Some(Run::Ended), "no shell was made");
    assert!(!folder.exists(), "nothing was created");
    let home: gtk::Button = named(plain.root.upcast_ref(), "sy-term-home")
        .downcast()
        .unwrap();
    assert!(home.is_mapped(), "the page says the folder is gone");
    window.destroy();
}

/// A program in the background or stopped with Ctrl+Z makes the shell busy too; an idle shell is not.
fn a_program_in_the_background_makes_the_shell_busy() {
    let dir = tempfile::tempdir().unwrap();
    let (ctx, plain, window) = rig(dir.path());
    let id = open(&ctx, dir.path().to_str().unwrap());
    plain.start_with(&id, vec!["sh".into(), "-c".into(), "read line".into()]);
    pump_until("the shell", || plain.pid_of(&id).is_some());
    pump_until("it to be idle", || plain.busy_of(&id) == Some(false));
    // Short, so that nothing is left behind.
    plain.start_with(&id, vec!["sh".into(), "-c".into(), "sleep 4 & wait".into()]);
    pump_until("the background program", || {
        plain.busy_of(&id) == Some(true)
    });
    window.destroy();
}

/// The section is always there, says so when empty, and lists terminals apart from the agents.
fn the_sidebar_lists_terminals_below_the_agents() {
    let dir = tempfile::tempdir().unwrap();
    let (_core, controller, ctx, _) = rig_with_agent(dir.path(), |_| {});
    let sidebar = Sidebar::new(ctx.clone());
    let window = gtk::Window::new();
    window.set_default_size(360, 400);
    window.set_child(Some(&sidebar.root));
    window.present();
    let refresh = || {
        sidebar.refresh(&controller.snapshot());
        pump_until_idle();
    };
    refresh();
    let root = sidebar.root.clone().upcast::<gtk::Widget>();
    let by = |name: &str| all(&root, &|w| w.widget_name() == name);
    let version = by("sy-version").pop().and_downcast::<gtk::Label>().unwrap();
    assert_eq!(version.text(), app_core::updates::version_line());
    assert_eq!(by("sy-new-terminal").len(), 1, "the + is always there");
    assert_eq!(by("sy-no-terminals").len(), 1);
    let agents_before = controller.snapshot().agents.len();
    let id = open(&ctx, "/home/sam");
    refresh();
    assert!(by("sy-no-terminals").is_empty());
    assert_eq!(by(&format!("terminal:{id}")).len(), 1);
    assert_eq!(
        controller.snapshot().agents.len(),
        agents_before,
        "no agent"
    );
    // A long name is cut and does not widen the sidebar; the tooltip has the whole name and the folder.
    let (narrow, ..) = sidebar.root.measure(gtk::Orientation::Horizontal, -1);
    let long = open(
        &ctx,
        &format!("/srv/{}", "a-very-long-folder-name".repeat(12)),
    );
    plainterm::rename(
        &mut ctx.view.borrow_mut().terminals,
        &long,
        &"long ".repeat(60),
    );
    refresh();
    let row = by(&format!("terminal:{long}")).pop().unwrap();
    let (wide, ..) = sidebar.root.measure(gtk::Orientation::Horizontal, -1);
    assert_eq!(wide, narrow, "the sidebar did not grow");
    assert!(row.tooltip_text().unwrap().contains("/srv/a-very-long"));
    window.destroy();
}

pub(crate) fn plain_terminals() {
    a_shell_runs_in_its_folder_ends_and_starts_again_and_close_ends_it();
    a_folder_that_is_gone_is_said_and_the_home_folder_is_offered();
    close_asks_and_ends_the_shell_and_what_runs_in_its_session();
    close_after_exit_ends_what_the_shell_left_running();
    a_shell_that_starts_after_close_is_ended();
    a_terminal_that_is_let_go_of_is_freed();
    a_strange_folder_name_opens_that_folder();
    start_again_after_the_folder_went_says_so();
    a_program_in_the_background_makes_the_shell_busy();
    the_sidebar_lists_terminals_below_the_agents();
}
