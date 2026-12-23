import CoreGraphics
import Foundation

/// Where every box and line of the workers diagram goes. GNOME and KDE follow the same rules.
public struct WorkersLayout: Equatable, Sendable {
    public struct Box: Identifiable, Equatable, Sendable {
        public enum Content: Equatable, Sendable {
            case worker(Worker)
            /// Finished workers of one parent, folded away.
            case finished(count: Int, parent: String)
        }
        public let id: String
        public let content: Content
        public let frame: CGRect
    }

    /// From a parent's lower edge to a child's upper edge, in right angles.
    public struct Line: Identifiable, Equatable, Sendable {
        public var id: String { to }
        public let from: String
        public let to: String
        public let points: [CGPoint]
        /// The box it leads to is running.
        public let running: Bool
    }

    public static let box = CGSize(width: 208, height: 66)
    public static let gap: CGFloat = 16
    public static let rowGap: CGFloat = 32
    public static let rail: CGFloat = 16
    public static let columns = 3
    public static let margin: CGFloat = 20
    /// With more workers than this under the main agent, finished ones fold away: six rows of three are still
    /// read at once. More stay only where running work needs them.
    public static let limit = 18
    /// They fold this many at a time, so the picture moves once for them and not for each.
    public static let step = 6

    public let boxes: [Box]
    public let lines: [Line]
    public let size: CGSize

    /// `workers` in Core's order: by start, the main agent first.
    public init(_ workers: [Worker]) {
        var seen = Set<String>()
        let all = workers.filter { seen.insert($0.id).inserted }
        guard let main = all.first(where: { $0.id == "main" }) ?? all.first else {
            boxes = []; lines = []; size = .zero
            return
        }
        let parents = Self.parents(of: all, main: main.id)
        var children: [String: [Worker]] = [:]
        for w in all { if let p = parents[w.id] { children[p, default: []].append(w) } }
        let hidden = Self.folded(all, main: main.id, parents: parents, children: children)

        var folds: [String: Int] = [:]
        for w in all where hidden.contains(w.id) {
            // Counted at the nearest parent that is still shown.
            var p = parents[w.id] ?? main.id
            while hidden.contains(p) { p = parents[p] ?? main.id }
            folds[p, default: 0] += 1
        }

        // The shown tree, level by level: every node comes after its parent. No recursion, because nothing
        // limits how deep the logs say it goes.
        var nodes = [Node(id: main.id, content: .worker(main), running: main.state == .running)]
        var next = 0
        while next < nodes.count {
            let id = nodes[next].id
            if case .worker = nodes[next].content {
                // The fold box stands for the oldest ones, so it comes first.
                if let count = folds[id] {
                    nodes[next].children.append(nodes.count)
                    nodes.append(Node(id: "finished:" + id, content: .finished(count: count, parent: id), running: false))
                }
                for w in children[id] ?? [] where !hidden.contains(w.id) {
                    nodes[next].children.append(nodes.count)
                    nodes.append(Node(id: w.id, content: .worker(w), running: w.state == .running))
                }
            }
            next += 1
        }
        for i in nodes.indices.reversed() { Self.arrange(i, &nodes) }

        var origins = [CGPoint](repeating: CGPoint(x: Self.margin, y: Self.margin), count: nodes.count)
        var boxes: [Box] = [], lines: [Line] = []
        for (i, node) in nodes.enumerated() {
            let origin = origins[i]
            boxes.append(Box(id: node.id, content: node.content,
                             frame: CGRect(x: origin.x + node.center - Self.box.width / 2, y: origin.y, width: Self.box.width, height: Self.box.height)))
            for (child, points) in zip(node.children, node.routes) {
                origins[child] = CGPoint(x: origin.x + nodes[child].place.x, y: origin.y + nodes[child].place.y)
                lines.append(Line(from: node.id, to: nodes[child].id, points: points.map { CGPoint(x: $0.x + origin.x, y: $0.y + origin.y) },
                                  running: nodes[child].running))
            }
        }
        self.boxes = boxes
        self.lines = lines
        size = CGSize(width: nodes[0].size.width + 2 * Self.margin, height: nodes[0].size.height + 2 * Self.margin)
    }

    /// The parent of every worker but the main one. An unknown parent, or a loop of parents, is the main agent.
    private static func parents(of all: [Worker], main: String) -> [String: String] {
        let ids = Set(all.map(\.id))
        var parents: [String: String] = [:]
        for w in all where w.id != main {
            parents[w.id] = w.parent.flatMap { ids.contains($0) && $0 != w.id ? $0 : nil } ?? main
        }
        for w in all where w.id != main {
            var at = w.id, visited = Set<String>()
            while at != main, visited.insert(at).inserted { at = parents[at] ?? main }
            if at != main { parents[w.id] = main }
        }
        return parents
    }

    /// With more than `limit` workers under the main agent, the oldest finished ones whose whole subtree is
    /// finished are hidden, `step` at a time, until at most `limit` are left.
    private static func folded(_ all: [Worker], main: String, parents: [String: String], children: [String: [Worker]]) -> Set<String> {
        let workers = all.count - 1
        guard workers > limit else { return [] }
        var excess = (workers - limit + step - 1) / step * step
        var busy = Set<String>()
        for w in all where w.state == .running || w.state == .waiting {
            var at: String? = w.id
            while let id = at, busy.insert(id).inserted { at = parents[id] }
        }
        var hidden = Set<String>()
        for w in all where w.id != main && !busy.contains(w.id) && !hidden.contains(w.id) {
            if excess <= 0 { break }
            // What is still shown of its subtree, parents before children.
            var subtree = [w.id], next = 0
            while next < subtree.count {
                subtree += (children[subtree[next]] ?? []).map(\.id)
                next += 1
            }
            // A subtree larger than what is still too many goes from its youngest, deepest end.
            for id in subtree.reversed().filter({ !hidden.contains($0) }).prefix(excess) {
                hidden.insert(id)
                excess -= 1
            }
        }
        return hidden
    }

    private struct Node {
        let id: String
        let content: Box.Content
        let running: Bool
        var children: [Int] = []
        /// Of its subtree, and where its own box's middle is in it.
        var size = WorkersLayout.box
        var center = WorkersLayout.box.width / 2
        /// Where its subtree starts in its parent's.
        var place = CGPoint.zero
        /// The line to each child, from the start of this subtree.
        var routes: [[CGPoint]] = []
    }

    /// Children go side by side under their parent, centred, and wrap into further rows when they are wider
    /// than `columns` boxes. The rows after the first are reached by a rail at the left edge, so that no line
    /// crosses a box. The children are already arranged.
    private static func arrange(_ index: Int, _ nodes: inout [Node]) {
        let children = nodes[index].children
        guard !children.isEmpty else { return }
        let limit = CGFloat(columns) * box.width + CGFloat(columns - 1) * gap
        var rows: [(nodes: [Int], width: CGFloat)] = []
        for child in children {
            let width = nodes[child].size.width
            if let last = rows.last, last.width + gap + width <= limit {
                rows[rows.count - 1].nodes.append(child)
                rows[rows.count - 1].width += gap + width
            } else {
                rows.append(([child], width))
            }
        }
        let wrapped = rows.count > 1
        let widest = max(rows.map(\.width).max() ?? 0, box.width)
        let width = wrapped ? rail + widest : widest

        var tops: [CGFloat] = []
        var y = box.height + rowGap
        var height = box.height
        for row in rows {
            var x = wrapped ? rail : (width - row.width) / 2
            tops.append(y)
            for child in row.nodes {
                nodes[child].place = CGPoint(x: x, y: y)
                x += nodes[child].size.width + gap
            }
            height = y + (row.nodes.map { nodes[$0].size.height }.max() ?? 0)
            y = height + rowGap
        }

        // The parent stands over the boxes of its first row.
        func middle(_ child: Int) -> CGFloat { nodes[child].place.x + nodes[child].center }
        var center = width / 2
        if let first = rows.first?.nodes.first, let last = rows.first?.nodes.last { center = (middle(first) + middle(last)) / 2 }
        center = min(max(center, box.width / 2), width - box.width / 2)

        let firstBus = box.height + rowGap / 2
        var routes: [[CGPoint]] = []
        for (r, row) in rows.enumerated() {
            for child in row.nodes {
                let x = middle(child)
                var points = [CGPoint(x: center, y: box.height), CGPoint(x: center, y: firstBus)]
                if r > 0 {
                    let bus = tops[r] - rowGap / 2
                    points += [CGPoint(x: rail / 2, y: firstBus), CGPoint(x: rail / 2, y: bus), CGPoint(x: x, y: bus)]
                } else {
                    points.append(CGPoint(x: x, y: firstBus))
                }
                points.append(CGPoint(x: x, y: nodes[child].place.y))
                routes.append(simplified(points))
            }
        }
        nodes[index].routes = routes
        nodes[index].size = CGSize(width: width, height: height)
        nodes[index].center = center
    }

    /// Without points that change nothing: repeated ones and those in the middle of a straight stretch.
    private static func simplified(_ points: [CGPoint]) -> [CGPoint] {
        var out: [CGPoint] = []
        for p in points {
            if let last = out.last, abs(last.x - p.x) < 0.5, abs(last.y - p.y) < 0.5 { continue }
            if out.count > 1 {
                let a = out[out.count - 2], b = out[out.count - 1]
                if (a.x == b.x && b.x == p.x) || (a.y == b.y && b.y == p.y) { out[out.count - 1] = p; continue }
            }
            out.append(p)
        }
        return out
    }
}

/// How the diagram lies in the panel: its scale, and where the main agent's box is, so that new work never moves it.
public struct WorkersViewport: Equatable, Sendable {
    public var scale: CGFloat
    public var anchor: CGPoint
    public init(scale: CGFloat, anchor: CGPoint) { self.scale = scale; self.anchor = anchor }

    public static let largest: CGFloat = 2
    /// The smallest zoom by hand; a picture too large for it can still be shown whole.
    public static let smallest: CGFloat = 0.3
    /// The diagram does not open smaller than this: its words could not be read.
    public static let readable: CGFloat = 0.7

    /// Everything, centred, and never larger than it is.
    public static func fit(_ layout: WorkersLayout, in view: CGSize) -> WorkersViewport {
        guard layout.size.width > 0, view.width > 0, view.height > 0 else { return .init(scale: 1, anchor: .zero) }
        let scale = min(1, view.width / layout.size.width, view.height / layout.size.height)
        let left = (view.width - layout.size.width * scale) / 2
        let main = layout.boxes.first?.frame.origin ?? .zero
        return .init(scale: scale, anchor: CGPoint(x: left + main.x * scale, y: main.y * scale))
    }

    /// How the diagram opens: fitted, but a picture too large to read that way starts at the main box, centred
    /// at the top.
    public static func opening(_ layout: WorkersLayout, in view: CGSize) -> WorkersViewport {
        let whole = fit(layout, in: view)
        guard whole.scale < readable, let main = layout.boxes.first?.frame else { return whole }
        return .init(scale: readable, anchor: CGPoint(x: view.width / 2 - main.width * readable / 2, y: main.minY * readable))
    }

    /// Zoomed with `point` of the view staying where it is.
    public func zoomed(by factor: CGFloat, around point: CGPoint, fit: CGFloat) -> WorkersViewport {
        let next = min(max(scale * factor, min(Self.smallest, fit)), Self.largest)
        let k = next / scale
        return .init(scale: next, anchor: CGPoint(x: point.x + (anchor.x - point.x) * k, y: point.y + (anchor.y - point.y) * k))
    }

    public func moved(by delta: CGSize) -> WorkersViewport {
        .init(scale: scale, anchor: CGPoint(x: anchor.x + delta.width, y: anchor.y + delta.height))
    }

    /// Where the picture's top left corner is in the view.
    public func offset(for layout: WorkersLayout) -> CGPoint {
        let main = layout.boxes.first?.frame.origin ?? .zero
        return CGPoint(x: anchor.x - main.x * scale, y: anchor.y - main.y * scale)
    }
}

/// The words on a box.
public enum WorkerText {
    /// "40s", "6m", "1h 12m": how long it has run, or ran. Nil when that is not known.
    public static func duration(_ worker: Worker, now: Date) -> String? {
        guard let start = worker.startedAt else { return nil }
        let live = worker.state == .running || worker.state == .waiting
        guard let end = worker.endedAt ?? (live ? now : nil) else { return nil }
        let seconds = max(0, Int(end.timeIntervalSince(start)))
        if seconds < 60 { return "\(seconds)s" }
        if seconds < 3600 { return "\(seconds / 60)m" }
        return "\(seconds / 3600)h \(seconds % 3600 / 60)m"
    }

    /// The model (or "Background" for a command) and the time.
    public static func subtitle(_ worker: Worker, now: Date) -> String {
        let what: String? = worker.kind == .command ? "Background" : worker.model.flatMap { $0.isEmpty ? nil : ModelName.display($0) }
        return [what, duration(worker, now: now)].compactMap { $0 }.joined(separator: " · ")
    }

    /// What it does now, or in words how it stands.
    public static func status(_ worker: Worker) -> String {
        let live = worker.state == .running || worker.state == .waiting
        if live, let activity = worker.activity, !activity.isEmpty { return activity }
        return word(worker.state)
    }

    public static func word(_ state: Worker.State) -> String {
        switch state {
        case .running: return "Running"
        case .waiting: return "Waiting for you"
        case .done: return "Done"
        case .failed: return "Failed"
        case .stopped: return "Stopped"
        }
    }

    public static func accessibilityLabel(_ worker: Worker, parent: String?) -> String {
        [worker.title, word(worker.state).lowercased(), parent.map { "started by \($0)" }].compactMap { $0 }.joined(separator: ", ")
    }
}
