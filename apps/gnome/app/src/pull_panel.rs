//! The "Pull request" panel: what the pull request waits for, and what of it can be sent back to
//! the agent. Its rows are made on demand, so a thousand checks draw as quickly as four. Core is
//! asked only while the panel is shown.

use crate::answering::Answering;
use crate::ctx::{on_main, Ctx, UiCommand};
use crate::util::*;
use adw::prelude::*;
use app_core::markdown::is_rtl;
use app_core::pulls::{self, Log, Panels};
use app_core::questions::{terminal_steps, Typing};
use app_core::viewmodel::agent_title;
use app_core::RpcError;
use chrono::Utc;
use gtk::{gio, glib, pango};
use serde_json::{json, Value};
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};
use switchyard_proto::*;

/// Core counts a `pulls.get` as an open panel for 70 s.
const INTERVAL: Duration = Duration::from_secs(30);

/// One row of the list. A row is drawn again only when this changes.
#[derive(PartialEq)]
enum Row {
    Loading,
    /// There is nothing to show but this, and a way to ask again.
    Problem(String),
    Unknown,
    Header {
        line: String,
        chip: Option<(String, &'static str)>,
        title: String,
        branches: String,
    },
    Warning(String),
    Section(&'static str, usize),
    NoChecks,
    Check {
        check: PullCheck,
        epoch: u64,
    },
    Log {
        check: String,
        log: Log,
        busy: bool,
    },
    Path(String),
    Thread {
        thread: ReviewThread,
        epoch: u64,
        busy: bool,
    },
}

#[derive(PartialEq, Default)]
struct Footer {
    agent: String,
    pull: Option<FooterPull>,
    busy: bool,
}

#[derive(PartialEq, Clone)]
struct FooterPull {
    url: String,
    repo: String,
    number: u64,
    title: String,
    branch: String,
    base: String,
    head_sha: String,
    state: PullState,
    merge_state: Option<MergeState>,
    methods: Vec<MergeMethod>,
    /// Failed checks and unresolved comments there are, and how many are marked.
    to_send: usize,
    chosen: usize,
    finished: bool,
}

impl FooterPull {
    /// Whether the buttons of the other are the same ones: only what they say or allow differs.
    fn same_buttons(&self, other: &FooterPull) -> bool {
        self.url == other.url
            && self.state == other.state
            && self.methods == other.methods
            && self.finished == other.finished
            && (self.to_send > 0) == (other.to_send > 0)
    }
}

pub struct PullPane {
    pub root: gtk::Box,
    ctx: Rc<Ctx>,
    answering: Rc<Answering>,
    store: gio::ListStore,
    note: gtk::Label,
    open_agent: gtk::Button,
    follow: gtk::Box,
    address: gtk::Entry,
    actions: gtk::Box,
    footer: RefCell<Option<Footer>>,
    /// The button that had the keyboard when a call made it insensitive.
    held: RefCell<Option<gtk::Button>>,
    agent: RefCell<Option<String>>,
    panels: RefCell<Panels>,
    /// Counts the times the marks were cleared, so their rows are drawn again.
    epoch: Cell<u64>,
    generation: Cell<u64>,
    interval: Cell<Duration>,
    /// The panel is the open one. A panel that slides away is still on screen, but not open.
    open: Cell<bool>,
    confirmation: RefCell<Option<adw::AlertDialog>>,
    on_close: RefCell<Option<Box<dyn Fn()>>>,
}

fn button(name: &str, label: &str) -> gtk::Button {
    let button = gtk::Button::with_label(label);
    button.set_widget_name(name);
    button.set_valign(gtk::Align::Center);
    button
}

/// Names and headings are cut at this many characters.
const LINE: usize = 300;
/// Comments of one thread that are shown at once.
const COMMENTS: usize = 20;

/// Text from outside, wrapped and selectable, from the side its own letters start.
fn text(value: &str, css: &[&str]) -> gtk::Label {
    let value = &pulls::cut(value, LINE * 4);
    let label = label(value);
    label.set_wrap(true);
    label.set_wrap_mode(pango::WrapMode::WordChar);
    label.set_selectable(true);
    label.set_hexpand(true);
    label.set_direction(if is_rtl(value) {
        gtk::TextDirection::Rtl
    } else {
        gtk::TextDirection::Ltr
    });
    for class in css {
        label.add_css_class(class);
    }
    label
}

fn warning(value: &str) -> gtk::Box {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let icon = gtk::Image::from_icon_name("dialog-warning-symbolic");
    icon.add_css_class("warning");
    icon.set_valign(gtk::Align::Start);
    row.append(&icon);
    row.append(&text(value, &[]));
    row
}

/// Markdown of outside text whose links are only words.
fn without_links(markdown: &str) -> gtk::Box {
    fn strip(widget: &gtk::Widget, root: &gtk::Box) {
        // A later part of a long text is added by its button, after the button's own handler.
        if let Some(more) = widget
            .downcast_ref::<gtk::Button>()
            .filter(|b| b.widget_name() == "sy-md-more")
        {
            let root = root.downgrade();
            more.connect_clicked(move |_| {
                if let Some(root) = root.upgrade() {
                    strip(root.upcast_ref(), &root);
                }
            });
        }
        if let Some(label) = widget.downcast_ref::<gtk::Label>() {
            if label.uses_markup() {
                label.set_markup(&pulls::without_links(&label.label()));
            }
        }
        let mut child = widget.first_child();
        while let Some(widget) = child {
            strip(&widget, root);
            child = widget.next_sibling();
        }
    }
    let view = crate::markdown_view::view(markdown);
    strip(view.upcast_ref(), &view);
    view
}

fn link(url: &str, tooltip: &str) -> gtk::Button {
    let button = icon_button("web-browser-symbolic", tooltip);
    button.add_css_class("flat");
    let url = url.to_string();
    button.connect_clicked(move |_| open_uri(&url));
    button
}

fn log_box(value: &str) -> gtk::ScrolledWindow {
    let view = gtk::TextView::new();
    view.set_editable(false);
    view.set_cursor_visible(false);
    view.set_monospace(true);
    view.set_left_margin(10);
    view.set_right_margin(10);
    view.set_top_margin(8);
    view.set_bottom_margin(8);
    view.set_direction(gtk::TextDirection::Ltr);
    view.buffer().set_text(value);
    let scroll = gtk::ScrolledWindow::new();
    scroll.set_child(Some(&view));
    scroll.set_propagate_natural_height(true);
    scroll.set_max_content_height(260);
    // A row of a list is measured before its text is laid out: say how high the lines are.
    let lines = value.lines().count() as i32;
    scroll.set_min_content_height((lines * 18 + 24).min(260));
    scroll.add_css_class("sy-log");
    // The end is where it fails.
    glib::idle_add_local_once(move || {
        let buffer = view.buffer();
        let mut end = buffer.end_iter();
        end.set_line_offset(0);
        let mark = buffer.create_mark(None, &end, true);
        view.scroll_to_mark(&mark, 0.0, true, 0.0, 1.0);
    });
    scroll
}

impl PullPane {
    pub fn new(ctx: Rc<Ctx>, answering: Rc<Answering>) -> Rc<PullPane> {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let store = gio::ListStore::new::<glib::BoxedAnyObject>();
        let factory = gtk::SignalListItemFactory::new();
        let selection = gtk::NoSelection::new(Some(store.clone()));
        let list = gtk::ListView::new(Some(selection), Some(factory.clone()));
        list.add_css_class("sy-pull-list");
        let scroll = scrolled(&list);
        root.append(&scroll);
        root.append(&gtk::Separator::new(gtk::Orientation::Horizontal));

        let footer = gtk::Box::new(gtk::Orientation::Vertical, 8);
        footer.set_margin_start(16);
        footer.set_margin_end(16);
        footer.set_margin_top(10);
        footer.set_margin_bottom(10);
        let note = text("", &["warning"]);
        note.set_visible(false);
        footer.append(&note);
        let open_agent = button("sy-pull-open-agent", "Open agent");
        open_agent.set_halign(gtk::Align::Start);
        open_agent.set_visible(false);
        footer.append(&open_agent);
        let follow = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let address = gtk::Entry::new();
        address.set_widget_name("sy-pull-address");
        address.set_placeholder_text(Some("Address of the pull request"));
        address.set_hexpand(true);
        follow.append(&address);
        ctx.addresses
            .borrow_mut()
            .push(address.upcast_ref::<gtk::Editable>().downgrade());
        let go = button("sy-pull-follow-go", "Follow");
        follow.append(&go);
        follow.set_visible(false);
        footer.append(&follow);
        let actions = wrap_box(8, 8);
        footer.append(&actions);
        root.append(&footer);

        let this = Rc::new(PullPane {
            root,
            ctx,
            answering,
            store,
            note,
            open_agent,
            follow,
            address,
            actions,
            footer: RefCell::default(),
            held: RefCell::default(),
            agent: RefCell::default(),
            panels: RefCell::default(),
            epoch: Cell::new(0),
            generation: Cell::new(0),
            interval: Cell::new(INTERVAL),
            open: Cell::new(false),
            confirmation: RefCell::default(),
            on_close: RefCell::default(),
        });

        factory.connect_setup(|_, item| {
            let item = item.downcast_ref::<gtk::ListItem>().expect("a list item");
            item.set_activatable(false);
            item.set_focusable(false);
            let holder = gtk::Box::new(gtk::Orientation::Vertical, 6);
            holder.set_margin_start(16);
            holder.set_margin_end(16);
            holder.set_margin_top(3);
            holder.set_margin_bottom(3);
            item.set_child(Some(&holder));
        });
        let weak = Rc::downgrade(&this);
        factory.connect_bind(move |_, item| {
            let item = item.downcast_ref::<gtk::ListItem>().expect("a list item");
            let holder = item.child().and_downcast::<gtk::Box>().expect("its box");
            let row = item.item().and_downcast::<glib::BoxedAnyObject>();
            if let (Some(this), Some(row)) = (weak.upgrade(), row) {
                clear_box(&holder);
                this.draw(&holder, &row.borrow::<Row>());
            }
        });
        factory.connect_unbind(|_, item| {
            let item = item.downcast_ref::<gtk::ListItem>().expect("a list item");
            if let Some(holder) = item.child().and_downcast::<gtk::Box>() {
                clear_box(&holder);
            }
        });

        let weak = Rc::downgrade(&this);
        go.connect_clicked(move |_| {
            if let Some(this) = weak.upgrade() {
                this.follow_address();
            }
        });
        let weak = Rc::downgrade(&this);
        this.address.connect_activate(move |_| {
            if let Some(this) = weak.upgrade() {
                this.follow_address();
            }
        });
        let weak = Rc::downgrade(&this);
        this.open_agent.connect_clicked(move |_| {
            if let Some(this) = weak.upgrade() {
                if let Some(id) = this.id() {
                    this.close();
                    this.ctx.command(UiCommand::OpenAgent(id, None));
                }
            }
        });
        // On screen is when Core is asked: a closed panel or another page is not.
        let weak = Rc::downgrade(&this);
        this.root.connect_map(move |_| {
            if let Some(this) = weak.upgrade().filter(|p| p.open.get()) {
                this.watch();
            }
        });
        let weak = Rc::downgrade(&this);
        this.root.connect_unmap(move |_| {
            if let Some(this) = weak.upgrade() {
                this.generation.set(this.generation.get() + 1);
            }
        });
        this
    }

    pub fn set_open(self: &Rc<Self>, open: bool) {
        if self.open.replace(open) == open {
            return;
        }
        if !open {
            self.generation.set(self.generation.get() + 1);
        } else if self.root.is_mapped() {
            self.watch();
        }
    }

    /// What closes the panel of the agent page.
    pub fn set_on_close(&self, close: impl Fn() + 'static) {
        *self.on_close.borrow_mut() = Some(Box::new(close));
    }

    #[cfg(test)]
    pub fn set_interval(&self, interval: Duration) {
        self.interval.set(interval);
    }

    #[cfg(test)]
    pub fn confirmation(&self) -> Option<adw::AlertDialog> {
        self.confirmation.borrow().clone()
    }

    fn close(&self) {
        if let Some(close) = &*self.on_close.borrow() {
            close();
        }
    }

    fn id(&self) -> Option<String> {
        self.agent.borrow().clone()
    }

    /// The agent on screen.
    pub fn set_agent(self: &Rc<Self>, id: &str) {
        if self.id().as_deref() == Some(id) {
            return;
        }
        *self.agent.borrow_mut() = Some(id.to_string());
        self.generation.set(self.generation.get() + 1);
        // A question about a merge belongs to the agent it was asked for.
        let dialog = self.confirmation.borrow_mut().take();
        if let Some(dialog) = dialog {
            dialog.force_close();
        }
        self.store.remove_all();
        *self.footer.borrow_mut() = None;
        self.follow.set_visible(false);
        self.address.set_text("");
        self.render();
        if self.open.get() && self.root.is_mapped() {
            self.watch();
        }
    }

    /// Asks Core at once and then again and again, until the panel goes.
    fn watch(self: &Rc<Self>) {
        let generation = self.generation.get() + 1;
        self.generation.set(generation);
        self.render();
        self.ask(false);
        let weak = Rc::downgrade(self);
        glib::timeout_add_local(self.interval.get(), move || match weak.upgrade() {
            Some(this) if this.generation.get() == generation => {
                let window = this.root.root().and_downcast::<gtk::Window>();
                if window.is_some_and(|w| w.is_visible() && !w.is_suspended()) {
                    this.ask(false);
                }
                glib::ControlFlow::Continue
            }
            _ => glib::ControlFlow::Break,
        });
    }

    fn ask(self: &Rc<Self>, refresh: bool) {
        let Some(id) = self.id() else { return };
        if !pulls::supported(&self.ctx.controller.snapshot()) {
            return;
        }
        let weak = Rc::downgrade(self);
        self.ctx.call::<PullView>(
            method::PULLS_GET,
            json!({"id": id, "refresh": refresh}),
            move |answer| {
                let Some(this) = weak.upgrade() else { return };
                match answer {
                    Ok(_) => {
                        this.panels.borrow_mut().get_notes.remove(&id);
                    }
                    Err(RpcError::Rpc { message, .. }) => {
                        this.panels.borrow_mut().get_notes.insert(id, message);
                    }
                    // The connection says so itself.
                    Err(_) => {}
                }
                this.render();
            },
        );
    }

    /// Brings the rows and the footer up to what is known now.
    pub fn render(self: &Rc<Self>) {
        let Some(id) = self.id() else { return };
        let controller = &self.ctx.controller;
        let session = controller.agent(&id);
        let addressed = session.as_ref().is_some_and(|s| s.pr_url.is_some());
        let view = controller.pull_view(&id).map(|mut view| {
            view.pull = view.pull.filter(|_| addressed);
            view
        });
        self.settle(&id, session.as_ref());

        let mut rows = vec![];
        let mut footer = Footer {
            agent: id.clone(),
            ..Footer::default()
        };
        {
            let panels = self.panels.borrow();
            let get_note = panels.get_notes.get(&id);
            let problem = view.as_ref().and_then(|v| v.problem.as_ref());
            footer.busy = panels.busy.contains(&id);
            match view.as_ref().and_then(|v| v.pull.as_ref()) {
                None => match problem.or(get_note) {
                    Some(why) => rows.push(Row::Problem(why.clone())),
                    None if view.is_some() => rows.push(Row::Unknown),
                    None => rows.push(Row::Loading),
                },
                Some(pull) => {
                    let epoch = self.epoch.get();
                    let fork = if pull.from_fork {
                        " · from a fork"
                    } else {
                        ""
                    };
                    rows.push(Row::Header {
                        line: format!(
                            "{} #{} · {}",
                            pull.repo,
                            pull.number,
                            pulls::state_word(pull.state)
                        ),
                        chip: pulls::chip(pull),
                        title: pull.title.clone(),
                        branches: format!("{} into {}{fork}", pull.branch, pull.base_branch),
                    });
                    let mut said: Vec<&String> = problem.into_iter().collect();
                    said.extend(get_note.filter(|n| Some(*n) != problem));
                    said.extend(&pull.notes);
                    rows.extend(said.into_iter().map(|w| Row::Warning(w.clone())));
                    rows.push(Row::Section("Checks", pull.checks.len()));
                    if pull.checks.is_empty() {
                        rows.push(Row::NoChecks);
                    }
                    for check in &pull.checks {
                        rows.push(Row::Check {
                            check: check.clone(),
                            epoch,
                        });
                        let key = Panels::log_key(&id, &pull.head_sha, &check.id);
                        if check.state == CheckState::Failed && panels.open.contains(&key) {
                            rows.push(Row::Log {
                                check: check.id.clone(),
                                log: panels.logs.get(&key).cloned().unwrap_or(Log::Loading),
                                busy: footer.busy,
                            });
                        }
                    }
                    if !pull.threads.is_empty() {
                        rows.push(Row::Section("Comments not resolved", pull.threads.len()));
                    }
                    let mut path = None;
                    for thread in &pull.threads {
                        if path != Some(&thread.path) {
                            path = Some(&thread.path);
                            rows.push(Row::Path(thread.path.clone()));
                        }
                        rows.push(Row::Thread {
                            thread: thread.clone(),
                            epoch,
                            busy: footer.busy,
                        });
                    }
                    let (checks, threads) = panels.chosen(&id, pull);
                    let failed = pull.checks.iter().filter(|c| c.state == CheckState::Failed);
                    footer.pull = Some(FooterPull {
                        url: pull.url.clone(),
                        repo: pull.repo.clone(),
                        number: pull.number,
                        title: pull.title.clone(),
                        branch: pull.branch.clone(),
                        base: pull.base_branch.clone(),
                        head_sha: pull.head_sha.clone(),
                        state: pull.state,
                        merge_state: pull.merge_state,
                        methods: pull.merge_methods.clone(),
                        to_send: failed.count() + pull.threads.len(),
                        chosen: checks.len() + threads.len(),
                        finished: session
                            .as_ref()
                            .is_some_and(|s| s.state == SessionState::Done),
                    });
                }
            }
        }
        splice_rows(&self.store, rows);
        self.draw_footer(&id, footer);
    }

    /// A note about how the agent is goes when that is over.
    fn settle(&self, id: &str, session: Option<&Session>) {
        if !self.panels.borrow().notes.contains_key(id) {
            return;
        }
        let block = session.and_then(|s| self.block(s));
        self.panels.borrow_mut().settle(id, block);
    }

    fn block(&self, session: &Session) -> Option<&'static str> {
        let terminals = self.answering.terminals();
        pulls::send_block(
            session,
            terminals.typable(&session.id).is_some(),
            terminals.input_has_text(&session.id),
        )
    }

    fn draw_footer(self: &Rc<Self>, id: &str, footer: Footer) {
        let (note, about_the_terminal) = {
            let panels = self.panels.borrow();
            let note = panels.notes.get(id).cloned();
            let about = note
                .as_deref()
                .is_some_and(|n| n == pulls::TEXT_IN_INPUT || n == pulls::NOT_OPEN_HERE);
            (note, about)
        };
        self.note.set_visible(note.is_some());
        self.note.set_text(note.as_deref().unwrap_or(""));
        self.open_agent.set_visible(about_the_terminal);
        if self.footer.borrow().as_ref() == Some(&footer) {
            return;
        }
        // A button that is built again would lose the keyboard to the first of them.
        let same = self.footer.borrow().as_ref().is_some_and(|old| {
            old.agent == footer.agent
                && matches!((&old.pull, &footer.pull), (Some(a), Some(b)) if a.same_buttons(b))
        });
        if same {
            if let Some(pull) = &footer.pull {
                self.update_actions(pull, footer.busy);
            }
            *self.footer.borrow_mut() = Some(footer);
            return;
        }
        clear_box(&self.actions);
        let spinner = gtk::Spinner::new();
        spinner.set_widget_name("sy-pull-busy");
        self.actions.append(&spinner);
        match &footer.pull {
            None => self.follow.set_visible(true),
            Some(pull) => {
                // It was shown because there was nothing; now there is.
                if self.address.text().is_empty()
                    && self
                        .footer
                        .borrow()
                        .as_ref()
                        .is_some_and(|f| f.pull.is_none())
                {
                    self.follow.set_visible(false);
                }
                self.draw_actions(id, pull);
            }
        }
        match &footer.pull {
            Some(pull) => self.update_actions(pull, footer.busy),
            None => {
                spinner.set_visible(footer.busy);
                spinner.set_spinning(footer.busy);
            }
        }
        *self.footer.borrow_mut() = Some(footer);
    }

    /// The buttons of this pull request. What they say and allow is set by `update_actions`.
    fn draw_actions(self: &Rc<Self>, id: &str, pull: &FooterPull) {
        let add = |button: &gtk::Button| self.actions.append(button);
        let url = pull.url.clone();
        let github = button("sy-pull-github", "Open in GitHub");
        github.add_css_class("flat");
        github.connect_clicked(move |_| open_uri(&url));
        add(&github);
        let follow = button("sy-pull-follow", "Follow another...");
        follow.add_css_class("flat");
        let weak = Rc::downgrade(self);
        follow.connect_clicked(move |_| {
            if let Some(this) = weak.upgrade() {
                this.follow.set_visible(!this.follow.is_visible());
                this.address.grab_focus();
            }
        });
        add(&follow);
        let stop = button("sy-pull-stop", "Stop following");
        stop.add_css_class("flat");
        let weak = Rc::downgrade(self);
        stop.connect_clicked(move |_| {
            if let Some(this) = weak.upgrade() {
                this.set_url(Value::Null);
            }
        });
        add(&stop);

        let open = matches!(pull.state, PullState::Open | PullState::Draft);
        if open && pull.to_send > 0 {
            let send = button("sy-pull-send-all", "");
            send.add_css_class("suggested-action");
            let weak = Rc::downgrade(self);
            send.connect_clicked(move |_| {
                if let Some(this) = weak.upgrade() {
                    this.send_marked();
                }
            });
            add(&send);
        }
        match pull.state {
            PullState::Draft => {
                let ready = button("sy-pull-ready", "Ready for review");
                let (weak, url) = (Rc::downgrade(self), pull.url.clone());
                ready.connect_clicked(move |_| {
                    if let Some(this) = weak.upgrade() {
                        this.write(method::PULLS_READY, |id| json!({"id": id, "url": url}));
                    }
                });
                add(&ready);
            }
            PullState::Open if !pull.methods.is_empty() => {
                if pull.methods.len() > 1 {
                    self.actions.append(&self.method_choice(id, &pull.methods));
                }
                let merge = button("sy-pull-merge", "Merge...");
                let weak = Rc::downgrade(self);
                merge.connect_clicked(move |_| {
                    let Some(this) = weak.upgrade() else { return };
                    // As the footer says now, not as when the button was made.
                    let shown = this.footer.borrow().as_ref().and_then(|f| f.pull.clone());
                    if let Some(pull) = shown {
                        this.ask_to_merge(&pull);
                    }
                });
                add(&merge);
            }
            PullState::Merged if !pull.finished => {
                let finish = button("sy-pull-finish", "Finish agent");
                finish.add_css_class("suggested-action");
                let weak = Rc::downgrade(self);
                finish.connect_clicked(move |_| {
                    let Some(this) = weak.upgrade() else { return };
                    let agent = this.id().and_then(|id| this.ctx.controller.agent(&id));
                    if let (Some(agent), Some(window)) = (agent, this.root.root()) {
                        this.close();
                        crate::dialogs::finish(&this.ctx, &window, &agent);
                    }
                });
                add(&finish);
            }
            _ => {}
        }
    }

    fn update_actions(&self, pull: &FooterPull, busy: bool) {
        let focused = self.actions.root().and_then(|root| root.focus());
        let mut child = self.actions.first_child();
        while let Some(widget) = child {
            child = widget.next_sibling();
            if let Some(spinner) = widget.downcast_ref::<gtk::Spinner>() {
                spinner.set_visible(busy);
                spinner.set_spinning(busy);
                continue;
            }
            let Some(button) = widget.downcast_ref::<gtk::Button>() else {
                continue;
            };
            if busy && focused.as_ref() == Some(button.upcast_ref()) {
                self.held.replace(Some(button.clone()));
            }
            match button.widget_name().as_str() {
                "sy-pull-stop" | "sy-pull-ready" => button.set_sensitive(!busy),
                "sy-pull-send-all" => {
                    button.set_label(&match pull.chosen {
                        0 => "Send all to agent".to_string(),
                        n => format!("Send {n} to agent"),
                    });
                    button.set_sensitive(!busy);
                }
                "sy-pull-merge" => {
                    let allowed = pull.merge_state == Some(MergeState::Ready);
                    button.set_sensitive(allowed && !busy);
                    button.set_tooltip_text((!allowed).then_some("GitHub does not allow it yet."));
                    if allowed {
                        button.add_css_class("suggested-action");
                    } else {
                        button.remove_css_class("suggested-action");
                    }
                }
                _ => {}
            }
        }
        // GTK takes the keyboard from a button that cannot be pressed. It goes back to it, unless
        // the owner took it elsewhere.
        if !busy {
            if let Some(button) = self.held.take() {
                let free = button.root().is_some_and(|root| root.focus().is_none());
                if free && button.is_mapped() && button.is_sensitive() {
                    button.grab_focus();
                }
            }
        }
    }

    fn method_choice(self: &Rc<Self>, id: &str, methods: &[MergeMethod]) -> gtk::DropDown {
        let labels: Vec<&str> = methods.iter().map(|m| pulls::method_label(*m)).collect();
        let choice = gtk::DropDown::from_strings(&labels);
        choice.set_valign(gtk::Align::Center);
        let chosen = self.panels.borrow().methods.get(id).copied();
        let at = methods.iter().position(|m| Some(*m) == chosen);
        choice.set_selected(at.unwrap_or(0) as u32);
        let (weak, id, methods) = (Rc::downgrade(self), id.to_string(), methods.to_vec());
        choice.connect_selected_notify(move |choice| {
            let picked = methods.get(choice.selected() as usize).copied();
            if let (Some(this), Some(picked)) = (weak.upgrade(), picked) {
                this.panels.borrow_mut().methods.insert(id.clone(), picked);
            }
        });
        choice
    }

    /// Names what goes into what; the answer counts for the commit that was shown.
    fn ask_to_merge(self: &Rc<Self>, shown: &FooterPull) {
        let Some(id) = self.id() else { return };
        let Some(pull) = self.ctx.controller.pull_view(&id).and_then(|v| v.pull) else {
            return;
        };
        if pull.head_sha != shown.head_sha {
            return;
        }
        let Some(chosen) = self.panels.borrow().method(&id, &pull) else {
            return;
        };
        let (heading, body) = pulls::merge_question(&pull, chosen);
        let dialog = adw::AlertDialog::new(Some(&heading), Some(&body));
        dialog.set_heading_use_markup(false);
        dialog.set_body_use_markup(false);
        dialog.add_responses(&[("cancel", "Cancel"), ("confirm", "Merge")]);
        dialog.set_response_appearance("confirm", adw::ResponseAppearance::Suggested);
        dialog.set_close_response("cancel");
        let (weak, asked) = (Rc::downgrade(self), id.clone());
        dialog.connect_response(None, move |_, response| {
            let Some(this) = weak.upgrade() else { return };
            if response == "confirm" && this.id().as_deref() == Some(asked.as_str()) {
                let head = pull.head_sha.clone();
                this.write(
                    method::PULLS_MERGE,
                    move |id| json!({"id": id, "method": chosen, "head_sha": head}),
                );
            }
        });
        let weak = Rc::downgrade(self);
        dialog.connect_closed(move |closed| {
            if let Some(this) = weak.upgrade() {
                let mine = this.confirmation.borrow().as_ref() == Some(closed.upcast_ref());
                if mine {
                    this.confirmation.borrow_mut().take();
                }
            }
        });
        *self.confirmation.borrow_mut() = Some(dialog.clone());
        dialog.present(Some(&self.root));
    }

    /// Marks this agent's panel as waiting for an answer, unless it already is.
    fn begin(self: &Rc<Self>, id: &str) -> bool {
        let new = {
            let mut panels = self.panels.borrow_mut();
            let new = panels.busy.insert(id.to_string());
            if new {
                panels.notes.remove(id);
            }
            new
        };
        self.render();
        new
    }

    fn end(self: &Rc<Self>, id: &str, note: Option<String>) {
        {
            let mut panels = self.panels.borrow_mut();
            panels.busy.remove(id);
            if let Some(note) = note {
                panels.notes.insert(id.to_string(), note);
            }
        }
        self.render();
    }

    fn note(self: &Rc<Self>, id: &str, note: &str) {
        self.panels
            .borrow_mut()
            .notes
            .insert(id.to_string(), note.to_string());
        self.render();
    }

    /// A request that changes the pull request: one at a time, and what did not work is said.
    fn write(self: &Rc<Self>, method: &str, params: impl FnOnce(&str) -> Value) {
        let Some(id) = self.id() else { return };
        if !self.begin(&id) {
            return;
        }
        let weak = Rc::downgrade(self);
        self.ctx
            .call::<PullView>(method, params(&id), move |answer| {
                if let Some(this) = weak.upgrade() {
                    this.end(&id, answer.err().map(|e| why(&e)));
                }
            });
    }

    fn follow_address(self: &Rc<Self>) {
        let address = self.address.text().trim().to_string();
        if !address.is_empty() {
            self.set_url(json!(address));
        }
    }

    /// Follows the pull request at `url`, or none.
    fn set_url(self: &Rc<Self>, url: Value) {
        let Some(id) = self.id() else { return };
        if !self.begin(&id) {
            return;
        }
        let weak = Rc::downgrade(self);
        let forget = url.is_null();
        self.ctx.call::<PullView>(
            method::PULLS_SET_URL,
            json!({"id": id, "url": url}),
            move |answer| {
                let Some(this) = weak.upgrade() else { return };
                let note = match &answer {
                    Ok(_) => None,
                    Err(RpcError::Rpc { code, .. }) if *code == error_code::INVALID_PARAMS => {
                        Some(pulls::NOT_AN_ADDRESS.to_string())
                    }
                    Err(e) => Some(why(e)),
                };
                if answer.is_ok() {
                    this.panels.borrow_mut().get_notes.remove(&id);
                    if this.id().as_deref() == Some(id.as_str()) {
                        this.follow.set_visible(false);
                        this.address.set_text("");
                        if forget {
                            this.close();
                        }
                    }
                }
                this.end(&id, note);
            },
        );
    }

    /// The marked checks and comments, or all of them.
    /// A call of this agent's panel is on its way.
    #[cfg(test)]
    pub(crate) fn is_busy(&self) -> bool {
        self.footer.borrow().as_ref().is_some_and(|f| f.busy)
    }

    fn send_marked(self: &Rc<Self>) {
        let Some(id) = self.id() else { return };
        let Some(pull) = self.ctx.controller.pull_view(&id).and_then(|v| v.pull) else {
            return;
        };
        let (checks, threads) = self.panels.borrow().chosen(&id, &pull);
        let all = checks.is_empty() && threads.is_empty();
        self.send(checks, threads, all);
    }

    /// Writes it into the agent's terminal by the path of the dropdown's answers. Core continues an
    /// agent that had ended.
    fn send(self: &Rc<Self>, checks: Vec<String>, threads: Vec<String>, all: bool) {
        let Some(id) = self.id() else { return };
        let Some(session) = self.ctx.controller.agent(&id) else {
            return;
        };
        // Before the call: Core's message must have somewhere to go.
        if let Some(block) = self.block(&session) {
            return self.note(&id, block);
        }
        if !self.begin(&id) {
            return;
        }
        let terminal = self.answering.terminals().typable(&id);
        let title = agent_title(&session, &self.ctx.controller.snapshot());
        let weak: Weak<PullPane> = Rc::downgrade(self);
        self.ctx.call::<PullSend>(
            method::PULLS_SEND,
            json!({"id": id, "checks": checks, "threads": threads, "all": all}),
            move |answer| {
                let Some(this) = weak.upgrade() else { return };
                let send = match answer {
                    Ok(send) => send,
                    Err(e) => return this.end(&id, Some(why(&e))),
                };
                if send.continued {
                    this.ctx
                        .toast(&format!("{title} was continued with the message."));
                    return this.sent(&id);
                }
                // Typed while Core wrote the message.
                if this.answering.terminals().input_has_text(&id) {
                    return this.end(&id, Some(pulls::TEXT_IN_INPUT.into()));
                }
                let Some(steps) = terminal_steps(&send.steps) else {
                    let unknown = "Core asked for keys that this app does not know.";
                    return this.end(&id, Some(unknown.into()));
                };
                let (weak, sent, title) = (Rc::downgrade(&this), id.clone(), title);
                this.answering.type_into(
                    id,
                    terminal,
                    Typing::new(steps),
                    Instant::now(),
                    Box::new(move |typed| {
                        let Some(this) = weak.upgrade() else { return };
                        match typed {
                            Ok(()) => {
                                this.ctx.toast(&format!("Sent to {title}."));
                                this.sent(&sent);
                            }
                            Err(problem) => this.end(&sent, Some(problem)),
                        }
                    }),
                );
            },
        );
    }

    fn sent(self: &Rc<Self>, id: &str) {
        self.panels.borrow_mut().selected.remove(id);
        self.epoch.set(self.epoch.get() + 1);
        self.end(id, None);
    }

    /// For screenshots: the log of the first failed check.
    pub fn open_first_log(self: &Rc<Self>) {
        let view = self.id().and_then(|id| self.ctx.controller.pull_view(&id));
        let failed = view.and_then(|v| v.pull).and_then(|p| {
            p.checks
                .into_iter()
                .find(|c| c.state == CheckState::Failed && c.has_log)
        });
        if let Some(check) = failed {
            self.toggle_log(&check.id);
        }
    }

    fn toggle_log(self: &Rc<Self>, check: &str) {
        let Some(id) = self.id() else { return };
        let Some(pull) = self.ctx.controller.pull_view(&id).and_then(|v| v.pull) else {
            return;
        };
        let key = Panels::log_key(&id, &pull.head_sha, check);
        let read = {
            let mut panels = self.panels.borrow_mut();
            let read = panels.toggle_log(&key);
            if read {
                panels.logs.insert(key.clone(), Log::Loading);
            }
            read
        };
        self.render();
        if !read {
            return;
        }
        let weak = Rc::downgrade(self);
        self.ctx.call::<CheckLog>(
            method::PULLS_LOG,
            json!({"id": id, "check_id": check}),
            move |answer| {
                let Some(this) = weak.upgrade() else { return };
                let log = match answer {
                    Ok(log) => Log::Loaded(log),
                    Err(e) => Log::Failed(why(&e)),
                };
                this.panels.borrow_mut().logs.insert(key, log);
                this.render();
            },
        );
    }

    /// The box that marks a check or a comment for "Send to agent".
    fn mark(self: &Rc<Self>, of: &str, tooltip: &str) -> gtk::CheckButton {
        let mark = gtk::CheckButton::new();
        mark.set_widget_name(&format!("sy-pull-mark-{of}"));
        mark.set_valign(gtk::Align::Center);
        mark.set_tooltip_text(Some(tooltip));
        mark.update_property(&[gtk::accessible::Property::Label(tooltip)]);
        let marked = self.id().is_some_and(|id| {
            let panels = self.panels.borrow();
            panels.selected.get(&id).is_some_and(|m| m.contains(of))
        });
        mark.set_active(marked);
        let (weak, of) = (Rc::downgrade(self), of.to_string());
        mark.connect_toggled(move |mark| {
            let Some(this) = weak.upgrade() else { return };
            if let Some(id) = this.id() {
                this.panels.borrow_mut().mark(&id, &of, mark.is_active());
                this.render();
            }
        });
        mark
    }

    fn send_one(
        self: &Rc<Self>,
        check: Option<&str>,
        thread: Option<&str>,
        busy: bool,
    ) -> gtk::Button {
        let name = check.or(thread).unwrap_or_default();
        let send = button(&format!("sy-pull-send-{name}"), "Send to agent");
        send.set_halign(gtk::Align::End);
        send.set_hexpand(true);
        send.set_sensitive(!busy);
        let (weak, check, thread) = (
            Rc::downgrade(self),
            check.map(str::to_string),
            thread.map(str::to_string),
        );
        send.connect_clicked(move |_| {
            if let Some(this) = weak.upgrade() {
                let one = |of: &Option<String>| of.iter().cloned().collect();
                this.send(one(&check), one(&thread), false);
            }
        });
        send
    }

    fn draw(self: &Rc<Self>, holder: &gtk::Box, row: &Row) {
        let line = || gtk::Box::new(gtk::Orientation::Horizontal, 8);
        match row {
            Row::Loading => {
                let spinner = gtk::Spinner::new();
                spinner.start();
                holder.append(&spinner);
            }
            Row::Unknown => holder.append(&text(
                "No pull request is known for this agent.",
                &["dim-label"],
            )),
            Row::Problem(why) => {
                holder.append(&warning(why));
                let again = button("sy-pull-again", "Try again");
                again.set_halign(gtk::Align::Start);
                let weak = Rc::downgrade(self);
                again.connect_clicked(move |_| {
                    if let Some(this) = weak.upgrade() {
                        this.ask(true);
                    }
                });
                holder.append(&again);
            }
            Row::Header {
                line: what,
                chip: state,
                title,
                branches,
            } => {
                let top = line();
                top.set_margin_top(10);
                top.append(&text(what, &["dim-label", "sy-mono", "caption"]));
                if let Some((words, tone)) = state {
                    top.append(&chip(words, &format!("sy-tone-{tone}")));
                }
                holder.append(&top);
                holder.append(&text(&pulls::cut(title, LINE), &["title-4"]));
                holder.append(&text(
                    &pulls::cut(branches, LINE),
                    &["dim-label", "sy-mono", "caption"],
                ));
            }
            Row::Warning(why) => holder.append(&warning(why)),
            Row::Section(title, count) => {
                let top = line();
                top.set_margin_top(12);
                let name = label(title);
                name.add_css_class("heading");
                top.append(&name);
                if *count > 0 {
                    top.append(&chip(&count.to_string(), ""));
                }
                holder.append(&top);
            }
            Row::NoChecks => {
                holder.append(&text("This pull request has no checks.", &["dim-label"]))
            }
            Row::Check { check, .. } => self.draw_check(holder, check),
            Row::Log { check, log, busy } => match log {
                Log::Loading => {
                    let spinner = gtk::Spinner::new();
                    spinner.start();
                    holder.append(&spinner);
                }
                Log::Failed(why) => holder.append(&warning(why)),
                Log::Loaded(log) => {
                    if let Some(step) = &log.step {
                        holder.append(&text(&format!("Step: {step}"), &["dim-label", "caption"]));
                    }
                    holder.append(&log_box(&pulls::shown_log(&log.text)));
                    let below = line();
                    if log.truncated {
                        below.append(&text(
                            "Only the part around the error.",
                            &["dim-label", "caption"],
                        ));
                    }
                    below.append(&self.send_one(Some(check), None, *busy));
                    holder.append(&below);
                }
            },
            Row::Path(path) => {
                let name = text(&pulls::cut(path, LINE), &["sy-mono", "caption-heading"]);
                name.set_margin_top(4);
                holder.append(&name);
            }
            Row::Thread { thread, busy, .. } => self.draw_thread(holder, thread, *busy),
        }
    }

    fn draw_check(self: &Rc<Self>, holder: &gtk::Box, check: &PullCheck) {
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let failed = check.state == CheckState::Failed;
        if failed {
            row.append(&self.mark(
                &check.id,
                &format!("Select {}", pulls::cut(&check.name, LINE)),
            ));
        }
        let (icon, css) = match check.state {
            CheckState::Failed => ("dialog-error-symbolic", "error"),
            CheckState::Running => ("content-loading-symbolic", "warning"),
            CheckState::Queued => ("appointment-soon-symbolic", "dim-label"),
            CheckState::Passed => ("emblem-ok-symbolic", "success"),
            CheckState::Skipped => ("list-remove-symbolic", "dim-label"),
        };
        let icon = gtk::Image::from_icon_name(icon);
        icon.add_css_class(css);
        row.append(&icon);
        let name = label(&pulls::cut(&check.name, LINE));
        name.set_ellipsize(pango::EllipsizeMode::End);
        if failed {
            name.add_css_class("heading");
        }
        if failed && check.has_log {
            let open = gtk::Button::new();
            open.set_widget_name(&format!("sy-pull-log-{}", check.id));
            open.add_css_class("flat");
            open.set_tooltip_text(Some("Show or hide the log"));
            let inside = gtk::Box::new(gtk::Orientation::Horizontal, 4);
            inside.append(&name);
            inside.append(&gtk::Image::from_icon_name("pan-down-symbolic"));
            open.set_child(Some(&inside));
            let (weak, id) = (Rc::downgrade(self), check.id.clone());
            open.connect_clicked(move |_| {
                if let Some(this) = weak.upgrade() {
                    this.toggle_log(&id);
                }
            });
            row.append(&open);
        } else {
            row.append(&name);
        }
        if let Some(url) = &check.url {
            row.append(&link(url, "Open this check"));
        }
        let words = dim_label(&pulls::check_words(check));
        words.add_css_class("caption");
        words.set_hexpand(true);
        words.set_xalign(1.0);
        row.append(&words);
        holder.append(&row);
        if failed && !check.text.is_empty() {
            holder.append(&without_links(&check.text));
        }
    }

    fn draw_thread(self: &Rc<Self>, holder: &gtk::Box, thread: &ReviewThread, busy: bool) {
        let card = gtk::Box::new(gtk::Orientation::Vertical, 8);
        card.add_css_class("sy-pull-thread");
        let top = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        top.append(&self.mark(
            &thread.id,
            &format!("Select the comment on {}", pulls::cut(&thread.path, LINE)),
        ));
        let at = match thread.line {
            Some(line) => format!("Line {line}"),
            None => "The file".into(),
        };
        let at = label(&at);
        at.add_css_class("caption-heading");
        top.append(&at);
        if thread.outdated {
            let since = dim_label("the line has changed since");
            since.add_css_class("caption");
            top.append(&since);
        }
        if let Some(url) = &thread.url {
            let open = link(url, "Open this comment");
            open.set_hexpand(true);
            open.set_halign(gtk::Align::End);
            top.append(&open);
        }
        card.append(&top);
        let comments = gtk::Box::new(gtk::Orientation::Vertical, 8);
        let (all, holder_of) = (thread.comments.clone(), comments.downgrade());
        crate::markdown_view::in_parts(&comments, all.len(), move |from| {
            let end = all.len().min(from + COMMENTS);
            if let Some(holder) = holder_of.upgrade() {
                for comment in &all[from..end] {
                    crate::markdown_view::append_part(&holder, &comment_view(comment));
                }
            }
            end
        });
        card.append(&comments);
        card.append(&self.send_one(None, Some(&thread.id), busy));
        holder.append(&card);
    }
}

fn comment_view(comment: &ReviewComment) -> gtk::Box {
    let view = gtk::Box::new(gtk::Orientation::Vertical, 8);
    let author = pulls::cut(&comment.author, LINE);
    let by = match comment.at {
        Some(at) => format!(
            "{author} · {}",
            app_core::viewmodel::relative_time(at, Utc::now())
        ),
        None => author.into_owned(),
    };
    view.append(&text(&by, &["dim-label", "caption"]));
    view.append(&without_links(&comment.body));
    view
}

/// What did not work, for the panel. A write without an answer may still have happened.
fn why(error: &RpcError) -> String {
    match error {
        RpcError::TimedOut | RpcError::Disconnected => pulls::LOST_ANSWER.into(),
        RpcError::Rpc { message, .. } => message.clone(),
        other => other.user_message(),
    }
}

/// "Pull request" of the Info panel: a field to paste an address into, while none is known.
pub fn address_row(ctx: &Rc<Ctx>, id: &str, followed: impl Fn() + 'static) -> adw::EntryRow {
    let row = adw::EntryRow::new();
    row.set_widget_name("sy-info-pull");
    row.set_title("Pull request: paste its address");
    row.set_show_apply_button(true);
    let mut fields = ctx.addresses.borrow_mut();
    fields.retain(|field| field.upgrade().is_some());
    fields.push(row.upcast_ref::<gtk::Editable>().downgrade());
    drop(fields);
    let (ctx, id, followed) = (ctx.clone(), id.to_string(), Rc::new(followed));
    row.connect_apply(move |row| {
        let url = row.text().trim().to_string();
        if url.is_empty() {
            return;
        }
        let (after, followed) = (ctx.clone(), followed.clone());
        let controller = ctx.controller.clone();
        let params = json!({"id": id, "url": url});
        on_main(
            move |done| controller.request::<PullView>(method::PULLS_SET_URL, params, done),
            move |answer: Result<PullView, RpcError>| match answer {
                Ok(_) => followed(),
                Err(RpcError::Rpc { code, .. }) if code == error_code::INVALID_PARAMS => {
                    after.toast(pulls::NOT_AN_ADDRESS)
                }
                Err(e) => after.toast(&why(&e)),
            },
        );
    });
    row
}
