import Foundation

/// The dropdown of the orange bar: opening it, sending an answer and typing what Core says to type.
extension AppStore {
    /// What the bar of this agent says; nil when it waits for nothing that the dropdown is about.
    public func ask(for id: String) -> AgentAsk? {
        session(id).flatMap { AgentAsk.of($0, lastMessage: lastMessage(of: id)) }
    }

    public func toggleQuestion() {
        if questionOpen { closeQuestion(); return }
        guard questions.supported, let id = onScreenAgent, ask(for: id) != nil else { return }
        closePanel()
        questionOpen = true
    }

    public func closeQuestion() {
        guard questionOpen else { return }
        questionOpen = false
        if let id = onScreenAgent { questions.seen(id) }
    }

    /// An answer from anywhere, or the next question, closes the dropdown.
    func noteQuestionChanges(since old: [Session]) {
        let before = Dictionary(old.map { ($0.id, AgentAsk.of($0)?.key) }, uniquingKeysWith: { a, _ in a })
        for session in sessions {
            guard let had = before[session.id], had != AgentAsk.of(session)?.key else { continue }
            questions.changed(session.id)
            // Not `closeQuestion`: a failure that the owner has not seen stays. One in the open dropdown was seen.
            if session.id == onScreenAgent {
                if questionOpen { questions.seen(session.id) }
                questionOpen = false
            }
        }
    }

    /// An older Core answers -32601; a current one refuses a call without parameters, so asking changes nothing.
    func probeAnswerSupport() async {
        do { try await client.call("sessions.answer", params: [:]); questions.supported = true }
        catch let e as CoreError where e.isMethodNotFound { questions.supported = false }
        catch CoreError.rpc { questions.supported = true }
        catch {}
    }

    /// Sends a click of the dropdown to Core, then types what Core says, into this agent's terminal only.
    public func answer(_ answer: QuestionAnswer, session id: String) async {
        guard let ask = ask(for: id), !questions.isBusy(id) else { return }
        // Before the call: the steps go to the terminal that was there at the click, or nowhere.
        let terminal = questions.terminal?(id)
        questions.began(id, ask.key)
        let steps: [TerminalStep]
        do {
            steps = try await client.answerQuestion(id, questionId: ask.questionId, answer: answer)
        } catch CoreError.rpc(CoreError.questionGoneCode, _) {
            questions.ended(id, ask.key, .ready)
            if onScreenAgent == id { closeQuestion() }
            showToast("That question was already answered. Nothing was sent.", isError: true)
            return
        } catch CoreError.rpc(CoreError.noHookCode, _) {
            questions.ended(id, ask.key, .terminalOnly("Switchyard can no longer answer this one. Answer it in the terminal."))
            return
        } catch {
            let reason = if case CoreError.rpc(_, let message) = error { message } else { error.localizedDescription }
            questions.ended(id, ask.key, .ready)
            report("The answer was not sent: \(reason)", session: id, unsent: answer)
            return
        }
        let problem = await type(steps, into: terminal, session: id)
        if let problem {
            questions.ended(id, ask.key, .ready)
            report(problem, session: id, unsent: answer)
        } else {
            questions.setDraft(AnswerDraft(), id, ask.key)
            // A finished turn has no question that would go away.
            questions.ended(id, ask.key, ask.questionId == nil || self.ask(for: id)?.key != ask.key ? .ready : .sent)
        }
    }

    /// Says so where the owner looks, and keeps what was typed.
    private func report(_ sentence: String, session id: String, unsent answer: QuestionAnswer) {
        let key = ask(for: id)?.key
        if case .text(let text) = answer {
            var draft = questions.draft(id, key ?? "finished")
            if draft.text.isEmpty { draft.text = text }
            questions.setDraft(draft, id, key ?? "finished")
        }
        questions.failed(id, sentence)
        if key != nil, onScreenAgent == id {
            closePanel()
            questionOpen = true
        } else if let session = session(id) {
            showToast("\(title(for: session)): \(sentence)", isError: true)
        }
    }

    /// nil when every step was typed, otherwise the sentence that says why not.
    private func type(_ steps: [TerminalStep], into terminal: (any AnswerTerminal)?, session id: String) async -> String? {
        let what = steps.contains { if case .paste = $0 { true } else { false } } ? "The text" : "The answer"
        /// The session and its terminal are still those of the click.
        func stillThere() -> Bool {
            guard let terminal, session(id) != nil, let now = questions.terminal?(id) else { return false }
            return now === terminal && terminal.canType
        }
        var pasted = false
        for step in steps {
            guard stillThere(), let terminal else { return "\(what) was not sent. This agent's terminal is not the one it was." }
            // Enter in a dialog that opened meanwhile would accept it.
            let dialog = session(id)?.question?.kind.isDialog == true
            switch step {
            case .key(let key):
                if key == .enter, pasted {
                    try? await Task.sleep(for: questions.enterDelay)
                    guard stillThere() else { return "\(what) was not sent. This agent's terminal is not the one it was." }
                    if session(id)?.question?.kind.isDialog == true { return "\(what) was not sent: the agent asks something else now." }
                }
                terminal.press(key)
            case .paste(let text):
                if dialog { return "\(what) was not sent: the agent asks something else now." }
                terminal.paste(text)
                pasted = true
            case .waitForPrompt:
                let deadline = ContinuousClock.now + questions.promptLimit
                while !isAtPrompt(id) {
                    guard ContinuousClock.now < deadline else { return "\(what) was not sent. The agent did not come back to its prompt." }
                    try? await Task.sleep(for: .milliseconds(50))
                }
            }
        }
        return nil
    }

    private func isAtPrompt(_ id: String) -> Bool {
        guard let s = session(id), s.state == .waitingOnMe, s.waitingReason == .question else { return false }
        return s.question?.kind.isDialog != true
    }

    /// Enter, `y` or a digit was pressed in this agent's terminal: Core cannot see that a permission or a plan
    /// was answered there.
    public func ownerAnsweredInTerminal(_ id: String) async {
        guard questions.supported, let question = session(id)?.question, question.kind == .permission || question.kind == .plan,
              questions.reported.insert(question.id).inserted else { return }
        _ = try? await client.answerQuestion(id, questionId: question.id, answer: .inTerminal)
    }
}
