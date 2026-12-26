import Foundation

// The Questions screen (docs/superpowers/specs/2026-12-23-answer-and-find-design.md, section 1). It shows the
// dropdown's content and answers by the dropdown's path; here are only its order and its keys.

/// One line of the screen.
public struct OpenQuestion: Equatable, Identifiable, Sendable {
    public var session: Session
    public var ask: AgentAsk
    /// Another question of the same agent is another line.
    public var id: String { "\(session.id)/\(ask.key)" }
    /// When it was asked, or when the agent last said anything.
    public var since: Date
}

public enum QuestionKeyPress: Equatable, Sendable {
    case yes, no, digit(Int), skip
    /// Return: sends what was picked, else opens the next line.
    case enter
}

extension AppStore {
    /// Every question that is open, the oldest first; skipped ones at the end.
    public var openQuestions: [OpenQuestion] {
        let all = waiting(finished: false).sorted { $0.since < $1.since }
        let skipped = questions.skipped
        return all.filter { !skipped.contains($0.id) } + skipped.compactMap { id in all.first { $0.id == id } }
    }

    /// Turns that ended with nothing asked, the oldest first.
    public var finishedTurns: [OpenQuestion] { waiting(finished: true).sorted { $0.since < $1.since } }

    private func waiting(finished: Bool) -> [OpenQuestion] {
        sessions.compactMap { session in
            guard session.state == .waitingOnMe, session.isFinishedTurn == finished else { return nil }
            // Interrupted, or a reason this app has no words for: it needs the owner all the same, and only
            // its terminal says why.
            let ask = ask(for: session.id) ?? AgentAsk(key: "waiting", kind: .terminal, title: AgentAsk.words(for: session))
            return OpenQuestion(session: session, ask: ask, since: session.question?.askedAt ?? lastActivity(of: session.id) ?? session.createdAt)
        }
    }

    /// The one that is open on the screen.
    public var activeQuestion: OpenQuestion? {
        let open = openQuestions
        return open.first { $0.id == questions.chosen } ?? open.first
    }

    /// Answered from here: by a click that Claude's hook takes, or by typing into a terminal that runs here.
    /// Any other agent is opened.
    public func canAnswerHere(_ question: OpenQuestion) -> Bool {
        if case .terminalOnly = questions.phase(question.session.id, question.ask.key) { return false }
        guard question.ask.kind != .terminal, question.ask.kind != .unknown else { return false }
        // `.choices` stands for any answer that a dialog takes without typing.
        return !AnswerControls.needsTyping(.choices([:]), kind: question.ask.kind, agent: question.session.agent)
            || questions.terminal?(question.session.id)?.canType == true
    }

    /// The owner came to the screen: its first question is the one asked for, and none is drawn yet.
    func enteredQuestions() {
        questions.drawn = [:]
        questions.ownerChose = activeQuestion?.id
    }

    public func showQuestion(_ id: String) {
        questions.chosen = id
        questions.ownerChose = id
    }

    /// Goes to the end of the list; nothing is sent.
    public func skipQuestion() {
        guard let active = activeQuestion else { return }
        questions.skipped.removeAll { $0 == active.id }
        questions.skipped.append(active.id)
        questions.chosen = nil
        questions.ownerChose = openQuestions.first?.id
    }

    /// The open question is on screen: its keys work from now.
    public func questionDrawn(_ id: String, at now: TimeInterval = ProcessInfo.processInfo.systemUptime) {
        questions.drawn[id] = now
    }

    public func questionTextTyped(at now: TimeInterval) { questions.typedAt = now }

    /// For a key that lands outside every field. Shortly after typing in one it is still a letter of the
    /// sentence, whose question may have ended under it: the key does nothing, and the pause starts again.
    public func holdsKeyAfterTyping(at now: TimeInterval) -> Bool {
        guard let typed = questions.typedAt, now < typed + QuestionsModel.typingPause else { return false }
        questions.typedAt = now
        return true
    }

    /// Whether a press that began then may answer: never one that began before the question was drawn, or a
    /// held key. A question that came up by itself also waits half a second, as in the dropdown.
    public func takesAnswer(_ id: String, began: TimeInterval, isRepeat: Bool = false) -> Bool {
        guard !isRepeat, let drawn = questions.drawn[id] else { return false }
        return questions.ownerChose == id ? began > drawn : began >= drawn + QuestionsModel.settleTime
    }

    @discardableResult
    public func pressQuestionKey(_ key: QuestionKeyPress, began: TimeInterval, isRepeat: Bool = false) -> Task<Void, Never>? {
        guard let active = activeQuestion, !isRepeat, !holdsKeyAfterTyping(at: began) else { return nil }
        if key == .skip { skipQuestion(); return nil }
        let id = active.session.id, ask = active.ask
        var draft = questions.draft(id, ask.key)
        let controls = AnswerControls.of(ask, agent: active.session.agent, answers: agentKinds.answerWay(of: active.session.agent),
                                         canType: true, terminalOnly: false,
                                         busy: questions.isBusy(id) || questions.phase(id, ask.key) == .sent, draft: draft)
        let answerable = canAnswerHere(active) && takesAnswer(active.id, began: began)
        var answer: QuestionAnswer?
        switch key {
        case .yes, .no:
            // Every kind that yes or no answers; a plan is not put into auto mode by one letter.
            let answersYesOrNo = ask.kind == .permission || ask.kind == .plan || (ask.kind == .message && ask.yesNo)
            // A partial permission takes no Yes; its No goes.
            if answersYesOrNo, key == .no || !ask.incomplete {
                answer = key == .yes ? .yes(auto: false) : .no
            }
        case .digit(let digit):
            guard ask.kind == .choice, answerable, controls.choicesEnabled else { return nil }
            // The first question without a pick.
            let index = ask.questions.indices.first { draft.picked[$0]?.isEmpty != false } ?? 0
            guard ask.questions.indices.contains(index), ask.questions[index].options.indices.contains(digit - 1) else { return nil }
            let question = ask.questions[index], label = question.options[digit - 1].label
            if controls.sendsOnPick { answer = .choices([question.question: label]); break }
            draft.pick(label, question: index, multi: question.multi)
            questions.setDraft(draft, id, ask.key)
        case .enter:
            if ask.kind == .choice, let send = controls.send, send.enabled { answer = send.answer; break }
            let open = openQuestions
            if let at = open.firstIndex(where: { $0.id == active.id }), open.count > 1 { showQuestion(open[(at + 1) % open.count].id) }
        case .skip: break
        }
        guard let answer, answerable, !questions.isBusy(id) else { return nil }
        return Task { await self.answer(answer, session: id, question: ask.key) }
    }
}
