//! Log bundles (docs/api.md, "Log bundles"): an archive of the owner, or of a ticket, unpacked
//! into the folder of an agent on the computer it runs on, and named to it. The Runner of that
//! computer unpacks (`switchyard_runner`, `bundles.rs`); Core keeps the list, follows the
//! unpacking and tells the apps.

use super::attach::{quoted, refused};
use super::sessions::LaunchOptions;
use super::*;
use base64::Engine as _;
use serde::{Deserialize, Serialize};
use std::io::Read;
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::{Path, PathBuf};
use std::time::Duration;
use switchyard_intake::jira::JiraSource;
use switchyard_intake::{Source as _, Token};
use switchyard_proto::{
    Bundle, BundleRef, BundleState, BundleTold, BundlesAdd, BundlesFromTicket, BundlesOf, ItemLink,
    NoticeKind, SourceItem, SourceKind, Step, LOCAL_HOST,
};
use switchyard_runner::ops::NEEDS_UPDATE;
use switchyard_runner::ATTACHMENT_PART;
use switchyard_workspace::bundle::{ARCHIVE_BYTES, SUMMARY};
use tokio::sync::watch;

/// The most that goes to a host through the link.
const LINK_BYTES: u64 = 200 * 1024 * 1024;
/// A part, so that its line of the link stays below 1 MiB.
const PART: usize = 512 * 1024;

/// A bundle of an agent, as it is kept.
#[derive(Clone, Serialize, Deserialize)]
struct Record {
    #[serde(flatten)]
    bundle: Bundle,
    /// The file of `CreateSession.bundles` it was made from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    at_start: Option<String>,
    /// The owner removed it: it stays noted, so that a retry does not unpack it again.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    removed: bool,
}

impl Record {
    fn new(bundle: Bundle, at_start: Option<&str>) -> Record {
        Record {
            bundle,
            at_start: at_start.map(str::to_string),
            removed: false,
        }
    }
}

/// An unpacking that is followed.
struct Job {
    cancel: watch::Sender<bool>,
    /// Held during each step on the agent's computer, so that a cancel comes after it.
    step: tokio::sync::Mutex<()>,
    /// The bundle once it has ended.
    ended: watch::Sender<Option<Bundle>>,
}

impl Job {
    fn new() -> Arc<Job> {
        Arc::new(Job {
            cancel: watch::channel(false).0,
            step: Default::default(),
            ended: watch::channel(None).0,
        })
    }
    fn cancelled(&self) -> bool {
        *self.cancel.borrow()
    }
}

#[derive(Default)]
pub(super) struct Bundles {
    /// Serialises read-modify-write of the lists.
    lock: Mutex<()>,
    /// By the bundle's id.
    jobs: Mutex<HashMap<String, Arc<Job>>>,
}

fn has_ended(state: BundleState) -> bool {
    !matches!(state, BundleState::Unpacking | BundleState::Counting)
}

fn empty(id: &str, name: &str) -> Bundle {
    Bundle {
        id: id.into(),
        name: name.into(),
        path: String::new(),
        state: BundleState::Unpacking,
        reason: None,
        done: None,
        total: None,
        files: 0,
        bytes: 0,
        from: None,
        to: None,
        folders: Vec::new(),
        errors: Vec::new(),
        largest: Vec::new(),
        left_out: Vec::new(),
        stopped: None,
        counted: None,
        notes: Vec::new(),
    }
}

fn failed(mut bundle: Bundle, reason: String) -> Bundle {
    bundle.state = BundleState::Failed;
    bundle.reason = Some(reason);
    // Nothing is there, and the name may be another's by now.
    bundle.path = String::new();
    bundle.done = None;
    bundle.total = None;
    bundle.files = 0;
    bundle.bytes = 0;
    bundle
}

/// Where a list that could not be read is moved to.
fn broken(list: &Path) -> PathBuf {
    let mut name = list.as_os_str().to_owned();
    name.push(".broken");
    name.into()
}

/// A bundle of a list that is made anew.
fn rebuilt(name: &str, path: String) -> Bundle {
    let mut bundle = empty(&uuid::Uuid::new_v4().to_string(), name);
    bundle.path = path;
    bundle.state = BundleState::Ready;
    bundle.notes =
        vec!["The list of bundles was damaged and was made anew from the folders.".into()];
    bundle
}

fn name_of(path: &str) -> String {
    let name = Path::new(path).file_name().unwrap_or_default();
    name.to_string_lossy().into_owned()
}

/// The bundle in one line for the agent, with where it is.
fn line_of(folder: &str, bundle: &Bundle) -> String {
    let at = format!("{}/{}", folder.trim_end_matches('/'), bundle.path);
    let line = match bundle.state {
        BundleState::GivenAsIs => format!(
            "File {} (not unpacked). {}",
            quoted(&at),
            bundle.reason.as_deref().unwrap_or_default()
        ),
        _ => {
            let files = match bundle.files {
                1 => "1 file".to_string(),
                n => format!("{n} files"),
            };
            let times = match (bundle.from, bundle.to) {
                (Some(from), Some(to)) => {
                    let time = "%Y-%m-%d %H:%M";
                    format!(
                        ", times from {} to {} UTC",
                        from.format(time),
                        to.format(time)
                    )
                }
                _ => String::new(),
            };
            format!(
                "Log bundle {} ({files}{times}). Summary: {}",
                quoted(&at),
                quoted(&format!("{at}/{SUMMARY}"))
            )
        }
    };
    // It is typed into a terminal: one line.
    line.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}

/// The lines of the first message that name the bundles.
#[derive(Default)]
pub(super) struct FirstBundles(Vec<String>);

impl FirstBundles {
    pub(super) fn add_to(self, options: &mut LaunchOptions) {
        if self.0.is_empty() {
            return;
        }
        let list = self.0.join("\n");
        options.first_prompt = Some(match options.first_prompt.take() {
            Some(prompt) => format!("{prompt}\n\n{list}"),
            None => list,
        });
    }
}

/// Where the bytes of a bundle come from, when Core has to bring them first.
enum From {
    /// A file of this computer, for a host.
    Upload(PathBuf),
    /// A file of a Jira ticket.
    Ticket {
        source: Box<JiraSource>,
        attachment: String,
    },
}

impl Engine {
    fn bundle_file(&self, session_id: &str) -> PathBuf {
        self.cfg
            .data_dir
            .join("bundles")
            .join(format!("{session_id}.json"))
    }

    /// Where a file of a ticket waits until it is unpacked.
    fn incoming_dir(&self) -> PathBuf {
        self.cfg.data_dir.join("bundles").join("incoming")
    }

    /// Noted while a retry unpacks, so that a restart does not take it for a first preparation.
    pub(super) fn retry_note(&self, session_id: &str) -> PathBuf {
        self.bundle_file(session_id).with_extension("retry")
    }

    /// Whether a retry of this agent has archives to unpack before the agent can start.
    pub(super) fn unpacks_on_retry(&self, session: &Session, start_over: bool) -> bool {
        if session.agent_started && !start_over {
            return false;
        }
        let records = self.records(&session.id);
        let paths = self.load_request(&session.id).map(|r| r.bundles);
        paths.unwrap_or_default().iter().any(|path| {
            !records.iter().any(|r| {
                r.at_start.as_deref() == Some(path.as_str())
                    && (r.removed
                        || matches!(r.bundle.state, BundleState::Ready | BundleState::GivenAsIs))
            })
        })
    }

    pub(super) fn drop_bundle_downloads(&self) {
        let _ = std::fs::remove_dir_all(self.incoming_dir());
    }

    /// A list that cannot be read is moved aside, and made anew by `heal_bundles`.
    fn records(&self, session_id: &str) -> Vec<Record> {
        let file = self.bundle_file(session_id);
        let damaged = std::fs::read(&file)
            .is_ok_and(|bytes| serde_json::from_slice::<Vec<Record>>(&bytes).is_err());
        if damaged {
            // Noted on the disk, before the list is moved: a restart must not forget it.
            if let Err(e) = super::own_file::write(&self.lost_note(session_id), b"") {
                tracing::warn!(session = %session_id, "the damage is not noted: {e}");
            }
        }
        super::own_file::read(&file)
    }

    fn lost_note(&self, session_id: &str) -> PathBuf {
        self.bundle_file(session_id).with_extension("lost")
    }

    /// Whether the list was damaged and is not made anew yet.
    fn is_lost(&self, session_id: &str) -> bool {
        let file = self.bundle_file(session_id);
        self.lost_note(session_id).exists() || (!file.exists() && broken(&file).exists())
    }

    /// The bundles that the apps see.
    fn listed_bundles(&self, session_id: &str) -> Vec<Bundle> {
        let records = self.records(session_id).into_iter();
        records.filter(|r| !r.removed).map(|r| r.bundle).collect()
    }

    /// Makes a damaged list anew from the folders that are there.
    async fn heal_bundles(&self, session: &Session) {
        self.records(&session.id);
        if !self.is_lost(&session.id) || session.path.is_empty() {
            return;
        }
        let Ok(ws) = self.workspace(&session.host) else {
            return;
        };
        // A host that is away is asked again the next time.
        let (Ok(folders), Ok(attached)) = (
            ws.bundle_folders(&session.path).await,
            ws.attachments(&session.path).await,
        ) else {
            return;
        };
        let mut found: Vec<Bundle> = folders
            .into_iter()
            .map(|(name, files, bytes)| {
                let mut bundle = rebuilt(&name, format!(".switchyard/bundles/{name}"));
                bundle.files = u32::try_from(files).unwrap_or(u32::MAX);
                bundle.bytes = bytes;
                bundle
            })
            .collect();
        // An archive that was given as it is lies with the attachments, which are all noted.
        let copies = self.attached_names(&session.id);
        for name in attached {
            if copies.contains(&name) || name == ".gitignore" || name.starts_with(ATTACHMENT_PART) {
                continue;
            }
            let mut bundle = rebuilt(&name, format!(".switchyard/attachments/{name}"));
            bundle.state = BundleState::GivenAsIs;
            bundle.reason = Some("It was given to the agent as it is.".into());
            bundle.files = 1;
            bundle.notes.push("Its size is not known.".into());
            found.push(bundle);
        }
        self.change_records(&session.id, |records| {
            for bundle in found {
                if !records.iter().any(|r| r.bundle.path == bundle.path) {
                    records.push(Record::new(bundle, None));
                }
            }
        });
        let _ = std::fs::remove_file(self.lost_note(&session.id));
    }

    /// Follows the unpackings that have not ended and are not followed, as after a start.
    fn follow_again(&self, session: &Session) {
        for record in self.records(&session.id) {
            let id = &record.bundle.id;
            if has_ended(record.bundle.state)
                || session.path.is_empty()
                || self.bundles.jobs.lock().unwrap().contains_key(id)
            {
                continue;
            }
            let Ok(ws) = self.workspace(&session.host) else {
                continue;
            };
            let job = self.job_of(id);
            let (engine, session) = (self.arc(), session.clone());
            tokio::spawn(async move {
                engine
                    .follow_bundle(&session, &ws, &job, record.bundle)
                    .await
            });
        }
    }

    /// At the start of Core: what a restart cut off is found, cleaned and said.
    pub(super) fn follow_bundles(&self) {
        for session in self.store.list_sessions().unwrap_or_default() {
            self.follow_again(&session);
        }
    }

    /// Changes the list of an agent; the lock keeps two changes apart.
    fn change_records<T>(&self, session_id: &str, change: impl FnOnce(&mut Vec<Record>) -> T) -> T {
        let _one = self.bundles.lock.lock().unwrap();
        let mut records = self.records(session_id);
        let result = change(&mut records);
        let file = self.bundle_file(session_id);
        // An empty list beside a damaged one says that it was made anew.
        if records.is_empty() && !broken(&file).exists() {
            let _ = std::fs::remove_file(file);
            return result;
        }
        let written = file
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| {
                let text = serde_json::to_vec(&records).unwrap_or_default();
                super::own_file::write(&file, &text)
            });
        if let Err(e) = written {
            tracing::warn!(session = %session_id, "the bundles are not noted: {e}");
        }
        result
    }

    fn tell_bundle(&self, session_id: &str, bundle: &Bundle) {
        self.bus.publish(&Event::BundleChanged {
            session_id: session_id.into(),
            bundle: Box::new(bundle.clone()),
        });
    }

    fn add_record(&self, session_id: &str, bundle: &Bundle, at_start: Option<&str>) {
        self.change_records(session_id, |records| {
            records.push(Record::new(bundle.clone(), at_start))
        });
        self.tell_bundle(session_id, bundle);
    }

    /// Keeps what is new of a bundle that is still there, and tells the apps.
    fn update_bundle(&self, session_id: &str, job: &Job, bundle: Bundle) {
        // One that is followed and not listed was lost with a damaged list.
        let wanted = !job.cancelled() && self.session(session_id).is_ok();
        let changed = self.change_records(session_id, |records| {
            let found = records.iter_mut().find(|r| r.bundle.id == bundle.id);
            match found {
                Some(record) if record.bundle != bundle => {
                    record.bundle = bundle.clone();
                    true
                }
                None if wanted => {
                    // The list made anew may have its folder under another id already.
                    records.retain(|r| bundle.path.is_empty() || r.bundle.path != bundle.path);
                    records.push(Record::new(bundle.clone(), None));
                    true
                }
                _ => false,
            }
        });
        if changed {
            self.tell_bundle(session_id, &bundle);
        }
        if has_ended(bundle.state) {
            self.bundles.jobs.lock().unwrap().remove(&bundle.id);
            job.ended.send_replace(Some(bundle));
        }
    }

    fn job_of(&self, id: &str) -> Arc<Job> {
        let mut jobs = self.bundles.jobs.lock().unwrap();
        jobs.entry(id.to_string()).or_insert_with(Job::new).clone()
    }

    /// Asks the agent's computer how far the unpacking is, until it has ended.
    async fn follow_bundle(&self, session: &Session, ws: &Workspace, job: &Job, mut known: Bundle) {
        let pause = match session.host == LOCAL_HOST {
            true => Duration::from_millis(100),
            false => Duration::from_secs(1),
        };
        while !has_ended(known.state) {
            tokio::time::sleep(pause).await;
            let _step = job.step.lock().await;
            if job.cancelled() {
                return;
            }
            match ws.bundle(&session.path, &known.id).await {
                Ok(Some(now)) => known = now,
                Ok(None) => {
                    // Its computer was started again while it unpacked. No path is given: only
                    // what is noted as unfinished goes.
                    let _ = ws.remove_bundle(&session.path, &known.id, None).await;
                    known = failed(known, "the unpacking was interrupted".into());
                    self.notice(
                        NoticeKind::AgentFailed,
                        session,
                        "log bundle not unpacked",
                        &format!("{}: the unpacking was interrupted", known.name),
                    );
                }
                Err(e) if e.0 == NEEDS_UPDATE => known = failed(known, e.0),
                // The host is away for now.
                Err(_) => continue,
            }
            self.update_bundle(&session.id, job, known.clone());
        }
    }

    /// Brings the bytes to the agent's computer and has them unpacked. `Ok(None)`: cancelled.
    async fn feed_bundle(
        &self,
        session: &Session,
        ws: &Workspace,
        job: &Job,
        bundle: &Bundle,
        name: &str,
        from: From,
    ) -> Result<Option<Bundle>, String> {
        let local = session.host == LOCAL_HOST;
        let (file, temporary) = match from {
            From::Upload(file) => (file, None),
            From::Ticket { source, attachment } => {
                let dir = self.incoming_dir().join(&bundle.id);
                std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
                let file = dir.join("download");
                let mut to = std::fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .mode(0o600)
                    .open(&file)
                    .map_err(|e| e.to_string())?;
                let max = if local { ARCHIVE_BYTES } else { LINK_BYTES };
                let mut cancel = job.cancel.subscribe();
                let got = tokio::select! {
                    got = source.download_attachment(&attachment, &mut to, max) => Some(got),
                    _ = cancel.wait_for(|c| *c) => None,
                };
                match got {
                    Some(Ok(_)) => (file, Some(dir)),
                    other => {
                        let _ = std::fs::remove_dir_all(dir);
                        return match other {
                            Some(Err(e)) => Err(format!("Jira: {e}")),
                            _ => Ok(None),
                        };
                    }
                }
            }
        };
        let unpacked = self
            .put_and_unpack(session, ws, job, bundle, name, &file)
            .await;
        if let Some(dir) = temporary {
            let _ = std::fs::remove_dir_all(dir);
        }
        unpacked
    }

    async fn put_and_unpack(
        &self,
        session: &Session,
        ws: &Workspace,
        job: &Job,
        bundle: &Bundle,
        name: &str,
        file: &Path,
    ) -> Result<Option<Bundle>, String> {
        let source = match session.host == LOCAL_HOST {
            true => Some(file.to_string_lossy().into_owned()),
            false => {
                let mut open = std::fs::File::open(file).map_err(|e| e.to_string())?;
                let mut part = vec![0; PART];
                let mut offset = 0u64;
                loop {
                    let mut filled = 0;
                    while filled < PART {
                        match open.read(&mut part[filled..]).map_err(|e| e.to_string())? {
                            0 => break,
                            n => filled += n,
                        }
                    }
                    let last = filled < PART;
                    if offset + filled as u64 > LINK_BYTES {
                        return Err("it grew larger than 200 MB".into());
                    }
                    let data = base64::engine::general_purpose::STANDARD.encode(&part[..filled]);
                    let _step = job.step.lock().await;
                    if job.cancelled() {
                        return Ok(None);
                    }
                    ws.put_bundle_part(&session.path, &bundle.id, offset, data, last)
                        .await
                        .map_err(|e| e.0)?;
                    offset += filled as u64;
                    if last {
                        break None;
                    }
                }
            }
        };
        let _step = job.step.lock().await;
        if job.cancelled() {
            return Ok(None);
        }
        let begun = ws
            .unpack_bundle(&session.path, &bundle.id, source, name)
            .await
            .map_err(|e| e.0)??;
        // Kept while the step is held: a cancel must find the folder.
        self.update_bundle(&session.id, job, begun.clone());
        Ok(Some(begun))
    }

    /// Starts the unpacking of a file; the rest arrives as `bundle_changed`.
    async fn start_bundle(
        &self,
        session: &Session,
        path: &str,
        on_host: bool,
        at_start: Option<&str>,
    ) -> Result<(Bundle, Arc<Job>), RpcError> {
        self.takes_files(&session.host, Some(&session.path)).await?;
        let ws = self.workspace(&session.host)?;
        let id = uuid::Uuid::new_v4().to_string();
        let name = name_of(path);
        let job = self.job_of(&id);
        if session.host == LOCAL_HOST || on_host {
            // The Runner checks and begins while the call runs, so that a refusal is its answer.
            // Noted before it begins: a start of Core finds what was cut off here.
            self.change_records(&session.id, |records| {
                records.push(Record::new(empty(&id, &name), at_start))
            });
            let begun = ws
                .unpack_bundle(&session.path, &id, Some(path.into()), &name)
                .await;
            if !matches!(begun, Ok(Ok(_))) {
                self.change_records(&session.id, |records| records.retain(|r| r.bundle.id != id));
            }
            let bundle = match begun {
                Ok(Ok(bundle)) => bundle,
                Ok(Err(reason)) => {
                    self.bundles.jobs.lock().unwrap().remove(&id);
                    return Err(refused(path, &reason));
                }
                Err(e) => {
                    self.bundles.jobs.lock().unwrap().remove(&id);
                    return Err(match e.0 == NEEDS_UPDATE {
                        true => conflict(format!(
                            "Update Switchyard on {}: it cannot take log bundles.",
                            session.host
                        )),
                        false => conflict(e.0),
                    });
                }
            };
            self.change_records(&session.id, |records| {
                if let Some(record) = records.iter_mut().find(|r| r.bundle.id == id) {
                    record.bundle = bundle.clone();
                }
            });
            self.tell_bundle(&session.id, &bundle);
            let (engine, session, followed) = (self.arc(), session.clone(), job.clone());
            let known = bundle.clone();
            tokio::spawn(
                async move { engine.follow_bundle(&session, &ws, &followed, known).await },
            );
            return Ok((bundle, job));
        }
        let meta = std::fs::metadata(path);
        let reason = match meta {
            _ if !Path::new(path).is_absolute() => Some("not a full path".to_string()),
            Err(_) => Some("there is no such file".into()),
            Ok(m) if !m.is_file() => Some("not a file".into()),
            Ok(m) if m.len() > LINK_BYTES => Some(format!(
                "larger than 200 MB. Copy it to {} and give its path there.",
                session.host
            )),
            Ok(_) => None,
        };
        if let Some(reason) = reason {
            self.bundles.jobs.lock().unwrap().remove(&id);
            return Err(refused(path, &reason));
        }
        let bundle = empty(&id, &name);
        self.add_record(&session.id, &bundle, at_start);
        self.spawn_feed(session, ws, &job, &bundle, name, From::Upload(path.into()));
        Ok((bundle, job))
    }

    fn spawn_feed(
        &self,
        session: &Session,
        ws: Workspace,
        job: &Arc<Job>,
        bundle: &Bundle,
        name: String,
        from: From,
    ) {
        let (engine, session) = (self.arc(), session.clone());
        let (job, bundle) = (job.clone(), bundle.clone());
        tokio::spawn(async move {
            let fed = engine
                .feed_bundle(&session, &ws, &job, &bundle, &name, from)
                .await;
            match fed {
                Ok(Some(begun)) => engine.follow_bundle(&session, &ws, &job, begun).await,
                Ok(None) => {}
                Err(reason) => {
                    let id = bundle.id.clone();
                    engine.update_bundle(&session.id, &job, failed(bundle, reason));
                    engine.drop_parts(&session, &ws, &id).await;
                }
            }
        });
    }

    /// Removes what a failed upload left on the agent's computer, once that can be reached.
    async fn drop_parts(&self, session: &Session, ws: &Workspace, id: &str) {
        while self.session(&session.id).is_ok() {
            match ws.remove_bundle(&session.path, id, None).await {
                Err(e) if e.0 != NEEDS_UPDATE => tokio::time::sleep(Duration::from_secs(5)).await,
                _ => return,
            }
        }
    }

    /// The agent, when it can be given a bundle.
    fn takes_bundles(&self, id: &str) -> Result<Session, RpcError> {
        let session = self.session(id)?;
        if super::is_over(session.state)
            || session.state == SessionState::Preparing
            || session.path.is_empty()
        {
            return Err(conflict("the agent takes no files in the current state"));
        }
        Ok(session)
    }

    pub(super) async fn bundles_add(&self, p: BundlesAdd) -> ApiResult {
        let session = self.takes_bundles(&p.session_id)?;
        let (bundle, _) = self
            .start_bundle(&session, &p.path, p.on_host, None)
            .await?;
        to_value(&bundle)
    }

    pub(super) async fn bundles_from_ticket(&self, p: BundlesFromTicket) -> ApiResult {
        let session = self.takes_bundles(&p.session_id)?;
        let item = self
            .store
            .get_source_item(&p.item_id)
            .map_err(store_err)?
            .ok_or_else(|| not_found("inbox item"))?;
        if item.source != SourceKind::Jira {
            return Err(invalid("only a Jira ticket has attachments"));
        }
        let refused_by_jira = |message: String| rpc(error_code::CONNECTOR_REFUSED, message);
        let token = self
            .source_token(SourceKind::Jira)
            .await
            .map_err(refused_by_jira)?;
        let settings = self.settings();
        let source = JiraSource::new(
            self.http.clone(),
            &settings.jira_base_url,
            &settings.jira_email,
            Token::new(token.expose()),
            &settings.jira_jql,
        )
        .map_err(|e| refused_by_jira(format!("Jira: {e}")))?;
        let link_of = |item: &SourceItem| -> Option<ItemLink> {
            let sections = &item.detail.as_ref()?.sections;
            let mut links = sections.iter().flat_map(|s| &s.links);
            links
                .find(|l| l.attachment_id.as_deref() == Some(p.attachment_id.as_str()))
                .cloned()
        };
        let link = match link_of(&item) {
            Some(link) => link,
            // The poll has no attachments, or this one is newer than what was read.
            None => {
                let whole = source
                    .detail(&item)
                    .await
                    .map_err(|e| refused_by_jira(format!("Jira: {e}")))?;
                link_of(&whole).ok_or_else(|| not_found("attachment of the ticket"))?
            }
        };
        self.takes_files(&session.host, Some(&session.path)).await?;
        let ws = self.workspace(&session.host)?;
        let id = uuid::Uuid::new_v4().to_string();
        let name = link.title.replace(['/', '\\'], "_");
        let job = self.job_of(&id);
        let bundle = empty(&id, &name);
        self.add_record(&session.id, &bundle, None);
        let from = From::Ticket {
            source: Box::new(source),
            attachment: p.attachment_id,
        };
        self.spawn_feed(&session, ws, &job, &bundle, name, from);
        to_value(&bundle)
    }

    pub(super) async fn bundles_list(&self, p: &BundlesOf) -> ApiResult {
        let session = self.session(&p.session_id)?;
        self.heal_bundles(&session).await;
        self.follow_again(&session);
        to_value(&self.listed_bundles(&p.session_id))
    }

    /// Stops the unpacking, removes what it wrote and forgets the bundle.
    async fn drop_bundle(
        &self,
        session: &Session,
        ws: &Workspace,
        bundle: &Bundle,
    ) -> Result<(), RpcError> {
        let job = self.bundles.jobs.lock().unwrap().remove(&bundle.id);
        if let Some(job) = &job {
            job.cancel.send_replace(true);
        }
        // After the step that runs now.
        let step = match &job {
            Some(job) => Some(job.step.lock().await),
            None => None,
        };
        // That step may have made the folder.
        let path = self
            .records(&session.id)
            .into_iter()
            .find(|r| r.bundle.id == bundle.id)
            .map(|r| r.bundle.path)
            .filter(|path| !path.is_empty());
        if !session.path.is_empty() {
            ws.remove_bundle(&session.path, &bundle.id, path)
                .await
                .map_err(|e| {
                    rpc(
                        error_code::CONNECTOR_UNREACHABLE,
                        format!("the bundle could not be removed: {}", e.0),
                    )
                })?;
        }
        self.change_records(&session.id, |records| {
            records.retain(|r| r.bundle.id != bundle.id)
        });
        drop(step);
        let mut gone = bundle.clone();
        gone.state = BundleState::Cancelled;
        if let Some(job) = job {
            if !has_ended(bundle.state) {
                self.tell_bundle(&session.id, &gone);
            }
            job.ended.send_replace(Some(gone));
        }
        Ok(())
    }

    fn bundle_of(&self, p: &BundleRef) -> Result<(Session, Bundle), RpcError> {
        let session = self.session(&p.session_id)?;
        let bundle = self
            .records(&p.session_id)
            .into_iter()
            .find(|r| r.bundle.id == p.id && !r.removed)
            .ok_or_else(|| not_found("bundle"))?
            .bundle;
        Ok((session, bundle))
    }

    /// `bundles.cancel` and `bundles.remove`: one that has ended meanwhile is removed too.
    pub(super) async fn bundles_remove(&self, p: &BundleRef) -> ApiResult {
        let (session, bundle) = self.bundle_of(p)?;
        let ws = self.workspace(&session.host)?;
        let at_start = self
            .records(&session.id)
            .into_iter()
            .find(|r| r.bundle.id == bundle.id)
            .and_then(|r| r.at_start);
        // Noted first: what waits for it at the start must not see it gone and not removed.
        if let Some(at_start) = &at_start {
            let mut note = empty(&uuid::Uuid::new_v4().to_string(), &bundle.name);
            note.state = BundleState::Cancelled;
            self.change_records(&session.id, |records| {
                records.push(Record {
                    removed: true,
                    ..Record::new(note, Some(at_start))
                })
            });
        }
        self.drop_bundle(&session, &ws, &bundle).await?;
        to_value(&self.listed_bundles(&p.session_id))
    }

    pub(super) fn bundles_told(&self, p: &BundleRef) -> ApiResult {
        let (session, bundle) = self.bundle_of(p)?;
        if !matches!(bundle.state, BundleState::Ready | BundleState::GivenAsIs) {
            return Err(conflict("the bundle is not ready"));
        }
        self.limits_owner_wrote(&p.session_id);
        to_value(&BundleTold {
            steps: vec![Step::Paste(line_of(&session.path, &bundle))],
        })
    }

    /// The bundles of a new agent, unpacked before its first message. One that fails is said, and
    /// the agent starts without it.
    pub(super) async fn first_bundles(&self, session: &Session, paths: &[String]) -> FirstBundles {
        let mut lines = Vec::new();
        self.heal_bundles(session).await;
        for path in paths {
            let records = self.records(&session.id);
            let removed = |r: &Record| r.removed && r.at_start.as_deref() == Some(path.as_str());
            if records.iter().any(removed) {
                continue;
            }
            let kept = self.records(&session.id).into_iter().find(|r| {
                r.at_start.as_deref() == Some(path.as_str())
                    && matches!(r.bundle.state, BundleState::Ready | BundleState::GivenAsIs)
            });
            let bundle = match kept {
                Some(record) => Some(record.bundle),
                None => self.unpack_for_start(session, path).await,
            };
            match bundle {
                Some(b) if matches!(b.state, BundleState::Ready | BundleState::GivenAsIs) => {
                    lines.push(line_of(&session.path, &b))
                }
                Some(b) if b.state == BundleState::Failed => {
                    let reason = b.reason.unwrap_or_default();
                    self.notice(
                        NoticeKind::AgentFailed,
                        session,
                        "log bundle not unpacked",
                        &format!("{}: {reason}", b.name),
                    );
                }
                _ => {}
            }
        }
        FirstBundles(lines)
    }

    /// Unpacks and waits for the end.
    async fn unpack_for_start(&self, session: &Session, path: &str) -> Option<Bundle> {
        // What an earlier attempt left of it, in its list and in the folder.
        let stale = self.records(&session.id).into_iter();
        if let Ok(ws) = self.workspace(&session.host) {
            for record in stale.filter(|r| r.at_start.as_deref() == Some(path)) {
                if let Err(e) = self.drop_bundle(session, &ws, &record.bundle).await {
                    tracing::warn!(session = %session.id, "a bundle is left: {}", e.message);
                }
            }
        }
        match self.start_bundle(session, path, false, Some(path)).await {
            Ok((bundle, job)) => {
                if has_ended(bundle.state) {
                    return Some(bundle);
                }
                let mut ended = job.ended.subscribe();
                let bundle = ended.wait_for(Option::is_some).await.ok()?;
                bundle.clone()
            }
            Err(e) => {
                let reason = e
                    .data
                    .as_ref()
                    .and_then(|d| d["reason"].as_str())
                    .unwrap_or(&e.message)
                    .to_string();
                let id = uuid::Uuid::new_v4().to_string();
                let bundle = failed(empty(&id, &name_of(path)), reason);
                self.add_record(&session.id, &bundle, Some(path));
                Some(bundle)
            }
        }
    }

    /// Removes the bundles of this agent from its folder.
    pub(super) async fn take_back_bundles(&self, session: &Session, ws: &Workspace) {
        self.heal_bundles(session).await;
        for record in self.records(&session.id).into_iter().filter(|r| !r.removed) {
            if let Err(e) = self.drop_bundle(session, ws, &record.bundle).await {
                tracing::warn!(session = %session.id, "a bundle is left: {}", e.message);
            }
        }
    }

    /// Stops what still unpacks for an agent that goes, and forgets its list.
    pub(super) async fn forget_bundles(&self, session: &Session, ws: Option<&Workspace>) {
        for record in self.records(&session.id) {
            if let (Some(ws), false) = (ws, has_ended(record.bundle.state)) {
                let _ = self.drop_bundle(session, ws, &record.bundle).await;
            }
        }
        let _ = std::fs::remove_file(self.bundle_file(&session.id));
        let _ = std::fs::remove_file(self.retry_note(&session.id));
        let _ = std::fs::remove_file(self.lost_note(&session.id));
        let _ = std::fs::remove_file(broken(&self.bundle_file(&session.id)));
    }
}
