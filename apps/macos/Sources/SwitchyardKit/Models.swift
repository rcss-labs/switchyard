import Foundation

// Mirrors crates/proto/src/model.rs. Wire names are snake_case.

public enum SourceKind: String, Codable, Sendable, CaseIterable, Hashable { case jira, github, slack, yumdrake, aws }
public enum WorkspaceKind: String, Codable, Sendable, CaseIterable, Hashable { case worktree, folder, scratch }
public enum SessionState: String, Codable, Sendable, CaseIterable, Hashable {
    case preparing, waitingOnMe = "waiting_on_me", running, review, done, failed

    /// A state from an older or newer Core (`planning`) reads as running.
    public init(from decoder: Decoder) throws {
        self = SessionState(rawValue: try decoder.singleValueContainer().decode(String.self)) ?? .running
    }
}
public enum WaitingReason: String, Codable, Sendable, CaseIterable, Hashable {
    case question
    /// The CLI asks something Core cannot see (trust dialog, login): answered in the terminal.
    case terminal
    /// Stopped in the middle of its work; waits for Continue.
    case interrupted
    /// A reason from an older or newer Core. Shown as plain "waiting".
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
    public static let pulls = "pulls", search = "search"
    public static let progress = "progress", ticketCheck = "ticket_check", teach = "teach", attachments = "attachments"
    public static let circles = "circles", collisions = "collisions", limits = "limits", copies = "copies"
    public static let plan = "plan"
    public static let savedServers = "saved_servers", routines = "routines"
    public static let engineSwitch = "engine_switch"
    public static let awsInbox = "aws_inbox"
    public static let timeline = "timeline", tunnels = "tunnels", logs = "logs"
    public static let servers = "servers"
    public static let calendar = "calendar", hold = "hold"
    public static let launcher = "launcher"
    public static let jiraBoards = "jira_boards", boardMoves = "board_moves"
    public static let branches = "branches", filesSeen = "files_seen", toolbox = "toolbox", running = "running", bundles = "bundles", account = "account"
}
public enum CredentialKind: String, Codable, Sendable, CaseIterable, Hashable {
    case awsRole = "aws_role", onePassword = "one_password", keychain, kwallet
    case secretService = "secret_service", env
    case awsSecretsManager = "aws_secrets_manager"
    /// A kind from a newer Core. Shown as is, never offered when creating a credential.
    case unknown

    public var label: String {
        switch self {
        case .awsRole: "AWS role"
        case .onePassword: "1Password"
        case .keychain: "Keychain"
        case .kwallet: "KDE Wallet"
        case .secretService: "Secret Service"
        case .env: "Environment"
        case .awsSecretsManager: "AWS Secrets Manager"
        case .unknown: "Unknown store"
        }
    }

    public init(from decoder: Decoder) throws {
        let raw = try decoder.singleValueContainer().decode(String.self)
        self = CredentialKind(rawValue: raw) ?? .unknown
    }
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
    case agentFinished = "agent_finished"
    case agentFailed = "agent_failed", credentialUnavailable = "credential_unavailable"
    case updateAvailable = "update_available"
    case waitingOnYou = "waiting_on_you"
    /// Jira, GitHub or Slack no longer accepts the login.
    case connectorRefused = "connector_refused"
    case pullRequestChecks = "pull_request_checks", pullRequestReview = "pull_request_review"
    case pullRequestReady = "pull_request_ready", pullRequestMerged = "pull_request_merged"
    case agentInCircles = "agent_in_circles", agentsSameFile = "agents_same_file"
    /// An agent opened another one.
    case agentOpened = "agent_opened"
    case serverNeedsYou = "server_needs_you"
    case routineProposed = "routine_proposed"
    case limitNear = "limit_near", limitReached = "limit_reached", limitContinued = "limit_continued", limitWaits = "limit_waits"
    // Calendar and held notifications
    case meetingSoon = "meeting_soon", holdSummary = "hold_summary"
    /// A kind from a newer Core. Still shown as a plain notification.
    case unknown

    public init(from decoder: Decoder) throws {
        let raw = try decoder.singleValueContainer().decode(String.self)
        self = NoticeKind(rawValue: raw) ?? .unknown
    }
}

public let localHostName = "local"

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

public extension SourceItem {
    /// Who started a run of somebody else: its second chip. nil for the owner's own, and for other sources.
    var startedBy: String? { source == .yumdrake ? detail?.chips.dropFirst().first?.text : nil }
    /// The ticket, pull request or run number. A Slack message has only ids that nobody reads.
    var number: String? {
        switch source {
        case .slack: return nil
        // `HOST[:PORT]/USER/NUMBER`: only the run's own number is for people.
        case .yumdrake: return "#" + (externalId.split(separator: "/").last.map(String.init) ?? externalId)
        // An ARN, or `cost/ACCOUNT/ANOMALY`: nobody reads these, and they name an account.
        case .aws: return nil
        case .jira, .github: return externalId
        }
    }

    /// Whether something can be written back to its source.
    var takesComments: Bool { source != .yumdrake && source != .aws }

    /// Why "Finish" offers no comment.
    var noCommentsWords: String { source == .aws ? "AWS items take no comments." : "Yumdrake runs take no comments." }

    /// The word of an AWS item, from its `external_id`.
    var awsKind: String { externalId.hasPrefix("cost/") ? "Cost" : "Alarm" }

    func numberedTitle(separator: String) -> String { number.map { $0 + separator + title } ?? title }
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
    /// The item laid out as at its source; nil until Core read it whole.
    public var detail: ItemDetail?

    public init(id: String, source: SourceKind, externalId: String, url: String, title: String, body: String,
                status: String, seen: Bool = false, dismissed: Bool = false, changes: [String] = [],
                sessionId: String? = nil, updatedAt: Date = Date(), detail: ItemDetail? = nil) {
        self.id = id; self.source = source; self.externalId = externalId; self.url = url; self.title = title
        self.body = body; self.status = status; self.seen = seen; self.dismissed = dismissed
        self.changes = changes; self.sessionId = sessionId; self.updatedAt = updatedAt
        self.detail = detail
    }

    enum CodingKeys: String, CodingKey {
        case id, source, externalId = "external_id", url, title, body, status, seen, dismissed
        case changes, sessionId = "session_id", updatedAt = "updated_at", detail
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
        // A layout this app cannot read does not take the item out of the list.
        detail = (try? c.decodeIfPresent(ItemDetail.self, forKey: .detail)) ?? nil
    }
}

/// Who opened an agent that was not opened in an app: the name of the agent that opened it (absent when another
/// program did, such as `yard new` in a shell), and the computer that asked.
public struct OpenedBy: Codable, Sendable, Equatable, Hashable {
    public var agent: String?
    public var host: String

    public init(agent: String?, host: String) { self.agent = agent; self.host = host }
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
    public var state: SessionState
    public var waitingReason: WaitingReason?
    public var prUrl: String?
    public var createdAt: Date
    public var endedAt: Date?
    public var usage: TokenUsage = .init()
    /// Why the agent is `failed`, in full.
    public var failureReason: String?
    /// Git LFS files are pointer placeholders in this workspace.
    public var usesLfs = false
    /// Claude Code was started so the owner can follow and steer it from claude.ai or the Claude app. False from an older Core.
    public var remoteControl = false
    /// Who runs the agent's CLI. `none` from a Core that does not know the field.
    public var terminal: TerminalStatus = .none
    public var interruption: Interruption?
    /// The last message of the agent's most recent turn, kept after it ended.
    public var lastMessage: String?
    /// When the last hook event arrived.
    public var lastEventAt: Date?
    /// How far the agent is. nil from a Core without `progress`.
    public var progress: RunProgress?
    /// The agent seems to go in circles; "It is fine" sets `circlesQuiet`.
    public var circles: Circles?
    public var circlesQuiet = false
    /// When its copy of the code was freed, while it is not brought back.
    public var copyRemovedAt: Date?
    /// The agent stopped for a limit of its plan.
    public var limitStop: LimitStop?
    /// How many files it read and changed, how many of its servers listen, and what it works as. nil from a Core without them.
    public var files: SeenCounts?
    public var running: Int?
    public var account: Account?
    /// The engines of the agent in order of first use, left out while there is one. An engine this app does not know is left out.
    public var engines: [EngineTab] = []
    /// The switch of the engine that is under way.
    public var switching: Switching?
    /// Switching at a limit for this agent; nil while the agent follows Settings.
    public var onLimit: OnLimit?
    /// The routine that started it.
    public var routine: SessionRoutine?

    /// The session without what changes with every event of the agent.
    var ignoringActivity: Session { var s = self; s.lastEventAt = nil; s.lastMessage = nil; s.progress = nil; return s }
    /// Names of the other running agents that already have this agent's folder. Information only; absent from an older Core.
    public var otherAgents: [String] = []
    /// Who opened an agent that was not opened in an app. nil for one opened in an app, and from an older Core.
    public var openedBy: OpenedBy?
    /// The oldest open question; nil when none, and from an older Core.
    public var question: Question?
    /// The owner keeps it on top of the list. False from an older Core.
    public var pinned = false
    /// Its pull request wants the owner: Core keeps this, so that no app has to ask about every agent.
    public var pullNeedsYou = false

    public init(id: String, name: String, sourceItemId: String? = nil, agent: AgentKind = .claude,
                host: String = localHostName, workspaceKind: WorkspaceKind = .worktree, path: String = "",
                repoPath: String? = nil, branch: String? = nil, baseBranch: String? = nil,
                graduatedTo: String? = nil, state: SessionState = .running,
                waitingReason: WaitingReason? = nil, prUrl: String? = nil, createdAt: Date = Date(),
                endedAt: Date? = nil, usage: TokenUsage = .init(), failureReason: String? = nil, usesLfs: Bool = false, remoteControl: Bool = false,
                terminal: TerminalStatus = .none, interruption: Interruption? = nil, lastMessage: String? = nil, lastEventAt: Date? = nil,
                otherAgents: [String] = []) {
        self.terminal = terminal; self.interruption = interruption; self.lastMessage = lastMessage; self.lastEventAt = lastEventAt
        self.otherAgents = otherAgents; self.remoteControl = remoteControl
        self.failureReason = failureReason; self.usesLfs = usesLfs
        self.id = id; self.name = name; self.sourceItemId = sourceItemId; self.agent = agent; self.host = host
        self.workspaceKind = workspaceKind; self.path = path; self.repoPath = repoPath; self.branch = branch
        self.baseBranch = baseBranch; self.graduatedTo = graduatedTo
        self.state = state; self.waitingReason = waitingReason
        self.prUrl = prUrl; self.createdAt = createdAt; self.endedAt = endedAt; self.usage = usage
    }

    enum CodingKeys: String, CodingKey {
        case id, name, sourceItemId = "source_item_id", agent, host, workspaceKind = "workspace_kind", path
        case repoPath = "repo_path", branch, baseBranch = "base_branch", graduatedTo = "graduated_to"
        case state, waitingReason = "waiting_reason"
        case prUrl = "pr_url", createdAt = "created_at", endedAt = "ended_at", usage
        case failureReason = "failure_reason", usesLfs = "uses_lfs", remoteControl = "remote_control"
        case terminal, interruption, lastMessage = "last_message", lastEventAt = "last_event_at"
        case otherAgents = "other_agents", openedBy = "opened_by", question, pinned, progress, pullNeedsYou = "pull_needs_you"
        case circles, circlesQuiet = "circles_quiet", limitStop = "limit_stop", copyRemovedAt = "copy_removed_at", files, running, account
        case engines, switching, onLimit = "on_limit", routine
    }
    public func encode(to e: Encoder) throws {
        var c = e.container(keyedBy: CodingKeys.self)
        try c.encode(id, forKey: .id); try c.encode(name, forKey: .name)
        try c.encodeIfPresent(sourceItemId, forKey: .sourceItemId)
        try c.encode(agent, forKey: .agent); try c.encode(host, forKey: .host)
        try c.encode(workspaceKind, forKey: .workspaceKind); try c.encode(path, forKey: .path)
        try c.encodeIfPresent(repoPath, forKey: .repoPath); try c.encodeIfPresent(branch, forKey: .branch)
        try c.encodeIfPresent(baseBranch, forKey: .baseBranch); try c.encodeIfPresent(graduatedTo, forKey: .graduatedTo)
        try c.encode(state, forKey: .state)
        try c.encodeIfPresent(waitingReason, forKey: .waitingReason); try c.encodeIfPresent(prUrl, forKey: .prUrl)
        try c.encode(createdAt, forKey: .createdAt); try c.encodeIfPresent(endedAt, forKey: .endedAt)
        try c.encode(usage, forKey: .usage)
        try c.encodeIfPresent(failureReason, forKey: .failureReason)
        try c.encode(usesLfs, forKey: .usesLfs)
        if remoteControl { try c.encode(remoteControl, forKey: .remoteControl) }
        if terminal != .none { try c.encode(terminal, forKey: .terminal) }
        try c.encodeIfPresent(interruption, forKey: .interruption)
        try c.encodeIfPresent(lastMessage, forKey: .lastMessage)
        try c.encodeIfPresent(lastEventAt, forKey: .lastEventAt)
        if !otherAgents.isEmpty { try c.encode(otherAgents, forKey: .otherAgents) }
        try c.encodeIfPresent(openedBy, forKey: .openedBy)
        try c.encodeIfPresent(question, forKey: .question)
        if pinned { try c.encode(pinned, forKey: .pinned) }
        try c.encodeIfPresent(progress, forKey: .progress)
        if pullNeedsYou { try c.encode(pullNeedsYou, forKey: .pullNeedsYou) }
        try c.encodeIfPresent(circles, forKey: .circles)
        if circlesQuiet { try c.encode(true, forKey: .circlesQuiet) }
        try c.encodeIfPresent(limitStop, forKey: .limitStop)
        try c.encodeIfPresent(copyRemovedAt, forKey: .copyRemovedAt)
        try c.encodeIfPresent(files, forKey: .files)
        try c.encodeIfPresent(running, forKey: .running)
        try c.encodeIfPresent(account, forKey: .account)
        if !engines.isEmpty { try c.encode(engines, forKey: .engines) }
        try c.encodeIfPresent(switching, forKey: .switching)
        try c.encodeIfPresent(onLimit, forKey: .onLimit)
        try c.encodeIfPresent(routine, forKey: .routine)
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
        state = try c.decode(SessionState.self, forKey: .state)
        waitingReason = try c.decodeIfPresent(WaitingReason.self, forKey: .waitingReason)
        prUrl = try c.decodeIfPresent(String.self, forKey: .prUrl)
        createdAt = try c.decode(Date.self, forKey: .createdAt)
        endedAt = try c.decodeIfPresent(Date.self, forKey: .endedAt)
        usage = try c.decodeIfPresent(TokenUsage.self, forKey: .usage) ?? .init()
        failureReason = (try? c.decodeIfPresent(String.self, forKey: .failureReason)) ?? nil
        usesLfs = (try? c.decodeIfPresent(Bool.self, forKey: .usesLfs)) ?? false
        remoteControl = (try? c.decodeIfPresent(Bool.self, forKey: .remoteControl)) ?? false
        terminal = (try? c.decodeIfPresent(TerminalStatus.self, forKey: .terminal)) ?? .none
        interruption = (try? c.decodeIfPresent(Interruption.self, forKey: .interruption)) ?? nil
        lastMessage = (try? c.decodeIfPresent(String.self, forKey: .lastMessage)) ?? nil
        lastEventAt = (try? c.decodeIfPresent(Date.self, forKey: .lastEventAt)) ?? nil
        otherAgents = (try? c.decodeIfPresent([String].self, forKey: .otherAgents)) ?? []
        openedBy = (try? c.decodeIfPresent(OpenedBy.self, forKey: .openedBy)) ?? nil
        question = (try? c.decodeIfPresent(Question.self, forKey: .question)) ?? nil
        pinned = (try? c.decodeIfPresent(Bool.self, forKey: .pinned)) ?? false
        progress = (try? c.decodeIfPresent(RunProgress.self, forKey: .progress)) ?? nil
        pullNeedsYou = (try? c.decodeIfPresent(Bool.self, forKey: .pullNeedsYou)) ?? false
        circles = (try? c.decodeIfPresent(Circles.self, forKey: .circles)) ?? nil
        circlesQuiet = (try? c.decodeIfPresent(Bool.self, forKey: .circlesQuiet)) ?? false
        limitStop = (try? c.decodeIfPresent(LimitStop.self, forKey: .limitStop)) ?? nil
        copyRemovedAt = (try? c.decodeIfPresent(Date.self, forKey: .copyRemovedAt)) ?? nil
        files = (try? c.decodeIfPresent(SeenCounts.self, forKey: .files)) ?? nil
        running = (try? c.decodeIfPresent(Int.self, forKey: .running)) ?? nil
        account = (try? c.decodeIfPresent(Account.self, forKey: .account)) ?? nil
        engines = (try? c.decodeIfPresent([Lossy<EngineTab>].self, forKey: .engines))?.compactMap(\.value) ?? []
        switching = (try? c.decodeIfPresent(Switching.self, forKey: .switching)) ?? nil
        onLimit = (try? c.decodeIfPresent(OnLimit.self, forKey: .onLimit)) ?? nil
        routine = (try? c.decodeIfPresent(SessionRoutine.self, forKey: .routine)) ?? nil
    }
}

/// The colours a project can have: none of them is the orange, teal or red that say a state.
public enum ProjectColor: String, Codable, Sendable, CaseIterable, Identifiable {
    case blue, purple, pink, yellow, green, brown, indigo, grey
    public var id: String { rawValue }
}

public struct Project: Codable, Sendable, Equatable {
    /// The agents' `repo_path`; "" is Scratch.
    public var path: String
    public var color: ProjectColor?
    public init(path: String, color: ProjectColor? = nil) { self.path = path; self.color = color }
}

public struct CredentialBinding: Codable, Sendable, Equatable, Hashable, Identifiable {
    public var name: String
    public var kind: CredentialKind
    /// Role ARN, `op://` reference, secret name or key store item. Never a secret value.
    public var reference: String
    public var ttlSeconds: UInt32
    public var envVar: String?
    public var awsSourceProfile: String?
    public var awsRegion: String?
    public var id: String { name }

    public init(name: String, kind: CredentialKind, reference: String, ttlSeconds: UInt32 = 900, envVar: String? = nil,
                awsSourceProfile: String? = nil, awsRegion: String? = nil) {
        self.name = name; self.kind = kind; self.reference = reference; self.ttlSeconds = ttlSeconds
        self.envVar = envVar; self.awsSourceProfile = awsSourceProfile; self.awsRegion = awsRegion
    }
    enum CodingKeys: String, CodingKey {
        case name, kind, reference, ttlSeconds = "ttl_seconds", envVar = "env_var"
        case awsSourceProfile = "aws_source_profile", awsRegion = "aws_region"
    }
    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: CodingKeys.self)
        name = try c.decode(String.self, forKey: .name)
        kind = try c.decode(CredentialKind.self, forKey: .kind)
        reference = try c.decode(String.self, forKey: .reference)
        ttlSeconds = try c.decodeIfPresent(UInt32.self, forKey: .ttlSeconds) ?? 900
        envVar = try c.decodeIfPresent(String.self, forKey: .envVar)
        awsSourceProfile = try c.decodeIfPresent(String.self, forKey: .awsSourceProfile)
        awsRegion = try c.decodeIfPresent(String.self, forKey: .awsRegion)
    }

    public var deleteMessage: String {
        "Agents no longer get it. The value stays in \(kind == .awsRole ? "AWS" : kind.label)."
    }
}

/// The fields of the add and edit form, and what of them is sent.
public struct CredentialForm: Equatable, Sendable {
    public var binding: CredentialBinding
    /// Only ever sent; the form is thrown away after the save.
    public var secret = ""
    public static let offeredKinds: [CredentialKind] = [.keychain, .awsSecretsManager, .onePassword, .awsRole]

    public init(binding: CredentialBinding = CredentialBinding(name: "", kind: .keychain, reference: "")) { self.binding = binding }

    public var takesSecret: Bool { binding.kind == .keychain || binding.kind == .awsSecretsManager }
    public var takesEnvVar: Bool { binding.kind != .awsRole }
    public var usesAws: Bool { binding.kind == .awsRole || binding.kind == .awsSecretsManager }
    public var needsEnvVar: Bool { takesEnvVar && !binding.name.hasPrefix("git:") }

    private static func trimmed(_ text: String?) -> String? {
        let t = text?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        return t.isEmpty ? nil : t
    }

    public var toSave: CredentialBinding {
        var b = binding
        b.name = Self.trimmed(b.name) ?? ""
        b.reference = Self.trimmed(b.reference) ?? (b.kind == .keychain ? b.name : "")
        b.envVar = takesEnvVar ? Self.trimmed(b.envVar) : nil
        b.awsSourceProfile = usesAws ? Self.trimmed(b.awsSourceProfile) : nil
        b.awsRegion = usesAws ? Self.trimmed(b.awsRegion) : nil
        return b
    }
    public var secretToSend: String? {
        // A key has lines: only the breaks that came along at the ends are cut.
        let value = secret.trimmingCharacters(in: .newlines)
        return takesSecret && !value.isEmpty ? value : nil
    }
    public var canSave: Bool {
        let b = toSave
        return !b.name.isEmpty && !b.reference.isEmpty && (!needsEnvVar || b.envVar != nil)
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
    /// The `opencode` the owner chose there, as the two above. Nil from a Core that does not send it.
    public var opencodePath: String?
    public var id: String { name }
    public init(name: String, sshTarget: String, daemonVersion: String? = nil, status: HostStatus, updateCommand: String? = nil,
                claudePath: String? = nil, codexPath: String? = nil, opencodePath: String? = nil) {
        self.name = name; self.sshTarget = sshTarget; self.daemonVersion = daemonVersion; self.status = status; self.updateCommand = updateCommand
        self.claudePath = claudePath; self.codexPath = codexPath; self.opencodePath = opencodePath
    }
    enum CodingKeys: String, CodingKey {
        case name, sshTarget = "ssh_target", daemonVersion = "daemon_version", status, updateCommand = "update_command"
        case claudePath = "claude_path", codexPath = "codex_path", opencodePath = "opencode_path"
    }
}

public extension AgentHost {
    /// Where an agent can run. Core lists the other computers only, so this one is added.
    static func choices(_ hosts: [AgentHost]) -> [String] { [localHostName] + hosts.map(\.name).filter { $0 != localHostName } }

    /// With the one that is chosen, which may be gone.
    static func choices(_ hosts: [AgentHost], including chosen: String) -> [String] {
        let all = choices(hosts)
        return all.contains(chosen) ? all : all + [chosen]
    }
    static func label(_ name: String, among hosts: [AgentHost]) -> String { choices(hosts).contains(name) ? label(name) : "\(name) (not found)" }

    static func label(_ name: String) -> String { name == localHostName ? "This Mac" : name }
}

public struct RepoConfig: Codable, Sendable, Equatable, Hashable, Identifiable {
    public var path: String
    public var defaultBaseBranch: String
    public var defaultAgent: AgentKind
    public var worktreeRoot: String
    public var id: String { path }
    public init(path: String, defaultBaseBranch: String = "main", defaultAgent: AgentKind = .claude, worktreeRoot: String) {
        self.path = path; self.defaultBaseBranch = defaultBaseBranch; self.defaultAgent = defaultAgent
        self.worktreeRoot = worktreeRoot
    }
    /// What "Add repository…" offers for a folder that was just chosen.
    public static func added(path: String, agent: AgentKind) -> RepoConfig {
        RepoConfig(path: path, defaultBaseBranch: "main", defaultAgent: agent, worktreeRoot: path + "-worktrees")
    }
    enum CodingKeys: String, CodingKey {
        case path, defaultBaseBranch = "default_base_branch", defaultAgent = "default_agent"
        case worktreeRoot = "worktree_root"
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

/// `Settings.launcher`: what of Switchyard the desktop's search may show. A missing field means its default.
public struct LauncherSettings: Codable, Sendable, Equatable, Hashable {
    public var agents = true
    public var inbox = false
    public init(agents: Bool = true, inbox: Bool = false) { self.agents = agents; self.inbox = inbox }
    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: CodingKeys.self)
        agents = try c.decodeIfPresent(Bool.self, forKey: .agents) ?? true
        inbox = try c.decodeIfPresent(Bool.self, forKey: .inbox) ?? false
    }
    enum CodingKeys: String, CodingKey { case agents, inbox }
}

public struct CoreSettings: Codable, Sendable, Equatable, Hashable {
    public var pollIntervalSeconds: UInt64 = 120
    public var jiraBaseUrl = ""
    public var jiraEmail = ""
    public var jiraJql = "assignee = currentUser() AND statusCategory != Done"
    public var slackTriggerEmoji = "robot_face"
    /// The server of both Yumdrake logins. Empty: none.
    public var yumdrakeUrl = ""
    /// The boards of the page "Jira boards". nil from an older Core.
    public var jiraBoards: [JiraBoardChoice]?
    /// Failed runs of everybody, not only the owner's. nil from an older Core, which does not know the setting. Core keeps
    /// its own moment from when it went on, which the app neither reads nor sends.
    public var yumdrakeEveryone: Bool?
    /// `enabled_sources` as Core sends it: a source of a newer Core is kept, and sent back on save.
    private var allSources: [String] = []
    public var enabledSources: [SourceKind] {
        get { allSources.compactMap(SourceKind.init(rawValue:)) }
        set { allSources = newValue.map(\.rawValue) + unknownSources }
    }
    var unknownSources: [String] { allSources.filter { SourceKind(rawValue: $0) == nil } }
    public var defaultAgent: AgentKind = .claude
    public var scratchRoot = "~/switchyard/scratch"
    public var graduateRoot = "~/IdeaProjects"
    public var finishDefaults = FinishSteps()
    public var obsidianExportDir = ""
    public var checkForUpdates = true
    /// Full path of `claude` / `codex` on this computer (`~/` allowed). Empty: found automatically.
    public var claudePath = ""
    public var codexPath = ""
    /// Full path of `opencode` on this computer. Nil when Core did not send one, and then left out of what is saved;
    /// empty when the owner cleared it, which Core has to be told.
    public var opencodePath: String?
    /// Ask Claude Code or Codex which repository a new agent needs. Sends the ticket's text and the repositories' names, origins and short descriptions.
    public var suggestWorkspace = true
    /// New Claude Code agents can be followed and steered from claude.ai and the Claude app. nil from an older Core,
    /// which does not know the setting: the switch is then not shown and nothing is sent.
    public var remoteControl: Bool?
    /// Agents keep a list of their steps. nil from an older Core, as `remoteControl`.
    public var stepLists: Bool?
    /// An opened ticket is checked for what an agent would miss. nil from an older Core.
    public var ticketCheck: Bool?
    /// Core looks by itself, once a week, for what agents should know. nil from an older Core.
    public var teachSuggestions: Bool?
    /// A notice when an agent seems to go in circles. nil from an older Core.
    public var noticeCircles: Bool?
    /// Notices about limits, going on by itself after a reset, and suggesting the tool with more left. nil from an older Core.
    public var limitNotices: Bool?
    public var continueAfterLimit: Bool?
    public var suggestAgentByLimits: Bool?
    /// Agents are told the command that states their plan. nil from an older Core.
    public var planReports: Bool?
    /// Agents are told how to open other agents. nil from an older Core.
    public var teachOpenAgents: Bool?
    /// Instruments on agents. nil from an older Core.
    public var askAwsIdentity: Bool?
    public var accountMarks: [AccountMark]?
    public var toolboxNames: [String]?
    /// The AWS source. nil from an older Core.
    public var aws: AwsSettings?
    /// Calendar and held notifications. nil from an older Core: the defaults of docs/api.md.
    public var calendar: CalendarSettings?
    /// Telemetry to the owner's collector. nil from an older Core.
    public var telemetry: TelemetrySettings?
    public var launcher = LauncherSettings()
    /// Switching at a limit for every agent that has no setting of its own. nil from an older Core.
    public var onLimit: OnLimit?
    public init() {}
    /// The choice of Yumdrake's failures is shown only from a Core that has the setting.
    public var yumdrakeChoiceShown: Bool { yumdrakeEveryone != nil }
    /// The choice works only while the Yumdrake source is on.
    public var yumdrakeChoiceEnabled: Bool { enabledSources.contains(.yumdrake) }
    enum CodingKeys: String, CodingKey {
        case pollIntervalSeconds = "poll_interval_seconds", jiraBaseUrl = "jira_base_url", jiraEmail = "jira_email"
        case jiraJql = "jira_jql", slackTriggerEmoji = "slack_trigger_emoji", allSources = "enabled_sources"
        case defaultAgent = "default_agent"
        case scratchRoot = "scratch_root", graduateRoot = "graduate_root", finishDefaults = "finish_defaults"
        case obsidianExportDir = "obsidian_export_dir", checkForUpdates = "check_for_updates"
        case claudePath = "claude_path", codexPath = "codex_path", opencodePath = "opencode_path", suggestWorkspace = "suggest_workspace"
        case remoteControl = "remote_control", stepLists = "step_lists", ticketCheck = "ticket_check"
        case teachSuggestions = "teach_suggestions", noticeCircles = "notice_circles", limitNotices = "limit_notices"
        case continueAfterLimit = "continue_after_limit", suggestAgentByLimits = "suggest_agent_by_limits"
        case planReports = "plan_reports", yumdrakeUrl = "yumdrake_url", teachOpenAgents = "teach_open_agents"
        case yumdrakeEveryone = "yumdrake_everyone"
        case askAwsIdentity = "ask_aws_identity", accountMarks = "account_marks", toolboxNames = "toolbox_names"
        case aws, calendar, telemetry, launcher
        case jiraBoards = "jira_boards"
        case onLimit = "on_limit"
    }
    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: CodingKeys.self)
        let def = CoreSettings()
        pollIntervalSeconds = try c.decodeIfPresent(UInt64.self, forKey: .pollIntervalSeconds) ?? def.pollIntervalSeconds
        jiraBaseUrl = try c.decodeIfPresent(String.self, forKey: .jiraBaseUrl) ?? def.jiraBaseUrl
        jiraEmail = try c.decodeIfPresent(String.self, forKey: .jiraEmail) ?? def.jiraEmail
        jiraJql = try c.decodeIfPresent(String.self, forKey: .jiraJql) ?? def.jiraJql
        slackTriggerEmoji = try c.decodeIfPresent(String.self, forKey: .slackTriggerEmoji) ?? def.slackTriggerEmoji
        allSources = try c.decodeIfPresent([String].self, forKey: .allSources) ?? def.allSources
        yumdrakeUrl = try c.decodeIfPresent(String.self, forKey: .yumdrakeUrl) ?? def.yumdrakeUrl
        yumdrakeEveryone = (try? c.decodeIfPresent(Bool.self, forKey: .yumdrakeEveryone)) ?? nil
        defaultAgent = try c.decodeIfPresent(AgentKind.self, forKey: .defaultAgent) ?? def.defaultAgent
        scratchRoot = try c.decodeIfPresent(String.self, forKey: .scratchRoot) ?? def.scratchRoot
        graduateRoot = try c.decodeIfPresent(String.self, forKey: .graduateRoot) ?? def.graduateRoot
        finishDefaults = try c.decodeIfPresent(FinishSteps.self, forKey: .finishDefaults) ?? def.finishDefaults
        obsidianExportDir = try c.decodeIfPresent(String.self, forKey: .obsidianExportDir) ?? def.obsidianExportDir
        checkForUpdates = try c.decodeIfPresent(Bool.self, forKey: .checkForUpdates) ?? def.checkForUpdates
        claudePath = try c.decodeIfPresent(String.self, forKey: .claudePath) ?? def.claudePath
        codexPath = try c.decodeIfPresent(String.self, forKey: .codexPath) ?? def.codexPath
        opencodePath = (try? c.decodeIfPresent(String.self, forKey: .opencodePath)) ?? nil
        suggestWorkspace = (try? c.decodeIfPresent(Bool.self, forKey: .suggestWorkspace)) ?? def.suggestWorkspace
        remoteControl = (try? c.decodeIfPresent(Bool.self, forKey: .remoteControl)) ?? nil
        stepLists = (try? c.decodeIfPresent(Bool.self, forKey: .stepLists)) ?? nil
        ticketCheck = (try? c.decodeIfPresent(Bool.self, forKey: .ticketCheck)) ?? nil
        teachSuggestions = (try? c.decodeIfPresent(Bool.self, forKey: .teachSuggestions)) ?? nil
        noticeCircles = (try? c.decodeIfPresent(Bool.self, forKey: .noticeCircles)) ?? nil
        limitNotices = (try? c.decodeIfPresent(Bool.self, forKey: .limitNotices)) ?? nil
        continueAfterLimit = (try? c.decodeIfPresent(Bool.self, forKey: .continueAfterLimit)) ?? nil
        suggestAgentByLimits = (try? c.decodeIfPresent(Bool.self, forKey: .suggestAgentByLimits)) ?? nil
        planReports = (try? c.decodeIfPresent(Bool.self, forKey: .planReports)) ?? nil
        teachOpenAgents = (try? c.decodeIfPresent(Bool.self, forKey: .teachOpenAgents)) ?? nil
        askAwsIdentity = (try? c.decodeIfPresent(Bool.self, forKey: .askAwsIdentity)) ?? nil
        accountMarks = (try? c.decodeIfPresent([AccountMark].self, forKey: .accountMarks)) ?? nil
        toolboxNames = (try? c.decodeIfPresent([String].self, forKey: .toolboxNames)) ?? nil
        aws = (try? c.decodeIfPresent(AwsSettings.self, forKey: .aws)) ?? nil
        jiraBoards = (try? c.decodeIfPresent([JiraBoardChoice].self, forKey: .jiraBoards)) ?? nil
        calendar = (try? c.decodeIfPresent(CalendarSettings.self, forKey: .calendar)) ?? nil
        telemetry = (try? c.decodeIfPresent(TelemetrySettings.self, forKey: .telemetry)) ?? nil
        launcher = try c.decodeIfPresent(LauncherSettings.self, forKey: .launcher) ?? def.launcher
        onLimit = (try? c.decodeIfPresent(OnLimit.self, forKey: .onLimit)) ?? nil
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
        return reason.hasPrefix("claude was not found") || reason.hasPrefix("codex was not found") || reason.hasPrefix("opencode was not found") || reason.contains("in Settings")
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
    case projectsChanged
    case pullRequestChanged(PullView)
    case searchIndexChanged(SearchStatus)
    case sessionRemoved(id: String)
    case inboxChanged(unseen: UInt32)
    case hostChanged(AgentHost)
    /// Skills, plugins or marketplaces changed; clients re-list.
    case extensionsChanged
    case notice(kind: NoticeKind, title: String, body: String, sessionId: String?, connector: String? = nil, questionId: String? = nil)
    /// The updater found a release, made progress, or failed.
    case updateChanged(UpdateStatus)
    /// A connector's state, account or settings changed; clients re-list.
    case connectorsChanged
    case boardsChanged(id: UInt64)
    case calendarChanged
    case holdChanged
    case templatesChanged
    case collisionsChanged
    case planChanged
    case tunnelsChanged
    case serversChanged(sessionId: String)
    case savedServersChanged
    case routinesChanged
    case logChanged(file: LogFile)
    case logFilterChanged(id: String, filter: LogFilter)
    case copiesChanged(Copies)
    case limitsChanged(Limits)
    case branchesChanged
    case runningChanged
    case toolboxChanged(sessionId: String)
    case bundleChanged(sessionId: String, bundle: LogBundle)
    case terminalType(TerminalTypeRequest)
    case ticketCheckChanged(TicketCheck)
    case teachChanged(project: String, open: Int)
    /// Core offers a launch: create a terminal for this agent, shown or not, and run `yard run`.
    case terminalWanted(sessionId: String)

    enum TypeKey: String, CodingKey { case type, data }
    struct RemovedData: Codable { var id: String }
    struct BundleData: Codable { var sessionId: String; var bundle: LogBundle; enum CodingKeys: String, CodingKey { case sessionId = "session_id", bundle } }
    struct LogData: Codable { var file: LogFile }
    struct LogFilterData: Codable { var id: String; var filter: LogFilter }
    struct TeachData: Codable { var project: String; var open: Int }
    struct BoardData: Codable { var id: UInt64 }
    struct NoticeSession: Codable { var sessionId: String; enum CodingKeys: String, CodingKey { case sessionId = "session_id" } }
    struct InboxData: Codable { var unseen: UInt32 }
    struct NoticeData: Codable {
        var kind: NoticeKind; var title: String; var body: String; var sessionId: String?; var connector: String?; var questionId: String?
        enum CodingKeys: String, CodingKey { case kind, title, body, sessionId = "session_id", connector, questionId = "question_id" }
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: TypeKey.self)
        let type = try c.decode(String.self, forKey: .type)
        switch type {
        case "session_changed": self = .sessionChanged(try c.decode(Session.self, forKey: .data))
        case "session_removed": self = .sessionRemoved(id: try c.decode(RemovedData.self, forKey: .data).id)
        case "inbox_changed": self = .inboxChanged(unseen: try c.decode(InboxData.self, forKey: .data).unseen)
        case "host_changed": self = .hostChanged(try c.decode(AgentHost.self, forKey: .data))
        case "extensions_changed": self = .extensionsChanged
        case "projects_changed": self = .projectsChanged
        case "search_index_changed": self = .searchIndexChanged(try c.decode(SearchStatus.self, forKey: .data))
        case "pull_request_changed": self = .pullRequestChanged(try c.decode(PullView.self, forKey: .data))
        case "ticket_check_changed": self = .ticketCheckChanged(try c.decode(TicketCheck.self, forKey: .data))
        case "teach_changed":
            let data = try c.decode(TeachData.self, forKey: .data)
            self = .teachChanged(project: data.project, open: data.open)
        case "collisions_changed": self = .collisionsChanged
        case "plan_changed": self = .planChanged
        case "tunnels_changed": self = .tunnelsChanged
        case "saved_servers_changed": self = .savedServersChanged
        case "routines_changed": self = .routinesChanged
        case "servers_changed": self = .serversChanged(sessionId: try c.decode(NoticeSession.self, forKey: .data).sessionId)
        case "log_changed": self = .logChanged(file: try c.decode(LogData.self, forKey: .data).file)
        case "log_filter_changed":
            let data = try c.decode(LogFilterData.self, forKey: .data)
            self = .logFilterChanged(id: data.id, filter: data.filter)
        case "copies_changed": self = .copiesChanged(try c.decode(Copies.self, forKey: .data))
        case "limits_changed": self = .limitsChanged(try c.decode(Limits.self, forKey: .data))
        case "branches_changed": self = .branchesChanged
        case "running_changed": self = .runningChanged
        case "toolbox_changed": self = .toolboxChanged(sessionId: try c.decode(NoticeSession.self, forKey: .data).sessionId)
        case "bundle_changed":
            let data = try c.decode(BundleData.self, forKey: .data)
            self = .bundleChanged(sessionId: data.sessionId, bundle: data.bundle)
        case "terminal_type":
            // A step this app does not know fails the whole event: nothing of it is typed.
            self = .terminalType(try c.decode(TerminalTypeRequest.self, forKey: .data))
        case "connectors_changed": self = .connectorsChanged
        case "calendar_changed": self = .calendarChanged
        case "boards_changed": self = .boardsChanged(id: try c.decode(BoardData.self, forKey: .data).id)
        case "hold_changed": self = .holdChanged
        case "templates_changed": self = .templatesChanged
        case "terminal_wanted": self = .terminalWanted(sessionId: try c.decode(NoticeSession.self, forKey: .data).sessionId)
        case "update_changed": self = .updateChanged(try c.decode(UpdateStatus.self, forKey: .data))
        case "notice":
            let n = try c.decode(NoticeData.self, forKey: .data)
            self = .notice(kind: n.kind, title: n.title, body: n.body, sessionId: n.sessionId, connector: n.connector, questionId: n.questionId)
        default:
            throw DecodingError.dataCorruptedError(forKey: .type, in: c, debugDescription: "Unknown event \(type)")
        }
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: TypeKey.self)
        switch self {
        case .sessionChanged(let s): try c.encode("session_changed", forKey: .type); try c.encode(s, forKey: .data)
        case .sessionRemoved(let id): try c.encode("session_removed", forKey: .type); try c.encode(RemovedData(id: id), forKey: .data)
        case .inboxChanged(let n): try c.encode("inbox_changed", forKey: .type); try c.encode(InboxData(unseen: n), forKey: .data)
        case .hostChanged(let h): try c.encode("host_changed", forKey: .type); try c.encode(h, forKey: .data)
        case .searchIndexChanged(let v): try c.encode("search_index_changed", forKey: .type); try c.encode(v, forKey: .data)
        case .pullRequestChanged(let v): try c.encode("pull_request_changed", forKey: .type); try c.encode(v, forKey: .data)
        case .projectsChanged: try c.encode("projects_changed", forKey: .type); try c.encode(Empty(), forKey: .data)
        case .extensionsChanged: try c.encode("extensions_changed", forKey: .type); try c.encode(Empty(), forKey: .data)
        case .connectorsChanged: try c.encode("connectors_changed", forKey: .type); try c.encode(Empty(), forKey: .data)
        case .boardsChanged(let id): try c.encode("boards_changed", forKey: .type); try c.encode(BoardData(id: id), forKey: .data)
        case .calendarChanged: try c.encode("calendar_changed", forKey: .type); try c.encode(Empty(), forKey: .data)
        case .holdChanged: try c.encode("hold_changed", forKey: .type); try c.encode(Empty(), forKey: .data)
        case .limitsChanged(let limits): try c.encode("limits_changed", forKey: .type); try c.encode(limits, forKey: .data)
        case .terminalType(let request): try c.encode("terminal_type", forKey: .type); try c.encode(request, forKey: .data)
        case .copiesChanged(let copies): try c.encode("copies_changed", forKey: .type); try c.encode(copies, forKey: .data)
        case .collisionsChanged: try c.encode("collisions_changed", forKey: .type); try c.encode(Empty(), forKey: .data)
        case .planChanged: try c.encode("plan_changed", forKey: .type); try c.encode(Empty(), forKey: .data)
        case .tunnelsChanged: try c.encode("tunnels_changed", forKey: .type); try c.encode(Empty(), forKey: .data)
        case .savedServersChanged: try c.encode("saved_servers_changed", forKey: .type); try c.encode(Empty(), forKey: .data)
        case .routinesChanged: try c.encode("routines_changed", forKey: .type); try c.encode(Empty(), forKey: .data)
        case .serversChanged(let id): try c.encode("servers_changed", forKey: .type); try c.encode(NoticeSession(sessionId: id), forKey: .data)
        case .logChanged(let file): try c.encode("log_changed", forKey: .type); try c.encode(LogData(file: file), forKey: .data)
        case .logFilterChanged(let id, let filter): try c.encode("log_filter_changed", forKey: .type); try c.encode(LogFilterData(id: id, filter: filter), forKey: .data)
        case .branchesChanged: try c.encode("branches_changed", forKey: .type); try c.encode(Empty(), forKey: .data)
        case .runningChanged: try c.encode("running_changed", forKey: .type); try c.encode(Empty(), forKey: .data)
        case .toolboxChanged(let id): try c.encode("toolbox_changed", forKey: .type); try c.encode(NoticeSession(sessionId: id), forKey: .data)
        case .bundleChanged(let id, let bundle): try c.encode("bundle_changed", forKey: .type); try c.encode(BundleData(sessionId: id, bundle: bundle), forKey: .data)
        case .teachChanged(let project, let open): try c.encode("teach_changed", forKey: .type); try c.encode(TeachData(project: project, open: open), forKey: .data)
        case .ticketCheckChanged(let check): try c.encode("ticket_check_changed", forKey: .type); try c.encode(check, forKey: .data)
        case .templatesChanged: try c.encode("templates_changed", forKey: .type); try c.encode(Empty(), forKey: .data)
        case .terminalWanted(let id): try c.encode("terminal_wanted", forKey: .type); try c.encode(NoticeSession(sessionId: id), forKey: .data)
        case .updateChanged(let u): try c.encode("update_changed", forKey: .type); try c.encode(u, forKey: .data)
        case .notice(let kind, let title, let body, let sid, let connector, let questionId):
            try c.encode("notice", forKey: .type)
            try c.encode(NoticeData(kind: kind, title: title, body: body, sessionId: sid, connector: connector, questionId: questionId), forKey: .data)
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
    public var host: String?
    public var firstPrompt: String?
    /// Claude only: follow and steer this agent from claude.ai or the Claude app. nil: Core uses its setting. Never sent for Codex.
    public var remoteControl: Bool?
    /// Files of this computer that the agent gets with its first message.
    public var attachments: [String]?
    /// Archives of this computer that Core unpacks for the agent.
    public var bundles: [String]?

    public init(name: String? = nil, workspace: WorkspaceRequest, sourceItemId: String? = nil, agent: AgentKind? = nil,
                host: String? = nil, firstPrompt: String? = nil, remoteControl: Bool? = nil) {
        self.name = name; self.workspace = workspace; self.sourceItemId = sourceItemId; self.agent = agent
        self.host = host; self.firstPrompt = firstPrompt
        self.remoteControl = agent == .codex ? nil : remoteControl
    }
    enum CodingKeys: String, CodingKey {
        case name, workspace, sourceItemId = "source_item_id", agent, host
        case firstPrompt = "first_prompt", remoteControl = "remote_control", attachments, bundles
    }
    public func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        try c.encodeIfPresent(name, forKey: .name)
        try c.encode(workspace, forKey: .workspace)
        try c.encodeIfPresent(sourceItemId, forKey: .sourceItemId)
        try c.encodeIfPresent(agent, forKey: .agent)
        try c.encodeIfPresent(host, forKey: .host)
        try c.encodeIfPresent(firstPrompt, forKey: .firstPrompt)
        // Codex cannot do it for a single agent; nothing is sent, whatever the form held.
        if agent != .codex { try c.encodeIfPresent(remoteControl, forKey: .remoteControl) }
        if attachments?.isEmpty == false { try c.encode(attachments, forKey: .attachments) }
        if bundles?.isEmpty == false { try c.encode(bundles, forKey: .bundles) }
    }
}

/// What a form does with the remote-control switch.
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
    /// Parts that run code on this computer: `hooks`, `mcp_servers`, ...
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
    /// nil: can't tell before install. Empty: nothing runs by itself.
    public var runsCode: [String]?
    public var id: String { "\(agent.rawValue):\(marketplace):\(name)" }

    /// What the install confirmation must say, or nil when nothing needs saying.
    public var installWarning: String? {
        guard let runsCode else { return "This plugin may run code on this computer. Switchyard can't tell before it's installed." }
        guard !runsCode.isEmpty else { return nil }
        let parts = runsCode.map { $0.replacingOccurrences(of: "_", with: " ") }.joined(separator: ", ")
        return "\(name) includes \(parts). These run on this computer with your access."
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
