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
        // "Seen" moves only when All agents was on the screen.
        store.plan.wanted = PlanChoice.all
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
        // The panel only when it holds that very pull request.
        let held = "https://github.com/acme/shop-api/pull/415"
        for id in ["pr", "checks"] {
            let step = try step("s:s-release:upload", id, in: fixture)
            #expect(Plan.target(of: step, heldPull: held) == .pull("s-release"))
            let other = Plan.target(of: step, heldPull: "https://github.com/acme/shop-api/pull/41")
            #expect(other == .link(URL(string: step.link!.url!)!))
            #expect(Plan.target(of: step) == other)
        }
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

    /// Settings shows everything agents are told, as Core sends it now.
    @Test func whatAgentsAreToldFollowsCoreWhileSettingsIsOpen() async throws {
        let (server, store, _) = try await loaded(); defer { server.stop(); store.stop() }
        store.route = .settings
        store.plan.taughtShown(true)
        var new = fixture
        new.taughtText = "State your plan.\n\nOpen another agent with yard new."
        server.state.plan = new
        server.broadcast(.planChanged)
        #expect(await waitUntil { store.plan.taughtText == new.taughtText })
        new.taughtText = ""
        server.state.plan = new
        server.broadcast(.planChanged)
        #expect(await waitUntil { store.plan.taughtText == nil })
        new.taughtText = "Again."
        server.state.plan = new
        server.broadcast(.planChanged)
        #expect(await waitUntil { store.plan.taughtText == "Again." })
        new.taughtText = nil
        server.state.plan = new
        server.broadcast(.planChanged)
        #expect(await waitUntil { store.plan.taughtText == nil })
    }

    /// A window that was closed keeps its pane: nothing is asked for it at once.
    @Test func aHiddenSettingsWindowIsNotReadAtOnce() async throws {
        let (server, store, _) = try await loaded(); defer { server.stop(); store.stop() }
        store.route = .settings
        store.plan.taughtShown(true)
        try await Task.sleep(for: .milliseconds(200))
        store.plan.taughtShown(false)
        let looks = server.state.planLooks.count
        server.broadcast(.planChanged)
        try await Task.sleep(for: .milliseconds(300))
        #expect(server.state.planLooks.count == looks)
        // Shown again, it is read without waiting.
        store.plan.taughtShown(true)
        #expect(await waitUntil { server.state.planLooks.count == looks + 1 })
    }

    @Test func anUpdateKeepsWhatTheOwnerOpened() async throws {
        let (server, store, _) = try await loaded(); defer { server.stop(); store.stop() }
        // On the screen: closed, it is read only once a minute.
        store.route = .plan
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

    @Test func theStatesWordsNeverLoseWhoAndSinceWhen() throws {
        let now = date("2026-12-24T09:12:20Z")
        let running = try step("s:s-release:upload", "tests", in: fixture)
        let long = Session(id: "s-release", name: String(repeating: "a very long agent name ", count: 9))
        #expect(running.detail(now: now, agent: long) == "running · \(long.name.prefix(39))… · test writer · just now")
        var waiting = try step("a:s-certs", "list-1", in: fixture)
        waiting.state = .waiting; waiting.waitingFor = "the other pull request"; waiting.said = nil
        var agent = Session(id: "s-certs", name: "Certs"); agent.state = .done
        let at = LimitClock.text(date("2026-12-24T09:10:00Z"), now: now)
        #expect(waiting.detail(now: now, agent: agent) == "said waiting for the other pull request at \(at); the agent ended")
    }

    @Test func aCountThatIsNotSentIsNothingAndStaleStepsAreSaid() throws {
        let counts = try CoreJSON.decoder.decode(PlanCounts.self, from: Data(#"{"done":2}"#.utf8))
        #expect(counts == PlanCounts(done: 2))
        var plan = fixture
        #expect(plan.counts.stale == 1)
        #expect(plan.staleLine == "1 said running, its agent stopped")
        plan.counts.stale = 0
        #expect(plan.staleLine == nil)
    }

    @Test func aClosedGoalSaysWhatFailedAndWhatWaitsForYou() throws {
        let rows = fixture.layout(showFinished: false, showHidden: false, open: ["s:s-release:upload": false]).main
        let header = try #require(rows.compactMap { if case .goal(let goal, _) = $0, goal.id == "s:s-release:upload" { goal } else { nil } }.first)
        #expect(header.failed == 1 && header.forYou == 1)
    }

    @Test func aGroupWhoseGoalsAreAllHiddenCanBeShown() {
        var plan = versions
        plan.groups[1].goals[0].hidden = true; plan.groups[1].goals[1].hidden = true
        #expect(!ids(plan.layout(showFinished: false, showHidden: false).main).contains("group:g4.13"))
        #expect(plan.layout(showFinished: false, showHidden: true).main.contains(.group(id: "g4.13", title: "Version 4.13", source: .stated, hidden: true)))
    }

    @Test func aTileGoesToTheNextStepOfItsState() async throws {
        let (server, store, _) = try await loaded(); defer { server.stop(); store.stop() }
        store.plan.markTime = .milliseconds(300)
        store.plan.setOpen("s:s-release:upload", false)
        store.plan.next(.failed)
        let checks = Plan.rowId(goal: "s:s-release:upload", step: "checks")
        #expect(store.plan.marked == checks && store.plan.focus == checks)
        #expect(store.plan.open["s:s-release:upload"] == true)
        #expect(await waitUntil { store.plan.marked == nil })
        var seen: [String?] = []
        for _ in 0..<4 { store.plan.next(.running); seen.append(store.plan.marked) }
        // The stale one is not running.
        let first = Plan.rowId(goal: "s:s-release:upload", step: "tests")
        #expect(seen == [first, Plan.rowId(goal: "a:s-upload", step: "work"), Plan.rowId(goal: "a:s-upload", step: "w:a-3"), first])
    }

    @Test func aWaitThatLeadsNowhereHasNoButton() async throws {
        let (server, store, _) = try await loaded(); defer { server.stop(); store.stop() }
        var release = Session(id: "s-release", name: "Release")
        release.prUrl = "https://github.com/acme/shop-api/pull/415"
        store.sessions = [release, Session(id: "s-upload", name: "Upload")]
        let waits = fixture.waits
        #expect(store.plan.action(of: waits[0]) == .answer("s-upload"))
        #expect(store.plan.action(of: waits[1]) == .show(goal: "s:s-release:upload", step: "review"))
        #expect(store.plan.action(of: waits[2]) == .pull("s-release"))
        store.sessions = []
        #expect(store.plan.action(of: waits[0]) == .nothing("its agent is gone"))
        #expect(store.plan.action(of: waits[2]) == .link(URL(string: waits[2].url!)!))
        var newer = waits[2]; newer.kind = "approval"; newer.url = nil
        #expect(store.plan.action(of: newer) == .nothing("its agent is gone"))
        store.sessions = [release]
        #expect(store.plan.action(of: newer) == .nothing(nil))
        var lost = waits[1]; lost.step = "no such step"
        #expect(store.plan.action(of: lost) == .nothing("that step is no longer in the plan"))
        #expect(store.plan.has(goal: "s:s-release:upload", step: "review"))
        #expect(!store.plan.has(goal: "s:s-release:upload", step: "no such step"))
    }

    @Test(arguments: [(false, 0), (true, 1)])
    func aNotificationMovesSeenOnlyFromAnAppThatWasInFront(inFront: Bool, moved: Int) async throws {
        let (server, store, _) = try await loaded(); defer { server.stop(); store.stop() }
        store.wasInFront = { inFront }
        store.route = .plan
        try await Task.sleep(for: .milliseconds(200))
        store.openFromNotice(kind: .agentFinished, sessionId: "s1")
        try await Task.sleep(for: .milliseconds(300))
        #expect(server.state.planSeenCount == moved)
        // The owner's own choice always counts.
        store.route = .plan
        try await Task.sleep(for: .milliseconds(200))
        store.route = .inbox
        #expect(await waitUntil { server.state.planSeenCount == moved + 1 })
    }

    /// Sent later it would mark as seen what the owner never looked at.
    @Test func aSeenThatFailedIsNotSentLater() async throws {
        let (server, store, _) = try await loaded(); defer { server.stop(); store.stop() }
        server.override = { method, _ in method == "plan.seen" ? .failure(RPCFailure(-32603, "disk full")) : nil }
        await store.plan.markSeen()
        server.override = nil
        server.broadcast(.planChanged)
        store.route = .plan
        try await Task.sleep(for: .milliseconds(300))
        #expect(server.state.planSeenCount == 0)
        store.route = .inbox
        #expect(await waitUntil { server.state.planSeenCount == 1 })
    }

    @Test func aHalfTypedLineIsNotSentAlong() async throws {
        let (server, store, terminal) = try await loaded(); defer { server.stop(); store.stop() }
        server.state.circlesEnabled = true
        store.sessions = [Session(id: "s-upload", name: "Upload")]
        terminal.lineClear = false
        await store.plan.ask("s-upload")
        #expect(terminal.typed.isEmpty)
        #expect(store.toast?.message.hasSuffix("There is a line in its terminal. Nothing was sent.") == true)
        store.tells.set("stop that", for: "bar")
        await store.tells.send(to: "s-upload", key: "bar")
        #expect(terminal.typed.isEmpty)
        #expect(store.tells.problem("bar") == "There is a line in its terminal. Nothing was sent.")
        #expect(await store.paste("Read a.rs before you go on.", into: "s-upload") == "There is a line in its terminal. Nothing was sent.")
        #expect(terminal.typed.isEmpty)
    }

    @Test func nothingIsSeenOfAScreenThatCouldNotBeRead() async throws {
        let (server, store, _) = try await loaded(); defer { server.stop(); store.stop() }
        server.override = { method, _ in method == "plan.get" ? .failure(RPCFailure(-32603, "disk full")) : nil }
        store.route = .plan
        try await Task.sleep(for: .milliseconds(300))
        await store.plan.markSeen()
        store.route = .inbox
        try await Task.sleep(for: .milliseconds(300))
        #expect(server.state.planSeenCount == 0)
        server.override = nil
        store.route = .plan
        try await Task.sleep(for: .milliseconds(300))
        store.route = .inbox
        #expect(await waitUntil { server.state.planSeenCount == 1 })
    }

    @Test func aClosedScreenAsksWithoutLookingAndNotOftenerThanItsInterval() async throws {
        let (server, store, _) = try await loaded(); defer { server.stop(); store.stop() }
        // At the connection.
        #expect(server.state.planLooks == [false])
        store.plan.closedInterval = .seconds(1)
        for _ in 0..<3 { server.broadcast(.planChanged); try await Task.sleep(for: .milliseconds(40)) }
        // Once more when the interval is over, so that what changed last is counted.
        #expect(await waitUntil { server.state.planLooks.count == 2 })
        try await Task.sleep(for: .milliseconds(1300))
        #expect(server.state.planLooks == [false, false])
        store.route = .plan
        #expect(await waitUntil { server.state.planLooks == [false, false, true] })
        server.broadcast(.planChanged)
        #expect(await waitUntil { server.state.planLooks == [false, false, true, true] })
        // A window that was closed is not the screen shown.
        store.plan.left()
        try await Task.sleep(for: .milliseconds(1300))
        await store.plan.load()
        #expect(await waitUntil { server.state.planLooks.last == false })
    }

    @Test func aWordThisAppDoesNotKnowIsShownAsItIs() throws {
        let step = try CoreJSON.decoder.decode(PlanStep.self, from: Data(
            #"{"id":"a","title":"A","state":"reviewing","source":"ticket","said":{"state":"parked","at":"2026-12-24T10:00:00Z"}}"#.utf8))
        #expect(step.shownSource == "ticket")
        let said = step.detail(now: date("2026-12-24T11:00:00Z"), agent: nil)
        #expect(said.hasPrefix("reviewing"))
        #expect(said.contains("the agent said parked"))
        #expect(!said.contains("to come"))
        #expect(PlanStep("b", "B", .done, source: .tag).shownSource == "tag")
        var wait = fixture.waits[0]
        #expect(wait.unknownKind == nil)
        wait.kind = "approval"
        #expect(wait.unknownKind == "approval")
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
