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

fn rig(dir: &std::path::Path) -> (Rc<crate::ctx::Ctx>, Rc<PlainTerminals>, gtk::Window) {
    let (_core, _controller, ctx, _) = rig_with_agent(dir, |_| {});
    let plain = PlainTerminals::new(ctx.clone());
    let window = gtk::Window::new();
    window.set_default_size(900, 600);
    window.set_child(Some(&plain.root));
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

    // Close ends the shell and what runs in it.
    let pid_file = work.path().join("pid");
    let program = format!("echo $$ > {}; exec sleep 300", pid_file.display());
    plain.start_with(&id, vec!["sh".into(), "-c".into(), program]);
    pump_until("the program", || pid_file.exists());
    let pid: i32 = std::fs::read_to_string(&pid_file)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    assert!(alive(pid));
    let close: gtk::Button = named(plain.root.upcast_ref(), "sy-term-close")
        .downcast()
        .unwrap();
    close.emit_clicked();
    pump_until("the shell to be gone", || !alive(pid));
    assert!(ctx.view.borrow().terminals.is_empty(), "the row is removed");
    pump_until_idle();
    window.destroy();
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

/// The section is always there, says so when empty, and lists terminals apart from the agents.
fn the_sidebar_lists_terminals_below_the_agents() {
    let dir = tempfile::tempdir().unwrap();
    let (_core, controller, ctx, _) = rig_with_agent(dir.path(), |_| {});
    let sidebar = Sidebar::new(ctx.clone());
    let window = gtk::Window::new();
    window.set_default_size(320, 900);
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
    window.destroy();
}

pub(crate) fn plain_terminals() {
    a_shell_runs_in_its_folder_ends_and_starts_again_and_close_ends_it();
    a_folder_that_is_gone_is_said_and_the_home_folder_is_offered();
    the_sidebar_lists_terminals_below_the_agents();
}
