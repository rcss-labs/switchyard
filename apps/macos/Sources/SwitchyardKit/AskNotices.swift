import Foundation

// Answer from the notification (docs/superpowers/specs/2026-12-23-answer-and-find-design.md, section 2).

/// A notification about one question, with the answers it offers.
public struct AskNotice: Equatable, Sendable {
    public struct Choice: Equatable, Sendable {
        public var title: String
        public var answer: QuestionAnswer
    }
    /// Another post with the same id replaces this one.
    public var id: String
    public var sessionId: String
    /// The `AgentAsk.key` of the question that is shown: an answer goes to it and to no other.
    public var key: String
    public var title: String
    public var body: String
    public var choices: [Choice] = []
    /// The system's text field.
    public var reply = false
    /// A reply to one choice is the owner's own answer to it.
    var replyQuestion: String?
    /// An "Open" button, where the buttons cannot say everything.
    public var open = false
    /// Until the question ends, or the agent of a finished turn works again; anything else goes after a few seconds.
    public var stays = false

    public func answer(reply text: String) -> QuestionAnswer {
        replyQuestion.map { .choices([$0: plainAnswer(text)]) } ?? .text(plainAnswer(text))
    }

    /// `canType`: the agent's terminal runs here. Without it, only what Claude's hook takes is offered.
    static func of(_ session: Session, ask: AgentAsk, id: String, name: String, canType: Bool, answers: AnswerWay) -> AskNotice {
        let what: String? = switch ask.kind {
        case .permission: ask.detail ?? ask.text
        case .choice: ask.questions.map(\.question).joined(separator: "\n")
        case .plan, .message, .finished: ask.text
        case .terminal, .unknown: nil
        }
        // A choice and a message say what they ask themselves.
        var body = (ask.kind == .choice || ask.kind == .message) ? what ?? ask.title : [ask.title, what].compactMap { $0 }.joined(separator: ": ")
        if ask.incomplete { body += "\n" + AnswerControls.answerYesInTerminal }
        else if ask.kind == .permission && !ask.brief { body += "\n" + AnswerControls.openToAnswerYes }
        var notice = AskNotice(id: id, sessionId: session.id, key: ask.key, title: name, body: body)
        let typed = AnswerControls.needsTyping(.choices([:]), kind: ask.kind, agent: session.agent)
        guard canType || !typed, ask.kind != .terminal, ask.kind != .unknown, answers != .unknown else { notice.open = true; return notice }
        let no = Choice(title: "No", answer: .no)
        let yesNo = [Choice(title: "Yes", answer: .yes(auto: false)), no]
        switch ask.kind {
        // Not brief: no Yes here, and no reply box; the open button answers it.
        case .permission where !ask.brief && !ask.incomplete:
            notice.choices = [no]
            notice.open = true
        case .permission, .plan: notice.choices = ask.incomplete ? [no] : yesNo; notice.reply = canType && answers != .api
        case .message: notice.choices = ask.yesNo ? yesNo : []; notice.reply = true
        case .finished: notice.reply = true
        case .choice:
            guard ask.questions.count == 1, let question = ask.questions.first, !question.multi else { notice.open = true; break }
            let offered = question.options.count <= 3 ? question.options.count : 2
            notice.choices = question.options.prefix(offered).map { Choice(title: $0.label, answer: .choices([question.question: $0.label])) }
            notice.open = offered < question.options.count
            notice.reply = true
            notice.replyQuestion = question.question
        case .terminal, .unknown: break
        }
        // A finished turn too: its Reply must not go while the owner types in it.
        notice.stays = ask.kind != .finished || notice.reply
        return notice
    }
}

/// What the owner did on a notification.
public enum NoticeReply: Equatable, Sendable {
    case button(Int)
    case text(String)
}

extension AppStore {
    static let alreadyAnswered = "That question is already answered."

    /// Core says an agent waits: with the question's answers where there is one.
    func postAsk(sessionId id: String, questionId: String?, kind: NoticeKind, title: String, body: String) async {
        func matches() -> Bool {
            guard let session = session(id) else { return false }
            return questionId.map { session.question?.id == $0 } ?? session.isFinishedTurn
        }
        // The notice may come before the change of the session.
        if !matches(), let fresh = try? await client.getSession(id) { take(fresh) }
        guard matches(), let session = session(id), let ask = ask(for: id) else {
            notifier.post(kind: kind, title: title, body: body, sessionId: id, connector: nil)
            return
        }
        // The same question again replaces its notification.
        let out = askNotices[id].flatMap { $0.key == ask.key ? $0.id : nil }
        let notice = AskNotice.of(session, ask: ask, id: out ?? "ask-\(id)-\(UUID().uuidString)", name: self.title(for: session),
                                  canType: questions.terminal?(id)?.canType == true, answers: agentKinds.answerWay(of: session.agent))
        askNotices[id] = notice
        notifier.ask(notice)
    }

    /// The question ended: its notification goes.
    func withdrawAnswered() {
        for (id, notice) in askNotices where ask(for: id)?.key != notice.key {
            askNotices[id] = nil
            notifier.withdraw(notice.id)
        }
    }

    /// An answer from a notification. It goes to the question that the notification showed, or nowhere.
    public func answerFromNotice(_ notice: AskNotice, _ reply: NoticeReply) async {
        let id = notice.sessionId
        // The app may have been started by this click.
        for _ in 0..<100 where !hasLoaded { try? await Task.sleep(for: .milliseconds(100)) }
        func tell(_ sentence: String) { notifier.tell(notice.id, title: notice.title, body: sentence, sessionId: id) }
        /// What was typed for a question that is over waits in the agent's field for the next message.
        func over() {
            if case .text(let text) = reply, !plainAnswer(text).isEmpty { keepForNextMessage(plainAnswer(text), session: id) }
            tell(Self.alreadyAnswered)
        }
        // A finished turn has no id of its own: only the notification that is still out is for this one.
        guard let ask = ask(for: id), ask.key == notice.key, ask.kind != .finished || askNotices[id]?.id == notice.id,
              !questions.isBusy(id) else { return over() }
        let answer: QuestionAnswer
        switch reply {
        case .button(let index):
            guard notice.choices.indices.contains(index) else { return }
            answer = notice.choices[index].answer
        case .text(let text):
            guard !plainAnswer(text).isEmpty else { return }
            answer = notice.answer(reply: text)
        }
        // Acted on: a later change must not take away what is said about it.
        askNotices[id] = nil
        switch await self.answer(answer, session: id, question: notice.key) {
        case .sent: notifier.withdraw(notice.id)
        case .over: over()
        case .failed(let sentence): tell(sentence)
        }
    }
}

/// A notifier that only shows text: a question's notification has no buttons there.
extension Notifying {
    public func ask(_ notice: AskNotice) { post(kind: .waitingOnYou, title: notice.title, body: notice.body, sessionId: notice.sessionId, connector: nil) }
    public func withdraw(_ id: String) {}
    public func tell(_ id: String, title: String, body: String, sessionId: String) {
        post(kind: .waitingOnYou, title: title, body: body, sessionId: sessionId, connector: nil)
    }
}
