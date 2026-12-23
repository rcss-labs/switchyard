import Foundation
import SwitchyardKit

public struct FakeAnswer: Equatable, Sendable {
    public var session: String
    public var question: String?
    public var answer: JSONValue
    public init(session: String, question: String?, answer: JSONValue) { self.session = session; self.question = question; self.answer = answer }
}

/// `sessions.answer` as the design's contract has it.
extension FakeCoreState {
    /// The agent asks; `then` are the questions of other subagents that follow.
    public func ask(_ id: String, _ question: Question, then: [Question] = []) {
        lock.withLock { queuedQuestions[id] = then }
        _ = try? mutate(id) {
            $0.state = .waitingOnMe
            $0.waitingReason = question.kind.isDialog ? .terminal : .question
            $0.question = question
        }
    }

    public func finishTurn(_ id: String, saying: String) {
        _ = try? mutate(id) {
            $0.state = .waitingOnMe
            $0.waitingReason = .question
            $0.question = nil
            $0.lastMessage = saying
        }
    }

    func answer(_ id: String, params: JSONValue) throws -> JSONValue {
        let session = try find(id)
        if let answerFailure { throw answerFailure }
        if failingAnswers.contains(id) { throw RPCFailure(-32603, "the Runner of this agent did not answer") }
        let questionId = params["question_id"]?.stringValue
        guard questionId == session.question?.id, session.state == .waitingOnMe else { throw RPCFailure(CoreError.questionGoneCode, "that question is not open any more") }
        guard case .object(let answer)? = params["answer"], let what = answer.keys.first, questionId != nil || what == "text" else {
            throw RPCFailure(-32602, "the answer does not fit")
        }
        lock.withLock { answers.append(FakeAnswer(session: id, question: questionId, answer: .object(answer))) }
        let dialog = session.question?.kind.isDialog == true
        let codex = session.agent == .codex
        let steps: [JSONValue]
        switch what {
        case "in_terminal": steps = []
        case "text" where dialog:
            steps = (codex ? [["key": "escape"]] : []) + [["wait": "prompt"], ["paste": answer["text"] ?? ""], ["key": "enter"]]
        case "text": steps = [["paste": answer["text"] ?? ""], ["key": "enter"]]
        case "yes" where !dialog: steps = [["paste": "yes"], ["key": "enter"]]
        case "no" where !dialog: steps = [["paste": "no"], ["key": "enter"]]
        case "yes": steps = codex ? [["key": "y"]] : []
        case "no": steps = codex ? [["key": "escape"]] : []
        default: steps = []
        }
        if answersNotHandedOut { return ["type": .array(steps)] }
        let next = lock.withLock { queuedQuestions[id]?.isEmpty == false ? queuedQuestions[id]?.removeFirst() : nil }
        if let next {
            ask(id, next, then: lock.withLock { queuedQuestions[id] ?? [] })
        } else {
            try mutate(id) { $0.state = .running; $0.waitingReason = nil; $0.question = nil }
            // Told no, the agent stops and is back at its prompt.
            if dialog, what == "no" || what == "text", !holdsPrompt {
                Task.detached { [weak self] in
                    try? await Task.sleep(for: .milliseconds(150))
                    self?.finishTurn(id, saying: "Stopped, as you asked.")
                }
            }
        }
        return ["type": .array(steps)]
    }
}
