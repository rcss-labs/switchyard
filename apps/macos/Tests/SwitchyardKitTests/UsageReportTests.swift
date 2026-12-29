import Foundation
import Testing
@testable import SwitchyardKit

private let cal: Calendar = { var c = Calendar(identifier: .gregorian); c.timeZone = TimeZone(identifier: "UTC")!; return c }()
private func day(_ d: Int) -> CalendarDay { CalendarDay(year: 2026, month: 12, day: d) }
private func usage(_ i: UInt64, _ o: UInt64, _ cost: Double, unpriced: [String] = []) -> TokenUsage {
    var u = TokenUsage(); u.inputTokens = i; u.outputTokens = o; u.cacheReadTokens = 999; u.estimatedCostUsd = cost; u.unpricedModels = unpriced; return u
}
private func session(_ id: String, _ agent: AgentKind = .claude, repo: String? = "infra", state: SessionState? = .running,
                     worked: UInt64? = 3600, waited: UInt64? = 600, pr: Bool = false) -> UsageSession {
    UsageSession(id: id, name: "Agent \(id)", agent: agent, repo: repo, state: state, createdAt: Date(timeIntervalSince1970: 0), endedAt: nil,
                 workedSeconds: worked, waitedSeconds: waited, pullRequest: pr)
}
private func history(from: Int = 20, to: Int = 22, entries: [UsageEntry], sessions: [UsageSession], since: Date? = nil) -> UsageHistory {
    UsageHistory(from: day(from), to: day(to), timesSince: since, entries: entries, sessions: sessions)
}
private func entry(_ d: Int, _ s: String, _ model: String?, _ u: TokenUsage) -> UsageEntry { UsageEntry(day: day(d), sessionId: s, model: model, usage: u) }

@Suite struct UsageReportTests {
    @Test func everyDayOfThePeriodIsPresentEvenWithoutEntries() {
        let r = UsageReport(history(entries: [entry(22, "a", "claude-opus-5-5", usage(10, 5, 1.5))], sessions: [session("a")]), calendar: cal)
        #expect(r.days.map(\.day) == [day(20), day(21), day(22)])
        #expect(r.days[0].value(.cost, tool: nil) == 0)
        #expect(r.days[2].value(.cost, tool: .claude) == 1.5)
        #expect(r.days[2].value(.cost, tool: .codex) == 0)
    }

    @Test func totalsCountInputAndOutputTokensOnly() {
        let r = UsageReport(history(entries: [entry(21, "a", "m", usage(10, 5, 1)), entry(22, "b", "m", usage(100, 50, 2))],
                                    sessions: [session("a"), session("b", .codex)]), calendar: cal)
        #expect(r.totalCost == 3)
        #expect(r.totalTokens == 165)
        #expect(r.days[2].value(.tokens, tool: .codex) == 150)
    }

    @Test func entriesOfOneSessionAreSummedAcrossModelsAndDays() {
        let r = UsageReport(history(entries: [entry(21, "a", "claude-opus-5-5", usage(10, 0, 4)), entry(22, "a", "claude-opus-5-5", usage(10, 0, 4)), entry(22, "a", nil, usage(1, 0, 1))],
                                    sessions: [session("a")]), calendar: cal)
        #expect(r.rows.count == 1)
        #expect(r.rows[0].cost == 9 && r.rows[0].tokens == 21)
        #expect(r.rows[0].models == ["claude-opus-5-5"], "a day without a recorded model adds no model name")
    }

    @Test func groupsByToolModelRepositoryAndSession() {
        let r = UsageReport(history(entries: [entry(22, "a", "claude-opus-5-5", usage(0, 10, 6)), entry(22, "b", "gpt-5-codex", usage(0, 30, 3)), entry(22, "c", nil, usage(0, 20, 1))],
                                    sessions: [session("a", .claude, repo: "infra"), session("b", .codex, repo: "ci"), session("c", .claude, repo: nil)]), calendar: cal)
        let byTool = r.groups(by: .tool, metric: .cost)
        #expect(byTool.map(\.name) == ["Claude Code", "Codex"] && byTool[0].value == 7)
        #expect(abs(byTool[0].share - 0.7) < 1e-9)
        #expect(r.groups(by: .model, metric: .cost).map(\.name) == ["Opus 5.5", "GPT-5 Codex", "Not available"])
        #expect(r.groups(by: .repository, metric: .tokens).map(\.name) == ["ci", "Scratch", "infra"], "by tokens: 30, 20, 10")
        #expect(r.groups(by: .agent, metric: .cost).map(\.name) == ["Agent a", "Agent b", "Agent c"])
        #expect(r.groups(by: .agent, metric: .cost)[0].tool == .claude)
    }

    /// An agent that switched engines: each entry is shown under the engine that made it, not under the session's current one.
    @Test func usageOfASwitchedAgentIsShownUnderEachEngine() {
        var claudeEntry = entry(22, "a", "claude-opus-5-5", usage(0, 10, 6))
        claudeEntry.agent = .claude
        var codexEntry = entry(22, "a", "gpt-5-codex", usage(0, 30, 3))
        codexEntry.agent = .codex
        let r = UsageReport(history(entries: [claudeEntry, codexEntry], sessions: [session("a", .codex)]), calendar: cal)
        let byTool = r.groups(by: .tool, metric: .cost)
        #expect(byTool.map(\.name) == ["Claude Code", "Codex"])
        #expect(byTool.map(\.value) == [6, 3])
    }

    @Test func theToolListKeepsAKnownZeroAndTheNamesOfUnknownKinds() throws {
        var other = entry(22, "a", "z-1", usage(0, 30, 2))
        other.agent = try #require(AgentKind(rawValue: "zed"))
        var free = entry(22, "a", "gpt-5-codex", usage(0, 10, 0))
        free.agent = .codex
        var unpriced = entry(22, "a", "x", usage(0, 5, 0, unpriced: ["x"]))
        unpriced.agent = .openCode
        let r = UsageReport(history(entries: [other, free, unpriced], sessions: [session("a", .claude)]), calendar: cal)
        #expect(r.groups(by: .tool, metric: .cost).map(\.name) == ["zed", "Codex"])
        #expect(r.groups(by: .tool, metric: .tokens).map(\.name) == ["zed", "Codex", "OpenCode"])
    }

    @Test func workedAndWaitedAreNotAvailableWhenNothingWasRecorded() {
        let none = UsageReport(history(entries: [], sessions: [session("a", worked: nil, waited: nil)]), calendar: cal)
        #expect(none.workedSeconds == nil && none.waitedSeconds == nil)
        let some = UsageReport(history(entries: [], sessions: [session("a", worked: nil, waited: nil), session("b", worked: 100, waited: 0)]), calendar: cal)
        #expect(some.workedSeconds == 100 && some.waitedSeconds == 0, "zero is a real figure, null is not")
    }

    @Test func costIsALowerBoundWhenAModelHasNoPrice() {
        let priced = UsageReport(history(entries: [entry(22, "a", "m", usage(1, 1, 1))], sessions: [session("a")]), calendar: cal)
        #expect(!priced.costIsLowerBound && priced.unpricedModels.isEmpty)
        let unpriced = UsageReport(history(entries: [entry(22, "a", "m", usage(1, 1, 1, unpriced: ["codex-next"]))], sessions: [session("a")]), calendar: cal)
        #expect(unpriced.costIsLowerBound && unpriced.unpricedModels == ["codex-next"])
    }

    @Test func factsCountWhatWasDone() {
        let r = UsageReport(history(entries: [], sessions: [session("a", state: .done, pr: true), session("b", state: .running), session("c", state: nil, pr: true)]), calendar: cal)
        #expect(r.finishedCount == 1 && r.pullRequestCount == 2)
        #expect(r.sessionCount == 3)
    }

    @Test func sortsByTheChosenColumnWithMissingFiguresLast() {
        let r = UsageReport(history(entries: [entry(22, "a", "m", usage(1, 1, 5)), entry(22, "b", "m", usage(1, 1, 9)), entry(22, "c", "m", usage(1, 1, 1))],
                                    sessions: [session("a", worked: 10), session("b", worked: nil), session("c", worked: 30)]), calendar: cal)
        #expect(r.rows(sortedBy: UsageSort(column: .cost, ascending: false)).map(\.id) == ["b", "a", "c"])
        #expect(r.rows(sortedBy: UsageSort(column: .worked, ascending: false)).map(\.id) == ["c", "a", "b"])
        #expect(r.rows(sortedBy: UsageSort(column: .worked, ascending: true)).map(\.id) == ["a", "c", "b"])
        #expect(r.rows(sortedBy: UsageSort(column: .agent, ascending: true)).map(\.id) == ["a", "b", "c"])
    }

    @Test func anyNumberOfSessionsWorks() {
        let none = UsageReport(history(entries: [], sessions: []), calendar: cal)
        #expect(none.rows.isEmpty && none.isEmpty && none.totalCost == nil)
        let many = (0..<75).map { session("s\($0)") }
        let big = UsageReport(history(entries: many.map { entry(22, $0.id, "m", usage(1, 1, 1)) }, sessions: many), calendar: cal)
        #expect(big.rows.count == 75 && !big.isEmpty && big.totalCost == 75)
    }

    @Test func modelNamesReadAsPeopleSayThem() {
        #expect(ModelName.display("claude-opus-5-5") == "Opus 5.5")
        #expect(ModelName.display("claude-sonnet-4-20250514") == "Sonnet 4")
        #expect(ModelName.display("claude-haiku-5-5") == "Haiku 5.5")
        #expect(ModelName.display("gpt-5-codex") == "GPT-5 Codex")
        #expect(ModelName.display("some-other-model") == "some-other-model")
        #expect(ModelName.display(nil) == "Not available")
    }

    // MARK: an unknown figure is "not available", never 0

    private func sample() -> UsageReport {
        UsageReport(history(entries: [entry(22, "a", "m", usage(10, 5, 2)), entry(21, "z", "m", usage(0, 0, 0))],
                            sessions: [session("a", .claude), session("b", .codex), session("z", .claude)]), calendar: cal)
    }

    @Test func anAgentWithoutEntriesHasNoCostOrTokensButRealZeroStaysZero() {
        let r = sample()
        let b = r.rows.first { $0.id == "b" }!, z = r.rows.first { $0.id == "z" }!
        #expect(b.cost == nil && b.tokens == nil)
        #expect(z.cost == 0 && z.tokens == 0)
    }

    @Test func periodTotalsAreUnknownWithoutEntriesAndKnownWithRealZeros() {
        let none = UsageReport(history(entries: [], sessions: [session("a")]), calendar: cal)
        #expect(none.totalCost == nil && none.totalTokens == nil && !none.hasEntries)
        #expect(none.total(.cost, tool: .claude) == nil && none.total(.tokens, tool: nil) == nil)
        let zero = UsageReport(history(entries: [entry(22, "a", "m", usage(0, 0, 0))], sessions: [session("a")]), calendar: cal)
        #expect(zero.totalCost == 0 && zero.totalTokens == 0 && zero.hasEntries)
    }

    @Test func eachToolsTotalIsUnknownWhenNoEntryBelongsToIt() {
        let r = sample()
        #expect(r.total(.cost, tool: .claude) == 2 && r.total(.tokens, tool: .claude) == 15)
        #expect(r.total(.cost, tool: .codex) == nil && r.total(.tokens, tool: .codex) == nil)
        #expect(r.total(.cost, tool: nil) == 2)
    }

    @Test func unknownFiguresSortAfterEveryKnownValueInBothDirections() {
        let r = sample()
        for metric in [UsageColumn.cost, .tokens] {
            #expect(r.rows(sortedBy: UsageSort(column: metric, ascending: false)).map(\.id) == ["a", "z", "b"])
            #expect(r.rows(sortedBy: UsageSort(column: metric, ascending: true)).map(\.id) == ["z", "a", "b"])
        }
    }

    @Test func whoTookTheMostLeavesOutAgentsWithoutUsage() {
        let r = sample()
        let byAgent = r.groups(by: .agent, metric: .cost)
        #expect(byAgent.map(\.name) == ["Agent a", "Agent z"])
        #expect(byAgent[0].share == 1 && byAgent[1].share == 0)
        let none = UsageReport(history(entries: [], sessions: [session("a")]), calendar: cal)
        #expect(none.groups(by: .agent, metric: .cost).isEmpty && none.groups(by: .tool, metric: .tokens).isEmpty)
    }

    @Test func aCostMadeOnlyOfUnpricedModelsIsUnknownButItsTokensAreKnown() {
        let only = UsageReport(history(entries: [entry(22, "a", "x", usage(7, 3, 0, unpriced: ["x"]))], sessions: [session("a")]), calendar: cal)
        #expect(only.totalCost == nil && only.totalTokens == 10)
        #expect(only.rows[0].cost == nil && only.rows[0].tokens == 10)
        #expect(only.total(.cost, tool: .claude) == nil && only.total(.tokens, tool: .claude) == 10)
        let mixed = UsageReport(history(entries: [entry(22, "a", "x", usage(7, 3, 0, unpriced: ["x"])), entry(21, "a", "m", usage(1, 1, 4))], sessions: [session("a")]), calendar: cal)
        #expect(mixed.totalCost == 4 && mixed.rows[0].cost == 4 && mixed.costIsLowerBound)
    }
    @Test func aDayOfOnlyUnpricedModelsIsNotAvailableAndAPartlyPricedDayIsAtLeast() {
        let r = UsageReport(history(entries: [
            entry(20, "a", "x", usage(7, 3, 0, unpriced: ["x"])),
            entry(21, "a", "x", usage(7, 3, 0, unpriced: ["x"])), entry(21, "a", "m", usage(1, 1, 4)),
            entry(22, "a", "m", usage(1, 1, 2)),
        ], sessions: [session("a")]), calendar: cal)
        #expect(r.days[0].figure(.cost, tool: .claude) == nil, "only unpriced: unknown, not $0.00")
        #expect(r.days[0].figure(.cost, tool: nil) == nil)
        #expect(r.days[0].figure(.tokens, tool: .claude) == UsageFigure(value: 10, atLeast: false))
        #expect(r.days[1].figure(.cost, tool: .claude) == UsageFigure(value: 4, atLeast: true))
        #expect(r.days[1].figure(.cost, tool: nil) == UsageFigure(value: 4, atLeast: true))
        #expect(r.days[2].figure(.cost, tool: .claude) == UsageFigure(value: 2, atLeast: false))
        #expect(r.days[2].figure(.cost, tool: .codex) == UsageFigure(value: 0, atLeast: false), "no entry that day: nothing was spent")
    }

    @Test func aSessionWithTwoModelsSplitsItsCostBetweenThem() {
        let r = UsageReport(history(entries: [
            entry(22, "a", "claude-opus-5-5", usage(10, 0, 1)), entry(22, "a", "claude-sonnet-5-5", usage(30, 0, 9)),
            entry(22, "b", "claude-opus-5-5", usage(5, 0, 2)),
        ], sessions: [session("a"), session("b")]), calendar: cal)
        let byModel = r.groups(by: .model, metric: .cost)
        #expect(byModel.map(\.name) == ["Sonnet 5.5", "Opus 5.5"])
        #expect(byModel.map(\.value) == [9, 3])
        #expect(r.groups(by: .model, metric: .tokens).map(\.value) == [30, 15])
    }

    @Test func twoAgentsWithOneNameAreTwoGroups() {
        func named(_ id: String) -> UsageSession {
            var s = session(id); s.name = "fix build"; return s
        }
        let r = UsageReport(history(entries: [entry(22, "a", "m", usage(1, 1, 1)), entry(22, "b", "m", usage(1, 1, 3))],
                                    sessions: [named("a"), named("b")]), calendar: cal)
        let groups = r.groups(by: .agent, metric: .cost)
        #expect(groups.map(\.value) == [3, 1] && Set(groups.map(\.id)).count == 2)
    }

    @Test func anAgentDeletedBeforeTheUpgradeIsStillListedWithAPlainName() throws {
        let json = """
        {"from":"2026-12-22","to":"2026-12-22","times_since":null,
         "entries":[{"day":"2026-12-22","session_id":"gone","model":"claude-opus-5-5","usage":{"input_tokens":4,"output_tokens":1,"estimated_cost_usd":2.0}}],
         "sessions":[{"id":"gone","name":null,"agent":null,"repo":null,"state":null,"created_at":null,"ended_at":null,"worked_seconds":null,"waited_seconds":null},
                     {"id":"bare"}]}
        """
        let h = try CoreJSON.decoder.decode(UsageHistory.self, from: Data(json.utf8))
        #expect(h.sessions.map(\.id) == ["gone", "bare"])
        let r = UsageReport(h, calendar: cal)
        #expect(r.rows[0].name == "Deleted agent" && r.rows[0].tool == nil && r.rows[0].cost == 2)
        #expect(r.groups(by: .tool, metric: .cost).map(\.name) == ["Deleted agents"])
    }
    /// "a" is Claude, "n" is listed with no tool, "u" is not listed at all.
    private func withDeleted(unpriced: Bool = false) -> UsageReport {
        UsageReport(history(entries: [
            entry(21, "a", "claude-opus-5-5", usage(10, 0, 4)),
            entry(21, "n", "claude-opus-5-5", usage(20, 0, 3)),
            entry(22, "u", "claude-sonnet-5-5", usage(30, 0, 5)),
            entry(22, "n", "m", unpriced ? usage(1, 1, 0, unpriced: ["m"]) : usage(1, 1, 1)),
        ], sessions: [session("a"), session("n", repo: nil)].map { var x = $0; if x.id == "n" { x.agent = nil; x.name = "Deleted agent" }; return x }), calendar: cal)
    }

    @Test func theBarsOfEveryBucketAddUpToThePeriodTotal() {
        let r = withDeleted()
        #expect(r.buckets == [.claude, .codex, .deleted])
        for metric in [UsageMetric.cost, .tokens] {
            let sum = r.days.reduce(0.0) { acc, d in acc + UsageBucket.allCases.map { d.value(metric, bucket: $0) }.reduce(0, +) }
            #expect(sum == r.total(metric, tool: nil), "\(metric)")
        }
        #expect(r.days[1].figure(.cost, bucket: .deleted) == UsageFigure(value: 3))
        #expect(r.days[2].figure(.cost, bucket: .deleted) == UsageFigure(value: 6))
        #expect(UsageReport(history(entries: [entry(22, "a", "m", usage(1, 1, 1))], sessions: [session("a")]), calendar: cal).buckets == [.claude, .codex])
    }

    @Test func deletedAgentsAreCountedInEveryGrouping() {
        let r = withDeleted()
        #expect(r.groups(by: .tool, metric: .cost).map(\.name) == ["Deleted agents", "Claude Code"])
        #expect(r.groups(by: .tool, metric: .cost).map(\.value) == [9, 4])
        #expect(r.groups(by: .repository, metric: .cost).map(\.name) == ["Deleted agents", "infra"])
        #expect(r.groups(by: .model, metric: .cost).map(\.value).reduce(0, +) == 13, "the unlisted session counts in the model grouping")
        #expect(Set(r.groups(by: .agent, metric: .cost).map(\.id)) == ["a", "n", "u"])
        let scratch = UsageReport(history(entries: [entry(22, "a", "m", usage(1, 1, 1))], sessions: [session("a", repo: nil)]), calendar: cal)
        #expect(scratch.groups(by: .repository, metric: .cost).map(\.name) == ["Scratch"])
    }

    @Test func theLegendTotalSaysAtLeastWhenPartIsUnpriced() {
        let r = withDeleted(unpriced: true)
        #expect(r.totalFigure(.cost, bucket: .deleted) == UsageFigure(value: 8, atLeast: true))
        #expect(r.totalFigure(.cost, bucket: .claude) == UsageFigure(value: 4))
        #expect(r.totalFigure(.cost, bucket: .codex) == nil)
        #expect(r.totalFigure(.cost, bucket: nil) == UsageFigure(value: 12, atLeast: true))
    }
}

/// OpenCode's usage is its own bucket, named as OpenCode names itself, with the note on how it counts.
@Suite struct UsageOpenCodeTests {
    private let openCode = AgentKind(rawValue: "opencode")!

    @Test func openCodeHasItsOwnBucketAndItsNote() {
        let r = UsageReport(history(entries: [entry(21, "o", "anthropic/claude-sonnet-5-5", usage(10, 0, 4))], sessions: [session("o", openCode)]), calendar: cal)
        #expect(r.buckets.contains(.opencode) && UsageBucket.opencode.label == "OpenCode")
        #expect(r.total(.cost, tool: openCode) == 4)
        #expect(r.openCodeNote == "As OpenCode counts it.")
    }

    @Test func noOpenCodeUsageMeansNoBucketAndNoNote() {
        let r = UsageReport(history(entries: [entry(21, "a", "claude-opus-5-5", usage(10, 0, 4))], sessions: [session("a")]), calendar: cal)
        #expect(r.buckets == [.claude, .codex])
        #expect(r.openCodeNote == nil)
    }
}
