import Foundation

/// The dropdown of the orange bar: opening it, sending an answer and typing what Core says to type.
/// What became of an answer.
public enum AnswerOutcome: Equatable, Sendable {
    case sent
    /// Its question had ended: nothing was sent.
    case over
    case failed(String)
}

extension AppStore {
    /// What the bar of this agent says; nil when it waits for nothing that the dropdown is about.
    public func ask(for id: String) -> AgentAsk? {
        session(id).flatMap { AgentAsk.of($0, lastMessage: lastMessage(of: id)) }
    }

    /// What the bar over the terminal says.
    public func barTitle(_ ask: AgentAsk, session id: String) -> String {
        guard !questionOpen, let failure = questions.failure(id) else { return ask.title }
        return failure == Self.unknownOutcome ? "It is not known whether the answer arrived" : "The answer was not sent"
    }

    private static let unknownOutcome = "It is not known whether the answer arrived. Look in the terminal."

    public func toggleQuestion() {
        if questionOpen { closeQuestion(); return }
        guard questions.supported, let id = onScreenAgent, ask(for: id) != nil else { return }
        closePanel()
        questions.closedByItself = nil
        questionOpen = true
    }

    public func closeQuestion() {
        guard questionOpen else { return }
        questionOpen = false
        if let id = onScreenAgent { questions.seen(id); questions.answering[id] = nil; questions.stayedPut(id) }
    }

    /// The dropdown closes when its question ends, except after an answer from it while the agent has another
    /// question waiting: that one is shown instead.
    func noteQuestionChanges(since old: [Session]) {
        questions.keep(Set(sessions.filter { $0.state != .done && $0.state != .failed }.map(\.id)))
        for session in sessions {
            if let text = session.question?.dialog { questions.dialogs[session.id] = (text, session.question?.dialogCommand) }
        }
        let before = Dictionary(old.map { ($0.id, AgentAsk.of($0)?.key) }, uniquingKeysWith: { a, _ in a })
        for session in sessions {
            guard let had = before[session.id], had != AgentAsk.of(session)?.key else { continue }
            questions.changed(session.id)
            let answeredHere = had != nil && questions.answering.removeValue(forKey: session.id) == had
            // What is being sent from here is looked after by the sending.
            if let had, had != "finished", !answeredHere, !questions.isBusy(session.id) { keepUnsentText(of: had, session: session) }
            guard session.id == onScreenAgent, questionOpen else { continue }
            // A failure in the open dropdown was seen.
            questions.seen(session.id)
            // Not `closeQuestion`: a failure that the owner has not seen stays.
            if answeredHere, let next = AgentAsk.of(session)?.questionId {
                questions.moved(session.id, to: next)
            } else {
                questions.stayedPut(session.id)
                questionOpen = false
                if !answeredHere { questions.closedByItself = session.id }
            }
        }
    }

    /// A question that ended elsewhere takes its fields with it. What was typed there also waits for the next
    /// message, never under another question; it stays for its own one, should that come back.
    private func keepUnsentText(of key: String, session: Session) {
        let ended = questions.draft(session.id, key)
        let typed = ([ended.text] + ended.own.sorted { $0.key < $1.key }.map(\.value)).map(plainAnswer).filter { !$0.isEmpty }
        guard !typed.isEmpty, keepForNextMessage(typed.joined(separator: "\n"), session: session.id) else { return }
        showToast("\(title(for: session)): that question ended. What you typed is kept for your next message.", isError: false)
    }

    /// false when it waits there already.
    @discardableResult
    func keepForNextMessage(_ text: String, session id: String) -> Bool {
        var draft = questions.draft(id, "finished")
        guard !draft.text.contains(text) else { return false }
        draft.text = draft.text.isEmpty ? text : "\(draft.text)\n\(text)"
        questions.setDraft(draft, id, "finished")
        return true
    }

    /// An older Core answers -32601; a current one refuses a call without parameters, so asking changes nothing.
    func probeAnswerSupport() async {
        do { try await client.call("sessions.answer", params: [:]); questions.supported = true }
        catch let e as CoreError where e.isMethodNotFound { questions.supported = false }
        catch CoreError.rpc { questions.supported = true }
        catch {}
    }

    /// A Return of the owner would answer it, and what stands in the prompt line stays there.
    public func dialogIsOpen(_ id: String) -> Bool {
        guard let session = session(id) else { return false }
        if session.question?.kind.isDialog == true || session.waitingReason == .terminal { return true }
        // Core takes a question for answered at the first key that may answer it; the CLI can still show it.
        guard let last = questions.dialogs[id], let terminal = questions.terminal?(id) else { return false }
        return DialogText.isOn(terminal.activeScreen, text: last.text, command: last.command)
    }

    /// Sends a click of the dropdown to Core, then types what Core says, into this agent's terminal only.
    /// `key` is that of the question that was clicked: nothing is sent once another has taken its place.
    @discardableResult
    public func answer(_ answer: QuestionAnswer, session id: String, question key: String) async -> AnswerOutcome {
        guard let ask = ask(for: id), ask.key == key, !questions.isBusy(id) else { return .over }
        // Before the call: the steps go to the terminal that was there at the click, or nowhere.
        let terminal = questions.terminal?(id)
        questions.began(id, ask.key)
        // Only an agent the owner was looking at can be left before the key is typed.
        let watched = onScreenAgent == id
        if let question = session(id)?.question, question.id == ask.questionId, let dialog = question.dialog {
            switch await waitForDialog(dialog, of: question.dialogCommand, question: question.id, terminal: terminal, session: id, watched: watched) {
            case .shown: break
            case .over:
                questions.ended(id, ask.key, .ready)
                return .over
            case .failed(let sentence):
                questions.ended(id, ask.key, .ready)
                report(sentence, session: id, asked: ask.key, unsent: answer)
                return .failed(sentence)
            }
        }
        questions.answering[id] = ask.questionId
        let clicked = session(id)?.question.flatMap { question in
            question.id == ask.questionId ? question.dialog.map { (text: $0, command: question.dialogCommand) } : nil
        }
        let steps: [TerminalStep]
        do {
            steps = try await client.answerQuestion(id, questionId: ask.questionId, answer: answer)
        } catch CoreError.rpc(CoreError.questionGoneCode, _) {
            questions.answering[id] = nil
            questions.ended(id, ask.key, .ready)
            if onScreenAgent == id, questionOpen {
                closeQuestion()
                questions.closedByItself = id
            }
            showToast("That question was already answered. Nothing was sent.", isError: true)
            return .over
        } catch CoreError.rpc(CoreError.noHookCode, _) {
            questions.answering[id] = nil
            let sentence = "Switchyard can no longer answer this one. Answer it in the terminal."
            questions.ended(id, ask.key, .terminalOnly(sentence))
            return .failed(sentence)
        } catch {
            let sentence = switch error {
            case CoreError.timeout: Self.unknownOutcome
            case CoreError.rpc(_, let message): "The answer was not sent: \(message)"
            default: "The answer was not sent: \(error.localizedDescription)"
            }
            questions.answering[id] = nil
            questions.ended(id, ask.key, .ready)
            report(sentence, session: id, asked: ask.key, unsent: answer)
            return .failed(sentence)
        }
        let problem = await type(steps, into: terminal, session: id, dialog: clicked)
        if let problem {
            questions.ended(id, ask.key, .ready)
            report(problem, session: id, asked: ask.key, unsent: answer)
            return .failed(problem)
        } else {
            // Gone and back under the same id: Core could not hand the answer out, and it can be given again.
            let changed = questions.hasChanged(id), there = self.ask(for: id)?.key == ask.key
            if !(changed && there) { questions.setDraft(AnswerDraft(), id, ask.key) }
            // A finished turn has no question that would go away.
            questions.ended(id, ask.key, ask.questionId == nil || changed || !there ? .ready : .sent)
            return .sent
        }
    }

    private enum DialogWait { case shown, over, failed(String) }

    /// Waits until the CLI has its dialog on the screen: a key typed before that is lost. Over when the question
    /// ends or the owner leaves this agent meanwhile. An agent that was not on screen is not left.
    private func waitForDialog(_ text: String, of command: String?, question: String, terminal: (any AnswerTerminal)?, session id: String, watched: Bool) async -> DialogWait {
        let deadline = questions.now() + questions.dialogLimit
        while true {
            guard session(id)?.question?.id == question, !watched || onScreenAgent == id else { return .over }
            guard let terminal, terminal.canType, questions.terminal?(id) === terminal else {
                return .failed("The answer was not sent. This agent's terminal is not the one it was.")
            }
            if DialogText.isOn(terminal.activeScreen, text: text, command: command) { return .shown }
            guard questions.now() < deadline else { return .failed("The question has not appeared in the terminal yet. Nothing was sent.") }
            await questions.pause(.milliseconds(100))
        }
    }

    /// Says so where the owner looks, and keeps what was typed.
    private func report(_ sentence: String, session id: String, asked: String, unsent answer: QuestionAnswer) {
        let key = ask(for: id)?.key
        if case .text(let text) = answer {
            // Never under another question: then it waits for the finished turn.
            let place = key == asked ? asked : "finished"
            var draft = questions.draft(id, place)
            if draft.text.isEmpty { draft.text = text }
            questions.setDraft(draft, id, place)
        }
        questions.failed(id, sentence)
        // The dropdown is not opened again for it: the bar says so. Without a bar, or elsewhere, a toast does.
        if (key == nil || onScreenAgent != id), let session = session(id) {
            showToast("\(title(for: session)): \(sentence)", isError: true)
        }
    }

    /// nil when every step was typed, otherwise the sentence that says why not. `dialog`: the text of the one that
    /// the keys answer.
    func type(_ steps: [TerminalStep], into terminal: (any AnswerTerminal)?, session id: String,
              dialog answered: (text: String, command: String?)? = nil) async -> String? {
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
                let gone = key == .y && answered.map { !DialogText.isOn(terminal.activeScreen, text: $0.text, command: $0.command) } == true
                // A Return after the words sends the line; a lone one answers a dialog.
                terminal.press(key, intoDialog: !(gone || (key == .enter && pasted)))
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
    /// was answered there. Before the CLI shows its dialog the key answers nothing.
    public func ownerAnsweredInTerminal(_ id: String) async { await ownerPressedAnswerKey(id)?.value }

    /// The same, looking at the screen at once: before the program has heard of the key.
    @discardableResult
    public func ownerPressedAnswerKey(_ id: String) -> Task<Void, Never>? {
        guard questions.supported, let question = session(id)?.question, question.kind == .permission || question.kind == .plan else { return nil }
        if let dialog = question.dialog {
            guard let terminal = questions.terminal?(id), DialogText.isOn(terminal.activeScreen, text: dialog, command: question.dialogCommand) else { return nil }
        }
        guard questions.reported[id, default: []].insert(question.id).inserted else { return nil }
        return Task {
            // The key was for the question that was there when it was pressed.
            if session(id)?.question?.id == question.id,
               (try? await client.answerQuestion(id, questionId: question.id, answer: .inTerminal)) != nil { return }
            // Core was not told, so the next key tries again.
            questions.reported[id]?.remove(question.id)
        }
    }
}
