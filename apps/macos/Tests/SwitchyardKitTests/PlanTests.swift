import Foundation
import Testing
import FakeCoreKit
@testable import SwitchyardKit

/// docs/api.md, "Plan".
@MainActor @Suite(.serialized) struct PlanTests {
    private let fixture = FakeCoreState.planFixture("plan.json")
    private let versions = FakeCoreState.planFixture("plan_versions.json")
    private func date(_ text: String) -> Date { ISO8601DateFormatter().date(from: text)! }

    private func loaded(_ enabled: Bool = true) async throws -> (FakeCoreServer, AppStore, RecordingTerminal) {
        let server = FakeCoreServer(socketPath: tempSocketPath())
        server.state.planEnabled = enabled
        server.state.plan = fixture
        try server.start()
        let store = makeStore(server: server)
        let terminal = RecordingTerminal()
        store.questions.terminal = { _ in terminal }
        store.start()
        #expect(await waitUntil { store.hasLoaded })
        if enabled { #expect(await waitUntil { store.plan.plan != nil }) }
        return (server, store, terminal)
    }

    private func step(_ goal: String, _ id: String, in plan: Plan) throws -> PlanStep {
        try #require(plan.groups.flatMap(\.goals).first { $0.id == goal }?.steps.first { $0.id == id })
    }

    private func ids(_ rows: [PlanRow]) -> [String] { rows.map(\.id) }

    @Test func goalsInWorkComeFirstAndWhatIsNotStartedStandsApart() {
        let layout = versions.layout(showFinished: false, showHidden: false)
        let main = ids(layout.main)
        // Version 4.12 is finished: after the two in work, as one line.
        #expect(main.filter { $0.hasPrefix("group:") } == ["group:g4.13", "group:g4.14", "group:g4.12"])
        #expect(main.last == "goal:s:s-release:search")
        #expect(layout.notStarted.isEmpty)
        #expect(ids(versions.layout(showFinished: true, showHidden: false).main).contains(Plan.rowId(goal: "s:s-release:search", step: "s-tag")))
        // A group of which nothing is started.
        var later = versions
        later.groups.append(PlanGroup("g4.15", "Version 4.15", goals: [PlanGoal("x", "Later", total: 2, steps: [PlanStep("a", "A", .todo), PlanStep("b", "B", .todo)])]))
        #expect(ids(later.layout(showFinished: false, showHidden: false).notStarted) == ["group:g4.15", "goal:x"])
        // What the owner closed stays closed, what is hidden stays away.
        #expect(!ids(versions.layout(showFinished: false, showHidden: false, open: ["s:s-release:export": false]).main)
            .contains { $0.hasPrefix("step:s:s-release:export/") })
        #expect(!ids(fixture.layout(showFinished: false, showHidden: false).main).contains("goal:o:2"))
        #expect(ids(fixture.layout(showFinished: false, showHidden: true).main).contains("goal:o:2"))
        // Two goals may use the same step id.
        #expect(Set(ids(fixture.layout(showFinished: true, showHidden: true).main)).count == fixture.layout(showFinished: true, showHidden: true).main.count)
    }

    @Test func manyFinishedStepsBeforeThePresentOneFold() {
        let steps = (1...9).map { PlanStep("\($0)", "Step \($0)", .done) } + [PlanStep("now", "Now", .running)]
        let plan = Plan(groups: [PlanGroup("g", "G", goals: [PlanGoal("a", "A", done: 9, total: 10, steps: steps)])])
        #expect(ids(plan.layout(showFinished: false, showHidden: false).main) == ["group:g", "goal:a", "earlier:a", "step:a/now"])
        #expect(plan.layout(showFinished: false, showHidden: false, earlier: ["a"]).main.count == 13)
    }

    @Test func aStepSaysWhoAndSinceWhenOrForWhat() throws {
        let now = date("2026-12-24T09:54:00Z")
        let agent = Session(id: "s-release", name: "Release 4.14")
        let time = { (text: String) in LimitClock.text(self.date(text), now: now) }
        #expect(try step("s:s-release:upload", "tests", in: fixture).detail(now: now, agent: agent) == "running · Release 4.14 · test writer · 42 min")
        #expect(try step("s:s-release:upload", "review", in: fixture).detail(now: now, agent: agent) == "waits for you since \(time("2026-12-24T09:30:00Z"))")
        #expect(try step("s:s-release:upload", "checks", in: fixture).detail(now: now, agent: agent)
            == "failed \(time("2026-12-24T09:20:00Z")) · unit tests (linux) failed · the agent said done at \(time("2026-12-24T09:05:00Z"))")
        #expect(try step("s:s-release:upload", "parts", in: fixture).detail(now: now, agent: agent)
            == "done \(time("2026-12-24T08:55:00Z")) · the agent said running at \(time("2026-12-24T08:30:00Z"))")
        #expect(try step("s:s-release:upload", "tag", in: fixture).detail(now: now, agent: agent) == "to come")
        #expect(try step("s:s-release:upload", "docs", in: fixture).detail(now: now, agent: agent) == "skipped")
    }

    @Test func aStaleStepIsNotShownAsRunning() throws {
        let now = date("2026-12-24T10:00:00Z")
        let stale = try step("a:s-certs", "list-1", in: fixture)
        let at = LimitClock.text(date("2026-12-24T09:10:00Z"), now: now)
        var agent = Session(id: "s-certs", name: "Certs")
        agent.state = .waitingOnMe
        #expect(stale.detail(now: now, agent: agent) == "said running at \(at); the agent waits for you")
        agent.state = .done
        #expect(stale.detail(now: now, agent: agent) == "said running at \(at); the agent ended")
        #expect(stale.detail(now: now, agent: nil) == "said running at \(at); the agent is gone")
    }

    @Test func changesSinceSeenAreListed() {
        let now = date("2026-12-24T09:30:00Z")
        #expect(fixture.sinceLine(now: now) == "Since you looked 2 hours ago: 1 failed, 1 now waits for you.")
        var quiet = fixture; quiet.changes = []
        #expect(quiet.sinceLine(now: now) == "Nothing changed since you looked 2 hours ago.")
        quiet.seenAt = nil
        #expect(quiet.sinceLine(now: now) == nil)
        #expect(versions.sinceLine(now: date("2026-12-24T08:05:00Z"))?.hasPrefix("Since you looked 5 min ago:") == true)
    }

    @Test func countsAreCountsOfSteps() {
        for plan in [fixture, versions] {
            #expect(plan.counts.total == plan.groups.flatMap(\.goals).flatMap(\.steps).count)
        }
    }

    @Test func aStepOpensWhatItStandsFor() throws {
        #expect(Plan.target(of: try step("s:s-release:upload", "pr", in: fixture)) == .pull("s-release"))
        #expect(Plan.target(of: try step("s:s-release:upload", "checks", in: fixture)) == .pull("s-release"))
        #expect(Plan.target(of: try step("s:s-release:upload", "tests", in: fixture)) == .worker(session: "s-release", worker: "a-12"))
        #expect(Plan.target(of: try step("s:s-release:upload", "design", in: fixture)) == .agent("s-release"))
        #expect(Plan.target(of: try step("a:s-certs", "rel", in: fixture)) == .link(URL(string: "https://github.com/acme/shop-api/releases/tag/v4.13.0")!))
        #expect(Plan.target(of: try step("o:1", "write", in: fixture)) == .nothing)
        // An agent's text never opens anything but a web page.
        #expect(Plan.target(of: PlanStep("x", "X", .done, source: .release, link: PlanLink("release", text: "v1", url: "file:///etc/passwd"))) == .nothing)
    }

    @Test func seenMovesOnlyWhenTheScreenIsLeftOrMarked() async throws {
        let (server, store, _) = try await loaded(); defer { server.stop(); store.stop() }
        server.broadcast(.planChanged)
        try await Task.sleep(for: .milliseconds(200))
        #expect(server.state.planSeenCount == 0)
        store.route = .plan
        try await Task.sleep(for: .milliseconds(200))
        #expect(server.state.planSeenCount == 0)
        store.route = .inbox
        #expect(await waitUntil { server.state.planSeenCount == 1 })
        #expect(await waitUntil { store.plan.plan?.changes.isEmpty == true })
        store.plan.left()
        await store.plan.markSeen()
        #expect(server.state.planSeenCount == 2)
    }

    @Test func anUpdateKeepsWhatTheOwnerOpened() async throws {
        let (server, store, _) = try await loaded(); defer { server.stop(); store.stop() }
        store.plan.setOpen("s:s-release:upload", false)
        var new = fixture
        new.groups[0].title = "Version 4.14.1"
        server.state.plan = new
        server.broadcast(.planChanged)
        #expect(await waitUntil { store.plan.plan?.groups.first?.title == "Version 4.14.1" })
        #expect(store.plan.open == ["s:s-release:upload": false])
        store.plan.reveal(goal: "s:s-release:upload", step: "review")
        #expect(store.plan.open["s:s-release:upload"] == true)
        #expect(store.plan.focus == Plan.rowId(goal: "s:s-release:upload", step: "review"))
    }

    @Test func answerOpensTheAgentAndAskingTypesCoresWords() async throws {
        let (server, store, terminal) = try await loaded(); defer { server.stop(); store.stop() }
        store.route = .plan
        store.plan.answer("s1")
        #expect(store.route == .agent("s1"))
        await store.plan.ask("s1")
        #expect(terminal.typed == [.paste("State your plan."), .key(.enter)])
    }

    @Test func theOwnersAdditionsGoToCore() async throws {
        let (server, store, _) = try await loaded(); defer { server.stop(); store.stop() }
        await store.plan.edit(.addGroup(title: "Later"))
        #expect(store.plan.plan?.groups.last?.title == "Later")
        // An agent's own goal dropped on a goal works for it; dropped on a group it moves there.
        await store.plan.drop(goal: "a:s-upload", onGoal: "s:s-release:upload")
        await store.plan.drop(goal: "a:s-upload", onGroup: "g1")
        await store.plan.drop(goal: "s:s-release:upload", onGoal: "o:1")
        await store.plan.edit(.setStep(goal: "o:1", step: "write", state: nil))
        #expect(server.state.planEdits.dropFirst() == [
            ["op": "assign", "session_id": "s-upload", "goal": "s:s-release:upload"],
            ["op": "move", "id": "a:s-upload", "group": "g1"],
            ["op": "move", "id": "s:s-release:upload", "group": "g1", "before": "o:1"],
            ["op": "set_step", "goal": "o:1", "step": "write", "state": .null],
        ])
    }

    @Test func anOlderCoreShowsNothing() async throws {
        let (server, store, _) = try await loaded(false); defer { server.stop(); store.stop() }
        #expect(!store.plan.supported)
        #expect(!store.jumpResults("plan").contains { $0.action == .plan })
        store.route = .plan
        store.route = .inbox
        try await Task.sleep(for: .milliseconds(200))
        #expect(!server.receivedMethods.contains { $0.hasPrefix("plan.") })
    }
}
