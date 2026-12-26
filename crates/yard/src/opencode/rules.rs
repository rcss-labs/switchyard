//! The rule files of the folder an agent works in.
//!
//! OpenCode is started without the folder's own configuration, and that switch leaves out its
//! rule files too. `yard` finds them as OpenCode would and names them in
//! `OPENCODE_CONFIG_CONTENT`, which adds to the owner's own `instructions`.

use serde::de::{Deserialize, Deserializer, MapAccess, Visitor};
use serde_json::value::RawValue;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use switchyard_proto::Launch;

pub const CONTENT_VARIABLE: &str = "OPENCODE_CONFIG_CONTENT";
/// With one of these true, OpenCode reads no `CLAUDE.md`.
const NO_CLAUDE_FILES: [&str; 2] = [
    "OPENCODE_DISABLE_CLAUDE_CODE",
    "OPENCODE_DISABLE_CLAUDE_CODE_PROMPT",
];
/// A larger rule file OpenCode passes over.
const LARGEST_RULE: u64 = 512 * 1024;
/// OpenCode replaces these, wherever they stand in the text of a configuration.
const REWRITTEN: [&str; 2] = ["{env:", "{file:"];

/// The files OpenCode would read by itself when it starts in `cwd`, nearest first: in each
/// folder `AGENTS.md`, else `CLAUDE.md` when `claude_files`. Up to the home folder below it,
/// else up to the root of the git repository, else `cwd` alone. `cwd` and `home` are whole paths
/// without links in them.
pub fn folder_rules(cwd: &Path, home: &Path, claude_files: bool) -> Vec<PathBuf> {
    let last = if !home.as_os_str().is_empty() && cwd.starts_with(home) {
        home
    } else {
        // A worktree has a `.git` file at its root, not a folder.
        cwd.ancestors()
            .find(|folder| folder.join(".git").exists())
            .unwrap_or(cwd)
    };
    let names: &[&str] = if claude_files {
        &["AGENTS.md", "CLAUDE.md"]
    } else {
        &["AGENTS.md"]
    };
    let readable = |path: &PathBuf| {
        std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.len() <= LARGEST_RULE)
    };
    let mut found = Vec::new();
    for folder in cwd.ancestors() {
        found.extend(names.iter().map(|name| folder.join(name)).find(readable));
        if folder == last {
            break;
        }
    }
    found
}

/// The path as the content can hold it.
fn nameable(path: &Path) -> Option<&str> {
    let path = path.to_str()?;
    (!REWRITTEN.iter().any(|text| path.contains(text))).then_some(path)
}

/// An object's members in the order they were written, each value as it was written: the order
/// of OpenCode's permissions means something.
struct Members(Vec<(String, Box<RawValue>)>);

impl<'de> Deserialize<'de> for Members {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Members, D::Error> {
        struct Read;
        impl<'de> Visitor<'de> for Read {
            type Value = Members;

            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("an object")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Members, A::Error> {
                let mut members = Vec::new();
                while let Some(member) = map.next_entry()? {
                    members.push(member);
                }
                Ok(Members(members))
            }
        }
        from.deserialize_map(Read)
    }
}

fn raw(text: String) -> Option<Box<RawValue>> {
    RawValue::from_string(text).ok()
}

/// `existing` (the owner's `OPENCODE_CONFIG_CONTENT`) with `rules` behind its `instructions`.
/// `None` when there is nothing to set: no rule can be named, or `existing` cannot be added to.
pub fn with_rules(existing: Option<&str>, rules: &[PathBuf]) -> Option<String> {
    let added: Vec<Box<RawValue>> = rules
        .iter()
        .filter_map(|path| nameable(path))
        .filter_map(|path| raw(serde_json::Value::from(path).to_string()))
        .collect();
    if added.is_empty() {
        return None;
    }
    let existing = existing.filter(|text| !text.trim().is_empty());
    let Members(mut members) = serde_json::from_str(existing.unwrap_or("{}")).ok()?;
    let at = match members.iter().rposition(|(name, _)| name == "instructions") {
        Some(at) => at,
        None => {
            members.push(("instructions".into(), raw("[]".into())?));
            members.len() - 1
        }
    };
    let mut list: Vec<Box<RawValue>> = serde_json::from_str(members[at].1.get()).ok()?;
    list.extend(added);
    members[at].1 = serde_json::value::to_raw_value(&list).ok()?;
    let members: Vec<String> = members
        .iter()
        .map(|(name, value)| {
            let name = serde_json::Value::from(name.as_str());
            format!("{name}:{}", value.get())
        })
        .collect();
    Some(format!("{{{}}}", members.join(",")))
}

/// What a variable is to a program started with this launch in this terminal.
fn seen_by_child(
    launch: &Launch,
    terminal_env: &[(String, String)],
    name: &str,
) -> Option<OsString> {
    let of_terminal = terminal_env.iter().find(|(k, _)| k == name);
    of_terminal
        .map(|(_, v)| v)
        .or_else(|| launch.env.get(name))
        .map(OsString::from)
        .or_else(|| std::env::var_os(name))
}

/// The content that hands the rule files of the launch's folder to the OpenCode started with it,
/// if it is to get one.
pub fn content_for(
    launch: &Launch,
    terminal_env: &[(String, String)],
    say: &dyn Fn(&str),
) -> Option<String> {
    let var = |name: &str| seen_by_child(launch, terminal_env, name);
    let claude_files = !NO_CLAUDE_FILES
        .iter()
        .any(|name| var(name).is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true")));
    let cwd = match launch.cwd.as_str() {
        "" => std::env::current_dir().ok()?,
        cwd => PathBuf::from(cwd),
    };
    // OpenCode walks the folders as they are, not the links to them.
    let real = |path: PathBuf| path.canonicalize().unwrap_or(path);
    let home = var("HOME").map(PathBuf::from).unwrap_or_default();
    let rules = folder_rules(&real(cwd), &real(home), claude_files);
    if !rules.iter().any(|path| nameable(path).is_some()) {
        return None;
    }
    let existing = var(CONTENT_VARIABLE);
    let made = match &existing {
        Some(text) => text
            .to_str()
            .and_then(|text| with_rules(Some(text), &rules)),
        None => with_rules(None, &rules),
    };
    if made.is_none() {
        say("OPENCODE_CONFIG_CONTENT could not be read as JSON: it stays as it is, and the folder's rule files are left out.");
    }
    made
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    /// `home/` and `outside/` of a temporary folder, without links.
    struct Tree {
        _dir: tempfile::TempDir,
        root: PathBuf,
    }

    impl Tree {
        fn new() -> Tree {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path().canonicalize().unwrap();
            std::fs::create_dir(root.join("home")).unwrap();
            Tree { _dir: dir, root }
        }

        fn file(&self, path: &str) -> PathBuf {
            let path = self.root.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, "rule").unwrap();
            path
        }

        fn dir(&self, path: &str) -> PathBuf {
            let path = self.root.join(path);
            std::fs::create_dir_all(&path).unwrap();
            path
        }

        fn rules(&self, cwd: &str, claude_files: bool) -> Vec<PathBuf> {
            folder_rules(&self.dir(cwd), &self.root.join("home"), claude_files)
        }
    }

    #[test]
    fn the_folders_own_file_is_found() {
        let t = Tree::new();
        let own = t.file("home/p/AGENTS.md");
        assert_eq!(t.rules("home/p", true), [own]);
    }

    #[test]
    fn a_parents_file_is_found() {
        let t = Tree::new();
        let parent = t.file("home/w/AGENTS.md");
        assert_eq!(t.rules("home/w/p", true), [parent]);
    }

    #[test]
    fn below_home_the_nearest_comes_first_up_to_and_with_home() {
        let t = Tree::new();
        t.file("AGENTS.md");
        let home = t.file("home/AGENTS.md");
        let parent = t.file("home/w/AGENTS.md");
        let own = t.file("home/w/p/AGENTS.md");
        t.file("home/w/p/below/AGENTS.md");
        // A repository does not end the way up below home.
        t.dir("home/w/p/.git");
        assert_eq!(t.rules("home/w/p", true), [own, parent, home.clone()]);
        assert_eq!(t.rules("home", true), [home]);
    }

    #[test]
    fn outside_home_it_ends_at_the_root_of_the_repository() {
        let t = Tree::new();
        t.file("outside/AGENTS.md");
        let root = t.file("outside/repo/AGENTS.md");
        let sub = t.file("outside/repo/sub/AGENTS.md");
        t.dir("outside/repo/.git");
        assert_eq!(t.rules("outside/repo/sub", true), [sub, root]);
    }

    #[test]
    fn a_worktrees_root_has_a_git_file() {
        let t = Tree::new();
        t.file("outside/AGENTS.md");
        let root = t.file("outside/tree/AGENTS.md");
        t.file("outside/tree/.git");
        assert_eq!(t.rules("outside/tree/sub", true), [root]);
    }

    #[test]
    fn outside_home_without_git_only_the_start_folder_is_read() {
        let t = Tree::new();
        t.file("outside/AGENTS.md");
        let own = t.file("outside/p/AGENTS.md");
        assert_eq!(t.rules("outside/p", true), std::slice::from_ref(&own));
        // An unknown home is not above every folder.
        let cwd = t.root.join("outside/p");
        assert_eq!(folder_rules(&cwd, Path::new(""), true), [own]);
    }

    #[test]
    fn claude_md_stands_in_only_for_a_missing_agents_md() {
        let t = Tree::new();
        let parent = t.file("home/w/CLAUDE.md");
        let own = t.file("home/w/p/AGENTS.md");
        t.file("home/w/p/CLAUDE.md");
        assert_eq!(t.rules("home/w/p", true), [own.clone(), parent]);
        assert_eq!(t.rules("home/w/p", false), [own]);
    }

    #[test]
    fn a_folder_of_that_name_or_a_file_too_large_to_be_read_is_passed_over() {
        let t = Tree::new();
        t.dir("home/p/AGENTS.md");
        let claude = t.file("home/p/CLAUDE.md");
        assert_eq!(t.rules("home/p", true), std::slice::from_ref(&claude));
        std::fs::remove_dir(t.root.join("home/p/AGENTS.md")).unwrap();
        std::fs::write(t.root.join("home/p/AGENTS.md"), vec![b'x'; 524_289]).unwrap();
        assert_eq!(t.rules("home/p", true), [claude]);
    }

    #[test]
    fn a_linked_file_is_named_where_it_is_found() {
        let t = Tree::new();
        let real = t.file("outside/rules.md");
        let link = t.dir("home/p").join("AGENTS.md");
        std::os::unix::fs::symlink(real, &link).unwrap();
        assert_eq!(t.rules("home/p", true), [link]);
    }

    fn made(existing: Option<&str>, rules: &[&str]) -> Option<String> {
        let rules: Vec<PathBuf> = rules.iter().map(PathBuf::from).collect();
        with_rules(existing, &rules)
    }

    fn value(text: Option<String>) -> Value {
        serde_json::from_str(&text.unwrap()).unwrap()
    }

    #[test]
    fn the_rules_are_named_in_their_order_with_any_characters() {
        let odd = "/w/a \"quoted\" [dir] {x} $HOME/AGENTS.md";
        for none in [None, Some(""), Some("  \n")] {
            let text = made(none, &[odd, "/w/AGENTS.md"]);
            assert_eq!(value(text), json!({"instructions": [odd, "/w/AGENTS.md"]}));
        }
    }

    #[test]
    fn the_owners_content_keeps_its_keys_and_its_instructions_come_first() {
        // The order of keys means something in OpenCode's permissions.
        let own = r#"{"permission":{"z":"ask","a":"deny"},"instructions":["/o/1.md","/o/2.md"],"model":"m"}"#;
        let text = made(Some(own), &["/w/AGENTS.md"]).unwrap();
        assert_eq!(
            text,
            r#"{"permission":{"z":"ask","a":"deny"},"instructions":["/o/1.md","/o/2.md","/w/AGENTS.md"],"model":"m"}"#
        );
        let without = value(made(Some(r#"{"model":"m"}"#), &["/w/AGENTS.md"]));
        assert_eq!(
            without,
            json!({"model": "m", "instructions": ["/w/AGENTS.md"]})
        );
    }

    #[test]
    fn content_that_cannot_be_added_to_stays() {
        for own in [
            "{\"model\":\"m\",}",
            "// mine\n{}",
            "[1]",
            "7",
            "{\"instructions\":\"/o.md\"}",
            "{",
        ] {
            assert_eq!(made(Some(own), &["/w/AGENTS.md"]), None, "{own}");
        }
    }

    #[test]
    fn a_path_that_opencode_would_rewrite_is_left_out() {
        let text = made(
            None,
            &[
                "/w/{env:HOME}/AGENTS.md",
                "/w/{file:x}/AGENTS.md",
                "/w/AGENTS.md",
            ],
        );
        assert_eq!(value(text), json!({"instructions": ["/w/AGENTS.md"]}));
        assert_eq!(made(None, &["/w/{env:HOME}/AGENTS.md"]), None);
    }

    #[test]
    fn no_rule_and_no_content_gives_no_variable() {
        assert_eq!(made(None, &[]), None);
        assert_eq!(made(Some(r#"{"model":"m"}"#), &[]), None);
    }
}
