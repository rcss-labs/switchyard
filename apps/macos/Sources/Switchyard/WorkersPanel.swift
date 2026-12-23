import SwiftUI
import SwitchyardKit

/// The diagram of who works inside one agent. Core is asked only while this is on screen.
struct WorkersTab: View {
    @Environment(AppStore.self) private var store
    let session: Session

    var body: some View {
        let model = store.workers
        Group {
            switch model.agent == session.id ? model.phase : .loading {
            case .loading: ProgressView().controlSize(.small).frame(maxWidth: .infinity, maxHeight: .infinity)
            case .loaded: WorkersDiagram(model: model).id(session.id)
            case .unsupported: message("Switchyard cannot show the workers of this agent: its logs are missing or in a format it does not know.")
            case .coreTooOld: message("This version of Core does not report workers. Update Switchyard to see them.")
            case .failed(let why): message("The workers could not be read: \(why)")
            }
        }
        .environment(\.finishedTurn, session.isFinishedTurn)
        .task(id: session.id) { await store.workers.watch(session.id) }
    }

    private func message(_ text: String) -> some View {
        Text(text).font(.callout).foregroundStyle(.secondary).multilineTextAlignment(.center)
            .frame(maxWidth: 360).padding(24).frame(maxWidth: .infinity, maxHeight: .infinity)
    }
}

/// Written out, not with `@Entry`: that macro comes with Xcode only, not with the command line tools.
private struct FinishedTurnKey: EnvironmentKey {
    static let defaultValue = false
}

private extension EnvironmentValues {
    /// The agent only finished its turn: its own box waits in teal, with a check mark.
    var finishedTurn: Bool {
        get { self[FinishedTurnKey.self] }
        set { self[FinishedTurnKey.self] = newValue }
    }
}

private struct WorkersDiagram: View {
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    let model: WorkersModel
    /// Set once the owner has moved or zoomed; until then the picture follows the work.
    @State private var moved: WorkersViewport?
    @State private var gestureStart: WorkersViewport?
    /// "Fit" was pressed: everything, however small.
    @State private var showsAll = false

    var body: some View {
        GeometryReader { area in
            let layout = model.layout
            let fit = WorkersViewport.fit(layout, in: area.size)
            let viewport = moved ?? (showsAll ? fit : WorkersViewport.opening(layout, in: area.size))
            let chosen = model.selected.flatMap { id in model.workers.first { $0.id == id } }
            ZStack(alignment: .bottom) {
                picture(layout, viewport)
                    .frame(width: area.size.width, height: area.size.height, alignment: .topLeading)
                    .contentShape(Rectangle())
                    .clipped()
                    // Before the boxes' own click, so that a drag that starts on a box does not open it.
                    .highPriorityGesture(drag(from: viewport))
                    .simultaneousGesture(pinch(from: viewport, fit: fit.scale, size: area.size))
                VStack(alignment: .trailing, spacing: 0) {
                    if chosen == nil {
                        zoomControls(viewport, fit: fit.scale, size: area.size).padding(10)
                    } else if let chosen {
                        WorkerDetails(worker: chosen, detail: model.detail) { model.select(nil) }
                            .frame(height: min(360, area.size.height * 0.55))
                    }
                }
                .frame(maxWidth: .infinity, alignment: .trailing)
            }
            // A picture the owner holds stays in the middle when the panel is filled or the window resized.
            .onChange(of: area.size.width) { old, new in moved = moved?.moved(by: CGSize(width: (new - old) / 2, height: 0)) }
            .animation(reduceMotion || moved != nil ? nil : .easeOut(duration: 0.2), value: layout.boxes.map(\.frame))
        }
    }

    private func picture(_ layout: WorkersLayout, _ viewport: WorkersViewport) -> some View {
        let scale = viewport.scale
        let offset = viewport.offset(for: layout)
        let titles = Dictionary(model.workers.map { ($0.id, $0.title) }, uniquingKeysWith: { a, _ in a })
        let parents = Dictionary(layout.lines.map { ($0.to, $0.from) }, uniquingKeysWith: { a, _ in a })
        func placed(_ rect: CGRect) -> CGRect {
            CGRect(x: rect.minX * scale + offset.x, y: rect.minY * scale + offset.y, width: rect.width * scale, height: rect.height * scale)
        }
        return ZStack(alignment: .topLeading) {
            ForEach([false, true], id: \.self) { running in
                WorkerLines(lines: layout.lines.filter { $0.running == running }.map(\.points), scale: scale, offset: offset)
                    .stroke(running ? Brand.signalOrange : Color(nsColor: .tertiaryLabelColor),
                            style: StrokeStyle(lineWidth: (running ? 2 : 1) * max(scale, 0.6), lineCap: .round, lineJoin: .round))
                    .accessibilityHidden(true)
            }
            ForEach(layout.boxes) { box in
                let frame = placed(box.frame)
                Group {
                    switch box.content {
                    case .worker(let worker):
                        WorkerBox(worker: worker, parent: parents[box.id].flatMap { titles[$0] }, scale: scale, selected: model.selected == worker.id) {
                            model.select(worker.id)
                        }
                    case .finished(let count, let parent):
                        FinishedBox(count: count, parent: titles[parent] ?? "", scale: scale)
                    }
                }
                .frame(width: frame.width, height: frame.height)
                .position(x: frame.midX, y: frame.midY)
            }
            if layout.boxes.count == 1, let main = layout.boxes.first {
                Text("No subagents or background work yet.")
                    .font(.callout).foregroundStyle(.secondary)
                    .position(x: placed(main.frame).midX, y: placed(main.frame).maxY + 28)
            }
        }
    }

    private func drag(from viewport: WorkersViewport) -> some Gesture {
        DragGesture(minimumDistance: 4)
            .onChanged { value in
                let start = gestureStart ?? viewport
                gestureStart = start
                moved = start.moved(by: value.translation)
            }
            .onEnded { _ in gestureStart = nil }
    }

    private func pinch(from viewport: WorkersViewport, fit: CGFloat, size: CGSize) -> some Gesture {
        MagnifyGesture()
            .onChanged { value in
                let start = gestureStart ?? viewport
                gestureStart = start
                moved = start.zoomed(by: value.magnification, around: value.startLocation, fit: fit)
            }
            .onEnded { _ in gestureStart = nil }
    }

    private func zoomControls(_ viewport: WorkersViewport, fit: CGFloat, size: CGSize) -> some View {
        let middle = CGPoint(x: size.width / 2, y: size.height / 2)
        return HStack(spacing: 0) {
            control("Zoom out", symbol: "minus") { moved = viewport.zoomed(by: 0.8, around: middle, fit: fit) }
            Divider().frame(height: 14)
            control("Zoom in", symbol: "plus") { moved = viewport.zoomed(by: 1.25, around: middle, fit: fit) }
            Divider().frame(height: 14)
            Button { moved = nil; showsAll = true } label: {
                Text("Fit").font(.system(size: 12, weight: .medium)).padding(.horizontal, 10).frame(height: 26).contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .help("Show everything")
            .accessibilityLabel("Fit the whole diagram")
        }
        .background(RoundedRectangle(cornerRadius: 7).fill(Color(nsColor: .windowBackgroundColor)))
        .overlay(RoundedRectangle(cornerRadius: 7).strokeBorder(Color(nsColor: .separatorColor)))
    }

    private func control(_ title: String, symbol: String, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Image(systemName: symbol).font(.system(size: 12, weight: .medium)).frame(width: 30, height: 26).contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .help(title)
        .accessibilityLabel(title)
    }
}

/// Right-angled lines with small rounded corners.
private struct WorkerLines: Shape {
    let lines: [[CGPoint]]
    let scale: CGFloat
    let offset: CGPoint

    func path(in rect: CGRect) -> Path {
        var path = Path()
        for line in lines {
            let points = line.map { CGPoint(x: $0.x * scale + offset.x, y: $0.y * scale + offset.y) }
            guard points.count > 1 else { continue }
            path.move(to: points[0])
            for i in 1..<(points.count - 1) {
                let a = points[i - 1], b = points[i], c = points[i + 1]
                let room = min(hypot(b.x - a.x, b.y - a.y), hypot(c.x - b.x, c.y - b.y)) / 2
                path.addArc(tangent1End: b, tangent2End: c, radius: min(6 * scale, room))
            }
            path.addLine(to: points[points.count - 1])
        }
        return path
    }
}

/// The state, told by a shape of its own as well as by its colour.
private struct StateMark: View {
    let worker: Worker
    let size: CGFloat
    @Environment(\.finishedTurn) private var finishedTurn

    var body: some View {
        let (symbol, color, points): (String, Color, CGFloat) = switch worker.state {
        case .running: worker.kind == .command ? ("gearshape.fill", Brand.signalOrange, 11) : ("circle.fill", Brand.signalOrange, 9)
        case .waiting: finishedTurn && worker.kind == .main ? ("checkmark.circle.fill", Brand.teal, 12) : ("questionmark.circle.fill", Brand.signalOrange, 12)
        case .done: ("checkmark", .secondary, 11)
        case .failed: ("xmark.octagon.fill", .red, 12)
        case .stopped: ("stop.circle", .secondary, 12)
        }
        Image(systemName: symbol).font(.system(size: points * size, weight: .bold)).foregroundStyle(color)
            .frame(width: 14 * size, height: 16 * size)
    }
}

private struct WorkerBox: View {
    let worker: Worker
    let parent: String?
    let scale: CGFloat
    let selected: Bool
    let open: () -> Void
    @State private var hovered = false
    @Environment(\.colorScheme) private var colorScheme

    var body: some View {
        let done = worker.state == .done
        let shape = RoundedRectangle(cornerRadius: 8 * scale)
        Button(action: open) {
            HStack(alignment: .top, spacing: 6 * scale) {
                StateMark(worker: worker, size: scale)
                VStack(alignment: .leading, spacing: 1 * scale) {
                    Text(worker.title).font(.system(size: 13 * scale, weight: done ? .regular : .semibold))
                        .foregroundStyle(done ? .secondary : .primary)
                    // Counted here, so the time moves on without asking Core.
                    TimelineView(.periodic(from: .now, by: 1)) { time in
                        Text(WorkerText.subtitle(worker, now: time.date)).monospacedDigit()
                    }
                    .font(.system(size: 11 * scale)).foregroundStyle(.secondary)
                    Text(WorkerText.status(worker)).font(.system(size: 11 * scale))
                        .foregroundStyle(worker.state == .running || worker.state == .waiting ? .primary : .secondary)
                }
                .lineLimit(1)
                .frame(maxWidth: .infinity, alignment: .leading)
            }
            .padding(.horizontal, 9 * scale)
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            // A box stands out from the panel; a finished one steps back and keeps only its outline.
            .background(shape.fill(Color.primary.opacity(hovered ? 0.05 : 0)))
            .background(shape.fill(done ? Color.clear : colorScheme == .dark ? Color.white.opacity(0.07) : Color.white))
            .background(shape.fill(Color(nsColor: .windowBackgroundColor)))
            .overlay(shape.strokeBorder(selected ? Brand.orangeText : Color.primary.opacity(done ? 0.12 : 0.2), lineWidth: selected ? 2 : 1))
            .contentShape(shape)
        }
        .buttonStyle(.plain)
        .onHover { hovered = $0 }
        .help(worker.title)
        .accessibilityLabel(WorkerText.accessibilityLabel(worker, parent: parent))
        .accessibilityHint("Shows the task and the latest steps")
        .accessibilityAddTraits(selected ? .isSelected : [])
    }
}

private struct FinishedBox: View {
    let count: Int
    let parent: String
    let scale: CGFloat

    var body: some View {
        Text("+\(count) finished")
            .font(.system(size: 12 * scale, weight: .medium)).foregroundStyle(.secondary)
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .overlay(RoundedRectangle(cornerRadius: 8 * scale).strokeBorder(Color(nsColor: .tertiaryLabelColor), style: StrokeStyle(lineWidth: 1, dash: [4, 3])))
            .accessibilityElement()
            .accessibilityLabel("\(count) finished workers, started by \(parent)")
    }
}

/// The full task of one box and what it did last.
private struct WorkerDetails: View {
    let worker: Worker
    let detail: WorkerDetail?
    let close: () -> Void
    @State private var wholeTask = false

    var body: some View {
        VStack(spacing: 0) {
            Divider()
            HStack(alignment: .top, spacing: 8) {
                StateMark(worker: worker, size: 1)
                VStack(alignment: .leading, spacing: 2) {
                    Text(worker.title).font(.system(size: 13, weight: .semibold)).lineLimit(3).textSelection(.enabled)
                    TimelineView(.periodic(from: .now, by: 1)) { time in
                        Text([WorkerText.subtitle(worker, now: time.date), worker.role ?? "", WorkerText.word(worker.state)].filter { !$0.isEmpty }.joined(separator: " · "))
                            .monospacedDigit()
                    }
                    .font(.caption).foregroundStyle(.secondary)
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                Button(action: close) {
                    Image(systemName: "xmark").font(.system(size: 11, weight: .semibold)).foregroundStyle(.secondary)
                        .frame(width: 24, height: 24).contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .help("Close details")
                .accessibilityLabel("Close details")
            }
            .padding(.leading, 14).padding(.trailing, 8).padding(.vertical, 8)
            Divider()
            ScrollView {
                VStack(alignment: .leading, spacing: 6) {
                    if let detail { content(detail) } else { ProgressView().controlSize(.small).frame(maxWidth: .infinity) }
                }
                .padding(14).frame(maxWidth: .infinity, alignment: .leading)
            }
        }
        .background(Color(nsColor: .windowBackgroundColor))
        .onChange(of: worker.id) { wholeTask = false }
    }

    @ViewBuilder private func content(_ detail: WorkerDetail) -> some View {
        heading("Task")
        if let task = detail.task, !task.isEmpty {
            Text(task).font(.callout).textSelection(.enabled).lineLimit(wholeTask ? nil : 5).fixedSize(horizontal: false, vertical: true)
            // A long task must not push the steps out of sight.
            if task.count > 320 || task.filter(\.isNewline).count > 4 {
                Button(wholeTask ? "Show less" : "Show the whole task") { wholeTask.toggle() }.buttonStyle(.link).font(.callout)
            }
        } else {
            Text("Not recorded.").font(.callout).foregroundStyle(.secondary)
        }
        heading("Latest steps").padding(.top, 8)
        if detail.steps.isEmpty { Text("None yet.").font(.callout).foregroundStyle(.secondary) }
        ForEach(Array(detail.steps.enumerated()), id: \.offset) { _, step in
            HStack(alignment: .firstTextBaseline, spacing: 10) {
                Text(step.at?.formatted(date: .omitted, time: .standard) ?? "").font(.caption.monospacedDigit()).foregroundStyle(.secondary)
                    .frame(width: 76, alignment: .leading)
                Text(step.text).font(.callout).textSelection(.enabled).frame(maxWidth: .infinity, alignment: .leading)
            }
        }
    }

    private func heading(_ text: String) -> some View {
        Text(text).font(.caption.weight(.semibold)).foregroundStyle(.secondary).accessibilityAddTraits(.isHeader)
    }
}
