//! "Start N agents": one line per picked ticket with what its agent gets, a template for all, and
//! how each went. The rules are in `app_core::startplan`; what is shown is what is sent.

use crate::account_marks::StartAccounts;
use crate::attach_ui::FilesPart;
use crate::ctx::{on_main, Ctx};
use crate::kind_notes::{chosen, names as kind_names, position, with_kind};
use crate::util::*;
use adw::prelude::*;
use app_core::agent_kinds::{self, Kind};
use app_core::api_types::Template;
use app_core::forms::WorkspaceChoice;
use app_core::startplan::{LineState, Plan, Work};
use app_core::state::AppState;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use switchyard_proto::*;

const FOLLOW: std::time::Duration = std::time::Duration::from_millis(300);
const OTHER: &str = "Other folder\u{2026}";

/// Told the id of every item whose agent was started.
type Started = Rc<dyn Fn(&str)>;

struct LineWidgets {
    include: gtk::CheckButton,
    note: gtk::Label,
    retry: gtk::Button,
    repo: gtk::DropDown,
    repos: RefCell<Vec<String>>,
    agent: gtk::DropDown,
    host: gtk::DropDown,
    hosts: RefCell<Vec<String>>,
    branch: gtk::Entry,
}

struct Sheet {
    ctx: Rc<Ctx>,
    plan: RefCell<Plan>,
    /// The saved templates, as they were when the sheet opened.
    templates: Vec<Template>,
    state: AppState,
    title: gtk::Label,
    blanks: gtk::Box,
    blank_names: RefCell<Vec<String>>,
    place: gtk::DropDown,
    folder: gtk::Entry,
    lines: Vec<LineWidgets>,
    hint: gtk::Label,
    /// The kinds the lines offer, and the note about the chosen ones.
    choices: Vec<Kind>,
    notes: gtk::Label,
    /// The pictures and files every agent of these gets.
    files: Option<Rc<FilesPart>>,
    /// The accounts the agents will have.
    accounts: Option<Rc<StartAccounts>>,
    start: gtk::Button,
    cancel: gtk::Button,
    /// Set while code writes into the widgets: only the owner's own changes are choices.
    filling: Cell<bool>,
    started: Started,
}

fn dropdown(name: &str, width: i32) -> gtk::DropDown {
    let d = gtk::DropDown::from_strings(&[]);
    d.set_widget_name(name);
    d.set_size_request(width, -1);
    d.set_valign(gtk::Align::Center);
    // Long names are cut, never widen the sheet.
    let factory = gtk::SignalListItemFactory::new();
    factory.connect_setup(|_, item| {
        let l = label("");
        l.set_ellipsize(gtk::pango::EllipsizeMode::End);
        l.set_max_width_chars(16);
        if let Some(item) = item.downcast_ref::<gtk::ListItem>() {
            item.set_child(Some(&l));
        }
    });
    factory.connect_bind(|_, item| {
        let Some(item) = item.downcast_ref::<gtk::ListItem>() else {
            return;
        };
        let text = item.item().and_downcast::<gtk::StringObject>();
        if let (Some(l), Some(text)) = (item.child().and_downcast::<gtk::Label>(), text) {
            l.set_text(&text.string());
        }
    });
    d.set_factory(Some(&factory));
    d
}

/// Gives the list these values, when they changed, and chooses `chosen`.
fn choose(
    d: &gtk::DropDown,
    held: &RefCell<Vec<String>>,
    values: Vec<String>,
    words: impl Fn(&str) -> String,
    chosen: &str,
) {
    let shown: Vec<String> = values.iter().map(|v| words(v)).collect();
    let changed = *held.borrow() != values;
    let at = values.iter().position(|v| v == chosen).unwrap_or(0) as u32;
    if changed {
        *held.borrow_mut() = values;
        let shown: Vec<&str> = shown.iter().map(String::as_str).collect();
        d.set_model(Some(&string_list(&shown)));
    }
    d.set_selected(at);
}

fn folder_name(path: &str) -> String {
    let name = path.trim_end_matches('/').rsplit('/').next();
    name.unwrap_or(path).to_string()
}

pub fn open(
    ctx: &Rc<Ctx>,
    parent: &impl IsA<gtk::Widget>,
    items: Vec<SourceItem>,
    started: impl Fn(&str) + 'static,
) -> adw::Dialog {
    let state = ctx.controller.snapshot();
    let settings = state.settings.clone().unwrap_or_default();
    let mut plan = Plan::new(items, settings, state.repos.to_vec());
    plan.defaults = state.kind_defaults.clone();
    let templates = ctx.templates.borrow().list().to_vec();
    // Every agent a line can get is listed: the defaults, a repository's, a template's and a line's own.
    let mut choices = agent_kinds::offered(&state);
    choices = with_kind(choices, state.default_agent());
    for repo in state.repos.iter() {
        choices = with_kind(choices, state.kind_defaults.of_repo(repo));
    }
    for template in &templates {
        if let Some(kind) = template.agent {
            choices = with_kind(choices, kind);
        }
    }
    for at in 0..plan.lines.len() {
        choices = with_kind(choices, plan.view(at).agent);
    }

    let content = gtk::Box::new(gtk::Orientation::Vertical, 10);
    content.set_margin_top(12);
    content.set_margin_bottom(12);
    content.set_margin_start(12);
    content.set_margin_end(12);
    // Goes on below itself in the smallest window.
    let top = wrap_box(8, 8);
    let title = label("");
    title.set_widget_name("sy-start-title");
    title.add_css_class("heading");
    top.set_halign(gtk::Align::End);
    let mut names = vec!["None"];
    names.extend(templates.iter().map(|t| t.name.as_str()));
    let template = gtk::DropDown::from_strings(&names);
    template.set_widget_name("sy-start-template");
    // One place for all the agents, as in "New agent".
    let place = gtk::DropDown::from_strings(&crate::dialogs::WORK_IN);
    place.set_widget_name("sy-start-place");
    top.append(&dim_label("Work in"));
    top.append(&place);
    if !templates.is_empty() {
        top.append(&dim_label("Template for all"));
        top.append(&template);
    }
    content.append(&top);
    let blanks = gtk::Box::new(gtk::Orientation::Vertical, 6);
    content.append(&blanks);
    let folder = gtk::Entry::new();
    folder.set_widget_name("sy-start-folder");
    folder.set_placeholder_text(Some("The folder the agents work in"));
    folder.set_visible(false);
    content.append(&folder);

    let list = gtk::ListBox::new();
    list.add_css_class("boxed-list");
    list.set_selection_mode(gtk::SelectionMode::None);
    let mut lines = vec![];
    for line in &plan.lines {
        // In a narrow window a line goes on below itself.
        let row = wrap_box(8, 8);
        row.set_margin_top(8);
        row.set_margin_bottom(8);
        row.set_margin_start(10);
        row.set_margin_end(10);
        let include = gtk::CheckButton::new();
        include.set_widget_name("sy-line-include");
        include.set_tooltip_text(Some("Start this one"));
        include.update_property(&[gtk::accessible::Property::Label("Start this one")]);
        let words = gtk::Box::new(gtk::Orientation::Vertical, 2);
        words.set_size_request(220, -1);
        let number = crate::item_view::item_number(&line.item).unwrap_or_default();
        let what = label(format!("{number} {}", cut(&line.item.title, 300)).trim());
        what.set_ellipsize(gtk::pango::EllipsizeMode::End);
        what.set_max_width_chars(24);
        what.set_tooltip_text(Some(&cut(&line.item.title, 300)));
        let note_line = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        let note = dim_label("");
        note.set_widget_name("sy-line-note");
        note.add_css_class("caption");
        note.set_wrap(true);
        note.set_lines(2);
        note.set_ellipsize(gtk::pango::EllipsizeMode::End);
        note.set_max_width_chars(28);
        let retry = gtk::Button::with_label("Try again");
        retry.set_widget_name("sy-line-retry");
        retry.add_css_class("flat");
        retry.set_valign(gtk::Align::Center);
        note_line.append(&note);
        note_line.append(&retry);
        words.append(&what);
        words.append(&note_line);
        let repo = dropdown("sy-line-repo", 150);
        let agent = dropdown("sy-line-agent", 120);
        agent.set_model(Some(&string_list(&kind_names(&choices))));
        let host = dropdown("sy-line-host", 120);
        let branch = gtk::Entry::new();
        branch.set_widget_name("sy-line-branch");
        branch.set_width_chars(22);
        branch.set_valign(gtk::Align::Center);
        branch.add_css_class("monospace");
        branch.update_property(&[gtk::accessible::Property::Label("Branch")]);
        for w in [
            include.upcast_ref::<gtk::Widget>(),
            words.upcast_ref(),
            repo.upcast_ref(),
            agent.upcast_ref(),
            host.upcast_ref(),
            branch.upcast_ref(),
        ] {
            row.append(w);
        }
        let holder = gtk::ListBoxRow::new();
        holder.set_activatable(false);
        holder.set_child(Some(&row));
        list.append(&holder);
        lines.push(LineWidgets {
            include,
            note,
            retry,
            repo,
            repos: RefCell::default(),
            agent,
            host,
            hosts: RefCell::default(),
            branch,
        });
    }
    let scroller = scrolled(&list);
    scroller.set_propagate_natural_height(true);
    content.append(&scroller);
    let foot = dim_label(
        "Each agent gets its ticket as a brief and, in a repository, a worktree of its own.",
    );
    foot.add_css_class("caption");
    foot.set_wrap(true);
    content.append(&foot);
    let notes = crate::kind_notes::label();
    content.append(&notes);
    let files = FilesPart::new(ctx);
    if let Some(files) = &files {
        content.append(&files.root);
    }
    let accounts = StartAccounts::new(ctx);
    if let Some(accounts) = &accounts {
        content.append(&accounts.root);
    }
    let hint = dim_label("");
    hint.set_widget_name("sy-start-hint");
    hint.add_css_class("caption");
    content.append(&hint);

    let dialog = adw::Dialog::new();
    dialog.set_title("Start agents");
    dialog.set_content_width(960);
    dialog.set_content_height(560);
    let toolbar = adw::ToolbarView::new();
    let header = adw::HeaderBar::new();
    header.set_show_start_title_buttons(false);
    header.set_show_end_title_buttons(false);
    let cancel = gtk::Button::with_label("Cancel");
    let start = gtk::Button::with_label("Start");
    start.set_widget_name("sy-start-all");
    start.add_css_class("suggested-action");
    header.set_title_widget(Some(&title));
    header.pack_start(&cancel);
    header.pack_end(&start);
    toolbar.add_top_bar(&header);
    toolbar.set_content(Some(&content));
    dialog.set_child(Some(&toolbar));

    let sheet = Rc::new(Sheet {
        ctx: ctx.clone(),
        plan: RefCell::new(plan),
        templates,
        state,
        title,
        blanks,
        blank_names: RefCell::default(),
        place,
        folder,
        lines,
        hint,
        choices,
        notes,
        files,
        accounts,
        start,
        cancel,
        filling: Cell::new(false),
        started: Rc::new(started),
    });
    sheet.wire(&template);
    if let Some(files) = &sheet.files {
        files.accept_on(&dialog);
        files.start_without(&sheet.start);
        let weak = Rc::downgrade(files);
        dialog.connect_closed(move |_| {
            if let Some(files) = weak.upgrade() {
                files.closed();
            }
        });
    }
    let d = dialog.downgrade();
    sheet.cancel.connect_clicked(move |_| {
        if let Some(d) = d.upgrade() {
            d.close();
        }
    });
    // The sheet lives as long as its dialog; what answers later finds nothing.
    let kept = RefCell::new(Some(sheet.clone()));
    dialog.connect_closed(move |_| drop(kept.take()));
    // An agent can fail after its start was answered.
    let weak = Rc::downgrade(&sheet);
    gtk::glib::timeout_add_local(FOLLOW, move || {
        let Some(sheet) = weak.upgrade() else {
            return gtk::glib::ControlFlow::Break;
        };
        let sessions = sheet.sessions();
        let changed = sheet.plan.borrow_mut().follow(&sessions);
        if changed {
            sheet.sync();
        }
        gtk::glib::ControlFlow::Continue
    });
    sheet.sync();
    sheet.ask();
    dialog.present(Some(parent));
    dialog
}

impl Sheet {
    /// Runs a change of the plan made by the owner's hand, then draws it.
    fn owner(self: &Rc<Self>, change: impl FnOnce(&mut Plan)) {
        if self.filling.get() {
            return;
        }
        change(&mut self.plan.borrow_mut());
        self.sync();
    }

    fn wire(self: &Rc<Self>, template: &gtk::DropDown) {
        let weak = Rc::downgrade(self);
        template.connect_selected_notify(move |d| {
            let Some(sheet) = weak.upgrade() else {
                return;
            };
            let at = d.selected() as usize;
            let chosen = at.checked_sub(1).and_then(|at| sheet.templates.get(at));
            sheet.owner(|plan| plan.choose_template(chosen.cloned()));
            sheet.ask();
        });
        let weak = Rc::downgrade(self);
        self.place.connect_selected_notify(move |d| {
            let Some(sheet) = weak.upgrade() else {
                return;
            };
            let place = match d.selected() {
                1 => WorkspaceChoice::ExistingFolder,
                2 => WorkspaceChoice::EmptyScratch,
                _ => WorkspaceChoice::RepoWorktree,
            };
            sheet.owner(|plan| plan.place = place);
            // Repositories are asked for only for worktrees.
            sheet.ask();
        });
        let weak = Rc::downgrade(self);
        self.folder.connect_changed(move |entry| {
            if let Some(sheet) = weak.upgrade() {
                let text = entry.text().to_string();
                sheet.owner(|plan| plan.set_folder(text));
            }
        });
        for (at, line) in self.lines.iter().enumerate() {
            let weak = Rc::downgrade(self);
            line.include.connect_toggled(move |c| {
                if let Some(sheet) = weak.upgrade() {
                    let out = !c.is_active();
                    sheet.owner(|plan| plan.lines[at].left_out = out);
                    sheet.ask();
                }
            });
            let weak = Rc::downgrade(self);
            line.repo.connect_selected_notify(move |d| {
                let Some(sheet) = weak.upgrade().filter(|s| !s.filling.get()) else {
                    return;
                };
                let path = sheet.lines[at]
                    .repos
                    .borrow()
                    .get(d.selected() as usize)
                    .cloned();
                match path.as_deref() {
                    Some(OTHER) => sheet.other_repo(at, d),
                    Some(path) if !path.is_empty() => {
                        let path = path.to_string();
                        sheet.owner(|plan| plan.lines[at].choices.repo = Some(path));
                    }
                    _ => {}
                }
            });
            let weak = Rc::downgrade(self);
            line.agent.connect_selected_notify(move |d| {
                if let Some(sheet) = weak.upgrade() {
                    let kind = chosen(&sheet.choices, d.selected());
                    sheet.owner(|plan| plan.lines[at].choices.agent = Some(kind));
                }
            });
            let weak = Rc::downgrade(self);
            line.host.connect_selected_notify(move |d| {
                let Some(sheet) = weak.upgrade().filter(|s| !s.filling.get()) else {
                    return;
                };
                let host = sheet.lines[at]
                    .hosts
                    .borrow()
                    .get(d.selected() as usize)
                    .cloned();
                sheet.owner(|plan| plan.lines[at].choices.host = host);
            });
            let weak = Rc::downgrade(self);
            line.branch.connect_changed(move |entry| {
                if let Some(sheet) = weak.upgrade() {
                    let text = entry.text().to_string();
                    sheet.owner(|plan| plan.lines[at].choices.branch = Some(text));
                }
            });
            let weak = Rc::downgrade(self);
            line.retry.connect_clicked(move |_| {
                if let Some(sheet) = weak.upgrade() {
                    let id = sheet.plan.borrow().lines[at].item.id.clone();
                    sheet.go(Some(id));
                }
            });
        }
        let weak = Rc::downgrade(self);
        self.start.connect_clicked(move |_| {
            if let Some(sheet) = weak.upgrade() {
                sheet.go(None);
            }
        });
    }

    fn other_repo(self: &Rc<Self>, at: usize, d: &gtk::DropDown) {
        // The list goes back to what is used until a folder was chosen.
        self.sync();
        let dialog = gtk::FileDialog::new();
        dialog.set_title("Choose a git repository");
        let window = d.root().and_then(|r| r.downcast::<gtk::Window>().ok());
        let weak = Rc::downgrade(self);
        dialog.select_folder(
            window.as_ref(),
            gtk::gio::Cancellable::NONE,
            move |result| {
                let path = result.ok().and_then(|f| f.path());
                if let (Some(sheet), Some(path)) = (weak.upgrade(), path) {
                    let path = path.to_string_lossy().into_owned();
                    sheet.owner(|plan| plan.lines[at].choices.repo = Some(path));
                }
            },
        );
    }

    /// Asks Core for repositories, at most two at a time.
    fn ask(self: &Rc<Self>) {
        let asks = self.plan.borrow_mut().next_asks();
        for id in asks {
            let controller = self.ctx.controller.clone();
            let item = id.clone();
            let weak = Rc::downgrade(self);
            on_main(
                move |done| controller.suggest_workspace(Some(item), None, None, done),
                move |result: app_core::RpcResult<WorkspaceSuggestion>| {
                    if let Some(sheet) = weak.upgrade() {
                        let repo = result.ok().and_then(|s| s.primary).map(|p| p.path);
                        sheet.plan.borrow_mut().suggested(&id, repo);
                        sheet.sync();
                        sheet.ask();
                    }
                },
            );
        }
    }

    /// Sends the lines that are to be started, or one of them again. A line that failed first
    /// looks for an agent that appeared all the same.
    fn go(self: &Rc<Self>, only: Option<String>) {
        let again = self.plan.borrow().lines.iter().any(|l| {
            let wanted = only.as_ref().is_none_or(|id| &l.item.id == id);
            wanted && matches!(l.state, LineState::Failed(_))
        });
        if !again {
            let sessions: Vec<Session> = self.sessions();
            return self.send(only, &sessions);
        }
        self.start.set_sensitive(false);
        for line in &self.lines {
            line.retry.set_sensitive(false);
        }
        let controller = self.ctx.controller.clone();
        let weak = Rc::downgrade(self);
        on_main(
            move |done| controller.sessions_now(done),
            move |result: app_core::RpcResult<Vec<Session>>| {
                let Some(sheet) = weak.upgrade() else {
                    return;
                };
                for line in &sheet.lines {
                    line.retry.set_sensitive(true);
                }
                match result {
                    Ok(sessions) => {
                        let taken = sheet.plan.borrow_mut().settle(&sessions);
                        for (item, _) in taken {
                            (sheet.started)(&item);
                        }
                        sheet.send(only, &sessions);
                    }
                    Err(e) => {
                        sheet.sync();
                        sheet.hint.set_text(&e.user_message());
                        sheet.hint.set_visible(true);
                    }
                }
            },
        );
    }

    fn sessions(&self) -> Vec<Session> {
        let state = self.ctx.controller.snapshot();
        state.agents.values().cloned().collect()
    }

    fn send(self: &Rc<Self>, only: Option<String>, sessions: &[Session]) {
        let work: Vec<Work> = {
            let mut plan = self.plan.borrow_mut();
            match &only {
                Some(id) => plan.launch_one(id, sessions),
                None if plan.missing().is_none() => plan.launch(sessions),
                None => vec![],
            }
        };
        self.sync();
        for mut work in work {
            if let Some(files) = &self.files {
                work.request.attachments = files.take_paths();
                work.request.bundles = files.bundle_paths();
            }
            // The files stay until every start that names them has its answer.
            let files = self.files.clone();
            let controller = self.ctx.controller.clone();
            let (weak, item) = (Rc::downgrade(self), work.item.clone());
            let started = self.started.clone();
            let (ctx, kind) = (self.ctx.clone(), work.agent);
            on_main(
                move |done| controller.start_line(&work, done),
                move |result: app_core::RpcResult<Session>| {
                    if let Some(files) = &files {
                        files.sent(result.as_ref().err());
                    }
                    // Said also when the sheet was closed meanwhile.
                    if result.is_ok() {
                        crate::kind_notes::started(&ctx, kind);
                        started(&item);
                    }
                    if let Some(sheet) = weak.upgrade() {
                        sheet.plan.borrow_mut().answered(&item, result.as_ref());
                        sheet.sync();
                        let started = sheet.plan.borrow().lines.iter().all(|line| {
                            line.left_out || matches!(line.state, LineState::Started(_))
                        });
                        if let Some(files) = sheet.files.as_ref().filter(|_| started) {
                            files.done();
                        }
                    }
                },
            );
        }
    }

    fn build_blanks(self: &Rc<Self>, names: &[String]) {
        clear_box(&self.blanks);
        for name in names {
            let entry = gtk::Entry::new();
            entry.set_widget_name(&format!("sy-blank-{name}"));
            entry.set_placeholder_text(Some(&format!("{{{name}}}")));
            entry.update_property(&[gtk::accessible::Property::Label(name)]);
            let typed = self.plan.borrow().values.get(name).cloned();
            entry.set_text(&typed.unwrap_or_default());
            let (weak, name) = (Rc::downgrade(self), name.clone());
            entry.connect_changed(move |e| {
                if let Some(sheet) = weak.upgrade() {
                    let (name, text) = (name.clone(), e.text().to_string());
                    sheet.owner(|plan| {
                        plan.values.insert(name, text);
                    });
                }
            });
            self.blanks.append(&entry);
        }
    }

    /// The note about the kinds of the lines that would start, and whether the files, which go to
    /// every line, may hold pictures.
    fn follow_kinds(&self, plan: &Plan) {
        let kinds: Vec<Kind> = (0..plan.lines.len())
            .filter(|at| !plan.lines[*at].left_out)
            .map(|at| plan.view(at).agent)
            .collect();
        crate::kind_notes::show(&self.ctx, &self.notes, &kinds);
        let blind = kinds.iter().find(|k| !agent_kinds::takes_pictures(**k));
        let none = !kinds.iter().any(|k| agent_kinds::takes_pictures(*k));
        if let Some(files) = &self.files {
            let name = blind.map(|k| agent_kinds::name(*k));
            files.no_pictures_for(name.filter(|_| none));
            // One line that takes them keeps them; the others are said to get none.
            if let Some(name) = name.filter(|_| !none) {
                let said = self.notes.text();
                let words = agent_kinds::no_pictures(name);
                self.notes.set_text(format!("{said}\n{words}").trim());
                self.notes.set_visible(true);
            }
        }
    }

    fn sync(self: &Rc<Self>) {
        let plan = self.plan.borrow().clone();
        let names = plan.blanks();
        if *self.blank_names.borrow() != names {
            *self.blank_names.borrow_mut() = names.clone();
            self.build_blanks(&names);
        }
        self.filling.set(true);
        self.follow_kinds(&plan);
        self.folder.set_visible(plan.needs_folder());
        if self.folder.text() != plan.folder {
            self.folder.set_text(&plan.folder);
        }
        self.place.set_selected(match plan.place {
            WorkspaceChoice::RepoWorktree => 0,
            WorkspaceChoice::ExistingFolder => 1,
            WorkspaceChoice::EmptyScratch => 2,
        });
        let worktree = plan.place == WorkspaceChoice::RepoWorktree;
        let known: Vec<String> = self.state.repos.iter().map(|r| r.path.clone()).collect();
        for (at, widgets) in self.lines.iter().enumerate() {
            let line = &plan.lines[at];
            let view = plan.view(at);
            let mut repos = known.clone();
            if !repos.contains(&view.repo) {
                repos.insert(0, view.repo.clone());
            }
            repos.push(OTHER.to_string());
            let words = |path: &str| match path {
                "" => "Choose\u{2026}".to_string(),
                OTHER => OTHER.to_string(),
                path => folder_name(path),
            };
            choose(&widgets.repo, &widgets.repos, repos, words, &view.repo);
            widgets.repo.set_tooltip_text(Some(&view.repo));
            let mut hosts: Vec<String> = self.state.hosts.iter().map(|h| h.name.clone()).collect();
            if !hosts.iter().any(|h| h == LOCAL_HOST) {
                hosts.insert(0, LOCAL_HOST.to_string());
            }
            let missing = !hosts.contains(&view.host);
            if missing {
                hosts.push(view.host.clone());
            }
            let words = |host: &str| match missing && host == view.host {
                true => format!("{host} (not found)"),
                false => host.to_string(),
            };
            choose(&widgets.host, &widgets.hosts, hosts, words, &view.host);
            widgets
                .agent
                .set_selected(position(&self.choices, view.agent));
            if widgets.branch.text() != view.branch {
                widgets.branch.set_text(&view.branch);
            }
            widgets.include.set_active(!line.left_out);
            let fixed = matches!(line.state, LineState::Starting | LineState::Started(_))
                || line.retry.is_some();
            widgets.include.set_sensitive(!fixed);
            for w in [
                widgets.repo.upcast_ref::<gtk::Widget>(),
                widgets.agent.upcast_ref(),
                widgets.host.upcast_ref(),
                widgets.branch.upcast_ref(),
            ] {
                w.set_sensitive(!fixed && !line.left_out);
            }
            widgets.repo.set_visible(worktree);
            widgets.branch.set_visible(worktree);
            let (note, css) = match &line.state {
                LineState::Starting => ("Starting\u{2026}".to_string(), "accent"),
                LineState::Started(_) => ("Started".to_string(), "success"),
                LineState::Failed(reason) => (reason.clone(), "error"),
                LineState::Waiting => match &line.item.session_id {
                    Some(_) if line.left_out => ("Has an agent: left out.".to_string(), ""),
                    Some(_) => ("Has an agent already. Starting another.".to_string(), ""),
                    None => (String::new(), ""),
                },
            };
            widgets.note.set_text(&note);
            widgets
                .note
                .set_tooltip_text(Some(&note).filter(|n| !n.is_empty()).map(|n| n.as_str()));
            for class in ["accent", "success", "error"] {
                widgets.note.remove_css_class(class);
            }
            if !css.is_empty() {
                widgets.note.add_css_class(css);
            }
            widgets
                .retry
                .set_visible(matches!(line.state, LineState::Failed(_)));
        }
        if let Some(accounts) = &self.accounts {
            let mut places: Vec<(String, String)> = vec![];
            for (at, line) in plan.lines.iter().enumerate() {
                let view = plan.view(at);
                let repo = if worktree { view.repo } else { String::new() };
                let place = (repo, view.host);
                if !line.left_out && !places.contains(&place) {
                    places.push(place);
                }
            }
            accounts.set(places);
        }
        let count = plan.count();
        let done = plan.started_any()
            && plan
                .lines
                .iter()
                .all(|l| l.left_out || matches!(l.state, LineState::Started(_)));
        let agents = if count == 1 { "agent" } else { "agents" };
        self.title.set_text(&match done {
            true => "Agents started".to_string(),
            false => format!("Start {count} {agents}"),
        });
        self.start.set_label(&format!("Start {count} {agents}"));
        self.start.set_visible(!done);
        let missing = plan.missing();
        self.start.set_sensitive(missing.is_none() && count > 0);
        self.hint.set_text(missing.as_deref().unwrap_or(""));
        self.hint.set_visible(missing.is_some() && !done);
        self.cancel.set_label(match (done, plan.started_any()) {
            (true, _) => "Done",
            (false, true) => "Close",
            (false, false) => "Cancel",
        });
        self.filling.set(false);
    }
}
