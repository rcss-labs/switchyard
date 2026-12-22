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
