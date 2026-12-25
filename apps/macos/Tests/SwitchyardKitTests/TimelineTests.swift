import Foundation
import Testing
import FakeCoreKit
@testable import SwitchyardKit

@MainActor @Suite struct TimelineTests {
    private var fixture: Timeline { FakeReach.fixture("timeline.json") }
    private let utc = TimeZone(identifier: "UTC")!
    /// 2026-12-25T11:00:00Z
    private let base = Date(timeIntervalSince1970: 1_798_196_400)

    /// Seconds after `base`, and a kind.
    private func piece(_ from: Double, _ to: Double, _ kind: PieceKind, reason: WaitingReason? = nil, step: String? = nil) -> TimelinePiece {
        TimelinePiece(from: base + from, to: base + to, kind: kind, reason: reason, step: step)
    }

    private func lane(_ id: String, _ pieces: [TimelinePiece], removed: Bool = false, marks: [TimelineMark] = []) -> TimelineLane {
        func seconds(_ kind: PieceKind) -> Int { Int(pieces.filter { $0.kind == kind }.reduce(0) { $0 + $1.to.timeIntervalSince($1.from) }) }
        return TimelineLane(sessionId: id, removed: removed, pieces: pieces, marks: marks, workedSeconds: seconds(.worked), waitedSeconds: seconds(.waited),
                            yourTurnSeconds: seconds(.yourTurn))
    }

    private func timeline(_ lanes: [TimelineLane], from: Double = -3600, to: Double = 1000, breaks: [TimelineRange]? = nil) -> Timeline {
        Timeline(from: base + from, to: base + to, gaps: [], breaks: breaks, lanes: lanes, atOnce: [], waited: TimelineWaited(seconds: 0, addedSeconds: 0))
    }

    /// One second is one pixel where the axis runs from `base` to `base + 1000`.
    private func picture(_ data: Timeline, width: Double = 1000, showShort: Bool = false, live: Bool = true) -> TimelinePicture {
        TimelinePicture(data, width: width, showShort: showShort, live: live, timeZone: utc)
    }

    private func drawn(_ row: TimelinePicture.Row) -> [String] {
        row.segments.map { "\($0.kind) \(Int($0.x0.rounded()))-\(Int($0.x1.rounded()))" }
    }

    // MARK: - Joining

    @Test func aPieceTooNarrowToReadGoesIntoItsNeighbourAndNeverStretchesAWait() {
        let one = lane("a", [piece(0, 100, .yourTurn), piece(100, 103, .worked), piece(103, 300, .yourTurn), piece(300, 400, .waited),
                             piece(400, 404, .yourTurn), piece(404, 600, .worked), piece(600, 603, .review), piece(603, 1000, .worked)])
        #expect(drawn(picture(timeline([one])).rows[0]) == ["finished 0-300", "waited 300-400", "worked 400-1000"])
        // At the start of a bar it goes forward.
        let first = lane("b", [piece(0, 3, .yourTurn), piece(3, 1000, .worked)])
        #expect(drawn(picture(timeline([first])).rows[0]) == ["worked 0-1000"])
    }

    @Test func aWaitIsSeenAndTwoWaitsCloseTogetherAreOne() throws {
        let one = lane("a", [piece(0, 200, .worked), piece(200, 201, .waited, reason: .question), piece(201, 500, .worked),
                             piece(500, 540, .waited, reason: .question), piece(540, 548, .yourTurn), piece(548, 560, .waited, reason: .terminal),
                             piece(560, 999, .worked), piece(999, 1000, .waited)])
        let row = picture(timeline([one])).rows[0]
        #expect(drawn(row) == ["worked 0-200", "waited 200-206", "worked 201-500", "waited 500-560", "worked 560-999", "waited 994-1000"])
        let joined = row.segments[3]
        // What was asked is not the same, and the time between them was not a wait.
        #expect(joined.seconds == 52 && joined.reason == nil && joined.from == base + 500 && joined.to == base + 560)
        #expect(row.segments[1].reason == .question)
    }

    // MARK: - The axis

    @Test func theAxisStartsAtTheQuarterHourBeforeTheFirstActivity() {
        let at = picture(timeline([lane("a", [piece(1000, 5000, .worked)])], from: -20000, to: 8100), width: 500).axis
        #expect(at.start == base + 900 && at.end == base + 8100)
        #expect(at.x(base + 900) == 0 && at.x(base + 8100) == 500)
        #expect(at.date(250) == base + 4500)
        // Times are round, "now" is at the right end, and no label lies on another.
        #expect(at.ticks.map(\.label) == ["11:30", "12:00", "12:30", "13:00", "now"])
        #expect(zip(at.ticks, at.ticks.dropFirst()).allSatisfy { $1.x - $0.x >= 60 })
        let narrow = picture(timeline([lane("a", [piece(1000, 5000, .worked)])], to: 8100), width: 240).axis
        #expect(narrow.ticks.map(\.label) == ["12:00", "now"])
        #expect(picture(timeline([lane("a", [piece(1000, 5000, .worked)])], to: 8100), live: false).axis.ticks.last?.label == "13:15")
    }

    @Test func aSpanOfDaysShowsDays() {
        let day = 86400.0
        let axis = picture(timeline([lane("a", [piece(0, 3600, .worked)])], from: -100_000, to: 6 * day)).axis
        // From the six hours before the first activity, as Core does it.
        #expect(axis.start == base - 5 * 3600)
        #expect(axis.ticks.map(\.label) == ["26 Dec", "27 Dec", "28 Dec", "29 Dec", "30 Dec", "31 Dec", "now"])
    }

    @Test func aLongEmptyTimeIsOneNarrowBandWithItsLength() {
        let data = timeline([lane("a", [piece(0, 900, .worked), piece(900, 69_300, .review), piece(69_300, 70_200, .worked)])],
                            to: 70_200, breaks: [TimelineRange(base + 900, base + 69_300)])
        let made = picture(data, width: 1028)
        let fold = made.axis.folds[0]
        #expect(made.axis.folds.count == 1 && fold.x == 500 && TimelinePicture.Axis.foldWidth == 28)
        #expect(fold.label == "19 h" && fold.help == "Nothing happened for 19 h")
        #expect(made.axis.x(base + 69_300) == 528 && made.axis.date(528 + 250) == base + 69_750)
        // The bar goes on through the band in its neutral colour: nothing of a state is drawn there.
        let row = made.rows[0]
        #expect(row.x0 == 0 && row.x1 == 1028)
        #expect(drawn(row) == ["worked 0-500", "worked 528-1028"])
        #expect(made.axis.ticks.allSatisfy { $0.label == "now" || $0.x < 500 - 30 || $0.x > 528 + 30 })
    }

    // MARK: - Rows

    @Test func agentsThatExistComeFirstAndTheMostActiveFirst() {
        let data = timeline([lane("gone", [piece(0, 900, .worked)], removed: true), lane("little", [piece(0, 100, .worked)]),
                             lane("much", [piece(100, 800, .worked)]), lane("none", [piece(0, 500, .ended)])])
        let made = picture(data)
        // An agent that only stayed ended has nothing to draw.
        #expect(made.rows.map(\.id) == ["much", "little", "gone"])
        #expect(made.rows.map(\.removed) == [false, false, true])
    }

    @Test func aBarRunsFromTheFirstToTheLastMoment() {
        let data = timeline([lane("a", [piece(-500, 0, .ended), piece(0, 100, .worked), piece(400, 500, .worked), piece(500, 900, .ended)]),
                             lane("b", [piece(999, 1000, .worked)])])
        let rows = picture(data).rows
        #expect(rows[0].x0 == 0 && rows[0].x1 == 500)
        // What was not recorded in between is the bar's own neutral colour.
        #expect(drawn(rows[0]) == ["worked 0-100", "worked 400-500"])
        #expect(rows[1].x1 - rows[1].x0 == 8 && rows[1].x1 <= 1000)
    }

    @Test func removedAgentsThatRanForUnderAMinuteAreOneLine() {
        var told = lane("told", [piece(0, 500, .worked)], removed: true)
        told.short = true
        let data = timeline([lane("a", [piece(0, 1000, .worked)]), lane("brief", [piece(10, 40, .worked), piece(40, 900, .ended)], removed: true),
                             lane("long", [piece(10, 80, .waited)], removed: true), lane("alive", [piece(10, 40, .worked)]), told])
        let folded = picture(data)
        #expect(folded.rows.map(\.id) == ["a", "alive", "long"])
        #expect(folded.shortLine == "2 agents ran for under a minute.")
        let shown = picture(data, showShort: true)
        #expect(shown.rows.map(\.id) == ["a", "alive", "told", "long", "brief"])
        #expect(shown.shortLine == "2 agents ran for under a minute.")
        var one = data
        one.lanes.removeLast()
        #expect(picture(one).shortLine == "1 agent ran for under a minute.")
        one.lanes.remove(at: 1)
        #expect(picture(one).shortLine == nil)
    }

    /// Listing them moves nothing: one from before the axis says when it was, and has no bar.
    @Test func aShortAgentMovesNoAxisAndOneBeforeItSaysWhen() {
        let data = timeline([lane("a", [piece(1000, 5000, .worked)]), lane("early", [piece(-90_000, -89_970, .worked)], removed: true)],
                            from: -100_000, to: 8100)
        let made = picture(data, showShort: true)
        #expect(made.axis.start == base + 900 && picture(data).axis == made.axis)
        #expect(made.rows[1].segments.isEmpty && made.rows[1].before == base - 90_000)
        #expect(made.rows[1].secondLine == "24 Dec 10:00")
        #expect(made.rows[0].before == nil && made.rows[0].secondLine == "did not wait")
    }

    @Test func severalShortPiecesAreWhatMostOfThemWas() {
        let one = lane("a", [piece(0, 300, .yourTurn), piece(300, 302, .review), piece(302, 308, .worked), piece(308, 310, .review),
                             piece(310, 316, .worked), piece(316, 1000, .yourTurn)])
        #expect(drawn(picture(timeline([one])).rows[0]) == ["finished 0-300", "worked 300-316", "finished 316-1000"])
        // A time too short to see in which nothing was recorded is not told.
        let gap = lane("b", [piece(0, 400, .worked), piece(404, 1000, .worked)])
        #expect(drawn(picture(timeline([gap])).rows[0]) == ["worked 0-1000"])
    }

    @Test func theLegendNamesOnlyWhatIsInThePicture() {
        let data = timeline([lane("a", [piece(0, 100, .limit), piece(100, 300, .worked), piece(300, 400, .waited)]),
                             lane("b", [piece(0, 100, .yourTurn), piece(100, 200, .unknown)])])
        #expect(picture(data).legend.map(\.word) == ["worked", "waited for you", "finished, idle", "at a limit"])
    }

    // MARK: - Words

    @Test func theSentenceSaysHowLongAndWhoWaitedLongest() async throws {
        let (server, store, _) = try await reachStore(); defer { server.stop(); store.stop() }
        await store.timeline.load()
        let at = LimitClock.text(fixture.waited.longest!.from, now: Date())
        #expect(store.timeline.sentence == "Agents waited for you 48 min")
        #expect(store.timeline.longestLine == "Longest: 48 min (retry-api, \(at))")
        #expect(store.timeline.name(of: "s-gone") == "Not available")
        var none = fixture
        none.waited = TimelineWaited(seconds: 0, addedSeconds: 0)
        server.state.reach.timeline = none
        await store.timeline.load()
        #expect(store.timeline.sentence == "No agent waited for you.")
        #expect(store.timeline.longestLine == nil)
    }

    @Test func pointingAtABarSaysWhenWhatAndWhatHappened() {
        let marks = [TimelineMark(at: base + 310, kind: "question", text: "Allow it?"), TimelineMark(at: base + 320, kind: "subagent", text: "Look"),
                     TimelineMark(at: base + 700, kind: "merged", text: "#41"), TimelineMark(at: base + 780, kind: "tag", text: "v1")]
        let row = picture(timeline([lane("a", [piece(0, 300, .worked, step: "Retry"), piece(300, 780, .waited, reason: .question), piece(780, 1000, .worked)],
                                         marks: marks)])).rows[0]
        let now = base + 1000
        func time(_ seconds: Double) -> String { LimitClock.text(base + seconds, now: now) }
        #expect(row.words(row.segments[1], now: now) == "\(time(300)) to \(time(780)) (8 min): waited for you: a question\n\(time(310)) asked: Allow it?\n\(time(700)) merged: #41")
        #expect(row.words(row.segments[0], now: now) == "\(time(0)) to \(time(300)) (5 min): worked\nStep: Retry")
        // A wait is drawn over its neighbours, so it is the one pointed at.
        #expect(row.segment(at: 300) == row.segments[1])
        #expect(row.segment(at: 100) == row.segments[0])
        #expect(row.segment(at: -5) == nil)
        #expect(row.text(at: 100, now: now) == row.words(row.segments[0], now: now))
    }

    @Test func atMostFourEventsAreSaid() {
        let marks = (0..<6).map { TimelineMark(at: base + Double($0) * 10, kind: "tag", text: "v\($0)") }
        let row = picture(timeline([lane("a", [piece(0, 1000, .worked)], marks: marks)])).rows[0]
        #expect(row.words(row.segments[0], now: base).components(separatedBy: "tag:").count == 5)
    }

    @Test func aTimeNotRecordedInsideABarSaysSo() {
        var data = timeline([lane("a", [piece(0, 200, .worked), piece(600, 1000, .worked)])])
        data.gaps = [TimelineRange(base + 200, base + 600)]
        let row = picture(data).rows[0]
        let now = base + 1000
        #expect(row.text(at: 400, now: now) == "\(LimitClock.text(base + 200, now: now)) to \(LimitClock.text(base + 600, now: now)) (6 min): not recorded")
        #expect(row.text(at: 1200, now: now) == nil)
    }

    @Test func oneQuietLineSaysWhereRecordingBegan() async throws {
        var timeline = fixture
        let (server, store, _) = try await reachStore(); defer { server.stop(); store.stop() }
        let to = timeline.to
        store.timeline.now = { to }
        await store.timeline.load()
        #expect(store.timeline.note == "3 less busy agents are not shown.")
        timeline.moreLanes = nil
        timeline.statesSince = timeline.to - 3600
        server.state.reach.timeline = timeline
        await store.timeline.load()
        let format = DateFormatter()
        format.locale = Locale(identifier: "en_US_POSIX")
        format.dateFormat = "d MMM HH:mm"
        #expect(store.timeline.note == "Nothing recorded before \(format.string(from: timeline.statesSince!)).")
    }

    @Test func coreIsAskedForAPictureThatFits() async throws {
        let (server, store, _) = try await reachStore(); defer { server.stop(); store.stop() }
        await store.timeline.load()
        #expect(server.state.reach.called("timeline.get").last?["fit"] == .bool(true))
    }

    @Test func breaksAndShortAreReadAndAnOlderCoreSendsNeither() throws {
        #expect(fixture.breaks == nil && fixture.lanes[0].short == nil)
        let newer = try CoreJSON.decoder.decode(Timeline.self, from: Data(#"{"from":"2026-12-23T00:00:00Z","to":"2026-12-24T00:00:00Z","gaps":[],"breaks":[{"from":"2026-12-23T01:00:00Z","to":"2026-12-23T20:00:00Z"}],"lanes":[{"session_id":"s","removed":true,"short":true,"pieces":[],"marks":[],"worked_seconds":0,"waited_seconds":0,"your_turn_seconds":0}],"at_once":[],"waited":{"seconds":0,"added_seconds":0}}"#.utf8))
        #expect(newer.breaks?.count == 1 && newer.lanes[0].short == true)
    }

    @Test func aNewerKindAndMarkAreStillNamed() throws {
        let newer = try CoreJSON.decoder.decode(TimelinePiece.self, from: Data(#"{"from":"2026-12-23T00:00:00Z","to":"2026-12-23T01:00:00Z","kind":"paused","reason":"nap"}"#.utf8))
        #expect(newer.kind == .unknown)
        #expect(TimelineMark(at: Date(), kind: "rocket").word == "noted")
        #expect(TimelineWords.duration(40) == "under 1 min" && TimelineWords.duration(3 * 3600 + 600) == "3 h 10 min")
    }

    // MARK: - Pointer and readings

    @Test func thePointerAndTheClickNameWhatIsUnderThem() async throws {
        let (server, store, _) = try await reachStore(); defer { server.stop(); store.stop() }
        await store.timeline.load()
        let row = try #require(store.timeline.picture(width: 800)?.rows.first)
        let wait = try #require(row.segments.first { $0.kind == .waited })
        store.timeline.point(row, x: (wait.x0 + wait.x1) / 2, atX: 200, atY: 100)
        #expect(store.timeline.under?.text == row.words(wait, now: store.timeline.now()))
        #expect(store.timeline.selectedText == nil)
        #expect(store.timeline.under?.x == 200 && store.timeline.under?.y == 100)
        store.timeline.point(row, x: row.x0 - 20, atX: 0, atY: 0)
        #expect(store.timeline.under == nil)
        store.timeline.click(row, x: (wait.x0 + wait.x1) / 2)
        #expect(store.timeline.selected == .init(sessionId: "s-retry", segment: wait))
        #expect(store.timeline.selectedText == "retry-api\n" + row.words(wait, now: store.timeline.now()))
        store.timeline.click(row, x: row.x0 - 20)
        #expect(store.timeline.selected == nil)
    }

    @Test func theClickedPieceFollowsTheNextReading() async throws {
        let (server, store, _) = try await reachStore(); defer { server.stop(); store.stop() }
        await store.timeline.load()
        let row = try #require(store.timeline.picture(width: 800)?.rows.first)
        let last = try #require(row.segments.last)
        store.timeline.click(row, x: (last.x0 + last.x1) / 2)
        var newer = fixture
        newer.lanes[0].pieces[newer.lanes[0].pieces.count - 1].to += 600
        server.state.reach.timeline = newer
        await store.timeline.load()
        #expect(store.timeline.selected?.segment.to == last.to + 600)
        newer.lanes.removeFirst()
        server.state.reach.timeline = newer
        await store.timeline.load()
        #expect(store.timeline.selected == nil)
    }

    @Test func aRestingPointerHoldsAReadingOnlyAShortWhile() async throws {
        let (server, store, _) = try await reachStore(); defer { server.stop(); store.stop() }
        await store.timeline.load()
        store.timeline.rest = .milliseconds(200)
        var newer = fixture; newer.moreLanes = 9
        server.state.reach.timeline = newer
        let row = try #require(store.timeline.picture(width: 800)?.rows.first)
        store.timeline.point(row, x: row.x0, atX: 0, atY: 0)
        await store.timeline.load()
        #expect(store.timeline.data?.moreLanes == 3)
        #expect(await waitUntil { store.timeline.data?.moreLanes == 9 })
    }

    @Test func aLateAnswerForAnotherSpanIsDropped() async throws {
        let (server, store, _) = try await reachStore(); defer { server.stop(); store.stop() }
        var old = fixture; old.moreLanes = 111
        var new = fixture; new.moreLanes = 222
        server.state.reach.timeline = old
        server.lateDelays["timeline.get"] = .milliseconds(600)
        let first = Task { await store.timeline.load() }
        try await Task.sleep(for: .milliseconds(100))
        server.lateDelays["timeline.get"] = nil
        server.state.reach.timeline = new
        // The old answer is made already and arrives after the new one.
        await store.timeline.choose(.hours(6))
        await first.value
        #expect(store.timeline.data?.moreLanes == 222)
    }

    @Test func nothingMovesWhileThePointerIsOnTheLanes() async throws {
        let (server, store, _) = try await reachStore(); defer { server.stop(); store.stop() }
        await store.timeline.load()
        var newer = fixture; newer.moreLanes = 9
        server.state.reach.timeline = newer
        store.timeline.hold(true)
        await store.timeline.load()
        #expect(store.timeline.data?.moreLanes == 3)
        store.timeline.hold(false)
        #expect(store.timeline.data?.moreLanes == 9)
    }

    @Test func aDraggedSpanIsAskedAsItIsAndNeverOver31Days() async throws {
        let (server, store, _) = try await reachStore(); defer { server.stop(); store.stop() }
        store.timeline.width = 1000
        let to = Date(timeIntervalSince1970: 1_798_000_000)
        await store.timeline.choose(.between(to - 40 * 86400, to))
        let asked = try #require(server.state.reach.called("timeline.get").last)
        #expect(asked["from"]?.stringValue == CoreJSON.formatDate(to - 31 * 86400))
        #expect(asked["resolution_seconds"] == .number(Double(31 * 86400 / 1000)))
    }

    @Test func theScreensAreThereOnlyWithTheirCapability() async throws {
        let (server, store, _) = try await reachStore([]); defer { server.stop(); store.stop() }
        #expect(!store.timeline.supported && !store.tunnels.supported && !store.logReader.supported)
        await store.timeline.load()
        #expect(store.timeline.data == nil && server.state.reach.called("timeline.get").isEmpty)
    }

    @Test func aTurnedNameIsSpelledOut() async throws {
        var timeline = fixture
        timeline.lanes[0].name = "retry\u{202E}ipa"
        let given = timeline
        let (server, store, _) = try await reachStore { $0.state.reach.timeline = given }
        defer { server.stop(); store.stop() }
        await store.timeline.load()
        #expect(store.timeline.name(of: "s-retry") == "retry\\u{202e}ipa")
    }
}
