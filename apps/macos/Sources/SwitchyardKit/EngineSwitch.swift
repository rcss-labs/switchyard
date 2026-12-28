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

/// `Session.switching`. A phase from a newer Core is shown as a switch that goes on.
public enum SwitchPhase: String, Codable, Sendable, Equatable, Hashable {
    case finishing, stopping, reading, asks, starting
    case unknown

    public init(from decoder: Decoder) throws {
        let raw = (try? decoder.singleValueContainer().decode(String.self)) ?? ""
        self = SwitchPhase(rawValue: raw) ?? .unknown
    }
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
        agent = try decodeEngine(c, .agent)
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

@MainActor @Observable
public final class EngineSwitchModel {
    @ObservationIgnored weak var store: AppStore?
    public internal(set) var supported = false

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

    /// The order of the limit switch with the engine at `index` moved by `offset` places. It stops at either end;
    /// no engine is lost.
    public static func move(_ order: [EngineChoice], _ index: Int, by offset: Int) -> [EngineChoice] {
        guard order.indices.contains(index) else { return order }
        let target = min(max(index + offset, 0), order.count - 1)
        var moved = order
        let choice = moved.remove(at: index)
        moved.insert(choice, at: target)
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

    /// nil: the agent goes back to the setting.
    public func setOnLimit(_ id: String, _ onLimit: OnLimit?) async throws -> Session {
        let session = try await client().setOnLimit(id, onLimit)
        store?.upsert(session)
        return session
    }
}
