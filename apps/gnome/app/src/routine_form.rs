//! The form of a routine, for a new one and for "Edit". What is sent is in
//! `app_core::routines::Draft`.

use crate::ctx::{on_main, Ctx};
use crate::insight_ui::{column, text};
use crate::util::{clear_box, scrolled, wrap_box};
use adw::prelude::*;
use app_core::agent_kinds::{self, Kind};
use app_core::routines::Place;
use app_core::routines::*;
use app_core::state::AppState;
use app_core::viewmodel::agent_kind_label;
use app_core::RpcResult;
use chrono::Local;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use switchyard_proto::*;

const REMOTE: [Option<bool>; 3] = [None, Some(true), Some(false)];

struct Form {
    ctx: Rc<Ctx>,
    draft: RefCell<Draft>,
    saved: Vec<Server>,
    /// The saved connections are read; without that a chosen one is not said to be deleted.
    known: bool,
    offers_connections: bool,
    remote_known: bool,
    default_agent: Kind,
    drawing: Cell<bool>,
    saving: Cell<bool>,
    dialog: adw::Dialog,
    weekly: gtk::Box,
    days: gtk::Box,
    times: gtk::Box,
    once: gtk::Box,
    repo: gtk::Box,
    base: gtk::Box,
    folder: gtk::Box,
    own: gtk::Label,
    connections: gtk::Box,
    remote: gtk::Box,
    problem: gtk::Label,
    refusal: gtk::Label,
    save: gtk::Button,
}

fn named(name: &str) -> String {
    format!("sy-routine-form-{name}")
}

fn block(title: &str, control: &impl IsA<gtk::Widget>) -> gtk::Box {
    let root = column(4, []);
    root.append(&text(title, "caption-heading"));
    root.append(control);
    root
}

fn entry(name: &str, label: &str, value: &str) -> gtk::Entry {
    let entry = gtk::Entry::new();
    entry.set_widget_name(&named(name));
    entry.set_width_chars(1);
    entry.set_hexpand(true);
    entry.set_text(value);
    entry.update_property(&[gtk::accessible::Property::Label(label)]);
    entry
}

fn dropdown(name: &str, label: &str, words: &[String], at: usize) -> gtk::DropDown {
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    let dropdown = gtk::DropDown::from_strings(&words);
    dropdown.set_widget_name(&named(name));
    dropdown.set_selected(at as u32);
    dropdown.update_property(&[gtk::accessible::Property::Label(label)]);
    dropdown
}

/// A button that asks for a folder and puts it into `into`.
fn choose(name: &str, label: &str, title: &'static str, into: &gtk::Entry) -> gtk::Button {
    let button = gtk::Button::with_label("Choose\u{2026}");
    button.set_widget_name(&named(name));
    button.update_property(&[gtk::accessible::Property::Label(label)]);
    let into = into.clone();
    button.connect_clicked(move |button| {
        let dialog = gtk::FileDialog::new();
        dialog.set_title(title);
        let window = button.root().and_downcast::<gtk::Window>();
        let into = into.clone();
        dialog.select_folder(
            window.as_ref(),
            gtk::gio::Cancellable::NONE,
            move |folder| {
                if let Some(path) = folder.ok().and_then(|f| f.path()) {
                    into.set_text(&path.to_string_lossy());
                }
            },
        );
    });
    button
}

pub fn present(
    ctx: &Rc<Ctx>,
    parent: &impl IsA<gtk::Widget>,
    state: &AppState,
    draft: Draft,
) -> adw::Dialog {
    let content = column(12, []);
    content.set_margin_top(12);
    content.set_margin_bottom(12);
    content.set_margin_start(12);
    content.set_margin_end(12);

    let name = entry("name", "Name", &draft.name);
    content.append(&block("Name", &name));
    let prompt = gtk::TextView::new();
    prompt.set_widget_name(&named("prompt"));
    prompt.set_wrap_mode(gtk::WrapMode::WordChar);
    prompt.set_accepts_tab(false);
    prompt.buffer().set_text(&draft.prompt);
    prompt.update_property(&[gtk::accessible::Property::Label("Prompt")]);
    let framed = scrolled(&prompt);
    framed.set_min_content_height(80);
    framed.add_css_class("card");
    content.append(&block("Prompt", &framed));

    let kind = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    kind.add_css_class("linked");
    let repeats = gtk::ToggleButton::with_label("Weekly");
    repeats.set_widget_name(&named("weekly"));
    let single = gtk::ToggleButton::with_label("Once");
    single.set_widget_name(&named("once"));
    single.set_group(Some(&repeats));
    repeats.set_active(draft.repeats);
    single.set_active(!draft.repeats);
    kind.append(&repeats);
    kind.append(&single);
    content.append(&block("Schedule", &kind));

    let weekly = column(8, []);
    let days = wrap_box(4, 4);
    days.update_property(&[gtk::accessible::Property::Label("Days")]);
    weekly.append(&days);
    let times = column(4, []);
    weekly.append(&times);
    let add_time = gtk::Button::with_label("Add a time");
    add_time.set_widget_name(&named("add-time"));
    add_time.set_halign(gtk::Align::Start);
    weekly.append(&add_time);
    content.append(&weekly);
    let date = entry("date", "Date", &draft.date);
    let at = entry("once-time", "Time", &draft.time);
    let once = wrap_box(8, 4);
    once.append(&block("Date", &date));
    once.append(&block("Time", &at));
    content.append(&once);

    let mut offered: Vec<Kind> = agent_kinds::offered(state);
    offered.retain(|k| *k != Kind::OPENCODE);
    let mut kinds: Vec<Option<Kind>> = std::iter::once(None)
        .chain(offered.into_iter().map(Some))
        .collect();
    if !kinds.contains(&draft.agent) {
        kinds.push(draft.agent);
    }
    let words: Vec<String> = kinds
        .iter()
        .map(|k| k.map_or("The default agent", agent_kind_label).into())
        .collect();
    let selected = kinds.iter().position(|k| *k == draft.agent).unwrap_or(0);
    let agent = dropdown("agent", "Agent", &words, selected);
    content.append(&block("Agent", &agent));

    let words: Vec<String> = Place::ALL.iter().map(|p| p.1.into()).collect();
    let selected = Place::ALL.iter().position(|p| p.0 == draft.place);
    let place = dropdown("place", "Where it works", &words, selected.unwrap_or(0));
    content.append(&block("Where it works", &place));
    let repo_path = entry("repo", "Repo", &draft.repo_path);
    let repo_line = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    repo_line.append(&repo_path);
    if !state.repos.is_empty() {
        let paths: Vec<String> = state.repos.iter().map(|r| r.path.clone()).collect();
        let mut words = vec!["Known repositories".to_string()];
        words.extend(paths.iter().map(|p| shown(p)));
        let known = dropdown("known-repo", "Known repositories", &words, 0);
        // The drop-down names only what the field holds.
        let (chosen, all) = (known.clone(), paths.clone());
        repo_path.connect_changed(move |field| {
            let at = (chosen.selected() as usize).checked_sub(1);
            if at
                .and_then(|at| all.get(at))
                .is_some_and(|p| *p != field.text())
            {
                chosen.set_selected(0);
            }
        });
        let into = repo_path.clone();
        known.connect_selected_notify(move |known| {
            let at = (known.selected() as usize).checked_sub(1);
            if let Some(path) = at.and_then(|at| paths.get(at)) {
                into.set_text(path);
            }
        });
        repo_line.append(&known);
    }
    repo_line.append(&choose(
        "choose-repo",
        "Choose the repository",
        "Choose a git repository",
        &repo_path,
    ));
    let repo = block("Repo", &repo_line);
    content.append(&repo);
    let base_branch = entry("base", "Base branch", &draft.base_branch);
    base_branch.set_placeholder_text(Some("main"));
    let base = block("Base branch", &base_branch);
    content.append(&base);
    let path = entry("folder", "Folder", &draft.folder);
    let folder_line = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    folder_line.append(&path);
    folder_line.append(&choose(
        "choose-folder",
        "Choose the folder",
        "Choose the folder the agent works in",
        &path,
    ));
    let folder = block("Folder", &folder_line);
    content.append(&folder);
    let own = text(OWN_FOLDER, "sy-conn-quiet caption");
    content.append(&own);

    let mut hosts = vec![LOCAL_HOST.to_string()];
    hosts.extend(state.hosts.iter().map(|h| h.name.clone()));
    if !hosts.contains(&draft.host) {
        hosts.push(draft.host.clone());
    }
    let words: Vec<String> = hosts
        .iter()
        .map(|h| match h.as_str() {
            LOCAL_HOST => "This computer".into(),
            other => shown(other),
        })
        .collect();
    let selected = hosts.iter().position(|h| *h == draft.host).unwrap_or(0);
    let host = dropdown("host", "Host", &words, selected);
    content.append(&block("Host", &host));

    let connections = column(4, []);
    content.append(&connections);

    let words: Vec<String> = ["As in Settings", "On", "Off"].map(String::from).into();
    let selected = REMOTE.iter().position(|r| *r == draft.remote_control);
    let choice = dropdown("remote", "Remote Control", &words, selected.unwrap_or(0));
    let remote = block("Remote Control", &choice);
    content.append(&remote);

    let protection = text(PROTECTION, "sy-conn-quiet caption");
    protection.set_widget_name(&named("protection"));
    content.append(&protection);

    let foot = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    foot.add_css_class("toolbar");
    let lines = column(2, []);
    lines.set_hexpand(true);
    let problem = text("", "sy-conn-quiet caption");
    problem.set_widget_name(&named("problem"));
    let refusal = text("", "sy-conn-problem");
    refusal.set_widget_name(&named("refusal"));
    refusal.set_visible(false);
    lines.append(&refusal);
    lines.append(&problem);
    foot.append(&lines);
    let cancel = gtk::Button::with_label("Cancel");
    cancel.set_widget_name(&named("cancel"));
    let save = gtk::Button::with_label("Save");
    save.set_widget_name(&named("save"));
    save.add_css_class("suggested-action");
    foot.append(&cancel);
    foot.append(&save);

    let dialog = adw::Dialog::new();
    dialog.set_widget_name("sy-routine-form");
    dialog.set_title(match draft.id {
        Some(_) => "Edit routine",
        None => "New routine",
    });
    dialog.set_content_width(560);
    dialog.set_content_height(720);
    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&adw::HeaderBar::new());
    toolbar.add_bottom_bar(&foot);
    toolbar.set_content(Some(&scrolled(&content)));
    dialog.set_child(Some(&toolbar));

    let saved = state.routines.saved.as_deref();
    let form = Rc::new(Form {
        ctx: ctx.clone(),
        draft: RefCell::new(draft),
        saved: saved.map(|s| s.servers.clone()).unwrap_or_default(),
        known: saved.is_some(),
        offers_connections: state.has(CAPABILITY_SAVED_SERVERS),
        remote_known: state.remote_control_known,
        default_agent: state.default_agent(),
        drawing: Cell::new(false),
        saving: Cell::new(false),
        dialog: dialog.clone(),
        weekly,
        days,
        times,
        once,
        repo,
        base,
        folder,
        own,
        connections,
        remote,
        problem,
        refusal,
        save,
    });

    // The widgets hold the form, which lives as long as they do.
    let f = form.clone();
    name.connect_changed(move |e| f.edit(|d| d.name = e.text().into()));
    let f = form.clone();
    prompt.buffer().connect_changed(move |b| {
        let text = b.text(&b.start_iter(), &b.end_iter(), false);
        f.edit(|d| d.prompt = text.into());
    });
    let f = form.clone();
    repeats.connect_toggled(move |b| f.edit(|d| d.repeats = b.is_active()));
    let f = form.clone();
    date.connect_changed(move |e| f.edit(|d| d.date = e.text().into()));
    let f = form.clone();
    at.connect_changed(move |e| f.edit(|d| d.time = e.text().into()));
    let f = form.clone();
    agent.connect_selected_notify(move |d| {
        if let Some(kind) = kinds.get(d.selected() as usize) {
            f.edit(|draft| draft.agent = *kind);
        }
    });
    let f = form.clone();
    place.connect_selected_notify(move |d| {
        if let Some((place, _)) = Place::ALL.get(d.selected() as usize) {
            f.edit(|draft| draft.place = *place);
        }
    });
    let f = form.clone();
    repo_path.connect_changed(move |e| f.edit(|d| d.repo_path = e.text().into()));
    let f = form.clone();
    base_branch.connect_changed(move |e| f.edit(|d| d.base_branch = e.text().into()));
    let f = form.clone();
    path.connect_changed(move |e| f.edit(|d| d.folder = e.text().into()));
    let f = form.clone();
    host.connect_selected_notify(move |d| {
        if let Some(host) = hosts.get(d.selected() as usize) {
            f.edit(|draft| draft.host = host.clone());
            f.draw_connections();
        }
    });
    let f = form.clone();
    choice.connect_selected_notify(move |d| {
        if let Some(remote) = REMOTE.get(d.selected() as usize) {
            f.edit(|draft| draft.remote_control = *remote);
        }
    });
    let f = form.clone();
    add_time.connect_clicked(move |_| {
        f.edit(|d| d.times.push("17:00".into()));
        f.draw_times();
    });
    let f = form.clone();
    form.save.connect_clicked(move |_| f.send());
    let closing = dialog.clone();
    cancel.connect_clicked(move |_| {
        closing.close();
    });

    form.draw_days();
    form.draw_times();
    form.draw_connections();
    form.draw();
    dialog.present(Some(parent));
    name.grab_focus();
    dialog
}

impl Form {
    fn edit(self: &Rc<Self>, change: impl FnOnce(&mut Draft)) {
        if self.drawing.get() {
            return;
        }
        change(&mut self.draft.borrow_mut());
        self.draw();
    }

    fn draw(&self) {
        let draft = self.draft.borrow();
        self.weekly.set_visible(draft.repeats);
        self.once.set_visible(!draft.repeats);
        self.repo.set_visible(draft.place == Place::Worktree);
        self.base.set_visible(draft.place == Place::Worktree);
        self.folder.set_visible(draft.place == Place::Folder);
        self.own.set_visible(draft.place == Place::Own);
        self.remote.set_visible(
            self.remote_known && draft.agent.unwrap_or(self.default_agent) == Kind::CLAUDE,
        );
        let problem = draft.problem(Local::now());
        self.problem.set_text(problem.unwrap_or_default());
        self.problem.set_visible(problem.is_some());
        self.save
            .set_sensitive(problem.is_none() && !self.saving.get());
    }

    fn draw_days(self: &Rc<Self>) {
        for (day, word) in WEEK {
            let toggle = gtk::ToggleButton::with_label(word);
            toggle.set_widget_name(&named(&format!("day-{}", word.to_lowercase())));
            toggle.set_active(self.draft.borrow().days.contains(&day));
            let form = self.clone();
            toggle.connect_toggled(move |toggle| {
                form.edit(|draft| {
                    draft.days.retain(|d| *d != day);
                    if toggle.is_active() {
                        draft.days.push(day);
                    }
                });
            });
            self.days.append(&toggle);
        }
    }

    fn draw_times(self: &Rc<Self>) {
        clear_box(&self.times);
        let times = self.draft.borrow().times.clone();
        for (at, time) in times.iter().enumerate() {
            let line = gtk::Box::new(gtk::Orientation::Horizontal, 6);
            let field = entry(&format!("time-{at}"), "Time", time);
            let form = self.clone();
            field.connect_changed(move |field| {
                form.edit(|draft| {
                    if let Some(time) = draft.times.get_mut(at) {
                        *time = field.text().into();
                    }
                });
            });
            line.append(&field);
            if times.len() > 1 {
                let remove = gtk::Button::with_label("Remove");
                remove.set_widget_name(&named(&format!("remove-time-{at}")));
                let words = format!("Remove the time {}", shown(time));
                remove.update_property(&[gtk::accessible::Property::Label(&words)]);
                let form = self.clone();
                remove.connect_clicked(move |_| {
                    form.edit(|draft| {
                        if at < draft.times.len() {
                            draft.times.remove(at);
                        }
                    });
                    // After this click: the button goes with its line.
                    let form = form.clone();
                    gtk::glib::idle_add_local_once(move || form.draw_times());
                });
                line.append(&remove);
            }
            self.times.append(&line);
        }
        self.draw();
    }

    fn draw_connections(self: &Rc<Self>) {
        // The rows are kept, so that the keyboard stays where it is.
        if self.connections.first_child().is_none() {
            self.build_connections();
        }
        let draft = self.draft.borrow().clone();
        let elsewhere = draft.host != LOCAL_HOST;
        self.drawing.set(true);
        let mut child = self.connections.first_child();
        while let Some(widget) = child {
            child = widget.next_sibling();
            let name = widget.widget_name();
            if name == named("only-here").as_str() {
                widget.set_visible(elsewhere);
            }
            if let Some(id) = name.strip_prefix(&named("connection-")) {
                let Some(check) = widget.downcast_ref::<gtk::CheckButton>() else {
                    continue;
                };
                let chosen = draft.connections.iter().any(|c| c == id);
                check.set_active(chosen);
                let needed = !draft.needed_by(id, &self.saved).is_empty();
                check.set_sensitive(!needed && (chosen || !elsewhere));
                let note = draft.note(id, &self.saved).unwrap_or_default();
                if let Some(label) = child.clone().and_downcast::<gtk::Label>() {
                    label.set_text(&note);
                    label.set_visible(!note.is_empty());
                }
            }
        }
        self.drawing.set(false);
    }

    fn build_connections(self: &Rc<Self>) {
        self.connections.set_visible(self.offers_connections);
        self.connections
            .append(&text("Connections", "caption-heading"));
        let chosen = self.draft.borrow().connections.clone();
        let mut offered: Vec<(String, String)> = self
            .saved
            .iter()
            .map(|s| (s.id.clone(), connection_label(s)))
            .collect();
        if self.known && offered.is_empty() && chosen.is_empty() {
            self.connections
                .append(&text(NONE_SAVED, "sy-conn-quiet caption"));
        }
        for id in chosen {
            if !offered.iter().any(|(of, _)| *of == id) {
                let words = match self.known {
                    true => "A deleted connection",
                    false => "A connection",
                };
                offered.push((id, words.into()));
            }
        }
        for (id, words) in offered {
            let check = gtk::CheckButton::with_label(&words);
            check.set_widget_name(&named(&format!("connection-{id}")));
            let form = self.clone();
            check.connect_toggled(move |_| {
                if form.drawing.get() {
                    return;
                }
                form.edit(|draft| draft.toggle(&id, &form.saved));
                form.draw_connections();
            });
            self.connections.append(&check);
            let note = text("", "sy-conn-quiet caption");
            note.set_widget_name("sy-routine-form-note");
            note.set_visible(false);
            self.connections.append(&note);
        }
        let only = text(ONLY_HERE, "sy-conn-quiet caption");
        only.set_widget_name(&named("only-here"));
        self.connections.append(&only);
        self.connections
            .append(&text(NEXT_RUN, "sy-conn-quiet caption"));
    }

    fn send(self: &Rc<Self>) {
        let draft = self.draft.borrow().clone();
        if self.saving.get() || draft.problem(Local::now()).is_some() {
            return self.draw();
        }
        self.saving.set(true);
        self.refusal.set_visible(false);
        self.draw();
        let (controller, routine) = (self.ctx.controller.clone(), draft.input());
        let form = self.clone();
        on_main(
            move |done| controller.save_routine(routine, done),
            move |result: RpcResult<()>| {
                form.saving.set(false);
                match result {
                    Ok(()) => {
                        form.dialog.close();
                    }
                    Err(e) => {
                        form.refusal.set_text(&shown(&e.to_string()));
                        form.refusal.set_visible(true);
                        form.draw();
                    }
                }
            },
        );
    }
}
