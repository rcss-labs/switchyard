import SwiftUI
import SwitchyardKit

// The timeline of all agents (docs/api.md, "Timeline"): when they waited for the owner, and for how long.

private let nameWidth: CGFloat = 170, sumsWidth: CGFloat = 132

private func color(_ kind: PieceKind) -> Color {
    switch kind {
    case .waited: Brand.signalOrange
    case .yourTurn: Brand.teal
    case .worked: Color.blue.opacity(0.55)
    case .review: Color.purple.opacity(0.55)
    case .limit: Color.yellow.opacity(0.8)
    case .failed: Color.red
    case .ended: Color.secondary.opacity(0.18)
    case .mixed: Color.secondary.opacity(0.45)
    case .unknown: Color.secondary.opacity(0.3)
    }
}

/// Where a time lies across a width.
private struct Axis {
    let from: Date, to: Date, width: CGFloat
    func x(_ date: Date) -> CGFloat { CGFloat(date.timeIntervalSince(from) / max(1, to.timeIntervalSince(from))) * width }
    func date(_ x: CGFloat) -> Date { from.addingTimeInterval(TimeInterval(min(max(0, x), width) / max(1, width)) * to.timeIntervalSince(from)) }
}

private func hatch(_ context: GraphicsContext, _ rect: CGRect) {
    var clipped = context
    clipped.clip(to: Path(rect))
    var path = Path()
    var x = rect.minX - rect.height
    while x < rect.maxX {
        path.move(to: CGPoint(x: x, y: rect.maxY))
        path.addLine(to: CGPoint(x: x + rect.height, y: rect.minY))
        x += 6
    }
    clipped.stroke(path, with: .color(.secondary.opacity(0.45)), lineWidth: 1)
}

struct AgentTimelineView: View {
    @Environment(AppStore.self) private var store
    @State private var shown = true
    @State private var drag: ClosedRange<CGFloat>?

    var body: some View {
        let model = store.timeline
        VStack(alignment: .leading, spacing: 8) {
            head(model)
            if let error = model.error { Text(verbatim: CopyText.visible(error)).font(.callout).foregroundStyle(ItemTone.bad.ink) }
            if let data = model.data {
                board(model, data)
            } else if model.error == nil {
                ProgressView().frame(maxWidth: .infinity, maxHeight: .infinity)
            } else {
                Spacer()
            }
        }
        .padding([.horizontal, .top], 16)
        .navigationTitle("Timeline")
        .background(WindowShown { shown = $0 })
        .task(id: "\(shown) \(store.connection == .connected) \(model.supported)") {
            guard shown else { return }
            while !Task.isCancelled {
                await model.load()
                try? await Task.sleep(for: .seconds(30))
            }
        }
        .onDisappear { model.pointerLeft() }
    }

    private func head(_ model: TimelineModel) -> some View {
        @Bindable var model = model
        return HStack(spacing: 10) {
            ForEach(TimelineSpan.choices, id: \.hours) { choice in
                Button(choice.title) { Task { await model.choose(.hours(choice.hours)) } }
                    .buttonStyle(ChoiceButtonStyle(chosen: model.span == .hours(choice.hours)))
                    .accessibilityAddTraits(model.span == .hours(choice.hours) ? .isSelected : [])
            }
            if case .between(let from, let to) = model.span {
                Text(verbatim: "\(LimitClock.text(from, now: Date())) to \(LimitClock.text(to, now: Date()))").font(.callout.weight(.medium)).lineLimit(1)
            }
            Spacer(minLength: 8)
            Toggle("Only agents that waited for you", isOn: $model.onlyWaited).toggleStyle(ChoiceToggleStyle())
        }
    }

    @ViewBuilder private func board(_ model: TimelineModel, _ data: Timeline) -> some View {
        if let sentence = model.sentence {
            Text(verbatim: CopyText.visible(sentence)).font(.title3.weight(.semibold)).accessibilityAddTraits(.isHeader).help(model.sentenceHelp ?? "")
        }
        TimelineDetail()
        legend
        HStack(spacing: 8) {
            Text("At once").font(.caption).foregroundStyle(.secondary).frame(width: nameWidth, alignment: .leading)
            VStack(spacing: 2) {
                strip(model, data)
                ticks(data)
            }
            Color.clear.frame(width: sumsWidth, height: 1)
        }
        let lanes = model.lanes
        ScrollView {
            LazyVStack(spacing: 4) {
                ForEach(lanes) { lane in row(model, data, lane) }
                if lanes.isEmpty {
                    Text(model.onlyWaited ? "No agent waited for you in this span." : "No agent was active in this span.")
                        .foregroundStyle(.secondary).padding(.top, 12)
                }
                VStack(alignment: .leading, spacing: 3) {
                    if let more = data.moreLanes, more > 0 { Text(more == 1 ? "1 less busy agent is not shown." : "\(more) less busy agents are not shown.") }
                    ForEach(data.notes ?? [], id: \.self) { Text(verbatim: CopyText.visible($0)) }
                    if let since = data.statesSince { Text(verbatim: "Recorded since \(since.formatted(date: .abbreviated, time: .omitted)).") }
                    Text(verbatim: data.detailsSince.map { "Details since \($0.formatted(date: .abbreviated, time: .omitted))." } ?? "No details are recorded yet.")
                }
                .font(.caption).foregroundStyle(.secondary).frame(maxWidth: .infinity, alignment: .leading).padding(.vertical, 8)
            }
        }
        // Lanes scrolled away from under a resting pointer send no "left". The next move holds again.
        .onScrollGeometryChange(for: CGFloat.self, of: { $0.contentOffset.y }) { _, _ in model.pointerLeft() }
    }

    /// One row, or two in a narrow window: no name is cut.
    private var legend: some View {
        ViewThatFits(in: .horizontal) {
            HStack(spacing: 14) {
                swatches([.waited, .yourTurn, .worked, .review, .limit, .failed, .ended])
                notRecordedSwatch
            }
            VStack(alignment: .leading, spacing: 4) {
                HStack(spacing: 14) { swatches([.waited, .yourTurn, .worked, .review]) }
                HStack(spacing: 14) {
                    swatches([.limit, .failed, .ended])
                    notRecordedSwatch
                }
            }
        }
        .font(.caption).foregroundStyle(.secondary).lineLimit(1)
    }

    private func swatches(_ kinds: [PieceKind]) -> some View {
        ForEach(kinds, id: \.self) { kind in
            HStack(spacing: 5) {
                RoundedRectangle(cornerRadius: 2).fill(color(kind)).frame(width: 12, height: 9)
                Text(kind.word)
            }
        }
    }

    private var notRecordedSwatch: some View {
        HStack(spacing: 5) {
            Canvas { context, size in hatch(context, CGRect(origin: .zero, size: size)) }.frame(width: 12, height: 9)
            Text("not recorded")
        }
    }

    private func strip(_ model: TimelineModel, _ data: Timeline) -> some View {
        Canvas { context, size in
            let axis = Axis(from: data.from, to: data.to, width: size.width)
            let top = CGFloat(max(1, data.atOnce.map { $0.working + $0.waiting }.max() ?? 1))
            for gap in data.notRecorded { hatch(context, CGRect(x: axis.x(gap.from), y: 0, width: axis.x(gap.to) - axis.x(gap.from), height: size.height)) }
            for (i, moment) in data.atOnce.enumerated() {
                let from = axis.x(moment.at), to = axis.x(i + 1 < data.atOnce.count ? data.atOnce[i + 1].at : data.to)
                let waiting = CGFloat(moment.waiting) / top * size.height, working = CGFloat(moment.working) / top * size.height
                context.fill(Path(CGRect(x: from, y: size.height - waiting, width: max(0, to - from), height: waiting)), with: .color(color(.waited)))
                context.fill(Path(CGRect(x: from, y: size.height - waiting - working, width: max(0, to - from), height: working)), with: .color(color(.worked)))
            }
            if let drag { context.fill(Path(CGRect(x: drag.lowerBound, y: 0, width: drag.upperBound - drag.lowerBound, height: size.height)), with: .color(.accentColor.opacity(0.25))) }
        }
        .frame(height: 40)
        .background(Color.primary.opacity(0.04))
        .overlay {
            GeometryReader { area in
                Color.clear.contentShape(Rectangle())
                    .gesture(choosing(model, data, width: area.size.width))
                    .onChange(of: area.size.width, initial: true) { _, width in model.width = max(1, Int(width)) }
            }
        }
        .help("Drag across to look at that time only")
        .accessibilityLabel("How many agents worked and waited for you over time")
    }

    private func choosing(_ model: TimelineModel, _ data: Timeline, width: CGFloat) -> some Gesture {
        DragGesture(minimumDistance: 6)
            .onChanged { value in
                let a = min(max(0, value.startLocation.x), width), b = min(max(0, value.location.x), width)
                drag = min(a, b)...max(a, b)
            }
            .onEnded { _ in
                guard let drag, drag.upperBound - drag.lowerBound >= 6 else { return self.drag = nil }
                let axis = Axis(from: data.from, to: data.to, width: width)
                self.drag = nil
                Task { await model.choose(.between(axis.date(drag.lowerBound), axis.date(drag.upperBound))) }
            }
    }

    private func ticks(_ data: Timeline) -> some View {
        let long = data.to.timeIntervalSince(data.from) > 2 * 86400
        return GeometryReader { area in
            let count = max(2, Int(area.size.width / 110))
            let axis = Axis(from: data.from, to: data.to, width: area.size.width)
            ForEach(0..<count, id: \.self) { i in
                let x = area.size.width * CGFloat(i) / CGFloat(count)
                Text(axis.date(x), format: long ? .dateTime.day().month(.abbreviated) : .dateTime.hour().minute())
                    .font(.caption2).foregroundStyle(.secondary).fixedSize()
                    .offset(x: x)
            }
        }
        .frame(height: 13)
        .accessibilityHidden(true)
    }

    private func row(_ model: TimelineModel, _ data: Timeline, _ lane: TimelineLane) -> some View {
        let name = model.name(of: lane.sessionId)
        // The longest few: each is put into words, for every lane that is drawn.
        let waits = lane.pieces.filter { $0.kind == .waited }.sorted { $0.to.timeIntervalSince($0.from) > $1.to.timeIntervalSince($1.from) }.prefix(3)
        return HStack(spacing: 8) {
            VStack(alignment: .leading, spacing: 0) {
                Text(verbatim: CopyText.visible(name)).font(.callout.weight(.medium)).lineLimit(1).truncationMode(.tail)
                Text(verbatim: [lane.project, lane.host.map { "on \($0)" }, lane.removed == true ? "removed" : nil]
                    .compactMap { $0 }.map(CopyText.visible).joined(separator: " · "))
                    .font(.caption2).foregroundStyle(.secondary).lineLimit(1)
            }
            .frame(width: nameWidth, alignment: .leading)
            .help(CopyText.visible(name))
            lanePieces(model, data, lane)
            VStack(alignment: .trailing, spacing: 0) {
                Text(lane.waitedSeconds > 0 ? "waited \(TimelineWords.duration(lane.waitedSeconds))" : "did not wait")
                    .font(.callout.weight(lane.waitedSeconds > 0 ? .bold : .regular))
                    .foregroundStyle(lane.waitedSeconds > 0 ? Brand.orangeText : Color.secondary)
                if lane.yourTurnSeconds > 0 {
                    Text("your turn \(TimelineWords.duration(lane.yourTurnSeconds))").font(.caption2).foregroundStyle(Brand.tealText)
                }
                Text("worked \(TimelineWords.duration(lane.workedSeconds))").font(.caption2).foregroundStyle(.secondary)
            }
            .lineLimit(1).monospacedDigit().frame(width: sumsWidth, alignment: .trailing)
        }
        .opacity(lane.removed == true ? 0.55 : 1)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("\(name): waited for you \(TimelineWords.duration(lane.waitedSeconds)), your turn \(TimelineWords.duration(lane.yourTurnSeconds)), worked \(TimelineWords.duration(lane.workedSeconds))")
        .accessibilityValue(waits.map { piece in
            "waited from \(LimitClock.text(piece.from, now: Date())) to \(LimitClock.text(piece.to, now: Date()))" + (piece.reasonWords.map { ": \($0)" } ?? "")
        }.joined(separator: ", "))
        .accessibilityAction(named: "Open \(name)") { if store.session(lane.sessionId) != nil { store.open(agent: lane.sessionId) } }
    }

    private func lanePieces(_ model: TimelineModel, _ data: Timeline, _ lane: TimelineLane) -> some View {
        let selected = model.selected?.sessionId == lane.sessionId ? model.selected?.piece : nil
        return Canvas { context, size in
            let axis = Axis(from: data.from, to: data.to, width: size.width)
            func rect(_ from: Date, _ to: Date, inset: CGFloat) -> CGRect {
                CGRect(x: axis.x(from), y: inset, width: max(1, axis.x(to) - axis.x(from)), height: size.height - 2 * inset)
            }
            for gap in data.notRecorded { hatch(context, rect(gap.from, gap.to, inset: 4)) }
            var areas: [PieceKind: Path] = [:]
            var long: [(TimelinePiece, CGRect)] = []
            for piece in lane.pieces {
                // A wait stands out: it fills the lane.
                let area = rect(piece.from, piece.to, inset: piece.kind == .waited ? 1 : 7)
                areas[piece.kind, default: Path()].addRect(area)
                if piece.kind == .waited, area.width > 54 { long.append((piece, area)) }
            }
            // Waits last: a short one is never covered by the minimum width of its neighbour.
            for kind in PieceKind.allCases.sorted(by: { $1 == .waited && $0 != .waited }) {
                if let path = areas[kind] { context.fill(path, with: .color(color(kind))) }
            }
            for (piece, area) in long {
                context.draw(Text(TimelineWords.duration(Int(piece.to.timeIntervalSince(piece.from)))).font(.caption2.weight(.bold)).foregroundStyle(.black),
                             at: CGPoint(x: area.midX, y: area.midY))
            }
            if let selected { context.stroke(Path(rect(selected.from, selected.to, inset: selected.kind == .waited ? 1 : 7)), with: .color(.primary), lineWidth: 1.5) }
            var under = Path(), dots = Path(), failed = Path(), merged = Path()
            for mark in lane.marks {
                let x = axis.x(mark.at)
                if mark.kind == "subagent" {
                    under.addRect(CGRect(x: x, y: size.height - 3, width: max(2, axis.x(mark.end ?? mark.at) - x), height: 2))
                    continue
                }
                let dot = CGRect(x: x - 2.5, y: 0, width: 5, height: 5)
                if mark.kind == "checks_failed" { failed.addEllipse(in: dot) }
                else if mark.kind == "merged" { merged.addEllipse(in: dot) }
                else { dots.addEllipse(in: dot) }
            }
            context.fill(under, with: .color(.primary.opacity(0.55)))
            context.fill(dots, with: .color(.primary.opacity(0.7)))
            context.fill(failed, with: .color(.red))
            context.fill(merged, with: .color(.purple))
            if let drag { context.fill(Path(CGRect(x: drag.lowerBound, y: 0, width: drag.upperBound - drag.lowerBound, height: size.height)), with: .color(.accentColor.opacity(0.2))) }
        }
        .frame(height: 26)
        .background(Color.primary.opacity(0.04))
        .overlay {
            GeometryReader { area in
                let axis = Axis(from: data.from, to: data.to, width: area.size.width)
                Color.clear.contentShape(Rectangle())
                    .onContinuousHover { phase in
                        switch phase {
                        case .active(let point):
                            model.point(lane, at: axis.date(point.x), slack: data.to.timeIntervalSince(data.from) / Double(max(1, area.size.width)) * 4)
                        case .ended:
                            model.pointerLeft()
                        }
                    }
                    .gesture(choosing(model, data, width: area.size.width))
                    .onTapGesture { point in
                        let hit = TimelineModel.hit(lane, at: axis.date(point.x), slack: 0)
                        model.selected = hit.piece.map { .init(sessionId: lane.sessionId, piece: $0) }
                        model.pointerLeft()
                    }
            }
        }
    }
}

@MainActor private func words(_ model: TimelineModel, _ id: String, _ piece: TimelinePiece?, marks: [TimelineMark]) -> String {
    var parts = [model.name(of: id)]
    if let piece {
        parts.append(piece.reasonWords.map { "\(piece.kind.word): \($0)" } ?? piece.kind.word)
        parts.append("\(LimitClock.text(piece.from, now: Date())) to \(LimitClock.text(piece.to, now: Date())), \(TimelineWords.duration(Int(piece.to.timeIntervalSince(piece.from))))")
        if let step = piece.step { parts.append("step: \(step)") }
    }
    parts += marks.prefix(4).map { $0.words(now: Date()) }
    return parts.joined(separator: " · ")
}

/// What is under the pointer, or what was clicked. Always of the same height: nothing moves when the pointer moves.
private struct TimelineDetail: View {
    @Environment(AppStore.self) private var store

    var body: some View {
        let model = store.timeline, under = model.under, selected = model.selected
        let text = under.map { words(model, $0.sessionId, $0.piece, marks: $0.marks) }
            ?? selected.map { words(model, $0.sessionId, $0.piece, marks: []) } ?? "Point at a lane to see what happened; click a piece to keep it here."
        HStack(spacing: 10) {
            Text(verbatim: CopyText.visible(text)).font(.callout).lineLimit(2).help(CopyText.visible(text))
                .foregroundStyle(under == nil && selected == nil ? .secondary : .primary)
                .frame(maxWidth: .infinity, alignment: .leading)
            if under == nil, let selected {
                if store.session(selected.sessionId) != nil {
                    Button("Open the agent") { store.open(agent: selected.sessionId) }.accessibilityLabel("Open \(model.name(of: selected.sessionId))")
                } else {
                    Text("This agent was removed.").font(.caption).foregroundStyle(.secondary)
                }
            }
        }
        .frame(height: 36)
    }
}
