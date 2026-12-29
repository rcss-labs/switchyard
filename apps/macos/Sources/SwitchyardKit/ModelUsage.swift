import Foundation

/// What one model did in a period, from the entries Core records per agent, day and model.
public struct ModelUsage: Identifiable, Equatable, Sendable {
    public struct AgentShare: Identifiable, Equatable, Sendable {
        public let id: String
        public let name: String
        /// nil when no price is known for what this agent ran: unknown, never zero.
        public let cost: Double?
        /// Input and output, as everywhere else on the screen.
        public let tokens: UInt64
    }
    public struct Day: Identifiable, Equatable, Sendable {
        public var id: Date { date }
        public let date: Date
        /// 0 on a day without entries, and for a model without a price.
        public let cost: Double
        public let tokens: UInt64
    }

    /// The name on screen; two dated versions of one model are one.
    public var id: String { name }
    public let name: String
    /// The tool the agents that used it belong to, when all of them belong to one.
    public let tool: AgentKind?
    /// More than one tool used it.
    public let usedByBothTools: Bool
    /// nil when no price is known for it.
    public let cost: Double?
    /// Part of what it did could not be priced, so the real cost is higher.
    public let costIsLowerBound: Bool
    public let input: UInt64, output: UInt64, cacheRead: UInt64, cacheWrite: UInt64
    public let agents: [AgentShare]
    public let days: [Day]
    /// The same length of time just before; nil when it did nothing then, or when part of it could not be priced.
    public let previousCost: Double?

    /// Input and output: the figure the rest of the screen calls tokens.
    public var tokens: UInt64 { input + output }
    /// Everything it was given or wrote, cache included.
    public var allTokens: UInt64 { input + output + cacheRead + cacheWrite }
    /// Of everything the model read, how much came from the cache.
    public var cacheShare: Double? {
        let read = input + cacheRead + cacheWrite
        return read > 0 ? Double(cacheRead) / Double(read) : nil
    }
    public var costPerAgent: Double? { cost.flatMap { agents.isEmpty ? nil : $0 / Double(agents.count) } }
}

/// All models of a period, and the totals the figures at the top need.
public struct ModelReport: Equatable, Sendable {
    public let models: [ModelUsage]
    /// What all models cost in the period before; nil when nothing was recorded then, or part of it could not be priced.
    public let previousCost: Double?
    /// Of the models that have a price.
    public let totalCost: Double
    /// Input and output.
    public let totalTokens: UInt64

    public func model(_ name: String?) -> ModelUsage? { models.first { $0.name == name } }
    public var cacheShare: Double? {
        let read = models.reduce(UInt64(0)) { $0 + $1.input + $1.cacheRead + $1.cacheWrite }
        return read > 0 ? Double(models.reduce(UInt64(0)) { $0 + $1.cacheRead }) / Double(read) : nil
    }

    /// One name for entries that name no model, however Core spells it.
    static func name(of model: String?) -> String {
        guard let model, !model.isEmpty, model != "<unknown>" else { return ModelName.notAvailable }
        return ModelName.display(model)
    }

    /// `history` should cover twice `days`; its first half is only compared with. With less, there is no comparison.
    public init(_ history: UsageHistory, days: Int, calendar: Calendar = .current) {
        let first = history.to.adding(days: -(days - 1), calendar: calendar)
        let previousFirst = first.adding(days: -days, calendar: calendar)
        let hasPrevious = history.from <= previousFirst
        let names = Dictionary(history.sessions.map { ($0.id, $0) }, uniquingKeysWith: { a, _ in a })
        var allDays: [CalendarDay] = []
        var d = first
        while d <= history.to, allDays.count < 400 { allDays.append(d); d = d.adding(days: 1, calendar: calendar) }

        func tokens(_ e: UsageEntry) -> UInt64 { e.usage.inputTokens + e.usage.outputTokens }
        /// An entry of a model without a price says nothing about cost; its tokens are still real.
        func costKnown(_ e: UsageEntry) -> Bool { e.usage.unpricedModels.isEmpty || e.usage.estimatedCostUsd > 0 }
        func cost(_ entries: [UsageEntry]) -> Double? {
            let known = entries.filter(costKnown)
            return known.isEmpty ? nil : known.reduce(0) { $0 + $1.usage.estimatedCostUsd }
        }
        /// The cost of the period before, only when all of it could be priced and something was spent.
        func earlier(_ entries: [UsageEntry]) -> Double? {
            guard !entries.isEmpty, entries.allSatisfy(costKnown) else { return nil }
            let total = entries.reduce(0) { $0 + $1.usage.estimatedCostUsd }
            return total > 0 ? total : nil
        }

        let now = history.entries.filter { $0.day >= first && $0.day <= history.to }
        let before = hasPrevious ? history.entries.filter { $0.day >= previousFirst && $0.day < first } : []
        let earlierByModel = Dictionary(grouping: before) { Self.name(of: $0.model) }.mapValues(earlier)

        models = Dictionary(grouping: now) { Self.name(of: $0.model) }.map { name, entries in
            func sum(_ key: KeyPath<TokenUsage, UInt64>) -> UInt64 { entries.reduce(0) { $0 + $1.usage[keyPath: key] } }
            let byDay = Dictionary(grouping: entries, by: \.day)
            let agents = Dictionary(grouping: entries, by: \.sessionId).map { id, e in
                ModelUsage.AgentShare(id: id, name: names[id]?.name ?? UsageSession.deletedName, cost: cost(e), tokens: e.reduce(0) { $0 + tokens($1) })
            }.sorted { ($0.cost ?? 0, $1.id) > ($1.cost ?? 0, $0.id) }
            let tools = Set(entries.compactMap { $0.agent ?? names[$0.sessionId]?.agent })
            let known = entries.filter(costKnown)
            return ModelUsage(name: name, tool: tools.count == 1 ? tools.first : nil, usedByBothTools: tools.count > 1,
                              cost: cost(entries), costIsLowerBound: !known.isEmpty && known.count < entries.count,
                              input: sum(\.inputTokens), output: sum(\.outputTokens), cacheRead: sum(\.cacheReadTokens), cacheWrite: sum(\.cacheWriteTokens),
                              agents: agents,
                              days: allDays.map { day in
                                  let e = byDay[day] ?? []
                                  return ModelUsage.Day(date: day.date(calendar: calendar), cost: cost(e) ?? 0, tokens: e.reduce(0) { $0 + tokens($1) })
                              },
                              previousCost: earlierByModel[name] ?? nil)
        }.sorted { ($0.cost ?? 0, $0.tokens, $1.name) > ($1.cost ?? 0, $1.tokens, $0.name) }
        previousCost = earlier(before)
        totalCost = models.reduce(0) { $0 + ($1.cost ?? 0) }
        totalTokens = models.reduce(0) { $0 + $1.tokens }
    }
}

public enum UsageComparison {
    /// "18% more than before", or nil when there is nothing sound to compare with.
    public static func text(now: Double?, before: Double?) -> String? {
        guard let now, let before, before > 0 else { return nil }
        let change = Int(((now - before) / before * 100).rounded())
        return change == 0 ? "same as before" : "\(abs(change))% \(change > 0 ? "more" : "less") than before"
    }
}
