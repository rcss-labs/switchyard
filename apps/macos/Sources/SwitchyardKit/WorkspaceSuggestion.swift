import Foundation
import Observation

// docs/workspaces.md, Part 1: the repository an agent needs, found by Core.

public enum SuggestionConfidence: String, Codable, Sendable, Equatable {
    case high, medium, low, none
    public init(from decoder: Decoder) throws {
        self = (try? SuggestionConfidence(rawValue: decoder.singleValueContainer().decode(String.self))) ?? .none
    }
    /// Only these two fill the field in. Low or none only say what the candidates are.
    public var fillsTheField: Bool { self == .high || self == .medium }
}

public enum SuggestionMethod: String, Codable, Sendable, Equatable {
    case link, agent, none
    public init(from decoder: Decoder) throws {
        self = (try? SuggestionMethod(rawValue: decoder.singleValueContainer().decode(String.self))) ?? .none
    }
}

/// A repository on this computer. Both fields can come from outside (a folder name): plain text only.
public struct RepoCandidate: Codable, Sendable, Equatable, Hashable {
    public var path: String
    public var name: String
    public init(path: String, name: String) { self.path = path; self.name = name }
}

public struct WorkspaceSuggestion: Codable, Sendable, Equatable {
    public var primary: RepoCandidate?
    public var also: [RepoCandidate]
    public var confidence: SuggestionConfidence
    /// One line, untrusted.
    public var reason: String
    public var method: SuggestionMethod
    public var problem: String?

    public init(primary: RepoCandidate?, also: [RepoCandidate] = [], confidence: SuggestionConfidence, reason: String = "",
                method: SuggestionMethod, problem: String? = nil) {
        self.primary = primary; self.also = also; self.confidence = confidence
        self.reason = reason; self.method = method; self.problem = problem
    }
    enum CodingKeys: String, CodingKey { case primary, also, confidence, reason, method, problem }
    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: CodingKeys.self)
        primary = (try? c.decodeIfPresent(RepoCandidate.self, forKey: .primary)) ?? nil
        also = (try? c.decodeIfPresent([RepoCandidate].self, forKey: .also)) ?? []
        confidence = (try? c.decodeIfPresent(SuggestionConfidence.self, forKey: .confidence)) ?? .none
        reason = (try? c.decodeIfPresent(String.self, forKey: .reason)) ?? ""
        method = (try? c.decodeIfPresent(SuggestionMethod.self, forKey: .method)) ?? .none
        problem = (try? c.decodeIfPresent(String.self, forKey: .problem)) ?? nil
    }
}

extension CoreClient {
    /// `nil` params for what is not given. Core answers a failed suggestion as a `problem`, never as an error.
    public func suggestWorkspace(sourceItemId: String?, text: String?, agent: AgentKind?) async throws -> WorkspaceSuggestion {
        var o: [String: JSONValue] = [:]
        if let sourceItemId { o["source_item_id"] = .string(sourceItemId) }
        if let text { o["text"] = .string(text) }
        if let agent { o["agent"] = .string(agent.rawValue) }
        return try await call("workspace.suggest", params: .object(o))
    }
}

/// What a sheet shows and sends while Core is still working out the repository. It never makes Create wait,
/// and it never overwrites what the owner chose.
@MainActor @Observable
public final class WorkspaceSuggester {
    public typealias Ask = @Sendable (_ sourceItemId: String?, _ text: String?, _ agent: AgentKind?) async -> WorkspaceSuggestion?

    private let pause: Duration
    private let minimumLength: Int
    private let ask: Ask
    private let fill: @MainActor (RepoCandidate) -> Void

    /// "Finding the right repository…"
    public private(set) var isLooking = false
    public private(set) var suggestion: WorkspaceSuggestion?
    private var generation = 0
    private var chosen = false
    private var closed = false
    private var lastAskedText: String?
    private var waiting: Task<Void, Never>?

    /// `fill` is called, on the main actor, when the field should show a repository the owner has not chosen themselves.
    public init(pause: Duration = .milliseconds(1500), minimumLength: Int = 20, ask: @escaping Ask,
                fill: @escaping @MainActor (RepoCandidate) -> Void) {
        self.pause = pause; self.minimumLength = minimumLength; self.ask = ask; self.fill = fill
    }

    // MARK: Asking

    /// An inbox item is asked about at once.
    public func askForItem(_ id: String, agent: AgentKind?) {
        guard !closed, !chosen else { return }
        begin(sourceItemId: id, text: nil, agent: agent)
    }

    /// Typed text is asked about when the typing pauses and it is long enough to mean something.
    public func textChanged(_ text: String, agent: AgentKind?) {
        guard !closed, !chosen else { return }
        let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard trimmed.count >= minimumLength else {
            invalidate()
            lastAskedText = nil
            suggestion = nil
            return
        }
        guard trimmed != lastAskedText else { return }
        invalidate()
        lastAskedText = trimmed
        let mine = generation
        let pause = pause
        waiting = Task { [weak self] in
            try? await Task.sleep(for: pause)
            guard !Task.isCancelled, let self, self.generation == mine else { return }
            self.begin(sourceItemId: nil, text: trimmed, agent: agent, keepingGeneration: true)
        }
    }

    private func begin(sourceItemId: String?, text: String?, agent: AgentKind?, keepingGeneration: Bool = false) {
        if !keepingGeneration { invalidate() }
        let mine = generation
        isLooking = true
        suggestion = nil
        let ask = ask
        Task { [weak self] in
            let answer = await ask(sourceItemId, text, agent)
            self?.receive(answer, generation: mine)
        }
    }

    private func invalidate() {
        generation += 1
        waiting?.cancel(); waiting = nil
        isLooking = false
    }

    private func receive(_ answer: WorkspaceSuggestion?, generation mine: Int) {
        // An answer for an older text, or after the owner chose or the window closed, changes nothing.
        guard mine == generation, !closed, !chosen else { return }
        isLooking = false
        suggestion = answer
        if let answer, answer.confidence.fillsTheField, answer.problem == nil, let primary = answer.primary { fill(primary) }
    }

    /// The owner picked a repository or workspace themselves: nothing from Core is applied from now on.
    public func ownerChose() {
        chosen = true
        invalidate()
        suggestion = nil
    }

    public func close() {
        closed = true
        invalidate()
    }

    // MARK: What is shown

    private var fills: Bool { suggestion.map { $0.confidence.fillsTheField && $0.problem == nil && $0.primary != nil } ?? false }

    /// Why this repository, in plain text, when it was filled in.
    public var reason: String? {
        guard fills, let r = suggestion?.reason.trimmingCharacters(in: .whitespacesAndNewlines), !r.isEmpty else { return nil }
        return r
    }

    /// Shown instead of a fill when Core is not sure, with the candidates as a hint.
    public var notSureHint: String? {
        guard let s = suggestion, s.problem == nil, !fills else { return nil }
        var names: [String] = []
        for c in [s.primary].compactMap({ $0 }) + s.also where !names.contains(c.name) { names.append(c.name) }
        let base = "Not sure which repository this needs."
        switch names.count {
        case 0: return base
        case 1: return "\(base) It may be \(names[0])."
        default: return "\(base) It may be \(names.dropLast().joined(separator: ", ")) or \(names[names.count - 1])."
        }
    }

    /// A failed suggestion is one quiet line, never a dialog.
    public var problemLine: String? {
        guard let p = suggestion?.problem?.trimmingCharacters(in: .whitespacesAndNewlines), !p.isEmpty else { return nil }
        return p
    }
}

/// The one plain line about other agents that work in an agent's folder.
public enum OtherAgentsNote {
    public static func sessionLine(_ names: [String]) -> String? {
        line(names, one: "Another agent works in this folder too", many: "Other agents work in this folder too")
    }
    /// At most three names, then how many more. Names come from outside and stay plain text on one line.
    private static func line(_ names: [String], one: String, many: String) -> String? {
        let clean = names.map(oneLine).filter { !$0.isEmpty }
        guard !clean.isEmpty else { return nil }
        var list = clean.prefix(3).joined(separator: ", ")
        if clean.count > 3 { list += " and \(clean.count - 3) more" }
        return "\(clean.count == 1 ? one : many): \(list)"
    }
    /// A name from outside, as one line of plain text.
    static func oneLine(_ name: String) -> String { name.split(whereSeparator: \.isWhitespace).joined(separator: " ") }
}

/// The lines on the page of an agent that stay for as long as it runs: what its kind does without asking, then who opened it.
public enum AgentNotes {
    public static func lines(for session: Session, kinds: AgentKinds) -> [String] {
        var lines: [String] = []
        if let sentence = kinds.info(session.agent)?.asksLess, !sentence.isEmpty { lines.append(sentence) }
        if let opened = session.openedBy {
            if let agent = opened.agent {
                let name = OtherAgentsNote.oneLine(agent)
                if !name.isEmpty { lines.append("Opened by the agent \(name)") }
            } else {
                lines.append("Not opened in the app")
            }
        }
        return lines
    }
}
