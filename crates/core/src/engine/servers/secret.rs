//! Who gets a secret, how a login ended, and telling the owner.

use super::super::*;
use super::not_built;
use crate::call::{ServersResultParams, ServersSecretParams};
use switchyard_proto::Server;

#[derive(Default)]
pub(crate) struct Kept {}

impl Engine {
    /// `{secret}`.
    pub(crate) async fn servers_secret(&self, _p: ServersSecretParams) -> ApiResult {
        Err(not_built())
    }

    /// `{}`.
    pub(crate) async fn servers_result(&self, _p: ServersResultParams) -> ApiResult {
        Err(not_built())
    }

    /// What is remembered of a refused login of this server is forgotten.
    pub(super) fn server_refusal_forgotten(&self, _session_id: &str, _id: &str) {}

    /// No attempt of this session gets a secret any more.
    pub(super) fn server_attempts_end(&self, _session_id: &str) {}
}

/// Whether `prompt` is the question the login of this server expects.
#[allow(dead_code)]
pub(crate) fn expected(_server: &Server, _prompt: &str) -> bool {
    false
}
