import Foundation

// Mirrors the item layout of crates/proto/src/model.rs. Core decides what is in it; the app only draws it,
// so anything a newer Core adds is skipped, and a field that is missing is empty.

public enum ItemTone: String, Codable, Sendable, Equatable, Hashable {
    case info, good, bad, attention, neutral

    public init(from decoder: Decoder) throws {
        let raw = (try? decoder.singleValueContainer().decode(String.self)) ?? ""
        self = ItemTone(rawValue: raw) ?? .neutral
    }
}

public struct ItemChip: Codable, Sendable, Equatable, Hashable {
    public var text: String
    public var tone: ItemTone
    public init(_ text: String, _ tone: ItemTone = .neutral) { self.text = text; self.tone = tone }
    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: CodingKeys.self)
        text = try c.decodeIfPresent(String.self, forKey: .text) ?? ""
        tone = try c.decodeIfPresent(ItemTone.self, forKey: .tone) ?? .neutral
    }
}

public struct ItemFact: Codable, Sendable, Equatable, Hashable {
    public var label: String
    public var text: String
    public init(_ label: String, _ text: String) { self.label = label; self.text = text }
    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: CodingKeys.self)
        label = try c.decodeIfPresent(String.self, forKey: .label) ?? ""
        text = try c.decodeIfPresent(String.self, forKey: .text) ?? ""
    }
}

/// A row: a subtask, a linked issue, a check, an attachment.
public struct ItemLink: Codable, Sendable, Equatable, Hashable {
    public var key: String?
    public var title: String
    public var chip: ItemChip?
    public var url: String?
    /// A file of a Jira ticket, which can be given to the agent as a bundle.
    public var attachmentId: String?
    enum CodingKeys: String, CodingKey { case key, title, chip, url, attachmentId = "attachment_id" }
    public init(_ title: String, key: String? = nil, chip: ItemChip? = nil, url: String? = nil) {
        self.title = title; self.key = key; self.chip = chip; self.url = url
    }
    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: CodingKeys.self)
        key = try c.decodeIfPresent(String.self, forKey: .key)
        title = try c.decodeIfPresent(String.self, forKey: .title) ?? ""
        chip = try c.decodeIfPresent(ItemChip.self, forKey: .chip)
        url = try c.decodeIfPresent(String.self, forKey: .url)
        attachmentId = try c.decodeIfPresent(String.self, forKey: .attachmentId)
    }
}

public struct ItemComment: Codable, Sendable, Equatable, Hashable {
    public var author: String
    public var at: Date?
    /// "src/upload.rs, line 40".
    public var place: String?
    public var chip: ItemChip?
    public var markdown: String
    /// The message the owner reacted to.
    public var marked: Bool
    public init(_ author: String, _ markdown: String, at: Date? = nil, place: String? = nil, chip: ItemChip? = nil, marked: Bool = false) {
        self.author = author; self.markdown = markdown; self.at = at; self.place = place; self.chip = chip; self.marked = marked
    }
    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: CodingKeys.self)
        author = try c.decodeIfPresent(String.self, forKey: .author) ?? ""
        at = try c.decodeIfPresent(Date.self, forKey: .at)
        place = try c.decodeIfPresent(String.self, forKey: .place)
        chip = try c.decodeIfPresent(ItemChip.self, forKey: .chip)
        markdown = try c.decodeIfPresent(String.self, forKey: .markdown) ?? ""
        marked = try c.decodeIfPresent(Bool.self, forKey: .marked) ?? false
    }
}

public struct ItemSection: Codable, Sendable, Equatable, Hashable {
    public var title: String
    /// Shown after the title: "4", "2/5".
    public var count: String?
    public var collapsed: Bool
    public var markdown: String?
    public var links: [ItemLink]
    public var comments: [ItemComment]
    /// A last line in quiet text.
    public var note: String?
    public init(_ title: String, count: String? = nil, collapsed: Bool = false, markdown: String? = nil,
                links: [ItemLink] = [], comments: [ItemComment] = [], note: String? = nil) {
        self.title = title; self.count = count; self.collapsed = collapsed; self.markdown = markdown
        self.links = links; self.comments = comments; self.note = note
    }
    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: CodingKeys.self)
        title = try c.decodeIfPresent(String.self, forKey: .title) ?? ""
        count = try c.decodeIfPresent(String.self, forKey: .count)
        collapsed = try c.decodeIfPresent(Bool.self, forKey: .collapsed) ?? false
        markdown = try c.decodeIfPresent(String.self, forKey: .markdown)
        links = try c.decodeIfPresent([ItemLink].self, forKey: .links) ?? []
        comments = try c.decodeIfPresent([ItemComment].self, forKey: .comments) ?? []
        note = try c.decodeIfPresent(String.self, forKey: .note)
    }
}

public enum DigestState: String, Codable, Sendable, Equatable, Hashable {
    case working, ready, failed

    /// A state of a newer Core shows what is there, like a finished summary.
    public init(from decoder: Decoder) throws {
        let raw = (try? decoder.singleValueContainer().decode(String.self)) ?? ""
        self = DigestState(rawValue: raw) ?? .ready
    }
}

/// The summary of a Slack conversation.
public struct Digest: Codable, Sendable, Equatable, Hashable {
    public var state: DigestState
    public var problem: String?
    public init(_ state: DigestState, problem: String? = nil) { self.state = state; self.problem = problem }
    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: CodingKeys.self)
        state = try c.decodeIfPresent(DigestState.self, forKey: .state) ?? .working
        problem = try c.decodeIfPresent(String.self, forKey: .problem)
    }
}

public enum ActionInput: String, Codable, Sendable, Equatable, Hashable {
    case none, text, optionalText = "optional_text", choice, person
}

public struct ActionOption: Codable, Sendable, Equatable, Hashable {
    public var value: String
    public var label: String
    /// Opened instead of calling: a status that needs more fields than the app can ask for.
    public var url: String?
    public init(_ value: String, _ label: String, url: String? = nil) { self.value = value; self.label = label; self.url = url }
}

/// Something the owner can do to an item, as Core offers it (docs/api.md, "Changing an item").
public struct ItemAction: Codable, Sendable, Equatable, Hashable, Identifiable {
    public var id: String
    public var label: String
    public var input: ActionInput
    public var options: [ActionOption]
    /// Why it cannot be done: the action is shown disabled with this sentence.
    public var blocked: String?
    public init(_ id: String, _ label: String, _ input: ActionInput, options: [ActionOption] = [], blocked: String? = nil) {
        self.id = id; self.label = label; self.input = input; self.options = options; self.blocked = blocked
    }
    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: CodingKeys.self)
        id = try c.decode(String.self, forKey: .id)
        label = try c.decode(String.self, forKey: .label)
        input = try c.decode(ActionInput.self, forKey: .input)
        options = try c.decodeIfPresent([ActionOption].self, forKey: .options) ?? []
        blocked = try c.decodeIfPresent(String.self, forKey: .blocked)
    }
}

public struct Person: Codable, Sendable, Equatable, Hashable, Identifiable {
    public var id: String
    public var name: String
    public init(_ id: String, _ name: String) { self.id = id; self.name = name }
}

/// An item laid out as at its source. `inbox.list` sends only the type, the chips and the digest of it.
public struct ItemDetail: Codable, Sendable, Equatable, Hashable {
    public var typeLabel: String
    public var subtitle: String?
    public var chips: [ItemChip]
    public var facts: [ItemFact]
    public var sections: [ItemSection]
    public var digest: Digest?
    public var fetchedAt: Date?
    public var actions: [ItemAction]

    public init(typeLabel: String, subtitle: String? = nil, chips: [ItemChip] = [], facts: [ItemFact] = [],
                sections: [ItemSection] = [], digest: Digest? = nil, fetchedAt: Date? = nil,
                actions: [ItemAction] = []) {
        self.typeLabel = typeLabel; self.subtitle = subtitle; self.chips = chips; self.facts = facts
        self.sections = sections; self.digest = digest; self.fetchedAt = fetchedAt; self.actions = actions
    }
    enum CodingKeys: String, CodingKey {
        case typeLabel = "type_label", subtitle, chips, facts, sections, digest, fetchedAt = "fetched_at", actions
    }
    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: CodingKeys.self)
        typeLabel = try c.decodeIfPresent(String.self, forKey: .typeLabel) ?? ""
        subtitle = try c.decodeIfPresent(String.self, forKey: .subtitle)
        chips = try c.decodeIfPresent([ItemChip].self, forKey: .chips) ?? []
        facts = try c.decodeIfPresent([ItemFact].self, forKey: .facts) ?? []
        sections = try c.decodeIfPresent([ItemSection].self, forKey: .sections) ?? []
        digest = try c.decodeIfPresent(Digest.self, forKey: .digest)
        fetchedAt = try c.decodeIfPresent(Date.self, forKey: .fetchedAt)
        // One that this app cannot ask for is left out; the others stay.
        actions = (try c.decodeIfPresent([Lossy<ItemAction>].self, forKey: .actions) ?? []).compactMap(\.value)
    }
}

/// The answer of `inbox.open`: the item, and why its source did not answer.
public struct OpenedItem: Decodable, Sendable {
    public var item: SourceItem
    public var detailError: String?
    private enum Keys: String, CodingKey { case detailError = "detail_error" }
    public init(from d: Decoder) throws {
        item = try SourceItem(from: d)
        detailError = try d.container(keyedBy: Keys.self).decodeIfPresent(String.self, forKey: .detailError)
    }
}

extension ItemFact {
    /// A description or a rule, which needs the whole width.
    public var isLong: Bool { text.count > 40 }

    /// The facts in Core's order: short neighbours share a line, a long one has its own.
    public static func lines(_ facts: [ItemFact]) -> [[ItemFact]] {
        var lines: [[ItemFact]] = []
        for fact in facts {
            if !fact.isLong, lines.last?.last?.isLong == false { lines[lines.count - 1].append(fact) }
            else { lines.append([fact]) }
        }
        return lines
    }
}
