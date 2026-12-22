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
    /// nil from an older Core, and until Core has looked at Docker for the first time: then nothing about Docker is shown.
    public var docker: DockerStatus?
    enum CodingKeys: String, CodingKey {
        case cores, memoryTotalBytes = "memory_total_bytes", diskFreeBytes = "disk_free_bytes"
        case intervalSeconds = "interval_seconds", history, sessions, today, docker
    }
    public init(cores: UInt32, memoryTotalBytes: UInt64, diskFreeBytes: UInt64?, intervalSeconds: UInt32,
                history: [MachinePoint], sessions: [MachineSession], today: MachineDay?, docker: DockerStatus? = nil) {
        self.docker = docker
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
        // Docker is a side matter: whatever is wrong with it must not hide the graphs.
        docker = (try? c.decodeIfPresent(DockerStatus.self, forKey: .docker)) ?? nil
    }
}

// MARK: Docker (docs/api.md, "Containers")

/// Text that comes from Docker, images or Compose files is shown as it is, but never with characters that move or hide text
/// (line breaks, terminal escapes, right-to-left overrides), and never longer than a line of any use.
func plainText(_ text: String) -> String {
    let kept = text.unicodeScalars.map { scalar -> Character in
        switch scalar.properties.generalCategory {
        case .control, .lineSeparator, .paragraphSeparator: return scalar == "\t" || scalar == "\n" || scalar == "\r" ? " " : "\u{FFFD}"
        case .format: return "\u{FFFD}"
        default: return Character(scalar)
        }
    }
    return String(String(kept).prefix(400))
}

public enum DockerState: String, Codable, Sendable, Equatable {
    case running
    case notInstalled = "not_installed"
    case notRunning = "not_running"
    case noAccess = "no_access"
    /// A state from a newer Core counts as "not running", as the contract says.
    public init(from decoder: Decoder) throws {
        let raw = (try? decoder.singleValueContainer().decode(String.self)) ?? ""
        self = DockerState(rawValue: raw) ?? .notRunning
    }
}

/// Docker on this computer. Everything but `state` is empty unless it is `running`.
public struct DockerStatus: Codable, Sendable, Equatable {
    public var state: DockerState
    /// What the engine calls itself, for example "Docker Desktop". Plain text.
    public var name: String?
    public var version: String?
    public var imagesBytes: UInt64?
    public var volumesBytes: UInt64?
    public var containers: [MachineContainer]
    enum CodingKeys: String, CodingKey { case state, name, version, imagesBytes = "images_bytes", volumesBytes = "volumes_bytes", containers }
    public init(state: DockerState, name: String? = nil, version: String? = nil, imagesBytes: UInt64? = nil, volumesBytes: UInt64? = nil,
                containers: [MachineContainer] = []) {
        self.state = state; self.name = name; self.version = version; self.imagesBytes = imagesBytes; self.volumesBytes = volumesBytes
        self.containers = containers
    }
    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: CodingKeys.self)
        state = (try? c.decodeIfPresent(DockerState.self, forKey: .state)) ?? .notRunning
        name = ((try? c.decodeIfPresent(String.self, forKey: .name)) ?? nil).map(plainText)
        version = ((try? c.decodeIfPresent(String.self, forKey: .version)) ?? nil).map(plainText)
        imagesBytes = (try? c.decodeIfPresent(UInt64.self, forKey: .imagesBytes)) ?? nil
        volumesBytes = (try? c.decodeIfPresent(UInt64.self, forKey: .volumesBytes)) ?? nil
        // A container that cannot be read, or has no way to be told from another, is left out; the rest stay.
        let all = (try? c.decodeIfPresent([Lossy<MachineContainer>].self, forKey: .containers))?.compactMap(\.value) ?? []
        containers = state == .running ? all.filter { !$0.id.isEmpty } : []
    }
    /// "Docker Desktop 29.3.1", or whatever part of it Core knows.
    public var engineText: String? {
        let parts = [name, version].compactMap { $0 }.filter { !$0.isEmpty }
        return parts.isEmpty ? nil : parts.joined(separator: " ")
    }
}

public enum ContainerRelation: String, Codable, Sendable, Equatable {
    /// Started from the agent's own folder, or using a folder inside it.
    case ownFolder = "own_folder"
    /// Started from the repository the agent works in, but not from the agent's own folder.
    case repository
    case none
    public init(from decoder: Decoder) throws {
        let raw = (try? decoder.singleValueContainer().decode(String.self)) ?? ""
        self = ContainerRelation(rawValue: raw) ?? .none
    }
}

public enum ContainerHealth: String, Codable, Sendable, Equatable {
    case healthy, starting, unhealthy
    /// It has no health check.
    case none
    public init(from decoder: Decoder) throws {
        let raw = (try? decoder.singleValueContainer().decode(String.self)) ?? ""
        self = ContainerHealth(rawValue: raw) ?? .none
    }
}

/// A running container. Every text in it comes from images and Compose files: show it as plain text only.
public struct MachineContainer: Codable, Sendable, Equatable, Identifiable {
    /// The first 12 characters of the container's id.
    public var id: String
    public var name: String
    public var image: String
    public var project: String?
    public var service: String?
    /// Core sets it exactly when `relation` is not `none`.
    public var sessionId: String?
    public var relation: ContainerRelation
    public var health: ContainerHealth
    /// Now; processor as a share of the whole computer. Any figure may be nil.
    public var load: Load
    /// nil when the container has no limit of its own.
    public var memoryLimitBytes: UInt64?
    /// Oldest first, one entry for each point of the machine's history; nil where it did not run or was not read.
    public var cpuHistory: [Double?]
    /// "8081 -> 8080"; only published ports.
    public var ports: [String]
    public var folder: String?
    /// "/on/this/computer -> /in/the/container"
    public var mounts: [String]
    public var volumes: [String]
    public var startedAt: Date?
    public var restarts: UInt32
    enum CodingKeys: String, CodingKey {
        case id, name, image, project, service, sessionId = "session_id", relation, health, load
        case memoryLimitBytes = "memory_limit_bytes", cpuHistory = "cpu_history", ports, folder, mounts, volumes
        case startedAt = "started_at", restarts
    }
    public init(id: String, name: String = "", image: String = "", project: String? = nil, service: String? = nil, sessionId: String? = nil,
                relation: ContainerRelation = .none, health: ContainerHealth = .none, load: Load = Load(), memoryLimitBytes: UInt64? = nil,
                cpuHistory: [Double?] = [], ports: [String] = [], folder: String? = nil, mounts: [String] = [], volumes: [String] = [],
                startedAt: Date? = nil, restarts: UInt32 = 0) {
        self.id = id; self.name = name; self.image = image; self.project = project; self.service = service; self.sessionId = sessionId
        self.relation = relation; self.health = health; self.load = load; self.memoryLimitBytes = memoryLimitBytes; self.cpuHistory = cpuHistory
        self.ports = ports; self.folder = folder; self.mounts = mounts; self.volumes = volumes; self.startedAt = startedAt; self.restarts = restarts
    }
    /// Every field may be missing or of a type this app does not know; a field that cannot be read counts as missing.
    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: CodingKeys.self)
        func text(_ key: CodingKeys) -> String? { ((try? c.decodeIfPresent(String.self, forKey: key)) ?? nil).map(plainText) }
        func list(_ key: CodingKeys) -> [String] { ((try? c.decodeIfPresent([String].self, forKey: key)) ?? []).map(plainText) }
        id = text(.id) ?? ""
        name = text(.name) ?? ""
        image = text(.image) ?? ""
        project = text(.project); service = text(.service)
        sessionId = text(.sessionId)
        relation = (try? c.decodeIfPresent(ContainerRelation.self, forKey: .relation)) ?? .none
        health = (try? c.decodeIfPresent(ContainerHealth.self, forKey: .health)) ?? .none
        load = (try? c.decodeIfPresent(Load.self, forKey: .load)) ?? Load()
        memoryLimitBytes = (try? c.decodeIfPresent(UInt64.self, forKey: .memoryLimitBytes)) ?? nil
        cpuHistory = (try? c.decodeIfPresent([Double?].self, forKey: .cpuHistory)) ?? []
        ports = list(.ports); folder = text(.folder); mounts = list(.mounts); volumes = list(.volumes)
        startedAt = (try? c.decodeIfPresent(Date.self, forKey: .startedAt)) ?? nil
        restarts = (try? c.decodeIfPresent(UInt32.self, forKey: .restarts)) ?? 0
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
