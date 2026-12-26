//! The "Programs" group of Settings: which `claude` and `codex` this computer uses. The path is
//! the owner's to set; empty means Core finds it. What is in use comes from `agents.programs`,
//! which can take seconds, so the lines under the entries follow the state and never block.

use crate::util::*;
use adw::prelude::*;
use app_core::state::Programs;
use app_core::viewmodel::{agent_kind_label, program_line, ProgramLine};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use switchyard_proto::{AgentKind, Host, Settings};

const AGENTS: [AgentKind; 2] = [AgentKind::Claude, AgentKind::Codex];

struct ProgramRow {
    agent: AgentKind,
    entry: adw::EntryRow,
    line: adw::ActionRow,
    icon: gtk::Stack,
}

pub struct ProgramsGroup {
    pub group: adw::PreferencesGroup,
    rows: Vec<ProgramRow>,
}

fn title_for(agent: AgentKind, text: &str) -> String {
    if text.trim().is_empty() {
        format!("{}: found automatically", agent_kind_label(agent))
    } else {
        agent_kind_label(agent).to_string()
    }
}

/// `~/` as the home folder, for choosing where the dialog opens. The path itself is kept as typed.
fn expand_home(text: &str) -> PathBuf {
    match (text.strip_prefix("~/"), std::env::var_os("HOME")) {
        (Some(rest), Some(home)) => Path::new(&home).join(rest),
        _ => PathBuf::from(text),
    }
}

/// Where "Choose..." opens: the folder of the current path, else ~/.local/bin, which is hidden
/// from a normal browse but is where Claude Code installs itself.
fn dialog_folder(current: &str) -> Option<PathBuf> {
    let from_entry = expand_home(current.trim())
        .parent()
        .map(Path::to_path_buf)
        .filter(|p| !current.trim().is_empty() && p.is_dir());
    let home = std::env::var_os("HOME").map(PathBuf::from)?;
    from_entry
        .or_else(|| Some(home.join(".local/bin")).filter(|p| p.is_dir()))
        .or(Some(home))
}

fn choose_program(entry: &adw::EntryRow, title: &str) {
    let dialog = gtk::FileDialog::new();
    dialog.set_title(title);
    dialog.set_accept_label(Some("Use"));
    if let Some(folder) = dialog_folder(entry.text().as_str()) {
        dialog.set_initial_folder(Some(&gtk::gio::File::for_path(folder)));
    }
    let window = entry.root().and_then(|r| r.downcast::<gtk::Window>().ok());
    let entry = entry.clone();
    dialog.open(
        window.as_ref(),
        gtk::gio::Cancellable::NONE,
        move |result| {
            // `path()` is the file as chosen: a symlink stays a symlink, because the target of
            // ~/.local/bin/claude changes with every update.
            if let Some(path) = result.ok().and_then(|f| f.path()) {
                entry.set_text(&path.to_string_lossy());
            }
        },
    );
}

impl ProgramsGroup {
    pub fn new(settings: &Settings, programs: &Programs, hosts: &[Host]) -> Rc<ProgramsGroup> {
        let mut text =
            "Which claude and codex agents start. Leave a path empty to find it automatically."
                .to_string();
        if let Some(note) = app_core::otherhosts::only_this_computer(hosts) {
            text = format!("{text} {note}");
        }
        let group = group("Programs", &text);
        let rows = AGENTS
            .into_iter()
            .map(|agent| {
                let text = match agent {
                    AgentKind::Claude => &settings.claude_path,
                    AgentKind::Codex => &settings.codex_path,
                    AgentKind::Opencode => &settings.opencode_path,
                };
                let entry = entry_row(&title_for(agent, text), text);

                let choose = gtk::Button::with_label("Choose...");
                choose.set_valign(gtk::Align::Center);
                let clear = icon_button("edit-clear-symbolic", "Find it automatically");
                clear.set_sensitive(!text.is_empty());
                entry.add_suffix(&clear);
                entry.add_suffix(&choose);

                let title = format!("Choose {}", agent_kind_label(agent));
                let target = entry.clone();
                choose.connect_clicked(move |_| choose_program(&target, &title));
                let target = entry.clone();
                clear.connect_clicked(move |_| target.set_text(""));
                let clear_state = clear.clone();
                entry.connect_changed(move |e| {
                    let text = e.text();
                    e.set_title(&title_for(agent, text.as_str()));
                    clear_state.set_sensitive(!text.is_empty());
                });

                // Core's words go in as plain text: a path or message may contain "<" or "&".
                let line = adw::ActionRow::new();
                line.set_use_markup(false);
                line.set_title_selectable(true);
                line.set_activatable(false);
                let icon = gtk::Stack::new();
                let spinner = gtk::Spinner::new();
                spinner.set_spinning(true);
                icon.add_named(&spinner, Some("looking"));
                let warning = gtk::Image::from_icon_name("dialog-warning-symbolic");
                warning.add_css_class("warning");
                icon.add_named(&warning, Some("problem"));
                icon.add_named(
                    &gtk::Image::from_icon_name("emblem-ok-symbolic"),
                    Some("fine"),
                );
                line.add_prefix(&icon);

                group.add(&entry);
                group.add(&line);
                ProgramRow {
                    agent,
                    entry,
                    line,
                    icon,
                }
            })
            .collect();
        let this = Rc::new(ProgramsGroup { group, rows });
        this.refresh(programs);
        this
    }

    /// Follows the answer of Core. Typed text is never touched.
    pub fn refresh(&self, programs: &Programs) {
        for row in &self.rows {
            match program_line(programs, row.agent) {
                None => row.line.set_visible(false),
                Some(line) => {
                    row.line.set_visible(true);
                    let (page, text) = match line {
                        ProgramLine::Looking => ("looking", "Looking for it...".to_string()),
                        ProgramLine::Fine(text) => ("fine", text),
                        ProgramLine::Problem(text) => ("problem", text),
                    };
                    row.icon.set_visible_child_name(page);
                    row.line.set_title(&text);
                }
            }
        }
    }

    /// The paths as typed, for `settings.save`. Core checks them and says why one is refused.
    pub fn collect(&self, settings: &mut Settings) {
        for row in &self.rows {
            let text = row.entry.text().trim().to_string();
            match row.agent {
                AgentKind::Claude => settings.claude_path = text,
                AgentKind::Codex => settings.codex_path = text,
                AgentKind::Opencode => settings.opencode_path = text,
            }
        }
    }
}
