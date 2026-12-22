//! Which package this installation came from.

use std::path::{Path, PathBuf};

/// How the running copy was installed, as far as updates are concerned.
#[derive(Debug, Clone, PartialEq)]
pub struct Installed {
    /// Name of the package in the release list.
    pub target: String,
    pub helper: PathBuf,
}

pub const MAC_HELPERS: &str = "/Applications/Switchyard.app/Contents/Helpers";
pub const LINUX_HELPERS: &str = "/usr/lib/switchyard";
pub const HELPER: &str = "switchyard-update-helper";

pub fn arch() -> &'static str {
    match std::env::consts::ARCH {
        "aarch64" => "arm64",
        "x86_64" => "amd64",
        other => other,
    }
}

/// `exe` is Core's own path. `Err` says, in the owner's words, why it cannot update itself.
pub fn detect(exe: &Path) -> Result<Installed, String> {
    detect_in(Path::new("/"), exe, cfg!(target_os = "macos"))
}

/// `root` stands in for `/` in tests.
pub fn detect_in(root: &Path, exe: &Path, mac: bool) -> Result<Installed, String> {
    let under = |p: &str| root.join(p.trim_start_matches('/'));
    let manual = "This copy of Switchyard was not installed from a release package, so it cannot \
                  update itself. Download the new version from the release page.";
    if mac {
        let helper = under(MAC_HELPERS).join(HELPER);
        if exe != under(MAC_HELPERS).join("switchyard-core") || !helper.is_file() {
            return Err(manual.into());
        }
        return Ok(Installed {
            target: format!("macos-{}", arch()),
            helper,
        });
    }
    let helper = under(LINUX_HELPERS).join(HELPER);
    let desktop = std::fs::read_to_string(under(LINUX_HELPERS).join("desktop"));
    match desktop.as_deref().map(str::trim) {
        Ok(desktop @ ("gnome" | "kde"))
            if exe == under("/usr/bin/switchyard-core") && helper.is_file() =>
        {
            Ok(Installed {
                target: format!("linux-{desktop}-{}", arch()),
                helper,
            })
        }
        _ => Err(manual.into()),
    }
}
