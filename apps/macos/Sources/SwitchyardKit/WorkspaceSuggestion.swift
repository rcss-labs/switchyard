import Foundation
import Observation

// docs/workspaces.md, Part 1 and Part 3: the repository an agent needs, found by Core, and the folders it may also write in.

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
    /// Folders the owner added by hand, for each computer its own: a folder picked on this Mac means nothing on another host.
    private var added: [String: [String]] = [:]
    /// What stands in the field for a folder on another host. It counts even when the owner did not press Add.
    private var typed: [String: String] = [:]
    private var tickedPaths: Set<String> = []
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
            suggestion = nil; tickedPaths = []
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
        suggestion = nil; tickedPaths = []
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
        tickedPaths = []
        if let answer, answer.confidence.fillsTheField, answer.problem == nil, let primary = answer.primary { fill(primary) }
    }

    /// The owner picked a repository or workspace themselves: nothing from Core is applied from now on.
    public func ownerChose() {
        chosen = true
        invalidate()
        suggestion = nil; tickedPaths = []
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

    // MARK: Other folders

    private static func normal(_ path: String) -> String {
        var p = path
        while p.count > 1, p.hasSuffix("/") { p.removeLast() }
        return p
    }

    /// The suggested other repositories, at most five, without the main one.
    public var alsoOptions: [RepoCandidate] { alsoOptions(main: suggestion?.primary?.path) }
    public func alsoOptions(main: String?) -> [RepoCandidate] {
        guard fills, let s = suggestion else { return [] }
        var seen: Set<String> = main.map { [Self.normal($0)] } ?? []
        var out: [RepoCandidate] = []
        for c in s.also {
            let p = Self.normal(c.path)
            if seen.insert(p).inserted { out.append(c) }
            if out.count == 5 { break }
        }
        return out
    }

    public func isTicked(_ c: RepoCandidate) -> Bool { tickedPaths.contains(Self.normal(c.path)) }
    public func setTicked(_ c: RepoCandidate, _ on: Bool) {
        if on { tickedPaths.insert(Self.normal(c.path)) } else { tickedPaths.remove(Self.normal(c.path)) }
    }
    public func addedFolders(on host: String = localHostName) -> [String] { added[host] ?? [] }
    public func addFolder(_ path: String, on host: String = localHostName) {
        let p = Self.normal(path.trimmingCharacters(in: .whitespacesAndNewlines))
        if !p.isEmpty, !addedFolders(on: host).contains(p) { added[host, default: []].append(p) }
    }
    public func removeFolder(_ path: String, on host: String = localHostName) { added[host]?.removeAll { $0 == Self.normal(path) } }

    public func typedFolder(on host: String) -> String { typed[host] ?? "" }
    public func setTypedFolder(_ text: String, on host: String) { typed[host] = text }
    /// Puts what was typed on the list and empties the field.
    public func addTypedFolder(on host: String) {
        addFolder(typedFolder(on: host), on: host)
        typed[host] = nil
    }

    /// Whether the owner can name folders for an agent there. Not on other computers until 0.1.3: Core refuses them.
    public static func canNameFolders(on host: String) -> Bool { host == localHostName }

    /// What goes into `extra_folders`: ticked suggestions and added folders, never the main repository. None for another
    /// computer, also when some were chosen before the host was changed. Read as it stands: Create does not wait for Core.
    public func extraFolders(main: String?, host: String = localHostName) -> [String] {
        guard Self.canNameFolders(on: host) else { return [] }
        let mainPath = main.map(Self.normal)
        var out: [String] = []
        if host == localHostName { for c in alsoOptions(main: main) where isTicked(c) { out.append(Self.normal(c.path)) } }
        out += addedFolders(on: host)
        let waiting = Self.normal(typedFolder(on: host).trimmingCharacters(in: .whitespacesAndNewlines))
        if !waiting.isEmpty { out.append(waiting) }
        var seen: Set<String> = []
        return out.filter { $0 != mainPath && seen.insert($0).inserted }
    }
}

/// The buttons of an approval, the same wherever it can be answered.
public struct ApprovalChoices: Sendable, Equatable {
    public struct Choice: Sendable, Equatable {
        public var decision: ApprovalDecision
        public var openFolder: Bool
        public init(decision: ApprovalDecision, openFolder: Bool) { self.decision = decision; self.openFolder = openFolder }
    }

    public let folder: ApprovalFolder?
    public init(_ approval: Approval) { folder = approval.folder }

    /// "Allow <name> for this session", the main button when the approval has a folder.
    public var folderTitle: String? {
        guard let folder else { return nil }
        var name = folder.name.trimmingCharacters(in: .whitespacesAndNewlines)
        if name.isEmpty { name = (folder.path as NSString).lastPathComponent }
        if name.isEmpty { name = "this folder" }
        if name.count > 24 { name = String(name.prefix(23)) + "…" }
        return "Allow \(name) for this session"
    }
    /// The same with the whole name, for what a screen reader says when the button shows it cut.
    public var folderAccessibilityLabel: String? {
        guard let folder, !folder.name.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else { return folderTitle }
        return "Allow \(folder.name) for this session"
    }
    public var onceTitle: String { folder == nil ? "Allow once" : "Only this file" }
    /// The old second button; with a folder, the main button takes its place.
    public var sessionTitle: String? { folder == nil ? "Allow for this agent" : nil }

    public var folderChoice: Choice? { folder == nil ? nil : Choice(decision: .session, openFolder: true) }
    public var onceChoice: Choice { Choice(decision: .once, openFolder: false) }
    public var sessionChoice: Choice { Choice(decision: .session, openFolder: false) }

    /// What the owner reads first: the path as Core shows it (never the real one when they differ), else the path.
    public var pathLine: String? {
        guard let folder else { return nil }
        let shown = folder.shownPath?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        return shown.isEmpty ? folder.path : shown
    }
    /// What opening means, as Core words it. Always shown when Core sent it.
    public var accessText: String? { Self.text(folder?.access) }
    /// What a special folder is. Information, not a limit.
    public var aboutText: String? { Self.text(folder?.about) }
    /// One line when other running agents have the folder. Nothing is refused.
    public var otherAgentsNote: String? { folder.flatMap { OtherAgentsNote.approvalLine($0.otherAgents) } }
    /// False when the tool that asked cannot be allowed one file: only the whole folder, or Deny.
    public var allowsOnce: Bool { folder?.onlyWholeFolder != true }
    public var allowsAlways: Bool { folder?.onlyWholeFolder != true }
    private static func text(_ text: String?) -> String? {
        let trimmed = text?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        return trimmed.isEmpty ? nil : trimmed
    }
    public var dirtyNote: String? { folder?.dirty == true ? "It has uncommitted changes" : nil }
}

/// The one plain line about other agents that have a folder: in an approval, and on the page of a new agent.
public enum OtherAgentsNote {
    public static func approvalLine(_ names: [String]) -> String? {
        line(names, one: "Another agent has it open", many: "Other agents have it open")
    }
    public static func sessionLine(_ names: [String]) -> String? {
        line(names, one: "Another agent works in this folder too", many: "Other agents work in this folder too")
    }
    /// At most three names, then how many more. Names come from outside and stay plain text on one line.
    private static func line(_ names: [String], one: String, many: String) -> String? {
        let clean = names.map { $0.split(whereSeparator: \.isWhitespace).joined(separator: " ") }.filter { !$0.isEmpty }
        guard !clean.isEmpty else { return nil }
        var list = clean.prefix(3).joined(separator: ", ")
        if clean.count > 3 { list += " and \(clean.count - 3) more" }
        return "\(clean.count == 1 ? one : many): \(list)"
    }
}
