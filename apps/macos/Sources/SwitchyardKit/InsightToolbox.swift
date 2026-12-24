import Foundation
import Observation

// docs/api.md, "Environment": the tools an agent finds, next to those of the owner's terminal.

extension ToolRow {
    public var verdict: String? {
        guard differs else { return nil }
        switch (agent, terminal) {
        case (nil, _): return "the agent does not find it"
        case (_, nil): return "only the agent finds it"
        case (let a?, let t?):
            if let mine = a.version, let theirs = t.version, mine != theirs { return "other version" }
            return a.path != t.path ? "other path" : "differs"
        }
    }
}

extension FoundTool {
    public var versionWords: String { CopyText.visible(version ?? problem ?? "version not known") }
}

extension ToolboxPath {
    public var onlyAgent: [String] { agent.filter { !terminal.contains($0) } }
    public var onlyTerminal: [String] { terminal.filter { !agent.contains($0) } }
}

extension Toolbox {
    public var shownTools: [ToolRow] { tools.filter(\.differs) + tools.filter { !$0.differs } }
    public var pathDiffers: Bool { !agent.isEmpty && !path.terminal.isEmpty && path.agent != path.terminal }
    private var agent: [String] { path.agent }
}

extension VariableRow {
    public var words: String {
        [source.map(CopyText.visible), differs ? "differs from your terminal" : nil, onlyAgent ? "only the agent has it" : nil].compactMap(\.self).joined(separator: " · ")
    }
}

@MainActor @Observable public final class ToolboxModel {
    @ObservationIgnored weak var store: AppStore?
    public internal(set) var supported = false
    private var boxes: [String: Toolbox] = [:]
    public private(set) var errors: [String: String] = [:]
    public private(set) var notes: [String: String] = [:]
    private var reading: Set<String> = []
    private var refreshingPath: Set<String> = []
    /// What was asked for while a read ran; true: with "Look again".
    @ObservationIgnored private var again: [String: Bool] = [:]

    public func of(_ id: String) -> Toolbox? { boxes[id] }
    public func isReading(_ id: String) -> Bool { reading.contains(id) || boxes[id]?.state == .reading }
    public func isRefreshingPath(_ id: String) -> Bool { refreshingPath.contains(id) }

    /// `toolbox_changed`: only for an agent that was looked at.
    func changed(_ id: String) { if boxes[id] != nil || reading.contains(id) { Task { await load(id) } } }

    public func load(_ id: String, refresh: Bool = false) async {
        guard supported, let store else { return }
        guard reading.insert(id).inserted else { again[id] = refresh || again[id] == true; return }
        defer { reading.remove(id) }
        var next: Bool? = refresh
        while let look = next {
            do {
                boxes[id] = try await store.client.toolbox(id, refresh: look)
                errors[id] = nil
            } catch {
                errors[id] = error.localizedDescription
            }
            next = again.removeValue(forKey: id)
        }
    }

    func forgetProblems() { if !errors.isEmpty { errors = [:] }; if !notes.isEmpty { notes = [:] } }

    public func useTerminalPath(_ id: String, host: String?) async {
        guard supported, let store, refreshingPath.insert(id).inserted else { return }
        defer { refreshingPath.remove(id) }
        notes[id] = nil
        do {
            try await store.client.refreshPath(host: host)
            notes[id] = "Kept for agents started from now on. This one keeps what it has."
            await load(id, refresh: true)
        } catch {
            notes[id] = error.localizedDescription
        }
    }
}
