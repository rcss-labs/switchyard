//! Which agent a container belongs to: by folders only, never by names.

use chrono::{DateTime, Utc};
use std::path::{Path, PathBuf};
use switchyard_proto::ContainerRelation;

/// A local session that still has its folder.
#[derive(Debug, Clone)]
pub struct AgentFolder {
    pub session_id: String,
    /// Resolved: no symlinks, no `..`.
    pub folder: PathBuf,
    /// The repository the agent works in, resolved.
    pub repository: Option<PathBuf>,
    /// The agent is running or waits for the owner, as opposed to ended.
    pub live: bool,
    pub created_at: DateTime<Utc>,
}

/// A path as Docker reports it, on this computer: an absolute path, tidied, with symlinks
/// resolved where the folder exists. Docker Desktop shows some folders of the computer below
/// `/host_mnt` or `/run/host_mnt` (and `/run/desktop/mnt/host` on Linux).
pub fn host_path(raw: &str, desktop: bool) -> Option<PathBuf> {
    use std::path::Component;
    let mut text = raw;
    if desktop {
        for prefix in ["/run/desktop/mnt/host", "/run/host_mnt", "/host_mnt"] {
            if let Some(rest) = raw.strip_prefix(prefix) {
                if rest.is_empty() || rest.starts_with('/') {
                    text = if rest.is_empty() { "/" } else { rest };
                    break;
                }
            }
        }
    }
    let path = Path::new(text);
    if !path.is_absolute() {
        return None;
    }
    let mut tidy = PathBuf::from("/");
    for part in path.components() {
        match part {
            Component::Normal(name) => tidy.push(name),
            Component::ParentDir => {
                tidy.pop();
            }
            _ => {}
        }
    }
    Some(std::fs::canonicalize(&tidy).unwrap_or(tidy))
}

/// Depth of the matching folder, own before repository, live before ended, newest last.
type Rank = (usize, bool, bool, DateTime<Utc>);

/// The agent a container is tied to, from the folders it was started from or mounts.
///
/// A folder counts when it is the agent's folder or inside it (`own_folder`), or inside the
/// agent's repository (`repository`); whole path components only. The home folder, `/` and
/// anything above the agent's folder never count: they hold every project. The most exact
/// folder wins; at the same depth the agent's own folder beats its repository, a live agent
/// beats an ended one, and the newest beats an older one.
pub fn relate(
    paths: &[PathBuf],
    home: &Path,
    agents: &[AgentFolder],
) -> Option<(String, ContainerRelation)> {
    let mut best: Option<(Rank, &AgentFolder, ContainerRelation)> = None;
    for path in paths
        .iter()
        .filter(|p| p.as_path() != Path::new("/") && p.as_path() != home)
    {
        for agent in agents {
            // a folder that holds the home folder holds every project: it ties nothing
            let holds_home = |folder: &Path| home.starts_with(folder);
            let (relation, depth) = if !holds_home(&agent.folder) && path.starts_with(&agent.folder)
            {
                (
                    ContainerRelation::OwnFolder,
                    agent.folder.components().count(),
                )
            } else if let Some(repo) = agent
                .repository
                .as_ref()
                .filter(|r| !holds_home(r) && path.starts_with(r))
            {
                (ContainerRelation::Repository, repo.components().count())
            } else {
                continue;
            };
            let key = (
                depth,
                relation == ContainerRelation::OwnFolder,
                agent.live,
                agent.created_at,
            );
            if best.as_ref().is_none_or(|(k, _, _)| key > *k) {
                best = Some((key, agent, relation));
            }
        }
    }
    best.map(|(_, agent, relation)| (agent.session_id.clone(), relation))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn agent(id: &str, folder: &str, repo: Option<&str>, live: bool, day: u32) -> AgentFolder {
        AgentFolder {
            session_id: id.into(),
            folder: folder.into(),
            repository: repo.map(Into::into),
            live,
            created_at: Utc.with_ymd_and_hms(2026, 3, day, 9, 0, 0).unwrap(),
        }
    }

    fn rel(paths: &[&str], agents: &[AgentFolder]) -> Option<(String, ContainerRelation)> {
        let paths: Vec<PathBuf> = paths.iter().map(PathBuf::from).collect();
        relate(&paths, Path::new("/Users/me"), agents)
    }

    use ContainerRelation::{OwnFolder, Repository};

    #[test]
    fn the_agents_folder_and_everything_in_it_is_its_own() {
        let a = [agent(
            "a",
            "/Users/me/wt/retry",
            Some("/Users/me/infra"),
            true,
            1,
        )];
        assert_eq!(
            rel(&["/Users/me/wt/retry"], &a),
            Some(("a".into(), OwnFolder))
        );
        assert_eq!(
            rel(&["/Users/me/wt/retry/svc/api"], &a),
            Some(("a".into(), OwnFolder))
        );
        // only whole components
        assert_eq!(rel(&["/Users/me/wt/retry-old"], &a), None);
        assert_eq!(rel(&["/Users/me/wt/retr"], &a), None);
    }

    #[test]
    fn a_folder_above_the_agent_is_not_a_relation_but_the_repository_is() {
        let a = [agent(
            "a",
            "/Users/me/wt/retry",
            Some("/Users/me/infra"),
            true,
            1,
        )];
        assert_eq!(rel(&["/Users/me/wt"], &a), None);
        assert_eq!(
            rel(&["/Users/me/infra"], &a),
            Some(("a".into(), Repository))
        );
        assert_eq!(
            rel(&["/Users/me/infra/docker"], &a),
            Some(("a".into(), Repository))
        );
        // above the repository
        assert_eq!(rel(&["/Users/me"], &a), None);
    }

    #[test]
    fn the_home_folder_and_the_root_never_count() {
        // an agent that works in a folder of its own and a repository that is the home folder
        let a = [agent("a", "/Users/me/x", Some("/Users/me"), true, 1)];
        assert_eq!(rel(&["/Users/me"], &a), None);
        assert_eq!(rel(&["/"], &a), None);
        // a repository that is the home folder holds every project: not a relation either
        assert_eq!(rel(&["/Users/me/other"], &a), None);
        assert_eq!(rel(&["/Users/me/x/api"], &a), Some(("a".into(), OwnFolder)));
        // nor does an agent that works in the home folder, or above it
        let b = [agent("dotfiles", "/Users/me", None, false, 1)];
        assert_eq!(rel(&["/Users/me/work/shop"], &b), None);
        assert_eq!(rel(&["/Users/me/.config/grafana"], &b), None);
        let c = [agent("root", "/", Some("/Users"), true, 1)];
        assert_eq!(rel(&["/Users/me/work/shop"], &c), None);
    }

    #[test]
    fn the_most_exact_folder_wins_over_one_that_merely_holds_it() {
        let a = [
            agent("whole", "/r", Some("/r"), true, 1),
            agent("deep", "/r/wt/b", Some("/r"), true, 1),
        ];
        assert_eq!(rel(&["/r/wt/b/api"], &a), Some(("deep".into(), OwnFolder)));
        assert_eq!(rel(&["/r/other"], &a), Some(("whole".into(), OwnFolder)));
        // several mounts: the one that tells most decides
        assert_eq!(
            rel(&["/r/other", "/r/wt/b"], &a),
            Some(("deep".into(), OwnFolder))
        );
        assert_eq!(
            rel(&["/nowhere", "/r/other"], &a),
            Some(("whole".into(), OwnFolder))
        );
    }

    #[test]
    fn at_the_same_depth_own_comes_first_then_live_then_newest() {
        // one repository, three agents in worktrees of their own
        let a = [
            agent("ended-new", "/w/1", Some("/r"), false, 9),
            agent("live-old", "/w/2", Some("/r"), true, 2),
            agent("live-new", "/w/3", Some("/r"), true, 5),
        ];
        assert_eq!(
            rel(&["/r/docker"], &a),
            Some(("live-new".into(), Repository))
        );
        assert_eq!(
            rel(&["/r/docker"], &a[..2]),
            Some(("live-old".into(), Repository))
        );
        assert_eq!(
            rel(&["/r/docker"], &a[..1]),
            Some(("ended-new".into(), Repository))
        );
        // the one that works in the repository folder itself has it as its own
        let b = [
            agent("viewer", "/w/9", Some("/r"), true, 9),
            agent("inside", "/r", Some("/r"), false, 1),
        ];
        assert_eq!(rel(&["/r/docker"], &b), Some(("inside".into(), OwnFolder)));
    }

    #[test]
    fn host_paths_of_docker_desktop_are_the_computers_paths() {
        let p = |raw, desktop| host_path(raw, desktop);
        assert_eq!(p("/host_mnt/Users/me/x", true), Some("/Users/me/x".into()));
        assert_eq!(
            p("/run/host_mnt/Users/me/x", true),
            Some("/Users/me/x".into())
        );
        assert_eq!(
            p("/run/desktop/mnt/host/home/me/x", true),
            Some("/home/me/x".into())
        );
        // another engine has a folder of that name, so it is left alone
        assert_eq!(p("/host_mnt/data", false), Some("/host_mnt/data".into()));
        assert_eq!(p("/a/./b/../c/", false), Some("/a/c".into()));
        assert_eq!(p("relative/dir", false), None);
        assert_eq!(p("", true), None);
    }

    #[test]
    fn host_paths_resolve_links_of_folders_that_exist() {
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().canonicalize().unwrap().join("real");
        std::fs::create_dir(&real).unwrap();
        let link = dir.path().canonicalize().unwrap().join("link");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        assert_eq!(host_path(link.to_str().unwrap(), false), Some(real));
    }
}
