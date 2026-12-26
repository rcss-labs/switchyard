//! Search old work (`search.*`): keeps the index of this computer's conversations up to date in
//! the background and answers from it. The index itself is `switchyard_search`.

use super::{invalid, not_found, store_err, to_value, ApiResult, Engine};
use crate::api::Scope;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use switchyard_proto::*;
use switchyard_search::{Index, Progress, Roots, SearchError};
use switchyard_workspace::expand_tilde;

/// After a start, before the first look: the app comes first.
const FIRST_LOOK: Duration = Duration::from_secs(15);
/// Between two looks for what was added.
const EVERY: Duration = Duration::from_secs(60);
/// Between two events while the index is filled.
const TELL_EVERY: Duration = Duration::from_secs(1);

pub(crate) struct Searcher {
    file: PathBuf,
    index: OnceLock<Arc<Index>>,
    progress: Mutex<(bool, Progress)>,
    /// Ends the wait for the next look.
    wake: tokio::sync::Notify,
    /// Held while a pass writes the index.
    pass: Mutex<()>,
    /// Raised to end the pass that runs.
    generation: AtomicU64,
}

impl Searcher {
    pub(crate) fn new(data_dir: &Path) -> Self {
        Self {
            file: data_dir.join("search.db"),
            index: OnceLock::new(),
            progress: Mutex::default(),
            wake: tokio::sync::Notify::new(),
            pass: Mutex::new(()),
            generation: AtomicU64::new(0),
        }
    }

    pub(super) fn open(&self) -> Result<Arc<Index>, SearchError> {
        if let Some(index) = self.index.get() {
            return Ok(index.clone());
        }
        let index = Arc::new(Index::open(&self.file)?);
        Ok(self.index.get_or_init(|| index).clone())
    }

    /// Ends a pass that runs, for a stop of Core.
    pub(crate) fn stop(&self) {
        self.generation.fetch_add(1, Ordering::SeqCst);
    }
}

fn failed(error: impl std::fmt::Display) -> RpcError {
    RpcError {
        code: error_code::INTERNAL,
        message: error.to_string(),
        data: None,
    }
}

fn conflict(message: impl Into<String>) -> RpcError {
    RpcError {
        code: error_code::CONFLICT,
        message: message.into(),
        data: None,
    }
}

/// The thread gives way to what the owner does.
fn low_priority() {
    #[cfg(target_os = "macos")]
    // SAFETY: sets a property of the calling thread and touches no memory.
    unsafe {
        libc::pthread_set_qos_class_self_np(libc::qos_class_t::QOS_CLASS_UTILITY, 0);
    }
    #[cfg(target_os = "linux")]
    // SAFETY: as above; on Linux a niceness is a thread's own.
    unsafe {
        libc::setpriority(libc::PRIO_PROCESS, 0, 10);
    }
}

pub(crate) async fn index_loop(engine: Arc<Engine>) {
    let mut stop = engine.stop.subscribe();
    let mut wait = FIRST_LOOK;
    loop {
        tokio::select! {
            _ = tokio::time::sleep(wait) => {}
            _ = engine.search.wake.notified() => {}
            _ = stop.changed() => return,
        }
        wait = EVERY;
        let (done, told) = tokio::sync::oneshot::channel();
        let working = engine.clone();
        // A thread of its own: the priority would stay with one of the pool.
        let spawned = std::thread::Builder::new()
            .name("search-index".into())
            .spawn(move || {
                low_priority();
                working.index_pass();
                let _ = done.send(());
            });
        if spawned.is_ok() {
            tokio::select! {
                _ = told => {}
                _ = stop.changed() => return,
            }
        }
    }
}

impl Engine {
    fn conversation_roots(&self) -> Roots {
        let programs = &self.cfg.programs;
        let mut codex = vec![programs.codex_home(&self.cfg.home).join("sessions")];
        // Earlier versions gave each agent a `CODEX_HOME` of its own.
        let own = std::fs::read_dir(self.cfg.data_dir.join("sessions"));
        for agent in own.into_iter().flatten().flatten() {
            codex.push(agent.path().join(".switchyard/sessions"));
        }
        Roots {
            claude: vec![programs.claude_home(&self.cfg.home).join("projects")],
            codex,
        }
    }

    /// One look over the files. Blocks.
    pub(super) fn index_pass(&self) {
        let _pass = self.search.pass.lock().unwrap_or_else(|e| e.into_inner());
        let generation = self.search.generation.load(Ordering::SeqCst);
        let index = match self.search.open() {
            Ok(index) => index,
            Err(e) => return tracing::warn!("{e}"),
        };
        let before = index.status().unwrap_or_default();
        let mut told = Instant::now();
        let mut worked = false;
        let outcome = index.update(&self.conversation_roots(), &mut |progress| {
            let going =
                generation == self.search.generation.load(Ordering::SeqCst) && !*self.stop.borrow();
            // A look that only finds everything as it was is not "indexing": an app that hears
            // of it searches again, which starts the next look.
            *self.search.progress.lock().unwrap() = (going && progress.changed, *progress);
            if progress.changed && told.elapsed() >= TELL_EVERY {
                told = Instant::now();
                worked = true;
                self.tell_index();
            }
            going
        });
        if let Err(e) = outcome {
            tracing::warn!("{e}");
        }
        self.search.progress.lock().unwrap().0 = false;
        let after = index.status().unwrap_or_default();
        if worked || after.conversations != before.conversations {
            self.tell_index();
        }
    }

    fn index_status(&self) -> Result<SearchStatus, RpcError> {
        let mut status = self
            .search
            .open()
            .and_then(|index| index.status())
            .map_err(failed)?;
        let (indexing, progress) = *self.search.progress.lock().unwrap();
        status.indexing = indexing;
        status.files_done = progress.files_done;
        status.files_total = progress.files_total;
        status.bytes_done = progress.bytes_done;
        status.bytes_total = progress.bytes_total;
        Ok(status)
    }

    fn tell_index(&self) {
        if let Ok(status) = self.index_status() {
            self.bus.publish(&Event::SearchIndexChanged(status));
        }
    }

    /// Which agent has which conversation.
    fn conversations_of_agents(&self) -> Result<HashMap<(AgentKind, String), String>, RpcError> {
        let mut out = HashMap::new();
        for session in self.store.list_sessions().map_err(store_err)? {
            let all = session.earlier_conversations.iter();
            for conversation in all.chain(&session.conversation_id) {
                out.insert((session.agent, conversation.clone()), session.id.clone());
            }
        }
        Ok(out)
    }

    fn folder_exists(&self, folder: &str) -> bool {
        !folder.is_empty() && expand_tilde(folder, &self.cfg.home).is_dir()
    }

    /// Runs `work` on the index away from the runtime.
    async fn with_index<T: Send + 'static>(
        &self,
        work: impl FnOnce(&Index) -> Result<T, SearchError> + Send + 'static,
    ) -> Result<T, RpcError> {
        let index = self.search.open().map_err(failed)?;
        tokio::task::spawn_blocking(move || work(&index))
            .await
            .map_err(failed)?
            .map_err(|e| match e {
                SearchError::TooManyWords => invalid(e.to_string()),
                e => failed(e),
            })
    }

    pub(super) async fn search_query(&self, query: SearchQuery) -> ApiResult {
        // What the owner just did should be found too.
        self.search.wake.notify_one();
        let asked = query.clone();
        let mut results = self.with_index(move |index| index.search(&asked)).await?;
        let agents = self.conversations_of_agents()?;
        for hit in &mut results.hits {
            let conversation = hit.key.split_once(':').map_or("", |k| k.1);
            hit.session_id = agents.get(&(hit.agent, conversation.to_string())).cloned();
            hit.folder_exists = self.folder_exists(&hit.folder);
        }
        let hosts = self.store.list_hosts().map_err(store_err)?;
        results.not_searched = hosts.into_iter().map(|h| h.name).collect();
        results.status = self.index_status()?;
        to_value(&results)
    }

    pub(super) async fn search_conversation(&self, ask: SearchConversation) -> ApiResult {
        let key = ask.key.clone();
        let mut view = self
            .with_index(move |index| index.conversation(&ask))
            .await?
            .ok_or_else(|| not_found("conversation"))?;
        let conversation = key.split_once(':').map_or("", |k| k.1).to_string();
        view.session_id = self
            .conversations_of_agents()?
            .get(&(view.agent, conversation))
            .cloned();
        view.folder_exists = self.folder_exists(&view.folder);
        to_value(&view)
    }

    pub(super) async fn search_status(&self) -> ApiResult {
        let mut status = self.index_status()?;
        status.projects = self.with_index(|index| index.projects()).await?;
        to_value(&status)
    }

    pub(super) async fn search_rebuild(&self) -> ApiResult {
        // One that cannot be opened is broken: it is only an index, and goes.
        let index = self.search.open().ok();
        self.search.stop();
        let engine = self.arc();
        tokio::task::spawn_blocking(move || {
            let _pass = engine.search.pass.lock().unwrap_or_else(|e| e.into_inner());
            *engine.search.progress.lock().unwrap() = Default::default();
            match index {
                Some(index) => index.clear(),
                None => Index::remove(&engine.search.file),
            }
        })
        .await
        .map_err(failed)?
        .map_err(failed)?;
        self.search.wake.notify_one();
        let status = self.index_status()?;
        self.bus.publish(&Event::SearchIndexChanged(status.clone()));
        to_value(&status)
    }

    /// Starts an agent that goes on with a conversation, in its folder or in another one.
    pub(super) async fn search_continue(&self, scope: &Scope, ask: SearchContinue) -> ApiResult {
        let key = ask.key.clone();
        let about = self
            .with_index(move |index| index.about(&key))
            .await?
            .ok_or_else(|| not_found("conversation"))?;
        if self
            .conversations_of_agents()?
            .contains_key(&(about.agent, about.conversation.clone()))
        {
            return Err(conflict(
                "an agent of Switchyard has this conversation: open it",
            ));
        }
        if about.gone {
            return Err(conflict("the original is gone, so it cannot be continued"));
        }
        // The id goes into a command line of the tool.
        if !about
            .conversation
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-')
            || about.conversation.starts_with('-')
        {
            return Err(invalid("that is not the id of a conversation"));
        }
        let folder = ask
            .folder
            .filter(|f| !f.trim().is_empty())
            .unwrap_or(about.folder);
        if !self.folder_exists(&folder) {
            return Err(conflict(format!(
                "the folder {folder} is gone; choose another"
            )));
        }
        let request = CreateSession {
            bundles: Default::default(),
            name: Some(about.title.chars().take(60).collect()),
            workspace: WorkspaceRequest::Folder { path: folder },
            source_item_id: None,
            agent: Some(about.agent),
            // Where the conversation is, whoever asks.
            host: Some(LOCAL_HOST.to_string()),
            first_prompt: None,
            remote_control: None,
            attachments: Vec::new(),
        };
        self.create_for_caller(scope, request, Some(about.conversation))
            .await
    }
}
