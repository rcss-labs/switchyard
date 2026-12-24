import Foundation
import SwitchyardKit

extension FakeCoreState {
    /// docs/api.md, "Copies". Freeing only starts the job: a test or a tour moves it on.
    func handleCopies(method: String, params: JSONValue) throws -> JSONValue {
        guard copiesEnabled else { throw RPCFailure(-32601, "unknown method \(method)") }
        func strings(_ key: String) -> [String] {
            guard case .array(let all)? = params[key] else { return [] }
            return all.compactMap(\.stringValue)
        }
        let answer: Copies = try lock.withLock {
            switch method {
            case "copies.free":
                if copies.job?.current != nil { throw RPCFailure(-32005, "copies are being freed already") }
                let ids = strings("ids")
                copyCalls.append("free " + ids.joined(separator: ","))
                copies.job = FreeJob(total: ids.count, current: ids.first)
            case "copies.stop":
                copyCalls.append("stop")
                copies.job?.stopping = true
                let asked = copyCalls.last { $0.hasPrefix("free ") }?.dropFirst(5).split(separator: ",").map(String.init) ?? []
                if copiesStopFinishes && asked.count > 1 {
                    let freed = copies.copies?.first { $0.id == asked[0] }?.bytes ?? 0
                    copies.copies?.removeAll { $0.id == asked[0] }
                    copies.job = FreeJob(total: asked.count, done: 2, freed: freed,
                                         results: [FreeResult(asked[0], removed: true), FreeResult(asked[1], removed: false, reason: "1 new file")], stopping: true)
                }
            case "copies.restore":
                let id = params["id"]?.stringValue ?? ""
                copyCalls.append("restore \(id)")
                if let restoreRefusal { throw RPCFailure(-32005, restoreRefusal) }
                guard copies.removed.contains(where: { $0.id == id }) else { throw RPCFailure(-32001, "no such removed copy") }
                copies.removed.removeAll { $0.id == id }
            case "copies.build_names":
                let project = params["project"]?.stringValue ?? ""
                copyCalls.append("build_names \(project) \(strings("names").joined(separator: ","))")
                copies.buildNames = (copies.buildNames ?? [:]).merging([project: strings("names")]) { $1 }
            case "copies.list":
                // For pictures: after "Measure again" the second copy holds a new file.
                if copiesStopFinishes, params["measure"]?.boolValue == true, let all = copies.copies, all.count > 1 {
                    copies.copies?[1].removable = false
                    copies.copies?[1].finishesAgent = false
                    copies.copies?[1].onlyHere = [CopyReason("untracked", count: 1, names: ["draft.md"])]
                }
            default: break
            }
            return copies
        }
        return try JSONValue(encoding: answer)
    }
}
