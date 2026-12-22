//! One live terminal per agent. Terminals are created the first time an agent is shown and kept alive
//! while the app runs, so switching agents never kills or restarts a terminal. The terminal runs the
//! argv Core gives for `sessions.attach_command`. There is no input field of our own: all typing goes
//! straight to the agent's own CLI.
//!
//! Two ways, chosen by what Core says it can do (`system.ping`):
//! - Older Core: the argv is `yard attach <id>`, a view of the agent that lives in tmux.
//! - Direct terminal: the argv is `yard run <id>`. The terminal is the agent's parent, so it must
//!   exist, and keep running its program, whether it is shown or not: Core asks for one with
//!   `terminal_wanted` and `wanted` makes it. It is dropped only when the agent is removed.

use crate::ctx::Ctx;
use crate::terminal_look::{self, Blink, Look, Scrollbar, Shape, SystemStore, TextBlink};
use crate::util::*;
use adw::prelude::*;
use app_core::api_types::AttachCommand;
use app_core::terminalhost::{
    run_argv, terminal_view, PageAction, TerminalHost, TerminalView, WantedAction, WAITING_LONG,
};
use app_core::viewmodel::reattach_delay;
use gtk::{gdk, gio, glib, pango};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use switchyard_proto::{method, Session, SessionState, TerminalStatus};
use vte::prelude::*;

#[derive(Debug, Clone, PartialEq)]
enum Phase {
    Idle,
    Starting,
    Running,
    Exited,
    Failed(String),
}

struct TermPage {
    stack: gtk::Stack,
    status: adw::StatusPage,
    retry: gtk::Button,
    phase: RefCell<Phase>,
    terminal: RefCell<Option<vte::Terminal>>,
    generation: Cell<u64>,
    /// Attach commands that ended soon after starting, in a row: a restarted agent's tmux session is
    /// briefly missing, and this bounds how long the view keeps following it.
    quick_exits: Cell<u32>,
    started_at: Cell<Option<std::time::Instant>>,
    /// What the button under the status text does (direct terminal only).
    action: Cell<Option<PageAction>>,
    /// Shown while a start is on its way.
    spinner: gtk::Spinner,
    /// Since when the agent has waited for a terminal that Core has not sent yet.
    wanted_since: Cell<Option<std::time::Instant>>,
}

pub struct Terminals {
    pub root: gtk::Stack,
    pages: RefCell<HashMap<String, Rc<TermPage>>>,
    ctx: Rc<Ctx>,
    /// Which agents have a terminal here, and whether their `yard run` is going (direct terminal).
    host: RefCell<TerminalHost>,
    /// The look of the desktop's own terminal, and the settings that are watched for changes to it.
    look: RefCell<Look>,
    watchers: RefCell<Vec<gio::Settings>>,
    reload_pending: Cell<bool>,
}

fn rgba(css: &str) -> Option<gdk::RGBA> {
    gdk::RGBA::parse(css).ok()
}

/// Puts the look of the desktop's own terminal on `terminal`. Nothing of the app's own design is applied:
/// whatever the look leaves out stays at VTE's default.
fn apply(terminal: &vte::Terminal, look: &Look, holder: Option<&gtk::ScrolledWindow>) {
    let colour = |css: &Option<String>| css.as_deref().and_then(rgba);
    let palette: Vec<gdk::RGBA> = look.palette.iter().filter_map(|c| rgba(c)).collect();
    let palette = if palette.len() == look.palette.len() {
        palette
    } else {
        vec![]
    };
    let refs: Vec<&gdk::RGBA> = palette.iter().collect();
    terminal.set_colors(
        colour(&look.foreground).as_ref(),
        colour(&look.background).as_ref(),
        &refs,
    );
    terminal.set_color_bold(colour(&look.bold).as_ref());
    terminal.set_color_cursor(colour(&look.cursor_background).as_ref());
    terminal.set_color_cursor_foreground(colour(&look.cursor_foreground).as_ref());
    terminal.set_color_highlight(colour(&look.highlight_background).as_ref());
    terminal.set_color_highlight_foreground(colour(&look.highlight_foreground).as_ref());
    terminal.set_font(
        look.font
            .as_deref()
            .map(pango::FontDescription::from_string)
            .as_ref(),
    );
    terminal.set_cursor_shape(match look.cursor_shape {
        Shape::Block => vte::CursorShape::Block,
        Shape::IBeam => vte::CursorShape::Ibeam,
        Shape::Underline => vte::CursorShape::Underline,
    });
    terminal.set_cursor_blink_mode(match look.cursor_blink {
        Blink::System => vte::CursorBlinkMode::System,
        Blink::On => vte::CursorBlinkMode::On,
        Blink::Off => vte::CursorBlinkMode::Off,
    });
    terminal.set_text_blink_mode(match look.text_blink {
        TextBlink::Never => vte::TextBlinkMode::Never,
        TextBlink::Focused => vte::TextBlinkMode::Focused,
        TextBlink::Unfocused => vte::TextBlinkMode::Unfocused,
        TextBlink::Always => vte::TextBlinkMode::Always,
    });
    terminal.set_bold_is_bright(look.bold_is_bright);
    terminal.set_cell_height_scale(look.cell_height_scale);
    terminal.set_cell_width_scale(look.cell_width_scale);
    if let Some(lines) = look.scrollback_lines {
        terminal.set_scrollback_lines(lines as _);
    }
    terminal.set_scroll_on_output(look.scroll_on_output);
    terminal.set_scroll_on_keystroke(look.scroll_on_keystroke);
    terminal.set_audible_bell(look.audible_bell);
    terminal.set_word_char_exceptions(look.word_char_exceptions.as_deref().unwrap_or(""));
    if let Some(holder) = holder {
        holder.set_vscrollbar_policy(match look.scrollbar {
            Scrollbar::System => gtk::PolicyType::Automatic,
            Scrollbar::Always => gtk::PolicyType::Always,
            Scrollbar::Never => gtk::PolicyType::Never,
        });
    }
}

fn scrolled_window_of(terminal: &vte::Terminal) -> Option<gtk::ScrolledWindow> {
    terminal.parent().and_downcast::<gtk::ScrolledWindow>()
}

/// What does not depend on the desktop's terminal: size in the layout, and links. A link is only ever
/// followed by the user's own Ctrl+click, as in GNOME Terminal and Ptyxis, and only if it is a web or mail
/// address; nothing a program prints opens anything by itself.
fn prepare(terminal: &vte::Terminal) {
    terminal.set_hexpand(true);
    terminal.set_vexpand(true);
    terminal.set_allow_hyperlink(true);
    // PCRE2_MULTILINE, which VTE requires of its match expressions.
    if let Ok(url) =
        vte::Regex::for_match(r#"https?://[^\s<>"'`]*[^\s<>"'`.,;:!?)\]]"#, 0x0000_0400)
    {
        let tag = terminal.match_add_regex(&url, 0);
        terminal.match_set_cursor_name(tag, "pointer");
    }
    let click = gtk::GestureClick::new();
    click.set_button(gdk::BUTTON_PRIMARY);
    let target = terminal.clone();
    click.connect_released(move |gesture, _, x, y| {
        if !gesture
            .current_event_state()
            .contains(gdk::ModifierType::CONTROL_MASK)
        {
            return;
        }
        let link = target
            .check_hyperlink_at(x, y)
            .map(|l| l.to_string())
            .or_else(|| target.check_match_at(x, y).0.map(|m| m.to_string()));
        if let Some(uri) = link.filter(|u| openable(u)) {
            let window = target.root().and_downcast::<gtk::Window>();
            gtk::UriLauncher::new(&uri).launch(window.as_ref(), gio::Cancellable::NONE, |_| {});
        }
    });
    terminal.add_controller(click);
}

fn openable(uri: &str) -> bool {
    let lower = uri.to_ascii_lowercase();
    lower.starts_with("https://") || lower.starts_with("http://") || lower.starts_with("mailto:")
}

/// Ctrl+Shift+C and Ctrl+Shift+V, as in every GNOME terminal. Plain Ctrl+C goes to the agent.
fn clipboard_keys(terminal: &vte::Terminal) {
    let keys = gtk::EventControllerKey::new();
    let target = terminal.clone();
    keys.connect_key_pressed(move |_, key, _, modifiers| {
        let wanted = gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::SHIFT_MASK;
        if !modifiers.contains(wanted) {
            return glib::Propagation::Proceed;
        }
        if key == gdk::Key::C || key == gdk::Key::c {
            target.copy_clipboard_format(vte::Format::Text);
            return glib::Propagation::Stop;
        }
        if key == gdk::Key::V || key == gdk::Key::v {
            target.paste_clipboard();
            return glib::Propagation::Stop;
        }
        glib::Propagation::Proceed
    });
    terminal.add_controller(keys);
}

fn environment() -> Vec<String> {
    let mut env: Vec<String> = std::env::vars()
        .filter(|(k, _)| k != "TERM" && k != "COLORTERM")
        .map(|(k, v)| format!("{k}={v}"))
        .collect();
    env.push("TERM=xterm-256color".into());
    env.push("COLORTERM=truecolor".into());
    env
}

impl Terminals {
    pub fn new(ctx: Rc<Ctx>) -> Rc<Terminals> {
        let root = gtk::Stack::new();
        root.set_vexpand(true);
        root.set_hexpand(true);
        root.add_css_class("sy-terminal-frame");
        let none = adw::StatusPage::new();
        none.set_icon_name(Some("utilities-terminal-symbolic"));
        none.set_title("No agent selected");
        root.add_named(&none, Some("none"));
        let this = Rc::new(Terminals {
            root,
            pages: RefCell::new(HashMap::new()),
            ctx,
            host: RefCell::new(TerminalHost::default()),
            look: RefCell::new(terminal_look::load(&SystemStore)),
            watchers: RefCell::new(vec![]),
            reload_pending: Cell::new(false),
        });
        this.watch();
        this
    }

    /// Follows the desktop's terminal while the app runs: its profile, its light or dark choice, the system font.
    fn watch(self: &Rc<Self>) {
        let mut watchers = vec![];
        for (schema, path) in terminal_look::watched(&SystemStore) {
            let Some(settings) = terminal_look::open(schema, path.as_deref()) else {
                continue;
            };
            let weak = Rc::downgrade(self);
            settings.connect_changed(None, move |_, _| {
                let Some(this) = weak.upgrade() else { return };
                // One reload for a burst of changes (a palette change writes several keys).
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
                apply(terminal, &look, scrolled_window_of(terminal).as_ref());
            }
        }
        *self.look.borrow_mut() = look;
        // The default profile may be another one now.
        self.watch();
    }

    fn page_for(self: &Rc<Self>, id: &str) -> Rc<TermPage> {
        if let Some(page) = self.pages.borrow().get(id) {
            return page.clone();
        }
        let stack = gtk::Stack::new();
        let status = adw::StatusPage::new();
        status.add_css_class("compact");
        // Readable on the window's own background, not on the terminal's.
        status.add_css_class("background");
        let retry = pill_button("Reattach", true);
        retry.set_halign(gtk::Align::Center);
        let spinner = gtk::Spinner::new();
        spinner.set_visible(false);
        let below = gtk::Box::new(gtk::Orientation::Vertical, 12);
        below.append(&spinner);
        below.append(&retry);
        status.set_child(Some(&below));
        stack.add_named(&status, Some("status"));
        let page = Rc::new(TermPage {
            stack,
            status,
            retry,
            phase: RefCell::new(Phase::Idle),
            terminal: RefCell::new(None),
            generation: Cell::new(0),
            quick_exits: Cell::new(0),
            started_at: Cell::new(None),
            action: Cell::new(None),
            spinner,
            wanted_since: Cell::new(None),
        });
        self.root.add_named(&page.stack, Some(id));
        self.pages.borrow_mut().insert(id.to_string(), page.clone());
        // The button re-runs the attach with the latest record of the agent.
        let (this, agent_id, retry_page) = (Rc::downgrade(self), id.to_string(), page.clone());
        page.retry.connect_clicked(move |_| {
            let Some(this) = this.upgrade() else { return };
            if let Some(action) = retry_page.action.get() {
                this.run_action(&agent_id, action);
                return;
            }
            if let Some(session) = this
                .ctx
                .controller
                .snapshot()
                .agents
                .get(&agent_id)
                .cloned()
            {
                this.reattach(&session, &retry_page);
            }
        });
        page
    }

    /// Brings the terminal of `session` to the front, attaching on first use.
    pub fn show(self: &Rc<Self>, session: &Session, focus: bool) {
        let page = self.page_for(&session.id);
        self.root.set_visible_child_name(&session.id);
        if self.ctx.controller.snapshot().direct_terminal() {
            self.show_direct(session, &page, focus);
            return;
        }
        page.action.set(None);
        let phase = page.phase.borrow().clone();
        match phase {
            Phase::Idle => {
                if session.state == SessionState::Preparing {
                    // The workspace and the tmux session do not exist yet.
                    page.status.set_icon_name(None);
                    page.status.set_title("Preparing the workspace");
                    page.status.set_description(Some(
                        "The terminal opens when Core has created the workspace.",
                    ));
                    page.retry.set_visible(false);
                    page.stack.set_visible_child_name("status");
                } else {
                    self.attach(session, &page);
                }
            }
            Phase::Running => {
                if focus {
                    if let Some(t) = page.terminal.borrow().as_ref() {
                        t.grab_focus();
                    }
                }
            }
            Phase::Starting | Phase::Exited | Phase::Failed(_) => {}
        }
    }

    fn show_status(
        &self,
        page: &Rc<TermPage>,
        icon: &str,
        title: &str,
        description: &str,
        button: Option<&str>,
    ) {
        page.spinner.set_spinning(false);
        page.spinner.set_visible(false);
        page.status.set_icon_name(Some(icon));
        page.status.set_title(title);
        page.status
            .set_description(Some(&gtk::glib::markup_escape_text(description)));
        match button {
            Some(text) => {
                page.retry.set_label(text);
                page.retry.set_visible(true);
            }
            None => page.retry.set_visible(false),
        }
        page.stack.set_visible_child_name("status");
    }

    fn attach(self: &Rc<Self>, session: &Session, page: &Rc<TermPage>) {
        *page.phase.borrow_mut() = Phase::Starting;
        page.generation.set(page.generation.get() + 1);
        let generation = page.generation.get();
        page.status.set_icon_name(None);
        page.status.set_title("Connecting to the agent");
        page.status.set_description(None);
        page.retry.set_visible(false);
        page.stack.set_visible_child_name("status");

        let (this, page, id) = (self.clone(), page.clone(), session.id.clone());
        self.ctx.call::<AttachCommand>(
            method::SESSIONS_ATTACH_COMMAND,
            serde_json::json!({"id": session.id}),
            move |result| {
                if page.generation.get() != generation {
                    return;
                }
                match result {
                    Err(e) => this.fail(&page, &e.user_message()),
                    Ok(command) => this.spawn(&id, &page, command.argv),
                }
            },
        );
    }

    fn reattach(self: &Rc<Self>, session: &Session, page: &Rc<TermPage>) {
        if let Some(old) = page.terminal.borrow_mut().take() {
            // The terminal sits directly in its scrolled window, which is the stack's child.
            if let Some(holder) = old.parent() {
                page.stack.remove(&holder);
            }
        }
        *page.phase.borrow_mut() = Phase::Idle;
        self.show(session, true);
    }

    fn fail(&self, page: &Rc<TermPage>, message: &str) {
        *page.phase.borrow_mut() = Phase::Failed(message.to_string());
        self.show_status(
            page,
            "dialog-warning-symbolic",
            "Could not open the terminal",
            message,
            Some("Try again"),
        );
    }

    fn spawn(self: &Rc<Self>, id: &str, page: &Rc<TermPage>, argv: Vec<String>) {
        if argv.is_empty() {
            return self.fail(page, "Core returned an empty attach command.");
        }
        let terminal = vte::Terminal::new();
        prepare(&terminal);
        clipboard_keys(&terminal);
        let holder = gtk::ScrolledWindow::new();
        holder.set_child(Some(&terminal));
        holder.set_hscrollbar_policy(gtk::PolicyType::Never);
        apply(&terminal, &self.look.borrow(), Some(&holder));
        page.stack.add_named(&holder, Some("terminal"));

        let exit_page = page.clone();
        let exit_this = self.clone();
        let exit_id = id.to_string();
        terminal.connect_child_exited(move |_, status| {
            *exit_page.phase.borrow_mut() = Phase::Exited;
            // An approval can restart the agent, which replaces its tmux session and ends this attach.
            // While the agent is still alive the view follows it by itself.
            let ran_long = exit_page
                .started_at
                .get()
                .is_some_and(|t| t.elapsed() >= std::time::Duration::from_secs(5));
            let quick = if ran_long { 1 } else { exit_page.quick_exits.get() + 1 };
            exit_page.quick_exits.set(quick);
            let alive_state = exit_this
                .ctx
                .controller
                .snapshot()
                .agents
                .get(&exit_id)
                .map(|s| s.state);
            if let Some(delay) = alive_state.and_then(|s| reattach_delay(s, quick)) {
                exit_this.show_status(
                    &exit_page,
                    "view-refresh-symbolic",
                    "Reconnecting to the agent",
                    "The agent restarted. This view follows it.",
                    None,
                );
                let (this, page, id) = (exit_this.clone(), exit_page.clone(), exit_id.clone());
                let generation = page.generation.get();
                glib::timeout_add_local_once(delay, move || {
                    if page.generation.get() != generation
                        || !matches!(*page.phase.borrow(), Phase::Exited)
                    {
                        return;
                    }
                    if let Some(session) = this.ctx.controller.snapshot().agents.get(&id).cloned() {
                        this.reattach(&session, &page);
                    }
                });
                return;
            }
            exit_this.show_status(
                &exit_page,
                "utilities-terminal-symbolic",
                "The terminal closed",
                &format!("The attach command ended (status {status}). The agent itself keeps running in its tmux session."),
                Some("Reattach"),
            );
        });

        let env = environment();
        let env_refs: Vec<&str> = env.iter().map(String::as_str).collect();
        let argv_refs: Vec<&str> = argv.iter().map(String::as_str).collect();
        let home = glib::home_dir();
        let (ok_page, ok_this, ok_id) = (page.clone(), self.clone(), id.to_string());
        terminal.spawn_async(
            vte::PtyFlags::DEFAULT,
            home.to_str(),
            &argv_refs,
            &env_refs,
            glib::SpawnFlags::SEARCH_PATH,
            || {},
            -1,
            gio::Cancellable::NONE,
            move |result| match result {
                Ok(_) => {
                    *ok_page.phase.borrow_mut() = Phase::Running;
                    ok_page.started_at.set(Some(std::time::Instant::now()));
                    ok_page.stack.set_visible_child_name("terminal");
                    if ok_this.root.visible_child_name().as_deref() == Some(ok_id.as_str()) {
                        if let Some(t) = ok_page.terminal.borrow().as_ref() {
                            t.grab_focus();
                        }
                    }
                }
                Err(e) => ok_this.fail(&ok_page, e.message()),
            },
        );
        *page.terminal.borrow_mut() = Some(terminal);
    }

    // ----- direct terminal -----

    /// Core asked for a terminal for this agent (`terminal_wanted`): make it, shown or not, and run
    /// `yard run` in it. One terminal per agent: a second ask while it runs does nothing.
    pub fn wanted(self: &Rc<Self>, id: &str) {
        let action = self.host.borrow_mut().wanted(id);
        if action != WantedAction::Ignore {
            self.start_run(id, false);
        }
    }

    /// The button of a status page.
    fn run_action(self: &Rc<Self>, id: &str, action: PageAction) {
        let take_over = action == PageAction::BringHere;
        if self.host.borrow_mut().begin(id) != WantedAction::Ignore {
            self.start_run(id, take_over);
        }
    }

    /// Asks Core for the argv of the terminal's process and runs it in this agent's terminal.
    fn start_run(self: &Rc<Self>, id: &str, take_over: bool) {
        let page = self.page_for(id);
        page.generation.set(page.generation.get() + 1);
        let generation = page.generation.get();
        let (this, id) = (self.clone(), id.to_string());
        self.ctx.call::<AttachCommand>(
            method::SESSIONS_ATTACH_COMMAND,
            serde_json::json!({"id": id}),
            move |result| {
                if page.generation.get() != generation {
                    return;
                }
                match result {
                    Err(e) => {
                        this.host.borrow_mut().ended(&id);
                        this.ctx.report(&e);
                        this.update_page(&id);
                    }
                    Ok(command) if command.argv.is_empty() => {
                        this.host.borrow_mut().ended(&id);
                        this.ctx
                            .toast("Core returned an empty command for the terminal.");
                        this.update_page(&id);
                    }
                    Ok(command) => this.spawn_run(&id, &page, run_argv(&command.argv, take_over)),
                }
            },
        );
    }

    fn spawn_run(self: &Rc<Self>, id: &str, page: &Rc<TermPage>, argv: Vec<String>) {
        // A terminal of an earlier run (it ended) is replaced; its scrollback goes with it.
        if let Some(old) = page.terminal.borrow_mut().take() {
            if let Some(holder) = old.parent() {
                page.stack.remove(&holder);
            }
        }
        let terminal = vte::Terminal::new();
        prepare(&terminal);
        clipboard_keys(&terminal);
        let holder = gtk::ScrolledWindow::new();
        holder.set_child(Some(&terminal));
        holder.set_hscrollbar_policy(gtk::PolicyType::Never);
        apply(&terminal, &self.look.borrow(), Some(&holder));
        page.stack.add_named(&holder, Some("terminal"));

        let (this, exit_id) = (self.clone(), id.to_string());
        let generation = page.generation.get();
        let exit_page = page.clone();
        terminal.connect_child_exited(move |_, _status| {
            // `yard run` ended: the agent was stopped, taken over, or never started. Closing a
            // terminal this way is the only thing that ends a run from here; nothing is retried by
            // itself (Core asks again with `terminal_wanted` when it wants a restart).
            if exit_page.generation.get() == generation {
                this.host.borrow_mut().ended(&exit_id);
                this.update_page(&exit_id);
            }
        });

        let env = crate::runterm::environment(&self.ctx.controller.client_id());
        let (this, ok_id) = (self.clone(), id.to_string());
        crate::runterm::spawn(&terminal, &argv, &env, move |result| match result {
            Ok(_) => this.update_page(&ok_id),
            Err(e) => {
                this.host.borrow_mut().ended(&ok_id);
                this.ctx
                    .toast(&format!("Could not open the terminal: {}", e.message()));
                this.update_page(&ok_id);
            }
        });
        *page.terminal.borrow_mut() = Some(terminal);
        self.update_page(id);
    }

    /// Shows what the page should show now, from Core's record of the agent and what is held here.
    fn update_page(self: &Rc<Self>, id: &str) {
        let Some(page) = self.pages.borrow().get(id).cloned() else {
            return;
        };
        let Some(session) = self.ctx.controller.snapshot().agents.get(id).cloned() else {
            return;
        };
        let focus = self.root.visible_child_name().as_deref() == Some(id);
        self.show_direct(&session, &page, focus);
    }

    fn show_direct(self: &Rc<Self>, session: &Session, page: &Rc<TermPage>, focus: bool) {
        let state = self.ctx.controller.snapshot();
        let local = self.host.borrow().local(&session.id);
        let waiting = local.is_none() && session.terminal == TerminalStatus::Wanted;
        let waited = if waiting {
            let since = page.wanted_since.get().unwrap_or_else(|| {
                // After 10 seconds the page says why it waits instead of "Starting".
                let (this, id) = (self.clone(), session.id.clone());
                glib::timeout_add_seconds_local_once(
                    WAITING_LONG.as_secs() as u32 + 1,
                    move || this.update_page(&id),
                );
                std::time::Instant::now()
            });
            page.wanted_since.set(Some(since));
            since.elapsed()
        } else {
            page.wanted_since.set(None);
            std::time::Duration::ZERO
        };
        let view = terminal_view(&state, session, local, waited);
        page.action.set(view.action().map(|(action, _)| action));
        let caption = view.action().map(|(_, caption)| caption);
        match view {
            TerminalView::Terminal => {
                if page.terminal.borrow().is_some() {
                    page.stack.set_visible_child_name("terminal");
                    if focus {
                        if let Some(t) = page.terminal.borrow().as_ref() {
                            t.grab_focus();
                        }
                    }
                }
            }
            TerminalView::Legacy => {}
            TerminalView::Preparing => {
                page.status.set_icon_name(None);
                page.status.set_title("Preparing the workspace");
                page.status.set_description(Some(
                    "The terminal opens when Core has created the workspace.",
                ));
                page.retry.set_visible(false);
                page.stack.set_visible_child_name("status");
            }
            TerminalView::Waiting {
                title,
                text,
                spinner,
            } => {
                self.show_status(page, "content-loading-symbolic", &title, &text, caption);
                if spinner {
                    page.status.set_icon_name(None);
                    page.spinner.set_visible(true);
                    page.spinner.set_spinning(true);
                }
            }
            TerminalView::Asleep { text } => self.show_status(
                page,
                "weather-clear-night-symbolic",
                "Asleep",
                &text,
                caption,
            ),
            TerminalView::Elsewhere { title, text } => {
                self.show_status(page, "window-new-symbolic", &title, &text, caption)
            }
            TerminalView::Stopped { text } => self.show_status(
                page,
                "media-playback-stop-symbolic",
                "Stopped",
                &text,
                caption,
            ),
            TerminalView::Interrupted { text } => self.show_status(
                page,
                "media-playback-pause-symbolic",
                "Stopped",
                &text,
                None,
            ),
            TerminalView::Ended { text } => {
                self.show_status(page, "emblem-ok-symbolic", "Finished", &text, caption)
            }
        }
    }

    /// Drops terminals of agents that no longer exist.
    pub fn prune(&self, live: &[&String]) {
        // Before the first list nothing is known: dropping a terminal would stop its agent.
        if !self.ctx.controller.snapshot().loaded_once {
            return;
        }
        let gone: Vec<String> = self
            .pages
            .borrow()
            .keys()
            .filter(|id| !live.iter().any(|l| l.as_str() == id.as_str()))
            .cloned()
            .collect();
        for id in gone {
            if let Some(page) = self.pages.borrow_mut().remove(&id) {
                self.root.remove(&page.stack);
            }
            self.host.borrow_mut().forget(&id);
        }
    }
}
