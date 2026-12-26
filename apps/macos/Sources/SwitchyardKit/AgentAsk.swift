import Foundation

/// What the bar says about a waiting agent, and what its dropdown shows.
public struct AgentAsk: Equatable, Sendable {
    public enum Kind: Equatable, Sendable { case permission, choice, plan, message, finished, terminal, unknown }
    /// New for every question; "finished" and "terminal" when Core has no question.
    public var key: String
    public var questionId: String?
    public var kind: Kind
    /// The bar's words.
    public var title: String
    public var text: String?
    public var detail: String?
    public var questions: [ChoiceQuestion] = []
    /// A message that yes or no answers.
    public var yesNo = false
    /// Only parts of a permission are known: no Yes for it.
    public var incomplete = false
    /// A permission whose command is short enough to be answered Yes to, shown whole.
    public var brief = false
    /// Which subagent asks.
    public var asker: String?
    /// "1 of 3".
    public var place: String?

    /// The title, and in one line what it is about.
    public var summary: String {
        func firstLine(_ text: String) -> String {
            let lines = text.split(whereSeparator: \.isNewline)
            return lines.first.map(String.init) ?? text
        }
        if kind == .choice, let question = questions.first { return firstLine(question.question) }
        if kind == .permission, let detail { return "\(title): \(firstLine(detail))" }
        return title
    }

    /// nil when the agent does not wait for an answer (it works, or was interrupted).
    public static func of(_ session: Session, lastMessage: String? = nil) -> AgentAsk? {
        guard session.state == .waitingOnMe, session.waitingReason != .interrupted else { return nil }
        let title = words(for: session)
        guard let q = session.question else {
            switch session.waitingReason {
            case .question: return AgentAsk(key: "finished", kind: .finished, title: title, text: lastMessage.flatMap(nonEmpty))
            case .terminal: return AgentAsk(key: "terminal", kind: .terminal, title: title, text: DirectWording.answerInTerminal(session.agent.label))
            default: return nil
            }
        }
        let kind: Kind = switch q.kind {
        case .permission: .permission
        case .choice: .choice
        case .plan: .plan
        case .message: .message
        case .unknown: .unknown
        }
        // A choice shows each question with its options; a permission without a description repeats its title.
        let text = kind == .choice || (kind == .permission && q.text == q.title) ? nil : nonEmpty(q.text)
        return AgentAsk(key: q.id, questionId: q.id, kind: kind, title: title, text: text, detail: q.detail.flatMap(nonEmpty),
                        questions: q.questions, yesNo: q.yesNo, incomplete: q.incomplete, brief: q.brief, asker: q.from.flatMap(nonEmpty), place: q.count > 1 ? "\(q.position) of \(q.count)" : nil)
    }

    private static func nonEmpty(_ text: String) -> String? {
        text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ? nil : text
    }

    /// The words for a waiting agent in the bar, the sidebar and the menu bar.
    public static func words(for session: Session) -> String {
        if session.waitingReason != .interrupted, let title = session.question.flatMap({ nonEmpty($0.title) }) { return title }
        return switch session.waitingReason {
        case .question: "Finished, your turn"
        case .terminal: "Asks something in its terminal"
        case .interrupted: "Stopped in the middle of its work"
        case .unknown, nil: "Waiting for you"
        }
    }

    /// The same, short enough for the header's chip.
    public static func shortWords(for session: Session) -> String {
        guard session.waitingReason != .interrupted, let question = session.question else { return words(for: session) }
        return switch question.kind {
        case .choice, .message: "Asks you"
        case .unknown: "Asks something"
        case .permission, .plan: words(for: session)
        }
    }
}

extension Session {
    /// The agent finished its turn and asks nothing: listed with the waiting ones, neither counted nor orange.
    public var isFinishedTurn: Bool { state == .waitingOnMe && waitingReason == .question && question == nil }
}

/// What the owner typed and picked for one question and has not sent.
public struct AnswerDraft: Equatable, Sendable {
    public var text = ""
    public private(set) var picked: [Int: [String]] = [:]
    public private(set) var own: [Int: String] = [:]
    public init() {}

    public mutating func pick(_ label: String, question: Int, multi: Bool) {
        guard multi else { picked[question] = [label]; own[question] = nil; return }
        if let i = picked[question]?.firstIndex(of: label) { picked[question]?.remove(at: i) }
        else { picked[question, default: []].append(label) }
    }
    /// For a question with one answer, an own one takes the choice's place.
    public mutating func setOwn(_ text: String, question: Int, multi: Bool) {
        own[question] = text
        if !multi, !text.isEmpty { picked[question] = nil }
    }
    /// The `choices` answer; nil until every question has one.
    public func choices(for questions: [ChoiceQuestion]) -> [String: String]? {
        var chosen: [String: String] = [:]
        for (index, question) in questions.enumerated() {
            // In the options' own order, however they were clicked.
            var parts = question.options.map(\.label).filter { picked[index]?.contains($0) == true }
            let typed = plainAnswer(own[index] ?? "")
            if !typed.isEmpty { parts.append(typed) }
            guard !parts.isEmpty else { return nil }
            chosen[question.question] = parts.joined(separator: ", ")
        }
        return chosen.isEmpty ? nil : chosen
    }
}

/// Text the owner typed, as it may reach a terminal: no control characters but tab and newline.
public func plainAnswer(_ text: String) -> String {
    let lines = text.replacingOccurrences(of: "\r\n", with: "\n").replacingOccurrences(of: "\r", with: "\n")
    let kept = lines.unicodeScalars.filter { $0 == "\n" || $0 == "\t" || $0.properties.generalCategory != .control }
    return String(String.UnicodeScalarView(kept)).trimmingCharacters(in: .whitespacesAndNewlines)
}

/// The buttons and the field of the dropdown, and why some of them are off.
public struct AnswerControls: Equatable, Sendable {
    public struct Button: Equatable, Sendable {
        public var title: String
        public var answer: QuestionAnswer
        public var primary: Bool
        public var enabled: Bool
    }
    public struct Field: Equatable, Sendable {
        public var placeholder: String
        public var enabled: Bool
    }
    public var buttons: [Button] = []
    /// nil for choices, where each question has its own field.
    public var field: Field?
    /// Sends what was typed or picked (Command-Return).
    public var send: Button?
    /// Options and their fields may be used.
    public var choicesEnabled = false
    /// A click on an option answers at once.
    public var sendsOnPick = false
    public var reason: String?
    /// What the card says in every view, even where it leaves out what needs typing.
    public var hint: String?
    /// The reason is the sentence to answer in the terminal, and the button that opens it goes with it.
    public var opensTerminal = false

    /// Said where a partial permission takes no Yes.
    public static let answerYesInTerminal = "Answer Yes in the terminal."
    /// Said in a notification of a permission that is not brief: its open button answers it.
    public static let openToAnswerYes = "Open Switchyard to answer Yes."

    public static func of(_ ask: AgentAsk, agent: AgentKind, answers: AnswerWay, canType: Bool, terminalOnly: Bool, busy: Bool, draft: AnswerDraft) -> AnswerControls {
        var controls = AnswerControls()
        guard !terminalOnly else { return controls }
        // An agent whose answer way this app does not know gets no controls: its terminal is the only place.
        guard answers != .unknown else {
            controls.reason = AgentKinds.answerInTerminal
            controls.opensTerminal = true
            return controls
        }
        var held = false
        /// Whether it can be used now. What needs typing waits for the terminal to be here.
        func usable(_ answer: QuestionAnswer) -> Bool {
            if !canType, needsTyping(answer, kind: ask.kind, agent: agent) { held = true; return false }
            return !busy
        }
        func button(_ title: String, _ answer: QuestionAnswer, primary: Bool = false) -> Button {
            Button(title: title, answer: answer, primary: primary, enabled: usable(answer))
        }
        let placeholder: String?
        switch ask.kind {
        case .permission:
            // Only parts are known: no Yes in any view, and the terminal answers.
            if ask.incomplete {
                controls.buttons = [button("No", .no)]
                controls.hint = AnswerControls.answerYesInTerminal
            } else {
                controls.buttons = [button("Yes", .yes(auto: false), primary: true), button("No", .no)]
            }
            // An API takes yes and no only: nothing is typed into it.
            placeholder = answers == .api ? nil : "No, do this instead…"
        case .plan:
            controls.buttons = [button("Yes, auto mode", .yes(auto: true), primary: true), button("Yes, ask me about edits", .yes(auto: false))]
            placeholder = "What should change?"
        case .message:
            if ask.yesNo { controls.buttons = [button("Yes", .yes(auto: false), primary: true), button("No", .no)] }
            placeholder = "Your answer…"
        case .finished:
            placeholder = "Write the next message…"
        case .choice:
            placeholder = nil
            controls.choicesEnabled = usable(.choices([:]))
            controls.sendsOnPick = ask.questions.count == 1 && !ask.questions[0].multi
            let chosen = draft.choices(for: ask.questions)
            controls.send = Button(title: "Send", answer: .choices(chosen ?? [:]), primary: true, enabled: controls.choicesEnabled && chosen != nil)
        case .terminal, .unknown:
            placeholder = nil
        }
        if let placeholder {
            let text = plainAnswer(draft.text)
            let enabled = usable(.text(text))
            controls.field = Field(placeholder: placeholder, enabled: enabled)
            controls.send = Button(title: "Send", answer: .text(text), primary: controls.buttons.isEmpty, enabled: enabled && !text.isEmpty)
        }
        if held { controls.reason = "This agent's terminal is not open here, so nothing can be typed into it." }
        return controls
    }

    /// Claude takes yes, no and choices to a dialog through its hook. Everything else is typed.
    static func needsTyping(_ answer: QuestionAnswer, kind: AgentAsk.Kind, agent: AgentKind) -> Bool {
        if kind == .message || kind == .finished || agent == .codex { return true }
        if case .text = answer { return true }
        return false
    }
}
