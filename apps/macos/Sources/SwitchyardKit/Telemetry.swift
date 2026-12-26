import Foundation
import Observation

// Telemetry to a collector of the owner (docs/api.md, "Telemetry"): the setting and the answers as the wire has them,
// and what the page "Telemetry" says. Words of a newer Core stay as they came.

extension Capabilities {
    public static let telemetry = "telemetry"
}

/// `Settings.telemetry`. `settings.save` replaces it whole, so it is kept as it came, with what this app does not
/// know, and only what the owner changes is written into it.
public struct TelemetrySettings: Codable, Sendable, Equatable, Hashable {
    private var fields: [String: JSONValue]

    private static let groups: [String: [String: JSONValue]] = [
        "names": ["agents": false, "repositories": false, "hosts": false, "custom_tools": false],
        "own": ["claude": "auto", "codex": "auto"],
    ]
    private static let defaults: [String: JSONValue] = groups.mapValues(JSONValue.object)
        .merging(["on": false, "endpoint": "http://localhost:4318"]) { $1 }

    public init() { fields = Self.defaults }
    public init(from d: Decoder) throws {
        fields = Self.defaults.merging(try d.singleValueContainer().decode([String: JSONValue].self)) { $1 }
        // What is left out of `names` and `own` takes its default too.
        for (group, values) in Self.groups { fields[group] = .object(values.merging(object(group)) { $1 }) }
    }
    public func encode(to e: Encoder) throws {
        var c = e.singleValueContainer()
        try c.encode(fields)
    }

    private func object(_ key: String) -> [String: JSONValue] { if case .object(let o)? = fields[key] { o } else { [:] } }
    private mutating func put(_ group: String, _ values: [String: JSONValue]) {
        fields[group] = .object(object(group).merging(values) { $1 })
    }

    public var on: Bool { get { fields["on"]?.boolValue ?? false } set { fields["on"] = .bool(newValue) } }
    public var endpoint: String {
        get { fields["endpoint"]?.stringValue ?? "http://localhost:4318" }
        set { fields["endpoint"] = .string(newValue) }
    }
    public var names: TelemetryNames {
        get {
            let o = object("names")
            var names = TelemetryNames()
            names.agents = o["agents"]?.boolValue ?? false
            names.repositories = o["repositories"]?.boolValue ?? false
            names.hosts = o["hosts"]?.boolValue ?? false
            names.customTools = o["custom_tools"]?.boolValue ?? false
            return names
        }
        set {
            put("names", ["agents": .bool(newValue.agents), "repositories": .bool(newValue.repositories),
                          "hosts": .bool(newValue.hosts), "custom_tools": .bool(newValue.customTools)])
        }
    }
    public var own: TelemetryOwn {
        get {
            var own = TelemetryOwn()
            own.claude = object("own")["claude"]?.stringValue ?? "auto"
            own.codex = object("own")["codex"]?.stringValue ?? "auto"
            return own
        }
        set { put("own", ["claude": .string(newValue.claude), "codex": .string(newValue.codex)]) }
    }

    /// This draft, made from `old`, moved onto `new`: field by field, also inside `names` and `own`. So a save of a
    /// name does not switch telemetry back on after it was switched off elsewhere.
    func rebased(from old: TelemetrySettings, onto new: TelemetrySettings) -> TelemetrySettings {
        var out = new
        for (key, value) in fields where Self.groups[key] == nil && value != old.fields[key] { out.fields[key] = value }
        for group in Self.groups.keys {
            out.put(group, object(group).filter { $0.value != old.object(group)[$0.key] })
        }
        return out
    }
}

/// Which names may leave; all off until the owner switches them on.
public struct TelemetryNames: Sendable, Equatable {
    public var agents = false, repositories = false, hosts = false, customTools = false
    public init() {}
}

/// The overrule for a tool that may send its own telemetry: `auto`, `send`, `leave`, or a word of a newer Core.
public struct TelemetryOwn: Sendable, Equatable {
    public var claude = "auto", codex = "auto"
    public init() {}
}

/// What Core found about one tool's own telemetry. `agent` is a word: a kind of a newer Core stays readable.
public struct TelemetryTool: Codable, Sendable, Equatable, Hashable {
    public var agent: String
    public var sendsItself: Bool
    public var why: String
    public var leaves: [String]
    enum CodingKeys: String, CodingKey { case agent, sendsItself = "sends_itself", why, leaves }
    public init(agent: String, sendsItself: Bool, why: String = "", leaves: [String] = []) {
        self.agent = agent; self.sendsItself = sendsItself; self.why = why; self.leaves = leaves
    }
    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: CodingKeys.self)
        agent = try c.decode(String.self, forKey: .agent)
        sendsItself = try c.decodeIfPresent(Bool.self, forKey: .sendsItself) ?? false
        why = try c.decodeIfPresent(String.self, forKey: .why) ?? ""
        leaves = try c.decodeIfPresent([String].self, forKey: .leaves) ?? []
    }
}

/// The answer of `telemetry.status`.
public struct TelemetryStatus: Codable, Sendable, Equatable {
    public var state: String
    public var problem: String?
    public var lastSentAt: Date?
    public var lastAnswer: String?
    public var figures: Int
    public var withoutNames: Bool
    public var nextTryAt: Date?
    public var tools: [TelemetryTool]
    enum CodingKeys: String, CodingKey {
        case state, problem, lastSentAt = "last_sent_at", lastAnswer = "last_answer", figures
        case withoutNames = "without_names", nextTryAt = "next_try_at", tools
    }
    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: CodingKeys.self)
        state = try c.decodeIfPresent(String.self, forKey: .state) ?? ""
        problem = try c.decodeIfPresent(String.self, forKey: .problem)
        lastSentAt = try c.decodeIfPresent(Date.self, forKey: .lastSentAt)
        lastAnswer = try c.decodeIfPresent(String.self, forKey: .lastAnswer)
        figures = try c.decodeIfPresent(Int.self, forKey: .figures) ?? 0
        withoutNames = try c.decodeIfPresent(Bool.self, forKey: .withoutNames) ?? false
        nextTryAt = try c.decodeIfPresent(Date.self, forKey: .nextTryAt)
        tools = (try c.decodeIfPresent([Lossy<TelemetryTool>].self, forKey: .tools) ?? []).compactMap(\.value)
    }
    public func encode(to e: Encoder) throws {
        var c = e.container(keyedBy: CodingKeys.self)
        try c.encode(state, forKey: .state)
        try c.encodeIfPresent(problem, forKey: .problem)
        try c.encodeIfPresent(lastSentAt, forKey: .lastSentAt)
        try c.encodeIfPresent(lastAnswer, forKey: .lastAnswer)
        try c.encode(figures, forKey: .figures)
        try c.encode(withoutNames, forKey: .withoutNames)
        try c.encodeIfPresent(nextTryAt, forKey: .nextTryAt)
        try c.encode(tools, forKey: .tools)
    }
}

/// The answer of `telemetry.preview`: the next request, with nothing sent.
public struct TelemetryPreview: Codable, Sendable, Equatable {
    public var path: String
    public var body: String
    public init(path: String, body: String) { self.path = path; self.body = body }
}

/// The answer of `telemetry.test`.
public struct TelemetryTested: Codable, Sendable, Equatable {
    public var ok: Bool
    public var answer: String
    public init(ok: Bool, answer: String) { self.ok = ok; self.answer = answer }
}

extension CoreClient {
    public func telemetryStatus() async throws -> TelemetryStatus { try await call("telemetry.status") }
    public func telemetryPreview() async throws -> TelemetryPreview { try await call("telemetry.preview") }
    public func telemetryTest() async throws -> TelemetryTested { try await call("telemetry.test") }
}

/// What the page says about one tool.
public struct TelemetryToolLines: Equatable, Sendable {
    public var name: String
    public var says: String
    public var leaves: String?
}

/// One entry of the overrule's list.
public struct TelemetryChoice: Equatable, Sendable, Identifiable {
    public var word: String
    public var label: String
    public var id: String { word }
}

/// The dialog "Show what would be sent".
public enum TelemetryPreviewState: Equatable, Sendable {
    case building
    case built(TelemetryPreview)
    case failed(String)
}

/// What the page "Telemetry" shows and asks. It asks Core only when the page does: nothing is asked while it is hidden.
@MainActor @Observable public final class TelemetryPageModel {
    /// Core has the capability `telemetry`. Without it there is no page and nothing is asked.
    public private(set) var supported = false
    public private(set) var status: TelemetryStatus?
    /// Why the status could not be asked.
    public private(set) var statusError: String?
    public private(set) var testing = false
    public private(set) var answer: String?
    /// nil while the dialog is closed.
    public private(set) var preview: TelemetryPreviewState?
    private let every: Duration
    /// An answer to an older question does not replace a newer one.
    @ObservationIgnored private var asked = 0
    @ObservationIgnored private var tested = 0
    @ObservationIgnored private var previewed = 0

    public init(every: Duration = .seconds(10)) { self.every = every }

    public func detect(_ client: CoreClient) async {
        if let capabilities = try? await client.capabilities() { supported = capabilities.contains(Capabilities.telemetry) }
    }

    public func reload(_ client: CoreClient) async {
        guard supported else { return }
        asked += 1
        let mine = asked
        do {
            let new = try await client.telemetryStatus()
            if mine == asked { took(new) }
        } catch {
            if mine == asked, !Task.isCancelled { statusError = CopyText.visible(error.localizedDescription) }
        }
    }

    /// Asks now and then again until the task is cancelled, which the page does when it is hidden.
    public func watch(_ client: CoreClient) async {
        while !Task.isCancelled {
            await reload(client)
            try? await Task.sleep(for: every)
        }
    }

    public func took(_ new: TelemetryStatus) {
        status = new
        statusError = nil
    }

    /// The setting was saved: what was tested was the address as it was.
    public func saved() {
        tested += 1
        testing = false
        answer = nil
    }

    public func test(_ client: CoreClient) async {
        guard !testing else { return }
        testing = true
        answer = nil
        tested += 1
        let mine = tested
        let said: String
        do {
            let result = try await client.telemetryTest()
            said = (result.ok ? "The collector said " : "The test failed: ") + CopyText.visible(result.answer)
        } catch {
            said = "The test failed: " + CopyText.visible(error.localizedDescription)
        }
        guard mine == tested else { return }
        testing = false
        answer = said
        await reload(client)
    }

    public func showPreview(_ client: CoreClient) async {
        previewed += 1
        let mine = previewed
        preview = .building
        let result: TelemetryPreviewState
        do { result = .built(try await client.telemetryPreview()) }
        catch { result = .failed(CopyText.visible(error.localizedDescription)) }
        if mine == previewed { preview = result }
    }

    public func closePreview() {
        previewed += 1
        preview = nil
    }

    // MARK: The preview

    /// The request can be 1 MB in one line, which a text view would lay out whole: only its start is shown.
    nonisolated public static let previewLimit = 50_000

    nonisolated public static func shownBody(_ body: String) -> (text: String, cut: Bool) {
        let text = String(body.prefix(previewLimit))
        return (text, text.utf8.count < body.utf8.count)
    }

    // MARK: The draft

    nonisolated public static func draft(of settings: CoreSettings) -> TelemetrySettings { settings.telemetry ?? TelemetrySettings() }

    /// Only a change is written: a look at the page leaves nothing to save.
    nonisolated public static func put(_ telemetry: TelemetrySettings, into settings: inout CoreSettings) {
        if telemetry != draft(of: settings) { settings.telemetry = telemetry }
    }

    // MARK: Words

    /// Said while the page holds something that is not saved.
    nonisolated public static let usesSaved = "Test and the preview use what is saved."

    /// Core's sentence for an address it does not take (docs/api.md, "Telemetry").
    nonisolated private static let addressRefused = "Use https, or http to this computer."

    /// What belongs beside the address of what the save bar says.
    nonisolated public static func addressProblem(_ bar: SaveBarState?) -> String? {
        guard let bar, bar.bad, bar.text == addressRefused else { return nil }
        return bar.text
    }

    public func statusLine(now: Date, timeZone: TimeZone = .current) -> String {
        guard let status, !status.state.isEmpty else { return "" }
        if status.state == "off" { return "Off. Nothing is sent." }
        func when(_ date: Date) -> String {
            var calendar = Calendar(identifier: .gregorian)
            calendar.timeZone = timeZone
            let format = DateFormatter()
            format.locale = Locale(identifier: "en_US_POSIX")
            format.timeZone = timeZone
            format.dateFormat = calendar.isDate(date, inSameDayAs: now) ? "HH:mm:ss" : "d MMM HH:mm:ss"
            return format.string(from: date)
        }
        var parts: [String] = []
        switch status.state {
        case "ok": break
        case "waiting": parts.append("Waiting to send again")
        case "problem": parts.append("Problem")
        default: parts.append(CopyText.visible(status.state))
        }
        if let sent = status.lastSentAt {
            parts.append((parts.isEmpty ? "Last sent " : "last sent ") + when(sent))
            parts.append(status.figures == 1 ? "1 figure" : "\(status.figures) figures")
        }
        // A 200 says that the collector took the request, not that anything was stored.
        if let said = status.lastAnswer, !said.isEmpty { parts.append("the collector said " + CopyText.visible(said)) }
        if let next = status.nextTryAt { parts.append("next try " + when(next)) }
        return parts.isEmpty ? "On. Nothing was sent yet." : parts.joined(separator: " · ")
    }

    nonisolated public static func toolName(_ agent: String) -> String {
        AgentKinds.builtIn.rows.first { $0.wire.rawValue == agent }?.name ?? CopyText.visible(agent)
    }

    public func toolLines(_ tool: TelemetryTool) -> TelemetryToolLines {
        var says = tool.sendsItself ? "sends its own" : "does not send its own"
        if !tool.why.isEmpty { says += " (\(CopyText.visible(tool.why)))" }
        var words = tool.leaves.map { word in
            // With Claude Code the word stands for its subagents too.
            word == "tool_calls" ? (tool.agent == "claude" ? "tool calls and subagents" : "tool calls") : CopyText.visible(word)
        }
        var leaves: String?
        if let last = words.popLast() {
            let all = words.isEmpty ? last : words.joined(separator: ", ") + " and " + last
            leaves = all.prefix(1).uppercased() + all.dropFirst() + " left out"
        }
        return TelemetryToolLines(name: Self.toolName(tool.agent), says: says, leaves: leaves)
    }

    /// The words of the overrule. One of a newer Core that is chosen or stored stays on the list, as it came.
    nonisolated public static func ownChoices(current: String, stored: String) -> [TelemetryChoice] {
        var choices = [TelemetryChoice(word: "auto", label: "By itself"), TelemetryChoice(word: "send", label: "Send anyway"),
                       TelemetryChoice(word: "leave", label: "Leave out")]
        for word in [stored, current] where !choices.contains(where: { $0.word == word }) {
            choices.append(TelemetryChoice(word: word, label: CopyText.visible(word)))
        }
        return choices
    }
}
