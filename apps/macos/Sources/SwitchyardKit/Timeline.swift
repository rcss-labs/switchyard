import Foundation
import Observation

// docs/api.md, "Timeline": what every agent did, from the states Core recorded. Nothing here is worked out
// that was not recorded: no forecast, no percentage, and a time Core did not run stays "not recorded".

public struct TimelineRange: Codable, Sendable, Equatable {
    public var from: Date
    public var to: Date
    public init(_ from: Date, _ to: Date) { self.from = from; self.to = to }
}

public enum PieceKind: String, Codable, Sendable, Equatable, CaseIterable {
    case worked, waited, yourTurn = "your_turn", review, limit, failed, ended, mixed
    /// A kind from a newer Core: drawn, and called "another state".
    case unknown
    public init(from d: Decoder) throws {
        self = PieceKind(rawValue: try d.singleValueContainer().decode(String.self)) ?? .unknown
    }
    public var word: String {
        switch self {
        case .worked: "worked"
        case .waited: "waited for you"
        case .yourTurn: "your turn"
        case .review: "in review"
        case .limit: "stopped by a limit"
        case .failed: "failed"
        case .ended: "ended"
        case .mixed: "several states, too short to show apart"
        case .unknown: "another state"
        }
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

    /// Why it waited, in words.
    public var reasonWords: String? {
        guard kind == .waited else { return nil }
        return switch reason {
        case .question: "a question to you"
        case .terminal: "something asked in its terminal"
        case .interrupted: "stopped in the middle of its work"
        case .unknown, nil: nil
        }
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

    public func words(now: Date) -> String {
        let one = text.map { "\(word): \($0)" } ?? word
        guard let count, count > 1 else { return one }
        let from = LimitClock.text(at, now: now)
        return "\(one) (\(count) marks, \(end.map { "\(from) to \(LimitClock.text($0, now: now))" } ?? "from \(from)"))"
    }

    public var word: String {
        switch kind {
        case "subagent": "subagent"
        case "question": "question"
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
    public var pieces: [TimelinePiece]
    public var marks: [TimelineMark]
    public var workedSeconds: Int
    public var waitedSeconds: Int
    /// Finished and the owner's turn: nothing was asked.
    public var yourTurnSeconds: Int
    public var id: String { sessionId }

    enum CodingKeys: String, CodingKey {
        case sessionId = "session_id", name, agent, project, host, removed, pieces, marks, workedSeconds = "worked_seconds", waitedSeconds = "waited_seconds",
             yourTurnSeconds = "your_turn_seconds"
    }

    var firstActivity: Date? { [pieces.first?.from, marks.first?.at].compactMap { $0 }.min() }
}

public struct TimelineAtOnce: Codable, Sendable, Equatable {
    public var at: Date
    public var working: Int
    public var waiting: Int
}

extension TimelineAtOnce {
    /// The heights of its two parts in a strip.
    public func heights(top: Int, in height: Double) -> (waiting: Double, working: Double) {
        // One wait among many agents is still seen.
        let wait = waiting > 0 ? max(3, Double(waiting) / Double(top) * height) : 0
        return (wait, min(Double(working) / Double(top) * height, height - wait))
    }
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
    public var lanes: [TimelineLane]
    public var atOnce: [TimelineAtOnce]
    public var waited: TimelineWaited
    public var moreLanes: Int?
    public var notes: [String]?

    enum CodingKeys: String, CodingKey {
        case from, to, statesSince = "states_since", detailsSince = "details_since", gaps, lanes, atOnce = "at_once", waited, moreLanes = "more_lanes", notes
    }

    /// Where nothing is known: before Core recorded, and while it did not run.
    public var notRecorded: [TimelineRange] {
        guard let statesSince else { return [TimelineRange(from, to)] }
        return (statesSince > from ? [TimelineRange(from, min(statesSince, to))] : []) + gaps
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
                                                        "resolution_seconds": .number(Double(resolutionSeconds))]))
    }
}

@MainActor @Observable
public final class TimelineModel {
    @ObservationIgnored weak var store: AppStore?
    public internal(set) var supported = false
    public private(set) var data: Timeline?
    public private(set) var error: String?
    public private(set) var span: TimelineSpan = .hours(24)
    public var onlyWaited = false
    /// The piece that was clicked.
    public var selected: Selected?
    /// What is under the pointer. Read only by the line that shows it, so that a move draws no lane again.
    public private(set) var under: Hover?
    /// The pixels across a lane: shorter pieces come joined.
    @ObservationIgnored public var width = 800
    @ObservationIgnored public var now: @MainActor () -> Date = { Date() }
    @ObservationIgnored public var rest = Duration.seconds(4)
    /// The pointer is on the lanes: a new reading waits, so that nothing moves under it.
    @ObservationIgnored private var holding = false
    @ObservationIgnored private var movedAt = ContinuousClock.now
    @ObservationIgnored private var resting: Task<Void, Never>?
    @ObservationIgnored private var waitingReading: Timeline?
    @ObservationIgnored private var asked = 0
    @ObservationIgnored private var taken = 0
    /// The span that `data` was read for.
    @ObservationIgnored private var shownSpan: TimelineSpan?

    public struct Selected: Equatable, Sendable {
        public var sessionId: String
        public var piece: TimelinePiece
        public init(sessionId: String, piece: TimelinePiece) { self.sessionId = sessionId; self.piece = piece }
    }

    public struct Hover: Equatable, Sendable {
        public var sessionId: String
        public var piece: TimelinePiece?
        public var marks: [TimelineMark]
        public init(sessionId: String, piece: TimelinePiece?, marks: [TimelineMark]) { self.sessionId = sessionId; self.piece = piece; self.marks = marks }
    }

    public func point(_ lane: TimelineLane, at time: Date, slack: TimeInterval) {
        hold(true)
        let hit = Self.hit(lane, at: time, slack: slack)
        let new = hit.piece == nil && hit.marks.isEmpty ? nil : Hover(sessionId: lane.sessionId, piece: hit.piece, marks: hit.marks)
        if new != under { under = new }
    }

    public func pointerLeft() {
        if under != nil { under = nil }
        hold(false)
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
            if holding, shownSpan == span { waitingReading = answer; showWhenResting() }
            else { show(answer, for: span) }
        } catch {
            if span == self.span, number > taken { self.error = error.localizedDescription }
        }
    }

    private func show(_ answer: Timeline, for span: TimelineSpan) {
        waitingReading = nil
        shownSpan = span
        if data != answer { data = answer }
        follow(answer)
    }

    /// The clicked piece as the new reading has it: it grows, and the span moves over it.
    private func follow(_ answer: Timeline) {
        guard let selected else { return }
        let old = selected.piece
        func shared(_ piece: TimelinePiece) -> TimeInterval { min(piece.to, old.to).timeIntervalSince(max(piece.from, old.from)) }
        let piece = answer.lanes.first { $0.sessionId == selected.sessionId }?.pieces
            .filter { $0.kind == old.kind && shared($0) > 0 }.max { shared($0) < shared($1) }
        let new = piece.map { Selected(sessionId: selected.sessionId, piece: $0) }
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
        if let waitingReading, let shownSpan { show(waitingReading, for: shownSpan) }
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

    /// By project, then by the first activity in the span. Lanes with nothing in it are left out.
    public var lanes: [TimelineLane] {
        (data?.lanes ?? [])
            .filter { $0.firstActivity != nil && (!onlyWaited || $0.waitedSeconds > 0) }
            .sorted { a, b in
                let (p, q) = (a.project ?? "\u{10FFFF}", b.project ?? "\u{10FFFF}")
                return p != q ? p < q : (a.firstActivity ?? .distantFuture) < (b.firstActivity ?? .distantFuture)
            }
    }

    public func name(of sessionId: String) -> String {
        if let store, let session = store.session(sessionId) { return CopyText.visible(store.title(for: session)) }
        return data?.lanes.first { $0.sessionId == sessionId }?.name.map(CopyText.visible) ?? "Not available"
    }

    /// The one sentence above the lanes.
    public var sentence: String? {
        guard let data else { return nil }
        guard data.waited.seconds > 0 else { return "No agent waited for you in this span." }
        var text = "Agents waited for you \(TimelineWords.duration(data.waited.seconds)) in this span"
        if let longest = data.waited.longest {
            text += "; the longest was \(TimelineWords.duration(longest.seconds)) (\(name(of: longest.sessionId)), \(LimitClock.text(longest.from, now: now())))"
        }
        return text + "."
    }

    /// The tooltip of the sentence: two that waited at once count twice here.
    public var sentenceHelp: String? {
        guard let added = data?.waited.addedSeconds, added > 0 else { return nil }
        return "Added up over all agents: \(TimelineWords.duration(added))."
    }

    /// What is at this time of a lane: the piece and the marks within `slack` seconds.
    public static func hit(_ lane: TimelineLane, at time: Date, slack: TimeInterval) -> (piece: TimelinePiece?, marks: [TimelineMark]) {
        let marks = lane.marks.filter { time >= $0.at.addingTimeInterval(-slack) && time <= ($0.end ?? $0.at).addingTimeInterval(slack) }
        return (lane.pieces.first { $0.from <= time && time < $0.to }, marks)
    }
}
