//! The app has a version of its own (apps/gnome/Cargo.toml). A release that bumps the root version
//! but forgets this one would ship an app that thinks it is out of date forever, and the updater
//! would offer it again and again.

use std::path::PathBuf;

/// The `version` of the first table that has one: `[workspace.package]` or `[package]`.
fn version_in(manifest: &str) -> Option<String> {
    let mut in_table = false;
    for line in manifest.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_table = line == "[workspace.package]" || line == "[package]";
        } else if in_table {
            if let Some(rest) = line.strip_prefix("version") {
                let value = rest.trim_start().strip_prefix('=')?.trim();
                return Some(value.trim_matches('"').to_string());
            }
        }
    }
    None
}

#[test]
fn the_app_version_is_the_version_of_the_whole_project() {
    let here = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let app = std::fs::read_to_string(here.join("../Cargo.toml")).expect("apps/gnome/Cargo.toml");
    let app_version = version_in(&app).expect("a version in apps/gnome/Cargo.toml");
    assert_eq!(
        app_version,
        env!("CARGO_PKG_VERSION"),
        "the app crates must inherit the workspace version"
    );
    let Ok(root) = std::fs::read_to_string(here.join("../../../Cargo.toml")) else {
        eprintln!("the root Cargo.toml is not reachable from here; only the app's own version was checked");
        return;
    };
    let root_version = version_in(&root).expect("a version in the root Cargo.toml");
    assert_eq!(
        app_version, root_version,
        "apps/gnome/Cargo.toml says {app_version} but the root Cargo.toml says {root_version}: bump both together"
    );
}

#[test]
fn the_version_reader_finds_the_right_table() {
    let text = "[workspace]\nmembers = []\n\n[workspace.package]\nversion = \"1.2.3\"\nedition = \"2021\"\n";
    assert_eq!(version_in(text).as_deref(), Some("1.2.3"));
    let other = "[dependencies]\nserde = { version = \"1\" }\n[package]\nname = \"x\"\nversion = \"0.4.0\"\n";
    assert_eq!(version_in(other).as_deref(), Some("0.4.0"));
}
