import Foundation

// docs/api.md, "Switching the engine": the limit choice of an agent, as Info and Settings show it.

/// Where the limit choice of an agent comes from: its own, or the Settings default until the owner changes it there.
public enum LimitChoiceSource: Equatable, Sendable {
    case settings, agent
}

public enum LimitChoice {
    /// The choice this agent uses, and whether it is its own or follows Settings.
    public static func current(_ session: Session, settings: CoreSettings) -> (value: OnLimit, source: LimitChoiceSource) {
        if let own = session.onLimit { return (own, .agent) }
        return (settings.onLimit ?? .shipped, .settings)
    }

    /// What the owner is told when the switch is on: the conversation goes to the ticked engines without a question,
    /// and each ticked engine's own sentence about asking. Nothing while it is off.
    public static func givenAway(_ onLimit: OnLimit, kinds: AgentKinds) -> [String] {
        guard onLimit.on else { return [] }
        let sentences = EngineSwitchModel.rows(onLimit.order).map { onLimit.order[$0] }.filter(\.used).compactMap { kinds.info($0.agent)?.asksLess }.filter { !$0.isEmpty }
        return ["At a limit the conversation is given to these engines and their providers without a question."] + sentences
    }

    /// OpenCode tells no limits. Where it is ticked and a ticked engine comes after it in the order, nothing goes on by itself from it.
    public static func openCodeNote(_ onLimit: OnLimit) -> String? {
        let order = EngineSwitchModel.rows(onLimit.order).map { onLimit.order[$0] }
        guard let index = order.firstIndex(where: { $0.agent == .openCode && $0.used }), order.dropFirst(index + 1).contains(where: \.used) else { return nil }
        return "OpenCode tells no limits: nothing goes on by itself from it at its own limit."
    }
}
