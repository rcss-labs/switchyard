import Foundation
import Testing
@testable import SwitchyardKit

private let t0 = Date(timeIntervalSince1970: 1_800_000_000)
private func load(_ cpu: Double?, mem: UInt64? = 1_000_000_000, disk: Double? = 0, net: Double? = 0) -> Load {
    Load(cpuPercent: cpu, memoryBytes: mem, diskBytesPerSecond: disk, networkBytesPerSecond: net)
}
private func point(_ i: Int, step: TimeInterval = 10, total: Load, _ sessions: [String: Load] = [:]) -> MachinePoint {
    MachinePoint(at: t0.addingTimeInterval(Double(i) * step), total: total, sessions: sessions)
}
private func status(_ history: [MachinePoint], sessions: [MachineSession] = [], today: MachineDay? = nil, free: UInt64? = 200_000_000_000) -> MachineStatus {
    MachineStatus(cores: 12, memoryTotalBytes: 36 << 30, diskFreeBytes: free, intervalSeconds: 10, history: history, sessions: sessions, today: today)
}
private func machineSession(_ id: String, processes: [ProcessGroup] = [], count: UInt32 = 3, folder: UInt64? = 1_900_000_000) -> MachineSession {
    MachineSession(sessionId: id, processes: processes, processCount: count, folderBytes: folder)
}
private func info(_ names: [String: String]) -> [String: MachineSessionInfo] { names.mapValues { MachineSessionInfo(name: $0, state: .running) } }
private func graph(_ b: MachineBoard, _ r: MachineResource) -> MachineGraph { b.graphs.first { $0.resource == r }! }

@Suite struct MachineBoardTests {
    @Test func agentsLineIsTheSumOfTheSessionsAndSelectedLineIsOne() {
        let h = (0..<3).map { point($0, total: load(50), ["a": load(20), "b": load(10)]) }
        let b = MachineBoard(status: status(h, sessions: [machineSession("a"), machineSession("b")]), sessions: info(["a": "A", "b": "B"]), selected: "b")
        let g = graph(b, .cpu)
        #expect(g.total == [50, 50, 50] && g.agents == [30, 30, 30] && g.selected == [10, 10, 10])
        #expect(b.selectedId == "b")
    }

    @Test func aFigureThatIsNotReportedIsAGapNeverZero() {
        let h = [point(0, total: load(50), ["a": load(20), "b": load(nil)]), point(1, total: load(50), ["a": load(20)]), point(2, total: load(50, mem: nil), [:])]
        let b = MachineBoard(status: status(h, sessions: [machineSession("a"), machineSession("b")]), sessions: info(["a": "A", "b": "B"]), selected: "b")
        let cpu = graph(b, .cpu)
        #expect(cpu.agents == [nil, 20, 0], "one session hides its counters: the sum would be an estimate; no session at all is a real zero")
        #expect(cpu.selected == [nil, nil, nil])
        #expect(graph(b, .memory).total == [1_000_000_000, 1_000_000_000, nil])
    }

    @Test func linesBreakAtGapsAndAtMissingSamples() {
        let h = [point(0, total: load(1)), point(1, total: load(2)), point(2, total: load(nil)), point(3, total: load(4)),
                 point(4, total: load(5)), point(5, total: load(6)), point(50, total: load(7))]
        let b = MachineBoard(status: status(h), sessions: [:], selected: nil)
        let segs = graph(b, .cpu).segments(of: .total)
        #expect(segs.map { $0.points.map(\.value) } == [[1, 2], [4, 5, 6], [7]])
    }

    @Test func scaleHasRoomAboveThePeakAndProcessorIsAlwaysPercent() {
        let h = (0..<4).map { point($0, total: load(10, mem: UInt64(24_500_000_000), disk: Double($0) * 7_000_000, net: 0)) }
        let b = MachineBoard(status: status(h), sessions: [:], selected: nil)
        #expect(graph(b, .cpu).top == 100 && graph(b, .cpu).ticks == [0, 50, 100])
        let disk = graph(b, .disk)
        #expect(disk.top >= 21_000_000 && disk.top <= 21_000_000 * 1.6)
        #expect(disk.ticks.first == 0 && disk.ticks.last == disk.top)
        #expect(graph(b, .memory).top >= 24_500_000_000 && graph(b, .memory).top <= Double(36 << 30))
        let idle = MachineBoard(status: status([point(0, total: load(0, disk: 0, net: 0))]), sessions: [:], selected: nil)
        #expect(graph(idle, .network).top > 0, "an all-zero graph still has a scale")
    }

    @Test func hoverFindsTheNearestSampleAndItsValues() {
        let h = (0..<5).map { point($0, total: load(Double($0 * 10)), ["a": load(Double($0))]) }
        let b = MachineBoard(status: status(h, sessions: [machineSession("a")]), sessions: info(["a": "A"]), selected: "a")
        let g = graph(b, .cpu)
        #expect(g.nearestIndex(to: t0.addingTimeInterval(21)) == 2)
        #expect(g.nearestIndex(to: t0.addingTimeInterval(-500)) == 0)
        #expect(g.nearestIndex(to: t0.addingTimeInterval(9999)) == 4)
        let r = g.readout(at: 3)
        #expect(r.total == 30 && r.selected == 3 && r.time == h[3].at)
        #expect(g.readout(at: nil).total == 40, "no hover shows now")
    }

    @Test func currentValueIsTheNewestRealSampleEvenWhenDrawingIsThinned() {
        let h = (0..<1440).map { point($0, step: 60, total: load(Double($0 % 100))) }
        let b = MachineBoard(status: status(h), sessions: [:], selected: nil, maxPoints: 240)
        let g = graph(b, .cpu)
        #expect(g.times.count <= 240 && g.times.count > 100)
        #expect(g.latestTotal == Double(1439 % 100))
        #expect(g.times == g.times.sorted())
    }

    @Test func tooFewSamplesMeansCollectingData() {
        #expect(MachineBoard(status: status([]), sessions: [:], selected: nil).isCollecting)
        let one = MachineBoard(status: status([point(0, total: load(5))]), sessions: [:], selected: nil)
        #expect(!one.isCollecting && one.hasTooFewPointsForLines)
        #expect(graph(one, .cpu).latestTotal == 5)
    }

    @Test func sessionsAreListedHeaviestFirstAnyNumberOfThem() {
        let ids = (0..<57).map { "s\($0)" }
        let h = [point(0, total: load(90), Dictionary(uniqueKeysWithValues: ids.map { ($0, load(Double(Int($0.dropFirst()) ?? 0) / 10)) }))]
        let b = MachineBoard(status: status(h, sessions: ids.map { machineSession($0) }), sessions: [:], selected: nil)
        #expect(b.rows.count == 57 && b.rows.first?.id == "s56" && b.rows.last?.id == "s0")
        #expect(b.rows[0].name == "s56", "a session Core cannot name here shows its id")
        #expect(b.selectedId == "s56", "nothing chosen selects the heaviest")
        let none = MachineBoard(status: status(h), sessions: [:], selected: nil)
        #expect(none.rows.count == 57, "sessions known only from the samples are listed too")
        let empty = MachineBoard(status: status([]), sessions: [:], selected: "gone")
        #expect(empty.rows.isEmpty && empty.selectedId == nil)
        let stale = MachineBoard(status: status(h, sessions: ids.map { machineSession($0) }), sessions: [:], selected: "gone")
        #expect(stale.selectedId == "s56")
    }

    @Test func rowsKeepNotAvailableForUnreportedFigures() {
        let h = [point(0, total: load(50), ["a": load(nil, mem: nil, disk: nil, net: nil)])]
        let b = MachineBoard(status: status(h, sessions: [machineSession("a", folder: nil)]), sessions: info(["a": "A"]), selected: "a")
        let row = b.rows[0]
        #expect(row.cpu == nil && row.memory == nil && row.folderBytes == nil)
        #expect(Figures.text(.cpu, row.cpu) == "Not available")
        #expect(b.gauge(.cpu, row: row).fraction == nil)
        #expect(b.gauge(.cpu, row: row).text == "Not available")
    }

    @Test func gaugesShowShareOfTheComputerOrOfThePeak() {
        let h = (0..<3).map { point($0, total: load(60, mem: 18 << 30, disk: Double($0 + 1) * 10_000_000), ["a": load(30, mem: 9 << 30, disk: 15_000_000, net: 0)]) }
        let b = MachineBoard(status: status(h, sessions: [machineSession("a")]), sessions: info(["a": "A"]), selected: "a")
        let row = b.rows[0]
        #expect(b.gauge(.cpu, row: row).fraction == 0.3)
        #expect(b.gauge(.memory, row: row).fraction == 0.25)
        #expect(b.gauge(.disk, row: row).fraction == 0.5, "15 MB/s of the 30 MB/s peak of this computer")
        #expect(b.gauge(.network, row: row).fraction == 0)
    }

    @Test func theSentenceAboutTheSelectedSessionIsArithmeticOnMeasuredFigures() {
        let h = [point(0, total: load(47), ["a": load(27), "b": load(6), "c": load(0.2, mem: UInt64(3.9 * 1_073_741_824))])]
        let b = MachineBoard(status: status(h, sessions: ["a", "b", "c"].map { machineSession($0) }), sessions: info(["a": "A", "b": "B", "c": "C"]), selected: "a")
        #expect(b.effect(of: b.rows[0]) == "The heaviest session now. Without it the processor would be at 20%.")
        #expect(b.effect(of: b.rows[1]) == "It adds 6% to the processor.")
        #expect(b.effect(of: b.rows[2]) == "Almost idle, but it still holds 3.9 GB of memory.")
    }

    @Test func todayFactsNeverInventAFigure() {
        let day = MachineDay(since: t0, busiestAt: t0.addingTimeInterval(3600), busiestCpuPercent: 88, peakMemoryBytes: 29 << 30, agentsWrittenBytes: nil)
        let b = MachineBoard(status: status([point(0, total: load(1))], today: day, free: nil), sessions: [:], selected: nil)
        let facts = Dictionary(uniqueKeysWithValues: b.todayFacts.map { ($0.name, $0.value) })
        #expect(facts["Written to disk by agents"] == "Not available")
        #expect(facts["Free disk space"] == "Not available")
        #expect(facts["Most memory in use"] == "29.0 GB")
        #expect(facts["Busiest minute"]?.hasSuffix("88%") == true)
        let nothing = MachineBoard(status: status([point(0, total: load(1))], today: nil), sessions: [:], selected: nil)
        #expect(nothing.todayFacts.first { $0.name == "Busiest minute" }?.value == "Not available")
    }

    @Test func figuresAreFormattedForReading() {
        #expect(Figures.text(.cpu, 47) == "47%" && Figures.text(.cpu, 0.4) == "0.4%" && Figures.text(.cpu, 0) == "0%")
        #expect(Figures.text(.memory, 24_500_000_000) == "22.8 GB")
        #expect(Figures.text(.disk, 21_000_000) == "21.0 MB/s")
        #expect(Figures.text(.network, 0) == "0 B/s")
        #expect(Figures.text(.network, 2_400) == "2.4 KB/s")
        #expect(Figures.text(.disk, nil) == "Not available")
        #expect(Figures.size(212_000_000_000) == "212 GB")
    }

    @Test func graphsAreDescribedInWords() {
        let h = (0..<3).map { point($0, total: load(47), ["a": load(27)]) }
        let b = MachineBoard(status: status(h, sessions: [machineSession("a")]), sessions: info(["a": "Review retry logic"]), selected: "a")
        let text = graph(b, .cpu).accessibilityText(selectedName: b.selectedName)
        #expect(text.contains("Processor") && text.contains("47%") && text.contains("whole computer") && text.contains("Review retry logic") && text.contains("27%"))
        let unknown = MachineBoard(status: status([point(0, total: load(nil))]), sessions: [:], selected: nil)
        #expect(graph(unknown, .cpu).accessibilityText(selectedName: nil).contains("Not available"))
    }
}
