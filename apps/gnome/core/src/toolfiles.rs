//! Global files of Claude Code and Codex: how the list is grouped, and the state of the editor
//! (unsaved edits, conflicts, refused saves). No GTK and no I/O.
//!
//! Edits are never lost silently: leaving a file with unsaved changes has to be answered first.
//! The content of these files can hold secrets, so nothing here implements `Debug` for it.

use crate::api_types::{ToolFile, ToolFileContent, ToolFileKind};
use crate::error::RpcError;
use crate::viewmodel::agent_kind_label;
use switchyard_proto::error_code;

/// "Instructions", "Agents", "Commands" and "Settings files", in that order; empty groups are left out.
#[derive(Debug, Clone, PartialEq)]
pub struct FileGroup {
    pub title: &'static str,
    pub files: Vec<ToolFile>,
}

pub fn kind_title(kind: ToolFileKind) -> &'static str {
    match kind {
        ToolFileKind::Instructions => "Instructions",
        ToolFileKind::Agent => "Agents",
        ToolFileKind::Command => "Commands",
        ToolFileKind::Settings => "Settings files",
        ToolFileKind::Other => "Other files",
    }
}

pub fn group_files(files: &[ToolFile]) -> Vec<FileGroup> {
    [
        ToolFileKind::Instructions,
        ToolFileKind::Agent,
        ToolFileKind::Command,
        ToolFileKind::Settings,
        ToolFileKind::Other,
    ]
    .into_iter()
    .filter_map(|kind| {
        let mut list: Vec<ToolFile> = files.iter().filter(|f| f.kind == kind).cloned().collect();
        list.sort_by(|a, b| {
            (tool_order(a), a.name.to_lowercase()).cmp(&(tool_order(b), b.name.to_lowercase()))
        });
        (!list.is_empty()).then(|| FileGroup {
            title: kind_title(kind),
            files: list,
        })
    })
    .collect()
}

fn tool_order(file: &ToolFile) -> u8 {
    file.agent.map_or(2, |agent| agent as u8)
}

/// A line under the file's name saying what it is.
pub fn describe_file(file: &ToolFile) -> String {
    let Some(agent) = file.agent else {
        return "A file of an AI tool this version does not know".into();
    };
    let tool = agent_kind_label(agent);
    match file.kind {
        ToolFileKind::Instructions => format!("Read at the start of every {tool} session"),
        ToolFileKind::Agent => format!("A {tool} subagent"),
        ToolFileKind::Command => format!("A {tool} slash command"),
        ToolFileKind::Settings => format!("Settings of {tool}"),
        ToolFileKind::Other => format!("A file of {tool}"),
    }
}

/// What is said under a file that cannot be opened or does not exist yet.
pub fn status_line(file: &ToolFile) -> Option<String> {
    match (&file.problem, file.exists) {
        (Some(problem), _) => Some(problem.clone()),
        (None, false) => Some("Not created yet. Saving creates it.".into()),
        _ => None,
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Phase {
    /// The content is being read.
    Loading,
    Ready,
    Saving,
    /// The file changed on disk after it was read (-32005).
    Conflict(String),
    /// Core said no, in its own words; nothing was written.
    Refused(String),
    /// The file cannot be read at all.
    Unreadable(String),
}

/// What to do with an editor when the person is about to leave it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Leaving {
    Free,
    /// There are unsaved edits: ask before going on.
    AskAboutUnsavedEdits,
    /// The edits are being saved: there is nothing to discard any more, so leaving waits for the answer.
    WaitForSave,
}

/// What to do when the app is asked to quit (the window, the quit action, the tray, a restart after an update).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuitStep {
    Quit,
    /// Ask about the unsaved edits first; quit when the answer lets the app go on.
    Ask,
    /// A save is running: say so and stay.
    WaitForSave,
}

/// One place decides whether a quit may go on, so no way of quitting skips the question.
#[derive(Debug, Default)]
pub struct QuitGate {
    answered: std::cell::Cell<bool>,
}

impl QuitGate {
    pub fn request(&self, leaving: Leaving) -> QuitStep {
        match leaving {
            _ if self.answered.get() => QuitStep::Quit,
            Leaving::Free => QuitStep::Quit,
            Leaving::AskAboutUnsavedEdits => QuitStep::Ask,
            Leaving::WaitForSave => QuitStep::WaitForSave,
        }
    }

    /// The owner said what to do with the edits: the next request goes through.
    pub fn answered(&self) {
        self.answered.set(true);
    }

    /// The quit did not happen after all (a restart that could not start): ask again next time.
    pub fn reset(&self) {
        self.answered.set(false);
    }
}

/// What to send to `tool_files.save`.
#[derive(Clone, PartialEq)]
pub struct SaveRequest {
    pub id: String,
    pub content: String,
    pub revision: Option<String>,
}

#[derive(Clone)]
pub struct Editor {
    file: ToolFile,
    baseline: String,
    revision: Option<String>,
    text: String,
    phase: Phase,
}

impl Editor {
    pub fn opening(file: ToolFile) -> Editor {
        let phase = match &file.problem {
            Some(problem) => Phase::Unreadable(problem.clone()),
            None => Phase::Loading,
        };
        Editor {
            file,
            baseline: String::new(),
            revision: None,
            text: String::new(),
            phase,
        }
    }

    pub fn file(&self) -> &ToolFile {
        &self.file
    }
    pub fn text(&self) -> &str {
        &self.text
    }
    pub fn phase(&self) -> &Phase {
        &self.phase
    }

    /// The content arrived: it becomes both what is shown and what edits are measured against.
    pub fn loaded(&mut self, content: ToolFileContent) {
        self.file = content.file;
        self.baseline = content.content.clone();
        self.text = content.content;
        self.revision = content.revision;
        self.phase = Phase::Ready;
    }

    /// Reading failed. Nothing is editable.
    pub fn read_failed(&mut self, error: &RpcError) {
        self.phase = Phase::Unreadable(error.to_string());
    }

    pub fn is_editable(&self) -> bool {
        matches!(
            self.phase,
            Phase::Ready | Phase::Conflict(_) | Phase::Refused(_)
        )
    }

    pub fn edit(&mut self, text: String) {
        if self.is_editable() {
            self.text = text;
        }
    }

    pub fn is_dirty(&self) -> bool {
        matches!(
            self.phase,
            Phase::Ready | Phase::Saving | Phase::Conflict(_) | Phase::Refused(_)
        ) && self.text != self.baseline
    }

    pub fn can_save(&self) -> bool {
        self.is_dirty() && !matches!(self.phase, Phase::Saving | Phase::Conflict(_))
    }

    /// Edits are thrown away and the content on disk, as last read, is shown again.
    pub fn revert(&mut self) {
        if self.is_editable() {
            self.text = self.baseline.clone();
            self.phase = Phase::Ready;
        }
    }

    pub fn leaving(&self) -> Leaving {
        match (&self.phase, self.is_dirty()) {
            (Phase::Saving, true) => Leaving::WaitForSave,
            (_, true) => Leaving::AskAboutUnsavedEdits,
            _ => Leaving::Free,
        }
    }

    pub fn begin_save(&mut self) -> Option<SaveRequest> {
        if !self.can_save() {
            return None;
        }
        self.phase = Phase::Saving;
        Some(SaveRequest {
            id: self.file.id.clone(),
            content: self.text.clone(),
            revision: self.revision.clone(),
        })
    }

    /// Core's answer to the save. `text_sent` is what was sent: anything typed meanwhile stays an edit.
    pub fn save_finished(&mut self, text_sent: &str, result: Result<ToolFileContent, RpcError>) {
        match result {
            Ok(content) => {
                self.file = content.file;
                self.baseline = content.content;
                self.revision = content.revision;
                if self.text == text_sent {
                    self.text = self.baseline.clone();
                }
                self.phase = Phase::Ready;
            }
            Err(RpcError::Rpc { code, message }) if code == error_code::CONFLICT => {
                self.phase = Phase::Conflict(message);
            }
            // Core's own message names the problem (for example the line of invalid JSON).
            Err(RpcError::Rpc { message, .. }) => self.phase = Phase::Refused(message),
            Err(other) => self.phase = Phase::Refused(other.user_message()),
        }
    }

    /// "Reload": the file on disk replaces everything, including the edits.
    pub fn reload(&mut self, content: ToolFileContent) {
        // An answer for another file (the owner switched files meanwhile) is not this editor's.
        if content.file.id == self.file.id {
            self.loaded(content);
        }
    }

    /// "Keep editing" after a conflict: the edits stay and are measured against the file as it is now,
    /// so the next save knowingly replaces what changed on disk. Core keeps a backup of it.
    pub fn keep_editing(&mut self, content: ToolFileContent) {
        if content.file.id != self.file.id {
            return;
        }
        self.file = content.file;
        self.baseline = content.content;
        self.revision = content.revision;
        self.phase = Phase::Ready;
    }

    pub fn conflict_message(&self) -> Option<&str> {
        match &self.phase {
            Phase::Conflict(m) => Some(m),
            _ => None,
        }
    }
}

/// The reason the Global files tab cannot show a list, in plain words.
pub fn unsupported_message() -> &'static str {
    "This version of Switchyard Core cannot show the global files yet. Update Core to use this tab."
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::sample_tool_files;

    fn files() -> Vec<ToolFile> {
        sample_tool_files().into_iter().map(|f| f.file).collect()
    }

    fn content(id: &str, text: &str, revision: &str) -> ToolFileContent {
        let mut file = files().into_iter().find(|f| f.id == id).unwrap();
        file.exists = true;
        ToolFileContent {
            file,
            content: text.into(),
            revision: Some(revision.into()),
        }
    }

    fn open(text: &str) -> Editor {
        let mut e = Editor::opening(
            files()
                .into_iter()
                .find(|f| f.id == "claude/CLAUDE.md")
                .unwrap(),
        );
        e.loaded(content("claude/CLAUDE.md", text, "rev-1"));
        e
    }

    fn conflict() -> RpcError {
        RpcError::Rpc {
            code: error_code::CONFLICT,
            message: "CLAUDE.md changed on disk after you opened it.".into(),
        }
    }

    #[test]
    fn the_list_is_grouped_instructions_agents_commands_then_settings() {
        let groups = group_files(&files());
        let titles: Vec<&str> = groups.iter().map(|g| g.title).collect();
        assert_eq!(
            titles,
            ["Instructions", "Agents", "Commands", "Settings files"]
        );
        assert_eq!(groups[0].files[0].name, "CLAUDE.md");
        assert_eq!(groups[0].files[1].name, "AGENTS.md");
        assert_eq!(groups[1].files.len(), 2);
        let only_settings: Vec<ToolFile> = files()
            .into_iter()
            .filter(|f| f.kind == ToolFileKind::Settings)
            .collect();
        assert_eq!(group_files(&only_settings).len(), 1);
    }

    #[test]
    fn a_missing_file_says_saving_creates_it_and_a_broken_one_says_why() {
        let all = files();
        let agents = all.iter().find(|f| f.id == "codex/AGENTS.md").unwrap();
        assert!(status_line(agents).unwrap().contains("Saving creates it"));
        let legacy = all
            .iter()
            .find(|f| f.id == "claude/commands/legacy.md")
            .unwrap();
        assert!(status_line(legacy).unwrap().contains("not UTF-8"));
        let fine = all.iter().find(|f| f.id == "claude/settings.json").unwrap();
        assert_eq!(status_line(fine), None);
    }

    #[test]
    fn a_file_that_cannot_be_read_is_not_editable() {
        let legacy = files()
            .into_iter()
            .find(|f| f.id == "claude/commands/legacy.md")
            .unwrap();
        let mut e = Editor::opening(legacy);
        assert!(matches!(e.phase(), Phase::Unreadable(m) if m.contains("not UTF-8")));
        e.edit("x".into());
        assert_eq!(e.text(), "");
        assert!(e.begin_save().is_none());
    }

    #[test]
    fn nothing_is_unsaved_until_the_text_differs_from_what_was_read() {
        let mut e = open("# Rules\n");
        assert!(!e.is_dirty() && !e.can_save());
        assert_eq!(e.leaving(), Leaving::Free);
        e.edit("# Rules\nmore\n".into());
        assert!(e.is_dirty() && e.can_save());
        assert_eq!(e.leaving(), Leaving::AskAboutUnsavedEdits);
        e.edit("# Rules\n".into());
        assert!(!e.is_dirty());
        assert_eq!(e.leaving(), Leaving::Free);
    }

    #[test]
    fn leaving_while_a_save_is_still_running_waits_for_it_instead_of_offering_to_discard() {
        let mut e = open("a");
        e.edit("b".into());
        e.begin_save().unwrap();
        assert_eq!(e.leaving(), Leaving::WaitForSave);
    }

    #[test]
    fn every_way_of_quitting_asks_first_and_goes_on_once_answered() {
        let gate = QuitGate::default();
        assert_eq!(gate.request(Leaving::Free), QuitStep::Quit);
        assert_eq!(gate.request(Leaving::AskAboutUnsavedEdits), QuitStep::Ask);
        assert_eq!(gate.request(Leaving::WaitForSave), QuitStep::WaitForSave);
        gate.answered();
        assert_eq!(gate.request(Leaving::AskAboutUnsavedEdits), QuitStep::Quit);
        gate.reset();
        assert_eq!(gate.request(Leaving::AskAboutUnsavedEdits), QuitStep::Ask);
    }

    #[test]
    fn an_answer_for_another_file_does_not_change_this_editor() {
        let mut e = open("mine");
        e.edit("mine, edited".into());
        let other = content("codex/AGENTS.md", "other file", "rev-9");
        e.reload(other.clone());
        e.keep_editing(other);
        assert_eq!(e.file().id, "claude/CLAUDE.md");
        assert_eq!(e.text(), "mine, edited");
        let request = e.begin_save().unwrap();
        assert_eq!(request.revision.as_deref(), Some("rev-1"));
    }

    #[test]
    fn saving_sends_the_revision_that_was_read_and_a_second_save_waits_for_the_answer() {
        let mut e = open("a");
        e.edit("b".into());
        let request = e.begin_save().unwrap();
        assert_eq!(request.id, "claude/CLAUDE.md");
        assert_eq!(request.content, "b");
        assert_eq!(request.revision.as_deref(), Some("rev-1"));
        assert_eq!(e.phase(), &Phase::Saving);
        assert!(e.begin_save().is_none());
    }

    #[test]
    fn a_saved_file_is_clean_and_the_next_save_uses_the_new_revision() {
        let mut e = open("a");
        e.edit("b".into());
        let sent = e.begin_save().unwrap();
        e.save_finished(&sent.content, Ok(content("claude/CLAUDE.md", "b", "rev-2")));
        assert!(!e.is_dirty());
        assert_eq!(e.phase(), &Phase::Ready);
        e.edit("c".into());
        assert_eq!(e.begin_save().unwrap().revision.as_deref(), Some("rev-2"));
    }

    #[test]
    fn editing_is_paused_while_a_save_runs_and_resumes_after_it() {
        let mut e = open("a");
        e.edit("b".into());
        let sent = e.begin_save().unwrap();
        e.edit("b and more".into());
        assert_eq!(e.text(), "b", "editing is paused while the save runs");
        e.save_finished(&sent.content, Ok(content("claude/CLAUDE.md", "b", "rev-2")));
        e.edit("b and more".into());
        assert!(e.is_dirty());
    }

    #[test]
    fn a_conflict_keeps_the_edits_and_offers_reload_or_keep_editing() {
        let mut e = open("a");
        e.edit("mine".into());
        let sent = e.begin_save().unwrap();
        e.save_finished(&sent.content, Err(conflict()));
        assert!(e.conflict_message().unwrap().contains("changed on disk"));
        assert_eq!(e.text(), "mine");
        assert!(e.is_dirty());
        assert!(
            !e.can_save(),
            "saving again with the old revision would only conflict again"
        );
        assert_eq!(e.leaving(), Leaving::AskAboutUnsavedEdits);
    }

    #[test]
    fn reload_after_a_conflict_shows_the_disk_version_and_drops_the_edits() {
        let mut e = open("a");
        e.edit("mine".into());
        let sent = e.begin_save().unwrap();
        e.save_finished(&sent.content, Err(conflict()));
        e.reload(content("claude/CLAUDE.md", "theirs", "rev-7"));
        assert_eq!(e.text(), "theirs");
        assert!(!e.is_dirty());
        assert_eq!(e.phase(), &Phase::Ready);
    }

    #[test]
    fn keep_editing_after_a_conflict_saves_my_text_over_the_new_revision() {
        let mut e = open("a");
        e.edit("mine".into());
        let sent = e.begin_save().unwrap();
        e.save_finished(&sent.content, Err(conflict()));
        e.keep_editing(content("claude/CLAUDE.md", "theirs", "rev-7"));
        assert_eq!(e.text(), "mine");
        assert!(e.can_save());
        let request = e.begin_save().unwrap();
        assert_eq!(request.revision.as_deref(), Some("rev-7"));
        assert_eq!(request.content, "mine");
    }

    #[test]
    fn a_refused_save_shows_cores_message_and_keeps_the_edits_ready_to_fix() {
        let mut e = open("{}");
        e.edit("{".into());
        let sent = e.begin_save().unwrap();
        e.save_finished(
            &sent.content,
            Err(RpcError::Rpc {
                code: error_code::INVALID_PARAMS,
                message: "settings.json is not valid JSON at line 1.".into(),
            }),
        );
        assert_eq!(
            e.phase(),
            &Phase::Refused("settings.json is not valid JSON at line 1.".into())
        );
        assert_eq!(e.text(), "{");
        assert!(
            e.can_save(),
            "after fixing the text, saving is possible again"
        );
    }

    #[test]
    fn a_cancelled_unlock_is_a_refusal_with_its_own_words_and_the_edits_stay() {
        let mut e = open("a");
        e.edit("b".into());
        let sent = e.begin_save().unwrap();
        e.save_finished(
            &sent.content,
            Err(RpcError::Local("Authentication was cancelled".into())),
        );
        assert_eq!(
            e.phase(),
            &Phase::Refused("Authentication was cancelled".into())
        );
        assert!(e.is_dirty());
    }

    #[test]
    fn revert_goes_back_to_what_was_read() {
        let mut e = open("a");
        e.edit("b".into());
        e.revert();
        assert_eq!(e.text(), "a");
        assert!(!e.is_dirty());
    }

    #[test]
    fn a_missing_file_can_be_created_by_saving_with_no_revision() {
        let missing = files()
            .into_iter()
            .find(|f| f.id == "codex/AGENTS.md")
            .unwrap();
        let mut e = Editor::opening(missing.clone());
        e.loaded(ToolFileContent {
            file: missing,
            content: String::new(),
            revision: None,
        });
        e.edit("Be brief.\n".into());
        let request = e.begin_save().unwrap();
        assert_eq!(request.revision, None);
    }
}
