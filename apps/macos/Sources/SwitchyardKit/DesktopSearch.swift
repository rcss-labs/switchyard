import Foundation

// The Mac's part of the desktop's search: what the Spotlight index holds, what changed, and what a
// `switchyard://` address means. docs/api.md, "Desktop search"; nothing here draws or acts.

/// Characters (Unicode scalar values) of the text for a New agent form, of an item's title and of an
/// Inbox item's id, as in crates/proto/src/launcher.rs.
private let textMost = 2000, titleMost = 120, itemIdMost = 512, agentIdMost = 64

/// Line breaks and tabs become spaces, other control characters are dropped, then trimmed and cut.
/// Scalar by scalar: "\r\n" is one Character but two spaces.
private func cleanText(_ text: String, most: Int = textMost) -> String {
    var spaced = String.UnicodeScalarView()
    for scalar in text.unicodeScalars {
        switch scalar {
        case "\n", "\r", "\t", "\u{2028}", "\u{2029}": spaced.append(" ")
        default: if scalar.properties.generalCategory != .control { spaced.append(scalar) }
        }
    }
    let space = { (scalar: Unicode.Scalar) in scalar.properties.isWhitespace }
    var cut = spaced.drop(while: space).prefix(most)
    while let last = cut.last, space(last) { cut = cut.dropLast() }
    return String(String.UnicodeScalarView(cut))
}

/// Percent decoding that refuses a broken escape and bytes that are no UTF-8, the same on every Foundation.
private func percentDecoded(_ text: Substring) -> String? {
    var bytes: [UInt8] = []
    var rest = text.utf8[...]
    while let byte = rest.popFirst() {
        guard byte == UInt8(ascii: "%") else { bytes.append(byte); continue }
        let hex = rest.prefix(2)
        guard hex.count == 2, hex.allSatisfy({ Character(Unicode.Scalar($0)).isHexDigit }),
              let value = UInt8(String(decoding: hex, as: UTF8.self), radix: 16) else { return nil }
        bytes.append(value)
        rest = rest.dropFirst(2)
    }
    return String(bytes: bytes, encoding: .utf8)
}

/// Where the search can lead.
public enum OpenPlace: Equatable, Sendable {
    case agent(String)
    /// The agent at its question.
    case ask(String)
    case item(String)
    /// The New agent form with this text. Nothing is started.
    case new(text: String)
    case questions, show

    /// A place as it is written: `agent:ID`, `ask:ID`, `item:ID`, `new`, `questions`, `show`.
    public init?(place: String) {
        switch place {
        case "new": self = .new(text: "")
        case "questions": self = .questions
        case "show": self = .show
        default:
            // By scalars: a combining mark after the colon must not hide it.
            let scalars = place.unicodeScalars
            guard let colon = scalars.firstIndex(of: ":") else { return nil }
            self.init(kind: String(scalars[..<colon]), id: String(scalars[scalars.index(after: colon)...]))
        }
    }

    private init?(kind: String, id: String) {
        let scalars = id.unicodeScalars
        let agentId = (1...agentIdMost).contains(scalars.count)
            && scalars.allSatisfy { $0.isASCII && (Character($0).isLetter || Character($0).isNumber || $0 == "-" || $0 == "_") }
        let itemId = (1...itemIdMost).contains(scalars.count) && !scalars.contains { $0.properties.generalCategory == .control }
        switch kind {
        case "agent" where agentId: self = .agent(id)
        case "ask" where agentId: self = .ask(id)
        case "item" where itemId: self = .item(id)
        default: return nil
        }
    }

    /// Its written form; the text of `new` goes beside it.
    public var place: String {
        switch self {
        case .agent(let id): "agent:\(id)"
        case .ask(let id): "ask:\(id)"
        case .item(let id): "item:\(id)"
        case .new: "new"
        case .questions: "questions"
        case .show: "show"
        }
    }

    /// What a `switchyard://` address opens; anything it should not say only shows the window.
    public init(address: URL) { self = OpenPlace.read(address.absoluteString) ?? .show }

    /// Read from the address as written: Foundation's parts differ between Linux and the Mac.
    private static func read(_ address: String) -> OpenPlace? {
        let scheme = "switchyard://"
        guard address.prefix(scheme.count).lowercased() == scheme, !address.contains("#") else { return nil }
        let parts = address.dropFirst(scheme.count).split(separator: "?", maxSplits: 1, omittingEmptySubsequences: false)
        // Split first, decode after: a `%2F` is part of the id, never a second part.
        let path = parts[0].split(separator: "/", omittingEmptySubsequences: false)
        // A port or a user makes it another word than these.
        let kind = String(path[0])
        let query = parts.count > 1 ? parts[1] : nil
        switch kind {
        case "new":
            guard path.dropFirst().allSatisfy(\.isEmpty), path.count <= 2 else { return nil }
            guard let query, !query.isEmpty else { return .new(text: "") }
            guard query.hasPrefix("text="), !query.contains("&"), let text = percentDecoded(query.dropFirst(5)) else { return nil }
            return .new(text: cleanText(text))
        case "questions":
            return path.dropFirst().allSatisfy(\.isEmpty) && path.count <= 2 && query == nil ? .questions : nil
        default:
            guard path.count == 2, query == nil, let id = percentDecoded(path[1]) else { return nil }
            return OpenPlace(kind: kind, id: id)
        }
    }
}

/// One item of the search index. `id` is its place as a string.
public struct SearchItem: Equatable, Sendable {
    public let id: String
    public let title: String
    public let detail: String
    public let place: OpenPlace
    public init(id: String, title: String, detail: String, place: OpenPlace) {
        self.id = id; self.title = title; self.detail = detail; self.place = place
    }
}

/// What the index should hold: names, ticket keys, projects, branches and, with their switch, the
/// titles of Inbox items. Never a state, which would be stale once the app closes, and nothing an
/// agent or a ticket says. With names off, nothing at all.
public func searchItems(sessions: [Session], items: [SourceItem], settings: LauncherSettings) -> [SearchItem] {
    guard settings.agents else { return [] }
    func indexed(_ kind: (String) -> OpenPlace, _ id: String, title: String, detail: String) -> SearchItem? {
        // An id that cannot be read back could not be opened.
        guard let place = OpenPlace(place: kind(id).place) else { return nil }
        return SearchItem(id: place.place, title: cleanText(title, most: titleMost), detail: cleanText(detail), place: place)
    }
    let byId = Dictionary(items.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
    let agents = sessions.compactMap { session in
        let item = session.sourceItemId.flatMap { byId[$0] }
        var title = session.name
        if let item {
            if item.source == .slack { title = withoutSlackId(title, item.externalId) }
            // An AWS item's `readableId` is a word, never its account.
            let key = item.readableId
            if !title.contains(key) { title = "\(key) \(title)" }
        }
        // The folder's name only, never the folders above it.
        let detail = [session.folderName ?? "Scratch", session.branch].compactMap { $0 }.filter { !$0.isEmpty }
        return indexed(OpenPlace.agent, session.id, title: title, detail: detail.joined(separator: " \u{b7} "))
    }
    guard settings.inbox else { return agents }
    return agents + items.filter { !$0.dismissed }.compactMap {
        indexed(OpenPlace.item, $0.id, title: $0.title, detail: sourceName($0.source))
    }
}

/// A Slack message's ids are read by nobody: the name without them, as Core's matcher shows it.
private func withoutSlackId(_ name: String, _ id: String) -> String {
    guard !id.isEmpty, name.hasPrefix(id) else { return name }
    let rest = name.dropFirst(id.count).drop { " :\u{b7}-".contains($0) }
    return rest.isEmpty ? name : String(rest)
}

private func sourceName(_ source: SourceKind) -> String {
    switch source {
    case .jira: "Jira"
    case .github: "GitHub"
    case .slack: "Slack"
    case .yumdrake: "Yumdrake"
    case .aws: "AWS"
    }
}

/// The keys of the agents' terminals after a place opened an agent: a key that is still held from the search
/// or the browser must not answer the agent's own dialog. Its repeats go nowhere until a key is pressed anew.
public struct PlaceKeys: Equatable, Sendable {
    private var held = false
    public init() {}
    public mutating func placed() { held = true }
    /// Call for every key that goes down in a terminal: whether it goes to the program.
    public mutating func passes(isRepeat: Bool) -> Bool {
        if !isRepeat { held = false }
        return !held
    }
}

public struct IndexChange: Equatable {
    public let put: [SearchItem]
    public let delete: [String]
    public init(put: [SearchItem], delete: [String]) { self.put = put; self.delete = delete }
}

public func indexChange(from old: [SearchItem], to new: [SearchItem]) -> IndexChange {
    let before = Dictionary(old.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
    let kept = Set(new.map(\.id))
    return IndexChange(put: new.filter { before[$0.id] != $0 }, delete: old.map(\.id).filter { !kept.contains($0) })
}

public protocol SearchIndexWriting: Sendable {
    func put(_ items: [SearchItem]) async throws
    func delete(ids: [String]) async throws
    func deleteAll() async throws
}

public struct IndexFailure: Error, Equatable, Sendable {
    public let message = "Could not clear the search index. Try again."
    public init() {}
}

/// Keeps the index in step with the app. Writes go one after the other: an actor lets another call in
/// at every `await`, and a slow write must not finish after the delete that switched names off.
public actor SearchIndexKeeper {
    private let writer: any SearchIndexWriting
    private var latest: (sessions: [Session], items: [SourceItem], settings: LauncherSettings)?
    /// What the index holds; nil when that is not known, as at the start or after a failed write.
    private var written: [SearchItem]?
    private var turningOff = 0
    /// Switched off here while the settings still say on: an event must not put the names back.
    private var heldOff = false
    private var tail: Task<Void, Never>?

    public init(writer: any SearchIndexWriting) { self.writer = writer }

    /// Call in the order of the changes: the last call says what the index holds.
    /// False when the writing failed.
    @discardableResult
    public func follow(sessions: [Session], items: [SourceItem], settings: LauncherSettings) async -> Bool {
        latest = (sessions, items, settings)
        if !settings.agents { heldOff = false }
        return await queue { await $0.write() }.value
    }

    /// Deletes every item, and answers when that is done. The keeper then stays off until the settings
    /// it follows have said off, or `turnOn()`.
    public func turnOff() async -> Result<Void, IndexFailure> {
        turningOff += 1
        heldOff = latest?.settings.agents ?? true
        let cleared = queue { await $0.clear() }
        return await cleared.value
    }

    /// The switch stays or goes back on, as when its setting could not be saved.
    public func turnOn() async {
        heldOff = false
        _ = await queue { await $0.write() }.value
    }

    private func queue<T: Sendable>(_ operation: @escaping @Sendable (isolated SearchIndexKeeper) async -> T) -> Task<T, Never> {
        let previous = tail
        let task = Task {
            await previous?.value
            return await operation(self)
        }
        tail = Task { _ = await task.value }
        return task
    }

    private func clear() async -> Result<Void, IndexFailure> {
        defer { turningOff -= 1 }
        do {
            try await writer.deleteAll()
            written = []
            return .success(())
        } catch {
            written = nil
            // A later turnOff, still waiting, keeps it held.
            if turningOff == 1 { heldOff = false }
            return .failure(IndexFailure())
        }
    }

    private func write() async -> Bool {
        guard let latest else { return true }
        let names = latest.settings.agents && turningOff == 0 && !heldOff
        let target = names ? searchItems(sessions: latest.sessions, items: latest.items, settings: latest.settings) : []
        do {
            if !names {
                if written != [] { try await writer.deleteAll() }
            } else if let written {
                let change = indexChange(from: written, to: target)
                if !change.delete.isEmpty { try await writer.delete(ids: change.delete) }
                if !change.put.isEmpty { try await writer.put(change.put) }
            } else {
                // Whole: the index may hold agents that were removed while the app was closed.
                try await writer.deleteAll()
                if !target.isEmpty { try await writer.put(target) }
            }
            written = target
            return true
        } catch {
            // Part of it may be in: all of it is written again at the next change.
            written = nil
            return false
        }
    }
}
