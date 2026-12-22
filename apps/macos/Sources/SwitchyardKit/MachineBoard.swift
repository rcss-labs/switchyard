import Foundation

public enum MachineResource: String, CaseIterable, Identifiable, Sendable {
    case cpu, memory, disk, network
    public var id: String { rawValue }
    public var title: String {
        switch self { case .cpu: return "Processor"; case .memory: return "Memory"; case .disk: return "Disk"; case .network: return "Network" }
    }
    public func value(in load: Load) -> Double? {
        switch self {
        case .cpu: return load.cpuPercent
        case .memory: return load.memoryBytes.map { Double($0) }
        case .disk: return load.diskBytesPerSecond
        case .network: return load.networkBytesPerSecond
        }
    }
}

/// Number formatting for the Machine screen. A missing figure is always "Not available".
public enum Figures {
    public static let notAvailable = "Not available"

    public static func text(_ r: MachineResource, _ v: Double?) -> String {
        guard let v else { return notAvailable }
        switch r {
        case .cpu: return percent(v)
        case .memory: return binary(v)
        case .disk, .network: return rate(v)
        }
    }
    public static func percent(_ v: Double) -> String {
        v == 0 || v >= 1 ? "\(Int(v.rounded()))%" : String(format: "%.1f%%", v)
    }
    /// Memory in units of 1024, as Activity Monitor shows it.
    public static func binary(_ bytes: Double) -> String {
        let gb = bytes / 1_073_741_824
        if gb >= 1 { return String(format: "%.1f GB", gb) }
        let mb = bytes / 1_048_576
        return mb >= 1 ? String(format: "%.0f MB", mb) : String(format: "%.0f KB", bytes / 1024)
    }
    /// Sizes of files and disks in units of 1000, as Finder shows them.
    public static func size(_ bytes: UInt64) -> String {
        let v = Double(bytes)
        if v >= 1e9 { return v >= 1e11 ? String(format: "%.0f GB", v / 1e9) : String(format: "%.1f GB", v / 1e9) }
        if v >= 1e6 { return String(format: "%.0f MB", v / 1e6) }
        return v >= 1e3 ? String(format: "%.0f KB", v / 1e3) : "\(bytes) B"
    }
    public static func rate(_ bytesPerSecond: Double) -> String {
        if bytesPerSecond >= 1e9 { return String(format: "%.1f GB/s", bytesPerSecond / 1e9) }
        if bytesPerSecond >= 1e6 { return String(format: "%.1f MB/s", bytesPerSecond / 1e6) }
        if bytesPerSecond >= 1e3 { return String(format: "%.1f KB/s", bytesPerSecond / 1e3) }
        return "\(Int(bytesPerSecond.rounded())) B/s"
    }
    /// An axis label in the unit of the axis's top value ("10 MB/s", not "10000000 B/s").
    static func axis(_ r: MachineResource, _ v: Double, top: Double) -> String {
        func trim(_ x: Double) -> String { x == x.rounded() ? "\(Int(x))" : String(format: "%g", (x * 10).rounded() / 10) }
        switch r {
        case .cpu: return "\(Int(v.rounded()))%"
        case .memory:
            return top >= 1_073_741_824 ? "\(trim(v / 1_073_741_824)) GB" : "\(trim(v / 1_048_576)) MB"
        case .disk, .network:
            if top >= 1e9 { return "\(trim(v / 1e9)) GB/s" }
            if top >= 1e6 { return "\(trim(v / 1e6)) MB/s" }
            return top >= 1e3 ? "\(trim(v / 1e3)) KB/s" : "\(trim(v)) B/s"
        }
    }
}

public enum MachineLineKind: Sendable { case total, agents, selected }

public struct ChartPoint: Equatable, Sendable { public let time: Date; public let value: Double }
public struct LineSegment: Equatable, Identifiable, Sendable { public let id: Int; public let points: [ChartPoint] }

public struct MachineReadout: Equatable, Sendable {
    public let time: Date?
    public let total: Double?
    public let agents: Double?
    public let selected: Double?
}

/// One resource over time: the whole computer, all agents, and the chosen agent. Ready to draw and to read out.
public struct MachineGraph: Equatable, Identifiable, Sendable {
    public var id: MachineResource { resource }
    public let resource: MachineResource
    public let times: [Date]
    public let total: [Double?]
    public let agents: [Double?]
    public let selected: [Double?]
    public let top: Double
    public let ticks: [Double]
    public let tickLabels: [String]
    /// The newest real sample, not a thinned one.
    public let latestTotal: Double?
    public let latestAgents: Double?
    public let latestSelected: Double?
    /// Samples further apart than this are not joined by a line.
    let breakGap: TimeInterval

    public func values(of kind: MachineLineKind) -> [Double?] {
        switch kind { case .total: return total; case .agents: return agents; case .selected: return selected }
    }

    public func segments(of kind: MachineLineKind) -> [LineSegment] {
        let v = values(of: kind)
        var result: [LineSegment] = []
        var run: [ChartPoint] = []
        func flush() { if !run.isEmpty { result.append(LineSegment(id: result.count, points: run)); run = [] } }
        for i in times.indices {
            guard let value = v[i] else { flush(); continue }
            if let last = run.last, times[i].timeIntervalSince(last.time) > breakGap { flush() }
            run.append(ChartPoint(time: times[i], value: value))
        }
        flush()
        return result
    }

    public func nearestIndex(to date: Date) -> Int? {
        guard !times.isEmpty else { return nil }
        var lo = 0, hi = times.count - 1
        while lo < hi {
            let mid = (lo + hi) / 2
            if times[mid] < date { lo = mid + 1 } else { hi = mid }
        }
        if lo > 0, abs(times[lo - 1].timeIntervalSince(date)) <= abs(times[lo].timeIntervalSince(date)) { return lo - 1 }
        return lo
    }

    /// The values at a hovered sample, or now when `index` is nil.
    public func readout(at index: Int?) -> MachineReadout {
        guard let i = index, times.indices.contains(i) else {
            return MachineReadout(time: nil, total: latestTotal, agents: latestAgents, selected: latestSelected)
        }
        return MachineReadout(time: times[i], total: total[i], agents: agents[i], selected: selected[i])
    }

    public func accessibilityText(selectedName: String?) -> String {
        var parts = ["\(resource.title). The whole computer is at \(Figures.text(resource, latestTotal))."]
        parts.append("All agents together: \(Figures.text(resource, latestAgents)).")
        if let selectedName { parts.append("\(selectedName): \(Figures.text(resource, latestSelected)).") }
        if let lo = total.compactMap({ $0 }).min(), let hi = total.compactMap({ $0 }).max() {
            parts.append("The whole computer ranged from \(Figures.text(resource, lo)) to \(Figures.text(resource, hi)) over the period shown.")
        }
        return parts.joined(separator: " ")
    }
}

public struct MachineSessionInfo: Equatable, Sendable {
    public var name: String
    public var state: SessionState?
    public init(name: String, state: SessionState?) { self.name = name; self.state = state }
}

public struct MachineRowModel: Identifiable, Equatable, Sendable {
    public let id: String
    public let name: String
    public let state: SessionState?
    public let cpu: Double?
    public let memory: Double?
    public let disk: Double?
    public let network: Double?
    public let folderBytes: UInt64?
    /// Processor share over the period, for the small graph in the table.
    public let cpuHistory: [Double?]
    public let processes: [ProcessGroup]
    public let processCount: UInt32
    public func value(_ r: MachineResource) -> Double? {
        switch r { case .cpu: return cpu; case .memory: return memory; case .disk: return disk; case .network: return network }
    }
}

public struct MachineGauge: Equatable, Sendable {
    /// nil when the figure is not available.
    public let fraction: Double?
    public let text: String
}
public struct MachineFact: Equatable, Sendable { public let name: String; public let value: String }

/// Everything the Machine screen draws, computed once per answer from Core.
public struct MachineBoard: Equatable, Sendable {
    public let graphs: [MachineGraph]
    public let rows: [MachineRowModel]
    public let selectedId: String?
    public let selectedName: String?
    public let todayFacts: [MachineFact]
    public let cores: UInt32
    public let sampleCount: Int
    private let peaks: [MachineResource: Double]
    private let totalNow: Load?
    private let memoryTotal: Double

    /// Core has not sampled yet.
    public var isCollecting: Bool { sampleCount == 0 }
    public var hasTooFewPointsForLines: Bool { sampleCount < 2 }

    public init(status: MachineStatus, sessions info: [String: MachineSessionInfo], selected: String?, maxPoints: Int = 360) {
        let history = status.history
        sampleCount = history.count
        cores = status.cores
        memoryTotal = Double(status.memoryTotalBytes)
        totalNow = history.last?.total
        let now = history.last

        // Rows: sessions Core described, plus any that only appear in the newest sample.
        var ids = status.sessions.map(\.sessionId)
        for id in (now?.sessions.keys.sorted() ?? []) where !ids.contains(id) { ids.append(id) }
        let details = Dictionary(status.sessions.map { ($0.sessionId, $0) }, uniquingKeysWith: { a, _ in a })
        let built: [MachineRowModel] = ids.map { id in
            let l = now?.sessions[id]
            let d = details[id]
            return MachineRowModel(id: id, name: info[id]?.name ?? id, state: info[id]?.state,
                                   cpu: l?.cpuPercent, memory: l?.memoryBytes.map { Double($0) }, disk: l?.diskBytesPerSecond, network: l?.networkBytesPerSecond,
                                   folderBytes: d?.folderBytes,
                                   cpuHistory: Self.thin(history.map { $0.sessions[id]?.cpuPercent }, times: history.map(\.at), maxPoints: 80).values,
                                   processes: d?.processes ?? [], processCount: d?.processCount ?? 0)
        }
        rows = built.enumerated().sorted { a, b in
            switch (a.element.cpu, b.element.cpu) {
            case let (x?, y?) where x != y: return x > y
            case (nil, _?): return false
            case (_?, nil): return true
            default: return a.offset < b.offset
            }
        }.map(\.element)
        let chosen = rows.first { $0.id == selected } ?? rows.first
        selectedId = chosen?.id
        selectedName = chosen?.name

        var peakMap: [MachineResource: Double] = [:]
        graphs = MachineResource.allCases.map { r in
            func sessionSum(_ p: MachinePoint) -> Double? {
                if p.sessions.isEmpty { return 0 }
                var sum = 0.0
                for l in p.sessions.values { guard let v = r.value(in: l) else { return nil }; sum += v }
                return sum
            }
            let totals = history.map { r.value(in: $0.total) }
            let agents = history.map(sessionSum)
            let picked = history.map { p in chosen.flatMap { p.sessions[$0.id] }.flatMap { r.value(in: $0) } }
            let times = history.map(\.at)
            peakMap[r] = totals.compactMap { $0 }.max()
            let step = Self.medianStep(times)
            let tt = Self.thin(totals, times: times, maxPoints: maxPoints)
            let ta = Self.thin(agents, times: times, maxPoints: maxPoints)
            let ts = Self.thin(picked, times: times, maxPoints: maxPoints)
            let scale = Self.scale(r, values: tt.values + ta.values + ts.values, memoryTotal: Double(status.memoryTotalBytes))
            let ratio = Double(max(1, history.count)) / Double(max(1, tt.times.count))
            return MachineGraph(resource: r, times: tt.times, total: tt.values, agents: ta.values, selected: ts.values,
                                top: scale.top, ticks: scale.ticks, tickLabels: scale.ticks.map { Figures.axis(r, $0, top: scale.top) },
                                latestTotal: totals.last ?? nil, latestAgents: agents.last ?? nil, latestSelected: picked.last ?? nil,
                                breakGap: max(step * 3 * ratio, 1))
        }
        peaks = peakMap

        var facts: [MachineFact] = []
        if let day = status.today {
            let time = day.busiestAt.formatted(date: .omitted, time: .shortened)
            facts.append(MachineFact(name: "Busiest minute", value: "\(time), \(Figures.percent(day.busiestCpuPercent))"))
            facts.append(MachineFact(name: "Most memory in use", value: Figures.binary(Double(day.peakMemoryBytes))))
            facts.append(MachineFact(name: "Written to disk by agents", value: day.agentsWrittenBytes.map(Figures.size) ?? Figures.notAvailable))
        } else {
            for n in ["Busiest minute", "Most memory in use", "Written to disk by agents"] { facts.append(MachineFact(name: n, value: Figures.notAvailable)) }
        }
        facts.append(MachineFact(name: "Free disk space", value: status.diskFreeBytes.map(Figures.size) ?? Figures.notAvailable))
        todayFacts = facts
    }

    public func row(_ id: String?) -> MachineRowModel? { rows.first { $0.id == id } }

    /// Share of the whole computer for the processor and memory, share of this computer's busiest moment for disk and network.
    public func gauge(_ r: MachineResource, row: MachineRowModel) -> MachineGauge {
        guard let v = row.value(r) else { return MachineGauge(fraction: nil, text: Figures.notAvailable) }
        let denominator: Double
        switch r {
        case .cpu: denominator = 100
        case .memory: denominator = memoryTotal
        case .disk, .network: denominator = max(peaks[r] ?? 0, v)
        }
        return MachineGauge(fraction: denominator > 0 ? min(1, v / denominator) : 0, text: Figures.text(r, v))
    }

    /// One plain sentence about what the session does to this computer, from the measured figures only.
    public func effect(of row: MachineRowModel) -> String {
        guard let cpu = row.cpu else { return "Its processor load is not available." }
        let heaviest = rows.compactMap(\.cpu).max() ?? 0
        if cpu >= heaviest, cpu > 0, rows.count > 1 || cpu >= 1 {
            if let total = totalNow?.cpuPercent { return "The heaviest session now. Without it the processor would be at \(Figures.percent(max(0, total - cpu)))." }
            return "The heaviest session now."
        }
        if cpu < 2, let memory = row.memory { return "Almost idle, but it still holds \(Figures.binary(memory)) of memory." }
        return "It adds \(Figures.percent(cpu)) to the processor."
    }

    // MARK: Drawing helpers

    static func medianStep(_ times: [Date]) -> TimeInterval {
        guard times.count > 1 else { return 10 }
        let gaps = zip(times.dropFirst(), times).map { $0.timeIntervalSince($1) }.sorted()
        return max(gaps[gaps.count / 2], 1)
    }

    /// Averages neighbouring samples when there are more than a graph can show. A bucket with no measured value stays a gap.
    static func thin(_ values: [Double?], times: [Date], maxPoints: Int) -> (times: [Date], values: [Double?]) {
        guard values.count > maxPoints, maxPoints > 0 else { return (times, values) }
        let size = Int((Double(values.count) / Double(maxPoints)).rounded(.up))
        var t: [Date] = [], v: [Double?] = []
        var i = 0
        while i < values.count {
            let end = min(values.count, i + size)
            let known = values[i..<end].compactMap { $0 }
            t.append(times[end - 1])
            v.append(known.isEmpty ? nil : known.reduce(0, +) / Double(known.count))
            i = end
        }
        return (t, v)
    }

    static func scale(_ r: MachineResource, values: [Double?], memoryTotal: Double) -> (top: Double, ticks: [Double]) {
        if r == .cpu { return (100, [0, 50, 100]) }
        let peak = values.compactMap { $0 }.max() ?? 0
        var top = niceCeiling(peak * 1.15)
        if r == .memory, memoryTotal > 0, top > memoryTotal { top = max(memoryTotal, peak) }
        if top <= 0 { top = r == .memory ? 1_073_741_824 : 1000 }
        return (top, [0, top / 2, top])
    }

    /// The next round number (1, 2, 3, 4, 5, 6, 8, 10 times a power of ten, so that half of it is round too) at or above `v`.
    static func niceCeiling(_ v: Double) -> Double {
        guard v > 0 else { return 0 }
        let exponent = pow(10, floor(log10(v)))
        for m in [1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 8.0, 10.0] where m * exponent >= v - 1e-9 { return m * exponent }
        return 10 * exponent
    }
}

extension Figures {
    /// Time as hours: "75 h" for a total, "16.0 h" in a table, "45 min" under an hour. nil is not available.
    public static func hours(_ seconds: UInt64?, decimals: Bool = false) -> String {
        guard let seconds else { return notAvailable }
        let h = Double(seconds) / 3600
        if !decimals, h < 1, seconds > 0 { return "\(Int((Double(seconds) / 60).rounded())) min" }
        return decimals ? String(format: "%.1f h", h) : "\(Int(h.rounded())) h"
    }
}
