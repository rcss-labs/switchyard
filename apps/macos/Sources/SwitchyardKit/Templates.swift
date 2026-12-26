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
    /// A word of letters, digits, spaces, `-` and `_` between braces, at most 64 long: with no bound, one `{` before
    /// a long text takes seconds to look through.
    private static let pattern = try! NSRegularExpression(pattern: "\\{(?=[\\p{M} ]{0,63}[\\p{L}\\p{N}_\\-])([\\p{L}\\p{M}\\p{N} _\\-]{1,64})\\}")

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

    /// `keeping`: what was typed for another template, which stays for the blanks of the same name.
    public init(_ template: AgentTemplate, item: SourceItem?, keeping: TemplateFill? = nil) {
        self.template = template
        ticket = item.map(Self.values(of:)) ?? [:]
        values = keeping?.values ?? [:]
    }

    private static func values(of item: SourceItem) -> [String: String] {
        // What AWS wrote is not put into a prompt as if the owner had: nothing marks it off there.
        let description = item.source == .aws ? "" : item.detail?.sections.first { $0.title == "Description" }?.markdown ?? item.body
        var out = ["title": item.title, "description": description]
        // An AWS item has no number; its title is what names it.
        if let ticket = item.source == .aws ? item.title : item.number { out["ticket"] = ticket }
        if !item.url.isEmpty {
            out["link"] = item.url
            if item.source == .github, item.url.contains("/pull/") { out["pull request"] = item.url }
        }
        return out
    }

    /// Where an agent started from a ticket works: the template says whether it is a worktree at all.
    public static func workspace(_ template: AgentTemplate?, repo: String, branch: String, baseBranch: String, folder: String = "") -> WorkspaceRequest {
        switch template?.workspace ?? .worktree {
        case .worktree: return .worktree(repoPath: repo, branch: branch.isEmpty ? nil : branch, baseBranch: baseBranch.isEmpty ? nil : baseBranch)
        case .folder: return .folder(path: needsFolder(template) ? folder : template?.repoPath ?? "")
        case .scratch: return .scratch
        }
    }

    /// An "Existing folder" template that names none: the owner says which, never a folder that is not shown.
    public static func needsFolder(_ template: AgentTemplate?) -> Bool {
        template?.workspace == .folder && (template?.repoPath ?? "").isEmpty
    }

    /// The blanks the owner fills, in the order they first appear.
    public var blanks: [String] {
        Blanks.names(in: template.firstPrompt + "\n" + (template.branchPattern ?? "")).filter { ticket[$0] == nil }
    }

    /// What every filled blank stands for.
    public var filled: [String: String] {
        ticket.merging(values.filter { !$0.value.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }) { own, _ in own }
    }

    /// The owner wrote into a blank.
    public var hasTyped: Bool { values.values.contains { !$0.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty } }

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
                let number = values["ticket"] == t && values["title"] != t
                return String(Self.safe(number ? t : t.lowercased(), keeping: "._").prefix(50))
            case .blank: return ""
            }
        }.joined()
        // The cut may end in a dot or in ".lock" again.
        let short = Self.gitName(String(Self.gitName(name).prefix(100)))
        return short.isEmpty ? nil : short
    }

    /// What git takes as a branch: no empty part, no "..", no part that starts or ends with a dot or ends in ".lock".
    private static func gitName(_ name: String) -> String {
        let trim = CharacterSet(charactersIn: "-.")
        return name.split(separator: "/").map { part in
            var out = part.split(separator: "-").joined(separator: "-").split(separator: ".", omittingEmptySubsequences: true)
                .joined(separator: ".").trimmingCharacters(in: trim)
            while out.hasSuffix(".lock") { out = String(out.dropLast(5)).trimmingCharacters(in: trim) }
            return out
        }.filter { !$0.isEmpty }.joined(separator: "/")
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
    /// What "Undo" brings back next.
    public var deleted: AgentTemplate? { gone.last.flatMap { $0.draft ?? $0.template } }

    /// Edits not saved yet, by row: a template's id, or a key of its own for a new one.
    private var drafts: [String: AgentTemplate] = [:]
    private var newKeys: [String] = []
    /// The rows being saved: one save of a row at a time, or a new one would be made twice.
    public private(set) var saving: Set<String> = []
    @ObservationIgnored private var made = 0
    @ObservationIgnored private var asked = 0
    /// Counts what was changed from here, so that a list asked before a change is asked again.
    @ObservationIgnored private var changes = 0
    /// One deleted template: saved, or new and never saved.
    private struct Gone {
        let key: String
        /// nil: it was never saved.
        var template: AgentTemplate?
        var draft: AgentTemplate?
        /// The order before the delete, to put it back.
        var order: [String] = []
    }
    /// Every delete of the visit, the last one at the end.
    private var gone: [Gone] = []
    @ObservationIgnored private var deleting: Set<String> = []
    @ObservationIgnored private var undoing = false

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
        guard saving.insert(key).inserted else { return nil }
        defer { saving.remove(key) }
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
            changes += 1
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
        let before = changes
        do {
            let new = try await store.client.listTemplates()
            guard mine == asked else { return }
            // It may be the list from before that change.
            guard before == changes else { return await reload() }
            take(new)
            supported = true
            if selection == nil { selection = new.first?.id }
        } catch let e as CoreError where e.isMethodNotFound {
            list = []
            supported = false
        } catch {}
    }

    /// The list as Core has it now. Another app may have changed what is being edited here: the fields edited here
    /// stay, the others are theirs.
    private func take(_ new: [AgentTemplate]) {
        for (key, draft) in drafts where !newKeys.contains(key) && !deleting.contains(key) {
            guard let old = list.first(where: { $0.id == key }) else { continue }
            if let theirs = new.first(where: { $0.id == key }) {
                guard theirs != old else { continue }
                let merged = Self.merge(draft, since: old, onto: theirs)
                drafts[key] = merged == theirs ? nil : merged
            } else {
                var copy = draft
                copy.id = ""
                drafts[key] = nil
                let selected = selection
                let made = add(copy)
                selection = selected == key ? made : selected
                problem = "“\(old.name)” was deleted elsewhere. Your edits are kept as a new template."
            }
        }
        list = new
    }

    private static func merge(_ mine: AgentTemplate, since base: AgentTemplate, onto theirs: AgentTemplate) -> AgentTemplate {
        guard case .object(let edited)? = try? JSONValue(encoding: mine), case .object(let before)? = try? JSONValue(encoding: base),
              case .object(var out)? = try? JSONValue(encoding: theirs) else { return mine }
        for field in Set(edited.keys).union(before.keys) where edited[field] != before[field] { out[field] = edited[field] }
        return (try? CoreJSON.decoder.decode(AgentTemplate.self, from: CoreJSON.encoder.encode(JSONValue.object(out)))) ?? mine
    }

    private func attempt(_ work: (CoreClient) async throws -> Void) async -> Bool {
        guard let store else { return false }
        problem = nil
        do { try await work(store.client); changes += 1; return true }
        catch { problem = error.localizedDescription; return false }
    }

    public func delete(_ id: String) async {
        if newKeys.contains(id) {
            // One with nothing written into it is not worth an "Undo".
            if let draft = drafts[id], draft != AgentTemplate(name: "", firstPrompt: "") { gone.append(Gone(key: id, draft: draft)) }
            return revert(id)
        }
        guard let template = list.first(where: { $0.id == id }), deleting.insert(id).inserted else { return }
        defer { deleting.remove(id) }
        let order = list.map(\.id)
        guard await attempt({ try await $0.deleteTemplate(id) }) else { return }
        gone.append(Gone(key: id, template: template, draft: drafts[id], order: order))
        drafts[id] = nil
        list.removeAll { $0.id == id }
        if selection == id { selection = list.indices.contains(order.firstIndex(of: id) ?? 0) ? list[order.firstIndex(of: id) ?? 0].id : list.last?.id }
    }

    public func undoDelete() async {
        guard !undoing, let last = gone.last else { return }
        undoing = true
        defer { undoing = false }
        if let template = last.template {
            guard await write(template) != nil else { return }
            drafts[last.key] = last.draft
            await sort(last.order)
        } else {
            drafts[last.key] = last.draft
            newKeys.append(last.key)
        }
        gone.removeLast()
        selection = last.key
    }

    private func sort(_ ids: [String]) async {
        _ = await attempt { client in take(try await client.sortTemplates(ids)) }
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
        let entries = (try? CoreJSON.decoder.decode([JSONValue].self, from: data)) ?? []
        let found = entries.compactMap(Self.imported)
        let unread = entries.count - found.count
        guard !found.isEmpty else {
            return unread == 0 ? "This file has no templates." : "\(unread) \(unread == 1 ? "entry" : "entries") could not be read."
        }
        var added = 0, there = 0, failed = 0
        for var template in found {
            var same = template
            if list.contains(where: { same.id = $0.id; return same == $0 }) { there += 1; continue }
            if list.contains(where: { $0.id == template.id }) { template.id = "" }
            if await write(template) == nil { failed += 1 } else { added += 1 }
        }
        var report = "\(added) \(added == 1 ? "template" : "templates") added"
        if there > 0 { report += ", \(there) already there" }
        if unread > 0 { report += ", \(unread) could not be read" }
        if failed > 0 { report += ", \(failed) could not be added: \(problem ?? "")" }
        return report + (failed > 0 ? "" : ".")
    }

    /// nil: not a template this app can read. A workspace of a newer app must not become a worktree here.
    private static func imported(_ entry: JSONValue) -> AgentTemplate? {
        if let workspace = entry["workspace"]?.stringValue, WorkspaceKind(rawValue: workspace) == nil { return nil }
        return try? CoreJSON.decoder.decode(AgentTemplate.self, from: CoreJSON.encoder.encode(entry))
    }

    public func fromSession(_ id: String) async -> AgentTemplate? {
        var template: AgentTemplate?
        _ = await attempt { template = try await $0.templateFromSession(id) }
        if template == nil, let store, let problem { store.showToast(problem, isError: true) }
        return template
    }
}

/// A branch field that follows what the template makes until it is edited.
public struct BranchField: Equatable, Sendable {
    private var typed: String?
    public init() {}
    public var isTyped: Bool { typed != nil }
    public func shown(_ auto: String) -> String { typed ?? auto }
    public mutating func set(_ new: String, auto: String) { typed = new == auto ? nil : new }
}
