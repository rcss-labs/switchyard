import Foundation
import Observation

// Follow the pull request (docs/superpowers/specs/2026-12-23-follow-and-search-design.md, 17).

public enum CheckLogState: Equatable, Sendable {
    case loading
    case loaded(CheckLog)
    case failed(String)
}

@MainActor @Observable
public final class PullsModel {
    /// Core has `pulls`.
    public var supported = false
    public private(set) var views: [String: PullView] = [:]
    /// By `logKey`.
    public private(set) var logs: [String: CheckLogState] = [:]
    public var openChecks: Set<String> = []
    /// Checks and comments marked for "Send to agent", by agent.
    public var selected: [String: Set<String>] = [:]
    /// A request of this agent's panel is on its way.
    public private(set) var busy: Set<String> = []
    /// What did not work, by agent.
    public var notes: [String: String] = [:]
    /// Core counts a `pulls.get` as an open panel for 70 s.
    @ObservationIgnored public var interval = Duration.seconds(30)

    public init() {}

    /// An answer that was read before what is shown does not replace it.
    func take(_ view: PullView) {
        if let new = view.pull, let old = views[view.sessionId]?.pull, new.url == old.url, new.fetchedAt < old.fetchedAt { return }
        views[view.sessionId] = view
    }

    /// Another pull request, or none, whatever was shown.
    func replace(_ view: PullView) { views[view.sessionId] = view }
    func begin(_ id: String) -> Bool { busy.insert(id).inserted }
    func end(_ id: String) { busy.remove(id) }
    func setLog(_ state: CheckLogState, _ key: String) { logs[key] = state }

    /// A log belongs to the commit it was read for.
    public func logKey(_ id: String, _ check: String) -> String { "\(id)/\(views[id]?.pull?.headSha ?? "")/\(check)" }
}

extension AppStore {
    static let lostAnswer = "No answer arrived. Look at the pull request before trying again."

    /// Whether the strip of this agent has "Pull request".
    public func hasPull(_ session: Session) -> Bool {
        pulls.supported && (session.prUrl != nil || pulls.views[session.id]?.pull != nil)
    }

    public func loadPull(_ id: String, refresh: Bool = false) async {
        guard pulls.supported else { return }
        do { pulls.take(try await client.pull(id, refresh: refresh)) }
        catch CoreError.rpc(_, let message) { pulls.notes[id] = message }
        catch {}
    }

    /// While its panel is shown: at once, then every `interval`, until the task is cancelled.
    public func watchPull(_ id: String, visible: @MainActor () -> Bool = { true }) async {
        while !Task.isCancelled {
            if visible() { await loadPull(id) }
            do { try await Task.sleep(for: pulls.interval) } catch { return }
        }
    }

    /// One request of a panel at a time; what did not work is said in the panel.
    private func request(_ id: String, _ work: () async throws -> Void) async {
        guard pulls.begin(id) else { return }
        defer { pulls.end(id) }
        pulls.notes[id] = nil
        do { try await work() }
        catch CoreError.timeout { pulls.notes[id] = Self.lostAnswer }
        catch CoreError.rpc(_, let message) { pulls.notes[id] = message }
        catch { pulls.notes[id] = error.localizedDescription }
    }

    public func setPullURL(_ id: String, _ url: String?) async -> Bool {
        var done = false
        await request(id) {
            do {
                pulls.replace(try await client.setPullURL(id, url.map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }))
                done = true
            } catch CoreError.rpc(-32602, _) {
                pulls.notes[id] = "That is not the address of a GitHub pull request."
            }
        }
        if done, url == nil, panel == .pull, onScreenAgent == id { closePanel() }
        return done
    }

    public func toggleLog(_ id: String, check: String) async {
        let key = pulls.logKey(id, check)
        if pulls.openChecks.remove(key) != nil { return }
        pulls.openChecks.insert(key)
        if case .loaded = pulls.logs[key] { return }
        pulls.setLog(.loading, key)
        do { pulls.setLog(.loaded(try await client.checkLog(id, check: check)), key) }
        catch CoreError.rpc(_, let message) { pulls.setLog(.failed(message), key) }
        catch { pulls.setLog(.failed(error.localizedDescription), key) }
    }

    /// Writes what failed to the agent, by the path of the dropdown's answers: into its terminal, shown or not.
    /// Core continues an agent that had ended.
    public func sendPull(_ id: String, checks: [String] = [], threads: [String] = [], all: Bool = false) async {
        guard let session = session(id) else { return }
        let ended = [.done, .failed, .review].contains(session.state) || session.waitingReason == .interrupted
        let terminal = questions.terminal?(id)
        if !ended, let ask = ask(for: id), ask.kind != .finished {
            pulls.notes[id] = "The agent asks something. Answer that first."
            return
        }
        // Before the call: Core's message must have somewhere to go.
        if !ended, terminal?.canType != true {
            pulls.notes[id] = "This agent's terminal is not open here. Open the agent, then send."
            return
        }
        await request(id) {
            let send = try await client.sendPull(id, checks: checks, threads: threads, all: all)
            if send.continued == true { showToast("\(title(for: session)) was continued with the message.", isError: false) }
            else if let problem = await type(send.steps, into: terminal, session: id) { pulls.notes[id] = problem; return }
            else { showToast("Sent to \(title(for: session)).", isError: false) }
            pulls.selected[id] = nil
        }
    }

    public func readyPull(_ id: String) async {
        await request(id) { pulls.take(try await client.readyPull(id)) }
    }

    /// `headSha`: of what the owner confirmed.
    public func mergePull(_ id: String, method: MergeMethod, headSha: String) async {
        await request(id) { pulls.take(try await client.mergePull(id, method: method, headSha: headSha)) }
    }
}
