//! `usage.history` (docs/api.md, "Usage history").

use super::*;

impl Engine {
    /// The last `days` local calendar days, today included. The first day begins and the last
    /// ends at local midnight; times are counted inside that period.
    pub(crate) async fn usage_history(&self, days: u32) -> ApiResult {
        let now = self.now();
        let zone = self.zone();
        let to = zone.day_of(now);
        let from = to - chrono::Duration::days(i64::from(days.max(1)) - 1);
        let period = (
            zone.midnight(from),
            zone.midnight(to.succ_opt().unwrap_or(to)),
        );
        // SQLite blocks: not on an async thread.
        let store = self.store.clone();
        let history =
            tokio::task::spawn_blocking(move || store.usage_history(from, to, period, now))
                .await
                .map_err(internal)?
                .map_err(store_err)?;
        to_value(&history)
    }
}
