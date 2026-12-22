//! `machine.status` (docs/api.md, "Machine").

use super::*;
use switchyard_proto::MachinePeriod;

pub(super) async fn machine_loop(_engine: Arc<Engine>) {}

impl Engine {
    pub(crate) async fn machine_status(&self, _period: MachinePeriod) -> ApiResult {
        Err(internal("not implemented"))
    }
}
