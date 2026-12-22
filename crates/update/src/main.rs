//! `switchyard-update-helper`: installs a signed Switchyard release. Run as root, through the
//! system's own password prompt.

use std::path::Path;
use switchyard_update::{install, target, PublicKey, UpdateError};

const USAGE: &str = "Usage: switchyard-update-helper MANIFEST SIGNATURE PACKAGE

Installs PACKAGE if MANIFEST is signed by Switchyard's release key, names exactly
this package for this system, and is newer than the installed version. Needs root.

Exit codes: 0 installed, 1 refused or failed, 2 usage error";

fn run(manifest: &str, signature: &str, package: &str) -> Result<(), UpdateError> {
    // SAFETY: geteuid has no preconditions.
    if unsafe { libc::geteuid() } != 0 {
        return Err(UpdateError::Unsupported("this needs root".into()));
    }
    // SAFETY: umask has no preconditions. The caller's could make the copy unreadable for apt.
    unsafe { libc::umask(0o022) };
    let mac = cfg!(target_os = "macos");
    let core = if mac {
        Path::new(target::MAC_HELPERS).join("switchyard-core")
    } else {
        "/usr/bin/switchyard-core".into()
    };
    let installed = target::detect(&core).map_err(UpdateError::Unsupported)?;
    let checked = install::check(
        &install::Request {
            manifest: Path::new(manifest),
            signature: Path::new(signature),
            package: Path::new(package),
        },
        &install::Policy {
            key: &PublicKey::built_in()?,
            installed: env!("CARGO_PKG_VERSION"),
            target: &installed.target,
            work_dir: Path::new("/var/tmp"),
        },
    )?;
    let status = install::installer(&checked.path, mac)
        .status()
        .map_err(|e| UpdateError::Installer(e.to_string()))?;
    if !status.success() {
        return Err(UpdateError::Installer(status.to_string()));
    }
    println!("installed {}", checked.version);
    Ok(())
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!("{USAGE}");
        return;
    }
    let [manifest, signature, package] = args.as_slice() else {
        eprintln!("{USAGE}");
        std::process::exit(2);
    };
    if let Err(e) = run(manifest, signature, package) {
        eprintln!("switchyard-update-helper: {e}");
        std::process::exit(1);
    }
}
