//! Sheets and confirmations: new agent, send to agent, finish, graduate, discard, link to ticket,
//! request plan changes and deny.

use crate::ctx::on_main;
use crate::ctx::{Ctx, Tab, UiCommand};
use crate::suggest_ui::SuggestUi;
use crate::util::*;
use adw::prelude::*;
use app_core::controller::RetryChoice;
use app_core::forms::*;
use app_core::markdown::graduate_destination;
use app_core::state::AppState;
use app_core::suggest::SuggestionField;
use app_core::viewmodel::*;
use serde_json::{json, Value};
use std::rc::Rc;
use switchyard_proto::*;

const AGENT_CHOICES: [AgentKind; 2] = [AgentKind::Claude, AgentKind::Codex];

fn agent_names() -> Vec<&'static str> {
    AGENT_CHOICES.iter().map(|a| agent_kind_label(*a)).collect()
}

fn policy_names(state: &AppState) -> Vec<String> {
    let mut names: Vec<String> = state.policies.iter().map(|p| p.name.clone()).collect();
    if names.is_empty() {
        names.push(state.settings.clone().unwrap_or_default().default_policy);
    }
    names
}

/// The switch "Remote control" under the agent's choices, or None for a Core that has no such setting. It
/// starts as that setting says. For Codex it is off and cannot be used, and says why; going back to Claude
/// Code brings back what was chosen.
/// The switch that opens every folder. The list of single folders says nothing more while it is on.
fn all_folders_row(suggest: &SuggestUi) -> adw::SwitchRow {
    let row = adw::SwitchRow::new();
    row.set_title(ALL_FOLDERS);
    row.set_subtitle(ALL_FOLDERS_NOTE);
    let also = suggest.also_group.clone();
    row.connect_active_notify(move |r| also.set_sensitive(!r.is_active()));
    row
}

fn remote_control_row(state: &AppState, agent: &adw::ComboRow) -> Option<adw::SwitchRow> {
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
        move || {
            let kind = AGENT_CHOICES[agent.selected() as usize % 2];
            row.set_subtitle(remote_control_note(kind));
            if kind == AgentKind::Claude {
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

/// Known repositories as a quick pick that fills the path entry.
fn repo_picker(state: &AppState, entry: &adw::EntryRow) -> Option<adw::ComboRow> {
    if state.repos.is_empty() {
        return None;
    }
    let paths: Vec<String> = state.repos.iter().map(|r| r.path.clone()).collect();
    let combo = combo_row("Known repositories", &refs(&paths), 0);
    let entry = entry.clone();
    combo.connect_selected_notify(move |c| {
        if let Some(path) = selected_string(c) {
            entry.set_text(&path);
        }
    });
    Some(combo)
}

pub fn new_agent(ctx: &Rc<Ctx>, parent: &impl IsA<gtk::Widget>) {
    let state = ctx.controller.snapshot();
    let settings = state.settings.clone().unwrap_or_default();
    let defaults = NewAgentForm::new(&settings);
    let policies = policy_names(&state);
    let hosts = host_names(&state);

    let content = pref_page_box();
    let prompt_group = group(
        "What should it do?",
        "Optional. Empty means the agent starts at a blank terminal.",
    );
    let (prompt, prompt_frame) = text_view(80);
    prompt_group.add(&prompt_frame);
    content.append(&prompt_group);
    // Under the box it belongs to: a group puts its rows above its other children.
    let plan_first = adw::SwitchRow::new();
    plan_first.set_title("Plan first");
    plan_first
        .set_subtitle("Ask for a plan and wait for approval. Skipped without a first prompt.");
    plan_first.set_active(defaults.plan_first);
    let plan_group = group("", "");
    plan_group.add(&plan_first);
    content.append(&plan_group);
    let basics = group(
        "",
        "A blank agent starts at a terminal with no ticket behind it.",
    );
    let name = entry_row("Name (default: Untitled agent)", "");
    basics.add(&name);
    let workspace = combo_row(
        "Workspace",
        &[
            "Repo and worktree",
            "Existing folder",
            "Empty scratch folder",
        ],
        0,
    );
    basics.add(&workspace);

    let repo = entry_row(
        "Repository path",
        state.repos.first().map(|r| r.path.as_str()).unwrap_or(""),
    );
    add_folder_button(&repo, parent);
    let picker = repo_picker(&state, &repo);
    let suggest = SuggestUi::new(ctx, parent, SuggestionField::for_typing(), &repo);
    let branch = entry_row("Branch (default: scratch/date-number)", "");
    let folder = entry_row("Folder", "");
    add_folder_button(&folder, parent);
    let warning = label("The agent edits this folder directly. There is no worktree to discard.");
    warning.set_wrap(true);
    warning.add_css_class("warning");
    let scratch_hint = dim_label(
        "A new folder under the scratch root, with git initialised so the Diff tab works.",
    );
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
    content.append(&suggest.also_group);

    let setup = group("Agent", "");
    let agent = combo_row(
        "Agent",
        &agent_names(),
        AGENT_CHOICES
            .iter()
            .position(|a| *a == defaults.agent)
            .unwrap_or(0) as u32,
    );
    let policy = combo_row("Policy", &refs(&policies), 0);
    select_by_string(&policy, &defaults.policy);
    let host = combo_row("Host", &refs(&hosts), 0);
    setup.add(&agent);
    setup.add(&policy);
    setup.add(&host);
    let all_folders = all_folders_row(&suggest);
    setup.add(&all_folders);
    let remote_control = remote_control_row(&state, &agent);
    // Next to the other switch, where it can be seen without scrolling.
    if let Some(row) = &remote_control {
        plan_group.add(row);
    }
    content.append(&setup);
    // What the sandbox cannot cover for the chosen agent and host, shown before Start. Hidden when empty.
    let gaps_note = Rc::new(KnownGapsNote::new());
    content.append(&gaps_note.root);
    watch_known_gaps(ctx, &gaps_note, &agent, &host, &hosts);
    suggest.set_agent_source(&agent);
    // Typing that pauses is sent for a suggestion; the owner's own choices always win.
    prompt.buffer().connect_changed({
        let (suggest, prompt) = (suggest.clone(), prompt.clone());
        move |_| suggest.text_changed(&text_of(&prompt))
    });
    workspace.connect_selected_notify({
        let suggest = suggest.clone();
        move |_| suggest.owner_chose_workspace()
    });
    host.connect_selected_notify({
        let (suggest, prompt, hosts) = (suggest.clone(), prompt.clone(), hosts.clone());
        move |h| {
            if let Some(name) = hosts.get(h.selected() as usize) {
                suggest.host_changed(name, Some(text_of(&prompt)));
            }
        }
    });

    let update_visibility = {
        let (workspace, repo, picker, branch, folder, warning, scratch_hint) = (
            workspace.clone(),
            repo.clone(),
            picker.clone(),
            branch.clone(),
            folder.clone(),
            warning.clone(),
            scratch_hint.clone(),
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
        }
    };
    update_visibility();
    workspace.connect_selected_notify(move |_| update_visibility());

    let dialog = form_dialog("New agent", "Start agent", &content, 520, 700);
    let ctx = ctx.clone();
    let dlg = dialog.dialog.clone();
    let primary = dialog.primary.clone();
    let error = dialog.error.clone();
    let form_state = (state.policies.clone(), state.hosts.clone());
    let _ = form_state;
    dialog.dialog.connect_closed({
        let suggest = suggest.clone();
        move |_| suggest.close()
    });
    primary.connect_clicked({
        let (policies, hosts, suggest) = (policies.clone(), hosts.clone(), suggest.clone());
        move |button| {
            let form = NewAgentForm {
                name: name.text().to_string(),
                workspace: match workspace.selected() {
                    1 => WorkspaceChoice::ExistingFolder,
                    2 => WorkspaceChoice::EmptyScratch,
                    _ => WorkspaceChoice::RepoWorktree,
                },
                repo_path: repo.text().to_string(),
                branch: branch.text().to_string(),
                base_branch: String::new(),
                folder_path: folder.text().to_string(),
                agent: AGENT_CHOICES[agent.selected() as usize % 2],
                policy: policies
                    .get(policy.selected() as usize)
                    .cloned()
                    .unwrap_or_default(),
                host: hosts
                    .get(host.selected() as usize)
                    .cloned()
                    .unwrap_or_else(|| LOCAL_HOST.into()),
                first_prompt: text_of(&prompt),
                plan_first: plan_first.is_active(),
                remote_control: remote_control.as_ref().map(|row| row.is_active()),
                // What is ticked on screen, not what a suggestion may still be about to say.
                extra_folders: suggest.chosen_folders(),
                all_folders: all_folders.is_active(),
            };
            let request = match form.to_request() {
                Ok(r) => r,
                Err(message) => {
                    error.set_text(&message);
                    error.set_visible(true);
                    return;
                }
            };
            error.set_visible(false);
            button.set_sensitive(false);
            let (dlg, error, button, ctx2) =
                (dlg.clone(), error.clone(), button.clone(), ctx.clone());
            ctx.call::<Session>(
                method::SESSIONS_CREATE,
                serde_json::to_value(&request).unwrap_or(Value::Null),
                move |result| {
                    button.set_sensitive(true);
                    match result {
                        Ok(session) => {
                            dlg.close();
                            ctx2.command(UiCommand::OpenAgent(session.id, Some(Tab::Terminal)));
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
}

pub fn send_to_agent(ctx: &Rc<Ctx>, parent: &impl IsA<gtk::Widget>, item_id: &str) {
    let state = ctx.controller.snapshot();
    let Some(item) = state.inbox.iter().find(|i| i.id == item_id).cloned() else {
        ctx.toast("That inbox item is gone.");
        return;
    };
    let settings = state.settings.clone().unwrap_or_default();
    let form0 = SendToAgentForm::new(&item, &settings, &state.repos);
    let policies = policy_names(&state);
    let hosts = host_names(&state);

    let content = pref_page_box();
    let target = group(
        "",
        &format!(
            "{} {}: {}",
            source_kind_label(item.source),
            item.external_id,
            item.title
        ),
    );
    let name = entry_row("Agent name", &form0.name);
    let repo = entry_row("Repository path", &form0.repo_path);
    add_folder_button(&repo, parent);
    let picker = repo_picker(&state, &repo);
    let suggest = SuggestUi::new(ctx, parent, SuggestionField::for_item(&item.id), &repo);
    let branch = entry_row("Branch (default: named from the item)", "");
    target.add(&name);
    target.add(&repo);
    if let Some(p) = &picker {
        target.add(p);
    }
    target.add(&branch);
    content.append(&target);
    content.append(&suggest.hint);
    content.append(&suggest.also_group);

    let setup = group("Agent", "");
    let agent = combo_row(
        "Agent",
        &agent_names(),
        AGENT_CHOICES
            .iter()
            .position(|a| *a == form0.agent)
            .unwrap_or(0) as u32,
    );
    let policy = combo_row("Policy", &refs(&policies), 0);
    select_by_string(&policy, &form0.policy);
    let host = combo_row("Host", &refs(&hosts), 0);
    setup.add(&agent);
    setup.add(&policy);
    setup.add(&host);
    let all_folders = all_folders_row(&suggest);
    setup.add(&all_folders);
    let remote_control = remote_control_row(&state, &agent);
    if let Some(row) = &remote_control {
        setup.add(row);
    }
    content.append(&setup);
    // What the sandbox cannot cover for the chosen agent and host, shown before Start. Hidden when empty.
    let gaps_note = Rc::new(KnownGapsNote::new());
    content.append(&gaps_note.root);
    watch_known_gaps(ctx, &gaps_note, &agent, &host, &hosts);
    suggest.set_agent_source(&agent);
    host.connect_selected_notify({
        let (suggest, hosts) = (suggest.clone(), hosts.clone());
        move |h| {
            if let Some(name) = hosts.get(h.selected() as usize) {
                suggest.host_changed(name, None);
            }
        }
    });

    let preview_group = group(
        "Brief preview",
        "Core writes the full brief into the worktree.",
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

    let dialog = form_dialog("Send to agent", "Send to agent", &content, 540, 720);
    let (dlg, error) = (dialog.dialog.clone(), dialog.error.clone());
    let ctx = ctx.clone();
    let source_item_id = item.id.clone();
    dialog.dialog.connect_closed({
        let suggest = suggest.clone();
        move |_| suggest.close()
    });
    // An inbox item is asked about at once; the field stays usable meanwhile.
    suggest.begin();
    dialog.primary.connect_clicked(move |button| {
        let form = SendToAgentForm {
            source_item_id: source_item_id.clone(),
            name: name.text().to_string(),
            repo_path: repo.text().to_string(),
            branch: branch.text().to_string(),
            agent: AGENT_CHOICES[agent.selected() as usize % 2],
            policy: policies
                .get(policy.selected() as usize)
                .cloned()
                .unwrap_or_default(),
            host: hosts
                .get(host.selected() as usize)
                .cloned()
                .unwrap_or_else(|| LOCAL_HOST.into()),
            remote_control: remote_control.as_ref().map(|row| row.is_active()),
            extra_folders: suggest.chosen_folders(),
            all_folders: all_folders.is_active(),
        };
        let request = match form.to_request() {
            Ok(r) => r,
            Err(message) => {
                error.set_text(&message);
                error.set_visible(true);
                return;
            }
        };
        error.set_visible(false);
        button.set_sensitive(false);
        let (dlg, error, button, ctx2) = (dlg.clone(), error.clone(), button.clone(), ctx.clone());
        ctx.call::<Session>(
            method::SESSIONS_CREATE,
            serde_json::to_value(&request).unwrap_or(Value::Null),
            move |result| {
                button.set_sensitive(true);
                match result {
                    Ok(session) => {
                        dlg.close();
                        ctx2.command(UiCommand::OpenAgent(session.id, Some(Tab::Terminal)));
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
        if has_source {
            "Summary and PR link, tagged as via Switchyard"
        } else {
            "Link a ticket first to enable this"
        },
        defaults.comment_back,
        has_source,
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
            "The scratch folder moves to a new repository on {}, keeps its history and gets an import commit. The destination is a path on that computer; ~ is fine. Adding a remote or pushing are separate steps under the agent's policy.",
            agent.host
        )
    } else {
        "The scratch folder moves to a new local repository, keeps its history and gets an import commit. Adding a remote or pushing are separate steps under the agent's policy.".to_string()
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
                        ctx2.command(match next_after_removal(&before, &open, &result.removed) {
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
        .map(|i| {
            format!(
                "{} {}: {}",
                source_kind_label(i.source),
                i.external_id,
                i.title
            )
        })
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

pub fn request_changes(ctx: &Rc<Ctx>, parent: &impl IsA<gtk::Widget>, agent_id: &str) {
    let dialog = alert(
        "Request changes to the plan",
        "Your note goes to the agent, which revises the plan.",
        "Send",
        false,
    );
    let (view, frame) = text_view(90);
    dialog.set_extra_child(Some(&frame));
    let (ctx, id) = (ctx.clone(), agent_id.to_string());
    dialog.choose(parent, gtk::gio::Cancellable::NONE, move |response| {
        if response != "confirm" {
            return;
        }
        let note = text_of(&view).trim().to_string();
        if note.is_empty() {
            ctx.toast("Write what should change first.");
            return;
        }
        let ctx2 = ctx.clone();
        ctx.call::<Session>(
            method::SESSIONS_REQUEST_PLAN_CHANGES,
            json!({"id": id, "note": note}),
            move |result| ctx2.handle(result, |_| ctx2.toast("Changes requested")),
        );
    });
}

pub fn deny(ctx: &Rc<Ctx>, parent: &impl IsA<gtk::Widget>, approval_id: &str) {
    let dialog = alert(
        "Deny this action?",
        "An optional note is sent back to the agent.",
        "Deny",
        true,
    );
    let note = gtk::Entry::new();
    note.set_placeholder_text(Some("Note for the agent (optional)"));
    note.set_activates_default(true);
    dialog.set_extra_child(Some(&note));
    let (ctx, id) = (ctx.clone(), approval_id.to_string());
    dialog.choose(parent, gtk::gio::Cancellable::NONE, move |response| {
        if response != "confirm" {
            return;
        }
        let text = note.text().trim().to_string();
        decide(
            &ctx,
            &id,
            ApprovalDecision::Deny,
            (!text.is_empty()).then_some(text),
        );
    });
}

/// Answers an approval from the app and reports a conflict if the terminal answered first.
pub fn decide(ctx: &Rc<Ctx>, approval_id: &str, decision: ApprovalDecision, note: Option<String>) {
    decide_opening(ctx, approval_id, decision, note, false);
}

/// Like `decide`; `open_folder` also opens the approval's folder for the rest of the session.
pub fn decide_opening(
    ctx: &Rc<Ctx>,
    approval_id: &str,
    decision: ApprovalDecision,
    note: Option<String>,
    open_folder: bool,
) {
    let controller = ctx.controller.clone();
    let id = approval_id.to_string();
    let ctx2 = ctx.clone();
    crate::ctx::on_main(
        move |done| {
            controller.decide_approval_opening(
                &id,
                decision,
                AnsweredFrom::App,
                note,
                open_folder,
                done,
            )
        },
        move |result: app_core::RpcResult<Approval>| match result {
            Ok(_) => {}
            Err(e) if e.is_conflict() => ctx2.toast("That was already answered in the terminal."),
            Err(e) => ctx2.report(&e),
        },
    );
}

/// Keeps `note` in step with the agent and host chosen in a dialog. Answers that arrive late for an
/// earlier choice are dropped.
fn watch_known_gaps(
    ctx: &Rc<Ctx>,
    note: &Rc<KnownGapsNote>,
    agent: &adw::ComboRow,
    host: &adw::ComboRow,
    hosts: &[String],
) {
    let generation = Rc::new(std::cell::Cell::new(0u64));
    let update: Rc<dyn Fn()> = {
        let (ctx, note, agent, host, hosts) = (
            ctx.clone(),
            note.clone(),
            agent.clone(),
            host.clone(),
            hosts.to_vec(),
        );
        Rc::new(move || {
            generation.set(generation.get() + 1);
            let wanted = generation.get();
            let chosen = AGENT_CHOICES[agent.selected() as usize % 2];
            let host_name = hosts
                .get(host.selected() as usize)
                .filter(|h| h.as_str() != LOCAL_HOST)
                .cloned();
            let (note, generation) = (note.clone(), generation.clone());
            ctx.known_gaps(chosen, host_name, move |gaps| {
                if generation.get() == wanted {
                    note.set(&gaps);
                }
            });
        })
    };
    let u = update.clone();
    agent.connect_selected_notify(move |_| u());
    let u = update.clone();
    host.connect_selected_notify(move |_| u());
    update();
}

/// The repository has project settings that run outside the agent's policy (hooks, MCP servers, other
/// risky settings), or files Core cannot show. They are listed in full and the owner chooses. Nothing
/// is the default, so Enter cannot allow them by accident. Unreviewable files cannot be trusted.
pub fn project_consent(ctx: &Rc<Ctx>, parent: &impl IsA<gtk::Widget>, agent: &Session) {
    let trustable = app_core::viewmodel::can_trust_project(agent);
    let (heading, body, lines) = if trustable {
        (
            "This repository runs code outside the policy",
            "These project settings run with your access to this computer, not inside the agent's sandbox. \
             Starting without the project's settings also ignores its CLAUDE.md, skills and .mcp.json.",
            agent.outside_policy.clone(),
        )
    } else {
        (
            "Some project files cannot be reviewed",
            "Switchyard cannot show these files, so they cannot be trusted. You can start the agent without \
             the project's settings (this also ignores its CLAUDE.md, skills and .mcp.json), or discard it.",
            agent
                .unreviewable_files
                .iter()
                .chain(agent.outside_policy.iter())
                .cloned()
                .collect(),
        )
    };
    let dialog = adw::AlertDialog::new(Some(heading), Some(body));
    let list = gtk::Label::new(Some(&lines.join("\n\n")));
    list.set_selectable(true);
    list.set_wrap(true);
    list.set_wrap_mode(gtk::pango::WrapMode::WordChar);
    list.set_xalign(0.0);
    list.add_css_class("sy-mono");
    list.set_margin_top(6);
    // No focus on the text: it would select everything and scroll past the first lines.
    list.set_focusable(false);
    // Long values are shown in full: the list scrolls instead of cutting them.
    let scroller = gtk::ScrolledWindow::new();
    scroller.set_child(Some(&list));
    scroller.set_hscrollbar_policy(gtk::PolicyType::Never);
    scroller.set_propagate_natural_height(true);
    scroller.set_max_content_height(260);
    scroller.set_min_content_width(460);
    dialog.set_extra_child(Some(&scroller));
    dialog.add_response("cancel", "Cancel");
    dialog.add_response("discard", "Discard");
    dialog.add_response("isolate", "Run without the project's settings");
    if trustable {
        dialog.add_response("allow", "Allow and start");
    }
    dialog.set_response_appearance("discard", adw::ResponseAppearance::Destructive);
    // No default response: a stray Enter must not allow the settings.
    dialog.set_default_response(None);
    dialog.set_close_response("cancel");
    let (ctx, id) = (ctx.clone(), agent.id.clone());
    dialog.choose(parent, gtk::gio::Cancellable::NONE, move |response| {
        let choice = match response.as_str() {
            "allow" => RetryChoice::Trust,
            "isolate" => RetryChoice::Isolate,
            "discard" => {
                let ctx2 = ctx.clone();
                ctx.call::<Value>(method::SESSIONS_DISCARD, json!({"id": id}), move |r| {
                    ctx2.handle(r, |_| ctx2.toast("Agent discarded"))
                });
                return;
            }
            _ => return,
        };
        let ctx2 = ctx.clone();
        on_main(
            |done| ctx.controller.retry_agent(&id, choice, done),
            move |r| ctx2.handle(r, |_| ctx2.toast("Starting the agent")),
        );
    });
}
