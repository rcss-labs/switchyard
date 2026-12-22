import Foundation
import Testing
import FakeCoreKit
@testable import SwitchyardKit

private func calendar(_ zone: String = "UTC") -> Calendar {
    var c = Calendar(identifier: .gregorian)
    c.timeZone = TimeZone(identifier: zone)!
    return c
}

private func usage(_ input: UInt64 = 0, _ output: UInt64 = 0, read: UInt64 = 0, write: UInt64 = 0, cost: Double = 0, unpriced: [String] = []) -> TokenUsage {
    var u = TokenUsage()
    u.inputTokens = input; u.outputTokens = output; u.cacheReadTokens = read; u.cacheWriteTokens = write
    u.estimatedCostUsd = cost; u.unpricedModels = unpriced
    return u
}

private func entry(_ day: String, _ session: String = "s1", _ model: String?, _ usage: TokenUsage) -> UsageEntry {
    UsageEntry(day: CalendarDay(day)!, sessionId: session, model: model, usage: usage)
}

private func session(_ id: String, _ agent: AgentKind? = .claude) -> UsageSession {
    UsageSession(id: id, name: "Agent \(id)", agent: agent, repo: nil, state: .done, createdAt: nil, endedAt: nil, workedSeconds: nil, waitedSeconds: nil,
                 approvalsAllowed: 0, approvalsDenied: 0, pullRequest: false)
}

private func history(from: String, to: String, _ entries: [UsageEntry], sessions: [UsageSession]? = nil) -> UsageHistory {
    UsageHistory(from: CalendarDay(from)!, to: CalendarDay(to)!, timesSince: nil, entries: entries, sessions: sessions ?? [session("s1"), session("s2", .codex)])
}

@Suite struct ModelUsageTests {
    @Test func addsUpPerModelAndAgentAndFillsDaysWithoutEntries() throws {
        let h = history(from: "2026-12-16", to: "2026-12-22", [
            entry("2026-12-22", "s1", "claude-opus-5-5", usage(100, 20, read: 400, write: 50, cost: 2.5)),
            entry("2026-12-20", "s1", "claude-opus-5-5", usage(10, 2, read: 40, write: 5, cost: 0.25)),
            entry("2026-12-20", "s2", "claude-opus-5-5", usage(1, 1, cost: 0.5)),
            entry("2026-12-21", "s2", "claude-haiku-5-5", usage(30, 10, cost: 0.1)),
        ])
        let r = ModelReport(h, days: 7, calendar: calendar())
        let opus = try #require(r.model("Opus 5.5"))
        #expect(opus.cost == 3.25 && opus.input == 111 && opus.output == 23 && opus.cacheRead == 440 && opus.cacheWrite == 55)
        #expect(opus.tokens == 134 && opus.allTokens == 629, "tokens is input and output, as the rest of the screen counts it")
        #expect(opus.days.count == 7, "one entry for every day of the period, entries or not")
        #expect(opus.days.map(\.cost) == [0, 0, 0, 0, 0.75, 0, 2.5], "a day without entries is 0, and the days are in order")
        #expect(opus.agents.map(\.id) == ["s1", "s2"] && opus.agents.map(\.cost) == [2.75, 0.5])
        #expect(opus.costPerAgent == 1.625 && opus.usedByBothTools == true && opus.tool == nil)
        #expect(r.totalCost == 3.35 && r.totalTokens == 134 + 40)
        #expect(r.models.map(\.name) == ["Opus 5.5", "Haiku 5.5"], "the model that cost most first")
        let cache = try #require(opus.cacheShare)
        #expect(abs(cache - 440.0 / (111 + 440 + 55)) < 1e-9)
    }

    @Test func theTotalsAgreeWithTheFiguresOfTheScreen() throws {
        let h = history(from: "2026-12-20", to: "2026-12-22", [
            entry("2026-12-22", "s1", "claude-opus-5-5", usage(100, 20, cost: 2.5)),
            entry("2026-12-21", "s2", "gpt-5-codex", usage(7, 3, cost: 1.5)),
        ])
        let r = ModelReport(h, days: 3, calendar: calendar()), u = UsageReport(h, calendar: calendar())
        #expect(r.totalCost == u.totalCost && r.totalTokens == u.totalTokens)
    }

    @Test func entriesWithoutAModelAreOneGroupWhoseNameIsNotAvailable() throws {
        let h = history(from: "2026-12-20", to: "2026-12-22", [
            entry("2026-12-22", "s1", nil, usage(5, 5, cost: 1)),
            entry("2026-12-21", "s1", "<unknown>", usage(5, 5, cost: 2)),
            entry("2026-12-20", "s1", "", usage(1, 1, cost: 4)),
        ])
        let r = ModelReport(h, days: 3, calendar: calendar())
        #expect(r.models.map(\.name) == [ModelName.notAvailable])
        #expect(r.models[0].cost == 7 && r.models[0].tokens == 22)
    }

    @Test func aModelWithoutAPriceHasNoCostAndNeverZero() throws {
        let h = history(from: "2026-12-20", to: "2026-12-22", [
            entry("2026-12-22", "s1", "mystery-model-9", usage(50, 50, cost: 0, unpriced: ["mystery-model-9"])),
            entry("2026-12-22", "s1", "claude-opus-5-5", usage(10, 10, cost: 1)),
        ])
        let r = ModelReport(h, days: 3, calendar: calendar())
        let mystery = try #require(r.model("mystery-model-9"))
        #expect(mystery.cost == nil && mystery.costPerAgent == nil && mystery.agents.map(\.cost) == [nil] && mystery.tokens == 100)
        #expect(r.totalCost == 1, "its tokens count, its cost is not guessed")
        #expect(r.models.map(\.name) == ["Opus 5.5", "mystery-model-9"], "unknown cost does not rank above a known one")
    }

    @Test func datedVersionsOfOneModelCountAsOneAndOnePricedVersionMakesItAtLeast() throws {
        let h = history(from: "2026-12-20", to: "2026-12-22", [
            entry("2026-12-22", "s1", "claude-opus-5-5-20251101", usage(1, 1, cost: 1)),
            entry("2026-12-21", "s1", "claude-opus-5-5", usage(1, 1, cost: 2)),
            entry("2026-12-20", "s1", "claude-opus-5-5-20260101", usage(1, 1, cost: 0, unpriced: ["claude-opus-5-5-20260101"])),
        ])
        let m = try #require(ModelReport(h, days: 3, calendar: calendar()).models.first)
        #expect(m.name == "Opus 5.5" && m.cost == 3 && m.costIsLowerBound == true)
    }

    @Test func theComparisonNeedsTheWholePeriodBeforeAndSomethingRecordedThere() throws {
        let now = [entry("2026-12-22", "s1", "claude-opus-5-5", usage(1, 1, cost: 6)), entry("2026-12-22", "s1", "claude-haiku-5-5", usage(1, 1, cost: 1))]
        let before = [entry("2026-12-19", "s1", "claude-opus-5-5", usage(1, 1, cost: 4))]
        // covers both halves
        let full = ModelReport(history(from: "2026-12-17", to: "2026-12-22", now + before), days: 3, calendar: calendar())
        #expect(full.previousCost == 4 && full.model("Opus 5.5")?.previousCost == 4)
        #expect(full.model("Haiku 5.5")?.previousCost == nil, "a model that did nothing before has nothing to compare with")
        #expect(UsageComparison.text(now: 7, before: full.previousCost) == "75% more than before")
        #expect(UsageComparison.text(now: 3, before: 4) == "25% less than before" && UsageComparison.text(now: 4, before: 4) == "same as before")
        #expect(UsageComparison.text(now: 5, before: nil) == nil && UsageComparison.text(now: 5, before: 0) == nil)
        // nothing was recorded before
        #expect(ModelReport(history(from: "2026-12-17", to: "2026-12-22", now), days: 3, calendar: calendar()).previousCost == nil)
        // the history stops short of the whole period before (Core was asked for fewer days, or the cap of 366)
        #expect(ModelReport(history(from: "2026-12-20", to: "2026-12-22", now + before), days: 3, calendar: calendar()).previousCost == nil)
        #expect(ModelReport(history(from: "2026-12-18", to: "2026-12-22", now + before), days: 3, calendar: calendar()).previousCost == nil)
        // entries older than the period before are not part of it
        let old = entry("2026-12-10", "s1", "claude-opus-5-5", usage(1, 1, cost: 100))
        #expect(ModelReport(history(from: "2026-12-10", to: "2026-12-22", now + before + [old]), days: 3, calendar: calendar()).previousCost == 4)
    }

    @Test func aPeriodBeforeThatCouldNotBePricedIsNotComparedWith() throws {
        let h = history(from: "2026-12-17", to: "2026-12-22", [
            entry("2026-12-22", "s1", "claude-opus-5-5", usage(1, 1, cost: 6)),
            entry("2026-12-19", "s1", "claude-opus-5-5", usage(1, 1, cost: 4)),
            entry("2026-12-18", "s1", "mystery-model-9", usage(1, 1, cost: 0, unpriced: ["mystery-model-9"])),
        ])
        let r = ModelReport(h, days: 3, calendar: calendar())
        #expect(r.previousCost == nil, "a lower bound would make the change look bigger than it is")
        #expect(r.model("Opus 5.5")?.previousCost == 4, "the model itself was priced both times")
    }

    @Test func daysAreExactAcrossDaylightSavingChanges() throws {
        // Fall back (a 25 hour day) and spring forward (a 23 hour day) in New York; midnight itself is skipped in Havana.
        for (zone, to, days) in [("America/New_York", "2026-11-03", 7), ("America/New_York", "2026-03-10", 7), ("America/Havana", "2026-03-10", 7), ("Europe/London", "2026-10-27", 7)] {
            let cal = calendar(zone)
            let last = CalendarDay(to)!
            let first = last.adding(days: -(days - 1), calendar: cal)
            // an entry on every day of the period, and on every day of the period before
            var entries: [UsageEntry] = []
            var d = last.adding(days: -(2 * days - 1), calendar: cal)
            var i = 1
            while d <= last { entries.append(UsageEntry(day: d, sessionId: "s1", model: "claude-opus-5-5", usage: usage(1, 1, cost: Double(i)))); d = d.adding(days: 1, calendar: cal); i += 1 }
            let h = UsageHistory(from: last.adding(days: -(2 * days - 1), calendar: cal), to: last, timesSince: nil, entries: entries, sessions: [session("s1")])
            let r = ModelReport(h, days: days, calendar: cal)
            let m = try #require(r.models.first, "\(zone)")
            #expect(m.days.count == days, "\(zone): \(days) days, not one more or less")
            #expect(m.days.map(\.cost) == (days + 1...2 * days).map(Double.init), "\(zone): every day holds its own entry")
            #expect(m.days.first.map { CalendarDay(date: $0.date, calendar: cal) } == first && m.days.last.map { CalendarDay(date: $0.date, calendar: cal) } == last)
            #expect(Set(m.days.map(\.date)).count == days)
            #expect(r.previousCost == Double((1...days).reduce(0, +)), "\(zone): the period before is exactly the \(days) days before")
        }
    }
}

@MainActor
private func loadedStore(_ state: FakeCoreState) async throws -> (FakeCoreServer, AppStore) {
    let server = FakeCoreServer(socketPath: tempSocketPath(), state: state)
    try server.start()
    let store = makeStore(server: server)
    store.start()
    #expect(await waitUntil { store.hasLoaded })
    return (server, store)
}

@MainActor @Suite(.serialized) struct UsageModelModelsTests {
    @Test func theFiguresOfTheScreenDoNotChangeBecauseTwiceTheDaysAreLoaded() async throws {
        let (server, store) = try await loadedStore(.sample()); defer { store.stop(); server.stop() }
        let client = store.client
        for days in [7, 30, 90] {
            store.usage.days = days
            await store.usage.load()
            let direct = UsageReport(try await client.usageHistory(days: days))
            let shown = try #require(store.usage.report)
            // The figures, one by one (a sum of floating-point costs may differ in its last digit with the order of a dictionary).
            #expect(shown.workedSeconds == direct.workedSeconds && shown.waitedSeconds == direct.waitedSeconds, "\(days) days: Core counts worked and waited time inside the period it is asked for")
            #expect(shown.rows == direct.rows && shown.sessionCount == direct.sessionCount && shown.finishedCount == direct.finishedCount)
            #expect(shown.totalTokens == direct.totalTokens && abs((shown.totalCost ?? 0) - (direct.totalCost ?? 0)) < 1e-9)
            #expect(shown.days.count == days && shown.pullRequestCount == direct.pullRequestCount && shown.approvalsAnswered == direct.approvalsAnswered)
            #expect(store.usage.models?.models.isEmpty == false)
        }
        #expect(server.state.usageRequests.contains(180) && server.state.usageRequests.contains(60))
    }

    @Test func theComparisonIsThereWhenTheComputerHasThePeriodBefore() async throws {
        let (server, store) = try await loadedStore(.sample()); defer { store.stop(); server.stop() }
        store.usage.days = 7
        await store.usage.load()
        let r = try #require(store.usage.models)
        #expect(r.previousCost != nil)
        // The model figures of the period itself are the same whether or not the period before was asked for.
        let narrow = ModelReport(try await store.client.usageHistory(days: 7), days: 7)
        #expect(r.models.map(\.cost) == narrow.models.map(\.cost) && narrow.previousCost == nil)
    }

    @Test func moreThanHalfTheCapAsksForTheCapAndNeverMore() async throws {
        let (server, store) = try await loadedStore(.sample()); defer { store.stop(); server.stop() }
        store.usage.days = 200
        await store.usage.load()
        #expect(server.state.usageRequests.contains(366) && !server.state.usageRequests.contains { $0 > 366 })
        #expect(store.usage.phase == .ready && store.usage.models != nil, "Core refuses more than 366, which would leave the models out")
        #expect(store.usage.models?.previousCost == nil, "366 days do not hold two periods of 200")
    }

    @Test func aFailedWideQuestionStillShowsTheScreen() async throws {
        let (server, store) = try await loadedStore(.sample()); defer { store.stop(); server.stop() }
        store.usage.days = 30
        server.state.failWideUsage = true
        await store.usage.load()
        #expect(store.usage.report != nil && store.usage.models != nil && store.usage.models?.previousCost == nil)
    }
}
