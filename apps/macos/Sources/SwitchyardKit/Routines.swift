import Foundation
import Observation

// docs/api.md, "Routines": an agent that starts by itself at set times. Names and prompts can come from an agent:
// plain text only.

public struct RoutineSchedule: Codable, Sendable, Equatable {
    /// `weekly` or `once`.
    public var kind: String
    public var days: [String]?
    public var times: [String]?
    /// "2027-01-04T09:00", of Core's computer.
    public var at: String?
    public init(kind: String, days: [String]? = nil, times: [String]? = nil, at: String? = nil) {
        self.kind = kind; self.days = days; self.times = times; self.at = at
    }
}

public struct RoutineWorkspace: Codable, Sendable, Equatable {
    /// `worktree`, `folder` or `own`.
    public var kind: String
    public var repoPath: String?
    public var baseBranch: String?
    public var path: String?
    enum CodingKeys: String, CodingKey { case kind, repoPath = "repo_path", baseBranch = "base_branch", path }
    public init(kind: String, repoPath: String? = nil, baseBranch: String? = nil, path: String? = nil) {
        self.kind = kind; self.repoPath = repoPath; self.baseBranch = baseBranch; self.path = path
    }
}

public struct RoutineInput: Codable, Sendable, Equatable {
    public var id: String?
    public var name: String
    public var prompt: String
    public var schedule: RoutineSchedule
    public var agent: String?
    public var host: String?
    public var workspace: RoutineWorkspace
    /// Ids of saved connections.
    public var connections: [String]
    public var remoteControl: Bool?
    enum CodingKeys: String, CodingKey { case id, name, prompt, schedule, agent, host, workspace, connections, remoteControl = "remote_control" }
    public init(id: String? = nil, name: String, prompt: String, schedule: RoutineSchedule, agent: String? = nil, host: String? = nil,
                workspace: RoutineWorkspace, connections: [String] = [], remoteControl: Bool? = nil) {
        self.id = id; self.name = name; self.prompt = prompt; self.schedule = schedule; self.agent = agent; self.host = host
        self.workspace = workspace; self.connections = connections; self.remoteControl = remoteControl
    }
}

public struct RoutineRun: Codable, Sendable, Equatable, Identifiable {
    public var id: String
    public var routineId: String
    public var at: Date
    public var byHand: Bool
    public var state: String
    public var reason: String?
    public var sessionId: String?
    public var said: String?
    enum CodingKeys: String, CodingKey { case id, routineId = "routine_id", at, byHand = "by_hand", state, reason, sessionId = "session_id", said }
    public init(id: String, routineId: String, at: Date, byHand: Bool = false, state: String, reason: String? = nil,
                sessionId: String? = nil, said: String? = nil) {
        self.id = id; self.routineId = routineId; self.at = at; self.byHand = byHand; self.state = state; self.reason = reason
        self.sessionId = sessionId; self.said = said
    }
}

public struct RoutineProposal: Codable, Sendable, Equatable {
    public var by: String
    /// Sent back with a yes or no exactly as it came: a date read and written again would lose its last digits.
    public var at: String
    public var routine: RoutineInput
    public init(by: String, at: String, routine: RoutineInput) { self.by = by; self.at = at; self.routine = routine }
}

public struct Routine: Codable, Sendable, Equatable, Identifiable {
    public var id: String
    public var name: String
    public var prompt: String
    public var schedule: RoutineSchedule
    public var agent: String?
    public var host: String?
    public var workspace: RoutineWorkspace
    public var connections: [String]
    public var remoteControl: Bool?
    public var enabled: Bool
    /// False: an agent proposed it and the owner has not said yes.
    public var approved: Bool
    public var nextRun: Date?
    public var waitsForApp: Bool?
    public var lastRun: RoutineRun?
    public var proposal: RoutineProposal?
    enum CodingKeys: String, CodingKey {
        case id, name, prompt, schedule, agent, host, workspace, connections, remoteControl = "remote_control"
        case enabled, approved, nextRun = "next_run", waitsForApp = "waits_for_app", lastRun = "last_run", proposal
    }

    public init(_ input: RoutineInput, id: String, enabled: Bool = true, approved: Bool = true, nextRun: Date? = nil,
                lastRun: RoutineRun? = nil, proposal: RoutineProposal? = nil) {
        self.id = id; name = input.name; prompt = input.prompt; schedule = input.schedule; agent = input.agent; host = input.host
        workspace = input.workspace; connections = input.connections; remoteControl = input.remoteControl
        self.enabled = enabled; self.approved = approved; self.nextRun = nextRun; self.lastRun = lastRun; self.proposal = proposal
    }

    public var input: RoutineInput {
        RoutineInput(id: id, name: name, prompt: prompt, schedule: schedule, agent: agent, host: host, workspace: workspace,
                     connections: connections, remoteControl: remoteControl)
    }

    /// A proposal runs nothing, whatever else is said of it.
    public var isActive: Bool { approved && enabled }

    public func statusWords(now: Date) -> String {
        if !approved { return "Proposed. It does not run until you approve it." }
        if !enabled { return "Off" }
        if waitsForApp == true { return "Waits for Switchyard to open" }
        guard let nextRun else { return "Nothing to come" }
        return "Next run \(RoutineWords.when(nextRun, now: now))"
    }
}

public struct SessionRoutine: Codable, Sendable, Equatable, Hashable {
    public var id: String
    public var name: String
    public var runId: String
    enum CodingKeys: String, CodingKey { case id, name, runId = "run_id" }
    public init(id: String, name: String, runId: String) { self.id = id; self.name = name; self.runId = runId }
}

/// The words of the page, of the form and of the approval.
public enum RoutineWords {
    public static let week = ["mon", "tue", "wed", "thu", "fri", "sat", "sun"]
    public static func day(_ word: String) -> String { CopyText.visible(word.capitalized) }

    public static func when(_ date: Date, now: Date) -> String {
        let time = date.formatted(date: .omitted, time: .shortened)
        if Calendar.current.isDate(date, inSameDayAs: now) { return "today at \(time)" }
        return date.formatted(.dateTime.weekday(.abbreviated).day().month(.abbreviated)) + " at \(time)"
    }

    public static func schedule(_ schedule: RoutineSchedule) -> String {
        switch schedule.kind {
        case "weekly":
            let days = schedule.days ?? []
            let which = Set(days).isSuperset(of: week) ? "Daily" : days.map(day).joined(separator: ", ")
            return "\(which) at \((schedule.times ?? []).map(CopyText.visible).joined(separator: ", "))"
        case "once": return "Once, \(CopyText.visible(schedule.at ?? "").replacingOccurrences(of: "T", with: " "))"
        default: return CopyText.visible(schedule.kind)
        }
    }

    public static func place(_ input: RoutineInput) -> String {
        let workspace = input.workspace
        var words: String
        switch workspace.kind {
        case "worktree":
            words = "A new worktree of \(CopyText.visible(workspace.repoPath ?? ""))"
            if let base = workspace.baseBranch { words += " from \(CopyText.visible(base))" }
        case "folder": words = "The folder \(CopyText.visible(workspace.path ?? ""))"
        case "own": words = "A folder of its own"
        default: words = CopyText.visible(workspace.kind)
        }
        return words + " on " + (input.host.map(CopyText.visible) ?? "this computer")
    }

    public static func result(_ state: String) -> String {
        switch state {
        case "starting": "Starting"
        case "running": "Running"
        case "waiting": "Waiting for you"
        case "finished": "Finished"
        case "failed": "Failed"
        case "skipped": "Skipped"
        case "needs_you": "Needs you"
        default: CopyText.visible(state)
        }
    }

    /// What the owner reads before a yes, and what an agent said: whatever cannot be seen is written out as
    /// `\u{…}`. Line breaks and tabs stay.
    public static func lines(_ text: String) -> String {
        var out = ""
        for scalar in text.unicodeScalars {
            let category = scalar.properties.generalCategory
            let unseen = [.control, .format, .lineSeparator, .paragraphSeparator].contains(category)
                // Tags and the further variation selectors can carry a text of their own.
                || (0xE0000...0xE007F).contains(scalar.value) || (0xE0100...0xE01EF).contains(scalar.value)
                || (0xFE00...0xFE0E).contains(scalar.value)
                // Letters and a joiner that are drawn as nothing.
                || [0x034F, 0x115F, 0x1160, 0x3164, 0xFFA0].contains(scalar.value)
            if unseen && scalar != "\n" && scalar != "\t" { out += "\\u{\(String(scalar.value, radix: 16))}" }
            else { out.unicodeScalars.append(scalar) }
        }
        return out
    }

    public struct Row: Equatable, Sendable, Identifiable {
        public var label: String
        /// The approved value, only where the proposal differs from it.
        public var before: String?
        public var after: String
        public var id: String { label }
    }

    /// What the owner approves; for a change, beside what is approved now.
    public static func approval(of proposed: RoutineInput, approved: RoutineInput?, names: (String) -> String) -> [Row] {
        func values(_ input: RoutineInput) -> [(String, String)] {
            let connections = input.connections.map(names).joined(separator: ", ")
            var rows = [("Name", CopyText.visible(input.name)), ("Prompt", lines(input.prompt)), ("Schedule", schedule(input.schedule)),
                        ("Agent", input.agent.map { AgentKind(rawValue: $0)?.label ?? CopyText.visible($0) } ?? "The default agent"),
                        ("Where", place(input)), ("Connections", connections.isEmpty ? "None" : connections)]
            rows.append(("Remote Control", input.remoteControl.map { $0 ? "On" : "Off" } ?? "As in Settings"))
            return rows.map { ($0.0, lines($0.1)) }
        }
        let old = approved.map { Dictionary(uniqueKeysWithValues: values($0)) }
        return values(proposed).map { label, after in
            Row(label: label, before: old?[label].flatMap { $0 == after ? nil : $0 }, after: after)
        }
    }
}

/// What the form holds, and what it sends.
public struct RoutineDraft: Equatable, Sendable {
    public enum Place: String, CaseIterable, Identifiable, Sendable {
        case worktree, folder, own
        public var id: String { rawValue }
        public var label: String {
            switch self {
            case .worktree: "Repo + worktree"
            case .folder: "Existing folder"
            case .own: "A folder of its own"
            }
        }
    }

    public var id: String?
    public var name = ""
    public var prompt = ""
    public var repeats = true
    public var weekdays: Set<String> = ["mon", "tue", "wed", "thu", "fri"]
    /// "09:00", each.
    public var times = ["09:00"]
    public var once: Date
    /// nil: the default agent of the time of each run.
    public var agent: AgentKind?
    /// The time of a `once` as it was saved: left as it is, it may have passed.
    private var savedOnce: String?
    public var host = localHostName
    public var place = Place.own
    public var repoPath = ""
    public var baseBranch = ""
    public var folder = ""
    public var connections: [String] = []
    public var remoteControl: Bool?

    public init(agent: AgentKind, now: Date = Date()) {
        self.agent = agent.rawValue == "opencode" ? .claude : agent
        once = now.addingTimeInterval(3600)
    }

    public init(_ input: RoutineInput, now: Date = Date()) {
        self.init(agent: .claude, now: now)
        agent = input.agent.flatMap(AgentKind.init(rawValue:))
        id = input.id; name = input.name; prompt = input.prompt
        repeats = input.schedule.kind != "once"
        if repeats {
            weekdays = Set(input.schedule.days ?? []); times = input.schedule.times ?? []
        } else if let date = input.schedule.at.flatMap(Self.stamp.date(from:)) {
            once = date
            savedOnce = input.schedule.at
        }
        host = input.host ?? localHostName
        place = Place(rawValue: input.workspace.kind) ?? .own
        repoPath = input.workspace.repoPath ?? ""; baseBranch = input.workspace.baseBranch ?? ""; folder = input.workspace.path ?? ""
        connections = input.connections; remoteControl = input.remoteControl
    }

    private static var stamp: DateFormatter {
        let formatter = DateFormatter()
        formatter.locale = Locale(identifier: "en_US_POSIX")
        formatter.dateFormat = "yyyy-MM-dd'T'HH:mm"
        return formatter
    }

    /// The chosen databases that go through this server.
    public func neededBy(_ id: String, among saved: [AgentServer]) -> [String] {
        saved.filter { $0.through == id && connections.contains($0.id) }.map { CopyText.visible($0.name) }
    }

    /// A database is chosen together with the server it goes through, which stays while the database is chosen.
    public mutating func toggle(_ id: String, among saved: [AgentServer]) {
        if connections.contains(id) {
            if neededBy(id, among: saved).isEmpty { connections.removeAll { $0 == id } }
            return
        }
        connections.append(id)
        if let through = saved.first(where: { $0.id == id })?.through, !connections.contains(through) { connections.append(through) }
    }

    public func note(for id: String, among saved: [AgentServer]) -> String? {
        let by = neededBy(id, among: saved)
        if !by.isEmpty { return "\(by.joined(separator: ", ")) \(by.count == 1 ? "goes" : "go") through it, so it is chosen too." }
        guard let through = saved.first(where: { $0.id == id })?.through, let server = saved.first(where: { $0.id == through }) else { return nil }
        return "It goes through \(CopyText.visible(server.name)), which is chosen with it."
    }

    /// Why it cannot be saved. Core refuses the same, and more.
    public func problem(now: Date) -> String? {
        if name.trimmingCharacters(in: .whitespaces).isEmpty { return "Give it a name." }
        if prompt.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty { return "Say what the agent should do." }
        if repeats {
            if weekdays.isEmpty { return "Choose at least one day." }
            if times.isEmpty { return "Add at least one time." }
        } else {
            let sent = Self.stamp.string(from: once)
            if sent != savedOnce, let minute = Self.stamp.date(from: sent), minute <= now { return "That time has passed." }
        }
        if place == .worktree && repoPath.isEmpty { return "Choose a repository." }
        if place == .folder && folder.isEmpty { return "Choose a folder." }
        if !connections.isEmpty && host != localHostName { return "With connections a routine runs on this computer." }
        return nil
    }

    public var input: RoutineInput {
        let schedule = repeats
            ? RoutineSchedule(kind: "weekly", days: RoutineWords.week.filter(weekdays.contains), times: Set(times).sorted())
            : RoutineSchedule(kind: "once", at: Self.stamp.string(from: once))
        let workspace: RoutineWorkspace = switch place {
        case .worktree: RoutineWorkspace(kind: "worktree", repoPath: repoPath, baseBranch: baseBranch.isEmpty ? nil : baseBranch)
        case .folder: RoutineWorkspace(kind: "folder", path: folder)
        case .own: RoutineWorkspace(kind: "own")
        }
        return RoutineInput(id: id, name: name.trimmingCharacters(in: .whitespaces), prompt: prompt, schedule: schedule, agent: agent?.rawValue,
                            host: host == localHostName ? nil : host, workspace: workspace, connections: connections, remoteControl: remoteControl)
    }
}

extension CoreClient {
    public func routines() async throws -> [Routine] { try await call("routines.list", params: [:]) }

    public func routinesProblem() async throws -> String? {
        struct Answer: Decodable, Sendable { let problem: String? }
        let answer: Answer = try await call("routines.problem", params: [:])
        return answer.problem
    }

    public func routineRuns(_ id: String) async throws -> [RoutineRun] { try await call("routines.runs", params: ["id": .string(id)]) }

    /// A change of a routine; what it answers is read with the list.
    public func changeRoutine(_ method: String, _ params: [String: JSONValue]) async throws {
        let _: JSONValue = try await call("routines." + method, params: .object(params))
    }
}

/// The open form.
@MainActor @Observable
public final class RoutineEditor: Identifiable {
    public nonisolated let id = UUID()
    public var draft: RoutineDraft
    public fileprivate(set) var saving = false
    public fileprivate(set) var refusal: String?
    init(draft: RoutineDraft) { self.draft = draft }
}

/// The page "Routines".
@MainActor @Observable
public final class RoutinesModel {
    @ObservationIgnored weak var store: AppStore?
    /// Core has the capability `routines`. Without it there is no page and nothing is asked.
    public internal(set) var supported = false
    public private(set) var list: [Routine] = []
    public private(set) var error: String?
    /// Core's sentence about a file of routines it could not read.
    public private(set) var coreProblem: String?
    /// The last read of the list was good.
    private var read = false
    /// "No routines yet" is true only then.
    public var saysNone: Bool { read && coreProblem == nil && list.isEmpty }
    /// Why the saved connections are not known, which keeps "Approve" off.
    public var connectionsProblem: String? { connectionsKnown ? nil : store?.servers.error(of: ServersModel.savedOwner) }
    private var runsById: [String: [RoutineRun]] = [:]
    /// The routines whose runs are on screen.
    public private(set) var opened: Set<String> = []
    private var problems: [String: String] = [:]
    private var busy: Set<String> = []
    public private(set) var editor: RoutineEditor?
    /// The routine the page scrolls to, once.
    public var focus: String?
    /// The agent whose proposal a notification was clicked for, until the list is here.
    @ObservationIgnored private var proposer: String?
    public private(set) var question: ConfirmationQuestion?
    /// The proposal a row shows, and the one of them shown long enough to be approved.
    @ObservationIgnored private var shownProposals: [String: String] = [:]
    private var armed: [String: String] = [:]
    @ObservationIgnored public var hold: Duration = .seconds(1)
    @ObservationIgnored private var asked = 0
    @ObservationIgnored private var taken = 0

    public func runs(of id: String) -> [RoutineRun] { runsById[id] ?? [] }
    public func problem(of id: String) -> String? { problems[id] }
    public func isBusy(_ id: String) -> Bool { busy.contains(id) }
    public func isArmed(_ routine: Routine) -> Bool { routine.proposal != nil && armed[routine.id] == onScreen(routine) }
    public var proposalCount: Int { list.filter { $0.proposal != nil }.count }

    /// The approved routines that use a saved connection, by name.
    public func using(_ connection: String) -> [String] {
        list.filter { $0.approved && $0.connections.contains(connection) }.map { CopyText.visible($0.name) }
    }

    /// The saved connections, for the form and the page.
    public var connections: [AgentServer] { store?.servers.of(ServersModel.savedOwner)?.servers ?? [] }
    /// Until they are read, a proposal cannot say what it would reach.
    public var connectionsKnown: Bool { store?.servers.of(ServersModel.savedOwner) != nil }

    public func connectionWords(_ id: String) -> String {
        guard connectionsKnown else { return "a connection" }
        return connections.first { $0.id == id }.map { "\(CopyText.visible($0.name)) (\($0.protocolWord))" } ?? "a deleted connection"
    }

    public func load() async {
        guard supported, let store else { return }
        asked += 1
        let number = asked
        do {
            let new = try await store.client.routines()
            // A Core from before this question has nothing to say.
            let problem = try? await store.client.routinesProblem()
            guard number > taken else { return }
            taken = number
            list = new; error = nil; read = true; coreProblem = problem
            opened.formIntersection(new.map(\.id))
            findProposal()
        } catch {
            if number > taken { self.error = Self.words(of: error); read = false }
        }
        for id in opened { await loadRuns(id) }
    }

    /// A notice names the agent that proposed, not the routine: its proposal, else the first one.
    func showProposal(from session: String?) {
        proposer = session ?? ""
        findProposal()
    }

    private func findProposal() {
        guard let proposer else { return }
        let proposed = list.filter { $0.proposal != nil }
        guard !proposed.isEmpty else { return }
        let name = store?.session(proposer)?.name
        focus = (proposed.first { $0.proposal?.by == name } ?? proposed[0]).id
        self.proposer = nil
    }

    public func loadConnections() async { await store?.servers.load(ServersModel.savedOwner) }

    public func showRuns(_ id: String, _ on: Bool) {
        if on { opened.insert(id); Task { await loadRuns(id) } } else { opened.remove(id) }
    }

    public func loadRuns(_ id: String) async {
        guard supported, let store else { return }
        do { runsById[id] = try await store.client.routineRuns(id) }
        catch { problems[id] = Self.words(of: error) }
    }

    /// One change of a row at a time; the list is read again whatever Core said.
    private func change(_ id: String, _ method: String, _ params: [String: JSONValue]) async {
        guard let store, !busy.contains(id) else { return }
        busy.insert(id)
        defer { busy.remove(id) }
        problems[id] = nil
        do { try await store.client.changeRoutine(method, params) }
        catch { problems[id] = Self.words(of: error) }
        await load()
    }

    public func enable(_ id: String, _ on: Bool) async { await change(id, "enable", ["id": .string(id), "on": .bool(on)]) }
    public func runNow(_ id: String) async { await change(id, "run_now", ["id": .string(id)]) }
    public func delete(_ id: String) async { await change(id, "delete", ["id": .string(id)]) }

    public func askToDelete(_ routine: Routine) {
        var message = "Agents it started stay."
        if routine.workspace.kind == "own", let store {
            let on = routine.host.map { " on \(CopyText.visible($0))" } ?? ""
            message = "Its folder \(CopyText.visible(store.settings.scratchRoot))/routines/\(CopyText.visible(routine.id)) stays\(on). " + message
        }
        let id = routine.id
        question = ConfirmationQuestion(title: "Delete \(CopyText.visible(routine.name))?", message: message, buttons: [
            ConfirmationButton(title: "Delete", role: .destructive) { [weak self] in Task { await self?.delete(id) } },
            ConfirmationButton(title: "Cancel", role: .cancel) {},
        ])
    }

    public func questionEnded() { question = nil }

    // MARK: A proposal

    /// Everything a click on the buttons of a proposal answers for: its time, the rows as they read now, and the
    /// proposals above it, which move the buttons when one comes or goes.
    public func onScreen(_ routine: Routine) -> String {
        guard let proposal = routine.proposal else { return "" }
        let rows = RoutineWords.approval(of: proposal.routine, approved: routine.approved ? routine.input : nil, names: connectionWords)
        let above = list.prefix { $0.id != routine.id }.filter { $0.proposal != nil }.map(\.id)
        return ([proposal.at] + above + rows.flatMap { [$0.label, $0.before ?? "", $0.after] }).joined(separator: "\u{0}")
    }

    /// The row shows a proposal: "Approve" and "Reject" are off for a moment, so that a click meant for what was
    /// there before does not answer it.
    public func holdProposal(_ routine: Routine) async {
        let id = routine.id, shown = onScreen(routine)
        shownProposals[id] = shown
        armed[id] = nil
        do { try await Task.sleep(for: hold) } catch { return }
        if shownProposals[id] == shown { armed[id] = shown }
    }

    /// Shown long enough, and what it would reach can be named.
    public func canApprove(_ routine: Routine) -> Bool {
        guard let proposal = routine.proposal, isArmed(routine) else { return false }
        return proposal.routine.connections.isEmpty || connectionsKnown
    }

    /// `routine` is what the row was drawn from: Core takes only the proposal that was shown.
    public func approve(_ routine: Routine) async {
        guard let at = routine.proposal?.at, canApprove(routine) else { return }
        await change(routine.id, "approve", ["id": .string(routine.id), "at": .string(at)])
    }

    public func reject(_ routine: Routine) async {
        guard let at = routine.proposal?.at, isArmed(routine) else { return }
        await change(routine.id, "reject", ["id": .string(routine.id), "at": .string(at)])
    }

    // MARK: The form

    public func add() {
        guard let store else { return }
        editor = RoutineEditor(draft: RoutineDraft(agent: store.settings.defaultAgent))
    }

    public func edit(_ routine: Routine) { editor = RoutineEditor(draft: RoutineDraft(routine.input)) }
    public func closeEditor() { editor = nil }

    func left() { editor = nil; question = nil }

    public func save(_ editor: RoutineEditor) async {
        guard let store, !editor.saving, editor.draft.problem(now: Date()) == nil else { return }
        editor.saving = true
        editor.refusal = nil
        do {
            try await store.client.changeRoutine("save", ["routine": try JSONValue(encoding: editor.draft.input)])
        } catch {
            editor.saving = false
            editor.refusal = Self.words(of: error)
            return
        }
        editor.saving = false
        if self.editor === editor { self.editor = nil }
        await load()
    }

    private static func words(of error: Error) -> String {
        if case CoreError.rpc(_, let message) = error { return message }
        return error.localizedDescription
    }
}
