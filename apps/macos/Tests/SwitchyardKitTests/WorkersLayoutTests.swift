import CoreGraphics
import Foundation
import Testing
@testable import SwitchyardKit

@Suite struct WorkersLayoutTests {
    private func main(_ state: Worker.State = .running) -> Worker { Worker(id: "main", parent: nil, kind: .main, title: "Main agent", state: state) }
    private func sub(_ id: String, _ parent: String = "main", _ state: Worker.State = .running) -> Worker {
        Worker(id: id, parent: parent, title: "Job \(id)", state: state)
    }

    /// Trees of many shapes: every worker hangs under one of those before it.
    private func tree(_ count: Int, spread: Int) -> [Worker] {
        var seed = UInt64(count &* 31 &+ spread)
        func random(_ n: Int) -> Int { seed = seed &* 6364136223846793005 &+ 1442695040888963407; return Int((seed >> 33) % UInt64(n)) }
        var out = [main()]
        for i in 1..<count {
            let parent = out[max(0, out.count - 1 - random(spread))].id
            out.append(sub("w\(i)", random(3) == 0 ? "main" : parent, random(2) == 0 ? .running : .done))
        }
        return out
    }

    private func boxes(_ layout: WorkersLayout) -> [String: CGRect] {
        Dictionary(uniqueKeysWithValues: layout.boxes.map { ($0.id, $0.frame) })
    }

    @Test func boxesNeverOverlap() {
        for count in [1, 2, 4, 5, 6, 13, 41, 60] {
            for spread in [1, 3, 9] {
                let layout = WorkersLayout(tree(count, spread: spread))
                let workerBoxes = layout.boxes.filter { if case .worker = $0.content { true } else { false } }.count
                #expect(workerBoxes + finished(layout).values.reduce(0, +) == count, "\(count) workers, spread \(spread)")
                #expect(layout.lines.count == layout.boxes.count - 1)
                for (i, a) in layout.boxes.enumerated() {
                    #expect(CGRect(origin: .zero, size: layout.size).contains(a.frame), "\(a.id) is inside the picture")
                    for b in layout.boxes[(i + 1)...] { #expect(!a.frame.intersects(b.frame), "\(a.id) and \(b.id), \(count)/\(spread)") }
                }
                // Lines run in right angles from the parent to the child and cross no box.
                let frames = boxes(layout)
                for line in layout.lines {
                    let from = frames[line.from] ?? .null, to = frames[line.to] ?? .null
                    #expect(line.points.first == CGPoint(x: from.midX, y: from.maxY))
                    #expect(line.points.last == CGPoint(x: to.midX, y: to.minY))
                    for (p, q) in zip(line.points, line.points.dropFirst()) {
                        #expect(p.x == q.x || p.y == q.y, "right angles only: \(line.to)")
                        let segment = CGRect(x: min(p.x, q.x), y: min(p.y, q.y), width: abs(p.x - q.x), height: abs(p.y - q.y)).insetBy(dx: -0.25, dy: -0.25)
                        for box in layout.boxes where box.id != line.from && box.id != line.to {
                            #expect(!box.frame.intersects(segment), "the line to \(line.to) crosses \(box.id), \(count)/\(spread)")
                        }
                    }
                }
            }
        }
    }

    @Test func fiveWorkersFitAPanelOf720Points() {
        let layout = WorkersLayout([main()] + (1...4).map { sub("w\($0)") })
        #expect(layout.boxes.count == 5)
        #expect(layout.size.width <= 719)
        #expect(WorkersViewport.fit(layout, in: CGSize(width: 719, height: 700)).scale == 1)
    }

    @Test func aNewSiblingDoesNotReorderTheOthers() {
        var workers = [main()]
        var before: [String: CGRect] = [:]
        for i in 1...11 {
            workers.append(sub("w\(i)"))
            if i == 2 { workers.append(sub("deep", "w1")) }
            let after = boxes(WorkersLayout(workers))
            let names = (1...i).map { "w\($0)" }
            #expect(names.allSatisfy { after[$0] != nil }, "all there after \(i)")
            let reading = names.sorted { (after[$0]?.minY ?? 0, after[$0]?.minX ?? 0) < (after[$1]?.minY ?? 0, after[$1]?.minX ?? 0) }
            #expect(reading == names, "read row by row, after \(i)")
            // Once the siblings fill a row, nobody who is already there moves: the diagram is held by the main box.
            let origin = after["main"]?.origin ?? .zero
            let held = after.mapValues { $0.offsetBy(dx: -origin.x, dy: -origin.y) }
            if i > 3 { for name in before.keys { #expect(held[name] == before[name], "\(name) stays when w\(i) comes") } }
            before = held
        }
    }

    private func finished(_ layout: WorkersLayout) -> [String: Int] {
        var out: [String: Int] = [:]
        for box in layout.boxes { if case .finished(let count, let parent) = box.content { out[parent] = count } }
        return out
    }

    @Test func finishedOnesFoldAboveEighteenInStepsOfSix() {
        func done(_ count: Int) -> WorkersLayout { WorkersLayout([main()] + (1...count).map { sub("w\($0)", "main", .done) }) }
        #expect(finished(done(18)).isEmpty)
        // Six go at once, so the picture moves once for six finished ones and not for each: 13 to 18 stay.
        for (count, folded) in [(19, 6), (20, 6), (24, 6), (25, 12), (30, 12), (31, 18), (61, 48)] {
            #expect(finished(done(count)) == ["main": folded], "\(count) workers")
        }
        let shown = Set(done(19).boxes.map(\.id))
        #expect((1...6).allSatisfy { !shown.contains("w\($0)") }, "the oldest")
        #expect((7...19).allSatisfy { shown.contains("w\($0)") })

        var more = [main()] + (1...3).map { sub("r\($0)") }
        more += (1...10).map { sub("a\($0)", "main", [.done, .failed, .stopped][$0 % 3]) }
        more += (1...12).map { sub("b\($0)", "r1", .done) }  // 25 workers: 12 fold
        #expect(finished(WorkersLayout(more)) == ["main": 10, "r1": 2], "each parent has its own box")
    }

    @Test func aRunningDescendantIsNeverFolded() {
        var workers = [main(), sub("old", "main", .done), sub("middle", "old", .done), sub("busy", "middle", .running),
                       sub("asking", "main", .done), sub("waits", "asking", .waiting)]
        workers += (1...80).map { sub("w\($0)", "main", .done) }
        let layout = WorkersLayout(workers)
        let shown = Set(layout.boxes.map(\.id))
        for id in ["old", "middle", "busy", "asking", "waits"] { #expect(shown.contains(id), "\(id)") }
        #expect(finished(layout)["main"] == 72)
    }

    /// What Core should not send must not lose a box.
    @Test func anUnknownParentAndALoopHangUnderMain() {
        let layout = WorkersLayout([main(), sub("lost", "nobody"), sub("a", "b"), sub("b", "a")])
        #expect(layout.boxes.count == 4)
        #expect(layout.lines.first { $0.to == "lost" }?.from == "main")
        #expect(layout.lines.filter { $0.from == "main" }.count >= 2)
    }

    /// Parents come from logs: they may form loops, name themselves or come later in the list.
    @Test func aLoopOfParentsStillShowsEveryBox() {
        let workers = [main(), sub("a", "b"), sub("b", "a"), sub("self", "self"), sub("x", "y"), sub("y", "z"), sub("z", "x"),
                       sub("early", "late"), sub("late"), sub("tail", "x")]
        let layout = WorkersLayout(workers)
        #expect(Set(layout.boxes.map(\.id)) == Set(workers.map(\.id)))
        #expect(layout.lines.count == workers.count - 1)
        #expect(layout.lines.first { $0.to == "early" }?.from == "late")
        // The same among finished ones, where folding walks up and down them.
        let many = [main(), sub("p", "q", .done), sub("q", "p", .done), sub("busy", "q")] + (1...100).map { sub("w\($0)", "w\($0 % 100 + 1)", .done) }
        let folded = WorkersLayout(many)
        #expect(folded.boxes.contains { $0.id == "busy" })
        let count = finished(folded).values.reduce(0, +) + folded.boxes.filter { if case .worker = $0.content { true } else { false } }.count
        #expect(count == many.count, "every worker is a box or counted in one")
    }

    /// What real sessions hold: a thousand workers, most of them finished commands directly under main.
    private func thousand() -> [Worker] {
        var workers = [main()]
        for i in 1...999 {
            let running = [200, 600, 990, 995].contains(i)
            var w = sub("w\(i)", i == 995 ? "w994" : i == 994 ? "w10" : i % 97 == 0 ? "w\(i - 1)" : "main", running ? .running : .done)
            w.kind = .command
            workers.append(w)
        }
        return workers
    }

    @Test func aThousandWorkersLeaveAReadablePicture() {
        let workers = thousand()
        let clock = ContinuousClock()
        var layout = WorkersLayout([])
        let taken = clock.measure { layout = WorkersLayout(workers) }
        print("layout of \(workers.count) workers: \(taken), \(layout.boxes.count) boxes, \(layout.size)")
        #expect(taken < .milliseconds(250))
        #expect(layout.boxes.count <= 30)
        let shown = Set(layout.boxes.map(\.id))
        for id in ["w10", "w200", "w600", "w990", "w994", "w995"] { #expect(shown.contains(id), "\(id)") }
        #expect(WorkersViewport.fit(layout, in: CGSize(width: 719, height: 690)).scale >= 0.75)

        // And a chain a thousand deep, which real logs should never hold, neither hangs nor crashes.
        let chain = [main()] + (1...999).map { sub("c\($0)", $0 == 1 ? "main" : "c\($0 - 1)") }
        #expect(WorkersLayout(chain).boxes.count == 1000)
    }

    @Test func linesToRunningBoxesAreMarked() {
        let layout = WorkersLayout([main(), sub("a"), sub("b", "main", .done)])
        #expect(layout.lines.filter(\.running).map(\.to) == ["a"])
    }

    @Test func fitShowsEverythingAndNewWorkDoesNotMoveTheMainBox() {
        let layout = WorkersLayout(tree(41, spread: 3))
        let view = CGSize(width: 719, height: 600)
        let fit = WorkersViewport.fit(layout, in: view)
        #expect(fit.scale < 1)
        let offset = fit.offset(for: layout)
        #expect(offset.x >= -0.5 && offset.y >= -0.5)
        #expect(offset.x + layout.size.width * fit.scale <= view.width + 0.5)
        #expect(offset.y + layout.size.height * fit.scale <= view.height + 0.5)

        // Moved or zoomed by the owner: the main box stays where it is on screen.
        func mainOnScreen(_ workers: [Worker], _ v: WorkersViewport) -> CGPoint {
            let l = WorkersLayout(workers)
            let box = l.boxes.first { $0.id == "main" }?.frame.origin ?? .zero
            return CGPoint(x: box.x * v.scale + v.offset(for: l).x, y: box.y * v.scale + v.offset(for: l).y)
        }
        let kept = fit.zoomed(by: 2, around: CGPoint(x: 300, y: 200), fit: fit.scale)
        #expect(kept.scale == fit.scale * 2)
        #expect(mainOnScreen([main(), sub("a")], kept) == mainOnScreen([main(), sub("a"), sub("b")], kept))
        #expect(kept.zoomed(by: 100, around: .zero, fit: fit.scale).scale == 2)
        #expect(kept.zoomed(by: 0.001, around: .zero, fit: 0.2).scale == 0.2)
    }

    @Test func itOpensNoSmallerThanSevenTenthsAndFitStillShowsEverything() {
        let view = CGSize(width: 719, height: 600)
        let small = WorkersLayout([main(), sub("a"), sub("b")])
        #expect(WorkersViewport.opening(small, in: view) == WorkersViewport.fit(small, in: view))

        let large = WorkersLayout([main()] + (1...60).map { sub("w\($0)") })
        #expect(WorkersViewport.fit(large, in: view).scale < 0.7)
        let opened = WorkersViewport.opening(large, in: view)
        #expect(opened.scale == 0.7)
        let box = large.boxes.first?.frame ?? .zero
        let offset = opened.offset(for: large)
        #expect(abs(box.midX * 0.7 + offset.x - view.width / 2) < 0.5, "the main box is in the middle")
        #expect(abs(box.minY * 0.7 + offset.y - WorkersLayout.margin * 0.7) < 0.5, "and at the top")
    }

    @Test func aBoxSaysItsJobStateTimeAndParent() {
        let now = Date(timeIntervalSince1970: 100_000)
        var w = Worker(id: "a", title: "Side panel", model: "claude-sonnet-5-6", state: .running, startedAt: now.addingTimeInterval(-40))
        #expect(WorkerText.duration(w, now: now) == "40s")
        #expect(WorkerText.duration(w, now: now.addingTimeInterval(1)) == "41s")
        #expect(WorkerText.duration(w, now: now.addingTimeInterval(320)) == "6m")
        #expect(WorkerText.duration(w, now: now.addingTimeInterval(4280)) == "1h 12m")
        #expect(WorkerText.subtitle(w, now: now) == "Sonnet 5.6 · 40s")
        #expect(WorkerText.status(w) == "Running")
        w.activity = "Editing a file"
        #expect(WorkerText.status(w) == "Editing a file")
        #expect(WorkerText.accessibilityLabel(w, parent: "Main agent") == "Side panel, running, started by Main agent")

        w.state = .failed
        w.endedAt = now.addingTimeInterval(20)
        #expect(WorkerText.duration(w, now: now.addingTimeInterval(9999)) == "1m")
        #expect(WorkerText.status(w) == "Failed", "a finished worker says how it ended, not what it last did")

        // A command has no model; a stopped one without an end has no time.
        let c = Worker(id: "c", kind: .command, title: "CI checks", state: .stopped, startedAt: now)
        #expect(WorkerText.subtitle(c, now: now) == "Background")
        #expect(WorkerText.status(c) == "Stopped")
        #expect(WorkerText.accessibilityLabel(Worker(id: "main", parent: nil, kind: .main, title: "Main agent", state: .waiting), parent: nil) == "Main agent, waiting for you")
    }
}
