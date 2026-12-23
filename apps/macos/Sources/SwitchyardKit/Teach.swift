import Foundation
import Observation

// docs/api.md, "Say it once". Every text is plain text, never markup.

public enum TeachState: String, Codable, Sendable, Hashable {
    case idle, looking, failed
    public init(from d: Decoder) throws { self = TeachState(rawValue: try d.singleValueContainer().decode(String.self)) ?? .idle }
}

public enum TeachEntryState: String, Codable, Sendable, Hashable {
    case open, adding, branch, pullRequest = "pull_request", merged, alreadyThere = "already_there", refused
    /// A state of a newer Core: the entry is shown with nothing to press.
    case unknown
    public init(from d: Decoder) throws { self = TeachEntryState(rawValue: try d.singleValueContainer().decode(String.self)) ?? .unknown }
}

public struct TeachEntry: Codable, Sendable, Equatable, Identifiable {
    public var id: String
    /// The owner's own words.
    public var said: String
    public var conversations: Int
    public var line: String
    public var state: TeachEntryState
    public var files: [String]?
    public var branch: String?
    public var pullUrl: String?
    enum CodingKeys: String, CodingKey { case id, said, conversations, line, state, files, branch, pullUrl = "pull_url" }

    public init(id: String, said: String, conversations: Int, line: String, state: TeachEntryState = .open, branch: String? = nil, pullUrl: String? = nil) {
        self.id = id; self.said = said; self.conversations = conversations; self.line = line; self.state = state
        self.branch = branch; self.pullUrl = pullUrl
    }

    /// Where the line is now, once the owner added it.
    public var whereItIs: String? {
        switch state {
        case .open, .refused, .unknown: return nil
        case .adding: return "Adding…"
        case .branch: return "On branch \(branch ?? "switchyard/agents-know"): merge it"
        case .pullRequest:
            let number = pullUrl?.split(separator: "/").last.flatMap { Int($0) }
            return number.map { "In pull request #\($0)" } ?? "In a pull request"
        case .merged: return "Agents know it"
        case .alreadyThere: return "Already there"
        }
    }
}

public struct TeachList: Codable, Sendable, Equatable {
    public var project: String
    public var state: TeachState
    public var lookedAt: Date?
    public var days: Int
    public var problem: String?
    public var notes: [String]?
    public var entries: [TeachEntry]
    enum CodingKeys: String, CodingKey { case project, state, lookedAt = "looked_at", days, problem, notes, entries }
    public init(project: String, state: TeachState = .idle, lookedAt: Date? = nil, days: Int = 30, problem: String? = nil,
                notes: [String]? = nil, entries: [TeachEntry] = []) {
        self.project = project; self.state = state; self.lookedAt = lookedAt; self.days = days; self.problem = problem
        self.notes = notes; self.entries = entries
    }
}

extension CoreClient {
    public func teach(_ method: String, project: String, _ extra: [String: JSONValue] = [:]) async throws -> TeachList {
        var o = extra
        o["project"] = .string(project)
        return try await call("teach.\(method)", params: .object(o))
    }
}

/// "What agents should know": what the owner said more than once, by project.
@MainActor @Observable
public final class TeachModel {
    @ObservationIgnored weak var store: AppStore?
    public internal(set) var supported = false
    /// The project whose panel is open.
    public var shown: String?
    private var lists: [String: TeachList] = [:]
    /// How many entries wait, as Core last said.
    private var counts: [String: Int] = [:]

    private var problems: [String: String] = [:]
    private var projectProblems: [String: String] = [:]
    /// The lines the owner changed, by entry.
    private var drafts: [String: String] = [:]
    private var busy: Set<String> = []
    /// Numbers the calls of each project: an answer older than what is shown is left out.
    @ObservationIgnored private var asked: [String: Int] = [:]
    @ObservationIgnored private var taken: [String: Int] = [:]

    public func list(_ project: String) -> TeachList? { lists[project] }
    public func count(_ project: String) -> Int { supported ? counts[project] ?? 0 : 0 }
    public func line(_ entry: TeachEntry) -> String { drafts[entry.id] ?? entry.line }
    public func setLine(_ line: String, for entry: TeachEntry) { drafts[entry.id] = line == entry.line ? nil : line }
    public func isBusy(_ id: String) -> Bool { busy.contains(id) }
    public func problem(_ id: String) -> String? { problems[id] }
    public func problem(of project: String) -> String? { projectProblems[project] }
    var hasTypedLines: Bool { !drafts.isEmpty }

    /// What Core would refuse (docs/api.md): the line is one line of 1 to 200 characters.
    public static func lineProblem(_ line: String) -> String? {
        if line.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty { return "Write a line first." }
        if line.contains(where: \.isNewline) { return "It must be one line." }
        return line.count > 200 ? "At most 200 characters." : nil
    }

    public func open(_ project: String) async {
        guard supported else { return }
        shown = project
        await ask("list", project)
    }

    public func look(_ project: String) async { await ask("look", project) }

    private func take(_ list: TeachList, _ project: String, at number: Int) {
        guard number > taken[project] ?? 0 else { return }
        taken[project] = number
        // What was typed for an entry that is gone can go nowhere.
        for old in lists[project]?.entries ?? [] where !list.entries.contains(where: { $0.id == old.id }) {
            drafts[old.id] = nil; problems[old.id] = nil
        }
        lists[project] = list
        counts[project] = list.entries.filter { $0.state == .open }.count
        // A note about an entry that was decided has no cause any more.
        for entry in list.entries where entry.state != .open { problems[entry.id] = nil; drafts[entry.id] = nil }
    }

    private func number(_ project: String) -> Int {
        let next = (asked[project] ?? 0) + 1
        asked[project] = next
        return next
    }

    private func ask(_ method: String, _ project: String) async {
        guard let store, supported else { return }
        let mine = number(project)
        do {
            let list = try await store.client.teach(method, project: project)
            take(list, project, at: mine)
            projectProblems[project] = nil
        } catch {
            projectProblems[project] = Self.words(error)
        }
    }

    func changed(_ project: String, open: Int) {
        counts[project] = open
        // Also a closed panel with a typed line: the entry may be gone.
        let typed = lists[project]?.entries.contains { drafts[$0.id] != nil } == true
        if shown == project || typed { Task { await ask("list", project) } }
    }

    /// After a new connection: the open panel is listed again.
    func reload() {
        if let shown { Task { await ask("list", shown) } }
    }

    public func add(_ entry: TeachEntry, in project: String) async {
        let edited = drafts[entry.id]
        guard Self.lineProblem(edited ?? entry.line) == nil else { return }
        await decide(entry, project, "add", edited.map { ["line": .string($0)] } ?? [:])
    }

    public func refuse(_ entry: TeachEntry, in project: String, undo: Bool = false) async {
        await decide(entry, project, "refuse", undo ? ["undo": .bool(true)] : [:])
    }

    /// One decision for an entry at a time: a second click sends nothing.
    private func decide(_ entry: TeachEntry, _ project: String, _ method: String, _ extra: [String: JSONValue]) async {
        guard let store, supported, busy.insert(entry.id).inserted else { return }
        defer { busy.remove(entry.id) }
        problems[entry.id] = nil
        let mine = number(project)
        var params = extra
        params["id"] = .string(entry.id)
        do {
            let list = try await store.client.teach(method, project: project, params)
            drafts[entry.id] = nil
            take(list, project, at: mine)
        } catch {
            problems[entry.id] = switch error as? CoreError {
            case .timeout, .notConnected: "Not sure whether it was done. Look before you try again."
            default: Self.words(error)
            }
            await ask("list", project)
        }
    }

    /// Core's and the repository's own words.
    private static func words(_ error: Error) -> String {
        if case .rpc(_, let message) = error as? CoreError { return message }
        return error.localizedDescription
    }
}

extension AppStore {
    /// The projects of this computer, which have a panel: the saved repositories and those of local agents.
    public var teachProjects: [String] {
        guard teach.supported else { return [] }
        let paths = Set(repos.map(\.path) + sessions.filter { $0.host == localHostName }.compactMap(\.repoPath))
        return paths.filter { !$0.isEmpty }.sorted()
    }
}
