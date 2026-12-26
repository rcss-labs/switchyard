//! `launcher.query`, for the desktop's search. See "Desktop search" in `docs/api.md`.

use switchyard_proto::{LauncherEntries, LauncherQuery};

use super::{to_value, ApiResult, Engine};

impl Engine {
    pub(super) async fn launcher_query(&self, _query: LauncherQuery) -> ApiResult {
        to_value(&LauncherEntries::default())
    }
}
