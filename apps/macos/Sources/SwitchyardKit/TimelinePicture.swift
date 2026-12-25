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
            case .ended, .other: self = .quiet
            }
        }
    }

    /// One or more pieces drawn as one.
    public struct Segment: Equatable, Sendable {
        public var from: Date
        public var to: Date
        public var kind: Kind
        /// Core's own word for a kind that is not known here.
        public var other: String?
        /// Why it waited, when every wait in it says the same.
        public var reason: String?
        public var step: String?
        /// Of a wait: only the time that was waited.
        public var seconds: Int
        /// How many waits are drawn as this one.
        public var waits = 1
        public var x0: Double
        public var x1: Double
    }

    /// A stretch of one colour as it is painted.
    public struct Part: Equatable, Sendable {
        public var kind: Kind
        public var x0: Double
        public var x1: Double
    }

    public struct Gap: Equatable, Sendable {
        var from: Date
        var to: Date
        var x0: Double
        var x1: Double
    }

    /// Local times, with the day where the axis has more than one.
    struct Clock: Equatable, Sendable {
        var zone: TimeZone
        var dated: Bool

        func when(_ date: Date) -> String { TimelinePicture.formatter(dated ? "d MMM HH:mm" : "HH:mm", zone).string(from: date) }
    }

    public struct Row: Equatable, Sendable, Identifiable {
        public var id: String
        public var removed: Bool
        public var waitedSeconds: Int
        public var workedSeconds: Int
        public var idleSeconds: Int
        /// The bar, from the agent's first to its last moment.
        public var x0: Double
        public var x1: Double
        public var segments: [Segment]
        /// The segments as they are painted: not over a folded time, except a short agent's, which lies in one.
        public var parts: [Part]
        /// An agent that was over before the axis begins: when it ran. It has no bar.
        public var before: Date?
        /// The line under the name.
        public var secondLine: String
        var marks: [TimelineMark]
        /// The times inside the bar in which Core did not run, with their places.
        var gaps: [Gap]
        var folds: [Fold]
        var clock: Clock

        /// What a screen reader says of the row.
        public func spoken(_ name: String) -> String {
            let waited = waitedSeconds > 0 ? "waited for you \(TimelineWords.duration(waitedSeconds))" : "did not wait"
            return "\(name)\(removed ? ", removed" : ""): \(waited), worked \(TimelineWords.duration(workedSeconds)), finished and idle \(TimelineWords.duration(idleSeconds))"
        }

        /// Where the outline of a clicked piece lies: on that piece as it is painted now, which at the ends and
        /// where it is narrow is not where its times are; else on the one that covers most of its time.
        public func outline(of segment: Segment, on axis: Axis) -> ClosedRange<Double>? {
            func shared(_ other: Segment) -> TimeInterval { min(other.to, segment.to).timeIntervalSince(max(other.from, segment.from)) }
            let alike = segments.filter { $0.kind == segment.kind }
            if let painted = alike.first(where: { $0.from == segment.from && $0.to == segment.to })
                ?? alike.filter({ shared($0) > 0 }).max(by: { shared($0) < shared($1) }) {
                return painted.x0...painted.x1
            }
            let from = max(segment.from, axis.start), to = min(segment.to, axis.end)
            return before == nil && to >= from ? axis.x(from)...axis.x(to) : nil
        }

        /// What is at this place of the bar. A wait lies on top of its neighbours.
        public func segment(at x: Double) -> Segment? {
            segments.first { $0.kind == .waited && $0.x0 <= x && x <= $0.x1 } ?? segments.first { $0.x0 <= x && x <= $0.x1 }
        }

        /// What is said about this place of the bar, or of a folded time there.
        public func text(at x: Double) -> String? {
            if let fold = folds.first(where: { $0.x <= x && x <= $0.x + $0.width }) { return fold.help }
            if let segment = segment(at: x) { return words(segment) }
            return gaps.first { $0.x0 <= x && x <= $0.x1 }.map { "\(times($0.from, $0.to, Int($0.to.timeIntervalSince($0.from)))): not recorded" }
        }

        private func times(_ from: Date, _ to: Date, _ seconds: Int) -> String {
            "\(clock.when(from)) to \(clock.when(to)) (\(TimelineWords.duration(seconds)))"
        }

        /// "13:04 to 13:12 (8 min): waited for you: a question", the plan step and at most four events.
        public func words(_ segment: Segment) -> String {
            var state = segment.other ?? segment.kind.word
            if segment.kind == .waited, let reason = segment.reason {
                state += ": " + (["question": "a question", "terminal": "it asked in its terminal"][reason] ?? reason)
            }
            let several = segment.waits > 1
            var lines = several
                ? ["\(clock.when(segment.from)) to \(clock.when(segment.to)): \(segment.waits) waits, \(TimelineWords.duration(segment.seconds)) in all"]
                : ["\(times(segment.from, segment.to, segment.seconds)): \(state)"]
            if !several, let step = segment.step { lines.append("Step: \(step)") }
            lines += marks.filter { $0.kind != "subagent" && $0.at >= segment.from && $0.at < segment.to }.prefix(4).map { mark in
                "\(clock.when(mark.at)) \(mark.word)" + (mark.text.map { ": \($0)" } ?? "")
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
        public var width: Double

        public var label: String {
            let seconds = to.timeIntervalSince(from)
            if seconds < 3600 { return "\(Int((seconds / 60).rounded())) min" }
            if seconds < 72 * 3600 { return "\(Int((seconds / 3600).rounded())) h" }
            return "\(Int((seconds / 86400).rounded())) d"
        }
        public var help: String { "Nothing happened for \(label)" }
    }

    public struct Tick: Equatable, Sendable {
        public enum Kind: Sendable, Equatable { case time, fold, now }
        /// The time's place, and the middle of the label, which stays inside the axis.
        public var x: Double
        public var middle: Double
        public var label: String
        public var kind: Kind
    }

    public struct Axis: Equatable, Sendable {
        public var start: Date
        public var end: Date
        public var width: Double
        /// The pixels of one folded time: fewer where there are many in a narrow window.
        public var foldWidth: Double
        public var folds: [Fold]
        public var ticks: [Tick]
        var pixelsPerSecond: Double

        public func x(_ date: Date) -> Double {
            var x = 0.0, at = start
            for fold in folds {
                if date < fold.from { break }
                if date < fold.to { return fold.x + date.timeIntervalSince(fold.from) / fold.to.timeIntervalSince(fold.from) * foldWidth }
                x = fold.x + foldWidth
                at = fold.to
            }
            return x + date.timeIntervalSince(at) * pixelsPerSecond
        }

        public func date(_ x: Double) -> Date {
            let x = min(max(0, x), width)
            var passed = 0.0, at = start
            for fold in folds {
                if x < fold.x { break }
                if x < fold.x + foldWidth { return fold.from.addingTimeInterval((x - fold.x) / foldWidth * fold.to.timeIntervalSince(fold.from)) }
                passed = fold.x + foldWidth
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

    var clock: Clock
    /// A time as the screen says it.
    public func when(_ date: Date) -> String { clock.when(date) }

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

        init(_ lane: TimelineLane, fit: Bool?, spanStart: Date) {
            self.lane = lane
            pieces = Array(lane.pieces.drop { $0.kind == .ended }.reversed().drop { $0.kind == .ended }.reversed())
            busy = pieces.filter { $0.kind != .ended }.reduce(0) { $0 + $1.to.timeIntervalSince($1.from) }
            // Core says so with `fit`; the rule here is for one that does not, and a lane cut at the span's start is not short.
            let cut = lane.pieces.first.map { $0.from <= spanStart } == true
            short = lane.short == true || (fit == nil && !cut && lane.removed == true && busy < 60)
        }
    }

    public init(_ data: Timeline, width: Double, showShort: Bool, live: Bool, timeZone: TimeZone) {
        let width = max(1, width)
        let agents = data.lanes.map { Agent($0, fit: data.fit, spanStart: data.from) }.filter { !$0.pieces.isEmpty }
        let short = agents.filter(\.short).count
        // The short ones move no axis, unless there are only such: listing them moves nothing.
        let long = agents.filter { !$0.short }
        let first = (long.isEmpty ? agents : long).compactMap(\.pieces.first?.from).min()
        let axis = Self.axis(data, first: first, width: width, live: live, timeZone: timeZone)
        self.axis = axis
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = timeZone
        let clock = Clock(zone: timeZone, dated: !calendar.isDate(axis.start, inSameDayAs: axis.end))
        self.clock = clock
        /// Agents that exist, then removed ones, then those of under a minute.
        func group(_ agent: Agent) -> Int { agent.short ? 2 : agent.lane.removed == true ? 1 : 0 }
        rows = agents.filter { showShort || !$0.short }
            // Inside a group the most active first.
            .sorted { a, b in
                if group(a) != group(b) { return group(a) < group(b) }
                return a.busy != b.busy ? a.busy > b.busy : a.lane.sessionId < b.lane.sessionId
            }
            .map { Self.row($0, axis, data.gaps, clock, fitted: data.fit == true) }
        shortLine = short == 0 ? nil : short == 1 ? "1 agent ran for under a minute." : "\(short) agents ran for under a minute."
        let drawn = Set(rows.flatMap { $0.segments.map(\.kind) })
        legend = Kind.allCases.filter { $0 != .quiet && drawn.contains($0) }
    }

    static func formatter(_ pattern: String, _ zone: TimeZone) -> DateFormatter {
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
        var breaks = (data.breaks ?? []).compactMap { range -> TimelineRange? in
            let from = max(range.from, start), to = min(range.to, end)
            return to > from ? TimelineRange(from, to) : nil
        }.sorted { $0.from < $1.from }
        var folded = breaks.reduce(0) { $0 + $1.to.timeIntervalSince($1.from) }
        // Nothing but breaks: there is nothing to give room to.
        if folded >= end.timeIntervalSince(start) { (breaks, folded) = ([], 0) }
        let foldWidth = breaks.isEmpty ? 0 : min(28, width * 0.33 / Double(breaks.count))
        let scale = max(1, width - foldWidth * Double(breaks.count)) / max(1, end.timeIntervalSince(start) - folded)
        var folds: [Fold] = []
        var x = 0.0, at = start
        for range in breaks {
            x += max(0, range.from.timeIntervalSince(at)) * scale
            folds.append(Fold(from: range.from, to: range.to, x: x, width: foldWidth))
            x += foldWidth
            at = range.to
        }
        var axis = Axis(start: start, end: end, width: width, foldWidth: foldWidth, folds: folds, ticks: [], pixelsPerSecond: scale)
        axis.ticks = ticks(axis, live: live, timeZone: timeZone)
        return axis
    }

    /// The length of every break, "now", the first moment of each stretch between breaks, and round local times:
    /// each of the later ones only where it touches none before it.
    private static func ticks(_ axis: Axis, live: Bool, timeZone: TimeZone) -> [Tick] {
        let letter = 7.0, apart = 12.0
        var labels: [(left: Double, right: Double, tick: Tick)] = []
        func inside(_ left: Double, _ wide: Double) -> Double { min(max(0, left), max(0, axis.width - wide)) }
        func add(_ left: Double, _ x: Double, _ label: String, _ kind: Tick.Kind) {
            let wide = letter * Double(label.count)
            labels.append((left, left + wide, Tick(x: x, middle: left + wide / 2, label: label, kind: kind)))
        }
        @discardableResult func put(_ left: Double, _ x: Double, _ label: String, _ kind: Tick.Kind) -> Bool {
            let wide = letter * Double(label.count)
            if labels.contains(where: { left < $0.right + apart && left + wide + apart > $0.left }) { return false }
            add(left, x, label, kind)
            return true
        }
        @discardableResult func centred(_ x: Double, _ label: String, _ kind: Tick.Kind) -> Bool {
            put(inside(x - letter * Double(label.count) / 2, letter * Double(label.count)), x, label, kind)
        }
        // Every length is written: from the right, each moved left of "now" or of the one after it.
        var limit = live ? axis.width - letter * 3 - apart : axis.width
        for fold in axis.folds.reversed() {
            let wide = letter * Double(fold.label.count), x = fold.x + fold.width / 2
            let centre = inside(x - wide / 2, wide)
            let beside = min(centre, limit - wide)
            let left = beside >= 0 ? beside : centre
            add(left, x, fold.label, .fold)
            limit = left - apart
        }
        if live { centred(axis.width, "now", .now) }

        let steps = [60, 120, 300, 600, 900, 1800, 3600, 7200, 10800, 21600, 43200, 86400, 2 * 86400, 7 * 86400]
        // By the time that is drawn: what is folded takes no steps.
        let shown = axis.end.timeIntervalSince(axis.start) - axis.folds.reduce(0) { $0 + $1.to.timeIntervalSince($1.from) }
        let days = shown > 72 * 3600
        let step = steps.first { Double($0) * axis.pixelsPerSecond >= 90 && (!days || $0 >= 86400) } ?? 7 * 86400
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = timeZone
        var utc = calendar
        utc.timeZone = TimeZone(secondsFromGMT: 0)!
        let time = formatter("HH:mm", timeZone), day = formatter("d MMM", timeZone), both = formatter("d MMM HH:mm", timeZone)
        let first = calendar.startOfDay(for: axis.start), last = calendar.startOfDay(for: axis.end)
        /// The days that a label says already.
        var named: Set<Date> = []
        // A date where each stretch begins, so that none is without one.
        // A span of days without a break has a day on every label.
        if !axis.folds.isEmpty || (first != last && step < 86400) {
            for start in [axis.start] + axis.folds.map(\.to) {
                let x = axis.x(start)
                // After the length of the break before it.
                let after = labels.filter { $0.tick.kind == .fold && $0.tick.x < x }.map { $0.right + apart }.max() ?? 0
                // The longest that has room: without both, the date rather than the time.
                for format in first == last ? [time] : [both, day, time] {
                    let label = format.string(from: start)
                    guard put(inside(max(x, after), letter * Double(label.count)), x, label, .time) else { continue }
                    if format !== time || first == last { named.insert(calendar.startOfDay(for: start)) }
                    break
                }
            }
        }
        var date = first
        // Over the days of the local calendar, so that a change of the clock moves no step.
        while date <= last {
            var parts = calendar.dateComponents([.year, .month, .day], from: date)
            let number = utc.date(from: parts).map { Int($0.timeIntervalSince1970 / 86400) + 2_440_588 } ?? 0
            if step < 86400 || number % (step / 86400) == 0 {
                for second in stride(from: 0, to: 86400, by: step) {
                    parts.hour = second / 3600
                    parts.minute = second % 3600 / 60
                    guard let at = calendar.date(from: parts), at >= axis.start, at <= axis.end else { continue }
                    let x = axis.x(at)
                    if axis.folds.contains(where: { x >= $0.x && x <= $0.x + $0.width }) { continue }
                    if step >= 86400 {
                        centred(x, day.string(from: at), .time)
                    } else if first != last, !named.contains(date) {
                        if centred(x, both.string(from: at), .time) { named.insert(date) }
                    } else {
                        centred(x, time.string(from: at), .time)
                    }
                }
            }
            guard let next = calendar.date(byAdding: .day, value: 1, to: date) else { break }
            date = next
        }
        return labels.sorted { $0.left < $1.left }.map(\.tick)
    }

    private static func row(_ agent: Agent, _ axis: Axis, _ notRecorded: [TimelineRange], _ clock: Clock, fitted: Bool) -> Row {
        let lane = agent.lane, pieces = agent.pieces
        let before = pieces[pieces.count - 1].to <= axis.start ? pieces[0].from : nil
        // The axis may begin after an agent of under a minute, so its row says when it was, unless it waited.
        let second = lane.waitedSeconds > 0 ? "waited for you \(TimelineWords.duration(lane.waitedSeconds))"
            : agent.short || before != nil ? formatter("d MMM HH:mm", clock.zone).string(from: pieces[0].from) : "did not wait"
        var x0 = axis.x(max(pieces[0].from, axis.start)), x1 = axis.x(pieces[pieces.count - 1].to)
        x0 = max(0, min(x0, axis.width - leastBar))
        x1 = min(axis.width, max(x1, x0 + leastBar))
        // What has ended is the bar's neutral colour: nothing is said or chosen there.
        var segments = before == nil ? joined(pieces, axis, fitted: fitted).filter { $0.kind != .quiet || $0.other != nil } : []
        for i in segments.indices where segments[i].kind == .waited && segments[i].x1 - segments[i].x0 < leastWait {
            segments[i].x1 = min(x1, segments[i].x0 + leastWait)
            segments[i].x0 = max(x0, segments[i].x1 - leastWait)
        }
        // A bar made wider than its time is filled by what it shows.
        if !segments.isEmpty, x1 - x0 <= leastBar {
            segments[0].x0 = min(segments[0].x0, x0)
            segments[segments.count - 1].x1 = max(segments[segments.count - 1].x1, x1)
        }
        var parts: [Part] = []
        for segment in segments {
            var from = segment.x0
            for fold in axis.folds where !agent.short && fold.x < segment.x1 && fold.x + fold.width > from {
                if fold.x > from { parts.append(Part(kind: segment.kind, x0: from, x1: fold.x)) }
                from = fold.x + fold.width
            }
            if segment.x1 > from { parts.append(Part(kind: segment.kind, x0: from, x1: segment.x1)) }
        }
        return Row(id: lane.sessionId, removed: lane.removed == true, waitedSeconds: lane.waitedSeconds, workedSeconds: lane.workedSeconds, idleSeconds: lane.yourTurnSeconds,
                   x0: x0, x1: x1, segments: segments, parts: parts, before: before, secondLine: second, marks: lane.marks, gaps: notRecorded.compactMap { gap in
                       let from = max(gap.from, pieces[0].from), to = min(gap.to, pieces[pieces.count - 1].to)
                       return to > from ? Gap(from: from, to: to, x0: axis.x(from), x1: axis.x(to)) : nil
                   }, folds: axis.folds, clock: clock)
    }

    /// The pieces outside the folded times, joined so that each part can be seen and pointed at. The steps
    /// are those of Core's `fit`, so that both give one picture.
    private static func joined(_ pieces: [TimelinePiece], _ axis: Axis, fitted: Bool) -> [Segment] {
        var parts: [Segment] = []
        for piece in pieces {
            let a = max(piece.from, axis.start), b = min(piece.to, axis.end)
            guard b > a else { continue }
            var other: String?
            if case .other(let word) = piece.kind { other = word }
            // A piece across a folded time is one: it is painted around the band.
            parts.append(Segment(from: a, to: b, kind: Kind(piece.kind), other: other, reason: piece.reason, step: piece.step,
                                 seconds: piece.waitedSeconds ?? Int(b.timeIntervalSince(a).rounded()), waits: piece.waits ?? 1,
                                 x0: axis.x(a), x1: axis.x(b)))
        }
        // A Core with `fit` has joined what is to be joined.
        if fitted { return parts }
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

        // Waits close to each other are one with what lies between them, as long as that is no more than was
        // waited, or the whole is no wider than every wait is drawn: so they never chain into one long wait.
        var waits: [Segment] = []
        for part in whole {
            guard part.kind == .waited, let i = waits.lastIndex(where: { $0.kind == .waited }), part.x0 - waits[i].x1 < waitsApart else {
                waits.append(part)
                continue
            }
            let between = waits[(i + 1)...]
            let ends = [waits[i].to] + between.map(\.to), begins = between.map(\.from) + [part.from]
            let waited = waits[i].seconds + part.seconds
            // Neither a failure nor a time that was not recorded is taken in.
            guard !between.contains(where: { $0.kind == .failed }), ends == begins,
                  part.to.timeIntervalSince(waits[i].from) <= 2 * Double(waited) || part.x1 - waits[i].x0 <= leastWait else {
                waits.append(part)
                continue
            }
            var one = stretched(waits[i], from: waits[i].from, waits[i].x0, to: part.to, part.x1)
            one.seconds = waited
            // The same one goes on where only the step of the plan changed.
            if part.from > waits[i].to || one.reason != part.reason { one.waits += part.waits }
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
            guard let last = out.last, last.kind == part.kind, last.other == part.other, part.kind != .waited, part.from == last.to else {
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
