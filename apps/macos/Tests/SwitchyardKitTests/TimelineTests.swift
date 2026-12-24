import Foundation
import Testing
import FakeCoreKit
@testable import SwitchyardKit

@MainActor @Suite struct TimelineTests {
    private var fixture: Timeline { FakeReach.fixture("timeline.json") }

    private func lane(_ id: String, project: String?, from: TimeInterval, waited: Int = 0) -> TimelineLane {
        let start = Date(timeIntervalSince1970: from)
        return TimelineLane(sessionId: id, project: project, pieces: [TimelinePiece(from: start, to: start + 60, kind: .worked)], marks: [],
                            workedSeconds: 60, waitedSeconds: waited, yourTurnSeconds: 0)
    }

    @Test func lanesGoByProjectThenFirstActivityAndEmptyOnesAreLeftOut() async throws {
        var timeline = fixture
        var empty = lane("empty", project: "/a", from: 0)
        empty.pieces = []
        timeline.lanes = [lane("z", project: nil, from: 0), lane("b2", project: "/b", from: 100, waited: 5), empty,
                          lane("b1", project: "/b", from: 50), lane("a", project: "/a", from: 500)]
        let given = timeline
        let (server, store, _) = try await reachStore { $0.state.reach.timeline = given }
        defer { server.stop(); store.stop() }
        await store.timeline.load()
        #expect(store.timeline.lanes.map(\.sessionId) == ["a", "b1", "b2", "z"])
        store.timeline.onlyWaited = true
        #expect(store.timeline.lanes.map(\.sessionId) == ["b2"])
    }

    @Test func theSentenceSaysHowLongAndWhoWaitedLongest() async throws {
        let (server, store, _) = try await reachStore(); defer { server.stop(); store.stop() }
        await store.timeline.load()
        let at = LimitClock.text(fixture.waited.longest!.from, now: Date())
        #expect(store.timeline.sentence == "Agents waited for you 48 min in this span; the longest was 48 min (retry-api, \(at)).")
        #expect(store.timeline.sentenceHelp == "Added up over all agents: 48 min.")
        var two = fixture
        // Two agents waited at once for part of it: the headline counts that time once.
        two.waited.addedSeconds = 5760
        server.state.reach.timeline = two
        await store.timeline.load()
        #expect(store.timeline.sentence == "Agents waited for you 48 min in this span; the longest was 48 min (retry-api, \(at)).")
        #expect(store.timeline.sentenceHelp == "Added up over all agents: 1 h 36 min.")
        #expect(store.timeline.name(of: "s-gone") == "Not available")
        var none = fixture
        none.waited = TimelineWaited(seconds: 0, addedSeconds: 0)
        server.state.reach.timeline = none
        await store.timeline.load()
        #expect(store.timeline.sentence == "No agent waited for you in this span.")
    }

    @Test func whereNothingWasRecordedAndWhatIsNewerAreKeptApart() throws {
        var timeline = fixture
        #expect(timeline.notRecorded == timeline.gaps)
        timeline.statesSince = timeline.from + 3600
        #expect(timeline.notRecorded.first == TimelineRange(timeline.from, timeline.from + 3600))
        let newer = try CoreJSON.decoder.decode(TimelinePiece.self, from: Data(#"{"from":"2026-12-23T00:00:00Z","to":"2026-12-23T01:00:00Z","kind":"paused","reason":"nap"}"#.utf8))
        #expect(newer.kind == .unknown && newer.kind.word == "another state")
        #expect(TimelineMark(at: Date(), kind: "rocket").word == "noted")
        #expect(TimelineWords.duration(40) == "under 1 min" && TimelineWords.duration(3 * 3600 + 600) == "3 h 10 min")
    }

    @Test func anAgentThatFinishedIsNotOneThatAsked() throws {
        let lane = fixture.lanes[0]
        let turn = try #require(lane.pieces.last)
        #expect(turn.kind == .yourTurn && turn.kind.word == "your turn" && turn.reasonWords == nil)
        #expect(lane.yourTurnSeconds == 2400 && lane.waitedSeconds == 2880)
    }

    @Test func joinedMarksSayHowManyAndFromWhenToWhen() {
        let now = Date()
        var mark = fixture.lanes[0].marks[0]
        #expect(mark.words(now: now) == "subagent: Find the callers (3 marks, \(LimitClock.text(mark.at, now: now)) to \(LimitClock.text(mark.end!, now: now)))")
        mark.end = nil
        #expect(mark.words(now: now) == "subagent: Find the callers (3 marks, from \(LimitClock.text(mark.at, now: now)))")
        mark.count = nil
        #expect(mark.words(now: now) == "subagent: Find the callers")
    }

    @Test func thePieceAndTheMarksUnderThePointerAreFound() {
        let lane = fixture.lanes[0]
        let at = lane.pieces[1].from + 10
        let hit = TimelineModel.hit(lane, at: at, slack: 30)
        #expect(hit.piece == lane.pieces[1])
        #expect(hit.marks.map(\.kind) == ["question"])
        #expect(TimelineModel.hit(lane, at: lane.pieces[0].from - 3600, slack: 30).piece == nil)
    }

    /// Only what shows the hovered piece is drawn again: the pointer is kept apart from the reading.
    @Test func thePointerNamesWhatIsUnderIt() async throws {
        let (server, store, _) = try await reachStore(); defer { server.stop(); store.stop() }
        await store.timeline.load()
        let lane = fixture.lanes[0]
        store.timeline.point(lane, at: lane.pieces[1].from + 10, slack: 30)
        #expect(store.timeline.under == .init(sessionId: "s-retry", piece: lane.pieces[1], marks: [lane.marks[1]]))
        store.timeline.point(lane, at: lane.pieces[0].from - 3600, slack: 30)
        #expect(store.timeline.under == nil)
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

    @Test func theClickedPieceFollowsTheNextReading() async throws {
        let (server, store, _) = try await reachStore(); defer { server.stop(); store.stop() }
        await store.timeline.load()
        let turn = fixture.lanes[0].pieces.last!
        store.timeline.selected = .init(sessionId: "s-retry", piece: turn)
        var newer = fixture
        newer.lanes[0].pieces[newer.lanes[0].pieces.count - 1].to = turn.to + 600
        server.state.reach.timeline = newer
        await store.timeline.load()
        #expect(store.timeline.selected?.piece == newer.lanes[0].pieces.last)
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
        store.timeline.point(fixture.lanes[0], at: fixture.lanes[0].pieces[0].from, slack: 30)
        await store.timeline.load()
        #expect(store.timeline.data?.moreLanes == 3)
        #expect(await waitUntil { store.timeline.data?.moreLanes == 9 })
    }

    @Test func aWaitIsSeenInTheStripHoweverManyWorked() {
        let one = TimelineAtOnce(at: Date(), working: 44, waiting: 1).heights(top: 45, in: 40)
        #expect(one.waiting == 3 && one.working == 37)
        let none = TimelineAtOnce(at: Date(), working: 45, waiting: 0).heights(top: 45, in: 40)
        #expect(none.waiting == 0 && none.working == 40)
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
