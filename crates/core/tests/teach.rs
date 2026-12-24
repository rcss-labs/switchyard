//! "Say it once" (docs/api.md): corrections the owner gave more than once, written into the files
//! the agents read. Repositories are local ones; GitHub and the judging programs are stand-ins.

mod common;
use common::direct::config;
use common::{private_tempdir, Client};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use switchyard_core::app::{self, CoreHandle};
use switchyard_core::config::CoreConfig;
use switchyard_intake::http::Method;
use switchyard_intake::{FakeHttp, HttpResponse};
use switchyard_secrets::{
    Broker, CommandOutput, CommandRunner, CommandSpec, KeychainBackend, KeychainError, Platform,
    Secret,
};
use switchyard_store::Store;

const BRANCH: &str = "switchyard/agents-know";
const SAID: &str = "do not commit to main, use a branch";
const LINE: &str = "Never commit to main; make a branch.";
const PULL: &str = "https://github.com/example/shop/pull/4";

#[derive(Default)]
struct Keychain(Mutex<HashMap<String, Secret>>);

impl KeychainBackend for Keychain {
    fn get(&self, _: &str, account: &str) -> Result<Option<Secret>, KeychainError> {
        Ok(self.0.lock().unwrap().get(account).cloned())
    }
    fn exists(&self, s: &str, account: &str) -> Result<bool, KeychainError> {
        self.get(s, account).map(|v| v.is_some())
    }
    fn set(&self, _: &str, account: &str, value: &Secret) -> Result<(), KeychainError> {
        self.0.lock().unwrap().insert(account.into(), value.clone());
        Ok(())
    }
    fn delete(&self, _: &str, account: &str) -> Result<(), KeychainError> {
        self.0.lock().unwrap().remove(account);
        Ok(())
    }
}

struct NoCommands;
impl CommandRunner for NoCommands {
    fn run(&self, _: &CommandSpec) -> std::io::Result<CommandOutput> {
        Ok(CommandOutput {
            code: Some(44),
            stdout: Secret::new(String::new()),
            stderr: String::new(),
        })
    }
}

/// The pull requests that were opened, and whether GitHub answers at all.
#[derive(Default)]
struct Github {
    opened: Vec<Value>,
    down: bool,
}

fn script(path: &Path, body: &str) -> String {
    use std::os::unix::fs::PermissionsExt;
    std::fs::write(path, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path.display().to_string()
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim_end().to_string()
}

struct Rig {
    _dir: tempfile::TempDir,
    root: PathBuf,
    cfg: CoreConfig,
    core: Option<CoreHandle>,
    client: Client,
    repo: PathBuf,
    github: Arc<Mutex<Github>>,
    conversations: u32,
}

/// A repository with `files` committed on `main`.
async fn rig(files: &[(&str, &str)]) -> Rig {
    let dir = private_tempdir();
    let root = dir.path().canonicalize().unwrap();
    let repo = root.join("home/IdeaProjects/shop");
    std::fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-q", "-b", "main"]);
    for (key, value) in [
        ("user.name", "Owner Example"),
        ("user.email", "owner@example.com"),
        ("commit.gpgsign", "false"),
        ("core.hooksPath", ".git/hooks"),
    ] {
        git(&repo, &["config", key, value]);
    }
    for (name, text) in files {
        match text.strip_prefix("-> ") {
            Some(target) => std::os::unix::fs::symlink(target, repo.join(name)).unwrap(),
            None => std::fs::write(repo.join(name), text).unwrap(),
        }
    }
    std::fs::write(repo.join("main.rs"), "fn main() {}\n").unwrap();
    git(&repo, &["add", "-A"]);
    git(&repo, &["commit", "-q", "-m", "start"]);

    let mut cfg = config(&root);
    cfg.claude_executable = Some(script(
        &root.join("claude"),
        &format!(
            r#"d='{d}'
cat > "$d/claude.stdin"
printf '{{"type":"result","is_error":false,"structured_output":'
cat "$d/claude.json"
printf '}}'"#,
            d = root.display()
        ),
    ));
    cfg.codex_executable = Some(script(
        &root.join("codex"),
        &format!(
            r#"d='{d}'
[ "$1" = features ] && exit 0
cat > "$d/codex.stdin"
cat "$d/codex.json""#,
            d = root.display()
        ),
    ));
    std::fs::create_dir_all(&cfg.data_dir).unwrap();
    let store = Arc::new(Store::open(cfg.db_path()).unwrap());
    let broker = Arc::new(
        Broker::new(Arc::new(NoCommands))
            .with_platform(Platform::MacOs)
            .with_keychain(Arc::new(Keychain::default())),
    );
    let github = Arc::new(Mutex::new(Github::default()));
    let seen = github.clone();
    let http = Arc::new(FakeHttp::new(move |request| {
        let mut github = seen.lock().unwrap();
        let url = request.url.as_str();
        if url.ends_with("/user") {
            return HttpResponse::json(200, &json!({"login": "ann"}))
                .with_header("x-oauth-scopes", "repo");
        }
        if github.down {
            return HttpResponse::json(502, &json!({}));
        }
        if url.ends_with("/repos/example/shop") {
            return HttpResponse::json(200, &json!({"default_branch": "main"}));
        }
        if url.contains("/repos/example/shop/pulls?") {
            return HttpResponse::json(200, &json!(github.opened));
        }
        if request.method == Method::Post && url.ends_with("/repos/example/shop/pulls") {
            let pull = json!({"number": 4, "html_url": PULL, "state": "open",
                "created_at": "2026-12-23T10:00:00Z",
                "head": {"ref": BRANCH, "label": format!("example:{BRANCH}")}});
            github.opened.push(pull.clone());
            return HttpResponse::json(201, &pull);
        }
        HttpResponse::json(404, &json!({}))
    }));
    let core = app::start(cfg.clone(), store, broker, http)
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let client = Client::connect(&cfg.socket_path).await;
    let rig = Rig {
        _dir: dir,
        root,
        cfg,
        core: Some(core),
        client,
        repo,
        github,
        conversations: 0,
    };
    rig.judges("claude", json!([group(SAID, &["c1", "c2"], LINE)]));
    rig
}

fn group(said: &str, conversations: &[&str], line: &str) -> Value {
    json!({"said": said, "conversations": conversations, "line": line})
}

impl Rig {
    async fn call(&mut self, method: &str, params: Value) -> Value {
        self.client.call(1, method, params).await
    }

    async fn ok(&mut self, method: &str, params: Value) -> Value {
        let answer = self.call(method, params).await;
        assert!(answer.get("error").is_none(), "{method} failed: {answer}");
        answer["result"].clone()
    }

    async fn stop(&mut self) {
        self.core.take().unwrap().stop().await;
    }

    /// Core again, on the same data.
    async fn start(&mut self) {
        let store = Arc::new(Store::open(self.cfg.db_path()).unwrap());
        let broker = Arc::new(
            Broker::new(Arc::new(NoCommands))
                .with_platform(Platform::MacOs)
                .with_keychain(Arc::new(Keychain::default())),
        );
        let http = Arc::new(FakeHttp::new(|_| HttpResponse::json(404, &json!({}))));
        let core = app::start(self.cfg.clone(), store, broker, http).await;
        self.core = Some(core.unwrap_or_else(|e| panic!("{e}")));
        self.client = Client::connect(&self.cfg.socket_path).await;
    }

    fn kept_file(&self) -> PathBuf {
        self.cfg.data_dir.join("teach.json")
    }

    /// Connects GitHub to a repository whose pushes go to a local folder, which is returned.
    async fn github_on(&mut self) -> PathBuf {
        let bare = self.root.join("shop.git");
        git(&self.root, &["init", "-q", "--bare", "shop.git"]);
        // What Core reads is GitHub; what is pushed to and fetched from is the folder. Nothing
        // goes on the network: the stand-in for ssh serves the folder itself.
        let ssh = script(
            &self.root.join("ssh-stand-in"),
            &format!(
                r#"case "$*" in
*receive-pack*) exec git receive-pack '{bare}' ;;
*) exec git upload-pack '{bare}' ;;
esac"#,
                bare = bare.display()
            ),
        );
        for (key, value) in [
            ("remote.origin.url", "git@github.com:example/shop.git"),
            ("remote.origin.pushurl", bare.to_str().unwrap()),
            ("remote.origin.fetch", "+refs/heads/*:refs/remotes/origin/*"),
            ("core.sshCommand", &ssh),
        ] {
            git(&self.repo, &["config", key, value]);
        }
        self.ok(
            "connectors.set_token",
            json!({"name": "github", "token": "ghp_invented"}),
        )
        .await;
        bare
    }

    fn judges(&self, tool: &str, groups: Value) {
        let answer = json!({ "groups": groups });
        let out = match tool {
            "claude" => answer.to_string(),
            _ => json!({"type": "item.completed",
                "item": {"type": "agent_message", "text": answer.to_string()}})
            .to_string(),
        };
        std::fs::write(self.root.join(format!("{tool}.json")), out).unwrap();
    }

    fn sent_to(&self, tool: &str) -> String {
        std::fs::read_to_string(self.root.join(format!("{tool}.stdin"))).unwrap_or_default()
    }

    /// A Claude conversation in the repository: its task, then what the owner said.
    fn claude_said(&mut self, said: &str) {
        self.conversations += 1;
        let n = self.conversations;
        let dir = self.cfg.home.join(".claude/projects/-shop");
        std::fs::create_dir_all(&dir).unwrap();
        let at = |minutes: i64| {
            (chrono::Utc::now() - chrono::Duration::minutes(1000 - minutes)).to_rfc3339()
        };
        let user = |text: &str, at: String| {
            json!({"type": "user", "cwd": self.repo, "timestamp": at,
                   "message": {"role": "user", "content": text}})
        };
        let lines = format!(
            "{}\n{}\n",
            user("the task of it", at(i64::from(n) * 10)),
            user(said, at(i64::from(n) * 10 + 1))
        );
        let id = format!("aaaaaaaa-0000-0000-0000-{n:012}");
        std::fs::write(dir.join(format!("{id}.jsonl")), lines).unwrap();
    }

    fn codex_said(&mut self, said: &str) {
        self.conversations += 1;
        let n = self.conversations;
        let dir = self.cfg.home.join(".codex/sessions/2026/12/02");
        std::fs::create_dir_all(&dir).unwrap();
        let id = format!("bbbbbbbb-0000-0000-0000-{n:012}");
        let at = (chrono::Utc::now() - chrono::Duration::minutes(60)).to_rfc3339();
        let say = |text: &str| {
            json!({"type": "event_msg", "timestamp": at,
                   "payload": {"type": "user_message", "message": text}})
        };
        let lines = format!(
            "{}\n{}\n{}\n",
            json!({"type": "session_meta", "timestamp": at, "payload": {"id": id, "cwd": self.repo}}),
            say("the task of it"),
            say(said)
        );
        std::fs::write(dir.join(format!("rollout-2026-12-02-{id}.jsonl")), lines).unwrap();
    }

    fn project(&self) -> Value {
        json!({"project": self.repo})
    }

    /// Looks, and waits until the look is over.
    async fn look(&mut self) -> Value {
        let project = self.project();
        let mut view = self.ok("teach.look", project.clone()).await;
        assert_eq!(view["state"], "looking", "{view}");
        for _ in 0..500 {
            view = self.ok("teach.list", project.clone()).await;
            if view["state"] != "looking" {
                return view;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        panic!("the look never ended: {view}");
    }

    /// Two conversations with the same correction, looked at: the id of the entry.
    async fn proposed(&mut self) -> String {
        self.claude_said(SAID);
        self.claude_said("please do not commit to main");
        let view = self.look().await;
        assert_eq!(view["entries"].as_array().unwrap().len(), 1, "{view}");
        view["entries"][0]["id"].as_str().unwrap().to_string()
    }

    async fn add(&mut self, id: &str) -> Value {
        let mut params = self.project();
        params["id"] = json!(id);
        let view = self.ok("teach.add", params).await;
        entry(&view, id)
    }

    fn at(&self, rev: &str, file: &str) -> String {
        git(&self.repo, &["show", &format!("{rev}:{file}")])
    }

    fn files_on(&self, rev: &str) -> Vec<String> {
        let listed = git(&self.repo, &["ls-tree", "--name-only", rev]);
        listed.lines().map(str::to_string).collect()
    }

    fn has_branch(&self) -> bool {
        !git(&self.repo, &["branch", "--list", BRANCH]).is_empty()
    }
}

fn entry(view: &Value, id: &str) -> Value {
    view["entries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["id"] == id)
        .unwrap_or_else(|| panic!("no entry {id}: {view}"))
        .clone()
}

const HEADED: &str = "## From your corrections\n\n- Never commit to main; make a branch.\n";

#[tokio::test]
async fn a_group_needs_two_conversations_and_the_owners_own_words() {
    let mut rig = rig(&[]).await;
    let ping = rig.ok("system.ping", Value::Null).await;
    assert!(ping["capabilities"]
        .as_array()
        .unwrap()
        .contains(&json!("teach")));
    rig.claude_said(SAID);
    rig.claude_said("please do not commit to main");
    rig.claude_said("run the linter first");
    rig.judges(
        "claude",
        json!([
            group(
                SAID,
                &["c1", "c2", "c3", "c9"],
                &format!("{LINE}\n<b>and more</b>")
            ),
            group("run the linter first", &["c1", "c1"], "Run the linter."),
            group("always write tests first", &["c1", "c2"], "Write tests."),
            group("run the linter first", &["c8", "c9"], "Lint."),
        ]),
    );
    let view = rig.look().await;
    assert_eq!(view["state"], "idle", "{view}");
    assert_eq!(view["days"], 30);
    assert!(view["looked_at"].is_string());
    let entries = view["entries"].as_array().unwrap();
    assert_eq!(entries.len(), 1, "{view}");
    assert_eq!(entries[0]["said"], SAID);
    assert_eq!(entries[0]["conversations"], 3);
    assert_eq!(entries[0]["state"], "open");
    assert_eq!(entries[0]["line"], format!("{LINE} <b>and more</b>"));
    let sent = rig.sent_to("claude");
    assert!(!sent.contains("the task of it"), "{sent}");
    assert!(sent.contains("run the linter first"));
}

#[tokio::test]
async fn each_tool_judges_only_its_own_conversations() {
    let mut rig = rig(&[]).await;
    rig.claude_said("said to claude, one");
    rig.claude_said("said to claude, two");
    rig.codex_said("said to codex, one");
    rig.codex_said("said to codex, two");
    rig.judges(
        "claude",
        json!([group("said to claude, one", &["c1", "c2"], "For Claude.")]),
    );
    rig.judges(
        "codex",
        json!([group("said to codex, one", &["c1", "c2"], "For Codex.")]),
    );
    let view = rig.look().await;
    let lines: Vec<&str> = view["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["line"].as_str().unwrap())
        .collect();
    assert_eq!(lines, ["For Claude.", "For Codex."], "{view}");
    for (tool, other) in [("claude", "codex"), ("codex", "claude")] {
        let sent = rig.sent_to(tool);
        assert!(sent.contains(&format!("said to {tool}, one")), "{sent}");
        assert!(!sent.contains(&format!("said to {other}")), "{sent}");
    }
}

#[tokio::test]
async fn add_commits_on_a_branch_and_leaves_the_checkout_alone() {
    let mut rig = rig(&[("CLAUDE.md", "# Shop\n"), ("AGENTS.md", "# Agents\n")]).await;
    let id = rig.proposed().await;
    // Work of the owner that is not committed, in the files that are written too.
    std::fs::write(rig.repo.join("CLAUDE.md"), "# Shop\nnot committed\n").unwrap();
    std::fs::write(rig.repo.join("new.rs"), "new\n").unwrap();
    git(&rig.repo, &["add", "new.rs"]);
    let before = |rig: &Rig| {
        (
            git(&rig.repo, &["rev-parse", "HEAD"]),
            git(&rig.repo, &["branch", "--show-current"]),
            git(&rig.repo, &["status", "--porcelain"]),
            std::fs::read_to_string(rig.repo.join("CLAUDE.md")).unwrap(),
        )
    };
    let was = before(&rig);
    let added = rig.add(&id).await;
    assert_eq!(before(&rig), was);
    assert_eq!(added["state"], "branch", "{added}");
    assert_eq!(added["branch"], BRANCH);
    assert_eq!(added["files"], json!(["CLAUDE.md", "AGENTS.md"]));
    assert_eq!(
        rig.at(BRANCH, "CLAUDE.md"),
        format!("# Shop\n\n{}", HEADED.trim_end())
    );
    assert_eq!(
        rig.at(BRANCH, "AGENTS.md"),
        format!("# Agents\n\n{}", HEADED.trim_end())
    );
    assert_eq!(
        git(
            &rig.repo,
            &["rev-list", "--count", &format!("main..{BRANCH}")]
        ),
        "1"
    );
    assert_eq!(
        git(&rig.repo, &["log", "-1", "--format=%an", BRANCH]),
        "Owner Example"
    );
    assert_eq!(git(&rig.repo, &["worktree", "list"]).lines().count(), 1);

    // Once it is merged the agents know it.
    git(&rig.repo, &["stash", "-q"]);
    git(
        &rig.repo,
        &["merge", "-q", "--no-ff", "-m", "merge", BRANCH],
    );
    let view = rig.ok("teach.list", rig.project()).await;
    assert_eq!(entry(&view, &id)["state"], "merged", "{view}");
}

#[tokio::test]
async fn a_second_line_goes_under_the_same_heading_on_the_same_branch() {
    let mut rig = rig(&[]).await;
    let id = rig.proposed().await;
    rig.add(&id).await;
    rig.claude_said("run the linter first");
    rig.claude_said("run the linter first, always");
    rig.judges(
        "claude",
        json!([group(
            "run the linter first",
            &["c1", "c2"],
            "Run the linter first."
        )]),
    );
    let view = rig.look().await;
    let second = view["entries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["state"] == "open")
        .unwrap_or_else(|| panic!("{view}"))["id"]
        .as_str()
        .unwrap()
        .to_string();
    rig.add(&second).await;
    assert_eq!(
        rig.at(BRANCH, "CLAUDE.md"),
        format!("{}- Run the linter first.", HEADED)
    );
    assert_eq!(
        git(
            &rig.repo,
            &["rev-list", "--count", &format!("main..{BRANCH}")]
        ),
        "2"
    );
}

#[tokio::test]
async fn a_line_that_is_there_is_not_written_again() {
    let mut rig = rig(&[("CLAUDE.md", "# Shop\n"), ("AGENTS.md", "# Agents\n")]).await;
    let id = rig.proposed().await;
    // The base branch got it between the look and the click, in other letters.
    for file in ["CLAUDE.md", "AGENTS.md"] {
        std::fs::write(
            rig.repo.join(file),
            "* never  commit to MAIN; make a branch\n",
        )
        .unwrap();
    }
    git(&rig.repo, &["commit", "-q", "-am", "by hand"]);
    let added = rig.add(&id).await;
    assert_eq!(added["state"], "already_there", "{added}");
    assert!(!rig.has_branch());
    // And what is there is not proposed again.
    let view = rig.look().await;
    assert_eq!(view["entries"].as_array().unwrap().len(), 1, "{view}");
    assert_eq!(view["entries"][0]["state"], "already_there");
}

#[tokio::test]
async fn a_refused_entry_does_not_come_back() {
    let mut rig = rig(&[]).await;
    let id = rig.proposed().await;
    let mut params = rig.project();
    params["id"] = json!(id);
    let view = rig.ok("teach.refuse", params.clone()).await;
    assert_eq!(entry(&view, &id)["state"], "refused");
    // The judge says it again, in other letters.
    rig.judges(
        "claude",
        json!([
            group(SAID, &["c1", "c2"], "never commit to main; make a branch"),
            group(SAID, &["c1", "c2"], "Use branches."),
        ]),
    );
    let view = rig.look().await;
    assert_eq!(view["entries"].as_array().unwrap().len(), 1, "{view}");
    assert!(
        rig.sent_to("claude").contains(LINE),
        "the judge is told what is known"
    );
    params["undo"] = json!(true);
    let view = rig.ok("teach.refuse", params).await;
    assert_eq!(entry(&view, &id)["state"], "open");
}

#[tokio::test]
async fn agents_md_alone_gets_no_new_claude_md() {
    let mut rig = rig(&[("AGENTS.md", "# Agents\n")]).await;
    let id = rig.proposed().await;
    let added = rig.add(&id).await;
    assert_eq!(added["files"], json!(["AGENTS.md"]), "{added}");
    assert!(!rig.files_on(BRANCH).contains(&"CLAUDE.md".to_string()));
}

#[tokio::test]
async fn an_import_of_agents_md_writes_one_file() {
    let import = "# Shop\n\n@AGENTS.md\n";
    let mut imported = rig(&[("CLAUDE.md", import), ("AGENTS.md", "# Agents\n")]).await;
    let id = imported.proposed().await;
    let added = imported.add(&id).await;
    assert_eq!(added["files"], json!(["AGENTS.md"]), "{added}");
    assert_eq!(imported.at(BRANCH, "CLAUDE.md"), import.trim_end());

    let mut linked = rig(&[("AGENTS.md", "# Agents\n"), ("CLAUDE.md", "-> AGENTS.md")]).await;
    let id = linked.proposed().await;
    let added = linked.add(&id).await;
    assert_eq!(added["files"], json!(["AGENTS.md"]), "{added}");
    assert_eq!(linked.at(BRANCH, "AGENTS.md").matches(LINE).count(), 1);

    // A link that leads elsewhere is not written through.
    let outside = private_tempdir();
    let target = outside.path().join("theirs.md");
    std::fs::write(&target, "theirs\n").unwrap();
    let to = format!("-> {}", target.display());
    let mut away = rig(&[("CLAUDE.md", to.as_str())]).await;
    let id = away.proposed().await;
    let added = away.add(&id).await;
    assert_eq!(added["files"], json!(["AGENTS.md"]), "{added}");
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "theirs\n");
}

#[tokio::test]
async fn with_github_the_branch_is_pushed_and_one_pull_request_is_opened() {
    let mut rig = rig(&[]).await;
    let bare = rig.github_on().await;
    let id = rig.proposed().await;

    rig.github.lock().unwrap().down = true;
    let mut params = rig.project();
    params["id"] = json!(id);
    let failed = rig.call("teach.add", params).await;
    assert_eq!(failed["error"]["code"], -32012, "{failed}");
    let view = rig.ok("teach.list", rig.project()).await;
    assert_eq!(
        entry(&view, &id)["state"],
        "branch",
        "the commit stays: {view}"
    );

    rig.github.lock().unwrap().down = false;
    let added = rig.add(&id).await;
    assert_eq!(added["state"], "pull_request", "{added}");
    assert_eq!(added["pull_url"], PULL);
    assert_eq!(
        git(&bare, &["rev-parse", BRANCH]),
        git(&rig.repo, &["rev-parse", BRANCH])
    );
    assert_eq!(rig.github.lock().unwrap().opened.len(), 1);
}

#[tokio::test]
async fn a_line_must_be_one_line_and_a_plain_folder_is_written_directly() {
    let mut rig = rig(&[]).await;
    // A project that is no git repository.
    rig.repo = rig.root.join("home/notes");
    std::fs::create_dir_all(&rig.repo).unwrap();
    let id = rig.proposed().await;
    for line in ["", "  ", "two\nlines", &"x".repeat(201)] {
        let mut params = rig.project();
        params["id"] = json!(id);
        params["line"] = json!(line);
        let answer = rig.call("teach.add", params).await;
        assert_eq!(answer["error"]["code"], -32602, "{line:?}: {answer}");
    }
    let mut params = rig.project();
    params["id"] = json!(id);
    params["line"] = json!("Branches only.");
    let view = rig.ok("teach.add", params).await;
    assert_eq!(entry(&view, &id)["state"], "merged", "{view}");
    for file in ["CLAUDE.md", "AGENTS.md"] {
        let text = std::fs::read_to_string(rig.repo.join(file)).unwrap();
        assert_eq!(text, "## From your corrections\n\n- Branches only.\n");
    }
}

/// The entry with this line, after another look that finds it.
async fn proposed_line(rig: &mut Rig, said: &str, line: &str) -> String {
    rig.claude_said(said);
    rig.claude_said(said);
    rig.judges("claude", json!([group(said, &["c1", "c2"], line)]));
    let view = rig.look().await;
    let found = view["entries"].as_array().unwrap().iter();
    let mut found = found.filter(|e| e["line"] == line);
    found.next().unwrap_or_else(|| panic!("{view}"))["id"]
        .as_str()
        .unwrap()
        .to_string()
}

#[tokio::test]
async fn a_closed_pull_request_and_its_deleted_branch_do_not_come_back() {
    let mut rig = rig(&[]).await;
    let bare = rig.github_on().await;
    let id = rig.proposed().await;
    assert_eq!(rig.add(&id).await["state"], "pull_request");
    // The owner closed it and deleted the branch there.
    git(&bare, &["branch", "-D", BRANCH]);
    git(
        &rig.repo,
        &["update-ref", "-d", &format!("refs/remotes/origin/{BRANCH}")],
    );
    rig.github.lock().unwrap().opened.clear();
    let other = proposed_line(&mut rig, "run the linter first", "Run the linter.").await;
    assert_eq!(rig.add(&other).await["state"], "pull_request");
    for place in [&rig.repo, &bare] {
        let text = git(place, &["show", &format!("{BRANCH}:CLAUDE.md")]);
        assert!(text.contains("Run the linter."), "{text}");
        assert!(!text.contains(LINE), "the refused line came back: {text}");
    }
}

#[tokio::test]
async fn an_entry_left_in_adding_by_a_restart_can_be_added_again() {
    let mut rig = rig(&[]).await;
    let id = rig.proposed().await;
    let not_yet = proposed_line(&mut rig, "run the linter first", "Run the linter.").await;
    rig.add(&id).await;
    rig.stop().await;
    let text = std::fs::read_to_string(rig.kept_file()).unwrap();
    let mut kept: Value = serde_json::from_str(&text).unwrap();
    let project = rig.repo.to_str().unwrap().to_string();
    for entry in kept[&project]["entries"].as_array_mut().unwrap() {
        entry["state"] = json!("adding");
    }
    std::fs::write(rig.kept_file(), kept.to_string()).unwrap();
    rig.start().await;
    let view = rig.ok("teach.list", rig.project()).await;
    // One was committed before Core stopped, the other was not.
    assert_eq!(entry(&view, &id)["state"], "branch", "{view}");
    assert_eq!(entry(&view, &not_yet)["state"], "open", "{view}");
}

#[tokio::test]
async fn an_entry_of_a_later_version_is_kept_in_a_private_file() {
    use std::os::unix::fs::PermissionsExt;
    let mut rig = rig(&[]).await;
    let id = rig.proposed().await;
    let mode = std::fs::metadata(rig.kept_file()).unwrap().permissions();
    assert_eq!(mode.mode() & 0o777, 0o600);
    rig.stop().await;
    let text = std::fs::read_to_string(rig.kept_file()).unwrap();
    let mut kept: Value = serde_json::from_str(&text).unwrap();
    let project = rig.repo.to_str().unwrap().to_string();
    let entries = kept[&project]["entries"].as_array_mut().unwrap();
    entries.push(
        json!({"id": "later", "said": "something else", "conversations": 2,
                        "line": "A line.", "state": "from_a_later_version"}),
    );
    std::fs::write(rig.kept_file(), kept.to_string()).unwrap();
    rig.start().await;
    let view = rig.ok("teach.list", rig.project()).await;
    assert_eq!(view["entries"].as_array().unwrap().len(), 1, "{view}");
    assert_eq!(view["entries"][0]["id"], id);
    rig.ok("teach.refuse", json!({"project": rig.repo, "id": id}))
        .await;
    let text = std::fs::read_to_string(rig.kept_file()).unwrap();
    assert!(text.contains("from_a_later_version"), "{text}");
}

#[tokio::test]
async fn an_open_proposal_stays_when_a_later_look_does_not_name_it() {
    let mut rig = rig(&[]).await;
    let id = rig.proposed().await;
    rig.judges("claude", json!([]));
    let view = rig.look().await;
    assert_eq!(entry(&view, &id)["state"], "open", "{view}");
}

#[tokio::test]
async fn a_line_of_one_tool_is_not_sent_to_the_other() {
    let mut rig = rig(&[]).await;
    let id = rig.proposed().await;
    rig.ok("teach.refuse", json!({"project": rig.repo, "id": id}))
        .await;
    rig.codex_said("said to codex, one");
    rig.codex_said("said to codex, two");
    rig.judges("codex", json!([]));
    rig.look().await;
    assert!(rig.sent_to("claude").contains(LINE));
    let sent = rig.sent_to("codex");
    assert!(sent.contains("said to codex, one"), "{sent}");
    assert!(!sent.contains(LINE), "{sent}");
}

#[tokio::test]
async fn opening_the_panel_fetches_what_was_merged_elsewhere() {
    let mut rig = rig(&[]).await;
    let bare = rig.root.join("shop.git");
    git(&rig.root, &["init", "-q", "--bare", "shop.git"]);
    git(
        &rig.repo,
        &["remote", "add", "origin", bare.to_str().unwrap()],
    );
    git(&rig.repo, &["push", "-q", "origin", "main"]);
    let id = rig.proposed().await;
    assert_eq!(rig.add(&id).await["state"], "branch");
    // Merged on another computer.
    git(
        &rig.root,
        &["clone", "-q", "-b", "main", "shop.git", "other"],
    );
    let other = rig.root.join("other");
    std::fs::write(other.join("CLAUDE.md"), format!("- {LINE}\n")).unwrap();
    git(&other, &["add", "CLAUDE.md"]);
    git(
        &other,
        &[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.com",
            "commit",
            "-q",
            "-m",
            "m",
        ],
    );
    git(&other, &["push", "-q", "origin", "main"]);
    for _ in 0..500 {
        let view = rig.ok("teach.list", rig.project()).await;
        if entry(&view, &id)["state"] == "merged" {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    panic!("the merge was not seen");
}

#[tokio::test]
async fn a_worktree_left_by_a_stopped_core_is_removed_at_start() {
    let mut rig = rig(&[]).await;
    rig.stop().await;
    let left = rig.cfg.data_dir.join("teach/wt-left");
    std::fs::create_dir_all(left.parent().unwrap()).unwrap();
    git(
        &rig.repo,
        &["worktree", "add", "-q", "--detach", left.to_str().unwrap()],
    );
    rig.start().await;
    assert!(!left.exists());
    let listed = git(&rig.repo, &["worktree", "list"]);
    assert!(!listed.contains("wt-left"), "{listed}");
}

/// Core says at once what waits: an app that just started has no other way to know.
#[tokio::test(flavor = "multi_thread")]
async fn an_app_that_registers_is_told_how_much_waits_and_nothing_is_looked_at() {
    let mut rig = rig(&[("CLAUDE.md", "# Shop\n")]).await;
    rig.proposed().await;
    let looked_at = rig.ok("teach.list", json!({"project": rig.repo})).await["looked_at"].clone();
    rig.stop().await;
    rig.start().await;
    rig.ok("events.subscribe", Value::Null).await;
    rig.client
        .send(2, "terminals.register", json!({"client_id": "app"}))
        .await;
    let (mut told, mut registered) = (None, false);
    while told.is_none() || !registered {
        let line = rig.client.recv().await.expect("Core");
        registered |= line["id"] == 2;
        if line["params"]["type"] == "teach_changed" {
            told = Some(line["params"]["data"].clone());
        }
    }
    assert_eq!(told, Some(json!({"project": rig.repo, "open": 1})));
    // Registering again, as an app does when its screen changes, says nothing more.
    rig.ok("terminals.register", json!({"client_id": "app"}))
        .await;
    let more = tokio::time::timeout(
        std::time::Duration::from_millis(500),
        rig.client.recv_forever(),
    )
    .await;
    assert!(more.is_err(), "{more:?}");
    let view = rig.ok("teach.list", json!({"project": rig.repo})).await;
    assert_eq!(
        (&view["state"], &view["looked_at"]),
        (&json!("idle"), &looked_at)
    );
}
