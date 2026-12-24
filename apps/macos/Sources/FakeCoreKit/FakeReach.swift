import Foundation
import SwitchyardKit

/// docs/api.md, "Timeline", "Tunnels", "Logs".
public final class FakeReach: @unchecked Sendable {
    let lock = NSLock()
    /// The capabilities this Core names.
    public var offered: Set<String> = []
    public var timeline: Timeline?
    public var tunnels = Tunnels()
    /// The params of `timeline.get` and of every call that changes something.
    public private(set) var calls: [(method: String, params: JSONValue)] = []
    /// How long each log is. Lines are made as they are asked for: line n was written n seconds after `logStart`.
    public var logLines = 1000
    /// Added to every line: the file holds something else now.
    public var rewritten = ""
    /// False: a Core that does not count how often a file was read anew.
    public var generations = true
    /// Core has opened a file and not read any of it yet.
    public var opensReading = false
    public private(set) var logs: [String: LogFile] = [:]
    public private(set) var filters: [String: LogFilter] = [:]
    private var made = 0

    public static let logStart = Date(timeIntervalSince1970: 1_798_000_000)

    public init() {}

    public static func line(_ n: Int) -> LogLine {
        LogLine(n: n, at: logStart.addingTimeInterval(TimeInterval(n)), level: n % 100 == 0 ? .error : .info, text: "line \(n) <b>of the log</b> שלום")
    }

    public func called(_ method: String) -> [JSONValue] { lock.withLock { calls.filter { $0.method == method }.map(\.params) } }
    public func forgetLogs() { lock.withLock { logs = [:]; filters = [:] } }

    public func changeLog(_ id: String, _ change: (inout LogFile) -> Void) -> LogFile {
        lock.withLock {
            change(&logs[id]!)
            return logs[id]!
        }
    }

    public func putFilter(_ filter: LogFilter) { lock.withLock { filters[filter.filterId] = filter } }
    public func changeTunnels(_ change: (inout Tunnels) -> Void) { lock.withLock { change(&tunnels) } }

    /// A fixture of the contract (crates/core/tests/fixtures), by its file name.
    public static func fixture<T: Decodable>(_ name: String, as type: T.Type = T.self) -> T {
        var root = URL(fileURLWithPath: #filePath)
        // .../apps/macos/Sources/FakeCoreKit/FakeReach.swift
        for _ in 0..<5 { root.deleteLastPathComponent() }
        let file = root.appendingPathComponent("crates/core/tests/fixtures/\(name)")
        // swiftlint:disable:next force_try
        return try! CoreJSON.decoder.decode(T.self, from: Data(contentsOf: file))
    }

    func handle(_ method: String, _ params: JSONValue) throws -> JSONValue {
        lock.lock(); defer { lock.unlock() }
        func text(_ key: String) -> String { params[key]?.stringValue ?? "" }
        func number(_ key: String) -> Int? { if case .number(let n)? = params[key] { Int(n) } else { nil } }
        guard offered.contains(String(method.prefix { $0 != "." })) else { throw RPCFailure(-32601, "unknown method \(method)") }
        if ["timeline.get", "tunnels.open", "tunnels.close", "tunnels.forget", "logs.open", "logs.give", "logs.filter", "logs.close"].contains(method) {
            calls.append((method, params))
        }
        let gone = RPCFailure(-32001, "not found")
        // Line numbers of another reading of the file are refused.
        if method == "logs.lines" || method == "logs.give", let asked = number("generation"), let file = logs[text("id")], asked != file.generation {
            throw RPCFailure(-32013, "the file was replaced")
        }
        switch method {
        case "timeline.get":
            return try JSONValue(encoding: timeline ?? Self.fixture("timeline.json"))
        case "tunnels.open":
            let port = number("target_port") ?? 0
            let target = params["target_host"]?.stringValue ?? "127.0.0.1"
            // A target that has a row gets no second one, unless another local port is asked for.
            if number("local_port") == nil, tunnels.open.contains(where: { $0.host == text("host") && $0.targetHost == target && $0.targetPort == port && $0.state != .lost }) { break }
            tunnels.open.removeAll { $0.host == text("host") && $0.targetHost == target && $0.targetPort == port && $0.state == .lost }
            made += 1
            tunnels.open.append(Tunnel(id: "t\(made)", name: params["name"]?.stringValue, host: text("host"),
                                       targetHost: params["target_host"]?.stringValue ?? "127.0.0.1", targetPort: port,
                                       localPort: number("local_port") ?? port, state: .connecting))
        case "tunnels.close":
            guard let i = tunnels.open.firstIndex(where: { $0.id == text("id") }) else { throw gone }
            var closed = tunnels.open.remove(at: i)
            closed.state = .closed
            tunnels.earlier.insert(closed, at: 0)
        case "tunnels.forget": tunnels.earlier.removeAll { $0.id == text("id") }
        case "tunnels.list": break
        case "logs.open":
            made += 1
            var file = LogFile(id: "l\(made)", path: text("path"), host: params["host"]?.stringValue, bytes: logLines * 80, readBytes: logLines * 80, lines: logLines)
            file.from = Self.logStart
            file.generation = generations ? 1 : nil
            if opensReading { file.state = .reading; file.lines = 0; file.readBytes = 0 }
            logs[file.id] = file
            return try JSONValue(encoding: file)
        case "logs.get":
            guard let file = logs[text("id")] else { throw gone }
            var answer = ["file": try JSONValue(encoding: file)]
            if let filter = filters[text("filter_id")] { answer["filter"] = try JSONValue(encoding: filter) }
            return .object(answer)
        case "logs.lines":
            guard let file = logs[text("id")] else { throw gone }
            // With a filter, match k is line 100 k.
            let step = text("filter_id").isEmpty ? 1 : 100
            let total = step == 1 ? file.lines : filters[text("filter_id")]?.matches ?? 0
            let first = max(1, number("from_line") ?? 1), last = min(total, first + min(500, number("count") ?? 0) - 1)
            let lines = first <= last ? (first...last).map { n -> LogLine in var line = Self.line(n * step); line.text += rewritten; return line } : []
            return try JSONValue(encoding: LogLines(lines: lines, first: first, total: total, generation: file.generation))
        case "logs.filter":
            guard let file = logs[text("id")] else { throw gone }
            if text("pattern") == "(" { throw RPCFailure(-32602, "regex parse error: unclosed group") }
            made += 1
            // Nothing set: no filter, and the running search ends.
            if case .object(let asked) = params, asked.count == 1 {
                filters = [:]
                return try JSONValue(encoding: LogFilter(filterId: "f\(made)", state: .ready, matches: 0))
            }
            var filter = LogFilter(filterId: "f\(made)", state: .ready, matches: file.lines / 100, matchedBytes: file.lines, searchedBytes: file.bytes)
            filter.generation = file.generation
            filters[filter.filterId] = filter
            return try JSONValue(encoding: filter)
        case "logs.at":
            guard let date = CoreJSON.parseDate(text("time")) else { throw gone }
            let line = Int(date.timeIntervalSince(Self.logStart).rounded(.up))
            return .object(["line": .number(Double(max(1, text("filter_id").isEmpty ? line : (line + 99) / 100)))])
        case "logs.give":
            // With `filter_id` the numbers count its matches: a filter Core does not have is refused.
            if !text("filter_id").isEmpty, filters[text("filter_id")] == nil { throw gone }
            let path = "/Users/me/.switchyard/attachments/log.txt"
            return .object(["file": .object(["name": "log.txt", "path": .string(path), "bytes": 100, "kind": "file"]),
                            "type": .array([.object(["paste": .string("'\(path)'")])])])
        case "logs.close":
            logs[text("id")] = nil
            return .object([:])
        default: throw RPCFailure(-32601, "method not found: \(method)")
        }
        return try JSONValue(encoding: tunnels)
    }
}
