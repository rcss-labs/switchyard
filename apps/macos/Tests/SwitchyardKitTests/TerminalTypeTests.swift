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

    private func request(_ id: String, client: String, reason: String = "limit_reset", submittedAt: Date? = nil) -> Event {
        .terminalType(TerminalTypeRequest(id, session: "s1", client: client, steps: steps, reason: reason, submittedAt: submittedAt))
    }

    @Test func itIsTypedOnceAndOnlyByTheAppItWasMeantFor() async throws {
        let (server, store, terminal) = try await loaded(); defer { server.stop(); store.stop() }
        server.broadcast(request("t1", client: "another app"))
        server.broadcast(request("t2", client: store.terminalClientId, reason: "something else"))
        server.broadcast(request("t3", client: store.terminalClientId))
        server.broadcast(request("t3", client: store.terminalClientId))
        #expect(await waitUntil { !server.state.typedAnswers.isEmpty })
        try await Task.sleep(for: .milliseconds(600))
        #expect(terminal.typed == steps)
        #expect(server.state.typedAnswers == ["t3 typed"])
    }

    /// Words of the owner in the prompt line would be sent along.
    @Test func nothingIsTypedAfterInputSinceTheLastMessage() async throws {
        let (server, store, terminal) = try await loaded(); defer { server.stop(); store.stop() }
        terminal.inputAt = Date(timeIntervalSinceNow: -60)
        // Not known when the last message was: any input since the terminal started counts.
        server.broadcast(request("t1", client: store.terminalClientId))
        #expect(await waitUntil { server.state.typedAnswers == ["t1 owner_input"] })
        server.broadcast(request("t2", client: store.terminalClientId, submittedAt: Date(timeIntervalSinceNow: -120)))
        #expect(await waitUntil { server.state.typedAnswers.last == "t2 owner_input" })
        #expect(terminal.typed.isEmpty)
        // The input was before the message: it is gone from the line.
        server.broadcast(request("t3", client: store.terminalClientId, submittedAt: Date(timeIntervalSinceNow: -30)))
        #expect(await waitUntil { server.state.typedAnswers.last == "t3 typed" })
        #expect(terminal.typed == steps)
    }

    @Test func aKeyBetweenTheWordsAndReturnKeepsReturnBack() async throws {
        let (server, store, terminal) = try await loaded(); defer { server.stop(); store.stop() }
        terminal.onType = { terminal.onType = nil; DispatchQueue.main.async { terminal.inputAt = Date(timeIntervalSinceNow: 1) } }
        server.broadcast(request("t1", client: store.terminalClientId))
        #expect(await waitUntil { server.state.typedAnswers == ["t1 owner_input"] })
        #expect(terminal.typed == [steps[0]])
    }

    @Test func coreHearsWhyNothingWasTyped() async throws {
        let (server, store, terminal) = try await loaded(stopped: false); defer { server.stop(); store.stop() }
        server.broadcast(request("t1", client: store.terminalClientId))
        #expect(await waitUntil { server.state.typedAnswers == ["t1 no_mark"] })
        server.state.setLimitStop(LimitStop(.claude), on: "s1")
        var stopped = try #require(store.session("s1"))
        stopped.limitStop = LimitStop(.claude)
        server.broadcast(.sessionChanged(stopped))
        #expect(await waitUntil { store.session("s1")?.limitStop != nil })
        terminal.canType = false
        server.broadcast(request("t2", client: store.terminalClientId))
        #expect(await waitUntil { server.state.typedAnswers.last == "t2 no_terminal" })
        #expect(terminal.typed.isEmpty)
    }
}
