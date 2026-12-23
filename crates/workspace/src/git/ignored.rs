//! What removing a worktree would take with it and `git status` does not say: ignored files that
//! are not build output, and changes to files that git was told not to look at. `git worktree
//! remove` deletes both without a word. Anything that cannot be told is an error, so that the
//! worktree stays.

use super::{Git, QUICK};
use crate::{Result, WorkspaceError};
use std::collections::HashMap;
use std::path::Path;

/// Names of ignored folders and files that a build makes again, and Switchyard's own folder.
const BUILD_NAMES: [&str; 22] = [
    "target",
    "node_modules",
    "build",
    "dist",
    "out",
    ".build",
    ".next",
    ".nuxt",
    ".turbo",
    ".gradle",
    ".venv",
    "venv",
    "__pycache__",
    ".pytest_cache",
    ".mypy_cache",
    ".ruff_cache",
    ".tox",
    "DerivedData",
    ".terraform",
    "coverage",
    ".DS_Store",
    ".switchyard",
];
/// How many names are said.
pub const NAMES: usize = 20;

fn is_build_name(name: &str, extra: &[String]) -> bool {
    BUILD_NAMES.contains(&name)
        || name.ends_with(".pyc")
        || name.ends_with(".o")
        || extra.iter().any(|e| e == name)
}

/// Files, counted, and what to call them: a folder that is ignored as a whole is one name.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Found {
    pub files: u32,
    pub names: Vec<String>,
}

impl Found {
    fn add(&mut self, name: &str, files: usize) {
        self.files += files as u32;
        if self.names.len() < NAMES {
            self.names.push(name.to_string());
        }
    }

    /// "2 files git ignores: .env, local.sqlite"
    pub(crate) fn said(&self, what: &str) -> String {
        let files = if self.files == 1 { "file" } else { "files" };
        format!("{} {files} {what}: {}", self.files, self.names.join(", "))
    }
}

/// Whether git ignores the folders that are asked about, asked once for each.
struct Ignored<'a> {
    git: &'a Git,
    top: &'a Path,
    asked: HashMap<String, bool>,
}

impl Ignored<'_> {
    fn says(&self, path: &str) -> Result<bool> {
        // `./` so that no name is read as pathspec magic.
        let path = format!("./{path}");
        let args = ["check-ignore", "--quiet", "--", &path];
        Ok(self.git.output(self.top, &args, &[1], QUICK)?.code == 0)
    }

    /// Ignored itself, or a cache that ignores itself with a `.gitignore` of `*` inside.
    fn folder_or_file(&mut self, path: &str) -> Result<bool> {
        if let Some(known) = self.asked.get(path) {
            return Ok(*known);
        }
        let mut ignored = self.says(path)?;
        if !ignored {
            let own = format!("{path}/.gitignore");
            ignored = std::fs::read_to_string(self.top.join(&own))
                .is_ok_and(|text| text.lines().any(|l| l.trim() == "*"))
                && self.says(&own)?;
        }
        self.asked.insert(path.to_string(), ignored);
        Ok(ignored)
    }

    /// Build output: something on its path has a build name and is itself ignored. A folder
    /// that merely holds ignored files does not make them build output by its name.
    fn build_output(&mut self, path: &str, extra: &[String]) -> Result<bool> {
        let path = path.trim_end_matches('/');
        let mut end = 0;
        for name in path.split('/') {
            end += name.len();
            if is_build_name(name, extra) && self.folder_or_file(&path[..end])? {
                return Ok(true);
            }
            end += 1;
        }
        Ok(false)
    }
}

impl Git {
    /// The NUL-separated answer of a listing, whole or not at all.
    pub(crate) fn listing(&self, dir: &Path, args: &[&str]) -> Result<Vec<String>> {
        let out = self.output(dir, args, &[], QUICK)?;
        if out.over_cap {
            return Err(WorkspaceError::Command {
                program: "git".into(),
                message: "its answer is too long".into(),
            });
        }
        Ok(out
            .stdout
            .split(|b| *b == 0)
            .filter(|p| !p.is_empty())
            .map(|p| String::from_utf8_lossy(p).into_owned())
            .collect())
    }

    /// Ignored files of the worktree `top` that are not build output.
    pub fn ignored_work(&self, top: &Path, extra: &[String]) -> Result<Found> {
        let others = [
            "ls-files",
            "--others",
            "--ignored",
            "--exclude-standard",
            "-z",
        ];
        let mut folded = others.to_vec();
        folded.extend(["--directory", "--no-empty-directory"]);
        let mut ignored = Ignored {
            git: self,
            top,
            asked: HashMap::new(),
        };
        let mut found = Found::default();
        for entry in self.listing(top, &folded)? {
            if ignored.build_output(&entry, extra)? {
                continue;
            }
            if !entry.ends_with('/') {
                found.add(&entry, 1);
                continue;
            }
            let only = format!(":(literal){entry}");
            let mut args = others.to_vec();
            args.extend(["--", &only]);
            let mut files = 0;
            for file in self.listing(top, &args)? {
                files += usize::from(!ignored.build_output(&file, extra)?);
            }
            if files > 0 {
                found.add(&entry, files);
            }
        }
        Ok(found)
    }

    /// Deletes the ignored folders and files of `top` that are build output. Links are
    /// removed, never followed.
    pub(crate) fn delete_build_output(&self, top: &Path, extra: &[String]) -> Result<()> {
        let args = [
            "ls-files",
            "--others",
            "--ignored",
            "--exclude-standard",
            "--directory",
            "-z",
        ];
        let mut ignored = Ignored {
            git: self,
            top,
            asked: HashMap::new(),
        };
        for entry in self.listing(top, &args)? {
            if !ignored.build_output(&entry, extra)? {
                continue;
            }
            // Without the slash, which would follow a link.
            let path = top.join(entry.trim_end_matches('/'));
            let removed = match std::fs::symlink_metadata(&path) {
                Ok(meta) if meta.is_dir() => std::fs::remove_dir_all(&path),
                Ok(_) => std::fs::remove_file(&path),
                Err(e) => Err(e),
            };
            match removed {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
                _ => {}
            }
        }
        Ok(())
    }

    /// Changes to files that are marked "assume unchanged" or "skip worktree", which `git
    /// status` and `git worktree remove` pass over.
    pub fn hidden_changes(&self, top: &Path) -> Result<Found> {
        let mut found = Found::default();
        for entry in self.listing(top, &["ls-files", "-v", "-z"])? {
            let Some((mark, file)) = entry.split_once(' ') else {
                continue;
            };
            let hidden = mark == "S" || mark.chars().all(|c| c.is_ascii_lowercase());
            if !hidden {
                continue;
            }
            let meta = match std::fs::symlink_metadata(top.join(file)) {
                Ok(meta) => meta,
                // Not checked out, as in a sparse checkout: there is nothing to lose.
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(e) => return Err(e.into()),
            };
            let only = format!(":(literal){file}");
            let staged = self.listing(top, &["ls-files", "-s", "-z", "--", &only])?;
            let committed = staged.first().and_then(|l| l.split(' ').nth(1));
            let here = if meta.is_symlink() {
                let target = std::fs::read_link(top.join(file))?;
                let blob = committed.map(|sha| self.run(top, &["cat-file", "blob", sha]));
                match blob.transpose()? {
                    Some(text) if target.as_os_str() == text.as_str() => continue,
                    _ => None,
                }
            } else if meta.is_file() {
                let path = format!("--path={file}");
                let full = top.join(file).to_string_lossy().into_owned();
                Some(self.run(top, &["hash-object", &path, "--", &full])?)
            } else {
                None
            };
            if here.is_none() || here.as_deref() != committed {
                found.add(file, 1);
            }
        }
        Ok(found)
    }
}
