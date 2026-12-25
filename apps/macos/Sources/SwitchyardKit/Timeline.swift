import Foundation
import Observation

// docs/api.md, "Timeline": what every agent did, from the states Core recorded. Nothing here is worked out
// that was not recorded: no forecast, no percentage, and a time Core did not run stays "not recorded".

public struct TimelineRange: Codable, Sendable, Equatable {
    public var from: Date
    public var to: Date
    public init(_ from: Date, _ to: Date) { self.from = from; self.to = to }
}

public enum PieceKind: String, Codable, Sendable, Equatable {
    case worked, waited, yourTurn = "your_turn", review, limit, failed, ended, mixed
    /// A kind from a newer Core: drawn as no activity.
    case unknown
    public init(from d: Decoder) throws {
        self = PieceKind(rawValue: try d.singleValueContainer().decode(String.self)) ?? .unknown
    }
}

public struct TimelinePiece: Codable, Sendable, Equatable {
    public var from: Date
    public var to: Date
    public var kind: PieceKind
    public var reason: WaitingReason?
    public var step: String?

    public init(from: Date, to: Date, kind: PieceKind, reason: WaitingReason? = nil, step: String? = nil) {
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
        default: "noted"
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
    /// Long times in which nothing happened. Only a Core that knows `fit` names them.
    public var breaks: [TimelineRange]?
    public var lanes: [TimelineLane]
    public var atOnce: [TimelineAtOnce]
    public var waited: TimelineWaited
    public var moreLanes: Int?
    public var notes: [String]?

    enum CodingKeys: String, CodingKey {
        case from, to, statesSince = "states_since", detailsSince = "details_since", gaps, breaks, lanes, atOnce = "at_once", waited, moreLanes = "more_lanes", notes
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
        if seconds < 60 { return "under 1 min" }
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
    /// The part of a bar that was clicked.
    public var selected: Selected?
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

    public func picture(width: Double) -> TimelinePicture? {
        guard let data else { return nil }
        var live = true
        if case .between = shownSpan ?? span { live = false }
        return TimelinePicture(data, width: width, showShort: showShort, live: live, timeZone: .current)
    }

    /// `x` is along the row's bar; `atX` and `atY` say where the pointer is on the screen.
    public func point(_ row: TimelinePicture.Row, x: Double, atX: Double, atY: Double) {
        hold(true)
        let new = row.text(at: x, now: now()).map { Hover(text: $0, x: atX, y: atY) }
        if new != under { under = new }
    }

    public func pointerLeft() {
        if under != nil { under = nil }
        hold(false)
    }

    public func click(_ row: TimelinePicture.Row, x: Double) {
        selected = row.segment(at: x).map { Selected(sessionId: row.id, segment: $0) }
        pointerLeft()
    }

    /// What was clicked, in words, with the agent's name.
    public var selectedText: String? {
        guard let selected, let row = picture(width: Double(width))?.row(selected.sessionId) else { return nil }
        return "\(name(of: selected.sessionId))\n\(row.words(selected.segment, now: now()))"
    }

    public func load() async {
        guard supported, let store else { return }
        asked += 1
        let number = asked, span = span, range = span.range(now: now())
        let resolution = max(1, Int(range.to.timeIntervalSince(range.from)) / max(1, width))
        do {
            let answer = try await store.client.timeline(range, resolutionSeconds: resolution)
            // An answer for a span that is not chosen any more never takes its place.
            guard span == self.span, number > taken else { return }
            taken = number
            error = nil
            if holding, shownSpan == span { waitingReading = (answer, range); showWhenResting() }
            else { show(answer, asked: range, for: span) }
        } catch {
            if span == self.span, number > taken { self.error = error.localizedDescription }
        }
    }

    private func show(_ answer: Timeline, asked range: TimelineRange, for span: TimelineSpan) {
        waitingReading = nil
        shownSpan = span
        if askedFrom != range.from { askedFrom = range.from }
        if data != answer { data = answer }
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
        await load()
    }

    public func hold(_ on: Bool) {
        holding = on
        movedAt = .now
        if !on { showWaiting() }
    }

    private func showWaiting() {
        if let waitingReading, let shownSpan { show(waitingReading.answer, asked: waitingReading.asked, for: shownSpan) }
    }

    /// A pointer that rests holds a reading only for a short while.
    private func showWhenResting() {
        guard resting == nil else { return }
        resting = Task { [weak self] in
            while let self, self.waitingReading != nil {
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
        return "Longest: \(TimelineWords.duration(longest.seconds)) (\(name(of: longest.sessionId)), \(LimitClock.text(longest.from, now: now())))"
    }

    /// Where recording began, only when the time asked for begins before it, and the agents left out.
    public var note: String? {
        var parts: [String] = []
        if let since = data?.statesSince, let askedFrom, since > askedFrom {
            let format = DateFormatter()
            format.locale = Locale(identifier: "en_US_POSIX")
            format.dateFormat = "d MMM HH:mm"
            parts.append("Nothing recorded before \(format.string(from: since)).")
        }
        if let more = data?.moreLanes, more > 0 { parts.append(more == 1 ? "1 less busy agent is not shown." : "\(more) less busy agents are not shown.") }
        return parts.isEmpty ? nil : parts.joined(separator: " ")
    }
}
