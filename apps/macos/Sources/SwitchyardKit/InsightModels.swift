import Foundation
import Observation

public enum InsightPhase: Equatable, Sendable {
    case idle, loading, ready
    /// Core does not know the method (an older Core).
    case unsupported
    case failed(String)
}

/// The Usage screen: the owner's choices and the report for them.
@MainActor @Observable
public final class UsageModel {
    public private(set) var report: UsageReport?
    /// The same period per model, with the one before it to compare with.
    public private(set) var models: ModelReport?
    /// Colour the chart by model; off: by tool.
    public var splitByModel = true
    public var selectedModel: String?
    public private(set) var phase: InsightPhase = .idle
    public var days = 30 { didSet { if days != oldValue { changed?() } } }
    public var metric = UsageMetric.cost { didSet { if metric != oldValue { changed?() } } }
    public var grouping = UsageGrouping.agent { didSet { if grouping != oldValue { changed?() } } }
    public var sort = UsageSort.default { didSet { if sort != oldValue { changed?() } } }
    /// Set by the store, which keeps the choices with the rest of the view state.
    var changed: (@MainActor () -> Void)?
    private let client: CoreClient
    private var loadCount = 0

    public init(client: CoreClient) { self.client = client }

    public func load() async {
        loadCount += 1
        let mine = loadCount
        if report == nil { phase = .loading }
        do {
            let wanted = days
            // Two questions, not one: Core counts worked and waited time only inside the period asked for, so the
            // figures of the screen come from `wanted` days, and only the models from twice as many (to compare).
            async let wide = try? client.usageHistory(days: min(366, wanted * 2))
            let history = try await client.usageHistory(days: wanted)
            let both = await wide
            guard mine == loadCount else { return }
            report = UsageReport(history)
            models = ModelReport(both ?? history, days: wanted)
            phase = .ready
        } catch let e as CoreError where e.isMethodNotFound {
            guard mine == loadCount else { return }
            report = nil; models = nil; phase = .unsupported
        } catch {
            guard mine == loadCount else { return }
            phase = .failed(error.localizedDescription)
        }
    }
}

/// The Machine screen: the newest answer from Core, polled only while the screen is visible.
@MainActor @Observable
public final class MachineModel {
    public private(set) var board: MachineBoard?
    public private(set) var phase: InsightPhase = .idle
    public var period = MachinePeriod.hour {
        didSet { if period != oldValue { changed?(); status = nil; board = nil; if poller != nil { Task { await refresh() } } } }
    }
    public var selectedId: String? { didSet { if selectedId != oldValue { rebuild() } } }
    /// The container whose details are shown. It survives every refresh while the container runs, and is dropped when it stops.
    public private(set) var selectedContainerId: String?
    /// Docker as Core last reported it; nil from an older Core and until Core has looked.
    public private(set) var docker: DockerStatus?
    public var pollInterval: Duration = .seconds(10)
    var changed: (@MainActor () -> Void)?
    private let client: CoreClient
    private var status: MachineStatus?
    private var info: [String: MachineSessionInfo] = [:]
    private(set) var poller: Task<Void, Never>?
    private var requestCount = 0

    public init(client: CoreClient) { self.client = client }

    /// The names and states of the agents Core lists, so the rows read as people know the agents.
    public func updateSessions(_ next: [String: MachineSessionInfo]) {
        guard next != info else { return }
        info = next
        rebuild()
    }

    /// Chooses a container; its agent becomes the chosen agent, so its processes and folder show beside it.
    public func selectContainer(_ id: String) {
        guard let container = docker?.containers.first(where: { $0.id == id }) else { return }
        selectedContainerId = id
        if let agent = container.agentId(knownAgents: Set(info.keys)) { selectedId = agent }
    }
    /// Chooses an agent and closes the details of a container.
    public func selectAgent(_ id: String?) { selectedContainerId = nil; selectedId = id }
    public func closeContainer() { selectedContainerId = nil }

    public func refresh() async {
        requestCount += 1
        let mine = requestCount
        if board == nil { phase = .loading }
        do {
            let answer = try await client.machineStatus(period: period)
            guard mine == requestCount else { return }
            status = answer
            docker = answer.docker
            if let id = selectedContainerId, docker?.containers.contains(where: { $0.id == id }) != true { selectedContainerId = nil }
            phase = .ready
            rebuild()
        } catch let e as CoreError where e.isMethodNotFound {
            guard mine == requestCount else { return }
            if board == nil { phase = .unsupported }
        } catch {
            guard mine == requestCount else { return }
            if board == nil { phase = .failed(error.localizedDescription) }
        }
    }

    /// Polls every `pollInterval` while `visible`. Called when the screen or the window appears or goes away.
    public func setVisible(_ visible: Bool) {
        if visible {
            guard poller == nil else { return }
            poller = Task { [weak self] in
                while !Task.isCancelled {
                    guard let self else { return }
                    await self.refresh()
                    let wait = self.pollInterval
                    try? await Task.sleep(for: wait)
                }
            }
        } else {
            poller?.cancel(); poller = nil
        }
    }

    private func rebuild() {
        guard let status else { return }
        board = MachineBoard(status: status, sessions: info, selected: selectedId)
    }
}

/// What a click on another file, or on another screen, was going to do while edits are unsaved.
public enum LeaveChoice: Sendable { case save, discard, cancel }

/// The global files of Claude Code and Codex, edited in place. Unsaved edits are never dropped without a question.
@MainActor @Observable
public final class ToolFilesModel {
    public private(set) var phase: InsightPhase = .idle
    public private(set) var files: [ToolFile] = []
    public private(set) var selectedId: String?
    /// The file as it was last read or saved.
    public private(set) var current: ToolFileContent?
    /// What the editor holds.
    public var text = ""
    /// Core refused the save because the file changed on disk after it was read.
    public private(set) var conflict = false
    /// Core's own words when it refused a save.
    public private(set) var saveError: String?
    public private(set) var isSaving = false
    public private(set) var isOpening = false
    public private(set) var confirmingLeave = false
    private var pendingLeave: (@MainActor () async -> Void)?

    private let client: CoreClient
    /// Runs the operation with an admin token (Touch ID unlock). Set by the store.
    var runAdmin: (@MainActor (String, @escaping (String) async throws -> ToolFileContent) async throws -> ToolFileContent)?

    public init(client: CoreClient) { self.client = client }

    public var isDirty: Bool { current.map { text != $0.content } ?? false }
    /// False while another file is being read: what is typed then would be replaced by the file that arrives.
    public var canEdit: Bool { !isOpening && (current.map { $0.file.problem == nil } ?? false) }

    public func load() async {
        if files.isEmpty { phase = .loading }
        do {
            files = try await client.listToolFiles()
            phase = .ready
            if selectedId == nil || !files.contains(where: { $0.id == selectedId }), !isDirty, let first = files.first { await open(first.id) }
        } catch let e as CoreError where e.isMethodNotFound {
            phase = .unsupported
        } catch {
            phase = .failed(error.localizedDescription)
        }
    }

    /// Opens another file, after asking when there are unsaved edits.
    public func select(_ id: String) async {
        guard id != selectedId else { return }
        if isDirty { ask { [weak self] in await self?.open(id) }; return }
        await open(id)
    }

    private func open(_ id: String) async {
        selectedId = id
        isOpening = true
        conflict = false; saveError = nil
        defer { isOpening = false }
        // A file Core lists with a problem cannot be read; its problem is what there is to show.
        if let listed = files.first(where: { $0.id == id }), listed.problem != nil {
            current = ToolFileContent(file: listed, content: "", revision: nil); text = ""
            return
        }
        do {
            let c = try await client.readToolFile(id)
            guard selectedId == id else { return }
            current = c; text = c.content
        } catch {
            guard selectedId == id else { return }
            current = nil; text = ""
            saveError = error.localizedDescription
        }
    }

    public func revert() { text = current?.content ?? ""; saveError = nil; conflict = false }

    @discardableResult
    public func save() async -> Bool {
        guard let c = current, canEdit, !isSaving, let runAdmin else { return false }
        isSaving = true; saveError = nil
        defer { isSaving = false }
        let id = c.file.id, content = text, revision = c.revision, client = self.client
        do {
            let saved = try await runAdmin("Save \(c.file.name)") { token in
                try await client.saveToolFile(id, content: content, revision: revision, adminToken: token)
            }
            if selectedId == id {
                current = saved
                if text == content { text = saved.content }
            }
            if let i = files.firstIndex(where: { $0.id == id }) { files[i] = saved.file }
            conflict = false
            return true
        } catch CoreError.cancelledByUser {
            return false
        } catch let e as CoreError where e.isConflict {
            conflict = true
            return false
        } catch let CoreError.rpc(_, message) {
            saveError = message
            return false
        } catch {
            saveError = error.localizedDescription
            return false
        }
    }

    /// Takes the file as it is on disk now, dropping the edits.
    public func reloadAfterConflict() async {
        guard let id = selectedId else { return }
        conflict = false
        await open(id)
        if let c = current, let i = files.firstIndex(where: { $0.id == id }) { files[i] = c.file }
    }

    /// Dismisses the conflict notice and keeps the text. Saving again still refuses until the file is reloaded.
    public func keepEditing() { conflict = false }

    // MARK: Leaving with unsaved edits

    /// Runs `proceed` now when nothing is unsaved (returns true); otherwise asks, and runs it after the owner's answer.
    @discardableResult
    public func askBeforeLeaving(_ proceed: @escaping @MainActor () -> Void) -> Bool {
        if !isDirty { proceed(); return true }
        ask { proceed() }
        return false
    }

    private func ask(_ then: @escaping @MainActor () async -> Void) { pendingLeave = then; confirmingLeave = true }

    public func resolveLeave(_ choice: LeaveChoice) async {
        guard let then = pendingLeave else { confirmingLeave = false; return }
        switch choice {
        case .cancel:
            pendingLeave = nil; confirmingLeave = false
        case .discard:
            pendingLeave = nil; confirmingLeave = false
            revert()
            await then()
        case .save:
            if await save() { pendingLeave = nil; confirmingLeave = false; await then() }
            else { pendingLeave = nil; confirmingLeave = false }
        }
    }
}

extension ToolFile {
    /// The name as the owner knows it: an agent or command without its ".md".
    public var title: String {
        (kind == .agent || kind == .command) && name.hasSuffix(".md") ? String(name.dropLast(3)) : name
    }
    /// One line on what the file does.
    public var summary: String {
        let tool = agent.displayName
        switch kind {
        case .instructions: return "Read at the start of every \(tool) session"
        case .agent: return "An agent \(tool) can hand work to"
        case .command: return "A command you can run in \(tool)"
        case .settings: return agent == .claude ? "Permissions, hooks and the default model" : "Model, sandbox and connected servers"
        }
    }
    /// The path with the home folder written as "~".
    public var displayPath: String {
        guard path.hasPrefix("/Users/") || path.hasPrefix("/home/") else { return path }
        let parts = path.split(separator: "/", omittingEmptySubsequences: true)
        guard parts.count >= 2 else { return path }
        return "~/" + parts.dropFirst(2).joined(separator: "/")
    }
}

/// The groups of the file list, in the order they are shown.
public enum ToolFileGroup: String, CaseIterable, Identifiable, Sendable {
    case instructions = "Instructions", agents = "Agents", commands = "Commands", settings = "Settings files"
    public var id: String { rawValue }
    public init(_ kind: ToolFileKind) {
        switch kind { case .instructions: self = .instructions; case .agent: self = .agents; case .command: self = .commands; case .settings: self = .settings }
    }
}
