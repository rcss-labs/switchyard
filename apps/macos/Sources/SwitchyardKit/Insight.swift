import Foundation

// Usage history, machine load and the AI tools' own files (docs/api.md, crates/proto/src/insight.rs).

/// A calendar day as Core names it ("2026-12-22"), without a time zone.
public struct CalendarDay: Codable, Hashable, Comparable, Sendable, CustomStringConvertible {
    public var year: Int, month: Int, day: Int
    public init(year: Int, month: Int, day: Int) { self.year = year; self.month = month; self.day = day }

    public init?(_ text: String) {
        let parts = text.split(separator: "-", omittingEmptySubsequences: false)
        guard parts.count == 3, parts[0].count == 4, parts[1].count == 2, parts[2].count == 2,
              let y = Int(parts[0]), let m = Int(parts[1]), let d = Int(parts[2]), (1...12).contains(m), (1...31).contains(d) else { return nil }
        self.init(year: y, month: m, day: d)
    }
    public init(date: Date, calendar: Calendar = .current) {
        let c = calendar.dateComponents([.year, .month, .day], from: date)
        self.init(year: c.year ?? 1970, month: c.month ?? 1, day: c.day ?? 1)
    }
    public init(from decoder: Decoder) throws {
        let text = try decoder.singleValueContainer().decode(String.self)
        guard let value = CalendarDay(text) else {
            throw DecodingError.dataCorrupted(.init(codingPath: decoder.codingPath, debugDescription: "Bad day \(text)"))
        }
        self = value
    }
    public func encode(to encoder: Encoder) throws {
        var c = encoder.singleValueContainer(); try c.encode(description)
    }
    public var description: String { String(format: "%04d-%02d-%02d", year, month, day) }
    public static func < (a: CalendarDay, b: CalendarDay) -> Bool { (a.year, a.month, a.day) < (b.year, b.month, b.day) }

    /// Midnight at the start of this day.
    public func date(calendar: Calendar = .current) -> Date {
        calendar.date(from: DateComponents(year: year, month: month, day: day)) ?? Date(timeIntervalSince1970: 0)
    }
    public func adding(days: Int, calendar: Calendar = .current) -> CalendarDay {
        CalendarDay(date: calendar.date(byAdding: .day, value: days, to: date(calendar: calendar)) ?? date(calendar: calendar), calendar: calendar)
    }
}

// MARK: Usage history

public struct UsageEntry: Codable, Sendable, Equatable {
    public var day: CalendarDay
    public var sessionId: String
    /// nil for days recorded before Core kept the model.
    public var model: String?
    public var usage: TokenUsage
    enum CodingKeys: String, CodingKey { case day, sessionId = "session_id", model, usage }
    public init(day: CalendarDay, sessionId: String, model: String?, usage: TokenUsage) {
        self.day = day; self.sessionId = sessionId; self.model = model; self.usage = usage
    }
}

public struct UsageSession: Codable, Sendable, Equatable, Identifiable {
    public var id: String
    public var name: String
    /// nil when Core no longer has the agent (deleted before it recorded its tool).
    public var agent: AgentKind?
    public var repo: String?
    /// nil when the session was discarded (or the state is one this app does not know).
    public var state: SessionState?
    public var createdAt: Date?
    public var endedAt: Date?
    public var workedSeconds: UInt64?
    public var waitedSeconds: UInt64?
    public var approvalsAllowed: UInt32
    public var approvalsDenied: UInt32
    public var pullRequest: Bool
    public static let deletedName = "Deleted agent"
    enum CodingKeys: String, CodingKey {
        case id, name, agent, repo, state, createdAt = "created_at", endedAt = "ended_at"
        case workedSeconds = "worked_seconds", waitedSeconds = "waited_seconds"
        case approvalsAllowed = "approvals_allowed", approvalsDenied = "approvals_denied", pullRequest = "pull_request"
    }
    public init(id: String, name: String, agent: AgentKind?, repo: String?, state: SessionState?, createdAt: Date?, endedAt: Date?,
                workedSeconds: UInt64?, waitedSeconds: UInt64?, approvalsAllowed: UInt32, approvalsDenied: UInt32, pullRequest: Bool) {
        self.id = id; self.name = name; self.agent = agent; self.repo = repo; self.state = state; self.createdAt = createdAt; self.endedAt = endedAt
        self.workedSeconds = workedSeconds; self.waitedSeconds = waitedSeconds
        self.approvalsAllowed = approvalsAllowed; self.approvalsDenied = approvalsDenied; self.pullRequest = pullRequest
    }
    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: CodingKeys.self)
        id = try c.decode(String.self, forKey: .id)
        // An agent deleted before the upgrade may come with these empty.
        name = try c.decodeIfPresent(String.self, forKey: .name) ?? UsageSession.deletedName
        agent = try c.decodeIfPresent(AgentKind.self, forKey: .agent)
        repo = try c.decodeIfPresent(String.self, forKey: .repo)
        state = (try? c.decodeIfPresent(SessionState.self, forKey: .state)) ?? nil
        createdAt = try c.decodeIfPresent(Date.self, forKey: .createdAt)
        endedAt = try c.decodeIfPresent(Date.self, forKey: .endedAt)
        workedSeconds = try c.decodeIfPresent(UInt64.self, forKey: .workedSeconds)
        waitedSeconds = try c.decodeIfPresent(UInt64.self, forKey: .waitedSeconds)
        approvalsAllowed = try c.decodeIfPresent(UInt32.self, forKey: .approvalsAllowed) ?? 0
        approvalsDenied = try c.decodeIfPresent(UInt32.self, forKey: .approvalsDenied) ?? 0
        pullRequest = try c.decodeIfPresent(Bool.self, forKey: .pullRequest) ?? false
    }
}

public struct UsageHistory: Codable, Sendable, Equatable {
    public var from: CalendarDay
    public var to: CalendarDay
    /// When Core began to record state changes; worked and waited times cover nothing earlier.
    public var timesSince: Date?
    public var entries: [UsageEntry]
    public var sessions: [UsageSession]
    enum CodingKeys: String, CodingKey { case from, to, timesSince = "times_since", entries, sessions }
    public init(from: CalendarDay, to: CalendarDay, timesSince: Date?, entries: [UsageEntry], sessions: [UsageSession]) {
        self.from = from; self.to = to; self.timesSince = timesSince; self.entries = entries; self.sessions = sessions
    }
    /// One element from a newer Core that this app cannot read is left out instead of hiding the whole report.
    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: CodingKeys.self)
        from = try c.decode(CalendarDay.self, forKey: .from)
        to = try c.decode(CalendarDay.self, forKey: .to)
        timesSince = try c.decodeIfPresent(Date.self, forKey: .timesSince)
        entries = (try c.decodeIfPresent([Lossy<UsageEntry>].self, forKey: .entries) ?? []).compactMap(\.value)
        sessions = (try c.decodeIfPresent([Lossy<UsageSession>].self, forKey: .sessions) ?? []).compactMap(\.value)
    }
}

// MARK: Machine

public enum MachinePeriod: String, Codable, Sendable, CaseIterable, Hashable { case hour, day }

/// A figure is nil when the system does not report it. Never estimated.
public struct Load: Codable, Sendable, Equatable {
    /// Share of the whole computer, 0 to 100.
    public var cpuPercent: Double?
    public var memoryBytes: UInt64?
    public var diskBytesPerSecond: Double?
    public var networkBytesPerSecond: Double?
    enum CodingKeys: String, CodingKey {
        case cpuPercent = "cpu_percent", memoryBytes = "memory_bytes"
        case diskBytesPerSecond = "disk_bytes_per_second", networkBytesPerSecond = "network_bytes_per_second"
    }
    public init(cpuPercent: Double? = nil, memoryBytes: UInt64? = nil, diskBytesPerSecond: Double? = nil, networkBytesPerSecond: Double? = nil) {
        self.cpuPercent = cpuPercent; self.memoryBytes = memoryBytes
        self.diskBytesPerSecond = diskBytesPerSecond; self.networkBytesPerSecond = networkBytesPerSecond
    }
}

public struct MachinePoint: Codable, Sendable, Equatable {
    public var at: Date
    public var total: Load
    public var sessions: [String: Load]
    public init(at: Date, total: Load, sessions: [String: Load] = [:]) { self.at = at; self.total = total; self.sessions = sessions }
    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: CodingKeys.self)
        at = try c.decode(Date.self, forKey: .at)
        total = try c.decodeIfPresent(Load.self, forKey: .total) ?? Load()
        sessions = try c.decodeIfPresent([String: Load].self, forKey: .sessions) ?? [:]
    }
}

public struct ProcessGroup: Codable, Sendable, Equatable {
    public var name: String
    public var count: UInt32
    public var cpuPercent: Double
    public var memoryBytes: UInt64
    enum CodingKeys: String, CodingKey { case name, count, cpuPercent = "cpu_percent", memoryBytes = "memory_bytes" }
    public init(name: String, count: UInt32, cpuPercent: Double, memoryBytes: UInt64) {
        self.name = name; self.count = count; self.cpuPercent = cpuPercent; self.memoryBytes = memoryBytes
    }
}

public struct MachineSession: Codable, Sendable, Equatable {
    public var sessionId: String
    /// Heaviest first, at most 8 groups.
    public var processes: [ProcessGroup]
    public var processCount: UInt32
    public var folderBytes: UInt64?
    enum CodingKeys: String, CodingKey { case sessionId = "session_id", processes, processCount = "process_count", folderBytes = "folder_bytes" }
    public init(sessionId: String, processes: [ProcessGroup], processCount: UInt32, folderBytes: UInt64?) {
        self.sessionId = sessionId; self.processes = processes; self.processCount = processCount; self.folderBytes = folderBytes
    }
    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: CodingKeys.self)
        sessionId = try c.decode(String.self, forKey: .sessionId)
        processes = try c.decodeIfPresent([ProcessGroup].self, forKey: .processes) ?? []
        processCount = try c.decodeIfPresent(UInt32.self, forKey: .processCount) ?? 0
        folderBytes = try c.decodeIfPresent(UInt64.self, forKey: .folderBytes)
    }
}

public struct MachineDay: Codable, Sendable, Equatable {
    public var since: Date
    public var busiestAt: Date
    public var busiestCpuPercent: Double
    public var peakMemoryBytes: UInt64
    public var agentsWrittenBytes: UInt64?
    enum CodingKeys: String, CodingKey {
        case since, busiestAt = "busiest_at", busiestCpuPercent = "busiest_cpu_percent"
        case peakMemoryBytes = "peak_memory_bytes", agentsWrittenBytes = "agents_written_bytes"
    }
    public init(since: Date, busiestAt: Date, busiestCpuPercent: Double, peakMemoryBytes: UInt64, agentsWrittenBytes: UInt64?) {
        self.since = since; self.busiestAt = busiestAt; self.busiestCpuPercent = busiestCpuPercent
        self.peakMemoryBytes = peakMemoryBytes; self.agentsWrittenBytes = agentsWrittenBytes
    }
}

public struct MachineStatus: Codable, Sendable, Equatable {
    public var cores: UInt32
    public var memoryTotalBytes: UInt64
    public var diskFreeBytes: UInt64?
    public var intervalSeconds: UInt32
    /// Oldest first; the last one is "now". Empty until the first sample.
    public var history: [MachinePoint]
    public var sessions: [MachineSession]
    public var today: MachineDay?
    enum CodingKeys: String, CodingKey {
        case cores, memoryTotalBytes = "memory_total_bytes", diskFreeBytes = "disk_free_bytes"
        case intervalSeconds = "interval_seconds", history, sessions, today
    }
    public init(cores: UInt32, memoryTotalBytes: UInt64, diskFreeBytes: UInt64?, intervalSeconds: UInt32,
                history: [MachinePoint], sessions: [MachineSession], today: MachineDay?) {
        self.cores = cores; self.memoryTotalBytes = memoryTotalBytes; self.diskFreeBytes = diskFreeBytes
        self.intervalSeconds = intervalSeconds; self.history = history; self.sessions = sessions; self.today = today
    }
    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: CodingKeys.self)
        cores = try c.decodeIfPresent(UInt32.self, forKey: .cores) ?? 0
        memoryTotalBytes = try c.decodeIfPresent(UInt64.self, forKey: .memoryTotalBytes) ?? 0
        diskFreeBytes = try c.decodeIfPresent(UInt64.self, forKey: .diskFreeBytes)
        intervalSeconds = try c.decodeIfPresent(UInt32.self, forKey: .intervalSeconds) ?? 10
        history = (try c.decodeIfPresent([Lossy<MachinePoint>].self, forKey: .history) ?? []).compactMap(\.value)
        sessions = (try c.decodeIfPresent([Lossy<MachineSession>].self, forKey: .sessions) ?? []).compactMap(\.value)
        today = try c.decodeIfPresent(MachineDay.self, forKey: .today)
    }
}

// MARK: Files of the AI tools

public enum ToolFileKind: String, Codable, Sendable, Hashable { case instructions, agent, command, settings }

public struct ToolFile: Codable, Sendable, Equatable, Identifiable, Hashable {
    public var id: String
    public var agent: AgentKind
    public var kind: ToolFileKind
    public var name: String
    public var path: String
    public var exists: Bool
    public var modifiedAt: Date?
    public var size: UInt64
    /// Why it cannot be read or saved, in the owner's words.
    public var problem: String?
    enum CodingKeys: String, CodingKey { case id, agent, kind, name, path, exists, modifiedAt = "modified_at", size, problem }
    public init(id: String, agent: AgentKind, kind: ToolFileKind, name: String, path: String, exists: Bool = true,
                modifiedAt: Date? = nil, size: UInt64 = 0, problem: String? = nil) {
        self.id = id; self.agent = agent; self.kind = kind; self.name = name; self.path = path
        self.exists = exists; self.modifiedAt = modifiedAt; self.size = size; self.problem = problem
    }
}

/// The content can hold secrets, so it never appears in a description or a log.
public struct ToolFileContent: Codable, Sendable, Equatable, CustomStringConvertible, CustomDebugStringConvertible {
    public var file: ToolFile
    public var content: String
    public var revision: String?
    public init(file: ToolFile, content: String, revision: String?) { self.file = file; self.content = content; self.revision = revision }
    public var description: String { "ToolFileContent(\(file.id), \(content.utf8.count) bytes)" }
    public var debugDescription: String { description }
}
