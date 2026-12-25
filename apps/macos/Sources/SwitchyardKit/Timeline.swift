import Foundation
import Observation

// docs/api.md, "Timeline": what every agent did, from the states Core recorded. Nothing here is worked out
// that was not recorded: no forecast, no percentage, and a time Core did not run stays "not recorded".

public struct TimelineRange: Codable, Sendable, Equatable {
    public var from: Date
    public var to: Date
    public init(_ from: Date, _ to: Date) { self.from = from; self.to = to }
}

public enum PieceKind: Codable, Sendable, Equatable {
    case worked, waited, yourTurn, review, limit, failed, ended, mixed
    /// A kind from a newer Core, in its word: drawn as no activity.
    case other(String)

    private static let named: [String: PieceKind] = ["worked": .worked, "waited": .waited, "your_turn": .yourTurn, "review": .review,
                                                     "limit": .limit, "failed": .failed, "ended": .ended, "mixed": .mixed]

    public init(from d: Decoder) throws {
        let word = try d.singleValueContainer().decode(String.self)
        self = Self.named[word] ?? .other(word)
    }

    public func encode(to e: Encoder) throws {
        var container = e.singleValueContainer()
        if case .other(let word) = self { try container.encode(word) }
        else { try container.encode(Self.named.first { $0.value == self }?.key ?? "") }
    }
}

public struct TimelinePiece: Codable, Sendable, Equatable {
    public var from: Date
    public var to: Date
    public var kind: PieceKind
    /// `question`, `terminal`, `interrupted`, or a newer one.
    public var reason: String?
    public var step: String?
    /// Of a wait that Core joined several into: how many, and how long without what lies between.
    public var waits: Int?
    public var waitedSeconds: Int?

    enum CodingKeys: String, CodingKey { case from, to, kind, reason, step, waits, waitedSeconds = "waited_seconds" }

    public init(from: Date, to: Date, kind: PieceKind, reason: String? = nil, step: String? = nil) {
        self.from = from; self.to = to; self.kind = kind; self.reason = reason; self.step = step
    }
}

public struct TimelineMark: Codable, Sendable, Equatable {
    public var at: Date
    public var end: Date?
    /// `subagent`, `question`, `pull_opened`, `checks_failed`, `merged`, `tag`, `circles`, `step`, or a newer one.
    public var kind: String
    public var text: String?
    /// How many marks too close to show apart this one stands for; `kind` and `text` are the most important one's.
    public var count: Int?

    public init(at: Date, end: Date? = nil, kind: String, text: String? = nil, count: Int? = nil) {
        self.at = at; self.end = end; self.kind = kind; self.text = text; self.count = count
    }

    public var word: String {
        switch kind {
        case "subagent": "subagent"
        case "question": "asked"
        case "pull_opened": "pull request opened"
        case "checks_failed": "checks failed"
        case "merged": "merged"
        case "tag": "tag"
        case "circles": "went in circles"
        case "step": "step finished"
        default: kind
        }
    }
}

public struct TimelineLane: Codable, Sendable, Equatable, Identifiable {
    public var sessionId: String
    public var name: String?
    public var agent: String?
    public var project: String?
    public var host: String?
    public var removed: Bool?
    /// Removed, and there for under a minute. Only a newer Core says so, and only when it is so.
    public var short: Bool?
    public var pieces: [TimelinePiece]
    public var marks: [TimelineMark]
    public var workedSeconds: Int
    public var waitedSeconds: Int
    /// Finished and the owner's turn: nothing was asked.
    public var yourTurnSeconds: Int
    public var id: String { sessionId }

    enum CodingKeys: String, CodingKey {
        case sessionId = "session_id", name, agent, project, host, removed, short, pieces, marks, workedSeconds = "worked_seconds", waitedSeconds = "waited_seconds",
             yourTurnSeconds = "your_turn_seconds"
    }
}

public struct TimelineAtOnce: Codable, Sendable, Equatable {
    public var at: Date
    public var working: Int
    public var waiting: Int
}

public struct TimelineLongest: Codable, Sendable, Equatable {
    public var sessionId: String
    public var from: Date
    public var seconds: Int
    public var reason: WaitingReason?
    enum CodingKeys: String, CodingKey { case sessionId = "session_id", from, seconds, reason }
}

public struct TimelineWaited: Codable, Sendable, Equatable {
    /// The time in which at least one agent waited.
    public var seconds: Int
    /// Every agent's waits, added up.
    public var addedSeconds: Int
    public var longest: TimelineLongest?
    enum CodingKeys: String, CodingKey { case seconds, addedSeconds = "added_seconds", longest }
}

public struct Timeline: Codable, Sendable, Equatable {
    public var from: Date
    public var to: Date
    public var statesSince: Date?
    public var detailsSince: Date?
    public var gaps: [TimelineRange]
    /// The pieces are ready to draw: the answer of a Core that knows `fit`.
    public var fit: Bool?
    /// Long times in which nothing happened. Only a Core that knows `fit` names them.
    public var breaks: [TimelineRange]?
    public var lanes: [TimelineLane]
    public var atOnce: [TimelineAtOnce]
    public var waited: TimelineWaited
    public var moreLanes: Int?
    public var notes: [String]?

    enum CodingKeys: String, CodingKey {
        case from, to, statesSince = "states_since", detailsSince = "details_since", gaps, fit, breaks, lanes, atOnce = "at_once", waited, moreLanes = "more_lanes", notes
    }
}

public enum TimelineSpan: Equatable, Sendable {
    case hours(Int)
    /// Dragged by the owner.
    case between(Date, Date)

    public static let choices: [(hours: Int, title: String)] = [(6, "6 hours"), (24, "24 hours"), (168, "7 days"), (720, "30 days")]
    /// Core refuses more.
    static let longest: TimeInterval = 31 * 86400

    func range(now: Date) -> TimelineRange {
        switch self {
        case .hours(let hours): TimelineRange(now.addingTimeInterval(TimeInterval(-hours) * 3600), now)
        case .between(let from, let to): TimelineRange(max(from, to.addingTimeInterval(-Self.longest)), to)
        }
    }
}

public enum TimelineWords {
    public static func duration(_ seconds: Int) -> String {
        if seconds > 0 && seconds < 60 { return "under 1 min" }
        let minutes = seconds / 60
        if minutes < 60 { return "\(minutes) min" }
        return minutes % 60 == 0 ? "\(minutes / 60) h" : "\(minutes / 60) h \(minutes % 60) min"
    }
}

extension CoreClient {
    public func timeline(_ range: TimelineRange, resolutionSeconds: Int) async throws -> Timeline {
        try await call("timeline.get", params: .object(["from": .string(CoreJSON.formatDate(range.from)), "to": .string(CoreJSON.formatDate(range.to)),
                                                        "resolution_seconds": .number(Double(resolutionSeconds)),
                                                        "fit": .bool(true)]))
    }
}

@MainActor @Observable
public final class TimelineModel {
    @ObservationIgnored weak var store: AppStore?
    public internal(set) var supported = false
    public private(set) var data: Timeline?
    public private(set) var error: String?
    public private(set) var span: TimelineSpan = .hours(24)
    /// The removed agents that ran for under a minute are listed as rows.
    public var showShort = false
    /// The part of a bar that was clicked, or chosen with the arrow keys.
    public var selected: Selected?
    /// The row that the arrow keys are on.
    public private(set) var current: String?
    /// What is under the pointer. Read only by the card that shows it, so that a move draws no row again.
    public private(set) var under: Hover?
    /// The pixels across a row's bar.
    @ObservationIgnored public var width = 800
    @ObservationIgnored public var now: @MainActor () -> Date = { Date() }
    @ObservationIgnored public var rest = Duration.seconds(4)
    /// The pointer is on the bars: a new reading waits, so that nothing moves under it.
    @ObservationIgnored private var holding = false
    @ObservationIgnored private var movedAt = ContinuousClock.now
    @ObservationIgnored private var resting: Task<Void, Never>?
    @ObservationIgnored private var waitingReading: (answer: Timeline, asked: TimelineRange)?
    @ObservationIgnored private var asked = 0
    @ObservationIgnored private var taken = 0
    /// The span that `data` was read for.
    @ObservationIgnored private var shownSpan: TimelineSpan?
    /// A span is being dragged over the axis: no reading moves it meanwhile.
    @ObservationIgnored private var dragged = false
    /// The width the newest reading was asked for; 0 before the first.
    @ObservationIgnored private var readWidth = 0
    @ObservationIgnored private var resized: Task<Void, Never>?
    /// The newest reading failed while the pointer held the picture: it is said when it lets go.
    @ObservationIgnored private var waitingError: String?
    /// Counts the changes of `data`.
    @ObservationIgnored private var version = 0
    /// The last picture: it is asked for again and again while nothing changes, as in a drag.
    @ObservationIgnored private var drawn: (key: PictureKey, picture: TimelinePicture)?
    /// Where the time asked for began: `data.from` may be later.
    private var askedFrom: Date?

    public struct Selected: Equatable, Sendable {
        public var sessionId: String
        public var segment: TimelinePicture.Segment
        public init(sessionId: String, segment: TimelinePicture.Segment) { self.sessionId = sessionId; self.segment = segment }
    }

    public struct Hover: Equatable, Sendable {
        public var text: String
        /// Where the pointer is on the screen's content.
        public var x: Double
        public var y: Double
    }

    private struct PictureKey: Equatable {
        var version: Int
        var width: Double
        var showShort: Bool
        var live: Bool
        var zone: TimeZone
    }

    public func picture(width: Double) -> TimelinePicture? {
        // Read before the cache is looked at, so that whoever asks is told of a change.
        let data = data, showShort = showShort
        guard let data else { return nil }
        var live = true
        if case .between = shownSpan ?? span { live = false }
        let key = PictureKey(version: version, width: width, showShort: showShort, live: live, zone: .current)
        if let drawn, drawn.key == key { return drawn.picture }
        let picture = TimelinePicture(data, width: width, showShort: showShort, live: live, timeZone: key.zone)
        drawn = (key, picture)
        return picture
    }

    private var rows: [TimelinePicture.Row] { picture(width: Double(width))?.rows ?? [] }

    /// The bar has this many pixels. What was joined for a much different width is read again.
    public func setWidth(_ pixels: Int) {
        width = max(1, pixels)
        resized?.cancel()
        guard readWidth > 0, abs(width - readWidth) * 10 > readWidth else { return }
        resized = Task { [weak self] in
            try? await Task.sleep(for: .milliseconds(250))
            if !Task.isCancelled { await self?.load() }
        }
    }

    public func dragging(_ on: Bool) {
        dragged = on
        if on { return }
        if holding { showWhenResting() } else { showWaiting() }
    }

    /// The dragged time, unless it is under a minute.
    public func zoom(_ from: Date, _ to: Date) async {
        if to.timeIntervalSince(from) >= 60 { await choose(.between(from, to)) }
    }

    /// Up or down a row.
    public func move(_ by: Int) {
        let rows = rows
        guard !rows.isEmpty else { return }
        let at = rows.firstIndex { $0.id == current }.map { min(max(0, $0 + by), rows.count - 1) } ?? (by > 0 ? 0 : rows.count - 1)
        current = rows[at].id
        if selected?.sessionId != current { selected = nil }
    }

    /// Left or right a part of a row's bar: of this row, or of the one the keys are on.
    public func step(_ by: Int, in sessionId: String? = nil) {
        let rows = rows
        guard let row = rows.first(where: { $0.id == sessionId ?? current }) ?? rows.first, !row.segments.isEmpty else { return }
        var to = by > 0 ? 0 : row.segments.count - 1
        if let selected, selected.sessionId == row.id {
            let middle = selected.segment.from.addingTimeInterval(selected.segment.to.timeIntervalSince(selected.segment.from) / 2)
            if let at = row.segments.lastIndex(where: { $0.from <= middle && middle <= $0.to }) { to = min(max(0, at + by), row.segments.count - 1) }
        }
        current = row.id
        selected = Selected(sessionId: row.id, segment: row.segments[to])
    }

    /// `x` is along the row's bar; `atX` and `atY` say where the pointer is on the screen.
    public func point(_ row: TimelinePicture.Row, x: Double, atX: Double, atY: Double) {
        hold(true)
        let new = row.text(at: x).map { Hover(text: $0, x: atX, y: atY) }
        if new != under { under = new }
    }

    public func pointerLeft() {
        if under != nil { under = nil }
        hold(false)
    }

    public func click(_ row: TimelinePicture.Row, x: Double) {
        current = row.id
        selected = row.segment(at: x).map { Selected(sessionId: row.id, segment: $0) }
        pointerLeft()
    }

    /// What was clicked, in words, with the agent's name.
    public var selectedText: String? {
        guard let selected, let row = picture(width: Double(width))?.row(selected.sessionId) else { return nil }
        return "\(name(of: selected.sessionId))\n\(row.words(selected.segment))"
    }

    public func load() async {
        guard supported, let store else { return }
        asked += 1
        let number = asked, span = span, range = span.range(now: now())
        readWidth = max(1, width)
        let resolution = max(1, Int(range.to.timeIntervalSince(range.from)) / readWidth)
        do {
            let answer = try await store.client.timeline(range, resolutionSeconds: resolution)
            // An answer for a span that is not chosen any more never takes its place.
            guard span == self.span, number > taken else { return }
            taken = number
            waitingError = nil
            if holding || dragged, shownSpan == span { waitingReading = (answer, range); showWhenResting() }
            else { show(answer, asked: range, for: span) }
        } catch {
            guard span == self.span, number > taken else { return }
            if holding || dragged {
                waitingError = error.localizedDescription
                showWhenResting()
            } else {
                self.error = error.localizedDescription
            }
        }
    }

    private func show(_ answer: Timeline, asked range: TimelineRange, for span: TimelineSpan) {
        waitingReading = nil
        error = nil
        shownSpan = span
        if askedFrom != range.from { askedFrom = range.from }
        if data != answer {
            data = answer
            version += 1
            // What the card says may not be so any more.
            under = nil
        }
        follow()
    }

    /// What was clicked, as the new reading has it: it grows, and the span moves over it.
    private func follow() {
        guard let selected else { return }
        let old = selected.segment
        func shared(_ segment: TimelinePicture.Segment) -> TimeInterval { min(segment.to, old.to).timeIntervalSince(max(segment.from, old.from)) }
        let segment = picture(width: Double(width))?.row(selected.sessionId)?.segments
            .filter { $0.kind == old.kind && shared($0) > 0 }.max { shared($0) < shared($1) }
        let new = segment.map { Selected(sessionId: selected.sessionId, segment: $0) }
        if new != selected { self.selected = new }
    }

    public func choose(_ span: TimelineSpan) async {
        self.span = span
        selected = nil
        dragged = false
        waitingError = nil
        await load()
    }

    public func hold(_ on: Bool) {
        holding = on
        movedAt = .now
        if !on { showWaiting() }
    }

    private func showWaiting() {
        guard !dragged else { return }
        if let waitingReading, let shownSpan { show(waitingReading.answer, asked: waitingReading.asked, for: shownSpan) }
        if let waitingError {
            error = waitingError
            self.waitingError = nil
        }
    }

    /// A pointer that rests holds a reading only for a short while.
    private func showWhenResting() {
        guard resting == nil else { return }
        resting = Task { [weak self] in
            while let self, self.waitingReading != nil || self.waitingError != nil, !self.dragged {
                let wait = self.movedAt + self.rest - .now
                if wait <= .zero { self.showWaiting(); break }
                try? await Task.sleep(for: wait)
            }
            self?.resting = nil
        }
    }

    public func name(of sessionId: String) -> String {
        if let store, let session = store.session(sessionId) { return CopyText.visible(store.title(for: session)) }
        return data?.lanes.first { $0.sessionId == sessionId }?.name.map(CopyText.visible) ?? "Not available"
    }

    /// The one sentence above the rows.
    public var sentence: String? {
        guard let data else { return nil }
        guard data.waited.seconds > 0 else { return "No agent waited for you." }
        return "Agents waited for you \(TimelineWords.duration(data.waited.seconds))"
    }

    public var longestLine: String? {
        guard let data, data.waited.seconds > 0, let longest = data.waited.longest else { return nil }
        var name = name(of: longest.sessionId)
        if name.count > 40 { name = name.prefix(40) + "\u{2026}" }
        let at = picture(width: Double(width))?.when(longest.from) ?? ""
        return "Longest: \(TimelineWords.duration(longest.seconds)) (\(name), \(at))"
    }

    /// Where recording began, only when the time asked for begins before it, what Core says, and the agents left out.
    public var note: String? {
        var parts: [String] = []
        if let since = data?.statesSince, let askedFrom, since > askedFrom {
            let format = DateFormatter()
            format.locale = Locale(identifier: "en_US_POSIX")
            format.dateFormat = "d MMM HH:mm"
            parts.append("Nothing recorded before \(format.string(from: since)).")
        }
        parts += (data?.notes ?? []).map(CopyText.visible)
        if let more = data?.moreLanes, more > 0 { parts.append(more == 1 ? "1 less busy agent is not shown." : "\(more) less busy agents are not shown.") }
        return parts.isEmpty ? nil : parts.joined(separator: " ")
    }
}
