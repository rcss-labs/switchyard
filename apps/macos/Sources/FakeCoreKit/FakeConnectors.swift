import Foundation
import SwitchyardKit

/// The connectors of the fake Core (docs/superpowers/specs/2026-12-23-connectors-design.md, "Contract"), with made-up
/// names only. What it answers depends on words in what is sent:
/// a token with `bad` is refused, `offline` cannot be reached, `limited` lacks permissions; a site with `nosuch`
/// does not exist; a query with `nonsense` or `===` is wrong.
extension FakeCoreState {
    /// A connector as Core would list it in this state.
    public static func entry(_ name: String, _ state: ConnectorState) -> ConnectorStatus {
        let service = ConnectorService(rawValue: name) ?? .jira
        let worked = Date().addingTimeInterval(-2 * 3600)
        var e = ConnectorStatus(name: name, configured: state != .notSet, state: state, checkedAt: Date())
        let who: (account: String?, place: String)
        switch service {
        case .jira: who = ("Sam Example", "acme.atlassian.net")
        case .github: who = ("sam-example", "github.com")
        case .slack: who = ("sam", "Acme workspace")
        case .yumdrake: who = ("Sam Example", "yum.acme.example")
        case .yumdrakeAgents: who = ("switchyard-agents", "yum.acme.example")
        case .onepassword: who = ("service account", "3 vaults")
        // Core sends neither for AWS.
        case .aws: who = (nil, "")
        }
        switch state {
        case .notSet, .unchecked: e.checkedAt = nil
        case .connected where service == .aws: e.workedAt = Date()
        case .connected:
            e.account = who.account; e.place = who.place; e.workedAt = Date()
            if service.isYumdrake { e.access = .readOnly }
        case .refused: e.problem = service == .aws ? "The SSO login is expired." : service == .jira ? "Jira no longer accepts this email and token." : "\(service.title) no longer accepts this token."
        case .incomplete:
            e.account = who.account; e.place = who.place; e.workedAt = worked
            e.missing = service == .slack ? ["channels:history", "users:read"] : service == .github ? ["repo"] : service.isYumdrake ? ["view_logs"] : ["read:jira-work"]
        case .unreachable: e.problem = "\(service.title) cannot be reached."; e.workedAt = worked
        }
        return e
    }

    public func setConnector(_ name: String, _ state: ConnectorState) { setConnector(Self.entry(name, state)) }

    public func setConnector(_ entry: ConnectorStatus) {
        lock.withLock { if let i = connectors.firstIndex(where: { $0.name == entry.name }) { connectors[i] = entry } else { connectors.append(entry) } }
    }

    public func setSettings(_ new: CoreSettings) { lock.withLock { settings = new } }

    /// One address for both Yumdrake logins; another one leaves both unchecked.
    public func setYumdrake(server: String) {
        lock.withLock {
            guard settings.yumdrakeUrl != server else { return }
            if !settings.yumdrakeUrl.isEmpty {
                // The tokens that are stored stay with the server they were given for.
                for entry in connectors where entry.configured && tokenServers[entry.name] == nil { tokenServers[entry.name] = settings.yumdrakeUrl }
                for i in connectors.indices where connectors[i].configured && ConnectorService(rawValue: connectors[i].name)?.isYumdrake == true {
                    connectors[i].state = .unchecked
                }
            }
            settings.yumdrakeUrl = server
        }
    }

    public func setJira(site: String, email: String) {
        lock.withLock { settings.jiraBaseUrl = site; settings.jiraEmail = email }
    }

    /// The next `connectors.list` answers late, with `answering`: what an older request would bring.
    public func delayNextList(_ delay: Duration, answering: JSONValue) {
        lock.withLock { nextList = (delay, answering) }
    }

    private func changed() { if !silentConnectors { emit?(.connectorsChanged) } }

    func handleConnectors(method: String, params: JSONValue) throws -> JSONValue {
        func str(_ k: String) throws -> String {
            guard let v = params[k]?.stringValue else { throw RPCFailure(-32602, "missing \(k)") }
            return v
        }
        func refused(_ field: String, _ message: String) -> RPCFailure {
            RPCFailure(CoreError.refusedCode, message, data: ["field": .string(field), "reason": .string(message)])
        }
        let older = ["connectors.list", "connectors.set_token"]
        guard connectorsEnabled, connectEnabled || older.contains(method) else { throw RPCFailure(-32601, "method not found: \(method)") }

        if method == "connectors.list" {
            if let stale = lock.withLock({ () -> JSONValue? in defer { staleList = nil }; return staleList }) { return stale }
            var list = lock.withLock { connectors }
            // An older Core says only whether a token is there.
            if !connectEnabled { list = list.map { ConnectorStatus(name: $0.name, configured: $0.configured) } }
            return try JSONValue(encoding: list)
        }
        if method == "connectors.test_query" {
            let jql = try str("jql")
            if jql.contains("nonsense") || jql.contains("===") { throw refused("jql", "Error in the JQL query: expecting an operator but got '='.") }
            if jql.contains("offline") { throw RPCFailure(CoreError.unreachableCode, "Jira cannot be reached.") }
            return ["count": 23]
        }

        let name = try str("name")
        guard let service = ConnectorService(rawValue: name), let current = lock.withLock({ connectors.first { $0.name == name } }) else {
            throw RPCFailure(CoreError.notFoundCode, "no such connector")
        }
        func store(_ entry: ConnectorStatus) throws -> JSONValue {
            setConnector(entry)
            changed()
            return try JSONValue(encoding: entry)
        }
        func turn(_ on: Bool) {
            guard let source = service.source else { return }
            lock.withLock {
                settings.enabledSources.removeAll { $0 == source }
                if on { settings.enabledSources.append(source) }
            }
        }

        if service == .aws {
            switch method {
            case "connectors.connect":
                guard params["token"] == nil else { throw RPCFailure(-32602, "aws takes no token") }
                return try store(try connectAws())
            case "connectors.check": return try store(try connectAws())
            case "connectors.disconnect": break
            default: throw RPCFailure(-32602, "aws takes no token")
            }
        }

        switch method {
        case "connectors.set_token":
            guard !(try str("token")).isEmpty else { throw RPCFailure(-32602, "empty token") }
            var entry = Self.entry(name, .unchecked)
            entry.workedAt = current.workedAt
            _ = try store(entry)
            return [:]
        case "connectors.connect":
            let token = params["token"]?.stringValue ?? ""
            let site = params["site"]?.stringValue ?? ""
            let unchecked = params["unchecked"] == .bool(true)
            if token.isEmpty, !current.configured { throw refused("token", "Enter a token.") }
            if service.isYumdrake, token.isEmpty, !site.isEmpty {
                let tied = lock.withLock { tokenServers[name] ?? settings.yumdrakeUrl }
                if !tied.isEmpty, tied != site { throw refused("token", "Enter this token again for the new server.") }
            }
            if !unchecked {
                if site.contains("nosuch") { throw refused("site", service.isYumdrake ? "This address is not a Yumdrake server." : "There is no Jira site at \(site).") }
                if token.contains("bad") {
                    let why = service == .jira
                        ? "Jira did not accept this email and token. A token made \"with scopes\" does not work here."
                        : service == .slack && token.hasPrefix("xoxb") ? "This is a bot token. Copy the User OAuth Token."
                        : "\(service.title) did not accept this token."
                    throw refused("token", why)
                }
                if token.contains("offline") || site.contains("offline") { throw RPCFailure(CoreError.unreachableCode, "\(service.title) cannot be reached: the connection timed out.") }
            }
            var entry = Self.entry(name, unchecked ? .unchecked : token.contains("limited") ? .incomplete : .connected)
            if service == .jira {
                if !site.isEmpty { setJira(site: "https://\(site)", email: params["email"]?.stringValue ?? "") }
                if entry.place != nil, !site.isEmpty { entry.place = site }
            }
            if service.isYumdrake {
                if !site.isEmpty { setYumdrake(server: site); lock.withLock { tokenServers[name] = site } }
                if token.contains("changes"), entry.access != nil { entry.access = .changes }
            }
            turn(true)
            return try store(entry)
        case "connectors.check":
            var entry = current.state == .refused || current.state == .incomplete ? current : Self.entry(name, current.configured ? .connected : .notSet)
            entry.checkedAt = Date()
            return try store(entry)
        case "connectors.disconnect":
            turn(false)
            return try store(Self.entry(name, .notSet))
        default: throw RPCFailure(-32601, "method not found: \(method)")
        }
    }
}
