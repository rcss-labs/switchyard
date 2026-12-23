//! Validation and request building for the sheets and settings forms. Pure, so the rules are tested
//! without a display.

use switchyard_proto::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkspaceChoice {
    RepoWorktree,
    ExistingFolder,
    EmptyScratch,
}

#[derive(Debug, Clone, PartialEq)]
pub struct NewAgentForm {
    pub name: String,
    pub workspace: WorkspaceChoice,
    pub repo_path: String,
    pub branch: String,
    pub base_branch: String,
    pub folder_path: String,
    pub agent: AgentKind,
    pub policy: String,
    pub host: String,
    pub first_prompt: String,
    pub plan_first: bool,
    /// What the switch says; None when Core has no such setting, so nothing is sent.
    pub remote_control: Option<bool>,
    /// Ticked repositories and added folders, as on screen; `to_request` cleans them.
    pub extra_folders: Vec<String>,
    /// Every folder of the agent's computer is open to it for this session.
    pub all_folders: bool,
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
            agent: settings.default_agent,
            policy: settings.default_policy.clone(),
            host: LOCAL_HOST.into(),
            first_prompt: String::new(),
            plan_first: settings.plan_first_blank,
            remote_control: Some(settings.remote_control),
            extra_folders: vec![],
            all_folders: false,
        }
    }

    /// Shown under the folder picker: edits land in the folder itself, with no worktree to throw away.
    pub fn folder_warning(&self) -> Option<&'static str> {
        (self.workspace == WorkspaceChoice::ExistingFolder)
            .then_some("The agent edits this folder directly. There is no worktree to discard.")
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.workspace == WorkspaceChoice::RepoWorktree && self.repo_path.trim().is_empty() {
            return Err("Choose a repository for the worktree.".into());
        }
        if self.workspace == WorkspaceChoice::ExistingFolder && self.folder_path.trim().is_empty() {
            return Err("Choose the folder the agent should work in.".into());
        }
        if self.policy.trim().is_empty() {
            return Err("Choose a policy.".into());
        }
        Ok(())
    }

    pub fn to_request(&self) -> Result<CreateSession, String> {
        self.validate()?;
        let non_empty = |s: &str| {
            let t = s.trim();
            (!t.is_empty()).then(|| t.to_string())
        };
        let workspace = match self.workspace {
            WorkspaceChoice::RepoWorktree => WorkspaceRequest::Worktree {
                repo_path: self.repo_path.trim().to_string(),
                branch: non_empty(&self.branch),
                base_branch: non_empty(&self.base_branch),
            },
            WorkspaceChoice::ExistingFolder => WorkspaceRequest::Folder {
                path: self.folder_path.trim().to_string(),
            },
            WorkspaceChoice::EmptyScratch => WorkspaceRequest::Scratch,
        };
        let main = match self.workspace {
            WorkspaceChoice::RepoWorktree => self.repo_path.as_str(),
            WorkspaceChoice::ExistingFolder => self.folder_path.as_str(),
            WorkspaceChoice::EmptyScratch => "",
        };
        let first_prompt = non_empty(&self.first_prompt);
        Ok(CreateSession {
            name: Some(non_empty(&self.name).unwrap_or_else(|| "Untitled agent".into())),
            workspace,
            source_item_id: None,
            agent: Some(self.agent),
            policy: Some(self.policy.clone()),
            host: Some(self.host.clone()),
            // Plan first does nothing without a prompt to plan from (design 6.2).
            plan_first: first_prompt.as_ref().map(|_| self.plan_first),
            remote_control: remote_control_for(self.agent, self.remote_control),
            first_prompt,
            overrides: Default::default(),
            isolate_project: None,
            trust_project_hooks: None,
            extra_folders: folders_to_send(self.all_folders, &self.extra_folders, main),
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct SendToAgentForm {
    pub source_item_id: String,
    pub name: String,
    pub repo_path: String,
    pub branch: String,
    pub agent: AgentKind,
    pub policy: String,
    pub host: String,
    /// What the switch says; None when Core has no such setting, so nothing is sent.
    pub remote_control: Option<bool>,
    pub extra_folders: Vec<String>,
    /// Every folder of the agent's computer is open to it for this session.
    pub all_folders: bool,
}

pub const ALL_FOLDERS: &str = "Allow all folders";
/// Under the switch: what it opens.
pub const ALL_FOLDERS_NOTE: &str = "No questions about folders: the agent reads and changes everything on that computer, your logins and keys and Switchyard's own data included. It could approve its own requests.";

pub const REMOTE_CONTROL: &str = "Remote control";
/// Under the switch for Claude Code: what it does, and what it costs in privacy.
pub const REMOTE_CONTROL_NOTE: &str = "Follow and steer this agent from claude.ai or the Claude app. While it is on, Anthropic also stores the conversation.";
/// Under the switch, which cannot be used, for Codex.
pub const REMOTE_CONTROL_CODEX: &str = "Codex cannot do this for a single agent yet.";
/// The row in Settings, for the choice that new Claude Code agents start with.
pub const REMOTE_CONTROL_SETTING: &str = "Remote control for new Claude Code agents";

/// The words under the switch for the chosen agent.
pub fn remote_control_note(agent: AgentKind) -> &'static str {
    match agent {
        AgentKind::Claude => REMOTE_CONTROL_NOTE,
        AgentKind::Codex => REMOTE_CONTROL_CODEX,
    }
}

/// Remote control is a Claude Code option; Codex cannot do it for a single agent, so nothing is sent for it.
fn remote_control_for(agent: AgentKind, chosen: Option<bool>) -> Option<bool> {
    match agent {
        AgentKind::Claude => chosen,
        AgentKind::Codex => None,
    }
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
                .unwrap_or(settings.default_agent),
            policy: repo
                .map(|r| r.default_policy.clone())
                .unwrap_or_else(|| settings.default_policy.clone()),
            host: LOCAL_HOST.into(),
            remote_control: Some(settings.remote_control),
            extra_folders: vec![],
            all_folders: false,
        }
    }

    /// Selecting another repo brings its own defaults for agent and policy.
    pub fn choose_repo(&mut self, repo: &RepoConfig) {
        self.repo_path = repo.path.clone();
        self.agent = repo.default_agent;
        self.policy = repo.default_policy.clone();
    }

    pub fn to_request(&self) -> Result<CreateSession, String> {
        if self.repo_path.trim().is_empty() {
            return Err("Choose the repository the agent should work in.".into());
        }
        let branch = self.branch.trim();
        Ok(CreateSession {
            name: Some(self.name.trim().to_string()).filter(|n| !n.is_empty()),
            workspace: WorkspaceRequest::Worktree {
                repo_path: self.repo_path.trim().to_string(),
                branch: (!branch.is_empty()).then(|| branch.to_string()),
                base_branch: None,
            },
            source_item_id: Some(self.source_item_id.clone()),
            agent: Some(self.agent),
            policy: Some(self.policy.clone()),
            host: Some(self.host.clone()),
            first_prompt: None,
            plan_first: None, // Core applies the admin default for sourced agents
            remote_control: remote_control_for(self.agent, self.remote_control),
            overrides: Default::default(),
            isolate_project: None,
            trust_project_hooks: None,
            extra_folders: folders_to_send(self.all_folders, &self.extra_folders, &self.repo_path),
        })
    }
}

/// What goes into `extra_folders`. The root folder holds every other one, so nothing else is sent
/// with it.
fn folders_to_send(all: bool, chosen: &[String], main: &str) -> Vec<String> {
    if all {
        vec!["/".into()]
    } else {
        clean_extra_folders(chosen, main)
    }
}

/// Folders for `extra_folders` as the owner sees them, without the main folder, empty entries and
/// repeats. For a remote host they are folders there, which Core looks at when it creates the agent.
pub fn clean_extra_folders(chosen: &[String], main: &str) -> Vec<String> {
    let plain = |path: &str| path.trim().trim_end_matches('/').to_string();
    let main = plain(main);
    let mut kept: Vec<String> = vec![];
    for path in chosen {
        let path = plain(path);
        if !path.is_empty() && path != main && !kept.contains(&path) {
            kept.push(path);
        }
    }
    kept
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
pub fn host_programs(host: &Host, claude: &str, codex: &str) -> Option<serde_json::Value> {
    host.claude_path.as_ref()?;
    Some(serde_json::json!({
        "name": host.name, "ssh_target": host.ssh_target,
        "claude_path": claude.trim(), "codex_path": codex.trim(),
    }))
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

/// A credential binding holds a reference, never a secret value. `op://` references and role ARNs are
/// fine; something that looks like a raw token is refused so it never gets stored in Core's database.
pub fn validate_binding(binding: &CredentialBinding) -> Result<(), String> {
    if binding.name.trim().is_empty() {
        return Err("Give the binding a name.".into());
    }
    if binding.reference.trim().is_empty() {
        return Err("Enter a reference such as a role ARN or an op:// path.".into());
    }
    if looks_like_raw_secret(&binding.reference) {
        return Err("That looks like a secret value. Enter a reference to it instead.".into());
    }
    if binding.visibility == CredentialVisibility::EnvVisible
        && binding.env_var.as_deref().unwrap_or("").trim().is_empty()
    {
        return Err("An environment-visible binding needs the variable name.".into());
    }
    if binding.ttl_seconds == 0 {
        return Err("The lifetime must be more than zero seconds.".into());
    }
    Ok(())
}

fn looks_like_raw_secret(text: &str) -> bool {
    let t = text.trim();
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
    .any(|prefix| t.starts_with(prefix))
}

fn strictness(mode: RuleMode) -> u8 {
    match mode {
        RuleMode::Allow => 0,
        RuleMode::Ask => 1,
        RuleMode::Block => 2,
    }
}

/// Modes an agent override may pick for a capability: the policy's own mode, or looser when the
/// policy marks it approvable. A non-approvable rule has no choice (design 8.2).
pub fn override_choices(rule: &CapabilityRule) -> Vec<RuleMode> {
    if !rule.approvable {
        return vec![rule.mode];
    }
    [RuleMode::Allow, RuleMode::Ask, RuleMode::Block]
        .into_iter()
        .filter(|m| strictness(*m) <= strictness(rule.mode))
        .collect()
}

/// Admin policy editor: a non-approvable rule may be tightened or loosened by an admin, but an approvable
/// flag on a blocked row is meaningless, so it is cleared.
pub fn set_policy_rule(
    profile: &mut PolicyProfile,
    capability: Capability,
    mode: RuleMode,
    approvable: bool,
) {
    let approvable = approvable && mode != RuleMode::Block;
    profile
        .rules
        .insert(capability, CapabilityRule { mode, approvable });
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
    fn plan_first_is_skipped_without_a_first_prompt() {
        let mut f = form();
        f.workspace = WorkspaceChoice::EmptyScratch;
        f.plan_first = true;
        assert_eq!(f.to_request().unwrap().plan_first, None);
        f.first_prompt = "  fix the flaky test ".into();
        let request = f.to_request().unwrap();
        assert_eq!(request.plan_first, Some(true));
        assert_eq!(request.first_prompt.as_deref(), Some("fix the flaky test"));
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
        f.agent = AgentKind::Claude;
        f.remote_control = Some(false);
        assert_eq!(f.to_request().unwrap().remote_control, Some(false));
        f.remote_control = Some(true);
        assert_eq!(f.to_request().unwrap().remote_control, Some(true));
        // Codex cannot do it for one agent, whatever the switch said before the agent was changed.
        f.agent = AgentKind::Codex;
        assert_eq!(f.to_request().unwrap().remote_control, None);
        // A Core without the setting is not asked.
        f.agent = AgentKind::Claude;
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
        send.agent = AgentKind::Claude;
        assert_eq!(send.remote_control, Some(true));
        assert_eq!(send.to_request().unwrap().remote_control, Some(true));
        send.remote_control = Some(false);
        assert_eq!(send.to_request().unwrap().remote_control, Some(false));
        send.agent = AgentKind::Codex;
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
            default_policy: "strict".into(),
            plan_first_blank: true,
            ..Settings::default()
        };
        let f = NewAgentForm::new(&settings);
        assert_eq!(
            (f.agent, f.policy.as_str(), f.plan_first),
            (AgentKind::Codex, "strict", true)
        );
    }

    #[test]
    fn send_to_agent_links_the_item_and_uses_repo_defaults() {
        let item = crate::testing::sample_data().inbox.remove(0);
        let repo = RepoConfig {
            path: "/home/u/code/app".into(),
            default_base_branch: "main".into(),
            default_agent: AgentKind::Codex,
            default_policy: "strict".into(),
            worktree_root: "/home/u/wt".into(),
        };
        let form = SendToAgentForm::new(&item, &Settings::default(), std::slice::from_ref(&repo));
        let request = form.to_request().unwrap();
        assert_eq!(request.source_item_id.as_deref(), Some(item.id.as_str()));
        assert_eq!(request.agent, Some(AgentKind::Codex));
        assert_eq!(request.policy.as_deref(), Some("strict"));
        let empty = SendToAgentForm::new(&item, &Settings::default(), &[]);
        assert!(empty.to_request().is_err());
    }

    #[test]
    fn extra_folders_go_into_the_request_without_the_main_repository_or_repeats() {
        let mut f = form();
        f.repo_path = "/home/u/code/app/".into();
        f.extra_folders = vec![
            "/home/u/code/infra".into(),
            "/home/u/code/app".into(),
            " /home/u/code/infra ".into(),
            "".into(),
            "/srv/shared".into(),
        ];
        let request = f.to_request().unwrap();
        assert_eq!(
            request.extra_folders,
            vec!["/home/u/code/infra", "/srv/shared"]
        );
    }

    #[test]
    fn allowing_all_folders_is_off_at_first_and_sends_only_the_root_folder() {
        let mut f = form();
        f.workspace = WorkspaceChoice::EmptyScratch;
        f.extra_folders = vec!["/home/u/code/infra".into()];
        assert!(!f.all_folders);
        f.all_folders = true;
        assert_eq!(f.to_request().unwrap().extra_folders, vec!["/"]);
        let item = crate::testing::sample_data().inbox.remove(0);
        let mut send = SendToAgentForm::new(&item, &Settings::default(), &[]);
        send.repo_path = "/home/u/code/app".into();
        assert!(!send.all_folders);
        send.all_folders = true;
        assert_eq!(send.to_request().unwrap().extra_folders, vec!["/"]);
    }

    #[test]
    fn a_scratch_folder_and_an_existing_folder_may_have_extra_folders_too() {
        let mut f = form();
        f.workspace = WorkspaceChoice::EmptyScratch;
        f.extra_folders = vec!["/home/u/code/infra".into()];
        assert_eq!(
            f.to_request().unwrap().extra_folders,
            vec!["/home/u/code/infra"]
        );
        f.workspace = WorkspaceChoice::ExistingFolder;
        f.folder_path = "/home/u/notes".into();
        f.extra_folders = vec!["/home/u/notes".into(), "/home/u/code/infra".into()];
        assert_eq!(
            f.to_request().unwrap().extra_folders,
            vec!["/home/u/code/infra"]
        );
    }

    #[test]
    fn a_remote_host_is_sent_the_folders_named_for_it() {
        let mut f = form();
        f.repo_path = "/home/u/code/app".into();
        f.host = "build-box".into();
        f.extra_folders = vec!["~/infra".into()];
        assert_eq!(f.to_request().unwrap().extra_folders, vec!["~/infra"]);
        let item = crate::testing::sample_data().inbox.remove(0);
        let mut send = SendToAgentForm::new(&item, &Settings::default(), &[]);
        send.repo_path = "/home/u/code/app".into();
        send.extra_folders = vec!["/home/u/code/infra".into(), "/home/u/code/app".into()];
        assert_eq!(
            send.to_request().unwrap().extra_folders,
            vec!["/home/u/code/infra"]
        );
        send.host = "build-box".into();
        assert_eq!(
            send.to_request().unwrap().extra_folders,
            vec!["/home/u/code/infra"]
        );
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

    #[test]
    fn bindings_hold_references_not_secrets() {
        let mut b = CredentialBinding {
            name: "gh".into(),
            kind: CredentialKind::OnePassword,
            reference: "op://Private/github/token".into(),
            ttl_seconds: 900,
            visibility: CredentialVisibility::HelperOnly,
            env_var: None,
            aws_source_profile: None,
            aws_region: None,
        };
        assert!(validate_binding(&b).is_ok());
        b.reference = "ghp_abcdefghijklmnopqrstuvwxyz0123456789".into();
        assert!(validate_binding(&b).is_err());
        b.reference = "op://x".into();
        b.visibility = CredentialVisibility::EnvVisible;
        assert!(validate_binding(&b).is_err());
        b.env_var = Some("GH_TOKEN".into());
        assert!(validate_binding(&b).is_ok());
    }

    #[test]
    fn overrides_can_only_loosen_approvable_rules() {
        let ask = CapabilityRule {
            mode: RuleMode::Ask,
            approvable: true,
        };
        assert_eq!(override_choices(&ask), vec![RuleMode::Allow, RuleMode::Ask]);
        let blocked = CapabilityRule {
            mode: RuleMode::Block,
            approvable: false,
        };
        assert_eq!(override_choices(&blocked), vec![RuleMode::Block]);
        let fixed_ask = CapabilityRule {
            mode: RuleMode::Ask,
            approvable: false,
        };
        assert_eq!(override_choices(&fixed_ask), vec![RuleMode::Ask]);
    }

    #[test]
    fn a_blocked_rule_cannot_stay_approvable() {
        let mut profile = crate::testing::sample_data().policies.remove(0);
        set_policy_rule(
            &mut profile,
            Capability::TerraformApply,
            RuleMode::Block,
            true,
        );
        let rule = &profile.rules[&Capability::TerraformApply];
        assert_eq!((rule.mode, rule.approvable), (RuleMode::Block, false));
    }

    #[test]
    fn split_lines_drops_blanks() {
        assert_eq!(split_lines(" a \n\n b\n"), vec!["a", "b"]);
    }
}
