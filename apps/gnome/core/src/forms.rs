//! Validation and request building for the sheets and settings forms. Pure, so the rules are tested
//! without a display.

use crate::agent_kinds::{self, Kind};
use crate::api_types::Credential;
use switchyard_proto::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkspaceChoice {
    RepoWorktree,
    ExistingFolder,
    EmptyScratch,
}

impl From<WorkspaceKind> for WorkspaceChoice {
    fn from(kind: WorkspaceKind) -> Self {
        match kind {
            WorkspaceKind::Worktree => WorkspaceChoice::RepoWorktree,
            WorkspaceKind::Folder => WorkspaceChoice::ExistingFolder,
            WorkspaceKind::Scratch => WorkspaceChoice::EmptyScratch,
        }
    }
}

impl WorkspaceChoice {
    /// What is missing for this place, and nothing about the others: what was typed for them stays
    /// in the form without blocking it.
    pub fn missing(self, repo: &str, folder: &str) -> Option<&'static str> {
        match self {
            WorkspaceChoice::RepoWorktree if repo.trim().is_empty() => {
                Some("Choose a repository for the worktree.")
            }
            WorkspaceChoice::ExistingFolder if folder.trim().is_empty() => {
                Some("Choose the folder the agent should work in.")
            }
            _ => None,
        }
    }

    /// The `workspace` of the request: only the fields of this place are sent.
    pub fn request(
        self,
        repo: &str,
        branch: &str,
        base_branch: &str,
        folder: &str,
    ) -> WorkspaceRequest {
        let some = |s: &str| Some(s.trim().to_string()).filter(|s| !s.is_empty());
        match self {
            WorkspaceChoice::RepoWorktree => WorkspaceRequest::Worktree {
                repo_path: repo.trim().to_string(),
                branch: some(branch),
                base_branch: some(base_branch),
            },
            WorkspaceChoice::ExistingFolder => WorkspaceRequest::Folder {
                path: folder.trim().to_string(),
            },
            WorkspaceChoice::EmptyScratch => WorkspaceRequest::Scratch,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct NewAgentForm {
    pub name: String,
    pub workspace: WorkspaceChoice,
    pub repo_path: String,
    pub branch: String,
    pub base_branch: String,
    pub folder_path: String,
    pub agent: Kind,
    pub host: String,
    pub first_prompt: String,
    /// What the switch says; None when Core has no such setting, so nothing is sent.
    pub remote_control: Option<bool>,
}

impl NewAgentForm {
    pub fn new(settings: &Settings) -> Self {
        NewAgentForm {
            name: String::new(),
            workspace: WorkspaceChoice::RepoWorktree,
            repo_path: String::new(),
            branch: String::new(),
            base_branch: String::new(),
            folder_path: String::new(),
            agent: settings.default_agent.into(),
            host: LOCAL_HOST.into(),
            first_prompt: String::new(),
            remote_control: Some(settings.remote_control),
        }
    }

    /// Shown under the folder picker: edits land in the folder itself, with no worktree to throw away.
    pub fn folder_warning(&self) -> Option<&'static str> {
        (self.workspace == WorkspaceChoice::ExistingFolder)
            .then_some("The agent edits this folder directly. There is no worktree to discard.")
    }

    pub fn validate(&self) -> Result<(), String> {
        match self.workspace.missing(&self.repo_path, &self.folder_path) {
            Some(why) => Err(why.into()),
            None => Ok(()),
        }
    }

    pub fn to_request(&self) -> Result<CreateSession, String> {
        self.validate()?;
        let non_empty = |s: &str| {
            let t = s.trim();
            (!t.is_empty()).then(|| t.to_string())
        };
        let workspace = self.workspace.request(
            &self.repo_path,
            &self.branch,
            &self.base_branch,
            &self.folder_path,
        );
        let first_prompt = non_empty(&self.first_prompt);
        Ok(CreateSession {
            attachments: Vec::new(),
            bundles: Vec::new(),
            name: Some(non_empty(&self.name).unwrap_or_else(|| "Untitled agent".into())),
            workspace,
            source_item_id: None,
            agent: self.agent.shared(),
            host: Some(self.host.clone()),
            remote_control: remote_control_for(self.agent, self.remote_control),
            first_prompt,
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct SendToAgentForm {
    pub source_item_id: String,
    pub name: String,
    pub repo_path: String,
    pub branch: String,
    pub agent: Kind,
    pub host: String,
    /// What the switch says; None when Core has no such setting, so nothing is sent.
    pub remote_control: Option<bool>,
    /// Where the agent works. What is typed for the other places stays here, and is not sent.
    pub workspace: WorkspaceChoice,
    pub folder_path: String,
    pub base_branch: String,
}

pub const REMOTE_CONTROL: &str = "Remote control";
/// Under the switch for Claude Code: what it does, and what it costs in privacy.
pub const REMOTE_CONTROL_NOTE: &str = "Follow and steer this agent from claude.ai or the Claude app. While it is on, Anthropic also stores the conversation.";
/// Under the switch, which cannot be used, for Codex.
pub const REMOTE_CONTROL_CODEX: &str = "Codex cannot do this for a single agent yet.";
/// The row in Settings, for the choice that new Claude Code agents start with.
pub const REMOTE_CONTROL_SETTING: &str = "Remote control for new Claude Code agents";

/// The words under the switch for the chosen agent.
pub fn remote_control_note(agent: impl Into<Kind>) -> &'static str {
    match agent_kinds::can(agent.into(), "remote_control") {
        true => REMOTE_CONTROL_NOTE,
        false => REMOTE_CONTROL_CODEX,
    }
}

/// Whether a form shows the switch at all: for a kind that has remote control, and for Codex,
/// which says why it has not.
pub fn shows_remote_control(agent: impl Into<Kind>) -> bool {
    let agent = agent.into();
    agent == Kind::CODEX || agent_kinds::can(agent, "remote_control")
}

/// Nothing is sent for a kind that cannot do remote control for a single agent.
fn remote_control_for(agent: Kind, chosen: Option<bool>) -> Option<bool> {
    chosen.filter(|_| agent_kinds::can(agent, "remote_control"))
}

impl SendToAgentForm {
    pub fn new(item: &SourceItem, settings: &Settings, repos: &[RepoConfig]) -> Self {
        let repo = repos.first();
        SendToAgentForm {
            source_item_id: item.id.clone(),
            name: item.title.clone(),
            repo_path: repo.map(|r| r.path.clone()).unwrap_or_default(),
            branch: String::new(),
            agent: repo
                .map(|r| r.default_agent)
                .unwrap_or(settings.default_agent)
                .into(),
            host: LOCAL_HOST.into(),
            remote_control: Some(settings.remote_control),
            workspace: WorkspaceChoice::RepoWorktree,
            folder_path: String::new(),
            base_branch: String::new(),
        }
    }

    /// Selecting another repo brings its own defaults for the agent.
    pub fn choose_repo(&mut self, repo: &RepoConfig) {
        self.repo_path = repo.path.clone();
        self.agent = repo.default_agent.into();
    }

    pub fn to_request(&self) -> Result<CreateSession, String> {
        if let Some(why) = self.workspace.missing(&self.repo_path, &self.folder_path) {
            return Err(why.into());
        }
        Ok(CreateSession {
            attachments: Vec::new(),
            bundles: Vec::new(),
            name: Some(self.name.trim().to_string()).filter(|n| !n.is_empty()),
            workspace: self.workspace.request(
                &self.repo_path,
                &self.branch,
                &self.base_branch,
                &self.folder_path,
            ),
            source_item_id: Some(self.source_item_id.clone()),
            agent: self.agent.shared(),
            host: Some(self.host.clone()),
            first_prompt: None,
            remote_control: remote_control_for(self.agent, self.remote_control),
        })
    }
}

/// Host names are used as identifiers: lowercase letters, digits and hyphens.
pub fn validate_host(name: &str, ssh_target: &str) -> Result<(), String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("Give the host a name.".into());
    }
    if name == LOCAL_HOST {
        return Err("\"local\" is the built-in host.".into());
    }
    if !name
        .chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
    {
        return Err("Use lowercase letters, digits and hyphens in the host name.".into());
    }
    let target = ssh_target.trim();
    if target.is_empty() {
        return Err("Enter the SSH target, for example me@build-box.".into());
    }
    if target.starts_with('-') || target.contains(char::is_whitespace) {
        return Err("The SSH target must be user@host or a name from your SSH config.".into());
    }
    Ok(())
}

/// What saves the programs of a host. None: this Core cannot choose them, so nothing is offered.
/// `opencode`: None for a Core that does not have the kind.
pub fn host_programs(
    host: &Host,
    claude: &str,
    codex: &str,
    opencode: Option<&str>,
) -> Option<serde_json::Value> {
    host.claude_path.as_ref()?;
    let mut params = serde_json::json!({
        "name": host.name, "ssh_target": host.ssh_target,
        "claude_path": claude.trim(), "codex_path": codex.trim(),
    });
    if let Some(path) = opencode {
        params["opencode_path"] = path.trim().into();
    }
    Some(params)
}

pub fn validate_repo(repo: &RepoConfig) -> Result<(), String> {
    if repo.path.trim().is_empty() {
        return Err("Enter the repository path.".into());
    }
    if repo.default_base_branch.trim().is_empty() {
        return Err("Enter the default base branch.".into());
    }
    Ok(())
}

/// True for a credential that reaches the agent in an environment variable: every one but an AWS role
/// (a profile) and those named `git:<host>` (git asks for them).
pub fn needs_env_var(kind: &str, name: &str) -> bool {
    kind != "aws_role" && !name.trim().starts_with("git:")
}

/// The stores Switchyard can put a value into; the others are only referred to.
pub fn takes_value(kind: &str) -> bool {
    matches!(
        kind,
        "secret_service" | "keychain" | "kwallet" | "aws_secrets_manager"
    )
}

pub fn uses_aws_profile(kind: &str) -> bool {
    matches!(kind, "aws_secrets_manager" | "aws_role")
}

/// What goes to `credentials.save` for this form, or what is missing in it.
pub fn credential_to_save(credential: &Credential) -> Result<Credential, String> {
    let plain = |text: &Option<String>| {
        text.as_deref()
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(str::to_string)
    };
    let mut saved = credential.clone();
    saved.name = credential.name.trim().to_string();
    saved.reference = credential.reference.trim().to_string();
    if saved.name.is_empty() {
        return Err("Give the credential a name.".into());
    }
    let kind = saved.kind.as_str();
    saved.env_var = plain(&saved.env_var).filter(|_| kind != "aws_role");
    saved.aws_source_profile = plain(&saved.aws_source_profile).filter(|_| uses_aws_profile(kind));
    saved.aws_region = plain(&saved.aws_region).filter(|_| uses_aws_profile(kind));
    if saved.env_var.is_none() && needs_env_var(kind, &saved.name) {
        return Err("Enter the environment variable agents read it from.".into());
    }
    if saved.reference.is_empty() {
        saved.reference = match kind {
            "secret_service" | "keychain" | "kwallet" => saved.name.clone(),
            "aws_secrets_manager" => return Err("Enter the secret's name or ARN.".into()),
            "one_password" => return Err("Enter the op:// path.".into()),
            "aws_role" => return Err("Enter the role's ARN.".into()),
            _ => return Err("Enter a reference.".into()),
        };
    }
    if looks_like_raw_secret(&saved.reference) {
        return Err("That looks like a secret value. Enter a reference to it instead.".into());
    }
    if saved.ttl_seconds == 0 {
        return Err("The lifetime must be more than zero seconds.".into());
    }
    Ok(saved)
}

fn looks_like_raw_secret(text: &str) -> bool {
    [
        "ghp_",
        "github_pat_",
        "xoxb-",
        "xoxp-",
        "ops_",
        "AKIA",
        "sk-",
    ]
    .iter()
    .any(|prefix| text.starts_with(prefix))
}

pub fn split_lines(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(str::to_string)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn form() -> NewAgentForm {
        NewAgentForm::new(&Settings::default())
    }

    #[test]
    fn a_worktree_needs_a_repo_and_a_folder_needs_a_path() {
        let mut f = form();
        assert!(f.to_request().is_err());
        f.repo_path = "/home/u/code/app".into();
        assert!(f.to_request().is_ok());
        f.workspace = WorkspaceChoice::ExistingFolder;
        assert!(f.to_request().is_err());
        f.folder_path = "/home/u/notes".into();
        assert!(matches!(
            f.to_request().unwrap().workspace,
            WorkspaceRequest::Folder { .. }
        ));
    }

    #[test]
    fn scratch_needs_nothing_and_a_blank_name_becomes_untitled() {
        let mut f = form();
        f.workspace = WorkspaceChoice::EmptyScratch;
        let request = f.to_request().unwrap();
        assert_eq!(request.workspace, WorkspaceRequest::Scratch);
        assert_eq!(request.name.as_deref(), Some("Untitled agent"));
    }

    #[test]
    fn remote_control_starts_as_the_setting_says_and_is_sent_for_claude_only() {
        let on = Settings::default();
        let off = Settings {
            remote_control: false,
            ..Settings::default()
        };
        assert_eq!(NewAgentForm::new(&on).remote_control, Some(true));
        assert_eq!(NewAgentForm::new(&off).remote_control, Some(false));

        let mut f = form();
        f.workspace = WorkspaceChoice::EmptyScratch;
        f.agent = Kind::CLAUDE;
        f.remote_control = Some(false);
        assert_eq!(f.to_request().unwrap().remote_control, Some(false));
        f.remote_control = Some(true);
        assert_eq!(f.to_request().unwrap().remote_control, Some(true));
        // Codex cannot do it for one agent, whatever the switch said before the agent was changed.
        f.agent = Kind::CODEX;
        assert_eq!(f.to_request().unwrap().remote_control, None);
        // A Core without the setting is not asked.
        f.agent = Kind::CLAUDE;
        f.remote_control = None;
        assert_eq!(f.to_request().unwrap().remote_control, None);
    }

    #[test]
    fn the_switch_says_what_it_does_and_why_codex_cannot() {
        assert_eq!(
            remote_control_note(AgentKind::Claude),
            "Follow and steer this agent from claude.ai or the Claude app. While it is on, Anthropic also stores the conversation."
        );
        assert_eq!(
            remote_control_note(AgentKind::Codex),
            "Codex cannot do this for a single agent yet."
        );
    }

    #[test]
    fn send_to_agent_sends_remote_control_for_claude_only() {
        let item = crate::testing::sample_data().inbox.remove(0);
        let mut send = SendToAgentForm::new(&item, &Settings::default(), &[]);
        send.repo_path = "/home/u/code/app".into();
        send.agent = Kind::CLAUDE;
        assert_eq!(send.remote_control, Some(true));
        assert_eq!(send.to_request().unwrap().remote_control, Some(true));
        send.remote_control = Some(false);
        assert_eq!(send.to_request().unwrap().remote_control, Some(false));
        send.agent = Kind::CODEX;
        assert_eq!(send.to_request().unwrap().remote_control, None);
    }

    #[test]
    fn only_the_folder_choice_warns_about_direct_edits() {
        let mut f = form();
        assert!(f.folder_warning().is_none());
        f.workspace = WorkspaceChoice::ExistingFolder;
        assert!(f.folder_warning().is_some());
    }

    #[test]
    fn defaults_come_from_settings() {
        let settings = Settings {
            default_agent: AgentKind::Codex,
            ..Settings::default()
        };
        let f = NewAgentForm::new(&settings);
        assert_eq!(f.agent, Kind::CODEX);
    }

    #[test]
    fn send_to_agent_links_the_item_and_uses_repo_defaults() {
        let item = crate::testing::sample_data().inbox.remove(0);
        let repo = RepoConfig {
            path: "/home/u/code/app".into(),
            default_base_branch: "main".into(),
            default_agent: AgentKind::Codex,
            worktree_root: "/home/u/wt".into(),
        };
        let form = SendToAgentForm::new(&item, &Settings::default(), std::slice::from_ref(&repo));
        let request = form.to_request().unwrap();
        assert_eq!(request.source_item_id.as_deref(), Some(item.id.as_str()));
        assert_eq!(request.agent, Some(AgentKind::Codex));
        let empty = SendToAgentForm::new(&item, &Settings::default(), &[]);
        assert!(empty.to_request().is_err());
    }

    #[test]
    fn an_item_goes_to_an_agent_in_each_of_the_three_places() {
        let item = crate::testing::sample_data().inbox.remove(0);
        let mut form = SendToAgentForm::new(&item, &Settings::default(), &[]);
        form.repo_path = "/home/u/code/app".into();
        form.branch = "fix-it".into();
        form.folder_path = " /srv/notes ".into();
        let sent = |form: &SendToAgentForm| {
            let request = form.to_request().unwrap();
            assert_eq!(request.source_item_id.as_deref(), Some(item.id.as_str()));
            request.workspace
        };
        assert_eq!(
            sent(&form),
            WorkspaceRequest::Worktree {
                repo_path: "/home/u/code/app".into(),
                branch: Some("fix-it".into()),
                base_branch: None,
            }
        );
        // What was typed for the other places is kept in the form, and not sent.
        form.workspace = WorkspaceChoice::ExistingFolder;
        assert_eq!(
            sent(&form),
            WorkspaceRequest::Folder {
                path: "/srv/notes".into()
            }
        );
        form.workspace = WorkspaceChoice::EmptyScratch;
        assert_eq!(sent(&form), WorkspaceRequest::Scratch);
        assert_eq!(form.repo_path, "/home/u/code/app");
    }

    #[test]
    fn a_place_blocks_the_start_only_for_what_it_needs() {
        let item = crate::testing::sample_data().inbox.remove(0);
        let mut form = SendToAgentForm::new(&item, &Settings::default(), &[]);
        assert!(form.to_request().is_err(), "no repository");
        form.workspace = WorkspaceChoice::ExistingFolder;
        assert!(form.to_request().unwrap_err().contains("folder"));
        form.workspace = WorkspaceChoice::EmptyScratch;
        assert!(form.to_request().is_ok());
    }

    #[test]
    fn host_validation() {
        assert!(validate_host("build-box", "me@build-box").is_ok());
        assert!(validate_host("Build Box", "me@x").is_err());
        assert!(validate_host("local", "me@x").is_err());
        assert!(validate_host("dev", "").is_err());
        assert!(validate_host("dev", "-oProxyCommand=x").is_err());
        assert!(validate_host("dev", "me@host name").is_err());
    }

    fn credential(name: &str, kind: &str) -> Credential {
        Credential {
            name: name.into(),
            kind: kind.into(),
            reference: String::new(),
            ttl_seconds: 900,
            env_var: None,
            aws_source_profile: None,
            aws_region: None,
        }
    }

    #[test]
    fn a_credential_needs_a_variable_unless_it_is_a_role_or_for_git() {
        let mut c = credential("deploy", "secret_service");
        assert!(credential_to_save(&c).is_err());
        c.env_var = Some("  DEPLOY_TOKEN ".into());
        let saved = credential_to_save(&c).unwrap();
        assert_eq!(saved.env_var.as_deref(), Some("DEPLOY_TOKEN"));
        assert!(credential_to_save(&credential("git:github.com", "secret_service")).is_ok());
        let mut role = credential("reader", "aws_role");
        role.reference = "arn:aws:iam::111111111111:role/reader".into();
        role.env_var = Some("LEFT_OVER".into());
        assert_eq!(credential_to_save(&role).unwrap().env_var, None);
    }

    #[test]
    fn an_empty_reference_is_the_name_in_the_key_store_and_missing_elsewhere() {
        let mut c = credential("git:github.com", "secret_service");
        assert_eq!(credential_to_save(&c).unwrap().reference, "git:github.com");
        for kind in ["aws_secrets_manager", "one_password", "aws_role"] {
            c.kind = kind.into();
            assert!(credential_to_save(&c).is_err(), "{kind}");
        }
    }

    #[test]
    fn only_the_aws_stores_keep_a_profile_and_region() {
        let mut c = credential("git:github.com", "secret_service");
        c.aws_source_profile = Some("admin".into());
        c.aws_region = Some("eu-west-1".into());
        assert_eq!(credential_to_save(&c).unwrap().aws_region, None);
        c.kind = "aws_secrets_manager".into();
        c.reference = "team/token#value".into();
        let saved = credential_to_save(&c).unwrap();
        assert_eq!(saved.aws_source_profile.as_deref(), Some("admin"));
        assert_eq!(saved.aws_region.as_deref(), Some("eu-west-1"));
    }

    #[test]
    fn split_lines_drops_blanks() {
        assert_eq!(split_lines(" a \n\n b\n"), vec!["a", "b"]);
    }
}

/// A value of a credential as it is stored: a key has lines, so only the breaks that came along at
/// the ends of a paste are cut.
pub fn credential_value(pasted: &str) -> &str {
    pasted.trim_matches(['\n', '\r'])
}

#[cfg(test)]
mod value_tests {
    #[test]
    fn line_breaks_at_the_ends_of_a_value_are_cut_and_nothing_inside() {
        let key = "-----BEGIN KEY-----\n  abc \n-----END KEY-----";
        let pasted = format!("\r\n\n{key}\n\r\n");
        assert_eq!(super::credential_value(&pasted), key);
        assert_eq!(super::credential_value(" spaced "), " spaced ");
        assert_eq!(super::credential_value("\n\n"), "");
    }
}
