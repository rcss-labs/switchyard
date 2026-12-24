import Foundation
import Observation

// docs/api.md, "Branches". What a worktree did not tell is "not known": never 0, never "nothing".

public enum BranchColumn: String, CaseIterable, Sendable { case agent, branch, base, remote, changes, commit, pull }

extension BranchRow {
    /// A worktree that does not answer has only its agent.
    private var answered: Bool { branch != nil || head != nil || changed != nil }

    public var branchWords: String {
        if let branch { return CopyText.visible(branch) }
        if let head { return "no branch, at \(CopyText.visible(head))" }
        return "branch not known"
    }

    /// nil for a scratch folder, which has no base.
    public func baseWords(_ base: String?) -> String? {
        guard let base else { return nil }
        let name = CopyText.visible(base)
        guard ahead != nil || behind != nil else { return "against \(name): not known" }
        if ahead == 0 && behind == 0 { return "even with \(name)" }
        return "\(ahead.map { "\($0) ahead" } ?? "ahead not known"), \(behind.map { "\($0) behind" } ?? "behind not known") \(name)"
    }

    public var remoteWords: String {
        guard answered else { return "not known" }
        guard hasRemote else { return "not pushed at all" }
        guard let unpushed else { return "not known" }
        return unpushed == 0 ? "all pushed" : "\(unpushed) not pushed"
    }

    public var changesWords: String {
        guard changed != nil || untracked != nil else { return "not known" }
        if changed == 0 && untracked == 0 { return "nothing uncommitted" }
        var parts: [String] = []
        if changed != 0 { parts.append(changed.map { "\($0) changed" } ?? "changed not known") }
        if untracked != 0 { parts.append(untracked.map { "\($0) new" } ?? "new not known") }
        return parts.joined(separator: ", ")
    }

    public func notes(_ name: (String) -> String?) -> [String] {
        var notes: [String] = []
        if let inProgress { notes.append(CopyText.visible(inProgress)) }
        for other in sameBranchAs { notes.append("\(name(other) ?? "another agent") is on this branch too") }
        if let mergedBy { notes.append("already merged by the pull request of \(name(mergedBy) ?? "another agent")") }
        return notes
    }

    var needsOwner: Bool { answered && ((behind ?? 0) > 0 || (unpushed ?? 0) > 0 || !hasRemote || inProgress != nil) }
}

extension RepoBranches {
    public func fetchedLine(now: Date) -> String {
        guard let fetchedAt else { return "Remote: when it was last fetched is not known." }
        let minutes = max(0, Int(now.timeIntervalSince(fetchedAt)) / 60)
        func ago(_ n: Int, _ unit: String) -> String { "\(n) \(unit)\(n == 1 ? "" : "s") ago" }
        let when = minutes < 1 ? "just now" : minutes < 60 ? ago(minutes, "minute") : minutes < 48 * 60 ? ago(minutes / 60, "hour") : ago(minutes / 1440, "day")
        return "Remote as of the last fetch, \(when)."
    }
}

@MainActor @Observable public final class BranchesModel {
    @ObservationIgnored weak var store: AppStore?
    public internal(set) var supported = false
    public private(set) var view: Branches?
    public private(set) var error: String?
    /// The screen is shown: only then is anything read.
    @ObservationIgnored private var watching = false
    /// nil: what needs the owner first.
    public private(set) var column: BranchColumn?
    public private(set) var reversed = false
    /// By repository: why its fetch was refused.
    public private(set) var problems: [String: String] = [:]
    private var fetchingNow: Set<String> = []
    @ObservationIgnored private var asked = 0
    @ObservationIgnored private var taken = 0

    public func watch(_ on: Bool) { watching = on }
    /// Why a fetch did not work stays until its repository goes or "Fetch" is pressed again.
    func forgetError() { error = nil }

    public func isFetching(_ repo: RepoBranches) -> Bool { repo.fetching || fetchingNow.contains(repo.id) }

    func changed() { if watching { Task { await load() } } }

    public func load() async {
        guard supported, let store else { return }
        asked += 1
        let number = asked
        do { apply(try await store.client.branches(), number) }
        catch { if number > taken { self.error = error.localizedDescription } }
    }

    private func apply(_ new: Branches, _ number: Int) {
        guard number > taken else { return }
        taken = number
        view = new
        error = nil
        problems = problems.filter { id, _ in new.repos.contains { $0.id == id } }
    }

    public func fetch(_ repo: RepoBranches) async {
        guard supported, let store, !isFetching(repo) else { return }
        fetchingNow.insert(repo.id)
        defer { fetchingNow.remove(repo.id) }
        problems[repo.id] = nil
        asked += 1
        let number = asked
        do { apply(try await store.client.fetchBranches(repo: repo.repo, host: repo.host), number) }
        catch CoreError.rpc(_, let message) { problems[repo.id] = message }
        catch { problems[repo.id] = error.localizedDescription }
    }

    /// The same heading again turns the order round.
    public func sort(by new: BranchColumn) {
        reversed = column == new ? !reversed : false
        column = new
    }

    public func sortByNeed() { column = nil; reversed = false }

    private enum Key { case text(String), number(Double) }

    /// nil: not known, which stays at the end whichever way the list is turned.
    private func key(_ row: BranchRow, _ column: BranchColumn) -> Key? {
        switch column {
        case .agent: (store?.session(row.sessionId)).map { .text(store?.title(for: $0).lowercased() ?? "") }
        case .branch: row.branch.map { .text($0.lowercased()) }
        // Numbers: the most first.
        case .base: row.behind.map { .number(-Double($0) * 1_000_000 - Double(row.ahead ?? 0)) }
        case .remote: row.remoteWords == "not known" ? nil : .number(row.hasRemote ? -Double(row.unpushed ?? 0) : -.greatestFiniteMagnitude)
        case .changes: (row.changed ?? row.untracked).map { _ in .number(-Double((row.changed ?? 0) + (row.untracked ?? 0))) }
        case .commit: row.lastCommit.map { .number(-$0.at.timeIntervalSince1970) }
        case .pull: row.pull.map { .number(-Double($0.number)) }
        }
    }

    public func rows(_ repo: RepoBranches) -> [BranchRow] {
        guard let column else { return repo.rows.filter(\.needsOwner) + repo.rows.filter { !$0.needsOwner } }
        let keyed = repo.rows.map { ($0, key($0, column)) }
        let known = keyed.filter { $0.1 != nil }.enumerated().sorted { a, b in
            let order: Bool? = switch (a.element.1!, b.element.1!) {
            case (.text(let x), .text(let y)): x == y ? nil : x < y
            case (.number(let x), .number(let y)): x == y ? nil : x < y
            default: nil
            }
            guard let order else { return a.offset < b.offset }
            return order != reversed
        }.map(\.element.0)
        return known + keyed.filter { $0.1 == nil }.map(\.0)
    }
}
