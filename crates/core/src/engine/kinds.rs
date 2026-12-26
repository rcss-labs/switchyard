//! What the kinds of agent can do, as Core and the apps ask it.

use super::*;
use switchyard_proto::kinds::{self, AgentKinds, KindOnWire};

impl Engine {
    pub(crate) fn agents_kinds(&self) -> ApiResult {
        to_value(&AgentKinds {
            kinds: kinds::built().map(KindOnWire::from).collect(),
        })
    }
}
