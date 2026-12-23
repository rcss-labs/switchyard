//! How the owner orders the agents: pins, and a colour for each project.

use super::*;
use switchyard_proto::ProjectColor;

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
        to_value(&self.store.list_projects().map_err(store_err)?)
    }

    pub(super) fn projects_set_color(&self, path: &str, color: Option<ProjectColor>) -> ApiResult {
        if self
            .store
            .set_project_color(path, color)
            .map_err(store_err)?
        {
            self.bus.publish(&Event::ProjectsChanged {});
        }
        self.projects_list()
    }
}
