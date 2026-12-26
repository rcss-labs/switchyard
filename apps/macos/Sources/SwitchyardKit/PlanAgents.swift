import Foundation

// The plan, one agent at a time: who is listed and in which order, which one is shown, and the sections of its page.

/// The entries of the list that are no agent's id.
public enum PlanChoice {
    public static let all = "all"
    public static let noAgent = "none"
}

public enum PlanAgentTone: Equatable, Sendable { case bad, attention, teal, good, info, quiet }

public enum PlanAgentGroup: Int, Equatable, Sendable {
    case needsYou, working, finished
    public var title: String {
        switch self {
        case .needsYou: "Needs you"
        case .working: "Working"
        case .finished: "Finished"
        }
    }
}

public struct PlanAgentLine: Identifiable, Equatable, Sendable {
    public var id: String
    public var name: String
    public var group: PlanAgentGroup
    public var tone: PlanAgentTone
    public var gone: Bool
    public var badge: Int
    public var count: String?
    /// The row as a screen reader says it.
    public var spoken: String {
        let done = count.map { "\($0.replacingOccurrences(of: "/", with: " of ")) done" }
        return [name, group.title.lowercased(), done, badge > 0 ? "\(badge) waiting for you" : nil].compactMap { $0 }.joined(separator: ", ")
    }
}

public struct PlanAgentList: Equatable, Sendable {
    public var lines: [PlanAgentLine] = []
    public var noAgent = false
    public var done = 0
    public var total = 0
    public var spoken: String { "All agents, \(done) of \(total) done" }
    /// What can be picked, in the order of the list.
    public var choices: [String] { [PlanChoice.all] + lines.map(\.id) + (noAgent ? [PlanChoice.noAgent] : []) }
}

public struct PlanAgentHead: Equatable, Sendable {
    public var name: String
    public var line: String
    public var failure: String?
    public var canOpen: Bool
    public var canAsk: Bool
    public var goal: PlanGoalHeader?
}

public enum PlanAgentSection: Equatable, Sendable { case waits, failed, now, next, done }

public struct PlanWaitStep: Equatable, Sendable {
    public var goal: String
    public var step: PlanStep
}

public enum PlanAgentRow: Identifiable, Equatable, Sendable {
    case section(PlanAgentSection, count: Int, skipped: Int, open: Bool?)
    case goal(PlanAgentSection, PlanGoalHeader)
    case wait(Int, PlanWait, step: PlanWaitStep?)
    case step(goal: String, PlanStep, first: Bool, last: Bool)
    case more(rest: Int, open: Bool)
    case empty

    public var id: String {
        switch self {
        case .section(let kind, _, _, _): "section:\(kind)"
        case .goal(let kind, let goal): "goal:\(kind)/\(goal.id)"
        case .wait(let number, _, _): "wait:\(number)"
        case .step(let goal, let step, _, _): Plan.rowId(goal: goal, step: step.id)
        case .more: "more"
        case .empty: "empty"
        }
    }
}

extension PlanWait {
    /// The card's title on its agent's page. A question's own is the agent's name, which the header already says.
    public var heading: String { kind == "question" ? "Asks you" : title }

    /// Under the title. Core sends a step's note as the wait's text: it is said once.
    public func lines(step: PlanStep?) -> [String] {
        [unknownKind, text, step?.note == text ? nil : step?.note].compactMap { $0 }
    }
}

extension Plan {
    /// Hidden goals count nowhere, unless they are shown.
    private func counted(_ showHidden: Bool) -> [(group: String, goal: PlanGoal)] {
        groups.flatMap { group in group.goals.filter { showHidden || $0.hidden != true }.map { (group.id, $0) } }
    }

    /// A step is an agent's when it says so, or says nothing and the goal is that agent's alone.
    private static func isStep(_ step: PlanStep, of agent: String, in goal: PlanGoal) -> Bool {
        let session = step.sessionId ?? ""
        if agent == PlanChoice.noAgent { return session.isEmpty && goal.sessionIds.isEmpty }
        return session.isEmpty ? goal.sessionIds == [agent] : session == agent
    }

    /// The goals an agent has a part in: it works on them, or a step of them is its own.
    private func goals(of agent: String, showHidden: Bool) -> [(group: String, goal: PlanGoal)] {
        counted(showHidden).filter { entry in
            entry.goal.sessionIds.contains(agent) || entry.goal.steps.contains { Self.isStep($0, of: agent, in: entry.goal) }
        }
    }

    func agentList(showHidden: Bool, session: (String) -> Session?, title: (Session) -> String) -> PlanAgentList {
        var list = PlanAgentList()
        // In the order the plan first names them, so that a line does not move but from one group to another.
        var ids: [String] = []
        var named: Set<String> = []
        func name(_ id: String?) {
            if let id, !id.isEmpty, named.insert(id).inserted { ids.append(id) }
        }
        for (_, goal) in counted(showHidden) {
            goal.sessionIds.forEach(name)
            goal.steps.forEach { name($0.sessionId) }
            if goal.sessionIds.isEmpty, goal.steps.allSatisfy({ ($0.sessionId ?? "").isEmpty }) { list.noAgent = true }
            list.total += goal.steps.count
            list.done += goal.steps.filter { $0.state == .done }.count
        }
        var badges: [String: Int] = [:]
        for wait in waits {
            name(wait.sessionId)
            badges[wait.sessionId, default: 0] += 1
        }
        let lines = ids.map { id -> PlanAgentLine in
            let agent = session(id)
            let mine = goals(of: id, showHidden: showHidden)
            let steps = mine.flatMap { entry in entry.goal.steps.filter { Self.isStep($0, of: id, in: entry.goal) } }
            let done = steps.filter { $0.state == .done }.count
            let open = steps.contains { $0.state != .done && $0.state != .skipped }
            let failed = agent?.state == .failed
            let asks = agent.map { $0.state == .waitingOnMe && !$0.isFinishedTurn } ?? false
            let works = agent?.state == .running || agent?.state == .preparing
            let ended = agent == nil || agent?.state == .done || failed
            let badge = badges[id] ?? 0
            let group: PlanAgentGroup = badge > 0 || asks || failed ? .needsYou
                : ended || (!steps.isEmpty && !open && !works) ? .finished : .working
            let tone: PlanAgentTone = failed ? .bad : asks ? .attention : agent?.state == .waitingOnMe ? .teal
                : works ? .good : agent?.state == .review ? .info : .quiet
            // An agent that is gone has no name left: its goal says which it was.
            return PlanAgentLine(id: id, name: agent.map(title) ?? mine.first?.goal.title ?? "An agent", group: group, tone: tone,
                                 gone: agent == nil, badge: badge, count: steps.isEmpty ? nil : "\(done)/\(steps.count)")
        }
        // What waits for an answer stands above what only failed.
        list.lines = lines.filter { $0.group == .needsYou && $0.badge > 0 } + lines.filter { $0.group == .needsYou && $0.badge == 0 }
            + lines.filter { $0.group == .working } + lines.filter { $0.group == .finished }
        return list
    }

    func agentHead(_ agent: String, showHidden: Bool, session: Session?, title: (Session) -> String, kindName: (AgentKind) -> String, now: Date) -> PlanAgentHead {
        let mine = goals(of: agent, showHidden: showHidden)
        var head = PlanAgentHead(name: "No agent", line: "Goals that no agent works on", canOpen: false, canAsk: false)
        // One goal is named here; more are headings on the page.
        if mine.count == 1 { head.goal = Self.header(mine[0]) }
        if agent == PlanChoice.noAgent { return head }
        guard let session else {
            head.name = mine.first?.goal.title ?? "An agent"
            head.line = "This agent is gone"
            return head
        }
        var state: String
        switch session.state {
        case .running, .preparing:
            state = "working"
            if let since = session.progress?.workingSince { state += " for \(Self.lasted(since, now: now))" }
        case .waitingOnMe: state = session.isFinishedTurn ? "finished its turn" : "waits for you"
        case .review: state = "in review"
        case .failed: state = "failed"
        case .done: state = "finished"
        }
        var facts = [kindName(session.agent)]
        if let project = session.repoPath?.split(separator: "/").last { facts.append(String(project)) }
        if !session.host.isEmpty, session.host != localHostName { facts.append(session.host) }
        facts.append(state)
        head.name = title(session)
        head.line = facts.joined(separator: " · ")
        if session.state == .failed { head.failure = session.failureReason?.split(whereSeparator: \.isNewline).first.map(String.init) }
        head.canOpen = true
        head.canAsk = session.state != .done && session.state != .failed
        return head
    }

    private static func lasted(_ since: Date, now: Date) -> String {
        let minutes = max(0, Int(now.timeIntervalSince(since) / 60))
        if minutes == 0 { return "just now" }
        if minutes < 60 { return "\(minutes) min" }
        if minutes < 1440 { return "\(minutes / 60) h \(minutes % 60) min" }
        return minutes < 2880 ? "1 day" : "\(minutes / 1440) days"
    }

    private static func header(_ entry: (group: String, goal: PlanGoal)) -> PlanGoalHeader {
        let goal = entry.goal
        return PlanGoalHeader(id: goal.id, group: entry.group, title: goal.title, source: goal.source, sessionIds: goal.sessionIds,
                              done: goal.done, total: goal.total, statedAt: goal.statedAt, hidden: goal.hidden == true, open: true)
    }

    /// Waits for you, Failed, Now, Next, Done; an empty section is left out.
    func agentPage(_ agent: String, showHidden: Bool, unfolded: Set<String>) -> [PlanAgentRow] {
        let mine = goals(of: agent, showHidden: showHidden)
        var rows: [PlanAgentRow] = []
        /// `goal/step` of what is shown as a wait, and so nowhere else.
        var waited: Set<String> = []
        var asks: [PlanAgentRow] = []
        for (number, wait) in waits.enumerated() where wait.sessionId == agent {
            var found: PlanWaitStep?
            if wait.kind == "step", let goal = wait.goal,
               let step = groups.flatMap(\.goals).first(where: { $0.id == goal })?.steps.first(where: { $0.id == wait.step }) {
                found = PlanWaitStep(goal: goal, step: step)
                waited.insert("\(goal)/\(step.id)")
            }
            asks.append(.wait(number, wait, step: found))
        }
        if !asks.isEmpty { rows = [.section(.waits, count: asks.count, skipped: 0, open: nil)] + asks }

        typealias Entry = (goal: (group: String, goal: PlanGoal), step: PlanStep)
        var failed: [Entry] = [], current: [Entry] = [], next: [Entry] = [], done: [Entry] = []
        for entry in mine {
            for step in entry.goal.steps where Self.isStep(step, of: agent, in: entry.goal) && !waited.contains("\(entry.goal.id)/\(step.id)") {
                // A state that this app does not know is not "to come".
                if step.stateWord != nil { current.append((entry, step)); continue }
                switch step.state {
                case .failed: failed.append((entry, step))
                case .todo: next.append((entry, step))
                case .done, .skipped: done.append((entry, step))
                case .running, .waiting: current.append((entry, step))
                }
            }
        }
        let headings = mine.count > 1 || agent == PlanChoice.noAgent
        func lay(_ section: PlanAgentSection, _ entries: [Entry]) {
            for (i, entry) in entries.enumerated() {
                let id = entry.goal.goal.id
                let first = i == 0 || headings && entries[i - 1].goal.goal.id != id
                let last = i == entries.count - 1 || headings && entries[i + 1].goal.goal.id != id
                if first, headings { rows.append(.goal(section, Self.header(entry.goal))) }
                rows.append(.step(goal: id, entry.step, first: first, last: last))
            }
        }
        if !failed.isEmpty {
            rows.append(.section(.failed, count: failed.count, skipped: 0, open: nil))
            lay(.failed, failed)
        }
        if !current.isEmpty {
            rows.append(.section(.now, count: 0, skipped: 0, open: nil))
            lay(.now, current)
        }
        if !next.isEmpty {
            // A few say what comes; one more is shown rather than folded away.
            let folds = next.count > 4, open = unfolded.contains("next")
            rows.append(.section(.next, count: 0, skipped: 0, open: nil))
            lay(.next, folds && !open ? Array(next.prefix(3)) : next)
            if folds { rows.append(.more(rest: next.count - 3, open: open)) }
        }
        if !done.isEmpty {
            let skipped = done.filter { $0.step.state == .skipped }.count, open = unfolded.contains("done")
            rows.append(.section(.done, count: done.count - skipped, skipped: skipped, open: open))
            if open { lay(.done, done) }
        }
        return rows.isEmpty ? [.empty] : rows
    }
}

extension PlanModel {
    /// Where all the changes are listed. Not a pick of the owner.
    public func showAllChanges() {
        showChanges = true
        show(PlanChoice.all)
    }

    /// What a wait's card on its agent's page offers: what a click on the step there would do, when it does something.
    public func pageAction(of wait: PlanWait, step: PlanWaitStep?) -> PlanWaitAction {
        let action = action(of: wait)
        guard case .show = action, step.map({ leadsSomewhere($0.step) }) != true else { return action }
        return .nothing("its agent is gone")
    }

    public var agents: PlanAgentList {
        guard let plan, let store else { return PlanAgentList() }
        return plan.agentList(showHidden: showHidden, session: { store.session($0) }, title: { store.title(for: $0) })
    }

    /// Empty for All agents.
    public var agentPage: [PlanAgentRow] {
        guard let plan, let choice, choice != PlanChoice.all else { return [] }
        let mine = choice + "/"
        return plan.agentPage(choice, showHidden: showHidden,
                              unfolded: Set(unfolded.filter { $0.hasPrefix(mine) }.map { String($0.dropFirst(mine.count)) }))
    }

    public func agentHead(now: Date) -> PlanAgentHead? {
        guard let plan, let store, let choice, choice != PlanChoice.all else { return nil }
        return plan.agentHead(choice, showHidden: showHidden, session: store.session(choice), title: { store.title(for: $0) },
                              kindName: { store.agentKinds.shortName(of: $0) }, now: now)
    }
}
