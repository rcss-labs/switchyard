//! Path resolution that follows symlinks the way the kernel does, plus the lists of
//! credential and guardrail locations.

use std::fs;
use std::path::{Component, Path, PathBuf};

const MAX_SYMLINK_HOPS: u32 = 40;

pub fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .filter(|h| !h.is_empty())
        .map(PathBuf::from)
}

/// Expands a leading `~` or `~/`. `~user` cannot be expanded and returns `None`.
pub fn expand_tilde(raw: &str) -> Option<PathBuf> {
    if raw == "~" {
        return home_dir();
    }
    if let Some(rest) = raw.strip_prefix("~/") {
        return home_dir().map(|h| h.join(rest));
    }
    if raw.starts_with('~') {
        return None;
    }
    Some(PathBuf::from(raw))
}

/// Like `realpath`, but tolerates a missing tail: existing components are resolved
/// (symlinks followed, `..` applied to the real parent), the rest is appended lexically.
pub fn resolve(path: &Path) -> PathBuf {
    let mut hops = 0;
    resolve_inner(path, &mut hops)
}

fn resolve_inner(path: &Path, hops: &mut u32) -> PathBuf {
    let mut real = PathBuf::from("/");
    let mut missing = false;
    for comp in path.components() {
        match comp {
            Component::RootDir | Component::Prefix(_) => real = PathBuf::from("/"),
            Component::CurDir => {}
            Component::ParentDir => {
                real.pop();
            }
            Component::Normal(name) => {
                real.push(name);
                if missing {
                    continue;
                }
                match fs::symlink_metadata(&real) {
                    Ok(meta) if meta.file_type().is_symlink() => {
                        *hops += 1;
                        if *hops > MAX_SYMLINK_HOPS {
                            return PathBuf::from("/<symlink-loop>");
                        }
                        let target = fs::read_link(&real).unwrap_or_default();
                        real.pop();
                        let joined = if target.is_absolute() {
                            target
                        } else {
                            real.join(target)
                        };
                        real = resolve_inner(&joined, hops);
                    }
                    Ok(_) => {}
                    Err(_) => missing = true,
                }
            }
        }
    }
    real
}

/// The path with the names the disk keeps for the part that exists (letter case and Unicode
/// form as stored, links followed), and the rest as written.
pub(crate) fn on_disk(path: &Path) -> PathBuf {
    let mut rest: Vec<std::ffi::OsString> = Vec::new();
    let mut head = path.to_path_buf();
    loop {
        if let Ok(real) = std::fs::canonicalize(&head) {
            let mut out = real;
            out.extend(rest.iter().rev());
            return out;
        }
        match head.file_name().map(|n| n.to_os_string()) {
            Some(name) if head.pop() => rest.push(name),
            _ => return path.to_path_buf(),
        }
    }
}

/// What a sandboxed command may do with a place. A later one is wider.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Access {
    Deny,
    Read,
    Write,
}

/// The places of a sandbox that mounts something over each of them (Linux): by their real path,
/// each once with the narrowest access asked for it, and none inside a closed one, unless it is
/// to be written. A mount on a link, a second one on the same file and one inside a closed folder
/// all fail, and then no command starts. A link is closed by closing what it leads to.
///
/// `real` follows the links of the computer the sandbox runs on (there: [`resolve`]).
pub fn mountable_places(
    places: Vec<(PathBuf, Access)>,
    real: impl Fn(&Path) -> PathBuf,
) -> Vec<(PathBuf, Access)> {
    let mut out: Vec<(PathBuf, Access)> = Vec::new();
    for (place, access) in places {
        let place = real(&place);
        match out.iter_mut().find(|(known, _)| *known == place) {
            Some((_, known)) => *known = access.min(*known),
            None => out.push((place, access)),
        }
    }
    // What a place lies in, as far as it decides: a folder that is closed or to be written.
    let around: Vec<(PathBuf, Access)> = out
        .iter()
        .filter(|(_, access)| *access != Access::Read)
        .cloned()
        .collect();
    out.retain(|(place, access)| {
        let nearest = around
            .iter()
            .filter(|(outer, _)| outer != place && place.starts_with(outer))
            .max_by_key(|(outer, _)| outer.components().count());
        *access == Access::Write || !matches!(nearest, Some((_, Access::Deny)))
    });
    out
}

/// Resolves `raw` against `cwd` (after `~` expansion).
pub fn resolve_against(raw: &str, cwd: &Path) -> Option<PathBuf> {
    let expanded = expand_tilde(raw)?;
    let absolute = if expanded.is_absolute() {
        expanded
    } else {
        cwd.join(expanded)
    };
    Some(resolve(&absolute))
}

pub fn is_within(path: &Path, roots: &[PathBuf]) -> bool {
    roots.iter().any(|root| path.starts_with(root))
}

fn segments(path: &Path) -> Vec<String> {
    path.components()
        .filter_map(|c| match c {
            // APFS and most Windows-style mounts ignore case, so every comparison is on the
            // lowercased (Unicode-aware: the Kelvin sign is a `k`) name
            Component::Normal(s) => Some(s.to_string_lossy().to_lowercase()),
            _ => None,
        })
        .collect()
}

fn has_sequence(segs: &[String], seq: &[&str]) -> bool {
    segs.windows(seq.len())
        .any(|w| w.iter().zip(seq).all(|(a, b)| *a == b.to_lowercase()))
}

/// Why a path must never be read by an agent, if it must not.
pub fn secret_location(path: &Path) -> Option<&'static str> {
    let segs = segments(path);
    let last = segs.last().cloned().unwrap_or_default();
    let dir_rules: &[(&[&str], &str)] = &[
        (&[".aws"], "AWS credentials and SSO caches"),
        (&[".ssh"], "SSH keys"),
        (&[".gnupg"], "GPG keys"),
        (&[".kube"], "kubeconfig"),
        (&[".azure"], "Azure credentials"),
        (&[".password-store"], "password store"),
        (&[".config", "op"], "1Password CLI config"),
        (&[".config", "gh"], "GitHub CLI tokens"),
        (&[".config", "gcloud"], "gcloud credentials"),
        (&[".config", "Switchyard"], "Switchyard data"),
        (&[".local", "share", "switchyard"], "Switchyard data"),
        (&[".local", "share", "keyrings"], "keyring"),
        (&["Library", "Keychains"], "keychain"),
        (
            &["Library", "Application Support", "Switchyard"],
            "Switchyard data",
        ),
        (
            &["Library", "Group Containers", "2BUA8C4S2C.com.1password"],
            "1Password data",
        ),
        (&[".docker"], "docker credentials"),
        (&[".mempalace"], "agent memory store"),
    ];
    for (seq, why) in dir_rules {
        if has_sequence(&segs, seq) {
            return Some(why);
        }
    }
    if has_sequence(&segs, &[".codex"]) && matches!(last.as_str(), "auth.json") {
        return Some("Codex login");
    }
    if has_sequence(&segs, &[".claude"]) && matches!(last.as_str(), ".credentials.json") {
        return Some("Claude login");
    }
    if last == ".claude.json" {
        return Some("Claude login and MCP credentials");
    }
    if matches!(
        last.as_str(),
        ".netrc"
            | ".git-credentials"
            | ".npmrc"
            | ".pypirc"
            | ".vault-token"
            | ".pgpass"
            | "credentials"
            | "credentials.json"
            | "id_rsa"
            | "id_ed25519"
            | "id_ecdsa"
            | "id_dsa"
            | "terraform.tfstate"
            | "terraform.tfstate.backup"
    ) {
        return Some("credential file");
    }
    if (last.ends_with(".pem") && !is_public_certificate_list(path))
        || last.ends_with(".p12")
        || last.ends_with(".pfx")
        || last.ends_with(".keychain-db")
        || last.ends_with(".keychain")
    {
        return Some("private key or keychain file");
    }
    if last == ".env" || (last.starts_with(".env.") && !is_env_template(&last)) {
        return Some("dotenv file");
    }
    if segs.len() >= 3 && segs[0] == "proc" && last == "environ" {
        return Some("process environment");
    }
    None
}

/// The system's list of trusted root certificates: public, and tools read it to check TLS.
/// Exact absolute locations only; keys live elsewhere (`/etc/ssl/private`).
fn is_public_certificate_list(path: &Path) -> bool {
    let path = path
        .strip_prefix("/private")
        .map_or_else(|_| path.to_path_buf(), |rest| Path::new("/").join(rest));
    path == Path::new("/etc/ssl/cert.pem") || path.parent() == Some(Path::new("/etc/ssl/certs"))
}

fn is_env_template(name: &str) -> bool {
    ["example", "sample", "template", "dist", "defaults"]
        .iter()
        .any(|suffix| name.ends_with(suffix))
}

/// Locations the agent must not modify because they enforce its own policy.
pub fn guardrail_location(path: &Path) -> Option<&'static str> {
    let segs = segments(path);
    let last = segs.last().cloned().unwrap_or_default();
    // removing or renaming the directory itself removes the files inside it
    if matches!(last.as_str(), ".claude" | ".switchyard") {
        return Some("Claude Code or Switchyard directory");
    }
    if has_sequence(&segs, &[".claude", "hooks"])
        || (has_sequence(&segs, &[".claude"])
            && (last == "settings.json" || last == "settings.local.json"))
    {
        return Some("Claude Code settings and hooks");
    }
    // Claude loads new and changed ones while a session runs, and their frontmatter can carry
    // hooks, which run outside the sandbox; the owner's consent is only asked at the start.
    if ["skills", "agents", "commands"]
        .iter()
        .any(|kind| has_sequence(&segs, &[".claude", kind]))
    {
        return Some("Claude Code skills, agents and commands");
    }
    if has_sequence(&segs, &[".codex"]) {
        return Some("Codex configuration and hooks");
    }
    if has_sequence(&segs, &[".switchyard"]) {
        return Some("Switchyard workspace state");
    }
    if let Some(why) = secret_location(path) {
        if why.contains("Switchyard") {
            return Some("Switchyard data");
        }
    }
    // the app bundle and the service definitions that start Core and Runner
    if segs.iter().any(|s| {
        let l = s.to_ascii_lowercase();
        l.starts_with("switchyard") && l.ends_with(".app")
    }) {
        return Some("Switchyard application");
    }
    if last.contains("switchyard")
        && segs.iter().any(|s| {
            matches!(
                s.as_str(),
                "launchagents" | "launchdaemons" | "systemd" | "user" | "system"
            )
        })
        && (last.ends_with(".plist") || last.ends_with(".service") || last.contains(".service"))
    {
        return Some("Switchyard service definition");
    }
    None
}

/// `.git` internals (hooks, config) run code or change where pushes go.
pub fn git_internals(path: &Path) -> bool {
    // the directory itself, its hooks and configuration, and anything else inside it; also the
    // inside of a bare repository, which has no `.git` in its path
    segments(path).iter().any(|s| s == ".git")
        || path
            .ancestors()
            .any(|dir| dir.as_os_str().len() > 1 && crate::gitfiles::is_git_directory(dir))
}

/// True for the pseudo-files that are always fine to read or write.
pub fn harmless_device(raw: &str) -> bool {
    matches!(
        raw,
        "/dev/null"
            | "/dev/stdout"
            | "/dev/stderr"
            | "/dev/stdin"
            | "/dev/tty"
            | "/dev/zero"
            | "/dev/urandom"
            | "/dev/random"
    )
}

/// Folders inside `~/.claude` and `~/.codex` that the guardrail rules name (hooks, skills, agents,
/// commands, plugins; Codex's whole directory) and whose entries are scanned for links.
const CLAUDE_GUARDED_FOLDERS: &[&str] = &["hooks", "skills", "agents", "commands", "plugins"];
const CODEX_GUARDED_FOLDERS: &[&str] = &["skills", "prompts", "rules", "hooks"];
const STEERING_FILES: &[&str] = &[
    "settings.json",
    "settings.local.json",
    "CLAUDE.md",
    "AGENTS.md",
    "config.toml",
    "hooks.json",
];
const MAX_SCANNED_ENTRIES: usize = 2000;

/// The real locations behind owner-made links in `~/.claude` and `~/.codex`: the directories
/// themselves if they are links, their guarded sub-folders, and one level of entries inside those
/// that are links. A sandbox and the file tools see real paths, so these are guarded like the
/// lexical names. Links that lead nowhere are ignored. Only the targets are returned, never the
/// repository around them. Touches the disk; the caller resolves and passes the result in.
pub fn protected_link_targets(home: &Path) -> Vec<PathBuf> {
    let mut found = std::collections::BTreeSet::new();
    let Ok(real_home) = fs::canonicalize(home) else {
        return Vec::new();
    };
    for (tool, folders) in [
        (".claude", CLAUDE_GUARDED_FOLDERS),
        (".codex", CODEX_GUARDED_FOLDERS),
    ] {
        let Ok(real) = fs::canonicalize(home.join(tool)) else {
            continue;
        };
        if !real.is_dir() {
            continue;
        }
        if real != real_home.join(tool) {
            found.insert(real.clone());
            // Also one by one: when the workspace is this very directory, the directory itself
            // cannot be denied, but what steers the agents inside it still is.
            for name in STEERING_FILES.iter().chain(folders) {
                if let Ok(inside) = fs::canonicalize(real.join(name)) {
                    found.insert(inside);
                }
            }
        }
        add_linked_entries(&real, &mut found);
        for folder in folders {
            let inside = real.join(folder);
            let Ok(real_folder) = fs::canonicalize(&inside) else {
                continue;
            };
            if !real_folder.is_dir() {
                continue;
            }
            if real_folder != inside {
                found.insert(real_folder.clone());
            }
            add_linked_entries(&real_folder, &mut found);
        }
    }
    found.into_iter().collect()
}

fn add_linked_entries(dir: &Path, found: &mut std::collections::BTreeSet<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.filter_map(Result::ok).take(MAX_SCANNED_ENTRIES) {
        if entry.file_type().is_ok_and(|t| t.is_symlink()) {
            if let Ok(target) = fs::canonicalize(entry.path()) {
                found.insert(target);
            }
        }
    }
}

/// `path` with its nearest existing ancestor resolved through links, so a file that does not
/// exist yet is still seen at its real place. Touches the disk, like `protected_link_targets`.
fn resolved(path: &Path) -> PathBuf {
    let mut rest = Vec::new();
    let mut base = path;
    loop {
        if let Ok(real) = fs::canonicalize(base) {
            return rest.iter().rev().fold(real, |acc, part| acc.join(part));
        }
        match (base.file_name(), base.parent()) {
            (Some(name), Some(parent)) => {
                rest.push(name);
                base = parent;
            }
            _ => return path.to_path_buf(),
        }
    }
}

/// Whether `inner` is `outer` or below it, ignoring case like every other guard here.
fn is_inside(inner: &Path, outer: &Path) -> bool {
    segments(inner).starts_with(&segments(outer))
}

/// Like [`guardrail_location`], and also the real targets of links the caller resolved with
/// [`protected_link_targets`]. A target that holds the workspace is left out (the agent could not
/// work at all); everything else under a target is guarded. The path is compared as written and
/// as resolved (another link to the same place, or a spelling of different case, is the same
/// file); either one inside a target is enough.
pub fn guardrail_location_with_links(
    path: &Path,
    links: &[PathBuf],
    workspace: &Path,
) -> Option<&'static str> {
    if let Some(why) = guardrail_location(path) {
        return Some(why);
    }
    if links.is_empty() {
        return None;
    }
    let real_path = resolved(path);
    let real_workspace = resolved(workspace);
    links
        .iter()
        .filter(|link| !is_inside(workspace, link) && !is_inside(&real_workspace, link))
        .any(|link| is_inside(path, link) || is_inside(&real_path, link))
        .then_some("Claude Code or Codex configuration (reached through a link)")
}

#[cfg(all(test, unix))]
mod link_guard_tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn a_link_target_is_guarded_whatever_the_case_or_the_way_it_is_reached() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().canonicalize().unwrap();
        let repo = base.join("dotfiles");
        let work = base.join("project");
        fs::create_dir_all(repo.join("claude")).unwrap();
        fs::create_dir_all(&work).unwrap();
        fs::write(repo.join("claude/settings.json"), "x").unwrap();
        fs::write(repo.join("README.md"), "x").unwrap();
        let links = vec![repo.join("claude")];
        let guarded = |path: &Path| guardrail_location_with_links(path, &links, &work).is_some();
        assert!(guarded(&repo.join("claude/settings.json")));
        // a case-insensitive file system (APFS) reaches the same file by another spelling
        let shouted = PathBuf::from(repo.to_string_lossy().to_uppercase());
        assert!(guarded(&shouted.join("claude/settings.json")));
        // another link to the directory, and a file that does not exist yet below it
        symlink(&repo, base.join("alias")).unwrap();
        assert!(guarded(&base.join("alias/claude/new-agent.md")));
        assert!(!guarded(&base.join("alias/README.md")));
        assert!(!guarded(&work.join("notes.md")));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mountable_places_are_real_and_listed_once() {
        use Access::*;
        // the links of some other computer
        let real = |p: &Path| match p.to_str().unwrap() {
            "/bin/op" => PathBuf::from("/usr/bin/op"),
            "/home/u/.ssh" | "/home/u/.aws" => PathBuf::from("/home/u/dot/keys"),
            "/home/u/.netrc" => PathBuf::from("/home/u/dot/keys/netrc"),
            _ => p.to_path_buf(),
        };
        let places = [
            ("/usr/bin/op", Deny),
            ("/bin/op", Deny),
            ("/home/u/dot/keys", Read),
            ("/home/u/.ssh", Deny),
            ("/home/u/.aws", Deny),
            ("/home/u/.netrc", Deny),
            ("/home/u/dot/other", Read),
            ("/closed", Deny),
            ("/closed/open", Write),
            ("/closed/open/closed", Deny),
        ];
        let got = mountable_places(places.map(|(p, a)| (p.into(), a)).to_vec(), real);
        let want = [
            ("/usr/bin/op", Deny),
            ("/home/u/dot/keys", Deny),
            ("/home/u/dot/other", Read),
            ("/closed", Deny),
            ("/closed/open", Write),
            ("/closed/open/closed", Deny),
        ];
        assert_eq!(got, want.map(|(p, a)| (PathBuf::from(p), a)));
    }

    #[test]
    fn mountable_places_close_what_lies_in_an_opened_folder_and_nothing_twice() {
        use Access::*;
        let real = |p: &Path| match p.to_str().unwrap() {
            "/data/link" => PathBuf::from("/elsewhere"),
            _ => p.to_path_buf(),
        };
        let mountable = |places: &[(&str, Access)]| {
            let places = places.iter().map(|(p, a)| (PathBuf::from(p), *a));
            let out = mountable_places(places.collect(), real);
            let shown = |(p, a): (PathBuf, Access)| (p.display().to_string(), a);
            out.into_iter().map(shown).collect::<Vec<_>>()
        };
        let list = |places: &[(&str, Access)]| -> Vec<(String, Access)> {
            places.iter().map(|(p, a)| (p.to_string(), *a)).collect()
        };
        // closed places inside each other: the outer one is enough
        assert_eq!(
            mountable(&[("/data/a/b", Deny), ("/data", Deny), ("/data/a", Deny)]),
            list(&[("/data", Deny)])
        );
        // a link in a closed folder that leads out of it
        assert_eq!(
            mountable(&[("/data", Deny), ("/data/link", Deny)]),
            list(&[("/data", Deny), ("/elsewhere", Deny)])
        );
        // an opened folder with closed places in it, also when it lies in a closed one itself
        let opened = [
            ("/data", Deny),
            ("/data/kept", Write),
            ("/data/kept/s", Deny),
        ];
        assert_eq!(mountable(&opened), list(&opened));
        let home = [("/home", Write), ("/home/data", Deny), ("/home/lib", Write)];
        assert_eq!(mountable(&home), list(&home));
        // opened and closed at once: it stays closed
        assert_eq!(
            mountable(&[("/data", Write), ("/data", Deny)]),
            list(&[("/data", Deny)])
        );
    }
}
