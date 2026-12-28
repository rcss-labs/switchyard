import Foundation
import Observation

public struct StartLine: Identifiable, Equatable, Sendable {
    public var id: String { item.id }
    public let item: SourceItem
    public let agentName: String?
    public var included = true
    public var looking = false
    public var sessionId: String?
}

public enum StartStatus: Equatable, Sendable { case waiting, starting, started, failed(String) }

/// Several tickets sent to agents together: one line each, one template for all, each with its own result.
@MainActor @Observable
public final class StartPlan: Identifiable {
    public private(set) var lines: [StartLine]
    public private(set) var template: AgentTemplate?
    /// The blanks no ticket fills, typed once for all lines.
    public var values: [String: String] = [:]
    /// One place for all lines: a repository for each, one folder they share, or a scratch folder for each.
    private var workPlace = WorkPlace()
    public var place: WorkspaceKind {
        get { workPlace.kind }
        set { workPlace.kind = newValue }
    }
    public var folder: String {
        get { workPlace.folder }
        set { workPlace.folder = newValue }
    }
    /// Files that every agent of this start gets.
    public let files = AttachedFiles()

    @ObservationIgnored private weak var store: AppStore?
    private var repos: [String: String] = [:]
    private var suggested: [String: String] = [:]
    private var agents: [String: AgentKind] = [:]
    private var hosts: [String: String] = [:]
    private var branches: [String: String] = [:]
    private var starting: Set<String> = []
    private var errors: [String: String] = [:]
    /// Lines of which nobody knows whether their agent was made, with the agents their item had before the start.
    private var unsure: [String: Set<String>] = [:]
    @ObservationIgnored private var closed = false
    /// Lines whose computer cannot take files, and those the owner starts without them.
    private var needsUpdate: Set<String> = []
    private var withoutFiles: Set<String> = []

    init(_ ids: [String], store: AppStore) {
        self.store = store
        files.takesBundles = store.bundles.supported
        lines = ids.compactMap { store.shownItem($0) }.map { item in
            let agent = item.sessionId.flatMap { store.session($0) }?.name
            return StartLine(item: item, agentName: agent, included: agent == nil)
        }
    }

    private func line(_ id: String) -> StartLine? { lines.first { $0.id == id } }
    private func change(_ id: String, _ body: (inout StartLine) -> Void) {
        if let i = lines.firstIndex(where: { $0.id == id }) { body(&lines[i]) }
    }

    // MARK: What each line says

    public var needsRepo: Bool { place == .worktree }
    /// The path of a folder template is no repository.
    private var templateRepo: String? { template?.workspace == .worktree ? template?.repoPath : nil }
    public var needsFolder: Bool { place == .folder }
    public func repo(of id: String) -> String {
        guard needsRepo else { return "" }
        if let chosen = repos[id] { return chosen }
        if let path = templateRepo { return path }
        if let found = suggested[id] { return found }
        let saved = store?.repos ?? []
        return saved.count == 1 ? saved[0].path : ""
    }
    public func agent(of id: String) -> AgentKind {
        agents[id] ?? template?.agent ?? store?.repos.first { $0.path == repo(of: id) }?.defaultAgent ?? store?.settings.defaultAgent ?? .claude
    }
    public func host(of id: String) -> String { hosts[id] ?? template?.host ?? localHostName }
    public func branch(of id: String) -> String {
        if let typed = branches[id] { return typed }
        guard let item = line(id)?.item else { return "" }
        return fill(item)?.branch ?? BranchNaming.suggest(for: item)
    }

    public func asksToStartWithoutFiles(_ id: String) -> Bool { needsUpdate.contains(id) }
    public func startWithoutFiles(_ id: String) async {
        withoutFiles.insert(id)
        needsUpdate.remove(id)
        await retry(id)
    }

    public func setRepo(_ path: String, for id: String) { repos[id] = path; errors[id] = nil }
    public func setAgent(_ agent: AgentKind, for id: String) { agents[id] = agent }
    public func setHost(_ host: String, for id: String) { hosts[id] = host }
    public func setBranch(_ branch: String, for id: String) { branches[id] = branch; errors[id] = nil }
    public func setIncluded(_ on: Bool, for id: String) { change(id) { $0.included = on } }

    /// The template is for all lines: what it names replaces what was chosen line by line.
    public func use(_ new: AgentTemplate?) {
        template = new
        workPlace.take(new)
        if templateRepo != nil { repos = [:] }
        if new?.agent != nil { agents = [:] }
        if new?.host != nil { hosts = [:] }
    }

    private func fill(_ item: SourceItem) -> TemplateFill? {
        template.map { template in
            var fill = TemplateFill(template, item: item)
            fill.values = values
            return fill
        }
    }

    public var blanks: [String] {
        var all: [String] = []
        for line in lines where line.included {
            for blank in fill(line.item)?.blanks ?? [] where !all.contains(blank) { all.append(blank) }
        }
        return all
    }

    /// Which lines a typed blank fills, when others have their own value for it. nil: all of them.
    public func use(of blank: String) -> String? {
        let included = lines.filter(\.included)
        let lacking = included.filter { fill($0.item)?.blanks.contains(blank) == true }
        guard lacking.count < included.count else { return nil }
        return "Used for " + lacking.map { $0.item.number ?? $0.item.title }.joined(separator: ", ")
    }

    // MARK: What can be started

    public func status(of line: StartLine) -> StartStatus {
        if starting.contains(line.id) { return .starting }
        if let error = errors[line.id] { return .failed(error) }
        guard let sid = self.line(line.id)?.sessionId else { return .waiting }
        if let session = store?.session(sid), session.state == .failed {
            return .failed(session.failureReason ?? "The agent could not be set up.")
        }
        return .started
    }

    private var open: [StartLine] {
        lines.filter { line in
            guard line.included else { return false }
            switch status(of: line) {
            case .waiting, .failed: return true
            case .starting, .started: return false
            }
        }
    }

    private func isReady(_ line: StartLine) -> Bool {
        // One that was set up and failed is retried as it was.
        if line.sessionId != nil { return true }
        guard workPlace.isReady(repo: repo(of: line.id), branch: branch(of: line.id)) else { return false }
        return fill(line.item)?.isComplete ?? true
    }

    /// Something was typed or attached for agents that are not started yet.
    public var hasTyped: Bool {
        if done { return false }
        return !files.chips.isEmpty || (needsFolder && workPlace.hasTypedFolder)
            || values.values.contains { !$0.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }
            // The field may hand back what it shows without anybody having typed.
            || lines.contains { line in branches[line.id].map { $0 != fill(line.item)?.branch ?? BranchNaming.suggest(for: line.item) } == true }
    }

    public var startCount: Int { open.count }
    public var canStart: Bool { !open.isEmpty && open.allSatisfy(isReady) && starting.isEmpty }
    public var done: Bool {
        let chosen = lines.filter(\.included)
        return !chosen.isEmpty && chosen.allSatisfy { status(of: $0) == .started }
    }

    /// The accounts the lines will work as differ by repository and computer only.
    public struct AccountChoice: Equatable, Sendable, Identifiable {
        public var repo: String?
        public var host: String?
        public var lines: [String]
        public var id: String { "\(repo ?? "")\n\(host ?? "")" }
    }

    public var accountChoices: [AccountChoice] {
        var choices: [AccountChoice] = []
        for line in lines where line.included {
            let computer = host(of: line.id)
            let repo = workPlace.path(repo: repo(of: line.id))
            let host = computer == localHostName ? nil : computer
            if let i = choices.firstIndex(where: { $0.repo == repo && $0.host == host }) { choices[i].lines.append(line.id) }
            else { choices.append(AccountChoice(repo: repo, host: host, lines: [line.id])) }
        }
        return choices
    }

    // MARK: Suggestions

    public func close() {
        closed = true
        files.discard()
        for i in lines.indices { lines[i].looking = false }
    }

    /// Core is asked about two lines at a time. Nothing waits for it: a repository can be chosen by hand.
    public func suggest() async {
        let waiting = lines.filter {
            $0.included && !$0.looking && repos[$0.id] == nil && suggested[$0.id] == nil && needsRepo && templateRepo == nil
        }.map(\.id)
        // Two askers that take turns at one queue.
        let queue = Queue(waiting)
        async let first: Void = ask(from: queue)
        async let second: Void = ask(from: queue)
        _ = await (first, second)
    }

    @MainActor private final class Queue {
        var ids: [String]
        init(_ ids: [String]) { self.ids = ids }
    }

    private func ask(from queue: Queue) async {
        while !closed, !Task.isCancelled, !queue.ids.isEmpty {
            let id = queue.ids.removeFirst()
            if repos[id] == nil { await ask(id) }
        }
    }

    private func ask(_ id: String) async {
        guard let store, !closed else { return }
        change(id) { $0.looking = true }
        let answer = await store.suggestWorkspace(sourceItemId: id, text: nil, agent: agent(of: id))
        change(id) { $0.looking = false }
        guard !closed, repos[id] == nil, let answer, answer.confidence.fillsTheField, answer.problem == nil, let found = answer.primary else { return }
        suggested[id] = found.path
    }

    // MARK: Starting

    /// Starts every line that is not started yet, all at once. A second click finds them starting and sends nothing.
    public func start() async {
        settle()
        guard canStart else { return }
        await launch(open.map(\.id))
    }

    public func retry(_ id: String) async {
        settle()
        guard let line = open.first(where: { $0.id == id }), isReady(line) else { return }
        await launch([id])
    }

    private func launch(_ ids: [String]) async {
        guard let store else { return }
        suggestionsOff(ids)
        // What is on screen now is what is sent.
        let work: [(id: String, session: String?, request: CreateSession)] = ids.compactMap { id in
            guard let line = line(id) else { return nil }
            let repo = repo(of: id), agent = agent(of: id)
            let base = template?.baseBranch ?? store.repos.first { $0.path == repo }?.defaultBaseBranch ?? ""
            let request = CreateSession(
                name: line.item.numberedTitle(separator: " "),
                workspace: workPlace.request(repo: repo, branch: branch(of: id), baseBranch: base),
                sourceItemId: id, agent: agent, host: host(of: id), firstPrompt: fill(line.item)?.message,
                remoteControl: RemoteControlChoice.toSend(agent: agent, setting: store.settings.remoteControl, choice: template?.remoteControl))
            return (id, line.sessionId, request)
        }
        if store.instrumentsKnown { files.takesBundles = store.bundles.supported }
        let attached = store.attachmentsSupported ? files.paths : []
        let bundled = store.bundles.supported ? files.bundlePaths : []
        let outgoing: [(id: String, session: String?, request: CreateSession)] = work.map { item in
            var request = item.request
            if !withoutFiles.contains(item.id) {
                if !attached.isEmpty { request.attachments = attached }
                if !bundled.isEmpty { request.bundles = bundled }
            }
            return (item.id, item.session, request)
        }
        for item in outgoing {
            starting.insert(item.id); errors[item.id] = nil
            unsure[item.id] = nil
        }
        let sends = outgoing.map { item in Task { await self.send(item.id, retrying: item.session, item.request) } }
        await files.sending { for sending in sends { await sending.value } }
    }

    private func suggestionsOff(_ ids: [String]) {
        // A late answer must not change a line that was sent.
        for id in ids where needsRepo && repos[id] == nil { repos[id] = repo(of: id) }
    }

    private func send(_ id: String, retrying session: String?, _ request: CreateSession) async {
        guard let store else { return }
        defer { starting.remove(id) }
        let before = Set(store.sessions.filter { $0.sourceItemId == id }.map(\.id))
        do {
            let made: Session
            if let session { made = try await store.client.retrySession(session) }
            else { made = try await store.client.createSession(request) }
            starting.remove(id)
            took(made, for: id)
        } catch CoreError.rpc(let code, let message) where code == CoreError.conflictCode && request.attachments != nil && message.contains("Update Switchyard") {
            errors[id] = message
            needsUpdate.insert(id)
        } catch CoreError.fileRefused(let path, let reason) {
            files.refused(path, reason)
            errors[id] = CoreError.fileRefused(path: path, reason: reason).localizedDescription
        } catch CoreError.timeout, CoreError.notConnected {
            errors[id] = "Not sure whether it started. Look at the agents before you try again."
            unsure[id] = before
            settle()
        } catch {
            errors[id] = error.localizedDescription
        }
    }

    /// After an unclear answer the agent may appear by itself: its line takes it, so that no second one is made.
    public func settle() {
        for (id, before) in unsure {
            guard let made = store?.sessions.first(where: { $0.sourceItemId == id && !before.contains($0.id) }) else { continue }
            unsure[id] = nil
            errors[id] = nil
            took(made, for: id)
        }
    }

    private func took(_ made: Session, for id: String) {
        change(id) { $0.sessionId = made.id }
        store?.took(made, for: id)
        // The picks have done their work: left there, the same tickets would be started again.
        if done { store?.inboxChecked.subtract(lines.map(\.id)) }
    }
}

extension AppStore {
    public func makeStartPlan(_ ids: [String]) -> StartPlan { StartPlan(ids, store: self) }

    /// What the list of the Inbox has highlighted: the item shown, or several that were picked.
    public var listSelection: Set<String> {
        get { inboxChecked.isEmpty ? Set([inboxSelection].compactMap { $0 }) : inboxChecked }
        set {
            if newValue.count <= 1 {
                inboxChecked = []
                inboxSelection = newValue.first
            } else {
                inboxChecked = newValue
                // Which of them is shown afterwards was not chosen by the owner.
                if inboxSelection.map(newValue.contains) != true { selectByApp(shownInbox.first { newValue.contains($0.id) }?.id) }
            }
        }
    }

    /// The check box of a row, and the space bar. Ticking a row is not reading it.
    public func toggleChecked(_ id: String) {
        if inboxChecked.remove(id) == nil { inboxChecked.insert(id) }
        if inboxChecked.count == 1, let only = inboxChecked.first, only != inboxSelection { selectByApp(only) }
    }
}
