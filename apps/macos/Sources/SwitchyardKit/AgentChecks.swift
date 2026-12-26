import Foundation

/// One program of a `hosts.check` answer: `{agent, found, path?, version?, logged_in?, problem?, providers?, too_old?}`.
public struct CliCheck: Codable, Sendable, Equatable {
    public var agent: AgentKind
    public var found: Bool
    public var path: String?
    public var version: String?
    public var loggedIn: Bool?
    public var problem: String?
    /// The providers that are connected, by name only. Nil when Core did not say; empty when none is stored.
    public var providers: [String]?
    public var tooOld: Bool?

    public init(agent: AgentKind, found: Bool, path: String? = nil, version: String? = nil, loggedIn: Bool? = nil,
                problem: String? = nil, providers: [String]? = nil, tooOld: Bool? = nil) {
        self.agent = agent; self.found = found; self.path = path; self.version = version; self.loggedIn = loggedIn
        self.problem = problem; self.providers = providers; self.tooOld = tooOld
    }

    private enum CodingKeys: String, CodingKey {
        case agent, found, path, version, problem, providers
        case loggedIn = "logged_in", tooOld = "too_old"
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        self.init(agent: try c.decode(AgentKind.self, forKey: .agent), found: try c.decodeIfPresent(Bool.self, forKey: .found) ?? false,
                  path: try c.decodeIfPresent(String.self, forKey: .path), version: try c.decodeIfPresent(String.self, forKey: .version),
                  loggedIn: try c.decodeIfPresent(Bool.self, forKey: .loggedIn), problem: try c.decodeIfPresent(String.self, forKey: .problem),
                  providers: try c.decodeIfPresent([String].self, forKey: .providers), tooOld: try c.decodeIfPresent(Bool.self, forKey: .tooOld))
    }
}

/// The answer of `hosts.check`. A program that cannot be read is dropped, as a row of the kinds is.
public struct HostCheck: Decodable, Sendable, Equatable {
    public var host: String
    public var connected: Bool
    public var clis: [CliCheck]

    public init(host: String, connected: Bool, clis: [CliCheck]) {
        self.host = host; self.connected = connected; self.clis = clis
    }

    private enum CodingKeys: String, CodingKey { case host, connected, clis }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        self.init(host: try c.decode(String.self, forKey: .host), connected: try c.decodeIfPresent(Bool.self, forKey: .connected) ?? false,
                  clis: (try c.decodeIfPresent([Lossy<CliCheck>].self, forKey: .clis) ?? []).compactMap(\.value))
    }
}

/// What the Settings row of a program says about its check. Words are Core's, or the table's where Core sends a flag.
public struct AgentCheckView: Equatable, Sendable {
    public static let openCodeLoginCommand = "opencode auth login"

    public var path: String?
    public var version: String?
    /// "2 providers connected: anthropic, openrouter", or the sentence for an empty list. Nil when Core did not say.
    public var providers: String?
    /// A command the owner can copy, when there is a step to take.
    public var command: String?
    /// Core's problem as it was written, or the sentence for a version Switchyard does not support.
    public var problem: String?

    public init(cli: CliCheck, name: String) {
        path = cli.path
        version = cli.version
        problem = cli.problem ?? (cli.tooOld == true ? "This is \(name) 1. Switchyard needs \(name) 2." : nil)
        guard cli.tooOld != true, let list = cli.providers else { return }
        if list.isEmpty {
            providers = "No stored login. Providers in your \(name) configuration are not listed."
            command = cli.agent == .openCode ? Self.openCodeLoginCommand : nil
        } else {
            providers = "\(list.count) provider\(list.count == 1 ? "" : "s") connected: \(list.joined(separator: ", "))"
        }
    }
}

/// One row of a host's check, one for each kind of the table. A kind the host did not answer about asks for an update.
public struct HostCheckRow: Equatable, Sendable {
    public static let updateSentence = "Update Switchyard on this computer"

    public var agent: AgentKind
    public var name: String
    public var answered: Bool
    public var text: String

    public static func rows(for check: HostCheck, kinds: AgentKinds) -> [HostCheckRow] {
        kinds.offered(keeping: nil).map { agent in
            let name = kinds.name(of: agent)
            guard let cli = check.clis.first(where: { $0.agent == agent }) else {
                return HostCheckRow(agent: agent, name: name, answered: false, text: updateSentence)
            }
            let problem = cli.problem.map { " \($0)" } ?? ""
            if !cli.found { return HostCheckRow(agent: agent, name: name, answered: true, text: "Not found.\(problem)") }
            let found = [cli.path, cli.version].compactMap { $0 }.joined(separator: ", ")
            return HostCheckRow(agent: agent, name: name, answered: true, text: (found.isEmpty ? "Found" : found) + problem)
        }
    }
}
