import Foundation

// The AWS source (docs/api.md, "AWS" and "AWS items"): what Core answers, the saved object and the words, without
// any screen. GNOME and KDE follow the same words.

/// One entry of `aws.profiles`.
public struct AwsProfile: Codable, Sendable, Equatable, Hashable, Identifiable {
    public var name: String
    public var accountId: String
    public var region: String?
    public var on: Bool
    public var sameAs: String?
    public var problem: String?
    /// What the owner runs, sent only for an expired login.
    public var command: String?
    public var id: String { name }
    enum CodingKeys: String, CodingKey { case name, accountId = "account_id", region, on, sameAs = "same_as", problem, command }
    public init(name: String, accountId: String, region: String? = nil, on: Bool, sameAs: String? = nil, problem: String? = nil, command: String? = nil) {
        self.name = name; self.accountId = accountId; self.region = region; self.on = on
        self.sameAs = sameAs; self.problem = problem; self.command = command
    }
}

public struct AwsProfiles: Codable, Sendable, Equatable {
    public var profiles: [AwsProfile]
    public var regions: [String]
    public var roundSeconds: Int
    public var nextCostCheck: Date?
    public var costPerMonthUsd: Double
    enum CodingKeys: String, CodingKey {
        case profiles, regions, roundSeconds = "round_seconds", nextCostCheck = "next_cost_check", costPerMonthUsd = "cost_per_month_usd"
    }
    public init(profiles: [AwsProfile], regions: [String] = [], roundSeconds: Int = 120, nextCostCheck: Date? = nil, costPerMonthUsd: Double = 0) {
        self.profiles = profiles; self.regions = regions; self.roundSeconds = roundSeconds
        self.nextCostCheck = nextCostCheck; self.costPerMonthUsd = costPerMonthUsd
    }
    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: CodingKeys.self)
        profiles = try c.decode([AwsProfile].self, forKey: .profiles)
        regions = try c.decodeIfPresent([String].self, forKey: .regions) ?? []
        roundSeconds = try c.decodeIfPresent(Int.self, forKey: .roundSeconds) ?? 120
        nextCostCheck = try c.decodeIfPresent(Date.self, forKey: .nextCostCheck)
        costPerMonthUsd = try c.decodeIfPresent(Double.self, forKey: .costPerMonthUsd) ?? 0
    }
}

/// `Settings.aws`. `settings.save` replaces it whole, so it is kept as it came, with what this app does not know,
/// and only what the owner changes is written into it.
public struct AwsSettings: Codable, Sendable, Equatable, Hashable {
    private var fields: [String: JSONValue]

    private static let defaults: [String: JSONValue] = [
        "regions": [], "alarms": true, "tag_key": "", "tag_value": "", "costs": true,
        "cost_profiles": [], "cost_min_usd": 5, "profiles": [],
    ]
    public init() { fields = Self.defaults }
    public init(from d: Decoder) throws {
        fields = Self.defaults.merging(try d.singleValueContainer().decode([String: JSONValue].self)) { $1 }
    }
    public func encode(to e: Encoder) throws {
        var c = e.singleValueContainer()
        try c.encode(fields)
    }

    private func flag(_ key: String) -> Bool { fields[key]?.boolValue ?? true }
    private func text(_ key: String) -> String { fields[key]?.stringValue ?? "" }
    private func list(_ key: String) -> [String] {
        guard case .array(let values)? = fields[key] else { return [] }
        return values.compactMap(\.stringValue)
    }

    public var regions: [String] { get { list("regions") } set { fields["regions"] = .array(newValue.map(JSONValue.string)) } }
    public var alarms: Bool { get { flag("alarms") } set { fields["alarms"] = .bool(newValue) } }
    public var tagKey: String { get { text("tag_key") } set { fields["tag_key"] = .string(newValue) } }
    public var tagValue: String { get { text("tag_value") } set { fields["tag_value"] = .string(newValue) } }
    public var costs: Bool { get { flag("costs") } set { fields["costs"] = .bool(newValue) } }
    public var costProfiles: [String] { get { list("cost_profiles") } set { fields["cost_profiles"] = .array(newValue.map(JSONValue.string)) } }
    public var costMinUsd: Double {
        get { if case .number(let n)? = fields["cost_min_usd"] { n } else { 5 } }
        set { fields["cost_min_usd"] = .number(newValue) }
    }

    // MARK: Profiles

    private var entries: [JSONValue] { if case .array(let a)? = fields["profiles"] { a } else { [] } }
    private func entry(_ name: String) -> JSONValue? { entries.first { $0["name"]?.stringValue == name } }

    /// What the owner chose, by profile.
    public var choices: [String: Bool] {
        Dictionary(entries.compactMap { e in e["name"]?.stringValue.flatMap { name in e["on"]?.boolValue.map { (name, $0) } } }, uniquingKeysWith: { _, b in b })
    }

    private mutating func put(_ name: String, _ value: JSONValue) {
        var all = entries
        if let i = all.firstIndex(where: { $0["name"]?.stringValue == name }) { all[i] = value } else { all.append(value) }
        fields["profiles"] = .array(all)
    }

    private mutating func choose(_ name: String, _ on: Bool) {
        var object: [String: JSONValue] = ["name": .string(name)]
        if case .object(let known)? = entry(name) { object = known }
        object["on"] = .bool(on)
        put(name, .object(object))
    }

    /// The profiles as the card shows them: Core's `on`, except where the owner changed the choice and has not
    /// saved it. The rules below take this list.
    public func shown(_ profiles: [AwsProfile], saved: AwsSettings) -> [AwsProfile] {
        let mine = choices, was = saved.choices
        let changed = mine.filter { was[$0.key] != $0.value }
        return profiles.map { profile in
            var out = profile
            if let choice = changed[profile.name] {
                out.on = choice
            } else if mine[profile.name] == true,
                      profiles.contains(where: { $0.name != profile.name && $0.accountId == profile.accountId && changed[$0.name] == false }) {
                // Saved as on already, and now the one of its account that had its place is switched off.
                out.on = true
            }
            return out
        }
    }

    /// A switch of the card. At most one profile of an account is on, so another one of it goes off.
    public mutating func turn(_ name: String, on: Bool, among profiles: [AwsProfile]) {
        if on, let account = profiles.first(where: { $0.name == name })?.accountId {
            choose(name, true)
            for other in profiles where other.name != name && other.accountId == account && other.on {
                choose(other.name, false)
                // The account is asked for costs under the profile that now stands for it.
                var seen: Set<String> = []
                if costProfiles.contains(other.name) {
                    costProfiles = costProfiles.map { $0 == other.name ? name : $0 }.filter { seen.insert($0).inserted }
                }
            }
        } else {
            choose(name, on)
        }
    }

    /// The profile of the same account that is on, for a profile that is off.
    public func sameAccount(as profile: AwsProfile, among profiles: [AwsProfile]) -> String? {
        guard !profile.on else { return nil }
        return profiles.first { $0.name != profile.name && $0.accountId == profile.accountId && $0.on }?.name
    }

    // MARK: Costs

    /// Whether a profile is asked about costs, when it is on.
    public func asksCosts(_ name: String, among profiles: [AwsProfile]) -> Bool {
        guard let profile = profiles.first(where: { $0.name == name }), profile.on else { return false }
        return costProfiles.isEmpty || costProfiles.contains(name)
    }

    /// Costs are on, and none of the chosen profiles is on.
    public func costsUnchecked(among profiles: [AwsProfile]) -> Bool {
        costs && !profiles.isEmpty && !profiles.contains { asksCosts($0.name, among: profiles) }
    }

    private func listed(among profiles: [AwsProfile]) -> [String] {
        costProfiles.isEmpty ? profiles.filter(\.on).map(\.name) : costProfiles
    }

    /// Not the last of the list: an empty one means all that are on.
    public func canStopAsking(_ name: String, among profiles: [AwsProfile]) -> Bool { listed(among: profiles).contains { $0 != name } }

    public mutating func askCosts(_ name: String, _ ask: Bool, among profiles: [AwsProfile]) {
        var names = listed(among: profiles)
        if ask {
            if !names.contains(name) { names.append(name) }
        } else {
            guard canStopAsking(name, among: profiles) else { return }
            names.removeAll { $0 == name }
        }
        // Exactly all that are on is said with an empty list, which also takes in a profile added later.
        costProfiles = Set(names) == Set(profiles.filter(\.on).map(\.name)) ? [] : names
    }

    /// This draft, made from `old`, moved onto `new`: field by field, and choice by choice for the profiles.
    func rebased(from old: AwsSettings, onto new: AwsSettings) -> AwsSettings {
        var out = new
        for (key, value) in fields where key != "profiles" && value != old.fields[key] { out.fields[key] = value }
        for value in entries {
            guard let name = value["name"]?.stringValue, value != old.entry(name) else { continue }
            out.put(name, value)
        }
        return out
    }
}

/// The amount "From".
public enum AwsAmount {
    public static let refusal = "Enter an amount in US dollars, 0 or more."

    /// Digits with one decimal mark: a point, or the comma of a locale that writes one. A mark before exactly three
    /// digits could also group thousands (1.000, 1,000): it is refused.
    public static func parse(_ text: String, locale: Locale = .current) -> Double? {
        var typed = text.trimmingCharacters(in: .whitespacesAndNewlines)
        if locale.decimalSeparator == "," { typed = typed.replacingOccurrences(of: ",", with: ".") }
        if let mark = typed.lastIndex(where: { $0 == "." || $0 == "," }), typed[typed.index(after: mark)...].count == 3 { return nil }
        guard typed.allSatisfy({ ($0.isASCII && $0.isNumber) || $0 == "." }), typed.contains(where: \.isNumber),
              let amount = Double(typed), amount.isFinite else { return nil }
        return amount
    }

    /// Why the page cannot be saved with what is typed, or nil. nil typed: nothing is being typed.
    public static func whyNotSaved(_ typed: String?, locale: Locale = .current) -> String? {
        typed.flatMap { parse($0, locale: locale) == nil ? refusal : nil }
    }

    /// As it is stored, with the locale's decimal mark: no grouping, no added zeros.
    public static func text(_ amount: Double, locale: Locale = .current) -> String {
        amount == amount.rounded() && abs(amount) < 1e15 ? String(Int(amount))
            : "\(amount)".replacingOccurrences(of: ".", with: locale.decimalSeparator ?? ".")
    }
}

public enum AwsWords {
    public static let profiles = "Profiles"
    public static let regions = "Regions"
    public static let alarms = "Alarms in the Inbox"
    public static let costs = "Unusual costs in the Inbox"
    public static let tag = "Tag"
    public static let value = "Value"
    public static let anyValue = "(any)"
    public static let checkWith = "Check with"
    public static let noneOn = "None of these profiles is on, so costs are not checked."
    public static let regionsHint = "Where alarms are looked for. Separate them with commas. Empty: the regions your profiles name."
    public static let regionsPrompt = "From your profiles"
    public static let noMonitor = "An account without a cost monitor finds nothing."
    public static let from = "From"
    public static let setATag = "Set a tag to see alarms."
    public static let noProfile = "No SSO profile found. Run `aws configure sso`."
    public static let only = "Switchyard only uses your SSO profiles. An agent can do whatever the profile it uses can do."
    public static let management = "If you have a management account with cost monitors, choose only that one."
    public static let monitorTitle = "Set up a cost monitor"
    public static let monitorPage = URL(string: "https://docs.aws.amazon.com/cost-management/latest/userguide/getting-started-ad.html")!
    public static let copyCommand = "Copy command"
    public static let unanswered = "Core did not answer."
    public static let tryAgain = "Try again"

    public static func sameAccount(_ name: String) -> String { "Same account as \(name)" }

    public static func checked(roundSeconds: Int) -> String {
        let minutes = Int((Double(roundSeconds) / 60).rounded())
        return "Checked about every \(minutes) \(minutes == 1 ? "minute" : "minutes")"
    }

    /// Both values are Core's.
    public static func costs(perMonth: Double, next: Date?, now: Date = Date(), timeZone: TimeZone = .current) -> String {
        let price = "Once a day: about $\(String(format: "%.2f", perMonth)) a month."
        guard let next else { return price }
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = timeZone
        let formatter = DateFormatter()
        formatter.locale = Locale(identifier: "en_US_POSIX")
        formatter.timeZone = timeZone
        formatter.dateFormat = "HH:mm"
        let time = formatter.string(from: next)
        let day: String
        if calendar.isDate(next, inSameDayAs: now) {
            day = "today"
        } else if let tomorrow = calendar.date(byAdding: .day, value: 1, to: now), calendar.isDate(next, inSameDayAs: tomorrow) {
            day = "tomorrow"
        } else {
            formatter.dateFormat = "d MMM"
            day = formatter.string(from: next)
        }
        return "\(price) Next: \(day), \(time)"
    }

    /// `1111…1111`; the whole number is in the help and for a screen reader.
    public static func account(_ id: String) -> String {
        id.count > 8 ? "\(id.prefix(4))…\(id.suffix(4))" : id
    }

    /// What is typed as regions, each once.
    public static func regions(_ text: String) -> [String] {
        var seen: Set<String> = []
        return text.split { $0 == "," || $0.isWhitespace }.map(String.init).filter { seen.insert($0).inserted }
    }
}

/// Where the card shows each command: once, under the first profile of its login, or at the top when no profile has it.
public struct AwsCommandPlaces: Equatable, Sendable {
    public var card: String?
    public var profiles: [String: String]
    public init(card: String?, profiles: [String: String]) { self.card = card; self.profiles = profiles }
    public init(profiles: [AwsProfile], card: String?) {
        var seen: Set<String> = [], places: [String: String] = [:]
        for profile in profiles {
            if let command = profile.command, seen.insert(command).inserted { places[profile.name] = command }
        }
        self.init(card: card.flatMap { seen.contains($0) ? nil : $0 }, profiles: places)
    }
}

/// A row above the Inbox: one for each login that is expired, told apart by its command.
public struct AwsExpiredLogin: Equatable, Sendable, Identifiable {
    public var command: String
    public var id: String { command }
    /// Before the command, which a view sets as code.
    public static let lead = "Your AWS login has expired. Run "
    public var line: String { Self.lead + command }

    public static func all(profiles: [AwsProfile], connector: ConnectorStatus?, enabled: [SourceKind]) -> [AwsExpiredLogin] {
        guard enabled.contains(.aws), let connector, connector.configured else { return [] }
        var seen: Set<String> = []
        return (profiles.filter(\.on).compactMap(\.command) + [connector.command].compactMap { $0 })
            .filter { !$0.isEmpty && seen.insert($0).inserted }.map(AwsExpiredLogin.init(command:))
    }
}
