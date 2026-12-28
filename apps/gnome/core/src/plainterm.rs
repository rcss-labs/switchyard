//! Plain terminals (docs/superpowers/specs/2026-12-28-terminals-and-places-design.md): a shell of the
//! owner in the sidebar, with no agent behind it. Core does not know them. The app keeps only what it
//! needs to bring the rows back: an id, a name and a folder, never what was typed or shown.
//! No GTK and no I/O beyond looking at a folder.

use serde::{Deserialize, Serialize};
use std::path::Path;

/// What is kept of a terminal between runs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedTerminal {
    pub id: String,
    pub name: String,
    pub folder: String,
}

/// The name of the home folder's terminal.
pub const HOME_NAME: &str = "Home";

/// "Home" for the home folder, else the last part of the folder, with " 2", " 3" when `taken`.
pub fn name_for(folder: &str, home: &str, taken: &[&str]) -> String {
    let folder_trimmed = folder.trim_end_matches('/');
    let base = if folder_trimmed == home.trim_end_matches('/') {
        HOME_NAME
    } else {
        // The root has no last part: it is called by its own name.
        Some(folder_trimmed.rsplit('/').next().unwrap_or(folder))
            .filter(|n| !n.is_empty())
            .unwrap_or(folder)
    };
    if !taken.contains(&base) {
        return base.to_string();
    }
    (2..)
        .map(|n| format!("{base} {n}"))
        .find(|name| !taken.contains(&name.as_str()))
        .expect("an endless range has a free name")
}

/// Adds a terminal in `folder`, named for it, and returns it.
pub fn add(list: &mut Vec<SavedTerminal>, folder: &str, home: &str) -> SavedTerminal {
    let taken: Vec<&str> = list.iter().map(|t| t.name.as_str()).collect();
    // Past the highest id there is: the id of a terminal that was closed is not handed out while the
    // page of a later one may still be open.
    let last = list
        .iter()
        .filter_map(|t| t.id.strip_prefix("term-")?.parse::<u64>().ok())
        .max()
        .unwrap_or(0);
    let terminal = SavedTerminal {
        id: format!("term-{}", last + 1),
        name: name_for(folder, home, &taken),
        folder: folder.into(),
    };
    list.push(terminal.clone());
    terminal
}

/// A name the owner typed; a blank one changes nothing.
pub fn rename(list: &mut [SavedTerminal], id: &str, name: &str) {
    let name = name.trim();
    if let (false, Some(terminal)) = (name.is_empty(), list.iter_mut().find(|t| t.id == id)) {
        terminal.name = name.to_string();
    }
}

pub fn remove(list: &mut Vec<SavedTerminal>, id: &str) {
    list.retain(|t| t.id != id);
}

/// What a terminal's page shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Run {
    /// Not opened since the app started: the shell starts when the row is opened.
    NotStarted,
    Running,
    /// The shell ended by itself (`exit`).
    Ended,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum View {
    /// Start the shell now.
    Start,
    Terminal,
    /// The last screen stays; "Start again" and "Close" are offered.
    Ended,
    /// The folder is not there: the home folder is offered, nothing is created.
    FolderGone,
}

pub fn view(run: Run, folder_there: bool) -> View {
    match (run, folder_there) {
        (Run::Running, _) => View::Terminal,
        (_, false) => View::FolderGone,
        (Run::NotStarted, true) => View::Start,
        (Run::Ended, true) => View::Ended,
    }
}

pub fn folder_there(folder: &str) -> bool {
    Path::new(folder).is_dir()
}

/// The shell to run: the owner's login shell, as a login shell.
pub fn shell_argv(user_shell: Option<&str>) -> Vec<String> {
    let shell = user_shell
        .filter(|s| s.starts_with('/'))
        .unwrap_or("/bin/sh");
    vec![shell.to_string(), "-l".to_string()]
}

/// What an outer terminal that started the app left behind, replaced by the widget's own.
pub const OUTER_TERMINAL: [&str; 8] = [
    "TERM",
    "COLORTERM",
    "TERM_PROGRAM",
    "TERM_PROGRAM_VERSION",
    "VTE_VERSION",
    "KONSOLE_VERSION",
    "COLORFGBG",
    "SWITCHYARD_CLIENT_ID",
];

/// What a shell takes over from an app that an agent's terminal started: the owner's own setting and
/// what a Linux desktop needs, and nothing the agent was given under names of its own.
const KEPT: [&str; 17] = [
    "HOME",
    "USER",
    "LOGNAME",
    "SHELL",
    "TMPDIR",
    "PATH",
    "LANG",
    "LC_ALL",
    "LC_CTYPE",
    "SSH_AUTH_SOCK",
    "SWITCHYARD_SOCKET",
    "DISPLAY",
    "WAYLAND_DISPLAY",
    "XAUTHORITY",
    "DBUS_SESSION_BUS_ADDRESS",
    "XDG_RUNTIME_DIR",
    "XDG_SESSION_TYPE",
];

/// The environment of the shell. The app's own, without what belongs to an agent and without the terminal
/// the app was started from, and with this terminal's own. When the app itself was opened from an agent's
/// terminal (`SWITCHYARD_SESSION_ID` is set), that agent's credentials are in its environment under
/// names of their own (AWS_CONFIG_FILE, tokens): then only `KEPT` and `XDG_*` are taken over.
pub fn shell_environment(vars: &[(String, String)], vte_version: u32) -> Vec<String> {
    let from_agent = vars.iter().any(|(k, _)| k == "SWITCHYARD_SESSION_ID");
    let mut env: Vec<String> = vars
        .iter()
        .filter(|(k, _)| !OUTER_TERMINAL.contains(&k.as_str()))
        .filter(|(k, _)| match from_agent {
            true => KEPT.contains(&k.as_str()) || k.starts_with("XDG_"),
            false => !k.starts_with("SWITCHYARD_") || k == "SWITCHYARD_SOCKET",
        })
        .map(|(k, v)| format!("{k}={v}"))
        .collect();
    env.push("TERM=xterm-256color".into());
    env.push("COLORTERM=truecolor".into());
    env.push(format!("VTE_VERSION={vte_version}"));
    env
}

/// The program that starts the shell without what the app's environment has besides `env`. VTE only adds to
/// the environment of the app, so what is to be left out is unset by `env -u NAME`: names only, as values
/// (tokens among them) on a command line can be read by every user. The values go to VTE as its `envv`.
pub fn unsetting_the_rest(
    app_vars: &[(String, String)],
    env: &[String],
    argv: &[String],
) -> Vec<String> {
    let kept: Vec<&str> = env.iter().filter_map(|e| e.split('=').next()).collect();
    let mut all = vec!["/usr/bin/env".to_string()];
    for (name, _) in app_vars {
        if !kept.contains(&name.as_str()) && !name.is_empty() && !name.contains('=') {
            all.push("-u".to_string());
            all.push(name.clone());
        }
    }
    all.extend(argv.iter().cloned());
    all
}

/// Whether closing asks first: always, unless the app can tell that nothing runs in the shell.
pub fn close_asks(program_runs: Option<bool>) -> bool {
    program_runs != Some(false)
}

/// From `/proc/<pid>/stat` of the shell: whether a program other than the shell has the terminal.
/// None when it cannot be told.
pub fn program_runs(stat: &str) -> Option<bool> {
    // The name of the program is in brackets and may hold brackets itself: the rest starts after the last.
    let rest = stat.rsplit_once(')')?.1;
    let mut fields = rest.split_whitespace();
    // state, parent, process group, session, terminal, the group that has the terminal.
    let (group, foreground) = (fields.nth(2)?, fields.nth(2)?);
    let (group, foreground) = (group.parse::<i64>().ok()?, foreground.parse::<i64>().ok()?);
    (foreground > 0).then_some(group != foreground)
}

/// From the `/proc/<pid>/stat` of every process there is: the living processes of the shell's session, as a
/// program in the background or one stopped with Ctrl+Z is (`npm run dev &`). The shell itself is counted
/// only with `leader_too`: when it ended, a process that has its number now is not one of its own.
pub fn session_members<'a>(
    stats: impl IntoIterator<Item = &'a str>,
    session: i64,
    leader_too: bool,
) -> Vec<i64> {
    stats
        .into_iter()
        .filter_map(|stat| {
            let (pid, rest) = stat.split_once(' ')?;
            let pid = pid.parse::<i64>().ok()?;
            let mut fields = rest.rsplit_once(')')?.1.split_whitespace();
            // state, parent, process group, session.
            let (state, of) = (fields.next()?, fields.nth(2)?.parse::<i64>().ok()?);
            let alive = state != "Z" && state != "X";
            (alive && of == session && (leader_too || pid != session)).then_some(pid)
        })
        .collect()
}

/// Whether anything but the shell lives in its session. None when the list could not be read.
pub fn background_runs<'a>(
    stats: Option<impl IntoIterator<Item = &'a str>>,
    shell_pid: i64,
) -> Option<bool> {
    Some(!session_members(stats?, shell_pid, false).is_empty())
}

/// Whether a program runs in the shell, in front or behind: the one in front is told from the shell's own
/// stat, those behind from the session; when one of them cannot be read and the other says no, it is unknown.
pub fn busy(foreground: Option<bool>, background: Option<bool>) -> Option<bool> {
    match (foreground, background) {
        (Some(true), _) | (_, Some(true)) => Some(true),
        (Some(false), Some(false)) => Some(false),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_terminal_is_named_for_its_folder_and_a_taken_name_gets_a_number() {
        let home = "/home/sam";
        assert_eq!(name_for("/home/sam", home, &[]), "Home");
        assert_eq!(name_for("/home/sam/", home, &[]), "Home");
        assert_eq!(name_for("/home/sam/code/shop/", home, &[]), "shop");
        assert_eq!(name_for("/home/sam/code/shop", home, &["shop"]), "shop 2");
        assert_eq!(
            name_for("/home/sam/code/shop", home, &["shop", "shop 2"]),
            "shop 3"
        );
        // A number that was given up is free again.
        assert_eq!(name_for("/srv/shop", home, &["shop", "shop 3"]), "shop 2");
        assert_eq!(name_for("/", home, &[]), "/");
    }

    #[test]
    fn terminals_are_added_renamed_and_removed_with_ids_of_their_own() {
        let mut list = vec![];
        let first = add(&mut list, "/home/sam", "/home/sam");
        let second = add(&mut list, "/home/sam", "/home/sam");
        assert_eq!(
            (first.name.as_str(), second.name.as_str()),
            ("Home", "Home 2")
        );
        assert_ne!(first.id, second.id);
        rename(&mut list, &first.id, "  Build box ");
        assert_eq!(list[0].name, "Build box");
        rename(&mut list, &first.id, "   ");
        assert_eq!(list[0].name, "Build box", "a blank name changes nothing");
        remove(&mut list, &first.id);
        assert_eq!(list, std::slice::from_ref(&second));
        // An id of a closed terminal is not used again while a later one is open.
        let third = add(&mut list, "/tmp", "/home/sam");
        assert_ne!(third.id, second.id);
    }

    #[test]
    fn the_rows_come_back_with_name_and_folder_and_nothing_else() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("view.json");
        let mut view = crate::viewstate::ViewState::default();
        let added = add(&mut view.terminals, "/srv/shop", "/home/sam");
        view.save(&path).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        let loaded = crate::viewstate::ViewState::load(&path);
        assert_eq!(loaded.terminals, [added]);
        assert!(text.contains("/srv/shop"));
        // A file of an older version has no terminals.
        std::fs::write(&path, r#"{"window_width": 900}"#).unwrap();
        assert!(crate::viewstate::ViewState::load(&path)
            .terminals
            .is_empty());
    }

    #[test]
    fn a_page_shows_a_gone_folder_instead_of_starting_and_an_ended_shell_offers_start_again() {
        assert_eq!(view(Run::NotStarted, true), View::Start);
        assert_eq!(view(Run::NotStarted, false), View::FolderGone);
        assert_eq!(view(Run::Ended, true), View::Ended);
        assert_eq!(view(Run::Ended, false), View::FolderGone);
        // A shell that runs is not taken away by its folder going.
        assert_eq!(view(Run::Running, false), View::Terminal);
        let dir = tempfile::tempdir().unwrap();
        assert!(folder_there(dir.path().to_str().unwrap()));
        let gone = dir.path().join("gone");
        assert!(!folder_there(gone.to_str().unwrap()));
        assert!(!gone.exists(), "nothing is created");
    }

    #[test]
    fn the_shell_is_the_owners_login_shell() {
        assert_eq!(shell_argv(Some("/usr/bin/zsh")), ["/usr/bin/zsh", "-l"]);
        assert_eq!(shell_argv(None), ["/bin/sh", "-l"]);
        assert_eq!(shell_argv(Some("")), ["/bin/sh", "-l"]);
        assert_eq!(shell_argv(Some("zsh")), ["/bin/sh", "-l"], "not a path");
    }

    fn vars(list: &[(&str, &str)]) -> Vec<(String, String)> {
        list.iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn the_shell_has_no_variable_of_switchyard_but_its_socket_and_none_of_the_outer_terminal() {
        let env = shell_environment(
            &vars(&[
                ("PATH", "/usr/bin"),
                ("AWS_PROFILE", "mine"),
                ("SWITCHYARD_SOCKET", "/run/user/1000/switchyard.sock"),
                ("SWITCHYARD_DATA_DIR", "/x"),
                ("SWITCHYARD_CLIENT_ID", "client"),
                ("TERM", "xterm-kitty"),
                ("COLORTERM", "24bit"),
            ]),
            7603,
        );
        assert!(env.contains(&"SWITCHYARD_SOCKET=/run/user/1000/switchyard.sock".to_string()));
        assert!(!env
            .iter()
            .any(|e| e.starts_with("SWITCHYARD_D") || e.starts_with("SWITCHYARD_C")));
        assert!(
            env.contains(&"AWS_PROFILE=mine".to_string()),
            "the owner's own is kept"
        );
        assert!(env.contains(&"TERM=xterm-256color".to_string()));
        assert!(!env
            .iter()
            .any(|e| e.contains("kitty") || e == "COLORTERM=24bit"));
        assert!(env.contains(&"VTE_VERSION=7603".to_string()));
    }

    #[test]
    fn an_app_opened_from_an_agents_terminal_gives_the_shell_none_of_that_agents_credentials() {
        let env = shell_environment(
            &vars(&[
                ("SWITCHYARD_SESSION_ID", "ag-1"),
                ("SWITCHYARD_SOCKET", "/run/agent.sock"),
                ("AWS_CONFIG_FILE", "/private/aws-config"),
                ("GITHUB_TOKEN", "t"),
                ("HOME", "/home/sam"),
                ("PATH", "/usr/bin"),
                ("DISPLAY", ":0"),
                ("XDG_DATA_DIRS", "/usr/share"),
                ("DBUS_SESSION_BUS_ADDRESS", "unix:path=/run/bus"),
                ("TERM", "dumb"),
                ("COLORTERM", "24bit"),
            ]),
            7603,
        );
        // The terminal's own, once, whatever the agent's terminal said.
        let of = |name: &str| {
            env.iter()
                .filter(|e| e.starts_with(name))
                .collect::<Vec<_>>()
        };
        assert_eq!(of("TERM="), ["TERM=xterm-256color"]);
        assert_eq!(of("COLORTERM="), ["COLORTERM=truecolor"]);
        for gone in ["SWITCHYARD_SESSION_ID", "AWS_CONFIG_FILE", "GITHUB_TOKEN"] {
            assert!(!env.iter().any(|e| e.starts_with(gone)), "{gone}: {env:?}");
        }
        for kept in [
            "SWITCHYARD_SOCKET=/run/agent.sock",
            "HOME=/home/sam",
            "PATH=/usr/bin",
            "DISPLAY=:0",
            "XDG_DATA_DIRS=/usr/share",
            "DBUS_SESSION_BUS_ADDRESS=unix:path=/run/bus",
        ] {
            assert!(env.contains(&kept.to_string()), "{kept}");
        }
    }

    #[test]
    fn the_shell_is_started_by_a_program_that_unsets_names_and_no_value_is_on_its_command_line() {
        let app = vars(&[
            ("HOME", "/home/sam"),
            ("GITHUB_TOKEN", "s3cret"),
            ("SWITCHYARD_SESSION_ID", "ag-1"),
        ]);
        let argv = unsetting_the_rest(
            &app,
            &["HOME=/home/sam".to_string()],
            &shell_argv(Some("/usr/bin/zsh")),
        );
        assert_eq!(
            argv,
            [
                "/usr/bin/env",
                "-u",
                "GITHUB_TOKEN",
                "-u",
                "SWITCHYARD_SESSION_ID",
                "/usr/bin/zsh",
                "-l"
            ]
        );
        assert!(!argv.iter().any(|a| a.contains("s3cret")));
    }

    #[test]
    fn closing_asks_unless_it_is_known_that_nothing_runs() {
        assert!(close_asks(Some(true)));
        assert!(close_asks(None));
        assert!(!close_asks(Some(false)));
    }

    #[test]
    fn a_program_in_the_background_or_stopped_counts_as_running_in_the_shell() {
        // pid (comm) state ppid pgrp session ...: the shell is 812 and leads session 812.
        let shell = "812 (zsh) S 800 812 812 34816 812 4194560 1";
        let dev_server = "9120 (node) S 812 9120 812 34816 812 4194560 1";
        let stopped_editor = "9130 (vim) T 812 9130 812 34816 812 4194560 1";
        let other_session = "9140 (sleep) S 1 9140 9140 0 -1 4194560 1";
        let dead = "9150 (sh) Z 812 9150 812 34816 812 4194560 1";
        let with = |list: &[&'static str]| background_runs(Some(list.iter().copied()), 812);
        assert_eq!(with(&[shell, other_session, dead]), Some(false));
        assert_eq!(with(&[shell, dev_server]), Some(true));
        assert_eq!(with(&[shell, stopped_editor]), Some(true));
        assert_eq!(background_runs(None::<Vec<&str>>, 812), None);
        // Whichever says yes wins; an unreadable half with a no from the other is not a no.
        assert_eq!(busy(Some(false), Some(true)), Some(true));
        assert_eq!(busy(None, Some(true)), Some(true));
        assert_eq!(busy(Some(false), Some(false)), Some(false));
        assert_eq!(busy(Some(false), None), None);
        assert_eq!(busy(None, Some(false)), None);
    }

    #[test]
    fn a_program_runs_when_the_terminal_belongs_to_another_group_than_the_shell() {
        // pid (comm) state ppid pgrp session tty tpgid ...; the name may hold spaces and brackets.
        let idle = "812 (zsh) S 800 812 812 34816 812 4194560 1";
        let busy = "812 (zsh) S 800 812 812 34816 9120 4194560 1";
        let odd = "812 (my (odd) sh) S 800 812 812 34816 9120 4194560 1";
        assert_eq!(program_runs(idle), Some(false));
        assert_eq!(program_runs(busy), Some(true));
        assert_eq!(program_runs(odd), Some(true));
        assert_eq!(program_runs("812 (zsh"), None);
        assert_eq!(program_runs(""), None);
    }
}
