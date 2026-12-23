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

/// Codex asks for several commands at once and shows their dialogs in an order of its own: an answer goes only to
/// the dialog of its own command. The command is the screen's line that starts with `$ `.
@Suite struct DialogCommandTests {
    struct Case: CustomTestStringConvertible, Sendable {
        let testDescription: String
        /// `dialog_command` of the question that is being answered: the command's first line, none for an edit.
        let command: String?
        /// The dialog's lines above the closing words.
        let dialog: String
        let isItsOwn: Bool
        init(_ name: String, command: String?, dialog: String, isItsOwn: Bool) {
            testDescription = name; self.command = command; self.dialog = dialog; self.isItsOwn = isItsOwn
        }
    }

    static let long = "aws s3 sync ./build s3://acme-static --delete --profile dev"
    static let veryLong = "echo " + String(repeating: "abcdefghij", count: 15)

    static let cases: [Case] = [
        Case("its own command", command: "ls -la", dialog: command("  $ ls -la"), isItsOwn: true),
        Case("as Codex shows it", command: "touch m1.txt",
             dialog: command("  Environment: local\n\n  Reason: two marker files\n\n  $ touch m1.txt\n  touch m2.txt\n\n› 1. Yes, proceed (y)\n  2. No (esc)"),
             isItsOwn: true),
        Case("another command", command: "ls -la", dialog: command("  $ rm -rf build"), isItsOwn: false),
        Case("a longer command in the dialog", command: "rm -rf build", dialog: command("  $ rm -rf build/cache"), isItsOwn: false),
        Case("a shorter command in the dialog", command: "rm -rf build/cache", dialog: command("  $ rm -rf build"), isItsOwn: false),
        Case("./tmp is not /tmp", command: "rm -rf ./tmp", dialog: command("  $ rm -rf /tmp"), isItsOwn: false),
        Case("/tmp is not ./tmp", command: "rm -rf /tmp", dialog: command("  $ rm -rf ./tmp"), isItsOwn: false),
        Case("another case of a letter", command: "ls -r", dialog: command("  $ ls -R"), isItsOwn: false),
        Case("the command wrapped onto a second line", command: long,
             dialog: command("  $ aws s3 sync ./build s3://acme-static\n  --delete --profile dev"), isItsOwn: true),
        Case("only the beginning of the command", command: long, dialog: command("  $ aws s3 sync ./build s3://acme-sta…"), isItsOwn: false),
        Case("more than 120 characters are not compared", command: veryLong, dialog: command("  $ " + veryLong.prefix(135)), isItsOwn: true),
        Case("a command of several lines", command: "set -e", dialog: command("  $ set -e\n  make build\n  make test"), isItsOwn: true),
        Case("another command of several lines", command: "set -e", dialog: command("  $ cd infra\n  make build"), isItsOwn: false),
        Case("the last command line is its own", command: "ls -la", dialog: command("  $ pwd\n  done\n  $ ls -la"), isItsOwn: true),
        Case("its own command line is an older one further up", command: "ls -la", dialog: "  $ ls -la\n  done\n" + command("  $ rm -rf build"), isItsOwn: false),
        Case("an older line of the same command above the header", command: "ls -la", dialog: "  $ ls -la\n  done\n" + command("  ls -la"), isItsOwn: false),
        Case("a header without a command line", command: "ls -la", dialog: command("  ls -la"), isItsOwn: false),
        Case("the header and the command line pushed off by a long command", command: long, dialog: "  --delete --profile dev\n  make deploy", isItsOwn: true),
        Case("a command's question while an edit's dialog is up", command: "ls -la", dialog: edit, isItsOwn: false),
        Case("a command's question while an edit's dialog is up under its command line", command: "ls -la", dialog: "  $ ls -la\n  done\n" + edit, isItsOwn: false),
        Case("an edit", command: nil, dialog: edit, isItsOwn: true),
        Case("an edit while an old command line is on the screen", command: nil, dialog: "  $ rm -rf build\n" + edit, isItsOwn: true),
        Case("an edit while a command's dialog is up", command: nil, dialog: command("  $ rm -rf build"), isItsOwn: false),
        Case("an edit after a command's dialog", command: nil, dialog: command("  $ rm -rf build") + "  done\n" + edit, isItsOwn: true),
    ]

    static let edit = "  Would you like to make the following edits?\n\n  main.tf (+1 -1)\n"

    /// How Codex asks for a command.
    static func command(_ lines: some StringProtocol) -> String { "  Would you like to run the following command?\n\n\(lines)\n" }

    @Test(arguments: cases)
    func theDialogIsOnlyTheCommandsOwn(_ c: Case) {
        let screen = "\(c.dialog)\n\n  Press enter to confirm or esc to cancel"
        #expect(DialogText.isOn(screen, text: "esc to cancel", command: c.command) == c.isItsOwn)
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

    private let asks = Question(id: "c1", kind: .permission, title: "Wants to run a command", text: "Lists files", detail: "ls", yesNo: true, dialog: "esc to cancel",
                                dialogCommand: "ls")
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

    /// The dialog of `asks`, whose command is `ls`, or of another command.
    private func dialog(of command: String) -> String { "  $ \(command)\n  Press enter to confirm or esc to cancel" }

    @Test func nothingIsSentWhileAnotherCommandIsInTheDialog() async throws {
        try await setup { t in
            t.terminal.screen = dialog(of: "rm -rf build")
            await t.store.answer(.yes(auto: false), session: "s2")
            #expect(t.clock.now >= 115, "it waited the whole time")
            #expect(t.core.answers.isEmpty && t.terminal.typed.isEmpty)
            #expect(t.store.questions.phase("s2", "c1") == .failed("The question has not appeared in the terminal yet. Nothing was sent."))
        }
    }

    @Test func theAnswerGoesOnceItsOwnDialogFollows() async throws {
        try await setup { t in
            t.terminal.screen = dialog(of: "rm -rf build")
            t.clock.then = {
                #expect(t.core.answers.isEmpty)
                if t.clock.now >= 102 { t.terminal.screen = dialog(of: "ls") }
            }
            await t.store.answer(.yes(auto: false), session: "s2")
            #expect(t.clock.now >= 102 && t.clock.now < 103)
            #expect(t.core.answers.count == 1 && t.terminal.typed == [.key(.y)])
        }
    }

    @Test func theOwnersKeyForAnotherQuestionsDialogEndsNothing() async throws {
        try await setup { t in
            t.terminal.screen = dialog(of: "rm -rf build")
            await t.store.ownerAnsweredInTerminal("s2")
            #expect(t.core.answers.isEmpty)
            t.terminal.screen = dialog(of: "ls")
            await t.store.ownerAnsweredInTerminal("s2")
            #expect(t.core.answers.map(\.question) == ["c1"])
        }
    }

    /// Core names no command for an edit: what an earlier command left on the screen does not matter.
    @Test func anEditIsAnsweredWhileAnOldCommandLineIsOnTheScreen() async throws {
        try await setup { t in
            var edit = asks
            edit.id = "e1"; edit.title = "Wants to edit a file"; edit.detail = "/Users/me/infra/eks.tf"; edit.dialogCommand = nil
            t.core.ask("s2", edit)
            #expect(await waitUntil { t.store.session("s2")?.question?.id == "e1" })
            t.store.toggleQuestion()
            t.terminal.screen = dialog(of: "rm -rf build")
            await t.store.answer(.yes(auto: false), session: "s2")
            #expect(t.clock.pauses == 0 && t.terminal.typed == [.key(.y)])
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
