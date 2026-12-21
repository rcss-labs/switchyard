import Foundation

// Mirrors crates/proto/src/model.rs. Wire names are snake_case.

public enum SourceKind: String, Codable, Sendable, CaseIterable, Hashable { case jira, github, slack }
public enum AgentKind: String, Codable, Sendable, CaseIterable, Hashable { case claude, codex }
public enum WorkspaceKind: String, Codable, Sendable, CaseIterable, Hashable { case worktree, folder, scratch }
public enum SessionState: String, Codable, Sendable, CaseIterable, Hashable {
    case preparing, planning, waitingOnMe = "waiting_on_me", running, review, done, failed
}
public enum WaitingReason: String, Codable, Sendable, CaseIterable, Hashable {
    case planReady = "plan_ready", approval, question, credentialsUnavailable = "credentials_unavailable"
}
public enum RuleMode: String, Codable, Sendable, CaseIterable, Hashable { case allow, ask, block }
public enum Capability: String, Codable, Sendable, CaseIterable, Hashable, Comparable {
    case workspaceFiles = "workspace_files"
    case localCommands = "local_commands"
    case filesOutsideWorkspace = "files_outside_workspace"
    case gitPushOwnBranch = "git_push_own_branch"
    case openDraftPr = "open_draft_pr"
    case markPrReady = "mark_pr_ready"
    case pushProtectedOrMerge = "push_protected_or_merge"
    case awsRead = "aws_read"
    case awsWriteNonprod = "aws_write_nonprod"
    case awsWriteProd = "aws_write_prod"
    case terraformPlan = "terraform_plan"
    case terraformApply = "terraform_apply"
    case useCredentialHelpers = "use_credential_helpers"
    case readRawSecrets = "read_raw_secrets"
    case writeBackComments = "write_back_comments"
    case networkOutsideAllowlist = "network_outside_allowlist"
    case installSystemPackages = "install_system_packages"

    public static func < (a: Capability, b: Capability) -> Bool {
        (allCases.firstIndex(of: a) ?? 0) < (allCases.firstIndex(of: b) ?? 0)
    }
}
public enum ApprovalDecision: String, Codable, Sendable, CaseIterable, Hashable { case once, session, always, deny }
public enum AnsweredFrom: String, Codable, Sendable, CaseIterable, Hashable { case app, terminal }
public enum CredentialKind: String, Codable, Sendable, CaseIterable, Hashable {
    case awsRole = "aws_role", onePassword = "one_password", keychain, kwallet
    case secretService = "secret_service", env
    /// A kind from a newer Core. Shown as is, never offered when creating a binding.
    case unknown

    public static var selectable: [CredentialKind] { allCases.filter { $0 != .unknown } }

    public init(from decoder: Decoder) throws {
        let raw = try decoder.singleValueContainer().decode(String.self)
        self = CredentialKind(rawValue: raw) ?? .unknown
    }
}
public enum CredentialVisibility: String, Codable, Sendable, CaseIterable, Hashable {
    case helperOnly = "helper_only", envVisible = "env_visible"
}
public enum HostStatus: String, Codable, Sendable, CaseIterable, Hashable { case connected, connecting, disconnected }
public enum NoteKind: String, Codable, Sendable, CaseIterable, Hashable { case plan, decision, summary }
public enum RuleScope: String, Codable, Sendable, CaseIterable, Hashable { case global, repo, folder }
public enum NoticeKind: String, Codable, Sendable, CaseIterable, Hashable {
    case planReady = "plan_ready", approvalNeeded = "approval_needed", agentFinished = "agent_finished"
    case agentFailed = "agent_failed", credentialsExpiring = "credentials_expiring", ssoLoginNeeded = "sso_login_needed"
}

public let localHostName = "local"

/// A `BTreeMap<Capability, V>`: a JSON object keyed by capability name. Swift would encode a
/// plain `[Capability: V]` as an array, so this wrapper writes the object form. Unknown keys
/// (from a newer Core) are dropped on read.
public struct CapabilityMap<V: Codable & Sendable & Equatable & Hashable>: Codable, Sendable, Equatable, Hashable {
    public var values: [Capability: V]
    public init(_ values: [Capability: V] = [:]) { self.values = values }
    public var isEmpty: Bool { values.isEmpty }
    public subscript(cap: Capability) -> V? {
        get { values[cap] }
        set { values[cap] = newValue }
    }

    public init(from decoder: Decoder) throws {
        let raw = try decoder.singleValueContainer().decode([String: V].self)
        var out: [Capability: V] = [:]
        for (k, v) in raw { if let c = Capability(rawValue: k) { out[c] = v } }
        values = out
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.singleValueContainer()
        try c.encode(Dictionary(uniqueKeysWithValues: values.map { ($0.key.rawValue, $0.value) }))
    }
}

public struct TokenUsage: Codable, Sendable, Equatable, Hashable {
    public var inputTokens: UInt64 = 0
    public var outputTokens: UInt64 = 0
    public var cacheReadTokens: UInt64 = 0
    public var cacheWriteTokens: UInt64 = 0
    public var estimatedCostUsd: Double = 0
    public init() {}
    enum CodingKeys: String, CodingKey {
        case inputTokens = "input_tokens", outputTokens = "output_tokens"
        case cacheReadTokens = "cache_read_tokens", cacheWriteTokens = "cache_write_tokens"
        case estimatedCostUsd = "estimated_cost_usd"
    }
    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: CodingKeys.self)
        inputTokens = try c.decodeIfPresent(UInt64.self, forKey: .inputTokens) ?? 0
        outputTokens = try c.decodeIfPresent(UInt64.self, forKey: .outputTokens) ?? 0
        cacheReadTokens = try c.decodeIfPresent(UInt64.self, forKey: .cacheReadTokens) ?? 0
        cacheWriteTokens = try c.decodeIfPresent(UInt64.self, forKey: .cacheWriteTokens) ?? 0
        estimatedCostUsd = try c.decodeIfPresent(Double.self, forKey: .estimatedCostUsd) ?? 0
    }
}

public struct SourceItem: Codable, Sendable, Equatable, Hashable, Identifiable {
    public var id: String
    public var source: SourceKind
    public var externalId: String
    public var url: String
    public var title: String
    public var body: String
    public var status: String
    public var seen: Bool
    public var dismissed: Bool
    public var changes: [String] = []
    public var sessionId: String?
    public var updatedAt: Date

    public init(id: String, source: SourceKind, externalId: String, url: String, title: String, body: String,
                status: String, seen: Bool = false, dismissed: Bool = false, changes: [String] = [],
                sessionId: String? = nil, updatedAt: Date = Date()) {
        self.id = id; self.source = source; self.externalId = externalId; self.url = url; self.title = title
        self.body = body; self.status = status; self.seen = seen; self.dismissed = dismissed
        self.changes = changes; self.sessionId = sessionId; self.updatedAt = updatedAt
    }

    enum CodingKeys: String, CodingKey {
        case id, source, externalId = "external_id", url, title, body, status, seen, dismissed
        case changes, sessionId = "session_id", updatedAt = "updated_at"
    }
    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: CodingKeys.self)
        id = try c.decode(String.self, forKey: .id)
        source = try c.decode(SourceKind.self, forKey: .source)
        externalId = try c.decode(String.self, forKey: .externalId)
        url = try c.decode(String.self, forKey: .url)
        title = try c.decode(String.self, forKey: .title)
        body = try c.decode(String.self, forKey: .body)
        status = try c.decode(String.self, forKey: .status)
        seen = try c.decode(Bool.self, forKey: .seen)
        dismissed = try c.decode(Bool.self, forKey: .dismissed)
        changes = try c.decodeIfPresent([String].self, forKey: .changes) ?? []
        sessionId = try c.decodeIfPresent(String.self, forKey: .sessionId)
        updatedAt = try c.decode(Date.self, forKey: .updatedAt)
    }
}

public struct Session: Codable, Sendable, Equatable, Hashable, Identifiable {
    public var id: String
    public var name: String
    public var sourceItemId: String?
    public var agent: AgentKind
    public var host: String
    public var workspaceKind: WorkspaceKind
    public var path: String
    public var repoPath: String?
    public var branch: String?
    public var baseBranch: String?
    public var graduatedTo: String?
    public var tmuxTarget: String
    public var policy: String
    public var overrides: CapabilityMap<RuleMode> = .init()
    public var state: SessionState
    public var waitingReason: WaitingReason?
    public var prUrl: String?
    public var createdAt: Date
    public var endedAt: Date?
    public var usage: TokenUsage = .init()

    public init(id: String, name: String, sourceItemId: String? = nil, agent: AgentKind = .claude,
                host: String = localHostName, workspaceKind: WorkspaceKind = .worktree, path: String = "",
                repoPath: String? = nil, branch: String? = nil, baseBranch: String? = nil,
                graduatedTo: String? = nil, tmuxTarget: String = "", policy: String = "balanced",
                overrides: CapabilityMap<RuleMode> = .init(), state: SessionState = .running,
                waitingReason: WaitingReason? = nil, prUrl: String? = nil, createdAt: Date = Date(),
                endedAt: Date? = nil, usage: TokenUsage = .init()) {
        self.id = id; self.name = name; self.sourceItemId = sourceItemId; self.agent = agent; self.host = host
        self.workspaceKind = workspaceKind; self.path = path; self.repoPath = repoPath; self.branch = branch
        self.baseBranch = baseBranch; self.graduatedTo = graduatedTo; self.tmuxTarget = tmuxTarget
        self.policy = policy; self.overrides = overrides; self.state = state; self.waitingReason = waitingReason
        self.prUrl = prUrl; self.createdAt = createdAt; self.endedAt = endedAt; self.usage = usage
    }

    enum CodingKeys: String, CodingKey {
        case id, name, sourceItemId = "source_item_id", agent, host, workspaceKind = "workspace_kind", path
        case repoPath = "repo_path", branch, baseBranch = "base_branch", graduatedTo = "graduated_to"
        case tmuxTarget = "tmux_target", policy, overrides, state, waitingReason = "waiting_reason"
        case prUrl = "pr_url", createdAt = "created_at", endedAt = "ended_at", usage
    }
    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: CodingKeys.self)
        id = try c.decode(String.self, forKey: .id)
        name = try c.decode(String.self, forKey: .name)
        sourceItemId = try c.decodeIfPresent(String.self, forKey: .sourceItemId)
        agent = try c.decode(AgentKind.self, forKey: .agent)
        host = try c.decode(String.self, forKey: .host)
        workspaceKind = try c.decode(WorkspaceKind.self, forKey: .workspaceKind)
        path = try c.decode(String.self, forKey: .path)
        repoPath = try c.decodeIfPresent(String.self, forKey: .repoPath)
        branch = try c.decodeIfPresent(String.self, forKey: .branch)
        baseBranch = try c.decodeIfPresent(String.self, forKey: .baseBranch)
        graduatedTo = try c.decodeIfPresent(String.self, forKey: .graduatedTo)
        tmuxTarget = try c.decode(String.self, forKey: .tmuxTarget)
        policy = try c.decode(String.self, forKey: .policy)
        overrides = try c.decodeIfPresent(CapabilityMap<RuleMode>.self, forKey: .overrides) ?? .init()
        state = try c.decode(SessionState.self, forKey: .state)
        waitingReason = try c.decodeIfPresent(WaitingReason.self, forKey: .waitingReason)
        prUrl = try c.decodeIfPresent(String.self, forKey: .prUrl)
        createdAt = try c.decode(Date.self, forKey: .createdAt)
        endedAt = try c.decodeIfPresent(Date.self, forKey: .endedAt)
        usage = try c.decodeIfPresent(TokenUsage.self, forKey: .usage) ?? .init()
    }
}

public struct CapabilityRule: Codable, Sendable, Equatable, Hashable {
    public var mode: RuleMode
    /// When false, neither an approval nor an override may loosen this rule.
    public var approvable: Bool
    public init(mode: RuleMode, approvable: Bool) { self.mode = mode; self.approvable = approvable }
}

public struct PolicyProfile: Codable, Sendable, Equatable, Hashable, Identifiable {
    public var name: String
    public var rules: CapabilityMap<CapabilityRule>
    public var networkAllowlist: [String] = []
    public var protectedBranches: [String] = []
    public var prodAwsProfiles: [String] = []
    public var credentialBindings: [String] = []
    public var id: String { name }

    public init(name: String, rules: CapabilityMap<CapabilityRule> = .init(), networkAllowlist: [String] = [],
                protectedBranches: [String] = [], prodAwsProfiles: [String] = [], credentialBindings: [String] = []) {
        self.name = name; self.rules = rules; self.networkAllowlist = networkAllowlist
        self.protectedBranches = protectedBranches; self.prodAwsProfiles = prodAwsProfiles
        self.credentialBindings = credentialBindings
    }
    enum CodingKeys: String, CodingKey {
        case name, rules, networkAllowlist = "network_allowlist", protectedBranches = "protected_branches"
        case prodAwsProfiles = "prod_aws_profiles", credentialBindings = "credential_bindings"
    }
    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: CodingKeys.self)
        name = try c.decode(String.self, forKey: .name)
        rules = try c.decode(CapabilityMap<CapabilityRule>.self, forKey: .rules)
        networkAllowlist = try c.decodeIfPresent([String].self, forKey: .networkAllowlist) ?? []
        protectedBranches = try c.decodeIfPresent([String].self, forKey: .protectedBranches) ?? []
        prodAwsProfiles = try c.decodeIfPresent([String].self, forKey: .prodAwsProfiles) ?? []
        credentialBindings = try c.decodeIfPresent([String].self, forKey: .credentialBindings) ?? []
    }
}

public struct Approval: Codable, Sendable, Equatable, Hashable, Identifiable {
    public var id: String
    public var sessionId: String
    public var capability: Capability
    public var detail: String
    public var requestedAt: Date
    public var decision: ApprovalDecision?
    public var answeredFrom: AnsweredFrom?
    public var note: String?
    public var decidedAt: Date?
    public var isPending: Bool { decision == nil }

    public init(id: String, sessionId: String, capability: Capability, detail: String, requestedAt: Date = Date(),
                decision: ApprovalDecision? = nil, answeredFrom: AnsweredFrom? = nil, note: String? = nil,
                decidedAt: Date? = nil) {
        self.id = id; self.sessionId = sessionId; self.capability = capability; self.detail = detail
        self.requestedAt = requestedAt; self.decision = decision; self.answeredFrom = answeredFrom
        self.note = note; self.decidedAt = decidedAt
    }
    enum CodingKeys: String, CodingKey {
        case id, sessionId = "session_id", capability, detail, requestedAt = "requested_at", decision
        case answeredFrom = "answered_from", note, decidedAt = "decided_at"
    }
}

public struct CredentialBinding: Codable, Sendable, Equatable, Hashable, Identifiable {
    public var name: String
    public var kind: CredentialKind
    /// Role ARN, `op://` reference or keychain item name. Never a secret value.
    public var reference: String
    public var ttlSeconds: UInt32
    public var visibility: CredentialVisibility
    public var envVar: String?
    public var awsSourceProfile: String?
    public var awsRegion: String?
    public var id: String { name }

    public init(name: String, kind: CredentialKind, reference: String, ttlSeconds: UInt32 = 900,
                visibility: CredentialVisibility = .helperOnly, envVar: String? = nil,
                awsSourceProfile: String? = nil, awsRegion: String? = nil) {
        self.name = name; self.kind = kind; self.reference = reference; self.ttlSeconds = ttlSeconds
        self.visibility = visibility; self.envVar = envVar; self.awsSourceProfile = awsSourceProfile
        self.awsRegion = awsRegion
    }
    enum CodingKeys: String, CodingKey {
        case name, kind, reference, ttlSeconds = "ttl_seconds", visibility, envVar = "env_var"
        case awsSourceProfile = "aws_source_profile", awsRegion = "aws_region"
    }
}

public struct AgentHost: Codable, Sendable, Equatable, Hashable, Identifiable {
    public var name: String
    public var sshTarget: String
    public var daemonVersion: String?
    public var status: HostStatus
    public var id: String { name }
    public init(name: String, sshTarget: String, daemonVersion: String? = nil, status: HostStatus) {
        self.name = name; self.sshTarget = sshTarget; self.daemonVersion = daemonVersion; self.status = status
    }
    enum CodingKeys: String, CodingKey {
        case name, sshTarget = "ssh_target", daemonVersion = "daemon_version", status
    }
}

public struct RepoConfig: Codable, Sendable, Equatable, Hashable, Identifiable {
    public var path: String
    public var defaultBaseBranch: String
    public var defaultAgent: AgentKind
    public var defaultPolicy: String
    public var worktreeRoot: String
    public var id: String { path }
    public init(path: String, defaultBaseBranch: String = "main", defaultAgent: AgentKind = .claude,
                defaultPolicy: String = "balanced", worktreeRoot: String) {
        self.path = path; self.defaultBaseBranch = defaultBaseBranch; self.defaultAgent = defaultAgent
        self.defaultPolicy = defaultPolicy; self.worktreeRoot = worktreeRoot
    }
    enum CodingKeys: String, CodingKey {
        case path, defaultBaseBranch = "default_base_branch", defaultAgent = "default_agent"
        case defaultPolicy = "default_policy", worktreeRoot = "worktree_root"
    }
}

public struct Note: Codable, Sendable, Equatable, Hashable, Identifiable {
    public var id: String
    public var sessionId: String
    public var kind: NoteKind
    public var body: String
    public var exported: Bool
    public var createdAt: Date
    public init(id: String, sessionId: String, kind: NoteKind, body: String, exported: Bool = false, createdAt: Date = Date()) {
        self.id = id; self.sessionId = sessionId; self.kind = kind; self.body = body
        self.exported = exported; self.createdAt = createdAt
    }
    enum CodingKeys: String, CodingKey {
        case id, sessionId = "session_id", kind, body, exported, createdAt = "created_at"
    }
}

public struct RuleFile: Codable, Sendable, Equatable, Hashable, Identifiable {
    public var scope: RuleScope
    public var path: String
    /// CLI that reads this file: CLAUDE.md for Claude, AGENTS.md for Codex.
    public var agent: AgentKind
    public var content: String
    public var id: String { "\(agent.rawValue):\(path)" }
    public init(scope: RuleScope, path: String, agent: AgentKind, content: String) {
        self.scope = scope; self.path = path; self.agent = agent; self.content = content
    }
}

public struct FinishSteps: Codable, Sendable, Equatable, Hashable {
    public var openDraftPr = true
    public var commentBack = true
    public var removeWorktree = true
    public var exportToObsidian = false
    public init() {}
    enum CodingKeys: String, CodingKey {
        case openDraftPr = "open_draft_pr", commentBack = "comment_back"
        case removeWorktree = "remove_worktree", exportToObsidian = "export_to_obsidian"
    }
    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: CodingKeys.self)
        openDraftPr = try c.decodeIfPresent(Bool.self, forKey: .openDraftPr) ?? true
        commentBack = try c.decodeIfPresent(Bool.self, forKey: .commentBack) ?? true
        removeWorktree = try c.decodeIfPresent(Bool.self, forKey: .removeWorktree) ?? true
        exportToObsidian = try c.decodeIfPresent(Bool.self, forKey: .exportToObsidian) ?? false
    }
}

public struct CoreSettings: Codable, Sendable, Equatable, Hashable {
    public var pollIntervalSeconds: UInt64 = 120
    public var jiraBaseUrl = ""
    public var jiraEmail = ""
    public var jiraJql = "assignee = currentUser() AND statusCategory != Done"
    public var slackTriggerEmoji = "robot_face"
    public var enabledSources: [SourceKind] = []
    public var defaultAgent: AgentKind = .claude
    public var defaultPolicy = "balanced"
    public var planFirstSourced = true
    public var planFirstBlank = false
    public var scratchRoot = "~/switchyard/scratch"
    public var graduateRoot = "~/IdeaProjects"
    public var finishDefaults = FinishSteps()
    public var obsidianExportDir = ""
    public init() {}
    enum CodingKeys: String, CodingKey {
        case pollIntervalSeconds = "poll_interval_seconds", jiraBaseUrl = "jira_base_url", jiraEmail = "jira_email"
        case jiraJql = "jira_jql", slackTriggerEmoji = "slack_trigger_emoji", enabledSources = "enabled_sources"
        case defaultAgent = "default_agent", defaultPolicy = "default_policy"
        case planFirstSourced = "plan_first_sourced", planFirstBlank = "plan_first_blank"
        case scratchRoot = "scratch_root", graduateRoot = "graduate_root", finishDefaults = "finish_defaults"
        case obsidianExportDir = "obsidian_export_dir"
    }
    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: CodingKeys.self)
        let def = CoreSettings()
        pollIntervalSeconds = try c.decodeIfPresent(UInt64.self, forKey: .pollIntervalSeconds) ?? def.pollIntervalSeconds
        jiraBaseUrl = try c.decodeIfPresent(String.self, forKey: .jiraBaseUrl) ?? def.jiraBaseUrl
        jiraEmail = try c.decodeIfPresent(String.self, forKey: .jiraEmail) ?? def.jiraEmail
        jiraJql = try c.decodeIfPresent(String.self, forKey: .jiraJql) ?? def.jiraJql
        slackTriggerEmoji = try c.decodeIfPresent(String.self, forKey: .slackTriggerEmoji) ?? def.slackTriggerEmoji
        enabledSources = try c.decodeIfPresent([SourceKind].self, forKey: .enabledSources) ?? def.enabledSources
        defaultAgent = try c.decodeIfPresent(AgentKind.self, forKey: .defaultAgent) ?? def.defaultAgent
        defaultPolicy = try c.decodeIfPresent(String.self, forKey: .defaultPolicy) ?? def.defaultPolicy
        planFirstSourced = try c.decodeIfPresent(Bool.self, forKey: .planFirstSourced) ?? def.planFirstSourced
        planFirstBlank = try c.decodeIfPresent(Bool.self, forKey: .planFirstBlank) ?? def.planFirstBlank
        scratchRoot = try c.decodeIfPresent(String.self, forKey: .scratchRoot) ?? def.scratchRoot
        graduateRoot = try c.decodeIfPresent(String.self, forKey: .graduateRoot) ?? def.graduateRoot
        finishDefaults = try c.decodeIfPresent(FinishSteps.self, forKey: .finishDefaults) ?? def.finishDefaults
        obsidianExportDir = try c.decodeIfPresent(String.self, forKey: .obsidianExportDir) ?? def.obsidianExportDir
    }
}

// MARK: - Events and request parameters (crates/proto/src/rpc.rs)

public enum Event: Codable, Sendable, Equatable {
    case sessionChanged(Session)
    case sessionRemoved(id: String)
    case approvalRequested(Approval)
    case approvalDecided(Approval)
    case inboxChanged(unseen: UInt32)
    case hostChanged(AgentHost)
    case notice(kind: NoticeKind, title: String, body: String, sessionId: String?)

    enum TypeKey: String, CodingKey { case type, data }
    struct RemovedData: Codable { var id: String }
    struct InboxData: Codable { var unseen: UInt32 }
    struct NoticeData: Codable {
        var kind: NoticeKind; var title: String; var body: String; var sessionId: String?
        enum CodingKeys: String, CodingKey { case kind, title, body, sessionId = "session_id" }
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: TypeKey.self)
        let type = try c.decode(String.self, forKey: .type)
        switch type {
        case "session_changed": self = .sessionChanged(try c.decode(Session.self, forKey: .data))
        case "session_removed": self = .sessionRemoved(id: try c.decode(RemovedData.self, forKey: .data).id)
        case "approval_requested": self = .approvalRequested(try c.decode(Approval.self, forKey: .data))
        case "approval_decided": self = .approvalDecided(try c.decode(Approval.self, forKey: .data))
        case "inbox_changed": self = .inboxChanged(unseen: try c.decode(InboxData.self, forKey: .data).unseen)
        case "host_changed": self = .hostChanged(try c.decode(AgentHost.self, forKey: .data))
        case "notice":
            let n = try c.decode(NoticeData.self, forKey: .data)
            self = .notice(kind: n.kind, title: n.title, body: n.body, sessionId: n.sessionId)
        default:
            throw DecodingError.dataCorruptedError(forKey: .type, in: c, debugDescription: "Unknown event \(type)")
        }
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: TypeKey.self)
        switch self {
        case .sessionChanged(let s): try c.encode("session_changed", forKey: .type); try c.encode(s, forKey: .data)
        case .sessionRemoved(let id): try c.encode("session_removed", forKey: .type); try c.encode(RemovedData(id: id), forKey: .data)
        case .approvalRequested(let a): try c.encode("approval_requested", forKey: .type); try c.encode(a, forKey: .data)
        case .approvalDecided(let a): try c.encode("approval_decided", forKey: .type); try c.encode(a, forKey: .data)
        case .inboxChanged(let n): try c.encode("inbox_changed", forKey: .type); try c.encode(InboxData(unseen: n), forKey: .data)
        case .hostChanged(let h): try c.encode("host_changed", forKey: .type); try c.encode(h, forKey: .data)
        case .notice(let kind, let title, let body, let sid):
            try c.encode("notice", forKey: .type)
            try c.encode(NoticeData(kind: kind, title: title, body: body, sessionId: sid), forKey: .data)
        }
    }
}

public enum WorkspaceRequest: Codable, Sendable, Equatable, Hashable {
    case worktree(repoPath: String, branch: String?, baseBranch: String?)
    case folder(path: String)
    case scratch

    enum CodingKeys: String, CodingKey { case kind, repoPath = "repo_path", branch, baseBranch = "base_branch", path }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        switch try c.decode(String.self, forKey: .kind) {
        case "worktree":
            self = .worktree(repoPath: try c.decode(String.self, forKey: .repoPath),
                             branch: try c.decodeIfPresent(String.self, forKey: .branch),
                             baseBranch: try c.decodeIfPresent(String.self, forKey: .baseBranch))
        case "folder": self = .folder(path: try c.decode(String.self, forKey: .path))
        case "scratch": self = .scratch
        default: throw DecodingError.dataCorruptedError(forKey: .kind, in: c, debugDescription: "Unknown workspace kind")
        }
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        switch self {
        case .worktree(let repo, let branch, let base):
            try c.encode("worktree", forKey: .kind)
            try c.encode(repo, forKey: .repoPath)
            try c.encodeIfPresent(branch, forKey: .branch)
            try c.encodeIfPresent(base, forKey: .baseBranch)
        case .folder(let path): try c.encode("folder", forKey: .kind); try c.encode(path, forKey: .path)
        case .scratch: try c.encode("scratch", forKey: .kind)
        }
    }
}

public struct CreateSession: Codable, Sendable, Equatable {
    public var name: String?
    public var workspace: WorkspaceRequest
    public var sourceItemId: String?
    public var agent: AgentKind?
    public var policy: String?
    public var host: String?
    public var firstPrompt: String?
    public var planFirst: Bool?
    public var overrides: CapabilityMap<RuleMode>

    public init(name: String? = nil, workspace: WorkspaceRequest, sourceItemId: String? = nil, agent: AgentKind? = nil,
                policy: String? = nil, host: String? = nil, firstPrompt: String? = nil, planFirst: Bool? = nil,
                overrides: CapabilityMap<RuleMode> = .init()) {
        self.name = name; self.workspace = workspace; self.sourceItemId = sourceItemId; self.agent = agent
        self.policy = policy; self.host = host; self.firstPrompt = firstPrompt; self.planFirst = planFirst
        self.overrides = overrides
    }
    enum CodingKeys: String, CodingKey {
        case name, workspace, sourceItemId = "source_item_id", agent, policy, host
        case firstPrompt = "first_prompt", planFirst = "plan_first", overrides
    }
}

public struct DecideApproval: Codable, Sendable, Equatable {
    public var id: String
    public var decision: ApprovalDecision
    public var answeredFrom: AnsweredFrom
    public var note: String?
    /// Required for `always`.
    public var adminToken: String?
    public init(id: String, decision: ApprovalDecision, answeredFrom: AnsweredFrom = .app, note: String? = nil, adminToken: String? = nil) {
        self.id = id; self.decision = decision; self.answeredFrom = answeredFrom; self.note = note; self.adminToken = adminToken
    }
    enum CodingKeys: String, CodingKey {
        case id, decision, answeredFrom = "answered_from", note, adminToken = "admin_token"
    }
}
