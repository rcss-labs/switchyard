import Foundation
import SwitchyardKit

/// docs/api.md, "Servers", with invented machines only. It stands in for Core while Core's part is built: it keeps no
/// secret, only that there is one.
public final class FakeServers: @unchecked Sendable {
    let lock = NSLock()
    /// false: a Core without the capability.
    var offered = false
    var lists: [String: [AgentServer]] = [:]
    /// The agents whose list says that no RDP program was found.
    var withoutProgram: Set<String> = []
    private var stopped: Set<String> = []
    /// The params of every call that changes something.
    private(set) var calls: [(method: String, params: JSONValue)] = []
    private var made = 0

    public init() {}

    public func called(_ method: String) -> [JSONValue] { lock.withLock { calls.filter { $0.method == method }.map(\.params) } }
    public func change(_ session: String, _ change: (inout [AgentServer]) -> Void) {
        lock.withLock { change(&lists[session, default: []]) }
    }

    /// `servers.try` answers as for an agent that does not run.
    public func stop(_ session: String) { _ = lock.withLock { stopped.insert(session) } }

    private static let offeredKey = ServerKeyPrint(keyType: "ssh-ed25519", fingerprint: "SHA256:Bta5dGXHsid8pl8wqy/jg5nNDGLrGsAQqbt5u+yc1w0")
    private static let newKey = ServerKeyPrint(keyType: "ssh-ed25519", fingerprint: "SHA256:Qm9yZWQwZmFrZWtleXNmb3JhcGljdHVyZW9ubHkx4k")

    private func answer(_ session: Session) -> AgentServers {
        let finished = session.state == .done
        let computer = session.host == localHostName ? "this computer" : session.host
        var list = lists[session.id] ?? []
        if finished { list = list.map { var s = $0; s.hasSecret = false; return s } }
        return AgentServers(servers: list, computer: computer, secretStore: "Keychain", usable: !finished,
                            note: finished ? "This agent is finished. Its passwords are deleted." : nil,
                            rdpProgram: withoutProgram.contains(session.id) ? nil : RdpProgram(name: "FreeRDP", takesPassword: true))
    }

    func handle(_ method: String, _ params: JSONValue, session: Session) throws -> JSONValue {
        lock.lock(); defer { lock.unlock() }
        guard offered else { throw RPCFailure(-32601, "unknown method \(method)") }
        func text(_ key: String) -> String? { params[key]?.stringValue }
        let id = session.id
        if method != "servers.list" { calls.append((method, params)) }
        var list = lists[id] ?? []
        func index() throws -> Int {
            guard let i = list.firstIndex(where: { $0.id == text("id") }) else { throw RPCFailure(CoreError.notFoundCode, "no such server") }
            return i
        }
        switch method {
        case "servers.list": break
        case "servers.save":
            guard session.state != .done else { throw RPCFailure(CoreError.conflictCode, "This agent is finished.") }
            let input = params["server"] ?? .null
            func field(_ key: String) -> String? { input[key]?.stringValue }
            let name = field("name") ?? "", address = field("address") ?? "", auth = field("auth") ?? ""
            var port: Int?
            if case .number(let n)? = input["port"] { port = Int(n) }
            if list.contains(where: { $0.name.lowercased() == name.lowercased() && $0.id != field("id") }) {
                throw RPCFailure(CoreError.conflictCode, "This agent already has a server named \(list.first { $0.name.lowercased() == name.lowercased() }!.name).", data: ["field": "name"])
            }
            if address.contains("@") || address.contains("://") { throw RPCFailure(-32602, "Put the user name and the port into their own fields.", data: ["field": "address"]) }
            made += 1
            var server = AgentServer(id: "srv\(made)", name: name, proto: field("protocol") ?? "", address: address, port: port,
                                     user: field("user"), auth: auth, keyFile: field("key_file"))
            var at = list.count
            if let existing = field("id") {
                guard let i = list.firstIndex(where: { $0.id == existing }) else { throw RPCFailure(CoreError.notFoundCode, "no such server") }
                let old = list[i]
                at = i
                server.id = old.id
                server.hasSecret = old.hasSecret && old.auth == auth
                if old.address == address && old.port == port { server.hostKey = old.hostKey; server.state = old.state; server.problem = old.problem; server.workedAt = old.workedAt }
                server.revision = old.revision + 1
            }
            if text("secret")?.isEmpty == false { server.hasSecret = true }
            if params["forget_secret"] == .bool(true) { server.hasSecret = false }
            if at == list.count { list.append(server) } else { list[at] = server }
        case "servers.remove":
            list.remove(at: try index())
        case "servers.accept_key":
            let i = try index()
            guard let offered = list[i].hostKey.offered, offered.fingerprint == text("fingerprint") else {
                throw RPCFailure(CoreError.conflictCode, "The server shows another key now.")
            }
            list[i].hostKey = ServerHostKey(state: "accepted", accepted: offered)
            list[i].problem = nil
            list[i].state = "new"
        case "servers.try":
            let i = try index()
            guard (session.state == .running || session.state == .waitingOnMe) && !stopped.contains(id) else {
                throw RPCFailure(CoreError.conflictCode, "Start the agent to try the connection.")
            }
            if list[i].hostKey.state == "accepted" {
                list[i].state = "ready"; list[i].problem = nil; list[i].workedAt = Date()
            } else {
                if list[i].hostKey.offered == nil { list[i].hostKey = ServerHostKey(state: "offered", offered: Self.offeredKey) }
                list[i].state = "needs_you"
                list[i].problem = list[i].problem ?? ServerProblem(kind: "host_key_new", text: list[i].proto == "rdp" ? "Check the server's certificate." : "Check the server's key.")
            }
        case "servers.open":
            let i = try index()
            guard list[i].proto == "rdp" else { throw RPCFailure(-32602, "\(list[i].name) is not an RDP server.") }
            return ["argv": ["/usr/local/bin/yard", "servers", "open", "--session", .string(id), .string(list[i].id)]]
        default: throw RPCFailure(-32601, "unknown method \(method)")
        }
        lists[id] = list
        return try JSONValue(encoding: answer(session))
    }
}

extension FakeCoreState {
    /// The servers of a few sample agents: the sketch of the design on s1, a changed key on s3, RDP without a program
    /// on s2, a finished agent (s6), an agent on a host (h1), and none on s4.
    public func enableServers(now: Date = Date()) {
        let onHost = Session(id: "h1", name: "Read the logs on the build machines", agent: .claude, host: "buildbox", workspaceKind: .scratch,
                             path: "~/switchyard/scratch/h1", state: .running, createdAt: now.addingTimeInterval(-600))
        addSession(onHost)
        let worked = now.addingTimeInterval(-1200)
        func accepted(_ print: ServerKeyPrint) -> ServerHostKey { ServerHostKey(state: "accepted", accepted: print) }
        let key = ServerKeyPrint(keyType: "ssh-ed25519", fingerprint: "SHA256:Bta5dGXHsid8pl8wqy/jg5nNDGLrGsAQqbt5u+yc1w0", at: worked)
        let other = ServerKeyPrint(keyType: "ssh-ed25519", fingerprint: "SHA256:Qm9yZWQwZmFrZWtleXNmb3JhcGljdHVyZW9ubHkx4k", at: now)
        let certificate = ServerKeyPrint(keyType: "x509", fingerprint: (0..<32).map { String(format: "%02X", ($0 * 37 + 11) % 256) }.joined(separator: ":"), at: worked)
        let db1 = AgentServer(id: "sv-db1", name: "db1", proto: "ssh", address: "db1.example", user: "deploy", auth: "password",
                              hasSecret: true, hostKey: accepted(key), state: "ready", workedAt: worked)
        servers.lock.withLock {
            servers.offered = true
            servers.lists["s1"] = [
                db1,
                AgentServer(id: "sv-build", name: "build", proto: "ssh", address: "192.0.2.17", port: 2222, auth: "own",
                            hostKey: ServerHostKey(state: "offered", offered: key), state: "needs_you",
                            problem: ServerProblem(kind: "host_key_new", text: "Check the server's key.")),
                AgentServer(id: "sv-desk", name: "win-desk", proto: "rdp", address: "win1.example", user: "CORP\\pavel", auth: "password",
                            hasSecret: true, hostKey: accepted(certificate), state: "ready"),
                AgentServer(id: "sv-legacy", name: "legacy", proto: "ssh", address: "legacy.example", user: "root", auth: "password",
                            hasSecret: true, hostKey: accepted(key), state: "needs_you",
                            problem: ServerProblem(kind: "refused", text: "The server refused the password.")),
            ]
            servers.lists["s3"] = [AgentServer(id: "sv-db2", name: "db2", proto: "ssh", address: "db2.example", user: "deploy", auth: "key_file",
                                               keyFile: "~/.ssh/id_deploy", hostKey: ServerHostKey(state: "changed", accepted: key, offered: other), state: "needs_you",
                                               problem: ServerProblem(kind: "host_key_changed", text: "The server's key has changed. Nothing is sent to it until you accept the new key."))]
            servers.lists["s2"] = [AgentServer(id: "sv-win2", name: "win2", proto: "rdp", address: "192.0.2.20", user: "admin@corp.example", auth: "own",
                                               hostKey: accepted(certificate))]
            servers.withoutProgram = ["s2"]
            servers.lists["s6"] = [db1]
            servers.lists["h1"] = [AgentServer(id: "sv-ci", name: "ci-runner", proto: "ssh", address: "runner.example", user: "ci", auth: "key_file",
                                               keyFile: "~/.ssh/id_ci", hostKey: accepted(key), state: "unreachable",
                                               problem: ServerProblem(kind: "unreachable", text: "Could not reach runner.example: nothing answers on port 22."))]
        }
    }
}
