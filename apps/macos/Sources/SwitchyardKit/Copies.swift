import Foundation
import Observation

// docs/api.md, "Copies": the worktrees and scratch folders Switchyard made, and freeing the disk from them.
// Nothing is removed by itself: only the ids the owner saw and confirmed are asked for, and Core checks each
// again when its turn comes.

public enum CopyKind: String, Codable, Sendable, Hashable {
    case worktree, scratch
    public init(from d: Decoder) throws { self = CopyKind(rawValue: try d.singleValueContainer().decode(String.self)) ?? .worktree }
}

public enum CopyMerged: String, Codable, Sendable, Hashable {
    case merged, empty, notMerged = "not_merged", unknown
    public init(from d: Decoder) throws { self = CopyMerged(rawValue: try d.singleValueContainer().decode(String.self)) ?? .unknown }
}

public struct CopyReason: Codable, Sendable, Equatable, Hashable {
    public var kind: String
    public var count: Int?
    public var names: [String]
    public init(_ kind: String, count: Int? = nil, names: [String] = []) { self.kind = kind; self.count = count; self.names = names }
    enum CodingKeys: String, CodingKey { case kind, count, names }
    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: CodingKeys.self)
        kind = try c.decode(String.self, forKey: .kind)
        count = try c.decodeIfPresent(Int.self, forKey: .count)
        names = try c.decodeIfPresent([String].self, forKey: .names) ?? []
    }

    /// Why a copy is kept, as Core's results say it.
    public var words: String {
        let n = count ?? 0
        func many(_ one: String, _ more: String) -> String { n == 1 ? "1 \(one)" : "\(n) \(more)" }
        switch kind {
        // With a count it is not one of Switchyard's agents but a program that stands in the folder.
        case "agent": return count == nil ? "an agent is working here" : "a program is working in this folder"
        case "changed": return many("file changed", "files changed")
        case "untracked": return many("new file", "new files")
        case "ignored": return many("file git ignores", "files git ignores") + (names.isEmpty ? "" : ": " + names.map(CopyText.visible).joined(separator: ", "))
        case "commits": return many("commit only here", "commits only here")
        case "no_branch": return "commits on no branch"
        case "in_progress": return "a \(names.first.map(CopyText.visible) ?? "rebase") is not finished"
        case "locked": return "locked by you"
        case "submodules": return "has submodules"
        case "scratch": return "everything here exists only here"
        default: return "could not be checked"
        }
    }
}

public struct WorkCopy: Codable, Sendable, Equatable, Identifiable {
    public var id: String
    public var host: String
    public var project: String
    public var path: String
    public var branch: String?
    public var kind: CopyKind
    public var sessionId: String?
    public var sessionName: String?
    public var bytes: Int?
    public var atLeast: Bool
    public var measuredAt: Date?
    public var merged: CopyMerged
    public var mergedAt: Date?
    public var onlyHere: [CopyReason]
    public var removable: Bool
    public var finishesAgent: Bool

    public init(_ id: String, project: String, path: String, host: String = "local", branch: String? = nil, kind: CopyKind = .worktree,
                session: String? = nil, name: String? = nil, bytes: Int? = nil, atLeast: Bool = false, measuredAt: Date? = nil,
                merged: CopyMerged = .merged, mergedAt: Date? = nil, onlyHere: [CopyReason] = [], removable: Bool = true, finishesAgent: Bool = false) {
        self.id = id; self.host = host; self.project = project; self.path = path; self.branch = branch; self.kind = kind
        self.sessionId = session; self.sessionName = name; self.bytes = bytes; self.atLeast = atLeast; self.measuredAt = measuredAt
        self.merged = merged; self.mergedAt = mergedAt; self.onlyHere = onlyHere; self.removable = removable; self.finishesAgent = finishesAgent
    }
    enum CodingKeys: String, CodingKey {
        case id, host, project, path, branch, kind, sessionId = "session_id", sessionName = "session_name", bytes, atLeast = "at_least"
        case measuredAt = "measured_at", merged, mergedAt = "merged_at", onlyHere = "only_here", removable, finishesAgent = "finishes_agent"
    }
    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: CodingKeys.self)
        id = try c.decode(String.self, forKey: .id)
        host = try c.decode(String.self, forKey: .host)
        project = try c.decode(String.self, forKey: .project)
        path = try c.decode(String.self, forKey: .path)
        branch = try c.decodeIfPresent(String.self, forKey: .branch)
        kind = try c.decode(CopyKind.self, forKey: .kind)
        sessionId = try c.decodeIfPresent(String.self, forKey: .sessionId)
        sessionName = try c.decodeIfPresent(String.self, forKey: .sessionName)
        bytes = try c.decodeIfPresent(Int.self, forKey: .bytes)
        atLeast = try c.decodeIfPresent(Bool.self, forKey: .atLeast) ?? false
        measuredAt = try c.decodeIfPresent(Date.self, forKey: .measuredAt)
        merged = try c.decode(CopyMerged.self, forKey: .merged)
        mergedAt = try c.decodeIfPresent(Date.self, forKey: .mergedAt)
        onlyHere = try c.decodeIfPresent([CopyReason].self, forKey: .onlyHere) ?? []
        removable = try c.decode(Bool.self, forKey: .removable)
        finishesAgent = try c.decodeIfPresent(Bool.self, forKey: .finishesAgent) ?? false
    }

    /// "infra · DO-4580-ebs-tags"; a scratch folder by its agent or its own name.
    public var label: String {
        let folder = CopyText.visible((path as NSString).lastPathComponent)
        let base = kind == .scratch || project.isEmpty
            ? "\(sessionName.map(CopyText.visible) ?? folder) · scratch folder"
            : "\(CopyText.visible((project as NSString).lastPathComponent)) · \(branch.map(CopyText.visible) ?? folder)"
        return host == "local" ? base : "\(base) · on \(CopyText.visible(host))"
    }

    private func mergedWords(now: Date) -> String {
        switch merged {
        case .merged:
            guard let mergedAt else { return "merged" }
            let days = Calendar.current.dateComponents([.day], from: Calendar.current.startOfDay(for: mergedAt), to: Calendar.current.startOfDay(for: now)).day ?? 0
            return days <= 0 ? "merged today" : days == 1 ? "merged yesterday" : "merged \(days) days ago"
        case .empty: return "no commits of its own"
        case .notMerged: return "not merged"
        case .unknown: return "not known to be merged"
        }
    }

    /// The second line of its row.
    public func summary(now: Date) -> String {
        let merged = kind == .scratch ? [] : [mergedWords(now: now)]
        if removable { return (merged + ["nothing unsaved"] + (finishesAgent ? ["its agent will be finished"] : [])).joined(separator: " · ") }
        if !onlyHere.isEmpty { return (merged + onlyHere.map(\.words)).joined(separator: " · ") }
        if self.merged == .merged || self.merged == .empty { return (merged + ["its agent has not finished"]).joined(separator: " · ") }
        return "not known to be merged"
    }

    public var sizeText: String {
        guard let bytes else { return "not measured" }
        return (atLeast ? "more than " : "") + CopyFigures.size(bytes)
    }
}

public struct RemovedCopy: Codable, Sendable, Equatable, Identifiable {
    public var id: String
    public var host: String
    public var project: String
    public var path: String
    public var branch: String?
    public var head: String
    public var bytes: Int?
    public var removedAt: Date
    public var sessionId: String?
    /// The removal was asked for and it is not known yet what became of it.
    public var notKnown = false
    public init(_ id: String, project: String, path: String, host: String = "local", branch: String? = nil, head: String = "abc",
                bytes: Int? = nil, removedAt: Date = Date(), session: String? = nil) {
        self.id = id; self.host = host; self.project = project; self.path = path; self.branch = branch; self.head = head
        self.bytes = bytes; self.removedAt = removedAt; self.sessionId = session
    }
    enum CodingKeys: String, CodingKey { case id, host, project, path, branch, head, bytes, removedAt = "removed_at", sessionId = "session_id", notKnown = "not_known" }
    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: CodingKeys.self)
        id = try c.decode(String.self, forKey: .id)
        host = try c.decode(String.self, forKey: .host)
        project = try c.decode(String.self, forKey: .project)
        path = try c.decode(String.self, forKey: .path)
        branch = try c.decodeIfPresent(String.self, forKey: .branch)
        head = try c.decode(String.self, forKey: .head)
        bytes = try c.decodeIfPresent(Int.self, forKey: .bytes)
        removedAt = try c.decode(Date.self, forKey: .removedAt)
        sessionId = try c.decodeIfPresent(String.self, forKey: .sessionId)
        notKnown = try c.decodeIfPresent(Bool.self, forKey: .notKnown) ?? false
    }
    public var label: String {
        let base = "\(CopyText.visible((project as NSString).lastPathComponent)) · \(CopyText.visible(branch ?? (path as NSString).lastPathComponent))"
        return host == "local" ? base : "\(base) · on \(CopyText.visible(host))"
    }
}

public enum FreeState: String, Codable, Sendable, Equatable {
    case removed, kept, notKnown = "not_known"
    public init(from d: Decoder) throws { self = FreeState(rawValue: try d.singleValueContainer().decode(String.self)) ?? .notKnown }
}

public struct FreeResult: Codable, Sendable, Equatable {
    public var id: String
    public var state: FreeState
    public var removed: Bool
    public var reason: String?
    public init(_ id: String, removed: Bool, reason: String? = nil, state: FreeState? = nil) {
        self.id = id; self.removed = removed; self.reason = reason; self.state = state ?? (removed ? .removed : .kept)
    }
    enum CodingKeys: String, CodingKey { case id, state, removed, reason }
    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: CodingKeys.self)
        id = try c.decode(String.self, forKey: .id)
        removed = try c.decode(Bool.self, forKey: .removed)
        reason = try c.decodeIfPresent(String.self, forKey: .reason)
        state = try c.decodeIfPresent(FreeState.self, forKey: .state) ?? (removed ? .removed : .kept)
    }
}

public struct FreeJob: Codable, Sendable, Equatable {
    public var total: Int
    public var done: Int
    public var current: String?
    public var freedBytes: Int
    public var results: [FreeResult]
    public var stopping: Bool
    /// nil while it runs.
    public var finishedAt: Date?
    public init(total: Int, done: Int = 0, current: String? = nil, freed: Int = 0, results: [FreeResult] = [], stopping: Bool = false, finished: Date? = nil) {
        self.finishedAt = finished
        self.total = total; self.done = done; self.current = current; self.freedBytes = freed; self.results = results; self.stopping = stopping
    }
    enum CodingKeys: String, CodingKey { case total, done, current, freedBytes = "freed_bytes", results, stopping, finishedAt = "finished_at" }
}

public struct Copies: Codable, Sendable, Equatable {
    public var state: String
    public var count: Int
    public var bytes: Int
    public var removableCount: Int
    public var removableBytes: Int
    /// nil in an event when only the job moved.
    public var copies: [WorkCopy]?
    public var removed: [RemovedCopy]
    public var job: FreeJob?
    public var notListed: [String]
    /// By project: the names the owner counts as build output.
    /// There whenever `copies` is.
    public var buildNames: [String: [String]]?
    public init(_ copies: [WorkCopy]?, state: String = "ready", removed: [RemovedCopy] = [], job: FreeJob? = nil, notListed: [String] = []) {
        self.state = state; self.copies = copies; self.removed = removed; self.job = job; self.notListed = notListed
        count = copies?.count ?? 0
        bytes = copies?.compactMap(\.bytes).reduce(0, +) ?? 0
        removableCount = copies?.filter(\.removable).count ?? 0
        removableBytes = copies?.filter(\.removable).compactMap(\.bytes).reduce(0, +) ?? 0
    }
    enum CodingKeys: String, CodingKey {
        case state, count, bytes, removableCount = "removable_count", removableBytes = "removable_bytes", copies, removed, job, notListed = "not_listed", buildNames = "build_names"
    }
    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: CodingKeys.self)
        state = try c.decode(String.self, forKey: .state)
        count = try c.decode(Int.self, forKey: .count)
        bytes = try c.decode(Int.self, forKey: .bytes)
        removableCount = try c.decode(Int.self, forKey: .removableCount)
        removableBytes = try c.decode(Int.self, forKey: .removableBytes)
        copies = try c.decodeIfPresent([WorkCopy].self, forKey: .copies)
        removed = try c.decodeIfPresent([RemovedCopy].self, forKey: .removed) ?? []
        job = try c.decodeIfPresent(FreeJob.self, forKey: .job)
        notListed = try c.decodeIfPresent([String].self, forKey: .notListed) ?? []
        buildNames = try c.decodeIfPresent([String: [String]].self, forKey: .buildNames)
    }
}

/// A path or a file name may hold line breaks and characters that turn text around: shown so that it reads as it is.
public enum CopyText {
    public static func visible(_ text: String) -> String {
        var out = ""
        for scalar in text.unicodeScalars {
            switch scalar.value {
            case 0x0A: out += "\\n"
            case 0x0D: out += "\\r"
            case 0x09: out += "\\t"
            case 0..<0x20, 0x7F, 0x200E, 0x200F, 0x202A...0x202E, 0x2066...0x2069: out += "\\u{\(String(scalar.value, radix: 16))}"
            default: out.unicodeScalars.append(scalar)
            }
        }
        return out
    }
}

/// What the figures of the card and the button say: only what is measured is counted.
public enum CopyFigures {
    public static func size(_ bytes: Int) -> String { ByteCountFormatter.string(fromByteCount: Int64(bytes), countStyle: .file) }
    public static func count(_ n: Int) -> String { n == 1 ? "1 copy" : "\(n) copies" }

    /// The measured ones: their sum, and whether a measurement ran out of time.
    private static func measured(_ copies: [WorkCopy]) -> (text: String?, unmeasured: Int) {
        let known = copies.filter { $0.bytes != nil }
        let sum = known.compactMap(\.bytes).reduce(0, +)
        return (known.isEmpty ? nil : (known.contains(where: \.atLeast) ? "more than " : "") + size(sum), copies.count - known.count)
    }

    /// "61 GB in 23 copies".
    public static func total(_ copies: [WorkCopy]) -> String {
        let (text, unmeasured) = measured(copies)
        guard let text else { return "\(count(copies.count)), not measured yet" }
        let sentence = text.prefix(1).uppercased() + text.dropFirst()
        return "\(sentence) in \(count(copies.count))" + (unmeasured > 0 ? ", \(unmeasured) not measured" : "")
    }

    /// "Free 38 GB", naming what the button removes.
    public static func button(_ chosen: [WorkCopy]) -> String {
        let (text, unmeasured) = measured(chosen)
        guard let text else { return "Free \(count(chosen.count))" }
        return "Free \(text)" + (unmeasured > 0 ? " and \(unmeasured) not measured" : "")
    }

    /// "2 agents will be finished"; nil when none.
    public static func finishing(_ chosen: [WorkCopy]) -> String? {
        let n = chosen.filter(\.finishesAgent).count
        return n == 0 ? nil : n == 1 ? "1 agent will be finished" : "\(n) agents will be finished"
    }
}

/// What the confirmation shows: the list as it was when the owner asked.
public struct CopiesConfirmation: Equatable, Sendable {
    public var rows: [WorkCopy]
    public var excluded: Set<String> = []
    /// Asked for one copy from its own menu.
    public var only: String?
    public var chosen: [WorkCopy] { rows.filter { !excluded.contains($0.id) } }
    /// What deleting the chosen folders means, and which of them can come back.
    public var warning: String {
        let kinds = Set((chosen.isEmpty ? rows : chosen).map(\.kind))
        var out = ["The folders are deleted, with their build files."]
        if kinds.contains(.worktree) { out.append("Branches and commits stay. A worktree can be brought back for 7 days.") }
        if kinds.contains(.scratch) { out.append("A scratch folder cannot be brought back.") }
        return out.joined(separator: " ")
    }
}

public enum CopyRowState: Equatable, Sendable { case removing, waiting, unknown, kept(String) }

extension CoreClient {
    func copies(measure: Bool) async throws -> Copies { try await call("copies.list", params: .object(measure ? ["measure": .bool(true)] : [:]), timeout: \.copiesTimeout) }
    func freeCopies(_ ids: [String]) async throws -> Copies { try await call("copies.free", params: .object(["ids": .array(ids.map(JSONValue.string))]), timeout: \.copiesTimeout) }
    func stopFreeing() async throws -> Copies { try await call("copies.stop") }
    func restoreCopy(_ id: String) async throws -> Copies { try await call("copies.restore", params: .object(["id": .string(id)]), timeout: \.copiesTimeout) }
    func setBuildNames(_ project: String, _ names: [String]) async throws -> Copies {
        try await call("copies.build_names", params: .object(["project": .string(project), "names": .array(names.map(JSONValue.string))]), timeout: \.copiesTimeout)
    }
}

@MainActor @Observable
public final class CopiesModel {
    @ObservationIgnored weak var store: AppStore?
    public internal(set) var supported = false
    /// nil until the first list arrived.
    public private(set) var list: [WorkCopy]?
    public private(set) var removed: [RemovedCopy] = []
    public private(set) var job: FreeJob?
    public private(set) var notListed: [String] = []
    public private(set) var measuring = false
    public private(set) var error: String?
    public private(set) var notice: String?
    public private(set) var confirmation: CopiesConfirmation?
    public private(set) var sending = false
    public private(set) var restoring: Set<String> = []
    public private(set) var problems: [String: String] = [:]
    public private(set) var buildNames: [String: [String]] = [:]
    /// A job that ended before this is old news.
    @ObservationIgnored var startedAt = Date()
    /// Sent and not answered yet, by project.
    @ObservationIgnored private var sendingNames: [String: [Set<String>]] = [:]
    private var loads = 0
    public var loading: Bool { loads > 0 }

    private var order: [String] = []
    /// What this app asked to free and has no result for yet.
    private var requested: Set<String> = []
    /// Asked for, and the connection or the answer was lost.
    private var unknown: Set<String> = []
    /// Core said they are removed, and no list has arrived since.
    private var gone: Set<String> = []
    private var dismissed: [FreeResult]?
    /// What a copy was called while it was listed, for the result after it is gone.
    @ObservationIgnored private var labels: [String: String] = [:]
    /// Numbers the calls and the events: an answer older than what is shown is left out.
    @ObservationIgnored private var asked = 0
    @ObservationIgnored private var listTaken = 0
    @ObservationIgnored private var jobTaken = 0
    @ObservationIgnored private var lostAt = 0

    private var running: Bool { job?.current != nil }
    private var connected: Bool { store?.connection == .connected }

    /// The rows, largest first. Their places change only when there is nothing left to measure.
    public var rows: [WorkCopy] {
        let byId = Dictionary((list ?? []).map { ($0.id, $0) }, uniquingKeysWith: { a, _ in a })
        return order.compactMap { gone.contains($0) ? nil : byId[$0] }
    }

    /// The first ones, and any other that something is happening to or happened to.
    public func shownRows(all: Bool) -> [WorkCopy] {
        all ? rows : rows.enumerated().filter { $0.offset < 3 || rowState($0.element.id) != nil }.map(\.element)
    }

    /// What the button frees.
    public var freeable: [WorkCopy] { removable(nil) }

    /// Asked to be removed, and neither this app nor Core knows what became of it.
    private func isOpen(_ id: String) -> Bool {
        unknown.contains(id) || removed.contains { $0.id == id && $0.notKnown } || job?.results.contains { $0.id == id && $0.state == .notKnown } == true
    }

    /// The job, unless it ended before this app started.
    private var recentJob: FreeJob? { job.flatMap { job in job.finishedAt.map { $0 >= startedAt } ?? true ? job : nil } }

    public var busy: Bool { sending || running || !unknown.isEmpty }

    public func rowState(_ id: String) -> CopyRowState? {
        if running && job?.current == id { return .removing }
        if isOpen(id) { return .unknown }
        let result = job?.results.first { $0.id == id }
        if (running || sending) && result == nil && requested.contains(id) { return .waiting }
        if let result, result.state == .kept, recentJob != nil, job?.results != dismissed { return .kept(result.reason ?? "it was kept") }
        return nil
    }

    public var resultText: String? {
        guard unknown.isEmpty, let job = recentJob, job.current == nil, !job.results.isEmpty, job.results != dismissed else { return nil }
        let removedCount = job.results.filter { $0.state == .removed }.count
        let kept = job.results.filter { $0.state == .kept }, open = job.results.filter { $0.state == .notKnown }
        func name(_ result: FreeResult) -> String { labels[result.id] ?? "a copy" }
        var parts: [String] = []
        if removedCount > 0 { parts.append(job.freedBytes > 0 ? "Freed \(CopyFigures.size(job.freedBytes))." : "Removed \(CopyFigures.count(removedCount)).") }
        else if open.isEmpty { parts.append("Nothing was removed.") }
        if !kept.isEmpty {
            var names = kept.prefix(5).map { result in
                var reason = CopyText.visible(result.reason ?? "it was kept")
                while reason.hasSuffix(".") { reason.removeLast() }
                return "\(name(result)), \(reason)"
            }.joined(separator: "; ")
            if kept.count > 5 { names += "; and \(kept.count - 5) more" }
            parts.append("\(CopyFigures.count(kept.count)) \(kept.count == 1 ? "was" : "were") kept: \(names).")
        }
        if !open.isEmpty {
            var names = open.prefix(5).map(name).joined(separator: "; ")
            if open.count > 5 { names += "; and \(open.count - 5) more" }
            parts.append("\(CopyFigures.count(open.count)): not known yet whether \(open.count == 1 ? "it was" : "they were") removed (\(names)).")
        }
        if job.stopping && job.total > job.results.count { parts.append("Stopped before the other \(job.total - job.results.count).") }
        return parts.joined(separator: " ")
    }

    // MARK: The list

    public func load(measure: Bool = false) async {
        guard let store, supported else { return }
        asked += 1
        let number = asked
        loads += 1
        defer { loads -= 1 }
        do {
            apply(try await store.client.copies(measure: measure), number)
            error = nil
        } catch {
            if number > listTaken { self.error = error.localizedDescription }
        }
    }

    func take(_ new: Copies) {
        asked += 1
        apply(new, asked)
    }

    private func apply(_ new: Copies, _ number: Int) {
        let wasRunning = running
        if number > jobTaken {
            jobTaken = number
            job = new.job
            removed = new.removed
            measuring = new.state == "measuring"
            notListed = new.notListed
            if let names = new.buildNames { buildNames = names }
            if running { gone.formUnion(new.job?.results.filter(\.removed).map(\.id) ?? []) }
            problems = problems.filter { key, _ in key.hasPrefix("agent:") || new.removed.contains { $0.id == key } }
        }
        if let copies = new.copies, number > listTaken {
            listTaken = number
            list = copies
            error = nil
            // A list made while the job runs still holds what the job removed.
            if !running { gone = [] }
            for copy in copies { labels[copy.id] = copy.label }
            sort(copies, settled: new.state != "measuring")
            if !unknown.isEmpty && number > lostAt {
                if running { requested = unknown; notice = nil }
                else { notice = "The list was read again: what is listed here was on the disk then. What was removed is under Removed." }
                unknown = []
            }
        }
        // A job that shows up later says itself what happens.
        if !wasRunning && running { notice = nil }
        if wasRunning && !running && unknown.isEmpty {
            requested = []
            // Core's list still has the old facts of a copy it kept at the last moment.
            if job?.results.contains(where: { !$0.removed }) == true { Task { await load() } }
        }
    }

    private func sort(_ copies: [WorkCopy], settled: Bool) {
        let largestFirst = copies.sorted {
            if ($0.bytes ?? -1) != ($1.bytes ?? -1) { return ($0.bytes ?? -1) > ($1.bytes ?? -1) }
            return ($0.label, $0.id) < ($1.label, $1.id)
        }.map(\.id)
        if settled || order.isEmpty { order = largestFirst; return }
        let present = Set(largestFirst)
        let stay = order.filter(present.contains)
        let kept = Set(stay)
        order = stay + largestFirst.filter { !kept.contains($0) }
    }

    // MARK: Freeing

    private func removable(_ only: String?) -> [WorkCopy] { rows.filter { $0.removable && !isOpen($0.id) && (only == nil || $0.id == only) } }

    public func askFree(_ only: String? = nil) {
        guard !busy, connected else { return }
        let rows = removable(only)
        guard !rows.isEmpty else { return }
        notice = nil
        confirmation = CopiesConfirmation(rows: rows, only: only)
    }

    public func toggle(_ id: String) {
        guard confirmation != nil else { return }
        if confirmation?.excluded.remove(id) == nil { confirmation?.excluded.insert(id) }
    }

    /// The list is not what the owner was shown: other copies can go, or freeing one does something else.
    public var confirmationChanged: Bool {
        guard let confirmation else { return false }
        func what(_ rows: [WorkCopy]) -> Set<String> { Set(rows.map { "\($0.id)\u{0}\($0.finishesAgent)\u{0}\($0.path)\u{0}\($0.branch ?? "")" }) }
        return what(confirmation.rows) != what(removable(confirmation.only))
    }

    public func showNewList() {
        guard let old = confirmation else { return }
        let rows = removable(old.only)
        if rows.isEmpty {
            confirmation = nil
            notice = "Nothing of that can be freed now. The list shows why."
        } else {
            confirmation = CopiesConfirmation(rows: rows, excluded: old.excluded.intersection(rows.map(\.id)), only: old.only)
        }
    }

    public func cancel() { confirmation = nil }

    public func confirm() async {
        guard let store, let confirmation, !confirmationChanged, !busy, connected else { return }
        let ids = confirmation.chosen.map(\.id)
        guard !ids.isEmpty else { return }
        self.confirmation = nil
        sending = true
        requested = Set(ids)
        dismissed = nil
        // The results of an earlier job say nothing about this one.
        job = nil
        notice = nil
        asked += 1
        let number = asked
        defer { sending = false }
        do {
            apply(try await store.client.freeCopies(ids), number)
        } catch CoreError.rpc(_, let message) {
            // Core refused: nothing was taken up.
            requested = []
            notice = "Nothing was removed: \(message)"
            await load()
        } catch {
            if !requested.isEmpty { lost(requested) }
            await load()
        }
    }

    private func lost(_ ids: Set<String>) {
        // What already has a result keeps it.
        unknown.formUnion(ids.subtracting(gone).subtracting(job?.results.map(\.id) ?? []))
        requested = []
        job?.current = nil
        lostAt = asked
        guard !unknown.isEmpty else { return }
        notice = "Core did not answer: it is not known whether the copies were removed. The list is read again when Core answers."
    }

    public func connectionLost() {
        // Whatever is still on its way belongs to the old connection.
        asked += 1
        listTaken = asked
        jobTaken = asked
        guard sending || running else { return }
        lost(requested.isEmpty ? Set([job?.current].compactMap { $0 }) : requested)
    }

    public func stop() async {
        guard let store, running, job?.stopping != true else { return }
        asked += 1
        let number = asked
        do { apply(try await store.client.stopFreeing(), number) } catch { notice = error.localizedDescription }
    }

    public func dismissResult() { dismissed = job?.results }

    // MARK: Bringing back

    public func restore(_ id: String) async {
        guard let store, !running, removed.contains(where: { $0.id == id && !$0.notKnown }), restoring.insert(id).inserted else { return }
        defer { restoring.remove(id) }
        problems[id] = nil
        asked += 1
        let number = asked
        do {
            apply(try await store.client.restoreCopy(id), number)
        } catch CoreError.rpc(_, let message) {
            problems[id] = message
        } catch {
            problems[id] = "It is not known whether it was brought back. The list is read again."
            await load()
        }
    }

    /// The entry of `removed` that holds the copy of this agent.
    public func removedCopy(of session: Session) -> RemovedCopy? {
        removed.first { $0.sessionId == session.id || ($0.path == session.path && $0.host == session.host) }
    }

    /// "Bring back" on an agent's page.
    public func restoreCopy(of session: Session) async {
        let key = "agent:\(session.id)"
        problems[key] = nil
        if removedCopy(of: session) == nil { await load() }
        guard let entry = removedCopy(of: session) else {
            problems[key] = error ?? "Switchyard cannot bring this copy back any more."
            return
        }
        if entry.notKnown {
            problems[key] = "It is not known yet whether it was removed."
            return
        }
        await restore(entry.id)
    }

    /// The problem of bringing the copy of this agent back, if there is one.
    public func problem(of session: Session) -> String? {
        problems["agent:\(session.id)"] ?? removedCopy(of: session).flatMap { problems[$0.id] }
    }

    public func isRestoring(_ session: Session) -> Bool { removedCopy(of: session).map { restoring.contains($0.id) } ?? false }

    // MARK: Build output

    /// Core replaces a project's names with what it is sent: the ones it has, and the ones still on their way,
    /// are sent again with the new one.
    public func countAsBuild(_ name: String, project: String) async {
        guard let store, !project.isEmpty, let base = Self.buildName(name) else { return }
        let names = (sendingNames[project] ?? []).reduce(Set(buildNames[project] ?? [])) { $0.union($1) }.union([base])
        sendingNames[project, default: []].append(names)
        defer {
            if let at = sendingNames[project]?.firstIndex(of: names) { sendingNames[project]?.remove(at: at) }
        }
        asked += 1
        let number = asked
        do { apply(try await store.client.setBuildNames(project, names.sorted()), number) }
        catch { notice = error.localizedDescription }
    }

    /// The file or folder name of an ignored path; nil when it cannot be sent as one (a name Core cut at 200).
    public static func buildName(_ path: String) -> String? {
        let name = (path as NSString).lastPathComponent
        return name.isEmpty || name == "/" || path.count >= 200 ? nil : name
    }
}
