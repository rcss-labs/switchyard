//! Host keys and certificates: what was offered, what the owner accepted.

use super::super::*;
use super::not_built;
use crate::call::{ServersAcceptParams, ServersHostKeyParams};
use switchyard_proto::Servers;

impl Engine {
    pub(crate) async fn servers_accept_key(
        &self,
        _p: ServersAcceptParams,
    ) -> Result<Servers, RpcError> {
        Err(not_built())
    }

    /// `{lines}`.
    pub(crate) async fn servers_host_key(&self, _p: ServersHostKeyParams) -> ApiResult {
        Err(not_built())
    }
}

/// The fingerprint as the programs show it: `SHA256:` for SSH, hex pairs for `x509`.
#[allow(dead_code)]
pub(crate) fn fingerprint(_key_type: &str, _key: &[u8]) -> String {
    String::new()
}
