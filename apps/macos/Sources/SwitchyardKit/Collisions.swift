import Foundation
import Observation

// docs/api.md, "Collisions". Paths, branches and patches are plain text.

public enum CollisionLines: String, Codable, Sendable, Hashable {
    case collide, apart, unknown
    public init(from d: Decoder) throws { self = CollisionLines(rawValue: try d.singleValueContainer().decode(String.self)) ?? .unknown }
}

public struct CollisionSide: Codable, Sendable, Equatable, Hashable {
    public var sessionId: String
    public var name: String
    public var state: SessionState
    public var branch: String
    public var ranges: [[Int]]
    public var whole: Bool
    public var pullUrl: String?

    public init(_ sessionId: String, name: String, state: SessionState = .running, branch: String = "", ranges: [[Int]] = [], whole: Bool = false, pullUrl: String? = nil) {
        self.sessionId = sessionId; self.name = name; self.state = state; self.branch = branch; self.ranges = ranges; self.whole = whole; self.pullUrl = pullUrl
    }
    enum CodingKeys: String, CodingKey { case sessionId = "session_id", name, state, branch, ranges, whole, pullUrl = "pull_url" }
    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: CodingKeys.self)
        sessionId = try c.decode(String.self, forKey: .sessionId)
        name = try c.decodeIfPresent(String.self, forKey: .name) ?? sessionId
        state = try c.decode(SessionState.self, forKey: .state)
        branch = try c.decodeIfPresent(String.self, forKey: .branch) ?? ""
        ranges = try c.decodeIfPresent([[Int]].self, forKey: .ranges) ?? []
        whole = try c.decodeIfPresent(Bool.self, forKey: .whole) ?? false
        pullUrl = try c.decodeIfPresent(String.self, forKey: .pullUrl)
    }

    /// "Lines 40 to 62", "Line 3", "The whole file".
    public var lines: String {
        if whole || ranges.isEmpty { return "The whole file" }
        let parts = ranges.compactMap { pair -> String? in
            guard let from = pair.first, let to = pair.last else { return nil }
            return from == to ? "line \(from)" : "lines \(from) to \(to)"
        }
        let all = parts.joined(separator: ", ")
        return all.prefix(1).uppercased() + all.dropFirst()
    }

    public var stateText: String {
        if pullUrl != nil { return "Pull request open" }
        return switch state {
        case .running: "Running"
        case .waitingOnMe: "Waiting for you"
        case .review: "In review"
        case .preparing: "Preparing"
        case .done: "Done"
        case .failed: "Failed"
        }
    }
}

public struct Collision: Codable, Sendable, Equatable, Identifiable {
    public var id: String
    public var project: String
    public var host: String?
    public var path: String
    public var lines: CollisionLines
    public var sides: [CollisionSide]
    public var second: String
    public var foundAt: Date
    public var quiet: Bool
    public var generated: Bool
    public var notes: [String]

    public init(id: String, project: String, host: String? = nil, path: String, lines: CollisionLines, sides: [CollisionSide], second: String,
                foundAt: Date = Date(), quiet: Bool = false, generated: Bool = false, notes: [String] = []) {
        self.id = id; self.project = project; self.host = host; self.path = path; self.lines = lines; self.sides = sides; self.second = second
        self.foundAt = foundAt; self.quiet = quiet; self.generated = generated; self.notes = notes
    }
    enum CodingKeys: String, CodingKey { case id, project, host, path, lines, sides, second, foundAt = "found_at", quiet, generated, notes }
    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: CodingKeys.self)
        id = try c.decode(String.self, forKey: .id)
        project = try c.decodeIfPresent(String.self, forKey: .project) ?? ""
        host = try c.decodeIfPresent(String.self, forKey: .host)
        path = try c.decode(String.self, forKey: .path)
        lines = try c.decodeIfPresent(CollisionLines.self, forKey: .lines) ?? .unknown
        sides = try c.decode([CollisionSide].self, forKey: .sides)
        second = try c.decodeIfPresent(String.self, forKey: .second) ?? ""
        foundAt = try c.decode(Date.self, forKey: .foundAt)
        quiet = try c.decodeIfPresent(Bool.self, forKey: .quiet) ?? false
        generated = try c.decodeIfPresent(Bool.self, forKey: .generated) ?? false
        notes = try c.decodeIfPresent([String].self, forKey: .notes) ?? []
    }

    public var verdict: String {
        switch lines {
        case .collide: "They will collide when the second one is merged."
        case .apart: "Different places of the file: git can merge them."
        case .unknown: "The lines could not be compared."
        }
    }

    public var headline: String {
        let count = sides.count == 2 ? "two" : sides.count == 3 ? "three" : "\(sides.count)"
        return "\(path) is changed by \(count) agents"
    }

    /// What "Tell the second one" starts with; the owner changes it as wanted.
    public var wordsForTheSecond: String {
        let others = sides.filter { $0.sessionId != second }.map { side in
            var facts: [String] = []
            if !side.branch.isEmpty { facts.append("branch \(side.branch)") }
            if let url = side.pullUrl { facts.append("pull request \(url)") }
            let which = facts.isEmpty ? "" : " (\(facts.joined(separator: ", ")))"
            let lines = side.lines.prefix(1).lowercased() + side.lines.dropFirst()
            return "Another agent, \"\(side.name)\"\(which), also changes \(path), \(lines)."
        }
        return others.joined(separator: " ") + " Keep your change of this file clear of those lines, or tell me how the two fit together."
    }
    public var tellKey: String { tellKey(to: second) }
    public func tellKey(to session: String) -> String { "collision:\(id):\(session)" }
}

public struct CollisionPatch: Codable, Sendable, Equatable {
    public var sessionId: String
    public var patch: String
    public var cut: Bool
    public init(sessionId: String, patch: String, cut: Bool = false) { self.sessionId = sessionId; self.patch = patch; self.cut = cut }
    enum CodingKeys: String, CodingKey { case sessionId = "session_id", patch, cut }
}

public struct CollisionDiff: Codable, Sendable, Equatable {
    public var path: String
    public var sides: [CollisionPatch]
    public init(path: String, sides: [CollisionPatch]) { self.path = path; self.sides = sides }
}

public enum CollisionScope: String, Codable, Sendable { case pair, file, undo }

extension CoreClient {
    public func collisions() async throws -> [Collision] { try await call("collisions.list") }
    public func collisionNotes() async throws -> [String] { try await call("collisions.notes") }
    public func collisionDiff(_ id: String) async throws -> CollisionDiff { try await call("collisions.diff", params: ["id": .string(id)]) }
    public func collisionQuiet(_ id: String, _ scope: CollisionScope) async throws -> [Collision] {
        try await call("collisions.quiet", params: ["id": .string(id), "scope": .string(scope.rawValue)])
    }
}

/// "Two agents, one file".
@MainActor @Observable
public final class CollisionsModel {
    @ObservationIgnored weak var store: AppStore?
    public internal(set) var supported = false
    public private(set) var cards: [Collision] = []
    public private(set) var notes: [String] = []
    /// The panel is open, at this card.
    public var shown: String?
    public var isPanelOpen = false

    /// Numbers the calls: an answer older than what is shown is left out.
    @ObservationIgnored private var asked = 0
    @ObservationIgnored private var taken = 0

    /// The cards that say something now; what was made quiet, and lock files, are only in the panel.
    public var loud: [Collision] { supported ? cards.filter { !$0.quiet && !$0.generated } : [] }
    public func cards(of session: String) -> [Collision] { loud.filter { $0.sides.contains { $0.sessionId == session } } }

    public func open(_ id: String?) {
        shown = id
        isPanelOpen = true
    }

    private func take(_ new: [Collision], at number: Int) {
        guard number > taken else { return }
        taken = number
        // Words typed for a card, or for an agent of it, that is gone go with it.
        for card in cards {
            let kept = Set(new.first { $0.id == card.id }?.sides.map(\.sessionId) ?? [])
            for side in card.sides where !kept.contains(side.sessionId) { store?.tells.forget(card.tellKey(to: side.sessionId)) }
        }
        if cards != new { cards = new }
    }

    public func load() async {
        guard let store, supported else { return }
        asked += 1
        let number = asked
        // A failed list keeps what is shown.
        guard let list = try? await store.client.collisions() else { return }
        take(list, at: number)
        if let said = try? await store.client.collisionNotes(), number == taken, said != notes { notes = said }
    }

    public func quiet(_ id: String, _ scope: CollisionScope) async {
        guard let store, supported else { return }
        asked += 1
        let number = asked
        if let list = await store.run({ try await store.client.collisionQuiet(id, scope) }) { take(list, at: number) }
    }
}
