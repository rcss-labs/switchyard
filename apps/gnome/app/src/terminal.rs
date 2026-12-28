//! One live terminal per agent, kept while the app runs, so switching agents never kills or restarts
//! one. The terminal runs the argv Core gives for `sessions.attach_command`, which is `yard run <id>`.
//! There is no input field of our own: all typing goes straight to the agent's own CLI.
//!
//! The terminal is the agent's parent, so it must exist, and keep running its program, whether it is
//! shown or not: Core asks for one with `terminal_wanted` and `wanted` makes it. It is dropped only
//! when the agent is removed. A Core without the `direct_terminal` capability gets a page that says
//! it must be updated; there is no other way to run an agent.

use crate::ctx::Ctx;
use crate::terminal_look::{self, Blink, Look, Scrollbar, Shape, SystemStore, TextBlink};
use crate::util::*;
use adw::prelude::*;
use app_core::api_types::AttachCommand;
use app_core::inputline::InputLine;
use app_core::limits::PromptInput;
use app_core::questions::dialog_open;
use app_core::terminalhost::{
    run_argv, terminal_view, wording, Local, PageAction, TerminalHost, TerminalView, WantedAction,
    WAITING_LONG,
};
use chrono::Utc;
use gtk::{gdk, gio, glib, pango};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use switchyard_proto::{method, Session, TerminalStatus};
use vte::prelude::*;

struct TermPage {
    /// The stack of this page, and below it the bar of a terminal whose program ended.
    outer: gtk::Box,
    stack: gtk::Stack,
    ended_bar: gtk::Box,
    ended_text: gtk::Label,
    ended_button: gtk::Button,
    /// "Copying the files…", or why nothing was pasted.
    files_bar: gtk::Box,
    files_text: gtk::Label,
    files_close: gtk::Button,
    /// What the page shows now (None before the first time), for the banner above.
    view: RefCell<Option<TerminalView>>,
    status: adw::StatusPage,
    retry: gtk::Button,
    terminal: RefCell<Option<vte::Terminal>>,
    generation: Cell<u64>,
    /// What the button under the status text does (direct terminal only).
    action: Cell<Option<PageAction>>,
    /// Shown while a start is on its way.
    spinner: gtk::Spinner,
    /// Since when the agent has waited for a terminal that Core has not sent yet.
    wanted_since: Cell<Option<std::time::Instant>>,
}

type PaneChanged = Box<dyn Fn(&str)>;
type OwnerKey = Rc<dyn Fn(&str)>;

pub struct Terminals {
    pub root: gtk::Stack,
    /// Told when what an agent's page shows changed (the banner offers Continue only when the page does not).
    on_pane_changed: RefCell<Option<PaneChanged>>,
    /// Told when the owner presses a key in an agent's terminal that would answer a dialog there.
    on_owner_key: RefCell<Option<OwnerKey>>,
    /// What the owner typed into each agent's terminal and has not sent, and whether the app is
    /// typing right now: that is not the owner's.
    inputs: RefCell<HashMap<String, InputLine>>,
    app_types: Cell<bool>,
    /// What is known of each prompt line, for the line after a limit reset.
    prompts: RefCell<HashMap<String, PromptInput>>,
    /// The agents that such a line is on its way to.
    typing_after_limit: RefCell<HashSet<String>>,
    /// Told when an agent can be typed into, or no longer; and which can.
    on_typable_changed: RefCell<Option<Rc<dyn Fn()>>>,
    typable_now: RefCell<HashSet<String>>,
    pages: RefCell<HashMap<String, Rc<TermPage>>>,
    ctx: Rc<Ctx>,
    /// Which agents have a terminal here, and whether their `yard run` is going (direct terminal).
    host: RefCell<TerminalHost>,
    /// The look of the desktop's own terminal, and the settings that are watched for changes to it.
    look: RefCell<Look>,
    watchers: RefCell<Vec<gio::Settings>>,
    reload_pending: Cell<bool>,
    /// A panel lies over the terminal area: the keyboard may be there and stays there.
    covered: Cell<bool>,
    /// How far what a page says, and its button, move aside for that panel.
    inset: Cell<i32>,
}

fn rgba(css: &str) -> Option<gdk::RGBA> {
    gdk::RGBA::parse(css).ok()
}

/// Puts the look of the desktop's own terminal on `terminal`. Nothing of the app's own design is applied:
/// whatever the look leaves out stays at VTE's default.
pub(crate) fn apply(terminal: &vte::Terminal, look: &Look, holder: Option<&gtk::ScrolledWindow>) {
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

/// What a Ctrl+click on plain text follows. An OSC 8 link needs no pattern: the program says what it is.
const LINK_PATTERN: &str =
    r#"(?:[A-Za-z][A-Za-z0-9+.-]*://|mailto:)[^\s<>"'`]*[^\s<>"'`.,;:!?)\]]"#;

/// What does not depend on the desktop's terminal: size in the layout, and links. A link is followed by
/// the user's own Ctrl+click, as in GNOME Terminal and Ptyxis.
pub(crate) fn prepare(terminal: &vte::Terminal) {
    terminal.set_hexpand(true);
    terminal.set_vexpand(true);
    terminal.set_allow_hyperlink(true);
    // PCRE2_MULTILINE, which VTE requires of its match expressions.
    if let Ok(url) = vte::Regex::for_match(LINK_PATTERN, 0x0000_0400) {
        let tag = terminal.match_add_regex(&url, 0);
        terminal.match_set_cursor_name(tag, "pointer");
    }
    let click = gtk::GestureClick::new();
    click.set_button(gdk::BUTTON_PRIMARY);
    // Weak: a controller of the terminal that held it would keep it alive for ever.
    let target = terminal.downgrade();
    click.connect_released(move |gesture, _, x, y| {
        let Some(target) = target.upgrade() else {
            return;
        };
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
        if let Some(uri) = link {
            let window = target.root().and_downcast::<gtk::Window>();
            gtk::UriLauncher::new(&uri).launch(window.as_ref(), gio::Cancellable::NONE, |_| {});
        }
    });
    terminal.add_controller(click);
}

/// Ctrl+Shift+C and Ctrl+Shift+V, as in every GNOME terminal. Plain Ctrl+C goes to the agent.
pub(crate) fn clipboard_keys(terminal: &vte::Terminal) {
    let keys = gtk::EventControllerKey::new();
    let target = terminal.downgrade();
    keys.connect_key_pressed(move |_, key, _, modifiers| {
        let Some(target) = target.upgrade() else {
            return glib::Propagation::Proceed;
        };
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

/// The right-click menu of a terminal: Copy and Paste, as in every GNOME terminal.
pub(crate) fn context_menu_model() -> gio::Menu {
    let menu = gio::Menu::new();
    menu.append(Some("Copy"), Some("term.copy"));
    menu.append(Some("Paste"), Some("term.paste"));
    menu
}

/// Adds the right-click menu to `terminal` and returns the popover so a test can look at it. Copy is
/// offered only while something is selected. The menu opens even when the program in the terminal asks
/// for the mouse, which is why the click is caught before the terminal sees it.
pub(crate) fn context_menu(terminal: &vte::Terminal) -> gtk::PopoverMenu {
    let popover = gtk::PopoverMenu::from_model(Some(&context_menu_model()));
    popover.set_parent(terminal);
    popover.set_has_arrow(false);
    popover.set_halign(gtk::Align::Start);
    let actions = gio::SimpleActionGroup::new();
    let copy = gio::SimpleAction::new("copy", None);
    let target = terminal.downgrade();
    copy.connect_activate(move |_, _| {
        if let Some(target) = target.upgrade() {
            target.copy_clipboard_format(vte::Format::Text)
        }
    });
    let paste = gio::SimpleAction::new("paste", None);
    let target = terminal.downgrade();
    // With pictures and files where the terminal has that.
    paste.connect_activate(move |_, _| {
        let Some(target) = target.upgrade() else {
            return;
        };
        if target.activate_action("files.paste", None).is_err() {
            target.paste_clipboard();
        }
    });
    actions.add_action(&copy);
    actions.add_action(&paste);
    terminal.insert_action_group("term", Some(&actions));
    let copy_action = copy.clone();
    terminal.connect_selection_changed(move |t| copy_action.set_enabled(t.has_selection()));
    copy.set_enabled(terminal.has_selection());

    let click = gtk::GestureClick::new();
    click.set_button(gdk::BUTTON_SECONDARY);
    click.set_propagation_phase(gtk::PropagationPhase::Capture);
    let menu = popover.clone();
    click.connect_pressed(move |gesture, _, x, y| {
        gesture.set_state(gtk::EventSequenceState::Claimed);
        menu.set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
        menu.popup();
    });
    terminal.add_controller(click);
    let owned = popover.clone();
    terminal.connect_destroy(move |_| owned.unparent());
    popover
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
            on_pane_changed: RefCell::new(None),
            on_owner_key: RefCell::new(None),
            inputs: RefCell::default(),
            app_types: Cell::new(false),
            prompts: RefCell::default(),
            typing_after_limit: RefCell::default(),
            on_typable_changed: RefCell::new(None),
            typable_now: RefCell::default(),
            pages: RefCell::new(HashMap::new()),
            ctx,
            host: RefCell::new(TerminalHost::default()),
            look: RefCell::new(terminal_look::load(&SystemStore)),
            watchers: RefCell::new(vec![]),
            reload_pending: Cell::new(false),
            covered: Cell::new(false),
            inset: Cell::new(0),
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
        // The page's own colour stays behind the panel when what it says moves aside.
        let status_holder = gtk::Box::new(gtk::Orientation::Vertical, 0);
        status_holder.add_css_class("background");
        status.set_hexpand(true);
        status.set_vexpand(true);
        status.set_margin_end(self.inset.get());
        status_holder.append(&status);
        stack.add_named(&status_holder, Some("status"));
        // Below the last screen of a terminal whose program ended: what happened, and Start.
        let ended_bar = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        ended_bar.add_css_class("toolbar");
        ended_bar.set_visible(false);
        let ended_text = gtk::Label::new(None);
        ended_text.set_wrap(true);
        ended_text.set_xalign(0.0);
        ended_text.set_hexpand(true);
        let ended_button = pill_button(wording::START, true);
        ended_button.set_valign(gtk::Align::Center);
        ended_bar.append(&ended_text);
        ended_bar.append(&ended_button);
        let files_bar = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        files_bar.set_widget_name("sy-files-bar");
        files_bar.add_css_class("toolbar");
        files_bar.set_visible(false);
        let files_text = gtk::Label::new(None);
        files_text.set_wrap(true);
        files_text.set_xalign(0.0);
        files_text.set_hexpand(true);
        let files_close = crate::util::icon_button("window-close-symbolic", "Close");
        files_close.add_css_class("flat");
        files_bar.append(&files_text);
        files_bar.append(&files_close);
        let outer = gtk::Box::new(gtk::Orientation::Vertical, 0);
        stack.set_vexpand(true);
        outer.append(&stack);
        outer.append(&files_bar);
        outer.append(&ended_bar);
        let page = Rc::new(TermPage {
            outer,
            stack,
            ended_bar,
            ended_text,
            ended_button,
            files_bar,
            files_text,
            files_close,
            view: RefCell::new(None),
            status,
            retry,
            terminal: RefCell::new(None),
            generation: Cell::new(0),
            action: Cell::new(None),
            spinner,
            wanted_since: Cell::new(None),
        });
        self.root.add_named(&page.outer, Some(id));
        self.pages.borrow_mut().insert(id.to_string(), page.clone());
        // The button of a status page does what the page offers (start, bring here).
        let (this, agent_id, retry_page) = (Rc::downgrade(self), id.to_string(), page.clone());
        page.retry.connect_clicked(move |_| {
            let Some(this) = this.upgrade() else { return };
            if let Some(action) = retry_page.action.get() {
                this.run_action(&agent_id, action);
            }
        });
        let (this, agent_id) = (Rc::downgrade(self), id.to_string());
        page.files_close.connect_clicked(move |_| {
            if let Some(this) = this.upgrade() {
                this.ctx.giving.borrow_mut().dismiss(&agent_id);
                this.sync_files(&agent_id);
            }
        });
        let (this, agent_id, bar_page) = (Rc::downgrade(self), id.to_string(), page.clone());
        page.ended_button.connect_clicked(move |_| {
            let Some(this) = this.upgrade() else { return };
            if let Some(action) = bar_page.action.get() {
                this.run_action(&agent_id, action);
            }
        });
        page
    }

    /// The line below the terminal about files that were dropped or pasted on it.
    pub fn sync_files(&self, id: &str) {
        let Some(page) = self.pages.borrow().get(id).cloned() else {
            return;
        };
        let (busy, problem) = {
            let giving = self.ctx.giving.borrow();
            (giving.is_busy(id), giving.problem(id).map(str::to_string))
        };
        let words = problem.or_else(|| busy.then(|| "Copying the files\u{2026}".to_string()));
        page.files_bar.set_visible(words.is_some());
        page.files_text.set_text(words.as_deref().unwrap_or(""));
    }

    pub fn set_covered(&self, covered: bool) {
        self.covered.set(covered);
    }

    /// The terminal itself never moves: only what a page without one says, so its button stays usable.
    pub fn set_inset(&self, inset: i32) {
        if self.inset.replace(inset) != inset {
            for page in self.pages.borrow().values() {
                page.status.set_margin_end(inset);
            }
        }
    }

    /// Brings the terminal of `session` to the front.
    pub fn show(self: &Rc<Self>, session: &Session, focus: bool) {
        let page = self.page_for(&session.id);
        self.root.set_visible_child_name(&session.id);
        self.show_direct(session, &page, focus);
    }

    /// What the terminal page of `id` shows now; None before it was shown.
    pub fn pane_view(&self, id: &str) -> Option<TerminalView> {
        self.pages.borrow().get(id)?.view.borrow().clone()
    }

    pub fn set_on_pane_changed(&self, f: impl Fn(&str) + 'static) {
        *self.on_pane_changed.borrow_mut() = Some(Box::new(f));
    }

    pub fn set_on_owner_key(&self, f: impl Fn(&str) + 'static) {
        *self.on_owner_key.borrow_mut() = Some(Rc::new(f));
    }

    pub fn set_on_typable_changed(&self, f: impl Fn() + 'static) {
        *self.on_typable_changed.borrow_mut() = Some(Rc::new(f));
    }

    fn note_typable(&self, id: &str) {
        let changed = if self.typable(id).is_some() {
            self.typable_now.borrow_mut().insert(id.to_string())
        } else {
            self.typable_now.borrow_mut().remove(id)
        };
        let told = self.on_typable_changed.borrow().clone();
        if let Some(told) = told.filter(|_| changed) {
            told();
        }
    }

    /// The terminal of `id`, while its program runs: only then can something be typed into it.
    pub fn typable(&self, id: &str) -> Option<vte::Terminal> {
        if self.host.borrow().local(id) != Some(Local::Running) {
            return None;
        }
        self.pages.borrow().get(id)?.terminal.borrow().clone()
    }

    /// Enter, `y` or a digit pressed by the owner. What the app types does not come this way.
    fn owner_keys(self: &Rc<Self>, id: &str, terminal: &vte::Terminal) {
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let (weak, id) = (Rc::downgrade(self), id.to_string());
        keys.connect_key_pressed(move |_, key, _, modifiers| {
            let chord = gdk::ModifierType::CONTROL_MASK
                | gdk::ModifierType::ALT_MASK
                | gdk::ModifierType::SUPER_MASK;
            let answers = matches!(key, gdk::Key::Return | gdk::Key::KP_Enter)
                || key
                    .to_unicode()
                    .is_some_and(|c| c == 'y' || c == 'Y' || c.is_ascii_digit());
            if answers && !modifiers.intersects(chord) {
                let told = weak.upgrade().and_then(|t| t.on_owner_key.borrow().clone());
                if let Some(told) = told {
                    told(&id);
                }
            }
            glib::Propagation::Proceed
        });
        terminal.add_controller(keys);
    }

    /// Keeps what is in the agent's input line, as far as the keys that go to it tell. What is
    /// pressed at a dialog is not part of it.
    fn follow_input(self: &Rc<Self>, id: &str, terminal: &vte::Terminal) {
        self.inputs.borrow_mut().remove(id);
        self.prompts
            .borrow_mut()
            .insert(id.to_string(), PromptInput::new(Utc::now()));
        // Every key of the owner counts, also one that sends nothing. Return counts by what it
        // sends.
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let (weak, key_id) = (Rc::downgrade(self), id.to_string());
        keys.connect_key_pressed(move |controller, key, _, _| {
            let modifier = controller
                .current_event()
                .and_then(|e| e.downcast::<gdk::KeyEvent>().ok())
                .is_some_and(|e| e.is_modifier());
            let enter = matches!(key, gdk::Key::Return | gdk::Key::KP_Enter);
            if let Some(this) = weak.upgrade().filter(|_| !modifier && !enter) {
                if let Some(prompt) = this.prompts.borrow_mut().get_mut(&key_id) {
                    prompt.key(Utc::now());
                }
            }
            glib::Propagation::Proceed
        });
        terminal.add_controller(keys);
        let (weak, id) = (Rc::downgrade(self), id.to_string());
        terminal.connect_commit(move |_, text, _| {
            let Some(this) = weak.upgrade() else { return };
            let session = this.ctx.controller.agent(&id);
            if this.app_types.get() {
                return;
            }
            if let Some(prompt) = this.prompts.borrow_mut().get_mut(&id) {
                let asked = session.as_ref().is_some_and(crate::limit_typing::asks);
                prompt.commit(Utc::now(), text, asked);
            }
            if session.is_some_and(|s| dialog_open(&s)) {
                return;
            }
            this.inputs
                .borrow_mut()
                .entry(id.clone())
                .or_default()
                .sent(text);
        });
    }

    /// Runs `type_it`, whose keys are not taken for the owner's.
    pub fn typing_for_the_agent(&self, type_it: impl FnOnce()) {
        self.app_types.set(true);
        type_it();
        self.app_types.set(false);
    }

    pub fn prompt(&self, id: &str) -> Option<PromptInput> {
        self.prompts.borrow().get(id).cloned()
    }

    /// The owner gave the agent's terminal something that reaches its line later: files that
    /// Core copies first. From now on the line counts as holding it.
    pub fn owner_gave(&self, id: &str) {
        if let Some(prompt) = self.prompts.borrow_mut().get_mut(id) {
            prompt.key(Utc::now());
        }
    }

    /// The app pasted into the prompt line of this agent, and `app_returned`: it sent it.
    pub fn app_pasted(&self, id: &str) {
        if let Some(prompt) = self.prompts.borrow_mut().get_mut(id) {
            prompt.app_pasted();
        }
    }

    pub fn app_returned(&self, id: &str) {
        if let Some(prompt) = self.prompts.borrow_mut().get_mut(id) {
            prompt.app_returned();
        }
    }

    /// False while a line after a limit is on its way to this agent already.
    pub fn begin_typing_after_limit(&self, id: &str) -> bool {
        self.typing_after_limit.borrow_mut().insert(id.to_string())
    }

    pub fn end_typing_after_limit(&self, id: &str) {
        self.typing_after_limit.borrow_mut().remove(id);
    }

    /// Pastes the path of a file that was given for this agent; it counts as text in its line.
    pub fn paste_path(&self, id: &str, terminal: &vte::Terminal, text: &str) {
        terminal.paste_text(text);
        self.inputs
            .borrow_mut()
            .entry(id.to_string())
            .or_default()
            .attached();
    }

    /// Whether the owner has text in the input line of this agent's terminal.
    pub fn input_has_text(&self, id: &str) -> bool {
        let Some(terminal) = self.typable(id) else {
            return false;
        };
        let screen = crate::answering::screen_of(&terminal);
        self.inputs
            .borrow()
            .get(id)
            .is_some_and(|line| line.has_text(&screen))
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
        let escaped = gtk::glib::markup_escape_text(description);
        page.status.set_description(if description.is_empty() {
            None
        } else {
            Some(&escaped)
        });
        match button {
            Some(text) => {
                page.retry.set_label(text);
                page.retry.set_visible(true);
            }
            None => page.retry.set_visible(false),
        }
        page.stack.set_visible_child_name("status");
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
        if action == PageAction::Continue {
            let (ctx, controller, id) = (
                self.ctx.clone(),
                self.ctx.controller.clone(),
                id.to_string(),
            );
            crate::ctx::on_main(
                move |done| controller.continue_agent(&id, done),
                move |r| ctx.handle(r, |_| ctx.toast("Continuing")),
            );
            return;
        }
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
        let old = page.terminal.borrow_mut().take();
        // Letting go of the old terminal may report the end of its process: that is not the end of this run,
        // and the page is not borrowed while it does.
        page.generation.set(page.generation.get() + 1);
        if let Some(old) = old {
            if let Some(holder) = old.parent() {
                page.stack.remove(&holder);
            }
        }
        page.ended_bar.set_visible(false);
        let terminal = vte::Terminal::new();
        prepare(&terminal);
        clipboard_keys(&terminal);
        context_menu(&terminal);
        crate::attach_ui::accept_on_terminal(&self.ctx, self, id, &terminal);
        self.owner_keys(id, &terminal);
        self.follow_input(id, &terminal);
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
        // A card waits for the program to run here, and Core says nothing when it starts.
        self.note_typable(id);
        let Some(page) = self.pages.borrow().get(id).cloned() else {
            return;
        };
        let Some(session) = self.ctx.controller.snapshot().agents.get(id).cloned() else {
            return;
        };
        // Something that happens by itself takes the keyboard from nothing else: words being typed
        // elsewhere, in the jump field say, must not end up in the agent.
        let free = self
            .root
            .root()
            .and_then(|window| window.focus())
            .is_none_or(|f| f == page.stack || f.is_ancestor(&page.outer));
        let visible = self.root.visible_child_name().as_deref() == Some(id);
        let focus = !self.covered.get() && visible && free;
        self.show_direct(&session, &page, focus);
    }

    fn show_direct(self: &Rc<Self>, session: &Session, page: &Rc<TermPage>, focus: bool) {
        let state = self.ctx.controller.snapshot();
        let local = self.host.borrow().local(&session.id);
        let waiting = local.is_none()
            && matches!(
                session.terminal,
                TerminalStatus::Wanted | TerminalStatus::None
            );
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
        let action = view.action();
        page.action.set(action.map(|(action, _)| action));
        let caption = action.map(|(_, caption)| caption);
        let changed = page.view.borrow().as_ref() != Some(&view);
        *page.view.borrow_mut() = Some(view.clone());
        page.ended_bar.set_visible(false);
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
            // The last screen stays and says what happened below it. Without a terminal (it never
            // opened) the page says it instead.
            TerminalView::TerminalEnded { text, .. } => {
                if page.terminal.borrow().is_some() {
                    page.stack.set_visible_child_name("terminal");
                    page.ended_text.set_text(&text);
                    page.ended_button.set_visible(caption.is_some());
                    page.ended_bar.set_visible(true);
                } else {
                    self.show_status(page, "utilities-terminal-symbolic", &text, "", caption);
                }
            }
            TerminalView::CoreTooOld { text } => {
                self.show_status(page, "software-update-available-symbolic", &text, "", None);
            }
            TerminalView::Preparing => {
                page.status.set_icon_name(None);
                page.status.set_title("Preparing the workspace");
                page.status.set_description(Some(
                    "The terminal opens when Core has created the workspace.",
                ));
                page.retry.set_visible(false);
                page.stack.set_visible_child_name("status");
            }
            TerminalView::Waiting { text, spinner } => {
                self.show_status(page, "content-loading-symbolic", &text, "", caption);
                if spinner {
                    page.status.set_icon_name(None);
                    page.spinner.set_visible(true);
                    page.spinner.set_spinning(true);
                }
            }
            TerminalView::Asleep { text } => {
                self.show_status(page, "weather-clear-night-symbolic", &text, "", caption)
            }
            TerminalView::Elsewhere { text } => {
                self.show_status(page, "window-new-symbolic", &text, "", caption)
            }
            TerminalView::Interrupted { text } => {
                self.show_status(page, "media-playback-pause-symbolic", &text, "", caption)
            }
            TerminalView::NoTerminal { text } => {
                self.show_status(page, "utilities-terminal-symbolic", &text, "", None)
            }
        }
        if changed {
            if let Some(f) = self.on_pane_changed.borrow().as_ref() {
                f(&session.id);
            }
        }
    }

    /// The button under the status text of an agent's page, while it is offered.
    #[cfg(test)]
    pub fn page_button(&self, id: &str) -> Option<gtk::Button> {
        let page = self.pages.borrow().get(id).cloned()?;
        let offered = page.stack.visible_child_name().as_deref() == Some("status")
            && page.action.get().is_some();
        offered.then(|| page.retry.clone())
    }

    /// Runs `argv` in the agent's terminal as if Core had asked for it.
    #[cfg(test)]
    pub fn run_for_test(self: &Rc<Self>, id: &str, argv: Vec<String>) {
        let page = self.pages.borrow().get(id).cloned().expect("a page");
        self.host.borrow_mut().begin(id);
        self.spawn_run(id, &page, argv);
    }

    /// The text of the bar under a terminal whose program ended, while it is shown.
    #[cfg(test)]
    pub fn ended_bar_text(&self, id: &str) -> Option<String> {
        let page = self.pages.borrow().get(id).cloned()?;
        page.ended_bar
            .is_visible()
            .then(|| page.ended_text.text().to_string())
    }

    #[cfg(test)]
    pub fn shows_terminal(&self, id: &str) -> bool {
        self.pages
            .borrow()
            .get(id)
            .is_some_and(|p| p.stack.visible_child_name().as_deref() == Some("terminal"))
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
                self.root.remove(&page.outer);
            }
            self.host.borrow_mut().forget(&id);
        }
    }
}

#[cfg(test)]
mod link_tests {
    use super::LINK_PATTERN;
    use gtk::glib;

    #[test]
    fn a_link_of_any_scheme_in_plain_text_can_be_clicked() {
        let whole = format!("^(?:{LINK_PATTERN})$");
        for link in [
            "https://example.com/a",
            "file:///tmp/report.html",
            "vscode://file/tmp/a.rs",
            "mailto:dev@example.com",
        ] {
            assert!(
                glib::Regex::match_simple(
                    whole.as_str(),
                    link,
                    glib::RegexCompileFlags::DEFAULT,
                    glib::RegexMatchFlags::DEFAULT,
                ),
                "{link}"
            );
        }
    }
}
