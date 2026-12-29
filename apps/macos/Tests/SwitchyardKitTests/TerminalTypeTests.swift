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

    /// `submittedAt`: the agent took a message a little while ago, unless the test says when.
    /// A wind-down is asked for while a switch waits for the running turn.
    private func finishing(_ server: FakeCoreServer, _ store: AppStore) async throws {
        var waiting = try #require(store.session("s1"))
        waiting.switching = Switching(to: .codex, phase: .finishing)
        server.broadcast(.sessionChanged(waiting))
        #expect(await waitUntil { store.session("s1")?.switching != nil })
    }

    private func request(_ id: String, client: String, reason: String = "limit_reset", submittedAt: Date? = Date(timeIntervalSinceNow: -30)) -> Event {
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
        // Not known when the last message was: it cannot be told that the program started before it.
        server.broadcast(request("t1", client: store.terminalClientId, submittedAt: nil))
        #expect(await waitUntil { server.state.typedAnswers == ["t1 failed"] })
        server.broadcast(request("t2", client: store.terminalClientId, submittedAt: Date(timeIntervalSinceNow: -120)))
        #expect(await waitUntil { server.state.typedAnswers.last == "t2 owner_input" })
        #expect(terminal.typed.isEmpty)
        // Older than the message, but it was no Return: a half sentence typed after a queued message, or a message
        // from remote control, leaves it in the line.
        terminal.lineClear = false
        server.broadcast(request("t3", client: store.terminalClientId))
        #expect(await waitUntil { server.state.typedAnswers.last == "t3 owner_input" })
        #expect(terminal.typed.isEmpty)
        // It was a Return, and the message came after it.
        terminal.lineClear = true
        server.broadcast(request("t4", client: store.terminalClientId))
        #expect(await waitUntil { server.state.typedAnswers.last == "t4 typed" })
        #expect(terminal.typed == steps)
    }

    /// After a restart of the app the program may still be loading, or ask something.
    @Test func nothingIsTypedIntoAProgramStartedAfterTheLastMessage() async throws {
        let (server, store, terminal) = try await loaded(); defer { server.stop(); store.stop() }
        terminal.startedAt = Date(timeIntervalSinceNow: -10)
        server.broadcast(request("t1", client: store.terminalClientId))
        #expect(await waitUntil { server.state.typedAnswers == ["t1 failed"] })
        // Not known when the last message was: not known to be after the start either.
        server.broadcast(request("t2", client: store.terminalClientId, submittedAt: nil))
        #expect(await waitUntil { server.state.typedAnswers.last == "t2 failed" })
        #expect(terminal.typed.isEmpty)
    }

    /// The answer lets Core type into the session: it is held to the checks of a typed line.
    @Test func anEmptyLineIsNotVouchedForUnderADialogOrAfterALateStart() async throws {
        let (server, store, terminal) = try await loaded(stopped: false); defer { server.stop(); store.stop() }
        terminal.startedAt = Date(timeIntervalSinceNow: -10)
        server.broadcast(request("t1", client: store.terminalClientId, reason: "check_empty"))
        #expect(await waitUntil { server.state.typedAnswers == ["t1 failed"] })
        terminal.startedAt = Date(timeIntervalSinceNow: -60)
        try asks(server, store)
        #expect(await waitUntil { store.session("s1")?.question?.id == "p9" })
        server.broadcast(request("t2", client: store.terminalClientId, reason: "check_empty"))
        #expect(await waitUntil { server.state.typedAnswers.last == "t2 failed" })
    }

    /// The words to wind down are for the engine that worked when they were asked for.
    @Test(arguments: [nil, SwitchPhase.stopping, .reading, .starting])
    func windDownStopsWhenTheEngineChangesBetweenTheWordsAndReturn(_ phase: SwitchPhase?) async throws {
        let (server, store, terminal) = try await loaded(stopped: false); defer { server.stop(); store.stop() }
        store.questions.enterDelay = .milliseconds(500)
        terminal.onType = {
            terminal.onType = nil
            var changed = store.session("s1")!
            if let phase { changed.switching = Switching(to: .codex, phase: phase) } else { changed.agent = .codex }
            server.broadcast(.sessionChanged(changed))
        }
        try await finishing(server, store)
        server.broadcast(request("t1", client: store.terminalClientId, reason: "wind_down"))
        #expect(await waitUntil { server.state.typedAnswers == ["t1 failed"] })
        #expect(terminal.typed == [steps[0]])
    }

    private func asks(_ server: FakeCoreServer, _ store: AppStore) throws {
        var asking = try #require(store.session("s1"))
        asking.question = Question(id: "p9", kind: .permission, title: "Wants to run a command", text: "ls", detail: "ls", yesNo: true)
        server.broadcast(.sessionChanged(asking))
    }

    /// Enter would accept the dialog.
    @Test func nothingIsTypedWhileADialogIsOpen() async throws {
        let (server, store, terminal) = try await loaded(); defer { server.stop(); store.stop() }
        try asks(server, store)
        #expect(await waitUntil { store.session("s1")?.question?.id == "p9" })
        server.broadcast(request("t1", client: store.terminalClientId))
        #expect(await waitUntil { server.state.typedAnswers == ["t1 failed"] })
        #expect(terminal.typed.isEmpty)
    }

    /// Of some dialogs only a notice comes: the session waits in its terminal, without a question.
    @Test(arguments: ["limit_reset", "wind_down", "check_empty"])
    func nothingIsTypedIntoADialogThatHasNoQuestion(_ reason: String) async throws {
        let (server, store, terminal) = try await loaded(); defer { server.stop(); store.stop() }
        var session = try #require(store.session("s1"))
        session.state = .waitingOnMe
        session.waitingReason = .terminal
        server.broadcast(.sessionChanged(session))
        #expect(await waitUntil { store.session("s1")?.waitingReason == .terminal })
        server.broadcast(request("t1", client: store.terminalClientId, reason: reason))
        #expect(await waitUntil { server.state.typedAnswers == ["t1 failed"] })
        #expect(terminal.typed.isEmpty)
    }

    @Test func aDialogThatOpensBetweenTheWordsAndReturnKeepsReturnBack() async throws {
        let (server, store, terminal) = try await loaded(); defer { server.stop(); store.stop() }
        store.questions.enterDelay = .milliseconds(500)
        terminal.onType = { [self] in terminal.onType = nil; try? asks(server, store) }
        server.broadcast(request("t1", client: store.terminalClientId))
        #expect(await waitUntil { server.state.typedAnswers == ["t1 failed"] })
        #expect(terminal.typed == [steps[0]])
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

    /// The clean cutoff: the steps are typed after a turn, with no limit stop to say so.
    @Test func windDownIsTypedWithoutALimit() async throws {
        let (server, store, terminal) = try await loaded(stopped: false); defer { server.stop(); store.stop() }
        try await finishing(server, store)
        server.broadcast(request("t1", client: store.terminalClientId, reason: "wind_down"))
        #expect(await waitUntil { server.state.typedAnswers == ["t1 typed"] })
        #expect(terminal.typed == steps)
    }

    /// Without a switch that waits for the turn, nobody wants the words any more.
    @Test(arguments: [nil, SwitchPhase.stopping, .reading, .asks, .starting])
    func windDownIsNotTypedUnlessTheSwitchStillWaits(_ phase: SwitchPhase?) async throws {
        let (server, store, terminal) = try await loaded(stopped: false); defer { server.stop(); store.stop() }
        if let phase {
            var changed = try #require(store.session("s1"))
            changed.switching = Switching(to: .codex, phase: phase)
            server.broadcast(.sessionChanged(changed))
            #expect(await waitUntil { store.session("s1")?.switching != nil })
        }
        server.broadcast(request("t1", client: store.terminalClientId, reason: "wind_down"))
        #expect(await waitUntil { server.state.typedAnswers == ["t1 failed"] })
        #expect(terminal.typed.isEmpty)
    }

    @Test func windDownIsNotTypedOverTheOwnersText() async throws {
        let (server, store, terminal) = try await loaded(stopped: false); defer { server.stop(); store.stop() }
        terminal.lineClear = false
        try await finishing(server, store)
        server.broadcast(request("t1", client: store.terminalClientId, reason: "wind_down"))
        #expect(await waitUntil { server.state.typedAnswers == ["t1 owner_input"] })
        #expect(terminal.typed.isEmpty)
    }

    /// The check of the line types nothing, even when steps came with it, and says whether the line is empty.
    @Test func anEmptyLineIsAnsweredWithoutTyping() async throws {
        let (server, store, terminal) = try await loaded(stopped: false); defer { server.stop(); store.stop() }
        server.broadcast(request("t1", client: store.terminalClientId, reason: "check_empty"))
        #expect(await waitUntil { server.state.typedAnswers == ["t1 typed"] })
        #expect(terminal.typed.isEmpty)
    }

    @Test func checkEmptyIsAnsweredWithoutALimit() async throws {
        let (server, store, _) = try await loaded(stopped: false); defer { server.stop(); store.stop() }
        server.broadcast(request("t1", client: store.terminalClientId, reason: "check_empty"))
        #expect(await waitUntil { server.state.typedAnswers == ["t1 typed"] })
    }

    @Test func aHalfTypedLineIsAnswered() async throws {
        let (server, store, terminal) = try await loaded(stopped: false); defer { server.stop(); store.stop() }
        terminal.lineClear = false
        server.broadcast(request("t1", client: store.terminalClientId, reason: "check_empty"))
        #expect(await waitUntil { server.state.typedAnswers == ["t1 owner_input"] })
        #expect(terminal.typed.isEmpty)
    }

    /// A reset still needs the mark of its limit; the two new reasons do not.
    @Test func limitResetStillNeedsItsMark() async throws {
        let (server, store, terminal) = try await loaded(stopped: false); defer { server.stop(); store.stop() }
        server.broadcast(request("t1", client: store.terminalClientId))
        #expect(await waitUntil { server.state.typedAnswers == ["t1 no_mark"] })
        #expect(terminal.typed.isEmpty)
    }

    /// Without the time of the last message, neither new reason can tell that the program started before it.
    @Test func withoutSubmittedAtBothNewReasonsFail() async throws {
        let (server, store, terminal) = try await loaded(stopped: false); defer { server.stop(); store.stop() }
        server.broadcast(request("t1", client: store.terminalClientId, reason: "wind_down", submittedAt: nil))
        #expect(await waitUntil { server.state.typedAnswers == ["t1 failed"] })
        server.broadcast(request("t2", client: store.terminalClientId, reason: "check_empty", submittedAt: nil))
        #expect(await waitUntil { server.state.typedAnswers == ["t1 failed", "t2 failed"] })
        #expect(terminal.typed.isEmpty)
    }
}
