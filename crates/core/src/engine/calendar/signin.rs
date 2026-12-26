//! `calendar.sign_in`: Google's loopback flow.

use super::*;
use crate::dispatch::Conn;

#[derive(Default)]
pub(crate) struct Kept {}

impl Engine {
    pub(crate) async fn calendar_sign_in(&self, _conn: &Conn) -> ApiResult {
        Err(rpc(
            error_code::NOT_FOUND,
            "Signing in to Google is not possible yet.",
        ))
    }
}
