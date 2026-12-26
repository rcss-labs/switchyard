//! "Open": the RDP program of this computer, and what it is given.

use crate::commands::Ctx;
use std::path::PathBuf;
use switchyard_proto::Server;

/// Which desktop's own programs count after FreeRDP.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum System {
    MacOs,
    Kde,
    Gnome,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    FreeRdp2,
    FreeRdp3,
    WindowsApp,
    Krdc,
    Connections,
    Remmina,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub kind: Kind,
    pub path: PathBuf,
}

/// What is written to FreeRDP's standard input, and nowhere else.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StdinPlan {}

/// FreeRDP first, then the desktop's own, looked for in the folders of `path`.
pub fn programs(_path: &[PathBuf], _system: System) -> Option<Found> {
    None
}

pub fn freerdp_command(
    _found: &Found,
    _server: &Server,
    _fingerprint_hex: &str,
) -> (Vec<String>, StdinPlan) {
    (Vec::new(), StdinPlan {})
}

/// `yard servers open`: the certificate check, then the program. The exit code.
pub fn open(_ctx: &Ctx, _session: &str, _id: &str) -> i32 {
    eprintln!("yard: servers are not built yet");
    1
}
