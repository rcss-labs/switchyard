import Foundation

public struct Markdown: Codable, Sendable, Equatable { public var markdown: String? }
public struct DiffResult: Codable, Sendable, Equatable { public var base: String; public var patch: String }
public struct FinishResult: Codable, Sendable, Equatable {
    public var session: Session
    public var warnings: [String]
    public init(session: Session, warnings: [String]) { self.session = session; self.warnings = warnings }
}
public struct AdminGrant: Codable, Sendable, Equatable {
    public var adminToken: String
    public var expiresAt: Date
    enum CodingKeys: String, CodingKey { case adminToken = "admin_token", expiresAt = "expires_at" }
}
public enum StopReason: String, Codable, Sendable { case appQuit = "app_quit", update }
public struct StopAllResult: Codable, Sendable, Equatable {
    public var stopped: Int
    public var remaining: Int
}
public struct InboxRefreshResult: Codable, Sendable, Equatable { public var errors: [String] }
public struct UsageSummary: Codable, Sendable, Equatable {
    public var total: TokenUsage
    public var bySession: [String: TokenUsage]
    /// Models seen in the logs that have no known price. Their cost counts as zero, so the UI says "unknown".
    public var unpricedModels: [String]
    enum CodingKeys: String, CodingKey { case total, bySession = "by_session", unpricedModels = "unpriced_models" }
    public init(total: TokenUsage = .init(), bySession: [String: TokenUsage] = [:], unpricedModels: [String] = []) {
        self.total = total; self.bySession = bySession; self.unpricedModels = unpricedModels
    }
    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: CodingKeys.self)
        total = try c.decodeIfPresent(TokenUsage.self, forKey: .total) ?? .init()
        bySession = try c.decodeIfPresent([String: TokenUsage].self, forKey: .bySession) ?? [:]
        unpricedModels = try c.decodeIfPresent([String].self, forKey: .unpricedModels) ?? []
    }
}
public struct ConnectorStatus: Codable, Sendable, Equatable, Identifiable, Hashable {
    public var name: String
    public var configured: Bool
    public var id: String { name }
    public init(name: String, configured: Bool) { self.name = name; self.configured = configured }
}

/// Decodes to nil instead of throwing, so one unreadable element does not hide a whole list.
struct Lossy<T: Decodable & Sendable>: Decodable, Sendable {
    let value: T?
    init(from decoder: Decoder) throws { value = try? T(from: decoder) }
}
struct PathResult: Codable { var path: String }
struct VersionResult: Codable { var version: String }

extension JSONValue {
    /// Encodes any Codable model into the generic JSON tree.
    public init<T: Encodable>(encoding value: T) throws {
        let data = try CoreJSON.encoder.encode(value)
        self = try CoreJSON.decoder.decode(JSONValue.self, from: data)
    }
}

/// Typed wrappers for every method in docs/api.md that the app uses.
extension CoreClient {
    private func idParams(_ id: String, _ extra: [String: JSONValue] = [:]) -> JSONValue {
        var o = extra
        o["id"] = .string(id)
        return .object(o)
    }

    func lossyList<T: Decodable & Sendable>(_ method: String, params: JSONValue? = nil) async throws -> [T] {
        let raw: [Lossy<T>] = try await call(method, params: params)
        return raw.compactMap(\.value)
    }

    public func listConnectors() async throws -> [ConnectorStatus] { try await lossyList("connectors.list") }
    /// The token is only ever sent, never logged or kept.
    public func setConnectorToken(_ name: String, token: String, adminToken: String) async throws {
        try await call("connectors.set_token", params: ["name": .string(name), "token": .string(token), "admin_token": .string(adminToken)])
    }

    // MARK: Skills and plugins

    public func listExtensions(agent: AgentKind? = nil, repoPath: String? = nil, sessionId: String? = nil) async throws -> [Extension] {
        var o: [String: JSONValue] = [:]
        if let agent { o["agent"] = .string(agent.rawValue) }
        if let repoPath { o["repo_path"] = .string(repoPath) }
        if let sessionId { o["session_id"] = .string(sessionId) }
        return try await lossyList("extensions.list", params: .object(o))
    }
    public func getExtension(_ id: String) async throws -> ExtensionDetail { try await call("extensions.get", params: idParams(id)) }
    public func setExtensionEnabled(_ id: String, enabled: Bool, adminToken: String) async throws -> Extension {
        try await call("extensions.set_enabled", params: idParams(id, ["enabled": .bool(enabled), "admin_token": .string(adminToken)]))
    }
    public func availablePlugins(agent: AgentKind? = nil, query: String? = nil) async throws -> [AvailablePlugin] {
        var o: [String: JSONValue] = [:]
        if let agent { o["agent"] = .string(agent.rawValue) }
        if let query, !query.isEmpty { o["query"] = .string(query) }
        return try await lossyList("extensions.available", params: .object(o))
    }
    public func installPlugin(agent: AgentKind, name: String, marketplace: String, adminToken: String) async throws -> Extension {
        try await call("extensions.install", params: ["agent": .string(agent.rawValue), "name": .string(name), "marketplace": .string(marketplace), "admin_token": .string(adminToken)])
    }
    public func updateExtension(_ id: String, adminToken: String) async throws -> Extension {
        try await call("extensions.update", params: idParams(id, ["admin_token": .string(adminToken)]))
    }
    public func removeExtension(_ id: String, adminToken: String) async throws {
        try await call("extensions.remove", params: idParams(id, ["admin_token": .string(adminToken)]))
    }
    public func listMarketplaces() async throws -> [Marketplace] { try await lossyList("marketplaces.list") }
    public func addMarketplace(agent: AgentKind, source: String, adminToken: String) async throws -> Marketplace {
        try await call("marketplaces.add", params: ["agent": .string(agent.rawValue), "source": .string(source), "admin_token": .string(adminToken)])
    }
    public func removeMarketplace(agent: AgentKind, name: String, adminToken: String) async throws {
        try await call("marketplaces.remove", params: ["agent": .string(agent.rawValue), "name": .string(name), "admin_token": .string(adminToken)])
    }

    public func ping() async throws -> String { (try await call("system.ping") as VersionResult).version }
    /// What this Core offers beyond the basics (`system.ping`); empty for an older Core.
    public func capabilities() async throws -> [String] {
        struct R: Codable { var capabilities: [String]? }
        return (try await call("system.ping") as R).capabilities ?? []
    }
    /// This connection can host agent terminals; Core then sends `terminal_wanted` to it.
    public func registerTerminal(clientId: String, onScreen: String?) async throws {
        var p: [String: JSONValue] = ["client_id": .string(clientId)]
        if let onScreen { p["on_screen"] = .string(onScreen) }
        try await call("terminals.register", params: .object(p))
    }
    /// Asks Core to stop every run and waits until they ended (Core answers after 10 s at the latest).
    public func stopAllRuns(reason: StopReason) async throws -> StopAllResult {
        try await call("runs.stop_all", params: ["reason": .string(reason.rawValue)])
    }
    public func continueSession(_ id: String) async throws -> Session { try await call("sessions.continue", params: idParams(id)) }
    public func adminUnlock() async throws -> AdminGrant { try await call("admin.unlock") }

    public func listSessions() async throws -> [Session] { try await lossyList("sessions.list") }
    public func getSession(_ id: String) async throws -> Session { try await call("sessions.get", params: idParams(id)) }
    public func createSession(_ request: CreateSession) async throws -> Session {
        try await call("sessions.create", params: try JSONValue(encoding: request))
    }
    public func approvePlan(_ id: String) async throws -> Session { try await call("sessions.approve_plan", params: idParams(id)) }
    public func requestPlanChanges(_ id: String, note: String) async throws -> Session {
        try await call("sessions.request_plan_changes", params: idParams(id, ["note": .string(note)]))
    }
    public func retrySession(_ id: String, trustProjectHooks: Bool = false, isolateProject: Bool = false) async throws -> Session {
        var extra: [String: JSONValue] = [:]
        if trustProjectHooks { extra["trust_project_hooks"] = .bool(true) }
        if isolateProject { extra["isolate_project"] = .bool(true) }
        return try await call("sessions.retry", params: idParams(id, extra))
    }
    /// What the sandbox of this agent does not cover. A Core without the method has nothing to say.
    public func knownGaps(agent: AgentKind, host: String? = nil) async throws -> [String] {
        var o: [String: JSONValue] = ["agent": .string(agent.rawValue)]
        if let host { o["host"] = .string(host) }
        do { return try await call("policies.known_gaps", params: .object(o)) }
        catch let e as CoreError where e.isMethodNotFound { return [] }
    }
    public func finishSession(_ id: String, steps: FinishSteps?) async throws -> FinishResult {
        var extra: [String: JSONValue] = [:]
        if let steps { extra["steps"] = try JSONValue(encoding: steps) }
        return try await call("sessions.finish", params: idParams(id, extra))
    }
    public func graduateSession(_ id: String, destination: String?) async throws -> Session {
        var extra: [String: JSONValue] = [:]
        if let destination, !destination.isEmpty { extra["destination"] = .string(destination) }
        return try await call("sessions.graduate", params: idParams(id, extra))
    }
    public func discardSession(_ id: String) async throws { try await call("sessions.discard", params: idParams(id)) }
    /// Takes finished sessions off the list; never deletes files or stops anything (docs/api.md, "Removing sessions").
    public func removeSessions(_ ids: [String]) async throws -> RemoveSessionsResult {
        try await call("sessions.remove", params: ["ids": .array(ids.map { .string($0) })])
    }
    public func linkSource(_ id: String, sourceItemId: String) async throws -> Session {
        try await call("sessions.link_source", params: idParams(id, ["source_item_id": .string(sourceItemId)]))
    }
    public func setOverrides(_ id: String, overrides: CapabilityMap<RuleMode>) async throws -> Session {
        try await call("sessions.set_overrides", params: idParams(id, ["overrides": try JSONValue(encoding: overrides)]))
    }
    public func brief(_ id: String) async throws -> String? { (try await call("sessions.brief", params: idParams(id)) as Markdown).markdown }
    public func plan(_ id: String) async throws -> String? { (try await call("sessions.plan", params: idParams(id)) as Markdown).markdown }
    public func diff(_ id: String) async throws -> DiffResult { try await call("sessions.diff", params: idParams(id)) }
    public func rules(_ id: String) async throws -> [RuleFile] { try await lossyList("sessions.rules", params: idParams(id)) }

    public func listApprovals(sessionId: String? = nil, pendingOnly: Bool = false) async throws -> [Approval] {
        var o: [String: JSONValue] = ["pending_only": .bool(pendingOnly)]
        if let sessionId { o["session_id"] = .string(sessionId) }
        return try await lossyList("approvals.list", params: .object(o))
    }
    public func decide(_ request: DecideApproval) async throws -> Approval {
        try await call("approvals.decide", params: try JSONValue(encoding: request))
    }

    public func listInbox(includeDismissed: Bool = false) async throws -> [SourceItem] {
        try await lossyList("inbox.list", params: ["include_dismissed": .bool(includeDismissed)])
    }
    public func refreshInbox() async throws -> [String] { (try await call("inbox.refresh") as InboxRefreshResult).errors }
    public func markSeen(_ id: String) async throws -> SourceItem { try await call("inbox.mark_seen", params: idParams(id)) }
    public func dismissItem(_ id: String) async throws -> SourceItem { try await call("inbox.dismiss", params: idParams(id)) }

    public func listPolicies() async throws -> [PolicyProfile] { try await lossyList("policies.list") }
    public func savePolicy(_ profile: PolicyProfile, adminToken: String) async throws -> PolicyProfile {
        try await call("policies.save", params: ["profile": try JSONValue(encoding: profile), "admin_token": .string(adminToken)])
    }
    public func deletePolicy(_ name: String, adminToken: String) async throws {
        try await call("policies.delete", params: ["name": .string(name), "admin_token": .string(adminToken)])
    }

    public func getSettings() async throws -> CoreSettings { try await call("settings.get") }
    public func saveSettings(_ settings: CoreSettings, adminToken: String) async throws -> CoreSettings {
        try await call("settings.save", params: ["settings": try JSONValue(encoding: settings), "admin_token": .string(adminToken)])
    }

    /// A Core without the method answers "method not found": callers hide the status line.
    public func agentPrograms() async throws -> [AgentProgram] { try await call("agents.programs") }

    // MARK: Updates. A Core without these methods answers "method not found": callers hide the update UI.

    public func updateStatus() async throws -> UpdateStatus { try await call("updates.status") }
    public func checkForUpdates() async throws -> UpdateStatus { try await call("updates.check") }
    /// `stopAgents`: the owner agreed that Core stops the agents, which it does after the download.
    public func installUpdate(version: String, stopAgents: Bool) async throws -> UpdateStatus {
        try await call("updates.install", params: stopAgents ? ["version": .string(version), "stop_agents": true] : ["version": .string(version)])
    }

    public func listCredentials() async throws -> [CredentialBinding] { try await lossyList("credentials.list") }
    public func saveCredential(_ binding: CredentialBinding, adminToken: String) async throws -> CredentialBinding {
        try await call("credentials.save", params: ["binding": try JSONValue(encoding: binding), "admin_token": .string(adminToken)])
    }
    public func deleteCredential(_ name: String, adminToken: String) async throws {
        try await call("credentials.delete", params: ["name": .string(name), "admin_token": .string(adminToken)])
    }

    /// `host` holds the chosen programs. Core asks that computer whether they can run there.
    public func saveHostPrograms(_ host: AgentHost, adminToken: String) async throws -> AgentHost {
        try await call("hosts.add", params: ["name": .string(host.name), "ssh_target": .string(host.sshTarget),
                                             "claude_path": .string(host.claudePath ?? ""), "codex_path": .string(host.codexPath ?? ""),
                                             "admin_token": .string(adminToken)])
    }
    public func listHosts() async throws -> [AgentHost] { try await lossyList("hosts.list") }
    public func addHost(name: String, sshTarget: String, adminToken: String) async throws -> AgentHost {
        try await call("hosts.add", params: ["name": .string(name), "ssh_target": .string(sshTarget), "admin_token": .string(adminToken)])
    }
    public func removeHost(_ name: String, adminToken: String) async throws {
        try await call("hosts.remove", params: ["name": .string(name), "admin_token": .string(adminToken)])
    }

    public func listRepos() async throws -> [RepoConfig] { try await lossyList("repos.list") }
    public func saveRepo(_ repo: RepoConfig) async throws -> RepoConfig {
        try await call("repos.save", params: ["repo": try JSONValue(encoding: repo)])
    }

    public func listNotes(sessionId: String) async throws -> [Note] {
        try await call("notes.list", params: ["session_id": .string(sessionId)])
    }
    public func exportNotes(sessionId: String) async throws -> String {
        (try await call("notes.export", params: ["session_id": .string(sessionId)]) as PathResult).path
    }
    public func usageSummary(day: String? = nil) async throws -> UsageSummary {
        try await call("usage.summary", params: day.map { ["day": .string($0)] })
    }

    // MARK: Usage history, machine load and the AI tools' files. A Core without them answers "method not found".

    public func usageHistory(days: Int) async throws -> UsageHistory { try await call("usage.history", params: ["days": .number(Double(days))]) }
    public func machineStatus(period: MachinePeriod) async throws -> MachineStatus {
        try await call("machine.status", params: ["period": .string(period.rawValue)])
    }
    public func listToolFiles() async throws -> [ToolFile] { try await lossyList("tool_files.list") }
    public func readToolFile(_ id: String) async throws -> ToolFileContent { try await call("tool_files.read", params: idParams(id)) }
    /// `revision` is the one that was read; Core refuses (-32005) when the file has changed since.
    public func saveToolFile(_ id: String, content: String, revision: String?, adminToken: String) async throws -> ToolFileContent {
        try await call("tool_files.save", params: idParams(id, ["content": .string(content), "revision": revision.map(JSONValue.string) ?? .null,
                                                                 "admin_token": .string(adminToken)]))
    }
    /// What the most recent extensions call could not read. A Core without the method has nothing to say.
    public func extensionWarnings() async throws -> [String] {
        do { return try await call("extensions.warnings") }
        catch let e as CoreError where e.isMethodNotFound { return [] }
    }
}
