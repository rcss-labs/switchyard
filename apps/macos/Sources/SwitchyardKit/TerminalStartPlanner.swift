import Foundation

/// Decides which agent terminals start, and when (docs/direct-terminal.md, section 6).
///
/// A terminal is started only for a launch Core offers (`terminal_wanted`). Every terminal is a
/// process of a few hundred megabytes, so at most `maxActive` start at the same time; the next one
/// when a starting agent shows its first event or `slotSeconds` passed. The agent on screen goes
/// first, then those that were working, then the most recently used. An agent not used for
/// `asleepAfter` waits for a click on Start, even when it is on screen.
public struct TerminalStartPlanner: Sendable {
    public var maxActive: Int
    public var slotSeconds: TimeInterval
    public var asleepAfter: TimeInterval

    private var pending: [String] = []
    private var active: [String: Date] = [:]
    var pendingIds: [String] { pending }
    var activeIds: [String] { Array(active.keys) }
    private var asleep: Set<String> = []
    /// Terminals that exist; they are not started again until `ended`.
    private var started: Set<String> = []

    public init(maxActive: Int = 2, slotSeconds: TimeInterval = 10, asleepAfter: TimeInterval = 3 * 86_400) {
        self.maxActive = maxActive; self.slotSeconds = slotSeconds; self.asleepAfter = asleepAfter
    }

    public var queued: Set<String> { Set(pending) }
    public var sleeping: Set<String> { asleep }
    public func isQueued(_ id: String) -> Bool { pending.contains(id) }
    public func isAsleep(_ id: String) -> Bool { asleep.contains(id) }

    /// Core offered a launch for this agent.
    public mutating func want(_ id: String) {
        guard !started.contains(id), !pending.contains(id), !asleep.contains(id) else { return }
        pending.append(id)
    }

    /// The owner pressed Start on an agent that was asleep: its terminal starts at once.
    public mutating func wake(_ id: String) -> Bool {
        guard asleep.remove(id) != nil || pending.contains(id) else { return false }
        pending.removeAll { $0 == id }
        started.insert(id)
        return true
    }

    /// The agent's terminal is gone (closed, ended, agent removed); a new offer can start it again.
    public mutating func ended(_ id: String) {
        pending.removeAll { $0 == id }
        asleep.remove(id)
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
        pending.removeAll { session($0) == nil }
        for id in pending {
            guard let s = session(id) else { continue }
            if now.timeIntervalSince(s.lastEventAt ?? s.createdAt) >= asleepAfter { asleep.insert(id) }
        }
        pending.removeAll { asleep.contains($0) }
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
