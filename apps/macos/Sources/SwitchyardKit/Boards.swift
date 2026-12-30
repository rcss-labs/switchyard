import Foundation
import Observation

// docs/api.md, "Jira boards". Every text of a ticket comes from outside: plain text only.

/// `BoardSend.problem` when the owner has to say which status "In Progress" is.
public let PROBLEM_CHOOSE_IN_PROGRESS = "Choose what In Progress means for this board"

/// One entry of `Settings.jira_boards`.
public struct JiraBoardChoice: Codable, Sendable, Equatable, Hashable, Identifiable {
    public var id: UInt64
    public var name: String
    /// The status id that "In Progress" means here. nil: found by itself.
    public var inProgress: String?
    enum CodingKeys: String, CodingKey { case id, name, inProgress = "in_progress" }
    public init(id: UInt64, name: String, inProgress: String? = nil) { self.id = id; self.name = name; self.inProgress = inProgress }
}

public struct BoardInfo: Codable, Sendable, Equatable, Identifiable {
    public var id: UInt64
    public var name: String
    public var kind: String
    public var project: String?
    public init(id: UInt64, name: String, kind: String, project: String? = nil) {
        self.id = id; self.name = name; self.kind = kind; self.project = project
    }
}

public struct BoardsAvailable: Codable, Sendable, Equatable {
    public var boards: [BoardInfo]
    public var more: Bool
    public init(boards: [BoardInfo], more: Bool) { self.boards = boards; self.more = more }
}

public struct BoardStatus: Codable, Sendable, Equatable, Identifiable {
    public var id: String
    public var name: String
    public init(id: String, name: String) { self.id = id; self.name = name }
}

public struct BoardTicket: Codable, Sendable, Equatable, Identifiable {
    public var key: String
    public var title: String
    public var url: String
    public var status: String
    public var typeLabel: String
    public var priority: String?
    public var assignee: String?
    public var sessionId: String?
    public var id: String { key }
    enum CodingKeys: String, CodingKey { case key, title, url, status, typeLabel = "type_label", priority, assignee, sessionId = "session_id" }
    public init(key: String, title: String, url: String, status: String, typeLabel: String, priority: String? = nil,
                assignee: String? = nil, sessionId: String? = nil) {
        self.key = key; self.title = title; self.url = url; self.status = status; self.typeLabel = typeLabel
        self.priority = priority; self.assignee = assignee; self.sessionId = sessionId
    }
}

public struct BoardColumn: Codable, Sendable, Equatable {
    public var name: String
    public var statusIds: [String]
    public var tickets: [BoardTicket]
    enum CodingKeys: String, CodingKey { case name, statusIds = "status_ids", tickets }
    public init(name: String, statusIds: [String], tickets: [BoardTicket]) { self.name = name; self.statusIds = statusIds; self.tickets = tickets }
}

public enum SendStep: String, Codable, Sendable, Equatable { case repository, move, start }

public enum SendState: String, Codable, Sendable, Equatable {
    case running, needsYou = "needs_you", failed, started
}

/// What a card of "Send to Agent" offers.
public enum SendAction: Equatable, Sendable { case chooseRepository, chooseInProgress, retry, remove }

public struct BoardSend: Codable, Sendable, Equatable, Identifiable {
    public var key: String
    public var title: String
    public var step: SendStep
    public var state: SendState
    public var problem: String?
    public var sessionId: String?
    public var suggestion: WorkspaceSuggestion?
    public var id: String { key }
    enum CodingKeys: String, CodingKey { case key, title, step, state, problem, sessionId = "session_id", suggestion }
    public init(key: String, title: String, step: SendStep, state: SendState, problem: String? = nil, sessionId: String? = nil,
                suggestion: WorkspaceSuggestion? = nil) {
        self.key = key; self.title = title; self.step = step; self.state = state
        self.problem = problem; self.sessionId = sessionId; self.suggestion = suggestion
    }

    public var actions: [SendAction] {
        switch state {
        case .needsYou: return [.chooseRepository, .remove]
        case .failed: return (problem == PROBLEM_CHOOSE_IN_PROGRESS ? [.chooseInProgress] : []) + [.retry, .remove]
        case .running, .started: return []
        }
    }
}

public struct BoardView: Codable, Sendable, Equatable, Identifiable {
    public var id: UInt64
    public var name: String
    public var kind: String
    public var sprint: String?
    public var columns: [BoardColumn]
    public var sends: [BoardSend]
    public var readAt: Date?
    public var problem: String?
    public var more: Bool
    enum CodingKeys: String, CodingKey { case id, name, kind, sprint, columns, sends, readAt = "read_at", problem, more }
    public init(id: UInt64, name: String, kind: String, sprint: String? = nil, columns: [BoardColumn] = [], sends: [BoardSend] = [],
                readAt: Date? = nil, problem: String? = nil, more: Bool = false) {
        self.id = id; self.name = name; self.kind = kind; self.sprint = sprint; self.columns = columns
        self.sends = sends; self.readAt = readAt; self.problem = problem; self.more = more
    }
}

/// What the page shows in place of a board.
public enum BoardsEmpty: Equatable, Sendable { case noneChosen, reading, failed(String) }

extension BoardView {
    /// Core answered before Jira did: nothing is known of this board yet.
    public var neverRead: Bool { readAt == nil && problem == nil }
}

public enum BoardWords {
    public static func readAgo(_ date: Date, now: Date) -> String {
        let minutes = Int(max(0, now.timeIntervalSince(date)) / 60)
        if minutes < 1 { return "read just now" }
        return minutes < 60 ? "read \(minutes) min ago" : "read \(minutes / 60) h ago"
    }
}

/// Where something is dropped: only the column "Send to Agent" takes it.
public enum BoardDropTarget: Sendable { case send, column }

extension CoreClient {
    public func availableBoards(query: String) async throws -> BoardsAvailable {
        try await call("boards.available", params: .object(query.isEmpty ? [:] : ["query": .string(query)]))
    }
    public func listBoards() async throws -> [BoardView] { try await lossyList("boards.list", params: [:]) }
    public func refreshBoard(_ id: UInt64) async throws -> BoardView { try await call("boards.refresh", params: ["id": .number(Double(id))]) }
    public func boardStatuses(_ id: UInt64) async throws -> [BoardStatus] {
        try await lossyList("boards.statuses", params: ["id": .number(Double(id))])
    }
    public func sendTicket(board: UInt64, key: String, repoPath: String?, baseBranch: String?) async throws -> BoardSend {
        var params: [String: JSONValue] = ["board_id": .number(Double(board)), "key": .string(key)]
        if let repoPath { params["repo_path"] = .string(repoPath) }
        if let baseBranch { params["base_branch"] = .string(baseBranch) }
        return try await call("boards.send", params: .object(params))
    }
    public func retryTicket(board: UInt64, key: String) async throws -> BoardSend {
        try await call("boards.retry", params: ["board_id": .number(Double(board)), "key": .string(key)])
    }
    public func removeTicket(board: UInt64, key: String) async throws {
        try await call("boards.remove", params: ["board_id": .number(Double(board)), "key": .string(key)])
    }
}

/// The page "Jira boards".
@MainActor @Observable
public final class BoardsModel {
    /// Core has the capability `jira_boards`.
    public internal(set) var supported = false
    public private(set) var views: [BoardView] = []
    /// The board the owner switched to; nil is the first.
    private var selected: UInt64?
    /// Why the last `boards.list` was not answered.
    public private(set) var loadFailure: String?
    public private(set) var refreshing = false
    /// Tickets with a call on its way: nothing second is sent for them.
    public private(set) var busy: Set<String> = []
    @ObservationIgnored weak var store: AppStore?
    /// An answer to an older question does not replace a newer one.
    @ObservationIgnored private var asked = 0
    @ObservationIgnored private var staleUpTo = 0
    @ObservationIgnored private var meanings: [UInt64: String] = [:]

    init() {}

    /// The sidebar has the page: Core knows boards and one is chosen.
    public var shown: Bool { supported && store?.settings.jiraBoards?.isEmpty == false }

    public var current: BoardView? { views.first { $0.id == selected } ?? views.first }

    public var emptyNote: BoardsEmpty {
        if store?.settings.jiraBoards?.isEmpty != false { return .noneChosen }
        return loadFailure.map { .failed($0) } ?? .reading
    }

    /// Over the board: a list that Core did not answer, and why Jira did not give the board.
    public var problems: [String] { [loadFailure, current?.problem].compactMap { $0 } }

    /// A check mark in "Choose boards". A board taken off and on again keeps what "In Progress" means there.
    public func choose(_ board: BoardInfo, _ on: Bool, in list: inout [JiraBoardChoice]) {
        if let old = list.first(where: { $0.id == board.id }) { meanings[board.id] = old.inProgress }
        list.removeAll { $0.id == board.id }
        if on { list.append(JiraBoardChoice(id: board.id, name: board.name, inProgress: meanings[board.id])) }
    }

    /// A session changed. The mark of an agent comes with the list, and Core sends no `boards_changed` for an agent
    /// of the Inbox.
    func sessionChanged(_ old: Session?, _ new: Session?) {
        guard store?.route == .boards, (new ?? old)?.sourceItemId?.hasPrefix("jira:") == true, old?.state != new?.state else { return }
        Task { await load() }
    }

    /// The cards of "Send to Agent". A started one stands in its own column instead.
    public var sends: [BoardSend] { current?.sends.filter { $0.state != .started } ?? [] }

    public func tickets(in column: BoardColumn) -> [BoardTicket] {
        let onTheWay = Set(sends.map(\.key))
        return column.tickets.filter { !onTheWay.contains($0.key) }
    }

    public func load() async {
        guard supported, let client = store?.client else { return }
        asked += 1
        let mine = asked
        do {
            let new = try await client.listBoards()
            guard mine > staleUpTo else { return }
            staleUpTo = mine
            views = new
            loadFailure = nil
        } catch {
            if mine > staleUpTo { loadFailure = error.localizedDescription }
        }
    }

    /// The page was opened: what Core has at once, then what Jira has now.
    public func enter() async {
        await load()
        await refresh()
    }

    public func select(_ id: UInt64) async {
        selected = id
        await refresh()
    }

    public func refresh() async {
        guard let store, let id = current?.id, !refreshing else { return }
        refreshing = true
        defer { refreshing = false }
        // A failed read of Jira is told on the board itself; this is only a Core that did not answer.
        if await store.run({ try await store.client.refreshBoard(id) }) != nil { await load() }
    }

    /// true: the drop was taken and the ticket is sent.
    @discardableResult
    public func drop(_ dragged: [String], on target: BoardDropTarget) -> Bool {
        guard target == .send, let key = dragged.first, let board = current, !busy.contains(key),
              board.columns.contains(where: { tickets(in: $0).contains { $0.key == key } }) else { return false }
        // Noted before anything is awaited: a second drop finds it.
        busy.insert(key)
        Task { await deliver(key, board: board.id) { try await $0.sendTicket(board: board.id, key: key, repoPath: nil, baseBranch: nil) } }
        return true
    }

    /// From the menu of a ticket, and with a repository after `needs_you`.
    public func send(_ key: String, repoPath: String? = nil, baseBranch: String? = nil) async {
        guard let board = current?.id, !busy.contains(key) else { return }
        busy.insert(key)
        await deliver(key, board: board) { try await $0.sendTicket(board: board, key: key, repoPath: repoPath, baseBranch: baseBranch) }
    }

    public func retry(_ key: String) async {
        guard let board = current?.id, !busy.contains(key) else { return }
        busy.insert(key)
        await deliver(key, board: board) { try await $0.retryTicket(board: board, key: key) }
    }

    public func remove(_ key: String) async {
        guard let store, let board = current?.id, !busy.contains(key) else { return }
        busy.insert(key)
        defer { busy.remove(key) }
        if await store.run({ try await store.client.removeTicket(board: board, key: key) }) != nil { await load() }
    }

    private func deliver(_ key: String, board: UInt64, _ call: (CoreClient) async throws -> BoardSend) async {
        defer { busy.remove(key) }
        guard let store, let send = await store.run({ try await call(store.client) }) else { return }
        if let i = views.firstIndex(where: { $0.id == board }) {
            if let j = views[i].sends.firstIndex(where: { $0.key == send.key }) { views[i].sends[j] = send }
            else { views[i].sends.append(send) }
            // A list asked before this answer does not know the card.
            staleUpTo = asked
        }
        // An agent that was there already, unless the owner has gone elsewhere meanwhile.
        if send.state == .started, let agent = send.sessionId, store.route == .boards { store.open(agent: agent) }
        await load()
    }
}
