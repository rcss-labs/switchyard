//! What the app does with the updater's `UpdateStatus` (docs/api.md, "Updates"): decode it
//! tolerantly, decide what the banner says, and decide when the app restarts itself after Core
//! was replaced. No GTK here, so every decision can be tested.

use serde_json::Value;
use std::path::Path;
use std::time::{Duration, Instant};
use switchyard_proto::{UpdatePhase, UpdateStatus};

/// How long a lost connection during "installing" reads as "restarting" before it reads as a problem.
pub const RESTART_GRACE: Duration = Duration::from_secs(90);

const KNOWN_PHASES: [&str; 4] = ["idle", "checking", "downloading", "installing"];

/// Fixes what the shared types would refuse: an unknown or missing phase counts as `idle`, an
/// offer without a version is no offer, a missing Core version is empty, progress stops at 100.
fn tolerate_status(value: &mut Value) {
    let Some(object) = value.as_object_mut() else {
        return;
    };
    let known = object
        .get("phase")
        .and_then(Value::as_str)
        .is_some_and(|p| KNOWN_PHASES.contains(&p));
    if !known {
        object.insert("phase".into(), Value::String("idle".into()));
    }
    if !object.get("current_version").is_some_and(|v| v.is_string()) {
        object.insert("current_version".into(), Value::String(String::new()));
    }
    let offer_ok = object
        .get("available")
        .and_then(|a| a.get("version"))
        .and_then(Value::as_str)
        .is_some_and(|v| !v.is_empty());
    if !offer_ok {
        object.insert("available".into(), Value::Null);
    }
    match object.get("progress").and_then(Value::as_f64) {
        Some(p) => {
            object.insert("progress".into(), Value::from(p.clamp(0.0, 100.0) as u8));
        }
        None => {
            object.remove("progress");
        }
    }
}

/// Decodes the answer of `updates.*` or the data of `update_changed`.
pub fn decode_status(mut value: Value) -> Result<UpdateStatus, String> {
    tolerate_status(&mut value);
    serde_json::from_value(value).map_err(|e| e.to_string())
}

/// Applied to the `params` of a pushed `event` before it is decoded.
pub fn tolerate_event(params: &mut Value) {
    if params.get("type").and_then(Value::as_str) == Some("update_changed") {
        if let Some(data) = params.get_mut("data") {
            tolerate_status(data);
        }
    }
}

fn numbers(version: &str) -> Option<([u64; 3], bool)> {
    let version = version.trim().trim_start_matches('v');
    let version = version.split('+').next()?;
    let (core, pre) = match version.split_once('-') {
        Some((core, _)) => (core, true),
        None => (version, false),
    };
    let mut out = [0u64; 3];
    let mut parts = core.split('.');
    for slot in out.iter_mut() {
        match parts.next() {
            Some(p) => *slot = p.parse().ok()?,
            None => break,
        }
    }
    if parts.next().is_some() {
        return None;
    }
    Some((out, pre))
}

/// True when `candidate` is a higher version than `than`, compared as numbers (0.10.0 is newer than
/// 0.9.0) and with a pre-release below its release. A version that cannot be read is never newer.
pub fn version_newer(candidate: &str, than: &str) -> bool {
    let (Some((a, a_pre)), Some((b, b_pre))) = (numbers(candidate), numbers(than)) else {
        return false;
    };
    a > b || (a == b && b_pre && !a_pre)
}

/// A link is only offered when it is https, because the text behind it is untrusted.
pub fn https_url(url: &str) -> Option<String> {
    let url = url.trim();
    (url.starts_with("https://")
        && url.len() > "https://".len()
        && !url.contains(char::is_whitespace))
    .then(|| url.to_string())
}

/// What the person sees about an update, from the status and what they did in this run.
#[derive(Debug, Clone, PartialEq)]
pub enum Banner {
    Available {
        version: String,
        release_url: Option<String>,
    },
    Downloading {
        version: String,
        percent: Option<u8>,
    },
    Installing {
        version: String,
    },
    Failed {
        version: String,
        error: String,
        release_url: Option<String>,
    },
    /// This copy cannot update itself; `reason` says why.
    Blocked {
        version: String,
        reason: String,
        release_url: Option<String>,
    },
    /// Core is newer than this app: the app's files were replaced too, so it must be started again.
    Updated {
        version: String,
    },
}

impl Banner {
    /// The sentence the banner and Settings show.
    pub fn message(&self) -> String {
        match self {
            Banner::Available { version, .. } => format!("Switchyard {version} is available"),
            Banner::Downloading {
                version,
                percent: Some(p),
            } => format!("Downloading Switchyard {version}: {p}%"),
            Banner::Downloading { version, .. } => format!("Downloading Switchyard {version}..."),
            Banner::Installing { .. } => "Installing... Your system asks for your password.".into(),
            Banner::Failed { version, error, .. } => {
                format!("Switchyard {version} was not installed. {error}")
            }
            Banner::Blocked {
                version, reason, ..
            } => format!("Switchyard {version} is available. {reason}"),
            Banner::Updated { version } => format!("Switchyard was updated to {version}"),
        }
    }

    /// While an update runs the buttons stay but cannot be pressed.
    pub fn is_busy(&self) -> bool {
        matches!(self, Banner::Downloading { .. } | Banner::Installing { .. })
    }
}

/// "Last checked" for Settings.
pub fn last_checked_text(status: &UpdateStatus, now: chrono::DateTime<chrono::Utc>) -> String {
    match status.last_checked {
        Some(then) => crate::viewmodel::relative_time(then, now),
        None => "Not yet".into(),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateMenuAction {
    /// Bring the window up on the update message.
    Show,
    Restart,
}

/// The tray entry: a label, and what it does when chosen (nothing while busy).
#[derive(Debug, Clone, PartialEq)]
pub struct UpdateMenuEntry {
    pub label: String,
    pub action: Option<UpdateMenuAction>,
}

/// What this run of the app knows and did about updates. Not saved, except `relaunched_for`.
#[derive(Debug, Clone, PartialEq)]
pub struct UpdateUi {
    /// The version of this app, as built.
    pub app_version: String,
    /// The owner pressed "Update Now" in this run.
    pub pressed_install: bool,
    /// "Later": the offered version that is hidden until the app is started again.
    pub dismissed: Option<String>,
    /// Set when the connection dropped while Core was installing.
    pub restarting_since: Option<Instant>,
    /// The Core version the app already restarted itself for (kept between runs).
    pub relaunched_for: Option<String>,
}

/// The line at the foot of the sidebar: the version of the running app.
pub fn version_line() -> String {
    format!("Switchyard {}", env!("CARGO_PKG_VERSION"))
}

impl Default for UpdateUi {
    fn default() -> Self {
        UpdateUi {
            app_version: env!("CARGO_PKG_VERSION").to_string(),
            pressed_install: false,
            dismissed: None,
            restarting_since: None,
            relaunched_for: None,
        }
    }
}

impl UpdateUi {
    /// Core runs a newer version than this app.
    pub fn app_is_behind(&self, status: &UpdateStatus) -> bool {
        version_newer(&status.current_version, &self.app_version)
    }
}

pub fn banner_for(status: &UpdateStatus, ui: &UpdateUi, ignore_later: bool) -> Option<Banner> {
    let offer = status.available.as_ref();
    let release_url = offer.and_then(|a| https_url(&a.url));
    match (status.phase, offer) {
        (UpdatePhase::Downloading, Some(a)) => {
            return Some(Banner::Downloading {
                version: a.version.clone(),
                percent: status.progress,
            })
        }
        (UpdatePhase::Installing, Some(a)) => {
            return Some(Banner::Installing {
                version: a.version.clone(),
            })
        }
        _ => {}
    }
    if ui.app_is_behind(status) {
        return Some(Banner::Updated {
            version: status.current_version.clone(),
        });
    }
    let offer = offer?;
    if !ignore_later && ui.dismissed.as_deref() == Some(offer.version.as_str()) {
        return None;
    }
    let version = offer.version.clone();
    Some(
        if let Some(reason) = status.blocker.clone().filter(|b| !b.trim().is_empty()) {
            Banner::Blocked {
                version,
                reason,
                release_url,
            }
        } else if let Some(error) = status.error.clone().filter(|e| !e.trim().is_empty()) {
            Banner::Failed {
                version,
                error,
                release_url,
            }
        } else {
            Banner::Available {
                version,
                release_url,
            }
        },
    )
}

pub fn menu_entry_for(status: &UpdateStatus, ui: &UpdateUi) -> Option<UpdateMenuEntry> {
    let entry = |label: String, action| Some(UpdateMenuEntry { label, action });
    match banner_for(status, ui, true)? {
        Banner::Available { version, .. }
        | Banner::Failed { version, .. }
        | Banner::Blocked { version, .. } => entry(
            format!("Update available: {version}"),
            Some(UpdateMenuAction::Show),
        ),
        Banner::Downloading { .. } | Banner::Installing { .. } => {
            entry("Updating Switchyard...".into(), None)
        }
        Banner::Updated { version } => entry(
            format!("Restart Switchyard (updated to {version})"),
            Some(UpdateMenuAction::Restart),
        ),
    }
}

/// True while the connection is gone because Core is installing an update.
pub fn is_restarting(ui: &UpdateUi, now: Instant) -> bool {
    ui.restarting_since
        .is_some_and(|since| now.saturating_duration_since(since) < RESTART_GRACE)
}

/// The Core version to restart the app for, when the owner pressed "Update Now" in this run, Core
/// now runs a newer version than the app, and the app did not already restart for that version.
pub fn relaunch_target(status: &UpdateStatus, ui: &UpdateUi) -> Option<String> {
    (ui.pressed_install
        && ui.app_is_behind(status)
        && ui.relaunched_for.as_deref() != Some(status.current_version.as_str()))
    .then(|| status.current_version.clone())
}

/// `/proc/self/exe` of a replaced file reads "/usr/bin/x (deleted)": the path of the new file is
/// the same without the suffix.
pub fn without_deleted_suffix(path: &Path) -> std::path::PathBuf {
    let text = path.to_string_lossy();
    match text.strip_suffix(" (deleted)") {
        Some(clean) => std::path::PathBuf::from(clean),
        None => path.to_path_buf(),
    }
}

/// The detached helper that starts the app again once this process has exited. GApplication would
/// hand a second start to the running one, so the new start waits until the old process is gone
/// (at most about 15 seconds). Path and pid are arguments, never part of the script text.
pub fn relaunch_command(exe: &Path, pid: u32) -> (String, Vec<String>) {
    let script = "pid=$1; n=0; \
        while kill -0 \"$pid\" 2>/dev/null && [ \"$n\" -lt 150 ]; do n=$((n+1)); sleep 0.1; done; \
        shift; exec \"$@\"";
    (
        "sh".into(),
        vec![
            "-c".into(),
            script.into(),
            "switchyard-relaunch".into(),
            pid.to_string(),
            exe.to_string_lossy().into_owned(),
        ],
    )
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_foot_of_the_sidebar_names_the_version_of_the_running_app() {
        let line = version_line();
        let version = line
            .strip_prefix("Switchyard ")
            .expect("starts with the name");
        assert_eq!(version, env!("CARGO_PKG_VERSION"));
        assert!(version.chars().next().unwrap().is_ascii_digit());
    }

    use super::*;
    use chrono::Utc;
    use serde_json::json;
    use switchyard_proto::AvailableUpdate;

    fn offer(version: &str) -> AvailableUpdate {
        AvailableUpdate {
            version: version.into(),
            notes: "- faster".into(),
            url: "https://github.com/rcss-labs/switchyard/releases/tag/v0.2.0".into(),
            published_at: Some(Utc::now()),
            size: 1000,
        }
    }

    fn status(current: &str, available: Option<&str>) -> UpdateStatus {
        UpdateStatus {
            current_version: current.into(),
            available: available.map(offer),
            ..Default::default()
        }
    }

    fn ui(app: &str) -> UpdateUi {
        UpdateUi {
            app_version: app.into(),
            ..Default::default()
        }
    }

    #[test]
    fn an_unknown_phase_decodes_as_idle_and_missing_fields_get_defaults() {
        let s = decode_status(json!({"current_version": "0.1.0", "phase": "verifying"})).unwrap();
        assert_eq!(s.phase, UpdatePhase::Idle);
        let s = decode_status(json!({})).unwrap();
        assert_eq!(s, UpdateStatus::default());
        let s = decode_status(json!({"current_version": "0.1.0", "available": {"notes": "x"}}))
            .unwrap();
        assert!(
            s.available.is_none(),
            "an offer without a version is no offer"
        );
        let s = decode_status(json!({"current_version": "0.1.0", "progress": 250})).unwrap();
        assert_eq!(s.progress, Some(100));
        let s = decode_status(json!({
            "current_version": "0.1.0", "phase": "downloading", "progress": 40,
            "available": {"version": "0.2.0"}, "extra": true
        }))
        .unwrap();
        assert_eq!(s.phase, UpdatePhase::Downloading);
        assert_eq!(s.available.unwrap().url, "");
    }

    #[test]
    fn a_pushed_update_with_an_unknown_phase_can_still_be_decoded() {
        let mut params = json!({"type": "update_changed", "data": {"current_version": "0.1.0", "phase": "rebooting"}});
        tolerate_event(&mut params);
        let event: switchyard_proto::Event = serde_json::from_value(params).unwrap();
        assert!(
            matches!(event, switchyard_proto::Event::UpdateChanged(s) if s.phase == UpdatePhase::Idle)
        );
    }

    #[test]
    fn versions_compare_as_numbers() {
        assert!(version_newer("0.2.0", "0.1.0"));
        assert!(version_newer("0.10.0", "0.9.0"));
        assert!(version_newer("1.0.0", "0.99.99"));
        assert!(version_newer("v0.2.0", "0.1.0"));
        assert!(!version_newer("0.1.0", "0.1.0"));
        assert!(!version_newer("0.1.0", "0.2.0"));
        assert!(version_newer("0.2.0", "0.2.0-rc.1"));
        assert!(!version_newer("0.2.0-rc.1", "0.2.0"));
        assert!(!version_newer("0.2.0+build5", "0.2.0"));
        assert!(!version_newer("", "0.1.0"));
        assert!(!version_newer("unknown", "0.1.0"));
        assert!(!version_newer("0.2.0-fake", "0.2.0"));
    }

    #[test]
    fn only_https_links_are_offered() {
        assert!(https_url("https://example.com/r").is_some());
        assert!(https_url("http://example.com/r").is_none());
        assert!(https_url("javascript:alert(1)").is_none());
        assert!(https_url("file:///etc/passwd").is_none());
        assert!(https_url("https://").is_none());
        assert!(https_url("").is_none());
        assert!(https_url("https://a.com/ b").is_none());
    }

    #[test]
    fn nothing_is_shown_without_an_offer_and_an_offer_is_shown_quietly() {
        assert_eq!(
            banner_for(&status("0.1.0", None), &ui("0.1.0"), false),
            None
        );
        assert_eq!(
            banner_for(&status("0.1.0", Some("0.2.0")), &ui("0.1.0"), false),
            Some(Banner::Available {
                version: "0.2.0".into(),
                release_url: Some(
                    "https://github.com/rcss-labs/switchyard/releases/tag/v0.2.0".into()
                ),
            })
        );
    }

    #[test]
    fn a_release_page_that_is_not_https_is_left_out() {
        let mut s = status("0.1.0", Some("0.2.0"));
        s.available.as_mut().unwrap().url = "http://example.com".into();
        assert!(matches!(
            banner_for(&s, &ui("0.1.0"), false),
            Some(Banner::Available {
                release_url: None,
                ..
            })
        ));
    }

    #[test]
    fn progress_then_installing_then_failure_then_blocker() {
        let mut s = status("0.1.0", Some("0.2.0"));
        s.phase = UpdatePhase::Downloading;
        s.progress = Some(42);
        assert_eq!(
            banner_for(&s, &ui("0.1.0"), false),
            Some(Banner::Downloading {
                version: "0.2.0".into(),
                percent: Some(42)
            })
        );
        s.phase = UpdatePhase::Installing;
        assert_eq!(
            banner_for(&s, &ui("0.1.0"), false),
            Some(Banner::Installing {
                version: "0.2.0".into()
            })
        );
        s.phase = UpdatePhase::Idle;
        s.error = Some("The password prompt was cancelled.".into());
        assert!(matches!(
            banner_for(&s, &ui("0.1.0"), false),
            Some(Banner::Failed { error, .. }) if error == "The password prompt was cancelled."
        ));
        s.blocker = Some("This is a developer build.".into());
        assert!(matches!(
            banner_for(&s, &ui("0.1.0"), false),
            Some(Banner::Blocked { reason, .. }) if reason == "This is a developer build."
        ));
    }

    #[test]
    fn later_hides_that_version_but_not_a_newer_one_or_a_running_update() {
        let mut state = ui("0.1.0");
        state.dismissed = Some("0.2.0".into());
        let mut s = status("0.1.0", Some("0.2.0"));
        assert_eq!(banner_for(&s, &state, false), None);
        assert!(
            menu_entry_for(&s, &state).is_some(),
            "the tray still offers it"
        );
        s.available = Some(offer("0.3.0"));
        assert!(banner_for(&s, &state, false).is_some());
        s.phase = UpdatePhase::Downloading;
        s.available = Some(offer("0.2.0"));
        assert!(matches!(
            banner_for(&s, &state, false),
            Some(Banner::Downloading { .. })
        ));
    }

    #[test]
    fn a_newer_core_than_the_app_says_it_was_updated() {
        assert_eq!(
            banner_for(&status("0.2.0", None), &ui("0.1.0"), false),
            Some(Banner::Updated {
                version: "0.2.0".into()
            })
        );
        assert_eq!(
            banner_for(&status("0.2.0", None), &ui("0.2.0"), false),
            None
        );
        assert_eq!(
            banner_for(&status("0.1.0", None), &ui("0.2.0"), false),
            None
        );
    }

    #[test]
    fn the_tray_entry_follows_the_banner() {
        let entry = menu_entry_for(&status("0.1.0", Some("0.2.0")), &ui("0.1.0")).unwrap();
        assert_eq!(entry.label, "Update available: 0.2.0");
        assert_eq!(entry.action, Some(UpdateMenuAction::Show));
        let mut busy = status("0.1.0", Some("0.2.0"));
        busy.phase = UpdatePhase::Downloading;
        assert_eq!(menu_entry_for(&busy, &ui("0.1.0")).unwrap().action, None);
        let done = menu_entry_for(&status("0.2.0", None), &ui("0.1.0")).unwrap();
        assert_eq!(done.action, Some(UpdateMenuAction::Restart));
        assert_eq!(menu_entry_for(&status("0.1.0", None), &ui("0.1.0")), None);
    }

    #[test]
    fn the_messages_are_short_plain_sentences() {
        let mut s = status("0.1.0", Some("0.2.0"));
        let message = |s: &UpdateStatus| banner_for(s, &ui("0.1.0"), false).unwrap().message();
        assert_eq!(message(&s), "Switchyard 0.2.0 is available");
        s.phase = UpdatePhase::Downloading;
        s.progress = Some(42);
        assert_eq!(message(&s), "Downloading Switchyard 0.2.0: 42%");
        s.progress = None;
        assert_eq!(message(&s), "Downloading Switchyard 0.2.0...");
        s.phase = UpdatePhase::Installing;
        assert_eq!(
            message(&s),
            "Installing... Your system asks for your password."
        );
        s.phase = UpdatePhase::Idle;
        s.error = Some("The password prompt was cancelled.".into());
        assert_eq!(
            message(&s),
            "Switchyard 0.2.0 was not installed. The password prompt was cancelled."
        );
        assert_eq!(
            banner_for(&status("0.2.0", None), &ui("0.1.0"), false)
                .unwrap()
                .message(),
            "Switchyard was updated to 0.2.0"
        );
    }

    #[test]
    fn last_checked_reads_as_a_relative_time_or_not_yet() {
        let now = Utc::now();
        let mut s = status("0.1.0", None);
        assert_eq!(last_checked_text(&s, now), "Not yet");
        s.last_checked = Some(now - chrono::Duration::minutes(5));
        assert_eq!(last_checked_text(&s, now), "5 min ago");
    }

    #[test]
    fn a_lost_connection_reads_as_restarting_for_about_ninety_seconds() {
        let start = Instant::now();
        let mut state = ui("0.1.0");
        assert!(!is_restarting(&state, start));
        state.restarting_since = Some(start);
        assert!(is_restarting(&state, start + Duration::from_secs(5)));
        assert!(is_restarting(&state, start + Duration::from_secs(89)));
        assert!(!is_restarting(&state, start + Duration::from_secs(91)));
    }

    #[test]
    fn the_app_restarts_itself_only_after_it_started_the_update_and_only_once_per_version() {
        let s = status("0.2.0", None);
        let mut state = ui("0.1.0");
        assert_eq!(
            relaunch_target(&s, &state),
            None,
            "the owner did not press Update Now here"
        );
        state.pressed_install = true;
        assert_eq!(relaunch_target(&s, &state), Some("0.2.0".into()));
        state.relaunched_for = Some("0.2.0".into());
        assert_eq!(
            relaunch_target(&s, &state),
            None,
            "already restarted for 0.2.0"
        );
        state.relaunched_for = Some("0.1.5".into());
        assert_eq!(relaunch_target(&s, &state), Some("0.2.0".into()));
        assert_eq!(
            relaunch_target(&status("0.1.0", None), &state),
            None,
            "Core did not change"
        );
    }

    #[test]
    fn a_replaced_executable_keeps_its_path() {
        assert_eq!(
            without_deleted_suffix(Path::new("/usr/bin/switchyard (deleted)")),
            Path::new("/usr/bin/switchyard")
        );
        assert_eq!(
            without_deleted_suffix(Path::new("/usr/bin/switchyard")),
            Path::new("/usr/bin/switchyard")
        );
    }

    #[test]
    fn the_restart_helper_gets_the_path_as_an_argument_not_inside_the_script() {
        let (program, args) = relaunch_command(Path::new("/opt/it's $(bad)/switchyard"), 4242);
        assert_eq!(program, "sh");
        assert_eq!(args[0], "-c");
        assert!(!args[1].contains("bad") && !args[1].contains("4242"));
        assert!(args[1].contains("kill -0"));
        assert_eq!(&args[3..], ["4242", "/opt/it's $(bad)/switchyard"]);
    }
}
