import Foundation
import SwitchyardKit

extension FakeCoreState {
    /// Invented data of 0.1.14 for pictures and hand trials: old copies of the code, some kept, one removed.
    public func enableCopies(now: Date = Date()) {
        func ago(_ days: Double) -> Date { now.addingTimeInterval(-days * 86_400) }
        let gb = 1_000_000_000, infra = "/Users/me/IdeaProjects/infra", shop = "/Users/me/IdeaProjects/shop-api"
        let root = "/Users/me/switchyard/worktrees"
        func copy(_ id: String, _ project: String, _ branch: String, _ bytes: Int?, session: String? = nil, merged: CopyMerged = .merged,
                  days: Double = 9, only: [CopyReason] = [], finishes: Bool = false, atLeast: Bool = false) -> WorkCopy {
            WorkCopy(id, project: project, path: "\(root)/\((project as NSString).lastPathComponent)/\(branch)", branch: branch,
                     session: session, bytes: bytes, atLeast: atLeast, measuredAt: ago(0.125), merged: merged,
                     mergedAt: merged == .merged ? ago(days) : nil, onlyHere: only, removable: only.isEmpty && (merged == .merged || merged == .empty),
                     finishesAgent: finishes)
        }
        copiesEnabled = true
        lock.withLock {
            let all = [
                copy("a", infra, "DO-4501-eks-addons", 14 * gb, session: "s6"),
                copy("b", shop, "fix-uploads", 12 * gb, session: "s5", days: 2, finishes: true),
                copy("c", infra, "DO-4631-documentdb", 11 * gb, session: "s2", merged: .notMerged, only: [CopyReason("commits", count: 2)]),
                copy("d", shop, "PAY-311-refunds", 9 * gb, only: [CopyReason("ignored", count: 2, names: [".env", ".idea/"]), CopyReason("untracked", count: 2, names: ["notes.md", "scripts/try.sh"])]),
                copy("e", infra, "old-lint-rules", 7 * gb, days: 31, atLeast: true),
                copy("f", shop, "spike-cache", 5 * gb, merged: .empty),
                copy("g", infra, "DO-4788-share-subnets", nil, session: "s15", merged: .unknown),
                WorkCopy("h", project: "", path: "/Users/me/switchyard/scratch/s12", kind: .scratch, session: "s12", name: "Scratch sketch of the retry",
                         bytes: gb / 4, measuredAt: ago(1), merged: .unknown, onlyHere: [CopyReason("scratch")], removable: false),
            ]
            copies = Copies(all, removed: [
                RemovedCopy("r", project: infra, path: "\(root)/infra/DO-4420-rotate-keys", branch: "DO-4420-rotate-keys", bytes: 6 * gb, removedAt: ago(1), session: "s8"),
            ], notListed: ["studio: update Switchyard there"])
            copiesStopFinishes = true
        }
        _ = try? mutate("s8") { $0.copyRemovedAt = ago(1) }
    }
}
