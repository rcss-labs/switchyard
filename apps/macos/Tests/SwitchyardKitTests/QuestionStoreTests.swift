import Foundation
import Testing
import FakeCoreKit
@testable import SwitchyardKit

/// Records what would be typed into one agent's terminal.
@MainActor final class RecordingTerminal: AnswerTerminal {
    var canType = true
    var screen = ""
    var activeScreen: String { screen }
    var typed: [TerminalStep] = []
    var onType: (() -> Void)?
    var inputAt: Date?
    var lineClear = true
    var startedAt: Date? = .distantPast
    func press(_ key: TerminalKey, intoDialog: Bool) {
        typed.append(.key(key))
        // As the app's terminal does.
        if !intoDialog, key == .enter { lineClear = true }
        if !intoDialog, key == .y { lineClear = false; inputAt = Date() }
        onType?()
    }
    func paste(_ text: String) { typed.append(.paste(text)); inputAt = Date(); lineClear = false; onType?() }
}

extension AppStore {
    /// A click on the question that is on screen now.
    func answer(_ answer: QuestionAnswer, session id: String) async {
        await self.answer(answer, session: id, question: ask(for: id)?.key ?? "")
    }
}

/// Opening the dropdown, sending an answer and typing what Core says to type.
@MainActor @Suite(.serialized) struct QuestionStoreTests {
    @MainActor private struct Setup {
        let server: FakeCoreServer
        let store: AppStore
        let terminals: [String: RecordingTerminal]
        let notifier: RecordingNotifier
        var core: FakeCoreState { server.state }
        func terminal(_ id: String) -> RecordingTerminal { terminals[id]! }
        func question(_ id: String) -> Question? { store.session(id)?.question }
        func shows(_ id: String, _ questionId: String?) async -> Bool {
            await waitUntil { store.session(id)?.state == .waitingOnMe && store.session(id)?.question?.id == questionId }
        }
        var answers: [FakeAnswer] { core.answers }
    }

    private func setup(older: Bool = false, policy: ReconnectPolicy = fastPolicy, _ body: (Setup) async throws -> Void) async throws {
        let server = FakeCoreServer(socketPath: tempSocketPath())
        server.state.answersEnabled = !older
        try server.start(); defer { server.stop() }
        let notifier = RecordingNotifier()
        let store = makeStore(server: server, notifier: notifier, policy: policy)
        let terminals = Dictionary(uniqueKeysWithValues: ["s1", "s2", "s3"].map { ($0, RecordingTerminal()) })
        store.questions.terminal = { terminals[$0] }
        store.start(); defer { store.stop() }
        #expect(await waitUntil { store.hasLoaded && server.subscriberCount == 1 })
        try await body(Setup(server: server, store: store, terminals: terminals, notifier: notifier))
    }

    private let permission = Question(id: "p1", kind: .permission, title: "Wants to run a command", text: "Lists files", detail: "ls", yesNo: true, brief: true)
    private let message = Question(id: "m1", kind: .message, title: "Should I apply it?", text: "Should I apply it?", yesNo: true)

    private func open(_ t: Setup, _ id: String) {
        t.store.open(agent: id)
        t.store.toggleQuestion()
    }

    @Test func theScreenListsTheOldestFirstAndSkippingSendsNothing() async throws {
        try await setup { t in
            var old = permission; old.askedAt = Date(timeIntervalSinceNow: -600)
            var young = message; young.askedAt = Date(timeIntervalSinceNow: -60)
            t.core.ask("s3", young)
            t.core.ask("s2", old)
            t.core.finishTurn("s1", saying: "Done.")
            #expect(await waitUntil { t.store.openQuestions.map(\.session.id) == ["s2", "s3"] })
            #expect(t.store.finishedTurns.map(\.session.id) == ["s1"])
            t.store.skipQuestion()
            #expect(t.store.openQuestions.map(\.session.id) == ["s3", "s2"] && t.store.activeQuestion?.session.id == "s3")
            #expect(t.answers.isEmpty)
        }
    }

    /// Its field is gone with the question: what was typed waits in the field for the next message.
    @Test func textOfAQuestionThatEndedElsewhereIsKeptForTheNextMessage() async throws {
        try await setup { t in
            t.core.ask("s1", message)
            #expect(await t.shows("s1", "m1"))
            var draft = AnswerDraft(); draft.text = "only to dev"
            t.store.questions.setDraft(draft, "s1", "m1")
            t.core.ask("s1", permission)
            #expect(await t.shows("s1", "p1"))
            #expect(t.store.questions.draft("s1", "finished").text == "only to dev")
            #expect(t.store.questions.draft("s1", "p1") == AnswerDraft(), "never under another question")
            #expect(t.store.toast?.message.contains("kept") == true)
            // Answered from here, the text that was not sent with it is not wanted.
            t.store.questions.setDraft(draft, "s1", "p1")
            await t.store.answer(.yes(auto: false), session: "s1")
            #expect(await waitUntil { t.store.session("s1")?.question == nil })
            #expect(t.store.questions.draft("s1", "finished").text == "only to dev")
        }
    }

    /// A key held down, or one that was already down when the next question came up, answers nothing.
    @Test func aKeyAnswersOnlyTheQuestionThatWasDrawnWhenItWentDown() async throws {
        try await setup { t in
            var second = message; second.askedAt = Date()
            t.core.ask("s2", permission)
            t.core.ask("s3", second)
            #expect(await waitUntil { t.store.openQuestions.count == 2 })
            let first = try #require(t.store.activeQuestion)
            #expect(t.store.pressQuestionKey(.yes, began: 10) == nil, "not drawn yet")
            t.store.questionDrawn(first.id, at: 100)
            #expect(t.store.pressQuestionKey(.yes, began: 99) == nil)
            await t.store.pressQuestionKey(.yes, began: 101)?.value
            #expect(t.answers.map(\.question) == ["p1"])
            #expect(await waitUntil { t.store.openQuestions.map(\.session.id) == ["s3"] })
            t.store.questionDrawn(try #require(t.store.activeQuestion).id, at: 200)
            #expect(t.store.pressQuestionKey(.yes, began: 201, isRepeat: true) == nil)
            #expect(t.store.pressQuestionKey(.yes, began: 200.2) == nil, "half a second, as in the dropdown")
            await t.store.pressQuestionKey(.no, began: 201)?.value
            #expect(t.answers.map(\.question) == ["p1", "m1"])
        }
    }

    /// A partial permission takes no Yes from a key; No still goes.
    @Test func aKeyDoesNotSayYesToAPartialPermission() async throws {
        try await setup { t in
            t.core.ask("s1", Question(id: "p2", kind: .permission, title: "Wants to run a command; only its parts are known", text: "t", detail: "rm -rf build", incomplete: true))
            #expect(await waitUntil { t.store.openQuestions.contains { $0.ask.key == "p2" } })
            let active = try #require(t.store.openQuestions.first { $0.ask.key == "p2" })
            t.store.showQuestion(active.id)
            t.store.questionDrawn(active.id, at: 100)
            #expect(t.store.pressQuestionKey(.yes, began: 200) == nil)
            await t.store.pressQuestionKey(.no, began: 200)?.value
            #expect(t.answers.map(\.question) == ["p2"])
        }
    }

    /// The terminal runs here but is not on screen: Codex's key is typed into it all the same.
    @Test func anAnswerIsTypedIntoATerminalThatIsNotShown() async throws {
        try await setup { t in
            var codex = permission; codex.dialog = "Would you like to run"; codex.dialogCommand = "ls"
            t.core.ask("s2", codex)
            t.terminal("s2").screen = "Would you like to run the following command?\n$ ls\nesc to cancel"
            #expect(await t.shows("s2", "p1"))
            t.store.route = .questions
            await t.store.answer(.yes(auto: false), session: "s2")
            #expect(t.terminal("s2").typed == [.key(.y)])
        }
    }

    /// What a Return of the owner would answer instead of sending the line.
    @Test func aDialogIsOpenWhileCoreOrTheScreenSaysSo() async throws {
        try await setup { t in
            var codex = permission; codex.dialog = "Would you like to run"; codex.dialogCommand = "ls"
            t.core.ask("s2", codex)
            #expect(await t.shows("s2", "p1"))
            #expect(t.store.dialogIsOpen("s2"))
            // Core takes it for answered, and the CLI still shows it.
            t.terminal("s2").screen = "Would you like to run the following command?\n$ ls\nesc to cancel"
            var over = try #require(t.store.session("s2"))
            over.question = nil; over.state = .running; over.waitingReason = nil
            t.server.broadcast(.sessionChanged(over))
            #expect(await waitUntil { t.question("s2") == nil })
            #expect(t.store.dialogIsOpen("s2"))
            t.terminal("s2").screen = "> "
            #expect(!t.store.dialogIsOpen("s2"))
            // A question in words is not a dialog: Return sends what answers it.
            t.core.ask("s2", message)
            #expect(await t.shows("s2", "m1"))
            #expect(!t.store.dialogIsOpen("s2"))
        }
    }

    /// A `y` that finds no dialog stands in the prompt line.
    @Test(arguments: [true, false]) func aYesThatFoundItsDialogGoneStaysInTheLine(stillThere: Bool) async throws {
        try await setup { t in
            var codex = permission; codex.dialog = "Would you like to run"; codex.dialogCommand = "ls"
            t.core.ask("s2", codex)
            let terminal = t.terminal("s2")
            terminal.screen = "Would you like to run the following command?\n$ ls\nesc to cancel"
            #expect(await t.shows("s2", "p1"))
            t.store.route = .questions
            t.server.delays = ["sessions.answer": .milliseconds(200)]
            let sending = Task { await t.store.answer(.yes(auto: false), session: "s2") }
            try await Task.sleep(for: .milliseconds(80))
            // Answered in the terminal meanwhile.
            if !stillThere { terminal.screen = "> " }
            await sending.value
            #expect(terminal.typed == [.key(.y)])
            #expect(terminal.lineClear == stillThere)
        }
    }

    /// The agent asks and Core says so.
    private func notify(_ t: Setup, _ id: String, _ question: Question) async -> AskNotice? {
        let before = t.notifier.asked.count
        t.core.ask(id, question)
        t.server.broadcast(.notice(kind: .waitingOnYou, title: "n", body: "b", sessionId: id, questionId: question.id))
        #expect(await waitUntil { t.notifier.asked.count > before })
        return t.notifier.asked.last
    }

    @Test func aNotificationOffersTheAnswersOfItsQuestion() async throws {
        try await setup { t in
            let permit = try #require(await notify(t, "s1", permission))
            #expect(permit.choices.map(\.title) == ["Yes", "No"] && permit.reply && permit.stays && !permit.open)
            #expect(permit.body == "Wants to run a command: ls")
            let four = ChoiceQuestion(question: "Which?", header: "", options: ["a", "b", "c", "d"].map { .init(label: $0) })
            let choice = try #require(await notify(t, "s2", Question(id: "c4", kind: .choice, title: "Which?", text: "Which?", questions: [four])))
            #expect(choice.choices.map(\.title) == ["a", "b"] && choice.open && choice.answer(reply: "e") == .choices(["Which?": "e"]))
            t.terminal("s3").canType = false
            let away = try #require(await notify(t, "s3", message))
            #expect(away.choices.isEmpty && !away.reply && away.open)
        }
    }

    @Test func anAnswerFromANotificationGoesOnlyToTheQuestionItShowed() async throws {
        try await setup { t in
            let first = try #require(await notify(t, "s1", permission))
            await t.store.answerFromNotice(first, .button(0))
            #expect(t.answers.map(\.question) == ["p1"] && t.notifier.told.isEmpty)
            let old = try #require(await notify(t, "s2", message))
            var new = message; new.id = "m2"
            t.core.ask("s2", new)
            #expect(await t.shows("s2", "m2"))
            #expect(t.notifier.withdrawn.contains(old.id), "its question ended")
            await t.store.answerFromNotice(old, .text("do it"))
            #expect(t.answers.count == 1 && t.terminal("s2").typed.isEmpty)
            #expect(t.notifier.told == ["That question is already answered."])
            #expect(t.store.questions.draft("s2", "finished").text == "do it", "the reply is kept as the agent's draft")
            #expect(t.store.questions.draft("s2", "m2") == AnswerDraft())
        }
    }

    /// Its Reply must not be gone while the owner types in it.
    @Test func theNotificationOfAFinishedTurnStaysUntilTheAgentWorksAgain() async throws {
        try await setup { t in
            t.core.finishTurn("s1", saying: "Done.")
            #expect(await t.shows("s1", nil))
            t.server.broadcast(.notice(kind: .agentFinished, title: "n", body: "b", sessionId: "s1"))
            #expect(await waitUntil { t.notifier.asked.count == 1 })
            let notice = try #require(t.notifier.asked.first)
            #expect(notice.reply && notice.stays && t.notifier.withdrawn.isEmpty)
            var session = try #require(t.store.session("s1"))
            session.state = .running; session.waitingReason = nil
            t.core.upsert(session)
            #expect(await waitUntil { t.notifier.withdrawn == [notice.id] })
        }
    }

    @Test func withoutTheTerminalClaudesDialogIsStillAnsweredAndWhatNeedsTypingIsNot() async throws {
        try await setup { t in
            for id in ["s1", "s2", "s3"] { t.terminal(id).canType = false }
            let permit = try #require(await notify(t, "s1", permission))
            #expect(permit.choices.map(\.title) == ["Yes", "No"] && !permit.reply && !permit.open)
            let typed = try #require(await notify(t, "s2", message))
            #expect(typed.choices.isEmpty && !typed.reply && typed.open)
            #expect(t.store.openQuestions.map { t.store.canAnswerHere($0) } == t.store.openQuestions.map { $0.session.id == "s1" })
            await t.store.answerFromNotice(permit, .button(0))
            #expect(t.answers.map(\.question) == ["p1"] && t.notifier.told.isEmpty)
        }
    }

    @Test func aClickOnAQuestionsNotificationOpensTheAgentWithItsDropdown() async throws {
        try await setup { t in
            _ = await notify(t, "s1", permission)
            t.store.openFromNotice(kind: .waitingOnYou, sessionId: "s1")
            #expect(t.store.onScreenAgent == "s1" && t.store.questionOpen)
        }
    }

    @Test func aFailedAnswerFromANotificationSaysSo() async throws {
        try await setup { t in
            let notice = try #require(await notify(t, "s1", permission))
            t.core.answerFailure = RPCFailure(-32603, "the Runner of this agent did not answer")
            await t.store.answerFromNotice(notice, .button(1))
            #expect(t.notifier.told == ["The answer was not sent: the Runner of this agent did not answer"])
        }
    }

    @Test func theDropdownAndThePanelAreNeverOpenTogether() async throws {
        try await setup { t in
            #expect(t.store.questions.supported)
            t.core.ask("s1", permission)
            #expect(await t.shows("s1", "p1"))
            t.store.open(agent: "s1", panel: .diff)
            t.store.toggleQuestion()
            #expect(t.store.questionOpen && t.store.panel == nil)
            t.store.toggle(.info)
            #expect(!t.store.questionOpen && t.store.panel == .info)
            t.store.toggleQuestion()
            t.store.open(agent: "s3")
            #expect(!t.store.questionOpen)
            t.store.toggleQuestion()
            #expect(!t.store.questionOpen, "a working agent asks nothing")
        }
    }

    @Test func anOlderCoreHasNoDropdown() async throws {
        try await setup(older: true) { t in
            #expect(!t.store.questions.supported)
            open(t, "s1")
            #expect(!t.store.questionOpen)
        }
    }

    @Test func aClickSendsTheAnswerWithTheQuestionsId() async throws {
        try await setup { t in
            t.core.ask("s1", permission)
            #expect(await t.shows("s1", "p1"))
            open(t, "s1")
            await t.store.answer(.yes(auto: false), session: "s1")
            #expect(t.answers == [FakeAnswer(session: "s1", question: "p1", answer: ["yes": [:]])])
            #expect(t.terminal("s1").typed.isEmpty, "Claude is answered through its hook")
            #expect(await waitUntil { !t.store.questionOpen }, "the question is gone")
        }
    }

    @Test func textToAPermissionIsTypedAfterTheAgentIsBackAtItsPrompt() async throws {
        try await setup { t in
            t.core.ask("s1", permission)
            #expect(await t.shows("s1", "p1"))
            open(t, "s1")
            t.core.holdsPrompt = true
            let sending = Task { await t.store.answer(.text("use find\ninstead"), session: "s1") }
            try await Task.sleep(for: .milliseconds(400))
            #expect(t.terminal("s1").typed.isEmpty, "not before the prompt is there")
            #expect(t.store.questions.isBusy("s1"))
            t.core.finishTurn("s1", saying: "Stopped.")
            await sending.value
            #expect(t.terminal("s1").typed == [.paste("use find\ninstead"), .key(.enter)])
            #expect(!t.store.questions.isBusy("s1"))
        }
    }

    @Test func nothingIsTypedWhenThePromptDoesNotCome() async throws {
        try await setup { t in
            t.core.ask("s1", permission)
            #expect(await t.shows("s1", "p1"))
            open(t, "s1")
            t.store.questions.promptLimit = .milliseconds(300)
            t.core.holdsPrompt = true
            await t.store.answer(.text("use find"), session: "s1")
            #expect(t.terminal("s1").typed.isEmpty)
            // The agent counts as working by now, so there is no dropdown to say it in.
            #expect(t.store.toast?.message.contains("The text was not sent") == true)
            t.core.finishTurn("s1", saying: "Stopped.")
            #expect(await t.shows("s1", nil))
            #expect(t.store.questions.draft("s1", "finished").text == "use find", "what was typed is not lost")
            guard case .failed = t.store.questions.phase("s1", "finished") else { Issue.record("the dropdown says so too"); return }
        }
    }

    /// Enter in a dialog that opened meanwhile would accept it.
    @Test func textIsNotTypedIntoAnotherQuestion() async throws {
        try await setup { t in
            t.core.ask("s1", permission)
            #expect(await t.shows("s1", "p1"))
            open(t, "s1")
            let terminal = t.terminal("s1")
            terminal.onType = { [core = t.core] in
                terminal.onType = nil
                core.ask("s1", Question(id: "p2", kind: .permission, title: "Wants to edit a file", text: "x", yesNo: true))
            }
            t.store.questions.enterDelay = .milliseconds(500)
            await t.store.answer(.text("go on"), session: "s1")
            #expect(terminal.typed == [.paste("go on")])
            // The unsent text is not put under the other question.
            #expect(t.store.questions.draft("s1", "p2").text.isEmpty)
            #expect(t.store.questions.draft("s1", "finished").text == "go on")
        }
    }

    @Test func nothingIsTypedIntoAnotherTerminal() async throws {
        try await setup { t in
            t.core.ask("s1", message)
            #expect(await t.shows("s1", "m1"))
            open(t, "s1")
            let first = t.terminal("s1"), replacement = RecordingTerminal()
            var used = first
            t.store.questions.terminal = { $0 == "s1" ? used : t.terminals[$0] }
            first.onType = { used = replacement }
            t.store.questions.enterDelay = .milliseconds(10)
            await t.store.answer(.text("yes please"), session: "s1")
            #expect(first.typed == [.paste("yes please")] && replacement.typed.isEmpty)
            #expect(t.terminal("s2").typed.isEmpty)
            #expect(t.store.toast?.message.contains("was not sent") == true || t.store.questionOpen)
        }
    }

    /// The owner looks at another agent while the steps run: they still go to the agent that was asked.
    @Test func switchingAgentsDoesNotMoveTheTyping() async throws {
        try await setup { t in
            t.core.ask("s1", message)
            #expect(await t.shows("s1", "m1"))
            open(t, "s1")
            t.terminal("s1").onType = { t.store.open(agent: "s2") }
            await t.store.answer(.text("fine"), session: "s1")
            #expect(t.terminal("s1").typed == [.paste("fine"), .key(.enter)])
            #expect(t.terminal("s2").typed.isEmpty)
        }
    }

    @Test func codexIsAnsweredWithItsOwnKeys() async throws {
        try await setup { t in
            var codex = try #require(t.store.session("s2"))
            codex.agent = .codex
            t.core.upsert(codex)
            t.core.ask("s2", permission)
            #expect(await t.shows("s2", "p1"))
            open(t, "s2")
            await t.store.answer(.yes(auto: false), session: "s2")
            #expect(t.terminal("s2").typed == [.key(.y)])
        }
    }

    @Test func anAnswerThatIsTooLateIsNotAppliedToTheNextQuestion() async throws {
        try await setup { t in
            t.core.ask("s1", permission)
            #expect(await t.shows("s1", "p1"))
            open(t, "s1")
            // Answered in the terminal, and another one asked, before the app heard of it.
            t.core.answerFailure = RPCFailure(-32009, "that question is not open any more")
            await t.store.answer(.yes(auto: false), session: "s1")
            #expect(t.terminal("s1").typed.isEmpty)
            #expect(t.store.toast?.message.contains("already") == true)
        }
    }

    @Test func withoutAWaitingHookOnlyTheTerminalIsOffered() async throws {
        try await setup { t in
            t.core.ask("s1", permission)
            #expect(await t.shows("s1", "p1"))
            open(t, "s1")
            t.core.answerFailure = RPCFailure(-32010, "no hook is waiting")
            await t.store.answer(.yes(auto: false), session: "s1")
            guard case .terminalOnly = t.store.questions.phase("s1", "p1") else { Issue.record("\(t.store.questions.phase("s1", "p1"))"); return }
            #expect(t.store.questionOpen)
        }
    }

    @Test func aRefusedAnswerCanBeSentAgain() async throws {
        try await setup { t in
            t.core.ask("s1", permission)
            #expect(await t.shows("s1", "p1"))
            open(t, "s1")
            t.core.answerFailure = RPCFailure(-32602, "the answer does not fit")
            await t.store.answer(.yes(auto: false), session: "s1")
            #expect(t.store.questions.phase("s1", "p1") == .failed("The answer was not sent: the answer does not fit"))
            #expect(!t.store.questions.isBusy("s1"))
        }
    }

    @Test func aFailureReadInTheDropdownDoesNotFollowToTheNextQuestion() async throws {
        try await setup { t in
            t.core.ask("s1", permission)
            #expect(await t.shows("s1", "p1"))
            open(t, "s1")
            t.core.answerFailure = RPCFailure(-32603, "Core is not connected")
            await t.store.answer(.yes(auto: false), session: "s1")
            #expect(t.store.questionOpen, "it is shown where the click was")
            // The question goes, as when Core starts again.
            t.core.ask("s1", message)
            #expect(await t.shows("s1", "m1"))
            #expect(t.store.questions.phase("s1", "m1") == .ready)
        }
    }

    /// Two questions of one agent's subagents, the second waiting behind the first.
    private func two(_ t: Setup) async -> (Question, Question) {
        var first = permission, second = permission
        first.count = 2; second.id = "p2"; second.count = 2; second.position = 2
        t.core.ask("s1", first, then: [second])
        #expect(await t.shows("s1", "p1"))
        return (first, second)
    }

    @Test func anAnswerFromTheDropdownLeavesItOpenForTheNextQuestion() async throws {
        try await setup { t in
            _ = await two(t)
            open(t, "s1")
            var draft = AnswerDraft(); draft.text = "for the first only"
            t.store.questions.setDraft(draft, "s1", "p1")
            await t.store.answer(.no, session: "s1")
            #expect(await t.shows("s1", "p2"))
            #expect(t.store.questionOpen)
            #expect(t.store.ask(for: "s1")?.place == "2 of 2")
            #expect(t.store.questions.phase("s1", "p2") == .ready && t.store.questions.draft("s1", "p2") == AnswerDraft())
            await t.store.answer(.no, session: "s1")
            #expect(await waitUntil { !t.store.questionOpen }, "after the last one it closes")
        }
    }

    @Test func aQuestionThatEndsElsewhereStillClosesIt() async throws {
        try await setup { t in
            let (_, second) = await two(t)
            open(t, "s1")
            t.core.ask("s1", second)
            #expect(await t.shows("s1", "p2"))
            #expect(!t.store.questionOpen)
        }
    }

    @Test func aNextQuestionThatComesLaterDoesNotOpenIt() async throws {
        try await setup { t in
            t.core.ask("s1", permission)
            #expect(await t.shows("s1", "p1"))
            open(t, "s1")
            await t.store.answer(.no, session: "s1")
            #expect(await waitUntil { !t.store.questionOpen })
            t.core.ask("s1", message)
            #expect(await t.shows("s1", "m1"))
            #expect(!t.store.questionOpen)
        }
    }

    /// A refusal leaves the question; its end later is not this dropdown's answer.
    @Test func aRefusedAnswerDoesNotKeepItOpenLater() async throws {
        try await setup { t in
            let (_, second) = await two(t)
            open(t, "s1")
            t.core.answerFailure = RPCFailure(-32602, "the answer does not fit")
            await t.store.answer(.no, session: "s1")
            t.core.ask("s1", second)
            #expect(await t.shows("s1", "p2"))
            #expect(!t.store.questionOpen)
        }
    }

    /// The half second after the dropdown moved on: a double click or a held Return is still the old one's.
    @Test func theNextQuestionTakesOnlyALaterPress() async throws {
        try await setup { t in
            _ = await two(t)
            open(t, "s1")
            let questions = t.store.questions
            #expect(questions.accepts("s1", "p1"), "a dropdown the owner just opened")
            let before = ProcessInfo.processInfo.systemUptime
            await t.store.answer(.no, session: "s1")
            #expect(await t.shows("s1", "p2"))
            let after = ProcessInfo.processInfo.systemUptime
            #expect(!questions.accepts("s1", "p2", now: before + 0.4))
            #expect(questions.accepts("s1", "p2", now: after + 0.6))
            questions.held = .init(began: before, isRepeat: false)
            #expect(!questions.accepts("s1", "p2", now: after + 0.6), "a button held since the question before")
            questions.held = .init(began: after + 0.55, isRepeat: true)
            #expect(!questions.accepts("s1", "p2", now: after + 0.6), "a held key")
            questions.held = .init(began: after + 0.55, isRepeat: false)
            #expect(questions.accepts("s1", "p2", now: after + 0.6))
        }
    }

    @Test func whatWasTypedStaysWithItsQuestion() async throws {
        try await setup { t in
            t.core.ask("s1", permission)
            #expect(await t.shows("s1", "p1"))
            var draft = AnswerDraft()
            draft.text = "half a sentence"
            t.store.questions.setDraft(draft, "s1", "p1")
            open(t, "s1")
            t.store.closeQuestion()
            t.store.open(agent: "s2"); t.store.open(agent: "s1")
            #expect(t.store.questions.draft("s1", "p1").text == "half a sentence")
            #expect(t.store.questions.draft("s1", "p2").text.isEmpty && t.store.questions.draft("s2", "p1").text.isEmpty)
        }
    }

    @Test func aFinishedTurnTakesTheNextMessage() async throws {
        try await setup { t in
            t.core.finishTurn("s1", saying: "All done.")
            #expect(await waitUntil { t.store.session("s1")?.question == nil && t.store.ask(for: "s1")?.text == "All done." })
            open(t, "s1")
            await t.store.answer(.text("now the tests"), session: "s1")
            #expect(t.answers == [FakeAnswer(session: "s1", question: nil, answer: ["text": "now the tests"])])
            #expect(t.terminal("s1").typed == [.paste("now the tests"), .key(.enter)])
        }
    }

    @Test func aClickIsForTheQuestionThatWasOnScreen() async throws {
        try await setup { t in
            let (_, second) = await two(t)
            open(t, "s1")
            // Another one took its place before the click was carried out.
            t.core.ask("s1", second)
            #expect(await t.shows("s1", "p2"))
            await t.store.answer(.yes(auto: false), session: "s1", question: "p1")
            await t.store.answer(.text("for the first"), session: "s1", question: "p1")
            #expect(t.answers.isEmpty && t.terminal("s1").typed.isEmpty)
            #expect(!t.store.questions.isBusy("s1"))
        }
    }

    @Test func aKeyIsForTheQuestionThatWasOnScreen() async throws {
        try await setup { t in
            t.core.ask("s1", permission)
            #expect(await t.shows("s1", "p1"))
            let reporting = t.store.ownerPressedAnswerKey("s1")
            // Before the call is made, the app hears of another question.
            let index = try #require(t.store.sessions.firstIndex { $0.id == "s1" })
            t.store.sessions[index].question?.id = "p2"
            await reporting?.value
            #expect(t.answers.isEmpty)
        }
    }

    @Test func aKeyCountsAgainAfterCoreCouldNotBeTold() async throws {
        try await setup { t in
            t.core.ask("s1", permission)
            #expect(await t.shows("s1", "p1"))
            t.core.answerFailure = RPCFailure(-32603, "Core is busy")
            await t.store.ownerAnsweredInTerminal("s1")
            t.core.answerFailure = nil
            await t.store.ownerAnsweredInTerminal("s1")
            await t.store.ownerAnsweredInTerminal("s1")
            #expect(t.answers == [FakeAnswer(session: "s1", question: "p1", answer: ["in_terminal": [:]])])
        }
    }

    @Test func afterATimeoutItIsNotSaidThatNothingWasSent() async throws {
        var policy = fastPolicy
        policy.requestTimeout = .milliseconds(400)
        try await setup(policy: policy) { t in
            t.core.ask("s1", permission)
            #expect(await t.shows("s1", "p1"))
            open(t, "s1")
            t.server.delays = ["sessions.answer": .seconds(2)]
            await t.store.answer(.text("use find"), session: "s1")
            #expect(t.store.questions.phase("s1", "p1") == .failed("It is not known whether the answer arrived. Look in the terminal."))
            #expect(t.store.questions.draft("s1", "p1").text == "use find")
            #expect(t.terminal("s1").typed.isEmpty && !t.store.questions.isBusy("s1"))
        }
    }

    /// Core takes an answer back when its hook is gone, and publishes the question again.
    @Test func aQuestionPublishedAgainAfterItsAnswerCanBeAnsweredAgain() async throws {
        try await setup { t in
            t.core.ask("s1", permission)
            #expect(await t.shows("s1", "p1"))
            open(t, "s1")
            t.core.answersNotHandedOut = true
            await t.store.answer(.yes(auto: false), session: "s1")
            #expect(t.store.questions.phase("s1", "p1") == .sent)
            t.core.ask("s1", permission)
            #expect(await waitUntil { t.store.questions.phase("s1", "p1") == .ready })
            await t.store.answer(.yes(auto: false), session: "s1")
            #expect(t.answers.count == 2)
        }
    }

    @Test func aQuestionThatLeftAndCameBackWhileItsAnswerWasSentCanBeAnsweredAgain() async throws {
        try await setup { t in
            t.core.ask("s1", permission)
            #expect(await t.shows("s1", "p1"))
            open(t, "s1")
            t.core.answersNotHandedOut = true
            t.server.delays = ["sessions.answer": .milliseconds(300)]
            var draft = AnswerDraft(); draft.text = "kept"
            t.store.questions.setDraft(draft, "s1", "p1")
            let sending = Task { await t.store.answer(.yes(auto: false), session: "s1") }
            #expect(await waitUntil { t.store.questions.isBusy("s1") })
            let index = try #require(t.store.sessions.firstIndex { $0.id == "s1" })
            t.store.sessions[index].question = nil
            t.store.sessions[index].question = permission
            await sending.value
            #expect(t.store.questions.phase("s1", "p1") == .ready)
            #expect(t.store.questions.draft("s1", "p1").text == "kept")
        }
    }

    @Test(arguments: [(-32602, "The answer was not sent"), (0, "It is not known whether the answer arrived")])
    func aFailureNeverOpensTheDropdownAgain(code: Int, words: String) async throws {
        var policy = fastPolicy
        policy.requestTimeout = .milliseconds(600)
        try await setup(policy: policy) { t in
            t.core.ask("s1", permission)
            #expect(await t.shows("s1", "p1"))
            open(t, "s1")
            if code != 0 { t.core.answerFailure = RPCFailure(code, "the answer does not fit") }
            t.server.delays = ["sessions.answer": .milliseconds(code != 0 ? 300 : 2000)]
            let sending = Task { await t.store.answer(.text("use find"), session: "s1") }
            #expect(await waitUntil { t.store.questions.isBusy("s1") })
            t.store.closeQuestion()
            await sending.value
            #expect(!t.store.questionOpen)
            let ask = try #require(t.store.ask(for: "s1"))
            #expect(t.store.barTitle(ask, session: "s1") == words)
            t.store.toggleQuestion()
            guard case .failed = t.store.questions.phase("s1", "p1") else { Issue.record("the dropdown says why"); return }
            #expect(t.store.questions.draft("s1", "p1").text == "use find")
            #expect(t.store.barTitle(ask, session: "s1") == ask.title, "the open dropdown says it")
            t.store.closeQuestion()
            #expect(t.store.barTitle(ask, session: "s1") == ask.title, "it was read")
        }
    }

    @Test(arguments: [SessionState.done, .failed, nil])
    func whatWasKeptForAnAgentGoesWhenItEnds(end: SessionState?) async throws {
        try await setup { t in
            for id in ["s1", "s3"] {
                t.core.ask(id, permission)
                #expect(await t.shows(id, "p1"))
                var draft = AnswerDraft(); draft.text = "half"
                t.store.questions.setDraft(draft, id, "p1")
                t.store.questions.failed(id, "not sent")
                await t.store.ownerAnsweredInTerminal(id)
                t.core.ask(id, permission)
                #expect(await t.shows(id, "p1"))
            }
            let index = try #require(t.store.sessions.firstIndex { $0.id == "s1" })
            if let end { t.store.sessions[index].state = end } else { t.store.sessions.remove(at: index) }
            #expect(t.store.questions.draft("s1", "p1") == AnswerDraft() && t.store.questions.phase("s1", "p1") == .ready)
            #expect(t.store.questions.reported["s1"] == nil)
            #expect(t.store.questions.draft("s3", "p1").text == "half" && t.store.questions.phase("s3", "p1") == .failed("not sent"))
            #expect(t.store.questions.reported["s3"] == ["p1"])
        }
    }

    @Test(arguments: [QuestionKind.permission, .plan, .choice, .message])
    func aKeyInTheTerminalEndsOnlyADialogCoreCannotSee(kind: QuestionKind) async throws {
        try await setup { t in
            t.core.ask("s1", Question(id: "k", kind: kind, title: "t", text: "x"))
            #expect(await t.shows("s1", "k"))
            await t.store.ownerAnsweredInTerminal("s1")
            await t.store.ownerAnsweredInTerminal("s1")
            let expected = kind == .permission || kind == .plan ? [FakeAnswer(session: "s1", question: "k", answer: ["in_terminal": [:]])] : []
            #expect(t.answers == expected)
            #expect(t.store.toast == nil)
        }
    }
}
