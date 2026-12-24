import Foundation
import Observation

// docs/api.md, "Circles, collisions and limits". Every text comes from a command or an error: plain text.

public enum CircleKind: String, Codable, Sendable, Hashable {
    case sameError = "same_error", noChange = "no_change"
    /// A sign of a newer Core: the headline only.
    case unknown
    public init(from d: Decoder) throws { self = CircleKind(rawValue: try d.singleValueContainer().decode(String.self)) ?? .unknown }
}

/// `Session.circles`: the numbers; the app makes the sentence.
public struct Circles: Codable, Sendable, Equatable, Hashable {
    public var since: Date
    public var kind: CircleKind
    public var tries: Int
    public var calls: Int?
    public var sample: String?
    public var command: String?
    public var changedAfterTry: Int?
    public init(since: Date, kind: CircleKind = .sameError, tries: Int = 0, calls: Int? = nil, sample: String? = nil, command: String? = nil,
                changedAfterTry: Int? = nil) {
        self.since = since; self.kind = kind; self.tries = tries; self.calls = calls; self.sample = sample; self.command = command
        self.changedAfterTry = changedAfterTry
    }
    enum CodingKeys: String, CodingKey { case since, kind, tries, calls, sample, command, changedAfterTry = "changed_after_try" }

    private func minutes(_ now: Date) -> Int { max(1, Int(now.timeIntervalSince(since) / 60)) }

    public func headline(now: Date) -> String {
        let m = minutes(now)
        return "This agent seems to go in circles for \(m < 60 ? "\(m) min" : "\(m / 60) h \(m % 60) min")"
    }

    public func sentence(now: Date) -> String {
        switch kind {
        case .sameError:
            var out = "The same command failed \(tries) times with the same error."
            if let after = changedAfterTry { out += " Nothing in the code changed since the \(Self.ordinal(after)) try." }
            return out
        case .noChange:
            let steps = calls.map { " and \($0) steps" } ?? ""
            return "It has worked for \(minutes(now)) minutes\(steps), and no file changed."
        case .unknown:
            return ""
        }
    }

    private static func ordinal(_ n: Int) -> String {
        let words = ["first", "second", "third", "fourth", "fifth", "sixth", "seventh", "eighth", "ninth", "tenth"]
        if (1...words.count).contains(n) { return words[n - 1] }
        let tail = (n % 100 / 10 == 1) ? "th" : [1: "st", 2: "nd", 3: "rd"][n % 10] ?? "th"
        return "\(n)\(tail)"
    }
}

public struct CircleTry: Codable, Sendable, Equatable {
    public var at: Date
    public var command: String
    public var error: String
    public var changedBefore: Bool?
    public init(at: Date, command: String, error: String, changedBefore: Bool? = nil) {
        self.at = at; self.command = command; self.error = error; self.changedBefore = changedBefore
    }
    enum CodingKeys: String, CodingKey { case at, command, error, changedBefore = "changed_before" }
}

extension CoreClient {
    public func circleTries(_ id: String) async throws -> [CircleTry] {
        struct Result: Decodable, Sendable { var tries: [CircleTry] }
        let result: Result = try await call("sessions.circles", params: ["id": .string(id)])
        return result.tries
    }
    public func circlesQuiet(_ id: String, quiet: Bool) async throws -> Session {
        try await call("sessions.circles_quiet", params: ["id": .string(id), "quiet": .bool(quiet)])
    }
    /// `sessions.tell`: what is typed into the terminal of an agent that is working.
    public func tell(_ id: String, text: String) async throws -> [TerminalStep] {
        struct Result: Decodable, Sendable { var type: [TerminalStep] }
        let result: Result = try await call("sessions.tell", params: ["id": .string(id), "text": .string(text)])
        return result.type
    }
}

/// Words the owner writes or approves for an agent that is working: kept until they are sent, sent once.
@MainActor @Observable
public final class TellModel {
    @ObservationIgnored weak var store: AppStore?
    /// What is typed, by the place it was typed at (a bar or a card).
    private var drafts: [String: String] = [:]
    /// The last words that went from a place.
    private var sentWords: [String: String] = [:]
    private var problems: [String: String] = [:]
    private var busy: Set<String> = []

    public func text(_ key: String, prefill: String = "") -> String { drafts[key] ?? (sentWords[key] == nil ? prefill : "") }
    public func set(_ text: String, for key: String, prefill: String = "") {
        guard text != self.text(key, prefill: prefill) else { return }
        drafts[key] = text == prefill ? nil : text
        problems[key] = nil
    }
    public func problem(_ key: String) -> String? { problems[key] }
    /// Words were typed there and have not gone.
    public func hasDraft(_ key: String) -> Bool { drafts[key].map { !$0.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty } ?? false }
    public func isSending(_ key: String) -> Bool { busy.contains(key) }
    /// The words went, and nothing new was typed since.
    public func wasSent(_ key: String) -> Bool { sentWords[key] != nil && drafts[key] == nil }
    /// The place is gone: what belongs to it goes too.
    public func forget(_ key: String) { drafts[key] = nil; sentWords[key] = nil; problems[key] = nil }
    /// What the words were about is over: "Sent" goes, what was not sent stays.
    func over(_ key: String) { sentWords[key] = nil }
    var hasTyped: Bool { drafts.values.contains { !$0.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty } }

    /// The one click that sends words to a working agent: typed into its terminal, as an answer is.
    public func send(to session: String, key: String, prefill: String = "") async {
        let words = text(key, prefill: prefill)
        guard let store, !busy.contains(key), !words.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else { return }
        problems[key] = nil
        guard let terminal = store.questions.terminal?(session), terminal.canType else {
            problems[key] = "This agent's terminal is not open in this app. Nothing was sent."
            return
        }
        busy.insert(key)
        defer { busy.remove(key) }
        do {
            let steps = try await store.client.tell(session, text: words)
            // Looked at when it would be typed: the owner may have begun a line meanwhile.
            if !terminal.lineClear { problems[key] = AppStore.lineInTheWay }
            else if let why = await store.type(steps, into: terminal, session: session) {
                problems[key] = why
            } else {
                if drafts[key] == words { drafts[key] = nil }
                sentWords[key] = words
            }
        } catch CoreError.rpc(_, let message) {
            problems[key] = message
        } catch {
            problems[key] = "\(error.localizedDescription) Nothing was typed."
        }
    }
}

extension AppStore {
    func noteCircleChanges(since old: [Session]) {
        let now = Dictionary(sessions.map { ($0.id, $0) }, uniquingKeysWith: { a, _ in a })
        for session in old {
            let key = "circles:\(session.id)"
            // Without its page nothing shows the words any more, and every quit would ask about them.
            if now[session.id] == nil { tells.forget(key) }
            else if session.circles != nil, now[session.id]?.circles == nil { tells.over(key) }
        }
    }

    /// What the bar and the row of this agent show; nil when there is nothing to say.
    public func shownCircles(_ session: Session) -> Circles? {
        circlesSupported && !session.circlesQuiet && session.state != .done && session.state != .failed ? session.circles : nil
    }

    /// "It is fine" and "Watch for circles again".
    public func setCirclesQuiet(_ id: String, _ quiet: Bool) async {
        if let session = await run({ try await client.circlesQuiet(id, quiet: quiet) }) { take(session) }
    }
}
