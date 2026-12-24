import Foundation

// docs/api.md, "Plan". Every title, note and reason is an agent's or the owner's: plain text, never markup.

public enum PlanState: String, Codable, Sendable, Hashable, CaseIterable {
    case todo, running, waiting, done, failed, skipped
    /// A state of a newer Core is shown as still to come: nothing is claimed about it.
    public init(from d: Decoder) throws { self = PlanState(rawValue: try d.singleValueContainer().decode(String.self)) ?? .todo }
}

/// Where a step comes from, so that a fact is never mistaken for a claim.
public enum PlanStepSource: String, Codable, Sendable, Hashable {
    case stated, list, worker, session, pull, check, tag, release, owner
    case unknown
    public init(from d: Decoder) throws { self = PlanStepSource(rawValue: try d.singleValueContainer().decode(String.self)) ?? .unknown }

    /// The small word of a step.
    public var word: String? {
        switch self {
        case .stated: "stated"
        case .list: "list"
        case .worker: "subagent"
        case .session: "agent"
        case .pull: "pull request"
        case .check: "checks"
        case .tag: "tag"
        case .release: "release"
        case .owner: "you"
        case .unknown: nil
        }
    }
}

/// Of a group or a goal.
public enum PlanSource: String, Codable, Sendable, Hashable {
    case stated, project, owner
    public init(from d: Decoder) throws { self = PlanSource(rawValue: try d.singleValueContainer().decode(String.self)) ?? .project }
}

public struct PlanSaid: Codable, Sendable, Equatable, Hashable {
    public var state: PlanState
    public var at: Date
    /// The word of a state that this app does not know.
    public var stateWord: String?
    public init(_ state: PlanState, at: Date) { self.state = state; self.at = at }
}

/// A word of a newer Core, as it is shown: plain and no longer than a word.
private func plainWord(_ word: String) -> String { CopyText.visible(String(word.prefix(40))) }

extension PlanStep {
    public var shownState: String { stateWord ?? state.rawValue }
    public var shownSource: String? { sourceWord ?? source.word }

    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: CodingKeys.self)
        let stateText = try c.decode(String.self, forKey: .state), sourceText = try c.decode(String.self, forKey: .source)
        self.init(try c.decode(String.self, forKey: .id), try c.decode(String.self, forKey: .title),
                  PlanState(rawValue: stateText) ?? .todo, source: PlanStepSource(rawValue: sourceText) ?? .unknown,
                  sessionId: try c.decodeIfPresent(String.self, forKey: .sessionId), worker: try c.decodeIfPresent(String.self, forKey: .worker),
                  by: try c.decodeIfPresent(String.self, forKey: .by), since: try c.decodeIfPresent(Date.self, forKey: .since),
                  waitingFor: try c.decodeIfPresent(String.self, forKey: .waitingFor), note: try c.decodeIfPresent(String.self, forKey: .note),
                  said: try c.decodeIfPresent(PlanSaid.self, forKey: .said), stale: try c.decodeIfPresent(Bool.self, forKey: .stale),
                  link: try c.decodeIfPresent(PlanLink.self, forKey: .link))
        if PlanState(rawValue: stateText) == nil { stateWord = plainWord(stateText) }
        if PlanStepSource(rawValue: sourceText) == nil { sourceWord = plainWord(sourceText) }
    }
}

extension PlanSaid {
    public var shownState: String { stateWord ?? state.rawValue }

    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: CodingKeys.self)
        let stateText = try c.decode(String.self, forKey: .state)
        self.init(PlanState(rawValue: stateText) ?? .todo, at: try c.decode(Date.self, forKey: .at))
        if PlanState(rawValue: stateText) == nil { stateWord = plainWord(stateText) }
    }
    enum CodingKeys: String, CodingKey { case state, at }
}

extension PlanWait {
    public var unknownKind: String? { ["question", "step", "pull"].contains(kind) ? nil : plainWord(kind) }
}

public struct PlanLink: Codable, Sendable, Equatable, Hashable {
    /// `pull`, `check`, `tag`, `release`.
    public var kind: String
    public var text: String
    public var url: String?
    public init(_ kind: String, text: String, url: String? = nil) { self.kind = kind; self.text = text; self.url = url }
}

public struct PlanStep: Codable, Sendable, Equatable, Hashable, Identifiable {
    /// Unique within its goal only.
    public var id: String
    public var title: String
    public var state: PlanState
    public var source: PlanStepSource
    public var sessionId: String?
    public var worker: String?
    public var by: String?
    public var since: Date?
    public var waitingFor: String?
    public var note: String?
    public var said: PlanSaid?
    public var stale: Bool?
    public var link: PlanLink?
    /// The words of a state or a source that this app does not know.
    public var stateWord: String?
    public var sourceWord: String?

    public init(_ id: String, _ title: String, _ state: PlanState, source: PlanStepSource = .stated, sessionId: String? = nil, worker: String? = nil,
                by: String? = nil, since: Date? = nil, waitingFor: String? = nil, note: String? = nil, said: PlanSaid? = nil, stale: Bool? = nil,
                link: PlanLink? = nil) {
        self.id = id; self.title = title; self.state = state; self.source = source; self.sessionId = sessionId; self.worker = worker; self.by = by
        self.since = since; self.waitingFor = waitingFor; self.note = note; self.said = said; self.stale = stale; self.link = link
    }
    enum CodingKeys: String, CodingKey {
        case id, title, state, source, sessionId = "session_id", worker, by, since, waitingFor = "waiting_for", note, said, stale, link
    }
}

public struct PlanGoal: Codable, Sendable, Equatable, Identifiable {
    public var id: String
    public var title: String
    public var source: PlanSource
    public var sessionIds: [String]
    public var done: Int
    public var total: Int
    public var steps: [PlanStep]
    public var statedAt: Date?
    public var hidden: Bool?
    public var folded: Bool?

    public init(_ id: String, _ title: String, source: PlanSource = .stated, sessionIds: [String] = [], done: Int = 0, total: Int = 0,
                steps: [PlanStep] = [], statedAt: Date? = nil, hidden: Bool? = nil, folded: Bool? = nil) {
        self.id = id; self.title = title; self.source = source; self.sessionIds = sessionIds; self.done = done; self.total = total
        self.steps = steps; self.statedAt = statedAt; self.hidden = hidden; self.folded = folded
    }
    enum CodingKeys: String, CodingKey { case id, title, source, sessionIds = "session_ids", done, total, steps, statedAt = "stated_at", hidden, folded }
}

public struct PlanGroup: Codable, Sendable, Equatable, Identifiable {
    public var id: String
    public var title: String
    public var source: PlanSource
    public var goals: [PlanGoal]
    public init(_ id: String, _ title: String, source: PlanSource = .stated, goals: [PlanGoal] = []) {
        self.id = id; self.title = title; self.source = source; self.goals = goals
    }
}

public struct PlanCounts: Codable, Sendable, Equatable {
    public var done = 0, running = 0, waiting = 0, failed = 0, todo = 0, skipped = 0, stale = 0
    public init(done: Int = 0, running: Int = 0, waiting: Int = 0, failed: Int = 0, todo: Int = 0, skipped: Int = 0) {
        self.done = done; self.running = running; self.waiting = waiting; self.failed = failed; self.todo = todo; self.skipped = skipped
    }
    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: CodingKeys.self)
        func count(_ key: CodingKeys) throws -> Int { try c.decodeIfPresent(Int.self, forKey: key) ?? 0 }
        done = try count(.done); running = try count(.running); waiting = try count(.waiting); failed = try count(.failed)
        todo = try count(.todo); skipped = try count(.skipped); stale = try count(.stale)
    }
    public var total: Int { stale + done + running + waiting + failed + todo + skipped }
}

public struct PlanChange: Codable, Sendable, Equatable {
    public var at: Date
    public var group: String
    public var goal: String
    public var step: String
    public var title: String
    public var from: PlanState?
    public var to: PlanState
}

public struct PlanWait: Codable, Sendable, Equatable {
    /// `question`, `step`, `pull`.
    public var kind: String
    public var sessionId: String
    public var title: String
    public var text: String?
    public var since: Date
    public var questionId: String?
    public var url: String?
    public var goal: String?
    public var step: String?
    enum CodingKeys: String, CodingKey { case kind, sessionId = "session_id", title, text, since, questionId = "question_id", url, goal, step }
}

public struct Plan: Codable, Sendable, Equatable {
    public var groups: [PlanGroup]
    public var counts: PlanCounts
    public var seenAt: Date?
    public var changes: [PlanChange]
    public var waits: [PlanWait]
    public var notes: [String]?
    public var taughtText: String?
    public init(groups: [PlanGroup] = [], counts: PlanCounts = PlanCounts(), seenAt: Date? = nil, changes: [PlanChange] = [],
                waits: [PlanWait] = [], notes: [String]? = nil, taughtText: String? = nil) {
        self.groups = groups; self.counts = counts; self.seenAt = seenAt; self.changes = changes; self.waits = waits
        self.notes = notes; self.taughtText = taughtText
    }
    enum CodingKeys: String, CodingKey { case groups, counts, seenAt = "seen_at", changes, waits, notes, taughtText = "taught_text" }
}

/// `plan.edit`: the owner's additions.
public enum PlanEdit: Sendable, Equatable {
    case addGroup(title: String)
    case addGoal(group: String, title: String)
    case rename(id: String, title: String)
    case move(id: String, group: String? = nil, before: String? = nil)
    case assign(session: String, goal: String)
    case unassign(session: String)
    case hide(id: String), show(id: String)
    /// nil takes the owner's word back.
    case setStep(goal: String, step: String, state: PlanState?)
    case delete(id: String)

    var params: [String: JSONValue] {
        func op(_ name: String, _ fields: [String: String?]) -> [String: JSONValue] {
            var out: [String: JSONValue] = ["op": .string(name)]
            for case let (key, value?) in fields { out[key] = .string(value) }
            return out
        }
        switch self {
        case .addGroup(let title): return op("add_group", ["title": title])
        case .addGoal(let group, let title): return op("add_goal", ["group": group, "title": title])
        case .rename(let id, let title): return op("rename", ["id": id, "title": title])
        case .move(let id, let group, let before): return op("move", ["id": id, "group": group, "before": before])
        case .assign(let session, let goal): return op("assign", ["session_id": session, "goal": goal])
        case .unassign(let session): return op("unassign", ["session_id": session])
        case .hide(let id): return op("hide", ["id": id])
        case .show(let id): return op("show", ["id": id])
        case .setStep(let goal, let step, let state):
            var out = op("set_step", ["goal": goal, "step": step])
            out["state"] = state.map { .string($0.rawValue) } ?? .null
            return out
        case .delete(let id): return op("delete", ["id": id])
        }
    }
}

extension CoreClient {
    /// `look: false`: nothing is read for the answer. An older Core ignores it.
    public func plan(look: Bool = true) async throws -> Plan { try await call("plan.get", params: .object(look ? [:] : ["look": .bool(false)])) }
    public func planSeen() async throws -> Plan { try await call("plan.seen") }
    public func planEdit(_ edit: PlanEdit) async throws -> Plan { try await call("plan.edit", params: .object(edit.params)) }
    /// The message that asks an agent for its plan, as what to type.
    public func planAsk(_ session: String) async throws -> [TerminalStep] {
        struct Result: Decodable, Sendable { var type: [TerminalStep] }
        let result: Result = try await call("plan.ask", params: ["session_id": .string(session)])
        return result.type
    }
}
