import Foundation
import Observation

// docs/api.md, "Ticket check". Every text is plain text, never markup.

public enum ReadyState: String, Codable, Sendable, Hashable {
    case working, ready, failed, off
    public init(from d: Decoder) throws { self = ReadyState(rawValue: try d.singleValueContainer().decode(String.self)) ?? .failed }
}

public struct ReadyAsk: Codable, Sendable, Equatable, Hashable {
    public var whom: String?
    /// The `action` for `inbox.act`; nil when the question cannot be sent.
    public var action: String?
    public var blocked: String?
    public init(whom: String? = nil, action: String? = nil, blocked: String? = nil) { self.whom = whom; self.action = action; self.blocked = blocked }
}

public struct TicketCheck: Codable, Sendable, Equatable {
    public var itemId: String
    public var state: ReadyState
    public var found: [String]
    public var missing: [String]
    public var question: String?
    public var ask: ReadyAsk?
    public var askedAt: Date?
    public var checkedAt: Date?
    public var problem: String?

    public init(itemId: String, state: ReadyState, found: [String] = [], missing: [String] = [], question: String? = nil,
                ask: ReadyAsk? = nil, askedAt: Date? = nil, checkedAt: Date? = nil, problem: String? = nil) {
        self.itemId = itemId; self.state = state; self.found = found; self.missing = missing; self.question = question
        self.ask = ask; self.askedAt = askedAt; self.checkedAt = checkedAt; self.problem = problem
    }

    enum CodingKeys: String, CodingKey {
        case itemId = "item_id", state, found, missing, question, ask, askedAt = "asked_at", checkedAt = "checked_at", problem
    }

    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: CodingKeys.self)
        itemId = try c.decode(String.self, forKey: .itemId)
        state = try c.decode(ReadyState.self, forKey: .state)
        found = try c.decodeIfPresent([String].self, forKey: .found) ?? []
        missing = try c.decodeIfPresent([String].self, forKey: .missing) ?? []
        question = try c.decodeIfPresent(String.self, forKey: .question)
        ask = try c.decodeIfPresent(ReadyAsk.self, forKey: .ask)
        askedAt = try? c.decodeIfPresent(Date.self, forKey: .askedAt)
        checkedAt = try? c.decodeIfPresent(Date.self, forKey: .checkedAt)
        problem = try c.decodeIfPresent(String.self, forKey: .problem)
    }

    public var headline: String {
        switch state {
        case .working: return "Checking…"
        case .failed: return "Not checked"
        case .off: return ""
        case .ready: return missing.isEmpty ? "Ready" : missing.count == 1 ? "1 thing missing" : "\(missing.count) things missing"
        }
    }
}

extension CoreClient {
    public func ready(_ id: String, refresh: Bool) async throws -> TicketCheck {
        var o: [String: JSONValue] = ["id": .string(id)]
        if refresh { o["refresh"] = .bool(true) }
        return try await call("inbox.ready", params: .object(o))
    }
}

/// "Ready for an agent?" of the items the owner opened. It only shows and sends a question: nothing waits for it.
@MainActor @Observable
public final class TicketChecks {
    @ObservationIgnored weak var store: AppStore?
    public internal(set) var supported = false
    /// One more with every new connection: what is shown is asked again then.
    public private(set) var generation = 0

    private var checks: [String: TicketCheck] = [:]
    /// The questions the owner changed, by item.
    private var drafts: [String: String] = [:]
    private var problems: [String: String] = [:]
    private var sending: Set<String> = []
    /// Numbers the calls and the events of each item: an answer older than what is shown is left out.
    @ObservationIgnored private var changed: [String: Int] = [:]

    private var isOn: Bool { supported && store?.settings.ticketCheck != false }

    /// A Jira or GitHub item, and a Slack one whose summary is ready.
    public func isShown(for item: SourceItem) -> Bool {
        guard isOn else { return false }
        return item.source == .jira || item.source == .github || item.detail?.digest?.state == .ready
    }

    public func check(_ id: String) -> TicketCheck? { checks[id].flatMap { $0.state == .off ? nil : $0 } }
    public func problem(_ id: String) -> String? { problems[id] }
    public func isSending(_ id: String) -> Bool { sending.contains(id) }

    /// Called when an item is opened; `refresh` is "Check again".
    public func load(_ id: String, refresh: Bool = false) async {
        guard let store, isOn else { return }
        let mine = (changed[id] ?? 0) + 1
        changed[id] = mine
        do {
            let answer = try await store.client.ready(id, refresh: refresh)
            guard changed[id] == mine else { return }
            checks[id] = answer
            problems[id] = nil
            dropIfOver(answer)
        } catch let e as CoreError where e.isMethodNotFound {
            supported = false
        } catch {
            // A kind of item that has no check says nothing; a check that was asked for says why.
            guard changed[id] == mine, refresh else { return }
            problems[id] = error.localizedDescription
        }
    }

    func take(_ check: TicketCheck) {
        changed[check.itemId] = (changed[check.itemId] ?? 0) + 1
        checks[check.itemId] = check
        problems[check.itemId] = nil
        dropIfOver(check)
    }

    /// No question can go any more: asked already, nothing missing, or no way to send it.
    private static func isOver(_ check: TicketCheck) -> Bool {
        check.state == .off || (check.state == .ready && (check.missing.isEmpty || check.askedAt != nil || check.ask?.action == nil))
    }

    private func dropIfOver(_ check: TicketCheck) {
        if Self.isOver(check) { drafts[check.itemId] = nil }
    }

    /// After a new connection events may be missing: what is on screen asks again. Typed words stay.
    func reset() {
        checks = [:]; problems = [:]
        for id in changed.keys { changed[id]! += 1 }
        generation += 1
    }

    public func question(_ id: String) -> String { drafts[id] ?? checks[id]?.question ?? "" }
    public func setQuestion(_ text: String, for id: String) { drafts[id] = text == checks[id]?.question ? nil : text }

    public func canAsk(_ id: String) -> Bool {
        guard let check = checks[id], check.state == .ready, !check.missing.isEmpty, check.askedAt == nil, check.ask?.action != nil else { return false }
        return !sending.contains(id) && !question(id).trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }

    /// The one click that writes into the ticket. It is never sent again by itself.
    public func ask(_ id: String) async {
        guard let store, canAsk(id), let action = checks[id]?.ask?.action else { return }
        let words = question(id)
        sending.insert(id)
        problems[id] = nil
        defer { sending.remove(id) }
        do {
            let answer = try await store.client.actOnItem(id, action: action, value: words, asks: true)
            if drafts[id] == words { drafts[id] = nil }
            if var check = checks[id], check.askedAt == nil { check.askedAt = Date(); checks[id] = check }
            store.applyActed(answer)
        } catch {
            switch error as? CoreError {
            case .timeout, .notConnected: problems[id] = "Not sure whether it was sent. Look at the ticket before you ask again."
            case .rpc(let code, let message) where code == CoreError.conflictCode:
                // Asked already, from another app.
                await load(id)
                problems[id] = message
            default: problems[id] = error.localizedDescription
            }
            await store.readAgain(id)
        }
    }

    /// The items with a question that the owner changed and has not sent.
    var typed: [String] {
        guard store?.settings.ticketCheck != false else { return [] }
        return drafts.keys.filter { id in
            drafts[id]?.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty == false && !(checks[id].map(Self.isOver) ?? false)
        }
    }
}
