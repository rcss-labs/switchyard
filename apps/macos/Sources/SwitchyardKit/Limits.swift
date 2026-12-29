import Foundation
import Observation

// docs/api.md, "Limits". A figure that is not told is not known: nothing here estimates one.

public enum LimitWindowId: String, Codable, Sendable, Hashable {
    case fiveHours = "five_hours", week, other
    public init(from d: Decoder) throws { self = LimitWindowId(rawValue: try d.singleValueContainer().decode(String.self)) ?? .other }
}

public enum LimitOutlook: String, Codable, Sendable, Hashable {
    case fullBeforeReset = "full_before_reset", enough, unknown
    public init(from d: Decoder) throws { self = LimitOutlook(rawValue: try d.singleValueContainer().decode(String.self)) ?? .unknown }
}

public struct LimitWindow: Codable, Sendable, Equatable, Hashable {
    public var id: LimitWindowId
    public var minutes: Int
    public var usedPercent: Double?
    public var resetsAt: Date?
    public var asOf: Date
    public var fullAt: Date?
    public var outlook: LimitOutlook
    public var reached: Bool
    public init(_ id: LimitWindowId, minutes: Int, used: Double? = nil, resetsAt: Date? = nil, asOf: Date = Date(), fullAt: Date? = nil,
                outlook: LimitOutlook = .unknown, reached: Bool = false) {
        self.id = id; self.minutes = minutes; self.usedPercent = used; self.resetsAt = resetsAt; self.asOf = asOf
        self.fullAt = fullAt; self.outlook = outlook; self.reached = reached
    }
    enum CodingKeys: String, CodingKey { case id, minutes, usedPercent = "used_percent", resetsAt = "resets_at", asOf = "as_of", fullAt = "full_at", outlook, reached }

    /// "5 hours", "week", or what the minutes say.
    public var length: String {
        switch id {
        case .fiveHours: return "5 hours"
        case .week: return "week"
        case .other:
            if minutes <= 0 { return "other window" }
            func count(_ n: Int, _ word: String) -> String { "\(n) \(word)\(n == 1 ? "" : "s")" }
            if minutes % 1440 == 0 { return count(minutes / 1440, "day") }
            return minutes % 60 == 0 ? count(minutes / 60, "hour") : count(minutes, "minute")
        }
    }

    private func isPast(_ now: Date) -> Bool { resetsAt.map { $0 <= now } ?? false }

    /// The figure to show; nil when none is known, or its time has passed.
    public func used(now: Date) -> Double? { isPast(now) ? nil : usedPercent.map { min($0, 100) } }

    public func line(now: Date) -> String {
        let reset = resetsAt.map { LimitClock.text($0, now: now) }
        let again = reset.map { ", new at \($0)" } ?? ""
        if isPast(now), let reset { return "new since \(reset)" }
        if reached { return "limit reached" + again }
        if usedPercent == nil { return reset.map { "new at \($0)" } ?? "not told" }
        switch outlook {
        case .fullBeforeReset:
            if let fullAt, fullAt > now { return "at this speed full at \(LimitClock.text(fullAt, now: now))" + again }
        case .enough: return reset.map { "enough until \($0)" } ?? "enough"
        case .unknown: break
        }
        return reset.map { "new at \($0)" } ?? ""
    }

    /// "as of 14:02" for a figure older than 5 minutes.
    public func age(now: Date) -> String? { now.timeIntervalSince(asOf) > 300 ? "as of \(LimitClock.text(asOf, now: now))" : nil }
}

public struct ToolLimits: Codable, Sendable, Equatable, Hashable {
    public var agent: AgentKind
    public var host: String?
    public var plan: String?
    public var source: String
    public var problem: String?
    public var credits: Bool?
    public var continuesItself: Bool?
    public var windows: [LimitWindow]
    public init(_ agent: AgentKind, host: String? = nil, source: String = "log", problem: String? = nil, credits: Bool? = nil,
                continuesItself: Bool? = nil, windows: [LimitWindow]) {
        self.agent = agent; self.host = host; self.source = source; self.problem = problem; self.credits = credits
        self.continuesItself = continuesItself; self.windows = windows
    }
    enum CodingKeys: String, CodingKey { case agent, host, plan, source, problem, credits, continuesItself = "continues_itself", windows }
}

public struct LimitWait: Codable, Sendable, Equatable, Hashable {
    public var sessionId: String
    public var continuesAt: Date?
    public init(_ sessionId: String, continuesAt: Date? = nil) { self.sessionId = sessionId; self.continuesAt = continuesAt }
    enum CodingKeys: String, CodingKey { case sessionId = "session_id", continuesAt = "continues_at" }
}

public struct Limits: Codable, Sendable, Equatable {
    public var tools: [ToolLimits]
    public var waiting: [LimitWait]
    public var suggestedAgent: AgentKind?
    public init(tools: [ToolLimits] = [], waiting: [LimitWait] = [], suggestedAgent: AgentKind? = nil) {
        self.tools = tools; self.waiting = waiting; self.suggestedAgent = suggestedAgent
    }
    enum CodingKeys: String, CodingKey { case tools, waiting, suggestedAgent = "suggested_agent" }

    /// Under "Continue by itself": who waits.
    public func waitingLine(now: Date, on: Bool) -> String {
        if waiting.isEmpty { return "No agent waits for a limit." }
        let known = waiting.compactMap(\.continuesAt)
        let unknown = waiting.count - known.count
        func agents(_ n: Int) -> String { n == 1 ? "1 agent" : "\(n) agents" }
        var out: [String] = []
        if let first = known.min() {
            let verb = on ? (known.count == 1 ? "goes" : "go") : "would go"
            out.append("\(agents(known.count)) \(verb) on at \(LimitClock.text(first, now: now))")
        }
        if unknown > 0 {
            out.append(known.isEmpty ? "\(agents(unknown)) stopped with no known reset time: nothing is typed"
                       : "\(unknown) \(unknown == 1 ? "has" : "have") no known reset time")
        }
        return out.joined(separator: ". ")
    }
}

/// The event `terminal_type`: Core asks the app to type after a limit reset.
public struct TerminalTypeRequest: Codable, Sendable, Equatable {
    public var typeId: String
    public var sessionId: String
    public var clientId: String
    public var steps: [TerminalStep]
    public var reason: String
    /// When the agent last took a message; nil: not known.
    public var submittedAt: Date?
    public init(_ typeId: String, session: String, client: String, steps: [TerminalStep], reason: String = "limit_reset", submittedAt: Date? = nil) {
        self.typeId = typeId; self.sessionId = session; self.clientId = client; self.steps = steps
        self.reason = reason; self.submittedAt = submittedAt
    }
    enum CodingKeys: String, CodingKey { case typeId = "type_id", sessionId = "session_id", clientId = "client_id", steps, reason, submittedAt = "submitted_at" }
}

/// `terminals.typed`, `reason`.
public enum NotTyped: String, Sendable {
    case ownerInput = "owner_input", noMark = "no_mark", noTerminal = "no_terminal", failed
}

/// `Session.limit_stop`.
public struct LimitStop: Codable, Sendable, Equatable, Hashable {
    public var agent: AgentKind
    public var window: LimitWindowId?
    public var resetsAt: Date?
    public var continued: Int
    public init(_ agent: AgentKind, window: LimitWindowId? = nil, resetsAt: Date? = nil, continued: Int = 0) {
        self.agent = agent; self.window = window; self.resetsAt = resetsAt; self.continued = continued
    }
    enum CodingKeys: String, CodingKey { case agent, window, resetsAt = "resets_at", continued }

    public func line(now: Date) -> String {
        var out = "Limit reached; no reset time is known"
        if let resetsAt {
            out = resetsAt > now ? "Limit reached, new at \(LimitClock.text(resetsAt, now: now))" : "Limit reached; it reset at \(LimitClock.text(resetsAt, now: now))"
        }
        return continued >= 3 ? out + ". Continued \(continued) times; nothing more is typed" : out
    }
}

/// "14:00" today, "Sunday 14:00" within the week, else the date.
public enum LimitClock {
    public static func text(_ date: Date, now: Date) -> String {
        let format = DateFormatter()
        format.locale = Locale(identifier: "en_US_POSIX")
        let days = abs(date.timeIntervalSince(now)) / 86400
        format.dateFormat = Calendar.current.isDate(date, inSameDayAs: now) ? "HH:mm" : days < 6 ? "EEEE HH:mm" : "d MMM HH:mm"
        return format.string(from: date)
    }
}

extension CoreClient {
    public func limits() async throws -> Limits { try await call("limits.get") }

    func terminalTyped(_ typeId: String, notTyped: NotTyped?) async throws {
        var params: [String: JSONValue] = ["type_id": .string(typeId), "typed": .bool(notTyped == nil)]
        if let notTyped { params["reason"] = .string(notTyped.rawValue) }
        let _: JSONValue = try await call("terminals.typed", params: .object(params))
    }
}

@MainActor @Observable
public final class LimitsModel {
    @ObservationIgnored weak var store: AppStore?
    public internal(set) var supported = false
    public private(set) var limits: Limits?

    /// Numbers the calls and the events: an answer older than what is shown is left out.
    @ObservationIgnored private var asked = 0
    @ObservationIgnored private var taken = 0

    public func load() async {
        guard let store, supported else { return }
        asked += 1
        let number = asked
        guard let new = try? await store.client.limits(), number > taken else { return }
        taken = number
        limits = new
    }

    func take(_ new: Limits) {
        asked += 1
        taken = asked
        limits = new
    }
}

extension AppStore {
    /// The tool the New agent form starts with when the owner asked for the suggestion; nil: the owner's default.
    public var suggestedAgentForNew: AgentKind? {
        limits.supported && settings.suggestAgentByLimits == true ? limits.limits?.suggestedAgent : nil
    }

    /// A switch of the Limits card: saved at once, only what changed.
    public func setLimitSwitch(_ path: WritableKeyPath<CoreSettings, Bool?>, _ on: Bool) async {
        // Only this key: the other switch may be on its way, and `settings` does not say so yet.
        var other = CoreSettings()
        other[keyPath: path] = !on
        var this = other
        this[keyPath: path] = on
        _ = await send(this.changes(from: other))
    }
    /// `terminal_type`: typed only by the app it was meant for, and never into a prompt line that may hold
    /// the owner's words. Core is told what happened; it tells the owner when nothing was typed.
    /// `wind_down` types like a reset; `check_empty` types nothing and says whether the line is empty.
    func typeAfterLimit(_ request: TerminalTypeRequest) {
        guard request.clientId == terminalClientId, ["limit_reset", "wind_down", "check_empty"].contains(request.reason),
              limitRequests.insert(request.typeId).inserted else { return }
        Task {
            let why = await typeOverEmptyLine(request)
            try? await client.terminalTyped(request.typeId, notTyped: why)
        }
    }

    /// nil when every step was typed.
    private func typeOverEmptyLine(_ request: TerminalTypeRequest) async -> NotTyped? {
        let id = request.sessionId
        // Only a reset is about a limit: the other two reasons come whatever the state of the agent.
        let needsMark = request.reason == "limit_reset"
        if needsMark, session(id)?.limitStop == nil { return .noMark }
        guard let terminal = questions.terminal?(id), terminal.canType else { return .noTerminal }
        // Not only what came after the last message: a half sentence can be older than it.
        guard terminal.lineClear else { return .ownerInput }
        if let input = terminal.inputAt, let submitted = request.submittedAt, input >= submitted { return .ownerInput }
        guard request.submittedAt != nil else { return .failed }
        guard !isRestarting, typingAfterLimit.insert(id).inserted else { return .failed }
        defer { typingAfterLimit.remove(id) }
        // As it was before the first step, and then after each of the app's own.
        var mark = terminal.inputAt
        var pasted = false
        // A wind-down is for the engine that works now: not for the one a switch brings.
        let engine = request.reason == "wind_down" ? session(id)?.agent : nil
        func objection() -> NotTyped? {
            guard let now = questions.terminal?(id), now === terminal, terminal.canType else { return .noTerminal }
            guard terminal.inputAt == mark else { return .ownerInput }
            if needsMark, session(id)?.limitStop == nil { return .noMark }
            // Enter would accept a dialog.
            // A dialog of which only a notice came has no question, just this reason.
            guard session(id)?.question?.kind.isDialog != true, session(id)?.waitingReason != .terminal else { return .failed }
            // A program started since may still be loading, or ask something.
            guard let started = terminal.startedAt, let submitted = request.submittedAt, started < submitted else { return .failed }
            if request.reason == "wind_down" {
                guard let session = session(id), session.agent == engine else { return .failed }
                if let phase = session.switching?.phase, [.stopping, .reading, .starting].contains(phase) { return .failed }
            }
            return nil
        }
        if let why = objection() { return why }
        // Only a switch that still waits for the turn wants the words.
        if request.reason == "wind_down", session(id)?.switching?.phase != .finishing { return .failed }
        // check_empty has no steps: it types nothing, and the empty line is its answer.
        for step in request.reason == "check_empty" ? [] : request.steps {
            if case .key(.enter) = step, pasted { try? await Task.sleep(for: questions.enterDelay) }
            if let why = objection() { return why }
            switch step {
            case .key(let key): terminal.press(key, intoDialog: !pasted)
            case .paste(let text):
                terminal.paste(text)
                mark = terminal.inputAt
                pasted = true
            case .waitForPrompt: return .failed
            }
        }
        return nil
    }
}
