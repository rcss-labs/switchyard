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

const FILES: usize = 20;
const FILE_BYTES: u64 = 25 * 1024 * 1024;
const AGENT_BYTES: u64 = 200 * 1024 * 1024;
/// A part, so that its line of the link stays below 1 MiB.
const PART: usize = 512 * 1024;
/// The longest name that is kept, in bytes.
const NAME: usize = 200;

/// One of the owner's files, read.
pub(super) struct Picked {
    name: String,
    data: Vec<u8>,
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
}

impl FirstFiles {
    pub(super) fn add_to(self, options: &mut LaunchOptions) {
        if self.paths.is_empty() {
            return;
        }
        let list = format!("Attached files:\n{}", self.paths.join("\n"));
        options.first_prompt = Some(match options.first_prompt.take() {
            Some(prompt) => format!("{prompt}\n\n{list}"),
            None => list,
        });
        options.images = self.images;
    }
}

fn refused(path: &str, reason: &str) -> RpcError {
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
            let mut data = Vec::new();
            std::fs::File::open(path)
                .and_then(|f| f.take(FILE_BYTES + 1).read_to_end(&mut data))
                .map_err(|_| refused(path, "it cannot be read"))?;
            if data.len() as u64 > FILE_BYTES {
                return Err(refused(path, "larger than 25 MB"));
            }
            let name = Path::new(path).file_name().unwrap_or_default();
            Ok(Picked {
                name: name.to_string_lossy().into_owned(),
                data,
            })
        })
        .collect()
}

fn kind_of(name: &str, data: &[u8]) -> AttachmentKind {
    let extension = Path::new(name)
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase());
    match extension.as_deref() {
        Some("png" | "jpg" | "jpeg" | "gif" | "webp") => AttachmentKind::Image,
        _ if !data.contains(&0) && std::str::from_utf8(data).is_ok() => AttachmentKind::Text,
        _ => AttachmentKind::Other,
    }
}

/// The stem and the extension with its point.
fn parts(name: &str) -> (&str, &str) {
    match name.rfind('.') {
        Some(at) if at > 0 && name.len() - at < 20 => name.split_at(at),
        _ => (name, ""),
    }
}

/// A name that is not taken: without control characters, and with "-2" and so on when needed.
fn free_name(name: &str, taken: &HashSet<String>) -> String {
    let clean: String = name
        .chars()
        .map(|c| if c.is_control() { '_' } else { c })
        .collect();
    let (stem, extension) = parts(&clean);
    let mut end = stem.len().min(NAME - extension.len());
    while !stem.is_char_boundary(end) {
        end -= 1;
    }
    let stem = &stem[..end];
    let mut name = format!("{stem}{extension}");
    let mut number = 1;
    while taken.contains(&name) || name == ".gitignore" {
        number += 1;
        name = format!("{stem}-{number}{extension}");
    }
    name
}

/// For a shell, and for the tools that read a dropped path as one does.
fn quoted(path: &str) -> String {
    format!("'{}'", path.replace('\'', "'\\''"))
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
    async fn takes_files(&self, host: &str, folder: Option<&str>) -> Result<(), RpcError> {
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

    /// Keeps them until the agent has its folder; the app may remove its own at once.
    pub(super) fn stage_attachments(&self, id: &str, files: Vec<Picked>) -> Result<(), RpcError> {
        if files.is_empty() {
            return Ok(());
        }
        let dir = self.staged_dir(id);
        std::fs::create_dir_all(&dir).map_err(internal)?;
        let mut names = Vec::new();
        for (number, file) in files.iter().enumerate() {
            std::fs::write(dir.join(number.to_string()), &file.data).map_err(internal)?;
            names.push(&file.name);
        }
        let list = serde_json::to_vec(&names).map_err(internal)?;
        std::fs::write(dir.join("names.json"), list).map_err(internal)
    }

    fn staged(&self, id: &str) -> Option<Vec<Picked>> {
        let dir = self.staged_dir(id);
        let names: Vec<String> =
            serde_json::from_slice(&std::fs::read(dir.join("names.json")).ok()?).ok()?;
        names
            .into_iter()
            .enumerate()
            .map(|(number, name)| {
                let data = std::fs::read(dir.join(number.to_string())).ok()?;
                Some(Picked { name, data })
            })
            .collect()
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
            .into_iter()
            .collect();
        let mut done: Vec<Copied> = Vec::new();
        for file in files {
            let kind = kind_of(&file.name, &file.data);
            // Codex takes a comma for the end of one path.
            let name = match (session.agent, kind) {
                (AgentKind::Codex, AttachmentKind::Image) => file.name.replace(',', "_"),
                _ => file.name,
            };
            let name = free_name(&name, &taken);
            taken.insert(name.clone());
            let folder = session.path.trim_end_matches('/');
            done.push(Copied {
                path: format!("{folder}/.switchyard/attachments/{name}"),
                bytes: file.data.len() as u64,
                name: name.clone(),
                kind,
                first,
            });
            let mut offset = 0;
            loop {
                let end = file.data.len().min(offset + PART);
                let data =
                    base64::engine::general_purpose::STANDARD.encode(&file.data[offset..end]);
                let last = end == file.data.len();
                let put = ws.put_attachment(&session.path, &name, offset as u64, data, last);
                if let Err(e) = put.await {
                    let names = done.iter().map(|c| c.name.clone()).collect();
                    let _ = ws.remove_attachments(&session.path, names).await;
                    return Err(format!("{name} could not be copied: {}", e.0));
                }
                if last {
                    break;
                }
                offset = end;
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
            Some(files) => self.copy_in(session, ws, files, true).await?,
            None => {
                let mut copies = self.copies(&session.id);
                copies.retain(|c| c.first);
                copies
            }
        };
        let mut files = FirstFiles::default();
        for copy in first {
            if session.agent == AgentKind::Codex && copy.kind == AttachmentKind::Image {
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
