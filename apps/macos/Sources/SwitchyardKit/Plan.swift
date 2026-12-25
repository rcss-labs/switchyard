import Foundation
import Observation

// The plan screen: what is shown, in which order and in which words. It only shows; a click does what it says.

/// What a goal's row says, without its steps: a row that did not change is not drawn again.
public struct PlanGoalHeader: Equatable, Sendable {
    public var id: String
    public var group: String
    public var title: String
    public var source: PlanSource
    public var sessionIds: [String]
    public var done: Int
    public var total: Int
    public var statedAt: Date?
    public var hidden: Bool
    public var open: Bool
    /// Said beside a closed goal's count.
    public var failed = 0
    public var forYou = 0
}

/// What the button beside a wait does.
public enum PlanWaitAction: Equatable, Sendable {
    case answer(String)
    case show(goal: String, step: String)
    case pull(String)
    case link(URL)
    /// Why there is no button.
    case nothing(String?)
}

public enum PlanRow: Identifiable, Equatable, Sendable {
    /// `hidden`: all its goals are.
    case group(id: String, title: String, source: PlanSource, hidden: Bool = false)
    case goal(PlanGoalHeader, last: Bool)
    /// The finished steps before the present one, when they are many.
    case earlier(goal: String, count: Int, open: Bool, last: Bool)
    case step(goal: String, PlanStep, last: Bool)

    public var id: String {
        switch self {
        case .group(let id, _, _, _): "group:\(id)"
        case .goal(let goal, _): "goal:\(goal.id)"
        case .earlier(let goal, _, _, _): "earlier:\(goal)"
        case .step(let goal, let step, _): Plan.rowId(goal: goal, step: step.id)
        }
    }
}

public struct PlanLayout: Equatable, Sendable {
    /// Goals in work first, finished ones after them.
    public var main: [PlanRow] = []
    /// Groups of which nothing was started.
    public var notStarted: [PlanRow] = []
}

/// What a click on a step opens.
public enum PlanTarget: Equatable, Sendable {
    case agent(String)
    case worker(session: String, worker: String)
    case pull(String)
    case link(URL)
    case nothing
}

extension Plan {
    public static func rowId(goal: String, step: String) -> String { "step:\(goal)/\(step)" }

    /// More finished steps than this before the present one fold into one row.
    static let earlierShown = 5

    public func layout(showFinished: Bool, showHidden: Bool, open: [String: Bool] = [:], earlier: Set<String> = []) -> PlanLayout {
        var working: [PlanRow] = [], finished: [PlanRow] = [], notStarted: [PlanRow] = []
        for group in groups {
            let goals = group.goals.filter { showHidden || $0.hidden != true }
            // A group whose goals are all hidden is hidden with them.
            if goals.isEmpty, !group.goals.isEmpty { continue }
            var rows: [PlanRow] = [.group(id: group.id, title: group.title, source: group.source,
                                          hidden: !group.goals.isEmpty && group.goals.allSatisfy { $0.hidden == true })]
            // Stable: the order of Core, or of the owner, within each half.
            for goal in goals.filter({ !$0.isFinished }) + goals.filter(\.isFinished) {
                let isOpen = open[goal.id] ?? (goal.folded == true ? showFinished : !goal.isNotStarted)
                let lead = isOpen ? goal.steps.prefix { $0.state == .done || $0.state == .skipped }.count : 0
                let folds = lead > Self.earlierShown && lead < goal.steps.count
                let steps = !isOpen ? [] : folds && !earlier.contains(goal.id) ? Array(goal.steps.dropFirst(lead)) : goal.steps
                // A question names no goal: it is its agent's.
                let forYou = waits.filter { wait in
                    wait.goal == goal.id || (wait.goal == nil && wait.kind == "question" && goal.sessionIds.contains(wait.sessionId))
                }.count
                rows.append(.goal(PlanGoalHeader(id: goal.id, group: group.id, title: goal.title, source: goal.source, sessionIds: goal.sessionIds,
                                                 done: goal.done, total: goal.total, statedAt: goal.statedAt, hidden: goal.hidden == true, open: isOpen,
                                                 failed: goal.steps.filter { $0.state == .failed && $0.stale != true }.count, forYou: forYou),
                                  last: steps.isEmpty && !folds))
                if folds { rows.append(.earlier(goal: goal.id, count: lead, open: earlier.contains(goal.id), last: steps.isEmpty)) }
                for (i, step) in steps.enumerated() { rows.append(.step(goal: goal.id, step, last: i == steps.count - 1)) }
            }
            if !goals.isEmpty, goals.allSatisfy(\.isNotStarted) { notStarted += rows }
            else if !goals.isEmpty, goals.allSatisfy(\.isFinished) { finished += rows }
            else { working += rows }
        }
        return PlanLayout(main: working + finished, notStarted: notStarted)
    }

    public func sinceLine(now: Date) -> String? {
        guard let seenAt else { return nil }
        let since = "Since you looked \(Self.ago(seenAt, now: now))"
        guard !changes.isEmpty else { return "Nothing changed since you looked \(Self.ago(seenAt, now: now))." }
        func count(_ state: PlanState) -> Int { changes.filter { $0.to == state }.count }
        var said: [String] = []
        let done = count(.done), failed = count(.failed)
        if done > 0 { said.append(done == 1 ? "1 step was finished" : "\(done) steps were finished") }
        if failed > 0 { said.append("\(failed) failed") }
        let waiting = changes.filter { $0.to == .waiting }
        let forYou = waiting.filter { change in waits.contains { $0.goal == change.goal && $0.step == change.step } }.count
        if forYou > 0 { said.append(forYou == 1 ? "1 now waits for you" : "\(forYou) now wait for you") }
        let others = waiting.count - forYou
        if others > 0 { said.append(others == 1 ? "1 now waits" : "\(others) now wait") }
        if said.isEmpty { said.append(changes.count == 1 ? "1 step changed" : "\(changes.count) steps changed") }
        if said.count > 2 { said[said.count - 1] = "and " + said[said.count - 1] }
        return "\(since): \(said.joined(separator: ", "))."
    }

    /// Steps that are counted neither as running nor as waiting: their agent does not work.
    public var staleLine: String? {
        let count = counts.stale
        guard count > 0 else { return nil }
        let stale = groups.flatMap(\.goals).flatMap(\.steps).filter { $0.stale == true }
        let waiting = stale.filter { $0.state == .waiting }.count
        let said = waiting == 0 ? "running" : waiting == stale.count ? "waiting" : "running or waiting"
        return "\(count) said \(said), \(count == 1 ? "its agent" : "their agents") stopped"
    }

    public static func ago(_ date: Date, now: Date) -> String {
        let seconds = Int(now.timeIntervalSince(date))
        if seconds < 60 { return "just now" }
        if seconds < 3600 { return "\(seconds / 60) min ago" }
        if seconds < 86400 { return seconds < 7200 ? "1 hour ago" : "\(seconds / 3600) hours ago" }
        return seconds < 172_800 ? "yesterday" : "\(seconds / 86400) days ago"
    }

    /// A web page only: an agent's text opens nothing else.
    static func web(_ text: String?) -> URL? {
        guard let text, let url = URL(string: text), url.scheme == "https" || url.scheme == "http" else { return nil }
        return url
    }

    /// Whether the address is this pull request or a page of it.
    static func holds(_ pull: String?, _ url: String?) -> Bool {
        guard let pull, let url else { return false }
        return url == pull || ["/", "#", "?"].contains { url.hasPrefix(pull + $0) }
    }

    public static func target(of step: PlanStep, heldPull: String? = nil) -> PlanTarget {
        if let link = step.link {
            // The agent's panel only when it shows that very pull request, not a later or another one.
            if link.kind == "pull" || link.kind == "check", let session = step.sessionId, holds(heldPull, link.url) { return .pull(session) }
            if let url = web(link.url) { return .link(url) }
        }
        guard let session = step.sessionId else { return .nothing }
        if let worker = step.worker { return .worker(session: session, worker: worker) }
        return .agent(session)
    }
}

extension PlanGoal {
    var isFinished: Bool { !steps.isEmpty && steps.allSatisfy { $0.state == .done || $0.state == .skipped } }
    var isNotStarted: Bool { !steps.isEmpty && steps.allSatisfy { $0.state == .todo } }
}

extension PlanStep {
    /// What stands at the right of the step: who and since when, for what, why.
    public func detail(now: Date, agent: Session?, alone: Bool = false) -> String {
        func time(_ date: Date) -> String { LimitClock.text(date, now: now) }
        var parts: [String] = []
        // Stated as running or waiting, and its agent does not work: nothing is claimed about it.
        if stale == true {
            let gone = switch agent?.state {
            case nil: "is gone"
            case .waitingOnMe: "waits for you"
            case .done: "ended"
            case .failed: "failed"
            default: "does not work"
            }
            let at = (said?.at ?? since).map { " at \(time($0))" } ?? ""
            let waited = state == .waiting ? (waitingFor ?? (source == .session ? "you" : nil)).map { " for \($0)" } ?? "" : ""
            parts.append("said \(shownState)\(waited)\(at); the agent \(gone)")
        } else if let stateWord {
            // Not said to be anything that this app knows: only Core's own word.
            parts.append(stateWord)
        } else {
            switch state {
            case .running:
                parts.append("running")
                // On its own page a step need not say whose it is, nor under "Next" that it is to come.
                if let agent, !alone { parts.append(agent.name.count > 40 ? "\(agent.name.prefix(39))…" : agent.name) }
                if let by, !title.localizedCaseInsensitiveContains(by) { parts.append(by) }
                if let since { parts.append(Self.duration(since, now: now)) }
            case .waiting:
                let what = waitingFor ?? (source == .session ? "you" : nil)
                parts.append((what.map { "waits for \($0)" } ?? "waits") + (since.map { " since \(time($0))" } ?? ""))
            case .done: parts.append(since.map { "done \(time($0))" } ?? "done")
            case .failed: parts.append(since.map { "failed \(time($0))" } ?? "failed")
            case .todo: if !alone { parts.append("to come") }
            case .skipped: parts.append("skipped")
            }
        }
        if let note { parts.append(note) }
        if stale != true, let said { parts.append("the agent said \(said.shownState) at \(time(said.at))") }
        return parts.joined(separator: " · ")
    }

    private static func duration(_ since: Date, now: Date) -> String {
        let minutes = max(0, Int(now.timeIntervalSince(since) / 60))
        if minutes == 0 { return "just now" }
        if minutes < 60 { return "\(minutes) min" }
        return minutes < 1440 ? "\(minutes / 60) h \(minutes % 60) min" : "\(minutes / 1440) days"
    }
}

@MainActor @Observable
public final class PlanModel {
    @ObservationIgnored weak var store: AppStore?
    public internal(set) var supported = false
    public private(set) var plan: Plan?
    /// Goals the owner opened or closed; kept over every update.
    public private(set) var open: [String: Bool] = [:]
    /// Goals whose earlier finished steps are shown.
    public private(set) var earlier: Set<String> = []
    public var showFinished = false
    public var showHidden = false { didSet { settle() } }
    public var showChanges = false
    /// The row to scroll to.
    public var focus: String?
    /// The row that was just gone to.
    public private(set) var marked: String?
    @ObservationIgnored public var markTime = Duration.seconds(2)
    @ObservationIgnored private var marks = 0
    /// The step that a tile last went to, by state.
    @ObservationIgnored private var cursor: [PlanState: String] = [:]
    /// The agents that are being asked for their plan.
    public private(set) var asking: Set<String> = []
    /// While the screen is not shown, Core is asked at most this often.
    @ObservationIgnored public var closedInterval = Duration.seconds(60)
    @ObservationIgnored private var closedRead: ContinuousClock.Instant?
    @ObservationIgnored private var closedPending = false

    @ObservationIgnored private var settingsShown = false
    /// The screen is shown: "seen" moves when it is left.
    @ObservationIgnored private var visible = false
    /// The last reading of the shown screen arrived: only then has the owner seen what "seen" would cover.
    @ObservationIgnored private var shownWell = false
    /// Numbers the calls: an answer older than what is shown is left out.
    @ObservationIgnored private var asked = 0
    @ObservationIgnored private var taken = 0

    /// Everything agents are told, as Core words it: the plan and whatever else applies. Nil when there is nothing.
    public var taughtText: String? {
        guard supported, let text = plan?.taughtText, !text.isEmpty else { return nil }
        return text
    }

    /// The pane of Settings that shows `taughtText` came on screen, or left it: closed, hidden or switched away.
    public func taughtShown(_ shown: Bool) {
        guard shown != settingsShown else { return }
        settingsShown = shown
        if shown { Task { await load() } }
    }

    /// What the list shows as picked: `all`, `none` or a session id; nil until the plan is read.
    public private(set) var choice: String?
    /// All agents was on the screen after a reading of this visit: only that shows what "seen" covers.
    @ObservationIgnored private var sawAll = false
    /// The owner's last pick, which is saved; never a fallback.
    @ObservationIgnored var wanted: String?
    @ObservationIgnored var changed: () -> Void = {}
    /// The rule of the first opening is to be applied at the next chance.
    @ObservationIgnored private var ruled = true
    /// `agent/section` of what was unfolded, while the app runs.
    private(set) var unfolded: Set<String> = []

    /// A pick of the owner.
    public func choose(_ id: String) {
        show(id)
        guard wanted != id else { return }
        wanted = id
        changed()
    }

    func show(_ id: String) {
        ruled = false
        choice = id
        noteShown()
    }

    private func noteShown() {
        if visible, shownWell, choice == PlanChoice.all { sawAll = true }
    }

    /// The row above (-1) or below (1); the list does not wrap around.
    public func chooseNext(_ by: Int) {
        let choices = agents.choices
        guard let choice, let at = choices.firstIndex(of: choice), choices.indices.contains(at + by) else { return }
        choose(choices[at + by])
    }

    public func unfold(_ section: String) {
        guard let choice else { return }
        let key = "\(choice)/\(section)"
        if unfolded.remove(key) == nil { unfolded.insert(key) }
    }

    /// The choice stays while its row is there. When the screen is opened, or the row is gone: the saved pick, else
    /// the first that needs the owner, else the first that works, else All agents.
    public func settle() {
        guard plan != nil else { return }
        let list = agents, present = list.choices
        if !ruled, let choice, present.contains(choice) { return }
        ruled = false
        let new: String
        if let wanted, present.contains(wanted) {
            new = wanted
        } else {
            new = list.lines.first.flatMap { $0.group == .finished ? nil : $0.id } ?? PlanChoice.all
            ruled = new == PlanChoice.all
        }
        if choice != new { choice = new }
        noteShown()
    }

    public func entered() {
        // Also before Core is known to have plans: the app can start on this screen.
        guard !visible else { return }
        visible = true
        shownWell = false
        sawAll = false
        ruled = true
        settle()
        Task { await load() }
    }

    /// Goes to the next step of this state, in the order of the screen with everything open.
    public func next(_ state: PlanState) {
        guard let plan else { return }
        let goals = plan.groups.flatMap(\.goals).map(\.id)
        let all = plan.layout(showFinished: true, showHidden: true, open: Dictionary(goals.map { ($0, true) }) { first, _ in first },
                              earlier: Set(goals))
        let found: [(row: String, goal: String, step: String)] = (all.main + all.notStarted).compactMap { row in
            guard case .step(let goal, let step, _) = row, step.state == state, step.stale != true else { return nil }
            return (row.id, goal, step.id)
        }
        guard !found.isEmpty else { return }
        let last = found.firstIndex { $0.row == cursor[state] }
        let next = found[last.map { ($0 + 1) % found.count } ?? 0]
        cursor[state] = next.row
        reveal(goal: next.goal, step: next.step)
    }

    public func has(goal: String, step: String) -> Bool {
        plan?.groups.flatMap(\.goals).contains { $0.id == goal && $0.steps.contains { $0.id == step } } == true
    }

    /// The pull request that the agent's panel shows.
    private func heldPull(_ session: String) -> String? {
        guard let store, let agent = store.session(session) else { return nil }
        return store.pulls.views[session]?.pull?.url ?? agent.prUrl
    }

    public func action(of wait: PlanWait) -> PlanWaitAction {
        let there = store?.session(wait.sessionId) != nil
        let nothing = PlanWaitAction.nothing(there ? nil : "its agent is gone")
        switch wait.kind {
        case "question": return there ? .answer(wait.sessionId) : nothing
        case "step":
            guard let goal = wait.goal, let step = wait.step, has(goal: goal, step: step) else {
                return .nothing(there ? "that step is no longer in the plan" : "its agent is gone")
            }
            return .show(goal: goal, step: step)
        case "pull" where there && (wait.url == nil || Plan.holds(heldPull(wait.sessionId), wait.url)):
            return .pull(wait.sessionId)
        // Also a kind that this app does not know yet.
        default: return Plan.web(wait.url).map { .link($0) } ?? nothing
        }
    }

    /// "Seen" moves only when the owner left by their own act.
    public func left(byOwner: Bool = true) {
        guard visible else { return }
        visible = false
        guard byOwner, sawAll, plan != nil else { return }
        Task { await markSeen() }
    }

    private func take(_ new: Plan, at number: Int) {
        guard number > taken else { return }
        taken = number
        let fresh = new.changes.contains { plan?.changes.contains($0) != true }
        if plan != new { plan = new }
        settle()
        // What All agents showed does not cover a change that came while one agent's page is up.
        if fresh, choice != PlanChoice.all { sawAll = false }
    }

    private func call(_ operation: (CoreClient) async throws -> Plan) async throws {
        guard let store, supported else { return }
        asked += 1
        let number = asked
        take(try await operation(store.client), at: number)
    }

    /// A failed call keeps what is shown.
    public func load() async {
        guard supported else { return }
        if visible {
            do {
                try await call { try await $0.plan() }
                shownWell = true
                noteShown()
            } catch {
                shownWell = false
            }
            return
        }
        // Settings shows what agents are told: a switch changed there is answered at once, with no reading started.
        if settingsShown {
            try? await call { try await $0.plan(look: false) }
            return
        }
        // Only what waits is counted: Core answers from what it holds and starts no reading.
        if let last = closedRead, last.duration(to: .now) < closedInterval {
            guard !closedPending else { return }
            closedPending = true
            Task {
                try? await Task.sleep(until: last.advanced(by: closedInterval), clock: .continuous)
                closedPending = false
                await load()
            }
            return
        }
        closedRead = .now
        try? await call { try await $0.plan(look: false) }
    }

    /// A new connection is asked at once.
    func connected() async {
        closedRead = nil
        // What was on the screen came from the connection that is gone.
        sawAll = false
        shownWell = false
        await load()
    }

    public func markSeen() async {
        guard shownWell else { return }
        // One that fails is dropped: sent later, it would mark as seen what the owner never looked at.
        try? await call { try await $0.planSeen() }
    }

    public func edit(_ edit: PlanEdit) async {
        _ = await store?.run { try await call { try await $0.planEdit(edit) } }
    }

    public func setOpen(_ goal: String, _ isOpen: Bool) { open[goal] = isOpen }

    public func toggleEarlier(_ goal: String) {
        if earlier.remove(goal) == nil { earlier.insert(goal) }
    }

    public func reveal(goal: String, step: String) {
        if plan?.groups.flatMap(\.goals).first(where: { $0.id == goal })?.hidden == true { showHidden = true }
        open[goal] = true
        earlier.insert(goal)
        focus = Plan.rowId(goal: goal, step: step)
        marked = focus
        marks += 1
        let number = marks
        Task {
            try? await Task.sleep(for: markTime)
            if number == marks { marked = nil }
        }
    }

    /// Goes where the step points; the answer is a web page for the browser to show.
    @discardableResult
    public func open(_ step: PlanStep) -> URL? {
        guard let store else { return nil }
        // An agent that was removed has no page any more.
        func there(_ id: String) -> Bool { store.session(id) != nil }
        switch Plan.target(of: step, heldPull: step.sessionId.flatMap { heldPull($0) }) {
        case .agent(let id): if there(id) { store.open(agent: id) }
        case .worker(let id, let worker):
            if there(id) { store.open(agent: id, panel: .workers); store.workers.select(worker) }
        case .pull(let id): store.open(agent: id, panel: .pull)
        case .link(let url): return url
        case .nothing: break
        }
        return nil
    }

    /// Whether `open` would do anything with the step, so that no button is offered that would not.
    public func leadsSomewhere(_ step: PlanStep) -> Bool {
        switch Plan.target(of: step, heldPull: step.sessionId.flatMap { heldPull($0) }) {
        case .agent(let id), .worker(let id, _): store?.session(id) != nil
        case .pull, .link: true
        case .nothing: false
        }
    }

    /// The agent's page with its question open.
    public func answer(_ session: String) {
        guard let store, store.session(session) != nil else { return }
        store.open(agent: session)
        if !store.questionOpen { store.toggleQuestion() }
    }

    public func drop(goal dragged: String, onGoal target: String) async {
        guard dragged != target, let groups = plan?.groups, let goal = groups.flatMap(\.goals).first(where: { $0.id == dragged }),
              let group = groups.first(where: { $0.goals.contains { $0.id == target } }) else { return }
        // An agent's own goal: the agent works for that goal.
        if goal.source == .project, goal.sessionIds.count == 1 { await edit(.assign(session: goal.sessionIds[0], goal: target)) }
        else { await edit(.move(id: dragged, group: group.id, before: target)) }
    }

    public func drop(goal dragged: String, onGroup group: String) async {
        guard plan?.groups.flatMap(\.goals).contains(where: { $0.id == dragged }) == true else { return }
        await edit(.move(id: dragged, group: group))
    }

    /// Types Core's question into the agent's terminal, as words told to a working agent are.
    public func ask(_ session: String) async {
        guard let store, supported, let agent = store.session(session), !asking.contains(session) else { return }
        let name = store.title(for: agent)
        guard let terminal = store.questions.terminal?(session), terminal.canType else {
            return store.showToast("\(name): its terminal is not open in this app. Nothing was sent.", isError: true)
        }
        asking.insert(session)
        defer { asking.remove(session) }
        guard let steps = await store.run({ try await store.client.planAsk(session) }) else { return }
        if !terminal.lineClear { store.showToast("\(name): \(AppStore.lineInTheWay)", isError: true) }
        else if let why = await store.type(steps, into: terminal, session: session) { store.showToast("\(name): \(why)", isError: true) }
        else { store.showToast("\(name) was asked for its plan.", isError: false) }
    }
}
