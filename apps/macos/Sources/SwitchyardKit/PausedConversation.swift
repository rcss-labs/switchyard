import Foundation
import Observation

/// What the view of a paused tab has read of that engine's conversation: the newest page, and the ones before it.
@MainActor @Observable
public final class PausedConversationModel {
    /// What is asked for at once. Core may give less: it cuts a page that is too long at its start.
    public static let page: UInt32 = 60
    public private(set) var messages: [ConversationMessage] = []
    /// There are messages before the first one here.
    public private(set) var earlier = false
    public private(set) var loading = false
    public private(set) var problem: String?
    /// The last load of the newest page gave nothing.
    public private(set) var failed = false

    @ObservationIgnored private let engines: EngineSwitchModel
    @ObservationIgnored private let id: String
    @ObservationIgnored private let agent: AgentKind
    @ObservationIgnored private var asked = 0

    public init(engines: EngineSwitchModel, id: String, agent: AgentKind) {
        self.engines = engines; self.id = id; self.agent = agent
    }

    public func load() async {
        asked += 1
        let this = asked
        loading = true
        problem = nil
        failed = false
        do {
            let view = try await engines.conversation(id, agent: agent)
            guard this == asked else { return }
            messages = view.messages
            earlier = view.earlier == true
        } catch {
            guard this == asked else { return }
            problem = error.localizedDescription
            failed = true
        }
        loading = false
    }

    /// Core is there again: only what failed is read anew.
    public func connected() async {
        if failed { await load() }
    }

    /// The message that was on top before the page came in above it; nil when nothing came.
    @discardableResult
    public func loadEarlier() async -> UInt32? {
        guard let first = messages.first?.n else { return nil }
        let from = first > Self.page ? first - Self.page : 0
        do {
            let view = try await engines.conversation(id, agent: agent, from: from, count: first - from)
            // Not when it came twice, or the conversation was read anew meanwhile.
            guard messages.first?.n == first else { return nil }
            messages = view.messages + messages
            earlier = view.earlier == true
            problem = nil
            return view.messages.isEmpty ? nil : first
        } catch {
            problem = error.localizedDescription
            return nil
        }
    }
}
