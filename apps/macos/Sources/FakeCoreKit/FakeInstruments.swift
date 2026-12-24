import Foundation
import SwitchyardKit

/// docs/api.md, "Instruments on agents". The answers are kept as JSON, as in crates/core/tests/fixtures.
public struct FakeInstruments: Sendable {
    /// Capabilities this Core has.
    public var offered: Set<String> = []
    public var branches: JSONValue = FakeInstruments.json(#"{"repos":[]}"#)
    public var running: JSONValue = FakeInstruments.json(#"{"rows":[]}"#)
    /// By session.
    public var files: [String: JSONValue] = [:]
    public var toolbox: [String: JSONValue] = [:]
    public var account: [String: JSONValue] = [:]
    public var bundles: [String: [JSONValue]] = [:]
    public var preview: JSONValue = FakeInstruments.json(#"{"read_at":"2026-12-24T09:14:00Z","computer":"this computer"}"#)
    /// Every call, "method params".
    public var calls: [String] = []
    /// What `running.stop` answers instead of stopping.
    public var stopRefusal: (code: Int, message: String)?

    public static func json(_ text: String) -> JSONValue { try! CoreJSON.decoder.decode(JSONValue.self, from: Data(text.utf8)) }

    public static let all: Set<String> = [Capabilities.branches, Capabilities.filesSeen, Capabilities.toolbox, Capabilities.running,
                                          Capabilities.bundles, Capabilities.account]
}

extension FakeCoreState {
    static let instrumentMethods: Set<String> = [
        "branches.list", "branches.fetch", "sessions.files", "sessions.toolbox", "agents.refresh_path", "running.list", "running.stop",
        "bundles.list", "bundles.add", "bundles.from_ticket", "bundles.cancel", "bundles.remove", "bundles.told", "sessions.account", "accounts.preview",
    ]

    public func editInstruments(_ change: (inout FakeInstruments) -> Void) { lock.withLock { change(&instruments) } }
    public var instrumentCalls: [String] { lock.withLock { instruments.calls } }

    func handleInstrument(method: String, params: JSONValue) throws -> JSONValue {
        let capability = switch method.split(separator: ".").first {
        case "branches": Capabilities.branches
        case "running": Capabilities.running
        case "bundles": Capabilities.bundles
        case "accounts": Capabilities.account
        case "agents": Capabilities.toolbox
        default: method == "sessions.files" ? Capabilities.filesSeen : method == "sessions.toolbox" ? Capabilities.toolbox : Capabilities.account
        }
        func text(_ key: String) -> String { params[key]?.stringValue ?? "" }
        let shown = ["repo", "host", "id", "session_id", "against", "query", "refresh", "ask_aws", "force", "path", "item_id", "attachment_id"].compactMap { key -> String? in
            guard let value = params[key] else { return nil }
            return "\(key)=\(value.stringValue ?? value.boolValue.map(String.init) ?? "?")"
        }.joined(separator: " ")
        return try lock.withLock {
            guard instruments.offered.contains(capability) else { throw RPCFailure(-32601, "unknown method \(method)") }
            instruments.calls.append("\(method) \(shown)".trimmingCharacters(in: .whitespaces))
            let missing = RPCFailure(CoreError.notFoundCode, "not found")
            let session = text("session_id")
            switch method {
            case "branches.list", "branches.fetch": return instruments.branches
            case "sessions.files": guard let v = instruments.files[text("id")] else { throw missing }; return v
            case "sessions.toolbox": guard let v = instruments.toolbox[text("id")] else { throw missing }; return v
            case "agents.refresh_path": return .object([:])
            case "sessions.account": guard let v = instruments.account[text("id")] else { throw missing }; return v
            case "accounts.preview":
                var answer = instruments.preview
                if params["ask_aws"]?.boolValue == true, case .object(var o) = answer, case .object(var aws)? = o["aws"] {
                    aws["state"] = "known"; aws["account"] = "123456789012"; aws["principal"] = "ops-readonly"; o["aws"] = .object(aws); answer = .object(o)
                }
                return answer
            case "running.list": return instruments.running
            case "running.stop":
                if let refusal = instruments.stopRefusal { throw RPCFailure(refusal.code, refusal.message) }
                guard case .object(var o) = instruments.running, case .array(var rows)? = o["rows"],
                      let i = rows.firstIndex(where: { $0["id"]?.stringValue == text("id") }) else { throw RPCFailure(-32001, "It already ended.") }
                rows.remove(at: i)
                o["rows"] = .array(rows)
                instruments.running = .object(o)
                return instruments.running
            case "bundles.list": return .array(instruments.bundles[session] ?? [])
            case "bundles.add", "bundles.from_ticket":
                let path = method == "bundles.add" ? text("path") : "support-bundle.zip"
                let name = (path as NSString).lastPathComponent.components(separatedBy: ".").first ?? "bundle"
                let made: JSONValue = .object(["id": .string("b\((instruments.bundles[session]?.count ?? 0) + 1)"), "name": .string(name),
                                               "path": .string(".switchyard/bundles/\(name)"), "state": "unpacking", "files": 0, "bytes": 0])
                instruments.bundles[session, default: []].append(made)
                return made
            case "bundles.cancel", "bundles.remove":
                instruments.bundles[session]?.removeAll { $0["id"]?.stringValue == text("id") }
                return .array(instruments.bundles[session] ?? [])
            case "bundles.told":
                guard let bundle = instruments.bundles[session]?.first(where: { $0["id"]?.stringValue == text("id") }) else { throw missing }
                let said = "A log bundle is in \(bundle["path"]?.stringValue ?? "?"), with SUMMARY.md."
                return .object(["type": .array([.object(["paste": .string(said)])])])
            default: throw RPCFailure(-32601, "unknown method \(method)")
            }
        }
    }

    /// Moves a bundle on, as Core would, and tells the clients.
    public func setBundle(_ session: String, _ bundle: JSONValue) {
        lock.withLock {
            var all = instruments.bundles[session] ?? []
            if let i = all.firstIndex(where: { $0["id"]?.stringValue == bundle["id"]?.stringValue }) { all[i] = bundle } else { all.append(bundle) }
            instruments.bundles[session] = all
        }
    }
}
