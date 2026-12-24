import Foundation
import SwitchyardKit

extension FakeCoreState {
    /// Invented data of 0.1.13 for pictures and hand trials: an agent in circles, two agents in one file, limits.
    public func enableWatch(now: Date = Date()) {
        func ago(_ m: Double) -> Date { now.addingTimeInterval(-m * 60) }
        func ahead(_ m: Double) -> Date { now.addingTimeInterval(m * 60) }
        circlesEnabled = true
        collisionsEnabled = true
        limitsEnabled = true
        setCircles(Circles(since: ago(24), tries: 6, sample: "test upload::retry ... FAILED: port 8080 already in use",
                           command: "cargo test upload", changedAfterTry: 4), on: "s3")
        setCircles(Circles(since: ago(41), kind: .noChange, calls: 55), on: "s4")
        setLimitStop(LimitStop(.codex, window: .fiveHours, resetsAt: ahead(110)), on: "s2")
        let branches = CollisionSide("s5", name: "DO-4580 Tag untagged EBS volumes", state: .review, branch: "DO-4580-ebs-tags",
                                     ranges: [[40, 62]], pullUrl: "https://github.com/acme/infra/pull/198")
        let other = CollisionSide("s3", name: "PR 212 Review retry logic", branch: "pr-212-retries", ranges: [[55, 71]])
        var tries: [CircleTry] = []
        for n in 0..<6 {
            let changed: Bool? = n == 0 ? nil : n < 4
            tries.append(CircleTry(at: ago(Double(24 - n * 4)), command: "cargo test upload",
                                   error: "test upload::retry ... FAILED: port 8080 already in use", changedBefore: changed))
        }
        lock.withLock {
            circleTries["s3"] = tries
            collisionCards = [
                Collision(id: "c1", project: "/Users/me/IdeaProjects/infra", path: "src/client.rs", lines: .collide, sides: [branches, other], second: "s3"),
                Collision(id: "c2", project: "/Users/me/IdeaProjects/infra", path: "Cargo.lock", lines: .apart, sides: [branches, other], second: "s3", generated: true),
            ]
            collisionNotes = ["DO-4501 is on a computer whose Switchyard cannot compare files."]
            collisionDiffs["c1"] = CollisionDiff(path: "src/client.rs", sides: [
                CollisionPatch(sessionId: "s5", patch: "@@ -40,4 +40,5 @@\n fn send(&self, part: Part) {\n-    self.post(part)\n+    self.tag(&part);\n+    self.post(part)\n }"),
                CollisionPatch(sessionId: "s3", patch: "@@ -55,3 +55,6 @@\n-    self.post(part)\n+    for wait in BACKOFF {\n+        if self.post(part).is_ok() { return }\n+        sleep(wait);\n+    }", cut: true),
            ])
            limits = Limits(tools: [
                ToolLimits(.claude, source: "status_line", continuesItself: true, windows: [
                    LimitWindow(.fiveHours, minutes: 300, used: 78, resetsAt: ahead(110), asOf: ago(8), fullAt: ahead(30), outlook: .fullBeforeReset),
                    LimitWindow(.week, minutes: 10080, used: 46, resetsAt: ahead(4 * 1440), asOf: ago(8), outlook: .enough),
                ]),
                ToolLimits(.codex, credits: false, windows: [LimitWindow(.fiveHours, minutes: 300, used: 21, resetsAt: ahead(200), asOf: now, outlook: .enough)]),
                ToolLimits(.claude, host: "studio", source: "none", windows: []),
            ], waiting: [LimitWait("s2", continuesAt: ahead(111))], suggestedAgent: .codex)
        }
    }
}
