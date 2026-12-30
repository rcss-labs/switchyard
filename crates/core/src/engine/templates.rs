//! Ways to start an agent that are used again and again.

use super::*;
use std::path::Path;
use switchyard_proto::{Template, WorkspaceKind, WorkspaceRequest, LOCAL_HOST};

const MOST: usize = 200;
const NO_COLOR: &str = "grey";

/// The templates in the owner's order, in a file of their own as the project colours are. Once
/// the file is there, a template that was deleted or changed stays so. They are held as they
/// stand in the file, so that what only a later version reads is written back.
pub(super) struct Templates {
    file: PathBuf,
    list: Mutex<Vec<Value>>,
    /// The file is there and could not be read at all: nothing may be written over it.
    unread: bool,
}

/// The fields this version writes.
const FIELDS: [&str; 11] = [
    "id",
    "name",
    "color",
    "agent",
    "host",
    "workspace",
    "repo_path",
    "base_branch",
    "branch_pattern",
    "first_prompt",
    "remote_control",
];

/// A name beside `file` that nothing has yet.
pub(super) fn aside(file: &Path) -> PathBuf {
    let mut bad = file.with_extension("json.bad");
    let mut n = 2;
    while bad.exists() {
        bad = file.with_extension(format!("json.bad.{n}"));
        n += 1;
    }
    bad
}

/// Written whole or not at all, for the owner only: a first message may say anything.
pub(super) fn write(file: &Path, list: &[Value]) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let new = file.with_extension("json.new");
    let _ = std::fs::remove_file(&new);
    let mut written = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&new)?;
    written.write_all(&serde_json::to_vec(list)?)?;
    // Before it takes the old one's place: a power loss must not leave an empty file there.
    written.sync_all()?;
    std::fs::rename(&new, file)
}

fn id_of(entry: &Value) -> &str {
    entry["id"].as_str().unwrap_or("")
}

impl Templates {
    pub(super) fn load(data_dir: &Path) -> Self {
        let file = data_dir.join("templates.json");
        let mut unread = false;
        let list = match std::fs::read(&file) {
            Ok(text) => serde_json::from_slice(&text).unwrap_or_else(|e| {
                // Kept aside, and an empty list in its place: without a file the first ones
                // would come back.
                tracing::warn!("templates.json cannot be read: {e}");
                let moved = std::fs::rename(&file, aside(&file));
                unread = moved.and_then(|()| write(&file, &[])).is_err();
                Vec::new()
            }),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => first_five()
                .iter()
                .filter_map(|t| serde_json::to_value(t).ok())
                .collect(),
            Err(e) => {
                tracing::warn!("templates.json cannot be read: {e}");
                unread = true;
                Vec::new()
            }
        };
        Self {
            file,
            list: Mutex::new(list),
            unread,
        }
    }

    /// Those that this version can read.
    fn list(&self) -> Vec<Template> {
        let list = self.list.lock().unwrap();
        let read = |entry: &Value| serde_json::from_value(entry.clone()).ok();
        list.iter().filter_map(read).collect()
    }

    /// Changes the list and writes it; nothing is changed when it cannot be written.
    fn change<T>(
        &self,
        change: impl FnOnce(&mut Vec<Value>) -> Result<T, RpcError>,
    ) -> Result<T, RpcError> {
        if self.unread {
            return Err(internal(
                "templates.json cannot be read, so it is not changed",
            ));
        }
        let mut list = self.list.lock().unwrap();
        let mut next = list.clone();
        let answer = change(&mut next)?;
        write(&self.file, &next).map_err(internal)?;
        *list = next;
        Ok(answer)
    }
}

fn first_five() -> Vec<Template> {
    let template = |id: &str, name: &str, color: &str, first_prompt: &str| Template {
        id: id.into(),
        name: name.into(),
        color: color.into(),
        agent: None,
        host: None,
        workspace: WorkspaceKind::Worktree,
        repo_path: None,
        base_branch: None,
        branch_pattern: None,
        first_prompt: first_prompt.into(),
        remote_control: None,
    };
    vec![
        template(
            "review-pull-request",
            "Review a pull request",
            "blue",
            "Review the pull request {pull request}. Read the changed code and what it touches, \
             run the tests, and report the problems you find, the worst first, with the file and \
             line of each. Do not push or comment anywhere.",
        ),
        template(
            "find-bug",
            "Find a bug",
            "pink",
            "Find the cause of this bug: {bug}\n\nFirst write a test that fails because of it, \
             then fix it, and show that the test passes.",
        ),
        template(
            "upgrade-dependencies",
            "Upgrade dependencies",
            "yellow",
            "Upgrade the dependencies of this repository. Read the release notes of the major \
             versions, adapt the code, run the tests, and list what you upgraded and what you \
             left, with the reason.",
        ),
        template(
            "explain-repository",
            "Explain this repository",
            "purple",
            "Explain this repository to somebody new: what it does, how it is laid out, how to \
             build and test it, and where to start reading. Do not change anything.",
        ),
        template(
            "write-tests",
            "Write tests",
            "green",
            "Write tests for {what to test}. Test what can be observed from outside, look at the \
             existing tests first, and run them all.",
        ),
    ]
}

/// The first message of a session was filled already, so its braces, which may come from a
/// ticket, are meant as they are. A space of no width after `{` keeps them from being blanks.
fn without_blanks(text: &str) -> String {
    // The Mac counts combining marks as part of a name, and the standard library cannot tell them: every other
    // character outside ASCII counts, which at worst puts the space where no blank was.
    let word = |c: char| {
        c.is_alphanumeric() || matches!(c, ' ' | '-' | '_') || (!c.is_ascii() && !c.is_whitespace())
    };
    let mut out = String::new();
    let mut parts = text.split('{');
    out.push_str(parts.next().unwrap_or(""));
    for part in parts {
        out.push('{');
        let rest = part.trim_start_matches(word);
        if rest.len() < part.len() && rest.starts_with('}') {
            out.push('\u{200B}');
        }
        out.push_str(part);
    }
    out
}

impl Engine {
    pub(super) fn templates_list(&self) -> ApiResult {
        to_value(&self.templates.list())
    }

    pub(super) fn templates_save(&self, mut template: Template) -> ApiResult {
        if template.color.is_empty() {
            template.color = NO_COLOR.into();
        }
        if template.id.is_empty() {
            template.id = uuid::Uuid::new_v4().to_string();
        }
        let mut entry = serde_json::to_value(&template).map_err(internal)?;
        self.templates.change(|list| {
            match list.iter().position(|t| id_of(t) == template.id) {
                Some(known) => {
                    for (field, value) in list[known].as_object().into_iter().flatten() {
                        if !FIELDS.contains(&field.as_str()) {
                            entry[field] = value.clone();
                        }
                    }
                    list[known] = entry;
                }
                None if list.len() >= MOST => {
                    return Err(invalid(format!("there are {MOST} templates already")))
                }
                None => list.push(entry),
            }
            Ok(())
        })?;
        self.bus.publish(&Event::TemplatesChanged {});
        to_value(&template)
    }

    pub(super) fn templates_delete(&self, id: &str) -> ApiResult {
        self.templates.change(|list| {
            list.retain(|t| id_of(t) != id);
            Ok(())
        })?;
        self.bus.publish(&Event::TemplatesChanged {});
        Ok(json!({}))
    }

    /// The named templates come first, in that order; the others keep theirs after them.
    pub(super) fn templates_sort(&self, ids: &[String]) -> ApiResult {
        self.templates.change(|list| {
            list.sort_by_key(|t| {
                let place = ids.iter().position(|id| id == id_of(t));
                place.unwrap_or(ids.len())
            });
            Ok(())
        })?;
        self.bus.publish(&Event::TemplatesChanged {});
        self.templates_list()
    }

    /// A template of how a session was started; the owner looks at it before it is saved.
    pub(super) fn templates_from_session(&self, id: &str) -> ApiResult {
        let session = self.session(id)?;
        let request = self.load_request(id);
        let (repo_path, base_branch) = match request.as_ref().map(|r| &r.workspace) {
            Some(WorkspaceRequest::Worktree {
                repo_path,
                base_branch,
                ..
            }) => (Some(repo_path.clone()), base_branch.clone()),
            Some(WorkspaceRequest::Folder { path }) => (Some(path.clone()), None),
            Some(WorkspaceRequest::Scratch) => (None, None),
            None => (session.repo_path.clone(), session.base_branch.clone()),
        };
        to_value(&Template {
            id: String::new(),
            name: session.name.chars().take(100).collect(),
            color: NO_COLOR.into(),
            agent: Some(session.agent),
            host: (session.host != LOCAL_HOST).then(|| session.host.clone()),
            workspace: session.workspace_kind,
            repo_path,
            base_branch,
            branch_pattern: None,
            first_prompt: request
                .as_ref()
                .and_then(|r| r.first_prompt.as_deref())
                .map(without_blanks)
                .unwrap_or_default(),
            remote_control: request.and_then(|r| r.remote_control),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::without_blanks;

    /// The Mac takes a letter followed by a combining mark as part of a blank's name too.
    #[test]
    fn a_decomposed_letter_is_part_of_a_blank() {
        assert_eq!(
            without_blanks("a {cafe\u{301}} b"),
            "a {\u{200b}cafe\u{301}} b"
        );
        assert_eq!(without_blanks("{\"a\": 1} {x.y} {}"), "{\"a\": 1} {x.y} {}");
    }
}
