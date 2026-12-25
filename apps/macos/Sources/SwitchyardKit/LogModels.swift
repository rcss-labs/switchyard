import Foundation

// docs/api.md, "Logs". Times are the clock as the log wrote it, marked as if it were UTC: they are shown in UTC.

public enum LogState: String, Codable, Sendable, Equatable {
    case reading, ready, failed
    case unknown
    public init(from d: Decoder) throws { self = LogState(rawValue: try d.singleValueContainer().decode(String.self)) ?? .unknown }
}

public enum LogLevel: String, Codable, Sendable, Equatable, CaseIterable {
    case error, warning, info, debug, other
    public init(from d: Decoder) throws { self = LogLevel(rawValue: try d.singleValueContainer().decode(String.self)) ?? .other }
    public var title: String {
        switch self {
        case .error: "Errors"
        case .warning: "Warnings"
        case .info: "Info"
        case .debug: "Debug"
        case .other: "Other"
        }
    }
    public var short: String {
        switch self {
        case .error: "ERR"
        case .warning: "WRN"
        case .info: "INF"
        case .debug: "DBG"
        case .other: ""
        }
    }
}

public struct LogFormat: Codable, Sendable, Equatable {
    public var time: String?
    public var level: String?
    public var json: Bool?
    public init() {}
}

public struct LogBuckets: Codable, Sendable, Equatable {
    public var start: Date
    public var seconds: Int
    /// Per slice: all lines, errors, warnings.
    public var counts: [[Int]]
    public init(start: Date, seconds: Int, counts: [[Int]]) { self.start = start; self.seconds = seconds; self.counts = counts }

    public func time(of slice: Int) -> Date { start.addingTimeInterval(TimeInterval(slice * seconds)) }
}

public struct LogFile: Codable, Sendable, Equatable, Identifiable {
    public var id: String
    public var path: String
    public var host: String?
    public var bytes: Int
    public var readBytes: Int
    public var state: LogState
    public var lines: Int
    public var from: Date?
    public var to: Date?
    public var format: LogFormat?
    public var buckets: LogBuckets?
    public var growing: Bool?
    public var notes: [String]?
    /// Higher each time Core read the file anew. Nil: this Core does not count.
    public var generation: Int?

    public init(id: String, path: String, host: String? = nil, bytes: Int = 0, readBytes: Int = 0, state: LogState = .ready, lines: Int = 0) {
        self.id = id; self.path = path; self.host = host; self.bytes = bytes; self.readBytes = readBytes; self.state = state; self.lines = lines
    }

    enum CodingKeys: String, CodingKey { case id, path, host, bytes, readBytes = "read_bytes", state, lines, from, to, format, buckets, growing, notes, generation }

    public var name: String { CopyText.visible((path as NSString).lastPathComponent) }

    public var progressWords: String {
        switch state {
        case .reading: "read \(CopyFigures.size(readBytes)) of \(CopyFigures.size(bytes))"
        case .ready: "\(CopyFigures.size(bytes))"
        case .failed: "could not be read"
        case .unknown: ""
        }
    }
}

public struct LogLine: Codable, Sendable, Equatable {
    /// The line number in the file, from 1.
    public var n: Int
    public var at: Date?
    public var level: LogLevel?
    public var text: String
    /// Of a line that is cut here: its whole length in bytes.
    public var cut: Int?
    /// No time of its own: it belongs to the entry before it.
    public var more: Bool?
    public var fields: [String: JSONValue]?

    public init(n: Int, at: Date? = nil, level: LogLevel? = nil, text: String) {
        self.n = n; self.at = at; self.level = level; self.text = text
    }

    /// Characters that turn text around are spelled out; line breaks of a field stay.
    public static func shown(_ text: String) -> String {
        text.split(separator: "\n", omittingEmptySubsequences: false).map { CopyText.visible(String($0)) }.joined(separator: "\n")
    }
    public var shownText: String { Self.shown(text) }

    public var cutWords: String? { cut.map { "cut, \(CopyFigures.size($0)) in all" } }
}

public struct LogLines: Codable, Sendable, Equatable {
    public var lines: [LogLine]
    public var first: Int
    public var total: Int?
    public var generation: Int?
    public init(lines: [LogLine], first: Int, total: Int? = nil, generation: Int? = nil) {
        self.lines = lines; self.first = first; self.total = total; self.generation = generation
    }
}

public enum LogFilterState: String, Codable, Sendable, Equatable {
    case searching, ready, tooMany = "too_many"
    case unknown
    public init(from d: Decoder) throws { self = LogFilterState(rawValue: try d.singleValueContainer().decode(String.self)) ?? .unknown }
}

public struct LogFilter: Codable, Sendable, Equatable {
    public var filterId: String
    public var state: LogFilterState
    public var matches: Int
    public var matchedBytes: Int?
    public var searchedBytes: Int
    public var buckets: LogBuckets?
    public var generation: Int?

    public init(filterId: String, state: LogFilterState, matches: Int, matchedBytes: Int? = nil, searchedBytes: Int = 0) {
        self.filterId = filterId; self.state = state; self.matches = matches; self.matchedBytes = matchedBytes; self.searchedBytes = searchedBytes
    }

    enum CodingKeys: String, CodingKey { case filterId = "filter_id", state, matches, matchedBytes = "matched_bytes", searchedBytes = "searched_bytes", buckets, generation }
}

/// What the owner asks to see. Nothing set: every line.
public struct LogQuery: Equatable, Sendable {
    public var text = ""
    /// `text` is a pattern, not words.
    public var pattern = false
    public var levels: Set<LogLevel> = []
    public var from: Date?
    public var to: Date?
    public init() {}
    public var isEmpty: Bool { text.isEmpty && levels.isEmpty && from == nil && to == nil }

    /// What the fields say after an answer about `new`: a field the owner changed since `old` was shown stays theirs.
    public func taking(_ new: LogQuery, since old: LogQuery) -> LogQuery {
        var result = self
        if text == old.text { result.text = new.text }
        if pattern == old.pattern { result.pattern = new.pattern }
        if levels == old.levels { result.levels = new.levels }
        if from == old.from { result.from = new.from }
        if to == old.to { result.to = new.to }
        return result
    }

    func params(_ id: String) -> JSONValue {
        var p: [String: JSONValue] = ["id": .string(id)]
        if !text.isEmpty { p[pattern ? "pattern" : "words"] = .string(text) }
        if !levels.isEmpty { p["levels"] = .array(LogLevel.allCases.filter(levels.contains).map { .string($0.rawValue) }) }
        if let from { p["from"] = .string(CoreJSON.formatDate(from)) }
        if let to { p["to"] = .string(CoreJSON.formatDate(to)) }
        return .object(p)
    }
}

public struct LogGiven: Codable, Sendable {
    public var file: AttachedFile
    public var cut: Bool?
    public var type: [TerminalStep]
}

/// The clock of a log, as the log wrote it.
public enum LogClock {
    private static func formatter(_ format: String) -> DateFormatter {
        let f = DateFormatter()
        f.locale = Locale(identifier: "en_US_POSIX")
        f.timeZone = TimeZone(identifier: "UTC")
        f.dateFormat = format
        return f
    }
    private static let time = formatter("HH:mm:ss.SSS"), day = formatter("MM-dd HH:mm:ss"), whole = formatter("yyyy-MM-dd HH:mm:ss")

    public static func line(_ date: Date, withDay: Bool) -> String { (withDay ? day : time).string(from: date) }
    public static func full(_ date: Date) -> String { whole.string(from: date) }

    /// "14:02", "14:02:11" on the day of `near`, or a day before it: "2026-12-23 14:02".
    public static func parse(_ text: String, near: Date) -> Date? {
        var text = text.trimmingCharacters(in: .whitespaces).replacingOccurrences(of: "T", with: " ")
        if !text.contains("-") { text = formatter("yyyy-MM-dd").string(from: near) + " " + text }
        return ["yyyy-MM-dd HH:mm:ss", "yyyy-MM-dd HH:mm"].lazy.compactMap { formatter($0).date(from: text) }.first
    }
}

extension CoreClient {
    public func openLog(_ path: String, host: String?) async throws -> LogFile {
        var p: [String: JSONValue] = ["path": .string(path)]
        if let host { p["host"] = .string(host) }
        return try await call("logs.open", params: .object(p))
    }
    public func log(_ id: String, filter: String?) async throws -> (file: LogFile, filter: LogFilter?) {
        struct Result: Decodable, Sendable { var file: LogFile; var filter: LogFilter? }
        var p: [String: JSONValue] = ["id": .string(id)]
        if let filter { p["filter_id"] = .string(filter) }
        let result: Result = try await call("logs.get", params: .object(p))
        return (result.file, result.filter)
    }
    public func logLines(_ id: String, from: Int, count: Int, filter: String?, generation: Int?) async throws -> LogLines {
        var p: [String: JSONValue] = ["id": .string(id), "from_line": .number(Double(from)), "count": .number(Double(count))]
        if let filter { p["filter_id"] = .string(filter) }
        if let generation { p["generation"] = .number(Double(generation)) }
        return try await call("logs.lines", params: .object(p))
    }
    public func filterLog(_ id: String, _ query: LogQuery) async throws -> LogFilter { try await call("logs.filter", params: query.params(id)) }
    public func logPlace(_ id: String, at time: Date, filter: String?) async throws -> Int {
        struct Result: Decodable, Sendable { var line: Int }
        var p: [String: JSONValue] = ["id": .string(id), "time": .string(CoreJSON.formatDate(time))]
        if let filter { p["filter_id"] = .string(filter) }
        let result: Result = try await call("logs.at", params: .object(p))
        return result.line
    }
    public func giveLog(_ id: String, to session: String, lines: ClosedRange<Int>?, filter: String?, generation: Int?) async throws -> LogGiven {
        var p: [String: JSONValue] = ["id": .string(id), "session_id": .string(session)]
        if let lines { p["from_line"] = .number(Double(lines.lowerBound)); p["to_line"] = .number(Double(lines.upperBound)) }
        if let filter { p["filter_id"] = .string(filter) }
        if let generation { p["generation"] = .number(Double(generation)) }
        return try await call("logs.give", params: .object(p))
    }
    public func closeLog(_ id: String) async throws { try await call("logs.close", params: ["id": .string(id)]) }
}
