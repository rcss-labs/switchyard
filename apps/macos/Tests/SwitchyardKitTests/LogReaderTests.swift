import Foundation
import Testing
import FakeCoreKit
@testable import SwitchyardKit

@MainActor @Suite struct LogReaderTests {
    private let million10 = 10_000_000

    private func opened(_ lines: Int = 10_000_000, generations: Bool = true) async throws -> (FakeCoreServer, AppStore, RecordingTerminal, LogTab) {
        let (server, store, terminal) = try await reachStore()
        server.state.reach.logLines = lines
        server.state.reach.generations = generations
        store.logReader.setShown(true)
        #expect(await store.logReader.open("/var/log/app.log") == nil)
        let tab = try #require(store.logReader.current)
        store.logReader.setRows(30, of: tab)
        #expect(await waitUntil { tab.lines[1] != nil })
        return (server, store, terminal, tab)
    }

    @Test func tenMillionLinesKeepOnlyTheScreens() async throws {
        let (server, store, _, tab) = try await opened(); defer { server.stop(); store.stop() }
        for top in [500, 5_000_000, million10, 17] {
            store.logReader.scroll(to: top, of: tab)
            let shown = min(top, million10 - 29)
            #expect(await waitUntil { tab.top == shown && tab.lines[shown] != nil && tab.lines[shown + 29] != nil })
            #expect(await waitUntil { tab.lines.count <= 90 })
            #expect(tab.lines[shown]?.n == shown)
        }
    }

    @Test func aLateAnswerDoesNotLandAfterAFilter() async throws {
        let (server, store, _, tab) = try await opened(); defer { server.stop(); store.stop() }
        server.delays["logs.lines"] = .milliseconds(300)
        store.logReader.scroll(to: 5000, of: tab)
        try await Task.sleep(for: .milliseconds(50))
        server.delays["logs.lines"] = nil
        var query = LogQuery(); query.levels = [.error]
        await store.logReader.apply(query, to: tab)
        #expect(await waitUntil { tab.lines[1] != nil })
        // Match 1 is line 100; nothing of the unfiltered lines is left.
        #expect(tab.lines.allSatisfy { $0.value.n == $0.key * 100 })
        #expect(tab.total == 100_000)
    }

    @Test func nothingIsReadWhileTheReaderIsNotShown() async throws {
        let (server, store, _, tab) = try await opened(); defer { server.stop(); store.stop() }
        store.logReader.setShown(false)
        let before = server.receivedMethods.filter { $0 == "logs.lines" }.count
        store.logReader.scroll(to: 9000, of: tab)
        await store.logReader.poll()
        try await Task.sleep(for: .milliseconds(200))
        #expect(server.receivedMethods.filter { $0 == "logs.lines" }.count == before)
        store.logReader.setShown(true)
        #expect(await waitUntil { tab.lines[9000] != nil })
    }

    @Test func eventsCarryWhatChangedAndNothingIsOpenedAgain() async throws {
        let (server, store, _, tab) = try await opened(1000); defer { server.stop(); store.stop() }
        store.logReader.setFollow(true, of: tab)
        #expect(tab.top == 971)
        server.broadcast(.logChanged(file: server.state.reach.changeLog(tab.file.id) { $0.lines = 2000; $0.growing = true }))
        #expect(await waitUntil { tab.top == 1971 && tab.lines[2000] != nil })
        // The owner scrolls up: following ends, and new lines do not move the screen.
        store.logReader.scroll(to: 100, of: tab)
        #expect(!tab.follow)
        server.broadcast(.logChanged(file: server.state.reach.changeLog(tab.file.id) { $0.lines = 3000 }))
        #expect(await waitUntil { tab.total == 3000 })
        #expect(tab.top == 100)
        #expect(server.receivedMethods.filter { $0 == "logs.open" }.count == 1)
    }

    @Test func aFiltersProgressComesWithItsEvent() async throws {
        let (server, store, _, tab) = try await opened(1000); defer { server.stop(); store.stop() }
        var query = LogQuery(); query.text = "line"
        await store.logReader.apply(query, to: tab)
        let id = try #require(tab.filter?.filterId)
        let further = LogFilter(filterId: id, state: .searching, matches: 12, searchedBytes: 500)
        server.state.reach.putFilter(further)
        server.broadcast(.logFilterChanged(id: tab.file.id, filter: further))
        #expect(await waitUntil { tab.filter?.matches == 12 })
        #expect(tab.matchWords?.hasPrefix("12 matches, searching") == true)
        // One that was replaced is not heard.
        server.broadcast(.logFilterChanged(id: tab.file.id, filter: LogFilter(filterId: "old", state: .ready, matches: 99)))
        try await Task.sleep(for: .milliseconds(100))
        #expect(tab.filter?.filterId == id)
        #expect(server.receivedMethods.filter { $0 == "logs.filter" }.count == 1)
    }

    @Test func aBadPatternSaysWhyAndKeepsWhatIsShown() async throws {
        let (server, store, _, tab) = try await opened(1000); defer { server.stop(); store.stop() }
        var query = LogQuery(); query.text = "("; query.pattern = true
        await store.logReader.apply(query, to: tab)
        #expect(tab.problem == "regex parse error: unclosed group")
        #expect(tab.filter == nil && tab.lines[1] != nil)
    }

    @Test func aForgottenLogIsOpenedAgainAtTheSamePlace() async throws {
        let (server, store, _, tab) = try await opened(1000); defer { server.stop(); store.stop() }
        store.logReader.scroll(to: 400, of: tab)
        #expect(await waitUntil { tab.lines[400] != nil })
        let old = tab.file.id
        server.state.reach.forgetLogs()
        await store.logReader.refresh()
        #expect(tab.file.id != old)
        #expect(await waitUntil { tab.top == 400 && tab.lines[400]?.n == 400 })
    }

    @Test func aForgottenLogIsNotReadAgainUntilTheReaderIsShown() async throws {
        let (server, store, _, tab) = try await opened(1000); defer { server.stop(); store.stop() }
        store.logReader.setShown(false)
        server.state.reach.forgetLogs()
        await store.logReader.refresh()
        #expect(server.state.reach.called("logs.open").count == 1)
        store.logReader.setShown(true)
        #expect(await waitUntil { server.state.reach.called("logs.open").count == 2 })
        #expect(await waitUntil { tab.lines[1] != nil })
    }

    @Test func givingPastesThePathWithoutReturnAndSaysHowMuch() async throws {
        let (server, store, terminal, tab) = try await opened(1000); defer { server.stop(); store.stop() }
        let agent = try #require(store.sessions.first { $0.question == nil })
        #expect(store.logReader.giveTitle(tab) == nil)
        store.logReader.select(5, extending: false, in: tab)
        store.logReader.select(3, extending: true, in: tab)
        #expect(store.logReader.giveTitle(tab) == "Give 3 lines to")
        await store.logReader.give(tab, to: agent.id)
        #expect(terminal.typed == [.paste("'/Users/me/.switchyard/attachments/log.txt'")])
        let asked = try #require(server.state.reach.called("logs.give").last)
        #expect(asked["from_line"] == .number(3) && asked["to_line"] == .number(5))
        #expect(await store.logReader.copyText(tab) == (3...5).map { FakeReach.line($0).text }.joined(separator: "\n"))

        // With a half-typed line nothing is even written.
        terminal.typed = []
        terminal.lineClear = false
        await store.logReader.give(tab, to: agent.id)
        #expect(terminal.typed.isEmpty && server.state.reach.called("logs.give").count == 1)
        #expect(store.toast?.message.hasSuffix("There is a line in its terminal. Nothing was sent.") == true)
        terminal.lineClear = true

        var query = LogQuery(); query.text = "line"
        await store.logReader.apply(query, to: tab)
        tab.filter?.matchedBytes = 40 * 1024 * 1024
        #expect(store.logReader.giveTitle(tab)?.hasPrefix("Give the first 25 MB of") == true)
    }

    @Test func timesAreTheClockOfTheLog() async throws {
        let line = try CoreJSON.decoder.decode(LogLine.self, from: Data(#"{"n":1,"at":"2026-12-23T00:00:12Z","text":"x","level":"trace"}"#.utf8))
        #expect(LogClock.line(try #require(line.at), withDay: false) == "00:00:12.000")
        #expect(line.level == .other)
        #expect(LogClock.parse("14:02", near: line.at!) == CoreJSON.parseDate("2026-12-23T14:02:00Z"))
        #expect(LogClock.parse("2026-12-24 01:00:05", near: line.at!) == CoreJSON.parseDate("2026-12-24T01:00:05Z"))
        #expect(LogClock.parse("noon", near: line.at!) == nil)

        let (server, store, _, tab) = try await opened(10_000); defer { server.stop(); store.stop() }
        await store.logReader.jump(to: LogClock.full(FakeReach.logStart + 5000), in: tab)
        #expect(tab.top == 5000 && tab.clicked == 5000)
    }

    @Test func theContractsAnswersAreRead() throws {
        struct Got: Decodable { var file: LogFile; var filter: LogFilter? }
        let got: Got = FakeReach.fixture("log_get.json")
        #expect(got.file.state == .reading && got.filter?.matchedBytes == 310_000)
        #expect(got.file.progressWords == "read \(CopyFigures.size(3_100_000_000)) of \(CopyFigures.size(9_400_000_000))")
        let events: [Event] = FakeReach.fixture("log_events.json")
        guard case .logChanged(let file) = events[0], case .logFilterChanged(let id, let filter) = events[1] else { Issue.record("wrong events"); return }
        #expect(file.growing == true && id == "l1" && filter.state == .ready)
        let lines: LogLines = FakeReach.fixture("log_lines.json")
        #expect(lines.lines[1].more == true && lines.lines[3].cutWords?.hasPrefix("cut, ") == true)
    }

    @Test(arguments: [false, true]) func aReplacedFileForgetsItsLinesAndBringsThePlaceBackIntoIt(filtered: Bool) async throws {
        // A Core that does not count its readings: what shrank was replaced.
        let (server, store, _, tab) = try await opened(10_000, generations: false); defer { server.stop(); store.stop() }
        if filtered {
            var query = LogQuery(); query.levels = [.error]
            await store.logReader.apply(query, to: tab)
        }
        store.logReader.scroll(to: 80, of: tab)
        store.logReader.select(80, extending: false, in: tab)
        #expect(await waitUntil { tab.lines[80] != nil })
        let shorter = server.state.reach.changeLog(tab.file.id) { $0.lines = 40; $0.notes = ["the file was replaced; read anew"] }
        // Core searches the new file again and says how many it has now.
        var again = tab.filter
        again?.matches = 1
        if let again { server.state.reach.putFilter(again) }
        server.broadcast(.logChanged(file: shorter))
        if let again { server.broadcast(.logFilterChanged(id: tab.file.id, filter: again)) }
        #expect(await waitUntil { tab.total == (filtered ? 1 : 40) && tab.top == (filtered ? 1 : 11) })
        #expect(tab.selection == nil && tab.clicked == nil)
        #expect(await waitUntil { tab.lines.count == (filtered ? 1 : 40) })
    }

    @Test func aGrowingWindowAtTheEndLeavesNoRowsEmpty() async throws {
        let (server, store, _, tab) = try await opened(1000); defer { server.stop(); store.stop() }
        store.logReader.scroll(to: 1000, of: tab)
        #expect(tab.top == 971)
        store.logReader.setRows(50, of: tab)
        #expect(tab.top == 951)
        #expect(await waitUntil { tab.lines[951] != nil && tab.lines[1000] != nil })
    }


    @Test func whatIsTypedWhileAnAnswerIsOnItsWayStays() {
        let old = LogQuery()
        var sent = old; sent.text = "time"; sent.levels = [.error]
        var field = sent; field.text = "timeout"
        let kept = field.taking(sent, since: old)
        #expect(kept.text == "timeout" && kept.levels == [.error])
        // A field nobody touched says what Core was asked.
        #expect(old.taking(sent, since: old) == sent)
        #expect(sent.taking(LogQuery(), since: sent) == LogQuery())
    }

    @Test func aDraggedSpanNamesTheDayWhenTheLogHasMoreThanOne() {
        var file = LogFile(id: "l1", path: "/var/log/app.log")
        let start = FakeReach.logStart
        file.from = start
        file.to = start + 100
        let tab = LogTab(file)
        #expect(tab.spanWords(start, start + 60) == "\(LogClock.full(start).suffix(8)) to \(LogClock.full(start + 60).suffix(8))")
        tab.file.to = start + 2 * 86400
        #expect(tab.spanWords(start, start + 86400) == "\(LogClock.line(start, withDay: true)) to \(LogClock.line(start + 86400, withDay: true))")
    }

    @Test func clearingEndsCoresSearch() async throws {
        let (server, store, _, tab) = try await opened(1000); defer { server.stop(); store.stop() }
        var query = LogQuery(); query.text = "line"
        await store.logReader.apply(query, to: tab)
        await store.logReader.apply(LogQuery(), to: tab)
        #expect(server.state.reach.called("logs.filter").last == .object(["id": .string(tab.file.id)]))
        #expect(tab.filter == nil && tab.total == 1000)
        // Back at the line that was on top: the first match.
        #expect(await waitUntil { tab.top == 100 && tab.lines[100]?.n == 100 })
    }

    @Test func takingTheFilterAwayGoesToTheSelectedMatch() async throws {
        let (server, store, _, tab) = try await opened(10_000); defer { server.stop(); store.stop() }
        var query = LogQuery(); query.levels = [.error]
        await store.logReader.apply(query, to: tab)
        #expect(await waitUntil { tab.lines[7] != nil })
        store.logReader.select(7, extending: false, in: tab)
        await store.logReader.apply(LogQuery(), to: tab)
        #expect(await waitUntil { tab.top == 700 && tab.lines[700]?.n == 700 })
        #expect(tab.selection == 700...700 && tab.clicked == 700)
    }

    @Test func goToTakesALineNumberToo() async throws {
        let (server, store, _, tab) = try await opened(10_000); defer { server.stop(); store.stop() }
        await store.logReader.jump(to: " 5000 ", in: tab)
        #expect(tab.top == 5000 && tab.selection == 5000...5000)
        var query = LogQuery(); query.levels = [.error]
        await store.logReader.apply(query, to: tab)
        // With a filter: the first match at that line or after it.
        await store.logReader.jump(to: "4950", in: tab)
        #expect(tab.clicked == 50)
    }

    @Test func nothingIsCopiedOrGivenThatIsNotWhatIsShown() async throws {
        let (server, store, terminal, tab) = try await opened(1000); defer { server.stop(); store.stop() }
        let agent = try #require(store.sessions.first { $0.question == nil })
        store.logReader.select(3, extending: false, in: tab)
        store.logReader.select(5, extending: true, in: tab)
        // The file was replaced and Core has not said so yet.
        server.state.reach.rewritten = " again"
        #expect(await store.logReader.copyText(tab) == nil)
        #expect(store.toast?.message == "The file has changed since these lines were shown. Nothing was copied.")
        await store.logReader.give(tab, to: agent.id)
        #expect(server.state.reach.called("logs.give").isEmpty && terminal.typed.isEmpty)
        #expect(store.toast?.message == "The file has changed since these lines were shown. Nothing was written.")
    }

    @Test func aLogLineShowsWhatTurnsTextAround() {
        let line = LogLine(n: 1, text: "a\u{202E}b\nc")
        #expect(line.shownText == "a\\u{202e}b\nc")
    }

    @Test func theFilesTabOffersToReadWhatLooksLikeALog() {
        for path in ["logs/app.log", "out.txt", "server.log.1", "a.jsonl", "old.log.gz", "nohup.out"] { #expect(LogBundle.looksLikeLog(path), "\(path)") }
        for path in ["src/main.swift", "README.md", "a.tar.gz", "photo.png"] { #expect(!LogBundle.looksLikeLog(path), "\(path)") }
    }

    /// The file is read anew as `generation`, with other lines.
    private func replace(_ server: FakeCoreServer, _ tab: LogTab, generation: Int, lines: Int) {
        server.state.reach.rewritten = " v\(generation)"
        server.broadcast(.logChanged(file: server.state.reach.changeLog(tab.file.id) { $0.generation = generation; $0.lines = lines; $0.readBytes = lines * 80; $0.bytes = lines * 80 }))
    }

    @Test func twoReplacementsByBiggerFilesAreEachReadAnew() async throws {
        let (server, store, _, tab) = try await opened(1000); defer { server.stop(); store.stop() }
        for (generation, lines) in [(2, 2000), (3, 3000)] {
            store.logReader.select(5, extending: false, in: tab)
            replace(server, tab, generation: generation, lines: lines)
            #expect(await waitUntil { tab.lines[1]?.text.hasSuffix(" v\(generation)") == true && tab.total == lines })
            #expect(tab.selection == nil && tab.clicked == nil)
        }
    }

    @Test func aReplacementForgetsTheFiltersCountsUntilTheyComeAgain() async throws {
        let (server, store, _, tab) = try await opened(1000); defer { server.stop(); store.stop() }
        var query = LogQuery(); query.levels = [.error]
        await store.logReader.apply(query, to: tab)
        #expect(tab.total == 10)
        replace(server, tab, generation: 2, lines: 2000)
        #expect(await waitUntil { tab.total == 0 && tab.lines.isEmpty })
        var again = try #require(tab.filter)
        again.matches = 20
        again.generation = 2
        server.state.reach.putFilter(again)
        server.broadcast(.logFilterChanged(id: tab.file.id, filter: again))
        #expect(await waitUntil { tab.total == 20 && tab.lines[20]?.text.hasSuffix(" v2") == true })
    }

    @Test func whatSpeaksOfAnOlderReadingIsDropped() async throws {
        let (server, store, _, tab) = try await opened(1000); defer { server.stop(); store.stop() }
        var old = tab.file
        replace(server, tab, generation: 2, lines: 2000)
        #expect(await waitUntil { tab.total == 2000 })
        old.lines = 10
        server.broadcast(.logChanged(file: old))
        try await Task.sleep(for: .milliseconds(150))
        #expect(tab.total == 2000 && tab.file.generation == 2)
    }

    @Test func linesOfAnOlderReadingAreNeitherCopiedNorGiven() async throws {
        let (server, store, terminal, tab) = try await opened(1000); defer { server.stop(); store.stop() }
        let agent = try #require(store.sessions.first { $0.question == nil })
        // Core read the file anew and its event is not here yet; the lines on screen happen to read the same.
        func replacedUnheard(_ generation: Int) { _ = server.state.reach.changeLog(tab.file.id) { $0.generation = generation } }
        store.logReader.select(3, extending: false, in: tab)
        replacedUnheard(2)
        #expect(await store.logReader.copyText(tab) == nil)
        #expect(store.toast?.message == "The file was replaced. Nothing was copied.")
        #expect(await waitUntil { tab.file.generation == 2 && tab.selection == nil && tab.lines[3] != nil })
        store.logReader.select(3, extending: false, in: tab)
        replacedUnheard(3)
        await store.logReader.give(tab, to: agent.id)
        #expect(store.toast?.message == "The file was replaced. Nothing was given.")
        #expect(terminal.typed.isEmpty)
        #expect(await waitUntil { tab.file.generation == 3 && tab.selection == nil })
    }

    @Test func linesChosenUnderAFilterAreGivenAsMatches() async throws {
        let (server, store, _, tab) = try await opened(1000); defer { server.stop(); store.stop() }
        let agent = try #require(store.sessions.first { $0.question == nil })
        var query = LogQuery(); query.levels = [.error]
        await store.logReader.apply(query, to: tab)
        #expect(await waitUntil { tab.lines[4] != nil })
        store.logReader.select(2, extending: false, in: tab)
        store.logReader.select(4, extending: true, in: tab)
        await store.logReader.give(tab, to: agent.id)
        let asked = try #require(server.state.reach.called("logs.give").last)
        #expect(asked["filter_id"]?.stringValue == tab.filter?.filterId)
        #expect(asked["from_line"] == .number(2) && asked["to_line"] == .number(4))
        #expect(await store.logReader.copyText(tab) == [200, 300, 400].map { FakeReach.line($0).text }.joined(separator: "\n"))
    }

    /// `from` moves while a file is read: the tab, its lines and its selection stay.
    @Test func aLogWhoseFirstTimeMovesIsTheSameLog() async throws {
        let (server, store, _, tab) = try await opened(1000); defer { server.stop(); store.stop() }
        store.logReader.select(5, extending: false, in: tab)
        let key = tab.key
        server.broadcast(.logChanged(file: server.state.reach.changeLog(tab.file.id) { $0.from = FakeReach.logStart - 3600 }))
        #expect(await waitUntil { tab.file.from == FakeReach.logStart - 3600 })
        #expect(store.logReader.current?.key == key && tab.selection == 5...5 && tab.lines[5] != nil)
    }

    @Test func aLogOpenedAgainKeepsFilterSelectionAndFollow() async throws {
        let (server, store, _, tab) = try await opened(10_000); defer { server.stop(); store.stop() }
        var query = LogQuery(); query.levels = [.error]
        await store.logReader.apply(query, to: tab)
        store.logReader.setFollow(true, of: tab)
        #expect(await waitUntil { tab.lines[80] != nil })
        store.logReader.select(80, extending: false, in: tab)
        let old = tab.file.id
        server.state.reach.forgetLogs()
        await store.logReader.refresh()
        #expect(tab.file.id != old)
        #expect(await waitUntil { tab.lines[80]?.n == 8000 })
        #expect(tab.query == query && tab.total == 100 && tab.top == 71)
        #expect(tab.follow && tab.selection == 80...80 && tab.clicked == 80)
        // Following finds it out by itself.
        let second = tab.file.id
        server.state.reach.forgetLogs()
        await store.logReader.poll()
        #expect(tab.file.id != second && tab.follow)
    }

    @Test func thePlaceWaitsWhileTheFileOpenedAgainIsStillRead() async throws {
        let (server, store, _, tab) = try await opened(1000); defer { server.stop(); store.stop() }
        store.logReader.scroll(to: 400, of: tab)
        #expect(await waitUntil { tab.lines[400] != nil })
        server.state.reach.forgetLogs()
        server.state.reach.opensReading = true
        await store.logReader.refresh()
        server.broadcast(.logChanged(file: server.state.reach.changeLog(tab.file.id) { $0.lines = 100; $0.readBytes = 8000 }))
        #expect(await waitUntil { tab.total == 100 })
        #expect(tab.top == 400)
        server.broadcast(.logChanged(file: server.state.reach.changeLog(tab.file.id) { $0.lines = 1000; $0.readBytes = 80_000; $0.state = .ready }))
        #expect(await waitUntil { tab.top == 400 && tab.lines[400]?.n == 400 })
    }

    @Test func aRefusedPatternDoesNotStandOverTheOldMatches() async throws {
        let (server, store, _, tab) = try await opened(1000); defer { server.stop(); store.stop() }
        store.logReader.scroll(to: 400, of: tab)
        var query = LogQuery(); query.levels = [.error]
        await store.logReader.apply(query, to: tab)
        #expect(await waitUntil { tab.lines[1] != nil })
        query.text = "("; query.pattern = true
        await store.logReader.apply(query, to: tab)
        #expect(tab.problem == "regex parse error: unclosed group")
        #expect(tab.query == query && tab.total == 0 && tab.lines.isEmpty && tab.matchWords == nil)
        #expect(store.logReader.giveTitle(tab) == nil)
        // Clear: every line again, at the place from before the refusal.
        await store.logReader.apply(LogQuery(), to: tab)
        #expect(await waitUntil { tab.top == 100 && tab.lines[100]?.n == 100 })
        #expect(tab.problem == nil && tab.total == 1000)
    }
}
