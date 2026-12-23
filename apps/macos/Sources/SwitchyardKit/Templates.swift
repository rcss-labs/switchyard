import Foundation
import Observation

// docs/api.md, "Templates".

/// A named way to start an agent.
public struct AgentTemplate: Codable, Sendable, Equatable, Hashable, Identifiable {
    public var id: String
    public var name: String
    public var color: ProjectColor
    /// nil: the default agent.
    public var agent: AgentKind?
    /// nil: this computer.
    public var host: String?
    public var workspace: WorkspaceKind
    /// The repository, or the folder.
    public var repoPath: String?
    public var baseBranch: String?
    public var branchPattern: String?
    public var firstPrompt: String
    /// nil: the setting.
    public var remoteControl: Bool?

    public init(id: String = "", name: String, color: ProjectColor = .grey, agent: AgentKind? = nil, host: String? = nil,
                workspace: WorkspaceKind = .worktree, repoPath: String? = nil, baseBranch: String? = nil,
                branchPattern: String? = nil, firstPrompt: String, remoteControl: Bool? = nil) {
        self.id = id; self.name = name; self.color = color; self.agent = agent; self.host = host; self.workspace = workspace
        self.repoPath = repoPath; self.baseBranch = baseBranch; self.branchPattern = branchPattern
        self.firstPrompt = firstPrompt; self.remoteControl = remoteControl
    }

    enum CodingKeys: String, CodingKey {
        case id, name, color, agent, host, workspace, repoPath = "repo_path", baseBranch = "base_branch"
        case branchPattern = "branch_pattern", firstPrompt = "first_prompt", remoteControl = "remote_control"
    }

    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: CodingKeys.self)
        id = try c.decodeIfPresent(String.self, forKey: .id) ?? ""
        name = try c.decode(String.self, forKey: .name)
        color = (try? c.decodeIfPresent(ProjectColor.self, forKey: .color)) ?? .grey
        agent = (try? c.decodeIfPresent(AgentKind.self, forKey: .agent)) ?? nil
        host = try c.decodeIfPresent(String.self, forKey: .host)
        workspace = (try? c.decodeIfPresent(WorkspaceKind.self, forKey: .workspace)) ?? .worktree
        repoPath = try c.decodeIfPresent(String.self, forKey: .repoPath)
        baseBranch = try c.decodeIfPresent(String.self, forKey: .baseBranch)
        branchPattern = try c.decodeIfPresent(String.self, forKey: .branchPattern)
        firstPrompt = try c.decodeIfPresent(String.self, forKey: .firstPrompt) ?? ""
        remoteControl = try c.decodeIfPresent(Bool.self, forKey: .remoteControl)
    }
}

/// `{name}` in a template's own text.
public enum Blanks {
    public enum Part: Equatable, Sendable {
        case text(String), filled(String), blank(String)
    }
    /// A word of letters, digits, spaces, `-` and `_` between braces.
    private static let pattern = try! NSRegularExpression(pattern: "\\{([\\p{L}\\p{M}\\p{N} _\\-]*[\\p{L}\\p{N}_\\-][\\p{L}\\p{M}\\p{N} _\\-]*)\\}")

    /// The text cut at its blanks. Only the text given here is looked through, once.
    private static func split(_ text: String) -> [(text: String, blank: String?)] {
        let all = text as NSString
        var out: [(String, String?)] = []
        var from = 0
        for match in pattern.matches(in: text, range: NSRange(location: 0, length: all.length)) {
            if match.range.location > from { out.append((all.substring(with: NSRange(location: from, length: match.range.location - from)), nil)) }
            out.append((all.substring(with: match.range), all.substring(with: match.range(at: 1))))
            from = match.range.location + match.range.length
        }
        if from < all.length { out.append((all.substring(from: from), nil)) }
        return out
    }

    public static func names(in text: String) -> [String] {
        var seen: [String] = []
        for case let name? in split(text).map(\.blank) where !seen.contains(name) { seen.append(name) }
        return seen
    }

    public static func parts(_ text: String, _ values: [String: String]) -> [Part] {
        split(text).map { piece in
            guard let name = piece.blank else { return .text(piece.text) }
            return values[name].map(Part.filled) ?? .blank(name)
        }
    }

    /// A blank with no value stays as it is written.
    public static func fill(_ text: String, _ values: [String: String]) -> String {
        parts(text, values).map { part in
            switch part {
            case .text(let t), .filled(let t): return t
            case .blank(let name): return "{\(name)}"
            }
        }.joined()
    }
}

/// One use of a template: what a ticket fills by itself and what the owner types.
public struct TemplateFill: Sendable, Equatable {
    public let template: AgentTemplate
    /// What the owner types, by blank.
    public var values: [String: String] = [:]
    private let ticket: [String: String]

    public init(_ template: AgentTemplate, item: SourceItem?) {
        self.template = template
        ticket = item.map(Self.values(of:)) ?? [:]
    }

    private static func values(of item: SourceItem) -> [String: String] {
        var out = ["title": item.title, "description": item.detail?.sections.first { $0.title == "Description" }?.markdown ?? item.body]
        if let number = item.number { out["ticket"] = number }
        if !item.url.isEmpty {
            out["link"] = item.url
            if item.source == .github, item.url.contains("/pull/") { out["pull request"] = item.url }
        }
        return out
    }

    /// Where an agent started from a ticket works: the template says whether it is a worktree at all.
    public static func workspace(_ template: AgentTemplate?, repo: String, branch: String, baseBranch: String) -> WorkspaceRequest {
        switch template?.workspace ?? .worktree {
        case .worktree: return .worktree(repoPath: repo, branch: branch.isEmpty ? nil : branch, baseBranch: baseBranch.isEmpty ? nil : baseBranch)
        case .folder: return .folder(path: template?.repoPath ?? repo)
        case .scratch: return .scratch
        }
    }

    /// The blanks the owner fills, in the order they first appear.
    public var blanks: [String] {
        Blanks.names(in: template.firstPrompt + "\n" + (template.branchPattern ?? "")).filter { ticket[$0] == nil }
    }

    /// What every filled blank stands for.
    public var filled: [String: String] {
        ticket.merging(values.filter { !$0.value.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }) { _, typed in typed }
    }

    public var isComplete: Bool { blanks.allSatisfy { filled[$0] != nil } }
    public var message: String { Blanks.fill(template.firstPrompt, filled) }

    /// The branch of the pattern, made of what git takes. nil: there is no pattern, or nothing came of it.
    public var branch: String? {
        guard let pattern = template.branchPattern, !pattern.isEmpty else { return nil }
        let values = filled
        let name = Blanks.parts(pattern, values).map { part -> String in
            switch part {
            case .text(let t): return Self.safe(t, keeping: "/._-")
            case .filled(let t):
                let number = values["ticket"] == t
                return String(Self.safe(number ? t : t.lowercased(), keeping: "._").prefix(50))
            case .blank: return ""
            }
        }.joined()
        let trim = CharacterSet(charactersIn: "-.")
        let cut = name.split(separator: "/").map { part in
            part.split(separator: "-", omittingEmptySubsequences: true).joined(separator: "-").trimmingCharacters(in: trim)
        }.filter { !$0.isEmpty }.joined(separator: "/")
        let short = String(cut.prefix(100)).trimmingCharacters(in: CharacterSet(charactersIn: "-./"))
        return short.isEmpty ? nil : short
    }

    private static func safe(_ text: String, keeping: String) -> String {
        String(text.map { $0.isLetter || $0.isNumber || keeping.contains($0) ? $0 : "-" })
    }
}

extension CoreClient {
    public func listTemplates() async throws -> [AgentTemplate] { try await lossyList("templates.list") }
    public func saveTemplate(_ template: AgentTemplate) async throws -> AgentTemplate {
        try await call("templates.save", params: .object(["template": try JSONValue(encoding: template)]))
    }
    public func deleteTemplate(_ id: String) async throws {
        let _: Empty = try await call("templates.delete", params: .object(["id": .string(id)]))
    }
    public func sortTemplates(_ ids: [String]) async throws -> [AgentTemplate] {
        try await lossyList("templates.sort", params: .object(["ids": .array(ids.map(JSONValue.string))]))
    }
    public func templateFromSession(_ id: String) async throws -> AgentTemplate {
        try await call("templates.from_session", params: .object(["id": .string(id)]))
    }
}

/// The templates of Core and what the owner has changed and not saved yet.
@MainActor @Observable
public final class TemplatesModel {
    public struct Row: Identifiable, Equatable { public let id: String; public let template: AgentTemplate; public let unsaved: Bool }
    @ObservationIgnored weak var store: AppStore?
    public private(set) var list: [AgentTemplate] = []
    /// nil until asked; false when Core does not know templates (an older Core).
    public private(set) var supported: Bool?
    public var selection: String?
    /// "Save as template" of an agent: what would be saved, for the owner to look at first.
    public var proposal: AgentTemplate?
    public private(set) var problem: String?
    public private(set) var deleted: AgentTemplate?

    /// Edits not saved yet, by row: a template's id, or a key of its own for a new one.
    private var drafts: [String: AgentTemplate] = [:]
    private var newKeys: [String] = []
    @ObservationIgnored private var made = 0
    @ObservationIgnored private var asked = 0
    /// The order before the last delete, to put it back.
    @ObservationIgnored private var orderBeforeDelete: [String] = []

    /// What the settings list: the saved ones, then the new ones.
    public var rows: [Row] {
        list.map { Row(id: $0.id, template: drafts[$0.id] ?? $0, unsaved: drafts[$0.id] != nil) }
            + newKeys.compactMap { key in drafts[key].map { Row(id: key, template: $0, unsaved: true) } }
    }

    public func shown(_ key: String) -> AgentTemplate? { drafts[key] ?? list.first { $0.id == key } }
    public func isUnsaved(_ key: String) -> Bool { drafts[key] != nil }

    public func edit(_ template: AgentTemplate, as key: String? = nil) {
        let key = key ?? template.id
        drafts[key] = list.first { $0.id == key } == template ? nil : template
    }

    /// A new one, to be written and saved.
    @discardableResult
    public func add(_ template: AgentTemplate = AgentTemplate(name: "", firstPrompt: "")) -> String {
        made += 1
        let key = "new-\(made)"
        drafts[key] = template
        newKeys.append(key)
        selection = key
        problem = nil
        return key
    }

    public func revert(_ key: String) {
        drafts[key] = nil
        problem = nil
        guard newKeys.contains(key) else { return }
        newKeys.removeAll { $0 == key }
        if selection == key { selection = list.first?.id }
    }

    public func dismissProblem() { problem = nil }

    /// The id it is saved under, or nil with `problem` saying why; what was typed stays then.
    @discardableResult
    public func save(_ key: String) async -> String? {
        guard let draft = drafts[key] else { return list.first { $0.id == key }?.id }
        guard let saved = await write(draft) else { return nil }
        // What was typed while it was on its way is still to be saved.
        if drafts[key] == draft {
            drafts[key] = nil
        } else if newKeys.contains(key), var later = drafts[key] {
            later.id = saved.id
            drafts[key] = nil
            drafts[saved.id] = later
        }
        newKeys.removeAll { $0 == key }
        if selection == key { selection = saved.id }
        return saved.id
    }

    /// Saves a template that is not a draft of the settings, for "Save as template".
    @discardableResult
    public func write(_ template: AgentTemplate) async -> AgentTemplate? {
        guard let store else { return nil }
        problem = nil
        do {
            let saved = try await store.client.saveTemplate(template)
            if let i = list.firstIndex(where: { $0.id == saved.id }) { list[i] = saved } else { list.append(saved) }
            return saved
        } catch {
            problem = error.localizedDescription
            return nil
        }
    }

    public func reload() async {
        guard let store else { return }
        asked += 1
        let mine = asked
        do {
            let new = try await store.client.listTemplates()
            guard mine == asked else { return }
            list = new
            supported = true
            if selection == nil { selection = new.first?.id }
        } catch let e as CoreError where e.isMethodNotFound {
            list = []
            supported = false
        } catch {}
    }

    private func attempt(_ work: (CoreClient) async throws -> Void) async -> Bool {
        guard let store else { return false }
        problem = nil
        do { try await work(store.client); return true }
        catch { problem = error.localizedDescription; return false }
    }

    public func delete(_ id: String) async {
        if newKeys.contains(id) { return revert(id) }
        guard let gone = list.first(where: { $0.id == id }) else { return }
        let order = list.map(\.id)
        guard await attempt({ try await $0.deleteTemplate(id) }) else { return }
        orderBeforeDelete = order
        deleted = gone
        drafts[id] = nil
        list.removeAll { $0.id == id }
        if selection == id { selection = list.indices.contains(order.firstIndex(of: id) ?? 0) ? list[order.firstIndex(of: id) ?? 0].id : list.last?.id }
    }

    public func undoDelete() async {
        guard let template = deleted, await write(template) != nil else { return }
        deleted = nil
        await sort(orderBeforeDelete)
        selection = template.id
    }

    private func sort(_ ids: [String]) async {
        _ = await attempt { client in list = try await client.sortTemplates(ids) }
    }

    public func duplicate(_ key: String) async {
        guard var copy = shown(key) else { return }
        copy.id = ""
        copy.name = String((copy.name + " copy").prefix(100))
        if let saved = await write(copy) { selection = saved.id }
    }

    /// The offsets are of `rows`; the new ones are not sorted, they have no place yet.
    public func move(from: IndexSet, to: Int) async {
        var order = list
        let moved = from.filter(order.indices.contains).map { order[$0] }
        guard !moved.isEmpty else { return }
        let before = from.filter { $0 < to }.count
        order.removeAll { moved.map(\.id).contains($0.id) }
        order.insert(contentsOf: moved, at: max(0, min(order.count, to - before)))
        list = order
        await sort(order.map(\.id))
    }

    // MARK: One file

    public func exported() throws -> Data {
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.prettyPrinted, .sortedKeys, .withoutEscapingSlashes]
        return try encoder.encode(list)
    }

    /// Adds what is not there yet and never changes a template that is. The answer says what happened.
    public func importFile(_ data: Data) async -> String {
        let found = (try? CoreJSON.decoder.decode([Lossy<AgentTemplate>].self, from: data))?.compactMap(\.value) ?? []
        guard !found.isEmpty else { return "This file has no templates." }
        var added = 0, there = 0, failed = 0
        for var template in found {
            var same = template
            if list.contains(where: { same.id = $0.id; return same == $0 }) { there += 1; continue }
            if list.contains(where: { $0.id == template.id }) { template.id = "" }
            if await write(template) == nil { failed += 1 } else { added += 1 }
        }
        var report = "\(added) \(added == 1 ? "template" : "templates") added"
        if there > 0 { report += ", \(there) already there" }
        if failed > 0 { report += ", \(failed) could not be added: \(problem ?? "")" }
        return report + (failed > 0 ? "" : ".")
    }

    public func fromSession(_ id: String) async -> AgentTemplate? {
        var template: AgentTemplate?
        _ = await attempt { template = try await $0.templateFromSession(id) }
        if template == nil, let store, let problem { store.showToast(problem, isError: true) }
        return template
    }
}
