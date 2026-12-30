//! Sheets and confirmations: new agent, send to agent, finish, graduate, discard and link to ticket.

use crate::attach_ui::FilesPart;
use crate::ctx::on_main;
use crate::ctx::{Ctx, UiCommand};
use crate::kind_notes::{chosen, names, position};
use crate::suggest_ui::SuggestUi;
use crate::template_use::TemplatePart;
use crate::util::*;
use adw::prelude::*;
use app_core::agent_kinds::{self, Kind};
use app_core::api_types::Template;
use app_core::forms::shows_remote_control;
use app_core::forms::*;
use app_core::markdown::graduate_destination;
use app_core::state::AppState;
use app_core::suggest::SuggestionField;
use app_core::viewmodel::item_name;
use app_core::viewmodel::*;
use gtk::glib;
use serde_json::{json, Value};
use std::cell::RefCell;
use std::rc::Rc;
use switchyard_proto::*;

/// The switch "Remote control" under the agent's choices, or None for a Core that has no such setting. It
/// starts as that setting says. For Codex it is off and cannot be used, and says why; going back to Claude
/// Code brings back what was chosen.
fn remote_control_row(
    state: &AppState,
    agent: &adw::ComboRow,
    choices: &Rc<Vec<Kind>>,
) -> Option<adw::SwitchRow> {
    if !state.remote_control_known {
        return None;
    }
    let wanted = Rc::new(std::cell::Cell::new(
        state.settings.clone().unwrap_or_default().remote_control,
    ));
    let row = adw::SwitchRow::new();
    row.set_title(REMOTE_CONTROL);
    row.set_active(wanted.get());
    let update = {
        let (row, agent, wanted) = (row.clone(), agent.clone(), wanted.clone());
        let choices = choices.clone();
        move || {
            let kind = chosen(&choices, agent.selected());
            row.set_visible(shows_remote_control(kind));
            row.set_subtitle(remote_control_note(kind));
            if agent_kinds::can(kind, "remote_control") {
                row.set_sensitive(true);
                row.set_active(wanted.get());
            } else {
                // Not usable first, so that switching it off is not taken for the owner's choice.
                row.set_sensitive(false);
                row.set_active(false);
            }
        }
    };
    update();
    row.connect_active_notify({
        let wanted = wanted.clone();
        move |r| {
            if r.is_sensitive() {
                wanted.set(r.is_active());
            }
        }
    });
    agent.connect_selected_notify(move |_| update());
    Some(row)
}

fn host_names(state: &AppState) -> Vec<String> {
    let mut names: Vec<String> = state.hosts.iter().map(|h| h.name.clone()).collect();
    if !names.iter().any(|n| n == LOCAL_HOST) {
        names.insert(0, LOCAL_HOST.to_string());
    }
    names
}

fn refs(items: &[String]) -> Vec<&str> {
    items.iter().map(String::as_str).collect()
}

fn text_view(min_height: i32) -> (gtk::TextView, gtk::Frame) {
    let view = gtk::TextView::new();
    view.set_wrap_mode(gtk::WrapMode::WordChar);
    view.set_top_margin(8);
    view.set_bottom_margin(8);
    view.set_left_margin(10);
    view.set_right_margin(10);
    let scroller = gtk::ScrolledWindow::new();
    scroller.set_child(Some(&view));
    scroller.set_min_content_height(min_height);
    let frame = gtk::Frame::new(None);
    frame.set_child(Some(&scroller));
    (view, frame)
}

/// What follows the chosen kind besides remote control: the note under the form, and whether
/// the files of the form take pictures.
fn follow_kind(
    ctx: &Rc<Ctx>,
    agent: &adw::ComboRow,
    choices: &Rc<Vec<Kind>>,
    files: &Option<Rc<FilesPart>>,
) -> gtk::Label {
    let note = crate::kind_notes::label();
    let update = {
        let (ctx, note, choices) = (ctx.clone(), note.clone(), choices.clone());
        let files = files.clone();
        move |row: &adw::ComboRow| {
            let kind = chosen(&choices, row.selected());
            crate::kind_notes::show(&ctx, &note, &[kind]);
            if let Some(files) = &files {
                files.no_pictures_for(
                    (!agent_kinds::takes_pictures(kind)).then(|| agent_kinds::name(kind)),
                );
            }
        }
    };
    update(agent);
    agent.connect_selected_notify(update);
    note
}

/// Known repositories as a quick pick that fills the path entry.
pub(crate) fn repo_picker(state: &AppState, entry: &adw::EntryRow) -> Option<adw::ComboRow> {
    if state.repos.is_empty() {
        return None;
    }
    let paths: Vec<String> = state.repos.iter().map(|r| r.path.clone()).collect();
    let combo = combo_row("Known repositories", &refs(&paths), 0);
    combo.set_widget_name("sy-repo-picker");
    let entry = entry.clone();
    combo.connect_selected_notify(move |c| {
        if let Some(path) = selected_string(c) {
            entry.set_text(&path);
        }
    });
    Some(combo)
}

/// The places an agent can work in, in the order of `WorkspaceChoice`.
pub(crate) const WORK_IN: [&str; 3] = [
    "Repo and worktree",
    "Existing folder",
    "Empty scratch folder",
];
const FOLDER_WARNING: &str =
    "The agent edits this folder directly. There is no worktree to discard.";
const SCRATCH_HINT: &str =
    "A new folder under the scratch root, with git initialised so the Diff tab works.";
const BLANK_AGENT: &str = "A blank agent starts at a terminal with no ticket behind it.";

/// The words of a `combo_row` with these names, when the list has to change.
fn set_hosts(row: &adw::ComboRow, hosts: &RefCell<Vec<String>>, state: &AppState, host: &str) {
    let mut names = host_names(state);
    let missing = !names.iter().any(|n| n == host);
    if missing {
        names.push(host.to_string());
    }
    let shown: Vec<String> = names
        .iter()
        .map(|n| match missing && n == host {
            true => format!("{n} (not found)"),
            false => n.clone(),
        })
        .collect();
    let at = names.iter().position(|n| n == host).unwrap_or(0);
    let changed = *hosts.borrow() != names;
    if changed {
        *hosts.borrow_mut() = names;
        row.set_model(Some(&string_list(&refs(&shown))));
    }
    row.set_selected(at as u32);
}

/// The branch field follows what the template makes until the owner writes their own.
fn follow_branch(entry: &adw::EntryRow, auto: &RefCell<String>, next: Option<String>) {
    let next = next.unwrap_or_default();
    if entry.text() == auto.borrow().as_str() {
        entry.set_text(&next);
    }
    *auto.borrow_mut() = next;
}

/// Pictures and files for the new agent; none for a Core that cannot take them.
fn files_group(ctx: &Rc<Ctx>, content: &gtk::Box) -> Option<Rc<FilesPart>> {
    let files = FilesPart::new(ctx)?;
    let holder = group("Pictures and files", "");
    holder.add(&files.root);
    content.append(&holder);
    Some(files)
}

pub fn new_agent(
    ctx: &Rc<Ctx>,
    parent: &impl IsA<gtk::Widget>,
    task: &str,
    template: Option<&str>,
) -> adw::Dialog {
    new_agent_form(ctx, parent, task, template, None)
}

/// The form for a text that came from outside the window. One that the owner has not touched takes the
/// next such text, so callers cannot pile forms up.
pub fn new_agent_held(ctx: &Rc<Ctx>, parent: &impl IsA<gtk::Widget>, task: &str) -> adw::Dialog {
    if let Some(form) = HELD_FORM.take() {
        if let Some(dialog) = form.dialog.upgrade() {
            let field = find_text_view(dialog.upcast_ref());
            if let Some(field) = field.filter(|_| entered(dialog.upcast_ref()) == form.as_opened) {
                *form.given.borrow_mut() = task.to_string();
                field.buffer().set_text(task);
                keep_held(&dialog, form.given);
                return dialog;
            }
        }
    }
    let given = Rc::new(RefCell::new(task.to_string()));
    let dialog = new_agent_form(ctx, parent, task, None, Some(given.clone()));
    dialog.connect_closed(|closed| {
        if let Some(form) = HELD_FORM.take() {
            if form.dialog.upgrade().as_ref() != Some(closed) {
                HELD_FORM.set(Some(form));
            }
        }
    });
    keep_held(&dialog, given);
    dialog
}

struct HeldForm {
    dialog: glib::WeakRef<adw::Dialog>,
    given: Rc<RefCell<String>>,
    /// What the form held when the outside text was put in.
    as_opened: String,
}

thread_local! {
    /// The last form opened for an outside text.
    static HELD_FORM: std::cell::Cell<Option<HeldForm>> = const { std::cell::Cell::new(None) };
}

fn keep_held(dialog: &adw::Dialog, given: Rc<RefCell<String>>) {
    HELD_FORM.set(Some(HeldForm {
        dialog: dialog.downgrade(),
        given,
        as_opened: entered(dialog.upcast_ref()),
    }));
}

/// The first field of several lines: the prompt.
fn find_text_view(widget: &gtk::Widget) -> Option<gtk::TextView> {
    if let Some(view) = widget.downcast_ref::<gtk::TextView>() {
        return Some(view.clone());
    }
    let mut child = widget.first_child();
    while let Some(next) = child {
        if let Some(found) = find_text_view(&next) {
            return Some(found);
        }
        child = next.next_sibling();
    }
    None
}

/// Everything the owner can change in a form, as one string.
fn entered(widget: &gtk::Widget) -> String {
    let mut own = if let Some(field) = widget.downcast_ref::<gtk::Editable>() {
        format!("t{}\n", field.text())
    } else if let Some(view) = widget.downcast_ref::<gtk::TextView>() {
        format!("v{}\n", text_of(view))
    } else if let Some(row) = widget.downcast_ref::<adw::ComboRow>() {
        format!("c{}\n", row.selected())
    } else if let Some(drop) = widget.downcast_ref::<gtk::DropDown>() {
        format!("d{}\n", drop.selected())
    } else if let Some(row) = widget.downcast_ref::<adw::SwitchRow>() {
        format!("s{}\n", row.is_active())
    } else if let Some(toggle) = widget.downcast_ref::<gtk::ToggleButton>() {
        format!("b{}\n", toggle.is_active())
    } else if let Some(check) = widget.downcast_ref::<gtk::CheckButton>() {
        format!("k{}\n", check.is_active())
    } else if widget.is::<gtk::ListBoxRow>() {
        // An attached file adds a row.
        "r\n".to_string()
    } else if widget.widget_name() == "sy-start" {
        // Pressed: the agent is on its way.
        format!("p{}\n", widget.is_sensitive())
    } else {
        String::new()
    };
    let mut child = widget.first_child();
    while let Some(next) = child {
        own.push_str(&entered(&next));
        child = next.next_sibling();
    }
    own
}

fn blankless(text: &str) -> String {
    text.split_whitespace().collect()
}

fn new_agent_form(
    ctx: &Rc<Ctx>,
    parent: &impl IsA<gtk::Widget>,
    task: &str,
    template: Option<&str>,
    held: Option<Rc<RefCell<String>>>,
) -> adw::Dialog {
    let state = ctx.controller.snapshot();
    let settings = state.settings.clone().unwrap_or_default();
    let mut defaults = NewAgentForm::new(&settings);
    defaults.agent = state.default_agent();
    let choices = Rc::new(agent_kinds::offered(&state));
    // The tool with more left, when the owner asked for that.
    let suggested = app_core::limits::suggested(&state);
    if let Some(agent) = suggested {
        defaults.agent = agent.into();
    }
    let hosts = host_names(&state);

    let content = pref_page_box();
    let templates = TemplatePart::new(ctx, None);
    if let Some(part) = &templates {
        content.append(&part.cards);
        content.append(&part.filled);
    }
    let prompt_group = group(
        "What should it do?",
        "Optional. Empty means the agent starts at a blank terminal.",
    );
    let (prompt, prompt_frame) = text_view(80);
    prompt.buffer().set_text(task);
    prompt_group.add(&prompt_frame);
    content.append(&prompt_group);
    let files = files_group(ctx, &content);
    let basics = group("", BLANK_AGENT);
    let name = entry_row("Name (default: Untitled agent)", "");
    name.set_widget_name("sy-new-name");
    basics.add(&name);
    let workspace = combo_row("Workspace", &WORK_IN, 0);
    basics.add(&workspace);

    let repo = entry_row(
        "Repository path",
        state.repos.first().map(|r| r.path.as_str()).unwrap_or(""),
    );
    repo.set_widget_name("sy-new-repo");
    add_folder_button(&repo, parent);
    let picker = repo_picker(&state, &repo);
    let suggest = SuggestUi::new(ctx, SuggestionField::for_typing(), &repo);
    let branch = entry_row("Branch (default: scratch/date-number)", "");
    let folder = entry_row("Folder", "");
    folder.set_widget_name("sy-new-folder");
    add_folder_button(&folder, parent);
    let warning = label(FOLDER_WARNING);
    warning.set_wrap(true);
    warning.add_css_class("warning");
    let scratch_hint = dim_label(SCRATCH_HINT);
    scratch_hint.set_wrap(true);
    basics.add(&repo);
    if let Some(picker) = &picker {
        basics.add(picker);
    }
    basics.add(&branch);
    basics.add(&folder);
    content.append(&basics);
    content.append(&suggest.hint);
    content.append(&warning);
    content.append(&scratch_hint);

    let setup = group("Agent", "");
    let agent = combo_row(
        "Agent",
        &names(&choices),
        position(&choices, defaults.agent),
    );
    let host = combo_row("Host", &refs(&hosts), 0);
    host.set_widget_name("sy-new-host");
    let hosts = Rc::new(RefCell::new(hosts));
    setup.add(&agent);
    agent.set_widget_name("sy-new-agent-tool");
    if let Some(more) = suggested {
        // Said only while it is the one chosen.
        let words = format!("{} has more left", agent_kinds::name(more.into()));
        let choices = choices.clone();
        let say = move |row: &adw::ComboRow| {
            let is_more = chosen(&choices, row.selected()) == Kind::from(more);
            row.set_subtitle(if is_more { &words } else { "" });
        };
        say(&agent);
        agent.connect_selected_notify(say);
    }
    setup.add(&host);
    let remote_control = remote_control_row(&state, &agent, &choices);
    if let Some(row) = &remote_control {
        setup.add(row);
    }
    if let Some(preview) = crate::account_marks::preview(ctx, &repo, &host, hosts.clone()) {
        setup.add(&preview);
    }
    content.append(&setup);
    content.append(&follow_kind(ctx, &agent, &choices, &files));
    suggest.set_agent_source(&agent, &choices);
    // Typing that pauses is sent for a suggestion; the owner's own choices always win.
    // The words as they were given; any change of them ends this.
    // A blank added to the given text is not the owner's word to use it.
    let given = held;
    let held = Rc::new(std::cell::Cell::new(given.is_some()));
    prompt.buffer().connect_changed({
        let (suggest, prompt, held) = (suggest.clone(), prompt.clone(), held.clone());
        move |_| {
            let text = blankless(&text_of(&prompt));
            // Empty on the way to the next given text, too.
            let as_given = given
                .as_ref()
                .is_some_and(|g| text.is_empty() || text == blankless(&g.borrow()));
            if held.get() && as_given {
                return;
            }
            held.set(false);
            suggest.text_changed(&text_of(&prompt))
        }
    });
    workspace.connect_selected_notify({
        let suggest = suggest.clone();
        move |_| suggest.owner_chose_workspace()
    });
    host.connect_selected_notify({
        let (suggest, prompt, hosts) = (suggest.clone(), prompt.clone(), hosts.clone());
        move |h| {
            let name = hosts.borrow().get(h.selected() as usize).cloned();
            if let Some(name) = name {
                suggest.host_changed(&name, (!held.get()).then(|| text_of(&prompt)));
            }
        }
    });

    let update_visibility = {
        let (workspace, repo, picker, branch, folder, warning, scratch_hint, suggest) = (
            workspace.clone(),
            repo.clone(),
            picker.clone(),
            branch.clone(),
            folder.clone(),
            warning.clone(),
            scratch_hint.clone(),
            suggest.clone(),
        );
        move || {
            let kind = workspace.selected();
            repo.set_visible(kind == 0);
            if let Some(p) = &picker {
                p.set_visible(kind == 0);
            }
            branch.set_visible(kind == 0);
            folder.set_visible(kind == 1);
            warning.set_visible(kind == 1);
            scratch_hint.set_visible(kind == 2);
            // What is said of the repository goes with its row.
            suggest.show_for_place(kind == 0);
        }
    };
    update_visibility();
    workspace.connect_selected_notify(move |_| update_visibility());

    // What the chosen template sends besides what the fields show.
    let base_branch = Rc::new(RefCell::new(String::new()));
    let auto_branch = Rc::new(RefCell::new(String::new()));
    let save_as = gtk::Button::with_label("Save as template\u{2026}");
    save_as.set_widget_name("sy-save-as");
    save_as.set_halign(gtk::Align::Start);
    if crate::tickets::offered(&state) {
        content.append(&save_as);
    }

    let width = if templates.is_some() { 640 } else { 520 };
    let dialog = form_dialog("New agent", "Start agent", &content, width, 700);
    dialog.primary.set_widget_name("sy-start");
    // One agent for one press: nothing makes the button pressable while it is on its way.
    let starting = Rc::new(std::cell::Cell::new(false));
    if let Some(part) = &templates {
        part.connect_picked({
            let (name, workspace, repo, folder, agent, host, hosts) = (
                name.clone(),
                workspace.clone(),
                repo.clone(),
                folder.clone(),
                agent.clone(),
                host.clone(),
                hosts.clone(),
            );
            let (remote, base_branch, prompt_group, suggest, state, settings) = (
                remote_control.clone(),
                base_branch.clone(),
                prompt_group.clone(),
                suggest.clone(),
                state.clone(),
                settings.clone(),
            );
            let choices = choices.clone();
            let basics = basics.clone();
            move |template| {
                // It is about an agent with nothing behind it.
                basics.set_description(template.map_or(Some(BLANK_AGENT), |_| Some("")));
                prompt_group.set_visible(template.is_none());
                base_branch.borrow_mut().clear();
                let Some(t) = template else {
                    return;
                };
                *base_branch.borrow_mut() = t.base_branch.clone().unwrap_or_default();
                name.set_text(&t.name);
                // Only a template that says where to work is a choice of the owner's.
                let named = t.repo_path.as_deref().is_some_and(|p| !p.is_empty());
                if named || t.workspace != WorkspaceKind::Worktree {
                    suggest.owner_chose_workspace();
                }
                workspace.set_selected(match t.workspace {
                    WorkspaceKind::Worktree => 0,
                    WorkspaceKind::Folder => 1,
                    WorkspaceKind::Scratch => 2,
                });
                let path = t.repo_path.as_deref().unwrap_or("");
                match t.workspace {
                    WorkspaceKind::Worktree if !path.is_empty() => repo.set_text(path),
                    WorkspaceKind::Folder => folder.set_text(path),
                    _ => {}
                }
                let wanted = t.agent.or(suggested.map(Kind::from));
                let wanted = wanted.unwrap_or_else(|| state.default_agent());
                agent.set_selected(position(&choices, wanted));
                set_hosts(
                    &host,
                    &hosts,
                    &state,
                    t.host.as_deref().unwrap_or(LOCAL_HOST),
                );
                if let Some(row) = remote.as_ref().filter(|r| r.is_sensitive()) {
                    row.set_active(t.remote_control.unwrap_or(settings.remote_control));
                }
            }
        });
        part.connect_changed({
            let starting = starting.clone();
            let (weak, primary, branch, auto) = (
                Rc::downgrade(part),
                dialog.primary.clone(),
                branch.clone(),
                auto_branch.clone(),
            );
            move || {
                let Some(part) = weak.upgrade() else {
                    return;
                };
                follow_branch(&branch, &auto, part.fill().and_then(|f| f.branch()));
                primary.set_sensitive(part.is_complete() && !starting.get());
            }
        });
    }
    save_as.connect_clicked({
        let (ctx, parent) = (ctx.clone(), dialog.dialog.clone());
        let (templates, name, workspace, repo, branch, folder, agent, host, hosts) = (
            templates.clone(),
            name.clone(),
            workspace.clone(),
            repo.clone(),
            branch.clone(),
            folder.clone(),
            agent.clone(),
            host.clone(),
            hosts.clone(),
        );
        let (prompt, remote, base_branch, auto) = (
            prompt.clone(),
            remote_control.clone(),
            base_branch.clone(),
            auto_branch.clone(),
        );
        let choices = choices.clone();
        move |_| {
            let kind_chosen = chosen(&choices, agent.selected());
            let used = templates
                .as_ref()
                .and_then(|p| p.fill())
                .map(|f| f.template);
            let kind = match workspace.selected() {
                1 => WorkspaceKind::Folder,
                2 => WorkspaceKind::Scratch,
                _ => WorkspaceKind::Worktree,
            };
            let path = match kind {
                WorkspaceKind::Worktree => repo.text().to_string(),
                WorkspaceKind::Folder => folder.text().to_string(),
                WorkspaceKind::Scratch => String::new(),
            };
            let typed =
                Some(branch.text().to_string()).filter(|b| !b.is_empty() && *b != *auto.borrow());
            let template = Template {
                id: String::new(),
                name: match &used {
                    Some(_) => String::new(),
                    None => name.text().to_string(),
                },
                color: used.as_ref().map_or("grey".into(), |t| t.color.clone()),
                agent: Some(kind_chosen),
                host: hosts
                    .borrow()
                    .get(host.selected() as usize)
                    .cloned()
                    .filter(|h| h != LOCAL_HOST),
                workspace: kind,
                repo_path: Some(path).filter(|p| !p.is_empty()),
                base_branch: Some(base_branch.borrow().clone()).filter(|b| !b.is_empty()),
                branch_pattern: used
                    .as_ref()
                    .and_then(|t| t.branch_pattern.clone())
                    .or(typed),
                first_prompt: used
                    .as_ref()
                    .map_or_else(|| text_of(&prompt), |t| t.first_prompt.clone()),
                remote_control: remote
                    .as_ref()
                    .filter(|_| agent_kinds::can(kind_chosen, "remote_control"))
                    .map(|row| row.is_active()),
            };
            crate::tickets::save_dialog(&ctx, &parent, template);
        }
    });
    if let (Some(part), Some(id)) = (&templates, template) {
        part.choose(id);
    }
    let ctx = ctx.clone();
    let dlg = dialog.dialog.clone();
    let primary = dialog.primary.clone();
    let error = dialog.error.clone();
    if let Some(files) = &files {
        files.accept_on(&dialog.dialog);
        files.start_without(&dialog.primary);
        let weak = Rc::downgrade(files);
        dialog.dialog.connect_closed(move |_| {
            if let Some(files) = weak.upgrade() {
                files.closed();
            }
        });
    }
    dialog.dialog.connect_closed({
        let suggest = suggest.clone();
        move |_| suggest.close()
    });
    primary.connect_clicked({
        let hosts = hosts.clone();
        let (templates, base_branch) = (templates.clone(), base_branch.clone());
        let starting = starting.clone();
        let choices = choices.clone();
        move |button| {
            if starting.get() {
                return;
            }
            let fill = templates.as_ref().and_then(|p| p.fill());
            let form = NewAgentForm {
                name: name.text().to_string(),
                workspace: match workspace.selected() {
                    1 => WorkspaceChoice::ExistingFolder,
                    2 => WorkspaceChoice::EmptyScratch,
                    _ => WorkspaceChoice::RepoWorktree,
                },
                repo_path: repo.text().to_string(),
                branch: branch.text().to_string(),
                base_branch: base_branch.borrow().clone(),
                folder_path: folder.text().to_string(),
                agent: chosen(&choices, agent.selected()),
                host: hosts
                    .borrow()
                    .get(host.selected() as usize)
                    .cloned()
                    .unwrap_or_else(|| LOCAL_HOST.into()),
                first_prompt: fill.map_or_else(|| text_of(&prompt), |f| f.message()),
                remote_control: remote_control.as_ref().map(|row| row.is_active()),
            };
            let mut request = match form.to_request() {
                Ok(r) => r,
                Err(message) => {
                    error.set_text(&message);
                    error.set_visible(true);
                    return;
                }
            };
            error.set_visible(false);
            starting.set(true);
            button.set_sensitive(false);
            if let Some(files) = &files {
                request.attachments = files.take_paths();
                request.bundles = files.bundle_paths();
            }
            let files = files.clone();
            let (dlg, error, button, ctx2) =
                (dlg.clone(), error.clone(), button.clone(), ctx.clone());
            let (starting, templates) = (starting.clone(), templates.clone());
            let kind = form.agent;
            ctx.call::<Session>(
                method::SESSIONS_CREATE,
                agent_kinds::create_params(&request, kind),
                move |result| {
                    starting.set(false);
                    button.set_sensitive(templates.as_ref().is_none_or(|p| p.is_complete()));
                    if let Some(files) = &files {
                        files.sent(result.as_ref().err());
                        if result.is_ok() {
                            files.done();
                        }
                    }
                    match result {
                        Ok(session) => {
                            crate::kind_notes::started(&ctx2, kind);
                            dlg.close();
                            ctx2.command(UiCommand::OpenAgent(session.id, None));
                        }
                        Err(e) => {
                            error.set_text(&e.user_message());
                            error.set_visible(true);
                        }
                    }
                },
            );
        }
    });
    dialog.dialog.present(Some(parent));
    dialog.dialog
}

pub fn send_to_agent(
    ctx: &Rc<Ctx>,
    parent: &impl IsA<gtk::Widget>,
    item_id: &str,
) -> Option<adw::Dialog> {
    let state = ctx.controller.snapshot();
    let Some(item) = state.inbox.iter().find(|i| i.id == item_id).cloned() else {
        ctx.toast("That inbox item is gone.");
        return None;
    };
    let settings = state.settings.clone().unwrap_or_default();
    let mut form0 = SendToAgentForm::new(&item, &settings, &state.repos);
    form0.agent = state
        .repos
        .first()
        .map_or_else(|| state.default_agent(), |r| state.kind_defaults.of_repo(r));
    let choices = Rc::new(agent_kinds::offered(&state));
    let hosts = host_names(&state);

    let content = pref_page_box();
    let templates = TemplatePart::new(ctx, crate::tickets::shown_item(&state, item_id));
    if let Some(part) = &templates {
        content.append(&part.cards);
    }
    let what = format!("{}: {}", item_name(&item), item.title);
    // A group reads its description as markup.
    let target = group("", &gtk::glib::markup_escape_text(&what));
    let name = entry_row("Agent name", &form0.name);
    let place = combo_row("Work in", &WORK_IN, 0);
    place.set_widget_name("sy-send-place");
    let repo = entry_row("Repository path", &form0.repo_path);
    repo.set_widget_name("sy-send-repo");
    add_folder_button(&repo, parent);
    let picker = repo_picker(&state, &repo);
    let suggest = SuggestUi::new(ctx, SuggestionField::for_item(&item.id), &repo);
    let branch = entry_row("Branch (default: named from the item)", "");
    target.add(&name);
    target.add(&place);
    target.add(&repo);
    if let Some(p) = &picker {
        target.add(p);
    }
    target.add(&branch);
    let folder = entry_row("Folder", "");
    folder.set_widget_name("sy-new-folder");
    add_folder_button(&folder, parent);
    target.add(&folder);
    content.append(&target);
    content.append(&suggest.hint);
    let warning = label(FOLDER_WARNING);
    warning.set_wrap(true);
    warning.add_css_class("warning");
    let scratch_hint = dim_label(SCRATCH_HINT);
    scratch_hint.set_wrap(true);
    content.append(&warning);
    content.append(&scratch_hint);
    // Only the fields of the chosen place are shown; what was typed in the others stays.
    let show_place = {
        let (place, repo, picker, branch, folder, warning, scratch_hint, suggest) = (
            place.clone(),
            repo.clone(),
            picker.clone(),
            branch.clone(),
            folder.clone(),
            warning.clone(),
            scratch_hint.clone(),
            suggest.clone(),
        );
        move || {
            let kind = place.selected();
            repo.set_visible(kind == 0);
            if let Some(p) = &picker {
                p.set_visible(kind == 0);
            }
            branch.set_visible(kind == 0);
            folder.set_visible(kind == 1);
            warning.set_visible(kind == 1);
            scratch_hint.set_visible(kind == 2);
            // What is said of the repository goes with its row.
            suggest.show_for_place(kind == 0);
        }
    };
    show_place();
    // The kind of agent is the repository's only while a worktree of it is the place, unless the owner
    // picked one. A change of place does not end the suggestion of a repository.
    let kind_picked = Rc::new(std::cell::Cell::new(false));
    let kind_set_by_code = Rc::new(std::cell::Cell::new(false));
    let folder_from_template = Rc::new(RefCell::new(None::<String>));
    // A folder the owner typed or chose with the file dialog is theirs, even if it is the template's.
    let folder_by_code = Rc::new(std::cell::Cell::new(false));
    folder.connect_changed({
        let (from_template, by_code) = (folder_from_template.clone(), folder_by_code.clone());
        move |_| {
            if !by_code.get() {
                *from_template.borrow_mut() = None;
            }
        }
    });

    let setup = group("Agent", "");
    let agent = combo_row("Agent", &names(&choices), position(&choices, form0.agent));
    let host = combo_row("Host", &refs(&hosts), 0);
    let hosts = Rc::new(RefCell::new(hosts));
    setup.add(&agent);
    setup.add(&host);
    let remote_control = remote_control_row(&state, &agent, &choices);
    if let Some(row) = &remote_control {
        setup.add(row);
    }
    if let Some(preview) = crate::account_marks::preview_of(
        ctx,
        &[repo.clone(), folder.clone()],
        Some(&place),
        {
            let (place, repo, folder) = (place.downgrade(), repo.downgrade(), folder.downgrade());
            Rc::new(move || {
                let text = |row: Option<adw::EntryRow>| row.map(|r| r.text().to_string());
                match place.upgrade().map(|p| p.selected()) {
                    Some(0) => text(repo.upgrade()),
                    Some(1) => text(folder.upgrade()),
                    _ => None,
                }
                .unwrap_or_default()
            })
        },
        &host,
        hosts.clone(),
    ) {
        setup.add(&preview);
    }
    content.append(&setup);
    let files = files_group(ctx, &content);
    // Under the group of the agent, above the files.
    content.insert_child_after(&follow_kind(ctx, &agent, &choices, &files), Some(&setup));
    agent.connect_selected_notify({
        let (picked, by_code) = (kind_picked.clone(), kind_set_by_code.clone());
        move |_| {
            if !by_code.get() {
                picked.set(true);
            }
        }
    });
    place.connect_selected_notify({
        let (agent, choices, state) = (agent.clone(), choices.clone(), state.clone());
        let (picked, by_code, repo_kind) =
            (kind_picked.clone(), kind_set_by_code.clone(), form0.agent);
        move |place| {
            show_place();
            if !picked.get() {
                let kind = if place.selected() == 0 {
                    repo_kind
                } else {
                    state.default_agent()
                };
                by_code.set(true);
                agent.set_selected(position(&choices, kind));
                by_code.set(false);
            }
        }
    });
    suggest.set_agent_source(&agent, &choices);
    host.connect_selected_notify({
        let (suggest, hosts) = (suggest.clone(), hosts.clone());
        move |h| {
            let name = hosts.borrow().get(h.selected() as usize).cloned();
            if let Some(name) = name {
                suggest.host_changed(&name, None);
            }
        }
    });

    let preview_group = group(
        "Brief preview",
        "Core writes the full brief into the agent's folder.",
    );
    let preview = gtk::TextView::new();
    preview.set_editable(false);
    preview.set_cursor_visible(false);
    preview.set_wrap_mode(gtk::WrapMode::WordChar);
    preview.set_monospace(true);
    preview.set_left_margin(10);
    preview.set_right_margin(10);
    preview.set_top_margin(8);
    preview.set_bottom_margin(8);
    set_text(&preview, &brief_preview(&item));
    let scroller = gtk::ScrolledWindow::new();
    scroller.set_child(Some(&preview));
    scroller.set_min_content_height(140);
    let frame = gtk::Frame::new(None);
    frame.set_child(Some(&scroller));
    preview_group.add(&frame);
    content.append(&preview_group);
    let brief_note = dim_label("The ticket goes to the agent too, as its brief.");
    brief_note.add_css_class("caption");
    brief_note.set_visible(false);
    if let Some(part) = &templates {
        content.append(&part.filled);
        content.append(&brief_note);
    }

    let dialog = form_dialog("Send to agent", "Send to agent", &content, 540, 720);
    let (dlg, error) = (dialog.dialog.clone(), dialog.error.clone());
    let ctx = ctx.clone();
    let source_item_id = item.id.clone();
    if let Some(files) = &files {
        files.accept_on(&dialog.dialog);
        files.start_without(&dialog.primary);
        let weak = Rc::downgrade(files);
        dialog.dialog.connect_closed(move |_| {
            if let Some(files) = weak.upgrade() {
                files.closed();
            }
        });
    }
    dialog.dialog.connect_closed({
        let suggest = suggest.clone();
        move |_| suggest.close()
    });
    // An inbox item is asked about at once; the field stays usable meanwhile.
    suggest.begin();
    dialog.primary.set_widget_name("sy-start");
    let base_branch = Rc::new(RefCell::new(None::<String>));
    let auto_branch = Rc::new(RefCell::new(String::new()));
    // One agent for one press: nothing makes the button pressable while it is on its way.
    let starting = Rc::new(std::cell::Cell::new(false));
    if let Some(part) = &templates {
        part.connect_picked({
            let (place, repo, folder, agent, host, hosts) = (
                place.clone(),
                repo.clone(),
                folder.clone(),
                agent.clone(),
                host.clone(),
                hosts.clone(),
            );
            let (remote, base_branch, preview_group, brief_note, suggest) = (
                remote_control.clone(),
                base_branch.clone(),
                preview_group.clone(),
                brief_note.clone(),
                suggest.clone(),
            );
            let (state, settings, form0) = (state.clone(), settings.clone(), form0.clone());
            let choices = choices.clone();
            let folder_by_code = folder_by_code.clone();
            let (folder_from_template, kind_picked, kind_set_by_code) = (
                folder_from_template.clone(),
                kind_picked.clone(),
                kind_set_by_code.clone(),
            );
            move |template| {
                preview_group.set_visible(template.is_none());
                brief_note.set_visible(template.is_some());
                *base_branch.borrow_mut() = template.and_then(|t| t.base_branch.clone());
                // The folder of the earlier template goes with it; what the owner typed stays.
                let (text, from) = app_core::templates::folder_after_pick(
                    &folder.text(),
                    folder_from_template.borrow().as_deref(),
                    template,
                );
                if folder.text() != text {
                    folder_by_code.set(true);
                    folder.set_text(&text);
                    folder_by_code.set(false);
                }
                *folder_from_template.borrow_mut() = from;
                // "None" leaves the place as the owner has it.
                let Some(t) = template else {
                    return;
                };
                // Only a template that says where to work is a choice of the owner's.
                let named = t.repo_path.as_deref().is_some_and(|p| !p.is_empty());
                if named || t.workspace != WorkspaceKind::Worktree {
                    suggest.owner_chose_workspace();
                }
                place.set_selected(match t.workspace {
                    WorkspaceKind::Worktree => 0,
                    WorkspaceKind::Folder => 1,
                    WorkspaceKind::Scratch => 2,
                });
                let path = t.repo_path.as_deref().unwrap_or("");
                match t.workspace {
                    WorkspaceKind::Worktree if !path.is_empty() => repo.set_text(path),
                    _ => {}
                }
                let unused_repo = t.workspace != WorkspaceKind::Worktree;
                let fallback = if unused_repo {
                    state.default_agent()
                } else {
                    form0.agent
                };
                kind_set_by_code.set(true);
                agent.set_selected(position(&choices, t.agent.unwrap_or(fallback)));
                kind_set_by_code.set(false);
                kind_picked.set(t.agent.is_some());
                set_hosts(
                    &host,
                    &hosts,
                    &state,
                    t.host.as_deref().unwrap_or(LOCAL_HOST),
                );
                if let Some(row) = remote.as_ref().filter(|r| r.is_sensitive()) {
                    row.set_active(t.remote_control.unwrap_or(settings.remote_control));
                }
            }
        });
        part.connect_changed({
            let starting = starting.clone();
            let (weak, primary, branch, auto) = (
                Rc::downgrade(part),
                dialog.primary.clone(),
                branch.clone(),
                auto_branch.clone(),
            );
            move || {
                let Some(part) = weak.upgrade() else {
                    return;
                };
                follow_branch(&branch, &auto, part.fill().and_then(|f| f.branch()));
                primary.set_sensitive(part.is_complete() && !starting.get());
            }
        });
    }
    dialog.primary.connect_clicked(move |button| {
        if starting.get() {
            return;
        }
        let fill = templates.as_ref().and_then(|p| p.fill());
        let form = SendToAgentForm {
            source_item_id: source_item_id.clone(),
            name: name.text().to_string(),
            workspace: match place.selected() {
                1 => WorkspaceChoice::ExistingFolder,
                2 => WorkspaceChoice::EmptyScratch,
                _ => WorkspaceChoice::RepoWorktree,
            },
            repo_path: repo.text().to_string(),
            branch: branch.text().to_string(),
            base_branch: base_branch.borrow().clone().unwrap_or_default(),
            folder_path: folder.text().to_string(),
            agent: chosen(&choices, agent.selected()),
            host: hosts
                .borrow()
                .get(host.selected() as usize)
                .cloned()
                .unwrap_or_else(|| LOCAL_HOST.into()),
            remote_control: remote_control.as_ref().map(|row| row.is_active()),
        };
        let kind = form.agent;
        let mut request = match form.to_request() {
            Ok(mut r) => {
                if let Some(fill) = &fill {
                    r.first_prompt = Some(fill.message()).filter(|m| !m.trim().is_empty());
                }
                r
            }
            Err(message) => {
                error.set_text(&message);
                error.set_visible(true);
                return;
            }
        };
        error.set_visible(false);
        starting.set(true);
        button.set_sensitive(false);
        if let Some(files) = &files {
            request.attachments = files.take_paths();
            request.bundles = files.bundle_paths();
        }
        let files = files.clone();
        let (dlg, error, button, ctx2) = (dlg.clone(), error.clone(), button.clone(), ctx.clone());
        let (starting, templates) = (starting.clone(), templates.clone());
        ctx.call::<Session>(
            method::SESSIONS_CREATE,
            agent_kinds::create_params(&request, kind),
            move |result| {
                starting.set(false);
                button.set_sensitive(templates.as_ref().is_none_or(|p| p.is_complete()));
                if let Some(files) = &files {
                    files.sent(result.as_ref().err());
                    if result.is_ok() {
                        files.done();
                    }
                }
                match result {
                    Ok(session) => {
                        crate::kind_notes::started(&ctx2, kind);
                        dlg.close();
                        ctx2.command(UiCommand::OpenAgent(session.id, None));
                    }
                    Err(e) => {
                        error.set_text(&e.user_message());
                        error.set_visible(true);
                    }
                }
            },
        );
    });
    dialog.dialog.present(Some(parent));
    Some(dialog.dialog)
}

fn alert(heading: &str, body: &str, confirm: &str, destructive: bool) -> adw::AlertDialog {
    let dialog = adw::AlertDialog::new(Some(heading), Some(body));
    dialog.add_responses(&[("cancel", "Cancel"), ("confirm", confirm)]);
    dialog.set_response_appearance(
        "confirm",
        if destructive {
            adw::ResponseAppearance::Destructive
        } else {
            adw::ResponseAppearance::Suggested
        },
    );
    dialog.set_default_response(Some("confirm"));
    dialog.set_close_response("cancel");
    dialog
}

/// Finish an agent that has a repository behind it: pick the steps, defaults from settings.
pub fn finish(ctx: &Rc<Ctx>, parent: &impl IsA<gtk::Widget>, agent: &Session) {
    let state = ctx.controller.snapshot();
    let defaults = state.settings.clone().unwrap_or_default().finish_defaults;
    let dialog = alert(
        "Finish this agent?",
        "Choose what happens to the work. Each step is optional.",
        "Finish",
        false,
    );
    let list = gtk::ListBox::new();
    list.add_css_class("boxed-list");
    list.set_selection_mode(gtk::SelectionMode::None);
    let has_source = agent.source_item_id.is_some();
    // Yumdrake and AWS take no comments: their items are only read.
    let no_comments = state
        .inbox
        .iter()
        .find(|i| agent.source_item_id.as_ref() == Some(&i.id))
        .and_then(|i| match i.source {
            SourceKind::Yumdrake => Some("Yumdrake runs take no comments."),
            SourceKind::Aws => Some("AWS items take no comments."),
            _ => None,
        });
    let make = |title: &str, subtitle: &str, active: bool, enabled: bool| {
        let row = adw::SwitchRow::new();
        row.set_title(title);
        row.set_subtitle(subtitle);
        row.set_active(active && enabled);
        row.set_sensitive(enabled);
        list.append(&row);
        row
    };
    let pr = make(
        "Open a draft pull request",
        "Linked to the source item",
        defaults.open_draft_pr,
        true,
    );
    let comment = make(
        "Comment back on the source",
        if let Some(why) = no_comments {
            why
        } else if has_source {
            "Summary and PR link, tagged as via Switchyard"
        } else {
            "Link a ticket first to enable this"
        },
        defaults.comment_back,
        has_source && no_comments.is_none(),
    );
    let remove = make(
        "Remove the worktree",
        "After the work is pushed",
        defaults.remove_worktree,
        true,
    );
    let obsidian = make(
        "Export to Obsidian",
        "Plan, decisions and summary",
        defaults.export_to_obsidian,
        true,
    );
    dialog.set_extra_child(Some(&list));
    let (ctx, id, parent) = (
        ctx.clone(),
        agent.id.clone(),
        parent.clone().upcast::<gtk::Widget>(),
    );
    let parent2 = parent.clone();
    dialog.choose(&parent, gtk::gio::Cancellable::NONE, move |response| {
        if response != "confirm" {
            return;
        }
        let steps = FinishSteps {
            open_draft_pr: pr.is_active(),
            comment_back: comment.is_active(),
            remove_worktree: remove.is_active(),
            export_to_obsidian: obsidian.is_active(),
        };
        let ctx2 = ctx.clone();
        ctx.call::<app_core::api_types::FinishResult>(
            method::SESSIONS_FINISH,
            json!({"id": id, "steps": steps}),
            move |result| {
                let _ = &parent2;
                ctx2.handle(result, |r| {
                    if r.warnings.is_empty() {
                        ctx2.toast("Agent finished");
                    } else {
                        ctx2.toast(&format!(
                            "Agent finished with warnings: {}",
                            r.warnings.join("; ")
                        ));
                    }
                });
            },
        );
    });
}

pub fn graduate(ctx: &Rc<Ctx>, parent: &impl IsA<gtk::Widget>, agent: &Session) {
    let state = ctx.controller.snapshot();
    let root = state.settings.clone().unwrap_or_default().graduate_root;
    let remote = agent.host != switchyard_proto::LOCAL_HOST;
    let body = if remote {
        format!(
            "The scratch folder moves to a new repository on {}, keeps its history and gets an import commit. The destination is a path on that computer; ~ is fine. Adding a remote or pushing are separate steps.",
            agent.host
        )
    } else {
        "The scratch folder moves to a new local repository, keeps its history and gets an import commit. Adding a remote or pushing are separate steps.".to_string()
    };
    let dialog = alert("Graduate to repo", &body, "Graduate", false);
    let list = gtk::ListBox::new();
    list.add_css_class("boxed-list");
    list.set_selection_mode(gtk::SelectionMode::None);
    let suggested = if remote {
        // The graduate root is a folder on this computer: it means nothing there.
        graduate_destination("~", &agent.name)
    } else {
        graduate_destination(&root, &agent.name)
    };
    let destination = entry_row("Destination", &suggested);
    list.append(&destination);
    dialog.set_extra_child(Some(&list));
    let (ctx, id, parent) = (
        ctx.clone(),
        agent.id.clone(),
        parent.clone().upcast::<gtk::Widget>(),
    );
    dialog.choose(&parent, gtk::gio::Cancellable::NONE, move |response| {
        if response != "confirm" {
            return;
        }
        let destination = destination.text().trim().to_string();
        let ctx2 = ctx.clone();
        ctx.call::<Session>(
            method::SESSIONS_GRADUATE,
            json!({"id": id, "destination": (!destination.is_empty()).then_some(destination)}),
            move |result| {
                ctx2.handle(result, |s| {
                    ctx2.toast(&format!(
                        "Graduated to {}",
                        s.graduated_to.unwrap_or_default()
                    ))
                })
            },
        );
    });
}

pub fn discard(ctx: &Rc<Ctx>, parent: &impl IsA<gtk::Widget>, agent: &Session) {
    let dialog = alert(
        "Finish and discard?",
        &format!(
            "The agent ends and its scratch folder {} is deleted. This cannot be undone.",
            agent.path
        ),
        "Discard",
        true,
    );
    let (ctx, id) = (ctx.clone(), agent.id.clone());
    dialog.choose(parent, gtk::gio::Cancellable::NONE, move |response| {
        if response != "confirm" {
            return;
        }
        let ctx2 = ctx.clone();
        ctx.call::<Value>(method::SESSIONS_DISCARD, json!({"id": id}), move |result| {
            ctx2.handle(result, |_| ctx2.toast("Agent discarded"))
        });
    });
}

/// Asks once, then takes finished agents off the list. Nothing is deleted and nothing is stopped:
/// Core keeps what it may not remove and says why.
pub fn remove_agents(
    ctx: &Rc<Ctx>,
    parent: &impl IsA<gtk::Widget>,
    ids: Vec<String>,
    selected: Option<String>,
) {
    let state = ctx.controller.snapshot();
    let sessions: Vec<&Session> = ids
        .iter()
        .filter_map(|id| state.agents.get(id))
        .filter(|s| can_remove(&state, s))
        .collect();
    if sessions.is_empty() {
        return;
    }
    let prompt = removal_prompt(&sessions, &|s| std::path::Path::new(&s.path).exists());
    let ids: Vec<String> = sessions.iter().map(|s| s.id.clone()).collect();
    let names: std::collections::HashMap<String, String> = sessions
        .iter()
        .map(|s| (s.id.clone(), s.name.clone()))
        .collect();
    let dialog = alert(&prompt.title, &prompt.message, &prompt.button, false);
    let ctx = ctx.clone();
    dialog.choose(parent, gtk::gio::Cancellable::NONE, move |response| {
        if response != "confirm" {
            return;
        }
        let (ctx2, before, selected, names) =
            (ctx.clone(), state.clone(), selected.clone(), names.clone());
        let controller = ctx.controller.clone();
        let ids = ids.clone();
        on_main(
            move |done| controller.remove_agents(ids, done),
            move |result| match result {
                Err(e) if e.is_method_not_found() => {}
                Err(e) => ctx2.report(&e),
                Ok(result) => {
                    if let Some(open) = selected.filter(|id| result.removed.contains(id)) {
                        let grouping = ctx2.view.borrow().grouping();
                        let next = next_after_removal(&before, grouping, &open, &result.removed);
                        ctx2.command(match next {
                            Some(next) => UiCommand::OpenAgent(next, None),
                            None => UiCommand::OpenInbox,
                        });
                    }
                    if !result.kept.is_empty() {
                        let lines: Vec<String> = result
                            .kept
                            .iter()
                            .map(|k| {
                                let name = names.get(&k.id).unwrap_or(&k.id);
                                format!("\"{name}\": {}", k.reason)
                            })
                            .collect();
                        let head = if result.removed.is_empty() {
                            "Not removed.".to_string()
                        } else {
                            format!("{} removed; the rest stay.", result.removed.len())
                        };
                        ctx2.toast(&format!("{head} {}", lines.join(" ")));
                    }
                }
            },
        );
    });
}

/// Attach a ticket to a manual agent, which enables the comment-back step.
pub fn link_ticket(ctx: &Rc<Ctx>, parent: &impl IsA<gtk::Widget>, agent: &Session) {
    let state = ctx.controller.snapshot();
    let items: Vec<_> = state
        .inbox
        .iter()
        .filter(|i| !i.dismissed)
        .cloned()
        .collect();
    if items.is_empty() {
        ctx.toast("The inbox has no items to link yet.");
        return;
    }
    let names: Vec<String> = items
        .iter()
        .map(|i| format!("{}: {}", item_name(i), i.title))
        .collect();
    let dialog = alert(
        "Link to ticket",
        "Choose the inbox item this agent is working on.",
        "Link",
        false,
    );
    let drop = gtk::DropDown::from_strings(&refs(&names));
    drop.set_hexpand(true);
    dialog.set_extra_child(Some(&drop));
    let (ctx, id) = (ctx.clone(), agent.id.clone());
    dialog.choose(parent, gtk::gio::Cancellable::NONE, move |response| {
        if response != "confirm" {
            return;
        }
        let Some(item) = items.get(drop.selected() as usize) else {
            return;
        };
        let ctx2 = ctx.clone();
        ctx.call::<Session>(
            method::SESSIONS_LINK_SOURCE,
            json!({"id": id, "source_item_id": item.id}),
            move |result| ctx2.handle(result, |_| ctx2.toast("Ticket linked")),
        );
    });
}
