import Foundation

// docs/api.md, "Instruments on agents": branches, files, tools, left running, log bundles and accounts.
// What Core leaves out is not known: it is never taken for 0 or for "nothing".

extension KeyedDecodingContainer {
    fileprivate func list<T: Decodable>(_ type: T.Type, _ key: Key) throws -> [T] { try decodeIfPresent([T].self, forKey: key) ?? [] }
    fileprivate func flag(_ key: Key) throws -> Bool { try decodeIfPresent(Bool.self, forKey: key) ?? false }
}

// MARK: Branches

public struct Branches: Decodable, Sendable, Equatable {
    public var repos: [RepoBranches]
    public var notListed: [String]
    enum CodingKeys: String, CodingKey { case repos, notListed = "not_listed", reading }
    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: CodingKeys.self)
        repos = try c.decode([RepoBranches].self, forKey: .repos)
        notListed = try c.list(String.self, .notListed)
        reading = try c.decodeIfPresent(Bool.self, forKey: .reading) ?? false
    }
    /// Nothing was read yet since Core started: an empty list says nothing.
    public var reading: Bool
    public var isLooking: Bool { reading && repos.isEmpty }
}

public struct RepoBranches: Decodable, Sendable, Equatable, Identifiable {
    public var repo: String
    public var host: String?
    public var name: String
    public var base: String?
    public var fetchedAt: Date?
    public var fetching: Bool
    public var error: String?
    public var rows: [BranchRow]
    public var id: String { "\(host ?? "")\n\(repo)" }
    enum CodingKeys: String, CodingKey { case repo, host, name, base, fetchedAt = "fetched_at", fetching, error, rows }
    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: CodingKeys.self)
        repo = try c.decode(String.self, forKey: .repo)
        host = try c.decodeIfPresent(String.self, forKey: .host)
        name = try c.decode(String.self, forKey: .name)
        base = try c.decodeIfPresent(String.self, forKey: .base)
        fetchedAt = try c.decodeIfPresent(Date.self, forKey: .fetchedAt)
        fetching = try c.flag(.fetching)
        error = try c.decodeIfPresent(String.self, forKey: .error)
        rows = try c.list(BranchRow.self, .rows)
    }
}

public struct LastCommit: Decodable, Sendable, Equatable {
    public var subject: String
    public var at: Date
}

public struct BranchPull: Decodable, Sendable, Equatable {
    public var number: Int
    public var state: String
    public var url: String
    public init(number: Int, state: String, url: String) { self.number = number; self.state = state; self.url = url }
    /// An identifier, not a count: no separator.
    public var words: String { "#\(number) \(CopyText.visible(state))" }
}

public struct BranchRow: Decodable, Sendable, Equatable, Identifiable {
    public var sessionId: String
    public var branch: String?
    public var head: String?
    public var ahead: Int?
    public var behind: Int?
    public var unpushed: Int?
    public var hasRemote: Bool
    public var changed: Int?
    public var untracked: Int?
    public var inProgress: String?
    public var lastCommit: LastCommit?
    public var sameBranchAs: [String]
    public var mergedBy: String?
    public var pull: BranchPull?
    public var id: String { sessionId }
    enum CodingKeys: String, CodingKey {
        case sessionId = "session_id", branch, head, ahead, behind, unpushed, hasRemote = "has_remote", changed, untracked
        case inProgress = "in_progress", lastCommit = "last_commit", sameBranchAs = "same_branch_as", mergedBy = "merged_by", pull
    }
    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: CodingKeys.self)
        sessionId = try c.decode(String.self, forKey: .sessionId)
        branch = try c.decodeIfPresent(String.self, forKey: .branch)
        head = try c.decodeIfPresent(String.self, forKey: .head)
        ahead = try c.decodeIfPresent(Int.self, forKey: .ahead)
        behind = try c.decodeIfPresent(Int.self, forKey: .behind)
        unpushed = try c.decodeIfPresent(Int.self, forKey: .unpushed)
        hasRemote = try c.flag(.hasRemote)
        changed = try c.decodeIfPresent(Int.self, forKey: .changed)
        untracked = try c.decodeIfPresent(Int.self, forKey: .untracked)
        inProgress = try c.decodeIfPresent(String.self, forKey: .inProgress)
        lastCommit = try c.decodeIfPresent(LastCommit.self, forKey: .lastCommit)
        sameBranchAs = try c.list(String.self, .sameBranchAs)
        mergedBy = try c.decodeIfPresent(String.self, forKey: .mergedBy)
        pull = try c.decodeIfPresent(BranchPull.self, forKey: .pull)
    }
}

// MARK: Files

public enum FilesAgainst: String, CaseIterable, Sendable, Identifiable {
    case near, given, all
    public var id: String { rawValue }
}

public struct SeenCounts: Codable, Sendable, Equatable, Hashable {
    public init(read: Int, changed: Int) { self.read = read; self.changed = changed }
    public var read: Int
    public var changed: Int
}

public struct SeenFile: Decodable, Sendable, Equatable, Identifiable {
    public var path: String
    public var times: Int
    public var partial: Bool
    public var firstAt: Date?
    public var lastAt: Date?
    public var workers: [String]
    public var byCommand: Bool
    public var id: String { path }
    enum CodingKeys: String, CodingKey { case path, times, partial, firstAt = "first_at", lastAt = "last_at", workers, byCommand = "by_command" }
    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: CodingKeys.self)
        path = try c.decode(String.self, forKey: .path)
        times = try c.decode(Int.self, forKey: .times)
        partial = try c.flag(.partial)
        firstAt = try c.decodeIfPresent(Date.self, forKey: .firstAt)
        lastAt = try c.decodeIfPresent(Date.self, forKey: .lastAt)
        workers = try c.list(String.self, .workers)
        byCommand = try c.flag(.byCommand)
    }
}

public struct SeenMore: Decodable, Sendable, Equatable {
    public var read: Int?
    public var changed: Int?
    public var created: Int?
    public var never: Int?
}

public struct SeenFiles: Decodable, Sendable, Equatable {
    public var tool: AgentKind
    public var readsKnown: Bool
    public var since: Date?
    public var read: [SeenFile]
    public var changed: [SeenFile]
    public var created: [SeenFile]
    public var unreadChanged: [String]
    public var never: [String]
    public var neverTotal: Int
    public var more: SeenMore?
    public var neverKnown: Bool?
    public var notes: [String]?
    enum CodingKeys: String, CodingKey {
        case tool, readsKnown = "reads_known", since, read, changed, created, unreadChanged = "unread_changed", never, neverTotal = "never_total", more, neverKnown = "never_known", notes
    }
}

// MARK: Tools and versions

public enum ToolboxState: String, Decodable, Sendable {
    case reading, ready, notKnown = "not_known"
    public init(from d: Decoder) throws { self = ToolboxState(rawValue: try d.singleValueContainer().decode(String.self)) ?? .notKnown }
}

public struct FoundTool: Decodable, Sendable, Equatable {
    public var path: String
    public var version: String?
    public var problem: String?
}

public struct ToolRow: Decodable, Sendable, Equatable, Identifiable {
    public var name: String
    public var agent: FoundTool?
    public var terminal: FoundTool?
    public var differs: Bool
    public var id: String { name }
    enum CodingKeys: String, CodingKey { case name, agent, terminal, differs }
    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: CodingKeys.self)
        name = try c.decode(String.self, forKey: .name)
        agent = try c.decodeIfPresent(FoundTool.self, forKey: .agent)
        terminal = try c.decodeIfPresent(FoundTool.self, forKey: .terminal)
        differs = try c.flag(.differs)
    }
}

public struct ToolboxPath: Decodable, Sendable, Equatable {
    public var agent: [String]
    public var terminal: [String]
}

/// A variable by its name only: nothing of its value is read, even from a Core that would send it.
public struct VariableRow: Decodable, Sendable, Equatable, Identifiable {
    public var name: String
    public var source: String?
    public var differs: Bool
    public var onlyAgent: Bool
    public var id: String { name }
    enum CodingKeys: String, CodingKey { case name, source, differs, onlyAgent = "only_agent" }
    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: CodingKeys.self)
        name = try c.decode(String.self, forKey: .name)
        source = try c.decodeIfPresent(String.self, forKey: .source)
        differs = try c.flag(.differs)
        onlyAgent = try c.flag(.onlyAgent)
    }
}

public struct Toolbox: Decodable, Sendable, Equatable {
    public var state: ToolboxState
    public var readAt: Date?
    public var tools: [ToolRow]
    public var path: ToolboxPath
    public var variables: [VariableRow]
    public var notes: [String]
    enum CodingKeys: String, CodingKey { case state, readAt = "read_at", tools, path, variables, notes }
    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: CodingKeys.self)
        state = try c.decode(ToolboxState.self, forKey: .state)
        readAt = try c.decodeIfPresent(Date.self, forKey: .readAt)
        tools = try c.list(ToolRow.self, .tools)
        path = try c.decodeIfPresent(ToolboxPath.self, forKey: .path) ?? ToolboxPath(agent: [], terminal: [])
        variables = try c.list(VariableRow.self, .variables)
        notes = try c.list(String.self, .notes)
    }
}

// MARK: Left running

public struct ListeningPort: Decodable, Sendable, Equatable {
    public var port: Int
    public var address: String
    public var openToNetwork: Bool
    enum CodingKeys: String, CodingKey { case port, address, openToNetwork = "open_to_network" }
    public init(port: Int, address: String, openToNetwork: Bool) { self.port = port; self.address = address; self.openToNetwork = openToNetwork }
    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: CodingKeys.self)
        port = try c.decode(Int.self, forKey: .port)
        address = try c.decode(String.self, forKey: .address)
        openToNetwork = try c.flag(.openToNetwork)
    }
}

public struct RunningContainer: Decodable, Sendable, Equatable {
    public var name: String
    public var image: String
}

public struct RunningRow: Decodable, Sendable, Equatable, Identifiable {
    public var id: String
    public var host: String?
    public var kind: String
    public var name: String
    public var chain: [String]
    public var ports: [ListeningPort]
    public var folder: String?
    public var since: Date?
    public var memoryBytes: Int?
    public var sessionId: String?
    public var sessionName: String?
    public var sessionState: SessionState?
    public var endedAt: Date?
    public var by: String
    public var below: Int?
    public var canForce: Bool
    public var container: RunningContainer?
    enum CodingKeys: String, CodingKey {
        case id, host, kind, name, chain, ports, folder, since, memoryBytes = "memory_bytes", sessionId = "session_id"
        case sessionName = "session_name", sessionState = "session_state", endedAt = "ended_at", by, below, canForce = "can_force", container
    }
    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: CodingKeys.self)
        id = try c.decode(String.self, forKey: .id)
        host = try c.decodeIfPresent(String.self, forKey: .host)
        kind = try c.decode(String.self, forKey: .kind)
        name = try c.decode(String.self, forKey: .name)
        chain = try c.list(String.self, .chain)
        ports = try c.list(ListeningPort.self, .ports)
        folder = try c.decodeIfPresent(String.self, forKey: .folder)
        since = try c.decodeIfPresent(Date.self, forKey: .since)
        memoryBytes = try c.decodeIfPresent(Int.self, forKey: .memoryBytes)
        sessionId = try c.decodeIfPresent(String.self, forKey: .sessionId)
        sessionName = try c.decodeIfPresent(String.self, forKey: .sessionName)
        sessionState = (try? c.decodeIfPresent(SessionState.self, forKey: .sessionState)) ?? nil
        endedAt = try c.decodeIfPresent(Date.self, forKey: .endedAt)
        by = try c.decode(String.self, forKey: .by)
        below = try c.decodeIfPresent(Int.self, forKey: .below)
        canForce = try c.flag(.canForce)
        container = try c.decodeIfPresent(RunningContainer.self, forKey: .container)
    }
}

public struct Running: Decodable, Sendable, Equatable {
    public var rows: [RunningRow]
    public var notListed: [String]
    /// "NAME has not answered."
    public var notes: [String]
    enum CodingKeys: String, CodingKey { case rows, notListed = "not_listed", notes }
    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: CodingKeys.self)
        rows = try c.decode([RunningRow].self, forKey: .rows)
        notListed = try c.list(String.self, .notListed)
        notes = try c.list(String.self, .notes)
    }
}

// MARK: Log bundles

public enum BundleState: String, Codable, Sendable {
    case unpacking, counting, ready, failed, cancelled, givenAsIs = "given_as_is"
    public init(from d: Decoder) throws { self = BundleState(rawValue: try d.singleValueContainer().decode(String.self)) ?? .failed }
}

public struct BundleFolder: Codable, Sendable, Equatable {
    public var path: String
    public var files: Int
    public var bytes: Int
}
public struct BundleErrors: Codable, Sendable, Equatable {
    public var path: String
    public var errors: Int
    public var warnings: Int
}
public struct BundleFile: Codable, Sendable, Equatable {
    public var path: String
    public var bytes: Int
}
public struct LeftOut: Codable, Sendable, Equatable {
    public var reason: String
    public var count: Int
    public var names: [String]?
}
public struct BundleCounted: Codable, Sendable, Equatable {
    public var done: Int
    public var total: Int
    public init(done: Int, total: Int) { self.done = done; self.total = total }
}

public struct LogBundle: Codable, Sendable, Equatable, Identifiable {
    public var id: String
    public var name: String
    public var path: String
    public var state: BundleState
    public var reason: String?
    public var done: Int?
    public var total: Int?
    public var files: Int
    public var bytes: Int
    public var from: Date?
    public var to: Date?
    public var folders: [BundleFolder]?
    public var errors: [BundleErrors]?
    public var largest: [BundleFile]?
    public var leftOut: [LeftOut]?
    public var stopped: String?
    public var counted: BundleCounted?
    public var notes: [String]?
    enum CodingKeys: String, CodingKey {
        case id, name, path, state, reason, done, total, files, bytes, from, to, folders, errors, largest, leftOut = "left_out", stopped, counted, notes
    }
}

struct BundleSteps: Decodable, Sendable { var type: [TerminalStep] }

// MARK: Account

public struct Account: Codable, Sendable, Equatable, Hashable {
    public struct Aws: Codable, Sendable, Equatable, Hashable {
        public var state: String
        public var account: String?
        public var principal: String?
        public var region: String?
        public var profile: String?
        public var source: String?
        /// When AWS answered what `state` says; a later read of the files does not renew it.
        public var askedAt: Date?
        enum CodingKeys: String, CodingKey { case state, account, principal, region, profile, source, askedAt = "asked_at" }
    }
    public struct Kube: Codable, Sendable, Equatable, Hashable {
        public var context: String
        public var cluster: String?
        public var namespace: String?
    }
    public struct Github: Codable, Sendable, Equatable, Hashable {
        public var login: String
        public var host: String
        public var source: String?
    }
    public struct Git: Codable, Sendable, Equatable, Hashable {
        public var name: String?
        public var email: String?
    }
    public var readAt: Date
    public var aws: Aws?
    public var kube: Kube?
    public var github: Github?
    public var git: Git?
    public var dockerContext: String?
    public var computer: String
    public var notes: [String]?
    enum CodingKeys: String, CodingKey { case readAt = "read_at", aws, kube, github, git, dockerContext = "docker_context", computer, notes }
}

public enum MarkKind: String, Codable, Sendable, CaseIterable, Identifiable {
    case awsAccount = "aws_account", kubeContext = "kube_context", githubLogin = "github_login"
    public var id: String { rawValue }
}

public struct AccountMark: Codable, Sendable, Equatable, Hashable {
    public var kind: MarkKind
    public var value: String
    public var name: String
    public var colour: ProjectColor
    public init(kind: MarkKind, value: String, name: String, colour: ProjectColor) {
        self.kind = kind; self.value = value; self.name = name; self.colour = colour
    }
}

// MARK: Calls

extension CoreClient {
    public func branches() async throws -> Branches { try await call("branches.list") }
    public func fetchBranches(repo: String, host: String?) async throws -> Branches {
        var o: [String: JSONValue] = ["repo": .string(repo)]
        if let host { o["host"] = .string(host) }
        return try await call("branches.fetch", params: .object(o))
    }
    public func seenFiles(_ id: String, against: FilesAgainst, query: String) async throws -> SeenFiles {
        var o: [String: JSONValue] = ["id": .string(id), "against": .string(against.rawValue)]
        if !query.isEmpty { o["query"] = .string(query) }
        return try await call("sessions.files", params: .object(o))
    }
    public func toolbox(_ id: String, refresh: Bool) async throws -> Toolbox {
        try await call("sessions.toolbox", params: ["id": .string(id), "refresh": .bool(refresh)])
    }
    public func refreshPath(host: String?) async throws {
        try await call("agents.refresh_path", params: .object(host.map { ["host": .string($0)] } ?? [:]))
    }
    public func running() async throws -> Running { try await call("running.list") }
    public func stopRunning(_ id: String, force: Bool) async throws -> Running {
        try await call("running.stop", params: ["id": .string(id), "force": .bool(force)])
    }
    public func bundles(_ session: String) async throws -> [LogBundle] { try await call("bundles.list", params: ["session_id": .string(session)]) }
    public func addBundle(_ session: String, path: String) async throws -> LogBundle {
        try await call("bundles.add", params: ["session_id": .string(session), "path": .string(path)])
    }
    public func bundleFromTicket(_ session: String, item: String, attachment: String) async throws -> LogBundle {
        try await call("bundles.from_ticket", params: ["session_id": .string(session), "item_id": .string(item), "attachment_id": .string(attachment)])
    }
    public func cancelBundle(_ session: String, id: String) async throws -> [LogBundle] {
        try await call("bundles.cancel", params: ["session_id": .string(session), "id": .string(id)])
    }
    public func removeBundle(_ session: String, id: String) async throws -> [LogBundle] {
        try await call("bundles.remove", params: ["session_id": .string(session), "id": .string(id)])
    }
    public func bundleTold(_ session: String, id: String) async throws -> [TerminalStep] {
        let steps: BundleSteps = try await call("bundles.told", params: ["session_id": .string(session), "id": .string(id)])
        return steps.type
    }
    public func account(_ id: String, refresh: Bool, askAws: Bool) async throws -> Account {
        try await call("sessions.account", params: ["id": .string(id), "refresh": .bool(refresh), "ask_aws": .bool(askAws)])
    }
    public func accountPreview(repo: String?, host: String?, askAws: Bool) async throws -> Account {
        var o: [String: JSONValue] = ["ask_aws": .bool(askAws)]
        if let repo { o["repo"] = .string(repo) }
        if let host { o["host"] = .string(host) }
        return try await call("accounts.preview", params: .object(o))
    }
}
