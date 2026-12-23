import Foundation
import Testing
import FakeCoreKit
@testable import SwitchyardKit

/// docs/api.md, "Limits": `terminal_type`.
@MainActor @Suite(.serialized) struct TerminalTypeTests {
    private let steps: [TerminalStep] = [.paste("Continue where you stopped."), .key(.enter)]

    private func loaded(stopped: Bool = true) async throws -> (FakeCoreServer, AppStore, RecordingTerminal) {
        let server = FakeCoreServer(socketPath: tempSocketPath())
        server.state.limitsEnabled = true
        if stopped { server.state.setLimitStop(LimitStop(.claude, resetsAt: Date()), on: "s1") }
        try server.start()
        let store = makeStore(server: server)
        let terminal = RecordingTerminal()
        store.questions.terminal = { _ in terminal }
        store.start()
        #expect(await waitUntil { store.hasLoaded })
        return (server, store, terminal)
    }

    private func event(_ client: String, reason: String = "limit_reset") -> Event {
        .terminalType(sessionId: "s1", clientId: client, steps: steps, reason: reason)
    }

    @Test func itIsTypedOnceAndOnlyByTheAppItWasMeantFor() async throws {
        let (server, store, terminal) = try await loaded(); defer { server.stop(); store.stop() }
        server.broadcast(event("another app"))
        server.broadcast(event(store.terminalClientId, reason: "something else"))
        server.broadcast(event(store.terminalClientId))
        server.broadcast(event(store.terminalClientId))
        #expect(await waitUntil { terminal.typed.count >= 2 })
        try await Task.sleep(for: .milliseconds(600))
        #expect(terminal.typed == steps)
    }

    @Test func anAgentThatIsNotStoppedAnyMoreGetsNothing() async throws {
        let (server, store, terminal) = try await loaded(stopped: false); defer { server.stop(); store.stop() }
        server.broadcast(event(store.terminalClientId))
        try await Task.sleep(for: .milliseconds(300))
        #expect(terminal.typed.isEmpty)
    }
}
