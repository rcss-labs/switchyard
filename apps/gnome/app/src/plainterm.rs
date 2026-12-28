//! Plain terminals: the owner's login shell in a VTE terminal, under "Terminals" in the sidebar. No agent
//! is behind one and Core does not know it (docs/superpowers/specs/2026-12-28-terminals-and-places-design.md).
//! The rules are in `app_core::plainterm`; this keeps the terminals alive while their page is not shown,
//! as the terminals of agents are, and starts a shell only when its row is opened.

use crate::ctx::{Ctx, UiCommand};
use crate::terminal_look::{self, SystemStore};
use crate::util::*;
use adw::prelude::*;
use app_core::plainterm::{self, Run, View};
use gtk::glib;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use vte::prelude::*;

const ENDED: &str = "The shell has ended.";
const START_AGAIN: &str = "Start again";

struct Page {
    outer: gtk::Box,
    stack: gtk::Stack,
    ended_bar: gtk::Box,
    status: adw::StatusPage,
    terminal: RefCell<Option<vte::Terminal>>,
    run: Cell<Run>,
    /// The shell's process, to tell whether a program runs in it.
    pid: Cell<Option<i32>>,
    /// The number of the shell's session, kept after it ended: what it left running is of it.
    session: Cell<Option<i32>>,
    /// A shell that ended or was replaced does not change the page of the one that follows.
    generation: Cell<u64>,
}

pub struct PlainTerminals {
    pub root: gtk::Stack,
    ctx: Rc<Ctx>,
    pages: RefCell<HashMap<String, Rc<Page>>>,
    watchers: RefCell<Vec<gtk::gio::Settings>>,
    reload_pending: Cell<bool>,
}

/// The stat lines of every process there is, None when they cannot be read.
fn process_stats() -> Option<Vec<String>> {
    let dir = std::fs::read_dir("/proc").ok()?;
    Some(
        dir.flatten()
            .filter(|e| {
                e.file_name()
                    .to_string_lossy()
                    .bytes()
                    .all(|b| b.is_ascii_digit())
            })
            .filter_map(|e| std::fs::read_to_string(e.path().join("stat")).ok())
            .collect(),
    )
}

/// Ends the shell of session `session` and everything of that session: the hangup a terminal that is closed
/// gives (and a continue, for what was stopped with Ctrl+Z, which would not hear it otherwise).
fn hang_up(session: i32, shell_alive: bool) {
    let stats = process_stats().unwrap_or_default();
    let members = plainterm::session_members(
        stats.iter().map(String::as_str),
        session as i64,
        shell_alive,
    );
    for pid in members {
        // SAFETY: plain system calls with a process id and a signal number.
        unsafe {
            libc::kill(pid as i32, libc::SIGHUP);
            libc::kill(pid as i32, libc::SIGCONT);
        }
    }
    if shell_alive {
        // SAFETY: as above.
        unsafe {
            libc::kill(-session, libc::SIGHUP);
        }
    }
}

/// The owner's login shell, from the password file, else `$SHELL`.
fn user_shell() -> Option<String> {
    use gtk::glib::translate::FromGlibPtrFull;
    // A plain C getter of the loaded library; the string is ours to free.
    let shell = unsafe {
        let ptr = vte::ffi::vte_get_user_shell();
        (!ptr.is_null()).then(|| glib::GString::from_glib_full(ptr).to_string())
    };
    shell
        .filter(|s| !s.is_empty())
        .or_else(|| std::env::var("SHELL").ok())
}

pub fn home_folder() -> String {
    glib::home_dir().to_string_lossy().into_owned()
}

impl PlainTerminals {
    pub fn new(ctx: Rc<Ctx>) -> Rc<PlainTerminals> {
        let root = gtk::Stack::new();
        root.set_vexpand(true);
        root.set_hexpand(true);
        root.add_css_class("sy-terminal-frame");
        root.add_named(&adw::StatusPage::new(), Some("none"));
        let this = Rc::new(PlainTerminals {
            root,
            ctx,
            pages: RefCell::default(),
            watchers: RefCell::default(),
            reload_pending: Cell::new(false),
        });
        this.watch();
        this
    }

    /// Follows the desktop's terminal as the terminals of agents do: its profile, light or dark, the font.
    fn watch(self: &Rc<Self>) {
        let mut watchers = vec![];
        for (schema, path) in terminal_look::watched(&SystemStore) {
            let Some(settings) = terminal_look::open(schema, path.as_deref()) else {
                continue;
            };
            let weak = Rc::downgrade(self);
            settings.connect_changed(None, move |_, _| {
                let Some(this) = weak.upgrade() else { return };
                // One reload for a burst of changes.
                if this.reload_pending.replace(true) {
                    return;
                }
                glib::idle_add_local_once(move || {
                    this.reload_pending.set(false);
                    this.reload();
                });
            });
            watchers.push(settings);
        }
        *self.watchers.borrow_mut() = watchers;
    }

    fn reload(self: &Rc<Self>) {
        let look = terminal_look::load(&SystemStore);
        for page in self.pages.borrow().values() {
            if let Some(terminal) = page.terminal.borrow().as_ref() {
                let holder = terminal.parent().and_downcast::<gtk::ScrolledWindow>();
                crate::terminal::apply(terminal, &look, holder.as_ref());
            }
        }
        // The default profile may be another one now.
        self.watch();
    }

    fn saved(&self, id: &str) -> Option<app_core::plainterm::SavedTerminal> {
        let view = self.ctx.view.borrow();
        view.terminals.iter().find(|t| t.id == id).cloned()
    }

    fn page_for(self: &Rc<Self>, id: &str) -> Rc<Page> {
        if let Some(page) = self.pages.borrow().get(id) {
            return page.clone();
        }
        let status = adw::StatusPage::new();
        status.add_css_class("compact");
        status.add_css_class("background");
        status.set_hexpand(true);
        status.set_vexpand(true);
        let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        buttons.set_halign(gtk::Align::Center);
        let go_home = pill_button("Use the home folder", true);
        go_home.set_widget_name("sy-term-home");
        let close_gone = pill_button("Close", false);
        close_gone.set_widget_name("sy-term-close-gone");
        buttons.append(&go_home);
        buttons.append(&close_gone);
        status.set_child(Some(&buttons));
        let stack = gtk::Stack::new();
        stack.set_vexpand(true);
        stack.add_named(&status, Some("status"));
        // Below the last screen of a shell that ended: what happened, and what to do.
        let ended_bar = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        ended_bar.add_css_class("toolbar");
        ended_bar.set_visible(false);
        let text = label(ENDED);
        text.set_hexpand(true);
        let again = pill_button(START_AGAIN, true);
        again.set_widget_name("sy-term-again");
        let close = pill_button("Close", false);
        close.set_widget_name("sy-term-close");
        for w in [
            text.upcast_ref::<gtk::Widget>(),
            again.upcast_ref(),
            close.upcast_ref(),
        ] {
            w.set_valign(gtk::Align::Center);
            ended_bar.append(w);
        }
        let outer = gtk::Box::new(gtk::Orientation::Vertical, 0);
        outer.append(&stack);
        outer.append(&ended_bar);
        let page = Rc::new(Page {
            outer,
            stack,
            ended_bar,
            status,
            terminal: RefCell::new(None),
            run: Cell::new(Run::NotStarted),
            pid: Cell::new(None),
            session: Cell::new(None),
            generation: Cell::new(0),
        });
        self.root.add_named(&page.outer, Some(id));
        self.pages.borrow_mut().insert(id.to_string(), page.clone());
        let (this, shell) = (Rc::downgrade(self), id.to_string());
        again.connect_clicked(move |_| {
            if let Some(this) = this.upgrade() {
                this.start(&shell);
            }
        });
        for button in [&close, &close_gone] {
            let (this, shell) = (Rc::downgrade(self), id.to_string());
            button.connect_clicked(move |b| {
                if let Some(this) = this.upgrade() {
                    this.close(&shell, b);
                }
            });
        }
        let (this, shell) = (Rc::downgrade(self), id.to_string());
        go_home.connect_clicked(move |_| {
            if let Some(this) = this.upgrade() {
                this.use_home_folder(&shell);
            }
        });
        page
    }

    /// Brings the terminal of `id` to the front; its shell starts now if it never did.
    pub fn show(self: &Rc<Self>, id: &str) {
        if self.saved(id).is_none() {
            return;
        }
        self.page_for(id);
        // The keyboard goes to the terminal when its page comes to the front, not at every refresh.
        let arrives = self.root.visible_child_name().as_deref() != Some(id);
        self.root.set_visible_child_name(id);
        self.update(id, arrives);
    }

    /// The keyboard goes to the shell of `id`, when it runs: coming back to a terminal from another page.
    pub fn focus(&self, id: &str) {
        let page = self.pages.borrow().get(id).cloned();
        if let Some(t) = page
            .filter(|p| p.run.get() == Run::Running)
            .and_then(|p| p.terminal.borrow().clone())
        {
            t.grab_focus();
        }
    }

    /// What the page shows now, from the state of the shell and of the folder.
    fn update(self: &Rc<Self>, id: &str, focus: bool) {
        let (Some(page), Some(saved)) = (self.pages.borrow().get(id).cloned(), self.saved(id))
        else {
            return;
        };
        page.ended_bar.set_visible(false);
        // A shell that runs is not taken away by its folder, and the folder is not looked at then: on a
        // network mount that has gone, looking would block the app at every refresh.
        let there = page.run.get() == Run::Running || plainterm::folder_there(&saved.folder);
        match plainterm::view(page.run.get(), there) {
            View::Start => self.start(id),
            View::Terminal => {
                page.stack.set_visible_child_name("terminal");
                if let Some(t) = page.terminal.borrow().as_ref().filter(|_| focus) {
                    t.grab_focus();
                }
            }
            View::Ended => {
                page.stack.set_visible_child_name("terminal");
                page.ended_bar.set_visible(true);
            }
            View::FolderGone => {
                page.status.set_icon_name(Some("dialog-warning-symbolic"));
                page.status.set_title("The folder is gone");
                // The description of a status page is markup, and a folder name may hold anything.
                page.status
                    .set_description(Some(&glib::markup_escape_text(&saved.folder)));
                page.stack.set_visible_child_name("status");
            }
        }
    }

    /// "Use the home folder": the terminal is kept, in the home folder from now on.
    fn use_home_folder(self: &Rc<Self>, id: &str) {
        {
            let mut view = self.ctx.view.borrow_mut();
            if let Some(t) = view.terminals.iter_mut().find(|t| t.id == id) {
                t.folder = home_folder();
            }
        }
        self.ctx.save_view();
        self.ctx.command(UiCommand::Refresh);
        self.start(id);
    }

    /// Runs the owner's login shell in the folder of the terminal, in a terminal of its own.
    fn start(self: &Rc<Self>, id: &str) {
        // "Start again" may come after the folder went: the page says so, and no shell is made for nothing.
        if self
            .saved(id)
            .is_some_and(|s| !plainterm::folder_there(&s.folder))
        {
            self.update(id, false);
            return;
        }
        let argv = plainterm::shell_argv(user_shell().as_deref());
        self.start_with(id, argv);
    }

    /// `start` with another program, for a test.
    pub(crate) fn start_with(self: &Rc<Self>, id: &str, argv: Vec<String>) {
        let Some(saved) = self.saved(id) else {
            return;
        };
        let page = self.page_for(id);
        // What an earlier shell left running goes with it.
        if let Some(session) = page.session.take() {
            hang_up(session, page.pid.take().is_some());
        }
        // The screen of an earlier shell goes with it. Its end is not the end of the shell that follows, and
        // the page is not borrowed while it is let go of.
        let old = page.terminal.borrow_mut().take();
        page.generation.set(page.generation.get() + 1);
        if let Some(old) = old {
            if let Some(holder) = old.parent() {
                page.stack.remove(&holder);
            }
        }
        let generation = page.generation.get();
        let terminal = vte::Terminal::new();
        // Read out as a terminal, not as the terminal of an agent.
        terminal.update_property(&[gtk::accessible::Property::Label("Terminal")]);
        crate::terminal::prepare(&terminal);
        crate::terminal::clipboard_keys(&terminal);
        crate::terminal::context_menu(&terminal);
        let holder = gtk::ScrolledWindow::new();
        holder.set_child(Some(&terminal));
        holder.set_hscrollbar_policy(gtk::PolicyType::Never);
        crate::terminal::apply(&terminal, &terminal_look::load(&SystemStore), Some(&holder));
        page.stack.add_named(&holder, Some("terminal"));
        let (this, ended_id, ended_page) =
            (Rc::downgrade(self), id.to_string(), Rc::downgrade(&page));
        terminal.connect_child_exited(move |_, _| {
            let Some(ended_page) = ended_page
                .upgrade()
                .filter(|p| p.generation.get() == generation)
            else {
                return;
            };
            ended_page.run.set(Run::Ended);
            ended_page.pid.set(None);
            if let Some(this) = this.upgrade() {
                this.publish();
                this.update(&ended_id, false);
            }
        });
        page.run.set(Run::Running);
        let (this, failed_id, started_page) = (Rc::downgrade(self), id.to_string(), page.clone());
        let env = crate::runterm::shell_environment();
        let app_vars: Vec<(String, String)> = std::env::vars().collect();
        crate::runterm::spawn_in(
            &terminal,
            Some(&saved.folder),
            // VTE only adds to the app's environment: `env -u NAME` leaves out what must not reach the shell,
            // by name, so that no value is on a command line.
            &plainterm::unsetting_the_rest(&app_vars, &env, &argv),
            &env,
            move |result| {
                let closed = started_page.generation.get() != generation;
                match result {
                    // The terminal was closed or started again while the shell was on its way.
                    Ok(pid) if closed => hang_up(pid.0, true),
                    Ok(pid) => {
                        started_page.pid.set(Some(pid.0));
                        started_page.session.set(Some(pid.0));
                    }
                    Err(_) if closed => {}
                    Err(e) => {
                        // The shell never ran: the page offers to start it again.
                        started_page.run.set(Run::Ended);
                        if let Some(this) = this.upgrade() {
                            this.publish();
                            this.ctx
                                .toast(&format!("Could not open the terminal: {}", e.message()));
                            this.update(&failed_id, false);
                        }
                    }
                }
            },
        );
        *page.terminal.borrow_mut() = Some(terminal);
        page.stack.set_visible_child_name("terminal");
        self.publish();
        self.update(id, true);
    }

    /// Tells the rest of the app how many shells run (an update asks before it ends them).
    fn publish(&self) {
        self.ctx.open_shells.set(self.open_count());
    }

    /// How many shells run: what quitting closes.
    pub fn open_count(&self) -> usize {
        let pages = self.pages.borrow();
        pages
            .values()
            .filter(|p| p.run.get() == Run::Running)
            .count()
    }

    /// Whether a program runs in the shell, when it can be told.
    fn program_runs(page: &Page) -> Option<bool> {
        let pid = page.pid.get()?;
        let front = std::fs::read_to_string(format!("/proc/{pid}/stat"))
            .ok()
            .and_then(|stat| plainterm::program_runs(&stat));
        // Whatever process is of the shell's session, whoever owns it: sudo and top are seen too.
        let stats = process_stats();
        let behind = plainterm::background_runs(
            stats.as_ref().map(|all| all.iter().map(String::as_str)),
            pid as i64,
        );
        plainterm::busy(front, behind)
    }

    /// "Close": ends the shell and what runs in it, and removes the row. It asks first when a program
    /// runs in the shell, or when that cannot be told.
    pub fn close(self: &Rc<Self>, id: &str, parent: &impl IsA<gtk::Widget>) {
        let Some(page) = self.pages.borrow().get(id).cloned() else {
            // Never opened: nothing runs.
            self.remove(id);
            return;
        };
        let asks =
            page.run.get() == Run::Running && plainterm::close_asks(Self::program_runs(&page));
        if !asks {
            self.remove(id);
            return;
        }
        let known = Self::program_runs(&page) == Some(true);
        let body = match known {
            true => "A program is running in it. Closing ends it.",
            false => "Closing ends the shell and anything that runs in it.",
        };
        let dialog = adw::AlertDialog::new(Some("Close this terminal?"), Some(body));
        dialog.add_responses(&[("cancel", "Cancel"), ("close", "Close")]);
        dialog.set_response_appearance("close", adw::ResponseAppearance::Destructive);
        dialog.set_default_response(Some("cancel"));
        dialog.set_close_response("cancel");
        let (this, id) = (Rc::downgrade(self), id.to_string());
        dialog.connect_response(None, move |_, response| {
            if let (Some(this), "close") = (this.upgrade(), response) {
                this.remove(&id);
            }
        });
        dialog.present(Some(parent));
    }

    fn remove(self: &Rc<Self>, id: &str) {
        if let Some(page) = self.pages.borrow_mut().remove(id) {
            page.generation.set(page.generation.get() + 1);
            // The hangup a terminal that is closed gives its shell and what runs in its session, also what a
            // shell that ended by itself left behind.
            if let Some(session) = page.session.take() {
                hang_up(session, page.pid.take().is_some());
            }
            // After the signal that asked for it is done: the button of the page is in it. The terminal
            // widget being let go of closes the pty, and the shell and what runs in it get the hangup.
            let (root, outer, terminal) = (
                self.root.clone(),
                page.outer.clone(),
                page.terminal.borrow_mut().take(),
            );
            glib::idle_add_local_once(move || {
                // Not if the window went away meanwhile.
                if outer.parent().as_ref() == Some(root.upcast_ref()) {
                    root.remove(&outer);
                }
                drop(terminal);
            });
        }
        {
            let mut view = self.ctx.view.borrow_mut();
            plainterm::remove(&mut view.terminals, id);
        }
        self.publish();
        self.ctx.save_view();
        self.ctx.command(UiCommand::Refresh);
    }

    #[cfg(test)]
    pub(crate) fn busy_of(&self, id: &str) -> Option<bool> {
        let page = self.pages.borrow().get(id).cloned()?;
        Self::program_runs(&page)
    }

    #[cfg(test)]
    pub(crate) fn run_of(&self, id: &str) -> Option<Run> {
        self.pages.borrow().get(id).map(|p| p.run.get())
    }

    #[cfg(test)]
    pub(crate) fn terminal_of(&self, id: &str) -> Option<vte::Terminal> {
        self.pages.borrow().get(id)?.terminal.borrow().clone()
    }

    #[cfg(test)]
    pub(crate) fn pid_of(&self, id: &str) -> Option<i32> {
        self.pages.borrow().get(id)?.pid.get()
    }
}

/// The dialog that renames a terminal.
pub fn rename_dialog(ctx: &Rc<Ctx>, parent: &impl IsA<gtk::Widget>, id: &str) {
    let current = ctx
        .view
        .borrow()
        .terminals
        .iter()
        .find(|t| t.id == id)
        .map(|t| t.name.clone());
    let Some(current) = current else {
        return;
    };
    let dialog = adw::AlertDialog::new(Some("Rename terminal"), None);
    dialog.add_responses(&[("cancel", "Cancel"), ("rename", "Rename")]);
    dialog.set_response_appearance("rename", adw::ResponseAppearance::Suggested);
    dialog.set_default_response(Some("rename"));
    dialog.set_close_response("cancel");
    let entry = gtk::Entry::new();
    entry.set_widget_name("sy-term-name");
    entry.set_text(&current);
    entry.set_activates_default(true);
    dialog.set_extra_child(Some(&entry));
    let (ctx, id) = (ctx.clone(), id.to_string());
    dialog.connect_response(None, move |_, response| {
        if response != "rename" {
            return;
        }
        plainterm::rename(&mut ctx.view.borrow_mut().terminals, &id, &entry.text());
        ctx.save_view();
        ctx.command(UiCommand::Refresh);
    });
    dialog.present(Some(parent));
}
