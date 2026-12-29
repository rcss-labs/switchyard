import Foundation

public struct Markdown: Codable, Sendable, Equatable { public var markdown: String? }
public struct DiffResult: Codable, Sendable, Equatable { public var base: String; public var patch: String }
public struct FinishResult: Codable, Sendable, Equatable {
    public var session: Session
    public var warnings: [String]
    public init(session: Session, warnings: [String]) { self.session = session; self.warnings = warnings }
}
public enum StopReason: String, Codable, Sendable { case appQuit = "app_quit", update }
public struct StopAllResult: Codable, Sendable, Equatable {
    public var stopped: Int
    public var remaining: Int
}
public struct InboxRefreshResult: Codable, Sendable, Equatable { public var errors: [String] }
public struct InboxDismissResult: Codable, Sendable, Equatable { public var dismissed: Int }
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
/// Decodes to nil instead of throwing, so one unreadable element does not hide a whole list.
struct Lossy<T: Decodable & Sendable>: Decodable, Sendable {
    let value: T?
    init(from decoder: Decoder) throws { value = try? T(from: decoder) }
}
struct PathResult: Codable { var path: String }
struct QueryCount: Codable { var count: Int }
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

    // Calendar and held notifications. `calendar.sign_in` has a connection of its own, in `CalendarModel`.
    public func calendarAccounts() async throws -> CalendarAccounts { try await call("calendar.accounts", params: [:]) }
    public func calendarNow() async throws -> CalendarNow { try await call("calendar.now", params: [:]) }
    /// The secret is only ever sent, never logged or kept.
    public func setCalendarClient(id: String, secret: String?) async throws -> CalendarAccounts {
        var params: [String: JSONValue] = ["client_id": .string(id)]
        if let secret { params["secret"] = .string(secret) }
        return try await call("calendar.set_client", params: .object(params))
    }
    public func removeCalendarAccount(_ account: String) async throws -> CalendarAccounts {
        try await call("calendar.remove_account", params: ["account": .string(account)])
    }
    public func hold() async throws -> Hold { try await call("hold.get", params: [:]) }
    public func startHold(minutes: Int) async throws -> Hold { try await call("hold.start", params: ["minutes": .number(Double(minutes))]) }
    public func releaseHold() async throws -> Hold { try await call("hold.release", params: [:]) }

    public func awsProfiles() async throws -> AwsProfiles { try await call("aws.profiles", params: [:]) }
    public func listConnectors() async throws -> [ConnectorStatus] { try await lossyList("connectors.list") }
    /// The token is only ever sent, never logged or kept.
    public func setConnectorToken(_ name: String, token: String) async throws {
        try await call("connectors.set_token", params: ["name": .string(name), "token": .string(token)])
    }
    public func connectService(_ request: ConnectorRequest) async throws -> ConnectorStatus {
        // On its own connection, so that Cancel can close it.
        try await callAlone("connectors.connect", params: try JSONValue(encoding: request), timeout: connectorTimeout(request.name))
    }
    public func checkService(_ name: String) async throws -> ConnectorStatus {
        try await call("connectors.check", params: ["name": .string(name)], timeout: connectorTimeout(name))
    }
    private nonisolated func connectorTimeout(_ name: String) -> Duration {
        name == ConnectorService.aws.rawValue ? policy.awsTimeout : policy.requestTimeout
    }
    public func disconnectService(_ name: String) async throws -> ConnectorStatus {
        try await call("connectors.disconnect", params: ["name": .string(name)])
    }
    public func testQuery(_ jql: String) async throws -> Int {
        let answer: QueryCount = try await call("connectors.test_query", params: ["jql": .string(jql)])
        return answer.count
    }

    // MARK: Switching the engine (docs/api.md, "Switching the engine"). A Core without `engine_switch` answers "method not found".

    public func switchOptions(_ id: String) async throws -> [SwitchOption] { try await lossyList("sessions.switch_options", params: idParams(id)) }
    /// Answers as soon as the checks have passed; the rest of the switch goes on in the background (`Session.switching`).
    public func switchEngine(_ request: SwitchEngineRequest) async throws -> Session {
        try await call("sessions.switch_engine", params: try JSONValue(encoding: request))
    }
    public func cancelSwitch(_ id: String) async throws -> Session { try await call("sessions.switch_cancel", params: idParams(id)) }
    public func engineConversation(_ id: String, agent: AgentKind, from: UInt32?, count: UInt32?) async throws -> ConversationView {
        var p: [String: JSONValue] = ["id": .string(id), "agent": .string(agent.rawValue)]
        if let from { p["from"] = .number(Double(from)) }
        if let count { p["count"] = .number(Double(count)) }
        return try await call("sessions.conversation", params: .object(p))
    }
    /// nil sends no `on_limit`: Core takes the agent back to the setting.
    public func setOnLimit(_ id: String, _ onLimit: OnLimit?) async throws -> Session {
        var p: [String: JSONValue] = ["id": .string(id)]
        if let onLimit { p["on_limit"] = try JSONValue(encoding: onLimit) }
        return try await call("sessions.on_limit", params: .object(p))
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
    public func setExtensionEnabled(_ id: String, enabled: Bool) async throws -> Extension {
        try await call("extensions.set_enabled", params: idParams(id, ["enabled": .bool(enabled)]))
    }
    public func availablePlugins(agent: AgentKind? = nil, query: String? = nil) async throws -> [AvailablePlugin] {
        var o: [String: JSONValue] = [:]
        if let agent { o["agent"] = .string(agent.rawValue) }
        if let query, !query.isEmpty { o["query"] = .string(query) }
        return try await lossyList("extensions.available", params: .object(o))
    }
    public func installPlugin(agent: AgentKind, name: String, marketplace: String) async throws -> Extension {
        try await call("extensions.install", params: ["agent": .string(agent.rawValue), "name": .string(name), "marketplace": .string(marketplace)])
    }
    public func updateExtension(_ id: String) async throws -> Extension {
        try await call("extensions.update", params: idParams(id))
    }
    public func removeExtension(_ id: String) async throws {
        try await call("extensions.remove", params: idParams(id))
    }
    public func listMarketplaces() async throws -> [Marketplace] { try await lossyList("marketplaces.list") }
    public func addMarketplace(agent: AgentKind, source: String) async throws -> Marketplace {
        try await call("marketplaces.add", params: ["agent": .string(agent.rawValue), "source": .string(source)])
    }
    public func removeMarketplace(agent: AgentKind, name: String) async throws {
        try await call("marketplaces.remove", params: ["agent": .string(agent.rawValue), "name": .string(name)])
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

    public func listProjects() async throws -> [Project] { try await lossyList("projects.list") }
    public func setProjectColor(_ path: String, _ color: ProjectColor?) async throws -> [Project] {
        var p: [String: JSONValue] = ["path": .string(path)]
        if let color { p["color"] = .string(color.rawValue) }
        return try await call("projects.set_color", params: .object(p))
    }
    public func pinSession(_ id: String, _ pinned: Bool) async throws -> Session {
        try await call("sessions.pin", params: idParams(id, ["pinned": .bool(pinned)]))
    }
    public func pull(_ id: String, refresh: Bool) async throws -> PullView {
        try await call("pulls.get", params: idParams(id, refresh ? ["refresh": .bool(true)] : [:]))
    }
    public func setPullURL(_ id: String, _ url: String?) async throws -> PullView {
        try await call("pulls.set_url", params: idParams(id, url.map { ["url": .string($0)] } ?? [:]))
    }
    public func checkLog(_ id: String, check: String) async throws -> CheckLog { try await call("pulls.log", params: idParams(id, ["check_id": .string(check)])) }
    public func sendPull(_ id: String, checks: [String], threads: [String], all: Bool) async throws -> PullSend {
        var p: [String: JSONValue] = [:]
        if all { p["all"] = .bool(true) }
        if !checks.isEmpty { p["checks"] = .array(checks.map(JSONValue.string)) }
        if !threads.isEmpty { p["threads"] = .array(threads.map(JSONValue.string)) }
        return try await call("pulls.send", params: idParams(id, p))
    }
    // Core holds these up to 60 s for GitHub.
    public func readyPull(_ id: String, url: String? = nil) async throws -> PullView {
        try await call("pulls.ready", params: idParams(id, url.map { ["url": .string($0)] } ?? [:]), timeout: .seconds(75))
    }
    public func mergePull(_ id: String, method: MergeMethod, headSha: String) async throws -> PullView {
        try await call("pulls.merge", params: idParams(id, ["method": .string(method.rawValue), "head_sha": .string(headSha)]), timeout: .seconds(75))
    }

    public func search(_ q: SearchQuery, offset: Int) async throws -> SearchResults {
        var p: [String: JSONValue] = ["words": .string(q.words)]
        if let project = q.project { p["project"] = .string(project) }
        if let agent = q.agent { p["agent"] = .string(agent.rawValue) }
        if let host = q.host { p["host"] = .string(host) }
        if let since = q.since { p["since"] = .string(ISO8601DateFormatter().string(from: since)) }
        if q.inOutput { p["in_output"] = .bool(true) }
        if offset > 0 { p["offset"] = .number(Double(offset)) }
        return try await call("search.query", params: .object(p))
    }
    public func conversation(_ key: String, words: String, inOutput: Bool, around: UInt32?, from: UInt32?, count: UInt32) async throws -> ConversationView {
        var p: [String: JSONValue] = ["key": .string(key), "words": .string(words), "count": .number(Double(count))]
        if inOutput { p["in_output"] = .bool(true) }
        if let around { p["around"] = .number(Double(around)) }
        if let from { p["from"] = .number(Double(from)) }
        return try await call("search.conversation", params: .object(p))
    }
    public func continueConversation(_ key: String, folder: String?) async throws -> Session {
        var p: [String: JSONValue] = ["key": .string(key)]
        if let folder { p["folder"] = .string(folder) }
        return try await call("search.continue", params: .object(p))
    }
    public func searchStatus() async throws -> SearchStatus { try await call("search.status") }
    public func rebuildSearchIndex() async throws -> SearchStatus { try await call("search.rebuild") }

    public func listSessions() async throws -> [Session] { try await lossyList("sessions.list") }
    public func getSession(_ id: String) async throws -> Session { try await call("sessions.get", params: idParams(id)) }
    public func createSession(_ request: CreateSession) async throws -> Session {
        try await call("sessions.create", params: try JSONValue(encoding: request))
    }
    public func retrySession(_ id: String) async throws -> Session { try await call("sessions.retry", params: idParams(id)) }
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
    public func brief(_ id: String) async throws -> String? { (try await call("sessions.brief", params: idParams(id)) as Markdown).markdown }
    public func diff(_ id: String) async throws -> DiffResult { try await call("sessions.diff", params: idParams(id)) }
    public func rules(_ id: String) async throws -> [RuleFile] { try await lossyList("sessions.rules", params: idParams(id)) }

    public func listInbox(includeDismissed: Bool = false) async throws -> [SourceItem] {
        try await lossyList("inbox.list", params: ["include_dismissed": .bool(includeDismissed)])
    }
    public func refreshInbox() async throws -> [String] { (try await call("inbox.refresh") as InboxRefreshResult).errors }
    public func markSeen(_ id: String) async throws -> SourceItem { try await call("inbox.mark_seen", params: idParams(id)) }
    /// Marks it seen and reads it whole from its source. A Core without the method answers "method not found".
    public func openItem(_ id: String) async throws -> OpenedItem { try await call("inbox.open", params: idParams(id)) }
    /// Slack: reads the conversation again and has it summarized again. Answers at once.
    public func digestItem(_ id: String) async throws -> SourceItem { try await call("inbox.digest", params: idParams(id)) }
    public func dismissItem(_ id: String) async throws -> SourceItem { try await call("inbox.dismiss", params: idParams(id)) }
    /// How many of them were not dismissed before. Unknown ids are skipped by Core.
    public func dismissItems(_ ids: [String]) async throws -> Int {
        (try await call("inbox.dismiss_many", params: .object(["ids": .array(ids.map(JSONValue.string))])) as InboxDismissResult).dismissed
    }

    public func getSettings() async throws -> CoreSettings { try await call("settings.get") }
    public func saveSettings(_ settings: CoreSettings) async throws -> CoreSettings {
        try await call("settings.save", params: ["settings": try JSONValue(encoding: settings)])
    }
    /// The whole object, for a Core up to 0.1.2, which stores what it is sent as all the settings: what it has,
    /// with `changes` on top, the keys this app does not know included.
    public func saveSettingsWhole(changes: [String: JSONValue]) async throws -> CoreSettings {
        let stored: [String: JSONValue] = try await call("settings.get")
        return try await call("settings.save", params: ["settings": .object(stored.merging(changes) { $1 })])
    }
    /// Only these keys; Core keeps the others as stored.
    public func saveSettings(changes: [String: JSONValue]) async throws -> CoreSettings {
        try await call("settings.save", params: ["settings": .object(changes)])
    }

    /// A Core without the method answers "method not found": callers hide the status line.
    public func agentPrograms() async throws -> [AgentProgram] { try await lossyList("agents.programs") }
    /// A Core without `agent_opencode` answers "method not found": the app offers Claude Code and Codex then.
    public func agentKinds() async throws -> AgentKinds { try await call("agents.kinds") }
    public func hostCheck(_ name: String) async throws -> HostCheck { try await call("hosts.check", params: ["name": .string(name)]) }

    // MARK: Updates. A Core without these methods answers "method not found": callers hide the update UI.

    public func updateStatus() async throws -> UpdateStatus { try await call("updates.status") }
    public func checkForUpdates() async throws -> UpdateStatus { try await call("updates.check") }
    /// `stopAgents`: the owner agreed that Core stops the agents, which it does after the download.
    public func installUpdate(version: String, stopAgents: Bool) async throws -> UpdateStatus {
        try await call("updates.install", params: stopAgents ? ["version": .string(version), "stop_agents": true] : ["version": .string(version)])
    }

    public func listCredentials() async throws -> [CredentialBinding] { try await lossyList("credentials.list") }
    /// `secret` is stored by Core in the chosen store; it is only ever sent.
    public func saveCredential(_ binding: CredentialBinding, secret: String? = nil) async throws -> CredentialBinding {
        var params: [String: JSONValue] = ["binding": try JSONValue(encoding: binding)]
        if let secret { params["secret"] = .string(secret) }
        return try await call("credentials.save", params: .object(params))
    }
    public func deleteCredential(_ name: String) async throws {
        try await call("credentials.delete", params: ["name": .string(name)])
    }

    /// `host` holds the chosen programs. Core asks that computer whether they can run there. The OpenCode path is sent
    /// only when the host has one: an older Core does not know it.
    public func saveHostPrograms(_ host: AgentHost) async throws -> AgentHost {
        var params: [String: JSONValue] = ["name": .string(host.name), "ssh_target": .string(host.sshTarget),
                                           "claude_path": .string(host.claudePath ?? ""), "codex_path": .string(host.codexPath ?? "")]
        if let opencodePath = host.opencodePath { params["opencode_path"] = .string(opencodePath) }
        return try await call("hosts.add", params: .object(params))
    }
    public func listHosts() async throws -> [AgentHost] { try await lossyList("hosts.list") }
    public func addHost(name: String, sshTarget: String) async throws -> AgentHost {
        try await call("hosts.add", params: ["name": .string(name), "ssh_target": .string(sshTarget)])
    }
    public func removeHost(_ name: String) async throws {
        try await call("hosts.remove", params: ["name": .string(name)])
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
    public func saveToolFile(_ id: String, content: String, revision: String?) async throws -> ToolFileContent {
        try await call("tool_files.save", params: idParams(id, ["content": .string(content), "revision": revision.map(JSONValue.string) ?? .null]))
    }
    /// What the most recent extensions call could not read. A Core without the method has nothing to say.
    public func extensionWarnings() async throws -> [String] {
        do { return try await call("extensions.warnings") }
        catch let e as CoreError where e.isMethodNotFound { return [] }
    }
}
