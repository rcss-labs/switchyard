import Foundation

/// Decides which agent terminals start, and when (docs/direct-terminal.md, section 6).
///
/// A terminal is started only for a launch Core offers (`terminal_wanted`). Every terminal is a
/// process of a few hundred megabytes, so at most `maxActive` start at the same time; the next one
/// when a starting agent shows its first event or `slotSeconds` passed. The agent on screen goes
/// first, then those that were working, then the most recently used. An agent that nobody used for
/// days is not offered by Core: it waits for Start (`wake`).
public struct TerminalStartPlanner: Sendable {
    public var maxActive: Int
    public var slotSeconds: TimeInterval

    private var pending: [String] = []
    private var active: [String: Date] = [:]
    var pendingIds: [String] { pending }
    var activeIds: [String] { Array(active.keys) }
    /// Terminals that exist; they are not started again until `ended`.
    private var started: Set<String> = []

    public init(maxActive: Int = 2, slotSeconds: TimeInterval = 10) {
        self.maxActive = maxActive; self.slotSeconds = slotSeconds
    }

    public var queued: Set<String> { Set(pending) }
    public func isQueued(_ id: String) -> Bool { pending.contains(id) }

    /// Core offered a launch for this agent.
    public mutating func want(_ id: String) {
        guard !started.contains(id), !pending.contains(id) else { return }
        pending.append(id)
    }

    /// The owner pressed Start: the terminal starts at once, and an offer for it starts no second one.
    public mutating func wake(_ id: String) {
        pending.removeAll { $0 == id }
        started.insert(id)
    }

    /// The agent's terminal is gone (closed, ended, agent removed); a new offer can start it again.
    public mutating func ended(_ id: String) {
        pending.removeAll { $0 == id }
        active[id] = nil
        started.remove(id)
    }

    /// An event of the agent arrived: when it follows the start, the slot is free.
    public mutating func sawEvent(_ session: Session, now: Date) {
        guard let began = active[session.id], let at = session.lastEventAt, at > began else { return }
        active[session.id] = nil
    }

    /// The agents whose terminals start now.
    public mutating func next(now: Date, session: (String) -> Session?, onScreen: String?) -> [String] {
        active = active.filter { now.timeIntervalSince($0.value) < slotSeconds }
        // One that is not listed yet keeps its place: the offer can arrive before the agent does.
        func working(_ s: Session) -> Bool { s.interruption?.wasWorking == true }
        let order = pending.compactMap { id in session(id).map { (id, $0) } }.sorted { a, b in
            if (a.0 == onScreen) != (b.0 == onScreen) { return a.0 == onScreen }
            if working(a.1) != working(b.1) { return working(a.1) }
            return (a.1.lastEventAt ?? a.1.createdAt) > (b.1.lastEventAt ?? b.1.createdAt)
        }
        var go: [String] = []
        for (id, _) in order where active.count < maxActive {
            active[id] = now
            started.insert(id)
            go.append(id)
        }
        pending.removeAll { go.contains($0) }
        return go
    }
}

extension TerminalStartPlanner {
    /// Nothing waits and nothing is starting.
    public var isIdle: Bool { pendingIds.isEmpty && activeIds.isEmpty }
}
