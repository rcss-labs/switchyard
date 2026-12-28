import Foundation
import Testing
import FakeCoreKit
@testable import SwitchyardKit

/// What the store does with Core's direct terminals: who it registers as, which terminals it starts,
/// and what it asks before agents are stopped.
@MainActor @Suite(.serialized) struct DirectTerminalStoreTests {
    private func server(capable: Bool, extra: (@Sendable (String, JSONValue) -> Result<JSONValue, RPCFailure>?)? = nil) throws -> FakeCoreServer {
        let server = FakeCoreServer(socketPath: tempSocketPath())
        server.override = { method, params in
            if method == "system.ping" { return .success(capable ? ["version": "0.1.2", "capabilities": ["direct_terminal"]] : ["version": "0.1.1"]) }
            if let answer = extra?(method, params) { return answer }
            return method == "terminals.register" ? .success([:]) : nil
        }
        try server.start()
        return server
    }

    @Test func anOlderCoreKeepsTheOldWayAndNothingIsRegistered() async throws {
        let core = try server(capable: false); defer { core.stop() }
        let store = makeStore(server: core)
        var started: [String] = []
        store.startTerminal = { started.append($0) }
        store.start(); defer { store.stop() }
        #expect(await waitUntil { store.hasLoaded })
        #expect(!store.directTerminal)
        store.apply(.terminalWanted(sessionId: "s3"))
        #expect(started.isEmpty, "an older Core never offers launches")
        #expect(!core.receivedMethods.contains("terminals.register"))
        #expect(store.workingAgents.isEmpty && store.quitQuestion(reason: .quit) == nil)
        #expect(await store.stopAllRuns(reason: .appQuit))
        #expect(!core.receivedMethods.contains("runs.stop_all"))
    }

    @Test func aCoreWithTheCapabilityGetsThisAppRegisteredAsTerminalHost() async throws {
        let registered = Box<[JSONValue]>([])
        let core = try server(capable: true) { method, params in
            if method == "terminals.register" { registered.mutate { $0.append(params) } }
            return nil
        }
        defer { core.stop() }
        let client = CoreClient(socketPath: core.socketPath, policy: fastPolicy)
        let store = AppStore(client: client, notifier: RecordingNotifier(), terminalClientId: "mac-1")
        store.start(); defer { store.stop() }
        #expect(await waitUntil { store.hasLoaded })
        #expect(store.directTerminal)
        #expect(registered.value.first?["client_id"]?.stringValue == "mac-1")
        // the agent on screen is told to Core, so it is resumed first
        store.open(agent: "s3")
        #expect(await waitUntil { registered.value.contains { $0["on_screen"]?.stringValue == "s3" } })
    }

    @Test func aTerminalIsStartedOnlyForALaunchCoreOffers() async throws {
        let core = try server(capable: true); defer { core.stop() }
        let store = makeStore(server: core)
        var started: [String] = []
        store.startTerminal = { started.append($0) }
        store.start(); defer { store.stop() }
        #expect(await waitUntil { store.hasLoaded && store.directTerminal })
        #expect(started.isEmpty, "nothing starts by itself, whatever the sessions are")
        store.apply(.terminalWanted(sessionId: "s3"))
        store.apply(.terminalWanted(sessionId: "s3"))
        #expect(started == ["s3"])
    }

    @Test func atMostTwoStartAtOnceAndTheRestShowAsWaiting() async throws {
        let core = try server(capable: true); defer { core.stop() }
        let store = makeStore(server: core)
        var started: [String] = []
        store.startTerminal = { started.append($0) }
        store.start(); defer { store.stop() }
        #expect(await waitUntil { store.hasLoaded && store.directTerminal })
        for id in ["s1", "s2", "s3", "s4"] { store.apply(.terminalWanted(sessionId: id)) }
        #expect(started.count == 2)
        #expect(store.queuedTerminals.count == 2)
        // the first one shows its first event: the next one starts
        var first = try #require(store.session(started[0]))
        first.lastEventAt = Date().addingTimeInterval(1)
        store.apply(.sessionChanged(first))
        #expect(started.count == 3)
        store.terminalEnded(started[0])
        #expect(store.queuedTerminals.count == 1)
    }

    /// Core does not offer an agent that nobody used for three days, so Start works without an offer.
    @Test func anAgentUnusedForDaysWaitsUntilStartIsPressed() async throws {
        let core = try server(capable: true); defer { core.stop() }
        let store = makeStore(server: core)
        var started: [String] = []
        store.startTerminal = { started.append($0) }
        store.start(); defer { store.stop() }
        #expect(await waitUntil { store.hasLoaded && store.directTerminal })
        store.open(agent: "s3")
        #expect(await waitUntil { core.receivedMethods.filter { $0 == "terminals.register" }.count >= 2 })
        #expect(started.isEmpty, "selecting it does not start it")
        store.wakeTerminal("s3")
        #expect(started == ["s3"])
        store.apply(.terminalWanted(sessionId: "s3"))
        #expect(started == ["s3"], "an offer that comes now is for the terminal that is there")
    }

    /// Core alone decides which agents come back: what it offers is started.
    @Test func whatCoreOffersIsStartedHoweverOldItIs() async throws {
        let core = try server(capable: true); defer { core.stop() }
        let store = makeStore(server: core)
        var started: [String] = []
        store.startTerminal = { started.append($0) }
        store.start(); defer { store.stop() }
        #expect(await waitUntil { store.hasLoaded && store.directTerminal })
        var old = try #require(store.session("s3"))
        old.createdAt = Date().addingTimeInterval(-9 * 86_400)
        old.lastEventAt = Date().addingTimeInterval(-4 * 86_400)
        store.apply(.sessionChanged(old))
        store.apply(.terminalWanted(sessionId: "s3"))   // "Continue", for example
        #expect(started == ["s3"])
    }

    /// `runs.stop_all` stops every run, wherever its terminal is, and an agent that is about to start does not start.
    @Test func quittingNamesEveryWorkingAgentAndStopsThemAfterwards() async throws {
        let stopped = Box(0)
        let core = try server(capable: true) { method, _ in
            if method == "runs.stop_all" { stopped.mutate { $0 += 1 }; return .success(["stopped": 2, "remaining": 0]) }
            return nil
        }
        defer { core.stop() }
        let store = makeStore(server: core)
        store.start(); defer { store.stop() }
        #expect(await waitUntil { store.hasLoaded && store.directTerminal })
        var working = try #require(store.session("s3")); working.state = .running; working.terminal = .live
        var idle = try #require(store.session("s1")); idle.state = .waitingOnMe; idle.terminal = .live
        var elsewhere = try #require(store.session("s4")); elsewhere.state = .running; elsewhere.terminal = .elsewhere
        let starting = Session(id: "new", name: "starting", state: .preparing, createdAt: Date())
        for s in store.sessions { var s = s; s.state = .done; store.apply(.sessionChanged(s)) }
        for s in [working, idle, elsewhere, starting] { store.apply(.sessionChanged(s)) }
        let question = try #require(store.quitQuestion(reason: .quit))
        #expect(Set(question.agents) == Set([working, elsewhere, starting].map { store.title(for: $0) }))
        #expect(question.agents.count == 3)
        #expect(await store.stopAllRuns(reason: .appQuit))
        #expect(stopped.value == 1)
    }

    @Test func aQuestionNobodyCanSeeOrThatIsTakenAwayIsACancel() async throws {
        let core = try server(capable: true); defer { core.stop() }
        let store = makeStore(server: core)
        store.start(); defer { store.stop() }
        #expect(await waitUntil { store.hasLoaded && store.directTerminal })
        var working = try #require(store.session("s3")); working.state = .running; working.terminal = .live
        store.apply(.sessionChanged(working))
        let answers = Box<[Bool]>([])
        // No window ever shows it.
        Task { let answer = await store.askToStop(for: .quit); answers.mutate { $0.append(answer) } }
        #expect(await waitUntil(timeout: .seconds(9)) { answers.value == [false] })
        #expect(store.pendingStop == nil)
        // Its window closes.
        Task { let answer = await store.askToStop(for: .quit); answers.mutate { $0.append(answer) } }
        #expect(await waitUntil { store.pendingStop != nil })
        store.pendingStop?.resolve(.closedByCode)
        #expect(await waitUntil { answers.value == [false, false] })
    }

    @Test func aCoreThatFailsToAnswerOnceIsAskedAgainAndNotCalledTooOld() async throws {
        let core = FakeCoreServer(socketPath: tempSocketPath()); core.state.enableDirectTerminals()
        let asked = Box(0)
        core.override = { method, _ in
            guard method == "system.ping" else { return nil }
            asked.mutate { $0 += 1 }
            return asked.value == 1 ? .failure(RPCFailure(-32603, "busy")) : nil
        }
        try core.start(); defer { core.stop() }
        let store = makeStore(server: core)
        store.start(); defer { store.stop() }
        #expect(await waitUntil { store.hasLoaded })
        #expect(await waitUntil(timeout: .seconds(8)) { store.directTerminal })
        #expect(await waitUntil { core.state.registeredClients.count == 1 })
    }

    @Test func anOfferForAnAgentThatIsNotListedYetWaitsForIt() async throws {
        let core = try server(capable: true); defer { core.stop() }
        let store = makeStore(server: core)
        var started: [String] = []
        store.startTerminal = { started.append($0) }
        store.start(); defer { store.stop() }
        #expect(await waitUntil { store.hasLoaded && store.directTerminal })
        store.apply(.terminalWanted(sessionId: "new"))
        try await Task.sleep(for: .milliseconds(1200))
        store.apply(.sessionChanged(Session(id: "new", name: "new", state: .running, createdAt: Date(), terminal: .wanted, lastEventAt: Date())))
        #expect(started.contains("new"))
    }

    @Test func stoppingNeverWaitsLongerThanItsLimit() async throws {
        let core = try server(capable: true); defer { core.stop() }
        core.delays["runs.stop_all"] = .seconds(5)
        core.override = { method, _ in
            switch method {
            case "system.ping": return .success(["version": "0.1.2", "capabilities": ["direct_terminal"]])
            case "terminals.register": return .success([:])
            case "runs.stop_all": return .success(["stopped": 0, "remaining": 2])
            default: return nil
            }
        }
        let store = makeStore(server: core)
        store.start(); defer { store.stop() }
        #expect(await waitUntil { store.hasLoaded && store.directTerminal })
        let began = ContinuousClock.now
        let finished = await store.stopAllRuns(reason: .appQuit, limit: .milliseconds(300))
        #expect(!finished)
        #expect(ContinuousClock.now - began < .seconds(2))
    }

    @Test func terminalsAloneAreToldInTheirOwnParagraph() {
        let one = QuitQuestion(reason: .quit, agents: [], terminals: 1)
        #expect(one.message == "1 terminal is open. Quitting ends what runs in it.")
        let three = QuitQuestion(reason: .quit, agents: [], terminals: 3)
        #expect(three.message == "3 terminals are open. Quitting ends what runs in them.")
        let update = QuitQuestion(reason: .update, agents: [], terminals: 1)
        #expect(update.message == "1 terminal is open. Updating ends what runs in it.")
    }

    @Test func agentsAndTerminalsKeepTheirParagraphOrder() {
        let both = QuitQuestion(reason: .quit, agents: ["DO-1"], terminals: 3)
        #expect(both.message == "\u{201C}DO-1\u{201D} is working. Quitting stops it.\n\n3 terminals are open. Quitting ends what runs in them.\n\nWhen you open Switchyard again, they come back with their conversation. Press Continue to let them go on.")
    }

    @Test func withoutTerminalsTheAgentsMessageIsUnchanged() {
        let one = QuitQuestion(reason: .quit, agents: ["DO-1"])
        #expect(one.terminals == 0)
        #expect(one.message == "\u{201C}DO-1\u{201D} is working. Quitting stops it.\n\nWhen you open Switchyard again, they come back with their conversation. Press Continue to let them go on.")
    }

    @Test func theQuitQuestionUsesTheSharedWording() {
        let one = QuitQuestion(reason: .quit, agents: ["DO-1"])
        #expect(one.title == "Quit Switchyard?" && one.confirmTitle == "Quit")
        #expect(one.message.hasPrefix("\u{201C}DO-1\u{201D} is working. Quitting stops it."))
        #expect(one.message.hasSuffix("When you open Switchyard again, they come back with their conversation. Press Continue to let them go on."))
        let three = QuitQuestion(reason: .quit, agents: ["DO-1", "DO-2", "DO-3"])
        #expect(three.message.contains("3 agents are working. Quitting stops them.\n\nDO-1, DO-2, DO-3"))
        let many = QuitQuestion(reason: .update, agents: (1...8).map { "A\($0)" })
        #expect(many.title == "Update now?" && many.confirmTitle == "Update")
        #expect(many.message.contains("Updating stops them.") && many.message.contains("A5 and 3 more") && !many.message.contains("A6,"))
    }

    @Test func openTerminalsAloneAreAskedAboutAndCountedInTheQuestion() async throws {
        let core = try server(capable: true); defer { core.stop() }
        let store = makeStore(server: core)
        store.start(); defer { store.stop() }
        #expect(await waitUntil { store.hasLoaded && store.directTerminal })
        for s in store.sessions { var s = s; s.state = .done; store.apply(.sessionChanged(s)) }
        #expect(store.quitQuestion(reason: .quit) == nil)
        store.openTerminalCount = 2
        let question = try #require(store.quitQuestion(reason: .quit))
        #expect(question.agents.isEmpty && question.terminals == 2)
        #expect(question.message == "2 terminals are open. Quitting ends what runs in them.")
        store.openTerminalCount = 0
        #expect(store.quitQuestion(reason: .quit) == nil)
    }

    @Test func confirmingTerminalsOnlyQuestionGoesOn() async throws {
        let core = try server(capable: true); defer { core.stop() }
        let store = makeStore(server: core)
        store.start(); defer { store.stop() }
        #expect(await waitUntil { store.hasLoaded && store.directTerminal })
        for s in store.sessions { var s = s; s.state = .done; store.apply(.sessionChanged(s)) }
        store.openTerminalCount = 1
        let answers = Box<[Bool]>([])
        Task { let answer = await store.askToStop(for: .quit); answers.mutate { $0.append(answer) } }
        #expect(await waitUntil { store.pendingStop != nil })
        store.pendingStop?.resolve(.button(1))
        #expect(await waitUntil { answers.value == [true] })
        #expect(store.pendingStop == nil)
    }

    @Test func anUpdateAsksFirstAndLeavesTheAgentsToCore() async throws {
        let order = Box<[String]>([])
        let core = try server(capable: true) { method, _ in
            if method == "runs.stop_all" || method == "updates.install" { order.mutate { $0.append(method) } }
            return method == "runs.stop_all" ? .success(["stopped": 1, "remaining": 0]) : nil
        }
        defer { core.stop() }
        let store = makeStore(server: core)
        store.start(); defer { store.stop() }
        #expect(await waitUntil { store.hasLoaded && store.directTerminal && store.updateStatus?.available != nil })
        var working = try #require(store.session("s3")); working.state = .running; working.terminal = .live
        store.apply(.sessionChanged(working))
        let cancelled = Task { await store.installUpdate() }
        #expect(await waitUntil { store.pendingStop != nil })
        let question = try #require(store.pendingStop)
        #expect(question.title == "Update now?" && question.buttons.map(\.title) == ["Cancel", "Update"])
        question.resolve(.button(0))
        await cancelled.value
        #expect(order.value.isEmpty, "Cancel changes nothing")
        let agreed = Task { await store.installUpdate() }
        #expect(await waitUntil { store.pendingStop != nil })
        store.pendingStop?.resolve(.button(1))
        await agreed.value
        #expect(order.value == ["updates.install"])
    }

    @Test func anEventThatOnlyMovesTheLastActivityDoesNotInvalidateTheAgents() async throws {
        let core = try server(capable: true); defer { core.stop() }
        let store = makeStore(server: core)
        store.start(); defer { store.stop() }
        #expect(await waitUntil { store.hasLoaded })
        let counter = Box(0)
        withObservationTracking { _ = store.sessions } onChange: { counter.mutate { $0 += 1 } }
        var s = try #require(store.session("s3"))
        s.lastEventAt = Date(); s.lastMessage = "working"
        store.apply(.sessionChanged(s))
        #expect(counter.value == 0, "last activity is not part of what the window draws")
        #expect(store.lastActivity(of: "s3") == s.lastEventAt)
        s.state = .review
        store.apply(.sessionChanged(s))
        #expect(counter.value == 1)
        #expect(store.session("s3")?.state == .review)
    }

    @Test func continueAsksCoreAndShowsTheAnswer() async throws {
        let core = try server(capable: true) { method, params in
            guard method == "sessions.continue" else { return nil }
            var s = FakeCoreState.sample().sessions.first { $0.id == params["id"]?.stringValue }!
            s.state = .running; s.waitingReason = nil
            return .success(try! JSONValue(encoding: s))
        }
        defer { core.stop() }
        let store = makeStore(server: core)
        store.start(); defer { store.stop() }
        #expect(await waitUntil { store.hasLoaded })
        await store.continueSession("s1")
        #expect(store.session("s1")?.state == .running)
    }
}
