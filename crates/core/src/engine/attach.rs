//! Pictures and files for an agent (docs/api.md, "Attachments"): copied into
//! `.switchyard/attachments/` of its folder, on the computer it runs on, and named to it.

use super::sessions::LaunchOptions;
use super::*;
use base64::Engine as _;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::io::Read;
use std::path::{Path, PathBuf};
use switchyard_proto::{
    AgentKind, AttachFiles, AttachRefused, AttachedFile, AttachmentKind, HostStatus, Step,
    LOCAL_HOST,
};
use switchyard_runner::ops::NEEDS_UPDATE;
use switchyard_runner::ATTACHMENT_PART;
use unicode_normalization::UnicodeNormalization;

const FILES: usize = 20;
const FILE_BYTES: u64 = 25 * 1024 * 1024;
const AGENT_BYTES: u64 = 200 * 1024 * 1024;
/// A part, so that its line of the link stays below 1 MiB.
const PART: usize = 512 * 1024;
/// The longest name that is kept, in bytes.
const NAME: usize = 200;

/// One of the owner's files, checked. It is read in parts while it is copied.
pub(super) struct Picked {
    name: String,
    source: PathBuf,
    kind: AttachmentKind,
}

/// A copy in the agent's folder.
#[derive(Clone, Serialize, Deserialize)]
struct Copied {
    name: String,
    path: String,
    bytes: u64,
    kind: AttachmentKind,
    /// Given with the first message.
    first: bool,
}

/// What goes with a first message.
#[derive(Default)]
pub(super) struct FirstFiles {
    paths: Vec<String>,
    images: Vec<String>,
    /// A picture is among them, and the kind of agent is given none with a message.
    unpassed: bool,
}

impl FirstFiles {
    pub(super) fn add_to(self, options: &mut LaunchOptions) {
        if self.paths.is_empty() {
            return;
        }
        let mut list = format!("Attached files:\n{}", self.paths.join("\n"));
        if self.unpassed {
            list.push_str("\nPictures are not passed to you with this message: open their files.");
        }
        options.first_prompt = Some(match options.first_prompt.take() {
            Some(prompt) => format!("{prompt}\n\n{list}"),
            None => list,
        });
        options.images = self.images;
    }
}

pub(super) fn refused(path: &str, reason: &str) -> RpcError {
    let mut error = invalid(format!("{path}: {reason}"));
    error.data = serde_json::to_value(AttachRefused {
        path: path.into(),
        reason: reason.into(),
    })
    .ok();
    error
}

/// The size of a file the owner may give: a file, and no link that leads out of its folder.
fn size_of(path: &str) -> Result<u64, &'static str> {
    let file = Path::new(path);
    if !file.is_absolute() {
        return Err("not a full path");
    }
    let link = std::fs::symlink_metadata(file).map_err(|_| "there is no such file")?;
    if link.is_symlink() {
        let folder = file.parent().and_then(|p| std::fs::canonicalize(p).ok());
        let target = std::fs::canonicalize(file).map_err(|_| "there is no such file")?;
        if !folder.is_some_and(|f| target.starts_with(f)) {
            return Err("a link that leads out of its folder");
        }
    }
    let meta = std::fs::metadata(file).map_err(|_| "there is no such file")?;
    match meta.is_file() {
        true => Ok(meta.len()),
        false => Err("not a file"),
    }
}

/// Reads every file, or none: `used` is what the agent has already. Blocks.
fn read(paths: &[String], used: u64) -> Result<Vec<Picked>, RpcError> {
    if let Some(extra) = paths.get(FILES) {
        return Err(refused(extra, "more than 20 files at once"));
    }
    let mut total = used;
    for path in paths {
        let bytes = size_of(path).map_err(|reason| refused(path, reason))?;
        if bytes > FILE_BYTES {
            return Err(refused(path, "larger than 25 MB"));
        }
        total += bytes;
        if total > AGENT_BYTES {
            return Err(refused(path, "more than 200 MB for one agent"));
        }
    }
    paths
        .iter()
        .map(|path| {
            let name = Path::new(path).file_name().unwrap_or_default();
            let name = name.to_string_lossy().into_owned();
            let kind =
                kind_of(&name, Path::new(path)).map_err(|_| refused(path, "it cannot be read"))?;
            Ok(Picked {
                name,
                source: path.into(),
                kind,
            })
        })
        .collect()
}

/// A picture by its name; text when all of it is UTF-8 without a NUL.
fn kind_of(name: &str, file: &Path) -> std::io::Result<AttachmentKind> {
    let extension = Path::new(name)
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase());
    let mut file = std::fs::File::open(file)?.take(FILE_BYTES);
    if matches!(
        extension.as_deref(),
        Some("png" | "jpg" | "jpeg" | "gif" | "webp")
    ) {
        return Ok(AttachmentKind::Image);
    }
    // What is left of a character that a part cut in two goes before the next one.
    let mut held = Vec::new();
    loop {
        let start = held.len();
        held.resize(start + 64 * 1024, 0);
        let n = file.read(&mut held[start..])?;
        held.truncate(start + n);
        if held.contains(&0) {
            return Ok(AttachmentKind::Other);
        }
        let done = match std::str::from_utf8(&held) {
            Ok(_) => held.len(),
            Err(e) if e.error_len().is_none() && n > 0 => e.valid_up_to(),
            Err(_) => return Ok(AttachmentKind::Other),
        };
        held.drain(..done);
        if n == 0 {
            return Ok(AttachmentKind::Text);
        }
    }
}

/// The stem and the extension with its point.
fn parts(name: &str) -> (&str, &str) {
    match name.rfind('.') {
        Some(at) if at > 0 && name.len() - at < 20 => name.split_at(at),
        _ => (name, ""),
    }
}

/// A name as a disk may compare it: without case, and in one Unicode form.
fn folded(name: &str) -> String {
    name.nfc().flat_map(char::to_lowercase).nfc().collect()
}

/// A name that no disk takes for one of `taken` (folded): without control characters, not one
/// that is Switchyard's own, and with "-2" and so on when needed.
fn free_name(name: &str, taken: &HashSet<String>) -> String {
    let mut clean: String = name
        .chars()
        .map(|c| if c.is_control() { '_' } else { c })
        .collect();
    if folded(&clean).starts_with(ATTACHMENT_PART) {
        clean.insert(0, '_');
    }
    let (stem, extension) = parts(&clean);
    let mut end = stem.len().min(NAME - extension.len());
    while !stem.is_char_boundary(end) {
        end -= 1;
    }
    let stem = &stem[..end];
    let mut name = format!("{stem}{extension}");
    let mut number = 1;
    while taken.contains(&folded(&name)) || folded(&name) == ".gitignore" {
        number += 1;
        name = format!("{stem}-{number}{extension}");
    }
    name
}

/// For a shell, and for the tools that read a dropped path as one does.
pub(super) fn quoted(path: &str) -> String {
    format!("'{}'", path.replace('\'', "'\\''"))
}

/// Writes one file there, part by part, and says how long it was.
async fn put_file(ws: &Workspace, folder: &str, name: &str, source: &Path) -> Result<u64, String> {
    let mut file = std::fs::File::open(source).map_err(|e| e.to_string())?;
    let mut part = vec![0; PART];
    let mut offset = 0u64;
    loop {
        let mut filled = 0;
        while filled < PART {
            match file.read(&mut part[filled..]).map_err(|e| e.to_string())? {
                0 => break,
                n => filled += n,
            }
        }
        let last = filled < PART;
        if offset + filled as u64 > FILE_BYTES {
            return Err("it grew larger than 25 MB".into());
        }
        let data = base64::engine::general_purpose::STANDARD.encode(&part[..filled]);
        ws.put_attachment(folder, name, offset, data, last)
            .await
            .map_err(|e| e.0)?;
        offset += filled as u64;
        if last {
            return Ok(offset);
        }
    }
}

impl Engine {
    fn attach_file(&self, id: &str) -> PathBuf {
        self.cfg
            .data_dir
            .join("attachments")
            .join(format!("{id}.json"))
    }

    /// Where the files of an agent that is being prepared wait.
    fn staged_dir(&self, id: &str) -> PathBuf {
        self.cfg.data_dir.join("attachments").join(id)
    }

    fn copies(&self, id: &str) -> Vec<Copied> {
        std::fs::read(self.attach_file(id))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    /// The names of the files that were copied for an agent.
    pub(super) fn attached_names(&self, id: &str) -> Vec<String> {
        self.copies(id).into_iter().map(|c| c.name).collect()
    }

    fn keep_copies(&self, id: &str, copies: &[Copied]) {
        let file = self.attach_file(id);
        if copies.is_empty() {
            let _ = std::fs::remove_file(file);
            return;
        }
        let written = file
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| std::fs::write(&file, serde_json::to_vec(copies).unwrap_or_default()));
        if let Err(e) = written {
            tracing::warn!(session = %id, "the copied files are not noted: {e}");
        }
    }

    /// The computer can take files: it is connected and its Runner knows how.
    pub(super) async fn takes_files(
        &self,
        host: &str,
        folder: Option<&str>,
    ) -> Result<(), RpcError> {
        if host == LOCAL_HOST {
            return Ok(());
        }
        let old = || {
            conflict(format!(
                "Update Switchyard on {host}: it cannot take files."
            ))
        };
        let away = || {
            rpc(
                error_code::CONNECTOR_UNREACHABLE,
                format!("{host} is not connected."),
            )
        };
        let status = self
            .links()
            .and_then(|l| l.hosts().into_iter().find(|h| h.name == host))
            .map(|h| h.status);
        match status {
            Some(HostStatus::Connected) => {}
            Some(HostStatus::NeedsUpdate) => return Err(old()),
            _ => return Err(away()),
        }
        let ws = self.workspace(host)?;
        let folder = match folder {
            Some(folder) => folder.to_string(),
            None => ws.home().await.map_err(|_| away())?,
        };
        match ws.attachments(&folder).await {
            Ok(_) => Ok(()),
            Err(e) if e.0 == NEEDS_UPDATE => Err(old()),
            Err(_) => Err(away()),
        }
    }

    /// The files of a new agent, checked and read before anything is made.
    pub(super) async fn pick_for_new(
        &self,
        host: &str,
        paths: &[String],
    ) -> Result<Vec<Picked>, RpcError> {
        if paths.is_empty() {
            return Ok(Vec::new());
        }
        self.takes_files(host, None).await?;
        let paths = paths.to_vec();
        tokio::task::spawn_blocking(move || read(&paths, 0))
            .await
            .map_err(internal)?
    }

    /// Keeps them until the agent has its folder; the app may remove its own at once. A disk
    /// that can clone a file does not copy it, so agents started together share one.
    pub(super) fn stage_attachments(&self, id: &str, files: Vec<Picked>) -> Result<(), RpcError> {
        if files.is_empty() {
            return Ok(());
        }
        let dir = self.staged_dir(id);
        std::fs::create_dir_all(&dir).map_err(internal)?;
        let mut names = Vec::new();
        for (number, file) in files.iter().enumerate() {
            std::fs::copy(&file.source, dir.join(number.to_string())).map_err(internal)?;
            names.push((&file.name, file.kind));
        }
        let list = serde_json::to_vec(&names).map_err(internal)?;
        std::fs::write(dir.join("names.json"), list).map_err(internal)
    }

    fn staged(&self, id: &str) -> Option<Vec<Picked>> {
        let dir = self.staged_dir(id);
        let names: Vec<(String, AttachmentKind)> =
            serde_json::from_slice(&std::fs::read(dir.join("names.json")).ok()?).ok()?;
        let files = names
            .into_iter()
            .enumerate()
            .map(|(number, (name, kind))| Picked {
                name,
                source: dir.join(number.to_string()),
                kind,
            });
        Some(files.collect())
    }

    pub(super) fn drop_staged(&self, id: &str) {
        let _ = std::fs::remove_dir_all(self.staged_dir(id));
    }

    /// Copies all of them into the agent's folder, or none.
    async fn copy_in(
        &self,
        session: &Session,
        ws: &Workspace,
        files: Vec<Picked>,
        first: bool,
    ) -> Result<Vec<Copied>, String> {
        let mut taken: HashSet<String> = ws
            .attachments(&session.path)
            .await
            .map_err(|e| format!("the files could not be copied: {}", e.0))?
            .iter()
            .map(|name| folded(name))
            .collect();
        let mut done: Vec<Copied> = Vec::new();
        for file in files {
            let kind = file.kind;
            // Codex takes a comma for the end of one path.
            let name = match session.agent {
                AgentKind::Codex if kind == AttachmentKind::Image => file.name.replace(',', "_"),
                AgentKind::Codex | AgentKind::Claude | AgentKind::Opencode => file.name,
            };
            let name = free_name(&name, &taken);
            taken.insert(folded(&name));
            match put_file(ws, &session.path, &name, &file.source).await {
                Ok(bytes) => {
                    let folder = session.path.trim_end_matches('/');
                    done.push(Copied {
                        path: format!("{folder}/.switchyard/attachments/{name}"),
                        bytes,
                        name,
                        kind,
                        first,
                    });
                }
                Err(e) => {
                    // What this call made, and nothing else.
                    let mut made: Vec<String> = done.iter().map(|c| c.name.clone()).collect();
                    made.push(format!("{ATTACHMENT_PART}{name}"));
                    let _ = ws.remove_attachments(&session.path, made).await;
                    return Err(format!("{name} could not be copied: {e}"));
                }
            }
        }
        let mut all = self.copies(&session.id);
        all.extend(done.iter().cloned());
        self.keep_copies(&session.id, &all);
        Ok(done)
    }

    /// The files of the first message: copied now when they still wait, else what was copied.
    pub(super) async fn first_attachments(
        &self,
        session: &Session,
        ws: &Workspace,
    ) -> Result<FirstFiles, String> {
        let first: Vec<Copied> = match self.staged(&session.id) {
            Some(files) => {
                // What a failed start could not take back would be copied a second time.
                self.take_back_attachments(session, ws).await;
                self.copy_in(session, ws, files, true).await?
            }
            None => {
                let mut copies = self.copies(&session.id);
                copies.retain(|c| c.first);
                copies
            }
        };
        let mut files = FirstFiles::default();
        for copy in first {
            // Codex takes a comma anywhere for the end of one path.
            let image = match session.agent {
                AgentKind::Codex => !copy.path.contains(','),
                // It opens a picture by its path, which its first message names.
                AgentKind::Claude | AgentKind::Opencode => false,
            };
            files.unpassed |=
                session.agent == AgentKind::Opencode && copy.kind == AttachmentKind::Image;
            if image && copy.kind == AttachmentKind::Image {
                files.images.push(copy.path.clone());
            }
            files.paths.push(copy.path);
        }
        Ok(files)
    }

    /// Removes the copies of this agent from its folder.
    pub(super) async fn take_back_attachments(&self, session: &Session, ws: &Workspace) {
        let copies = self.copies(&session.id);
        if copies.is_empty() || session.path.is_empty() {
            return;
        }
        let names = copies.into_iter().map(|c| c.name).collect();
        match ws.remove_attachments(&session.path, names).await {
            Ok(()) => self.keep_copies(&session.id, &[]),
            Err(e) => tracing::warn!(session = %session.id, "attached files are left: {}", e.0),
        }
    }

    /// Gives the agent one file that Switchyard makes: `write` puts it among the attachments
    /// under the free name it is told, and says how long it is and what more there is to say.
    pub(super) async fn attach_made<T, F>(
        &self,
        id: &str,
        wanted: &str,
        write: impl FnOnce(Session, Workspace, String) -> F,
    ) -> Result<(AttachedFile, T, Vec<Step>), RpcError>
    where
        F: std::future::Future<Output = Result<(u64, T), RpcError>>,
    {
        let session = self.session(id)?;
        if super::is_over(session.state)
            || session.state == SessionState::Preparing
            || session.path.is_empty()
        {
            return Err(conflict("the agent takes no files in the current state"));
        }
        let lock = {
            let mut locks = self.attaching.lock().unwrap();
            locks.entry(id.to_string()).or_default().clone()
        };
        let _one = lock.lock().await;
        self.takes_files(&session.host, Some(&session.path)).await?;
        let ws = self.workspace(&session.host)?;
        let taken: HashSet<String> = ws
            .attachments(&session.path)
            .await
            .map_err(|e| conflict(e.0))?
            .iter()
            .map(|name| folded(name))
            .collect();
        let name = free_name(wanted, &taken);
        let full = || conflict("the agent has 200 MB of files: that is the most");
        let used: u64 = self.copies(id).iter().map(|c| c.bytes).sum();
        if used >= AGENT_BYTES {
            return Err(full());
        }
        let written = write(session.clone(), ws.clone(), name.clone()).await;
        let made = vec![name.clone(), format!("{ATTACHMENT_PART}{name}")];
        let (bytes, more) = match written {
            Ok((bytes, _)) if used + bytes > AGENT_BYTES => {
                let _ = ws.remove_attachments(&session.path, made).await;
                return Err(full());
            }
            Ok(written) => written,
            Err(e) => {
                let _ = ws.remove_attachments(&session.path, made).await;
                return Err(e);
            }
        };
        let folder = session.path.trim_end_matches('/');
        let copy = Copied {
            path: format!("{folder}/.switchyard/attachments/{name}"),
            bytes,
            name,
            kind: AttachmentKind::Text,
            first: false,
        };
        let mut all = self.copies(id);
        all.push(copy.clone());
        self.keep_copies(id, &all);
        self.limits_owner_wrote(id);
        let paste = vec![Step::Paste(quoted(&copy.path))];
        let file = AttachedFile {
            name: copy.name,
            path: copy.path,
            bytes: copy.bytes,
            kind: copy.kind,
        };
        Ok((file, more, paste))
    }

    pub(super) async fn sessions_attach(&self, p: AttachFiles) -> ApiResult {
        let session = self.session(&p.id)?;
        if super::is_over(session.state)
            || session.state == SessionState::Preparing
            || session.path.is_empty()
        {
            return Err(conflict("the agent takes no files in the current state"));
        }
        // One at a time for an agent, so that two calls do not take the same name.
        let lock = {
            let mut locks = self.attaching.lock().unwrap();
            locks.entry(p.id.clone()).or_default().clone()
        };
        let _one = lock.lock().await;
        self.takes_files(&session.host, Some(&session.path)).await?;
        let used = self.copies(&p.id).iter().map(|c| c.bytes).sum();
        let files = tokio::task::spawn_blocking(move || read(&p.paths, used))
            .await
            .map_err(internal)??;
        let ws = self.workspace(&session.host)?;
        let done = self
            .copy_in(&session, &ws, files, false)
            .await
            .map_err(conflict)?;
        self.limits_owner_wrote(&p.id);
        let paste = done
            .iter()
            .map(|c| quoted(&c.path))
            .collect::<Vec<_>>()
            .join(" ");
        to_value(&switchyard_proto::Attached {
            steps: vec![Step::Paste(paste)],
            files: done
                .into_iter()
                .map(|c| AttachedFile {
                    name: c.name,
                    path: c.path,
                    bytes: c.bytes,
                    kind: c.kind,
                })
                .collect(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_name_keeps_its_extension() {
        let name = free_name(&format!("{}.png", "é".repeat(200)), &HashSet::new());
        assert!(name.len() <= NAME && name.ends_with(".png"), "{name}");
    }
}
