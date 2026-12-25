import AppKit
import Charts
import SwiftUI
import SwitchyardKit

/// Items side by side, wrapping to the next line instead of cutting a name short.
private struct FlowLayout: Layout {
    var spacing: CGFloat = 14
    var lineSpacing: CGFloat = 4
    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let width = proposal.width ?? .infinity
        var x: CGFloat = 0, y: CGFloat = 0, rowHeight: CGFloat = 0, used: CGFloat = 0
        for s in subviews {
            let size = s.sizeThatFits(.unspecified)
            if x > 0, x + size.width > width { x = 0; y += rowHeight + lineSpacing; rowHeight = 0 }
            x += size.width + spacing; rowHeight = max(rowHeight, size.height); used = max(used, x - spacing)
        }
        return CGSize(width: used, height: y + rowHeight)
    }
    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        var x = bounds.minX, y = bounds.minY, rowHeight: CGFloat = 0
        for s in subviews {
            let size = s.sizeThatFits(.unspecified)
            if x > bounds.minX, x + size.width > bounds.maxX { x = bounds.minX; y += rowHeight + lineSpacing; rowHeight = 0 }
            s.place(at: CGPoint(x: x, y: y), proposal: ProposedViewSize(size))
            x += size.width + spacing; rowHeight = max(rowHeight, size.height)
        }
    }
}

/// One resource: its name, the value now (or at the hovered moment), and its history. The hover lives here,
/// so pointing at one graph redraws only that graph.
private struct ResourceGraph: View, Equatable {
    let graph: MachineGraph
    let selectedName: String?
    let height: CGFloat
    @State private var hover: Date?

    nonisolated static func == (a: ResourceGraph, b: ResourceGraph) -> Bool { a.graph == b.graph && a.selectedName == b.selectedName && a.height == b.height }

    var body: some View {
        let index = hover.flatMap { graph.nearestIndex(to: $0) }
        let r = graph.readout(at: index)
        VStack(alignment: .leading, spacing: 10) {
            HStack(alignment: .firstTextBaseline) {
                Text(graph.resource.title).font(.headline)
                if let time = r.time { Text(time, format: .dateTime.hour().minute()).font(.callout).foregroundStyle(.secondary) }
                Spacer()
                Text(Figures.text(graph.resource, r.total)).font(.title2.weight(.semibold)).monospacedDigit().lineLimit(1).minimumScaleFactor(0.7)
            }
            chart.frame(height: height)
            FlowLayout {
                item(.gray, "All", r.total)
                item(Brand.signalOrange, "Agents", r.agents)
                if let selectedName { item(codexBlue, selectedName, r.selected) }
            }.font(.callout)
        }
        .padding(14).background(RoundedRectangle(cornerRadius: 10).fill(.quinary))
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(graph.accessibilityText(selectedName: selectedName))
    }

    private func item(_ color: Color, _ name: String, _ value: Double?) -> some View {
        HStack(spacing: 5) {
            Circle().fill(color).frame(width: 7, height: 7)
            Text(name).foregroundStyle(.secondary).lineLimit(1)
            Text(Figures.text(graph.resource, value)).monospacedDigit().fixedSize()
        }
    }

    @ViewBuilder private var chart: some View {
        if graph.times.count < 2 {
            Text("Collecting data").foregroundStyle(.secondary).frame(maxWidth: .infinity, maxHeight: .infinity)
        } else {
            Chart {
                line(.total, .gray)
                line(.agents, Brand.signalOrange)
                line(.selected, codexBlue)
                if let hover { RuleMark(x: .value("Time", hover)).foregroundStyle(.secondary).lineStyle(StrokeStyle(lineWidth: 1)) }
            }
            .chartXSelection(value: $hover).chartLegend(.hidden)
            .chartYScale(domain: 0...graph.top)
            .chartXScale(domain: graph.times[0]...graph.times[graph.times.count - 1], range: .plotDimension(startPadding: 4, endPadding: 10))
            .chartXAxis {
                // The last label would run into the value labels on the right, so none is drawn in the final tenth.
                let cutoff = graph.times[0].addingTimeInterval(graph.times[graph.times.count - 1].timeIntervalSince(graph.times[0]) * 0.9)
                AxisMarks(values: .automatic(desiredCount: 4)) { v in
                    if let d = v.as(Date.self), d < cutoff { AxisValueLabel(format: .dateTime.hour().minute()) }
                }
            }
            .chartYAxis {
                AxisMarks(position: .trailing, values: graph.ticks) { v in
                    AxisGridLine().foregroundStyle(.quaternary)
                    AxisValueLabel {
                        if let d = v.as(Double.self), let i = graph.ticks.firstIndex(where: { abs($0 - d) < 1e-6 }) { Text(graph.tickLabels[i]) }
                    }
                }
            }
        }
    }

    @ChartContentBuilder private func line(_ kind: MachineLineKind, _ color: Color) -> some ChartContent {
        let name = kind == .total ? "All" : kind == .agents ? "Agents" : "Selected"
        ForEach(graph.segments(of: kind)) { seg in
            if seg.points.count == 1, let p = seg.points.first {
                PointMark(x: .value("Time", p.time), y: .value("Value", p.value)).foregroundStyle(color).symbolSize(14)
            } else {
                ForEach(seg.points.indices, id: \.self) { i in
                    LineMark(x: .value("Time", seg.points[i].time), y: .value("Value", seg.points[i].value), series: .value("Line", "\(name)-\(seg.id)"))
                        .foregroundStyle(color).lineStyle(StrokeStyle(lineWidth: 1.5))
                }
            }
        }
    }
}

/// The processor history of one session, small enough for a table row. Gaps stay gaps.
struct MiniGraph: View {
    let values: [Double?]
    let top: Double
    var body: some View {
        Canvas { c, size in
            guard values.count > 1 else { return }
            let step = size.width / CGFloat(values.count - 1)
            var line = Path()
            var open = false
            for (i, v) in values.enumerated() {
                guard let v else { open = false; continue }
                let pt = CGPoint(x: CGFloat(i) * step, y: size.height - 1 - min(CGFloat(v / top) * (size.height - 2), size.height - 2))
                if open { line.addLine(to: pt) } else { line.move(to: pt); open = true }
            }
            c.stroke(line, with: .color(Brand.signalOrange), lineWidth: 1.5)
        }
        .frame(height: 18)
        .accessibilityLabel(label)
    }
    private var label: String {
        guard let now = values.last ?? nil else { return "Processor history. Not available." }
        return "Processor history. Now \(Figures.percent(now)), highest \(Figures.percent(values.compactMap { $0 }.max() ?? now))."
    }
}

struct MachineView: View {
    @Environment(AppStore.self) private var store
    @State private var width: CGFloat = 1100
    @State private var viewHeight: CGFloat = 800
    @State private var windowVisible = true
    @State private var narrowSessions = false

    var body: some View {
        let model = store.machine
        VStack(spacing: 0) {
            HStack(spacing: 12) {
                @Bindable var model = model
                Picker("Period", selection: $model.period) { Text("Last hour").tag(MachinePeriod.hour); Text("Today").tag(MachinePeriod.day) }
                    .pickerStyle(.segmented).labelsHidden().fixedSize().help("Today shows the last 24 hours")
                Spacer()
            }.controlSize(.small).padding(.horizontal, 12).padding(.vertical, 6)
            Divider()
            if let board = model.board {
                if board.isCollecting {
                    collecting(board)
                    if store.running.supported { UpTo(height: 260) { ScrollView { LeftRunningCard(visible: windowVisible).padding(16) } } }
                    if store.tunnels.supported { UpTo(height: 260) { ScrollView { TunnelsCard(visible: windowVisible).padding(16) } } }
                } else { content(board, model) }
            } else {
                InsightMessage(phase: model.phase, unsupportedTitle: "Machine load is not available",
                               unsupportedMessage: "This version of Switchyard Core does not measure this computer. Update Core to use this screen.",
                               retry: { Task { await model.refresh() } })
            }
        }
        .navigationTitle("Machine")
        .sheet(isPresented: Binding(get: { store.tunnels.adding }, set: { store.tunnels.adding = $0 })) { NewTunnelSheet() }
        .background(WindowVisibility { windowVisible = $0 })
        .onAppear { if model.board == nil { Task { await model.refresh() } }; model.setVisible(windowVisible); store.running.watch(windowVisible) }
        .onChange(of: windowVisible) { _, visible in model.setVisible(visible); store.running.watch(visible) }
        .onDisappear { model.setVisible(false); store.running.watch(false) }
    }

    private var runningFirst: Bool { store.running.supported && !store.running.shownRows.isEmpty }
    private var knownAgents: Set<String> { Set(store.sessions.map(\.id)) }
    private func agentName(_ id: String) -> String { store.session(id)?.name ?? "Not available" }

    @ViewBuilder private func containers(_ docker: DockerStatus, _ model: MachineModel) -> some View {
        if docker.containers.isEmpty {
            Panel("Containers") { Text("No containers are running.").foregroundStyle(.secondary).padding(.vertical, 4).frame(maxWidth: .infinity, alignment: .leading) }
        } else {
            ContainersPanel(containers: docker.containers, knownAgents: knownAgents, agentName: agentName, selected: model.selectedContainerId,
                            select: { model.selectContainer($0) }, historyTitle: model.period == .hour ? "Last hour" : "Last 24 hours")
        }
    }

    private func collecting(_ board: MachineBoard) -> some View {
        EmptyState(title: "Collecting data", symbol: "waveform.path.ecg",
                   message: "Core measures this computer every 10 seconds and has just started. The graphs fill in as it goes, and start over whenever Core restarts.")
    }

    private func content(_ board: MachineBoard, _ model: MachineModel) -> some View {
        let wide = width > 1350
        let graphHeight: CGFloat = wide ? max(180, (viewHeight - 560) / 2) : 130
        return ScrollView {
            VStack(spacing: 20) {
                if runningFirst { LeftRunningCard(visible: windowVisible) }
                // "Left running" leads while it has rows; the tunnels come after it.
                if runningFirst && store.tunnels.supported { TunnelsCard(visible: windowVisible) }
                SideBySide(rightWidth: 320, threshold: 1040) {
                    LazyVGrid(columns: Array(repeating: GridItem(.flexible(), spacing: 12, alignment: .top), count: 2), spacing: 12) {
                        ForEach(board.graphs) { ResourceGraph(graph: $0, selectedName: board.selectedName, height: graphHeight).equatable() }
                    }
                    Panel("Sessions") {
                        sessions(board, model)
                        if let note = OtherComputers.machineNote(store.sessions) { Text(note).font(.caption).foregroundStyle(.secondary).padding(.top, 6) }
                    }
                    if store.running.supported && store.running.shownRows.isEmpty { LeftRunningCard(visible: windowVisible) }
                    if store.tunnels.supported && !runningFirst { TunnelsCard(visible: windowVisible) }
                    if let docker = model.docker, docker.state == .running { containers(docker, model) }
                } right: {
                    if let id = model.selectedContainerId, let c = model.docker?.containers.first(where: { $0.id == id }) {
                        ContainerDetail(container: c, knownAgents: knownAgents, agentName: agentName, showAgent: { model.selectAgent($0) })
                    } else if let row = board.row(board.selectedId) { selected(row, board) }
                    Panel("This Mac today") { ForEach(board.todayFacts, id: \.name) { FactRow(name: $0.name, value: $0.value) } }
                    if let docker = model.docker { DockerPanel(docker: docker, knownAgents: knownAgents) }
                }
            }.padding(16)
        }
        .onGeometryChange(for: CGSize.self) { $0.size } action: { width = $0.width; viewHeight = $0.height }
    }

    @ViewBuilder private func sessions(_ board: MachineBoard, _ model: MachineModel) -> some View {
        if board.rows.isEmpty {
            Text("No agent is running on this computer. Its load appears here as soon as one starts.").foregroundStyle(.secondary).padding(.vertical, 6)
        } else {
            let top = max(10, board.rows.lazy.flatMap { $0.cpuHistory }.compactMap { $0 }.max() ?? 10)
            let inContainers = model.docker?.state == .running && model.docker?.containers.isEmpty == false
            Table(board.rows, selection: Binding(get: { board.selectedId }, set: { model.selectAgent($0) })) {
                TableColumn("Session") { Text($0.name).lineLimit(1) }.width(min: 100, ideal: 110)
                TableColumn("State") { Text($0.state?.label ?? "Not available").lineLimit(1) }.width(min: 70, ideal: 88)
                TableColumn(model.period == .hour ? "Last hour" : "Last 24 hours") { MiniGraph(values: $0.cpuHistory, top: top) }.width(min: 60, ideal: 70)
                TableColumn("Now") { cell(.cpu, $0.cpu) }.width(min: 34, ideal: 36)
                TableColumn("Memory") { cell(.memory, $0.memory) }.width(min: 52, ideal: 56)
                TableColumn("Disk") { cell(.disk, $0.disk) }.width(min: 56, ideal: 62)
                // Only when Docker runs: for an older Core, or without Docker, there is no sign of containers at all.
                if inContainers {
                    TableColumn("Containers") { r in
                        let n = containerCount(of: r.id, model)
                        Text(n > 0 ? "\(n)" : "–").monospacedDigit()
                    }.width(min: 70, ideal: 74)
                }
                if !narrowSessions {
                    TableColumn("Folder size") { r in Text(r.folderBytes.map(Figures.size) ?? Figures.notAvailable).monospacedDigit().lineLimit(1) }.width(min: 60, ideal: 66)
                }
            }
            .onGeometryChange(for: Bool.self) { TableRoom.isNarrow($0.size.width) } action: { narrowSessions = $0 }
            .scrollContentBackground(.hidden).frame(height: CGFloat(min(board.rows.count, 12)) * 26 + 50)
        }
    }

    private func containerCount(of id: String, _ model: MachineModel) -> Int {
        model.docker?.containers.filter { $0.agentId(knownAgents: knownAgents) == id }.count ?? 0
    }

    private func cell(_ r: MachineResource, _ v: Double?) -> some View { Text(Figures.text(r, v)).monospacedDigit().lineLimit(1) }

    @ViewBuilder private func selected(_ row: MachineRowModel, _ board: MachineBoard) -> some View {
        Panel(title: row.name, trailing: {
            Button("Open Agent") { store.open(agent: row.id) }.controlSize(.small).disabled(store.session(row.id) == nil)
        }) {
            Text(board.effect(of: row)).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true).padding(.bottom, 12)
            HStack(alignment: .top) {
                ForEach(MachineResource.allCases) { r in
                    let gauge = board.gauge(r, row: row)
                    VStack(spacing: 6) {
                        Gauge(value: gauge.fraction ?? 0) { EmptyView() } currentValueLabel: {
                            Text(gauge.fraction.map { "\(Int(($0 * 100).rounded()))%" } ?? "–").monospacedDigit()
                        }
                        .gaugeStyle(.accessoryCircularCapacity).tint(Brand.signalOrange)
                        Text(r.title).font(.callout)
                        Text(gauge.text).font(.caption).foregroundStyle(.secondary).monospacedDigit().lineLimit(1).minimumScaleFactor(0.7)
                    }.frame(maxWidth: .infinity).accessibilityElement(children: .combine)
                }
            }
        }
        let mine = store.machine.docker?.containers.filter { $0.agentId(knownAgents: knownAgents) == row.id } ?? []
        if !mine.isEmpty {
            Panel("Its containers") {
                ForEach(mine) { c in
                    Button { store.machine.selectContainer(c.id) } label: {
                        HStack(spacing: 6) {
                            Image(systemName: c.health.symbol).foregroundStyle(c.health.color).imageScale(.small).accessibilityHidden(true)
                            Text(c.title).lineLimit(1); Spacer()
                            Text([c.load.cpuPercent.map(Figures.percent), c.load.memoryBytes.map { Figures.binary(Double($0)) }].map { $0 ?? "–" }.joined(separator: " · "))
                                .monospacedDigit().foregroundStyle(.secondary)
                            Image(systemName: "chevron.right").foregroundStyle(.tertiary).imageScale(.small).accessibilityHidden(true)
                        }.contentShape(Rectangle())
                    }.buttonStyle(.plain).padding(.vertical, 4).accessibilityHint("Shows this container")
                }
            }
        }
        Panel(title: "Its processes", trailing: {
            if row.processCount > 0 { Text("\(row.processCount) in all").font(.callout).foregroundStyle(.secondary) }
        }) {
            if row.processes.isEmpty { Text("Not available").foregroundStyle(.secondary).padding(.vertical, 4) }
            ForEach(Array(row.processes.enumerated()), id: \.offset) { _, p in
                FactRow(name: p.count > 1 ? "\(p.name) × \(p.count)" : p.name, value: "\(Figures.percent(p.cpuPercent)) · \(Figures.binary(Double(p.memoryBytes)))")
            }
        }
    }
}

/// Tells whether the window can be seen: not minimised, not covered, the app not hidden.
struct WindowVisibility: NSViewRepresentable {
    let changed: (Bool) -> Void

    func makeNSView(context: Context) -> NSView { Anchor(changed) }
    func updateNSView(_ nsView: NSView, context: Context) { (nsView as? Anchor)?.changed = changed }

    private final class ObserverBag: @unchecked Sendable {
        var tokens: [NSObjectProtocol] = []
        func removeAll() { tokens.forEach(NotificationCenter.default.removeObserver); tokens = [] }
        deinit { removeAll() }
    }

    private final class Anchor: NSView {
        var changed: (Bool) -> Void
        private let bag = ObserverBag()
        init(_ changed: @escaping (Bool) -> Void) { self.changed = changed; super.init(frame: .zero) }
        required init?(coder: NSCoder) { nil }
        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            bag.removeAll()
            guard let window else { return }
            let center = NotificationCenter.default
            let names: [(Notification.Name, AnyObject?)] = [
                (NSWindow.didChangeOcclusionStateNotification, window), (NSWindow.didMiniaturizeNotification, window),
                (NSWindow.didDeminiaturizeNotification, window), (NSApplication.didHideNotification, nil), (NSApplication.didUnhideNotification, nil),
            ]
            for (name, object) in names {
                bag.tokens.append(center.addObserver(forName: name, object: object, queue: .main) { [weak self] _ in self?.report() })
            }
            report()
        }
        private func report() {
            MainActor.assumeIsolated {
                let visible = window.map { $0.occlusionState.contains(.visible) && !$0.isMiniaturized } ?? false
                // A snapshot run is a window nobody looks at; it still has to be drawn with data.
                changed((visible && !NSApp.isHidden) || Snapshotter.directory != nil)
            }
        }
    }
}
