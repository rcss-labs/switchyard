//! A computer of its own for the questions about what agents get: a stand-in shell that says
//! only what the test puts into `shell.env`, and stand-in programs. Never the owner's.
#![allow(dead_code)]

use super::direct::{config, rig_with, Rig};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use switchyard_runner::programs::ProgramFinder;

pub fn script(path: &Path, body: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// The home of the stand-in computer, in the rig's folder.
pub fn home(rig: &Rig) -> PathBuf {
    rig.root.join("home")
}

pub fn put(rig: &Rig, name: &str, text: &str) {
    let file = home(rig).join(name);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(file, text).unwrap();
}

/// A rig whose owner's shell has nothing but `PATH`, `HOME` and what `shell_env` sets; the
/// stand-in programs are in `$HOME/bin`.
pub async fn computer(shell_env: &str, programs: &[(&str, &str)]) -> Rig {
    let shell_env = shell_env.to_string();
    let programs: Vec<(String, String)> = programs
        .iter()
        .map(|(n, b)| (n.to_string(), b.to_string()))
        .collect();
    rig_with(move |cfg| {
        let home = cfg.home.clone();
        std::fs::write(home.join("shell.env"), shell_env).unwrap();
        for (name, body) in programs {
            script(&home.join("bin").join(name), &body);
        }
        let shell = home.join("shell.sh");
        script(
            &shell,
            "for last; do :; done\nexec /usr/bin/env -i HOME=\"$HOME\" PATH=\"$HOME/bin:$PATH\" \
             /bin/sh -c '[ -f \"$HOME/shell.env\" ] && . \"$HOME/shell.env\"; eval \"$1\"' sh \"$last\"",
        );
        cfg.programs = Arc::new(ProgramFinder::new(
            home,
            Some(shell),
            "/usr/bin:/bin:/usr/sbin:/sbin".into(),
        ));
        let _ = config;
    })
    .await
}

/// The files below `folder`, as text.
pub fn all_text(folder: &Path) -> String {
    let mut all = String::new();
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let path = entry.path();
        match std::fs::symlink_metadata(&path) {
            Ok(m) if m.is_dir() => all.push_str(&all_text(&path)),
            Ok(m) if m.is_file() => {
                all.push_str(&String::from_utf8_lossy(
                    &std::fs::read(&path).unwrap_or_default(),
                ));
            }
            _ => {}
        }
    }
    all
}
