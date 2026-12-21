import Foundation
import Observation

public protocol AdminAuthenticating: Sendable {
    /// Local re-authentication (Touch ID). Throws `CoreError.cancelledByUser` when declined.
    func authenticate(reason: String) async throws
}

public protocol Notifying: Sendable {
    func post(kind: NoticeKind, title: String, body: String, sessionId: String?)
}

public enum AgentGroup: String, CaseIterable, Sendable, Identifiable {
    case waitingOnMe, running, review, done, failed
    public var id: String { rawValue }
    public var title: String {
        switch self {
        case .waitingOnMe: return "Waiting on me"
        case .running: return "Running"
        case .review: return "Review"
        case .done: return "Done"
        case .failed: return "Failed"
        }
    }
    public init(_ state: SessionState) {
        switch state {
        case .waitingOnMe: self = .waitingOnMe
        case .preparing, .planning, .running: self = .running
        case .review: self = .review
        case .done: self = .done
        case .failed: self = .failed
        }
    }
}

public enum Route: Hashable, Sendable {
    case inbox
    case agent(String)
    case hosts
    case settings
}

public enum AgentTab: String, CaseIterable, Identifiable, Sendable {
    case terminal, brief, plan, diff, approvals, rules, info
    public var id: String { rawValue }
    public var title: String { rawValue.capitalized }
}

public struct Toast: Identifiable, Equatable, Sendable {
    public let id = UUID()
    public var message: String
    public var isError: Bool
}

/// Everything the UI shows, kept in sync with Core: initial load after every (re)connect,
/// then pushed events.
@MainActor @Observable
public final class AppStore {
    public private(set) var connection: ConnectionState = .connecting
    public private(set) var hasLoaded = false
    public private(set) var sessions: [Session] = []
    public private(set) var approvals: [Approval] = []
    public private(set) var inbox: [SourceItem] = []
    public private(set) var hosts: [AgentHost] = []
    public private(set) var policies: [PolicyProfile] = []
    public private(set) var credentials: [CredentialBinding] = []
    public private(set) var repos: [RepoConfig] = []
    public private(set) var settings = CoreSettings()
    public private(set) var usageToday = UsageSummary()
    public private(set) var connectors: [ConnectorStatus] = []
    /// nil until asked; false when Core answers method-not-found (an older Core).
    public private(set) var connectorsSupported: Bool?
    public var toast: Toast?

    public var route: Route = .inbox
    public var tab: AgentTab = .terminal
    public var searchText = ""
    public var showNewAgent = false
    public var includeDismissed = false

    public let client: CoreClient
    private let authenticator: any AdminAuthenticating
    private let notifier: any Notifying
    private var grant: AdminGrant?
    private var tasks: [Task<Void, Never>] = []
    private var toastTask: Task<Void, Never>?

    public init(client: CoreClient, authenticator: any AdminAuthenticating, notifier: any Notifying) {
        self.client = client
        self.authenticator = authenticator
        self.notifier = notifier
    }

    public var socketPath: String { client.socketPath }

    public func start() {
        guard tasks.isEmpty else { return }
        let client = self.client
        tasks.append(Task { [weak self] in
            for await state in client.states {
                guard let self else { return }
                self.connection = state
                if state == .connected { await self.reloadAll() }
            }
        })
        tasks.append(Task { [weak self] in
            for await event in client.events { self?.apply(event) }
        })
        tasks.append(Task { [weak self] in
            while !Task.isCancelled {
                try? await Task.sleep(for: .seconds(60))
                await self?.refreshUsage()
            }
        })
        Task { await client.start() }
    }

    public func stop() {
        tasks.forEach { $0.cancel() }
        tasks = []
        Task { [client] in await client.stop() }
    }

    public func retryConnection() {
        Task { await client.reconnectNow() }
    }

    // MARK: Derived

    public var unseenCount: Int { inbox.filter { !$0.seen && !$0.dismissed }.count }
    public var waitingCount: Int { sessions.filter { $0.state == .waitingOnMe }.count }
    public var pendingApprovals: [Approval] { approvals.filter(\.isPending) }

    public func session(_ id: String) -> Session? { sessions.first { $0.id == id } }
    public func pendingApprovals(for sessionId: String) -> [Approval] { pendingApprovals.filter { $0.sessionId == sessionId } }
    public func sourceItem(_ id: String?) -> SourceItem? { id.flatMap { id in inbox.first { $0.id == id } } }
    public func policy(named name: String) -> PolicyProfile? { policies.first { $0.name == name } }

    public func agents(in group: AgentGroup) -> [Session] {
        sessions.filter { AgentGroup($0.state) == group && matchesSearch($0) }
    }

    public func matchesSearch(_ s: Session) -> Bool {
        let q = searchText.trimmingCharacters(in: .whitespaces).lowercased()
        if q.isEmpty { return true }
        let item = sourceItem(s.sourceItemId)
        return [s.name, s.branch ?? "", item?.externalId ?? "", s.id].contains { $0.lowercased().contains(q) }
    }

    public func matchesSearch(_ i: SourceItem) -> Bool {
        let q = searchText.trimmingCharacters(in: .whitespaces).lowercased()
        return q.isEmpty || [i.title, i.externalId, i.body].contains { $0.lowercased().contains(q) }
    }

    /// Short label for an agent: the ticket key when sourced, else the id.
    public func key(for s: Session) -> String { sourceItem(s.sourceItemId)?.externalId ?? s.id.uppercased() }

    // MARK: Loading and events

    public func reloadAll() async {
        async let s = try? client.listSessions()
        async let a = try? client.listApprovals()
        async let i = try? client.listInbox(includeDismissed: includeDismissed)
        async let h = try? client.listHosts()
        async let p = try? client.listPolicies()
        async let c = try? client.listCredentials()
        async let r = try? client.listRepos()
        async let st = try? client.getSettings()
        let (sv, av, iv, hv, pv, cv, rv, stv) = await (s, a, i, h, p, c, r, st)
        if let sv { sessions = sv }
        if let av { approvals = av }
        if let iv { inbox = iv }
        if let hv { hosts = hv }
        if let pv { policies = pv }
        if let cv { credentials = cv }
        if let rv { repos = rv }
        if let stv { settings = stv }
        await reloadConnectors()
        hasLoaded = true
        await refreshUsage()
    }

    public func reloadConnectors() async {
        do {
            connectors = try await client.listConnectors()
            connectorsSupported = true
        } catch let e as CoreError where e.isMethodNotFound {
            connectors = []
            connectorsSupported = false
        } catch {}
    }

    public func refreshUsage() async {
        if let u = try? await client.usageSummary() { usageToday = u }
    }

    public func reloadInbox() async {
        if let iv = try? await client.listInbox(includeDismissed: includeDismissed) { inbox = iv }
    }

    func apply(_ event: Event) {
        switch event {
        case .sessionChanged(let s): upsert(s)
        case .sessionRemoved(let id):
            sessions.removeAll { $0.id == id }
            if route == .agent(id) { route = .inbox }
        case .approvalRequested(let a), .approvalDecided(let a): upsert(a)
        case .inboxChanged: Task { await reloadInbox() }
        case .hostChanged(let h):
            if let i = hosts.firstIndex(where: { $0.name == h.name }) { hosts[i] = h } else { hosts.append(h) }
        case .notice(let kind, let title, let body, let sessionId):
            notifier.post(kind: kind, title: title, body: body, sessionId: sessionId)
        }
    }

    private func upsert(_ s: Session) {
        if let i = sessions.firstIndex(where: { $0.id == s.id }) { sessions[i] = s } else { sessions.append(s) }
    }
    private func upsert(_ a: Approval) {
        if let i = approvals.firstIndex(where: { $0.id == a.id }) { approvals[i] = a } else { approvals.append(a) }
    }

    // MARK: Navigation

    public func open(agent id: String, tab: AgentTab = .terminal) {
        route = .agent(id)
        self.tab = tab
    }

    // MARK: Errors and admin

    public func showToast(_ message: String, isError: Bool) {
        let t = Toast(message: message, isError: isError)
        toast = t
        toastTask?.cancel()
        toastTask = Task { [weak self] in
            try? await Task.sleep(for: .seconds(5))
            if self?.toast?.id == t.id { self?.toast = nil }
        }
    }

    /// Runs an operation; failures become a toast (a cancelled unlock stays silent).
    @discardableResult
    public func run<T>(_ operation: () async throws -> T) async -> T? {
        do { return try await operation() }
        catch CoreError.cancelledByUser { return nil }
        catch { showToast(error.localizedDescription, isError: true); return nil }
    }

    public func withAdmin<T>(reason: String, _ operation: (String) async throws -> T) async throws -> T {
        func token() async throws -> String {
            if let g = grant, g.expiresAt.timeIntervalSinceNow > 15 { return g.adminToken }
            try await authenticator.authenticate(reason: reason)
            let g = try await client.adminUnlock()
            grant = g
            return g.adminToken
        }
        do { return try await operation(try await token()) }
        catch let e as CoreError where e.isAdminRequired {
            grant = nil
            return try await operation(try await token())
        }
    }

    // MARK: Actions

    public func decide(approvalId: String, decision: ApprovalDecision, note: String? = nil) async {
        await run {
            let updated: Approval
            if decision == .always {
                updated = try await withAdmin(reason: "Always allow this action in the policy profile") { token in
                    try await client.decide(DecideApproval(id: approvalId, decision: decision, note: note, adminToken: token))
                }
            } else {
                updated = try await client.decide(DecideApproval(id: approvalId, decision: decision, note: note))
            }
            upsert(updated)
        }
    }

    @discardableResult
    public func createAgent(_ request: CreateSession) async -> Session? {
        let created = await run { try await client.createSession(request) }
        if let created {
            upsert(created)
            open(agent: created.id)
        }
        return created
    }

    private func apply(_ s: Session?) { if let s { upsert(s) } }

    public func approvePlan(_ id: String) async { apply(await run { try await client.approvePlan(id) }) }
    public func requestPlanChanges(_ id: String, note: String) async { apply(await run { try await client.requestPlanChanges(id, note: note) }) }
    public func retry(_ id: String) async { apply(await run { try await client.retrySession(id) }) }
    public func setOverrides(_ id: String, _ overrides: CapabilityMap<RuleMode>) async { apply(await run { try await client.setOverrides(id, overrides: overrides) }) }
    public func linkSource(_ id: String, itemId: String) async { apply(await run { try await client.linkSource(id, sourceItemId: itemId) }) }
    public func graduate(_ id: String, destination: String?) async -> Bool {
        let s = await run { try await client.graduateSession(id, destination: destination) }
        apply(s); return s != nil
    }
    public func discard(_ id: String) async -> Bool {
        let done: Void? = await run { try await client.discardSession(id) }
        if done != nil { sessions.removeAll { $0.id == id }; route = .inbox }
        return done != nil
    }
    public func finish(_ id: String, steps: FinishSteps) async -> FinishResult? {
        let r = await run { try await client.finishSession(id, steps: steps) }
        if let r { upsert(r.session) }
        return r
    }

    public func markSeen(_ item: SourceItem) async {
        guard !item.seen else { return }
        if let updated = await run({ try await client.markSeen(item.id) }), let i = inbox.firstIndex(where: { $0.id == item.id }) { inbox[i] = updated }
    }
    public func dismiss(_ item: SourceItem) async {
        guard let updated = await run({ try await client.dismissItem(item.id) }) else { return }
        if includeDismissed, let i = inbox.firstIndex(where: { $0.id == item.id }) { inbox[i] = updated }
        else { inbox.removeAll { $0.id == item.id } }
    }
    /// Returns per-source errors from the refresh.
    public func refreshInbox() async -> [String] {
        let errors = await run { try await client.refreshInbox() } ?? []
        await reloadInbox()
        return errors
    }

    public func savePolicy(_ profile: PolicyProfile) async -> Bool {
        let saved = await run { try await withAdmin(reason: "Change policy profile \(profile.name)") { try await client.savePolicy(profile, adminToken: $0) } }
        guard let saved else { return false }
        if let i = policies.firstIndex(where: { $0.name == saved.name }) { policies[i] = saved } else { policies.append(saved) }
        return true
    }
    public func deletePolicy(_ name: String) async {
        let ok: Void? = await run { try await withAdmin(reason: "Delete policy profile \(name)") { try await client.deletePolicy(name, adminToken: $0) } }
        if ok != nil { policies.removeAll { $0.name == name } }
    }
    public func saveSettings(_ new: CoreSettings) async -> Bool {
        let saved = await run { try await withAdmin(reason: "Change Switchyard settings") { try await client.saveSettings(new, adminToken: $0) } }
        if let saved { settings = saved }
        return saved != nil
    }
    public func saveCredential(_ b: CredentialBinding) async -> Bool {
        let saved = await run { try await withAdmin(reason: "Change credential binding \(b.name)") { try await client.saveCredential(b, adminToken: $0) } }
        guard let saved else { return false }
        if let i = credentials.firstIndex(where: { $0.name == saved.name }) { credentials[i] = saved } else { credentials.append(saved) }
        return true
    }
    public func deleteCredential(_ name: String) async {
        let ok: Void? = await run { try await withAdmin(reason: "Delete credential binding \(name)") { try await client.deleteCredential(name, adminToken: $0) } }
        if ok != nil { credentials.removeAll { $0.name == name } }
    }
    public func addHost(name: String, sshTarget: String) async -> Bool {
        let h = await run { try await withAdmin(reason: "Add host \(name)") { try await client.addHost(name: name, sshTarget: sshTarget, adminToken: $0) } }
        guard let h else { return false }
        if !hosts.contains(where: { $0.name == h.name }) { hosts.append(h) }
        return true
    }
    public func removeHost(_ name: String) async {
        let ok: Void? = await run { try await withAdmin(reason: "Remove host \(name)") { try await client.removeHost(name, adminToken: $0) } }
        if ok != nil { hosts.removeAll { $0.name == name } }
    }
    /// Saves a connector token after Touch ID. The token is passed straight to Core and not stored.
    public func setConnectorToken(_ name: String, token: String) async -> Bool {
        let ok: Void? = await run { try await withAdmin(reason: "Set the \(name) token") { try await client.setConnectorToken(name, token: token, adminToken: $0) } }
        if ok != nil { await reloadConnectors() }
        return ok != nil
    }
    public func connector(_ name: String) -> ConnectorStatus? { connectors.first { $0.name == name } }

    public func saveRepo(_ repo: RepoConfig) async -> Bool {
        let saved = await run { try await client.saveRepo(repo) }
        guard let saved else { return false }
        if let i = repos.firstIndex(where: { $0.path == saved.path }) { repos[i] = saved } else { repos.append(saved) }
        return true
    }
}
