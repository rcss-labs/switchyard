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
    /// The CLI asks something Core cannot see (trust dialog, login): answered in the terminal.
    case terminal
    /// Stopped in the middle of its work; waits for Continue.
    case interrupted
    /// A reason from a newer Core. Shown as plain "waiting".
    case unknown

    public init(from decoder: Decoder) throws {
        let raw = try decoder.singleValueContainer().decode(String.self)
        self = WaitingReason(rawValue: raw) ?? .unknown
    }
}

/// Who runs the agent's CLI (docs/api.md, "Direct terminal"). Global, not per client.
public enum TerminalStatus: String, Codable, Sendable, CaseIterable, Hashable {
    case none, wanted, live, elsewhere
    /// A value from a newer Core; treated like `none`.
    case unknown

    public init(from decoder: Decoder) throws {
        let raw = try decoder.singleValueContainer().decode(String.self)
        self = TerminalStatus(rawValue: raw) ?? .unknown
    }
}

public enum InterruptionCause: String, Codable, Sendable, CaseIterable, Hashable {
    case appQuit = "app_quit", terminalClosed = "terminal_closed", connection
    case coreLost = "core_lost", update, unknown

    public init(from decoder: Decoder) throws {
        let raw = try decoder.singleValueContainer().decode(String.self)
        self = InterruptionCause(rawValue: raw) ?? .unknown
    }
}

/// How an agent's last run ended without the agent being finished.
public struct Interruption: Codable, Sendable, Equatable, Hashable {
    public var cause: InterruptionCause
    /// A step may be half done: the last turn event was not a stop.
    public var wasWorking: Bool
    public var at: Date
    public init(cause: InterruptionCause, wasWorking: Bool, at: Date) { self.cause = cause; self.wasWorking = wasWorking; self.at = at }
    enum CodingKeys: String, CodingKey { case cause, wasWorking = "was_working", at }
}

public enum Capabilities {
    /// `system.ping` names it when Core offers launches and serves `runs.*`.
    public static let directTerminal = "direct_terminal"
}
public enum RuleMode: String, Codable, Sendable, CaseIterable, Hashable { case allow, ask, block }
public enum Capability: Codable, Sendable, Hashable, Comparable, CaseIterable, RawRepresentable {
    case workspaceFiles, localCommands, filesOutsideWorkspace, gitPushOwnBranch, openDraftPr, markPrReady
    case pushProtectedOrMerge, awsRead, awsWriteNonprod, awsWriteProd, terraformPlan, terraformApply
    case useCredentialHelpers, readRawSecrets, writeBackComments, networkOutsideAllowlist, installSystemPackages
    case tamperWithGuardrails
    /// A capability from a newer Core, kept by its wire name so it can still be shown and saved back.
    case other(String)

    /// The capabilities this app knows, in table order.
    public static let allCases: [Capability] = [
        .workspaceFiles, .localCommands, .filesOutsideWorkspace, .gitPushOwnBranch, .openDraftPr, .markPrReady,
        .pushProtectedOrMerge, .awsRead, .awsWriteNonprod, .awsWriteProd, .terraformPlan, .terraformApply,
        .useCredentialHelpers, .readRawSecrets, .writeBackComments, .networkOutsideAllowlist,
        .installSystemPackages, .tamperWithGuardrails,
    ]

    public init(rawValue: String) {
        self = Self.allCases.first { $0.rawValue == rawValue } ?? .other(rawValue)
    }

    public var rawValue: String {
        switch self {
        case .workspaceFiles: return "workspace_files"
        case .localCommands: return "local_commands"
        case .filesOutsideWorkspace: return "files_outside_workspace"
        case .gitPushOwnBranch: return "git_push_own_branch"
        case .openDraftPr: return "open_draft_pr"
        case .markPrReady: return "mark_pr_ready"
        case .pushProtectedOrMerge: return "push_protected_or_merge"
        case .awsRead: return "aws_read"
        case .awsWriteNonprod: return "aws_write_nonprod"
        case .awsWriteProd: return "aws_write_prod"
        case .terraformPlan: return "terraform_plan"
        case .terraformApply: return "terraform_apply"
        case .useCredentialHelpers: return "use_credential_helpers"
        case .readRawSecrets: return "read_raw_secrets"
        case .writeBackComments: return "write_back_comments"
        case .networkOutsideAllowlist: return "network_outside_allowlist"
        case .installSystemPackages: return "install_system_packages"
        case .tamperWithGuardrails: return "tamper_with_guardrails"
        case .other(let name): return name
        }
    }

    // Explicit, because the RawRepresentable defaults would call rawValue and the wire-name lookup compares cases.
    public static func == (a: Capability, b: Capability) -> Bool { a.rawValue == b.rawValue }
    public func hash(into hasher: inout Hasher) { hasher.combine(rawValue) }

    /// "Tamper with guardrails" style name; unknown wire names are made readable.
    public var displayName: String {
        switch self {
        case .tamperWithGuardrails: return "Tamper with guardrails"
        case .other(let name):
            let words = name.replacingOccurrences(of: "_", with: " ")
            return words.prefix(1).uppercased() + words.dropFirst()
        default: return knownLabel
        }
    }

    public init(from decoder: Decoder) throws { self.init(rawValue: try decoder.singleValueContainer().decode(String.self)) }
    public func encode(to encoder: Encoder) throws { var c = encoder.singleValueContainer(); try c.encode(rawValue) }

    public static func < (a: Capability, b: Capability) -> Bool {
        let ia = allCases.firstIndex(of: a) ?? Int.max, ib = allCases.firstIndex(of: b) ?? Int.max
        return ia == ib ? a.rawValue < b.rawValue : ia < ib
    }

    private var knownLabel: String {
        switch self {
        case .workspaceFiles: return "Workspace files"
        case .localCommands: return "Local commands"
        case .filesOutsideWorkspace: return "Files outside workspace"
        case .gitPushOwnBranch: return "Git push, own branch"
        case .openDraftPr: return "Open draft PR"
        case .markPrReady: return "Mark PR ready"
        case .pushProtectedOrMerge: return "Push protected branch / merge"
        case .awsRead: return "AWS read"
        case .awsWriteNonprod: return "AWS write, non-prod"
        case .awsWriteProd: return "AWS write, prod"
        case .terraformPlan: return "Terraform plan"
        case .terraformApply: return "Terraform apply"
        case .useCredentialHelpers: return "Use credential helpers"
        case .readRawSecrets: return "Read raw secrets"
        case .writeBackComments: return "Write back comments"
        case .networkOutsideAllowlist: return "Network outside allowlist"
        case .installSystemPackages: return "Install system packages"
        case .tamperWithGuardrails, .other: return rawValue
        }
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
public enum HostStatus: String, Codable, Sendable, CaseIterable, Hashable {
    /// `needsUpdate`: the Runner on that computer is too old for this Core.
    case connected, connecting, disconnected, needsUpdate = "needs_update"
    /// A state from a newer Core.
    case unknown

    public init(from decoder: Decoder) throws {
        let raw = try decoder.singleValueContainer().decode(String.self)
        self = HostStatus(rawValue: raw) ?? .unknown
    }

    public var label: String {
        switch self {
        case .connected: "Connected"
        case .connecting: "Connecting"
        case .disconnected: "Disconnected"
        case .needsUpdate: "Update Switchyard on this computer"
        case .unknown: "Unknown"
        }
    }
}
public enum NoteKind: String, Codable, Sendable, CaseIterable, Hashable { case plan, decision, summary }
public enum RuleScope: String, Codable, Sendable, CaseIterable, Hashable { case global, repo, folder }
public enum NoticeKind: String, Codable, Sendable, CaseIterable, Hashable {
    case planReady = "plan_ready", approvalNeeded = "approval_needed", agentFinished = "agent_finished"
    case agentFailed = "agent_failed", credentialsExpiring = "credentials_expiring", ssoLoginNeeded = "sso_login_needed"
    case updateAvailable = "update_available"
    /// A kind from a newer Core. Still shown as a plain notification.
    case unknown

    public init(from decoder: Decoder) throws {
        let raw = try decoder.singleValueContainer().decode(String.self)
        self = NoticeKind(rawValue: raw) ?? .unknown
    }
}

public let localHostName = "local"

/// A `BTreeMap<Capability, V>`: a JSON object keyed by capability name. Swift would encode a
/// plain `[Capability: V]` as an array, so this wrapper writes the object form. Unknown keys
/// (from a newer Core) are kept as `Capability.other`.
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
        for (k, v) in raw { out[Capability(rawValue: k)] = v }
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
    /// Models seen with no known price; their cost counts as zero, so a total with any is a lower bound.
    public var unpricedModels: [String] = []
    public init() {}
    enum CodingKeys: String, CodingKey {
        case inputTokens = "input_tokens", outputTokens = "output_tokens"
        case cacheReadTokens = "cache_read_tokens", cacheWriteTokens = "cache_write_tokens"
        case estimatedCostUsd = "estimated_cost_usd", unpricedModels = "unpriced_models"
    }
    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: CodingKeys.self)
        inputTokens = try c.decodeIfPresent(UInt64.self, forKey: .inputTokens) ?? 0
        outputTokens = try c.decodeIfPresent(UInt64.self, forKey: .outputTokens) ?? 0
        cacheReadTokens = try c.decodeIfPresent(UInt64.self, forKey: .cacheReadTokens) ?? 0
        cacheWriteTokens = try c.decodeIfPresent(UInt64.self, forKey: .cacheWriteTokens) ?? 0
        estimatedCostUsd = try c.decodeIfPresent(Double.self, forKey: .estimatedCostUsd) ?? 0
        unpricedModels = try c.decodeIfPresent([String].self, forKey: .unpricedModels) ?? []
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
    public var policy: String
    public var overrides: CapabilityMap<RuleMode> = .init()
    public var state: SessionState
    public var waitingReason: WaitingReason?
    public var prUrl: String?
    public var createdAt: Date
    public var endedAt: Date?
    public var usage: TokenUsage = .init()
    /// Why the agent is `failed`, in full.
    public var failureReason: String?
    /// What this agent's sandbox on this platform does not cover.
    public var knownGaps: [String] = []
    /// Repository hooks and MCP servers that run outside the policy.
    public var outsidePolicy: [String] = []
    /// Git LFS files are pointer placeholders in this workspace.
    public var usesLfs = false
    /// The repository has hooks that need the owner's consent before the agent starts.
    public var needsProjectConsent = false
    /// Project files that cannot be shown, with the reason. While not empty, trust is never offered.
    public var unreviewableFiles: [String] = []
    /// Started plan-first: nothing may be written until the owner approves the plan.
    public var planFirst = false
    public var planApproved = false
    /// Claude Code was started so the owner can follow and steer it from claude.ai or the Claude app. False from an older Core.
    public var remoteControl = false
    /// Who runs the agent's CLI. `none` from a Core that does not know the field.
    public var terminal: TerminalStatus = .none
    public var interruption: Interruption?
    /// The last message of the agent's most recent turn, kept after it ended.
    public var lastMessage: String?
    /// When the last hook event arrived.
    public var lastEventAt: Date?

    /// The session without what changes with every event of the agent.
    var ignoringActivity: Session { var s = self; s.lastEventAt = nil; s.lastMessage = nil; return s }
    /// Folders the owner opened for this session besides its workspace. Absent from an older Core.
    public var extraFolders: [String] = []
    /// Names of the other running agents that already have this agent's folder. Information only; absent from an older Core.
    public var otherAgents: [String] = []

    /// Whether "Allow and start" may be offered; Core refuses it when files could not be reviewed.
    public var canTrustProjectSettings: Bool { unreviewableFiles.isEmpty }
    /// The plan gate is closed: the plan's Approve stays reachable whatever the state.
    public var planNeedsApproval: Bool { planFirst && !planApproved && state != .done && state != .review }

    public init(id: String, name: String, sourceItemId: String? = nil, agent: AgentKind = .claude,
                host: String = localHostName, workspaceKind: WorkspaceKind = .worktree, path: String = "",
                repoPath: String? = nil, branch: String? = nil, baseBranch: String? = nil,
                graduatedTo: String? = nil, policy: String = "balanced",
                overrides: CapabilityMap<RuleMode> = .init(), state: SessionState = .running,
                waitingReason: WaitingReason? = nil, prUrl: String? = nil, createdAt: Date = Date(),
                endedAt: Date? = nil, usage: TokenUsage = .init(), failureReason: String? = nil, knownGaps: [String] = [],
                outsidePolicy: [String] = [], usesLfs: Bool = false, needsProjectConsent: Bool = false,
                unreviewableFiles: [String] = [], planFirst: Bool = false, planApproved: Bool = false, remoteControl: Bool = false,
                terminal: TerminalStatus = .none, interruption: Interruption? = nil, lastMessage: String? = nil, lastEventAt: Date? = nil,
                extraFolders: [String] = [], otherAgents: [String] = []) {
        self.terminal = terminal; self.interruption = interruption; self.lastMessage = lastMessage; self.lastEventAt = lastEventAt
        self.extraFolders = extraFolders; self.otherAgents = otherAgents
        self.unreviewableFiles = unreviewableFiles; self.planFirst = planFirst; self.planApproved = planApproved; self.remoteControl = remoteControl
        self.failureReason = failureReason; self.knownGaps = knownGaps; self.outsidePolicy = outsidePolicy
        self.usesLfs = usesLfs; self.needsProjectConsent = needsProjectConsent
        self.id = id; self.name = name; self.sourceItemId = sourceItemId; self.agent = agent; self.host = host
        self.workspaceKind = workspaceKind; self.path = path; self.repoPath = repoPath; self.branch = branch
        self.baseBranch = baseBranch; self.graduatedTo = graduatedTo
        self.policy = policy; self.overrides = overrides; self.state = state; self.waitingReason = waitingReason
        self.prUrl = prUrl; self.createdAt = createdAt; self.endedAt = endedAt; self.usage = usage
    }

    enum CodingKeys: String, CodingKey {
        case id, name, sourceItemId = "source_item_id", agent, host, workspaceKind = "workspace_kind", path
        case repoPath = "repo_path", branch, baseBranch = "base_branch", graduatedTo = "graduated_to"
        case policy, overrides, state, waitingReason = "waiting_reason"
        case prUrl = "pr_url", createdAt = "created_at", endedAt = "ended_at", usage
        case failureReason = "failure_reason", knownGaps = "known_gaps", outsidePolicy = "outside_policy"
        case usesLfs = "uses_lfs", needsProjectConsent = "needs_project_consent"
        case unreviewableFiles = "unreviewable_files", planFirst = "plan_first", planApproved = "plan_approved", remoteControl = "remote_control"
        case terminal, interruption, lastMessage = "last_message", lastEventAt = "last_event_at"
        case extraFolders = "extra_folders", otherAgents = "other_agents"
    }
    public func encode(to e: Encoder) throws {
        var c = e.container(keyedBy: CodingKeys.self)
        try c.encode(id, forKey: .id); try c.encode(name, forKey: .name)
        try c.encodeIfPresent(sourceItemId, forKey: .sourceItemId)
        try c.encode(agent, forKey: .agent); try c.encode(host, forKey: .host)
        try c.encode(workspaceKind, forKey: .workspaceKind); try c.encode(path, forKey: .path)
        try c.encodeIfPresent(repoPath, forKey: .repoPath); try c.encodeIfPresent(branch, forKey: .branch)
        try c.encodeIfPresent(baseBranch, forKey: .baseBranch); try c.encodeIfPresent(graduatedTo, forKey: .graduatedTo)
        try c.encode(policy, forKey: .policy)
        try c.encode(overrides, forKey: .overrides); try c.encode(state, forKey: .state)
        try c.encodeIfPresent(waitingReason, forKey: .waitingReason); try c.encodeIfPresent(prUrl, forKey: .prUrl)
        try c.encode(createdAt, forKey: .createdAt); try c.encodeIfPresent(endedAt, forKey: .endedAt)
        try c.encode(usage, forKey: .usage)
        try c.encodeIfPresent(failureReason, forKey: .failureReason)
        try c.encode(knownGaps, forKey: .knownGaps); try c.encode(outsidePolicy, forKey: .outsidePolicy)
        try c.encode(usesLfs, forKey: .usesLfs); try c.encode(needsProjectConsent, forKey: .needsProjectConsent)
        try c.encode(unreviewableFiles, forKey: .unreviewableFiles)
        try c.encode(planFirst, forKey: .planFirst); try c.encode(planApproved, forKey: .planApproved)
        if remoteControl { try c.encode(remoteControl, forKey: .remoteControl) }
        if terminal != .none { try c.encode(terminal, forKey: .terminal) }
        try c.encodeIfPresent(interruption, forKey: .interruption)
        try c.encodeIfPresent(lastMessage, forKey: .lastMessage)
        try c.encodeIfPresent(lastEventAt, forKey: .lastEventAt)
        if !extraFolders.isEmpty { try c.encode(extraFolders, forKey: .extraFolders) }
        if !otherAgents.isEmpty { try c.encode(otherAgents, forKey: .otherAgents) }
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
        policy = try c.decode(String.self, forKey: .policy)
        overrides = try c.decodeIfPresent(CapabilityMap<RuleMode>.self, forKey: .overrides) ?? .init()
        state = try c.decode(SessionState.self, forKey: .state)
        waitingReason = try c.decodeIfPresent(WaitingReason.self, forKey: .waitingReason)
        prUrl = try c.decodeIfPresent(String.self, forKey: .prUrl)
        createdAt = try c.decode(Date.self, forKey: .createdAt)
        endedAt = try c.decodeIfPresent(Date.self, forKey: .endedAt)
        usage = try c.decodeIfPresent(TokenUsage.self, forKey: .usage) ?? .init()
        failureReason = (try? c.decodeIfPresent(String.self, forKey: .failureReason)) ?? nil
        knownGaps = (try? c.decodeIfPresent([String].self, forKey: .knownGaps)) ?? []
        outsidePolicy = (try? c.decodeIfPresent([String].self, forKey: .outsidePolicy)) ?? []
        usesLfs = (try? c.decodeIfPresent(Bool.self, forKey: .usesLfs)) ?? false
        needsProjectConsent = (try? c.decodeIfPresent(Bool.self, forKey: .needsProjectConsent)) ?? false
        unreviewableFiles = (try? c.decodeIfPresent([String].self, forKey: .unreviewableFiles)) ?? []
        planFirst = (try? c.decodeIfPresent(Bool.self, forKey: .planFirst)) ?? false
        planApproved = (try? c.decodeIfPresent(Bool.self, forKey: .planApproved)) ?? false
        remoteControl = (try? c.decodeIfPresent(Bool.self, forKey: .remoteControl)) ?? false
        terminal = (try? c.decodeIfPresent(TerminalStatus.self, forKey: .terminal)) ?? .none
        interruption = (try? c.decodeIfPresent(Interruption.self, forKey: .interruption)) ?? nil
        lastMessage = (try? c.decodeIfPresent(String.self, forKey: .lastMessage)) ?? nil
        lastEventAt = (try? c.decodeIfPresent(Date.self, forKey: .lastEventAt)) ?? nil
        extraFolders = (try? c.decodeIfPresent([String].self, forKey: .extraFolders)) ?? []
        otherAgents = (try? c.decodeIfPresent([String].self, forKey: .otherAgents)) ?? []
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
    /// Exact MCP tool names, or a server prefix ending in `*`.
    public var mcpAllowlist: [String] = []
    public var id: String { name }

    public init(name: String, rules: CapabilityMap<CapabilityRule> = .init(), networkAllowlist: [String] = [],
                protectedBranches: [String] = [], prodAwsProfiles: [String] = [], credentialBindings: [String] = [], mcpAllowlist: [String] = []) {
        self.mcpAllowlist = mcpAllowlist
        self.name = name; self.rules = rules; self.networkAllowlist = networkAllowlist
        self.protectedBranches = protectedBranches; self.prodAwsProfiles = prodAwsProfiles
        self.credentialBindings = credentialBindings
    }
    enum CodingKeys: String, CodingKey {
        case name, rules, networkAllowlist = "network_allowlist", protectedBranches = "protected_branches"
        case prodAwsProfiles = "prod_aws_profiles", credentialBindings = "credential_bindings", mcpAllowlist = "mcp_allowlist"
    }
    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: CodingKeys.self)
        name = try c.decode(String.self, forKey: .name)
        rules = try c.decode(CapabilityMap<CapabilityRule>.self, forKey: .rules)
        networkAllowlist = try c.decodeIfPresent([String].self, forKey: .networkAllowlist) ?? []
        protectedBranches = try c.decodeIfPresent([String].self, forKey: .protectedBranches) ?? []
        prodAwsProfiles = try c.decodeIfPresent([String].self, forKey: .prodAwsProfiles) ?? []
        credentialBindings = try c.decodeIfPresent([String].self, forKey: .credentialBindings) ?? []
        mcpAllowlist = (try? c.decodeIfPresent([String].self, forKey: .mcpAllowlist)) ?? []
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
    /// Other gated parts of the same command. Allow covers all of them.
    public var also: [AlsoGated] = []
    /// What approving really opens, in words for the owner (network approvals).
    public var warning: String?
    /// The folder approving would open for the rest of the session. Set by Core; absent from an older Core.
    public var folder: ApprovalFolder?
    public var isPending: Bool { decision == nil }

    public init(id: String, sessionId: String, capability: Capability, detail: String, requestedAt: Date = Date(),
                decision: ApprovalDecision? = nil, answeredFrom: AnsweredFrom? = nil, note: String? = nil,
                decidedAt: Date? = nil, also: [AlsoGated] = [], warning: String? = nil, folder: ApprovalFolder? = nil) {
        self.also = also; self.warning = warning; self.folder = folder
        self.id = id; self.sessionId = sessionId; self.capability = capability; self.detail = detail
        self.requestedAt = requestedAt; self.decision = decision; self.answeredFrom = answeredFrom
        self.note = note; self.decidedAt = decidedAt
    }
    enum CodingKeys: String, CodingKey {
        case id, sessionId = "session_id", capability, detail, requestedAt = "requested_at", decision
        case answeredFrom = "answered_from", note, decidedAt = "decided_at", also, warning, folder
    }
    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: CodingKeys.self)
        id = try c.decode(String.self, forKey: .id)
        sessionId = try c.decode(String.self, forKey: .sessionId)
        capability = try c.decode(Capability.self, forKey: .capability)
        detail = try c.decode(String.self, forKey: .detail)
        requestedAt = try c.decode(Date.self, forKey: .requestedAt)
        decision = try c.decodeIfPresent(ApprovalDecision.self, forKey: .decision)
        answeredFrom = try c.decodeIfPresent(AnsweredFrom.self, forKey: .answeredFrom)
        note = try c.decodeIfPresent(String.self, forKey: .note)
        decidedAt = try c.decodeIfPresent(Date.self, forKey: .decidedAt)
        warning = (try? c.decodeIfPresent(String.self, forKey: .warning)) ?? nil
        folder = (try? c.decodeIfPresent(ApprovalFolder.self, forKey: .folder)) ?? nil
        also = ((try? c.decodeIfPresent([LossyAlso].self, forKey: .also)) ?? nil)?.compactMap(\.value) ?? []
    }
}

/// A folder an approval would open for the session. Every field is outside text: show it as plain text.
public struct ApprovalFolder: Codable, Sendable, Equatable, Hashable {
    public var path: String
    public var name: String
    public var isRepo: Bool
    public var dirty: Bool
    public var shownPath: String? = nil
    public var access: String? = nil
    public var about: String? = nil
    public var otherAgents: [String] = []
    public var onlyWholeFolder = false
    public init(path: String, name: String, isRepo: Bool = true, dirty: Bool = false, shownPath: String? = nil, access: String? = nil,
                about: String? = nil, otherAgents: [String] = [], onlyWholeFolder: Bool = false) {
        self.path = path; self.name = name; self.isRepo = isRepo; self.dirty = dirty
        self.shownPath = shownPath; self.access = access; self.about = about; self.otherAgents = otherAgents; self.onlyWholeFolder = onlyWholeFolder
    }
    enum CodingKeys: String, CodingKey {
        case path, name, isRepo = "is_repo", dirty, shownPath = "shown_path", access, about, otherAgents = "other_agents", onlyWholeFolder = "only_whole_folder"
    }
    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: CodingKeys.self)
        path = try c.decode(String.self, forKey: .path)
        name = try c.decode(String.self, forKey: .name)
        isRepo = (try? c.decodeIfPresent(Bool.self, forKey: .isRepo)) ?? false
        dirty = (try? c.decodeIfPresent(Bool.self, forKey: .dirty)) ?? false
        shownPath = (try? c.decodeIfPresent(String.self, forKey: .shownPath)) ?? nil
        access = (try? c.decodeIfPresent(String.self, forKey: .access)) ?? nil
        about = (try? c.decodeIfPresent(String.self, forKey: .about)) ?? nil
        otherAgents = (try? c.decodeIfPresent([String].self, forKey: .otherAgents)) ?? []
        onlyWholeFolder = (try? c.decodeIfPresent(Bool.self, forKey: .onlyWholeFolder)) ?? false
    }
}

public struct AlsoGated: Codable, Sendable, Equatable, Hashable {
    public var capability: Capability
    public var detail: String
    public init(capability: Capability, detail: String = "") { self.capability = capability; self.detail = detail }
    enum CodingKeys: String, CodingKey { case capability, detail }
    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: CodingKeys.self)
        capability = try c.decode(Capability.self, forKey: .capability)
        detail = try c.decodeIfPresent(String.self, forKey: .detail) ?? ""
    }
}

/// Skips entries that are not shaped like AlsoGated instead of failing the whole approval.
private struct LossyAlso: Decodable {
    let value: AlsoGated?
    init(from d: Decoder) throws { value = try? AlsoGated(from: d) }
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
    /// Only for `needs_update`: what the owner runs on this Mac, as Core sends it.
    public var updateCommand: String?
    /// The `claude` and `codex` the owner chose there; empty: found automatically. Nil: this Core cannot choose them.
    public var claudePath: String?
    public var codexPath: String?
    public var id: String { name }
    public init(name: String, sshTarget: String, daemonVersion: String? = nil, status: HostStatus, updateCommand: String? = nil,
                claudePath: String? = nil, codexPath: String? = nil) {
        self.name = name; self.sshTarget = sshTarget; self.daemonVersion = daemonVersion; self.status = status; self.updateCommand = updateCommand
        self.claudePath = claudePath; self.codexPath = codexPath
    }
    enum CodingKeys: String, CodingKey {
        case name, sshTarget = "ssh_target", daemonVersion = "daemon_version", status, updateCommand = "update_command"
        case claudePath = "claude_path", codexPath = "codex_path"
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
    public var sandboxAgents = true
    public var checkForUpdates = true
    /// Full path of `claude` / `codex` on this computer (`~/` allowed). Empty: found automatically.
    public var claudePath = ""
    public var codexPath = ""
    /// Ask Claude Code or Codex which repository a new agent needs. Sends the ticket's text and the repositories' names, origins and short descriptions.
    public var suggestWorkspace = true
    /// New Claude Code agents can be followed and steered from claude.ai and the Claude app. nil from an older Core,
    /// which does not know the setting: the switch is then not shown and nothing is sent.
    public var remoteControl: Bool?
    public init() {}
    enum CodingKeys: String, CodingKey {
        case pollIntervalSeconds = "poll_interval_seconds", jiraBaseUrl = "jira_base_url", jiraEmail = "jira_email"
        case jiraJql = "jira_jql", slackTriggerEmoji = "slack_trigger_emoji", enabledSources = "enabled_sources"
        case defaultAgent = "default_agent", defaultPolicy = "default_policy"
        case planFirstSourced = "plan_first_sourced", planFirstBlank = "plan_first_blank"
        case scratchRoot = "scratch_root", graduateRoot = "graduate_root", finishDefaults = "finish_defaults"
        case obsidianExportDir = "obsidian_export_dir", sandboxAgents = "sandbox_agents", checkForUpdates = "check_for_updates"
        case claudePath = "claude_path", codexPath = "codex_path", suggestWorkspace = "suggest_workspace"
        case remoteControl = "remote_control"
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
        sandboxAgents = try c.decodeIfPresent(Bool.self, forKey: .sandboxAgents) ?? def.sandboxAgents
        checkForUpdates = try c.decodeIfPresent(Bool.self, forKey: .checkForUpdates) ?? def.checkForUpdates
        claudePath = try c.decodeIfPresent(String.self, forKey: .claudePath) ?? def.claudePath
        codexPath = try c.decodeIfPresent(String.self, forKey: .codexPath) ?? def.codexPath
        suggestWorkspace = (try? c.decodeIfPresent(Bool.self, forKey: .suggestWorkspace)) ?? def.suggestWorkspace
        remoteControl = (try? c.decodeIfPresent(Bool.self, forKey: .remoteControl)) ?? nil
    }
}

// MARK: - Agent programs (docs/api.md, "Finding the agent programs")

public enum ProgramSource: String, Codable, Sendable, Equatable, Hashable {
    /// The owner set its path.
    case setting
    /// Found through the owner's shell.
    case found
    case missing

    /// A source from a newer Core counts as missing, so the owner is asked to choose.
    public init(from decoder: Decoder) throws {
        let raw = (try? decoder.singleValueContainer().decode(String.self)) ?? ""
        self = ProgramSource(rawValue: raw) ?? .missing
    }
}

/// One entry of `agents.programs`: which `claude` or `codex` is in use, on this computer.
public struct AgentProgram: Codable, Sendable, Equatable, Hashable {
    public var agent: AgentKind
    public var source: ProgramSource
    public var path: String?
    /// Why it cannot be started, in the owner's words. Plain text.
    public var problem: String?
    public init(agent: AgentKind, source: ProgramSource, path: String? = nil, problem: String? = nil) {
        self.agent = agent; self.source = source; self.path = path; self.problem = problem
    }
}

extension Session {
    /// The agent failed because its program was not found or the path set for it stopped working.
    public var failedForMissingProgram: Bool {
        guard state == .failed, let reason = failureReason else { return false }
        return reason.hasPrefix("claude was not found") || reason.hasPrefix("codex was not found") || reason.contains("in Settings")
    }
}

// MARK: - Updates (docs/api.md, "Updates")

/// What the updater is doing. A phase from a newer Core counts as idle.
public enum UpdatePhase: String, Codable, Sendable, Equatable, Hashable {
    case idle, checking, downloading, installing

    public init(from decoder: Decoder) throws {
        let raw = (try? decoder.singleValueContainer().decode(String.self)) ?? ""
        self = UpdatePhase(rawValue: raw) ?? .idle
    }
}

/// A release newer than the installed one. `notes` is untrusted Markdown.
public struct AvailableUpdate: Codable, Sendable, Equatable, Hashable {
    public var version: String
    public var notes: String
    public var url: String
    public var publishedAt: Date?
    public var size: UInt64
    enum CodingKeys: String, CodingKey { case version, notes, url, publishedAt = "published_at", size }

    public init(version: String, notes: String = "", url: String = "", publishedAt: Date? = nil, size: UInt64 = 0) {
        self.version = version; self.notes = notes; self.url = url; self.publishedAt = publishedAt; self.size = size
    }
    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: CodingKeys.self)
        version = try c.decode(String.self, forKey: .version)
        notes = (try? c.decodeIfPresent(String.self, forKey: .notes)) ?? ""
        url = (try? c.decodeIfPresent(String.self, forKey: .url)) ?? ""
        publishedAt = try? c.decodeIfPresent(Date.self, forKey: .publishedAt)
        size = (try? c.decodeIfPresent(UInt64.self, forKey: .size)) ?? 0
    }
}

public struct UpdateStatus: Codable, Sendable, Equatable, Hashable {
    /// Version of the running Core.
    public var currentVersion: String
    public var phase: UpdatePhase
    public var available: AvailableUpdate?
    /// Percent, while downloading.
    public var progress: Int?
    public var error: String?
    /// Why this copy cannot update itself. Shown instead of "Update Now".
    public var blocker: String?
    public var lastChecked: Date?
    enum CodingKeys: String, CodingKey {
        case currentVersion = "current_version", phase, available, progress, error, blocker, lastChecked = "last_checked"
    }

    public init(currentVersion: String, phase: UpdatePhase = .idle, available: AvailableUpdate? = nil, progress: Int? = nil,
                error: String? = nil, blocker: String? = nil, lastChecked: Date? = nil) {
        self.currentVersion = currentVersion; self.phase = phase; self.available = available; self.progress = progress
        self.error = error; self.blocker = blocker; self.lastChecked = lastChecked
    }
    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: CodingKeys.self)
        currentVersion = (try? c.decodeIfPresent(String.self, forKey: .currentVersion)) ?? ""
        phase = (try? c.decodeIfPresent(UpdatePhase.self, forKey: .phase)) ?? .idle
        available = try? c.decodeIfPresent(AvailableUpdate.self, forKey: .available)
        progress = try? c.decodeIfPresent(Int.self, forKey: .progress)
        error = try? c.decodeIfPresent(String.self, forKey: .error)
        blocker = try? c.decodeIfPresent(String.self, forKey: .blocker)
        lastChecked = try? c.decodeIfPresent(Date.self, forKey: .lastChecked)
    }
}

/// A session `sessions.remove` left on the list, with Core's reason in plain words.
public struct KeptSession: Codable, Sendable, Equatable, Hashable {
    public var id: String
    public var reason: String
    public init(id: String, reason: String) { self.id = id; self.reason = reason }
}

/// The answer of `sessions.remove`.
public struct RemoveSessionsResult: Codable, Sendable, Equatable {
    public var removed: [String]
    public var kept: [KeptSession]
    public init(removed: [String] = [], kept: [KeptSession] = []) { self.removed = removed; self.kept = kept }
    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: CodingKeys.self)
        removed = try c.decodeIfPresent([String].self, forKey: .removed) ?? []
        kept = try c.decodeIfPresent([KeptSession].self, forKey: .kept) ?? []
    }
    enum CodingKeys: String, CodingKey { case removed, kept }
}

// MARK: - Events and request parameters (crates/proto/src/rpc.rs)

public enum Event: Codable, Sendable, Equatable {
    case sessionChanged(Session)
    case sessionRemoved(id: String)
    case approvalRequested(Approval)
    case approvalDecided(Approval)
    case inboxChanged(unseen: UInt32)
    case hostChanged(AgentHost)
    /// Skills, plugins or marketplaces changed; clients re-list.
    case extensionsChanged
    case notice(kind: NoticeKind, title: String, body: String, sessionId: String?)
    /// The updater found a release, made progress, or failed.
    case updateChanged(UpdateStatus)
    /// Core offers a launch: create a terminal for this agent, shown or not, and run `yard run`.
    case terminalWanted(sessionId: String)

    enum TypeKey: String, CodingKey { case type, data }
    struct RemovedData: Codable { var id: String }
    struct NoticeSession: Codable { var sessionId: String; enum CodingKeys: String, CodingKey { case sessionId = "session_id" } }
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
        case "extensions_changed": self = .extensionsChanged
        case "terminal_wanted": self = .terminalWanted(sessionId: try c.decode(NoticeSession.self, forKey: .data).sessionId)
        case "update_changed": self = .updateChanged(try c.decode(UpdateStatus.self, forKey: .data))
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
        case .extensionsChanged: try c.encode("extensions_changed", forKey: .type); try c.encode(Empty(), forKey: .data)
        case .terminalWanted(let id): try c.encode("terminal_wanted", forKey: .type); try c.encode(NoticeSession(sessionId: id), forKey: .data)
        case .updateChanged(let u): try c.encode("update_changed", forKey: .type); try c.encode(u, forKey: .data)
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
    /// Claude only: follow and steer this agent from claude.ai or the Claude app. nil: Core uses its setting. Never sent for Codex.
    public var remoteControl: Bool?
    public var overrides: CapabilityMap<RuleMode>
    /// Other folders the agent may write in. Sent only when there are some, so an older Core is not surprised.
    public var extraFolders: [String] = []

    public init(name: String? = nil, workspace: WorkspaceRequest, sourceItemId: String? = nil, agent: AgentKind? = nil,
                policy: String? = nil, host: String? = nil, firstPrompt: String? = nil, planFirst: Bool? = nil,
                remoteControl: Bool? = nil, overrides: CapabilityMap<RuleMode> = .init()) {
        self.name = name; self.workspace = workspace; self.sourceItemId = sourceItemId; self.agent = agent
        self.policy = policy; self.host = host; self.firstPrompt = firstPrompt; self.planFirst = planFirst
        self.remoteControl = agent == .codex ? nil : remoteControl
        self.overrides = overrides
    }
    enum CodingKeys: String, CodingKey {
        case name, workspace, sourceItemId = "source_item_id", agent, policy, host
        case firstPrompt = "first_prompt", planFirst = "plan_first", remoteControl = "remote_control", overrides, extraFolders = "extra_folders"
    }
    public func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        try c.encodeIfPresent(name, forKey: .name)
        try c.encode(workspace, forKey: .workspace)
        try c.encodeIfPresent(sourceItemId, forKey: .sourceItemId)
        try c.encodeIfPresent(agent, forKey: .agent)
        try c.encodeIfPresent(policy, forKey: .policy)
        try c.encodeIfPresent(host, forKey: .host)
        try c.encodeIfPresent(firstPrompt, forKey: .firstPrompt)
        try c.encodeIfPresent(planFirst, forKey: .planFirst)
        // Codex cannot do it for a single agent; nothing is sent, whatever the form held.
        if agent != .codex { try c.encodeIfPresent(remoteControl, forKey: .remoteControl) }
        try c.encode(overrides, forKey: .overrides)
        if !extraFolders.isEmpty { try c.encode(extraFolders, forKey: .extraFolders) }
    }
}

/// What a form does with the remote-control switch.
/// The switch that opens every folder of the agent's computer for one session. Off for every new form.
public enum AllFoldersChoice {
    public static let title = "Allow all folders"
    /// On the row "Also allow changes in".
    public static let shortTitle = "All folders"
    public static let shortNote = "Everything, logins and keys included"
    public static let note = "No questions about folders: the agent reads and changes everything on that computer, your logins and keys and Switchyard's own data included. It could approve its own requests."
    /// What goes into `extra_folders`: the root folder holds every other one, so nothing else is sent with it.
    public static func toSend(all: Bool, chosen: [String]) -> [String] { all ? ["/"] : chosen }
}

public enum RemoteControlChoice {
    /// Whether the switch is shown: only for a Core that has the setting.
    public static func isShown(setting: Bool?) -> Bool { setting != nil }
    /// What the switch shows. Off for Codex, whatever was chosen; else the owner's choice, else the setting of Core.
    public static func isOn(agent: AgentKind, setting: Bool?, choice: Bool?) -> Bool {
        agent == .claude && (choice ?? setting ?? false)
    }
    /// What the form sends. Nothing for Codex, and nothing to a Core that does not know the setting.
    public static func toSend(agent: AgentKind, setting: Bool?, choice: Bool?) -> Bool? {
        agent == .claude && setting != nil ? isOn(agent: agent, setting: setting, choice: choice) : nil
    }
}

public struct DecideApproval: Codable, Sendable, Equatable {
    public var id: String
    public var decision: ApprovalDecision
    public var answeredFrom: AnsweredFrom
    public var note: String?
    /// Required for `always`.
    public var adminToken: String?
    /// Open the approval's folder for the rest of the session. Only with `session`, only for an approval that has a folder.
    public var openFolder = false
    public init(id: String, decision: ApprovalDecision, answeredFrom: AnsweredFrom = .app, note: String? = nil, adminToken: String? = nil, openFolder: Bool = false) {
        self.id = id; self.decision = decision; self.answeredFrom = answeredFrom; self.note = note; self.adminToken = adminToken
        self.openFolder = openFolder
    }
    enum CodingKeys: String, CodingKey {
        case id, decision, answeredFrom = "answered_from", note, adminToken = "admin_token", openFolder = "open_folder"
    }
    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: CodingKeys.self)
        id = try c.decode(String.self, forKey: .id)
        decision = try c.decode(ApprovalDecision.self, forKey: .decision)
        answeredFrom = try c.decode(AnsweredFrom.self, forKey: .answeredFrom)
        note = try c.decodeIfPresent(String.self, forKey: .note)
        adminToken = try c.decodeIfPresent(String.self, forKey: .adminToken)
        openFolder = try c.decodeIfPresent(Bool.self, forKey: .openFolder) ?? false
    }
    public func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        try c.encode(id, forKey: .id)
        try c.encode(decision, forKey: .decision)
        try c.encode(answeredFrom, forKey: .answeredFrom)
        try c.encodeIfPresent(note, forKey: .note)
        try c.encodeIfPresent(adminToken, forKey: .adminToken)
        if openFolder { try c.encode(true, forKey: .openFolder) }
    }
}

/// Agent names often start with the ticket key that the UI already shows next to them.
public enum AgentTitle {
    public static func display(name: String, key: String) -> String {
        guard !key.isEmpty, name.lowercased().hasPrefix(key.lowercased()) else { return name }
        let rest = name.dropFirst(key.count)
        // The key must end at a word boundary, so "DO-46310" is not "DO-4631" plus "0".
        guard let first = rest.first, !(first.isLetter || first.isNumber) else { return name }
        let trimmed = rest.drop { $0.isWhitespace || ":-–—".contains($0) }
        return trimmed.isEmpty ? name : String(trimmed)
    }
}

extension CapabilityMap {
    /// Known capabilities in table order, then any unknown ones this map carries.
    public var capabilitiesToShow: [Capability] {
        Capability.allCases + values.keys.filter { !Capability.allCases.contains($0) }.sorted()
    }
}

// MARK: - Skills and plugins (crates/proto/src/model.rs)

public enum ExtensionKind: String, Codable, Sendable, CaseIterable, Hashable { case plugin, skill }
public enum ExtensionScope: String, Codable, Sendable, CaseIterable, Hashable { case user, project, local, plugin, builtin }

/// A skill or plugin installed for one of the agent CLIs.
public struct Extension: Codable, Sendable, Equatable, Hashable, Identifiable {
    public var id: String
    public var kind: ExtensionKind
    public var agent: AgentKind
    public var scope: ExtensionScope
    public var name: String
    public var description: String
    public var version: String?
    public var source: String?
    public var path: String
    public var enabled: Bool
    public var canToggle: Bool
    public var canRemove: Bool
    public var pluginId: String?
    /// Parts that run code outside the agent's sandbox: `hooks`, `mcp_servers`, ...
    public var runsCode: [String] = []

    public init(id: String, kind: ExtensionKind, agent: AgentKind, scope: ExtensionScope, name: String, description: String,
                version: String? = nil, source: String? = nil, path: String = "", enabled: Bool = true,
                canToggle: Bool = true, canRemove: Bool = true, pluginId: String? = nil, runsCode: [String] = []) {
        self.id = id; self.kind = kind; self.agent = agent; self.scope = scope; self.name = name; self.description = description
        self.version = version; self.source = source; self.path = path; self.enabled = enabled; self.canToggle = canToggle
        self.canRemove = canRemove; self.pluginId = pluginId; self.runsCode = runsCode
    }

    enum CodingKeys: String, CodingKey {
        case id, kind, agent, scope, name, description, version, source, path, enabled
        case canToggle = "can_toggle", canRemove = "can_remove", pluginId = "plugin_id", runsCode = "runs_code"
    }
    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: CodingKeys.self)
        id = try c.decode(String.self, forKey: .id)
        kind = try c.decode(ExtensionKind.self, forKey: .kind)
        agent = try c.decode(AgentKind.self, forKey: .agent)
        scope = try c.decode(ExtensionScope.self, forKey: .scope)
        name = try c.decode(String.self, forKey: .name)
        description = try c.decode(String.self, forKey: .description)
        version = try c.decodeIfPresent(String.self, forKey: .version)
        source = try c.decodeIfPresent(String.self, forKey: .source)
        path = try c.decode(String.self, forKey: .path)
        enabled = try c.decode(Bool.self, forKey: .enabled)
        canToggle = try c.decode(Bool.self, forKey: .canToggle)
        canRemove = try c.decode(Bool.self, forKey: .canRemove)
        pluginId = try c.decodeIfPresent(String.self, forKey: .pluginId)
        runsCode = try c.decodeIfPresent([String].self, forKey: .runsCode) ?? []
    }
}

public struct ExtensionDetail: Codable, Sendable, Equatable {
    public var `extension`: Extension
    public var markdown: String
    public var files: [String]
    public var skills: [Extension]
    public init(extension e: Extension, markdown: String, files: [String] = [], skills: [Extension] = []) {
        self.extension = e; self.markdown = markdown; self.files = files; self.skills = skills
    }
    enum CodingKeys: String, CodingKey { case `extension`, markdown, files, skills }
    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: CodingKeys.self)
        `extension` = try c.decode(Extension.self, forKey: .extension)
        markdown = try c.decode(String.self, forKey: .markdown)
        files = try c.decodeIfPresent([String].self, forKey: .files) ?? []
        skills = try c.decodeIfPresent([Extension].self, forKey: .skills) ?? []
    }
}

public struct AvailablePlugin: Codable, Sendable, Equatable, Hashable, Identifiable {
    public var agent: AgentKind
    public var name: String
    public var marketplace: String
    public var description: String
    public var version: String?
    public var installed: Bool
    /// nil: can't tell before install. Empty: nothing runs outside the sandbox.
    public var runsCode: [String]?
    public var id: String { "\(agent.rawValue):\(marketplace):\(name)" }

    /// What the install confirmation must say, or nil when nothing needs saying.
    public var installWarning: String? {
        guard let runsCode else { return "This plugin may run code outside the agent's sandbox. Switchyard can't tell before it's installed." }
        guard !runsCode.isEmpty else { return nil }
        let parts = runsCode.map { $0.replacingOccurrences(of: "_", with: " ") }.joined(separator: ", ")
        return "\(name) includes \(parts). These run outside the agent's sandbox with your access, not the agent's."
    }

    enum CodingKeys: String, CodingKey { case agent, name, marketplace, description, version, installed, runsCode = "runs_code" }
    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: CodingKeys.self)
        agent = try c.decode(AgentKind.self, forKey: .agent)
        name = try c.decode(String.self, forKey: .name)
        marketplace = try c.decode(String.self, forKey: .marketplace)
        description = try c.decodeIfPresent(String.self, forKey: .description) ?? ""
        version = try c.decodeIfPresent(String.self, forKey: .version)
        installed = try c.decodeIfPresent(Bool.self, forKey: .installed) ?? false
        runsCode = (try? c.decodeIfPresent([String].self, forKey: .runsCode)) ?? nil
    }
    public init(agent: AgentKind, name: String, marketplace: String, description: String, version: String? = nil, installed: Bool = false, runsCode: [String]? = nil) {
        self.runsCode = runsCode
        self.agent = agent; self.name = name; self.marketplace = marketplace; self.description = description
        self.version = version; self.installed = installed
    }
}

public struct Marketplace: Codable, Sendable, Equatable, Hashable, Identifiable {
    public var agent: AgentKind
    public var name: String
    public var source: String
    public var id: String { "\(agent.rawValue):\(name)" }
    public init(agent: AgentKind, name: String, source: String) { self.agent = agent; self.name = name; self.source = source }
}
