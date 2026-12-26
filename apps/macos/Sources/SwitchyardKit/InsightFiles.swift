import Foundation
import Observation

// docs/api.md, "Files": which files an agent read and changed.

extension SeenFile {
    public var isOutside: Bool { path.hasPrefix("/") || path.hasPrefix("~") }

    public var detail: String {
        var parts: [String] = []
        if times > 0 { parts.append(times == 1 ? "once" : "\(times) times") }
        if partial { parts.append("in part") }
        if !workers.isEmpty { parts.append("by " + workers.map(CopyText.visible).joined(separator: ", ")) }
        if byCommand { parts.append("changed by a command") }
        return parts.joined(separator: " · ")
    }
}

extension SeenFiles {
    public var neverIsKnown: Bool { neverKnown != false }

    /// Why there is no list of reads: not the same as "nothing was read".
    public var noReadList: String? {
        guard !readsKnown else { return nil }
        return tool == .codex ? "Codex reads through shell commands; Switchyard cannot see which files." : "Switchyard cannot see which files this agent reads."
    }
}

@MainActor @Observable public final class SeenFilesModel {
    @ObservationIgnored weak var store: AppStore?
    public internal(set) var supported = false
    private struct Choice: Equatable { var against = FilesAgainst.near; var query = "" }
    private var choices: [String: Choice] = [:]
    private var lists: [String: SeenFiles] = [:]
    public private(set) var errors: [String: String] = [:]
    @ObservationIgnored private var reading: Set<String> = []
    @ObservationIgnored private var again: Set<String> = []
    @ObservationIgnored private var telling: Set<String> = []

    /// Core says each note once: it stays while the panel is open.
    private var said: [String: [String]] = [:]
    public func notes(_ id: String) -> [String] { said[id] ?? [] }
    public func shown(_ id: String) -> SeenFiles? { lists[id] }
    public func against(_ id: String) -> FilesAgainst { choices[id]?.against ?? .near }
    public func query(_ id: String) -> String { choices[id]?.query ?? "" }

    public func setAgainst(_ against: FilesAgainst, for id: String) {
        guard against != self.against(id) else { return }
        choices[id, default: Choice()].against = against
        Task { await load(id) }
    }

    public func setQuery(_ query: String, for id: String) {
        guard query != self.query(id) else { return }
        choices[id, default: Choice()].query = query
        Task { await load(id) }
    }

    /// The panel was left: no list stays filtered by words that are not on screen.
    func leave() {
        for (id, choice) in choices where !choice.query.isEmpty { choices[id]?.query = ""; lists[id] = nil }
        if !errors.isEmpty { errors = [:] }
        if !said.isEmpty { said = [:] }
    }

    /// One read at a time for an agent; what was asked for meanwhile is one more read after it.
    public func load(_ id: String) async {
        guard supported, let store else { return }
        guard reading.insert(id).inserted else { again.insert(id); return }
        defer { reading.remove(id) }
        repeat {
            again.remove(id)
            let choice = choices[id] ?? Choice()
            do {
                let seen = try await store.client.seenFiles(id, against: choice.against, query: choice.query)
                // Also from an answer that is read again: it will not be said a second time.
                for note in seen.notes ?? [] where said[id]?.contains(note) != true { said[id, default: []].append(note) }
                if choice == choices[id] ?? Choice() { lists[id] = seen; errors[id] = nil }
                else { again.insert(id) }
            } catch {
                errors[id] = error.localizedDescription
            }
        } while again.contains(id)
    }

    /// Puts the sentence into the agent's input; the owner sends it or not.
    public func tell(_ id: String, toRead path: String) async {
        guard let store, telling.insert(id).inserted else { return }
        defer { telling.remove(id) }
        // A newline in a path would send what stands before it.
        if let why = await store.paste("Read \(CopyText.visible(path)) before you go on.", into: id) {
            store.showToast(why == AppStore.lineInTheWay ? why : "Nothing was typed. \(why)", isError: true)
        }
    }
}

extension AppStore {
    /// A paste without Return into an agent's terminal. nil when it was typed, else why not.
    static let lineInTheWay = "There is a line in its terminal. Nothing was sent."

    func paste(_ text: String, into id: String) async -> String? {
        await paste([.paste(text)], into: id)
    }

    func paste(_ steps: [TerminalStep], into id: String) async -> String? {
        guard let terminal = questions.terminal?(id), terminal.canType else { return "This agent's terminal is not open here." }
        // The owner's half-typed words would be sent with it, or run into it.
        guard terminal.lineClear else { return Self.lineInTheWay }
        // Nothing is pasted into a dialog.
        if session(id)?.question?.kind.isDialog == true { return "Answer the agent's question first." }
        return await type(steps.filter { if case .paste = $0 { true } else { false } }, into: terminal, session: id)
    }
}

extension AppStore {
    /// Which panels the strip offers for this agent.
    public func offers(_ panel: AgentPanel, _ session: Session) -> Bool {
        switch panel {
        case .pull: hasPull(session)
        case .files: seen.supported
        case .environment: toolbox.supported || accounts.supported
        case .servers: servers.supported
        case .bundles: bundles.supported && !bundles.list(session.id).isEmpty
        default: true
        }
    }
}
