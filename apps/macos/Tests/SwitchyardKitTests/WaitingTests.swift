import Foundation
import Testing
import FakeCoreKit
@testable import SwitchyardKit

/// Sessions stored by an older Core, which still waited for approvals and plans.
@Suite struct WaitingTests {
    private func session(state: String, reason: String) throws -> Session {
        let json = #"{"id":"s","name":"n","agent":"claude","host":"local","workspace_kind":"scratch","path":"/p","state":"\#(state)","waiting_reason":"\#(reason)","created_at":"2026-01-01T00:00:00Z"}"#
        return try CoreJSON.decoder.decode(Session.self, from: Data(json.utf8))
    }

    @Test(arguments: ["approval", "plan_ready", "something_new"]) func anOldReasonIsPlainWaiting(reason: String) throws {
        let s = try session(state: "waiting_on_me", reason: reason)
        #expect(s.state == .waitingOnMe && s.waitingReason == .unknown)
    }

    @Test(arguments: ["planning", "something_new"]) func anOldStateStillLoads(state: String) throws {
        #expect(try session(state: state, reason: "question").state == .running)
    }

    @Test func waitingSessionsAreGroupedAsWaitingForYou() {
        #expect(AgentGroup.waitingOnMe.title == "Waiting for you")
    }

    /// The notice may be for the agent already on screen, with a panel over its terminal.
    @MainActor @Test(arguments: [NoticeKind.waitingOnYou, .agentFinished])
    func aNoticeEndsAtTheTerminal(kind: NoticeKind) async throws {
        let store = AppStore(client: CoreClient(socketPath: tempSocketPath()), notifier: RecordingNotifier())
        store.open(agent: "s3", panel: .diff)
        store.openFromNotice(kind: kind, sessionId: "s3")
        #expect(store.route == .agent("s3") && store.panel == nil)
    }

    @MainActor @Test func theNoticeOfAWaitingSessionOpensItsTerminal() async throws {
        let server = FakeCoreServer(socketPath: tempSocketPath())
        try server.start(); defer { server.stop() }
        let notifier = RecordingNotifier()
        let store = makeStore(server: server, notifier: notifier)
        store.start(); defer { store.stop() }
        #expect(await waitUntil { store.hasLoaded && server.subscriberCount == 1 })

        server.state.startWaiting("s3", asking: "Which database?")
        #expect(await waitUntil { notifier.asked.count == 1 })
        let notice = try #require(notifier.asked.first)
        let (kind, sessionId) = (NoticeKind.waitingOnYou, notice.sessionId)
        #expect(sessionId == "s3")

        var shown = 0
        store.onShowMainWindow = { shown += 1 }
        store.open(agent: "s3", panel: .diff)
        store.openFromNotice(kind: kind, sessionId: sessionId)
        #expect(store.route == .agent("s3") && store.panel == nil && shown == 1)
    }
}
