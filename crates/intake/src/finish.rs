//! Finish-task actions: open a draft PR and build the tagged comment text.

use crate::error::IntakeError;
use std::path::{Path, PathBuf};
use std::process::Command;

pub const SIGNATURE: &str = "🤖 via Switchyard";

/// Runs a program with an argv. Implementations never go through a shell.
pub trait CommandRunner: Send + Sync {
    fn run(&self, cwd: &Path, program: &str, args: &[String]) -> Result<String, IntakeError>;
}

pub struct SystemCommandRunner;

impl CommandRunner for SystemCommandRunner {
    fn run(&self, cwd: &Path, program: &str, args: &[String]) -> Result<String, IntakeError> {
        let mut command = Command::new(program);
        command.args(args).current_dir(cwd);
        switchyard_proto::process::close_inherited_fds(&mut command);
        let output = command.output()?;
        if output.status.success() {
            Ok(String::from_utf8_lossy(&output.stdout).into_owned())
        } else {
            Err(IntakeError::Command {
                program: program.to_string(),
                message: String::from_utf8_lossy(&output.stderr).trim().to_string(),
            })
        }
    }
}

#[derive(Debug, Clone)]
pub struct DraftPr {
    /// Directory of the worktree the branch lives in.
    pub worktree: PathBuf,
    pub title: String,
    pub body: String,
    pub base_branch: String,
    pub head_branch: String,
}

/// Opens a draft PR with `gh pr create --draft` and returns its URL. All text
/// is passed as separate argv entries; `--flag=value` form keeps a value that
/// starts with `-` from being read as a flag.
pub fn draft_pr(runner: &dyn CommandRunner, pr: &DraftPr) -> Result<String, IntakeError> {
    draft_pr_with(runner, pr, None)
}

/// Like [`draft_pr`] for a repository named explicitly (`owner/name`), so `gh` does not have to
/// read it from a git directory that may be untrusted.
pub fn draft_pr_in_repo(
    runner: &dyn CommandRunner,
    pr: &DraftPr,
    repo: &str,
) -> Result<String, IntakeError> {
    draft_pr_with(runner, pr, Some(repo))
}

fn draft_pr_with(
    runner: &dyn CommandRunner,
    pr: &DraftPr,
    repo: Option<&str>,
) -> Result<String, IntakeError> {
    if pr.head_branch.is_empty() || pr.base_branch.is_empty() {
        return Err(IntakeError::Invalid(
            "branch names must not be empty".into(),
        ));
    }
    let args = vec![
        "pr".to_string(),
        "create".to_string(),
        "--draft".to_string(),
        format!("--title={}", pr.title),
        format!("--body={}", pr.body),
        format!("--base={}", pr.base_branch),
        format!("--head={}", pr.head_branch),
    ];
    let mut args = args;
    if let Some(repo) = repo {
        args.push(format!("--repo={repo}"));
    }
    let stdout = runner.run(&pr.worktree, "gh", &args)?;
    stdout
        .lines()
        .map(str::trim)
        .rev()
        .find(|line| line.starts_with("https://"))
        .map(str::to_string)
        .ok_or_else(|| IntakeError::Command {
            program: "gh".into(),
            message: "no PR URL in output".into(),
        })
}

/// Builds the comment text posted back to the source: summary, optional PR
/// link, then the signature as the last line.
pub fn tagged_comment(summary: &str, pr_url: Option<&str>) -> String {
    let mut text = summary.trim().to_string();
    // Don't stack signatures if the summary already carries one.
    if let Some(stripped) = text.strip_suffix(SIGNATURE) {
        text = stripped.trim_end().to_string();
    }
    if let Some(url) = pr_url {
        if !text.is_empty() {
            text.push_str("\n\n");
        }
        text.push_str(&format!("Draft PR: {url}"));
    }
    if !text.is_empty() {
        text.push_str("\n\n");
    }
    text.push_str(SIGNATURE);
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    struct Recorder {
        calls: Mutex<Vec<(String, Vec<String>)>>,
        stdout: String,
    }

    impl CommandRunner for Recorder {
        fn run(&self, _cwd: &Path, program: &str, args: &[String]) -> Result<String, IntakeError> {
            self.calls
                .lock()
                .unwrap()
                .push((program.to_string(), args.to_vec()));
            Ok(self.stdout.clone())
        }
    }

    fn pr(title: &str) -> DraftPr {
        DraftPr {
            worktree: PathBuf::from("/tmp/wt"),
            title: title.into(),
            body: "body; $(rm -rf ~)".into(),
            base_branch: "main".into(),
            head_branch: "DO-1-fix".into(),
        }
    }

    #[test]
    fn draft_pr_passes_text_as_argv_and_returns_url() {
        let runner = Recorder {
            calls: Mutex::new(vec![]),
            stdout: "Creating draft pull request...\nhttps://github.com/o/r/pull/9\n".into(),
        };
        let url = draft_pr(&runner, &pr("--web; evil")).unwrap();
        assert_eq!(url, "https://github.com/o/r/pull/9");
        let calls = runner.calls.lock().unwrap();
        assert_eq!(calls[0].0, "gh");
        assert!(calls[0].1.contains(&"--draft".to_string()));
        assert!(calls[0].1.contains(&"--title=--web; evil".to_string()));
        assert!(calls[0].1.contains(&"--body=body; $(rm -rf ~)".to_string()));
    }

    #[test]
    fn draft_pr_without_url_in_output_is_an_error() {
        let runner = Recorder {
            calls: Mutex::new(vec![]),
            stdout: "nothing\n".into(),
        };
        assert!(draft_pr(&runner, &pr("t")).is_err());
    }

    #[test]
    fn tagged_comment_ends_with_signature_once() {
        let text = tagged_comment("Fixed it.", Some("https://github.com/o/r/pull/9"));
        assert_eq!(
            text,
            "Fixed it.\n\nDraft PR: https://github.com/o/r/pull/9\n\n🤖 via Switchyard"
        );
        let again = tagged_comment(&text, None);
        assert_eq!(again.matches(SIGNATURE).count(), 1);
        assert!(again.ends_with(SIGNATURE));
    }

    #[test]
    fn tagged_comment_with_empty_summary_is_just_the_signature() {
        assert_eq!(tagged_comment("  ", None), SIGNATURE);
    }
}
