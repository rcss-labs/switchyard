import Foundation
import Observation

/// The terminal of one agent, for typing an answer into it.
@MainActor public protocol AnswerTerminal: AnyObject {
    /// It runs here and takes input.
    var canType: Bool { get }
    /// What the program shows now, wherever the owner has scrolled.
    var activeScreen: String { get }
    /// `intoDialog`: the key answers a dialog and leaves the prompt line as it is.
    func press(_ key: TerminalKey, intoDialog: Bool)
    func paste(_ text: String)
    /// When something last went into the prompt line since the program started: a key or a paste of the
    /// owner, or a paste of the app. nil: nothing did.
    var inputAt: Date? { get }
    /// Nothing stands in the prompt line: the last that went there was a Return, or nothing did since the program started.
    var lineClear: Bool { get }
    /// When the program in this terminal started; nil when none did.
    var startedAt: Date? { get }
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
    /// The text of the last dialog of each agent, to see whether the screen still shows it.
    @ObservationIgnored var dialogs: [String: (text: String, command: String?)] = [:]
    /// The terminal of an agent here. Set by the app.
    @ObservationIgnored public var terminal: (@MainActor (String) -> (any AnswerTerminal)?)?
    @ObservationIgnored public var promptLimit: Duration = .seconds(5)
    /// Enter follows pasted text after this: a CLI may take an Enter that comes at once for a part of the paste.
    @ObservationIgnored public var enterDelay: Duration = .milliseconds(120)

    public init() {}

    /// How long an answer waits for a dialog that is not on the screen yet, and the clock that says so.
    @ObservationIgnored public var dialogLimit: TimeInterval = 15
    @ObservationIgnored public var now: @MainActor () -> TimeInterval = { ProcessInfo.processInfo.systemUptime }
    @ObservationIgnored public var pause: @MainActor (Duration) async -> Void = { try? await Task.sleep(for: $0) }

    /// A mouse button or key that is down, as the window saw it.
    public struct Press: Equatable, Sendable {
        public var began: TimeInterval
        public var isRepeat: Bool
        public init(began: TimeInterval, isRepeat: Bool) { self.began = began; self.isRepeat = isRepeat }
    }
    @ObservationIgnored public var held: Press?
    /// The question each agent's click in the dropdown is for, until it ends.
    @ObservationIgnored var answering: [String: String] = [:]
    /// The question a dropdown moved on to, and when.
    @ObservationIgnored private var movedTo: [String: (key: String, at: TimeInterval)] = [:]
    static let settleTime: TimeInterval = 0.5

    func moved(_ session: String, to key: String) { movedTo[session] = (key, ProcessInfo.processInfo.systemUptime) }
    func stayedPut(_ session: String) { movedTo[session] = nil }

    /// Whether a click or key may answer this question now. The one a dropdown moved on to takes nothing for
    /// half a second, and nothing that was already pressed: a double click or a held Return meant the old one.
    public func accepts(_ session: String, _ key: String, now: TimeInterval = ProcessInfo.processInfo.systemUptime) -> Bool {
        guard let moved = movedTo[session], moved.key == key else { return true }
        if let held, held.isRepeat || held.began < moved.at { return false }
        return now - moved.at >= Self.settleTime
    }

    /// The card of the Questions screen that has the keyboard: Command-Return sends only that one.
    public var focusedCard: String?

    // The Questions screen: what was skipped, the line the owner opened, and when the open one was drawn.
    var skipped: [String] = []
    var chosen: String?
    @ObservationIgnored var ownerChose: String?
    @ObservationIgnored var drawn: [String: TimeInterval] = [:]
    /// The last key a text field of the screen got. The rest of a sentence must not answer the next question.
    @ObservationIgnored var typedAt: TimeInterval?
    static let typingPause: TimeInterval = 2

    /// Kept for the window's event handling.
    @ObservationIgnored public var dropdownHeight: CGFloat = 0
    @ObservationIgnored public var keyboardInDropdown = false

    private struct Place: Hashable { let session: String, key: String }
    private var drafts: [Place: AnswerDraft] = [:]
    private var phases: [Place: AnswerPhase] = [:]
    private var busy: Set<String> = []
    /// Agents whose question changed since their last click was taken.
    @ObservationIgnored private var changedSinceClick: Set<String> = []
    /// What could not be delivered. It can outlive its question, which Core forgets when it takes the answer.
    private var failures: [String: String] = [:]
    /// Drops what was kept for the agents that are not in `live`: they ended.
    func keep(_ live: Set<String>) {
        // Only when there is something to drop: a write redraws the views that read these.
        if drafts.keys.contains(where: { !live.contains($0.session) }) { drafts = drafts.filter { live.contains($0.key.session) } }
        if phases.keys.contains(where: { !live.contains($0.session) }) { phases = phases.filter { live.contains($0.key.session) } }
        if failures.keys.contains(where: { !live.contains($0) }) { failures = failures.filter { live.contains($0.key) } }
        reported = reported.filter { live.contains($0.key) }
    }

    /// Dialogs that Core was already told the owner answered.
    @ObservationIgnored var reported: [String: Set<String>] = [:]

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
    /// What went wrong with the last answer of this agent and was not read yet.
    func failure(_ session: String) -> String? { failures[session] }
    /// The agent whose dropdown closed without the owner doing anything: its terminal does not take the keyboard,
    /// where the rest of a sentence could accept the next dialog.
    public internal(set) var closedByItself: String?

    func began(_ session: String, _ key: String) {
        busy.insert(session)
        failures[session] = nil
        changedSinceClick.remove(session)
        phases[Place(session: session, key: key)] = .sending
    }
    func hasChanged(_ session: String) -> Bool { changedSinceClick.contains(session) }
    /// Core has this question again after its answer: the hook that was to take it was gone.
    func published(_ session: String, _ key: String) {
        if phases[Place(session: session, key: key)] == .sent { phases[Place(session: session, key: key)] = nil }
    }
    func ended(_ session: String, _ key: String, _ phase: AnswerPhase) {
        busy.remove(session)
        phases[Place(session: session, key: key)] = phase == .ready ? nil : phase
    }
    func failed(_ session: String, _ sentence: String) { failures[session] = sentence }
    /// The owner has seen it.
    func seen(_ session: String) { failures[session] = nil }
    /// The agent asks something else now: what was sent or refused belongs to the old question.
    func changed(_ session: String) {
        changedSinceClick.insert(session)
        phases = phases.filter { $0.key.session != session || $0.value == .sending }
    }
}
