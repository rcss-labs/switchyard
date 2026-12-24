import Foundation

// `pulls.*` (docs/api.md, "Pull requests").

/// A state or kind from a newer Core reads as the last case, never as a failure.
public protocol LenientWord: RawRepresentable, Codable where RawValue == String { static var unknownWord: Self { get } }
extension LenientWord {
    public init(from decoder: Decoder) throws {
        let word = try decoder.singleValueContainer().decode(String.self)
        self = Self(rawValue: word) ?? .unknownWord
    }
}

public enum PullState: String, LenientWord, Sendable {
    case draft, open, merged, closed, unknown
    public static var unknownWord: PullState { .unknown }
}

public enum MergeState: String, LenientWord, Sendable {
    case ready, conflicts, behind, reviewMissing = "review_missing", blocked, checking
    public static var unknownWord: MergeState { .checking }
}

/// In the order in which checks are listed.
public enum CheckState: String, LenientWord, Sendable {
    case failed, running, queued, passed, skipped
    public static var unknownWord: CheckState { .queued }
}

public enum MergeMethod: String, LenientWord, Sendable {
    case merge, squash, rebase, unknown
    public static var unknownWord: MergeMethod { .unknown }
    public var label: String { self == .merge ? "Merge commit" : self == .squash ? "Squash and merge" : "Rebase and merge" }
}

public struct PullCheck: Codable, Sendable, Equatable, Identifiable {
    public var id: String
    public var name: String
    public var state: CheckState
    public var durationSeconds: UInt64?
    public var url: String?
    /// Markdown; may be empty.
    public var text: String?
    public var hasLog: Bool?
    enum CodingKeys: String, CodingKey { case id, name, state, durationSeconds = "duration_seconds", url, text, hasLog = "has_log" }
    public init(id: String, name: String, state: CheckState, durationSeconds: UInt64? = nil, url: String? = nil, text: String? = nil, hasLog: Bool? = nil) {
        self.id = id; self.name = name; self.state = state; self.durationSeconds = durationSeconds; self.url = url; self.text = text; self.hasLog = hasLog
    }
}

public struct ReviewComment: Codable, Sendable, Equatable {
    public var author: String
    public var body: String
    public var at: Date?
    public init(author: String, body: String, at: Date? = nil) { self.author = author; self.body = body; self.at = at }
}

/// A review conversation that is not resolved.
public struct ReviewThread: Codable, Sendable, Equatable, Identifiable {
    public var id: String
    public var path: String
    public var line: UInt32?
    public var outdated: Bool?
    public var url: String?
    public var comments: [ReviewComment]
    public init(id: String, path: String, line: UInt32? = nil, outdated: Bool? = nil, url: String? = nil, comments: [ReviewComment]) {
        self.id = id; self.path = path; self.line = line; self.outdated = outdated; self.url = url; self.comments = comments
    }
}

public struct PullRequest: Codable, Sendable, Equatable {
    public var url: String
    public var repo: String
    public var number: UInt64
    public var title: String
    public var state: PullState
    public var branch: String
    public var baseBranch: String
    public var headSha: String
    public var fromFork: Bool?
    public var mergeState: MergeState?
    public var checks: [PullCheck]?
    public var threads: [ReviewThread]?
    public var changesRequested: Bool?
    public var mergeMethods: [MergeMethod]?
    public var fetchedAt: Date
    public var notes: [String]?
    enum CodingKeys: String, CodingKey {
        case url, repo, number, title, state, branch, baseBranch = "base_branch", headSha = "head_sha", fromFork = "from_fork"
        case mergeState = "merge_state", checks, threads, changesRequested = "changes_requested", mergeMethods = "merge_methods", fetchedAt = "fetched_at", notes
    }
    public init(url: String, repo: String, number: UInt64, title: String, state: PullState = .open, branch: String, baseBranch: String = "main", headSha: String,
                fromFork: Bool? = nil, mergeState: MergeState? = nil, checks: [PullCheck]? = nil, threads: [ReviewThread]? = nil,
                mergeMethods: [MergeMethod]? = nil, fetchedAt: Date = Date(), notes: [String]? = nil) {
        self.url = url; self.repo = repo; self.number = number; self.title = title; self.state = state; self.branch = branch
        self.baseBranch = baseBranch; self.headSha = headSha; self.fromFork = fromFork; self.mergeState = mergeState
        self.checks = checks; self.threads = threads; self.mergeMethods = mergeMethods; self.fetchedAt = fetchedAt; self.notes = notes
    }
}

/// The answer of `pulls.get` and its like, and the data of `pull_request_changed`.
public struct PullView: Codable, Sendable, Equatable {
    public var sessionId: String
    public var pull: PullRequest?
    public var problem: String?
    enum CodingKeys: String, CodingKey { case sessionId = "session_id", pull, problem }
    public init(sessionId: String, pull: PullRequest? = nil, problem: String? = nil) { self.sessionId = sessionId; self.pull = pull; self.problem = problem }
}

public struct CheckLog: Codable, Sendable, Equatable {
    public var checkId: String
    public var step: String?
    public var text: String
    public var truncated: Bool?
    enum CodingKeys: String, CodingKey { case checkId = "check_id", step, text, truncated }
    public init(checkId: String, step: String? = nil, text: String, truncated: Bool? = nil) {
        self.checkId = checkId; self.step = step; self.text = text; self.truncated = truncated
    }

    /// What is drawn of a log: the last 200 lines, a very long line cut.
    public var shownText: String {
        text.split(separator: "\n", omittingEmptySubsequences: false).suffix(200)
            .map { $0.utf8.count > 2000 ? $0.prefix(2000) + " …" : $0 }.joined(separator: "\n")
    }
}

public struct PullSend: Decodable, Sendable, Equatable {
    public var text: String
    public var steps: [TerminalStep]
    public var continued: Bool?
    enum CodingKeys: String, CodingKey { case text, steps = "type", continued }
    public init(text: String, steps: [TerminalStep], continued: Bool? = nil) { self.text = text; self.steps = steps; self.continued = continued }
}
