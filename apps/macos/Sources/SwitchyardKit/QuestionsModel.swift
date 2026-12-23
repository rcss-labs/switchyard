import Foundation
import Observation

/// The terminal of one agent, for typing an answer into it.
@MainActor public protocol AnswerTerminal: AnyObject {
    /// It runs here and takes input.
    var canType: Bool { get }
    func press(_ key: TerminalKey)
    func paste(_ text: String)
}

/// How the answer to one agent's question is doing.
public enum AnswerPhase: Equatable, Sendable {
    case ready, sending, sent
    case failed(String)
    /// Core has no hook waiting for this question.
    case terminalOnly(String)
}

/// The dropdown of the orange bar: drafts, sending, and carrying out what Core says to type.
@MainActor @Observable
public final class QuestionsModel {
    /// Core knows `sessions.answer`; false for an older one, whose bar is no button.
    public internal(set) var supported = false
    /// The terminal of an agent here. Set by the app.
    @ObservationIgnored public var terminal: (@MainActor (String) -> (any AnswerTerminal)?)?
    @ObservationIgnored public var promptLimit: Duration = .seconds(5)
    /// Enter follows pasted text after this: a CLI may take an Enter that comes at once for a part of the paste.
    @ObservationIgnored public var enterDelay: Duration = .milliseconds(120)

    public init() {}

    /// Kept for the window's event handling.
    @ObservationIgnored public var dropdownHeight: CGFloat = 0
    @ObservationIgnored public var keyboardInDropdown = false

    private struct Place: Hashable { let session: String, key: String }
    private var drafts: [Place: AnswerDraft] = [:]
    private var phases: [Place: AnswerPhase] = [:]
    private var busy: Set<String> = []
    /// What could not be delivered. It can outlive its question, which Core forgets when it takes the answer.
    private var failures: [String: String] = [:]
    /// Dialogs that Core was already told the owner answered.
    @ObservationIgnored var reported: Set<String> = []

    public func draft(_ session: String, _ key: String) -> AnswerDraft { drafts[Place(session: session, key: key)] ?? AnswerDraft() }
    public func setDraft(_ draft: AnswerDraft, _ session: String, _ key: String) {
        drafts[Place(session: session, key: key)] = draft == AnswerDraft() ? nil : draft
    }

    public func phase(_ session: String, _ key: String) -> AnswerPhase {
        if let phase = phases[Place(session: session, key: key)] { return phase }
        return failures[session].map(AnswerPhase.failed) ?? .ready
    }
    /// An answer of this agent is being sent or typed.
    public func isBusy(_ session: String) -> Bool { busy.contains(session) }

    func began(_ session: String, _ key: String) {
        busy.insert(session)
        failures[session] = nil
        phases[Place(session: session, key: key)] = .sending
    }
    func ended(_ session: String, _ key: String, _ phase: AnswerPhase) {
        busy.remove(session)
        phases[Place(session: session, key: key)] = phase == .ready ? nil : phase
    }
    func failed(_ session: String, _ sentence: String) { failures[session] = sentence }
    /// The owner has seen it.
    func seen(_ session: String) { failures[session] = nil }
    /// The agent asks something else now: what was sent or refused belongs to the old question.
    func changed(_ session: String) { phases = phases.filter { $0.key.session != session || $0.value == .sending } }
}
