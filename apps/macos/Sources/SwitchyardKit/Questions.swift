import Foundation

// The contract of docs/superpowers/specs/2026-12-23-answer-questions-design.md. Everything an agent wrote is plain text.

public enum QuestionKind: String, Codable, Sendable, CaseIterable, Hashable {
    case permission, choice, plan, message
    /// A kind from a newer Core: it can only be answered in the terminal.
    case unknown

    public init(from decoder: Decoder) throws {
        let raw = try decoder.singleValueContainer().decode(String.self)
        self = QuestionKind(rawValue: raw) ?? .unknown
    }

    /// The CLI shows a dialog for it, which Enter or a digit would answer.
    public var isDialog: Bool { self != .message }
}

public struct ChoiceOption: Codable, Sendable, Equatable, Hashable {
    public var label: String
    public var description: String
    public init(label: String, description: String = "") { self.label = label; self.description = description }
    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: CodingKeys.self)
        label = try c.decode(String.self, forKey: .label)
        description = try c.decodeIfPresent(String.self, forKey: .description) ?? ""
    }
}

public struct ChoiceQuestion: Codable, Sendable, Equatable, Hashable {
    public var question: String
    public var header: String
    public var multi: Bool
    public var options: [ChoiceOption]
    public init(question: String, header: String = "", multi: Bool = false, options: [ChoiceOption]) {
        self.question = question; self.header = header; self.multi = multi; self.options = options
    }
    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: CodingKeys.self)
        question = try c.decode(String.self, forKey: .question)
        header = try c.decodeIfPresent(String.self, forKey: .header) ?? ""
        multi = try c.decodeIfPresent(Bool.self, forKey: .multi) ?? false
        options = try c.decodeIfPresent([ChoiceOption].self, forKey: .options) ?? []
    }
}

/// `Session.question`: the oldest open question of an agent.
public struct Question: Codable, Sendable, Equatable, Hashable {
    public var id: String
    public var kind: QuestionKind
    public var title: String
    public var text: String
    public var detail: String?
    public var yesNo: Bool
    /// Only parts of what is asked are known: a permission then takes no Yes, in any app.
    public var incomplete: Bool
    /// The command is short enough to be shown whole and answered Yes to: one line of at most 80 characters.
    public var brief: Bool
    public var questions: [ChoiceQuestion]
    /// The kind of subagent that asks.
    public var from: String?
    public var position: Int
    public var count: Int
    public var askedAt: Date?
    /// The terminal takes the answer only once this text is on its screen.
    public var dialog: String?
    /// The first line of the command that the dialog shows after `$ `. Only for a command.
    public var dialogCommand: String?

    public init(id: String, kind: QuestionKind, title: String, text: String, detail: String? = nil, yesNo: Bool = false,
                questions: [ChoiceQuestion] = [], from: String? = nil, position: Int = 1, count: Int = 1, askedAt: Date? = nil, dialog: String? = nil, dialogCommand: String? = nil, incomplete: Bool = false, brief: Bool = false) {
        self.id = id; self.kind = kind; self.title = title; self.text = text; self.detail = detail; self.yesNo = yesNo
        self.questions = questions; self.from = from; self.position = position; self.count = count; self.askedAt = askedAt; self.dialog = dialog; self.dialogCommand = dialogCommand
        self.incomplete = incomplete
        self.brief = brief
    }
    enum CodingKeys: String, CodingKey { case id, kind, title, text, detail, yesNo = "yes_no", questions, from, position, count, askedAt = "asked_at", dialog, dialogCommand = "dialog_command", incomplete, brief }
    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: CodingKeys.self)
        id = try c.decode(String.self, forKey: .id)
        kind = try c.decode(QuestionKind.self, forKey: .kind)
        title = try c.decodeIfPresent(String.self, forKey: .title) ?? ""
        text = try c.decodeIfPresent(String.self, forKey: .text) ?? ""
        detail = try c.decodeIfPresent(String.self, forKey: .detail)
        yesNo = try c.decodeIfPresent(Bool.self, forKey: .yesNo) ?? false
        questions = try c.decodeIfPresent([ChoiceQuestion].self, forKey: .questions) ?? []
        from = try c.decodeIfPresent(String.self, forKey: .from)
        position = try c.decodeIfPresent(Int.self, forKey: .position) ?? 1
        count = try c.decodeIfPresent(Int.self, forKey: .count) ?? 1
        askedAt = try c.decodeIfPresent(Date.self, forKey: .askedAt)
        dialog = try c.decodeIfPresent(String.self, forKey: .dialog)
        dialogCommand = try c.decodeIfPresent(String.self, forKey: .dialogCommand)
        incomplete = try c.decodeIfPresent(Bool.self, forKey: .incomplete) ?? false
        brief = try c.decodeIfPresent(Bool.self, forKey: .brief) ?? false
    }
}

/// The `answer` of `sessions.answer`.
public enum QuestionAnswer: Sendable, Equatable {
    case yes(auto: Bool)
    case no
    case choices([String: String])
    case text(String)
    /// The owner answered in the terminal; Core only forgets the question.
    case inTerminal

    public var json: JSONValue {
        switch self {
        case .yes(let auto): ["yes": auto ? ["mode": "auto"] : [:]]
        case .no: ["no": [:]]
        case .choices(let chosen): ["choices": .object(chosen.mapValues(JSONValue.string))]
        case .text(let text): ["text": .string(text)]
        case .inTerminal: ["in_terminal": [:]]
        }
    }
}

public enum TerminalKey: String, Codable, Sendable, Equatable { case y, escape, enter }

/// What the app types into the agent's terminal, as Core decided.
public enum TerminalStep: Codable, Sendable, Equatable {
    case key(TerminalKey)
    case paste(String)
    case waitForPrompt

    /// A step this app does not know fails the whole list: the others must not be typed without it.
    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: CodingKeys.self)
        if let key = try c.decodeIfPresent(TerminalKey.self, forKey: .key) { self = .key(key); return }
        if let text = try c.decodeIfPresent(String.self, forKey: .paste) { self = .paste(text); return }
        if try c.decodeIfPresent(String.self, forKey: .wait) == "prompt" { self = .waitForPrompt; return }
        throw DecodingError.dataCorrupted(.init(codingPath: d.codingPath, debugDescription: "unknown step"))
    }
    private enum CodingKeys: String, CodingKey { case key, paste, wait }

    public func encode(to e: Encoder) throws {
        var c = e.container(keyedBy: CodingKeys.self)
        switch self {
        case .key(let key): try c.encode(key, forKey: .key)
        case .paste(let text): try c.encode(text, forKey: .paste)
        case .waitForPrompt: try c.encode("prompt", forKey: .wait)
        }
    }
}

extension CoreClient {
    /// `sessions.answer`: what is left to type into the agent's terminal.
    public func answerQuestion(_ session: String, questionId: String?, answer: QuestionAnswer) async throws -> [TerminalStep] {
        struct Result: Decodable, Sendable { var type: [TerminalStep] }
        let result: Result = try await call("sessions.answer", params: [
            "id": .string(session), "question_id": questionId.map(JSONValue.string) ?? .null, "answer": answer.json,
        ])
        return result.type
    }
}
