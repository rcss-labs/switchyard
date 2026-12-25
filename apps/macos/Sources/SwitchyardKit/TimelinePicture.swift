import Foundation

/// The timeline as it is drawn, worked out from Core's answer for one width: which rows, which pieces are
/// joined, where a time lies, and the words. The screen only draws it. A Core that does not know `fit` sends
/// no breaks, no `short` and pieces that are not joined: the same rules are applied here, so the picture is
/// as calm.
public struct TimelinePicture: Equatable, Sendable {
    /// What a part of a bar shows, in the order of the legend.
    public enum Kind: CaseIterable, Sendable, Equatable {
        case worked, waited, finished, failed, limit, review
        /// Ended or unknown: drawn in the bar's neutral colour and not in the legend.
        case quiet

        public var word: String {
            switch self {
            case .worked: "worked"
            case .waited: "waited for you"
            case .finished: "finished, idle"
            case .failed: "failed"
            case .limit: "at a limit"
            case .review: "in review"
            case .quiet: "ended"
            }
        }

        init(_ kind: PieceKind) {
            switch kind {
            // Several short states in turns, none of them a wait.
            case .worked, .mixed: self = .worked
            case .waited: self = .waited
            case .yourTurn: self = .finished
            case .failed: self = .failed
            case .limit: self = .limit
            case .review: self = .review
            case .ended, .unknown: self = .quiet
            }
        }
    }

    /// One or more pieces drawn as one.
    public struct Segment: Equatable, Sendable {
        public var from: Date
        public var to: Date
        public var kind: Kind
        /// Why it waited, when every wait in it says the same.
        public var reason: WaitingReason?
        public var step: String?
        /// Of a wait: only the time that was waited.
        public var seconds: Int
        public var x0: Double
        public var x1: Double
    }

    public struct Gap: Equatable, Sendable {
        var from: Date
        var to: Date
        var x0: Double
        var x1: Double
    }

    public struct Row: Equatable, Sendable, Identifiable {
        public var id: String
        public var removed: Bool
        public var waitedSeconds: Int
        public var workedSeconds: Int
        /// The bar, from the agent's first to its last moment.
        public var x0: Double
        public var x1: Double
        public var segments: [Segment]
        /// An agent that was over before the axis begins: when it ran. It has no bar.
        public var before: Date?
        /// The line under the name.
        public var secondLine: String
        var marks: [TimelineMark]
        /// The times inside the bar in which Core did not run, with their places.
        var gaps: [Gap]

        /// What is at this place of the bar. A wait lies on top of its neighbours.
        public func segment(at x: Double) -> Segment? {
            segments.first { $0.kind == .waited && $0.x0 <= x && x <= $0.x1 } ?? segments.first { $0.x0 <= x && x <= $0.x1 }
        }

        /// What is said about this place of the bar.
        public func text(at x: Double, now: Date) -> String? {
            if let segment = segment(at: x) { return words(segment, now: now) }
            return gaps.first { $0.x0 <= x && x <= $0.x1 }.map { "\(Self.times($0.from, $0.to, Int($0.to.timeIntervalSince($0.from)), now: now)): not recorded" }
        }

        private static func times(_ from: Date, _ to: Date, _ seconds: Int, now: Date) -> String {
            "\(LimitClock.text(from, now: now)) to \(LimitClock.text(to, now: now)) (\(TimelineWords.duration(seconds)))"
        }

        /// "13:04 to 13:12 (8 min): waited for you: a question", the plan step and at most four events.
        public func words(_ segment: Segment, now: Date) -> String {
            var state = segment.kind.word
            if segment.kind == .waited {
                switch segment.reason {
                case .question: state += ": a question"
                case .terminal: state += ": it asked in its terminal"
                case .interrupted: state += ": interrupted"
                case .unknown, nil: break
                }
            }
            var lines = ["\(Self.times(segment.from, segment.to, segment.seconds, now: now)): \(state)"]
            if let step = segment.step { lines.append("Step: \(step)") }
            lines += marks.filter { $0.kind != "subagent" && $0.at >= segment.from && $0.at < segment.to }.prefix(4).map { mark in
                "\(LimitClock.text(mark.at, now: now)) \(mark.word)" + (mark.text.map { ": \($0)" } ?? "")
            }
            // Each line by itself: a turned or broken text of an agent's does not reach the next.
            return lines.map(CopyText.visible).joined(separator: "\n")
        }
    }

    /// A long time in which nothing happened, folded into a narrow band.
    public struct Fold: Equatable, Sendable {
        public var from: Date
        public var to: Date
        public var x: Double

        public var label: String {
            let seconds = Int(to.timeIntervalSince(from).rounded())
            if seconds >= 2 * 86400 { return "\(seconds / 86400) d" }
            if seconds >= 3600 { return "\(seconds / 3600) h" }
            return "\(max(1, seconds / 60)) min"
        }
        public var help: String { "Nothing happened for \(label)" }
    }

    public struct Tick: Equatable, Sendable {
        public var x: Double
        public var label: String
    }

    public struct Axis: Equatable, Sendable {
        public static let foldWidth = 28.0
        public var start: Date
        public var end: Date
        public var width: Double
        public var folds: [Fold]
        public var ticks: [Tick]
        var pixelsPerSecond: Double

        public func x(_ date: Date) -> Double {
            var x = 0.0, at = start
            for fold in folds {
                if date < fold.from { break }
                if date < fold.to { return fold.x + date.timeIntervalSince(fold.from) / fold.to.timeIntervalSince(fold.from) * Self.foldWidth }
                x = fold.x + Self.foldWidth
                at = fold.to
            }
            return x + date.timeIntervalSince(at) * pixelsPerSecond
        }

        public func date(_ x: Double) -> Date {
            let x = min(max(0, x), width)
            var passed = 0.0, at = start
            for fold in folds {
                if x < fold.x { break }
                if x < fold.x + Self.foldWidth { return fold.from.addingTimeInterval((x - fold.x) / Self.foldWidth * fold.to.timeIntervalSince(fold.from)) }
                passed = fold.x + Self.foldWidth
                at = fold.to
            }
            return at.addingTimeInterval((x - passed) / pixelsPerSecond)
        }
    }

    public var axis: Axis
    public var rows: [Row]
    /// The one line for the removed agents that ran for under a minute; they are rows only when asked.
    public var shortLine: String?
    /// The kinds that are in the picture.
    public var legend: [Kind]

    public func row(_ sessionId: String) -> Row? { rows.first { $0.id == sessionId } }

    // A piece narrower than this goes into its neighbour; a wait is at least this wide; waits closer than this are one.
    private static let narrow = 7.0, leastWait = 6.0, waitsApart = 10.0, leastBar = 8.0

    /// An agent with what counts of its pieces.
    private struct Agent {
        var lane: TimelineLane
        /// From its first to its last moment: having ended is no moment of it.
        var pieces: [TimelinePiece]
        var busy: TimeInterval
        var short: Bool

        init(_ lane: TimelineLane) {
            self.lane = lane
            pieces = Array(lane.pieces.drop { $0.kind == .ended }.reversed().drop { $0.kind == .ended }.reversed())
            busy = pieces.filter { $0.kind != .ended }.reduce(0) { $0 + $1.to.timeIntervalSince($1.from) }
            short = lane.short == true || (lane.removed == true && busy < 60)
        }
    }

    public init(_ data: Timeline, width: Double, showShort: Bool, live: Bool, timeZone: TimeZone) {
        let width = max(1, width)
        let agents = data.lanes.map(Agent.init).filter { !$0.pieces.isEmpty }
        let short = agents.filter(\.short).count
        // The short ones move no axis, unless there are only such: listing them moves nothing.
        let long = agents.filter { !$0.short }
        let first = (long.isEmpty ? agents : long).compactMap(\.pieces.first?.from).min()
        let axis = Self.axis(data, first: first, width: width, live: live, timeZone: timeZone)
        self.axis = axis
        rows = agents.filter { showShort || !$0.short }
            // Agents that exist first; inside, the most active first.
            .sorted { a, b in
                let (p, q) = (a.lane.removed == true, b.lane.removed == true)
                if p != q { return q }
                return a.busy != b.busy ? a.busy > b.busy : a.lane.sessionId < b.lane.sessionId
            }
            .map { Self.row($0, axis, data.gaps, timeZone) }
        shortLine = short == 0 ? nil : short == 1 ? "1 agent ran for under a minute." : "\(short) agents ran for under a minute."
        let drawn = Set(rows.flatMap { $0.segments.map(\.kind) })
        legend = Kind.allCases.filter { $0 != .quiet && drawn.contains($0) }
    }

    private static func formatter(_ pattern: String, _ zone: TimeZone) -> DateFormatter {
        let format = DateFormatter()
        format.locale = Locale(identifier: "en_US_POSIX")
        format.timeZone = zone
        format.dateFormat = pattern
        return format
    }

    /// The last multiple of `step` of the local clock that is not after `date`.
    private static func floor(_ date: Date, _ step: Double, _ zone: TimeZone) -> Date {
        let offset = Double(zone.secondsFromGMT(for: date))
        return Date(timeIntervalSince1970: ((date.timeIntervalSince1970 + offset) / step).rounded(.down) * step - offset)
    }

    private static func axis(_ data: Timeline, first: Date?, width: Double, live: Bool, timeZone: TimeZone) -> Axis {
        let end = data.to
        var start = data.from
        if let first {
            // The round time before the first activity, as Core's `fit` chooses it.
            let hours = Int(end.timeIntervalSince(first) / 3600)
            let step: Double = hours < 1 ? 300 : hours < 12 ? 900 : hours < 72 ? 3600 : 6 * 3600
            start = max(data.from, floor(first, step, timeZone))
        }
        let breaks = (data.breaks ?? []).compactMap { range -> TimelineRange? in
            let from = max(range.from, start), to = min(range.to, end)
            return to > from ? TimelineRange(from, to) : nil
        }.sorted { $0.from < $1.from }
        let folded = breaks.reduce(0) { $0 + $1.to.timeIntervalSince($1.from) }
        let scale = max(1, width - Axis.foldWidth * Double(breaks.count)) / max(1, end.timeIntervalSince(start) - folded)
        var folds: [Fold] = []
        var x = 0.0, at = start
        for range in breaks {
            x += max(0, range.from.timeIntervalSince(at)) * scale
            folds.append(Fold(from: range.from, to: range.to, x: x))
            x += Axis.foldWidth
            at = range.to
        }
        var axis = Axis(start: start, end: end, width: width, folds: folds, ticks: [], pixelsPerSecond: scale)
        axis.ticks = ticks(axis, live: live, timeZone: timeZone)
        return axis
    }

    private static func ticks(_ axis: Axis, live: Bool, timeZone: TimeZone) -> [Tick] {
        let steps: [Double] = [60, 120, 300, 600, 900, 1800, 3600, 7200, 10800, 21600, 43200, 86400, 2 * 86400, 7 * 86400, 14 * 86400]
        let days = axis.end.timeIntervalSince(axis.start) > 2 * 86400
        // Far enough apart that no two labels touch.
        let step = steps.first { $0 * axis.pixelsPerSecond >= 90 && (!days || $0 >= 86400) } ?? 14 * 86400
        let time = formatter("HH:mm", timeZone), day = formatter("d MMM", timeZone)
        var ticks: [Tick] = []
        var at = floor(axis.start, step, timeZone)
        while at <= axis.end {
            let x = axis.x(at)
            // Not on a band or its length, and not on the label at the right end.
            let free = x <= axis.width - 60 && !axis.folds.contains { x > $0.x - 40 && x < $0.x + Axis.foldWidth + 40 }
            if at >= axis.start, free {
                let midnight = floor(at, 86400, timeZone) == at
                ticks.append(Tick(x: x, label: (step >= 86400 || midnight ? day : time).string(from: at)))
            }
            at += step
        }
        ticks.append(Tick(x: axis.width, label: live ? "now" : (days ? day : time).string(from: axis.end)))
        return ticks
    }

    private static func row(_ agent: Agent, _ axis: Axis, _ notRecorded: [TimelineRange], _ timeZone: TimeZone) -> Row {
        let lane = agent.lane, pieces = agent.pieces
        let before = pieces[pieces.count - 1].to <= axis.start ? pieces[0].from : nil
        let waited = lane.waitedSeconds > 0 ? "waited for you \(TimelineWords.duration(lane.waitedSeconds))" : "did not wait"
        var x0 = axis.x(max(pieces[0].from, axis.start)), x1 = axis.x(pieces[pieces.count - 1].to)
        x0 = max(0, min(x0, axis.width - leastBar))
        x1 = min(axis.width, max(x1, x0 + leastBar))
        var segments = before == nil ? joined(pieces, axis) : []
        for i in segments.indices where segments[i].kind == .waited && segments[i].x1 - segments[i].x0 < leastWait {
            segments[i].x1 = min(x1, segments[i].x0 + leastWait)
            segments[i].x0 = max(x0, segments[i].x1 - leastWait)
        }
        // A bar made wider than its time is filled by what it shows.
        if !segments.isEmpty, x1 - x0 <= leastBar {
            segments[0].x0 = min(segments[0].x0, x0)
            segments[segments.count - 1].x1 = max(segments[segments.count - 1].x1, x1)
        }
        return Row(id: lane.sessionId, removed: lane.removed == true, waitedSeconds: lane.waitedSeconds, workedSeconds: lane.workedSeconds,
                   x0: x0, x1: x1, segments: segments, before: before,
                   secondLine: before.map { formatter("d MMM HH:mm", timeZone).string(from: $0) } ?? waited,
                   marks: lane.marks, gaps: notRecorded.compactMap { gap in
                       let from = max(gap.from, pieces[0].from), to = min(gap.to, pieces[pieces.count - 1].to)
                       return to > from ? Gap(from: from, to: to, x0: axis.x(from), x1: axis.x(to)) : nil
                   })
    }

    /// The pieces outside the folded times, joined so that each part can be seen and pointed at. The steps
    /// are those of Core's `fit`, so that both give one picture.
    private static func joined(_ pieces: [TimelinePiece], _ axis: Axis) -> [Segment] {
        var parts: [Segment] = []
        for piece in pieces {
            var from = max(piece.from, axis.start)
            let to = min(piece.to, axis.end)
            func add(_ a: Date, _ b: Date) {
                guard b > a else { return }
                parts.append(Segment(from: a, to: b, kind: Kind(piece.kind), reason: piece.reason, step: piece.step,
                                     seconds: Int(b.timeIntervalSince(a).rounded()), x0: axis.x(a), x1: axis.x(b)))
            }
            // A time across a folded one is two: the band lies between them.
            for fold in axis.folds where fold.from < to && fold.to > from {
                add(from, fold.from)
                from = fold.to
            }
            add(from, to)
        }
        func isNarrow(_ part: Segment) -> Bool { part.kind != .waited && part.x1 - part.x0 < narrow }
        func stretched(_ part: Segment, from: Date, _ x0: Double, to: Date, _ x1: Double) -> Segment {
            var part = part
            (part.from, part.x0, part.to, part.x1) = (from, x0, to, x1)
            part.seconds = Int(to.timeIntervalSince(from).rounded())
            return part
        }

        // A time not recorded that is too short to see is not told.
        var whole: [Segment] = []
        for var part in parts {
            if let last = whole.last, part.x0 - last.x1 < narrow {
                if last.kind != .waited { whole[whole.count - 1] = stretched(last, from: last.from, last.x0, to: part.from, part.x0) }
                else if part.kind != .waited { part = stretched(part, from: last.to, last.x1, to: part.to, part.x1) }
            }
            whole.append(part)
        }

        // Waits close to each other are one, with what lies between them.
        var waits: [Segment] = []
        for part in whole {
            guard part.kind == .waited, let i = waits.lastIndex(where: { $0.kind == .waited }), part.x0 - waits[i].x1 < waitsApart else {
                waits.append(part)
                continue
            }
            var one = stretched(waits[i], from: waits[i].from, waits[i].x0, to: part.to, part.x1)
            one.seconds = waits[i].seconds + part.seconds
            if one.reason != part.reason { one.reason = nil }
            one.step = one.step ?? part.step
            waits.removeSubrange(i...)
            waits.append(one)
        }

        // Short ones that follow each other are what most of them was.
        var runs: [Segment] = []
        var run: [Segment] = []
        func endRun() {
            guard let first = run.first, let last = run.last else { return }
            let lengths = run.reduce(into: [Kind: TimeInterval]()) { $0[$1.kind, default: 0] += $1.to.timeIntervalSince($1.from) }
            if let most = run.max(by: { lengths[$0.kind, default: 0] < lengths[$1.kind, default: 0] }) {
                var one = stretched(most, from: first.from, first.x0, to: last.to, last.x1)
                if run.count > 1 { one.step = nil }
                runs.append(one)
            }
            run = []
        }
        for part in waits {
            if !isNarrow(part) || (run.last.map { $0.to != part.from } ?? false) { endRun() }
            if isNarrow(part) { run.append(part) } else { runs.append(part) }
        }
        endRun()

        // What is still narrow goes into the longer neighbour that is not a wait.
        var drawn: [Segment] = []
        var i = 0
        while i < runs.count {
            let part = runs[i]
            i += 1
            guard isNarrow(part) else { drawn.append(part); continue }
            let before = drawn.last.flatMap { $0.to == part.from && $0.kind != .waited ? $0 : nil }
            let after = i < runs.count && runs[i].from == part.to && runs[i].kind != .waited ? runs[i] : nil
            if let before, after.map({ before.x1 - before.x0 >= $0.x1 - $0.x0 }) ?? true {
                drawn[drawn.count - 1] = stretched(before, from: before.from, before.x0, to: part.to, part.x1)
            } else if let after {
                runs[i] = stretched(after, from: part.from, part.x0, to: after.to, after.x1)
            } else {
                drawn.append(part)
            }
        }

        // Neighbours of one kind are one.
        var out: [Segment] = []
        for part in drawn {
            guard let last = out.last, last.kind == part.kind, part.kind != .waited, part.from == last.to else {
                out.append(part)
                continue
            }
            var one = stretched(last, from: last.from, last.x0, to: part.to, part.x1)
            if part.to.timeIntervalSince(part.from) > last.to.timeIntervalSince(last.from), let step = part.step { one.step = step }
            out[out.count - 1] = one
        }
        return out
    }
}
