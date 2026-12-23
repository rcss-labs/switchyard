import Foundation
import Testing
import FakeCoreKit
@testable import SwitchyardKit

@Suite struct DialogTextTests {
    @Test(arguments: [
        ("Press enter to confirm or esc to cancel", true),
        ("Press enter to confirm or Esc\nto CANCEL\n\n", true),
        ("press enter to confirm or esc to can\ncel", true),
        ("esc to cancel\n1\n2\n3\n4", true),
        ("esc to cancel\n1\n2\n\n3\n4\n5\n", false),
        ("Working (esc to interrupt)", false),
    ])
    func theDialogIsInTheLastFiveLines(screen: String, shown: Bool) {
        #expect(DialogText.isOn(screen, text: "esc to cancel") == shown)
    }
}

/// Codex shows its dialog only after every hook has ended: nothing is sent before it is on the screen.
@MainActor @Suite(.serialized) struct DialogWaitTests {
    @MainActor private final class Clock {
        var now: TimeInterval = 100
        var pauses = 0
        /// Runs at each pause, after the time has passed.
        var then: (() async -> Void)?
    }

    @MainActor private struct Setup {
        let server: FakeCoreServer
        let store: AppStore
        let terminal: RecordingTerminal
        let clock: Clock
        var core: FakeCoreState { server.state }
    }

    private let asks = Question(id: "c1", kind: .permission, title: "Wants to run a command", text: "Lists files", detail: "ls", yesNo: true, dialog: "esc to cancel")
    private let dialog = "Allow ls?\nPress enter to confirm or esc to cancel"

    private func setup(_ body: (Setup) async throws -> Void) async throws {
        let server = FakeCoreServer(socketPath: tempSocketPath())
        try server.start(); defer { server.stop() }
        let store = makeStore(server: server)
        let terminal = RecordingTerminal(), other = RecordingTerminal(), clock = Clock()
        store.questions.terminal = { $0 == "s2" ? terminal : other }
        store.questions.now = { clock.now }
        store.questions.pause = { duration in
            clock.now += Double(duration.components.seconds) + Double(duration.components.attoseconds) / 1e18
            clock.pauses += 1
            await clock.then?()
        }
        store.start(); defer { store.stop() }
        #expect(await waitUntil { store.hasLoaded && server.subscriberCount == 1 })
        var codex = try #require(store.session("s2"))
        codex.agent = .codex
        server.state.upsert(codex)
        server.state.ask("s2", asks)
        #expect(await waitUntil { store.session("s2")?.question?.id == "c1" })
        store.open(agent: "s2")
        store.toggleQuestion()
        try await body(Setup(server: server, store: store, terminal: terminal, clock: clock))
    }

    @Test func aDialogThatIsThereIsAnsweredAtOnce() async throws {
        try await setup { t in
            t.terminal.screen = dialog
            await t.store.answer(.yes(auto: false), session: "s2")
            #expect(t.clock.pauses == 0 && t.terminal.typed == [.key(.y)])
        }
    }

    @Test func theAnswerWaitsForTheDialog() async throws {
        try await setup { t in
            t.clock.then = {
                #expect(t.core.answers.isEmpty, "nothing before the dialog")
                #expect(t.store.questions.isBusy("s2") && t.store.questions.phase("s2", "c1") == .sending)
                #expect(t.store.session("s2")?.question?.id == "c1", "the bar stays")
                if t.clock.now >= 103 { t.terminal.screen = dialog }
            }
            await t.store.answer(.yes(auto: false), session: "s2")
            #expect(t.clock.now >= 103 && t.clock.now < 104)
            #expect(t.core.answers.count == 1 && t.terminal.typed == [.key(.y)])
        }
    }

    @Test func afterFifteenSecondsNothingIsSentAndTheTextIsKept() async throws {
        try await setup { t in
            var draft = AnswerDraft(); draft.text = "only list the dev ones"
            t.store.questions.setDraft(draft, "s2", "c1")
            await t.store.answer(.text(draft.text), session: "s2")
            #expect(t.clock.now >= 115 && t.clock.now < 116)
            #expect(t.core.answers.isEmpty && t.terminal.typed.isEmpty)
            #expect(t.store.questions.phase("s2", "c1") == .failed("The question has not appeared in the terminal yet. Nothing was sent."))
            #expect(t.store.questionOpen && t.store.questions.draft("s2", "c1").text == "only list the dev ones")
            #expect(!t.store.questions.isBusy("s2"))
        }
    }

    @Test func nothingIsSentWhenTheQuestionEndsMeanwhile() async throws {
        try await setup { t in
            t.clock.then = {
                t.clock.then = nil
                t.core.finishTurn("s2", saying: "Done.")
                _ = await waitUntil { t.store.session("s2")?.question == nil }
                t.terminal.screen = dialog
            }
            await t.store.answer(.yes(auto: false), session: "s2")
            #expect(t.core.answers.isEmpty && t.terminal.typed.isEmpty)
            #expect(!t.store.questionOpen && !t.store.questions.isBusy("s2"))
        }
    }

    @Test func nothingIsSentAfterTheOwnerLeftForAnotherAgent() async throws {
        try await setup { t in
            t.clock.then = {
                t.clock.then = nil
                t.store.open(agent: "s1")
                t.terminal.screen = dialog
            }
            await t.store.answer(.yes(auto: false), session: "s2")
            #expect(t.core.answers.isEmpty && t.terminal.typed.isEmpty && !t.store.questions.isBusy("s2"))
        }
    }

    @Test func theOwnersKeyCountsOnlyOnceTheDialogIsThere() async throws {
        try await setup { t in
            await t.store.ownerAnsweredInTerminal("s2")
            #expect(t.core.answers.isEmpty, "typed while the hooks still ran")
            t.terminal.screen = dialog
            await t.store.ownerAnsweredInTerminal("s2")
            #expect(t.core.answers == [FakeAnswer(session: "s2", question: "c1", answer: ["in_terminal": [:]])])
        }
    }

    /// Claude's hook takes the answer also while other hooks run.
    @Test func aQuestionWithoutADialogTextIsAnsweredAtOnce() async throws {
        try await setup { t in
            var claude = try #require(t.store.session("s1"))
            claude.agent = .claude
            t.core.upsert(claude)
            var plain = asks
            plain.id = "p1"; plain.dialog = nil
            t.core.ask("s1", plain)
            #expect(await waitUntil { t.store.session("s1")?.question?.id == "p1" })
            t.store.open(agent: "s1")
            await t.store.answer(.yes(auto: false), session: "s1")
            #expect(t.clock.pauses == 0 && t.core.answers.count == 1)
        }
    }
}
