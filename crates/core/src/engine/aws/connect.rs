//! Which SSO profiles there are, and connecting AWS.

use crate::dispatch::Conn;
use crate::engine::*;
use switchyard_proto::AwsProfiles;

/// The answer of what is not built yet.
pub(in crate::engine) fn not_yet() -> RpcError {
    rpc(
        error_code::CONNECTOR_REFUSED,
        "AWS cannot be connected yet.",
    )
}

impl Engine {
    pub(in crate::engine) fn aws_profiles(&self) -> AwsProfiles {
        AwsProfiles::default()
    }

    pub(in crate::engine) async fn aws_connect(&self, _conn: &Conn) -> ApiResult {
        Err(not_yet())
    }
}
