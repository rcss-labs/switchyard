import Foundation

// Connecting Jira, GitHub, Slack and 1Password: the words, buttons and rules, without any screen.
// docs/superpowers/specs/2026-12-23-connectors-design.md. GNOME and KDE follow these and their tests.

public enum ConnectorService: String, CaseIterable, Identifiable, Sendable {
    case jira, github, slack, onepassword
    public var id: String { rawValue }
    public var title: String {
        switch self {
        case .jira: return "Jira"
        case .github: return "GitHub"
        case .slack: return "Slack"
        case .onepassword: return "1Password"
        }
    }
    /// The Inbox source it feeds; 1Password feeds none.
    public var source: SourceKind? { SourceKind(rawValue: rawValue) }
    /// What the form asks for, in this order.
    public var fields: [ConnectorField] { self == .jira ? [.site, .email, .token] : [.token] }
    /// The field an error of Core belongs to. One that this form does not have is about the token.
    public func field(of sent: String) -> ConnectorField {
        ConnectorField(rawValue: sent).flatMap { fields.contains($0) ? $0 : nil } ?? .token
    }

    /// Where the token is made.
    public var tokenPage: URL {
        switch self {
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
        case .onepassword: return "How to create a service account"
        }
    }

    public var permissions: String {
        switch self {
        case .jira: return "Choose \"Create API token\", not the one with scopes. It can do what your account can."
        case .github: return "Needs the repo scope."
        case .slack: return "Needs reactions:read, users:read, the four history scopes (channels, groups, im, mpim) and chat:write; channels:read, groups:read, im:read and mpim:read add channel names. Choose \"Install to workspace\", then copy the User OAuth Token."
        case .onepassword: return "A service account that may read the vaults your credentials are in."
        }
    }
}

public enum ConnectorField: String, Sendable, CaseIterable { case site, email, token }

public enum ConnectorState: String, Codable, Sendable, CaseIterable {
    case notSet = "not_set", connected, refused, incomplete, unreachable, unchecked

    /// A state of a newer Core says nothing about whether it works.
    public init(from decoder: Decoder) throws {
        let raw = try decoder.singleValueContainer().decode(String.self)
        self = ConnectorState(rawValue: raw) ?? .unchecked
    }
}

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
    public var id: String { name }
    enum CodingKeys: String, CodingKey {
        case name, configured = "is_set", state, account, place, problem, missing, checkedAt = "checked_at", workedAt = "worked_at"
    }
    public init(name: String, configured: Bool, state: ConnectorState? = nil, account: String? = nil, place: String? = nil,
                problem: String? = nil, missing: [String] = [], checkedAt: Date? = nil, workedAt: Date? = nil) {
        self.name = name; self.configured = configured; self.state = state; self.account = account; self.place = place
        self.problem = problem; self.missing = missing; self.checkedAt = checkedAt; self.workedAt = workedAt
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
    }
}

public enum ConnectorCardAction: Sendable, Equatable {
    case connect, edit, disconnect, replaceToken, checkAgain, checkNow
    public var title: String {
        switch self {
        case .connect: return "Connect…"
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

    public init(_ service: ConnectorService, _ status: ConnectorStatus, now: Date = Date(), timeZone: TimeZone = .current) {
        // No state: an older Core, which knows only whether a token is there.
        switch status.state ?? (status.configured ? .unchecked : .notSet) {
        case .notSet:
            (shape, words, actions) = (.empty, "Not connected", [.connect])
        case .connected:
            var text = "Connected"
            if let account = status.account, !account.isEmpty { text += " as \(account)" }
            if let place = status.place, !place.isEmpty { text += " · \(place)" }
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
    public let hasSavedToken: Bool
    /// false: an older Core, which saves without asking the service.
    public let checks: Bool
    public var site = "" {
        didSet {
            // More than one character at once is a paste; typing "https://team" is left alone until the field is left.
            guard site != oldValue, site.count - oldValue.count > 1, site.contains("/") else { return }
            site = ConnectorInput.site(site)
        }
    }
    public var email = "" { didSet { let kept = ConnectorInput.token(email); if kept != email { email = kept } } }
    public var token = "" { didSet { let kept = ConnectorInput.token(token); if kept != token { token = kept } } }

    public init(_ service: ConnectorService, mode: Mode, hasSavedToken: Bool, checks: Bool = true) {
        self.service = service; self.mode = mode; self.hasSavedToken = hasSavedToken; self.checks = checks
    }

    private var keepsSavedToken: Bool { mode == .edit && hasSavedToken }

    private func isEmpty(_ field: ConnectorField) -> Bool {
        switch field {
        case .site: return ConnectorInput.site(site).isEmpty
        case .email: return email.isEmpty
        case .token: return token.isEmpty
        }
    }

    public var firstEmptyField: ConnectorField? { service.fields.first(where: isEmpty) }
    public var canSubmit: Bool { service.fields.allSatisfy { !isEmpty($0) || ($0 == .token && keepsSavedToken) } }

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
        let host = ConnectorInput.site(site)
        if host != site { site = host }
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
        merged["enabled_sources"] = .array(ordered.map { .string($0.rawValue) })
        guard let data = try? CoreJSON.encoder.encode(JSONValue.object(merged)),
              let result = try? CoreJSON.decoder.decode(CoreSettings.self, from: data) else { return self }
        return result
    }
}
