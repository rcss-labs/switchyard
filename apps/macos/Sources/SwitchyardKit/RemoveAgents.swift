import Foundation

/// A question waiting for the owner: remove these finished agents from the list?
public struct PendingRemoval: Equatable, Sendable {
    public var ids: [String]
    public var prompt: RemovalPrompt
    /// Each request has its own; answers to an older request are ignored.
    public var token = UUID()
}

/// The words of the one confirmation. Names are plain text, never markdown.
public struct RemovalPrompt: Equatable, Sendable {
    public var title: String
    public var message: String
    public var button: String
}

extension AppStore {
    /// Done or failed, and a Core that can do it.
    public func canRemove(_ session: Session) -> Bool {
        removeSupported != false && (session.state == .done || session.state == .failed)
    }

    /// The agents of the Done group as the sidebar shows them now (the search narrows it).
    public var finishedAgentIDs: [String] { agents(in: .done).map(\.id) }

    /// Older Cores answer -32601; an empty list is refused by a current one with -32602, so asking
    /// with none changes nothing and tells which Core this is.
    func probeRemoveSupport() async {
        do { _ = try await client.removeSessions([]); removeSupported = true }
        catch let e as CoreError where e.isMethodNotFound { removeSupported = false }
        catch { if removeSupported == nil { removeSupported = true } }
    }

    public func removalPrompt(for sessions: [Session], folderExists: (String) -> Bool = AppStore.folderExistsHere) -> RemovalPrompt {
        let folders: [(path: String, host: String)] = sessions.compactMap { s in
            guard !s.path.isEmpty else { return nil }
            return s.host == localHostName ? (folderExists(s.path) ? (s.path, s.host) : nil) : (s.path, s.host)
        }
        if sessions.count == 1, let one = sessions.first {
            var message = "Its files are not deleted."
            if let folder = folders.first {
                message += folder.host == localHostName ? " The folder stays at \(folder.path)." : " The folder stays on \(folder.host) at \(folder.path)."
            }
            return RemovalPrompt(title: "Remove \"\(title(for: one))\" from the list?", message: message, button: "Remove from list")
        }
        var message = "Their files are not deleted."
        if folders.count == 1, let folder = folders.first { message += " The folder stays at \(folder.path)." }
        else if folders.count > 1 { message += " The \(folders.count) folders stay where they are." }
        return RemovalPrompt(title: "Remove \(sessions.count) finished agents from the list?", message: message, button: "Remove \(sessions.count) from list")
    }

    public nonisolated static func folderExistsHere(_ path: String) -> Bool {
        FileManager.default.fileExists(atPath: (path as NSString).expandingTildeInPath)
    }

    /// Asks first: nothing is removed until `confirmRemoval`.
    public func requestRemoval(of ids: [String], folderExists: (String) -> Bool = AppStore.folderExistsHere) {
        let chosen = ids.compactMap { session($0) }.filter(canRemove)
        guard !chosen.isEmpty else { return }
        pendingRemoval = PendingRemoval(ids: chosen.map(\.id), prompt: removalPrompt(for: chosen, folderExists: folderExists))
    }

    public func cancelRemoval() { pendingRemoval = nil }

    /// The question for the request that is open now. Its button removes only while that same request is still open:
    /// closing it from code, or replacing it, makes the answer do nothing.
    public func removalConfirmation() -> ConfirmationQuestion? { removalQuestion }

    func makeRemovalQuestion() -> ConfirmationQuestion? {
        guard let pending = pendingRemoval else { return nil }
        let token = pending.token
        return ConfirmationQuestion(title: pending.prompt.title, message: pending.prompt.message, buttons: [
            ConfirmationButton(title: pending.prompt.button) { [weak self] in
                guard let self, self.pendingRemoval?.token == token else { return }
                self.cancelRemoval()
                Task { await self.removeFromList(pending.ids) }
            },
            ConfirmationButton(title: "Cancel", role: .cancel) { [weak self] in
                if self?.pendingRemoval?.token == token { self?.cancelRemoval() }
            },
        ])
    }

    public func confirmRemoval() async {
        guard let pending = pendingRemoval else { return }
        pendingRemoval = nil
        _ = await removeFromList(pending.ids)
    }

    /// Sessions in the order the sidebar lists them, ignoring the search.
    private var sidebarOrder: [String] {
        AgentGroup.allCases.flatMap { group in sessions.filter { AgentGroup($0.state) == group }.map(\.id) }
    }

    /// Takes the agents out of the list. If the selected one is among them, the next one below is
    /// selected, else the one above, else the inbox. Core's event and its answer both come here, in either order.
    func dropFromList(_ removed: Set<String>) {
        let order = sidebarOrder
        if case .agent(let selected) = route, removed.contains(selected) {
            let index = order.firstIndex(of: selected) ?? 0
            let below = order[min(index + 1, order.count)...].first { !removed.contains($0) }
            let above = order[..<index].last { !removed.contains($0) }
            route = (below ?? above).map { .agent($0) } ?? .inbox
        }
        sessions.removeAll { removed.contains($0.id) }
    }

    /// Takes finished agents off the list. Core keeps any it cannot remove and says why; those are
    /// shown as one message. The selected agent, if removed, is replaced by the next one below, else
    /// the one above, else the inbox.
    @discardableResult
    public func removeFromList(_ ids: [String]) async -> RemoveSessionsResult? {
        guard removeSupported != false, !ids.isEmpty else { return nil }
        let hadItems = ids.contains { id in session(id)?.sourceItemId != nil }
        let result: RemoveSessionsResult
        do { result = try await client.removeSessions(ids) }
        catch let e as CoreError where e.isMethodNotFound { removeSupported = false; return nil }
        catch CoreError.cancelledByUser { return nil }
        catch { showToast(error.localizedDescription, isError: true); return nil }

        let removed = Set(result.removed)
        let names = Dictionary(sessions.map { ($0.id, title(for: $0)) }, uniquingKeysWith: { a, _ in a })
        dropFromList(removed)
        if hadItems { await reloadInbox() }
        if !result.kept.isEmpty {
            let lines = result.kept.map { "\"\(names[$0.id] ?? $0.id)\": \($0.reason)" }
            let head = removed.isEmpty ? "Not removed. " : "\(removed.count) removed; the rest stay. "
            showToast(head + lines.joined(separator: " "), isError: true)
        }
        return result
    }
}
