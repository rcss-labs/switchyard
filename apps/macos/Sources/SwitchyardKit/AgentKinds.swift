import Foundation

/// The kind of agent a session runs, by Core's word for it (docs/api.md, "Agent kinds"). Any word is kept:
/// a kind this app does not know is still listed, opened and continued, under the name Core's table gives it.
public struct AgentKind: RawRepresentable, Codable, Sendable, Hashable {
    public let rawValue: String

    public init?(rawValue: String) {
        guard !rawValue.isEmpty else { return nil }
        self.rawValue = rawValue
    }

    private init(word: String) { rawValue = word }

    public init(from decoder: Decoder) throws {
        let word = try decoder.singleValueContainer().decode(String.self)
        guard let kind = AgentKind(rawValue: word) else {
            throw DecodingError.dataCorrupted(.init(codingPath: decoder.codingPath, debugDescription: "an agent kind needs a word"))
        }
        self = kind
    }

    public func encode(to encoder: Encoder) throws {
        var container = encoder.singleValueContainer()
        try container.encode(rawValue)
    }

    public static let claude = AgentKind(word: "claude")
    public static let codex = AgentKind(word: "codex")
    public static let openCode = AgentKind(word: "opencode")

    /// The name before the table of Core is read; a kind the table does not name is shown by its word.
    public var label: String { ["claude": "Claude Code", "codex": "Codex", "opencode": "OpenCode"][rawValue] ?? rawValue }
}

/// How an answer reaches the agent: `hook`, `api` or `keys`. A word this app does not know is `unknown`: nothing is offered for it.
public enum AnswerWay: Sendable, Equatable {
    case hook, api, keys, unknown

    init(word: String) {
        switch word {
        case "hook": self = .hook
        case "api": self = .api
        case "keys": self = .keys
        default: self = .unknown
        }
    }
}

/// The words of a permission's two answers.
public struct PermissionWords: Equatable, Sendable {
    public let yes: String
    public let no: String

    public init(yes: String, no: String) {
        self.yes = yes
        self.no = no
    }
}

/// What a kind can do. A word of an ability this app does not know is kept as it is.
public struct AgentAbilities: Codable, Sendable, Equatable {
    public var answers: String
    public var steps: Bool
    public var limits: Bool
    public var search: Bool
    public var readsKnown: Bool
    public var remoteControl: Bool
    public var shortQuestions: Bool
    public var skills: Bool
    public var instructions: String

    public init(answers: String = "", steps: Bool = false, limits: Bool = false, search: Bool = false, readsKnown: Bool = false,
                remoteControl: Bool = false, shortQuestions: Bool = false, skills: Bool = false, instructions: String = "") {
        self.answers = answers; self.steps = steps; self.limits = limits; self.search = search; self.readsKnown = readsKnown
        self.remoteControl = remoteControl; self.shortQuestions = shortQuestions; self.skills = skills; self.instructions = instructions
    }

    private enum CodingKeys: String, CodingKey {
        case answers, steps, limits, search, skills, instructions
        case readsKnown = "reads_known", remoteControl = "remote_control", shortQuestions = "short_questions"
    }

    /// A missing or unreadable ability is off, so one bad value does not cost the whole kind.
    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        self.init(answers: (try? c.decodeIfPresent(String.self, forKey: .answers)) ?? "",
                  steps: (try? c.decodeIfPresent(Bool.self, forKey: .steps)) == true,
                  limits: (try? c.decodeIfPresent(Bool.self, forKey: .limits)) == true,
                  search: (try? c.decodeIfPresent(Bool.self, forKey: .search)) == true,
                  readsKnown: (try? c.decodeIfPresent(Bool.self, forKey: .readsKnown)) == true,
                  remoteControl: (try? c.decodeIfPresent(Bool.self, forKey: .remoteControl)) == true,
                  shortQuestions: (try? c.decodeIfPresent(Bool.self, forKey: .shortQuestions)) == true,
                  skills: (try? c.decodeIfPresent(Bool.self, forKey: .skills)) == true,
                  instructions: (try? c.decodeIfPresent(String.self, forKey: .instructions)) ?? "")
    }
}

/// One row of `agents.kinds`: a kind of agent Core knows.
public struct AgentKindInfo: Codable, Sendable, Equatable {
    public var wire: AgentKind
    public var name: String
    public var program: String
    public var rulesFile: String
    public var home: String
    public var abilities: AgentAbilities
    /// A sentence for the owner when agents of this kind act without asking by default; nil when there is none.
    public var asksLess: String?

    public init(wire: AgentKind, name: String, program: String = "", rulesFile: String = "", home: String = "", abilities: AgentAbilities = AgentAbilities(),
                asksLess: String? = nil) {
        self.wire = wire; self.name = name; self.program = program; self.rulesFile = rulesFile; self.home = home; self.abilities = abilities
        self.asksLess = asksLess
    }

    private enum CodingKeys: String, CodingKey {
        case wire, name, program, home, abilities
        case rulesFile = "rules_file", asksLess = "asks_less"
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        self.init(wire: try c.decode(AgentKind.self, forKey: .wire), name: try c.decode(String.self, forKey: .name),
                  program: try c.decodeIfPresent(String.self, forKey: .program) ?? "",
                  rulesFile: try c.decodeIfPresent(String.self, forKey: .rulesFile) ?? "",
                  home: try c.decodeIfPresent(String.self, forKey: .home) ?? "",
                  abilities: try c.decodeIfPresent(AgentAbilities.self, forKey: .abilities) ?? AgentAbilities(),
                  asksLess: (try? c.decodeIfPresent(String.self, forKey: .asksLess)) ?? nil)
    }
}

/// The table of `agents.kinds`, in the order to show the kinds. Rows that cannot be read are dropped.
public struct AgentKinds: Decodable, Sendable, Equatable {
    public private(set) var rows: [AgentKindInfo]

    public init(rows: [AgentKindInfo]) { self.rows = rows }

    /// The two kinds an older Core knows: Claude Code and Codex.
    public static let builtIn = AgentKinds(rows: [
        AgentKindInfo(wire: .claude, name: "Claude Code", program: "claude", rulesFile: "CLAUDE.md", home: "~/.claude",
                      abilities: AgentAbilities(answers: "hook", steps: true, limits: true, search: true, readsKnown: true,
                                                remoteControl: true, shortQuestions: true, skills: true, instructions: "system_prompt")),
        AgentKindInfo(wire: .codex, name: "Codex", program: "codex", rulesFile: "AGENTS.md", home: "~/.codex",
                      abilities: AgentAbilities(answers: "keys", steps: true, limits: true, search: true, shortQuestions: true,
                                                skills: true, instructions: "config")),
    ])

    /// Shown by a kind the table does not name, and for a session the table does not know.
    public static let answerInTerminal = "Answer it in its terminal."
    /// The first OpenCode agent says this once.
    public static let openCodeAsksLess = "OpenCode runs commands and edits files without asking, unless your OpenCode configuration says otherwise."

    private static let openCodeWord = "opencode"

    private enum CodingKeys: String, CodingKey { case kinds }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        rows = (try c.decodeIfPresent([Lossy<AgentKindInfo>].self, forKey: .kinds) ?? []).compactMap(\.value)
    }

    public func info(_ kind: AgentKind) -> AgentKindInfo? { rows.first { $0.wire == kind } }

    public func name(of kind: AgentKind) -> String { info(kind)?.name ?? kind.rawValue }

    public func answerWay(of kind: AgentKind) -> AnswerWay { info(kind).map { AnswerWay(word: $0.abilities.answers) } ?? .unknown }

    /// The kinds a form offers, in the table's order; `current` stays offered even when the table does not list it.
    public func offered(keeping current: AgentKind?) -> [AgentKind] {
        var kinds = (rows.isEmpty ? AgentKinds.builtIn.rows : rows).map(\.wire)
        if let current, !kinds.contains(current) { kinds.append(current) }
        return kinds
    }

    /// Under the start form, for what the kind cannot do.
    public func startNotes(for kind: AgentKind) -> [String] {
        guard let info = info(kind) else { return [] }
        var notes: [String] = []
        if kind.rawValue == Self.openCodeWord { notes.append("\(info.name) uses its own default model.") }
        let missing = [("limits", info.abilities.limits), ("search", info.abilities.search), ("steps", info.abilities.steps)]
            .filter { !$0.1 }.map(\.0)
        if !missing.isEmpty { notes.append("Not yet for \(info.name): \(missing.joined(separator: ", ")).") }
        return notes
    }

    /// The notice of an OpenCode agent's first start: once, so `alreadyShown` is the app's own record.
    public func firstStartNotice(for kind: AgentKind, alreadyShown: Bool) -> String? {
        kind.rawValue == Self.openCodeWord && !alreadyShown ? AgentKinds.openCodeAsksLess : nil
    }

    /// The first line of the Rules tab: the file the kind reads, as its `rules_file` names it.
    public func rulesIntro(for kind: AgentKind) -> String {
        let name = name(of: kind)
        guard let file = info(kind)?.rulesFile, !file.isEmpty else {
            return "Global, then repo, then folder. \(name) reads the rules file of its own; the other tool's file is alongside so drift is easy to see."
        }
        return "Global, then repo, then folder. \(name) reads \(file); the other tool's file is alongside so drift is easy to see."
    }

    /// The name a sentence uses for a kind: "Claude" and "Codex" as they always were, else the table's name.
    public func shortName(of kind: AgentKind) -> String {
        switch kind {
        case .claude: "Claude"
        case .codex: "Codex"
        default: name(of: kind)
        }
    }

    /// The tool a draft is written by: the default agent when it asks short questions, else Claude (what Core falls back to).
    public func drafterName(defaultAgent: AgentKind?) -> String {
        let kind = defaultAgent ?? .claude
        guard info(kind)?.abilities.shortQuestions == true else { return shortName(of: .claude) }
        return shortName(of: kind)
    }

    /// The two columns of the Rules tab: the kind's own files (its agent is the kind, or the file is the kind's rules_file)
    /// and the others, which are named by their file names.
    public func rulesColumns(_ files: [RuleFile], for kind: AgentKind) -> (own: [RuleFile], other: [RuleFile], otherTitle: String) {
        let rulesFile = info(kind)?.rulesFile ?? ""
        func isOwn(_ file: RuleFile) -> Bool { file.agent == kind || (!rulesFile.isEmpty && Self.fileName(file.path) == rulesFile) }
        let own = files.filter(isOwn)
        let other = files.filter { !isOwn($0) }
        let names = Set(other.map { Self.fileName($0.path) }).sorted()
        return (own, other, names.isEmpty ? "Other rules file" : names.joined(separator: ", "))
    }

    private static func fileName(_ path: String) -> String { path.split(separator: "/").last.map(String.init) ?? path }

    public func offersRemoteControl(_ kind: AgentKind) -> Bool { info(kind)?.abilities.remoteControl == true }

    /// OpenCode gets its first message from Switchyard, and no pictures come with it.
    public func offersPictures(_ kind: AgentKind) -> Bool { kind.rawValue != Self.openCodeWord }

    /// The words of a permission's answers: Yes and No, whichever way the answer goes. Nil when the way is unknown.
    public func permissionWords(for kind: AgentKind) -> PermissionWords? {
        switch answerWay(of: kind) {
        case .api, .hook, .keys: PermissionWords(yes: "Yes", no: "No")
        case .unknown: nil
        }
    }

    /// Whether a typed answer reaches the agent. An API takes yes and no only.
    public func typesAnswers(_ kind: AgentKind) -> Bool {
        let way = answerWay(of: kind)
        return way == .hook || way == .keys
    }
}

extension Session {
    /// What a banner says about an agent that has not failed and is not interrupted: Core's reason, as written
    /// (docs/api.md, "blind in the app"). Nil otherwise: a failed agent has its own block.
    public var bannerReason: String? {
        guard state == .running || state == .waitingOnMe, waitingReason != .interrupted, let failureReason, !failureReason.isEmpty else { return nil }
        return failureReason
    }
}
