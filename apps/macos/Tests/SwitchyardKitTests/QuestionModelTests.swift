import Foundation
import Testing
@testable import SwitchyardKit

/// What Core says about a question, what the bar says and which answers the dropdown offers.
@Suite struct QuestionModelTests {
    private func decode(_ question: String) throws -> Session {
        let json = #"{"id":"s","name":"n","agent":"claude","host":"local","workspace_kind":"scratch","path":"/p","state":"waiting_on_me","waiting_reason":"terminal","created_at":"2026-01-01T00:00:00Z","question":\#(question)}"#
        return try CoreJSON.decoder.decode(Session.self, from: Data(json.utf8))
    }

    private func waiting(_ question: Question?, reason: WaitingReason = .terminal, agent: AgentKind = .claude) -> Session {
        var s = Session(id: "s", name: "n", agent: agent, state: .waitingOnMe, waitingReason: reason)
        s.question = question
        return s
    }

    private func ask(_ question: Question?, reason: WaitingReason = .terminal, lastMessage: String? = nil) throws -> AgentAsk {
        try #require(AgentAsk.of(waiting(question, reason: reason), lastMessage: lastMessage))
    }

    private let permission = Question(id: "q1", kind: .permission, title: "Wants to run a command", text: "Lists the files", detail: "ls -la", yesNo: true)
    private let plan = Question(id: "q2", kind: .plan, title: "Has a plan for you", text: "1. Do it")
    private let one = Question(id: "q3", kind: .choice, title: "Which database?", text: "Which database?",
                               questions: [ChoiceQuestion(question: "Which database?", header: "Database", options: [.init(label: "DocumentDB"), .init(label: "Mongo")])])
    private let two = Question(id: "q4", kind: .choice, title: "Which region?", text: "Which region?", questions: [
        ChoiceQuestion(question: "Which region?", options: [.init(label: "eu-west-1"), .init(label: "us-east-1")]),
        ChoiceQuestion(question: "What to add?", multi: true, options: [.init(label: "Alarms"), .init(label: "Backups"), .init(label: "Logs")]),
    ])
    private let message = Question(id: "q5", kind: .message, title: "Should I apply it?", text: "Should I apply it?", yesNo: true)

    private let openCode = AgentKind(rawValue: "opencode")!

    private func controls(_ ask: AgentAsk, agent: AgentKind = .claude, answers: AnswerWay = .hook, canType: Bool = true, terminalOnly: Bool = false,
                          busy: Bool = false, draft: AnswerDraft = .init()) -> AnswerControls {
        AnswerControls.of(ask, agent: agent, answers: answers, canType: canType, terminalOnly: terminalOnly, busy: busy, draft: draft)
    }

    @Test func anApiPermissionHasYesAndNoAndNoTypingField() throws {
        let c = controls(try ask(permission), agent: openCode, answers: .api)
        #expect(c.buttons.map(\.title) == ["Yes", "No"])
        #expect(c.field == nil && c.send == nil && c.reason == nil)
    }

    @Test func aMessageQuestionOfAnApiKindHasTheAnswerBox() throws {
        let c = controls(try ask(message), agent: openCode, answers: .api)
        #expect(c.field != nil && c.send?.title == "Send")
    }

    @Test func anUnknownAnswerWayOffersNoControlsAndSaysWhereToAnswer() throws {
        for question in [permission, message] {
            let c = controls(try ask(question), agent: openCode, answers: .unknown)
            #expect(c.buttons.isEmpty && c.field == nil && c.send == nil)
            #expect(c.reason == AgentKinds.answerInTerminal && c.opensTerminal)
        }
    }

    private let partial = Question(id: "q8", kind: .permission, title: "Wants to run a command; only its parts are known", text: "Runs two commands",
                                   detail: "rm -rf build\nmake", incomplete: true)

    @Test func aMissingIncompleteFlagDecodesAsFalse() throws {
        let plain = try CoreJSON.decoder.decode(Question.self, from: Data(#"{"id":"q","kind":"permission","title":"t","text":"x"}"#.utf8))
        let flagged = try CoreJSON.decoder.decode(Question.self, from: Data(#"{"id":"q","kind":"permission","title":"t","text":"x","incomplete":true}"#.utf8))
        #expect(!plain.incomplete && flagged.incomplete)
    }

    @Test func aMissingBriefFlagDecodesAsFalse() throws {
        let plain = try CoreJSON.decoder.decode(Question.self, from: Data(#"{"id":"q","kind":"permission","title":"t","text":"x"}"#.utf8))
        let flagged = try CoreJSON.decoder.decode(Question.self, from: Data(#"{"id":"q","kind":"permission","title":"t","text":"x","brief":true}"#.utf8))
        #expect(!plain.brief && flagged.brief)
    }

    @Test func aPartialPermissionHasNoYesButNoAndTheSentenceToAnswerInTheTerminal() throws {
        let answer = try ask(partial)
        #expect(answer.incomplete)
        let c = controls(answer)
        #expect(c.buttons.map(\.title) == ["No"])
        #expect(c.hint == AnswerControls.answerYesInTerminal)
    }

    @Test func anOrdinaryPermissionKeepsItsYesWhateverYesNoSays() throws {
        let c = controls(try ask(Question(id: "q9", kind: .permission, title: "Wants to run a command", text: "ls", yesNo: false)))
        #expect(c.buttons.map(\.title) == ["Yes", "No"] && c.hint == nil)
    }

    @Test func aClaudePermissionStillHasTheTypingField() throws {
        let c = controls(try ask(permission))
        #expect(c.field?.placeholder == "No, do this instead…" && !c.opensTerminal)
    }

    private func draft(_ text: String) -> AnswerDraft { var d = AnswerDraft(); d.text = text; return d }

    @Test func aSessionCarriesItsQuestion() throws {
        let s = try decode(#"{"id":"q","kind":"choice","title":"Which?","text":"Which?","yes_no":false,"questions":[{"question":"Which?","header":"H","multi":true,"options":[{"label":"A","description":"a"}]}],"from":"Explore","position":2,"count":3,"asked_at":"2026-01-01T00:00:00Z"}"#)
        let q = try #require(s.question)
        #expect(q.kind == .choice && q.title == "Which?" && q.from == "Explore" && q.position == 2 && q.count == 3 && q.askedAt != nil)
        #expect(q.questions == [ChoiceQuestion(question: "Which?", header: "H", multi: true, options: [.init(label: "A", description: "a")])])
        let back = try CoreJSON.decoder.decode(Session.self, from: CoreJSON.encoder.encode(s))
        #expect(back.question == q)
    }

    @Test func aQuestionFromANewerCoreNeverHidesTheAgent() throws {
        #expect(try decode(#"{"id":"q","kind":"poll","title":"t","text":"x"}"#).question?.kind == .unknown)
        #expect(try decode(#"{"kind":1}"#).question == nil)
    }

    @Test func stepsAreReadAsCoreSendsThem() throws {
        let json = #"[{"key":"escape"},{"wait":"prompt"},{"paste":"do this\ninstead"},{"key":"enter"},{"key":"y"}]"#
        let steps = try CoreJSON.decoder.decode([TerminalStep].self, from: Data(json.utf8))
        #expect(steps == [.key(.escape), .waitForPrompt, .paste("do this\ninstead"), .key(.enter), .key(.y)])
        // A step this app does not know must not be skipped: the others would be typed without it.
        for bad in [#"[{"key":"y"},{"click":1}]"#, #"[{"key":"tab"}]"#, #"[{"wait":"moon"}]"#] {
            #expect(throws: (any Error).self) { try CoreJSON.decoder.decode([TerminalStep].self, from: Data(bad.utf8)) }
        }
    }

    @Test func answersAreWrittenAsTheContractSays() {
        #expect(QuestionAnswer.yes(auto: false).json == ["yes": [:]])
        #expect(QuestionAnswer.yes(auto: true).json == ["yes": ["mode": "auto"]])
        #expect(QuestionAnswer.no.json == ["no": [:]])
        #expect(QuestionAnswer.choices(["Q?": "A, B"]).json == ["choices": ["Q?": "A, B"]])
        #expect(QuestionAnswer.text("hi").json == ["text": "hi"])
        #expect(QuestionAnswer.inTerminal.json == ["in_terminal": [:]])
    }

    @Test func theBarSaysWhatTheAgentWants() throws {
        for q in [permission, plan, one, message] { #expect(try ask(q).title == q.title) }
        #expect(AgentAsk.words(for: waiting(permission)) == "Wants to run a command")
        #expect(AgentAsk.words(for: waiting(nil, reason: .question)) == "Finished, your turn")
        #expect(AgentAsk.words(for: waiting(nil, reason: .terminal)) == "Asks something in its terminal")
        #expect(AgentAsk.words(for: waiting(nil, reason: .interrupted)) == "Stopped in the middle of its work")
        #expect(AgentAsk.words(for: waiting(nil, reason: .unknown)) == "Waiting for you")
        #expect(AgentAsk.shortWords(for: waiting(one)) == "Asks you")
        #expect(AgentAsk.shortWords(for: waiting(message)) == "Asks you")
        #expect(AgentAsk.shortWords(for: waiting(plan)) == "Has a plan for you")
        #expect(AgentAsk.of(waiting(nil, reason: .interrupted)) == nil)
        #expect(AgentAsk.of(Session(id: "s", name: "n", state: .running)) == nil)
    }

    @Test func theDropdownShowsWhatIsAskedOnce() throws {
        var q = permission
        q.from = "Explore"; q.position = 2; q.count = 3
        let a = try ask(q)
        #expect(a.text == "Lists the files" && a.detail == "ls -la" && a.place == "2 of 3" && a.asker == "Explore")
        q.text = q.title
        #expect(try ask(q).text == nil)
        #expect(try ask(permission).place == nil)
        #expect(try ask(one).text == nil, "each question is shown with its options")
        let finished = try ask(nil, reason: .question, lastMessage: "All done.")
        #expect(finished.kind == .finished && finished.text == "All done." && finished.questionId == nil)
        #expect(try ask(nil, reason: .terminal).kind == .terminal)
        #expect(try ask(permission).key == "q1" && ask(nil, reason: .question).key == "finished")
    }

    @Test func aPermissionOffersYesNoAndAnotherWay() throws {
        let c = controls(try ask(permission))
        #expect(c.buttons.map(\.title) == ["Yes", "No"] && c.buttons.map(\.answer) == [.yes(auto: false), .no])
        #expect(c.buttons.map(\.primary) == [true, false] && c.buttons.allSatisfy(\.enabled))
        #expect(c.field?.placeholder == "No, do this instead…" && c.field?.enabled == true && c.send?.enabled == false)
        let typed = controls(try ask(permission), draft: draft("  use ls\u{1b}[31m\r\nplease \n"))
        #expect(typed.send?.answer == .text("use ls[31m\nplease") && typed.send?.enabled == true)
    }

    @Test func aPlanOffersTheTwoWaysToGoOn() throws {
        let c = controls(try ask(plan))
        #expect(c.buttons.map(\.title) == ["Yes, auto mode", "Yes, ask me about edits"])
        #expect(c.buttons.map(\.answer) == [.yes(auto: true), .yes(auto: false)] && c.buttons.map(\.primary) == [true, false])
        #expect(c.field?.placeholder == "What should change?")
    }

    @Test func aMessageHasYesAndNoOnlyWhenTheyAnswerIt() throws {
        #expect(controls(try ask(message, reason: .question)).buttons.map(\.title) == ["Yes", "No"])
        var open = message
        open.yesNo = false
        let c = controls(try ask(open, reason: .question))
        #expect(c.buttons.isEmpty && c.field?.placeholder == "Your answer…")
        #expect(controls(try ask(nil, reason: .question)).field?.placeholder == "Write the next message…")
        let terminal = controls(try ask(nil, reason: .terminal))
        #expect(terminal.buttons.isEmpty && terminal.field == nil && terminal.send == nil)
    }

    @Test func oneQuestionWithOneChoiceIsSentByTheClick() throws {
        let c = controls(try ask(one))
        #expect(c.sendsOnPick && c.choicesEnabled && c.field == nil && c.buttons.isEmpty)
        var d = AnswerDraft()
        #expect(controls(try ask(one), draft: d).send?.enabled == false)
        d.pick("DocumentDB", question: 0, multi: false)
        d.setOwn("Aurora instead", question: 0, multi: false)
        #expect(d.choices(for: one.questions) == ["Which database?": "Aurora instead"], "an own answer takes the choice's place")
        d.pick("Mongo", question: 0, multi: false)
        #expect(d.choices(for: one.questions) == ["Which database?": "Mongo"])
    }

    @Test func severalQuestionsAreSentWhenAllAreAnswered() throws {
        let asked = try ask(two)
        #expect(!controls(asked).sendsOnPick)
        var d = AnswerDraft()
        d.pick("eu-west-1", question: 0, multi: false)
        #expect(controls(asked, draft: d).send?.enabled == false)
        d.pick("Logs", question: 1, multi: true)
        d.pick("Alarms", question: 1, multi: true)
        d.pick("Backups", question: 1, multi: true)
        d.pick("Backups", question: 1, multi: true)
        d.setOwn(" dashboards ", question: 1, multi: true)
        // The options' own order, however they were clicked.
        let choices = ["Which region?": "eu-west-1", "What to add?": "Alarms, Logs, dashboards"]
        #expect(controls(asked, draft: d).send?.answer == .choices(choices) && controls(asked, draft: d).send?.enabled == true)
    }

    @Test func withTheTerminalElsewhereOnlyWhatNeedsNoTypingWorks() throws {
        let claude = controls(try ask(permission), canType: false, draft: draft("x"))
        #expect(claude.buttons.allSatisfy(\.enabled) && claude.field?.enabled == false && claude.send?.enabled == false && claude.reason != nil)
        let codex = controls(try ask(permission), agent: .codex, canType: false, draft: draft("x"))
        #expect(codex.buttons.allSatisfy { !$0.enabled } && codex.field?.enabled == false && codex.reason != nil)
        #expect(controls(try ask(one), canType: false).choicesEnabled)
        let message = controls(try ask(message, reason: .question), canType: false, draft: draft("x"))
        #expect(message.buttons.allSatisfy { !$0.enabled } && message.field?.enabled == false)
        #expect(controls(try ask(permission)).reason == nil)
    }

    @Test func nothingCanBeClickedTwiceOrWithoutAHook() throws {
        for c in [controls(try ask(permission), busy: true, draft: draft("x")), controls(try ask(permission), terminalOnly: true, draft: draft("x"))] {
            #expect(c.buttons.allSatisfy { !$0.enabled } && c.field?.enabled != true && c.send?.enabled != true && !c.choicesEnabled)
        }
        #expect(controls(try ask(permission), terminalOnly: true).buttons.isEmpty, "only Show in terminal is offered")
        let unknown = controls(try ask(Question(id: "u", kind: .unknown, title: "t", text: "x")))
        #expect(unknown.buttons.isEmpty && unknown.field == nil)
    }
}

/// The desktop notice of a question takes the same answers as the question's controls.
@Suite struct QuestionNoticeAnswerTests {
    private let openCode = AgentKind(rawValue: "opencode")!

    private func notice(_ question: Question, answers: AnswerWay) throws -> AskNotice {
        var session = Session(id: "s", name: "Fix", agent: openCode, workspaceKind: .scratch, path: "/p", state: .waitingOnMe, waitingReason: .terminal, createdAt: Date())
        session.question = question
        let ask = try #require(AgentAsk.of(session, lastMessage: nil))
        return AskNotice.of(session, ask: ask, id: "n", name: "Fix", canType: false, answers: answers)
    }

    @Test func aNoticeOfAPermissionThatIsNotBriefHasNoYesAndOpens() throws {
        let question = Question(id: "q1", kind: .permission, title: "Wants to run a command", text: "ls", detail: "rm -rf build\nmake")
        let n = try notice(question, answers: .hook)
        #expect(n.choices.map(\.title) == ["No"] && n.open && !n.reply)
        #expect(n.body.contains(AnswerControls.openToAnswerYes))
    }

    @Test func anApiPermissionNoticeHasYesAndNoAndNoReplyBox() throws {
        let question = Question(id: "q1", kind: .permission, title: "Wants to run a command", text: "ls", detail: "ls", yesNo: true, brief: true)
        let n = try notice(question, answers: .api)
        #expect(n.choices.map(\.title) == ["Yes", "No"] && !n.reply && !n.open)
    }

    @Test func aPartialPermissionNoticeHasNoYesAndSaysToAnswerYesInTheTerminal() throws {
        let question = Question(id: "q1", kind: .permission, title: "Wants to run a command; only its parts are known", text: "ls", detail: "rm -rf build", incomplete: true)
        let n = try notice(question, answers: .hook)
        #expect(n.choices.map(\.title) == ["No"])
        #expect(n.body.contains(AnswerControls.answerYesInTerminal))
    }

    @Test func anUnknownAnswerWayNoticeHasNoChoicesAndOpensTheQuestion() throws {
        let question = Question(id: "q1", kind: .permission, title: "Wants to run a command", text: "ls", yesNo: true)
        let n = try notice(question, answers: .unknown)
        #expect(n.choices.isEmpty && !n.reply && n.open)
    }
}
