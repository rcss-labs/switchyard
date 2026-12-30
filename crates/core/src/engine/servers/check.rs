//! "Try" and "Open", and the RDP program of Core's computer.

use super::super::*;
use super::book::{settle, Of};
use super::owner::{Caller, Owner};
use super::DATABASES_BROUGHT_IN;
use crate::call::{ServersRefParams, ServersResultParams};
use std::collections::{HashMap, HashSet};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use switchyard_proto::{
    freerdp_folders, is_database, unchangeable_program, RdpProgram, Server, Servers,
    DETAIL_TIMEOUT, OUTCOME_FAILED, OUTCOME_UNREACHABLE, PROBLEM_CAN_WRITE, PROTOCOL_RDP,
};

/// How long the RDP program that was found is taken to be there still.
const RDP_KEPT: Duration = Duration::from_secs(60);

/// The names of FreeRDP, in the order in which `yard` looks for them.
const FREERDP: &[&str] = &["xfreerdp3", "sdl-freerdp3", "xfreerdp", "sdl-freerdp"];

#[derive(Default)]
pub(crate) struct Kept {
    /// The servers whose check runs, and whether a result came in since.
    trying: Mutex<HashMap<Of, bool>>,
    rdp: Arc<Rdp>,
}

/// The RDP program of this computer as it was last found.
#[derive(Default)]
struct Rdp {
    found: Mutex<Option<(Instant, Option<RdpProgram>)>>,
    /// Held while it is looked for.
    looking: Arc<tokio::sync::Mutex<()>>,
    /// The sessions whose list went out while the answer was old.
    early: Mutex<HashSet<String>>,
}

/// Holds a server as being tried until it is dropped.
struct Trying<'a>(&'a Engine, Of);

impl Drop for Trying<'_> {
    fn drop(&mut self) {
        let trying = &self.0.servers.check.trying;
        trying.lock().unwrap().remove(&self.1);
    }
}

impl Engine {
    pub(crate) async fn servers_try(&self, p: ServersRefParams) -> Result<Servers, RpcError> {
        let session = self.session(&p.session_id)?;
        self.not_lent(&p.session_id, &p.id)?;
        self.try_refusal(&session, &p.id)?;
        let owner = Owner::session(&p.session_id);
        self.try_server(&owner, &p.id, &session.host).await?;
        self.servers_list(&p.session_id).await
    }

    /// Runs the check of a server in the list of `owner`, on `host`.
    pub(super) async fn try_server(
        &self,
        owner: &Owner,
        id: &str,
        host: &str,
    ) -> Result<(), RpcError> {
        let name = self.own_row(owner, id)?.stored.server.name;
        let key = (owner.clone(), id.to_string());
        {
            let mut trying = self.servers.check.trying.lock().unwrap();
            if trying.contains_key(&key) {
                return Err(conflict("A try of this server is under way."));
            }
            trying.insert(key.clone(), false);
        }
        let trying = Trying(self, key);
        self.servers_clear_refusal(owner, id)?;
        self.forget_access(owner, id)?;
        let before = self.own_row(owner, id)?.stored.server;
        let ws = self.workspace(host)?;
        let ended = ws.server_check(owner.name(), &name).await;
        let reported = self.servers.check.trying.lock().unwrap().get(&trying.1) == Some(&true);
        if !reported {
            let why = match ended {
                Ok(_) => "The check ended without saying how it went.".to_string(),
                Err(e) => e.0,
            };
            self.check_broke(owner, id, before.revision, &why)?;
        }
        Ok(())
    }

    /// The saved connections whose try runs now.
    pub(super) fn tried_in_book(&self) -> HashSet<String> {
        let trying = self.servers.check.trying.lock().unwrap();
        let of_book = trying.keys().filter(|(owner, _)| *owner == Owner::Saved);
        of_book.map(|(_, id)| id.clone()).collect()
    }

    /// Why no try can run now. A database needs a newer Runner than a server does.
    fn try_refusal(&self, session: &Session, id: &str) -> Result<(), RpcError> {
        let row = self.server_row(&session.id, id);
        let database = row.is_ok_and(|row| is_database(&row.stored.server.protocol));
        let update = || {
            conflict(format!(
                "Update Switchyard on {} to use databases.",
                session.host
            ))
        };
        if let Some(refusal) = self.servers_refusal(session) {
            let old = self.servers_update_command(session).is_some();
            return Err(if database && old { update() } else { refusal });
        }
        match database && !self.runner_is_new_enough(&session.host, DATABASES_BROUGHT_IN) {
            true => Err(update()),
            false => Ok(()),
        }
    }

    /// The owner tries: what the last check of the login found is over, as a refusal is.
    fn forget_access(&self, owner: &Owner, id: &str) -> Result<(), RpcError> {
        self.change_own_server(owner, id, |stored| {
            if !is_database(&stored.server.protocol) || stored.server.access.take().is_none() {
                return false;
            }
            let problem = stored.server.problem.as_ref();
            if problem.is_some_and(|p| p.kind == PROBLEM_CAN_WRITE) {
                settle(stored);
            }
            true
        })?;
        Ok(())
    }

    /// A result of the server came in: its try, if one runs, has been answered.
    pub(super) fn servers_check_reported(&self, which: &Of) {
        if let Some(reported) = self.servers.check.trying.lock().unwrap().get_mut(which) {
            *reported = true;
        }
    }

    /// A check that reported nothing has left the server as it was; this says what became of it.
    fn check_broke(
        &self,
        owner: &Owner,
        id: &str,
        revision: u64,
        why: &str,
    ) -> Result<(), RpcError> {
        // Changed meanwhile: the check was of what the server was before.
        if self.own_row(owner, id)?.stored.server.revision != revision {
            return Ok(());
        }
        let (outcome, detail) = match why.contains("did not end within") {
            true => (OUTCOME_UNREACHABLE, DETAIL_TIMEOUT.to_string()),
            false => {
                let plain = why.chars().filter(|c| !c.is_control()).take(200);
                (OUTCOME_FAILED, plain.collect())
            }
        };
        let caller = match owner {
            Owner::Session(session_id) => self.servers_caller(session_id)?,
            Owner::Saved => Caller::Try,
        };
        let result = ServersResultParams {
            session_id: owner.name().to_string(),
            id: id.to_string(),
            // Core's own word on the check, of no connection `yard` made.
            attempt: uuid::Uuid::new_v4().simple().to_string(),
            revision,
            outcome: outcome.into(),
            detail: Some(detail),
            access: None,
        };
        self.server_result(&caller, result)?;
        Ok(())
    }

    async fn server_of(&self, p: &ServersRefParams) -> Result<Server, RpcError> {
        let list = self.servers_list(&p.session_id).await?;
        let found = list.servers.into_iter().find(|s| s.id == p.id);
        found.ok_or_else(|| not_found("server"))
    }

    /// `{argv}`.
    pub(crate) async fn servers_open(&self, p: ServersRefParams) -> ApiResult {
        let session = self.session(&p.session_id)?;
        if self.server_of(&p).await?.protocol != PROTOCOL_RDP {
            return Err(invalid("Only an RDP server has a desktop to open."));
        }
        // The desktop is opened from this computer, so the agent's host does not matter.
        if !super::super::runs::is_live(session.state) {
            return Err(conflict("Start the agent to open the desktop."));
        }
        if look_for_rdp(self.rdp_lookup()).await.is_none() {
            return Err(conflict(no_program()));
        }
        let yard = self.cfg.yard_binary.to_string_lossy();
        Ok(json!({"argv": [yard, "servers", "open", "--session", p.session_id, p.id]}))
    }

    /// `Servers.rdp_program`: what `yard servers open` would start on Core's computer, as last
    /// found. Looking asks the owner's shell, which can take seconds, so that goes on beside;
    /// the list of `session_id` is told of when the answer turns out another one.
    pub(crate) async fn servers_rdp_program(&self, session_id: Option<&str>) -> Option<RdpProgram> {
        let rdp = &self.servers.check.rdp;
        let kept = rdp.found.lock().unwrap().clone();
        let given = kept.as_ref().and_then(|(_, found)| found.clone());
        if !matches!(&kept, Some((at, _)) if at.elapsed() < RDP_KEPT) {
            if let Some(id) = session_id {
                rdp.early.lock().unwrap().insert(id.to_string());
            }
            let (engine, lookup, before) = (self.arc(), self.rdp_lookup(), given.clone());
            let for_a_list = session_id.is_some();
            tokio::spawn(async move {
                let rdp = lookup.0.clone();
                let found = look_for_rdp(lookup).await;
                if for_a_list {
                    let early = std::mem::take(&mut *rdp.early.lock().unwrap());
                    if found != before {
                        for id in early {
                            engine.server_changed(&id);
                        }
                    }
                }
            });
        }
        given
    }

    fn rdp_lookup(&self) -> RdpLookup {
        let (programs, home) = (self.cfg.programs.clone(), self.cfg.home.clone());
        (self.servers.check.rdp.clone(), programs, home)
    }
}

type RdpLookup = (
    Arc<Rdp>,
    Arc<switchyard_runner::programs::ProgramFinder>,
    PathBuf,
);

/// The kept answer when it is new enough, else what is there now.
async fn look_for_rdp((rdp, programs, home): RdpLookup) -> Option<RdpProgram> {
    let _looking = rdp.looking.lock().await;
    let kept = rdp.found.lock().unwrap().clone();
    if let Some((at, found)) = kept {
        if at.elapsed() < RDP_KEPT {
            return found;
        }
    }
    let found = tokio::task::spawn_blocking(move || find_rdp(&programs, &home))
        .await
        .unwrap_or(None);
    *rdp.found.lock().unwrap() = Some((Instant::now(), found.clone()));
    found
}

/// What `yard` would start, looked for as it looks: FreeRDP in the trusted folders only, the
/// desktop's own programs on the `PATH` of the owner's shell.
fn find_rdp(
    programs: &switchyard_runner::programs::ProgramFinder,
    home: &Path,
) -> Option<RdpProgram> {
    let env = programs.environment();
    let path: Vec<PathBuf> = env
        .get("PATH")
        .map(|p| std::env::split_paths(p).collect())
        .unwrap_or_default();
    let macos = cfg!(target_os = "macos");
    let desktop = env.get("XDG_CURRENT_DESKTOP").cloned().unwrap_or_default();
    rdp_program(&freerdp_folders(macos), &path, home, macos, &desktop)
}

fn rdp_program(
    trusted: &[PathBuf],
    path: &[PathBuf],
    home: &Path,
    macos: bool,
    desktop: &str,
) -> Option<RdpProgram> {
    let program = |name: &str, takes_password| {
        Some(RdpProgram {
            name: name.into(),
            takes_password,
        })
    };
    let runs = |file: &Path| {
        let meta = file.metadata();
        meta.is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    };
    let mut freerdp = trusted
        .iter()
        .flat_map(|folder| FREERDP.iter().map(move |name| folder.join(name)));
    if freerdp.any(|file| runs(&file) && unchangeable_program(&file)) {
        return program("FreeRDP", true);
    }
    if macos {
        let folders = [PathBuf::from("/Applications"), home.join("Applications")];
        return ["Windows App", "Microsoft Remote Desktop"]
            .into_iter()
            .find(|app| {
                folders
                    .iter()
                    .any(|f| f.join(format!("{app}.app")).is_dir())
            })
            .and_then(|app| program(app, false));
    }
    let own: &[(&str, &str)] = match desktop.to_ascii_uppercase().contains("KDE") {
        true => &[("krdc", "KRDC")],
        false => &[("gnome-connections", "Connections"), ("remmina", "Remmina")],
    };
    let found = |name: &str| {
        let mut folders = path.iter().filter(|folder| folder.is_absolute());
        folders.any(|folder| runs(&folder.join(name)))
    };
    own.iter()
        .find(|(command, _)| found(command))
        .and_then(|(_, name)| program(name, false))
}

fn no_program() -> String {
    let install = match cfg!(target_os = "macos") {
        true => "brew install freerdp",
        false => "sudo apt install freerdp3-x11",
    };
    format!("No RDP program was found. Install FreeRDP, for example with `{install}`.")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder_with(dir: &Path, folder: &str, program: &str) -> PathBuf {
        let folder = dir.join(folder);
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join(program);
        std::fs::write(&file, "").unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o755)).unwrap();
        folder
    }

    #[test]
    fn freerdp_counts_only_in_a_trusted_folder() {
        let dir = tempfile::tempdir().unwrap();
        let bin = folder_with(dir.path(), "bin", "xfreerdp3");
        let none = [dir.path().join("empty")];
        let on_path = [bin.clone()];
        let found = |trusted: &[PathBuf], path: &[PathBuf]| {
            rdp_program(trusted, path, dir.path(), false, "GNOME").map(|p| p.name)
        };
        assert_eq!(found(&none, &on_path), None);
        assert_eq!(found(&on_path, &none), Some("FreeRDP".into()));
        // One that anybody can replace is not given a password, as `yard` does not give it one.
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o777)).unwrap();
        assert_eq!(found(&on_path, &none), None);
        let own = [folder_with(dir.path(), "own", "remmina")];
        assert_eq!(found(&none, &own), Some("Remmina".into()));
    }
}
