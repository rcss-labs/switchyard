import Foundation
import Observation

// docs/api.md, "Changing an item".

extension CoreClient {
    /// Sent once. Whoever calls never calls it again by itself.
    /// `asks`: the words are the question of `inbox.ready`, and Core remembers that it was asked.
    public func actOnItem(_ id: String, action: String, value: String?, asks: Bool = false) async throws -> OpenedItem {
        var o: [String: JSONValue] = ["id": .string(id), "action": .string(action)]
        if let value { o["value"] = .string(value) }
        if asks { o["asks"] = .bool(true) }
        return try await call("inbox.act", params: .object(o))
    }

    public func people(_ id: String, query: String) async throws -> [Person] {
        try await lossyList("inbox.people", params: .object(["id": .string(id), "query": .string(query)]))
    }

    public func draftComment(_ id: String) async throws -> String {
        struct Draft: Decodable, Sendable { var text: String }
        // Core gives the agent 90 s to write it.
        let draft: Draft = try await call("inbox.draft_comment", params: .object(["id": .string(id)]), timeout: \.draftTimeout)
        return draft.text
    }
}

/// What the owner is changing on items: what is typed, what is being sent, and what went wrong. It is kept by
/// item, so that another item chosen, a failure or a refresh never takes typed text away.
@MainActor @Observable
public final class ItemActions {
    @ObservationIgnored weak var store: AppStore?
    private var texts: [String: String] = [:]
    /// The action being sent, by item. One at a time: a click sends once.
    public private(set) var sending: [String: String] = [:]
    public private(set) var problems: [String: String] = [:]
    /// The list of choices that is open: the item and the action. One at most, and pictures of it can be taken.
    public var openList: String?
    public func isOpen(_ action: ItemAction, on item: String) -> Bool { openList == "\(item) \(action.id)" }
    public func setOpen(_ open: Bool, _ action: ItemAction, on item: String) {
        if open { openList = "\(item) \(action.id)" } else if isOpen(action, on: item) { openList = nil }
    }
    /// Items for which a comment is being drafted.
    public private(set) var drafting: Set<String> = []

    public func text(_ item: String) -> String { texts[item] ?? "" }
    public func setText(_ text: String, for item: String) { texts[item] = text.isEmpty ? nil : text }
    public func dismissProblem(_ item: String) { problems[item] = nil }
    var hasTypedText: Bool { texts.values.contains { !$0.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty } }

    /// A `text` action needs words.
    public func canSend(_ action: ItemAction, on item: String) -> Bool {
        guard action.blocked == nil, sending[item] == nil, !drafting.contains(item) else { return false }
        return action.input != .text || !text(item).trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }

    /// `value` is for `choice` and `person`; the text actions take what is typed for the item.
    public func send(_ action: ItemAction, value: String? = nil, on item: String) async {
        guard let store, canSend(action, on: item) else { return }
        let typed = action.input == .text || action.input == .optionalText
        let sent = text(item)
        let words = sent.trimmingCharacters(in: .whitespacesAndNewlines)
        // "Done" takes the item off the list: the selection moves on as after "Dismiss".
        let move = action.id == "done" ? store.moveOn(from: [item]) : nil
        sending[item] = action.id
        problems[item] = nil
        defer { sending[item] = nil }
        do {
            let answer = try await store.client.actOnItem(item, action: action.id, value: typed ? (words.isEmpty ? nil : sent) : value)
            // What was typed while it was on its way stays.
            if typed, text(item) == sent { texts[item] = nil }
            store.applyActed(answer)
        } catch {
            problems[item] = Self.words(for: error)
            store.comeBack(move)
            await store.readAgain(item)
        }
    }

    private static func words(for error: Error, unanswered: String = "Not sure whether it was done. Look at the item before you try again.") -> String {
        switch error as? CoreError {
        case .timeout, .notConnected: return unanswered
        default: return error.localizedDescription
        }
    }

    public func people(_ item: String, query: String) async -> [Person] {
        guard let store else { return [] }
        do { return try await store.client.people(item, query: query) }
        catch {
            problems[item] = Self.words(for: error, unanswered: "The search for people got no answer. Try again.")
            return []
        }
    }

    /// Writes a comment into the field, after what is there. It is never sent by itself.
    public func draft(_ item: String) async {
        guard let store, !drafting.contains(item), sending[item] == nil else { return }
        drafting.insert(item)
        problems[item] = nil
        defer { drafting.remove(item) }
        do {
            let draft = try await store.client.draftComment(item)
            let before = text(item)
            setText(before.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ? draft : before + "\n\n" + draft, for: item)
        } catch {
            problems[item] = Self.words(for: error, unanswered: "No draft came in time. Try again.")
        }
    }
}

/// The search of a person picker. Only the people found for what is typed now are shown, or picked with Return.
@MainActor @Observable
public final class PeopleSearch {
    public var query = ""
    private var found: [Person] = []
    private var foundFor = ""
    public init() {}
    private var typed: String { query.trimmingCharacters(in: .whitespaces) }
    public var shown: [Person] { foundFor == typed ? found : [] }
    public var first: Person? { shown.first }

    /// An answer that comes after the query changed is left out.
    public func search(_ ask: (String) async -> [Person]) async {
        let asked = typed
        guard !asked.isEmpty else { return }
        let answer = await ask(asked)
        guard asked == typed else { return }
        found = answer
        foundFor = asked
    }
}
