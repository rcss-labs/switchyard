import Foundation
import Testing
import FakeCoreKit
@testable import SwitchyardKit

/// docs/api.md, "Limits".
@MainActor @Suite(.serialized) struct LimitsTests {
    private let now = Calendar.current.date(from: DateComponents(year: 2026, month: 12, day: 23, hour: 14, minute: 10))!
    private func at(_ hour: Int, _ minute: Int = 0, day: Int = 23) -> Date {
        Calendar.current.date(from: DateComponents(year: 2026, month: 12, day: day, hour: hour, minute: minute))!
    }

    @Test func eachWindowSaysOnlyWhatIsKnown() {
        var five = LimitWindow(.fiveHours, minutes: 300, used: 78, resetsAt: at(18), asOf: at(14, 2), fullAt: at(16, 40), outlook: .fullBeforeReset)
        #expect(five.length == "5 hours")
        #expect(five.line(now: now) == "at this speed full at 16:40, new at 18:00")
        #expect(five.age(now: now) == "as of 14:02")
        #expect(five.used(now: now) == 78)
        // The reset passed: the old figure says nothing any more.
        #expect(five.used(now: at(19)) == nil)
        #expect(five.line(now: at(19)) == "new since 18:00")
        five.reached = true
        #expect(five.line(now: now) == "limit reached, new at 18:00")
        let week = LimitWindow(.week, minutes: 10080, used: 46, resetsAt: at(9, day: 27), asOf: now, outlook: .enough)
        #expect(week.line(now: now) == "enough until Sunday 09:00")
        #expect(week.age(now: now) == nil)
        #expect(LimitWindow(.other, minutes: 1440, asOf: now).line(now: now) == "not told")
        #expect(LimitWindow(.other, minutes: 1440, asOf: now).length == "1 day")
        #expect(LimitStop(.claude).line(now: now) == "Limit reached; no reset time is known")
        #expect(LimitStop(.claude, resetsAt: at(18)).line(now: now) == "Limit reached, new at 18:00")
        #expect(LimitStop(.codex, resetsAt: at(18), continued: 3).line(now: now) == "Limit reached, new at 18:00. Continued 3 times; nothing more is typed")
    }

    @Test func whoWaitsIsSaidAsItWouldOrWillGo() {
        let limits = Limits(waiting: [LimitWait("a", continuesAt: at(18, 1)), LimitWait("b", continuesAt: at(18)), LimitWait("c")])
        #expect(limits.waitingLine(now: now, on: false) == "2 agents would go on at 18:00. 1 has no known reset time")
        #expect(limits.waitingLine(now: now, on: true) == "2 agents go on at 18:00. 1 has no known reset time")
        #expect(Limits().waitingLine(now: now, on: false) == "No agent waits for a limit.")
    }

    private func loaded(_ enabled: Bool = true) async throws -> (FakeCoreServer, AppStore) {
        let server = FakeCoreServer(socketPath: tempSocketPath())
        server.state.limitsEnabled = enabled
        server.state.limits = Limits(tools: [ToolLimits(.codex, windows: [LimitWindow(.fiveHours, minutes: 300, used: 21)])], suggestedAgent: .codex)
        try server.start()
        let store = makeStore(server: server)
        store.start()
        #expect(await waitUntil { store.hasLoaded })
        return (server, store)
    }

    @Test func anEventIsNotUndoneByAnEarlierAnswer() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        #expect(await waitUntil { store.limits.limits?.tools.first?.windows.first?.usedPercent == 21 })
        server.delays = ["limits.get": .milliseconds(300)]
        async let late: Void = store.limits.load()
        try await Task.sleep(for: .milliseconds(50))
        server.broadcast(.limitsChanged(Limits(tools: [ToolLimits(.codex, windows: [LimitWindow(.fiveHours, minutes: 300, used: 90)])])))
        #expect(await waitUntil { store.limits.limits?.tools.first?.windows.first?.usedPercent == 90 })
        await late
        #expect(store.limits.limits?.tools.first?.windows.first?.usedPercent == 90)
    }

    @Test func bothSwitchesAreOffAtFirstAndTheSuggestionNeedsItsSwitch() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        #expect(await waitUntil { store.limits.limits != nil })
        #expect(store.settings.continueAfterLimit == false && store.settings.suggestAgentByLimits == false)
        #expect(store.suggestedAgentForNew == nil)
        await store.setLimitSwitch(\.suggestAgentByLimits, true)
        #expect(store.suggestedAgentForNew == .codex)
        #expect(store.settings.continueAfterLimit == false)
    }

    /// The second switch is clicked before the first one's answer is back.
    @Test func aSecondSwitchDoesNotPutTheFirstBack() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        server.delays = ["settings.get": .milliseconds(200)]
        async let first: Void = store.setLimitSwitch(\.continueAfterLimit, true)
        try await Task.sleep(for: .milliseconds(100))
        await store.setLimitSwitch(\.suggestAgentByLimits, true)
        await first
        #expect(store.settings.continueAfterLimit == true && store.settings.suggestAgentByLimits == true)
    }

    @Test func aPassedFullTimeIsNotSaidAndNothingIsOverAHundred() {
        let now = Date(timeIntervalSince1970: 1_800_000_000)
        var window = LimitWindow(.fiveHours, minutes: 300, used: 112, resetsAt: now.addingTimeInterval(3600))
        window.outlook = .fullBeforeReset
        window.fullAt = now.addingTimeInterval(-60)
        #expect(window.line(now: now) == "new at \(LimitClock.text(now.addingTimeInterval(3600), now: now))")
        #expect(window.used(now: now) == 100)
    }

    @Test func anOlderCoreShowsNoLimits() async throws {
        let (server, store) = try await loaded(false); defer { server.stop(); store.stop() }
        await store.limits.load()
        #expect(store.limits.limits == nil)
        #expect(!server.receivedMethods.contains("limits.get"))
        #expect(store.suggestedAgentForNew == nil)
    }
}
