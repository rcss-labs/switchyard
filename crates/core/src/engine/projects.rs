//! How the owner orders the agents: pins, and a colour for each project.

use super::*;
use std::collections::BTreeMap;
use std::path::Path;
use switchyard_proto::{Project, ProjectColor};

/// The colour of each project that has one, by its path ("" is Scratch), in a file of its own: a
/// new table would keep an older Switchyard from opening the database.
pub(super) struct ProjectColors {
    file: PathBuf,
    /// The colour words as they are stored, so that one of a later version is kept.
    colors: Mutex<BTreeMap<String, String>>,
}

impl ProjectColors {
    pub(super) fn load(data_dir: &Path) -> Self {
        let file = data_dir.join("projects.json");
        let colors = std::fs::read(&file)
            .ok()
            .and_then(|text| serde_json::from_slice(&text).ok())
            .unwrap_or_default();
        Self {
            file,
            colors: Mutex::new(colors),
        }
    }

    fn list(&self) -> Vec<Project> {
        let colors = self.colors.lock().unwrap();
        let known = |(path, word): (&String, &String)| {
            let color = serde_json::from_value(Value::from(word.as_str())).ok()?;
            Some(Project {
                path: path.clone(),
                color,
            })
        };
        colors.iter().filter_map(known).collect()
    }

    /// True when that changed something; then it is on disk.
    fn set(&self, path: &str, color: Option<ProjectColor>) -> std::io::Result<bool> {
        let mut colors = self.colors.lock().unwrap();
        let mut next = colors.clone();
        match color {
            Some(color) => {
                let word = serde_json::to_value(color)?;
                let word = word.as_str().unwrap_or_default().to_string();
                next.insert(path.to_string(), word);
            }
            None => {
                next.remove(path);
            }
        }
        if next == *colors {
            return Ok(false);
        }
        let new = self.file.with_extension("json.new");
        std::fs::write(&new, serde_json::to_vec(&next)?)?;
        std::fs::rename(&new, &self.file)?;
        *colors = next;
        Ok(true)
    }
}

impl Engine {
    pub(super) fn sessions_pin(&self, id: &str, pinned: bool) -> ApiResult {
        let session = self.update_session(id, |s| {
            let changes = s.pinned != pinned;
            s.pinned = pinned;
            changes
        })?;
        to_value(&self.shown(session))
    }

    pub(super) fn projects_list(&self) -> ApiResult {
        to_value(&self.project_colors.list())
    }

    pub(super) fn projects_set_color(&self, path: &str, color: Option<ProjectColor>) -> ApiResult {
        if self.project_colors.set(path, color).map_err(internal)? {
            self.bus.publish(&Event::ProjectsChanged {});
        }
        self.projects_list()
    }
}
