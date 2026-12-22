//! `usage.history` (docs/api.md, "Usage history").

use super::*;

impl Engine {
    pub(crate) async fn usage_history(&self, _days: u32) -> ApiResult {
        Err(internal("not implemented"))
    }
}
