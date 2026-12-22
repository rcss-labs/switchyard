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

public struct UsageFigure: Equatable, Sendable {
    public let value: Double
    /// Part of the figure could not be priced, so the real one is higher.
    public let atLeast: Bool
    public init(value: Double, atLeast: Bool = false) { self.value = value; self.atLeast = atLeast }
}

public struct UsageDay: Equatable, Identifiable, Sendable {
    public var id: CalendarDay { day }
    public let day: CalendarDay
    public let date: Date
    public internal(set) var cost: [AgentKind: Double] = [:]
    public internal(set) var tokens: [AgentKind: UInt64] = [:]

    /// Tools with any entry that day, with a priced entry, and with an entry that had an unpriced model.
    var seen: Set<AgentKind> = [], costKnown: Set<AgentKind> = [], costPartial: Set<AgentKind> = []

    /// The day's figure for the legend. nil when entries exist but none could be priced (not $0.00);
    /// `atLeast` when part of the cost is missing. A tool with no entry that day really spent nothing.
    public func figure(_ metric: UsageMetric, tool: AgentKind?) -> UsageFigure? {
        let tools = tool.map { [$0] } ?? AgentKind.allCases
        let sum = value(metric, tool: tool)
        guard metric == .cost else { return UsageFigure(value: sum, atLeast: false) }
        let withEntries = tools.filter(seen.contains)
        if !withEntries.isEmpty, !withEntries.contains(where: costKnown.contains) { return nil }
        let missing = withEntries.contains { !costKnown.contains($0) || costPartial.contains($0) }
        return UsageFigure(value: sum, atLeast: missing)
    }

    /// One tool's figure, or both together when `tool` is nil.
    public func value(_ metric: UsageMetric, tool: AgentKind?) -> Double {
        func of(_ t: AgentKind) -> Double { metric == .cost ? cost[t] ?? 0 : Double(tokens[t] ?? 0) }
        return tool.map(of) ?? AgentKind.allCases.map(of).reduce(0, +)
    }
}

public struct UsageRow: Identifiable, Equatable, Sendable {
    public let id: String
    public let name: String
    /// nil when Core no longer knows the agent (it was deleted before the upgrade).
    public let tool: AgentKind?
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
    public var toolName: String { tool?.displayName ?? ModelName.notAvailable }
    /// "Opus 5.5", or "Opus 5.5 +1" when more than one model did the work.
    public var modelLabel: String {
        guard let first = models.first else { return ModelName.notAvailable }
        return ModelName.display(first) + (models.count > 1 ? " +\(models.count - 1)" : "")
    }
}

public struct UsageGroup: Identifiable, Equatable, Sendable {
    /// The agent's id when grouped by agent (two agents may share a name), else the name.
    public let id: String
    public let name: String
    /// Set when everything in the group was done by one tool, so the list can colour it.
    public let tool: AgentKind?
    public let value: Double
    /// Of the whole period, 0 to 1.
    public let share: Double
}

/// What one model did in the period; `cost` is nil when none of its entries could be priced.
struct ModelSum: Equatable, Sendable { var cost: Double?, tokens: UInt64 = 0, tools: Set<AgentKind> = [] }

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
    private let modelSums: [String: ModelSum]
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
        // Per model, from the entries themselves: a session's cost is not given to the model that cost it most.
        var perModel: [String: ModelSum] = [:]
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
            if let session = sessions[e.sessionId] {
                var m = perModel[ModelName.display(e.model), default: ModelSum()]
                if costKnown(e.usage) { m.cost = (m.cost ?? 0) + e.usage.estimatedCostUsd }
                m.tokens += tokens
                if let tool = session.agent { m.tools.insert(tool) }
                perModel[ModelName.display(e.model)] = m
            }
            perSession[e.sessionId] = s
            if let tool = sessions[e.sessionId]?.agent {
                toolTokens.insert(tool)
                if costKnown(e.usage) { toolCost.insert(tool) }
            }
            if let tool = sessions[e.sessionId]?.agent, var d = byDay[e.day] {
                d.cost[tool, default: 0] += e.usage.estimatedCostUsd
                d.tokens[tool, default: 0] += tokens
                d.seen.insert(tool)
                if costKnown(e.usage) { d.costKnown.insert(tool) }
                if !e.usage.unpricedModels.isEmpty { d.costPartial.insert(tool) }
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
        modelSums = perModel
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
        guard tool != nil else { return metric == .cost ? totalCost : totalTokens.map { Double($0) } }
        return days.reduce(0) { $0 + $1.value(metric, tool: tool) }
    }

    public func value(_ row: UsageRow, _ metric: UsageMetric) -> Double? { metric == .cost ? row.cost : row.tokens.map { Double($0) } }

    /// Biggest first, with its share of the period's total. Agents without a known figure are left out.
    public func groups(by grouping: UsageGrouping, metric: UsageMetric) -> [UsageGroup] {
        func group(id: String, name: String, value: Double, tools: Set<AgentKind>, total: Double) -> UsageGroup {
            UsageGroup(id: id, name: name, tool: tools.count == 1 ? tools.first : nil, value: value, share: total > 0 ? value / total : 0)
        }
        func ordered(_ groups: [UsageGroup]) -> [UsageGroup] { groups.sorted { ($0.value, $1.name, $1.id) > ($1.value, $0.name, $0.id) } }
        if grouping == .model {
            let known = modelSums.compactMap { name, m -> (String, Double, Set<AgentKind>)? in
                let v = metric == .cost ? m.cost : Double(m.tokens)
                return v.map { (name, $0, m.tools) }
            }
            let total = known.reduce(0) { $0 + $1.1 }
            return ordered(known.map { group(id: $0.0, name: $0.0, value: $0.1, tools: $0.2, total: total) })
        }
        let known = rows.filter { value($0, metric) != nil }
        let total = known.reduce(0) { $0 + (value($1, metric) ?? 0) }
        if grouping == .agent {
            return ordered(known.map { group(id: $0.id, name: $0.name, value: value($0, metric) ?? 0, tools: $0.tool.map { [$0] } ?? [], total: total) })
        }
        func key(_ r: UsageRow) -> String { grouping == .tool ? r.toolName : r.repositoryLabel }
        return ordered(Dictionary(grouping: known, by: key).map { name, members in
            group(id: name, name: name, value: members.reduce(0) { $0 + (value($1, metric) ?? 0) }, tools: Set(members.compactMap(\.tool)), total: total)
        })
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
            case .tool: return r.toolName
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
