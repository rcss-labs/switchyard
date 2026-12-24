import Foundation
import Observation

// docs/api.md, "Progress". Every text here comes from an agent: shown as typed, never as markup.

/// What the row of a running agent shows.
public struct RunProgress: Codable, Sendable, Equatable, Hashable {
    /// Since the owner's last message; nil while the agent does not work.
    public var workingSince: Date?
    public var done = 0
    public var total = 0
    public var current: String?
    public var activity: String?
    public var activityAt: Date?
    public var hasList = false

    public init(workingSince: Date? = nil, done: Int = 0, total: Int = 0, current: String? = nil, activity: String? = nil, activityAt: Date? = nil, hasList: Bool = false) {
        self.workingSince = workingSince; self.done = done; self.total = total; self.current = current
        self.activity = activity; self.activityAt = activityAt; self.hasList = hasList
    }

    enum CodingKeys: String, CodingKey {
        case workingSince = "working_since", done, total, current, activity, activityAt = "activity_at", hasList = "has_list"
    }

    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: CodingKeys.self)
        workingSince = try? c.decodeIfPresent(Date.self, forKey: .workingSince)
        done = try c.decodeIfPresent(Int.self, forKey: .done) ?? 0
        total = try c.decodeIfPresent(Int.self, forKey: .total) ?? 0
        current = try c.decodeIfPresent(String.self, forKey: .current)
        activity = try c.decodeIfPresent(String.self, forKey: .activity)
        activityAt = try? c.decodeIfPresent(Date.self, forKey: .activityAt)
        hasList = try c.decodeIfPresent(Bool.self, forKey: .hasList) ?? false
    }

    /// What the agent does now: the step in progress, else its last action.
    public var line: String? { [current, activity].compactMap { $0 }.first { !$0.isEmpty } }
    /// "4 of 7". An agent without a list has no count and no bar.
    public var count: String? { hasList && total > 0 ? "\(done) of \(total)" : nil }
    public var fraction: Double { total > 0 ? min(1, Double(done) / Double(total)) : 0 }

    /// "18 min": for how long it works on the present message.
    public func elapsed(now: Date = Date()) -> String? {
        guard let workingSince else { return nil }
        let minutes = max(0, Int(now.timeIntervalSince(workingSince) / 60))
        if minutes < 1 { return "<1 min" }
        return minutes < 60 ? "\(minutes) min" : "\(minutes / 60) h \(minutes % 60) min"
    }
}

public enum StepState: String, Codable, Sendable, Hashable {
    case pending, inProgress = "in_progress", done
    public init(from d: Decoder) throws { self = StepState(rawValue: try d.singleValueContainer().decode(String.self)) ?? .pending }
}

public struct ProgressStep: Codable, Sendable, Equatable, Hashable {
    public var text: String
    public var state: StepState
    public init(_ text: String, _ state: StepState) { self.text = text; self.state = state }
}

public struct ProgressList: Codable, Sendable, Equatable, Hashable, Identifiable {
    public var worker: String
    public var role: String?
    public var steps: [ProgressStep]
    public var updatedAt: Date?
    public var id: String { worker }
    enum CodingKeys: String, CodingKey { case worker, role, steps, updatedAt = "updated_at" }
    public init(worker: String, role: String? = nil, steps: [ProgressStep], updatedAt: Date? = nil) {
        self.worker = worker; self.role = role; self.steps = steps; self.updatedAt = updatedAt
    }
    /// The heading of a subagent's list. The agent's own list has none.
    public var heading: String? { worker == "main" ? nil : role.flatMap { $0.isEmpty ? nil : $0 } ?? "Subagent" }

    public enum Row: Equatable, Sendable, Identifiable {
        case step(Int, ProgressStep)
        /// "5 done", which opens.
        case folded(Int)
        public var id: Int { switch self { case .step(let i, _): return i; case .folded: return -1 } }
    }

    /// Above 12 steps the done ones fold into one row.
    public func rows(unfolded: Bool) -> [Row] {
        let all = steps.enumerated().map { Row.step($0.offset, $0.element) }
        let done = steps.filter { $0.state == .done }.count
        guard steps.count > 12, done > 0, !unfolded else { return all }
        return [.folded(done)] + all.filter { if case .step(_, let step) = $0 { return step.state != .done }; return true }
    }

    /// Core sends at most 100 steps; `total` counts the agent's own list whole.
    public func more(total: Int) -> Int { worker == "main" ? max(0, total - steps.count) : 0 }
}

public struct SessionProgress: Codable, Sendable, Equatable {
    public var lists: [ProgressList]
    public var activity: String?
    public init(lists: [ProgressList] = [], activity: String? = nil) { self.lists = lists; self.activity = activity }
}

extension CoreClient {
    public func progress(_ id: String) async throws -> SessionProgress {
        try await call("sessions.progress", params: .object(["id": .string(id)]))
    }
}

/// How far one agent is. Each agent has its own, so that one that reports redraws its own row and no other.
@MainActor @Observable
public final class AgentProgress {
    public internal(set) var now: RunProgress?
    public private(set) var lists: [ProgressList] = []
    @ObservationIgnored private var asked = 0
    @ObservationIgnored private var taken = 0

    init(_ now: RunProgress?) { self.now = now }

    /// An answer that comes after a newer one is left out; a call that fails leaves the last known list.
    func read(_ ask: () async throws -> SessionProgress) async {
        asked += 1
        let mine = asked
        guard let answer = try? await ask(), mine > taken else { return }
        taken = mine
        if lists != answer.lists { lists = answer.lists }
    }
}

extension AppStore {
    /// Reads the lists of one agent, for the panel that shows them.
    public func readSteps(of id: String) async {
        guard progressSupported else { return }
        await progress(of: id).read { try await client.progress(id) }
    }

    /// "No agent keeps a step list": only when the setting was switched off and none of those that run has one.
    public var saysStepListsAreOff: Bool {
        guard progressSupported, settings.stepLists == false else { return false }
        let running = sessions.filter { $0.state == .running || $0.state == .waitingOnMe }
        return !running.isEmpty && running.allSatisfy { !agentsWithList.contains($0.id) }
    }
}
