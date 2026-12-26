//! Rule-file discovery for the Rules tab (design section 10).

use std::fs;
use std::path::{Path, PathBuf};
use switchyard_proto::{kinds, AgentKind, RuleFile, RuleScope};

/// Rule files larger than this are skipped rather than loaded into the UI.
const MAX_RULE_BYTES: u64 = 1024 * 1024;

fn file_name(agent: AgentKind) -> &'static str {
    kinds::of(agent).rules_file
}

fn global_path(agent: AgentKind, home: &Path) -> PathBuf {
    let row = kinds::of(agent);
    home.join(row.home.trim_start_matches("~/"))
        .join(row.rules_file)
}

/// The agent's own kind first, then the other kinds in the order of `AgentKind::ALL`.
fn agents_in_order(agent: AgentKind) -> Vec<AgentKind> {
    std::iter::once(agent)
        .chain(AgentKind::ALL.iter().copied().filter(|&kind| kind != agent))
        .collect()
}

fn read(scope: RuleScope, agent: AgentKind, path: PathBuf) -> Option<RuleFile> {
    let bytes = crate::safeio::read_file_following_symlinks(&path, MAX_RULE_BYTES)?;
    Some(RuleFile {
        scope,
        path: path.to_string_lossy().into_owned(),
        agent,
        content: String::from_utf8_lossy(&bytes).into_owned(),
    })
}

/// A file that two kinds read is listed once, for the first of them.
fn add(found: &mut Vec<RuleFile>, scope: RuleScope, agent: AgentKind, path: PathBuf) {
    if !found
        .iter()
        .any(|f| f.scope == scope && Path::new(&f.path) == path)
    {
        found.extend(read(scope, agent, path));
    }
}

/// Rule files for the `agent` CLI, ordered global, repo, then each folder from the
/// repo root down to `cwd`. Within a layer the agent's own file comes first and the
/// other CLI's file follows, so drift between CLAUDE.md and AGENTS.md is visible;
/// each entry's `agent` says which CLI reads it. Missing files are skipped.
///
/// `repo` is the checkout the agent runs in (the worktree, for worktree agents).
/// A `cwd` outside `repo` yields only the global and repo layers.
pub fn discover(agent: AgentKind, home: &Path, repo: &Path, cwd: &Path) -> Vec<RuleFile> {
    let order = agents_in_order(agent);
    let mut found = Vec::new();
    for &kind in &order {
        found.extend(read(RuleScope::Global, kind, global_path(kind, home)));
    }
    for &kind in &order {
        add(
            &mut found,
            RuleScope::Repo,
            kind,
            repo.join(file_name(kind)),
        );
    }

    let repo_canon = fs::canonicalize(repo).unwrap_or_else(|_| repo.to_path_buf());
    let cwd_canon = fs::canonicalize(cwd).unwrap_or_else(|_| cwd.to_path_buf());
    if let Ok(relative) = cwd_canon.strip_prefix(&repo_canon) {
        let mut dir = repo.to_path_buf();
        for component in relative.components() {
            dir.push(component);
            for &kind in &order {
                add(
                    &mut found,
                    RuleScope::Folder,
                    kind,
                    dir.join(file_name(kind)),
                );
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn write(path: &Path, text: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    #[test]
    fn orders_global_repo_folder_with_the_agents_own_file_first() {
        let tmp = TempDir::new().unwrap();
        let (home, repo) = (tmp.path().join("home"), tmp.path().join("repo"));
        write(&home.join(".claude/CLAUDE.md"), "g-claude");
        write(&home.join(".codex/AGENTS.md"), "g-codex");
        write(&repo.join("CLAUDE.md"), "r-claude");
        write(&repo.join("AGENTS.md"), "r-codex");
        write(&repo.join("infra/CLAUDE.md"), "f1-claude");
        write(&repo.join("infra/prod/AGENTS.md"), "f2-codex");
        let cwd = repo.join("infra/prod");

        let found = discover(AgentKind::Claude, &home, &repo, &cwd);
        let summary: Vec<_> = found
            .iter()
            .map(|r| (r.scope, r.agent, r.content.as_str()))
            .collect();
        assert_eq!(
            summary,
            [
                (RuleScope::Global, AgentKind::Claude, "g-claude"),
                (RuleScope::Global, AgentKind::Codex, "g-codex"),
                (RuleScope::Repo, AgentKind::Claude, "r-claude"),
                (RuleScope::Repo, AgentKind::Codex, "r-codex"),
                (RuleScope::Folder, AgentKind::Claude, "f1-claude"),
                (RuleScope::Folder, AgentKind::Codex, "f2-codex"),
            ]
        );
        let codex_first = discover(AgentKind::Codex, &home, &repo, &repo);
        assert_eq!(codex_first[0].agent, AgentKind::Codex);
    }

    #[test]
    fn missing_files_and_outside_cwd_are_handled() {
        let tmp = TempDir::new().unwrap();
        let (home, repo) = (tmp.path().join("home"), tmp.path().join("repo"));
        fs::create_dir_all(&home).unwrap();
        write(&repo.join("CLAUDE.md"), "r");
        let outside = tmp.path().join("elsewhere");
        write(&outside.join("CLAUDE.md"), "not a rule of this repo");
        let found = discover(AgentKind::Claude, &home, &repo, &outside);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].scope, RuleScope::Repo);
        let codex = discover(AgentKind::Codex, &home, &repo, &repo);
        assert_eq!(codex.len(), 1, "the other CLI's file is listed alongside");
        assert_eq!(codex[0].agent, AgentKind::Claude);
    }

    #[test]
    fn a_tools_own_folder_as_the_repository_is_listed_in_both_scopes() {
        let tmp = TempDir::new().unwrap();
        let home = tmp.path().join("home");
        let repo = home.join(".codex");
        write(&repo.join("AGENTS.md"), "both");
        let scopes: Vec<_> = discover(AgentKind::Codex, &home, &repo, &repo)
            .iter()
            .map(|file| file.scope)
            .collect();
        assert_eq!(scopes, [RuleScope::Global, RuleScope::Repo]);
    }

    #[test]
    fn the_rules_file_of_a_kind_is_the_tables() {
        let tmp = TempDir::new().unwrap();
        let (home, repo) = (tmp.path().join("home"), tmp.path().join("repo"));
        let global = |kind: AgentKind| {
            let row = kinds::of(kind);
            home.join(row.home.trim_start_matches("~/"))
                .join(row.rules_file)
        };
        let project = |kind: AgentKind| repo.join(kinds::of(kind).rules_file);
        for &kind in AgentKind::ALL {
            write(&global(kind), "global");
            write(&project(kind), "repo");
        }
        use AgentKind::{Claude, Codex, Opencode};
        // Codex and OpenCode read the same project file: it is listed once.
        for (kind, globals, projects) in [
            (Claude, [Claude, Codex, Opencode], [Claude, Codex]),
            (Codex, [Codex, Claude, Opencode], [Codex, Claude]),
            (Opencode, [Opencode, Claude, Codex], [Opencode, Claude]),
        ] {
            let found = discover(kind, &home, &repo, &repo);
            let listed: Vec<(AgentKind, PathBuf)> = found
                .iter()
                .map(|f| (f.agent, PathBuf::from(&f.path)))
                .collect();
            let expected: Vec<(AgentKind, PathBuf)> = globals
                .iter()
                .map(|&k| (k, global(k)))
                .chain(projects.iter().map(|&k| (k, project(k))))
                .collect();
            assert_eq!(listed, expected, "{kind:?}");
        }
    }

    #[test]
    fn a_fifo_rule_file_is_skipped_and_symlinked_rule_files_are_read() {
        let tmp = TempDir::new().unwrap();
        let (home, repo) = (tmp.path().join("home"), tmp.path().join("repo"));
        fs::create_dir_all(&home).unwrap();
        fs::create_dir_all(&repo).unwrap();
        assert!(std::process::Command::new("mkfifo")
            .arg(repo.join("CLAUDE.md"))
            .status()
            .unwrap()
            .success());
        fs::write(repo.join("real.md"), "shared").unwrap();
        std::os::unix::fs::symlink(repo.join("real.md"), repo.join("AGENTS.md")).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let (h, r) = (home.clone(), repo.clone());
        std::thread::spawn(move || tx.send(discover(AgentKind::Claude, &h, &r, &r)).unwrap());
        let found = rx
            .recv_timeout(std::time::Duration::from_secs(5))
            .expect("discover hung on a FIFO");
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].content, "shared");
    }

    #[test]
    fn oversized_and_non_utf8_files_do_not_break_discovery() {
        let tmp = TempDir::new().unwrap();
        let (home, repo) = (tmp.path().join("home"), tmp.path().join("repo"));
        fs::create_dir_all(&home).unwrap();
        fs::create_dir_all(&repo).unwrap();
        fs::write(
            repo.join("CLAUDE.md"),
            vec![b'x'; (MAX_RULE_BYTES + 1) as usize],
        )
        .unwrap();
        fs::write(repo.join("AGENTS.md"), [0x66, 0xff, 0x6f]).unwrap();
        let found = discover(AgentKind::Claude, &home, &repo, &repo);
        assert_eq!(found.len(), 1);
        assert!(found[0].content.contains('f'));
    }
}
