//! Return: starts the app on a place. The place and the typed words travel in its
//! environment, never on its command line.

use std::ffi::OsString;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::Duration;

use switchyard_proto::{clean_text, Place};
use tokio::sync::oneshot;
use zbus::export::ordered_stream::OrderedStreamExt;
use zbus::proxy::MethodFlags;
use zbus::zvariant::{OwnedObjectPath, Value};
use zbus::Connection;

use crate::idle::Idle;

const OPEN: &str = "SWITCHYARD_OPEN";
const OPEN_TEXT: &str = "SWITCHYARD_OPEN_TEXT";
const TOKEN: &str = "XDG_ACTIVATION_TOKEN";
const TOKEN_MOST: usize = 512;
/// Where the packages put the app.
const INSTALLED_APP: &str = "/usr/bin/switchyard";
/// How long systemd has to make the scope. Longer is taken as no.
const CONFIRM_WITHIN: Duration = Duration::from_secs(10);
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

/// A release build starts the installed app by its full path and nothing else: D-Bus starts
/// the helper with the session's environment, and neither a `PATH` nor a variable there may
/// make Return run another program. Debug builds, which the tests and the update test run,
/// take a stand-in from `SWITCHYARD_LAUNCHER_APP` or else the `switchyard` on the `PATH`.
fn program(debug: bool, stand_in: Option<OsString>) -> OsString {
    if !debug {
        return INSTALLED_APP.into();
    }
    stand_in
        .filter(|p| !p.is_empty())
        .unwrap_or_else(|| "switchyard".into())
}

pub fn command(place: &Place, text: Option<&str>, token: Option<&str>) -> Launch {
    let stand_in = std::env::var_os("SWITCHYARD_LAUNCHER_APP");
    let program = program(cfg!(debug_assertions), stand_in);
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

/// Starts the app and does not wait, neither for it nor for systemd.
///
/// dbus-broker starts each service in a unit of its own. Version 37 leaves alone what is still
/// in the unit when the helper exits (`KillMode=process`), but systemd's default would end it,
/// and with it the app and its agents. So the app gets a scope of its own, and until that scope
/// is known to be there the helper stays for as long as the app runs.
pub fn start(launch: Launch, connection: &Connection, idle: &Arc<Idle>) {
    let Some((pid, mut exited)) = spawn(&launch) else {
        return;
    };
    // taken before Return is answered, so that the helper cannot leave in between
    let pin = idle.pin();
    let connection = connection.clone();
    tokio::spawn(async move {
        let _pin = pin;
        let scoped = tokio::select! {
            _ = &mut exited => true,
            scoped = own_scope(&connection, pid) => scoped,
        };
        if !scoped {
            let _ = exited.await;
        }
    });
}

/// The app's process id, and what tells when it has ended.
fn spawn(launch: &Launch) -> Option<(u32, oneshot::Receiver<()>)> {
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
            let (ended, exited) = oneshot::channel();
            std::thread::spawn(move || {
                let _ = child.wait();
                let _ = ended.send(());
            });
            Some((pid, exited))
        }
        Err(e) => {
            eprintln!("switchyard-launcher: the app could not be started: {e}");
            None
        }
    }
}

/// Moves the app into a scope of its own. `true` only when systemd says that the job ended
/// well: the reply to the request says no more than that it was queued.
async fn own_scope(connection: &Connection, pid: u32) -> bool {
    let asked = async {
        let systemd = zbus::Proxy::new(
            connection,
            "org.freedesktop.systemd1",
            "/org/freedesktop/systemd1",
            "org.freedesktop.systemd1.Manager",
        )
        .await?;
        // listening before asking: the job may end before the reply is here
        let mut ended = systemd.receive_signal("JobRemoved").await?;
        let flags = MethodFlags::NoAutoStart;
        // systemd tells of jobs only those who subscribed; an error here shows below
        let _ = systemd
            .call_with_flags::<_, _, ()>("Subscribe", flags.into(), &())
            .await;
        let name = format!("app-com.rcsslabs.switchyard-{pid}.scope");
        let properties = [
            ("PIDs", Value::from(vec![pid])),
            ("CollectMode", Value::from("inactive-or-failed")),
        ];
        let others: [(&str, Vec<(&str, Value)>); 0] = [];
        let job = systemd
            .call_with_flags::<_, _, OwnedObjectPath>(
                "StartTransientUnit",
                flags.into(),
                &(name, "fail", &properties[..], &others[..]),
            )
            .await?;
        while let Some(signal) = ended.next().await {
            let (_, path, _, result): (u32, OwnedObjectPath, String, String) =
                signal.body().deserialize()?;
            if job.as_ref() == Some(&path) {
                return Ok(result == "done");
            }
        }
        Ok::<_, zbus::Error>(false)
    };
    matches!(
        tokio::time::timeout(CONFIRM_WITHIN, asked).await,
        Ok(Ok(true))
    )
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
