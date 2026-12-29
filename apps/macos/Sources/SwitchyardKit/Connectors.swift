import Foundation

// Connecting Jira, GitHub, Slack, Yumdrake and 1Password: the words, buttons and rules, without any screen.
// docs/superpowers/specs/2026-12-23-connectors-design.md. GNOME and KDE follow these and their tests.

public enum ConnectorService: String, CaseIterable, Identifiable, Sendable {
    case jira, github, slack, yumdrake, yumdrakeAgents = "yumdrake_agents", onepassword, aws
    public var id: String { rawValue }
    public var title: String {
        switch self {
        case .jira: return "Jira"
        case .github: return "GitHub"
        case .slack: return "Slack"
        case .yumdrake, .yumdrakeAgents: return "Yumdrake"
        case .onepassword: return "1Password"
        case .aws: return "AWS"
        }
    }
    /// Yumdrake has two logins on one server, with one card and one form.
    public var isYumdrake: Bool { self == .yumdrake || self == .yumdrakeAgents }
    /// Tells the two Yumdrake logins apart where only the name is read, as by VoiceOver.
    public var buttonName: String {
        switch self {
        case .yumdrake: return "Yumdrake (Inbox)"
        case .yumdrakeAgents: return "Yumdrake (Agents)"
        case .jira, .github, .slack, .onepassword, .aws: return title
        }
    }
    /// The Inbox source it feeds; 1Password and the agents' Yumdrake login feed none.
    public var source: SourceKind? { SourceKind(rawValue: rawValue) }
    /// What the form asks for, in this order.
    public var fields: [ConnectorField] {
        // AWS has no token and no form.
        if self == .aws { return [] }
        if isYumdrake { return [.site, .token, .agentsToken] }
        return self == .jira ? [.site, .email, .token] : [.token]
    }
    /// The field an error of Core belongs to. One that this form does not have is about the token.
    public func field(of sent: String) -> ConnectorField {
        ConnectorField(rawValue: sent).flatMap { fields.contains($0) ? $0 : nil } ?? .token
    }

    /// Where the token is made. nil for Yumdrake, whose page is on the owner's own server.
    public var tokenPage: URL? {
        switch self {
        case .yumdrake, .yumdrakeAgents, .aws: return nil
        case .jira: return URL(string: "https://id.atlassian.com/manage-profile/security/api-tokens")!
        case .github: return URL(string: "https://github.com/settings/tokens/new?description=Switchyard&scopes=repo")!
        case .slack:
            var allowed = CharacterSet.alphanumerics
            allowed.insert(charactersIn: "-._~")
            let manifest = Self.slackManifest.addingPercentEncoding(withAllowedCharacters: allowed)!
            return URL(string: "https://api.slack.com/apps?new_app=1&manifest_yaml=\(manifest)")!
        case .onepassword: return URL(string: "https://developer.1password.com/docs/service-accounts/get-started")!
        }
    }

    /// A Slack app with the user scopes intake needs (docs/slack.md).
    private static let slackManifest = """
        display_information:
          name: Switchyard
        oauth_config:
          scopes:
            user:
              - reactions:read
              - channels:history
              - groups:history
              - im:history
              - mpim:history
              - users:read
              - channels:read
              - groups:read
              - im:read
              - mpim:read
              - chat:write

        """

    public var tokenPageTitle: String {
        switch self {
        case .jira: return "Create an API token"
        case .github: return "Create a token"
        case .slack: return "Create the Slack app"
        case .yumdrake, .yumdrakeAgents: return "Open the token page"
        case .onepassword: return "How to create a service account"
        case .aws: return ""
        }
    }

    public var permissions: String {
        switch self {
        case .jira: return "Choose \"Create API token\", not the one with scopes. It can do what your account can."
        case .github: return "Needs the repo scope."
        case .slack: return "Needs reactions:read, users:read, the four history scopes (channels, groups, im, mpim) and chat:write; channels:read, groups:read, im:read and mpim:read add channel names. Choose \"Install to workspace\", then copy the User OAuth Token."
        case .yumdrake: return "Your own read-only token. Allow view_logs, so that an agent you start on a run gets its log."
        case .yumdrakeAgents: return "A token of a service user. A global admin of Yumdrake creates it. Start with read-only."
        case .onepassword: return "A service account that may read the vaults your credentials are in."
        case .aws: return ""
        }
    }
}

public enum ConnectorField: String, Sendable, CaseIterable { case site, email, token, agentsToken }

public enum ConnectorState: String, Codable, Sendable, CaseIterable {
    case notSet = "not_set", connected, refused, incomplete, unreachable, unchecked

    /// A state of a newer Core says nothing about whether it works.
    public init(from decoder: Decoder) throws {
        let raw = try decoder.singleValueContainer().decode(String.self)
        self = ConnectorState(rawValue: raw) ?? .unchecked
    }
}

/// What a Yumdrake token may do.
public enum ConnectorAccess: String, Codable, Sendable { case readOnly = "read_only", changes }

/// One entry of `connectors.list`. An older Core sends only `name` and `is_set`.
public struct ConnectorStatus: Codable, Sendable, Equatable, Identifiable, Hashable {
    public var name: String
    public var configured: Bool
    public var state: ConnectorState?
    public var account: String?
    public var place: String?
    public var problem: String?
    public var missing: [String]
    public var checkedAt: Date?
    public var workedAt: Date?
    public var access: ConnectorAccess?
    /// A sentence to show that is no problem.
    public var note: String?
    /// The `yumdrake` command is not installed where Core runs.
    public var cliMissing: Bool
    /// AWS only: what the owner runs when the login is expired.
    public var command: String?
    public var id: String { name }
    enum CodingKeys: String, CodingKey {
        case name, configured = "is_set", state, account, place, problem, missing, checkedAt = "checked_at", workedAt = "worked_at"
        case access, note, cliMissing = "cli_missing", command
    }
    public init(name: String, configured: Bool, state: ConnectorState? = nil, account: String? = nil, place: String? = nil,
                problem: String? = nil, missing: [String] = [], checkedAt: Date? = nil, workedAt: Date? = nil,
                access: ConnectorAccess? = nil, note: String? = nil, cliMissing: Bool = false, command: String? = nil) {
        self.name = name; self.configured = configured; self.state = state; self.account = account; self.place = place
        self.problem = problem; self.missing = missing; self.checkedAt = checkedAt; self.workedAt = workedAt
        self.access = access; self.note = note; self.cliMissing = cliMissing; self.command = command
    }
    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        name = try c.decode(String.self, forKey: .name)
        configured = try c.decode(Bool.self, forKey: .configured)
        state = try c.decodeIfPresent(ConnectorState.self, forKey: .state)
        account = try c.decodeIfPresent(String.self, forKey: .account)
        place = try c.decodeIfPresent(String.self, forKey: .place)
        problem = try c.decodeIfPresent(String.self, forKey: .problem)
        missing = try c.decodeIfPresent([String].self, forKey: .missing) ?? []
        checkedAt = try c.decodeIfPresent(Date.self, forKey: .checkedAt)
        workedAt = try c.decodeIfPresent(Date.self, forKey: .workedAt)
        // A value of a newer Core says nothing about what the token may do.
        access = (try? c.decodeIfPresent(ConnectorAccess.self, forKey: .access)) ?? nil
        note = try c.decodeIfPresent(String.self, forKey: .note)
        cliMissing = try c.decodeIfPresent(Bool.self, forKey: .cliMissing) ?? false
        command = try c.decodeIfPresent(String.self, forKey: .command)
    }
}

public enum ConnectorCardAction: Sendable, Equatable {
    case connect, connectNow, edit, disconnect, replaceToken, checkAgain, checkNow
    public var title: String {
        switch self {
        case .connect: return "Connect…"
        // No form follows.
        case .connectNow: return "Connect"
        case .edit: return "Edit"
        case .disconnect: return "Disconnect"
        case .replaceToken: return "Replace token"
        case .checkAgain: return "Check again"
        case .checkNow: return "Check now"
        }
    }
}

public struct ConnectorCard: Equatable, Sendable {
    /// Told apart by shape as well as by colour.
    public enum Shape: Sendable { case empty, filled, warning }
    public var shape: Shape
    public var words: String
    public var actions: [ConnectorCardAction]
    /// What is wrong although the login works.
    public var note: String?
    /// What Core says that is no problem.
    public var info: String?
    /// That the `yumdrake` command is missing: only on the agents' login.
    public var cliMissing: String?
    /// The words as the card shows them: the two Yumdrake logins share one card, so each says which it is.
    public var line: String

    public static let cliMissingWords = "The yumdrake command isn't installed here, so agents can't use it"
    public static let releasesTitle = "Yumdrake CLI releases"
    public static let yumdrakeHelp = "Agents can read every log their token allows. Give view_logs only for environments whose logs an AI may read."
    public static let releasesPage = URL(string: "https://github.com/rcss-labs/yumdrake/releases")!

    public init(_ service: ConnectorService, _ status: ConnectorStatus, now: Date = Date(), timeZone: TimeZone = .current) {
        // No state: an older Core, which knows only whether a token is there.
        switch status.state ?? (status.configured ? .unchecked : .notSet) {
        case .notSet:
            (shape, words, actions) = (.empty, "Not connected", [.connect])
        case .connected:
            var text = "Connected"
            if let account = status.account, !account.isEmpty { text += " as \(account)" }
            // The server is Yumdrake's `place` for both logins; the card says who, and the agents' line what it may do.
            if let place = status.place, !place.isEmpty, !service.isYumdrake { text += " · \(place)" }
            if service == .yumdrakeAgents, let access = status.access { text += access == .readOnly ? ", read-only" : ", may change things" }
            (shape, words, actions) = (.filled, text, [.edit, .disconnect])
            // Signed in, and still nothing arrives.
            if service == .jira, let problem = status.problem.nonEmpty { (shape, note) = (.warning, "Jira does not accept the query: \(problem)") }
        case .refused:
            (shape, words, actions) = (.warning, status.problem.nonEmpty ?? "\(service.title) no longer accepts this token.", [.replaceToken, .disconnect])
        case .incomplete:
            let who = status.account.nonEmpty.map { "Connected as \($0)" } ?? "Connected"
            let text = status.missing.isEmpty ? status.problem.nonEmpty ?? "\(who), but it lacks a permission."
                : "\(who), but it may not read \(Self.listed(status.missing.map(Self.permission)))."
            (shape, words, actions) = (.warning, text, [.replaceToken, .disconnect])
        case .unreachable:
            var text = status.problem.nonEmpty ?? "\(service.title) cannot be reached."
            if !text.hasSuffix(".") { text += "." }
            if let worked = status.workedAt { text += " Last worked \(Self.time(worked, now: now, timeZone: timeZone))." }
            (shape, words, actions) = (.warning, text, [.checkAgain, .edit, .disconnect])
        case .unchecked:
            // Without a state Core cannot check either.
            (shape, words, actions) = status.state == nil ? (.empty, "Saved, not checked", [.edit]) : (.empty, "Saved, not checked yet", [.checkNow, .edit, .disconnect])
        }
        // AWS has no token: nothing to edit or to replace. A login is renewed outside the app, so a connected source
        // can be asked again.
        if service == .aws {
            if status.state == .connected { actions.insert(.checkNow, at: 0) }
            actions = actions.compactMap { action in
                switch action {
                case .connect: return .connectNow
                case .edit: return nil
                case .replaceToken: return .checkAgain
                default: return action
                }
            }
        }
        // Core keeps a token it does not send, one given for another server for instance, and says why.
        if service.isYumdrake, status.state == .unchecked, let problem = status.problem.nonEmpty { (shape, note) = (.warning, problem) }
        info = status.note.nonEmpty
        cliMissing = service == .yumdrakeAgents && status.cliMissing ? Self.cliMissingWords : nil
        line = words
        if service.isYumdrake {
            // "Inbox: connected as Sam": the words go on after the name of the login, unless they begin with a name.
            let goesOn = ["Connected", "Not connected", "Saved"].contains { words.hasPrefix($0) }
            line = (service == .yumdrake ? "Inbox: " : "Agents: ") + (goesOn ? words.prefix(1).lowercased() + words.dropFirst() : words)
        }
    }

    /// "a, b and c"
    private static func listed(_ items: [String]) -> String {
        guard let last = items.last, items.count > 1 else { return items.first ?? "" }
        return "\(items.dropLast().joined(separator: ", ")) and \(last)"
    }

    /// A scope of `missing` in plain words, with its name.
    private static func permission(_ scope: String) -> String {
        switch scope {
        case "repo": return "your private repositories (repo)"
        case "search:read": return "your mentions (search:read)"
        case "todos:read": return "your saved items (todos:read)"
        case "reactions:read": return "your reactions (reactions:read)"
        case "channels:history": return "messages in public channels (channels:history)"
        case "groups:history": return "messages in private channels (groups:history)"
        case "im:history": return "direct messages (im:history)"
        case "mpim:history": return "group messages (mpim:history)"
        case "users:read": return "people's names (users:read)"
        case "view_logs": return "run logs (view_logs)"
        default: return scope
        }
    }

    private static func time(_ date: Date, now: Date, timeZone: TimeZone) -> String {
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = timeZone
        let formatter = DateFormatter()
        formatter.locale = Locale(identifier: "en_US_POSIX")
        formatter.timeZone = timeZone
        formatter.dateFormat = calendar.isDate(date, inSameDayAs: now) ? "HH:mm" : "d MMM, HH:mm"
        return formatter.string(from: date)
    }
}

private extension Optional where Wrapped == String {
    var nonEmpty: String? { flatMap { $0.isEmpty ? nil : $0 } }
}

public enum ConnectorInput {
    /// A token or e-mail address holds no white space and nothing invisible, so a paste loses them.
    public static func token(_ pasted: String) -> String {
        String(String.UnicodeScalarView(pasted.unicodeScalars.filter { scalar in
            let p = scalar.properties
            return !(p.isWhitespace || p.isDefaultIgnorableCodePoint || p.generalCategory == .control || p.generalCategory == .format)
        }))
    }

    /// The host of what was pasted or typed: `https://team.atlassian.net/jira/your-work` is `team.atlassian.net`,
    /// and a word without a dot is a team of atlassian.net.
    public static func site(_ pasted: String) -> String {
        var rest = token(pasted).lowercased()
        if let scheme = rest.range(of: "://") { rest = String(rest[scheme.upperBound...]) }
        rest = String(rest.prefix { !"/?#\\".contains($0) })
        if let at = rest.lastIndex(of: "@") { rest = String(rest[rest.index(after: at)...]) }
        let parts = rest.split(separator: ":", maxSplits: 1, omittingEmptySubsequences: false)
        var host = String(parts.first ?? "")
        while host.hasSuffix(".") { host.removeLast() }
        if host.isEmpty { return "" }
        if !host.contains(".") { host += ".atlassian.net" }
        return parts.count > 1 && !parts[1].isEmpty ? "\(host):\(parts[1])" : host
    }

    /// The Yumdrake server of what was pasted or typed, `scheme://host[:port]`, or nil when it is none:
    /// `https` only, except `http` to this computer. As Core cleans it.
    public static func server(_ pasted: String) -> String? {
        var rest = token(pasted).lowercased()
        var scheme = "https"
        if let end = rest.range(of: "://") {
            scheme = String(rest[..<end.lowerBound])
            rest = String(rest[end.upperBound...])
        }
        guard scheme == "https" || scheme == "http" else { return nil }
        rest = String(rest.prefix { !"/?#\\".contains($0) })
        if let at = rest.lastIndex(of: "@") { rest = String(rest[rest.index(after: at)...]) }
        let host: Substring, after: Substring
        if rest.hasPrefix("[") {
            guard let close = rest.firstIndex(of: "]") else { return nil }
            host = rest[...close]; after = rest[rest.index(after: close)...]
            guard host.dropFirst().dropLast().allSatisfy({ $0.isHexDigit || ":.".contains($0) }), host.count > 2 else { return nil }
        } else {
            host = rest.prefix { $0 != ":" }; after = rest[host.endIndex...]
            guard !host.isEmpty, host.allSatisfy({ $0.isLetter || $0.isNumber || "-._".contains($0) }) else { return nil }
        }
        guard scheme == "https" || isLoopback(String(host)) else { return nil }
        var server = "\(scheme)://\(host)"
        if !after.isEmpty, after != ":" {
            guard after.hasPrefix(":"), let port = UInt16(after.dropFirst()), port > 0 else { return nil }
            if port != (scheme == "https" ? 443 : 80) { server += ":\(port)" }
        }
        return server
    }

    /// `localhost` or a loopback address.
    static func isLoopback(_ host: String) -> Bool {
        let host = host.lowercased()
        if host == "localhost" || host == "::1" || host == "[::1]" { return true }
        let parts = host.split(separator: ".", omittingEmptySubsequences: false)
        return parts.count == 4 && parts[0] == "127" && parts.allSatisfy { UInt8($0) != nil }
    }

    /// An emptied query is the default one again.
    public static func jql(_ text: String) -> String {
        text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ? CoreSettings().jiraJql : text
    }

    public static func ticketCount(_ count: Int) -> String { "Finds \(count) \(count == 1 ? "ticket" : "tickets")" }

    /// Core never repeats a token; this keeps it that way on screen if it ever did.
    public static func withoutToken(_ message: String, _ token: String) -> String {
        token.isEmpty ? message : message.replacingOccurrences(of: token, with: "•••")
    }
}

/// What `connectors.connect` is sent. Printing it does not show the token.
public struct ConnectorRequest: Encodable, Equatable, Sendable, CustomStringConvertible, CustomDebugStringConvertible, CustomReflectable {
    public var name: String
    public var token: String?
    public var site: String?
    public var email: String?
    public var unchecked: Bool
    public init(name: String, token: String?, site: String?, email: String?, unchecked: Bool) {
        self.name = name; self.token = token; self.site = site; self.email = email; self.unchecked = unchecked
    }
    public var description: String { "ConnectorRequest(\(name))" }
    public var debugDescription: String { description }
    public var customMirror: Mirror { Mirror(self, children: ["name": name, "unchecked": unchecked]) }
}

/// What is typed into the one form of all services. Printing it does not show the token.
public struct ConnectorForm: Equatable, Sendable, CustomStringConvertible, CustomDebugStringConvertible, CustomReflectable {
    public enum Mode: Sendable { case connect, edit, replace }
    public let service: ConnectorService
    public let mode: Mode
    public private(set) var hasSavedToken: Bool
    /// Yumdrake only: the agents' login, the token fields whose saved token no longer works, and the server Core
    /// holds each saved token for.
    public private(set) var hasSavedAgentsToken: Bool
    private var broken: Set<ConnectorField>
    private var savedAt: [ConnectorField: String] = [:]
    /// The token fields whose saved token Core does not send: it has to be entered again.
    private var unsent: Set<ConnectorField>
    /// The logins Core has taken a token of while this form was open.
    private var takenHere: Set<ConnectorField> = []
    public static let enterAgainWords = "Enter this token again for the new server"
    /// false: an older Core, which saves without asking the service.
    public let checks: Bool
    public var site = "" {
        didSet {
            // More than one character at once is a paste; typing "https://team" is left alone until the field is left.
            guard site != oldValue, site.count - oldValue.count > 1, site.contains("/") else { return }
            normalizeSite()
        }
    }
    public var email = "" { didSet { let kept = ConnectorInput.token(email); if kept != email { email = kept } } }
    public var token = "" { didSet { let kept = ConnectorInput.token(token); if kept != token { token = kept } } }
    public var agentsToken = "" { didSet { let kept = ConnectorInput.token(agentsToken); if kept != agentsToken { agentsToken = kept } } }

    public init(_ service: ConnectorService, mode: Mode, hasSavedToken: Bool, hasSavedAgentsToken: Bool = false,
                broken: Set<ConnectorField> = [], unsent: Set<ConnectorField> = [], savedSite: String = "", checks: Bool = true) {
        self.service = service; self.mode = mode; self.hasSavedToken = hasSavedToken; self.checks = checks
        self.hasSavedAgentsToken = hasSavedAgentsToken; self.broken = broken; self.unsent = unsent
        let server = ConnectorInput.server(savedSite)
        if hasSavedToken { savedAt[.token] = server }
        if hasSavedAgentsToken { savedAt[.agentsToken] = server }
    }

    private var keepsSavedToken: Bool { mode == .edit && hasSavedToken }

    private func hasSaved(_ field: ConnectorField) -> Bool { field == .token ? hasSavedToken : hasSavedAgentsToken }
    /// Core ties a saved token to the server it was given for.
    private func moved(_ field: ConnectorField) -> Bool {
        savedAt[field].map { $0 != ConnectorInput.server(site) } ?? false
    }
    /// Core has taken a login's token for this server.
    mutating func took(_ request: ConnectorRequest) {
        let field: ConnectorField = request.name == ConnectorService.yumdrakeAgents.rawValue ? .agentsToken : .token
        if field == .token { hasSavedToken = true } else { hasSavedAgentsToken = true }
        broken.remove(field)
        takenHere.insert(field)
        unsent.remove(field)
        savedAt[field] = request.site.flatMap(ConnectorInput.server)
    }
    /// A saved login whose token is not typed again for the new server.
    public var missingAtNewServer: ConnectorField? {
        [.token, .agentsToken].first { moved($0) && isEmpty($0) }
    }

    private func isEmpty(_ field: ConnectorField) -> Bool {
        switch field {
        case .site: return service.isYumdrake ? site.trimmingCharacters(in: .whitespaces).isEmpty : ConnectorInput.site(site).isEmpty
        case .email: return email.isEmpty
        case .token: return token.isEmpty
        case .agentsToken: return agentsToken.isEmpty
        }
    }

    public var firstEmptyField: ConnectorField? {
        guard service.isYumdrake else { return service.fields.first(where: isEmpty) }
        if isEmpty(.site) { return .site }
        let pressed: ConnectorField = service == .yumdrakeAgents ? .agentsToken : .token
        return isEmpty(pressed) ? pressed : nil
    }
    public var canSubmit: Bool {
        guard service.isYumdrake else { return service.fields.allSatisfy { !isEmpty($0) || ($0 == .token && keepsSavedToken) } }
        let pressed: ConnectorField = service == .yumdrakeAgents ? .agentsToken : .token
        // The clicked login needs its token unless it is saved; a new server needs one to be typed at all.
        return !isEmpty(.site) && (!isEmpty(pressed) || ((mode == .edit || takenHere.contains(pressed)) && hasSaved(pressed)))
            && !(missingAtNewServer != nil && token.isEmpty && agentsToken.isEmpty)
            && unsent.allSatisfy { !isEmpty($0) }
    }

    /// Where a token is made: for Yumdrake a page of the server, once the address is one.
    public var tokenPage: URL? {
        guard service.isYumdrake else { return service.tokenPage }
        return ConnectorInput.server(site).flatMap { URL(string: "\($0)/cli") }
    }

    /// What is said under a token field of Yumdrake.
    public func hint(for field: ConnectorField) -> String? {
        if moved(field) || unsent.contains(field) { return Self.enterAgainWords }
        if hasSaved(field) && !broken.contains(field) && !(mode == .replace && !takenHere.contains(field) && field == (service == .yumdrakeAgents ? .agentsToken : .token)) {
            return "Leave empty to keep the present token"
        }
        // A form opened for the agents' login requires their token.
        return field == .agentsToken && !hasSaved(field) && service != .yumdrakeAgents ? "Optional" : nil
    }

    /// The field an error of one call belongs to.
    public func field(of sent: String, login: String) -> ConnectorField {
        let field = service.field(of: sent)
        return field == .token && login == ConnectorService.yumdrakeAgents.rawValue ? .agentsToken : field
    }

    public var title: String {
        switch mode {
        case .connect: return "Connect \(service.title)"
        case .edit: return "Edit \(service.title)"
        case .replace: return "Replace the \(service.title) token"
        }
    }
    public var submitTitle: String { checks ? "Check and save" : "Save" }
    public var tokenHint: String? { keepsSavedToken ? "Leave empty to keep the present token" : nil }

    public mutating func normalizeSite() {
        // An address that is none stays as typed, to be seen and corrected.
        let clean = service.isYumdrake ? ConnectorInput.server(site) ?? site : ConnectorInput.site(site)
        if clean != site { site = clean }
    }

    /// What Save sends, in this order: Yumdrake's two logins are two calls, the owner's first. Those with a typed
    /// token; with none typed, the saved ones are checked again.
    public func requests(unchecked: Bool) -> [ConnectorRequest] {
        guard service.isYumdrake else { return [request(unchecked: unchecked)] }
        guard let server = ConnectorInput.server(site) else { return [] }
        let typedAny = !token.isEmpty || !agentsToken.isEmpty
        return [(ConnectorService.yumdrake, token, ConnectorField.token), (.yumdrakeAgents, agentsToken, .agentsToken)].compactMap { login, typed, field in
            guard typedAny ? !typed.isEmpty : hasSaved(field) && !moved(field) else { return nil }
            return ConnectorRequest(name: login.rawValue, token: typed.isEmpty ? nil : typed, site: server, email: nil, unchecked: unchecked)
        }
    }

    /// Without what was typed as a token, the longer first in case one holds the other.
    func masked(_ message: String) -> String {
        [token, agentsToken].sorted { $0.count > $1.count }.reduce(message, ConnectorInput.withoutToken)
    }

    public func request(unchecked: Bool) -> ConnectorRequest {
        let jira = service == .jira
        return ConnectorRequest(name: service.rawValue, token: token.isEmpty ? nil : token,
                                site: jira ? ConnectorInput.site(site) : nil, email: jira ? email : nil, unchecked: unchecked)
    }

    public var description: String { "ConnectorForm(\(service.rawValue))" }
    public var debugDescription: String { description }
    public var customMirror: Mirror { Mirror(self, children: ["service": service, "mode": mode, "site": site, "email": email]) }
}

/// A source that is on and needs the owner: a row at the top of the Inbox.
public struct SourceProblem: Equatable, Sendable, Identifiable {
    public var service: ConnectorService
    public var words: String
    public var id: String { service.rawValue }
    public var button: String { "Open \(service.title) settings" }
    /// The words of most states begin with the service; the others are prefixed with it.
    public var line: String { words.hasPrefix("\(service.title) ") ? words : "\(service.title): \(words)" }

    public static func all(_ connectors: [ConnectorStatus], enabled: [SourceKind], now: Date = Date(), timeZone: TimeZone = .current) -> [SourceProblem] {
        ConnectorService.allCases.compactMap { service in
            guard let source = service.source, enabled.contains(source),
                  let status = connectors.first(where: { $0.name == service.rawValue }) else { return nil }
            switch status.state {
            // Without `view_logs` Yumdrake's Inbox works all the same: its card says it.
            case .incomplete where service == .yumdrake && status.missing == ["view_logs"]:
                return nil
            case .refused, .incomplete:
                return SourceProblem(service: service, words: ConnectorCard(service, status, now: now, timeZone: timeZone).words)
            // Signed in, and something is still wrong: Jira does not accept the query.
            case .connected where service == .jira:
                return ConnectorCard(service, status, now: now, timeZone: timeZone).note.map { SourceProblem(service: service, words: $0) }
            default:
                return nil
            }
        }
    }
}

/// The colours of the state words and shapes, as sRGB numbers, so that every client can use and check them.
public enum ConnectorPalette {
    public struct Ink: Sendable {
        public let name: String
        public let light: Int
        public let dark: Int
    }
    public static let ok = Ink(name: "ok", light: 0x1C6B30, dark: 0x6FD68A)
    public static let problem = Ink(name: "problem", light: 0xA23B00, dark: 0xFFA14D)
    public static let quiet = Ink(name: "quiet", light: 0x55555A, dark: 0xBDBDC2)
    public static let inks = [ok, problem, quiet]
    public static let lightBackgrounds = [0xFFFFFF, 0xECECEC]
    public static let darkBackgrounds = [0x1E1E1E, 0x323232]

    /// The contrast ratio of WCAG 2.
    public static func contrast(_ a: Int, _ b: Int) -> Double {
        func luminance(_ rgb: Int) -> Double {
            func channel(_ shift: Int) -> Double {
                let c = Double(rgb >> shift & 0xFF) / 255
                return c <= 0.04045 ? c / 12.92 : pow((c + 0.055) / 1.055, 2.4)
            }
            return 0.2126 * channel(16) + 0.7152 * channel(8) + 0.0722 * channel(0)
        }
        let (x, y) = (luminance(a), luminance(b))
        return (max(x, y) + 0.05) / (min(x, y) + 0.05)
    }
}

extension CoreSettings {
    private var object: [String: JSONValue] {
        guard case .object(let o)? = try? JSONValue(encoding: self) else { return [:] }
        return o
    }

    /// The keys whose values differ from `base`, as `settings.save` takes them. Core keeps every key it is not sent,
    /// so a value changed elsewhere since (the site of a connect) is not put back.
    public func changes(from base: CoreSettings) -> [String: JSONValue] {
        let before = base.object
        return object.filter { before[$0.key] != $0.value }
    }

    /// This draft, made from `old`, moved onto `new`: what the owner edited stays, the rest is what is stored now.
    public func rebased(from old: CoreSettings, onto new: CoreSettings) -> CoreSettings {
        var merged = new.object.merging(changes(from: old)) { $1 }
        // Each source on its own: connecting turns one on while the owner may have changed another.
        let sources = SourceKind.allCases.filter {
            let (mine, was) = (enabledSources.contains($0), old.enabledSources.contains($0))
            return mine == was ? new.enabledSources.contains($0) : mine
        }
        let ordered = new.enabledSources.filter(sources.contains) + sources.filter { !new.enabledSources.contains($0) }
        merged["enabled_sources"] = .array((ordered.map(\.rawValue) + new.unknownSources).map(JSONValue.string))
        // AWS is one object with much in it: what was edited goes into what is stored, field by field.
        if aws != old.aws, let value = try? JSONValue(encoding: (aws ?? AwsSettings()).rebased(from: old.aws ?? AwsSettings(), onto: new.aws ?? AwsSettings())) {
            merged["aws"] = value
        }
        // Telemetry too: a draft of one name must not put `on` back.
        if telemetry != old.telemetry, let value = try? JSONValue(encoding: (telemetry ?? TelemetrySettings()).rebased(from: old.telemetry ?? TelemetrySettings(), onto: new.telemetry ?? TelemetrySettings())) {
            merged["telemetry"] = value
        }
        // Switching at a limit: the switch and the order are edited apart, so each is kept only where this draft changed it.
        if onLimit != old.onLimit {
            let base = new.onLimit ?? OnLimit.shipped
            var edited = base
            if onLimit?.on != old.onLimit?.on { edited.on = onLimit?.on ?? base.on }
            if onLimit?.order != old.onLimit?.order { edited.order = onLimit?.order ?? base.order }
            if let value = try? JSONValue(encoding: edited) { merged["on_limit"] = value }
        }
        guard let data = try? CoreJSON.encoder.encode(JSONValue.object(merged)),
              let result = try? CoreJSON.decoder.decode(CoreSettings.self, from: data) else { return self }
        return result
    }
}
