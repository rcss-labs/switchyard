//! Ways to start an agent that are used again and again.

use super::*;
use std::path::Path;
use switchyard_proto::{Template, WorkspaceKind, WorkspaceRequest, LOCAL_HOST};

const MOST: usize = 200;
const NO_COLOR: &str = "grey";

/// The templates in the owner's order, in a file of their own as the project colours are. Once
/// the file is there, a template that was deleted or changed stays so.
pub(super) struct Templates {
    file: PathBuf,
    list: Mutex<Vec<Template>>,
}

impl Templates {
    pub(super) fn load(data_dir: &Path) -> Self {
        let file = data_dir.join("templates.json");
        let list = match std::fs::read(&file) {
            Ok(text) => serde_json::from_slice(&text).unwrap_or_else(|e| {
                // Kept aside, so that the next save does not write over it.
                tracing::warn!("templates.json cannot be read: {e}");
                let _ = std::fs::rename(&file, file.with_extension("json.bad"));
                Vec::new()
            }),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => first_five(),
            Err(e) => {
                tracing::warn!("templates.json cannot be read: {e}");
                Vec::new()
            }
        };
        Self {
            file,
            list: Mutex::new(list),
        }
    }

    fn list(&self) -> Vec<Template> {
        self.list.lock().unwrap().clone()
    }

    /// Changes the list and writes it; nothing is changed when it cannot be written.
    fn change<T>(
        &self,
        change: impl FnOnce(&mut Vec<Template>) -> Result<T, RpcError>,
    ) -> Result<T, RpcError> {
        let mut list = self.list.lock().unwrap();
        let mut next = list.clone();
        let answer = change(&mut next)?;
        let new = self.file.with_extension("json.new");
        std::fs::write(&new, serde_json::to_vec(&next).map_err(internal)?).map_err(internal)?;
        std::fs::rename(&new, &self.file).map_err(internal)?;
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
        self.templates.change(|list| {
            match list.iter().position(|t| t.id == template.id) {
                Some(known) => list[known] = template.clone(),
                None if list.len() >= MOST => {
                    return Err(invalid(format!("there are {MOST} templates already")))
                }
                None => list.push(template.clone()),
            }
            Ok(())
        })?;
        self.bus.publish(&Event::TemplatesChanged {});
        to_value(&template)
    }

    pub(super) fn templates_delete(&self, id: &str) -> ApiResult {
        self.templates.change(|list| {
            list.retain(|t| t.id != id);
            Ok(())
        })?;
        self.bus.publish(&Event::TemplatesChanged {});
        Ok(json!({}))
    }

    /// The named templates come first, in that order; the others keep theirs after them.
    pub(super) fn templates_sort(&self, ids: &[String]) -> ApiResult {
        self.templates.change(|list| {
            list.sort_by_key(|t| ids.iter().position(|id| *id == t.id).unwrap_or(ids.len()));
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
                .and_then(|r| r.first_prompt.clone())
                .unwrap_or_default(),
            remote_control: request.and_then(|r| r.remote_control),
        })
    }
}
