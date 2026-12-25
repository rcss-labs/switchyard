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
    private func piece(_ from: Double, _ to: Double, _ kind: PieceKind, reason: String? = nil, step: String? = nil) -> TimelinePiece {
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
        row.parts.map { "\($0.kind) \(Int($0.x0.rounded()))-\(Int($0.x1.rounded()))" }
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
        let one = lane("a", [piece(0, 200, .worked), piece(200, 201, .waited, reason: "question"), piece(201, 500, .worked),
                             piece(500, 540, .waited, reason: "question"), piece(540, 548, .yourTurn), piece(548, 560, .waited, reason: "terminal"),
                             piece(560, 999, .worked), piece(999, 1000, .waited)])
        let row = picture(timeline([one])).rows[0]
        #expect(drawn(row) == ["worked 0-200", "waited 200-206", "worked 201-500", "waited 500-560", "worked 560-999", "waited 994-1000"])
        let joined = row.segments[3]
        // The whole range, with what was waited in it; what was asked is not the same.
        #expect(joined.waits == 2 && joined.seconds == 52 && joined.reason == nil && joined.from == base + 500 && joined.to == base + 560)
        #expect(row.segments[1].reason == "question")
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
        #expect(picture(timeline([lane("a", [piece(1000, 5000, .worked)])], to: 8100), live: false).axis.ticks.allSatisfy { $0.kind == .time })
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
        #expect(made.axis.folds.count == 1 && fold.x == 500 && made.axis.foldWidth == 28)
        #expect(fold.label == "19 h" && fold.help == "Nothing happened for 19 h")
        #expect(made.axis.x(base + 69_300) == 528 && made.axis.date(528 + 250) == base + 69_750)
        // The bar goes on through the band in its neutral colour: nothing of a state is drawn there.
        let row = made.rows[0]
        #expect(row.x0 == 0 && row.x1 == 1028)
        #expect(drawn(row) == ["worked 0-500", "worked 528-1028"])
        #expect(made.axis.ticks.contains { $0.kind == .fold && $0.label == "19 h" && $0.x == 514 })
        #expect(made.axis.ticks.allSatisfy { $0.kind != .time || $0.x < 500 || $0.x >= 528 })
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
        #expect(shown.rows.map(\.id) == ["a", "alive", "long", "told", "brief"])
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
                             lane("b", [piece(0, 100, .yourTurn), piece(100, 200, .other("paused"))])])
        #expect(picture(data).legend.map(\.word) == ["worked", "waited for you", "finished, idle", "at a limit"])
    }

    // MARK: - Words

    @Test func theSentenceSaysHowLongAndWhoWaitedLongest() async throws {
        let (server, store, _) = try await reachStore(); defer { server.stop(); store.stop() }
        await store.timeline.load()
        let at = store.timeline.picture(width: 800)!.when(fixture.waited.longest!.from)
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
                     TimelineMark(at: base + 700, kind: "rocket", text: "#41"), TimelineMark(at: base + 780, kind: "tag", text: "v1")]
        let row = picture(timeline([lane("a", [piece(0, 300, .worked, step: "Retry"), piece(300, 780, .waited, reason: "question"), piece(780, 1000, .worked)],
                                         marks: marks)])).rows[0]
        #expect(row.words(row.segments[1]) == "11:05 to 11:13 (8 min): waited for you: a question\n11:05 asked: Allow it?\n11:11 rocket: #41")
        #expect(row.words(row.segments[0]) == "11:00 to 11:05 (5 min): worked\nStep: Retry")
        // A wait is drawn over its neighbours, so it is the one pointed at.
        #expect(row.segment(at: 300) == row.segments[1])
        #expect(row.segment(at: 100) == row.segments[0])
        #expect(row.segment(at: -5) == nil)
        #expect(row.text(at: 100) == row.words(row.segments[0]))
    }

    @Test func atMostFourEventsAreSaid() {
        let marks = (0..<6).map { TimelineMark(at: base + Double($0) * 10, kind: "tag", text: "v\($0)") }
        let row = picture(timeline([lane("a", [piece(0, 1000, .worked)], marks: marks)])).rows[0]
        #expect(row.words(row.segments[0]).components(separatedBy: "tag:").count == 5)
    }

    @Test func aTimeNotRecordedInsideABarSaysSo() {
        var data = timeline([lane("a", [piece(0, 200, .worked), piece(600, 1000, .worked)])])
        data.gaps = [TimelineRange(base + 200, base + 600)]
        let row = picture(data).rows[0]
        #expect(row.text(at: 400) == "11:03 to 11:10 (6 min): not recorded")
        #expect(row.text(at: 1200) == nil)
    }

    @Test func whatANewerCoreSaysIsSaidInItsOwnWord() throws {
        let newer = try CoreJSON.decoder.decode(TimelinePiece.self, from: Data(#"{"from":"2026-12-25T11:00:00Z","to":"2026-12-25T11:10:00Z","kind":"paused","reason":"nap"}"#.utf8))
        #expect(newer.kind == .other("paused") && newer.reason == "nap")
        #expect(try CoreJSON.decoder.decode(TimelinePiece.self, from: CoreJSON.encoder.encode(newer)) == newer)
        let row = picture(timeline([lane("a", [newer, piece(600, 1000, .waited, reason: "a_vote")])])).rows[0]
        #expect(row.segments[0].kind == .quiet && row.words(row.segments[0]) == "11:00 to 11:10 (10 min): paused")
        #expect(row.words(row.segments[1]) == "11:10 to 11:16 (6 min): waited for you: a_vote")
        #expect(TimelineMark(at: base, kind: "rocket").word == "rocket")
    }

    // MARK: - Dates, lengths, lines

    @Test func timesSayTheirDayWhenTheAxisHasMoreThanOne() {
        // From 22:00 on the 25th to 04:00 on the 26th.
        let made = picture(timeline([lane("a", [piece(39_600, 61_200, .worked)])], to: 61_200))
        #expect(made.rows[0].words(made.rows[0].segments[0]) == "25 Dec 22:00 to 26 Dec 04:00 (6 h): worked")
        #expect(made.when(base) == "25 Dec 11:00")
        #expect(made.axis.ticks.map(\.label) == ["25 Dec 22:00", "23:00", "26 Dec 00:00", "01:00", "02:00", "03:00", "now"])
    }

    @Test func theLengthOfABreakIsAlwaysWritten() {
        func fold(_ hours: Double) -> String { TimelinePicture.Fold(from: base, to: base + hours * 3600, x: 0, width: 28).label }
        #expect(fold(19.6) == "20 h" && fold(71) == "71 h" && fold(80) == "3 d" && fold(0.5) == "30 min")
        // The usual morning: the night ends just before now. The length moves left of "now".
        let data = timeline([lane("a", [piece(0, 900, .worked), piece(70_000, 70_010, .worked)])], to: 70_010, breaks: [TimelineRange(base + 900, base + 70_000)])
        let axis = picture(data).axis
        let written = axis.ticks.first { $0.kind == .fold }
        #expect(written?.label == "19 h" && written!.middle < axis.folds[0].x + 14 && axis.ticks.last?.kind == .now)
        #expect(written!.middle + 14 + 12 <= axis.ticks.last!.middle - 10.5)
        #expect(axis.folds[0].help == "Nothing happened for 19 h")
        // No room for both: the length stays.
        let narrow = picture(data, width: 40).axis
        #expect(narrow.ticks.contains { $0.kind == .fold } && !narrow.ticks.contains { $0.kind == .now })
    }

    @Test func eachStretchBetweenBreaksBeginsWithADate() {
        let day = 86400.0
        let data = timeline([lane("a", [piece(0, 3600, .worked), piece(2 * day, 2 * day + 3600, .worked)])], to: 2 * day + 3600,
                            breaks: [TimelineRange(base + 3600, base + 2 * day)])
        let axis = picture(data).axis
        let labels = axis.ticks.filter { $0.kind == .time }
        #expect(labels.contains { $0.label == "25 Dec 11:00" })
        #expect(labels.contains { $0.label == "27 Dec 11:00" && $0.middle > axis.folds[0].x })
        // Two days on the clock and two hours that are not folded: the steps are those of hours.
        #expect(labels.contains { $0.label.hasSuffix(":30") || $0.label.hasSuffix(":15") })
    }

    @Test func waitsDoNotChainIntoOneLongWait() {
        let chain = lane("a", [piece(0, 100, .worked), piece(100, 101, .waited), piece(101, 109, .worked), piece(109, 110, .waited),
                               piece(110, 118, .worked), piece(118, 119, .waited), piece(119, 1000, .worked)])
        // Each would take in more other time than was waited, and than the least width needs.
        #expect(picture(timeline([chain])).rows[0].segments.filter { $0.kind == .waited }.map(\.waits) == [1, 1, 1])
    }

    @Test func aJoinedWaitSaysHowManyAndHowLongInAll() {
        let one = lane("a", [piece(0, 300, .worked), piece(300, 600, .waited), piece(600, 605, .worked), piece(605, 905, .waited), piece(905, 1000, .worked)])
        let row = picture(timeline([one])).rows[0]
        #expect(row.words(row.segments[1]) == "11:05 to 11:15: 2 waits, 10 min in all")
    }

    /// What a Core with `fit` keeps apart stays apart.
    @Test func waitsOfAFittedAnswerAreNotJoinedAgain() {
        var data = timeline([lane("a", [piece(0, 300, .worked), piece(300, 600, .waited), piece(600, 605, .worked), piece(605, 905, .waited)])])
        data.fit = true
        #expect(picture(data).rows[0].segments.filter { $0.kind == .waited }.count == 2)
        // Nor any other piece: they are ready to draw.
        data.lanes[0].pieces = [piece(0, 500, .worked), piece(500, 503, .yourTurn), piece(503, 1000, .worked)]
        #expect(picture(data).rows[0].segments.map(\.kind) == [.worked, .finished, .worked])
    }

    @Test func aWaitThatCoreJoinedSaysWhatCoreCounted() throws {
        let joined = try CoreJSON.decoder.decode(TimelinePiece.self, from: Data(#"{"from":"2026-12-25T11:00:00Z","to":"2026-12-25T11:16:40Z","kind":"waited","reason":"question","waits":3,"waited_seconds":900}"#.utf8))
        var data = timeline([lane("a", [joined])])
        data.fit = true
        let row = picture(data).rows[0]
        #expect(row.words(row.segments[0]) == "11:00 to 11:16: 3 waits, 15 min in all")
    }

    /// Neither a failure nor a time that was not recorded is taken into a wait, and a wait no wider than
    /// every wait is drawn takes what lies between.
    @Test func whatAJoinedWaitMayTakeIn() {
        func waits(_ pieces: [TimelinePiece]) -> [Int] { picture(timeline([lane("a", pieces)])).rows[0].segments.filter { $0.kind == .waited }.map(\.waits) }
        let around = [piece(0, 100, .worked), piece(100, 130, .waited)]
        #expect(waits(around + [piece(130, 135, .failed), piece(135, 165, .waited), piece(165, 1000, .worked)]) == [1, 1])
        #expect(waits(around + [piece(138, 168, .waited), piece(168, 1000, .worked)]) == [1, 1])
        #expect(waits([piece(0, 100, .worked), piece(100, 101, .waited), piece(101, 105, .worked), piece(105, 106, .waited), piece(106, 1000, .worked)]) == [2])
    }

    @Test func aPieceAcrossABreakIsOneAndSaysItsOwnWords() {
        let data = timeline([lane("a", [piece(0, 300, .worked), piece(300, 70_000, .yourTurn), piece(70_000, 70_200, .worked)])],
                            to: 70_200, breaks: [TimelineRange(base + 600, base + 69_700)])
        let made = picture(data, width: 928)
        let row = made.rows[0]
        #expect(row.segments.map(\.kind) == [.worked, .finished, .worked])
        #expect(row.words(row.segments[1]).hasPrefix("25 Dec 11:05 to 26 Dec 06:26 (19 h 21 min): finished, idle"))
        // Drawn in two, with the band between, which says the break all over.
        #expect(row.parts.filter { $0.kind == .finished }.count == 2)
        #expect(row.text(at: made.axis.folds[0].x + 1) == made.axis.folds[0].help)
        #expect(row.text(at: made.axis.folds[0].x + 27) == made.axis.folds[0].help)
    }

    /// The band does not hide the bar of a short agent that is listed.
    @Test func theBarOfAShortAgentInsideABreakIsDrawn() {
        let data = timeline([lane("a", [piece(0, 900, .worked), piece(69_300, 70_200, .worked)]), lane("b", [piece(30_000, 30_030, .worked)], removed: true)],
                            to: 70_200, breaks: [TimelineRange(base + 900, base + 69_300)])
        let made = picture(data, width: 1028, showShort: true)
        #expect(!made.rows[1].parts.isEmpty)
    }

    @Test func theStepsOfTheAxisAreLocalTimeOverAClockChange() throws {
        let berlin = try #require(TimeZone(identifier: "Europe/Berlin"))
        func date(_ text: String) -> Date { CoreJSON.parseDate(text)! }
        func made(_ from: String, _ to: String) -> TimelinePicture.Axis {
            let piece = TimelinePiece(from: date(from), to: date(to), kind: .worked)
            let data = Timeline(from: date(from), to: date(to), gaps: [], lanes: [lane("a", [piece])], atOnce: [], waited: TimelineWaited(seconds: 0, addedSeconds: 0))
            return TimelinePicture(data, width: 1000, showShort: false, live: true, timeZone: berlin).axis
        }
        // The clock goes back on 25 October 2026 at 03:00.
        let days = made("2026-10-23T22:00:00Z", "2026-10-28T23:00:00Z")
        #expect(days.ticks.map(\.label) == ["24 Oct", "25 Oct", "26 Oct", "27 Oct", "28 Oct", "now"])
        #expect(days.ticks[2].x == days.x(date("2026-10-25T23:00:00Z")))
        let hours = made("2026-10-24T22:00:00Z", "2026-10-25T23:00:00Z")
        #expect(hours.ticks.first { $0.label == "12:00" }?.x == hours.x(date("2026-10-25T11:00:00Z")))
    }

    @Test func aShortAgentSaysItsWaitElseWhenItWas() {
        var brief = lane("brief", [piece(10, 40, .waited)], removed: true)
        brief.short = true
        let data = timeline([lane("a", [piece(0, 1000, .worked)]), brief, lane("quiet", [piece(20, 40, .worked)], removed: true)])
        let rows = picture(data, showShort: true).rows
        #expect(rows.map(\.secondLine) == ["did not wait", "waited for you under 1 min", "25 Dec 11:00"])
        #expect(TimelineWords.duration(0) == "0 min" && TimelineWords.duration(1) == "under 1 min")
    }

    @Test func oneQuietLineSaysWhereRecordingBegan() async throws {
        var timeline = fixture
        let (server, store, _) = try await reachStore(); defer { server.stop(); store.stop() }
        let to = timeline.to
        store.timeline.now = { to }
        await store.timeline.load()
        #expect(store.timeline.note == "1 piece was left out: the clock of this computer was set back. 3 less busy agents are not shown.")
        timeline.moreLanes = nil
        timeline.notes = nil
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

    // MARK: - Pointer and readings

    @Test func thePointerAndTheClickNameWhatIsUnderThem() async throws {
        let (server, store, _) = try await reachStore(); defer { server.stop(); store.stop() }
        await store.timeline.load()
        let row = try #require(store.timeline.picture(width: 800)?.rows.first)
        let wait = try #require(row.segments.first { $0.kind == .waited })
        store.timeline.point(row, x: (wait.x0 + wait.x1) / 2, atX: 200, atY: 100)
        #expect(store.timeline.under?.text == row.words(wait))
        #expect(store.timeline.selectedText == nil)
        #expect(store.timeline.under?.x == 200 && store.timeline.under?.y == 100)
        store.timeline.point(row, x: row.x0 - 20, atX: 0, atY: 0)
        #expect(store.timeline.under == nil)
        store.timeline.click(row, x: (wait.x0 + wait.x1) / 2)
        #expect(store.timeline.selected == .init(sessionId: "s-retry", segment: wait))
        #expect(store.timeline.selectedText == "retry-api\n" + row.words(wait))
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

    /// A wait of the last seconds is painted left of its time, so that it is seen: its outline lies there too.
    @Test func theOutlineOfAWaitThatEndsNowLiesOnItsPaint() throws {
        let data = timeline([lane("a", [piece(0, 970, .worked), piece(970, 1000, .waited)])])
        let clicked = try #require(picture(data, width: 500).rows[0].segments.last)
        let made = picture(data)
        let row = made.rows[0]
        let painted = try #require(row.segments.last)
        #expect(painted.x1 <= 1000)
        #expect(row.outline(of: clicked, on: made.axis) == painted.x0...painted.x1)
        // Grown since it was clicked: the part that covers most of it.
        var shorter = clicked
        shorter.to = clicked.to - 10
        #expect(row.outline(of: shorter, on: made.axis) == painted.x0...painted.x1)
        // Not in the bar any more: where its times are.
        var gone = clicked
        (gone.from, gone.to) = (base - 200, base - 100)
        gone.kind = .failed
        #expect(row.outline(of: gone, on: made.axis) == nil)
    }

    @Test func aStretchWithoutRoomForDateAndTimeStillSaysItsDate() {
        // Five hours of work over two days, with four breaks between them.
        let gap = 36_000.0
        let pieces = (0..<5).map { piece(Double($0) * gap, Double($0) * gap + 3600, .worked) }
        let breaks = (0..<4).map { TimelineRange(base + Double($0) * gap + 3600, base + Double($0 + 1) * gap) }
        let axis = picture(timeline([lane("a", pieces)], to: 4 * gap + 3600, breaks: breaks), width: 400).axis
        #expect(axis.ticks.contains { $0.kind == .time && $0.label.contains("Dec") })
    }

    @Test func aRowSaysItsSumsAsKDEDoes() {
        let rows = picture(timeline([lane("a", [piece(0, 600, .worked), piece(600, 900, .yourTurn)]),
                                     lane("b", [piece(0, 300, .waited)], removed: true)])).rows
        #expect(rows[0].spoken("api") == "api: did not wait, worked 10 min, finished and idle 5 min")
        #expect(rows[1].spoken("web") == "web, removed: waited for you 5 min, worked 0 min, finished and idle 0 min")
    }

    @Test func coresNotesFollowWhereRecordingBegan() async throws {
        var given = fixture
        given.moreLanes = nil
        given.statesSince = given.to - 3600
        given.notes = ["Before 25 December 2026, 13:04 nothing was recorded of who asked.", "A turned\u{202E} one."]
        let (server, store, _) = try await reachStore(); defer { server.stop(); store.stop() }
        server.state.reach.timeline = given
        let to = given.to
        store.timeline.now = { to }
        await store.timeline.load()
        let note = try #require(store.timeline.note)
        #expect(note.hasPrefix("Nothing recorded before "))
        #expect(note.hasSuffix(". Before 25 December 2026, 13:04 nothing was recorded of who asked. A turned\\u{202e} one."))
    }

    @Test func anEndedPieceInsideABarHasNoWords() {
        let row = picture(timeline([lane("a", [piece(0, 300, .worked), piece(300, 700, .ended), piece(700, 1000, .worked)])])).rows[0]
        #expect(row.segments.map(\.kind) == [.worked, .worked] && row.text(at: 500) == nil)
        #expect(row.x0 == 0 && row.x1 == 1000)
    }

    @Test func anAgentWhoseWholeTimeLiesBeforeTheAxisSaysWhen() {
        let data = timeline([lane("a", [piece(1000, 5000, .worked)]), lane("old", [piece(-90_000, -89_000, .worked)])], from: 0, to: 8100)
        let row = picture(data).rows.first { $0.id == "old" }!
        #expect(row.segments.isEmpty && row.parts.isEmpty && row.secondLine == "24 Dec 10:00")
    }

    /// Core says which are short. The app's own rule is only for an older one, and never for a lane that was
    /// cut where the span begins.
    @Test func onlyWithoutFitDoesTheAppSayItselfWhoIsShort() {
        func folded(_ data: Timeline) -> String? { picture(data).shortLine }
        var data = timeline([lane("a", [piece(0, 1000, .worked)]), lane("gone", [piece(10, 40, .worked)], removed: true)])
        #expect(folded(data) == "1 agent ran for under a minute.")
        data.fit = true
        #expect(folded(data) == nil)
        data.lanes[1].short = true
        #expect(folded(data) == "1 agent ran for under a minute.")
        let cut = timeline([lane("a", [piece(0, 1000, .worked)]), lane("gone", [piece(0, 30, .worked)], removed: true)], from: 0)
        #expect(folded(cut) == nil)
    }

    // MARK: - Keyboard, drag and width

    @Test func theArrowKeysChooseARowAndItsPieces() async throws {
        let (server, store, _) = try await reachStore(); defer { server.stop(); store.stop() }
        var two = fixture
        two.lanes[1].removed = false
        two.lanes[1].pieces = [two.lanes[1].pieces[0]]
        server.state.reach.timeline = two
        await store.timeline.load()
        let rows = try #require(store.timeline.picture(width: 800)).rows
        store.timeline.move(1)
        #expect(store.timeline.current == rows[0].id)
        store.timeline.step(1)
        #expect(store.timeline.selected == .init(sessionId: rows[0].id, segment: rows[0].segments[0]))
        store.timeline.step(1)
        #expect(store.timeline.selected?.segment == rows[0].segments[1])
        store.timeline.step(-1); store.timeline.step(-1)
        #expect(store.timeline.selected?.segment == rows[0].segments[0])
        store.timeline.move(1)
        #expect(store.timeline.current == rows[1].id && store.timeline.selected == nil)
        store.timeline.move(1)
        #expect(store.timeline.current == rows[1].id)
        store.timeline.step(-1)
        #expect(store.timeline.selected?.segment == rows[1].segments.last)
    }

    @Test func noReadingMovesTheAxisDuringADragHoweverLongItLasts() async throws {
        let (server, store, _) = try await reachStore(); defer { server.stop(); store.stop() }
        await store.timeline.load()
        store.timeline.rest = .milliseconds(100)
        store.timeline.dragging(true)
        var newer = fixture; newer.moreLanes = 9
        server.state.reach.timeline = newer
        await store.timeline.load()
        store.timeline.pointerLeft()
        try await Task.sleep(for: .milliseconds(300))
        #expect(store.timeline.data?.moreLanes == 3)
        store.timeline.dragging(false)
        #expect(store.timeline.data?.moreLanes == 9)
    }

    @Test func aDragUnderAMinuteDoesNotZoom() async throws {
        let (server, store, _) = try await reachStore(); defer { server.stop(); store.stop() }
        await store.timeline.load()
        let to = Date(timeIntervalSince1970: 1_798_000_000)
        await store.timeline.zoom(to - 59, to)
        #expect(store.timeline.span == .hours(24))
        await store.timeline.zoom(to - 60, to)
        #expect(store.timeline.span == .between(to - 60, to))
    }

    @Test func aWidthThatChangedMuchIsReadAgain() async throws {
        let (server, store, _) = try await reachStore(); defer { server.stop(); store.stop() }
        store.timeline.setWidth(1000)
        await store.timeline.load()
        store.timeline.setWidth(1080)
        try await Task.sleep(for: .milliseconds(500))
        #expect(server.state.reach.called("timeline.get").count == 1)
        store.timeline.setWidth(700)
        store.timeline.setWidth(500)
        #expect(await waitUntil { server.state.reach.called("timeline.get").count == 2 })
        try await Task.sleep(for: .milliseconds(400))
        let calls = server.state.reach.called("timeline.get")
        #expect(calls.count == 2 && calls.last?["resolution_seconds"] == .number(172))
    }

    @Test func theHoverCardGoesWhenWhatItSaidIsReadAnew() async throws {
        let (server, store, _) = try await reachStore(); defer { server.stop(); store.stop() }
        await store.timeline.load()
        store.timeline.rest = .milliseconds(100)
        let row = try #require(store.timeline.picture(width: 800)?.rows.first)
        store.timeline.point(row, x: row.x0, atX: 0, atY: 0)
        #expect(store.timeline.under != nil)
        var newer = fixture; newer.moreLanes = 9
        server.state.reach.timeline = newer
        await store.timeline.load()
        #expect(await waitUntil { store.timeline.data?.moreLanes == 9 })
        #expect(store.timeline.under == nil)
    }


    @Test func aFailedReadingMovesNothingWhileThePointerHolds() async throws {
        let (server, store, _) = try await reachStore(); defer { server.stop(); store.stop() }
        await store.timeline.load()
        store.timeline.hold(true)
        server.state.reach.offered = []
        await store.timeline.load()
        #expect(store.timeline.error == nil)
        store.timeline.hold(false)
        #expect(store.timeline.error != nil)
        // Nor does a good one take the line away under the pointer.
        store.timeline.hold(true)
        server.state.reach.offered = ["timeline"]
        await store.timeline.load()
        #expect(store.timeline.error != nil)
        store.timeline.hold(false)
        #expect(store.timeline.error == nil)
    }

}
