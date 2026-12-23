import Foundation
import SwitchyardKit

/// docs/api.md, "Circles, collisions and limits".
extension FakeCoreState {
    public func setCircles(_ circles: Circles?, on id: String) { _ = try? mutate(id) { $0.circles = circles } }

    func handleWatch(method: String, params: JSONValue) throws -> JSONValue {
        func str(_ key: String) throws -> String {
            guard let v = params[key]?.stringValue else { throw RPCFailure(-32602, "missing \(key)") }
            return v
        }
        let unknown = RPCFailure(-32601, "unknown method \(method)")
        switch method {
        case "sessions.tell":
            guard circlesEnabled else { throw unknown }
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
        default:
            throw unknown
        }
    }
}
