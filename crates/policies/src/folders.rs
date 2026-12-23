//! Folders the owner opens for a session. An opened folder is the agent's without limits, so what
//! matters here is that the owner knows which folder it is: names are shown with nothing hidden in
//! them, a stored folder is only ever the place that was approved, and a special place is named.

use std::path::{Path, PathBuf};

use crate::paths::{self, secret_location};

/// The one exception to "an opened folder is fully open": Switchyard's own data and sockets. An
/// agent that could write there would approve further folders by itself. The hook, the generated
/// sandboxes and Core's own check all ask this, with the list of `Engine::own_places` in Core; with
/// an empty list the exception is gone.
pub fn is_own_place(path: &Path, own: &[PathBuf]) -> bool {
    !own.is_empty() && {
        let spelled = spellings(path);
        own.iter()
            .flat_map(|place| spellings(place))
            .any(|place| spelled.iter().any(|p| inside(p, &place)))
    }
}

/// The owner opened `/`: no path is closed to the session, its own workspace and Switchyard's own
/// places included.
pub fn is_whole_computer(opened: &[PathBuf]) -> bool {
    opened.iter().any(|folder| folder == Path::new("/"))
}

/// `stored` is a folder as it was approved, `real` where it leads now (`canonicalize`). True when
/// that is still the same place: the same text, or another spelling of it on a disk that ignores
/// letter case, but never through a link.
pub fn leads_to(stored: &Path, real: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    let id = |p: &Path| std::fs::metadata(p).ok().map(|m| (m.dev(), m.ino()));
    stored == real
        || (paths::resolve(stored) == stored && id(stored).is_some_and(|i| id(real) == Some(i)))
}

/// The text with every character written out that shows nothing or changes the order in which the
/// others are shown, so a name cannot pass for another one.
pub fn visible(text: &str) -> String {
    text.chars()
        .map(|c| {
            if hides(c) {
                format!("\\u{{{:x}}}", c as u32)
            } else {
                c.to_string()
            }
        })
        .collect()
}

pub(crate) fn hides(c: char) -> bool {
    c.is_control()
        || matches!(c as u32,
            0xA0 | 0xAD | 0x34F | 0x61C | 0x115F | 0x1160 | 0x17B4 | 0x17B5 | 0x180B..=0x180F
            | 0x2000..=0x200F | 0x2028..=0x202F | 0x205F..=0x206F | 0x2800 | 0x3164
            | 0xFE00..=0xFE0F | 0xFEFF | 0xFFA0 | 0xFFF9..=0xFFFB | 0xE0000..=0xE0FFF)
}

fn lower_segments(path: &Path) -> Vec<String> {
    path.components()
        .filter_map(|c| match c {
            std::path::Component::Normal(s) => Some(s.to_string_lossy().to_lowercase()),
            _ => None,
        })
        .collect()
}

/// `inner` is `outer` or below it, ignoring letter case.
fn inside(inner: &Path, outer: &Path) -> bool {
    lower_segments(inner).starts_with(&lower_segments(outer))
}

/// The spellings of a path worth comparing: as written, and with links followed.
fn spellings(path: &Path) -> Vec<PathBuf> {
    let real = paths::resolve(path);
    let mut out = vec![real.clone()];
    for other in [
        path.to_path_buf(),
        paths::on_disk(path),
        paths::on_disk(&real),
    ] {
        if !out.contains(&other) {
            out.push(other);
        }
    }
    out
}

const SYSTEM_FOLDERS: &[&str] = &[
    "/etc",
    "/usr",
    "/bin",
    "/sbin",
    "/lib",
    "/lib32",
    "/lib64",
    "/boot",
    "/dev",
    "/proc",
    "/sys",
    "/run",
    "/root",
    "/opt",
    "/var/db",
    "/System",
    "/Library",
    "/Applications",
    "/nix",
    "/snap",
    "/home/linuxbrew",
];

/// What a special folder is, in one sentence for the approval: logins, files that run by
/// themselves, programs, the home folder. `path_dirs` is the owner's search path. Information
/// only; `None` for an ordinary folder.
pub fn about_folder(folder: &Path, home: &Path, path_dirs: &[PathBuf]) -> Option<String> {
    let folder = spellings(folder);
    // the folder is the place, lies in it, or holds it
    let is_in = |place: &Path| {
        let places = spellings(place);
        folder.iter().any(|f| places.iter().any(|p| inside(f, p)))
    };
    let holds = |place: &Path| {
        let places = spellings(place);
        folder.iter().any(|f| places.iter().any(|p| inside(p, f)))
    };
    let related = |place: &Path| is_in(place) || holds(place);
    let say = |text: &str| Some(text.to_string());

    if folder.iter().any(|f| f.components().count() <= 1) {
        return say("This is the whole computer: every file you can change, your logins and what starts by itself included.");
    }
    if holds(home) {
        return say("This folder is or holds your whole home folder, with your logins and the files that run when you open a terminal or log in.");
    }
    if [".claude", ".codex", ".agents"]
        .iter()
        .any(|t| is_in(&home.join(t)))
    {
        return say("This folder steers Claude Code or Codex: what is written there can change every agent and run outside the sandbox.");
    }
    let secrets = crate::agents::HOME_SECRET_PATHS.iter();
    if folder.iter().any(|f| secret_location(f).is_some())
        || secrets.map(|(p, _)| home.join(p)).any(|p| related(&p))
        || related(Path::new("/Library/Keychains"))
    {
        return say("This folder holds logins or keys.");
    }
    if related(&home.join("Library/LaunchAgents")) || related(&home.join(".config/autostart")) {
        return say("Programs named in this folder start by themselves when you log in.");
    }
    if SYSTEM_FOLDERS.iter().any(|s| is_in(Path::new(s))) {
        return say(
            "This is a system folder: programs and settings for the whole computer are kept there.",
        );
    }
    if dotfile_link_targets(home).iter().any(|t| related(t)) {
        return say("Your terminal or other programs read their start files from this folder, so what is changed there runs by itself.");
    }
    let own = ["bin", ".local/bin", ".cargo/bin", "go/bin"].map(|d| home.join(d));
    if own.iter().any(|d| is_in(d))
        || path_dirs
            .iter()
            .filter(|d| d.is_absolute())
            .any(|d| related(d))
    {
        return say("This folder holds programs that your terminal finds by name, so what is changed there runs when you use them.");
    }
    let hidden = |f: &PathBuf| {
        spellings(home).iter().any(|h| {
            f.strip_prefix(h).is_ok_and(|below| {
                let first = below.components().next();
                first.is_some_and(|c| {
                    let name = c.as_os_str().to_string_lossy();
                    name.starts_with('.') || name == "Library"
                })
            })
        })
    };
    if folder.iter().any(hidden) {
        return say("Your programs keep their settings in this folder, and some of them run what is written there.");
    }
    None
}

/// Where the links among the home folder's dot files and in `~/.config` lead (one level): the
/// folders of a dotfiles repository. One that leads to the home folder or above says nothing.
fn dotfile_link_targets(home: &Path) -> Vec<PathBuf> {
    let links = |dir: PathBuf, hidden_only: bool| {
        std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter(move |e| !hidden_only || e.file_name().to_string_lossy().starts_with('.'))
            .filter(|e| e.file_type().is_ok_and(|t| t.is_symlink()))
            .filter_map(|e| std::fs::canonicalize(e.path()).ok())
    };
    links(home.to_path_buf(), true)
        .chain(links(home.join(".config"), false))
        .filter(|target| !inside(&paths::resolve(home), target))
        .collect()
}

/// The folders an approval for writing `path` could open, best first: the git repository that
/// contains it, then the nearest folder that exists. The second item of each pair says whether it
/// is a repository. The caller takes the first that is not one of Switchyard's own places. Empty
/// when nothing is known about the path.
pub fn folder_candidates(path: &Path) -> Vec<(PathBuf, bool)> {
    let real = paths::resolve(path);
    let mut existing = real.clone();
    while !existing.is_dir() {
        if !existing.pop() {
            return Vec::new();
        }
    }
    let mut out = Vec::new();
    let mut dir = existing.clone();
    loop {
        if std::fs::symlink_metadata(dir.join(".git")).is_ok() {
            out.push((dir.clone(), true));
            break;
        }
        if !dir.pop() {
            break;
        }
    }
    if !out.iter().any(|(d, _)| *d == existing) {
        out.push((existing, false));
    }
    out
}
