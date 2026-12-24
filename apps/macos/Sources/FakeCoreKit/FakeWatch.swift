import Foundation
import SwitchyardKit

/// docs/api.md, "Circles, collisions and limits".
extension FakeCoreState {
    public func setCircles(_ circles: Circles?, on id: String) { _ = try? mutate(id) { $0.circles = circles } }

    public func setLimitStop(_ stop: LimitStop?, on id: String) {
        _ = try? mutate(id) { $0.limitStop = stop }
    }

    func handleWatch(method: String, params: JSONValue) throws -> JSONValue {
        func str(_ key: String) throws -> String {
            guard let v = params[key]?.stringValue else { throw RPCFailure(-32602, "missing \(key)") }
            return v
        }
        let unknown = RPCFailure(-32601, "unknown method \(method)")
        switch method {
        case "sessions.tell":
            guard circlesEnabled || collisionsEnabled else { throw unknown }
            let text = try str("text")
            return .object(["type": .array([.object(["paste": .string(text)]), .object(["key": .string("enter")])])])
        case "sessions.circles":
            guard circlesEnabled else { throw unknown }
            let id = try str("id")
            return .object(["tries": try JSONValue(encoding: lock.withLock { circleTries[id] ?? [] })])
        case "sessions.circles_quiet":
            guard circlesEnabled else { throw unknown }
            let quiet = params["quiet"] == .bool(true)
            return try JSONValue(encoding: try mutate(try str("id")) { $0.circlesQuiet = quiet })
        case "collisions.list", "collisions.notes", "collisions.diff", "collisions.quiet":
            guard collisionsEnabled else { throw unknown }
            if method == "collisions.list" { return try JSONValue(encoding: lock.withLock { collisionCards }) }
            if method == "collisions.notes" { return try JSONValue(encoding: lock.withLock { collisionNotes }) }
            let id = try str("id")
            guard lock.withLock({ collisionCards.contains { $0.id == id } }) else { throw RPCFailure(CoreError.notFoundCode, "no such card") }
            if method == "collisions.diff" { return try JSONValue(encoding: lock.withLock { collisionDiffs[id] ?? CollisionDiff(path: "", sides: []) }) }
            let scope = try str("scope")
            let cards = lock.withLock { () -> [Collision] in
                for i in collisionCards.indices where collisionCards[i].id == id { collisionCards[i].quiet = scope != "undo" }
                return collisionCards
            }
            return try JSONValue(encoding: cards)
        case "limits.get":
            guard limitsEnabled else { throw unknown }
            return try JSONValue(encoding: lock.withLock { limits })
        case "terminals.typed":
            guard limitsEnabled, let id = params["type_id"]?.stringValue else { throw unknown }
            let typed = params["typed"]?.boolValue == true
            lock.withLock { typedAnswers.append("\(id) \(typed ? "typed" : params["reason"]?.stringValue ?? "?")") }
            return .object([:])
        default:
            throw unknown
        }
    }
}
