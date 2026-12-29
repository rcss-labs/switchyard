import Foundation
import Observation

// docs/api.md, "Switching the engine". An engine is one of the three Switchyard has. A word that another Core names
// is left out where it is read, and costs only its own entry.

extension AgentKind {
    /// The engines of a switch, in the order Switchyard comes with.
    public static let switchEngines: [AgentKind] = [.claude, .codex, .openCode]
}

/// Decodes an engine name; a name that is not an engine of this app fails, so that its entry alone is left out.
private func decodeEngine<Key: CodingKey>(_ container: KeyedDecodingContainer<Key>, _ key: Key) throws -> AgentKind {
    let agent = try container.decode(AgentKind.self, forKey: key)
    guard AgentKind.switchEngines.contains(agent) else {
        throw DecodingError.dataCorruptedError(forKey: key, in: container, debugDescription: "not an engine of this app")
    }
    return agent
}

/// An engine of an agent that has a tab. The working engine's entry keeps `agent` and `by_itself`; its other values
/// are the session's own (the app does not read them).
public struct EngineTab: Codable, Sendable, Equatable, Hashable {
    public var agent: AgentKind
    public var conversationId: String?
    public var earlierConversations: [String]
    public var agentStarted: Bool
    public var pausedAt: Date?
    public var limitResetsAt: Date?
    public var byItself: Bool

    public init(agent: AgentKind, conversationId: String? = nil, earlierConversations: [String] = [], agentStarted: Bool = false,
                pausedAt: Date? = nil, limitResetsAt: Date? = nil, byItself: Bool = false) {
        self.agent = agent; self.conversationId = conversationId; self.earlierConversations = earlierConversations
        self.agentStarted = agentStarted; self.pausedAt = pausedAt; self.limitResetsAt = limitResetsAt; self.byItself = byItself
    }
    enum CodingKeys: String, CodingKey {
        case agent, conversationId = "conversation_id", earlierConversations = "earlier_conversations", agentStarted = "agent_started"
        case pausedAt = "paused_at", limitResetsAt = "limit_resets_at", byItself = "by_itself"
    }
    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        agent = try decodeEngine(c, .agent)
        conversationId = try? c.decodeIfPresent(String.self, forKey: .conversationId)
        earlierConversations = try c.decodeIfPresent([String].self, forKey: .earlierConversations) ?? []
        agentStarted = try c.decodeIfPresent(Bool.self, forKey: .agentStarted) ?? false
        pausedAt = try? c.decodeIfPresent(Date.self, forKey: .pausedAt)
        limitResetsAt = try? c.decodeIfPresent(Date.self, forKey: .limitResetsAt)
        byItself = try c.decodeIfPresent(Bool.self, forKey: .byItself) ?? false
    }
}

/// `Session.switching`. A phase this app does not know fails to decode, and the session then has no switch.
public enum SwitchPhase: String, Codable, Sendable, Equatable, Hashable {
    case finishing, stopping, reading, asks, starting
}

/// A switch of the engine that is under way.
public struct Switching: Codable, Sendable, Equatable, Hashable {
    public var to: AgentKind
    public var phase: SwitchPhase
    public var gaps: [String]
    public var byItself: Bool

    public init(to: AgentKind, phase: SwitchPhase, gaps: [String] = [], byItself: Bool = false) {
        self.to = to; self.phase = phase; self.gaps = gaps; self.byItself = byItself
    }
    enum CodingKeys: String, CodingKey { case to, phase, gaps, byItself = "by_itself" }
    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        to = try decodeEngine(c, .to)
        phase = try c.decode(SwitchPhase.self, forKey: .phase)
        gaps = try c.decodeIfPresent([String].self, forKey: .gaps) ?? []
        byItself = try c.decodeIfPresent(Bool.self, forKey: .byItself) ?? false
    }
}

/// One engine in the order of the limit switch, and whether it is used there.
public struct EngineChoice: Codable, Sendable, Equatable, Hashable {
    public var agent: AgentKind
    public var used: Bool

    public init(agent: AgentKind, used: Bool) { self.agent = agent; self.used = used }
    enum CodingKeys: String, CodingKey { case agent, used = "use" }
    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        // An engine of a newer Core too: saving the order must not take it out.
        agent = try c.decode(AgentKind.self, forKey: .agent)
        used = try c.decodeIfPresent(Bool.self, forKey: .used) ?? false
    }
}

/// Switching at a limit: whether it is on, and the order of the engines.
public struct OnLimit: Codable, Sendable, Equatable, Hashable {
    public var on: Bool
    public var order: [EngineChoice]

    public init(on: Bool = false, order: [EngineChoice]) { self.on = on; self.order = order }

    /// A fresh install: off, every engine used, in the order Switchyard comes with.
    public static var shipped: OnLimit {
        OnLimit(on: false, order: AgentKind.switchEngines.map { EngineChoice(agent: $0, used: true) })
    }

    enum CodingKeys: String, CodingKey { case on, order }
    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        on = try c.decodeIfPresent(Bool.self, forKey: .on) ?? false
        order = (try? c.decodeIfPresent([Lossy<EngineChoice>].self, forKey: .order))?.compactMap(\.value) ?? OnLimit.shipped.order
    }
}

/// One engine that a switch can go to, as `sessions.switch_options` shows it.
public struct SwitchOption: Codable, Sendable, Equatable, Hashable {
    public var agent: AgentKind
    public var available: Bool
    public var reason: String?
    public var warning: String?
    public var hasTab: Bool
    public var limitReached: Bool
    public var resetsAt: Date?

    public init(agent: AgentKind, available: Bool = true, reason: String? = nil, warning: String? = nil, hasTab: Bool = false,
                limitReached: Bool = false, resetsAt: Date? = nil) {
        self.agent = agent; self.available = available; self.reason = reason; self.warning = warning
        self.hasTab = hasTab; self.limitReached = limitReached; self.resetsAt = resetsAt
    }
    enum CodingKeys: String, CodingKey {
        case agent, available, reason, warning, hasTab = "has_tab", limitReached = "limit_reached", resetsAt = "resets_at"
    }
    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        agent = try decodeEngine(c, .agent)
        available = try c.decodeIfPresent(Bool.self, forKey: .available) ?? false
        reason = try? c.decodeIfPresent(String.self, forKey: .reason)
        warning = try? c.decodeIfPresent(String.self, forKey: .warning)
        hasTab = try c.decodeIfPresent(Bool.self, forKey: .hasTab) ?? false
        limitReached = try c.decodeIfPresent(Bool.self, forKey: .limitReached) ?? false
        resetsAt = try? c.decodeIfPresent(Date.self, forKey: .resetsAt)
    }
}

/// `when` of `sessions.switch_engine`: after the running turn, or now.
public enum SwitchWhen: String, Codable, Sendable, Equatable {
    case finished, now
}

/// Why `sessions.switch_engine` refused: -32005 with `data.why`.
public enum SwitchRefusal: Equatable, Sendable {
    /// The agent works or asks, and no `when` was sent.
    case working
    /// A conversation cannot be read in full: these are the gaps, and `accept_gaps` was not sent.
    case gaps([String])
    /// The new engine cannot start there.
    case unavailable
    /// Another change of this agent is under way.
    case busy
    /// A reason from a newer Core.
    case unknown(String)

    init(why: String, gaps: [String]) {
        switch why {
        case "working": self = .working
        case "gaps": self = .gaps(gaps)
        case "unavailable": self = .unavailable
        case "busy": self = .busy
        default: self = .unknown(why)
        }
    }
}

/// `sessions.switch_engine`. The remark is the owner's text: it stays out of `debugDescription`.
public struct SwitchEngineRequest: Encodable, Sendable, Equatable {
    public var id: String
    public var agent: AgentKind
    public var remark: String?
    public var when: SwitchWhen?
    public var acceptGaps: Bool

    public init(id: String, agent: AgentKind, remark: String? = nil, when: SwitchWhen? = nil, acceptGaps: Bool = false) {
        self.id = id; self.agent = agent; self.remark = remark; self.when = when; self.acceptGaps = acceptGaps
    }
    enum CodingKeys: String, CodingKey { case id, agent, remark, when, acceptGaps = "accept_gaps" }
    public func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        try c.encode(id, forKey: .id)
        try c.encode(agent, forKey: .agent)
        try c.encodeIfPresent(remark, forKey: .remark)
        try c.encodeIfPresent(when, forKey: .when)
        if acceptGaps { try c.encode(true, forKey: .acceptGaps) }
    }
}

extension SwitchEngineRequest: CustomDebugStringConvertible {
    public var debugDescription: String {
        "SwitchEngineRequest(id: \(id), agent: \(agent.rawValue), remark_bytes: \(remark?.utf8.count ?? 0), when: \(when?.rawValue ?? "none"), acceptGaps: \(acceptGaps))"
    }
}

/// One tab of the agent's screen: an engine, and whether it works or is paused.
public struct EngineSwitchTab: Equatable, Sendable {
    public var agent: AgentKind
    public var name: String
    public var working: Bool
    public var paused: Bool
    public var resetsAt: Date?

    public init(agent: AgentKind, name: String, working: Bool, paused: Bool, resetsAt: Date?) {
        self.agent = agent; self.name = name; self.working = working; self.paused = paused; self.resetsAt = resetsAt
    }
}

extension CoreError {
    /// The refusal of `sessions.switch_engine`, when that is what failed.
    public var switchRefusal: SwitchRefusal? {
        if case .switchRefused(let why, _) = self { return why }
        return nil
    }
}

/// The sheet of a switch, from "+" or "Continue here" until Core takes the switch.
public struct SwitchSheet: Identifiable, Equatable, Sendable {
    /// Which sheet this is: what is pressed or closes late must not act on the one that came after it.
    public let token = UUID()
    public var sessionId: String
    public var agent: AgentKind
    /// The owner's note for the new engine: it stays through a refusal.
    public var remark = ""
    /// Switching now stops a turn, so the sheet asks when.
    public var working: Bool
    /// Where the conversation goes has not been said for this engine yet.
    public var saysWhereItGoes: Bool
    /// Core refused: these parts of the conversation cannot be read.
    public var gaps: [String]?
    /// When they appeared.
    var gapsAt: TimeInterval = 0
    /// The owner took them: every later send says so.
    public var acceptsGaps = false
    public var when: SwitchWhen?
    public var sending = false
    public var problem: String?
    public var id: UUID { token }
}

/// A limit choice on its way to Core; `value` nil: back to the setting.
private struct Choice: Equatable {
    var value: OnLimit?
}

/// Which paused tab is looked at, and what held at that moment: any switch afterwards changes one of the two.
private struct Look: Equatable {
    var agent: AgentKind
    var working: AgentKind
    var pauses: [Date?]
}

@MainActor @Observable
public final class EngineSwitchModel {
    @ObservationIgnored weak var store: AppStore?
    public internal(set) var supported = false
    private var looks: [String: Look] = [:]
    /// The agents whose owner went back to the working tab, until the view has seen it.
    @ObservationIgnored private var returned: Set<String> = []
    public var sheet: SwitchSheet?
    /// A mouse button or key that is down on the sheet, as its window saw it.
    @ObservationIgnored public var held: QuestionsModel.Press?
    @ObservationIgnored var clock: () -> TimeInterval = { ProcessInfo.processInfo.systemUptime }
    /// The engines whose sheet has said where the conversation goes.
    @ObservationIgnored private var told: Set<String> = []
    @ObservationIgnored var changed: () -> Void = {}
    /// The newest choice of each agent that Core has not answered yet, and whose call is under way.
    private var choices: [String: Choice] = [:]
    @ObservationIgnored private var saving: Set<String> = []
    /// What the menu of an agent offers, for agents it was asked for.
    public private(set) var menuOptions: [String: [SwitchOption]] = [:]
    @ObservationIgnored private var menuAsked: [String: Date] = [:]
    @ObservationIgnored private var resting: (id: String, task: Task<Void, Never>)?
    /// How long the pointer stays on a row before its engines are asked for.
    @ObservationIgnored public var rest: Duration = .milliseconds(300)
    /// How long after a failed question for the options it is asked again.
    @ObservationIgnored public var retry: Duration = .seconds(5)

    /// The tab bar of an agent; a Core without `engine_switch` has none.
    public func shows(_ session: Session) -> Bool { supported && AgentKind.switchEngines.contains(session.agent) }

    /// Not for an agent that is being prepared, in review or done.
    public static func offered(_ session: Session) -> Bool { ![SessionState.preparing, .review, .done].contains(session.state) }

    /// The menu of "+": the engines that have no tab, with what Core says of each once it has answered.
    public static func plus(_ session: Session, options: [SwitchOption]) -> [SwitchOption] {
        guard offered(session) else { return [] }
        let taken = Set(tabs(session).map(\.agent))
        let engines = AgentKind.switchEngines.filter { !taken.contains($0) }
            .map { agent in options.first { $0.agent == agent } ?? SwitchOption(agent: agent) }
        return limitedLast(engines, now: Date())
    }

    /// One at its own limit comes last until its reset has passed.
    private static func limitedLast(_ options: [SwitchOption], now: Date) -> [SwitchOption] {
        func limited(_ option: SwitchOption) -> Bool { option.limitReached && (option.resetsAt.map { $0 > now } ?? true) }
        return options.filter { !limited($0) } + options.filter(limited)
    }

    /// The buttons of the limit line: the other engines that can start; nothing is offered until Core has answered.
    public static func limitOffers(_ session: Session, options: [SwitchOption], now: Date = Date()) -> [SwitchOption] {
        return limitedLast(options.filter { $0.agent != session.agent && $0.available }, now: now)
    }

    /// What to say of an engine at its limit; Core does not always know when it is free again.
    public static func limitWords(_ option: SwitchOption, now: Date) -> String? {
        guard option.limitReached else { return nil }
        guard let reset = option.resetsAt else { return "At its limit" }
        return reset > now ? "New at \(LimitClock.text(reset, now: now))" : nil // free again, as in the order
    }

    /// The line under an engine in the menu: why it cannot be chosen, or what to know when it is.
    public static func note(_ option: SwitchOption, now: Date) -> String? {
        guard option.available else { return option.reason }
        let words = [limitWords(option, now: now), option.warning].compactMap { $0 }
        return words.isEmpty ? nil : words.joined(separator: ". ")
    }

    /// "Switch now" for a switch that waits. What cannot be read is asked about in the sheet, as for a new switch.
    public func switchNow(_ id: String, to agent: AgentKind) async throws {
        do {
            _ = try await switchTo(id, agent: agent, when: .now)
        } catch {
            guard case .gaps(let gaps) = (error as? CoreError)?.switchRefusal else { throw error }
            var asked = SwitchSheet(sessionId: id, agent: agent, working: true, saysWhereItGoes: !told.contains(agent.rawValue))
            asked.when = .now
            asked.gaps = gaps
            asked.gapsAt = clock()
            sheet = asked
        }
    }

    /// Looking at a tab starts and stops nothing. The working engine's tab is the terminal itself.
    public func look(_ session: Session, at agent: AgentKind) {
        if Self.tabs(session).contains(where: { $0.agent == agent && $0.paused }) {
            looks[session.id] = Look(agent: agent, working: session.agent, pauses: session.engines.map(\.pausedAt))
        } else {
            if looked(session) != nil { returned.insert(session.id) }
            looks[session.id] = nil
        }
    }

    /// Whether the working tab is in front because the owner chose it, not because of a switch. Asked once.
    public func takeReturn(_ id: String) -> Bool { returned.remove(id) != nil }

    /// The paused engine whose conversation is shown instead of the terminal. A switch brings the working tab to the front.
    public func looked(_ session: Session) -> AgentKind? {
        guard shows(session), let look = looks[session.id], look.working == session.agent,
              look.pauses == session.engines.map(\.pausedAt) else { return nil }
        return look.agent
    }

    /// The name of an engine as `agents.kinds` has it.
    public func name(_ agent: AgentKind) -> String { store?.agentKinds.info(agent)?.name ?? agent.label }

    /// The sheet belongs to the agent's page, so the agent is opened first.
    public func ask(_ id: String, _ agent: AgentKind) {
        guard let store, let session = store.session(id) else { return }
        if store.onScreenAgent != id { store.open(agent: id) }
        // Core has the last word: a switch it finds working is refused, and the sheet then asks.
        let working = session.state == .running || session.question != nil
        sheet = SwitchSheet(sessionId: id, agent: agent, working: working, saysWhereItGoes: !told.contains(agent.rawValue))
    }

    /// The sheet of `token`, unless it is gone or on its way to Core.
    private func idle(_ token: UUID) -> SwitchSheet? {
        sheet.flatMap { $0.token == token && !$0.sending ? $0 : nil }
    }

    public func dismiss(_ token: UUID) {
        if idle(token) != nil { sheet = nil }
    }

    public func confirm(_ token: UUID, when: SwitchWhen? = nil) async {
        guard idle(token) != nil else { return }
        sheet?.when = when
        await send()
    }

    /// Only a press that began after the gaps were there: a double click or a held key meant the button before.
    public func continueAnyway(_ token: UUID) async {
        guard let asked = idle(token), asked.gaps != nil else { return }
        if let held, held.isRepeat || held.began < asked.gapsAt { return }
        guard clock() - asked.gapsAt >= QuestionsModel.settleTime else { return }
        sheet?.acceptsGaps = true
        await send()
    }

    private func send() async {
        guard let asked = sheet else { return }
        sheet?.sending = true
        sheet?.problem = nil
        let remark = asked.remark.trimmingCharacters(in: .whitespacesAndNewlines)
        do {
            _ = try await switchTo(asked.sessionId, agent: asked.agent, remark: remark.isEmpty ? nil : remark, when: asked.when, acceptGaps: asked.acceptsGaps)
            told.insert(asked.agent.rawValue)
            changed()
            // Another sheet may have taken its place meanwhile.
            if sheet?.token == asked.token { sheet = nil }
        } catch {
            guard sheet?.token == asked.token else { return }
            sheet?.sending = false
            switch (error as? CoreError)?.switchRefusal {
            case .gaps(let gaps):
                sheet?.gaps = gaps
                sheet?.gapsAt = clock()
            case .working:
                sheet?.working = true
                sheet?.gaps = nil
            default: sheet?.problem = error.localizedDescription
            }
        }
    }

    var toldEngines: [String] { told.sorted() }
    func restore(toldEngines: [String]) { told = Set(toldEngines) }

    /// The first line of a folded command or output, its marks kept.
    public static func firstLine(_ spans: [TextSpan]) -> [TextSpan] {
        var line: [TextSpan] = []
        for span in spans {
            guard let end = span.text.firstIndex(where: \.isNewline) else { line.append(span); continue }
            if end > span.text.startIndex { line.append(TextSpan(String(span.text[..<end]), mark: span.mark)) }
            break
        }
        return line
    }

    /// The tabs of a session in the order of first use. One tab for the working engine while `engines` is empty.
    public static func tabs(_ session: Session) -> [EngineSwitchTab] {
        guard !session.engines.isEmpty else {
            return [EngineSwitchTab(agent: session.agent, name: session.agent.label, working: true, paused: false, resetsAt: session.limitStop?.resetsAt)]
        }
        return session.engines.map { tab in
            let working = tab.agent == session.agent
            return EngineSwitchTab(agent: tab.agent, name: tab.agent.label, working: working, paused: !working,
                                   resetsAt: working ? session.limitStop?.resetsAt : tab.limitResetsAt)
        }
    }

    /// The places of the order whose engine this app knows: only these have a row.
    public nonisolated static func rows(_ order: [EngineChoice]) -> [Int] {
        order.indices.filter { AgentKind.switchEngines.contains(order[$0].agent) }
    }

    /// The order of the limit switch with the engine at `index` moved by `offset` rows. It stops at either end; no
    /// engine is lost, and one this app does not know stays in its place.
    public static func move(_ order: [EngineChoice], _ index: Int, by offset: Int) -> [EngineChoice] {
        let places = rows(order)
        guard let row = places.firstIndex(of: index) else { return order }
        var known = places.map { order[$0] }
        let choice = known.remove(at: row)
        known.insert(choice, at: min(max(row + offset, 0), known.count))
        var moved = order
        for (place, choice) in zip(places, known) { moved[place] = choice }
        return moved
    }

    /// Reads of a Core without `engine_switch` are empty; the writes answer "method not found", as that Core does.
    private func client() throws -> CoreClient {
        guard supported, let store else { throw CoreError.rpc(code: -32601, message: "method not found") }
        return store.client
    }

    public func options(_ id: String) async throws -> [SwitchOption] {
        guard supported, let store else { return [] }
        return try await store.client.switchOptions(id)
    }

    public func switchTo(_ id: String, agent: AgentKind, remark: String? = nil, when: SwitchWhen? = nil, acceptGaps: Bool = false) async throws -> Session {
        let request = SwitchEngineRequest(id: id, agent: agent, remark: remark, when: when, acceptGaps: acceptGaps)
        let session = try await client().switchEngine(request)
        store?.upsert(session)
        return session
    }

    public func cancel(_ id: String) async throws -> Session {
        let session = try await client().cancelSwitch(id)
        store?.upsert(session)
        return session
    }

    public func conversation(_ id: String, agent: AgentKind, from: UInt32? = nil, count: UInt32? = nil) async throws -> ConversationView {
        try await client().engineConversation(id, agent: agent, from: from, count: count)
    }

    /// What can change what Core says of the engines of an agent.
    public static func optionsKey(_ session: Session, connected: Bool) -> String {
        "\(session.id) \(session.agent.rawValue) \(session.engines.count) \(session.state.rawValue) \(session.limitStop != nil) \(connected)"
    }

    /// The options, asked for until Core answers or the asking view is gone.
    public func keptOptions(_ id: String) async -> [SwitchOption]? {
        while !Task.isCancelled {
            if let list = try? await options(id) { return Task.isCancelled ? nil : list }
            try? await Task.sleep(for: retry)
        }
        return nil
    }

    /// The pointer came to the row of an agent, or left it. Core starts programs to answer, so rows
    /// that the pointer only passes are not asked about, nor one that was asked about just now.
    public func pointer(on id: String, _ inside: Bool) {
        if !inside {
            if resting?.id == id { resting?.task.cancel(); resting = nil }
            return
        }
        resting?.task.cancel()
        if let asked = menuAsked[id], Date.now.timeIntervalSince(asked) < 60 { resting = nil; return }
        resting = (id, Task { [weak self, rest] in
            try? await Task.sleep(for: rest)
            if !Task.isCancelled { await self?.loadMenuOptions(id) }
        })
    }

    /// Before the menu of an agent opens. Without an answer it keeps what it had.
    public func loadMenuOptions(_ id: String) async {
        menuAsked[id] = .now
        guard let list = try? await options(id) else { menuAsked[id] = nil; return }
        menuOptions[id] = list
    }

    /// The limit choice the rows show: the one on its way, else what Core holds.
    public func limitChoice(_ session: Session) -> (value: OnLimit, source: LimitChoiceSource) {
        var session = session
        if let choice = choices[session.id] { session.onLimit = choice.value }
        return LimitChoice.current(session, settings: store?.settings ?? CoreSettings())
    }

    /// One call at a time for an agent, always with the newest choice; a later choice made meanwhile returns at once.
    public func choose(_ id: String, _ onLimit: OnLimit?) async throws {
        choices[id] = Choice(value: onLimit)
        guard saving.insert(id).inserted else { return }
        defer { saving.remove(id) }
        while let sent = choices[id] {
            do { _ = try await setOnLimit(id, sent.value) } catch {
                choices[id] = nil
                throw error
            }
            if choices[id] == sent { choices[id] = nil }
        }
    }

    /// nil: the agent goes back to the setting.
    public func setOnLimit(_ id: String, _ onLimit: OnLimit?) async throws -> Session {
        let session = try await client().setOnLimit(id, onLimit)
        store?.upsert(session)
        return session
    }
}
