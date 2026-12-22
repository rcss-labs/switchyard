import Foundation

public enum UsageMetric: String, CaseIterable, Sendable { case cost, tokens }
/// What the "who took the most" list is grouped by. `agent` is the agent session; `tool` is Claude Code or Codex.
public enum UsageGrouping: String, CaseIterable, Sendable { case agent, tool, repository, model }
public enum UsageColumn: String, CaseIterable, Sendable { case agent, tool, repository, model, result, worked, waited, cost, tokens }

public struct UsageSort: Equatable, Sendable {
    public var column: UsageColumn
    public var ascending: Bool
    public init(column: UsageColumn, ascending: Bool) { self.column = column; self.ascending = ascending }
    public static let `default` = UsageSort(column: .cost, ascending: false)
}

public enum ModelName {
    public static let notAvailable = "Not available"

    /// "claude-opus-5-5" reads "Opus 5.5", "gpt-5-codex" reads "GPT-5 Codex". Anything else is shown as it is.
    public static func display(_ model: String?) -> String {
        guard let model, !model.isEmpty else { return notAvailable }
        func isDate(_ s: Substring) -> Bool { s.count == 8 && s.allSatisfy(\.isNumber) }
        func words(_ parts: [Substring]) -> String {
            var out: [String] = []
            var numbers: [Substring] = []
            func flush() { if !numbers.isEmpty { out.append(numbers.joined(separator: ".")); numbers = [] } }
            for p in parts where !isDate(p) {
                if p.allSatisfy(\.isNumber) { numbers.append(p) } else { flush(); out.append(p.prefix(1).uppercased() + p.dropFirst()) }
            }
            flush()
            return out.joined(separator: " ")
        }
        let parts = model.split(separator: "-")
        if model.hasPrefix("claude-"), parts.count > 1 { return words(Array(parts.dropFirst())) }
        if model.hasPrefix("gpt-"), parts.count > 1 {
            let rest = words(Array(parts.dropFirst()))
            guard let space = rest.firstIndex(of: " ") else { return "GPT-" + rest }
            return "GPT-" + rest[..<space] + rest[space...]
        }
        return model
    }
}

public struct UsageDay: Equatable, Identifiable, Sendable {
    public var id: CalendarDay { day }
    public let day: CalendarDay
    public let date: Date
    public internal(set) var cost: [AgentKind: Double] = [:]
    public internal(set) var tokens: [AgentKind: UInt64] = [:]

    /// One tool's figure, or both together when `tool` is nil.
    public func value(_ metric: UsageMetric, tool: AgentKind?) -> Double {
        func of(_ t: AgentKind) -> Double { metric == .cost ? cost[t] ?? 0 : Double(tokens[t] ?? 0) }
        return tool.map(of) ?? AgentKind.allCases.map(of).reduce(0, +)
    }
}

public struct UsageRow: Identifiable, Equatable, Sendable {
    public let id: String
    public let name: String
    public let tool: AgentKind
    public let repository: String?
    /// Models with recorded usage, the one that cost most first.
    public let models: [String]
    /// nil when the agent was discarded.
    public let state: SessionState?
    public let workedSeconds: UInt64?
    public let waitedSeconds: UInt64?
    /// nil when Core recorded no usage for the agent, or only for models without a price. Never 0 for unknown.
    public let cost: Double?
    public let tokens: UInt64?
    public let pullRequest: Bool
    public var repositoryLabel: String { repository ?? "Scratch" }
    /// "Opus 5.5", or "Opus 5.5 +1" when more than one model did the work.
    public var modelLabel: String {
        guard let first = models.first else { return ModelName.notAvailable }
        return ModelName.display(first) + (models.count > 1 ? " +\(models.count - 1)" : "")
    }
}

public struct UsageGroup: Identifiable, Equatable, Sendable {
    public var id: String { name }
    public let name: String
    /// Set when everything in the group was done by one tool, so the list can colour it.
    public let tool: AgentKind?
    public let value: Double
    /// Of the whole period, 0 to 1.
    public let share: Double
}

/// What the Usage screen shows, computed once from `usage.history`.
public struct UsageReport: Equatable, Sendable {
    public let days: [UsageDay]
    public let rows: [UsageRow]
    /// nil when no entry could give a figure: unknown, not 0.
    public let totalCost: Double?
    public let totalTokens: UInt64?
    /// nil when Core recorded no state change for any agent in the period.
    public let workedSeconds: UInt64?
    public let waitedSeconds: UInt64?
    public let unpricedModels: [String]
    public let timesSince: Date?
    /// False when Core returned no usage entries at all: the chart has nothing to plot.
    public let hasEntries: Bool
    private let knownToolCost: Set<AgentKind>
    private let knownToolTokens: Set<AgentKind>
    public let sessionCount: Int
    public let finishedCount: Int
    public let pullRequestCount: Int
    public let approvalsAnswered: Int
    public let approvalsDenied: Int
    public var costIsLowerBound: Bool { !unpricedModels.isEmpty }
    /// Nothing happened in the period.
    public var isEmpty: Bool { rows.isEmpty }

    public init(_ history: UsageHistory, calendar: Calendar = .current) {
        var byDay: [CalendarDay: UsageDay] = [:]
        var day = history.from
        var listed: [UsageDay] = []
        var guardCount = 0
        while day <= history.to, guardCount < 400 {
            let u = UsageDay(day: day, date: day.date(calendar: calendar))
            byDay[day] = u; listed.append(u)
            day = day.adding(days: 1, calendar: calendar); guardCount += 1
        }
        let sessions = Dictionary(history.sessions.map { ($0.id, $0) }, uniquingKeysWith: { a, _ in a })
        struct Sum { var cost: Double?, tokens: UInt64?, modelCost: [String: Double] = [:] }
        /// An entry made only of unpriced models says nothing about cost; its tokens are still real.
        func costKnown(_ u: TokenUsage) -> Bool { u.unpricedModels.isEmpty || u.estimatedCostUsd > 0 }
        var toolCost: Set<AgentKind> = [], toolTokens: Set<AgentKind> = []
        var anyCost = 0.0, anyTokens: UInt64 = 0, anyCostKnown = false
        var perSession: [String: Sum] = [:]
        var unpriced: [String] = []
        for e in history.entries {
            for m in e.usage.unpricedModels where !unpriced.contains(m) { unpriced.append(m) }
            let tokens = e.usage.inputTokens + e.usage.outputTokens
            var s = perSession[e.sessionId, default: Sum()]
            if costKnown(e.usage) { s.cost = (s.cost ?? 0) + e.usage.estimatedCostUsd; anyCost += e.usage.estimatedCostUsd; anyCostKnown = true }
            s.tokens = (s.tokens ?? 0) + tokens; anyTokens += tokens
            if let model = e.model { s.modelCost[model, default: 0] += e.usage.estimatedCostUsd }
            perSession[e.sessionId] = s
            if let tool = sessions[e.sessionId]?.agent {
                toolTokens.insert(tool)
                if costKnown(e.usage) { toolCost.insert(tool) }
            }
            if let tool = sessions[e.sessionId]?.agent, var d = byDay[e.day] {
                d.cost[tool, default: 0] += e.usage.estimatedCostUsd
                d.tokens[tool, default: 0] += tokens
                byDay[e.day] = d
            }
        }
        days = listed.map { byDay[$0.day] ?? $0 }
        rows = history.sessions.map { s in
            let sum = perSession[s.id] ?? Sum()
            let models = sum.modelCost.sorted { ($0.value, $1.key) > ($1.value, $0.key) }.map(\.key)
            return UsageRow(id: s.id, name: s.name, tool: s.agent, repository: s.repo, models: models, state: s.state,
                            workedSeconds: s.workedSeconds, waitedSeconds: s.waitedSeconds, cost: sum.cost, tokens: sum.tokens, pullRequest: s.pullRequest)
        }
        totalCost = anyCostKnown ? anyCost : nil
        totalTokens = history.entries.isEmpty ? nil : anyTokens
        hasEntries = !history.entries.isEmpty
        knownToolCost = toolCost; knownToolTokens = toolTokens
        func total(_ values: [UInt64?]) -> UInt64? { let known = values.compactMap { $0 }; return known.isEmpty ? nil : known.reduce(0, +) }
        workedSeconds = total(history.sessions.map(\.workedSeconds))
        waitedSeconds = total(history.sessions.map(\.waitedSeconds))
        unpricedModels = unpriced
        timesSince = history.timesSince
        sessionCount = history.sessions.count
        finishedCount = history.sessions.filter { $0.state == .done }.count
        pullRequestCount = history.sessions.filter(\.pullRequest).count
        approvalsAnswered = history.sessions.reduce(0) { $0 + Int($1.approvalsAllowed) + Int($1.approvalsDenied) }
        approvalsDenied = history.sessions.reduce(0) { $0 + Int($1.approvalsDenied) }
    }

    /// The period's figure for one tool, or both together when `tool` is nil. nil when no entry could give it.
    public func total(_ metric: UsageMetric, tool: AgentKind?) -> Double? {
        let known = metric == .cost ? knownToolCost : knownToolTokens
        if let tool { guard known.contains(tool) else { return nil } }
        else if metric == .cost ? totalCost == nil : totalTokens == nil { return nil }
        return days.reduce(0) { $0 + $1.value(metric, tool: tool) }
    }

    public func value(_ row: UsageRow, _ metric: UsageMetric) -> Double? { metric == .cost ? row.cost : row.tokens.map { Double($0) } }

    /// Biggest first, with its share of the period's total. Agents without a known figure are left out.
    public func groups(by grouping: UsageGrouping, metric: UsageMetric) -> [UsageGroup] {
        func key(_ r: UsageRow) -> String {
            switch grouping {
            case .agent: return r.name
            case .tool: return r.tool.displayName
            case .repository: return r.repositoryLabel
            case .model: return r.models.isEmpty ? ModelName.notAvailable : ModelName.display(r.models[0])
            }
        }
        let known = rows.filter { value($0, metric) != nil }
        let total = known.reduce(0) { $0 + (value($1, metric) ?? 0) }
        return Dictionary(grouping: known, by: key).map { name, members in
            let sum = members.reduce(0) { $0 + (value($1, metric) ?? 0) }
            let tools = Set(members.map(\.tool))
            return UsageGroup(name: name, tool: tools.count == 1 ? tools.first : nil, value: sum, share: total > 0 ? sum / total : 0)
        }.sorted { ($0.value, $1.name) > ($1.value, $0.name) }
    }

    public func rows(sortedBy sort: UsageSort) -> [UsageRow] {
        func number(_ r: UsageRow) -> Double? {
            switch sort.column {
            case .worked: return r.workedSeconds.map { Double($0) }
            case .waited: return r.waitedSeconds.map { Double($0) }
            case .cost: return r.cost
            case .tokens: return r.tokens.map { Double($0) }
            default: return nil
            }
        }
        func text(_ r: UsageRow) -> String {
            switch sort.column {
            case .agent: return r.name
            case .tool: return r.tool.displayName
            case .repository: return r.repositoryLabel
            case .model: return r.modelLabel
            case .result: return r.state?.title ?? "Discarded"
            default: return r.name
            }
        }
        let numeric: Set<UsageColumn> = [.worked, .waited, .cost, .tokens]
        return rows.sorted { a, b in
            if numeric.contains(sort.column) {
                switch (number(a), number(b)) {
                case (nil, nil): break
                case (nil, _): return false
                case (_, nil): return true
                case let (x?, y?): if x != y { return sort.ascending ? x < y : x > y }
                }
            } else {
                let c = text(a).localizedCaseInsensitiveCompare(text(b))
                if c != .orderedSame { return sort.ascending ? c == .orderedAscending : c == .orderedDescending }
            }
            return a.name.localizedCaseInsensitiveCompare(b.name) == .orderedAscending
        }
    }
}

extension AgentKind {
    /// How the tool is named on screen.
    public var displayName: String { self == .claude ? "Claude Code" : "Codex" }
}

extension SessionState {
    public var title: String {
        switch self {
        case .preparing: return "Preparing"
        case .planning: return "Planning"
        case .waitingOnMe: return "Waiting on me"
        case .running: return "Running"
        case .review: return "Review"
        case .done: return "Done"
        case .failed: return "Failed"
        }
    }
}
