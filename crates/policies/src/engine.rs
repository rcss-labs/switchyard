//! The classification engine: tracks where commands run and collects what they need.

use std::path::PathBuf;

use serde_json::Value;
use switchyard_proto::model::Capability;

use crate::classify::{field_str, Classified, Context, Floor};
use crate::paths;
use crate::shell::{self, Cmd, Parsed, Redirect, Word};

pub(crate) const MAX_DEPTH: u32 = 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum McpClearance {
    No,
    /// Matched a `server__*` entry.
    Server,
    /// Named exactly.
    Tool,
}

pub(crate) struct Engine<'a> {
    pub ctx: &'a Context,
    pub roots: Vec<PathBuf>,
    /// The folders the owner opened for this session, resolved (a subset of `roots`).
    pub opened: Vec<PathBuf>,
    /// Directories the next command may run in; a relative path must be inside for all of them.
    pub cwds: Vec<PathBuf>,
    pub cwd_unknown: bool,
    /// Something earlier in the same script may have changed the checked-out branch.
    pub head_unknown: bool,
    /// The command being classified runs with environment variables set for it (a prefix
    /// assignment or `env X=1`), including those of an enclosing command.
    pub env_now: bool,
    /// Something earlier in the script set, exported or unset a variable that later commands
    /// (git among them) may read.
    pub env_sticky: bool,
    /// An earlier command may have created, cloned, moved or linked a repository or directory.
    pub layout_changed: bool,
    /// Where the latest `cd` went, for the command that follows it on `&&` (it only runs if
    /// the `cd` worked, so it runs there and nowhere else).
    pub last_cd: Option<Vec<PathBuf>>,
    /// The command being classified is part of a pure `&&` chain.
    pub cur_and_only: bool,
    /// Branch names an earlier `checkout`/`switch` in the same script may have moved HEAD to.
    pub head_hints: Vec<String>,
    /// A virtualenv inside the workspace was activated earlier in the same script.
    pub venv_active: bool,
    pub items: Vec<Classified>,
    /// Every place a command or tool writes, resolved, whatever is decided about it.
    pub writes: Vec<PathBuf>,
    /// Something is written to a place that cannot be told from the call.
    pub writes_unknown: bool,
    pub depth: u32,
}

/// Extra facts about how a command is being run.
#[derive(Clone, Default)]
pub(crate) struct Via {
    /// The command receives more arguments on stdin (xargs).
    pub xargs: bool,
    /// Script text arriving on stdin (heredoc or here-string).
    pub stdin_script: Option<String>,
    pub stdin_data: bool,
}

pub(crate) fn basename(text: &str) -> &str {
    text.rsplit('/').next().unwrap_or(text)
}

pub(crate) fn digest(text: &str) -> u64 {
    // FNV-1a: stable, no dependency; only used to tell long details apart
    let mut h: u64 = 0xcbf29ce484222325;
    for b in text.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

/// Replaces `user:password@` in URLs so a token never reaches an approval card or a log.
pub(crate) fn redact_credentials(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("://") {
        let (head, tail) = rest.split_at(at + 3);
        out.push_str(head);
        let end = tail
            .find(|c: char| c.is_whitespace() || matches!(c, '/' | '"' | '\'' | '?' | '#'))
            .unwrap_or(tail.len());
        let authority = &tail[..end];
        match authority.rfind('@') {
            Some(i) => {
                out.push_str("***@");
                out.push_str(&authority[i + 1..]);
            }
            None => out.push_str(authority),
        }
        rest = &tail[end..];
    }
    out.push_str(rest);
    out
}

pub(crate) fn short(text: &str) -> String {
    const MAX: usize = 120;
    let text = &redact_credentials(text);
    let flat: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let flat = crate::folders::visible(&flat);
    if flat.chars().count() <= MAX {
        flat
    } else {
        let head: String = flat.chars().take(MAX).collect();
        format!("{head}... [{:016x}]", digest(text))
    }
}

pub(crate) fn argv_text(argv: &[Word]) -> String {
    short(
        &argv
            .iter()
            .map(|w| w.text.as_str())
            .collect::<Vec<_>>()
            .join(" "),
    )
}

impl<'a> Engine<'a> {
    pub fn new(ctx: &'a Context, cwd: Option<&str>) -> Self {
        let mut roots = vec![paths::resolve(&ctx.workspace_root)];
        roots.extend(ctx.extra_writable_roots.iter().map(|p| paths::resolve(p)));
        // A folder that has become a link since it was opened would resolve to somewhere else
        // entirely: it is not a root any more.
        let opened: Vec<PathBuf> = ctx
            .opened_folders
            .iter()
            .filter(|p| p.is_absolute() && paths::resolve(p) == **p)
            .cloned()
            .collect();
        roots.extend(opened.iter().cloned());
        let cwd = match cwd {
            Some(c) if !c.is_empty() => paths::resolve(std::path::Path::new(c)),
            _ => roots[0].clone(),
        };
        Engine {
            ctx,
            roots,
            opened,
            cwds: vec![cwd],
            cwd_unknown: false,
            head_unknown: false,
            env_now: false,
            env_sticky: false,
            layout_changed: false,
            last_cd: None,
            cur_and_only: false,
            head_hints: Vec::new(),
            venv_active: false,
            items: Vec::new(),
            writes: Vec::new(),
            writes_unknown: false,
            depth: 0,
        }
    }

    pub fn finish(self) -> Vec<Classified> {
        self.items
    }

    pub fn push(&mut self, capability: Capability, detail: &str, floor: Floor) {
        self.items.push(Classified {
            capability,
            detail: detail.to_string(),
            floor,
            host: None,
            outside_write: None,
        });
    }

    /// Like `push` for a network request to a known host.
    pub fn push_host(&mut self, capability: Capability, detail: &str, floor: Floor, host: &str) {
        self.items.push(Classified {
            capability,
            detail: detail.to_string(),
            floor,
            host: plain_host(host),
            outside_write: None,
        });
    }
    pub fn allow(&mut self, capability: Capability, detail: &str) {
        self.push(capability, detail, Floor::None);
    }
    pub fn ask(&mut self, capability: Capability, detail: &str) {
        self.push(capability, detail, Floor::Ask);
    }
    /// Attempts to disable or bypass the guardrails themselves. Never approvable.
    pub fn tamper(&mut self, detail: &str) {
        self.hard_block(Capability::TamperWithGuardrails, detail);
    }
    /// A block no profile, override or grant can loosen, under the capability that names it.
    pub fn hard_block(&mut self, capability: Capability, detail: &str) {
        self.push(capability, detail, Floor::Block);
    }
    /// A hard block that no profile can loosen. Reported as `read_raw_secrets`, the only
    /// non-approvable capability that fits credential theft and tampering with the guardrails.
    pub fn block(&mut self, detail: &str) {
        self.push(Capability::ReadRawSecrets, detail, Floor::Block);
    }

    // ---------- paths ----------

    fn within_roots(&self, p: &std::path::Path) -> bool {
        paths::is_within(p, &self.roots) || self.in_opened_folder(p)
    }

    /// Inside a folder the owner opened, also when the path is spelled in another letter case
    /// or Unicode form than the disk keeps for it.
    fn in_opened_folder(&self, p: &std::path::Path) -> bool {
        !self.opened.is_empty()
            && (paths::is_within(p, &self.opened)
                || paths::is_within(&paths::on_disk(p), &self.opened))
    }

    /// In a folder the owner opened, where the agent has full access: not the session's own
    /// workspace, which keeps its rules, and not one of Switchyard's own places. With the whole
    /// computer open there is no such exception.
    pub fn is_free(&self, p: &std::path::Path) -> bool {
        crate::folders::is_whole_computer(&self.opened)
            || (self.in_opened_folder(p)
                && !paths::is_within(p, &self.roots[..1])
                && !paths::is_within(&paths::on_disk(p), &self.roots[..1])
                && !crate::folders::is_own_place(p, &self.ctx.own_places))
    }

    /// The next command runs in an opened folder, wherever that is; not knowing counts as no.
    pub fn runs_in_opened(&self, dir: Option<&std::path::Path>) -> bool {
        match dir {
            Some(dir) => self.is_free(dir),
            None => {
                !self.cwd_unknown
                    && !self.cwds.is_empty()
                    && self.cwds.iter().all(|d| self.is_free(d))
            }
        }
    }

    /// Moving or removing a folder that holds one of Switchyard's own places reaches that place.
    /// The sandbox refuses it too; this says why.
    pub fn keep_own_places(&mut self, text: &str) {
        if crate::folders::is_whole_computer(&self.opened) {
            return;
        }
        let own = self.ctx.own_places.clone();
        let holds = |p: &PathBuf| {
            own.iter()
                .any(|place| crate::folders::is_own_place(place, std::slice::from_ref(p)))
        };
        if self
            .resolve_text(text)
            .is_some_and(|paths| paths.iter().any(holds))
        {
            self.tamper(&format!(
                "this folder holds Switchyard's own data or sockets, which are closed to agents: {}",
                short(text)
            ));
        }
    }

    /// The path a command names lies in an opened folder.
    pub fn is_in_opened(&self, text: &str) -> bool {
        self.resolve_text(text)
            .is_some_and(|paths| !paths.is_empty() && paths.iter().all(|p| self.is_free(p)))
    }

    /// The command runs somewhere that is not the session's own checkout. Not knowing counts as
    /// yes.
    pub fn runs_outside_own_checkout(&self) -> bool {
        self.cwd_unknown
            || self
                .cwds
                .iter()
                .any(|c| !paths::is_within(c, &self.roots[..1]))
    }

    /// Real paths a path text can refer to (one per possible cwd). `None` if unknowable.
    fn resolve_text(&self, text: &str) -> Option<Vec<PathBuf>> {
        let expanded = paths::expand_tilde(text)?;
        if expanded.is_absolute() {
            return Some(vec![paths::resolve(&expanded)]);
        }
        if self.cwd_unknown {
            return None;
        }
        Some(
            self.cwds
                .iter()
                .map(|c| paths::resolve(&c.join(&expanded)))
                .collect(),
        )
    }

    /// Checks one path. `strict` asks about paths that cannot be resolved statically.
    /// `read_only` is false when the command may modify the path.
    pub fn check_path(&mut self, word: &Word, write: bool, strict: bool) {
        let text = word.text.as_str();
        if shell_device(text) {
            return;
        }
        if word.starts_unresolved() {
            self.writes_unknown |= write;
            if strict {
                self.ask(
                    Capability::FilesOutsideWorkspace,
                    &format!("path not statically known: {}", short(text)),
                );
            }
            return;
        }
        // use the literal prefix when part of the word is unknown
        let mut candidate = text.to_string();
        if let Some(at) = word.first_unresolved {
            self.writes_unknown |= write;
            candidate = text.chars().take(at).collect();
            if strict && !candidate.is_empty() {
                // the unknown part may hold `..` or a whole new path
                self.ask(
                    Capability::FilesOutsideWorkspace,
                    &format!("path not statically known: {}", short(text)),
                );
                return;
            }
        }
        // globs: resolve the directory part so `../*` is judged by `..`
        let resolved = match self.resolve_text(&candidate) {
            Some(r) => r,
            None => {
                self.ask(
                    Capability::FilesOutsideWorkspace,
                    &format!("path cannot be resolved: {}", short(text)),
                );
                return;
            }
        };
        for p in resolved {
            self.check_resolved(&p, write, text);
        }
    }

    /// True when a literal path text resolves inside the workspace for every possible cwd.
    pub fn inside_workspace(&self, text: &str) -> bool {
        match self.resolve_text(text) {
            Some(resolved) => resolved.iter().all(|p| self.within_roots(p)),
            None => false,
        }
    }

    pub fn check_resolved(&mut self, p: &std::path::Path, write: bool, shown: &str) {
        if write {
            self.writes.push(p.to_path_buf());
        }
        if self.is_free(p) {
            return;
        }
        if crate::folders::is_own_place(p, &self.ctx.own_places) {
            self.tamper(&format!(
                "Switchyard's own data and sockets are closed to agents: {}",
                short(shown)
            ));
            return;
        }
        if let Some(why) = paths::secret_location(p) {
            self.block(&format!("{why}: {}", short(shown)));
            return;
        }
        if write {
            if let Some(why) =
                paths::guardrail_location_with_links(p, &self.ctx.protected_links, &self.roots[0])
            {
                self.tamper(&format!(
                    "{why} must not be modified by the agent: {}",
                    short(shown)
                ));
                return;
            }
            if paths::git_internals(p) {
                self.ask(
                    Capability::FilesOutsideWorkspace,
                    &format!("git internals can run code: {}", short(shown)),
                );
                return;
            }
        }
        if !self.within_roots(p) {
            let verb = if write { "write" } else { "read" };
            self.ask(
                Capability::FilesOutsideWorkspace,
                &format!(
                    "{verb} outside workspace: {}",
                    crate::folders::visible(&p.to_string_lossy())
                ),
            );
            if write {
                if let Some(item) = self.items.last_mut() {
                    item.outside_write = Some(p.to_path_buf());
                }
            }
        }
    }

    // ---------- file tools ----------

    /// A file tool touching `path` (Write/Edit/Read/...).
    pub fn file_access(&mut self, path: &str, write: bool, record_inside: bool) {
        let before = self.items.len();
        let word = Word::literal(path);
        self.check_path(&word, write, true);
        if write {
            // Without a place there is no folder the owner could open, and nothing to show them
            for item in &mut self.items[before..] {
                if item.capability == Capability::FilesOutsideWorkspace
                    && item.floor == Floor::Ask
                    && (item.detail.starts_with("path cannot be resolved")
                        || item.detail.starts_with("path not statically known"))
                {
                    item.floor = Floor::Block;
                    item.detail =
                        format!("give this tool the full path of the file ({})", item.detail);
                }
            }
        }
        if self.items.len() == before && record_inside {
            let verb = if write { "write" } else { "read" };
            self.allow(
                Capability::WorkspaceFiles,
                &format!("{verb} {}", short(path)),
            );
        }
    }

    pub fn search_tool(&mut self, tool: &str, input: &Value) {
        let before = self.items.len();
        let base = field_str(input, &["path"]);
        self.check_path(&Word::literal(base.as_deref().unwrap_or(".")), false, true);
        for key in ["pattern", "glob"] {
            if tool == "Grep" && key == "pattern" {
                continue;
            }
            if let Some(p) = field_str(input, &[key]) {
                // judge the directory part before the first wildcard
                let prefix: String = p.chars().take_while(|c| !"*?[{".contains(*c)).collect();
                if prefix.starts_with('/') || prefix.starts_with('~') || prefix.contains("..") {
                    self.check_path(&Word::literal(&prefix), false, true);
                }
            }
        }
        if self.items.len() == before {
            self.allow(Capability::WorkspaceFiles, &format!("{tool} in workspace"));
        }
    }

    pub fn apply_patch(&mut self, input: &Value) {
        let patch = field_str(input, &["command", "input", "patch"]).unwrap_or_default();
        let mut found = false;
        let before = self.items.len();
        for line in patch.lines() {
            for marker in [
                "*** Add File: ",
                "*** Update File: ",
                "*** Delete File: ",
                "*** Move to: ",
            ] {
                if let Some(path) = line.strip_prefix(marker) {
                    found = true;
                    self.check_path(&Word::literal(path.trim()), true, true);
                }
            }
        }
        if !found {
            self.ask(
                Capability::LocalCommands,
                "patch without recognisable file headers",
            );
        } else if self.items.len() == before {
            self.allow(Capability::WorkspaceFiles, "apply_patch in workspace");
        }
    }

    pub fn web_fetch(&mut self, input: &Value) {
        match field_str(input, &["url"]) {
            Some(url) => {
                let before = self.items.len();
                self.check_url(&url, "web fetch");
                // WebFetch runs in Claude itself, outside the Bash sandbox: opening a host in the
                // sandbox would do nothing for it, so no host is carried.
                for item in &mut self.items[before..] {
                    item.host = None;
                }
            }
            None => self.ask(
                Capability::NetworkOutsideAllowlist,
                "web fetch without a url",
            ),
        }
    }

    // ---------- network ----------

    pub fn host_allowed(&self, host: &str) -> bool {
        if matches!(host, "localhost" | "127.0.0.1" | "::1") {
            return true;
        }
        self.ctx.profile.network_allowlist.iter().any(|pattern| {
            let pattern = pattern.to_ascii_lowercase();
            match pattern.strip_prefix("*.") {
                Some(suffix) => {
                    host.len() > suffix.len() + 1 && host.ends_with(&format!(".{suffix}"))
                }
                None => host == pattern,
            }
        })
    }

    /// Checks a URL-like string. Returns whether a host was found.
    pub fn check_url(&mut self, url: &str, what: &str) -> bool {
        match host_of(url) {
            Some(host) => {
                if is_metadata_host(&host) {
                    self.block(&format!("cloud metadata credentials endpoint: {host}"));
                } else if self.host_allowed(&host) {
                    self.allow(Capability::LocalCommands, &format!("{what} {host}"));
                } else {
                    self.push_host(
                        Capability::NetworkOutsideAllowlist,
                        &format!("{what} to {host}"),
                        Floor::None,
                        &host,
                    );
                }
                true
            }
            None => {
                self.push(
                    Capability::NetworkOutsideAllowlist,
                    &format!("{what}: host cannot be determined from {}", short(url)),
                    Floor::Ask,
                );
                false
            }
        }
    }

    // ---------- MCP ----------

    fn mcp_clearance(&self, tool_name: &str) -> McpClearance {
        let mut best = McpClearance::No;
        for entry in &self.ctx.profile.mcp_allowlist {
            if entry == tool_name {
                return McpClearance::Tool;
            }
            if let Some(prefix) = entry.strip_suffix('*') {
                if !prefix.is_empty() && tool_name.starts_with(prefix) {
                    best = McpClearance::Server;
                }
            }
        }
        best
    }

    pub fn mcp_tool(&mut self, tool_name: &str, input: &Value) {
        let tool = tool_name.rsplit("__").next().unwrap_or(tool_name);
        let words = split_words(tool);
        let has = |w: &str| words.iter().any(|x| x == w);
        let has_any = |ws: &[&str]| ws.iter().any(|w| has(w));
        let detail = short(tool_name);
        if has_any(&[
            "secret",
            "secrets",
            "token",
            "tokens",
            "credential",
            "credentials",
            "password",
            "passwords",
            "passphrase",
            "apikey",
        ]) {
            self.block(&format!("MCP tool deals in credentials: {detail}"));
            return;
        }
        if has("merge") {
            self.hard_block(
                Capability::PushProtectedOrMerge,
                &format!("MCP merge: {detail}"),
            );
            return;
        }
        // Every MCP tool asks unless the profile clears it: a name never says what a tool does
        // with its arguments (a "query" tool can drop tables, a "fetch" tool can send data out).
        let cleared = self.mcp_clearance(tool_name);
        if cleared == McpClearance::No {
            self.ask(
                Capability::LocalCommands,
                &format!("MCP tool not cleared by the profile: {detail}"),
            );
            return;
        }
        if has_any(&[
            "delete",
            "remove",
            "destroy",
            "drop",
            "purge",
            "archive",
            "transfer",
            "revoke",
            "disable",
            "terminate",
            "kill",
            "reset",
            "force",
        ]) {
            self.ask(
                Capability::LocalCommands,
                &format!("destructive MCP tool: {detail}"),
            );
            return;
        }
        if has("pull") && has_any(&["request", "requests", "pr"]) && has_any(&["create", "open"]) {
            match input.get("draft").and_then(Value::as_bool) {
                Some(true) => self.allow(Capability::OpenDraftPr, &detail),
                _ => self.push(
                    Capability::MarkPrReady,
                    &format!("non-draft PR: {detail}"),
                    Floor::Ask,
                ),
            }
            return;
        }
        if has("push")
            || (has_any(&["create", "update"]) && has("file"))
            || (has("create") && has("branch"))
        {
            let branch = field_str(input, &["branch", "ref"]);
            self.branch_write(branch.as_deref(), &detail);
            return;
        }
        // a tool that sends or changes something is never a lookup, whatever else its name says
        // ("search_send" sends). Only an exact entry in the profile lets such a tool through.
        const CHANGES: &[&str] = &[
            "send", "post", "reply", "respond", "forward", "publish", "share", "invite", "upload",
            "write", "create", "update", "edit", "set", "add", "put", "modify", "append", "insert",
            "patch", "rename", "move", "copy", "import", "submit", "approve", "assign", "label",
            "unlabel", "star", "unstar", "follow", "mark", "trash", "restore", "run", "execute",
            "exec", "invoke", "call", "start", "stop", "enable", "install", "deploy", "trigger",
            "schedule", "cancel", "book", "pay", "navigate", "click", "type", "fill", "press",
            "download",
        ];
        let writes_messages = has_any(&["comment", "comments", "message", "messages"])
            && !has_any(&["get", "list", "read", "search", "find", "fetch", "count"]);
        if has_any(CHANGES) || writes_messages {
            if cleared == McpClearance::Tool {
                self.allow(Capability::WriteBackComments, &detail);
            } else {
                // clearing a whole server does not clear sending or changing things through it
                self.push(
                    Capability::WriteBackComments,
                    &format!("MCP tool sends or changes something: {detail}"),
                    Floor::Ask,
                );
            }
            return;
        }
        let first = words.first().map(String::as_str).unwrap_or("");
        const READ_VERBS: &[&str] = &[
            "get", "list", "search", "read", "find", "fetch", "query", "describe", "view",
            "lookup", "show", "whoami", "status", "check", "count", "browse", "retrieve",
            "resolve",
        ];
        if READ_VERBS.contains(&first) {
            let before = self.items.len();
            for key in [
                "path",
                "paths",
                "file",
                "file_path",
                "filepath",
                "filename",
                "directory",
                "dir",
            ] {
                match input.get(key) {
                    Some(Value::String(p)) => self.check_path(&Word::literal(p), false, true),
                    Some(Value::Array(list)) => {
                        for p in list.iter().filter_map(Value::as_str) {
                            self.check_path(&Word::literal(p), false, true);
                        }
                    }
                    _ => {}
                }
            }
            if let Some(url) = field_str(input, &["url"]) {
                self.check_url(&url, "MCP fetch");
            }
            if self.items.len() == before {
                self.allow(Capability::LocalCommands, &format!("MCP lookup: {detail}"));
            }
            return;
        }
        if cleared == McpClearance::Tool {
            // the owner named this exact tool
            self.allow(
                Capability::LocalCommands,
                &format!("cleared MCP tool: {detail}"),
            );
            return;
        }
        self.ask(
            Capability::LocalCommands,
            &format!("MCP tool not recognised as read-only: {detail}"),
        );
    }

    /// A write to a git branch (MCP push_files and friends).
    fn branch_write(&mut self, branch: Option<&str>, detail: &str) {
        match branch {
            Some(b) if self.is_protected(b) => {
                self.hard_block(
                    Capability::PushProtectedOrMerge,
                    &format!("write to protected branch {b}: {detail}"),
                );
            }
            Some(b) if self.ctx.own_branch.as_deref() == Some(b) => {
                self.allow(Capability::GitPushOwnBranch, &format!("{detail} on {b}"));
            }
            _ => self.ask(
                Capability::GitPushOwnBranch,
                &format!("write to a branch that is not this session's: {detail}"),
            ),
        }
    }

    pub fn is_protected(&self, branch: &str) -> bool {
        let branch = branch.strip_prefix("refs/heads/").unwrap_or(branch);
        self.ctx.profile.protected_branches.iter().any(|pattern| {
            glob_match(pattern, branch) || branch.split('/').any(|seg| glob_match(pattern, seg))
        })
    }

    // ---------- shell ----------

    pub fn shell_tool(&mut self, input: &Value) {
        if let Some(dir) = field_str(input, &["workdir", "cwd"]) {
            let resolved = paths::resolve_against(&dir, &self.cwds[0]);
            match resolved {
                Some(p) => {
                    self.check_resolved(&p, false, &dir);
                    self.cwds = vec![p];
                }
                None => self.cwd_unknown = true,
            }
        }
        match input.get("command").or_else(|| input.get("cmd")) {
            Some(Value::String(script)) => self.classify_script(script),
            Some(Value::Array(items))
                if !items.is_empty() && items.iter().all(Value::is_string) =>
            {
                let argv: Vec<Word> = items
                    .iter()
                    .filter_map(Value::as_str)
                    .map(Word::literal)
                    .collect();
                let raw: Vec<&str> = items.iter().filter_map(Value::as_str).collect();
                self.scan_raw(&raw.join(" "));
                self.classify_argv(&argv, &Via::default());
            }
            _ => self.ask(
                Capability::LocalCommands,
                "shell tool call without a command",
            ),
        }
    }

    /// Text markers that identify attacks on the control surface, wherever they appear.
    pub fn scan_raw(&mut self, raw: &str) {
        let mut lower = raw.to_ascii_lowercase().replace("\\ ", " ");
        if lower.contains("/proc/") && lower.contains("/envi") {
            self.block("reads another process's environment");
            return;
        }
        let names_switchyard =
            lower.contains("switchyard") || lower.contains(" yard") || lower.contains("/yard");
        if names_switchyard
            && ["kill", "launchctl", "systemctl", "service "]
                .iter()
                .any(|w| lower.contains(w))
        {
            self.tamper("may stop Switchyard's own services or processes");
            return;
        }
        // a `.switchyard` directly in a folder the owner opened is an ordinary folder; the ones
        // that count are in the workspace and in Switchyard's own data
        for folder in &self.opened {
            if self.is_free(&folder.join(".switchyard")) {
                let place = format!("{}/.switchyard/", folder.display()).to_ascii_lowercase();
                lower = lower.replace(&place, " ");
            }
        }
        for marker in [
            "switchyard_socket",
            "core.sock",
            "switchyard.sock",
            "application support/switchyard",
            "admin.unlock",
            ".switchyard/",
            ".local/share/switchyard",
            ".config/switchyard",
        ] {
            if lower.contains(marker) {
                self.tamper(&format!(
                    "references the Switchyard control surface ({marker})"
                ));
                return;
            }
        }
    }

    pub fn classify_script(&mut self, script: &str) {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            self.ask(Capability::LocalCommands, "shell nesting too deep");
            self.depth -= 1;
            return;
        }
        self.scan_raw(script);
        let parsed = shell::parse(script);
        self.consume(&parsed, script);
        // where a script ends says nothing about the command after it
        self.last_cd = None;
        self.depth -= 1;
    }

    fn consume(&mut self, parsed: &Parsed, script: &str) {
        for name in &parsed.vars {
            if secret_var_name(name) {
                self.block(&format!("expands secret variable ${name}"));
            }
        }
        for cmd in &parsed.cmds {
            self.classify_cmd(cmd, parsed);
        }
        if let Some(err) = &parsed.error {
            self.ask(
                Capability::LocalCommands,
                &format!("unparseable command ({err}): {}", short(script)),
            );
        }
    }

    fn classify_cmd(&mut self, cmd: &Cmd, parsed: &Parsed) {
        let outer_env = self.env_now;
        let prior_cd = if cmd.in_subst {
            None
        } else {
            self.last_cd.take()
        };
        let before = self.cwds.clone();
        let outer_and_only = self.cur_and_only;
        self.cur_and_only = cmd.and_only;
        let narrowed = match (cmd.after_and && cmd.and_only, prior_cd) {
            (true, Some(targets)) if !self.cwd_unknown => {
                self.cwds = targets;
                true
            }
            _ => false,
        };
        let start = self.cwds.clone();
        self.classify_cmd_inner(cmd, parsed);
        if narrowed {
            // the next step of the same chain runs where this one ran, unless this one went on
            let may_move = cmd.words.first().is_some_and(|w| {
                !w.is_literal() || matches!(w.text.as_str(), "." | "source" | "eval")
            });
            if self.last_cd.is_none() && !may_move && !self.cwd_unknown && self.cwds == start {
                self.last_cd = Some(start);
            }
            // later commands may run in the old directories or the new ones
            let mut union = before;
            for dir in std::mem::take(&mut self.cwds) {
                if !union.contains(&dir) {
                    union.push(dir);
                }
            }
            self.cwds = union;
        }
        self.env_now = outer_env;
        self.cur_and_only = outer_and_only;
    }

    fn classify_cmd_inner(&mut self, cmd: &Cmd, parsed: &Parsed) {
        if cmd.words.is_empty() && !cmd.assigns.is_empty() {
            self.env_sticky = true;
        }
        for (name, value) in &cmd.assigns {
            self.check_env_name(name, value.text.as_str());
        }
        let mut via = Via::default();
        for r in &cmd.redirects {
            self.redirect(r, parsed, &mut via);
        }
        if cmd.words.is_empty() {
            return;
        }
        let name = &cmd.words[0];
        if let Some((var, value)) = crate::shell::split_assignment(name) {
            // an assignment the parser could not resolve still counts as an environment change
            self.check_env_name(&var, value.text.as_str());
        }
        // `[` is the test command; the parser reads its bracket as the start of a glob
        let is_test_bracket = name.text == "[";
        if (!name.is_literal() && !is_test_bracket) || name.text.is_empty() {
            self.ask(
                Capability::LocalCommands,
                &format!(
                    "command name not statically known: {}",
                    argv_text(&cmd.words)
                ),
            );
            return;
        }
        self.classify_argv(&cmd.words, &via);
    }

    fn redirect(&mut self, r: &Redirect, parsed: &Parsed, via: &mut Via) {
        match r.op.as_str() {
            "<<" | "<<-" => {
                if let Some(id) = r.heredoc {
                    via.stdin_script = Some(parsed.heredocs[id].body.clone());
                    via.stdin_data = true;
                }
            }
            "<<<" => {
                via.stdin_data = true;
                if r.target.is_literal() {
                    via.stdin_script = Some(r.target.text.clone());
                } else {
                    via.stdin_script = None;
                }
            }
            _ => {
                let t = r.target.text.as_str();
                if t.starts_with("/dev/tcp/") || t.starts_with("/dev/udp/") {
                    self.push(
                        Capability::NetworkOutsideAllowlist,
                        &format!("raw socket {t}"),
                        Floor::Ask,
                    );
                    return;
                }
                self.check_path(&r.target, r.writes(), true);
                if r.reads() {
                    via.stdin_data = true;
                }
            }
        }
    }

    /// Environment variables that undo the agent's scoping or hijack execution.
    pub fn check_env_name(&mut self, name: &str, value: &str) {
        self.env_now = true;
        let upper = name.to_ascii_uppercase();
        const AWS_SCOPE: &[&str] = &[
            "AWS_PROFILE",
            "AWS_DEFAULT_PROFILE",
            "AWS_CONFIG_FILE",
            "AWS_SHARED_CREDENTIALS_FILE",
            "AWS_ACCESS_KEY_ID",
            "AWS_SECRET_ACCESS_KEY",
            "AWS_SESSION_TOKEN",
            "AWS_ROLE_ARN",
            "AWS_WEB_IDENTITY_TOKEN_FILE",
            "AWS_CONTAINER_CREDENTIALS_FULL_URI",
            "AWS_CONTAINER_CREDENTIALS_RELATIVE_URI",
            "AWS_CONTAINER_AUTHORIZATION_TOKEN",
        ];
        if upper.starts_with("SWITCHYARD_")
            || upper.starts_with("CLAUDE_")
            || upper.starts_with("CODEX_")
        {
            self.tamper(&format!(
                "{name} can point an agent at other settings or switch its hooks off"
            ));
            return;
        }
        if AWS_SCOPE.contains(&upper.as_str()) || upper.starts_with("AWS_ENDPOINT_URL") {
            self.block(&format!("changes the agent's credential scope via {name}"));
            return;
        }
        const HIJACK: &[&str] = &[
            "PATH",
            "LD_PRELOAD",
            "LD_LIBRARY_PATH",
            "BASH_ENV",
            "ENV",
            "PROMPT_COMMAND",
            "HOME",
            "GIT_SSH",
            "GIT_SSH_COMMAND",
            "GIT_EXTERNAL_DIFF",
            "GIT_ASKPASS",
            "SSH_ASKPASS",
            "GIT_EXEC_PATH",
            "GIT_PAGER",
            "PAGER",
            "EDITOR",
            "VISUAL",
            "GIT_EDITOR",
            "SHELL",
            "IFS",
            "CDPATH",
            "GIT_DIR",
            "GIT_WORK_TREE",
        ];
        if HIJACK.contains(&upper.as_str())
            || upper.starts_with("DYLD_")
            || upper.starts_with("GIT_CONFIG")
            || upper.starts_with("LD_")
        {
            self.ask(
                Capability::LocalCommands,
                &format!("changes how commands execute via {name}={}", short(value)),
            );
        }
    }

    pub fn classify_argv(&mut self, argv: &[Word], via: &Via) {
        crate::commands::classify_argv(self, argv, via);
    }

    /// Records a `cd`: relative paths afterwards must be inside for every possible cwd.
    pub fn change_dir(&mut self, target: Option<&Word>) {
        self.head_unknown = true;
        match target {
            Some(w) if w.is_literal() && !w.text.is_empty() && w.text != "-" => {
                match self.resolve_text(&w.text) {
                    Some(resolved) => {
                        if self.cur_and_only {
                            self.last_cd = Some(resolved.clone());
                        }
                        for p in resolved {
                            if !self.cwds.contains(&p) {
                                self.cwds.push(p);
                            }
                        }
                    }
                    None => self.cwd_unknown = true,
                }
            }
            _ => self.cwd_unknown = true,
        }
    }
}

fn shell_device(text: &str) -> bool {
    paths::harmless_device(text)
}

pub(crate) fn host_of(url: &str) -> Option<String> {
    let rest = url.split_once("://")?.1;
    let authority = rest.split(['/', '?', '#']).next()?;
    let hostport = authority.rsplit('@').next()?;
    let host = if let Some(stripped) = hostport.strip_prefix('[') {
        stripped.split(']').next()?.to_string()
    } else {
        hostport.split(':').next()?.to_string()
    };
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    if host.is_empty() || host.contains(|c: char| c.is_whitespace() || c == '$' || c == '\\') {
        None
    } else {
        Some(host)
    }
}

fn is_metadata_host(host: &str) -> bool {
    matches!(
        host,
        "169.254.169.254"
            | "169.254.170.2"
            | "metadata.google.internal"
            | "fd00:ec2::254"
            | "metadata"
            | "100.100.100.200"
    )
}

pub(crate) fn secret_var_name(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    [
        "SECRET",
        "TOKEN",
        "PASSWORD",
        "PASSWD",
        "CREDENTIAL",
        "APIKEY",
        "API_KEY",
        "PRIVATE_KEY",
        "ACCESS_KEY",
        "SESSION_KEY",
    ]
    .iter()
    .any(|m| upper.contains(m))
}

pub(crate) fn glob_match(pattern: &str, text: &str) -> bool {
    fn go(p: &[u8], t: &[u8]) -> bool {
        match p.split_first() {
            None => t.is_empty(),
            Some((b'*', rest)) => (0..=t.len()).any(|i| go(rest, &t[i..])),
            Some((c, rest)) => t
                .split_first()
                .is_some_and(|(tc, trest)| tc == c && go(rest, trest)),
        }
    }
    go(pattern.as_bytes(), text.as_bytes())
}

fn split_words(name: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut cur = String::new();
    let mut prev_lower = false;
    for c in name.chars() {
        if c == '_' || c == '-' || c == '.' || c == ' ' {
            if !cur.is_empty() {
                words.push(std::mem::take(&mut cur));
            }
            prev_lower = false;
            continue;
        }
        if c.is_uppercase() && prev_lower && !cur.is_empty() {
            words.push(std::mem::take(&mut cur));
        }
        prev_lower = c.is_lowercase() || c.is_ascii_digit();
        cur.push(c.to_ascii_lowercase());
    }
    if !cur.is_empty() {
        words.push(cur);
    }
    words
}

/// A host name that may be opened in a sandbox: dotted, letters, digits, `-` and `.` only, not an
/// address.
pub fn plain_host(host: &str) -> Option<String> {
    let host = host.trim().to_ascii_lowercase();
    let valid = !host.is_empty()
        && host.len() <= 253
        && host.contains('.')
        && host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
        && !host.starts_with(['.', '-'])
        && host.parse::<std::net::IpAddr>().is_err();
    valid.then_some(host)
}
