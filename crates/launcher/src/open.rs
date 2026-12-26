//! Return: starts the app on a place. The place and the typed words travel in its
//! environment, never on its command line.

use std::ffi::OsString;
use std::process::{Command, Stdio};
use std::time::Duration;

use switchyard_proto::{clean_text, Place};
use zbus::proxy::MethodFlags;
use zbus::zvariant::{OwnedObjectPath, Value};
use zbus::Connection;

const OPEN: &str = "SWITCHYARD_OPEN";
const OPEN_TEXT: &str = "SWITCHYARD_OPEN_TEXT";
const TOKEN: &str = "XDG_ACTIVATION_TOKEN";
const TOKEN_MOST: usize = 512;
/// How long systemd has to answer.
const SCOPE_WITHIN: Duration = Duration::from_millis(500);
/// The helper's own values of these are of another time, or are about the helper itself.
const NOT_FOR_THE_APP: [&str; 12] = [
    OPEN,
    OPEN_TEXT,
    TOKEN,
    "DESKTOP_STARTUP_ID",
    "DBUS_STARTER_ADDRESS",
    "DBUS_STARTER_BUS_TYPE",
    "INVOCATION_ID",
    "JOURNAL_STREAM",
    "SWITCHYARD_LAUNCHER_APP",
    "SWITCHYARD_LAUNCHER_IDLE_MS",
    "SWITCHYARD_LAUNCHER_KEEP_MS",
    "SWITCHYARD_LAUNCHER_FORGET_MS",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Launch {
    pub program: OsString,
    pub env: Vec<(&'static str, String)>,
}

fn program(_debug: bool, _stand_in: Option<OsString>) -> OsString {
    OsString::new()
}

pub fn command(place: &Place, text: Option<&str>, token: Option<&str>) -> Launch {
    let program = std::env::var_os("SWITCHYARD_LAUNCHER_APP")
        .filter(|p| !p.is_empty())
        .unwrap_or_else(|| "switchyard".into());
    let mut env = vec![(OPEN, place.to_string())];
    if *place == Place::New {
        let text = text.map(clean_text).filter(|t| !t.is_empty());
        env.extend(text.map(|t| (OPEN_TEXT, t)));
    }
    let token = token.filter(|t| {
        (1..=TOKEN_MOST).contains(&t.len()) && t.bytes().all(|b| (b' '..=b'~').contains(&b))
    });
    env.extend(token.map(|t| (TOKEN, t.to_string())));
    Launch { program, env }
}

fn process(launch: &Launch) -> Command {
    let mut command = Command::new(&launch.program);
    for name in NOT_FOR_THE_APP {
        command.env_remove(name);
    }
    for (name, _) in std::env::vars_os() {
        if name.to_string_lossy().starts_with("SWITCHYARD_LAUNCHER_") {
            command.env_remove(name);
        }
    }
    command.envs(launch.env.iter().map(|(n, v)| (n, v)));
    command
}

/// Starts the app, does not wait for it, and moves it out of the helper's unit.
pub async fn start(launch: Launch, connection: &Connection) {
    if let Some(pid) = spawn(&launch) {
        own_scope(connection, pid).await;
    }
}

fn spawn(launch: &Launch) -> Option<u32> {
    use std::os::unix::process::CommandExt;

    let mut command = process(launch);
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0);
    // D-Bus starts the helper in `/`; the app is used to the home folder
    if let Some(home) = std::env::var_os("HOME") {
        if std::path::Path::new(&home).is_dir() {
            command.current_dir(home);
        }
    }
    match command.spawn() {
        // taken off the process table when it ends, as long as the helper lives
        Ok(mut child) => {
            let pid = child.id();
            std::thread::spawn(move || child.wait());
            Some(pid)
        }
        Err(e) => {
            eprintln!("switchyard-launcher: the app could not be started: {e}");
            None
        }
    }
}

/// Where the bus starts each service in a unit of its own (dbus-broker), systemd ends what
/// is left in the unit when the idle helper exits. So the app gets a scope of its own. Best
/// effort: without systemd on the bus there are no such units either.
async fn own_scope(connection: &Connection, pid: u32) {
    let asked = async {
        let systemd = zbus::Proxy::new(
            connection,
            "org.freedesktop.systemd1",
            "/org/freedesktop/systemd1",
            "org.freedesktop.systemd1.Manager",
        )
        .await?;
        let name = format!("app-com.rcsslabs.switchyard-{pid}.scope");
        let properties = [
            ("PIDs", Value::from(vec![pid])),
            ("CollectMode", Value::from("inactive-or-failed")),
        ];
        let others: [(&str, Vec<(&str, Value)>); 0] = [];
        systemd
            .call_with_flags::<_, _, OwnedObjectPath>(
                "StartTransientUnit",
                MethodFlags::NoAutoStart.into(),
                &(name, "fail", &properties[..], &others[..]),
            )
            .await
    };
    let _ = tokio::time::timeout(SCOPE_WITHIN, asked).await;
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsStr;

    fn value<'a>(launch: &'a Launch, name: &str) -> Option<&'a str> {
        launch
            .env
            .iter()
            .find(|(n, _)| *n == name)
            .map(|(_, v)| v.as_str())
    }

    #[test]
    fn the_started_app_has_no_arguments() {
        let launch = command(&Place::New, Some("--help; rm"), Some("t"));
        let process = process(&launch);
        assert_eq!(process.get_args().count(), 0);
        // what the helper itself was started with does not reach the app
        let envs: Vec<_> = process.get_envs().collect();
        let launch = command(&Place::Show, None, None);
        let bare = super::process(&launch);
        for name in [
            "SWITCHYARD_OPEN_TEXT",
            "XDG_ACTIVATION_TOKEN",
            "DBUS_STARTER_ADDRESS",
            "DBUS_STARTER_BUS_TYPE",
            "INVOCATION_ID",
            "JOURNAL_STREAM",
            "SWITCHYARD_LAUNCHER_APP",
            "SWITCHYARD_LAUNCHER_IDLE_MS",
            "SWITCHYARD_LAUNCHER_FORGET_MS",
            "SWITCHYARD_LAUNCHER_KEEP_MS",
        ] {
            assert!(
                bare.get_envs().any(|e| e == (OsStr::new(name), None)),
                "{name}"
            );
        }
        assert!(envs.contains(&(
            OsStr::new("SWITCHYARD_OPEN_TEXT"),
            Some(OsStr::new("--help; rm"))
        )));
    }

    #[test]
    fn a_release_build_starts_the_installed_app_and_no_other() {
        let other = Some(OsString::from("/tmp/other"));
        assert_eq!(program(false, other.clone()), "/usr/bin/switchyard");
        assert_eq!(program(false, None), "/usr/bin/switchyard");
        assert_eq!(program(true, other), "/tmp/other");
        assert_eq!(program(true, Some(OsString::new())), "switchyard");
        assert_eq!(program(true, None), "switchyard");
    }

    #[test]
    fn only_new_carries_a_text() {
        let launch = command(&Place::New, Some(" a\nb\u{7} "), None);
        assert_eq!(value(&launch, "SWITCHYARD_OPEN"), Some("new"));
        assert_eq!(value(&launch, "SWITCHYARD_OPEN_TEXT"), Some("a b"));
        let launch = command(&Place::New, Some("  "), None);
        assert_eq!(value(&launch, "SWITCHYARD_OPEN_TEXT"), None);
        for place in [Place::Agent("a".into()), Place::Show, Place::Questions] {
            let launch = command(&place, Some("words"), None);
            assert_eq!(value(&launch, "SWITCHYARD_OPEN"), Some(&*place.to_string()));
            assert_eq!(value(&launch, "SWITCHYARD_OPEN_TEXT"), None);
        }
    }

    #[test]
    fn a_token_that_is_no_token_is_dropped() {
        let long = "a".repeat(513);
        for bad in ["", "a\nb", "a\0", "é", long.as_str()] {
            let launch = command(&Place::Show, None, Some(bad));
            assert_eq!(value(&launch, "XDG_ACTIVATION_TOKEN"), None, "{bad:?}");
        }
        let most = "a".repeat(512);
        let launch = command(&Place::Show, None, Some(&most));
        assert_eq!(value(&launch, "XDG_ACTIVATION_TOKEN"), Some(&*most));
    }
}
