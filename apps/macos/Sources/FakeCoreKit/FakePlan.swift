import Foundation
import SwitchyardKit

/// docs/api.md, "Plan".
extension FakeCoreState {
    /// A fixture of the contract (crates/core/tests/fixtures), by its file name.
    public static func planFixture(_ name: String) -> Plan {
        var root = URL(fileURLWithPath: #filePath)
        // .../apps/macos/Sources/FakeCoreKit/FakePlan.swift
        for _ in 0..<5 { root.deleteLastPathComponent() }
        let file = root.appendingPathComponent("crates/core/tests/fixtures/\(name)")
        // swiftlint:disable:next force_try
        return try! CoreJSON.decoder.decode(Plan.self, from: Data(contentsOf: file))
    }

    func handlePlan(method: String, params: JSONValue) throws -> JSONValue {
        guard planEnabled else { throw RPCFailure(-32601, "unknown method \(method)") }
        switch method {
        case "plan.get":
            lock.withLock { planLooks.append(params["look"]?.boolValue ?? true) }
        case "plan.seen":
            lock.withLock { planSeenCount += 1; plan.seenAt = Date(); plan.changes = [] }
        case "plan.edit":
            lock.withLock {
                planEdits.append(params)
                if params["op"]?.stringValue == "add_group", let title = params["title"]?.stringValue {
                    plan.groups.append(PlanGroup("o:\(planEdits.count)", title, source: .owner))
                }
            }
        case "plan.ask":
            return .object(["type": .array([.object(["paste": "State your plan."]), .object(["key": "enter"])])])
        default: break
        }
        return try JSONValue(encoding: lock.withLock { plan })
    }
}
