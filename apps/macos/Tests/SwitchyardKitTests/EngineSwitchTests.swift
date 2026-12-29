import Foundation
import Testing
import FakeCoreKit
@testable import SwitchyardKit

/// docs/api.md, "Switching the engine".
@MainActor @Suite(.serialized) struct EngineSwitchTests {
    private let stamp = Date(timeIntervalSince1970: 1_800_000_000)

    private func session(agent: AgentKind = .codex, state: SessionState = .waitingOnMe, engines: [EngineTab] = []) -> Session {
        var session = Session(id: "s1", name: "FIX-1", agent: agent, state: state)
        session.engines = engines
        return session
    }

    private func loaded(_ enabled: Bool = true) async throws -> (FakeCoreServer, AppStore) {
        let server = FakeCoreServer(socketPath: tempSocketPath())
        server.state.switchEnabled = enabled
        server.state.upsert(session())
        try server.start()
        let store = makeStore(server: server)
        store.start()
        #expect(await waitUntil { store.hasLoaded })
        return (server, store)
    }

    @Test func anAgentWithOneEngineHasOneTab() {
        let tabs = EngineSwitchModel.tabs(session())
        #expect(tabs == [EngineSwitchTab(agent: .codex, name: "Codex", working: true, paused: false, resetsAt: nil)])
    }

    @Test func theTabsKeepTheOrderOfFirstUse() {
        let tabs = EngineSwitchModel.tabs(session(agent: .codex, engines: [
            EngineTab(agent: .claude, conversationId: "a", pausedAt: stamp),
            EngineTab(agent: .codex),
            EngineTab(agent: .openCode, conversationId: "b", pausedAt: stamp),
        ]))
        #expect(tabs.map(\.agent) == [.claude, .codex, .openCode])
        #expect(tabs.map(\.working) == [false, true, false])
        #expect(tabs.map(\.paused) == [true, false, true])
    }

    /// A newer Core may name an engine this app does not know: that tab is left out, and the rest of the session stays.
    @Test func anUnknownEngineInATabIsLeftOut() throws {
        let json = """
        {"id":"s1","name":"FIX-1","agent":"codex","host":"local","workspace_kind":"scratch","path":"/w","state":"waiting_on_me",
         "created_at":"2026-12-28T10:00:00Z",
         "engines":[{"agent":"claude","conversation_id":"a","paused_at":"2026-12-28T11:00:00Z"},{"agent":"gemini","conversation_id":"x"},{"agent":"codex"}],
         "switching":{"to":"gemini","phase":"finishing"},
         "on_limit":{"on":true,"order":[{"agent":"gemini","use":true},{"agent":"codex","use":true}]}}
        """
        let session = try CoreJSON.decoder.decode(Session.self, from: Data(json.utf8))
        #expect(session.name == "FIX-1")
        #expect(session.engines.map(\.agent) == [.claude, .codex])
        #expect(session.switching == nil)
        // The order keeps it: saving must not take it out.
        #expect(session.onLimit?.order.map(\.agent.rawValue) == ["gemini", "codex"])
        #expect(EngineSwitchModel.tabs(session).map(\.agent) == [.claude, .codex])
    }

    @Test func aSwitchSendsWhatWasChosen() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        let answer = try await store.engineSwitch.switchTo("s1", agent: .openCode, remark: "Keep the tests", when: .now, acceptGaps: true)
        let sent = try #require(server.state.switchRequests.last)
        #expect(sent["id"]?.stringValue == "s1")
        #expect(sent["agent"]?.stringValue == "opencode")
        #expect(sent["remark"]?.stringValue == "Keep the tests")
        #expect(sent["when"]?.stringValue == "now")
        #expect(sent["accept_gaps"]?.boolValue == true)
        #expect(answer.agent == .openCode)
        #expect(store.session("s1")?.agent == .openCode)
    }

    @Test func aRefusalForWorkIsAskedAbout() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        server.state.upsert(session(state: .running))
        do {
            _ = try await store.engineSwitch.switchTo("s1", agent: .openCode)
            Issue.record("a switch of a working agent went through without a when")
        } catch let error as CoreError {
            #expect(error.switchRefusal == .working)
        }
    }

    @Test func anOlderCoreIsAskedNothing() async throws {
        let (server, store) = try await loaded(false); defer { server.stop(); store.stop() }
        let model = store.engineSwitch
        #expect(model.supported == false)
        #expect(try await model.options("s1").isEmpty)
        await #expect(throws: CoreError.self) { _ = try await model.switchTo("s1", agent: .claude) }
        await #expect(throws: CoreError.self) { _ = try await model.cancel("s1") }
        await #expect(throws: CoreError.self) { _ = try await model.conversation("s1", agent: .codex) }
        await #expect(throws: CoreError.self) { _ = try await model.setOnLimit("s1", nil) }
        for method in ["switch_options", "switch_engine", "switch_cancel", "conversation", "on_limit"] {
            #expect(!server.receivedMethods.contains("sessions.\(method)"), "\(method)")
        }
    }

    @Test func aRefusalForGapsNamesThem() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        server.state.setSwitchGaps(["A picture of Codex"], on: "s1")
        do {
            _ = try await store.engineSwitch.switchTo("s1", agent: .openCode)
            Issue.record("a switch with gaps went through without accept_gaps")
        } catch let error as CoreError {
            #expect(error.switchRefusal == .gaps(["A picture of Codex"]))
        }
    }

    /// A Core without `on_limit` in its settings must not be sent the key with another change.
    @Test func savingSettingsSendsNoLimitSwitchToACoreWithoutOne() async throws {
        let (server, store) = try await loaded(false); defer { server.stop(); store.stop() }
        var draft = store.settings
        #expect(draft.onLimit == nil)
        draft.pollIntervalSeconds += 60
        #expect(await store.saveSettings(draft))
        let sent = try #require(server.state.savedSettingsKeys.last)
        #expect(sent.contains("poll_interval_seconds"))
        #expect(!sent.contains("on_limit"))
    }

    @Test func aSwitchInAnUnknownPhaseIsNoSwitch() throws {
        let json = """
        {"id":"s1","name":"FIX-1","agent":"codex","host":"local","workspace_kind":"scratch","path":"/w","state":"running",
         "created_at":"2026-12-28T10:00:00Z","switching":{"to":"claude","phase":"polishing"}}
        """
        let session = try CoreJSON.decoder.decode(Session.self, from: Data(json.utf8))
        #expect(session.name == "FIX-1")
        #expect(session.switching == nil)
    }

    /// As Core does: the working engine's entry holds only its name, and a conversation is named by engine and id.
    @Test func theFakeNamesConversationsAsCoreDoes() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        let answer = try await store.engineSwitch.switchTo("s1", agent: .openCode)
        #expect(answer.engines.last == EngineTab(agent: .openCode))
        #expect(answer.engines.first?.conversationId == "s1-codex")
        server.state.setConversation("codex:s1-codex", messages: [ConversationMessage(n: 0, kind: .owner, text: [TextSpan("Hello")])])
        let page = try await store.engineSwitch.conversation("s1", agent: .codex)
        #expect(page.key == "codex:s1-codex")
        #expect(page.messages.map(\.n) == [0])
        await #expect(throws: CoreError.self) { _ = try await store.engineSwitch.conversation("s1", agent: .claude) }
    }

    /// The line at a limit offers the other engines; one at its own limit comes last, with its time.
    @Test func atALimitTheOtherEnginesAreOffered() {
        let reset = stamp.addingTimeInterval(3600)
        let options = [
            SwitchOption(agent: .claude),
            SwitchOption(agent: .codex, limitReached: true, resetsAt: reset),
            SwitchOption(agent: .openCode),
        ]
        let offers = EngineSwitchModel.limitOffers(session(agent: .claude), options: options)
        #expect(offers.map(\.agent) == [.openCode, .codex])
        #expect(offers.last?.resetsAt == reset)
    }

    @Test func anEngineThatCannotStartIsNotOfferedThere() {
        let options = [SwitchOption(agent: .codex, available: false, reason: "Codex is not installed"), SwitchOption(agent: .openCode)]
        #expect(EngineSwitchModel.limitOffers(session(agent: .claude), options: options).map(\.agent) == [.openCode])
        #expect(EngineSwitchModel.limitOffers(session(agent: .claude), options: []).isEmpty, "before Core has answered")
    }

    /// The agent's menu offers the engines without a tab, as "+" does, with what Core says of each.
    @Test func theMenuOffersTheOtherEngines() {
        let worked = session(agent: .claude, engines: [EngineTab(agent: .claude), EngineTab(agent: .codex, conversationId: "a", pausedAt: stamp)])
        let options = [SwitchOption(agent: .openCode, available: false, reason: "OpenCode is not installed")]
        #expect(EngineSwitchModel.plus(worked, options: options) == options)
        #expect(EngineSwitchModel.plus(session(agent: .claude, state: .done), options: options).isEmpty)
    }

    /// "Stay with" ends the wait: Core drops the switch, and the agent goes on with the engine it has.
    @Test func stayingCancels() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        var waiting = session(state: .running)
        waiting.switching = Switching(to: .claude, phase: .finishing)
        server.state.upsert(waiting)
        #expect(await waitUntil { store.session("s1")?.switching != nil })
        let stayed = try await store.engineSwitch.cancel("s1")
        #expect(stayed.switching == nil)
        #expect(store.session("s1")?.switching == nil)
        #expect(stayed.agent == .codex)
    }

    /// Info shows the Settings default until the owner changes the agent's own choice.
    @Test func infoSaysFromSettingsUntilItIsChanged() {
        var settings = CoreSettings()
        settings.onLimit = OnLimit(on: true, order: [EngineChoice(agent: .codex, used: true)])
        let fresh = session(agent: .claude)
        #expect(LimitChoice.current(fresh, settings: settings).value == settings.onLimit)
        #expect(LimitChoice.current(fresh, settings: settings).source == .settings)
        var own = fresh
        own.onLimit = OnLimit(on: false, order: OnLimit.shipped.order)
        #expect(LimitChoice.current(own, settings: settings).value == own.onLimit)
        #expect(LimitChoice.current(own, settings: settings).source == .agent)
    }

    /// A change in Info is for this agent: the Settings default stays where it was.
    @Test func aChangeInInfoIsForThisAgentOnly() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        let defaultBefore = store.settings.onLimit
        let changed = try await store.engineSwitch.setOnLimit("s1", OnLimit(on: true, order: OnLimit.shipped.order))
        #expect(changed.onLimit?.on == true)
        #expect(store.session("s1")?.onLimit?.on == true)
        #expect(store.settings.onLimit == defaultBefore)
    }

    /// "Use the default" removes the agent's own choice: it follows Settings again.
    @Test func useTheDefaultGoesBack() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        _ = try await store.engineSwitch.setOnLimit("s1", OnLimit.shipped)
        #expect(store.session("s1")?.onLimit != nil)
        let back = try await store.engineSwitch.setOnLimit("s1", nil)
        #expect(back.onLimit == nil)
        #expect(store.session("s1")?.onLimit == nil)
    }

    /// Turning the switch on says where the conversation goes, and what each ticked engine says of itself.
    @Test func turningItOnSaysWhatIsGivenAway() throws {
        let kinds = try FakeKinds.threeKinds
        let on = OnLimit(on: true, order: OnLimit.shipped.order)
        let words = LimitChoice.givenAway(on, kinds: kinds)
        #expect(words == ["At a limit the conversation is given to these engines and their providers without a question.", try #require(kinds.info(.openCode)?.asksLess)])
        #expect(LimitChoice.givenAway(OnLimit(on: false, order: on.order), kinds: kinds).isEmpty)
    }

    /// OpenCode tells no limits: where it is ticked and an engine follows it, the Info tab says so.
    @Test func openCodeNotLastSaysThatItTellsNoLimits() {
        let note = "OpenCode tells no limits: nothing goes on by itself from it at its own limit."
        let notLast = OnLimit(on: true, order: [EngineChoice(agent: .openCode, used: true), EngineChoice(agent: .claude, used: true)])
        #expect(LimitChoice.openCodeNote(notLast) == note)
        let last = OnLimit(on: true, order: [EngineChoice(agent: .claude, used: true), EngineChoice(agent: .openCode, used: true)])
        #expect(LimitChoice.openCodeNote(last) == nil)
        let unticked = OnLimit(on: true, order: [EngineChoice(agent: .openCode, used: false), EngineChoice(agent: .claude, used: true)])
        #expect(LimitChoice.openCodeNote(unticked) == nil)
        let followedByNone = OnLimit(on: true, order: [EngineChoice(agent: .openCode, used: true), EngineChoice(agent: .claude, used: false)])
        #expect(LimitChoice.openCodeNote(followedByNone) == nil)
    }

    /// Settings with only the limit switch changed sends that key and no other.
    @Test func settingsSaveOnlyThisKey() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        var draft = store.settings
        draft.onLimit = OnLimit(on: true, order: OnLimit.shipped.order)
        #expect(await store.saveSettings(draft))
        #expect(server.state.savedSettingsKeys.last == ["on_limit"])
    }

    @Test func movingKeepsEveryEngine() {
        let order = AgentKind.switchEngines.map { EngineChoice(agent: $0, used: true) }
        #expect(EngineSwitchModel.move(order, 0, by: 1).map(\.agent) == [.codex, .claude, .openCode])
        // Past the end the engine stops at the end: nothing is dropped.
        #expect(EngineSwitchModel.move(order, 2, by: 5).map(\.agent) == [.claude, .codex, .openCode])
        #expect(EngineSwitchModel.move(order, 1, by: -1).map(\.agent) == [.codex, .claude, .openCode])
    }

    /// An engine of a newer Core keeps its place: it is read, saved, and stepped over.
    @Test func anUnknownEngineKeepsItsPlaceInTheOrder() throws {
        let zed = try #require(AgentKind(rawValue: "zed"))
        let order = [EngineChoice(agent: .claude, used: true), EngineChoice(agent: zed, used: true), EngineChoice(agent: .codex, used: false)]
        let read = try CoreJSON.decoder.decode(OnLimit.self, from: try CoreJSON.encoder.encode(OnLimit(order: order)))
        #expect(read.order == order)
        #expect(EngineSwitchModel.move(order, 2, by: -1).map(\.agent) == [.codex, zed, .claude])
        #expect(EngineSwitchModel.move(order, 0, by: 1).map(\.agent) == [.codex, zed, .claude])
        #expect(EngineSwitchModel.move(order, 0, by: -1) == order)
    }

    @Test func anEngineWhoseResetHasPassedCountsAsFree() {
        let options = [SwitchOption(agent: .codex, limitReached: true, resetsAt: Date(timeIntervalSinceNow: -60)),
                       SwitchOption(agent: .openCode, limitReached: true, resetsAt: Date(timeIntervalSinceNow: 600))]
        let offers = EngineSwitchModel.limitOffers(session(agent: .claude), options: options.reversed())
        #expect(offers.map(\.agent) == [.codex, .openCode])
    }

    /// Saving a settings draft must not put back what another edit changed: the switch and the order are separate edits.
    @Test func aDraftKeepsOnlyWhatItEditedOfTheLimitSwitch() {
        var base = CoreSettings()
        base.onLimit = OnLimit.shipped
        var draft = base
        draft.onLimit?.on = true
        var stored = base
        stored.onLimit?.order = Array(base.onLimit?.order.reversed() ?? [])
        let merged = draft.rebased(from: base, onto: stored)
        #expect(merged.onLimit?.on == true)
        #expect(merged.onLimit?.order == stored.onLimit?.order)
    }
}

/// The tab bar, the sheet and the paused tab (0.1.33).
@MainActor @Suite(.serialized) struct EngineTabsTests {
    private let stamp = Date(timeIntervalSince1970: 1_800_000_000)

    private func session(state: SessionState = .waitingOnMe) -> Session {
        var session = Session(id: "s1", name: "FIX-1", agent: .codex, state: state)
        session.engines = [EngineTab(agent: .claude, conversationId: "a", pausedAt: stamp), EngineTab(agent: .codex)]
        return session
    }

    private func loaded(_ enabled: Bool = true, state: SessionState = .waitingOnMe, viewState: (any ViewStateStoring)? = nil) async throws -> (FakeCoreServer, AppStore) {
        let server = FakeCoreServer(socketPath: tempSocketPath())
        server.state.switchEnabled = enabled
        server.state.upsert(session(state: state))
        try server.start()
        let store = AppStore(client: CoreClient(socketPath: server.socketPath, policy: fastPolicy), notifier: SilentNotifier(), viewState: viewState)
        store.start()
        #expect(await waitUntil { store.hasLoaded })
        return (server, store)
    }

    /// The agent's menu works on an agent that is not open, and knows what cannot start.
    @Test func askingOpensTheAgentFirst() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        server.state.switchOptionsOverride = [SwitchOption(agent: .openCode, available: false, reason: "OpenCode is not installed")]
        store.route = .inbox
        await store.engineSwitch.loadMenuOptions("s1")
        let offered = EngineSwitchModel.plus(session(), options: store.engineSwitch.menuOptions["s1"] ?? [])
        #expect(offered.map(\.reason) == ["OpenCode is not installed"])
        store.engineSwitch.ask("s1", .openCode)
        #expect(store.route == .agent("s1"))
        #expect(store.engineSwitch.sheet?.sessionId == "s1")
    }

    /// Core starts programs to answer: the rows that the pointer only passes are not asked about.
    @Test func onlyARowThatThePointerRestsOnIsAskedAbout() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        let engines = store.engineSwitch
        engines.rest = .milliseconds(150)
        engines.pointer(on: "s1", true)
        engines.pointer(on: "s1", false)
        engines.pointer(on: "s2", true)
        // The row that is left tells it after the new one was reached.
        engines.pointer(on: "s1", false)
        #expect(await waitUntil { engines.menuOptions["s2"] != nil })
        #expect(engines.menuOptions["s1"] == nil)
        server.state.switchOptionsOverride = []
        engines.pointer(on: "s2", false)
        engines.pointer(on: "s2", true)
        try await Task.sleep(for: .milliseconds(400))
        #expect(engines.menuOptions["s2"]?.isEmpty == false, "asked about just now")
    }

    @Test func aSecondChoiceIsBuiltOnTheFirst() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        let engines = store.engineSwitch
        func shown() -> OnLimit { engines.limitChoice(store.session("s1")!).value }
        server.delays = ["sessions.on_limit": .milliseconds(300)]
        var first = shown()
        first.on = true
        let saved = Task { try await engines.choose("s1", first) }
        try await Task.sleep(for: .milliseconds(50))
        #expect(shown() == first, "the rows read it before Core has answered")
        var second = shown()
        second.order = EngineSwitchModel.move(second.order, 0, by: 1)
        try await engines.choose("s1", second)
        #expect(shown() == second)
        try await saved.value
        #expect(store.session("s1")?.onLimit == second && shown() == second)

        // "Use the default" counts at once as well.
        let back = Task { try await engines.choose("s1", nil) }
        try await Task.sleep(for: .milliseconds(50))
        #expect(engines.limitChoice(store.session("s1")!).source == .settings)
        try await back.value

        server.state.switchEnabled = false
        await #expect(throws: (any Error).self) { try await engines.choose("s1", first) }
        #expect(engines.limitChoice(store.session("s1")!).source == .settings, "what Core holds is shown again")
    }

    @Test func theOptionsAreAskedForAgainAfterAFailure() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        store.engineSwitch.retry = .milliseconds(50)
        server.state.switchEnabled = false
        let asked = Task { await store.engineSwitch.keptOptions("s1") }
        try await Task.sleep(for: .milliseconds(200))
        server.state.switchEnabled = true
        #expect(await asked.value?.isEmpty == false)
    }

    @Test func theBarHasAPlusWithTheOtherEngines() {
        let options = [SwitchOption(agent: .openCode, available: false, reason: "OpenCode is not installed")]
        #expect(EngineSwitchModel.plus(session(), options: options) == options)
        // Before Core has answered, the engine without a tab is offered all the same.
        #expect(EngineSwitchModel.plus(session(), options: []).map(\.agent) == [.openCode])
        var full = session()
        full.engines.append(EngineTab(agent: .openCode, pausedAt: stamp))
        #expect(EngineSwitchModel.plus(full, options: options).isEmpty)
        for state in [SessionState.preparing, .review, .done] {
            #expect(EngineSwitchModel.plus(session(state: state), options: options).isEmpty, "\(state)")
        }
    }

    @Test func anEngineAtItsLimitSaysSoAndComesLastInTheMenu() {
        let now = Date()
        let later = now.addingTimeInterval(600)
        let unknown = SwitchOption(agent: .openCode, limitReached: true)
        #expect(EngineSwitchModel.limitWords(unknown, now: now) == "At its limit")
        let passed = SwitchOption(agent: .openCode, limitReached: true, resetsAt: now.addingTimeInterval(-60))
        #expect(EngineSwitchModel.limitWords(passed, now: now) == "At its limit")
        let ahead = SwitchOption(agent: .openCode, limitReached: true, resetsAt: later)
        #expect(EngineSwitchModel.limitWords(ahead, now: now) == "New at \(LimitClock.text(later, now: now))")
        #expect(EngineSwitchModel.limitWords(SwitchOption(agent: .openCode, resetsAt: later), now: now) == nil)

        #expect(EngineSwitchModel.note(unknown, now: now) == "At its limit")
        let signedOut = SwitchOption(agent: .openCode, warning: "Signed out", limitReached: true)
        #expect(EngineSwitchModel.note(signedOut, now: now) == "At its limit. Signed out")
        let missing = SwitchOption(agent: .openCode, available: false, reason: "OpenCode is not installed", limitReached: true)
        #expect(EngineSwitchModel.note(missing, now: now) == "OpenCode is not installed")

        let options = [SwitchOption(agent: .claude, limitReached: true), SwitchOption(agent: .openCode)]
        var alone = session()
        alone.engines = []
        #expect(EngineSwitchModel.plus(alone, options: options).map(\.agent) == [.openCode, .claude])
    }

    @Test func switchNowRefusedForGapsAsksInTheSheet() async throws {
        let (server, store) = try await loaded(state: .running); defer { server.stop(); store.stop() }
        server.state.setSwitchGaps(["A picture of Codex"], on: "s1")
        let tabs = store.engineSwitch
        var time = 100.0
        tabs.clock = { time }
        try await tabs.switchNow("s1", to: .claude)
        #expect(tabs.sheet?.sessionId == "s1" && tabs.sheet?.agent == .claude)
        #expect(tabs.sheet?.gaps == ["A picture of Codex"])
        // The press that asked for it must not accept them.
        await tabs.continueAnyway(tabs.sheet!.token)
        #expect(server.state.switchRequests.count == 1)
        time = 101
        await tabs.continueAnyway(tabs.sheet!.token)
        #expect(tabs.sheet == nil)
        let sent = try #require(server.state.switchRequests.last)
        #expect(sent["accept_gaps"]?.boolValue == true)
        #expect(sent["when"]?.stringValue == "now")

        server.state.switchEnabled = false
        await #expect(throws: (any Error).self) { try await tabs.switchNow("s1", to: .codex) }
        #expect(tabs.sheet == nil)
    }

    @Test func anOlderCoreHasNoBar() async throws {
        let (server, store) = try await loaded(false); defer { server.stop(); store.stop() }
        #expect(!store.engineSwitch.shows(session()))
    }

    @Test func onlyAPausedTabIsLookedAt() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        let tabs = store.engineSwitch
        #expect(tabs.shows(session()))
        #expect(tabs.looked(session()) == nil)
        tabs.look(session(), at: .claude)
        #expect(tabs.looked(session()) == .claude)
        tabs.look(session(), at: .codex)
        #expect(tabs.looked(session()) == nil)
        tabs.look(session(), at: .openCode)
        #expect(tabs.looked(session()) == nil, "no tab to look at")
    }

    @Test func aSwitchShowsTheNewTab() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        let tabs = store.engineSwitch
        tabs.look(session(), at: .claude)
        tabs.ask("s1", .openCode)
        await tabs.confirm(tabs.sheet!.token)
        let now = try #require(store.session("s1"))
        #expect(tabs.sheet == nil)
        #expect(tabs.looked(now) == nil)
        #expect(EngineSwitchModel.tabs(now).first(where: \.working)?.agent == .openCode)
        // Also when the engine that worked at the look comes back: there was a switch in between.
        _ = try await tabs.switchTo("s1", agent: .codex, when: .now)
        #expect(tabs.looked(try #require(store.session("s1"))) == nil)
    }

    @Test func aWorkingAgentIsAskedAboutFirst() async throws {
        let (server, store) = try await loaded(state: .running); defer { server.stop(); store.stop() }
        store.engineSwitch.ask("s1", .claude)
        #expect(store.engineSwitch.sheet?.working == true)
        await store.engineSwitch.confirm(store.engineSwitch.sheet!.token, when: .finished)
        #expect(store.engineSwitch.sheet == nil)
        #expect(server.state.switchRequests.last?["when"]?.stringValue == "finished")
        #expect(store.session("s1")?.switching?.to == .claude)
    }

    @Test func gapsAreShownWithContinueAnyway() async throws {
        let (server, store) = try await loaded(state: .running); defer { server.stop(); store.stop() }
        server.state.setSwitchGaps(["A picture of Codex"], on: "s1")
        let tabs = store.engineSwitch
        var time = 100.0
        tabs.clock = { time }
        tabs.ask("s1", .claude)
        tabs.sheet?.remark = "Keep the tests"
        await tabs.confirm(tabs.sheet!.token, when: .now)
        time = 101
        #expect(tabs.sheet?.gaps == ["A picture of Codex"])
        #expect(tabs.sheet?.remark == "Keep the tests")
        #expect(store.session("s1")?.agent == .codex)
        await tabs.continueAnyway(tabs.sheet!.token)
        #expect(tabs.sheet == nil)
        let sent = try #require(server.state.switchRequests.last)
        #expect(sent["accept_gaps"]?.boolValue == true)
        #expect(sent["when"]?.stringValue == "now")
        #expect(sent["remark"]?.stringValue == "Keep the tests")
    }

    @Test func aPressThatBeganBeforeTheGapsIsIgnored() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        server.state.setSwitchGaps(["A picture of Codex"], on: "s1")
        let tabs = store.engineSwitch
        var time = 100.0
        tabs.clock = { time }
        tabs.ask("s1", .claude)
        let token = tabs.sheet!.token
        await tabs.confirm(token)
        #expect(tabs.sheet?.gaps != nil)
        time = 101
        for press in [QuestionsModel.Press(began: 99, isRepeat: false), .init(began: 100.8, isRepeat: true)] {
            tabs.held = press
            await tabs.continueAnyway(token)
        }
        // Too soon after they appeared: a double click meant the button that was there before.
        tabs.held = nil
        time = 100.2
        await tabs.continueAnyway(token)
        #expect(server.state.switchRequests.count == 1)
        time = 101
        await tabs.continueAnyway(token)
        #expect(server.state.switchRequests.count == 2)
    }

    /// The agent began to work while the owner read the gaps: what was accepted stays accepted.
    @Test func gapsThenWorkSendsBothAnswers() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        server.state.setSwitchGaps(["A picture of Codex"], on: "s1")
        let tabs = store.engineSwitch
        var time = 100.0
        tabs.clock = { time }
        tabs.ask("s1", .claude)
        let token = tabs.sheet!.token
        await tabs.confirm(token)
        server.state.upsert(session(state: .running))
        time = 101
        await tabs.continueAnyway(token)
        #expect(tabs.sheet?.working == true)
        #expect(tabs.sheet?.gaps == nil)
        await tabs.confirm(token, when: .finished)
        let sent = try #require(server.state.switchRequests.last)
        #expect(sent["when"]?.stringValue == "finished")
        #expect(sent["accept_gaps"]?.boolValue == true)
        #expect(tabs.sheet == nil)
    }

    @Test func aSheetIsActedOnOnlyByItsOwnToken() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        let tabs = store.engineSwitch
        tabs.ask("s1", .claude)
        let old = tabs.sheet!.token
        tabs.dismiss(old)
        tabs.ask("s1", .claude)
        let new = tabs.sheet!.token
        tabs.dismiss(old)
        await tabs.confirm(old, when: .now)
        await tabs.continueAnyway(old)
        #expect(tabs.sheet?.token == new)
        #expect(tabs.sheet?.when == nil)
        #expect(server.state.switchRequests.isEmpty)
    }

    @Test func aSheetThatIsSendingStaysAsItIs() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        let tabs = store.engineSwitch
        tabs.ask("s1", .claude)
        let token = tabs.sheet!.token
        tabs.sheet?.sending = true
        tabs.dismiss(token)
        await tabs.confirm(token, when: .now)
        #expect(tabs.sheet?.token == token)
        #expect(tabs.sheet?.when == nil)
    }

    @Test func aRefusalKeepsTheSheetAndTheRemark() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        server.state.switchOptionsOverride = [SwitchOption(agent: .claude, available: false, reason: "gone")]
        let tabs = store.engineSwitch
        tabs.ask("s1", .claude)
        tabs.sheet?.remark = "Keep the tests"
        await tabs.confirm(tabs.sheet!.token)
        #expect(tabs.sheet?.remark == "Keep the tests")
        #expect(tabs.sheet?.problem == "claude cannot start here")
        #expect(tabs.sheet?.sending == false)
    }

    /// The agent began to work after the sheet was opened: Core refuses, and the three buttons come.
    @Test func aRefusalForWorkTurnsIntoTheQuestion() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        store.engineSwitch.ask("s1", .claude)
        #expect(store.engineSwitch.sheet?.working == false)
        server.state.upsert(session(state: .running))
        await store.engineSwitch.confirm(store.engineSwitch.sheet!.token)
        #expect(store.engineSwitch.sheet?.working == true)
    }

    @Test func thePrivacyLineIsSaidOncePerEngine() async throws {
        let kept = KeptViewState()
        let (server, store) = try await loaded(viewState: kept); defer { server.stop(); store.stop() }
        store.engineSwitch.ask("s1", .claude)
        #expect(store.engineSwitch.sheet?.saysWhereItGoes == true)
        store.engineSwitch.dismiss(store.engineSwitch.sheet!.token)
        store.engineSwitch.ask("s1", .claude)
        #expect(store.engineSwitch.sheet?.saysWhereItGoes == true, "a cancelled sheet counts for nothing")
        await store.engineSwitch.confirm(store.engineSwitch.sheet!.token)

        let (other, later) = try await loaded(viewState: kept); defer { other.stop(); later.stop() }
        later.engineSwitch.ask("s1", .claude)
        #expect(later.engineSwitch.sheet?.saysWhereItGoes == false)
        later.engineSwitch.ask("s1", .openCode)
        #expect(later.engineSwitch.sheet?.saysWhereItGoes == true)
    }

    private func numbered(_ count: Int) -> [ConversationMessage] {
        (0..<count).map { ConversationMessage(n: UInt32($0), kind: .agent, text: [TextSpan("Message \($0)")]) }
    }

    /// The Runner cuts a page that is too long at its start, so a page can begin later than asked.
    @Test func earlierLosesNothingWhenPagesAreCut() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        server.state.setConversation("claude:a", messages: numbered(200))
        server.state.conversationPageCap = 25
        let read = PausedConversationModel(engines: store.engineSwitch, id: "s1", agent: .claude)
        await read.load()
        #expect(read.messages.map(\.n) == Array(175..<200))
        var presses = 0
        while read.earlier, presses < 20 {
            let top = read.messages.first?.n
            #expect(await read.loadEarlier() == top)
            presses += 1
        }
        #expect(presses == 7)
        #expect(read.messages.map(\.n) == Array(0..<200))
    }

    @Test func aFailedLoadIsTriedAgainAndAGoodOneIsNot() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        server.state.setConversation("claude:a", messages: numbered(3))
        server.state.switchEnabled = false
        let read = PausedConversationModel(engines: store.engineSwitch, id: "s1", agent: .claude)
        await read.load()
        #expect(read.failed && read.problem != nil && !read.loading)
        server.state.switchEnabled = true
        await read.connected()
        #expect(!read.failed && read.problem == nil)
        #expect(read.messages.count == 3)
        let asked = server.receivedMethods.filter { $0 == "sessions.conversation" }.count
        await read.connected()
        #expect(server.receivedMethods.filter { $0 == "sessions.conversation" }.count == asked)
    }

    @Test func aFoldedMessageShowsItsFirstLine() {
        let spans = [TextSpan("cargo "), TextSpan("test\nrunning 3 tests\n")]
        #expect(EngineSwitchModel.firstLine(spans).map(\.text) == ["cargo ", "test"])
        #expect(EngineSwitchModel.firstLine([TextSpan("one line")]).map(\.text) == ["one line"])
    }
}

private final class KeptViewState: ViewStateStoring, @unchecked Sendable {
    private var state: ViewState?
    func load() -> ViewState? { state }
    func save(_ state: ViewState) { self.state = state }
}

private struct SilentNotifier: Notifying { func post(kind: NoticeKind, title: String, body: String, sessionId: String?, connector: String?) {} }
