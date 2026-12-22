//! `usage.history` (docs/api.md, "Usage history").

use super::*;

impl Engine {
    /// The last `days` calendar days, today included. A day is a UTC date, like the rows
    /// `usage.summary` reads (see the note about local days in docs/api.md).
    pub(crate) async fn usage_history(&self, days: u32) -> ApiResult {
        let now = self.now();
        let to = now.date_naive();
        let from = to - chrono::Duration::days(i64::from(days.max(1)) - 1);
        let history = self.store.usage_history(from, to, now).map_err(store_err)?;
        to_value(&history)
    }
}
