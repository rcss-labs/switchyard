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
        #expect(session.onLimit == OnLimit(on: true, order: [EngineChoice(agent: .codex, used: true)]))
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
        #expect(store.engineSwitch.supported == false)
        #expect(try await store.engineSwitch.options("s1").isEmpty)
        #expect(!server.receivedMethods.contains("sessions.switch_options"))
    }

    @Test func movingKeepsEveryEngine() {
        let order = AgentKind.switchEngines.map { EngineChoice(agent: $0, used: true) }
        #expect(EngineSwitchModel.move(order, 0, by: 1).map(\.agent) == [.codex, .claude, .openCode])
        // Past the end the engine stops at the end: nothing is dropped.
        #expect(EngineSwitchModel.move(order, 2, by: 5).map(\.agent) == [.claude, .codex, .openCode])
        #expect(EngineSwitchModel.move(order, 1, by: -1).map(\.agent) == [.codex, .claude, .openCode])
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
