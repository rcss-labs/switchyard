import Foundation
import SwitchyardKit

/// `pulls.*` of the fake Core: what a test puts here is what is answered.
public final class FakePulls: @unchecked Sendable {
    private let lock = NSLock()
    public var enabled = false
    public var views: [String: PullView] = [:]
    public var logs: [String: CheckLog] = [:]
    public private(set) var calls: [(method: String, id: String, params: JSONValue)] = []
    /// What the next `pulls.*` call fails with.
    public var failure: RPCFailure?

    public func count(_ method: String) -> Int { lock.withLock { calls.filter { $0.method == method }.count } }

    func handle(method: String, id: String, params: JSONValue, changed: (PullView) -> Void) throws -> JSONValue {
        lock.lock()
        calls.append((method, id, params))
        let failing = failure
        failure = nil
        var view = views[id] ?? PullView(sessionId: id)
        lock.unlock()
        if let failing { throw failing }
        switch method {
        case "pulls.log":
            let check = params["check_id"]?.stringValue ?? ""
            guard let log = logs[check] else { throw RPCFailure(-32001, "no such check") }
            return try JSONValue(encoding: log)
        case "pulls.send":
            return ["text": "Check failed", "type": [["paste": "Check failed: Lint"], ["key": "enter"]], "continued": false]
        case "pulls.ready":
            if let url = params["url"]?.stringValue, url != view.pull?.url { throw RPCFailure(-32005, "the pull request is another now; look at it again") }
            view.pull?.state = .open
        case "pulls.merge":
            guard params["head_sha"]?.stringValue == view.pull?.headSha else { throw RPCFailure(-32005, "the pull request has another commit now") }
            view.pull?.state = .merged; view.pull?.mergeState = nil
        case "pulls.set_url":
            if params["url"]?.stringValue == nil { view.pull = nil }
        default: break
        }
        if method != "pulls.get" { view.pull?.fetchedAt = Date() }
        lock.withLock { views[id] = view }
        if method != "pulls.get" { changed(view) }
        return try JSONValue(encoding: view)
    }

    public static func sample(_ id: String, state: PullState = .open, merge: MergeState? = .blocked, failing: Bool = true) -> PullView {
        let checks = [
            PullCheck(id: "c1", name: "Lint", state: failing ? .failed : .passed, durationSeconds: 41, url: "https://github.com/acme/shop-api/runs/1", text: "", hasLog: true),
            PullCheck(id: "c2", name: "Unit tests", state: .passed, durationSeconds: 127, hasLog: true),
            PullCheck(id: "c3", name: "Build", state: .passed, durationSeconds: 191, hasLog: true),
            PullCheck(id: "c4", name: "Browser tests", state: failing ? .running : .passed, durationSeconds: failing ? nil : 312, hasLog: true),
        ]
        let threads = failing ? [ReviewThread(id: "t1", path: "src/upload.rs", line: 43, url: "https://github.com/acme/shop-api/pull/415#discussion_r1",
                                              comments: [ReviewComment(author: "dana-levi", body: "Send a part again when it fails. Three tries are enough.", at: Date(timeIntervalSinceNow: -900))])] : []
        return PullView(sessionId: id, pull: PullRequest(url: "https://github.com/acme/shop-api/pull/415", repo: "acme/shop-api", number: 415, title: "Send large files in parts",
                                                         state: state, branch: "switchyard/shop-61-upload-parts", headSha: "4f2a9c1", mergeState: merge, checks: checks,
                                                         threads: threads, mergeMethods: [.squash, .merge]))
    }
}
