import SwiftUI
import SwitchyardKit

// The timeline of all agents (docs/api.md, "Timeline"): one bar for each, and when it waited for the owner.
// What is drawn and said is worked out in SwitchyardKit (`TimelinePicture`); this only draws it.

private let nameWidth: CGFloat = 230, rowHeight: CGFloat = 64, barHeight: CGFloat = 24, screen = "timeline"

private let neutral = Brand.dynamic(light: 0xEFEDE8, dark: 0x454642)
// Shades of the text colour: a fixed dark grey is not seen on a dark window.
private let faint = Color.primary.opacity(0.07)
private let band = Color.primary.opacity(0.045)

private func color(_ kind: TimelinePicture.Kind) -> Color {
    switch kind {
    case .worked: Brand.dynamic(light: 0x8DB36B, dark: 0x6B8E4E)
    case .waited: Brand.signalOrange
    case .finished: Brand.dynamic(light: 0xCFE9E4, dark: 0x2B4A46)
    case .failed: Brand.dynamic(light: 0xB3261E, dark: 0xFF8F85)
    case .limit: Brand.dynamic(light: 0x7E22CE, dark: 0xC084FC)
    case .review: Brand.dynamic(light: 0xA9C0DA, dark: 0x4B6480)
    case .quiet: neutral
    }
}

struct AgentTimelineView: View {
    @Environment(AppStore.self) private var store
    @State private var shown = true
    /// The dragged part of the axis. SwiftUI puts it back also when it cancels the drag, with no end.
    @GestureState private var drag: ClosedRange<CGFloat>?
    /// The pixels across a bar; 0 until measured, and nothing is read before.
    @State private var laneWidth: CGFloat = 0
    @FocusState private var focused: Bool

    var body: some View {
        let model = store.timeline
        VStack(alignment: .leading, spacing: 0) {
            head(model).padding(.horizontal, 24).padding(.vertical, 12)
            Divider()
            if let error = model.error {
                Text(verbatim: CopyText.visible(error)).font(.callout).foregroundStyle(ItemTone.bad.ink).padding(.horizontal, 24).padding(.top, 8)
            }
            if model.data != nil {
                GeometryReader { area in board(model, size: area.size) }
                    .padding(.horizontal, 24)
                TimelineDetail()
            } else if model.error == nil {
                ProgressView().frame(maxWidth: .infinity, maxHeight: .infinity)
            } else {
                Spacer()
            }
        }
        // Before there is anything to draw, the width of a bar is worked out from the screen's.
        .background {
            GeometryReader { area in
                Color.clear.onChange(of: area.size.width, initial: true) { _, width in
                    guard laneWidth == 0, width > 48 else { return }
                    let inside = width - 48
                    measured(model, inside < 640 ? inside : inside - nameWidth)
                }
            }
        }
        .navigationTitle("Timeline")
        .background(WindowShown { shown = $0 })
        .task(id: "\(shown) \(store.connection == .connected) \(model.supported) \(laneWidth > 0)") {
            guard shown, laneWidth > 0 else { return }
            while !Task.isCancelled {
                await model.load()
                try? await Task.sleep(for: .seconds(30))
            }
        }
        .onChange(of: drag != nil) { _, on in model.dragging(on) }
        .onDisappear {
            model.dragging(false)
            model.pointerLeft()
        }
    }

    private func measured(_ model: TimelineModel, _ width: CGFloat) {
        laneWidth = max(1, width.rounded(.down))
        model.setWidth(Int(laneWidth))
    }

    private func head(_ model: TimelineModel) -> some View {
        let title = VStack(alignment: .leading, spacing: 2) {
            Text("Timeline").font(.title2.weight(.bold)).accessibilityAddTraits(.isHeader)
            Text("When each agent worked, and when it waited for you").font(.callout).foregroundStyle(.secondary)
        }
        let spans = HStack(spacing: 6) {
            if case .between(let from, let to) = model.span {
                Text(verbatim: "\(LimitClock.text(from, now: Date())) to \(LimitClock.text(to, now: Date()))").font(.callout.weight(.medium)).lineLimit(1)
            }
            ForEach(TimelineSpan.choices, id: \.hours) { choice in
                Button(choice.title) { Task { await model.choose(.hours(choice.hours)) } }
                    .buttonStyle(ChoiceButtonStyle(chosen: model.span == .hours(choice.hours)))
                    .accessibilityAddTraits(model.span == .hours(choice.hours) ? .isSelected : [])
            }
        }
        return ViewThatFits(in: .horizontal) {
            HStack(spacing: 12) {
                title
                Spacer(minLength: 12)
                spans
            }
            VStack(alignment: .leading, spacing: 8) {
                title
                spans
            }
        }
    }

    @ViewBuilder private func board(_ model: TimelineModel, size: CGSize) -> some View {
        // In a narrow window the names stand over their bars.
        let narrow = size.width < 640
        if let picture = model.picture(width: Double(max(1, laneWidth))) {
            VStack(alignment: .leading, spacing: 0) {
                summary(model, picture).padding(.top, 16).padding(.bottom, 12)
                // Over the rows and not among them: a row moved to with the keys is never under it.
                HStack(spacing: 0) {
                    if !narrow { Color.clear.frame(width: nameWidth, height: 1) }
                    labels(model, picture).frame(width: max(1, laneWidth))
                }
                ScrollViewReader { scroll in
                    ScrollView {
                        VStack(alignment: .leading, spacing: 0) {
                            // Measured among the rows: a scroll bar that takes room takes it from them.
                            HStack(spacing: 0) {
                                if !narrow { Color.clear.frame(width: nameWidth, height: 0) }
                                GeometryReader { area in
                                    Color.clear.onChange(of: area.size.width, initial: true) { _, width in measured(model, width) }
                                }
                                .frame(height: 0)
                            }
                            LazyVStack(alignment: .leading, spacing: 0) {
                                ForEach(picture.rows) { row in
                                    line(model, picture, row, narrow: narrow)
                                        .background(focused && model.current == row.id ? Color.accentColor.opacity(0.08) : Color.clear)
                                        .overlay(alignment: .top) { if row.id != picture.rows.first?.id { faint.frame(height: 1) } }
                                }
                                foot(model, picture)
                            }
                        }
                    }
                    // Rows scrolled away from under a resting pointer send no "left". The next move holds again.
                    .onScrollGeometryChange(for: CGFloat.self, of: { $0.contentOffset.y }) { _, _ in model.pointerLeft() }
                    // Up and down choose a row, left and right the parts of its bar.
                    .focusable()
                    .focused($focused)
                    .onMoveCommand { direction in
                        switch direction {
                        case .up: model.move(-1)
                        case .down: model.move(1)
                        case .left: model.step(-1)
                        case .right: model.step(1)
                        @unknown default: break
                        }
                    }
                    .onChange(of: model.current) { _, id in
                        if let id { scroll.scrollTo(id) }
                    }
                }
            }
            .coordinateSpace(.named(screen))
            .overlay { TimelineCard(size: size) }
        }
    }

    private func summary(_ model: TimelineModel, _ picture: TimelinePicture) -> some View {
        let words = VStack(alignment: .leading, spacing: 3) {
            if let sentence = model.sentence { Text(verbatim: sentence).font(.title2.weight(.bold)).accessibilityAddTraits(.isHeader) }
            if let longest = model.longestLine { Text(verbatim: longest).font(.callout).foregroundStyle(.secondary) }
        }
        // The legend takes its own line when it does not fit beside the sentence: no word of it is cut.
        return ViewThatFits(in: .horizontal) {
            HStack(alignment: .top, spacing: 12) {
                words
                Spacer(minLength: 12)
                HStack(spacing: 16) { swatches(picture.legend) }
            }
            VStack(alignment: .leading, spacing: 8) {
                words
                HStack(spacing: 16) { swatches(picture.legend) }
            }
            VStack(alignment: .leading, spacing: 8) {
                words
                HStack(spacing: 16) { swatches(Array(picture.legend.prefix(3))) }
                HStack(spacing: 16) { swatches(Array(picture.legend.dropFirst(3))) }
            }
        }
    }

    private func swatches(_ kinds: [TimelinePicture.Kind]) -> some View {
        ForEach(kinds, id: \.self) { kind in
            HStack(spacing: 6) {
                RoundedRectangle(cornerRadius: 3).fill(color(kind)).frame(width: 12, height: 12)
                Text(kind.word).font(.callout).foregroundStyle(.secondary).fixedSize()
            }
        }
    }

    /// The times over the bars, and the length of each folded one.
    private func labels(_ model: TimelineModel, _ picture: TimelinePicture) -> some View {
        Canvas { context, size in
            for tick in picture.axis.ticks {
                context.draw(Text(tick.label).font(.caption).foregroundStyle(.secondary), at: CGPoint(x: CGFloat(tick.middle), y: size.height / 2), anchor: .center)
            }
            if let drag { context.fill(Path(CGRect(x: drag.lowerBound, y: 0, width: drag.upperBound - drag.lowerBound, height: size.height)), with: .color(.accentColor.opacity(0.25))) }
        }
        .frame(height: 24)
        .overlay {
            GeometryReader { area in
                ZStack(alignment: .leading) {
                    Color.clear.help("Drag across to look at that time only")
                    ForEach(picture.axis.folds, id: \.x) { fold in
                        Color.clear.contentShape(Rectangle()).frame(width: CGFloat(fold.width)).help(fold.help).offset(x: CGFloat(fold.x))
                    }
                }
                // Over the breaks too: a drag may begin on one.
                .contentShape(Rectangle())
                .gesture(choosing(model, picture.axis))
            }
        }
        .accessibilityHidden(true)
    }

    private func choosing(_ model: TimelineModel, _ axis: TimelinePicture.Axis) -> some Gesture {
        func part(_ value: DragGesture.Value) -> ClosedRange<CGFloat> {
            let a = min(max(0, value.startLocation.x), CGFloat(axis.width)), b = min(max(0, value.location.x), CGFloat(axis.width))
            return min(a, b)...max(a, b)
        }
        return DragGesture(minimumDistance: 6)
            .updating($drag) { value, state, _ in state = part(value) }
            .onEnded { value in
                let chosen = part(value)
                // Before the zoom, so that a reading held meanwhile does not come after it.
                model.dragging(false)
                guard chosen.upperBound - chosen.lowerBound >= 6 else { return }
                let from = axis.date(Double(chosen.lowerBound)), to = axis.date(Double(chosen.upperBound))
                Task { await model.zoom(from, to) }
            }
    }

    private func line(_ model: TimelineModel, _ picture: TimelinePicture, _ row: TimelinePicture.Row, narrow: Bool) -> some View {
        let name = model.name(of: row.id)
        let exists = store.session(row.id) != nil
        // The part chosen with the keys or a VoiceOver step, else the longest few waits.
        let chosen = model.selected.flatMap { $0.sessionId == row.id ? row.words($0.segment) : nil }
        let waits = row.segments.filter { $0.kind == .waited }.sorted { $0.seconds > $1.seconds }.prefix(3)
        let words = Text(verbatim: name).font(.body.weight(.semibold)).foregroundStyle(row.removed ? Color.secondary : Color.primary)
            .lineLimit(1).truncationMode(.tail)
        let title = Group {
            if exists {
                Button { store.open(agent: row.id) } label: { words }.buttonStyle(.plain)
            } else {
                words
            }
        }
        .help(name)
        let second = Text(verbatim: row.secondLine).font(.callout).lineLimit(1)
            .foregroundStyle(row.waitedSeconds > 0 ? Brand.orangeText : Color.secondary)
        return Group {
            if narrow {
                VStack(alignment: .leading, spacing: 0) {
                    HStack(spacing: 8) {
                        title
                        second
                    }
                    .frame(height: 24)
                    bar(model, picture, row).frame(height: rowHeight - 24)
                }
            } else {
                HStack(spacing: 0) {
                    VStack(alignment: .leading, spacing: 3) {
                        title
                        second
                    }
                    .padding(.trailing, 12)
                    .frame(width: nameWidth, alignment: .leading)
                    bar(model, picture, row)
                }
            }
        }
        .frame(height: rowHeight)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(row.spoken(name))
        .accessibilityValue(chosen ?? waits.map { row.words($0) }.joined(separator: ", "))
        .accessibilityAdjustableAction { direction in
            switch direction {
            case .increment: model.step(1, in: row.id)
            case .decrement: model.step(-1, in: row.id)
            @unknown default: break
            }
        }
        .accessibilityActions {
            if exists { Button("Open \(name)") { store.open(agent: row.id) } }
        }
    }

    private func bar(_ model: TimelineModel, _ picture: TimelinePicture, _ row: TimelinePicture.Row) -> some View {
        var outline: ClosedRange<Double>?
        if let selected = model.selected, selected.sessionId == row.id { outline = row.outline(of: selected.segment, on: picture.axis) }
        return Canvas { context, size in
            func rect(_ x0: Double, _ x1: Double, _ height: CGFloat) -> CGRect {
                CGRect(x: CGFloat(x0), y: (size.height - height) / 2, width: max(1, CGFloat(x1 - x0)), height: height)
            }
            for tick in picture.axis.ticks where tick.kind == .time { context.fill(Path(rect(tick.x, tick.x + 1, size.height)), with: .color(faint)) }
            for fold in picture.axis.folds { context.fill(Path(rect(fold.x, fold.x + fold.width, size.height)), with: .color(band)) }
            if row.before == nil {
                var inside = context
                inside.opacity = row.removed ? 0.6 : 1
                let whole = rect(row.x0, row.x1, barHeight)
                inside.clip(to: Path(roundedRect: whole, cornerRadius: 6))
                inside.fill(Path(whole), with: .color(neutral))
                // Waits last: none is covered by its neighbour.
                for part in row.parts.filter({ $0.kind != .waited }) + row.parts.filter({ $0.kind == .waited }) {
                    inside.fill(Path(rect(part.x0, part.x1, barHeight)), with: .color(color(part.kind)))
                }
            }
            if let outline { context.stroke(Path(rect(outline.lowerBound, outline.upperBound, barHeight)), with: .color(.primary), lineWidth: 1.5) }
            if let drag { context.fill(Path(CGRect(x: drag.lowerBound, y: 0, width: drag.upperBound - drag.lowerBound, height: size.height)), with: .color(.accentColor.opacity(0.2))) }
        }
        .overlay {
            GeometryReader { area in
                Color.clear.contentShape(Rectangle())
                    .onContinuousHover { phase in
                        switch phase {
                        case .active(let point):
                            let origin = area.frame(in: .named(screen)).origin
                            // Beside the bar nothing is said, save for a break, and the reading still waits.
                            let onBreak = picture.axis.folds.contains { Double(point.x) >= $0.x && Double(point.x) <= $0.x + $0.width }
                            let x = onBreak || abs(point.y - area.size.height / 2) <= barHeight / 2 + 4 ? Double(point.x) : -.infinity
                            model.point(row, x: x, atX: Double(origin.x + point.x), atY: Double(origin.y + point.y))
                        case .ended:
                            model.pointerLeft()
                        }
                    }
                    .gesture(choosing(model, picture.axis))
                    .onTapGesture { point in
                        focused = true
                        model.click(row, x: Double(point.x))
                    }
            }
        }
    }

    /// Under the rows: the short ones, that there is nothing, and the one quiet line.
    private func foot(_ model: TimelineModel, _ picture: TimelinePicture) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            if let short = picture.shortLine {
                HStack(spacing: 16) {
                    Text(verbatim: short).foregroundStyle(.secondary)
                    Button(model.showShort ? "Hide" : "Show") { model.showShort.toggle() }.buttonStyle(.link)
                }
            }
            if picture.rows.isEmpty && picture.shortLine == nil { Text("No agent was there in this time.").foregroundStyle(.secondary) }
            if let note = model.note { Text(verbatim: note).font(.caption).foregroundStyle(.secondary) }
        }
        .font(.callout)
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.vertical, 16)
    }
}

/// What is under the pointer, beside it: it lies over the rows, so nothing moves.
private struct TimelineCard: View {
    let size: CGSize
    @Environment(AppStore.self) var store

    var body: some View {
        if let under = store.timeline.under {
            // Low on the screen it goes above the pointer.
            let below = CGFloat(under.y) < size.height - 140
            Text(verbatim: under.text).font(.callout)
                .fixedSize(horizontal: false, vertical: true)
                .padding(8)
                .background(RoundedRectangle(cornerRadius: 6).fill(.background).shadow(radius: 4))
                .frame(width: 320, alignment: .leading)
                .offset(x: min(max(0, CGFloat(under.x) - 20), max(0, size.width - 320)), y: below ? CGFloat(under.y) + 18 : CGFloat(under.y) - size.height - 14)
                .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: below ? .topLeading : .bottomLeading)
                .allowsHitTesting(false)
                .accessibilityHidden(true)
        }
    }
}

/// What was clicked, kept under the rows.
private struct TimelineDetail: View {
    @Environment(AppStore.self) private var store

    var body: some View {
        let model = store.timeline
        if let selected = model.selected, let text = model.selectedText {
            Divider()
            HStack(alignment: .top, spacing: 12) {
                Text(verbatim: text).font(.callout).lineLimit(7).textSelection(.enabled).help(text)
                    .frame(maxWidth: .infinity, alignment: .leading)
                if store.session(selected.sessionId) != nil {
                    Button("Open the agent") { store.open(agent: selected.sessionId) }.accessibilityLabel("Open \(model.name(of: selected.sessionId))")
                } else {
                    Text("This agent was removed.").font(.caption).foregroundStyle(.secondary)
                }
                Button("Close") { model.selected = nil }
            }
            .padding(.horizontal, 24).padding(.vertical, 10)
        }
    }
}
