import Foundation
import SwitchyardKit

/// The Jira boards of the fake Core (docs/api.md, "Jira boards"), with invented tickets only.
public struct FakeBoards: Sendable {
    /// false: a Core without `jira_boards`.
    var offered = false
    var views: [BoardView] = []
    /// What the next `boards.send` answers; nil is a send that runs.
    var answer: BoardSend?
    /// false: a Core without `board_moves`.
    var moves = true
    /// Asked when a move names more than one status; empty is a move that is made.
    var choose: [BoardStatus] = []
    /// Why the next moves are refused.
    var refusal: String?
    var received: [ReceivedMove] = []

    /// One `boards.move` as it came. Slow ones: `FakeCoreServer.delays`.
    public struct ReceivedMove: Sendable, Equatable {
        public var board: UInt64, key: String, to: [String]
        public init(board: UInt64, key: String, to: [String]) { self.board = board; self.key = key; self.to = to }
    }

    private static func ticket(_ key: String, _ title: String, _ status: String,
                               assignee: String? = "Bo Example", assigneeId: String? = "account-bo") -> BoardTicket {
        BoardTicket(key: key, title: title, url: "https://example.com/browse/\(key)", status: status, typeLabel: "Task",
                    priority: "Medium", assignee: assignee, assigneeId: assigneeId)
    }

    mutating func move(_ move: ReceivedMove) throws -> TicketMoved {
        received.append(move)
        if let refusal { throw RPCFailure(CoreError.conflictCode, refusal) }
        if move.to.count > 1, !choose.isEmpty { return TicketMoved(moved: false, choose: choose) }
        guard let i = views.firstIndex(where: { $0.id == move.board }),
              let from = views[i].columns.firstIndex(where: { $0.tickets.contains { $0.key == move.key } }),
              let to = views[i].columns.firstIndex(where: { Set(move.to).isSubset(of: $0.statusIds) }) else {
            throw RPCFailure(CoreError.notFoundCode, "column of this board not found")
        }
        guard from != to else { return TicketMoved(moved: true) }
        var ticket = views[i].columns[from].tickets.first { $0.key == move.key }!
        ticket.status = views[i].columns[to].name
        views[i].columns[from].tickets.removeAll { $0.key == move.key }
        views[i].columns[to].tickets.append(ticket)
        return TicketMoved(moved: true)
    }

    static var sample: [BoardView] {
        [BoardView(id: 1, name: "Platform board", kind: "scrum", sprint: "Sprint 41", columns: [
            BoardColumn(name: "To Do", statusIds: ["1"], tickets: [ticket("FIX-1", "Fix login", "To Do"), ticket("FIX-2", "Rotate keys", "To Do", assignee: "al Example", assigneeId: "account-al")]),
            BoardColumn(name: "In Progress", statusIds: ["3"], tickets: [ticket("FIX-3", "Add an alarm", "In Progress", assignee: nil, assigneeId: nil)]),
        ], readAt: Date(), me: "account-al"),
         BoardView(id: 2, name: "Support board", kind: "kanban", columns: [
            BoardColumn(name: "Open", statusIds: ["1"], tickets: [ticket("FIX-4", "Answer the report", "Open")]),
        ], readAt: Date(), me: "account-al")]
    }
}

extension FakeCoreState {
    /// Turns the boards on, with two boards chosen.
    public func offerBoards(moves: Bool = true) {
        lock.withLock {
            boards.offered = true
            boards.moves = moves
            boards.views = FakeBoards.sample
            settings.jiraBoards = FakeBoards.sample.map { JiraBoardChoice(id: $0.id, name: $0.name) }
        }
    }

    public var boardViews: [BoardView] { lock.withLock { boards.views } }
    public func setBoardViews(_ views: [BoardView]) { lock.withLock { boards.views = views } }
    public func setBoardChoices(_ choices: [JiraBoardChoice]) { lock.withLock { settings.jiraBoards = choices } }
    public func answerBoardSend(with send: BoardSend) { lock.withLock { boards.answer = send } }

    public func answerBoardMoves(choose: [BoardStatus] = [], refusal: String? = nil) {
        lock.withLock { boards.choose = choose; boards.refusal = refusal }
    }
    public var receivedBoardMoves: [FakeBoards.ReceivedMove] { lock.withLock { boards.received } }

    public func putBoardSend(_ send: BoardSend, board: UInt64) {
        lock.withLock {
            guard let i = boards.views.firstIndex(where: { $0.id == board }) else { return }
            boards.views[i].sends.removeAll { $0.key == send.key }
            boards.views[i].sends.append(send)
        }
        emit?(.boardsChanged(id: board))
    }

    func handleBoards(method: String, params: JSONValue) throws -> JSONValue {
        guard lock.withLock({ boards.offered }) else { throw RPCFailure(-32601, "method not found: \(method)") }
        func number(_ name: String) -> UInt64 { if case .number(let n)? = params[name] { UInt64(n) } else { 0 } }
        func view(_ id: UInt64) throws -> BoardView {
            guard let view = lock.withLock({ boards.views.first { $0.id == id } }) else { throw RPCFailure(CoreError.notFoundCode, "no such board") }
            return view
        }
        let key = params["key"]?.stringValue ?? ""
        switch method {
        case "boards.available":
            let query = params["query"]?.stringValue?.lowercased() ?? ""
            let found = lock.withLock { boards.views }.filter { query.isEmpty || $0.name.lowercased().contains(query) }
            return try JSONValue(encoding: BoardsAvailable(boards: found.map { BoardInfo(id: $0.id, name: $0.name, kind: $0.kind, project: "FIX") }, more: false))
        case "boards.list": return try JSONValue(encoding: lock.withLock { boards.views })
        case "boards.refresh": return try JSONValue(encoding: try view(number("id")))
        case "boards.statuses":
            return try JSONValue(encoding: [BoardStatus(id: "1", name: "To Do"), BoardStatus(id: "3", name: "In Progress")])
        case "boards.send", "boards.retry":
            let send = lock.withLock { boards.answer } ?? BoardSend(key: key, title: "Ticket \(key)", step: .move, state: .running)
            // A started one that was there already is answered, not kept.
            if send.state != .started { putBoardSend(send, board: number("board_id")) }
            return try JSONValue(encoding: send)
        case "boards.move":
            guard lock.withLock({ boards.moves }) else { throw RPCFailure(-32601, "method not found: \(method)") }
            var to: [String] = []
            if case .array(let ids)? = params["to"] { to = ids.compactMap(\.stringValue) }
            let board = number("board_id")
            let answer = try lock.withLock { try boards.move(FakeBoards.ReceivedMove(board: board, key: key, to: to)) }
            if answer.moved { emit?(.boardsChanged(id: board)) }
            return try JSONValue(encoding: answer)
        case "boards.remove":
            let board = number("board_id")
            lock.withLock {
                if let i = boards.views.firstIndex(where: { $0.id == board }) { boards.views[i].sends.removeAll { $0.key == key } }
            }
            emit?(.boardsChanged(id: board))
            return [:]
        default: throw RPCFailure(-32601, "method not found: \(method)")
        }
    }
}
