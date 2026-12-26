//! `yard servers`: the list, and the helper `ssh` asks for the accepted host key.

use crate::commands::{Ctx, Failure};
use std::io::Write;

fn not_built() -> Failure {
    Failure::new("servers are not built yet")
}

pub fn list(_ctx: &Ctx, _session: &str, _json: bool, _out: &mut dyn Write) -> Result<(), Failure> {
    Err(not_built())
}

/// Reports the offered key and prints the known_hosts lines Core answers.
pub fn host_key(_id: &str, _asked: &str, _key_type: &str, _key: &str) -> Result<(), Failure> {
    Err(not_built())
}
