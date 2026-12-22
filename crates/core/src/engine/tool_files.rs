//! `tool_files.*` (docs/api.md, "Files of the AI tools").

use super::*;
use crate::call::ToolFileSaveParams;

impl Engine {
    pub(crate) async fn tool_files_list(&self) -> ApiResult {
        Err(internal("not implemented"))
    }
    pub(crate) async fn tool_files_read(&self, _id: String) -> ApiResult {
        Err(internal("not implemented"))
    }
    pub(crate) async fn tool_files_save(&self, _p: ToolFileSaveParams) -> ApiResult {
        Err(internal("not implemented"))
    }
}
