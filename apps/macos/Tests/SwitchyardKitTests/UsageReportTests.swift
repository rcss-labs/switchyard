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
                 workedSeconds: worked, waitedSeconds: waited, approvalsAllowed: 2, approvalsDenied: 1, pullRequest: pr)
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
        #expect(r.approvalsAnswered == 9 && r.approvalsDenied == 3)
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
        #expect(none.rows.isEmpty && none.isEmpty && none.totalCost == 0)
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
}
