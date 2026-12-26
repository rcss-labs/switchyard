import Foundation
import SwitchyardKit

public struct RPCFailure: Error {
    public var code: Int
    public var message: String
    public var data: JSONValue?
    public init(_ code: Int, _ message: String, data: JSONValue? = nil) { self.code = code; self.message = message; self.data = data }
}

/// A Unix-socket server that speaks docs/api.md against in-memory sample data. Used by the
/// SwitchyardKit tests and by the `FakeCore` executable so the UI can run without the daemon.
public final class FakeCoreServer: @unchecked Sendable {
    public let socketPath: String
    public let state: FakeCoreState
    /// The telemetry methods and what goes with them, off until `offerTelemetry`.
    public let telemetry = FakeTelemetry()
    /// Artificial per-method delay, to exercise out-of-order responses.
    public var delays: [String: Duration] {
        get { lock.withLock { _delays } }
        set { lock.withLock { _delays = newValue } }
    }
    /// Test hook: handle a method yourself. Return nil to fall through to the sample state.
    /// By method: how long an answer is held back after it is made.
    public var lateDelays: [String: Duration] {
        get { lock.withLock { _lateDelays } }
        set { lock.withLock { _lateDelays = newValue } }
    }
    private var _lateDelays: [String: Duration] = [:]
    public var override: (@Sendable (String, JSONValue) -> Result<JSONValue, RPCFailure>?)? {
        get { lock.withLock { _override } }
        set { lock.withLock { _override = newValue } }
    }

    private let lock = NSLock()
    private var _received: [String] = []
    /// Every method any client has called, in order.
    public var receivedMethods: [String] { lock.withLock { _received } }
    /// Params of the last `sessions.retry`.
    public var lastRetryParams: [String: JSONValue] { state.lastRetryParams }
    private var _delays: [String: Duration] = [:]
    private var _override: (@Sendable (String, JSONValue) -> Result<JSONValue, RPCFailure>?)?
    private var listenFd: Int32 = -1
    private var clients: [ObjectIdentifier: Client] = [:]
    private var acceptThread: Thread?

    private final class Client: @unchecked Sendable {
        let connection: SocketConnection
        var subscribed = false
        var gone = false
        /// The `calendar.sign_in` that was made on this connection.
        var signIn: Int?
        init(_ c: SocketConnection) { connection = c }
    }

    public init(socketPath: String, state: FakeCoreState = .sample()) {
        self.socketPath = socketPath
        self.state = state
        state.emit = { [weak self] in self?.broadcast($0) }
        state.onRestartCore = { [weak self] in self?.dropClients() }
    }

    public func start() throws {
        unlink(socketPath)
        let fd = socket(AF_UNIX, SOCK_STREAM, 0)
        guard fd >= 0 else { throw RPCFailure(-1, "socket failed") }
        var addr = sockaddr_un()
        addr.sun_family = sa_family_t(AF_UNIX)
        let capacity = MemoryLayout.size(ofValue: addr.sun_path)
        withUnsafeMutablePointer(to: &addr.sun_path) { p in
            p.withMemoryRebound(to: CChar.self, capacity: capacity) { _ = strlcpy($0, socketPath, capacity) }
        }
        let bound = withUnsafePointer(to: &addr) { p in
            p.withMemoryRebound(to: sockaddr.self, capacity: 1) { bind(fd, $0, socklen_t(MemoryLayout<sockaddr_un>.size)) }
        }
        guard bound == 0, listen(fd, 16) == 0 else {
            let m = String(cString: strerror(errno)); close(fd)
            throw RPCFailure(-1, "bind/listen failed: \(m)")
        }
        chmod(socketPath, 0o600)
        lock.withLock { listenFd = fd }
        // This thread alone closes `fd`: closed elsewhere, its number could already belong to the next server's
        // socket, and this thread would take that server's connections and never answer them.
        let t = Thread { [weak self] in
            while let self, self.lock.withLock({ self.listenFd == fd }) {
                var waiting = pollfd(fd: fd, events: Int16(POLLIN), revents: 0)
                guard poll(&waiting, 1, 50) > 0 else { continue }
                let c = accept(fd, nil, nil)
                if c < 0 { break }
                self.serve(SocketConnection(fd: c))
            }
            close(fd)
        }
        t.name = "fakecore.accept"
        t.start()
        acceptThread = t
    }

    public func stop() {
        dropClients()
        lock.withLock { listenFd = -1 }
        unlink(socketPath)
        dropClients() // one that came in between
    }

    /// Closes every client connection, as if the daemon crashed.
    public func dropClients() {
        let all = lock.withLock { let c = Array(clients.values); clients = [:]; return c }
        for c in all { c.connection.close() }
    }

    public var clientCount: Int { lock.withLock { clients.count } }
    public var subscriberCount: Int { lock.withLock { clients.values.filter(\.subscribed).count } }

    public func broadcast(_ event: Event) {
        guard let params = try? JSONValue(encoding: event),
              let data = try? CoreJSON.encoder.encode(JSONValue.object(["jsonrpc": "2.0", "method": "event", "params": params]))
        else { return }
        send(data)
    }

    /// What a newer Core might send, as it stands.
    public func broadcast(line: String) { send(Data(line.utf8)) }

    private func send(_ data: Data) {
        let targets = lock.withLock { clients.values.filter(\.subscribed) }
        for c in targets { try? c.connection.send(data) }
    }

    private func serve(_ connection: SocketConnection) {
        let client = Client(connection)
        let key = ObjectIdentifier(client)
        lock.withLock { clients[key] = client }
        Task.detached { [weak self] in
            for await line in connection.lines {
                guard let self else { break }
                Task.detached { await self.respond(to: line, client: client) }
            }
            let signIn = self?.lock.withLock { () -> Int? in
                client.gone = true
                _ = self?.clients.removeValue(forKey: key)
                return client.signIn
            }
            // Like Core: a sign-in whose connection closed is cancelled.
            if let signIn = signIn ?? nil { self?.state.calendarSignInClosed(signIn) }
        }
    }

    private func respond(to line: Data, client: Client) async {
        guard let req = try? CoreJSON.decoder.decode(JSONValue.self, from: line),
              case .number(let idNum)? = req["id"], let method = req["method"]?.stringValue else {
            send(["jsonrpc": "2.0", "id": nil, "error": ["code": -32700, "message": "parse error"]], to: client)
            return
        }
        let params = req["params"] ?? .null
        lock.withLock { _received.append(method) }
        if let d = delays[method] { try? await Task.sleep(for: d) }
        if let d = state.extraDelay(method: method, params: params) { try? await Task.sleep(for: d) }
        // Like Core: a check whose connection closed saves nothing.
        if method == "connectors.connect", lock.withLock({ client.gone }) { return }
        let outcome: Result<JSONValue, RPCFailure>
        if method == "events.subscribe" {
            client.subscribed = true
            outcome = .success(.object([:]))
        } else if let o = override?(method, params) {
            outcome = o
        } else {
            do { outcome = .success(try telemetry.handle(method, params, state) ?? state.handle(method: method, params: params)) }
            catch let f as RPCFailure { outcome = .failure(f) }
            catch { outcome = .failure(RPCFailure(-32603, "\(error)")) }
        }
        if method == "calendar.sign_in", case .success = outcome {
            let token = state.calendarSignInToken
            let gone = lock.withLock { client.signIn = token; return client.gone }
            if gone { state.calendarSignInClosed(token) }
        }
        // The answer is made already: it is old when it arrives.
        if let d = lateDelays[method] { try? await Task.sleep(for: d) }
        switch outcome {
        case .success(let v): send(["jsonrpc": "2.0", "id": .number(idNum), "result": v], to: client)
        case .failure(let f):
            var error: [String: JSONValue] = ["code": .number(Double(f.code)), "message": .string(f.message)]
            error["data"] = f.data
            send(["jsonrpc": "2.0", "id": .number(idNum), "error": .object(error)], to: client)
        }
    }

    private func send(_ value: JSONValue, to client: Client) {
        if let data = try? CoreJSON.encoder.encode(value) { try? client.connection.send(data) }
    }
}
