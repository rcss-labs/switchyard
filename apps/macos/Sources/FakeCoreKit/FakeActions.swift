import Foundation
import SwitchyardKit

/// docs/api.md, "Changing an item".
public struct FakeAct: Sendable, Equatable {
    public var id: String
    public var action: String
    public var value: String?
    public var asks = false
    public init(id: String, action: String, value: String?, asks: Bool = false) { self.id = id; self.action = action; self.value = value; self.asks = asks }
}

extension FakeCoreState {
    static let people = [Person("u-dana", "Dana Levi"), Person("u-noa", "Noa Cohen"), Person("u-sam", "Sam Example"), Person("u-omer", "Omer Hazan")]

    func handleActions(method: String, params: JSONValue) throws -> JSONValue {
        guard lock.withLock({ actionsSupported }) else { throw RPCFailure(-32601, "method not found: \(method)") }
        guard let id = params["id"]?.stringValue else { throw RPCFailure(-32602, "missing id") }
        guard let item = lock.withLock({ inbox.first { $0.id == id } }) else { throw RPCFailure(CoreError.notFoundCode, "no such item") }
        // No action and no comment, and no text of an AWS item to an AI.
        if item.source == .aws { throw RPCFailure(-32602, "an AWS item takes no action") }
        switch method {
        case "inbox.people":
            let query = params["query"]?.stringValue ?? ""
            return try JSONValue(encoding: Self.people.filter { query.isEmpty || $0.name.localizedCaseInsensitiveContains(query) })
        case "inbox.draft_comment":
            let what = item.source == .github ? "I read the change and ran the plan." : "I looked into it and have a plan."
            return .object(["text": .string("\(what) Next I will add the change and report here when it is applied.")])
        default:
            guard let action = params["action"]?.stringValue else { throw RPCFailure(-32602, "missing action") }
            let value = params["value"]?.stringValue
            guard let offered = item.detail?.actions.first(where: { $0.id == action }) else { throw RPCFailure(-32602, "\(action) does not fit this item") }
            if let reason = offered.blocked { throw RPCFailure(CoreError.refusedCode, reason, data: ["reason": .string(reason)]) }
            var asks = false
            if case .bool(true)? = params["asks"] { asks = true }
            lock.withLock { actRequests.append(FakeAct(id: id, action: action, value: value, asks: asks)) }
            var changed = try mutateItem(id) { Self.apply(offered, value: value, to: &$0) }
            var answer = try JSONValue(encoding: changed)
            if let problem = lock.withLock({ actDetailError }), case .object(var o) = answer {
                changed.detail = changed.detail.map { ItemDetail(typeLabel: $0.typeLabel, chips: $0.chips) }
                answer = try JSONValue(encoding: changed)
                if case .object(let short) = answer { o = short }
                o["detail_error"] = .string(problem)
                return .object(o)
            }
            return answer
        }
    }

    private static func apply(_ action: ItemAction, value: String?, to item: inout SourceItem) {
        guard var detail = item.detail else { return }
        let option = action.options.first { $0.value == value }?.label
        func chip(_ new: ItemChip) {
            if detail.chips.isEmpty { detail.chips = [new] } else { detail.chips[0] = new }
        }
        func say(_ text: String, chip: ItemChip? = nil) {
            let title = item.source == .slack ? "Original conversation" : item.url.contains("/pull/") ? "Reviews and comments" : "Comments"
            let comment = ItemComment("Sam Example", text, at: Date(), chip: chip)
            if let i = detail.sections.firstIndex(where: { $0.title == title }) {
                detail.sections[i].comments.append(comment)
                detail.sections[i].count = detail.sections[i].count.flatMap(Int.init).map { String($0 + 1) } ?? detail.sections[i].count
            } else {
                detail.sections.append(ItemSection(title, count: "1", comments: [comment]))
            }
        }
        switch action.id {
        case "status":
            guard let option else { return }
            item.status = option
            chip(ItemChip(option, option == "Done" ? .good : .info))
        case "assign":
            let name = value == "me" ? "Sam Example" : value == "nobody" ? "Unassigned" : people.first { $0.id == value }?.name ?? "Unassigned"
            if let i = detail.facts.firstIndex(where: { $0.label.hasPrefix("Assignee") }) { detail.facts[i].text = name }
        case "comment", "reply": say(value ?? "")
        case "approve": chip(ItemChip("Approved", .good)); say(value ?? "", chip: ItemChip("Approved", .good))
        case "request_changes": chip(ItemChip("Changes requested", .bad)); say(value ?? "", chip: ItemChip("Changes requested", .bad))
        case "ready": chip(ItemChip("Open", .info)); detail.actions.removeAll { $0.id == "ready" }
        case "close":
            chip(ItemChip("Closed", .good))
            detail.actions = detail.actions.map { $0.id == "close" ? ItemAction("reopen", "Reopen", .none) : $0 }
        case "reopen":
            chip(ItemChip("Open", .info))
            detail.actions = detail.actions.map { $0.id == "reopen" ? ItemAction("close", "Close issue", .none) : $0 }
        case "assign_me":
            if let i = detail.facts.firstIndex(where: { $0.label.hasPrefix("Assignee") }) { detail.facts[i].text = "sam-example" }
        case "done": item.dismissed = true
        default: break
        }
        item.detail = detail
    }
}
