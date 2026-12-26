//! Pictures and files for an agent (docs/api.md, "Attachments"). Core copies them; the app gives
//! paths and, for a running agent, pastes what Core says into its terminal, without Return.

use crate::questions::{AgentAsk, AskKind};
use crate::RpcError;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use switchyard_proto::{Attached, Session, Step};

pub const ANSWER_FIRST: &str = "The agent asks something. Answer that first.";
pub const TERMINAL_CHANGED: &str =
    "The terminal changed while the file was copied: nothing was pasted.";
pub const MAX_FILES: usize = 20;
pub const MAX_FILE: u64 = 25 * 1024 * 1024;
pub const MAX_TOTAL: u64 = 200 * 1024 * 1024;

/// What a drop or a paste brings.
#[derive(Debug, Clone, PartialEq)]
pub enum Offer {
    Files(Vec<PathBuf>),
    /// The picture itself, to be written to a file first.
    Picture,
    /// Text, or nothing: the terminal's own.
    Nothing,
}

/// Only regular files are taken: a folder dropped on a terminal stays what the terminal makes of it.
pub fn all_files(paths: &[PathBuf]) -> bool {
    !paths.is_empty() && paths.iter().all(|p| p.is_file())
}

/// Files of this computer come first; a picture wins over a web address; other text stays text.
pub fn offer(local_files: Vec<PathBuf>, has_picture: bool, text: Option<&str>) -> Offer {
    if !local_files.is_empty() {
        return match all_files(&local_files) {
            true => Offer::Files(local_files),
            false => Offer::Nothing,
        };
    }
    let address = |text: &str| {
        let text = text.trim();
        !text.contains(char::is_whitespace)
            && ["http://", "https://", "file://"]
                .iter()
                .any(|scheme| text.starts_with(scheme))
    };
    if has_picture && text.is_none_or(|t| t.trim().is_empty() || address(t)) {
        return Offer::Picture;
    }
    Offer::Nothing
}

/// One file under the text field.
#[derive(Debug, Clone, PartialEq)]
pub struct Chip {
    pub path: PathBuf,
    pub name: String,
    /// "390 × 844", "212 lines" or the size.
    pub info: String,
    /// Why it does not go.
    pub problem: Option<&'static str>,
}

/// The files chosen for one form. A picture the app wrote itself is removed with its chip.
#[derive(Debug, Default)]
pub struct FileSet {
    files: Vec<Chosen>,
    /// The name of a kind that is not given pictures with its first message.
    no_pictures_for: Option<&'static str>,
}

#[derive(Debug)]
struct Chosen {
    path: PathBuf,
    bytes: u64,
    info: String,
    ours: bool,
    picture: bool,
}

impl FileSet {
    /// False for what is not a file, or is there already. `picture` is its size in pixels.
    pub fn add(&mut self, path: &Path, picture: Option<(i32, i32)>, ours: bool) -> bool {
        let Ok(meta) = std::fs::metadata(path) else {
            return false;
        };
        if !meta.is_file() || self.files.iter().any(|f| f.path == path) {
            return false;
        }
        self.files.push(Chosen {
            path: path.to_path_buf(),
            bytes: meta.len(),
            info: describe(path, meta.len(), picture),
            ours,
            picture: picture.is_some(),
        });
        true
    }

    /// Pictures stay in the list and say why they do not go.
    pub fn no_pictures_for(&mut self, name: Option<&'static str>) {
        self.no_pictures_for = name;
    }

    pub fn remove(&mut self, path: &Path) {
        if let Some(at) = self.files.iter().position(|f| f.path == path) {
            let file = self.files.remove(at);
            if file.ours {
                let _ = std::fs::remove_file(file.path);
            }
        }
    }

    pub fn clear(&mut self) {
        while let Some(path) = self.files.first().map(|f| f.path.clone()) {
            self.remove(&path);
        }
    }

    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    pub fn chips(&self) -> Vec<Chip> {
        let (mut count, mut total) = (0, 0);
        self.files
            .iter()
            .map(|file| {
                let refused = self.no_pictures_for.filter(|_| file.picture);
                let problem = if let Some(name) = refused {
                    Some(crate::agent_kinds::no_pictures(name))
                } else if file.bytes > MAX_FILE {
                    Some("Too large: 25 MB a file")
                } else if count == MAX_FILES {
                    Some("Only 20 files go with one message")
                } else if total + file.bytes > MAX_TOTAL {
                    Some("More than 200 MB for one agent")
                } else {
                    count += 1;
                    total += file.bytes;
                    None
                };
                let name = file.path.file_name().unwrap_or_default().to_string_lossy();
                Chip {
                    path: file.path.clone(),
                    name: name.replace(char::is_control, " "),
                    info: file.info.clone(),
                    problem,
                }
            })
            .collect()
    }

    /// What is sent: the files without a problem.
    pub fn paths(&self) -> Vec<String> {
        self.chips()
            .into_iter()
            .filter(|c| c.problem.is_none())
            .map(|c| c.path.to_string_lossy().into_owned())
            .collect()
    }
}

impl Drop for FileSet {
    fn drop(&mut self) {
        self.clear();
    }
}

/// "390 × 844", "212 lines" or the size.
fn describe(path: &Path, bytes: u64, picture: Option<(i32, i32)>) -> String {
    if let Some((width, height)) = picture {
        return format!("{width} \u{d7} {height}");
    }
    if bytes <= MAX_FILE {
        let text = std::fs::read(path)
            .ok()
            .filter(|c| !c.is_empty() && !c.contains(&0))
            .and_then(|c| String::from_utf8(c).ok());
        if let Some(text) = text {
            return match text.lines().count() {
                1 => "1 line".into(),
                n => format!("{n} lines"),
            };
        }
    }
    match bytes {
        b if b < 1024 => format!("{b} bytes"),
        b if b < 1024 * 1024 => format!("{} KB", (b + 512) / 1024),
        b => format!("{:.1} MB", b as f64 / (1024.0 * 1024.0)),
    }
}

/// Why nothing may be pasted for this agent now.
pub fn block(session: &Session) -> Option<&'static str> {
    AgentAsk::of(session)
        .is_some_and(|ask| ask.kind != AskKind::Finished)
        .then_some(ANSWER_FIRST)
}

/// Files on their way into running agents, by agent.
#[derive(Debug, Default)]
pub struct Giving {
    busy: BTreeMap<String, u32>,
    problems: BTreeMap<String, String>,
}

impl Giving {
    /// Nothing is copied, and why.
    pub fn refuse(&mut self, agent: &str, why: &str) {
        self.problems.insert(agent.to_string(), why.to_string());
    }

    pub fn begin(&mut self, agent: &str) {
        self.problems.remove(agent);
        *self.busy.entry(agent.to_string()).or_default() += 1;
    }

    /// What to paste, or nothing with the reason kept. `blocked`: why it may not be typed any more.
    pub fn finish(
        &mut self,
        agent: &str,
        result: Result<&Attached, &RpcError>,
        blocked: Option<&str>,
    ) -> Option<String> {
        if let Some(count) = self.busy.get_mut(agent) {
            *count -= 1;
            if *count == 0 {
                self.busy.remove(agent);
            }
        }
        let problem = match result {
            Err(error) => error.to_string(),
            Ok(_) if blocked.is_some() => blocked.unwrap_or_default().to_string(),
            Ok(attached) => {
                // Only pastes: nothing here presses a key.
                let paste: String = attached
                    .steps
                    .iter()
                    .filter_map(|step| match step {
                        Step::Paste(text) => Some(text.as_str()),
                        _ => None,
                    })
                    .collect();
                return Some(paste).filter(|p| !p.is_empty());
            }
        };
        self.problems.insert(agent.to_string(), problem);
        None
    }

    pub fn is_busy(&self, agent: &str) -> bool {
        self.busy.contains_key(agent)
    }

    pub fn problem(&self, agent: &str) -> Option<&str> {
        self.problems.get(agent).map(String::as_str)
    }

    pub fn dismiss(&mut self, agent: &str) {
        self.problems.remove(agent);
    }
}

#[cfg(test)]
mod tests;
