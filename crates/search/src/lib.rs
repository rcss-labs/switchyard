//! Full-text search over the conversations of Claude Code and Codex: their files are only read,
//! and the index is a SQLite database (FTS5) for the owner alone.
//!
//! The words are cut by FTS5's `unicode61`, which keeps the index small and finds words of two
//! letters, which Hebrew has many of and a trigram index cannot look up. What `unicode61` lacks for
//! Hebrew is done here: vowel points are removed before indexing (it would cut words at them), and
//! a searched word is also looked for behind the prefixes that Hebrew writes into the next word.
//! Every word also matches as the start of a longer one.
//!
//! A row of the word index has no text of its own (`content=''`) and only says that a word is in
//! a message (`detail=none`). Its id holds the conversation, the message and its kind, so that a
//! search reads nothing else.

mod text;

use chrono::{DateTime, TimeZone, Utc};
use rusqlite::{params, Connection, OptionalExtension, Transaction, TransactionBehavior};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::UNIX_EPOCH;
use switchyard_conversation::{parse, LINE_BYTES};
use switchyard_proto::{
    kinds, AgentKind, ConversationMessage, ConversationView, MessageKind, SearchConversation,
    SearchHit, SearchQuery, SearchResults, SearchStatus, LOCAL_HOST,
};

/// What the index keeps of one message; the rest is cut.
const TEXT_BYTES: usize = 64 * 1024;
const OUTPUT_BYTES: usize = 16 * 1024;
/// How much is read between two commits.
const BATCH_BYTES: u64 = 16 * 1024 * 1024;
const END_BYTES: u64 = 256;
const PAGE: u32 = 30;
/// As many as there are bits to tell them apart.
const MOST_WORDS: usize = 64;
const CONVERSATION_PAGE: u32 = 60;
/// The bits of a message id below the conversation.
const MESSAGE_BITS: u32 = 24;
const MOST_MESSAGES: i64 = (1 << (MESSAGE_BITS - 2)) - 1;

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS conversations (
    id INTEGER PRIMARY KEY, key TEXT UNIQUE NOT NULL, agent TEXT NOT NULL,
    conversation TEXT NOT NULL, folder TEXT NOT NULL DEFAULT '',
    title TEXT NOT NULL DEFAULT '', first TEXT NOT NULL DEFAULT '',
    at INTEGER NOT NULL DEFAULT 0, messages INTEGER NOT NULL DEFAULT 0,
    gone INTEGER NOT NULL DEFAULT 0, forked INTEGER NOT NULL DEFAULT 0);
CREATE TABLE IF NOT EXISTS files (
    path TEXT PRIMARY KEY, conv INTEGER, size INTEGER NOT NULL, mtime INTEGER NOT NULL,
    offset INTEGER NOT NULL, head BLOB NOT NULL);
CREATE TABLE IF NOT EXISTS messages (
    id INTEGER PRIMARY KEY, at INTEGER, cut INTEGER NOT NULL, text TEXT NOT NULL);
CREATE VIRTUAL TABLE IF NOT EXISTS words USING fts5(
    text, content='', contentless_delete=1, detail=none,
    tokenize='unicode61 remove_diacritics 2');
";

/// Which reading of the conversation files the index holds: raised when more, or other, is read
/// of them, so that the files an index of before holds are read again.
const READER: i64 = 1;

#[derive(Debug, thiserror::Error)]
pub enum SearchError {
    #[error("search for at most 64 different words at once")]
    TooManyWords,
    #[error("search index: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("search index: {0}")]
    Io(#[from] std::io::Error),
}

pub type Result<T> = std::result::Result<T, SearchError>;

/// Where the conversations are: folders like `~/.claude/projects` and `~/.codex/sessions`.
#[derive(Debug, Clone, Default)]
pub struct Roots {
    pub claude: Vec<PathBuf>,
    pub codex: Vec<PathBuf>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Progress {
    pub files_done: u64,
    pub files_total: u64,
    pub bytes_done: u64,
    pub bytes_total: u64,
    /// This look found something new, changed or gone.
    pub changed: bool,
}

/// One conversation, as `search.continue` needs it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct About {
    pub agent: AgentKind,
    /// The id the tool resumes it with.
    pub conversation: String,
    pub folder: String,
    pub title: String,
    pub gone: bool,
}

/// Something the owner wrote in a conversation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnerMessage {
    pub agent: AgentKind,
    /// Which conversation: its key in the index.
    pub conversation: String,
    pub folder: String,
    pub at: DateTime<Utc>,
    pub text: String,
}

pub struct Index {
    path: PathBuf,
    write: Mutex<Connection>,
    /// Searches are answered while the index is written.
    read: Mutex<Connection>,
}

fn about_in(db: &Connection, key: &str) -> rusqlite::Result<Option<About>> {
    db.query_row(
        "SELECT agent, conversation, folder, title, first, gone FROM conversations
         WHERE key = ?1",
        [key],
        |r| {
            Ok(About {
                agent: agent_of(&r.get::<_, String>(0)?),
                conversation: r.get(1)?,
                folder: r.get(2)?,
                title: title_of(r.get(3)?, r.get(4)?),
                gone: r.get(5)?,
            })
        },
    )
    .optional()
}

fn connect(path: &Path) -> Result<Connection> {
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    // SQLite gives its journal files the permissions of the database.
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(path)?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    let conn = Connection::open(path)?;
    conn.busy_timeout(std::time::Duration::from_secs(10))?;
    conn.query_row("PRAGMA journal_mode=WAL", [], |_| Ok(()))?;
    conn.execute_batch("PRAGMA synchronous=NORMAL;")?;
    upgrade(&conn)?;
    conn.execute_batch(SCHEMA)?;
    Ok(conn)
}

/// Brings an index of an older reader up to this one, in place: it may hold the only copy of
/// conversations whose files are gone. The Codex files that are still there are marked as changed,
/// so that each conversation is read anew when its file is.
fn upgrade(conn: &Connection) -> rusqlite::Result<()> {
    let version = |db: &Connection| db.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0));
    if version(conn)? >= READER {
        return Ok(());
    }
    let tx = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
    // Another may have done it while this one waited.
    if version(&tx)? < READER {
        tx.execute_batch(SCHEMA)?;
        let forked: bool = tx.query_row(
            "SELECT count(*) > 0 FROM pragma_table_info('conversations') WHERE name = 'forked'",
            [],
            |r| r.get(0),
        )?;
        if !forked {
            tx.execute_batch(
                "ALTER TABLE conversations ADD COLUMN forked INTEGER NOT NULL DEFAULT 0;",
            )?;
        }
        // Ends that no file has: what was read of it is forgotten first.
        tx.execute(
            "UPDATE files SET size = -1, head = x''
             WHERE conv IN (SELECT id FROM conversations WHERE agent = ?1)",
            [agent_name(AgentKind::Codex)],
        )?;
        tx.pragma_update(None, "user_version", READER)?;
    }
    tx.commit()
}

fn agent_name(agent: AgentKind) -> &'static str {
    kinds::of(agent).wire
}

fn agent_of(name: &str) -> AgentKind {
    AgentKind::ALL
        .iter()
        .copied()
        .find(|&kind| kinds::of(kind).wire == name)
        .unwrap_or(AgentKind::Claude)
}

fn kind_code(kind: MessageKind) -> i64 {
    match kind {
        MessageKind::Owner => 0,
        MessageKind::Agent => 1,
        MessageKind::Command => 2,
        MessageKind::Output => 3,
    }
}

fn kind_of(id: i64) -> MessageKind {
    match id & 3 {
        0 => MessageKind::Owner,
        1 => MessageKind::Agent,
        2 => MessageKind::Command,
        _ => MessageKind::Output,
    }
}

/// Commands and output are only looked at when asked for.
fn shown(id: i64, in_output: bool) -> bool {
    in_output || id & 3 < 2
}

fn number(id: i64) -> u32 {
    ((id & ((1 << MESSAGE_BITS) - 1)) >> 2) as u32
}

fn when(millis: i64) -> DateTime<Utc> {
    Utc.timestamp_millis_opt(millis)
        .single()
        .unwrap_or_default()
}

fn project(folder: &str) -> String {
    Path::new(folder)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn title_of(title: String, first: String) -> String {
    match (title.is_empty(), first.is_empty()) {
        (false, _) => title,
        (true, false) => first,
        (true, true) => "Untitled conversation".into(),
    }
}

/// `text` without what is past `longest` bytes, and whether something was cut.
fn cut(text: &str, longest: usize) -> (&str, bool) {
    if text.len() <= longest {
        return (text, false);
    }
    let mut end = longest;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    (&text[..end], true)
}

struct Found {
    path: PathBuf,
    agent: AgentKind,
    size: u64,
    mtime: i64,
}

fn found(path: PathBuf, agent: AgentKind) -> Option<Found> {
    if path.extension().is_none_or(|e| e != "jsonl") {
        return None;
    }
    let meta = std::fs::metadata(&path).ok().filter(|m| m.is_file())?;
    let mtime = meta.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
    Some(Found {
        path,
        agent,
        size: meta.len(),
        mtime: i64::try_from(mtime.as_nanos()).unwrap_or(i64::MAX),
    })
}

fn entries(dir: &Path) -> impl Iterator<Item = PathBuf> {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
}

fn rollouts(dir: &Path, depth: u8, out: &mut Vec<Found>) {
    for path in entries(dir) {
        if path.is_dir() {
            if depth < 4 {
                rollouts(&path, depth + 1, out);
            }
        } else {
            out.extend(found(path, AgentKind::Codex));
        }
    }
}

/// The conversation files, the newest first: recent work can be searched soonest.
fn files(roots: &Roots) -> Vec<Found> {
    let mut out = Vec::new();
    for &kind in AgentKind::ALL {
        if !kinds::of(kind).abilities.search {
            continue;
        }
        match kind {
            AgentKind::Claude => {
                for root in &roots.claude {
                    // `<project>/<conversation>.jsonl`; what lies deeper belongs to one of those.
                    for project in entries(root) {
                        out.extend(entries(&project).filter_map(|p| found(p, AgentKind::Claude)));
                    }
                }
            }
            AgentKind::Codex => {
                for root in &roots.codex {
                    rollouts(root, 0, &mut out);
                }
            }
            // It has no conversation files to search.
            AgentKind::Opencode => {}
        }
    }
    out.sort_by(|a, b| b.mtime.cmp(&a.mtime));
    out
}

/// The next line, or `None` when it is not whole yet. A line longer than [`LINE_BYTES`] comes
/// back empty. Also says how many bytes it took.
fn next_line(reader: &mut impl BufRead, line: &mut Vec<u8>) -> std::io::Result<Option<u64>> {
    line.clear();
    let mut taken = 0u64;
    let mut long = false;
    loop {
        let buffer = reader.fill_buf()?;
        if buffer.is_empty() {
            return Ok(None);
        }
        let end = buffer.iter().position(|b| *b == b'\n');
        let length = end.map_or(buffer.len(), |at| at + 1);
        if !long && line.len() + length > LINE_BYTES {
            long = true;
            *line = Vec::new();
        }
        if !long {
            line.extend_from_slice(&buffer[..length]);
        }
        reader.consume(length);
        taken += length as u64;
        if end.is_some() {
            return Ok(Some(taken));
        }
    }
}

/// `conv, size, mtime, offset, head` of a file that was read before.
type FileRow = (Option<i64>, i64, i64, i64, Vec<u8>);

struct Conversation {
    id: i64,
    messages: i64,
}

impl Conversation {
    fn of(tx: &Transaction, id: i64) -> rusqlite::Result<Self> {
        let messages = tx.query_row(
            "SELECT messages FROM conversations WHERE id = ?1",
            [id],
            |r| r.get(0),
        )?;
        Ok(Conversation { id, messages })
    }
}

fn file_row(db: &Connection, path: &str) -> rusqlite::Result<Option<FileRow>> {
    db.prepare_cached("SELECT conv, size, mtime, offset, head FROM files WHERE path = ?1")?
        .query_row([path], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
        })
        .optional()
}

/// The first and the last bytes of what was read, the first `offset` of a file: a file that was
/// only added to still has both.
fn ends_of(file: &mut std::fs::File, offset: u64) -> std::io::Result<Vec<u8>> {
    let length = offset.min(END_BYTES);
    let mut out = Vec::new();
    for from in [0, offset - length] {
        file.seek(SeekFrom::Start(from))?;
        file.by_ref().take(length).read_to_end(&mut out)?;
    }
    Ok(out)
}

/// Whether a file other than `path` that is still there holds the conversation. What was known
/// of files that are not is dropped.
fn held_elsewhere(tx: &Transaction, conv: i64, path: &str) -> rusqlite::Result<bool> {
    let others: Vec<String> = {
        let mut all = tx.prepare("SELECT path FROM files WHERE conv = ?1 AND path != ?2")?;
        let rows = all.query_map(params![conv, path], |r| r.get(0))?;
        rows.collect::<rusqlite::Result<_>>()?
    };
    let mut held = false;
    for other in others {
        match Path::new(&other).try_exists() {
            Ok(false) => {
                tx.execute("DELETE FROM files WHERE path = ?1", [&other])?;
            }
            _ => held = true,
        }
    }
    Ok(held)
}

fn conversation_row(
    tx: &Transaction,
    agent: AgentKind,
    conversation: &str,
) -> rusqlite::Result<i64> {
    let key = format!("{}:{conversation}", agent_name(agent));
    tx.execute(
        "INSERT OR IGNORE INTO conversations (key, agent, conversation) VALUES (?1, ?2, ?3)",
        params![key, agent_name(agent), conversation],
    )?;
    tx.query_row(
        "SELECT id FROM conversations WHERE key = ?1",
        [key],
        |row| row.get(0),
    )
}

fn add(tx: &Transaction, conv: &mut Conversation, line: parse::Line) -> rusqlite::Result<()> {
    if let Some(folder) = &line.folder {
        tx.prepare_cached("UPDATE conversations SET folder = ?2 WHERE id = ?1 AND folder = ''")?
            .execute(params![conv.id, text::clean(folder)])?;
    }
    if let Some(title) = &line.title {
        tx.prepare_cached("UPDATE conversations SET title = ?2 WHERE id = ?1")?
            .execute(params![conv.id, cut(&text::clean(title), 200).0])?;
    }
    if line.forked {
        tx.prepare_cached("UPDATE conversations SET forked = 1 WHERE id = ?1")?
            .execute([conv.id])?;
    }
    let at = line.at.map(|at| at.timestamp_millis());
    for (kind, text) in line.messages {
        let text = text::clean(&text);
        if text.trim().is_empty() || conv.messages > MOST_MESSAGES {
            continue;
        }
        let longest = match kind {
            MessageKind::Owner | MessageKind::Agent => TEXT_BYTES,
            MessageKind::Command | MessageKind::Output => OUTPUT_BYTES,
        };
        let (kept, was_cut) = cut(&text, longest);
        let id = (conv.id << MESSAGE_BITS) | (conv.messages << 2) | kind_code(kind);
        tx.prepare_cached("INSERT INTO messages (id, at, cut, text) VALUES (?1, ?2, ?3, ?4)")?
            .execute(params![id, at, was_cut, kept])?;
        tx.prepare_cached("INSERT INTO words (rowid, text) VALUES (?1, ?2)")?
            .execute(params![id, text::indexed(kept)])?;
        conv.messages += 1;
        if kind == MessageKind::Owner {
            let first = kept.lines().find(|l| !l.trim().is_empty()).unwrap_or("");
            let first: String = first.trim().chars().take(120).collect();
            tx.prepare_cached("UPDATE conversations SET first = ?2 WHERE id = ?1 AND first = ''")?
                .execute(params![conv.id, first])?;
        }
    }
    if let Some(at) = at {
        tx.prepare_cached("UPDATE conversations SET at = max(at, ?2) WHERE id = ?1")?
            .execute(params![conv.id, at])?;
    }
    Ok(())
}

/// Everything of a conversation whose file was written anew.
fn forget(tx: &Transaction, conv: i64) -> rusqlite::Result<()> {
    let from = conv << MESSAGE_BITS;
    let to = from + (1 << MESSAGE_BITS) - 1;
    tx.execute(
        "DELETE FROM words WHERE rowid BETWEEN ?1 AND ?2",
        [from, to],
    )?;
    tx.execute(
        "DELETE FROM messages WHERE id BETWEEN ?1 AND ?2",
        [from, to],
    )?;
    tx.execute(
        "UPDATE conversations SET messages = 0, at = 0, title = '', first = '', forked = 0
         WHERE id = ?1",
        [conv],
    )?;
    tx.execute(
        "UPDATE files SET offset = 0, size = -1, head = x'' WHERE conv = ?1",
        [conv],
    )?;
    Ok(())
}

impl Index {
    pub fn open(path: &Path) -> Result<Index> {
        Ok(Index {
            path: path.to_path_buf(),
            write: Mutex::new(connect(path)?),
            read: Mutex::new(connect(path)?),
        })
    }

    /// Deletes the files of the index at `path`, also of one that cannot be opened.
    pub fn remove(path: &Path) -> Result<()> {
        for suffix in ["", "-wal", "-shm"] {
            let mut name = path.as_os_str().to_owned();
            name.push(suffix);
            match std::fs::remove_file(name) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
                _ => {}
            }
        }
        Ok(())
    }

    fn write(&self) -> MutexGuard<'_, Connection> {
        self.write.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn read(&self) -> MutexGuard<'_, Connection> {
        self.read.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Reads what the files have that the index does not. `going_on` is told how far it is
    /// before every file and every batch, and stops the work by answering false.
    pub fn update(&self, roots: &Roots, going_on: &mut dyn FnMut(&Progress) -> bool) -> Result<()> {
        let files = files(roots);
        let mut progress = Progress {
            files_total: files.len() as u64,
            bytes_total: files.iter().map(|f| f.size).sum(),
            ..Progress::default()
        };
        for file in &files {
            let before = progress.bytes_done;
            if !going_on(&progress) {
                return Ok(());
            }
            match self.file(file, &mut progress, going_on) {
                Ok(()) => {}
                // A file that went away or cannot be read is left for the next time.
                Err(SearchError::Io(e)) => {
                    tracing::debug!("a conversation file was not read: {e}")
                }
                Err(e) => return Err(e),
            }
            progress.bytes_done = before + file.size;
            progress.files_done += 1;
        }
        progress.changed |= self.mark_gone()?;
        going_on(&progress);
        Ok(())
    }

    fn file(
        &self,
        file: &Found,
        progress: &mut Progress,
        going_on: &mut dyn FnMut(&Progress) -> bool,
    ) -> Result<()> {
        let path = file.path.to_string_lossy().into_owned();
        // Most files have not changed: that is seen without waiting to write.
        let unchanged = |row: &FileRow| row.1 == file.size as i64 && row.2 == file.mtime;
        // The lock is given back before the row is looked at.
        let known = file_row(&self.write(), &path)?;
        if let Some(row) = known.filter(unchanged) {
            if let Some(conv) = row.0 {
                let back = self.write().execute(
                    "UPDATE conversations SET gone = 0 WHERE id = ?1 AND gone = 1",
                    [conv],
                )?;
                progress.changed |= back > 0;
            }
            return Ok(());
        }
        let mut handle = std::fs::File::open(&file.path)?;
        progress.changed = true;
        let mut line = Vec::new();
        let mut whole = false;
        while !whole {
            let mut db = self.write();
            // Another writer of this index waits, and then sees what was read here.
            let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let row = file_row(&tx, &path)?;
            if row.as_ref().is_some_and(unchanged) {
                break;
            }
            let (conv, _, _, offset, ends) = row.unwrap_or((None, -1, 0, 0, Vec::new()));
            let mut offset = offset as u64;
            // Written anew, not only added to.
            if offset > file.size || (offset > 0 && ends != ends_of(&mut handle, offset)?) {
                if let Some(conv) = conv {
                    forget(&tx, conv)?;
                }
                offset = 0;
            }
            let from_start = offset == 0;
            handle.seek(SeekFrom::Start(offset))?;
            let mut reader = BufReader::with_capacity(256 * 1024, &mut handle);
            let mut current = match conv {
                Some(id) => Some(Conversation::of(&tx, id)?),
                None => None,
            };
            let mut batch = 0;
            while batch < BATCH_BYTES {
                let Some(taken) = next_line(&mut reader, &mut line)? else {
                    whole = true;
                    break;
                };
                offset += taken;
                batch += taken;
                let Some(parsed) = parse::line(file.agent, &line) else {
                    continue;
                };
                if current.is_none() {
                    let id = match file.agent {
                        // Claude names the file after the conversation.
                        AgentKind::Claude => file
                            .path
                            .file_stem()
                            .map(|s| s.to_string_lossy().into_owned()),
                        AgentKind::Codex => parsed.conversation.clone(),
                        AgentKind::Opencode => None,
                    };
                    if let Some(id) = id {
                        let id = conversation_row(&tx, file.agent, &id)?;
                        if from_start && !held_elsewhere(&tx, id, &path)? {
                            forget(&tx, id)?;
                        }
                        current = Some(Conversation::of(&tx, id)?);
                    }
                }
                if let Some(current) = &mut current {
                    add(&tx, current, parsed)?;
                }
            }
            drop(reader);
            let conv = current.as_ref().map(|c| c.id);
            if let Some(current) = &current {
                tx.execute(
                    "UPDATE conversations SET messages = ?2, gone = 0,
                     at = CASE WHEN at = 0 THEN ?3 ELSE at END WHERE id = ?1",
                    params![current.id, current.messages, file.mtime / 1_000_000],
                )?;
            }
            // Unfinished until the whole file is read, so that a stop is taken up again.
            let (size, mtime) = if whole {
                (file.size as i64, file.mtime)
            } else {
                (-1, 0)
            };
            let ends = ends_of(&mut handle, offset)?;
            tx.execute(
                "INSERT OR REPLACE INTO files (path, conv, size, mtime, offset, head)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![path, conv, size, mtime, offset as i64, ends],
            )?;
            tx.commit()?;
            drop(db);
            if !whole {
                progress.bytes_done += batch;
                if !going_on(progress) {
                    break;
                }
            }
        }
        Ok(())
    }

    /// Marks the conversations of which no file is left.
    /// True when a file is gone since the last look.
    fn mark_gone(&self) -> Result<bool> {
        let mut db = self.write();
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let known: Vec<(String, Option<i64>)> = {
            let mut all = tx.prepare("SELECT path, conv FROM files")?;
            let rows = all.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        let mut any = false;
        for (path, conv) in known {
            // Only a file that is certainly not there: an error says nothing.
            if matches!(Path::new(&path).try_exists(), Ok(false)) {
                tx.execute("DELETE FROM files WHERE path = ?1", [&path])?;
                any = true;
                if let Some(conv) = conv {
                    tx.execute(
                        "UPDATE conversations SET gone = 1 WHERE id = ?1
                         AND NOT EXISTS (SELECT 1 FROM files WHERE conv = ?1)",
                        [conv],
                    )?;
                }
            }
        }
        tx.commit()?;
        Ok(any)
    }

    /// Deletes everything; the next [`Self::update`] builds it again.
    pub fn clear(&self) -> Result<()> {
        let mut write = self.write();
        let mut read = self.read();
        // The files go, so that nothing of the text stays in free pages.
        *write = Connection::open_in_memory()?;
        *read = Connection::open_in_memory()?;
        Self::remove(&self.path)?;
        *write = connect(&self.path)?;
        *read = connect(&self.path)?;
        Ok(())
    }

    pub fn status(&self) -> Result<SearchStatus> {
        let db = self.read();
        let conversations: i64 = db.query_row(
            "SELECT count(*) FROM conversations WHERE messages > 0",
            [],
            |r| r.get(0),
        )?;
        let size = |suffix: &str| {
            let mut name = self.path.clone().into_os_string();
            name.push(suffix);
            std::fs::metadata(name).map_or(0, |m| m.len())
        };
        Ok(SearchStatus {
            conversations: conversations as u64,
            index_bytes: size("") + size("-wal"),
            ..SearchStatus::default()
        })
    }

    /// The last part of every folder that has a conversation, for the filter.
    pub fn projects(&self) -> Result<Vec<String>> {
        let db = self.read();
        let mut all = db.prepare("SELECT DISTINCT folder FROM conversations WHERE messages > 0")?;
        let folders = all.query_map([], |r| r.get::<_, String>(0))?;
        let mut out: Vec<String> = folders
            .collect::<rusqlite::Result<Vec<_>>>()?
            .iter()
            .map(|folder| project(folder))
            .filter(|name| !name.is_empty())
            .collect();
        out.sort();
        out.dedup();
        Ok(out)
    }

    pub fn search(&self, query: &SearchQuery) -> Result<SearchResults> {
        let status = self.status()?;
        let mut results = SearchResults {
            hits: Vec::new(),
            more: false,
            not_searched: Vec::new(),
            status,
        };
        let terms = text::terms(&query.words);
        if terms.is_empty() || query.host.as_deref().is_some_and(|h| h != LOCAL_HOST) {
            return Ok(results);
        }
        if terms.len() > MOST_WORDS {
            return Err(SearchError::TooManyWords);
        }
        let db = self.read();
        // All of it sees the index as it is now, whatever is written meanwhile.
        let _view = db.unchecked_transaction()?;
        // For every message with a word: which of the words it has.
        let mut messages: HashMap<i64, u64> = HashMap::new();
        for (place, term) in terms.iter().enumerate() {
            let mut matching = db.prepare_cached("SELECT rowid FROM words WHERE words MATCH ?1")?;
            let mut rows = matching.query([term.query()])?;
            while let Some(row) = rows.next()? {
                let id: i64 = row.get(0)?;
                if shown(id, query.in_output) {
                    *messages.entry(id).or_default() |= 1 << place;
                }
            }
        }
        struct Match {
            /// Every word there is in the conversation.
            words: u64,
            /// The message that says most: how many words, whether it was said, how late.
            best: (u32, bool, i64),
        }
        let mut matches: HashMap<i64, Match> = HashMap::new();
        for (id, words) in messages {
            let here = (words.count_ones(), id & 3 < 2, id);
            let entry = matches.entry(id >> MESSAGE_BITS).or_insert(Match {
                words: 0,
                best: here,
            });
            entry.words |= words;
            entry.best = entry.best.max(here);
        }
        let all = u64::MAX >> (64 - terms.len());
        let mut found: Vec<(bool, i64, i64, i64)> = Vec::new();
        let mut about =
            db.prepare_cached("SELECT agent, folder, at FROM conversations WHERE id = ?1")?;
        for (conv, m) in matches.iter().filter(|(_, m)| m.words == all) {
            let (agent, folder, at): (String, String, i64) =
                about.query_row([conv], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
            let kept = query.agent.is_none_or(|a| a == agent_of(&agent))
                && query
                    .project
                    .as_deref()
                    .is_none_or(|p| p == project(&folder))
                && query.since.is_none_or(|t| at >= t.timestamp_millis())
                && query.until.is_none_or(|t| at <= t.timestamp_millis());
            if kept {
                let together = m.best.0 as usize == terms.len();
                found.push((together, at, *conv, m.best.2));
            }
        }
        found.sort_by(|a, b| b.cmp(a));
        let limit = query.limit.unwrap_or(PAGE).clamp(1, 200) as usize;
        let offset = query.offset as usize;
        results.more = found.len() > offset + limit;
        let mut hit = db.prepare_cached(
            "SELECT key, agent, folder, title, first, gone FROM conversations WHERE id = ?1",
        )?;
        let mut said = db.prepare_cached("SELECT text FROM messages WHERE id = ?1")?;
        for (_, at, conv, message) in found.into_iter().skip(offset).take(limit) {
            let body: String = said.query_row([message], |r| r.get(0))?;
            results.hits.push(hit.query_row([conv], |r| {
                let folder: String = r.get(2)?;
                Ok(SearchHit {
                    key: r.get(0)?,
                    agent: agent_of(&r.get::<_, String>(1)?),
                    host: LOCAL_HOST.to_string(),
                    title: title_of(r.get(3)?, r.get(4)?),
                    project: project(&folder),
                    folder,
                    at: when(at),
                    message: number(message),
                    lines: text::excerpt(&body, &terms),
                    gone: r.get(5)?,
                    folder_exists: false,
                    session_id: None,
                })
            })?);
        }
        Ok(results)
    }

    /// What the owner wrote since `since` in conversations of these folders or below them, the
    /// newest first. The first message of a conversation is its task and is not given, unless the
    /// conversation is a fork.
    pub fn owner_messages(
        &self,
        folders: &[String],
        since: DateTime<Utc>,
    ) -> Result<Vec<OwnerMessage>> {
        let db = self.read();
        let mut all = db.prepare(
            "SELECT c.agent, c.key, c.folder, m.at, m.text FROM messages m
             JOIN conversations c ON c.id = m.id >> ?1
             WHERE m.id & 3 = 0 AND m.at >= ?2 AND (c.forked = 1 OR m.id > (
                 SELECT MIN(id) FROM messages
                 WHERE id & 3 = 0 AND id BETWEEN c.id << ?1 AND ((c.id + 1) << ?1) - 1))
             ORDER BY m.at DESC, m.id DESC",
        )?;
        let inside = |folder: &str| {
            folders.iter().any(|asked| {
                folder
                    .strip_prefix(asked.as_str())
                    .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
            })
        };
        let rows = all.query_map(params![MESSAGE_BITS, since.timestamp_millis()], |r| {
            Ok(OwnerMessage {
                agent: agent_of(&r.get::<_, String>(0)?),
                conversation: r.get(1)?,
                folder: r.get(2)?,
                at: when(r.get(3)?),
                text: r.get(4)?,
            })
        })?;
        let mut out = Vec::new();
        for message in rows {
            let message = message?;
            if inside(&message.folder) {
                out.push(message);
            }
        }
        Ok(out)
    }

    pub fn about(&self, key: &str) -> Result<Option<About>> {
        Ok(about_in(&self.read(), key)?)
    }

    /// A page of a conversation. `folder_exists` and `session_id` are left to the caller.
    pub fn conversation(&self, ask: &SearchConversation) -> Result<Option<ConversationView>> {
        let db = self.read();
        let _view = db.unchecked_transaction()?;
        let Some(about) = about_in(&db, &ask.key)? else {
            return Ok(None);
        };
        let conv: i64 = db.query_row(
            "SELECT id FROM conversations WHERE key = ?1",
            [&ask.key],
            |r| r.get(0),
        )?;
        let from = conv << MESSAGE_BITS;
        let to = from + (1 << MESSAGE_BITS) - 1;
        let terms = text::terms(&ask.words);
        let mut matches = Vec::new();
        for term in &terms {
            let mut matching = db.prepare_cached(
                "SELECT rowid FROM words WHERE words MATCH ?1 AND rowid BETWEEN ?2 AND ?3",
            )?;
            let mut rows = matching.query(params![term.query(), from, to])?;
            while let Some(row) = rows.next()? {
                let id: i64 = row.get(0)?;
                if shown(id, ask.in_output) {
                    matches.push(number(id));
                }
            }
        }
        matches.sort_unstable();
        matches.dedup();

        let ids: Vec<i64> = {
            let mut all = db
                .prepare_cached("SELECT id FROM messages WHERE id BETWEEN ?1 AND ?2 ORDER BY id")?;
            let rows = all.query_map([from, to], |r| r.get(0))?;
            rows.collect::<rusqlite::Result<Vec<i64>>>()?
                .into_iter()
                .filter(|id| shown(*id, ask.in_output))
                .collect()
        };
        let count = ask.count.unwrap_or(CONVERSATION_PAGE).clamp(1, 500) as usize;
        let start = match (ask.around, ask.from) {
            (Some(around), _) => {
                let at = ids.partition_point(|id| number(*id) < around);
                at.saturating_sub(count / 2)
                    .min(ids.len().saturating_sub(count))
            }
            (None, from) => ids.partition_point(|id| number(*id) < from.unwrap_or(0)),
        };
        let mut one = db.prepare_cached("SELECT at, cut, text FROM messages WHERE id = ?1")?;
        let mut messages = Vec::new();
        for id in ids.iter().skip(start).take(count) {
            messages.push(one.query_row([id], |r| {
                Ok(ConversationMessage {
                    n: number(*id),
                    kind: kind_of(*id),
                    at: r.get::<_, Option<i64>>(0)?.map(when),
                    cut: r.get(1)?,
                    text: text::spans(&r.get::<_, String>(2)?, &terms),
                })
            })?);
        }
        Ok(Some(ConversationView {
            key: ask.key.clone(),
            agent: about.agent,
            title: about.title,
            project: project(&about.folder),
            folder: about.folder,
            gone: about.gone,
            folder_exists: false,
            session_id: None,
            matches,
            earlier: start > 0,
            later: start + messages.len() < ids.len(),
            messages,
        }))
    }
}
