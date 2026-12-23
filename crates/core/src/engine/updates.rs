//! New versions: looks for them, downloads the package and hands it to the system's installer
//! (docs/api.md, "Updates"). The signature and the root helper's own checks live in
//! `switchyard_update`.

use super::{conflict, to_value, ApiResult, Engine};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use switchyard_proto::{AvailableUpdate, Event, NoticeKind, UpdatePhase, UpdateStatus};
use switchyard_update::manifest::{PackageCheck, MAX_MANIFEST_BYTES};
use switchyard_update::target::Installed;
use switchyard_update::{Manifest, PublicKey, Version, MANIFEST_FILE, SIGNATURE_FILE};
use tokio::io::AsyncWriteExt;

/// Asks the owner for their password and runs the helper as root.
#[derive(Debug, Clone, PartialEq)]
pub enum Elevate {
    /// macOS's own administrator dialog.
    MacDialog,
    /// polkit's dialog. Started as a unit of its own, because the package restarts Core's service.
    Polkit,
    /// Runs the helper as it is (tests).
    None,
}

#[derive(Debug, Clone)]
pub struct UpdateConfig {
    pub releases_url: String,
    pub key: Option<PublicKey>,
    pub current_version: String,
    /// How this copy was installed, or why it cannot update itself.
    pub installed: Result<Installed, String>,
    pub elevate: Elevate,
    /// Wait after start before the first background check, and between checks.
    pub first_check: Duration,
    pub check_interval: Duration,
    /// How long a finished installer may take to replace this process.
    pub restart_wait: Duration,
}

impl UpdateConfig {
    pub fn for_this_system() -> Self {
        let exe = std::env::current_exe()
            .and_then(std::fs::canonicalize)
            .unwrap_or_default();
        Self {
            releases_url: switchyard_update::RELEASES_URL.into(),
            key: PublicKey::built_in().ok(),
            current_version: env!("CARGO_PKG_VERSION").into(),
            installed: switchyard_update::target::detect(&exe),
            elevate: if cfg!(target_os = "macos") {
                Elevate::MacDialog
            } else {
                Elevate::Polkit
            },
            first_check: Duration::from_secs(30),
            check_interval: Duration::from_secs(6 * 3600),
            restart_wait: Duration::from_secs(60),
        }
    }
}

/// The release on offer, with the exact signed bytes the helper will check again.
#[derive(Clone)]
struct Offer {
    manifest: Manifest,
    bytes: Vec<u8>,
    signature: Vec<u8>,
}

#[derive(Default)]
pub(crate) struct UpdateState {
    status: Mutex<UpdateStatus>,
    offer: Mutex<Option<Offer>>,
}

const OFFLINE: &str =
    "Switchyard could not reach the release page. Check the network and try again.";

fn client(https_only: bool) -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .user_agent("switchyard")
        .https_only(https_only)
        .connect_timeout(Duration::from_secs(20))
        .read_timeout(Duration::from_secs(60))
        .build()
        .map_err(|e| e.without_url().to_string())
}

/// `None` when there is no such file, which is what a project without releases answers.
async fn fetch_small(http: &reqwest::Client, url: &str) -> Result<Option<Vec<u8>>, String> {
    let mut response = http.get(url).send().await.map_err(|_| OFFLINE)?;
    if response.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(None);
    }
    if !response.status().is_success() {
        return Err(format!(
            "The release page answered with an error ({}). Try again later.",
            response.status().as_u16()
        ));
    }
    let mut out = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| OFFLINE)? {
        if out.len() + chunk.len() > MAX_MANIFEST_BYTES as usize {
            return Err("The release list is too large to be genuine.".into());
        }
        out.extend_from_slice(&chunk);
    }
    Ok(Some(out))
}

/// The command that shows the password prompt and installs. `files` are manifest, signature and
/// package.
pub fn install_command(
    elevate: &Elevate,
    helper: &Path,
    files: [&Path; 3],
    version: &str,
) -> std::process::Command {
    use std::process::Command;
    let mut cmd = match elevate {
        Elevate::MacDialog => {
            let mut c = Command::new("/usr/bin/osascript");
            // The paths are arguments, quoted by AppleScript itself, never part of the script.
            for line in [
                "on run argv",
                "do shell script (quoted form of item 1 of argv) & \" \" & \
                 (quoted form of item 2 of argv) & \" \" & (quoted form of item 3 of argv) & \" \" & \
                 (quoted form of item 4 of argv) with prompt (item 5 of argv) \
                 with administrator privileges",
                "end run",
            ] {
                c.args(["-e", line]);
            }
            c
        }
        Elevate::Polkit => {
            let mut c = Command::new("systemd-run");
            c.args([
                "--user",
                "--quiet",
                "--collect",
                "--wait",
                "--pipe",
                "--unit=switchyard-update",
                "--",
                "pkexec",
            ]);
            c
        }
        Elevate::None => Command::new(helper),
    };
    if *elevate != Elevate::None {
        cmd.arg(helper);
    }
    cmd.args(files);
    if *elevate == Elevate::MacDialog {
        cmd.arg(format!("Switchyard wants to install version {version}."));
    }
    cmd
}

/// The owner's words for a failed installer. `output` is what it wrote to its log.
fn explain_failure(elevate: &Elevate, code: Option<i32>, output: &str) -> String {
    let cancelled = match elevate {
        Elevate::MacDialog => output.contains("(-128)"),
        Elevate::Polkit => code == Some(126),
        Elevate::None => false,
    };
    if cancelled {
        return "The update was cancelled. Nothing was changed.".into();
    }
    if *elevate == Elevate::Polkit && code == Some(127) {
        return "The system did not allow the update. An administrator's password is needed."
            .into();
    }
    let reason = output
        .lines()
        .rev()
        .find_map(|l| l.split_once("switchyard-update-helper: ").map(|(_, r)| r))
        .or_else(|| output.lines().rev().find(|l| !l.trim().is_empty()))
        .unwrap_or("no reason given");
    let reason: String = reason.trim().chars().take(300).collect();
    format!("The update could not be installed: {reason}")
}

impl Engine {
    fn updates_dir(&self) -> PathBuf {
        self.cfg.data_dir.join("updates")
    }

    pub(crate) fn update_status(&self) -> UpdateStatus {
        let mut status = self.updates.status.lock().unwrap().clone();
        status.current_version = self.cfg.updates.current_version.clone();
        status.blocker = self.cfg.updates.installed.clone().err();
        status
    }

    /// Changes the status and tells the clients when that made a difference.
    fn set_update(&self, change: impl FnOnce(&mut UpdateStatus)) {
        {
            let mut status = self.updates.status.lock().unwrap();
            let before = status.clone();
            change(&mut status);
            if *status == before {
                return;
            }
        }
        self.bus
            .publish(&Event::UpdateChanged(self.update_status()));
    }

    /// Takes the updater out of `idle`. False when it is busy.
    fn claim_update(&self, phase: UpdatePhase) -> bool {
        let mut claimed = false;
        self.set_update(|s| {
            if s.phase == UpdatePhase::Idle {
                claimed = true;
                s.phase = phase;
                s.error = None;
                s.progress = None;
            }
        });
        claimed
    }

    async fn find_release(&self) -> Result<Option<Offer>, String> {
        let cfg = &self.cfg.updates;
        let key = cfg
            .key
            .as_ref()
            .ok_or("This build has no release key, so it cannot check for updates.")?;
        let http = client(cfg.releases_url.starts_with("https://"))?;
        let url = |file: &str| format!("{}/latest/download/{file}", cfg.releases_url);
        let Some(bytes) = fetch_small(&http, &url(MANIFEST_FILE)).await? else {
            return Ok(None);
        };
        let signature = fetch_small(&http, &url(SIGNATURE_FILE))
            .await?
            .ok_or("The latest release is not signed, so it was ignored.")?;
        let manifest = Manifest::verify(&bytes, &signature, key).map_err(|e| {
            tracing::warn!("ignoring the release list: {e}");
            "The latest release could not be verified, so it was ignored."
        })?;
        if manifest.require_newer_than(&cfg.current_version).is_err() {
            return Ok(None);
        }
        if let Ok(installed) = &cfg.installed {
            if manifest.package(&installed.target).is_err() {
                return Ok(None);
            }
        }
        Ok(Some(Offer {
            manifest,
            bytes,
            signature,
        }))
    }

    fn describe(&self, manifest: &Manifest) -> AvailableUpdate {
        let size = self.cfg.updates.installed.as_ref().ok().and_then(|i| {
            let package = manifest.package(&i.target).ok()?;
            Some(package.size)
        });
        let url = if manifest.url.starts_with("https://") {
            manifest.url.clone()
        } else {
            self.cfg.updates.releases_url.clone()
        };
        AvailableUpdate {
            version: manifest.version.clone(),
            notes: manifest.notes.clone(),
            url,
            published_at: manifest.published_at,
            size: size.unwrap_or(0),
        }
    }

    /// Looks for a release. `quiet`: a background check, whose failure is not worth a message.
    pub(crate) async fn check_for_update(&self, quiet: bool) {
        if !self.claim_update(UpdatePhase::Checking) {
            return;
        }
        let found = self.find_release().await;
        // before the status: a client may answer it with `updates.install` at once
        if let Ok(offer) = &found {
            *self.updates.offer.lock().unwrap() = offer.clone();
        }
        let mut announce = None;
        self.set_update(|s| {
            s.phase = UpdatePhase::Idle;
            match &found {
                Ok(offer) => {
                    s.last_checked = Some(self.now());
                    s.available = offer.as_ref().map(|o| self.describe(&o.manifest));
                    announce = s.available.as_ref().map(|a| a.version.clone());
                }
                Err(e) if quiet => tracing::info!("update check: {e}"),
                Err(e) => s.error = Some(e.clone()),
            }
        });
        if let Some(version) = announce {
            self.announce_once(&version);
        }
    }

    /// One notification per version, also across restarts.
    fn announce_once(&self, version: &str) {
        let seen = self.cfg.data_dir.join("update-announced");
        if std::fs::read_to_string(&seen).is_ok_and(|v| v.trim() == version) {
            return;
        }
        if let Err(e) = std::fs::write(&seen, version) {
            tracing::warn!("cannot remember the announced version: {e}");
        }
        self.bus.publish(&Event::Notice {
            kind: NoticeKind::UpdateAvailable,
            title: format!("Switchyard {version} is available"),
            body: "Open Switchyard to update.".into(),
            session_id: None,
            connector: None,
            question_id: None,
        });
    }

    /// Starts the update the owner agreed to and returns at once.
    pub(crate) fn install_update(self: &Arc<Self>, version: &str, stop_agents: bool) -> ApiResult {
        let started = self.start_update(version, stop_agents);
        if started.is_err() && self.update_status().phase == UpdatePhase::Idle {
            // The client may have stopped the agents for it.
            self.update_did_not_happen();
        }
        started
    }

    fn start_update(self: &Arc<Self>, version: &str, stop_agents: bool) -> ApiResult {
        let installed = match &self.cfg.updates.installed {
            Ok(i) => i.clone(),
            Err(why) => return Err(conflict(why.clone())),
        };
        let offer = self.updates.offer.lock().unwrap().clone();
        let Some(offer) = offer.filter(|o| o.manifest.version == version) else {
            return Err(conflict(format!(
                "version {version} is not on offer any more; check for updates again"
            )));
        };
        if !stop_agents {
            if let Some(why) = self.update_would_stop() {
                return Err(conflict(why));
            }
        }
        if !self.claim_update(UpdatePhase::Downloading) {
            return Err(conflict("Switchyard is already busy with an update"));
        }
        let engine = self.clone();
        tokio::spawn(async move {
            let problem = match engine
                .download_and_install(&offer, &installed, stop_agents)
                .await
            {
                Ok(()) => {
                    // The installer replaces this process, so normally nothing below runs.
                    tokio::time::sleep(engine.cfg.updates.restart_wait).await;
                    "The new version is installed, but Switchyard's background service did not \
                     restart. Log out and in again to use it."
                        .to_string()
                }
                Err(e) => e,
            };
            let _ = std::fs::remove_dir_all(engine.updates_dir());
            engine.update_did_not_happen();
            engine.set_update(|s| {
                s.phase = UpdatePhase::Idle;
                s.progress = None;
                s.error = Some(problem);
            });
        });
        to_value(&self.update_status())
    }

    async fn download_and_install(
        &self,
        offer: &Offer,
        installed: &Installed,
        stop_agents: bool,
    ) -> Result<(), String> {
        let package = offer
            .manifest
            .package(&installed.target)
            .map_err(|e| e.to_string())?;
        let version: Version = offer.manifest.version().map_err(|e| e.to_string())?;
        let dir = self.updates_dir();
        let disk = |e: std::io::Error| format!("The update could not be saved: {e}");
        let _ = std::fs::remove_dir_all(&dir);
        {
            use std::os::unix::fs::DirBuilderExt;
            std::fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(&dir)
                .map_err(disk)?;
        }
        let (list, signature, file) = (
            dir.join(MANIFEST_FILE),
            dir.join(SIGNATURE_FILE),
            dir.join(&package.file),
        );
        std::fs::write(&list, &offer.bytes).map_err(disk)?;
        std::fs::write(&signature, &offer.signature).map_err(disk)?;

        let cfg = &self.cfg.updates;
        let url = format!("{}/download/v{version}/{}", cfg.releases_url, package.file);
        let mut response = client(url.starts_with("https://"))?
            .get(&url)
            .send()
            .await
            .map_err(|_| OFFLINE)?;
        if !response.status().is_success() {
            return Err(format!(
                "The download failed ({}). Try again later.",
                response.status().as_u16()
            ));
        }
        let mut out = tokio::fs::File::create(&file).await.map_err(disk)?;
        let mut check = PackageCheck::new(package);
        let wrong = "The download is damaged or is not the released package. Try again.";
        while let Some(chunk) = response.chunk().await.map_err(|_| OFFLINE)? {
            check.update(&chunk).map_err(|_| wrong)?;
            out.write_all(&chunk).await.map_err(disk)?;
            let percent = (check.seen() * 100 / package.size).min(100) as u8;
            self.set_update(|s| s.progress = Some(percent));
        }
        out.sync_all().await.map_err(disk)?;
        check.finish().map_err(|_| wrong)?;

        // Only now: a download that fails costs no agent its turn.
        self.stop_for_update(stop_agents).await?;
        self.set_update(|s| {
            s.phase = UpdatePhase::Installing;
            s.progress = None;
        });
        self.run_installer(installed, [&list, &signature, &file], &version.to_string())
            .await
    }

    async fn run_installer(
        &self,
        installed: &Installed,
        files: [&Path; 3],
        version: &str,
    ) -> Result<(), String> {
        use std::os::unix::process::CommandExt;
        let failed = |e: std::io::Error| format!("The installer could not be started: {e}");
        // A file, not a pipe: the installer outlives Core and must not fail on a closed pipe.
        let log_path = self.updates_dir().join("install.log");
        let log = std::fs::File::create(&log_path).map_err(failed)?;
        let elevate = self.cfg.updates.elevate.clone();
        let mut cmd = install_command(&elevate, &installed.helper, files, version);
        cmd.stdin(Stdio::null())
            .stdout(log.try_clone().map_err(failed)?)
            .stderr(log)
            .current_dir("/")
            .process_group(0);
        switchyard_proto::process::close_inherited_fds(&mut cmd);
        let mut child = tokio::process::Command::from(cmd).spawn().map_err(failed)?;
        let status = child.wait().await.map_err(failed)?;
        if status.success() {
            return Ok(());
        }
        let output = std::fs::read_to_string(&log_path).unwrap_or_default();
        tracing::warn!(%status, "the installer failed: {output}");
        Err(explain_failure(&elevate, status.code(), &output))
    }
}

/// Background checks, as long as the setting allows them.
pub(super) async fn update_loop(engine: Arc<Engine>) {
    // Left over from the update that started this Core.
    let _ = std::fs::remove_dir_all(engine.updates_dir());
    let mut stop = engine.stop.subscribe();
    let mut wait = engine.cfg.updates.first_check;
    loop {
        tokio::select! {
            _ = tokio::time::sleep(wait) => {}
            _ = stop.changed() => return,
        }
        if engine.settings().check_for_updates {
            engine.check_for_update(true).await;
        }
        wait = engine.cfg.updates.check_interval;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn argv(elevate: Elevate) -> Vec<String> {
        let files = [Path::new("/d/a b"), Path::new("/d/sig"), Path::new("/d/p")];
        let cmd = install_command(&elevate, Path::new("/h/helper"), files, "0.2.0");
        std::iter::once(cmd.get_program())
            .chain(cmd.get_args())
            .map(|a| a.to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn the_mac_dialog_gets_paths_as_arguments_and_names_the_version() {
        let argv = argv(Elevate::MacDialog);
        assert!(argv[2..7].iter().all(|a| !a.contains("/d/")), "{argv:?}");
        assert_eq!(argv[7..11], ["/h/helper", "/d/a b", "/d/sig", "/d/p"]);
        assert!(argv[11].contains("0.2.0"));
    }

    #[test]
    fn linux_installs_outside_cores_own_service() {
        let argv = argv(Elevate::Polkit).join(" ");
        assert!(argv.starts_with("systemd-run --user"), "{argv}");
        assert!(
            argv.ends_with("pkexec /h/helper /d/a b /d/sig /d/p"),
            "{argv}"
        );
    }

    #[test]
    fn failures_are_told_in_plain_words() {
        let mac = "0:120: execution error: User canceled. (-128)\n";
        assert!(explain_failure(&Elevate::MacDialog, Some(1), mac).contains("cancelled"));
        assert!(explain_failure(&Elevate::Polkit, Some(126), "").contains("cancelled"));
        assert!(explain_failure(&Elevate::Polkit, Some(127), "").contains("administrator"));
        let helper = "noise\nswitchyard-update-helper: version 0.1.0 is not newer\nmore\n";
        let text = explain_failure(&Elevate::Polkit, Some(1), helper);
        assert!(text.ends_with("version 0.1.0 is not newer"), "{text}");
    }
}
