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
    /// The account of the assignee: two people can have one name.
    public var assigneeId: String?
    public var sessionId: String?
    public var id: String { key }
    enum CodingKeys: String, CodingKey {
        case key, title, url, status, typeLabel = "type_label", priority, assignee, assigneeId = "assignee_id", sessionId = "session_id"
    }
    public init(key: String, title: String, url: String, status: String, typeLabel: String, priority: String? = nil,
                assignee: String? = nil, assigneeId: String? = nil, sessionId: String? = nil) {
        self.key = key; self.title = title; self.url = url; self.status = status; self.typeLabel = typeLabel
        self.priority = priority; self.assignee = assignee; self.assigneeId = assigneeId; self.sessionId = sessionId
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
    /// The account of the login, as in `assigneeId`.
    public var me: String?
    public var columns: [BoardColumn]
    public var sends: [BoardSend]
    public var readAt: Date?
    public var problem: String?
    public var more: Bool
    enum CodingKeys: String, CodingKey { case id, name, kind, sprint, me, columns, sends, readAt = "read_at", problem, more }
    public init(id: UInt64, name: String, kind: String, sprint: String? = nil, columns: [BoardColumn] = [], sends: [BoardSend] = [],
                readAt: Date? = nil, problem: String? = nil, more: Bool = false, me: String? = nil) {
        self.id = id; self.name = name; self.kind = kind; self.sprint = sprint; self.columns = columns
        self.sends = sends; self.readAt = readAt; self.problem = problem; self.more = more; self.me = me
    }
}

/// What the page shows in place of a board.
public enum BoardsEmpty: Equatable, Sendable { case noneChosen, reading, failed(String) }

extension BoardView {
    /// Puts the ticket on top of the column it goes to, where it is seen. One that is there already keeps its place.
    mutating func place(_ move: BoardMove) {
        guard let to = columns.firstIndex(where: { !Set($0.statusIds).isDisjoint(with: move.to) }),
              let from = columns.firstIndex(where: { $0.tickets.contains { $0.key == move.key } }), from != to,
              let ticket = columns[from].tickets.first(where: { $0.key == move.key }) else { return }
        columns[from].tickets.removeAll { $0.key == move.key }
        columns[to].tickets.insert(ticket, at: 0)
    }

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

/// Where something is dropped: "Send to Agent", or a column of the board with its `statusIds`.
public enum BoardDropTarget: Sendable, Equatable { case send, column([String]) }

/// The answer of `boards.move`. Not moved: the owner chooses one of `choose`.
public struct TicketMoved: Codable, Sendable, Equatable {
    public var moved: Bool
    public var choose: [BoardStatus]
    public init(moved: Bool, choose: [BoardStatus] = []) { self.moved = moved; self.choose = choose }
}

/// A ticket on its way to the column that has these statuses.
struct BoardMove: Equatable, Sendable {
    var board: UInt64
    var key: String
    var to: [String]
}

/// Several statuses of the column would do: "Move FIX-1 to:".
public struct BoardMoveQuestion: Equatable, Sendable, Identifiable {
    let move: BoardMove
    public let choose: [BoardStatus]
    public var id: String { move.key }
    public var title: String { "Move \(move.key) to:" }
}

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
    /// Core may take 25 s for it.
    public func moveTicket(board: UInt64, key: String, to: [String]) async throws -> TicketMoved {
        do {
            return try await call("boards.move", params: ["board_id": .number(Double(board)), "key": .string(key), "to": .array(to.map(JSONValue.string))],
                                  timeout: .seconds(30))
        } catch CoreError.rpc(let code, let message) where code == CoreError.conflictCode {
            // Nothing was "already decided": the sentence of Core says it all.
            throw CoreError.rpc(code: CoreError.refusedCode, message: message)
        }
    }
}

/// Whose tickets the columns of a board show.
public enum BoardAssignee: Hashable, Sendable {
    case everyone, me, unassigned
    /// `id` is nil for a ticket that names a person without an account.
    case person(id: String?, name: String)
}

extension BoardAssignee {
    /// Two people can have one name, so the account tells them apart; the name only where there is none.
    fileprivate func isSamePerson(id: String?, name: String) -> Bool {
        guard case .person(let mine, let myName) = self, mine == id else { return false }
        return mine != nil || myName == name
    }
}

extension BoardTicket {
    /// Nil when nobody is assigned.
    fileprivate var person: (id: String?, name: String)? {
        (assignee ?? assigneeId).map { (assigneeId, $0) }
    }
}

/// One line of the "Assignee" choice. `title` is text from outside, already cut to a length a menu can hold.
public struct BoardAssigneeOption: Hashable, Sendable {
    public var choice: BoardAssignee
    public var title: String

    private static let longestName = 40

    fileprivate init(_ choice: BoardAssignee) {
        self.choice = choice
        switch choice {
        case .everyone: title = "Everyone"
        case .me: title = "Assigned to me"
        case .unassigned: title = "Unassigned"
        case .person(_, let name):
            title = name.count > Self.longestName ? name.prefix(Self.longestName - 1) + "…" : name
        }
    }
}

/// A `BoardAssignee` as it is kept. `kind` is text, so a state saved by a newer version still loads.
public struct SavedBoardAssignee: Codable, Equatable, Sendable {
    public var kind: String
    public var accountId: String?
    public var name: String?

    init(_ choice: BoardAssignee) {
        switch choice {
        case .everyone: kind = "everyone"
        case .me: kind = "me"
        case .unassigned: kind = "unassigned"
        case .person(let id, let name): kind = "person"; accountId = id; self.name = name
        }
    }

    var choice: BoardAssignee {
        switch kind {
        case "me": return .me
        case "unassigned": return .unassigned
        case "person": return name.map { .person(id: accountId, name: $0) } ?? .everyone
        default: return .everyone
        }
    }
}

/// The page "Jira boards".
@MainActor @Observable
public final class BoardsModel {
    /// Core has the capability `jira_boards`.
    public internal(set) var supported = false
    /// Core has the capability `board_moves`.
    public internal(set) var movesSupported = false
    public private(set) var views: [BoardView] = []
    /// The board the owner switched to; nil is the first.
    private var selected: UInt64?
    /// Why the last `boards.list` was not answered.
    public private(set) var loadFailure: String?
    public private(set) var refreshing = false
    /// Tickets with a call on its way: nothing second is sent for them.
    public private(set) var busy: Set<String> = []
    private var moves: [BoardMove] = []
    private var questions: [BoardMoveQuestion] = []
    /// What the owner has to choose now; the next one follows.
    public var question: BoardMoveQuestion? { questions.first }
    @ObservationIgnored private var dragged: (board: UInt64, key: String)?
    @ObservationIgnored weak var store: AppStore?
    /// An answer to an older question does not replace a newer one.
    @ObservationIgnored private var asked = 0
    @ObservationIgnored private var staleUpTo = 0
    @ObservationIgnored private var meanings: [UInt64: String] = [:]
    /// The assignee choice of each board, by board id; no entry is "Everyone".
    private(set) var savedAssignees: [String: SavedBoardAssignee] = [:]
    @ObservationIgnored var changed: () -> Void = {}

    init() {}

    /// The sidebar has the page: Core knows boards and one is chosen.
    public var shown: Bool { supported && store?.settings.jiraBoards?.isEmpty == false }

    /// The board as it is shown: a ticket that is being moved stands in its new column, whatever Core lists meanwhile.
    public var current: BoardView? {
        guard var board = views.first(where: { $0.id == selected }) ?? views.first else { return nil }
        for move in moves where move.board == board.id { board.place(move) }
        return board
    }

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

    /// What the columns are filtered by. "Assigned to me" waits, still stored, while Core does not say who "me" is.
    private var filter: BoardAssignee {
        guard let board = current, let choice = savedAssignees[String(board.id)]?.choice else { return .everyone }
        return choice == .me && board.me == nil ? .everyone : choice
    }

    /// Everyone with a ticket in a column of this board, by name.
    private var people: [BoardAssignee] {
        var people: [BoardAssignee] = []
        for person in (current?.columns ?? []).flatMap(\.tickets).compactMap(\.person)
        where !people.contains(where: { $0.isSamePerson(id: person.id, name: person.name) }) {
            people.append(.person(id: person.id, name: person.name))
        }
        // A chosen person without a ticket now stays in the list, so the choice can be seen.
        if case .person(let id, let name) = filter, !people.contains(where: { $0.isSamePerson(id: id, name: name) }) {
            people.append(filter)
        }
        return people.sorted {
            guard case .person(let firstId, let first) = $0, case .person(let secondId, let second) = $1 else { return false }
            let order = first.localizedCaseInsensitiveCompare(second)
            return order == .orderedSame ? (firstId ?? "") < (secondId ?? "") : order == .orderedAscending
        }
    }

    public var assigneeOptions: [BoardAssigneeOption] {
        let fixed: [BoardAssignee] = current?.me == nil ? [.everyone, .unassigned] : [.everyone, .me, .unassigned]
        return (fixed + people).map(BoardAssigneeOption.init)
    }

    /// The choice as one of `assigneeOptions`: a renamed person is found by the account.
    public var assignee: BoardAssignee {
        let filter = filter
        guard case .person(let id, let name) = filter else { return filter }
        return people.first { $0.isSamePerson(id: id, name: name) } ?? filter
    }

    public var assigneeTitle: String { BoardAssigneeOption(assignee).title }

    public func chooseAssignee(_ choice: BoardAssignee) {
        guard let board = current?.id else { return }
        savedAssignees[String(board)] = choice == .everyone ? nil : SavedBoardAssignee(choice)
        changed()
    }

    func restore(assignees: [String: SavedBoardAssignee]) { savedAssignees = assignees }

    /// "Showing X of Y tickets" while a choice is on.
    public var shownNote: String? {
        guard filter != .everyone, let columns = current?.columns else { return nil }
        let shown = columns.reduce(0) { $0 + tickets(in: $1).count }
        let all = columns.reduce(0) { $0 + unsent(in: $1).count }
        return "Showing \(shown) of \(all) tickets"
    }

    /// The tickets of a column that are not on their way, whoever they are assigned to.
    private func unsent(in column: BoardColumn) -> [BoardTicket] {
        let onTheWay = Set(sends.map(\.key))
        return column.tickets.filter { !onTheWay.contains($0.key) }
    }

    public func tickets(in column: BoardColumn) -> [BoardTicket] {
        let tickets = unsent(in: column)
        switch filter {
        case .everyone: return tickets
        case .me: return tickets.filter { $0.assigneeId == current?.me }
        case .unassigned: return tickets.filter { $0.person == nil }
        case .person(let id, let name):
            let chosen = BoardAssignee.person(id: id, name: name)
            return tickets.filter { ticket in ticket.person.map { chosen.isSamePerson(id: $0.id, name: $0.name) } == true }
        }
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

    /// A drag of a ticket began. Its text alone does not say that it is a ticket, nor of which board.
    public func startDrag(_ key: String) { dragged = current.map { ($0.id, key) } }

    /// The dragged ticket can be dropped there.
    public func takes(_ target: BoardDropTarget) -> Bool {
        guard let dragged, dragged.board == current?.id else { return false }
        switch target {
        case .send: return !busy.contains(dragged.key) && column(of: dragged.key) != nil
        case .column(let statusIds): return canMove(dragged.key, to: statusIds)
        }
    }

    /// true: the drop was taken and the ticket is sent, or moved.
    @discardableResult
    public func drop(_ texts: [String], on target: BoardDropTarget) -> Bool {
        guard let key = texts.first else { return false }
        if case .column(let statusIds) = target {
            guard let dragged, dragged == (current?.id, key) else { return false }
            return move(key, to: statusIds)
        }
        guard let board = current, !busy.contains(key), column(of: key) != nil else { return false }
        // Noted before anything is awaited: a second drop finds it.
        busy.insert(key)
        Task { await deliver(key, board: board.id) { try await $0.sendTicket(board: board.id, key: key, repoPath: nil, baseBranch: nil) } }
        return true
    }

    /// The column that a ticket which is not on its way to an agent stands in.
    private func column(of key: String) -> BoardColumn? {
        current?.columns.first { unsent(in: $0).contains { $0.key == key } }
    }

    private func canMove(_ key: String, to statusIds: [String]) -> Bool {
        guard !busy.contains(key), let from = column(of: key) else { return false }
        return moveTargets(from: from).contains { $0.statusIds == statusIds }
    }

    /// "Move to" of the tickets of a column. Empty when Core cannot move them.
    public func moveTargets(from column: BoardColumn) -> [BoardColumn] {
        guard movesSupported else { return [] }
        return (current?.columns ?? []).filter { !$0.statusIds.isEmpty && $0.statusIds != column.statusIds }
    }

    /// The ticket is shown in the column it goes to, and Jira has not said yes yet.
    public func isMoving(_ key: String) -> Bool { moves.contains { $0.key == key && $0.board == current?.id } }

    /// Moves a ticket to the column with these statuses. false: it cannot go there.
    @discardableResult
    public func move(_ key: String, to statusIds: [String]) -> Bool {
        guard let board = current?.id, canMove(key, to: statusIds) else { return false }
        let move = BoardMove(board: board, key: key, to: statusIds)
        busy.insert(key)
        moves.append(move)
        Task { await deliver(move, to: statusIds) }
        return true
    }

    /// The status the owner chose; nil is "Cancel".
    public func answer(_ question: BoardMoveQuestion, with status: BoardStatus?) {
        guard let i = questions.firstIndex(of: question) else { return }
        questions.remove(at: i)
        guard let status else { return end(question.move) }
        Task { await deliver(question.move, to: [status.id]) }
    }

    private func deliver(_ move: BoardMove, to statusIds: [String]) async {
        guard let store, let answer = await store.run({ try await store.client.moveTicket(board: move.board, key: move.key, to: statusIds) }) else {
            return end(move)
        }
        guard answer.moved else {
            if answer.choose.isEmpty { end(move) } else { questions.append(BoardMoveQuestion(move: move, choose: answer.choose)) }
            return
        }
        if let i = views.firstIndex(where: { $0.id == move.board }) {
            views[i].place(move)
            // A list asked before this answer can have the ticket in its old column.
            staleUpTo = asked
        }
        end(move)
        await load()
    }

    private func end(_ move: BoardMove) {
        moves.removeAll { $0 == move }
        busy.remove(move.key)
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
