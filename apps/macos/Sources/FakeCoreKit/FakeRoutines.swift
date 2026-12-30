import Foundation
import SwitchyardKit

/// docs/api.md, "Routines", with invented routines. It stands in for Core: nothing runs by itself.
public final class FakeRoutines: @unchecked Sendable {
    private let lock = NSLock()
    private var isOffered = false
    private var list: [Routine] = []
    private var runs: [String: [RoutineRun]] = [:]
    private var calls: [(method: String, params: JSONValue)] = []
    private var made = 0
    private var broken: String?
    private var file: String?
    private var older = false

    public init() {}

    /// `routines.list` fails with these words; nil: it works again.
    public func fail(_ words: String?) { lock.withLock { broken = words } }
    /// What `routines.problem` says.
    public func say(problem: String?) { lock.withLock { file = problem } }
    /// A Core from before `routines.problem`.
    public func forgetProblemMethod() { lock.withLock { older = true } }

    var offered: Bool { lock.withLock { isOffered } }
    public func called(_ method: String) -> [JSONValue] { lock.withLock { calls.filter { $0.method == method }.map(\.params) } }
    public func change(_ id: String, _ change: (inout Routine) -> Void) {
        lock.withLock { if let i = list.firstIndex(where: { $0.id == id }) { change(&list[i]) } }
    }

    func offer(_ routines: [Routine], runs: [String: [RoutineRun]]) {
        lock.withLock { isOffered = true; list = routines; self.runs = runs }
    }

    func handle(_ method: String, _ params: JSONValue) throws -> JSONValue {
        lock.lock(); defer { lock.unlock() }
        guard isOffered else { throw RPCFailure(-32601, "unknown method \(method)") }
        let id = params["id"]?.stringValue ?? ""
        if method == "routines.list" {
            if let broken { throw RPCFailure(-32603, broken) }
            return try JSONValue(encoding: list)
        }
        if method == "routines.problem" && !older { return file.map { ["problem": .string($0)] } ?? [:] }
        if method == "routines.runs" { return try JSONValue(encoding: runs[id] ?? []) }
        calls.append((method, params))
        func index() throws -> Int {
            guard let i = list.firstIndex(where: { $0.id == id }) else { throw RPCFailure(CoreError.notFoundCode, "no such routine") }
            return i
        }
        /// The proposal the caller was shown, or a refusal.
        func proposal(_ i: Int) throws -> RoutineProposal {
            guard let proposal = list[i].proposal, proposal.at == params["at"]?.stringValue else {
                throw RPCFailure(CoreError.conflictCode, "The proposal changed. Look at it again.")
            }
            return proposal
        }
        switch method {
        case "routines.save":
            let input = try CoreJSON.decoder.decode(RoutineInput.self, from: CoreJSON.encoder.encode(params["routine"] ?? .null))
            if let old = input.id {
                guard let i = list.firstIndex(where: { $0.id == old }) else { throw RPCFailure(CoreError.notFoundCode, "no such routine") }
                list[i] = Routine(input, id: old, enabled: list[i].enabled, lastRun: list[i].lastRun, proposal: list[i].proposal)
                return try JSONValue(encoding: list[i])
            }
            made += 1
            list.append(Routine(input, id: "rt-new\(made)", nextRun: Date().addingTimeInterval(3600)))
            return try JSONValue(encoding: list[list.count - 1])
        case "routines.delete":
            list.remove(at: try index())
            return [:]
        case "routines.enable":
            let i = try index()
            list[i].enabled = params["on"] == .bool(true)
            list[i].nextRun = list[i].enabled ? Date().addingTimeInterval(3600) : nil
            return try JSONValue(encoding: list[i])
        case "routines.run_now":
            let i = try index()
            if ["starting", "running", "waiting"].contains(list[i].lastRun?.state ?? "") {
                throw RPCFailure(CoreError.conflictCode, "A run is active.")
            }
            made += 1
            let run = RoutineRun(id: "run\(made)", routineId: id, at: Date(), byHand: true, state: "starting")
            runs[id, default: []].insert(run, at: 0)
            list[i].lastRun = run
            return try JSONValue(encoding: list[i])
        case "routines.approve":
            let i = try index()
            let yes = try proposal(i)
            list[i] = Routine(yes.routine, id: id, nextRun: Date().addingTimeInterval(3600), lastRun: list[i].lastRun)
            return try JSONValue(encoding: list[i])
        case "routines.reject":
            let i = try index()
            _ = try proposal(i)
            if list[i].approved { list[i].proposal = nil; return try JSONValue(encoding: list[i]) }
            list.remove(at: i)
            return [:]
        default: throw RPCFailure(-32601, "unknown method \(method)")
        }
    }
}

extension FakeCoreState {
    /// Saved connections and a few routines: one that runs, one with a proposed change, one only proposed, and one
    /// whose last run needs the owner.
    public func enableRoutines(now: Date = Date()) {
        let key = ServerKeyPrint(keyType: "ssh-ed25519", fingerprint: "SHA256:Bta5dGXHsid8pl8wqy/jg5nNDGLrGsAQqbt5u+yc1w0", at: now)
        let accepted = ServerHostKey(state: "accepted", accepted: key)
        servers.lock.withLock {
            servers.savedOffered = true
            servers.lists[ServersModel.savedOwner] = [
                AgentServer(id: "sc-db1", name: "db1", proto: "ssh", address: "db1.example", user: "deploy", auth: "password",
                            hasSecret: true, hostKey: accepted, state: "ready", workedAt: now.addingTimeInterval(-3600)),
                AgentServer(id: "sc-orders", name: "orders", proto: "postgres", address: "orders.internal", user: "agent_ro", auth: "password",
                            hasSecret: true, hostKey: accepted, state: "ready", database: "shop",
                            tls: ServerTls(mode: "pinned"), through: "sc-db1", limits: ServerLimits()),
            ]
        }
        let daily = RoutineSchedule(kind: "weekly", days: RoutineWords.week, times: ["07:00"])
        let own = RoutineWorkspace(kind: "own")
        let nightly = RoutineInput(name: "Nightly check", prompt: "Look for errors in the logs of db1.", schedule: daily, agent: "claude",
                                   workspace: own, connections: ["sc-db1"])
        let disk = RoutineInput(name: "Disk space", prompt: "Say which disks are nearly full.", schedule: daily, agent: "claude", workspace: own)
        var fuller = disk
        fuller.id = "rt-disk"; fuller.prompt = "Say which disks are nearly full.\nThen list the largest folders."
        fuller.connections = ["sc-db1"]
        let report = RoutineInput(name: "Weekly report", prompt: "Count last week's orders.",
                                  schedule: RoutineSchedule(kind: "weekly", days: ["mon"], times: ["09:00"]), agent: "codex",
                                  workspace: RoutineWorkspace(kind: "folder", path: "~/work/reports"), connections: ["sc-db1", "sc-orders"])
        let failed = RoutineRun(id: "run-b", routineId: "rt-disk", at: now.addingTimeInterval(-86_400), state: "needs_you",
                                reason: "db1 holds back a refused login.")
        let done = RoutineRun(id: "run-a", routineId: "rt-nightly", at: now.addingTimeInterval(-40_000), state: "finished",
                              sessionId: "s1", said: "No errors since yesterday.")
        routines.offer([
            Routine(nightly, id: "rt-nightly", nextRun: now.addingTimeInterval(40_000), lastRun: done),
            Routine(disk, id: "rt-disk", nextRun: now.addingTimeInterval(40_000), lastRun: failed,
                    proposal: RoutineProposal(by: "Tidy the disks", at: "2026-12-30T10:00:00.123456789Z", routine: fuller)),
            Routine(report, id: "rt-report", enabled: false, approved: false,
                    proposal: RoutineProposal(by: "Count the orders", at: "2026-12-30T10:05:00.000000001Z", routine: report)),
        ], runs: ["rt-nightly": [done], "rt-disk": [failed]])
    }
}
