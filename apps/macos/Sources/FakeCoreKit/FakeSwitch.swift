import Foundation
import SwitchyardKit

/// docs/api.md, "Switching the engine": a switch as Core makes it, and what a test sets.
extension FakeCoreState {
    /// The messages of a conversation, for `sessions.conversation`. The key is "AGENT:ID".
    public func setConversation(_ key: String, messages: [ConversationMessage]) {
        lock.withLock { conversationMessages[key] = messages }
    }

    /// The gaps of the session's conversations: its switches are refused until `accept_gaps` is sent.
    public func setSwitchGaps(_ gaps: [String], on id: String) {
        lock.withLock { switchGaps[id] = gaps }
    }

    /// Ends a switch that waited for the running turn, as Core does when the turn ends.
    public func finishSwitch(_ id: String) throws {
        guard let target = try find(id).switching?.to else { return }
        try mutate(id) { FakeCoreState.changeEngine(&$0, to: target, now: Date()) }
    }

    func handleSwitch(method: String, params: JSONValue) throws -> JSONValue {
        guard switchEnabled else { throw RPCFailure(-32601, "unknown method \(method)") }
        func str(_ key: String) throws -> String {
            guard let value = params[key]?.stringValue else { throw RPCFailure(-32602, "missing \(key)") }
            return value
        }
        let id = try str("id")
        switch method {
        case "sessions.switch_options":
            let session = try find(id)
            let options = lock.withLock { switchOptionsOverride } ?? Self.engineOptions(for: session)
            return try JSONValue(encoding: options)
        case "sessions.switch_engine":
            return try switchEngine(id: id, params: params)
        case "sessions.switch_cancel":
            return try JSONValue(encoding: try mutate(id) { $0.switching = nil })
        case "sessions.on_limit":
            let onLimit: OnLimit? = try params["on_limit"].map { try CoreJSON.decoder.decode(OnLimit.self, from: try CoreJSON.encoder.encode($0)) }
            return try JSONValue(encoding: try mutate(id) { $0.onLimit = onLimit })
        case "sessions.conversation":
            let word = try str("agent")
            guard let agent = AgentKind(rawValue: word) else { throw RPCFailure(-32602, "agent is not a kind") }
            let session = try find(id)
            let tab = session.engines.first { $0.agent == agent }
            guard tab != nil || agent == session.agent else { throw RPCFailure(CoreError.notFoundCode, "the agent has no tab for \(word)") }
            let key = "\(word):\(tab?.conversationId ?? "\(id)-\(word)")"
            let messages = lock.withLock { conversationMessages[key] ?? [] }
            // As Core does: without `from`, the last ones.
            let count = max(params["count"]?.intValue ?? 60, 0)
            var from = min(max(params["from"]?.intValue ?? messages.count - count, 0), messages.count)
            let end = min(from + count, messages.count)
            if let cap = conversationPageCap { from = max(from, end - cap) }
            let page = ConversationView(key: key, agent: agent, title: "Conversation", project: "", folder: "",
                                        messages: Array(messages[from..<end]), earlier: from > 0, later: end < messages.count)
            return try JSONValue(encoding: page)
        default:
            throw RPCFailure(-32601, "unknown method \(method)")
        }
    }

    private func switchEngine(id: String, params: JSONValue) throws -> JSONValue {
        guard let word = params["agent"]?.stringValue, let target = AgentKind(rawValue: word), AgentKind.switchEngines.contains(target) else {
            throw RPCFailure(-32602, "agent is not an engine")
        }
        let whenWord = params["when"]?.stringValue
        let acceptGaps = params["accept_gaps"]?.boolValue == true
        lock.withLock { switchRequests.append(params) }

        let session = try find(id)
        if target == session.agent { throw RPCFailure(-32602, "the agent already runs \(word)") }
        let options = lock.withLock { switchOptionsOverride } ?? Self.engineOptions(for: session)
        if options.first(where: { $0.agent == target })?.available == false {
            throw Self.refused("unavailable", "\(word) cannot start here")
        }
        // As Core: a switch that waits, for the turn or for the owner's word, can be gone on with.
        if let phase = session.switching?.phase, ![.finishing, .asks].contains(phase) { throw Self.refused("busy", "another change of this agent is under way") }
        let working = Self.isWorking(session)
        if working && whenWord == nil { throw Self.refused("working", "the agent works: say when the switch is to happen") }
        let gaps = lock.withLock { switchGaps[id] ?? [] }
        if !gaps.isEmpty && !acceptGaps { throw Self.refused("gaps", "not all of the conversation could be read", gaps: gaps) }

        if working && whenWord == "finished" {
            return try JSONValue(encoding: try mutate(id) { $0.switching = Switching(to: target, phase: .finishing) })
        }
        return try JSONValue(encoding: try mutate(id) { FakeCoreState.changeEngine(&$0, to: target, now: Date()) })
    }

    /// What Core does when the engine changes: the old engine's tab is paused with its conversation, and the entry of the
    /// engine that works keeps only its name. The app's Session has no field for the working conversation, so its id is
    /// made from the session's and the engine's.
    static func changeEngine(_ session: inout Session, to target: AgentKind, now: Date) {
        var tabs = session.engines
        if !tabs.contains(where: { $0.agent == session.agent }) { tabs.insert(EngineTab(agent: session.agent), at: 0) }
        for index in tabs.indices where tabs[index].agent == session.agent {
            tabs[index] = EngineTab(agent: session.agent, conversationId: "\(session.id)-\(session.agent.rawValue)", agentStarted: true,
                                    pausedAt: now, limitResetsAt: session.limitStop?.resetsAt)
        }
        if let index = tabs.firstIndex(where: { $0.agent == target }) {
            tabs[index] = EngineTab(agent: target)
        } else {
            tabs.append(EngineTab(agent: target))
        }
        session.agent = target
        session.engines = tabs
        session.switching = nil
        session.limitStop = nil
        session.state = .running
        session.waitingReason = nil
    }

    static func isWorking(_ session: Session) -> Bool {
        [SessionState.running, .preparing].contains(session.state) || session.question != nil
    }

    static func engineOptions(for session: Session) -> [SwitchOption] {
        AgentKind.switchEngines.map { agent in
            SwitchOption(agent: agent, available: true, hasTab: agent == session.agent || session.engines.contains { $0.agent == agent })
        }
    }

    static func refused(_ why: String, _ message: String, gaps: [String] = []) -> RPCFailure {
        var data: [String: JSONValue] = ["why": .string(why)]
        if !gaps.isEmpty { data["gaps"] = .array(gaps.map(JSONValue.string)) }
        return RPCFailure(CoreError.conflictCode, message, data: .object(data))
    }
}
