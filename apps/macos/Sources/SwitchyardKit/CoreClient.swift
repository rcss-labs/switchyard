import Foundation

public enum CoreError: Error, Equatable, Sendable, LocalizedError {
    case notConnected
    case connectFailed(String)
    case timeout
    case rpc(code: Int, message: String)
    case decoding(String)
    case cancelledByUser
    /// -32011: a service (or Jira's query) refused what was sent. `message` is the sentence to show.
    case refused(field: String, message: String)
    /// -32011 with something the owner can run, as for an expired AWS login.
    case refusedCommand(message: String, command: String)
    /// -32602 about one of the attached files: which one, and why.
    case fileRefused(path: String, reason: String)
    /// -32005 of `sessions.switch_engine`: what `data.why` says.
    case switchRefused(SwitchRefusal, message: String)

    /// `connectors.connect` and `connectors.test_query`: refused, and the service cannot be reached.
    public static let refusedCode = -32011
    public static let unreachableCode = -32012
    public static let notFoundCode = -32001
    public static let credentialsUnavailableCode = -32004
    public static let conflictCode = -32005
    /// `sessions.answer`: that question is not open any more.
    public static let questionGoneCode = -32009
    /// `logs.lines`, `logs.give`: the file was read anew since the `generation` that was sent.
    public static let logReplacedCode = -32013
    /// `sessions.answer`: no hook waits for an answer.
    public static let noHookCode = -32010

    public var isMethodNotFound: Bool { if case .rpc(let c, _) = self { return c == -32601 }; return false }
    public var isConflict: Bool { if case .rpc(let c, _) = self { return c == Self.conflictCode }; return false }

    public var errorDescription: String? {
        switch self {
        case .notConnected: return "Switchyard Core is not connected."
        case .connectFailed(let m): return "Cannot reach Switchyard Core: \(m)"
        case .timeout: return "Switchyard Core did not answer in time."
        case .rpc(let code, let message):
            switch code {
            case Self.conflictCode: return "Already decided. \(message)"
            case Self.credentialsUnavailableCode: return "Credentials unavailable. \(message)"
            default: return message
            }
        case .decoding(let m): return "Unexpected reply from Core: \(m)"
        case .cancelledByUser: return "Cancelled."
        case .refused(_, let message): return message
        case .refusedCommand(let message, _): return message
        case .fileRefused(let path, let reason): return "\((path as NSString).lastPathComponent): \(reason)"
        case .switchRefused(_, let message): return message
        }
    }
}

public enum ConnectionState: Equatable, Sendable {
    case connecting
    case connected
    case disconnected(String)
}

public struct Empty: Codable, Sendable, Equatable { public init() {} }

public struct ReconnectPolicy: Sendable {
    public var initialDelay: Duration
    public var maxDelay: Duration
    public var requestTimeout: Duration
    /// A draft is written by an agent, which Core gives 90 s.
    public var draftTimeout: Duration = .seconds(100)
    /// Core looks into every copy of the code before it answers `copies.*`.
    public var copiesTimeout: Duration = .seconds(120)
    /// `connectors.connect` and `connectors.check` of AWS, which asks every profile in turn.
    public var awsTimeout: Duration = .seconds(90)
    public init(initialDelay: Duration = .milliseconds(500), maxDelay: Duration = .seconds(10), requestTimeout: Duration = .seconds(30)) {
        self.initialDelay = initialDelay; self.maxDelay = maxDelay; self.requestTimeout = requestTimeout
    }
}

/// JSON-RPC 2.0 client for Switchyard Core. Connects, subscribes to events, and reconnects
/// with backoff. After every (re)connect the state stream reports `.connected` and the owner
/// is expected to re-list, since missed events are not replayed.
public actor CoreClient {
    public nonisolated let states: AsyncStream<ConnectionState>
    public nonisolated let events: AsyncStream<Event>
    private nonisolated let stateContinuation: AsyncStream<ConnectionState>.Continuation
    private nonisolated let eventContinuation: AsyncStream<Event>.Continuation

    public nonisolated let socketPath: String
    nonisolated let policy: ReconnectPolicy
    private var connection: SocketConnection?
    private var ready = false
    private var nextId: UInt64 = 1
    private var pending: [UInt64: CheckedContinuation<Data, Error>] = [:]
    private var runner: Task<Void, Never>?
    private(set) public var state: ConnectionState = .connecting

    public init(socketPath: String, policy: ReconnectPolicy = ReconnectPolicy()) {
        self.socketPath = socketPath
        self.policy = policy
        (states, stateContinuation) = AsyncStream.makeStream(bufferingPolicy: .unbounded)
        (events, eventContinuation) = AsyncStream.makeStream(bufferingPolicy: .unbounded)
    }

    /// Default socket path from docs/api.md.
    public static func defaultSocketPath(environment: [String: String] = ProcessInfo.processInfo.environment) -> String {
        if let p = environment["SWITCHYARD_SOCKET"], !p.isEmpty { return p }
        return NSString(string: "~/Library/Application Support/Switchyard/core.sock").expandingTildeInPath
    }

    public func start() {
        guard runner == nil else { return }
        runner = Task { [weak self] in await self?.run() }
    }

    public func stop() {
        runner?.cancel()
        runner = nil
        connection?.close()
        failAll(CoreError.notConnected)
        stateContinuation.finish()
        eventContinuation.finish()
    }

    /// Drops the current connection (if any) and retries immediately.
    public func reconnectNow() {
        connection?.close()
    }

    private func setState(_ s: ConnectionState) {
        state = s
        stateContinuation.yield(s)
    }

    private func run() async {
        var delay = policy.initialDelay
        while !Task.isCancelled {
            setState(.connecting)
            var reason = "Core is not running"
            do {
                let conn = try SocketConnection.connect(path: socketPath)
                connection = conn
                let reader = Task { [weak self] in
                    for await line in conn.lines { await self?.handle(line: line) }
                }
                do {
                    _ = try await rawCall("events.subscribe", params: nil) as Empty
                    ready = true
                    delay = policy.initialDelay
                    setState(.connected)
                    await reader.value
                    reason = "Connection to Core closed"
                } catch {
                    conn.close()
                    reason = error.localizedDescription
                    await reader.value
                }
                ready = false
                connection = nil
                failAll(CoreError.notConnected)
            } catch let error as CoreError {
                if case .connectFailed(let m) = error { reason = m }
            } catch {
                reason = error.localizedDescription
            }
            if Task.isCancelled { break }
            setState(.disconnected(reason))
            try? await Task.sleep(for: delay)
            delay = min(delay * 2, policy.maxDelay)
        }
    }

    // MARK: Calls

    public func call<R: Decodable & Sendable>(_ method: String, params: JSONValue? = nil) async throws -> R {
        guard ready else { throw CoreError.notConnected }
        return try await rawCall(method, params: params)
    }

    /// For what Core may hold longer than usual.
    public func call<R: Decodable & Sendable>(_ method: String, params: JSONValue?, timeout: Duration) async throws -> R {
        guard ready else { throw CoreError.notConnected }
        return try await rawCall(method, params: params, limit: timeout)
    }

    /// For a method that is allowed to take longer than the others.
    func call<R: Decodable & Sendable>(_ method: String, params: JSONValue?, timeout: KeyPath<ReconnectPolicy, Duration>) async throws -> R {
        guard ready else { throw CoreError.notConnected }
        return try await rawCall(method, params: params, limit: policy[keyPath: timeout])
    }

    public func call(_ method: String, params: JSONValue? = nil) async throws {
        let _: Empty = try await call(method, params: params)
    }

    /// One call on a connection of its own, which cancelling the task closes: that is how Core is told to stop
    /// `connectors.connect` and to save nothing (docs/api.md, "Connectors"). A call that takes too long ends the same way.
    public nonisolated func callAlone<R: Decodable & Sendable>(_ method: String, params: JSONValue?, timeout limit: Duration? = nil) async throws -> R {
        let connection = try SocketConnection.connect(path: socketPath)
        defer { connection.close() }
        let frame = try CoreJSON.encoder.encode(RequestEnvelope(id: 1, method: method, params: params))
        let timeout = limit ?? policy.requestTimeout
        let late = OnceFlag()
        let timer = Task {
            try await Task.sleep(for: timeout)
            if late.take() { connection.close() }
        }
        defer { timer.cancel() }
        let line: Data? = try await withTaskCancellationHandler {
            try connection.send(frame)
            for await line in connection.lines {
                if let peek = try? CoreJSON.decoder.decode(Peek.self, from: line), peek.id == 1, peek.method == nil { return line }
            }
            return nil
        } onCancel: {
            connection.close()
        }
        try Task.checkCancellation()
        guard let line else { throw late.take() ? CoreError.notConnected : CoreError.timeout }
        return try Self.result(of: line, method: method)
    }

    private struct RequestEnvelope: Encodable {
        let jsonrpc = "2.0"
        let id: UInt64
        let method: String
        let params: JSONValue?
    }
    private struct ErrorBody: Decodable {
        struct Details: Decodable { let field: String?; let path: String?; let reason: String?; let command: String?; let why: String?; let gaps: [String]? }
        let code: Int
        let message: String
        let data: Details?
        enum CodingKeys: CodingKey { case code, message, data }
        init(from decoder: Decoder) throws {
            let c = try decoder.container(keyedBy: CodingKeys.self)
            code = try c.decode(Int.self, forKey: .code)
            message = try c.decode(String.self, forKey: .message)
            data = try? c.decodeIfPresent(Details.self, forKey: .data)
        }
    }
    private struct ResponseEnvelope<R: Decodable>: Decodable {
        let result: R?
        let error: ErrorBody?
    }
    private struct Peek: Decodable { let id: UInt64?; let method: String? }
    private struct EventEnvelope: Decodable { let params: Event }

    private func rawCall<R: Decodable & Sendable>(_ method: String, params: JSONValue?, limit: Duration? = nil) async throws -> R {
        guard let conn = connection else { throw CoreError.notConnected }
        let id = nextId
        nextId += 1
        let frame = try CoreJSON.encoder.encode(RequestEnvelope(id: id, method: method, params: params))
        let timeout = limit ?? policy.requestTimeout
        let timer = Task { [weak self] in
            try await Task.sleep(for: timeout)
            await self?.fail(id: id, CoreError.timeout)
        }
        defer { timer.cancel() }
        let data: Data = try await withCheckedThrowingContinuation { cont in
            pending[id] = cont
            do { try conn.send(frame) } catch {
                pending[id] = nil
                cont.resume(throwing: error)
            }
        }
        return try Self.result(of: data, method: method)
    }

    private nonisolated static func result<R: Decodable & Sendable>(of data: Data, method: String) throws -> R {
        do {
            let envelope = try CoreJSON.decoder.decode(ResponseEnvelope<R>.self, from: data)
            if let e = envelope.error {
                if e.code == -32602, let path = e.data?.path, let reason = e.data?.reason { throw CoreError.fileRefused(path: path, reason: reason) }
                if method == "sessions.switch_engine", e.code == CoreError.conflictCode, let why = e.data?.why {
                    throw CoreError.switchRefused(SwitchRefusal(why: why, gaps: e.data?.gaps ?? []), message: e.message)
                }
                if e.code == CoreError.refusedCode {
                    if let command = e.data?.command { throw CoreError.refusedCommand(message: e.message, command: command) }
                    throw CoreError.refused(field: e.data?.field ?? "", message: e.message)
                }
                // Its refusals name a field of the form, with codes of their own.
                if method == "servers.save", let field = e.data?.field { throw CoreError.refused(field: field, message: e.message) }
                throw CoreError.rpc(code: e.code, message: e.message)
            }
            if let result = envelope.result { return result }
            if R.self == Empty.self { return Empty() as! R }
            throw CoreError.decoding("missing result for \(method)")
        } catch let e as CoreError {
            throw e
        } catch {
            throw CoreError.decoding("\(method): \(error)")
        }
    }

    private func fail(id: UInt64, _ error: Error) {
        pending.removeValue(forKey: id)?.resume(throwing: error)
    }

    private func failAll(_ error: Error) {
        let all = pending
        pending = [:]
        for (_, c) in all { c.resume(throwing: error) }
    }

    private func handle(line: Data) {
        guard let peek = try? CoreJSON.decoder.decode(Peek.self, from: line) else { return }
        if let id = peek.id, peek.method == nil {
            pending.removeValue(forKey: id)?.resume(returning: line)
        } else if peek.method == "event" {
            if let env = try? CoreJSON.decoder.decode(EventEnvelope.self, from: line) {
                eventContinuation.yield(env.params)
            }
        }
    }
}
