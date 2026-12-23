import AppKit
import SwiftUI
import SwitchyardKit

/// Every open question of every agent in one place, answered from the keyboard.
struct QuestionsScreen: View {
    @Environment(AppStore.self) private var store
    @Environment(AppModel.self) private var model
    @State private var focusField = 0

    var body: some View {
        let open = store.openQuestions, active = store.activeQuestion, finished = store.finishedTurns
        ScrollViewReader { scroll in
            ScrollView {
                VStack(alignment: .leading, spacing: 8) {
                    HStack(alignment: .firstTextBaseline) {
                        Text(open.isEmpty ? "Questions" : open.count == 1 ? "1 question for you" : "\(open.count) questions for you")
                            .font(.title2.weight(.semibold)).accessibilityAddTraits(.isHeader)
                        Spacer()
                        if let active, open.count > 1, let place = open.firstIndex(where: { $0.id == active.id }) {
                            Text("\(place + 1) of \(open.count)").font(.callout.monospacedDigit()).foregroundStyle(.secondary)
                        }
                    }
                    .padding(.bottom, 6)
                    if open.isEmpty {
                        Text("Nobody asks you anything.").foregroundStyle(.secondary).padding(.vertical, 24).frame(maxWidth: .infinity)
                    }
                    ForEach(open) { question in
                        if question.id == active?.id {
                            QuestionBox(question: question, isOpen: true, focusField: focusField)
                                .id(question.id)
                                // Its keys work once it has been drawn.
                                .onAppear { DispatchQueue.main.async { store.questionDrawn(question.id) } }
                        } else {
                            QuestionLine(question: question).id(question.id)
                        }
                    }
                    if !open.isEmpty {
                        Text("Y yes, N no, a number picks, T types, ↓ skips, Return opens the next one.")
                            .font(.caption).foregroundStyle(.secondary).padding(.top, 2)
                    }
                    if !finished.isEmpty {
                        Button { store.finishedTurnsShown.toggle() } label: {
                            HStack(spacing: 6) {
                                Image(systemName: "chevron.right").font(.caption.weight(.bold)).rotationEffect(.degrees(store.finishedTurnsShown ? 90 : 0))
                                Text("Finished, your turn").font(.headline)
                                CountBadge(count: finished.count, highlighted: true, tint: Brand.teal)
                            }
                            .foregroundStyle(Brand.tealText)
                            .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        .padding(.top, 18)
                        .accessibilityValue(store.finishedTurnsShown ? "Open" : "Closed")
                        if store.finishedTurnsShown {
                            ForEach(finished) { QuestionBox(question: $0, isOpen: false, focusField: 0) }
                        }
                    }
                }
                .padding(20)
                .frame(maxWidth: 820)
                .frame(maxWidth: .infinity)
            }
            .onChange(of: active?.id) { _, id in if let id { withAnimation(.snappy(duration: 0.2)) { scroll.scrollTo(id) } } }
        }
        .background { QuestionKeys(focusField: { focusField += 1 }) }
        .navigationTitle("Questions")
    }
}

/// Who asks, where and since when.
private struct QuestionMeta: View {
    @Environment(AppStore.self) private var store
    let question: OpenQuestion
    var body: some View {
        // A long name gives way; the key, project and time stay.
        let session = question.session
        HStack(spacing: 5) {
            Text(verbatim: store.title(for: session)).fontWeight(.semibold).lineLimit(1).truncationMode(.tail)
            Text("·")
            Text(verbatim: [store.key(for: session), session.repoPath.map { ($0 as NSString).lastPathComponent }, question.since.relative]
                .compactMap { $0 }.joined(separator: " · "))
                .lineLimit(1).fixedSize()
        }
        .font(.caption)
    }
}

/// The open question, or a finished turn with its field: the dropdown's content under who asks.
private struct QuestionBox: View {
    @Environment(AppStore.self) private var store
    @Environment(AppModel.self) private var model
    let question: OpenQuestion
    let isOpen: Bool
    let focusField: Int

    var body: some View {
        let session = question.session, ask = question.ask
        let palette = AskPalette.of(session)
        let open = { store.open(agent: session.id); store.toggleQuestion() }
        VStack(alignment: .leading, spacing: 6) {
            VStack(alignment: .leading, spacing: 2) {
                HStack(alignment: .firstTextBaseline, spacing: 8) {
                    Text(verbatim: ask.title).font(.headline).fixedSize(horizontal: false, vertical: true)
                    if let place = ask.place { Text(verbatim: place).font(.caption.weight(.semibold).monospacedDigit()).foregroundStyle(palette.accentText) }
                    Spacer(minLength: 8)
                    Button(action: open) { Label("Open agent", systemImage: "arrow.up.right.square").font(.caption.weight(.semibold)) }
                        .buttonStyle(.plain).foregroundStyle(palette.accentText).fixedSize()
                }
                QuestionMeta(question: question).foregroundStyle(palette.quietText)
            }
            .padding(.horizontal, 14).padding(.top, 10)
            QuestionCard(session: session, ask: ask, maxHeight: 320, inline: InlineQuestion(
                focusField: focusField,
                answerable: store.canAnswerHere(question),
                skip: isOpen ? { store.skipQuestion() } : nil,
                open: open,
                takesPress: {
                    guard isOpen else { return true }
                    let event = NSApp.currentEvent
                    return store.takesAnswer(question.id, began: event?.timestamp ?? ProcessInfo.processInfo.systemUptime,
                                             isRepeat: event?.type == .keyDown && event?.isARepeat == true)
                }))
        }
        .foregroundStyle(palette.text)
        .background(palette.fill)
        .overlay(alignment: .leading) { Rectangle().fill(palette.accent).frame(width: 3) }
        .clipShape(RoundedRectangle(cornerRadius: 9))
        .overlay(RoundedRectangle(cornerRadius: 9).strokeBorder(palette.edge))
        .projectBar(session)
    }
}

/// A question that waits its turn: one line.
private struct QuestionLine: View {
    @Environment(AppStore.self) private var store
    let question: OpenQuestion
    @State private var hovered = false

    var body: some View {
        let session = question.session
        Button { store.showQuestion(question.id) } label: {
            HStack(spacing: 12) {
                Text(verbatim: question.ask.summary).font(.callout.weight(.semibold)).lineLimit(1).truncationMode(.tail)
                Spacer(minLength: 0)
                QuestionMeta(question: question).foregroundStyle(.secondary)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.horizontal, 14).padding(.vertical, 7)
            .background(RoundedRectangle(cornerRadius: 9).fill(.quaternary.opacity(hovered ? 1 : 0.6)))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .onHover { hovered = $0 }
        .projectBar(session)
        .accessibilityLabel("\(question.ask.summary), \(store.title(for: session))")
        .help(question.ask.summary)
        .accessibilityHint("Opens this question")
    }
}

/// The screen's keys. In a text field every letter is text.
private struct QuestionKeys: NSViewRepresentable {
    let focusField: () -> Void
    @Environment(AppStore.self) private var store

    func makeNSView(context: Context) -> Keys { Keys() }
    func updateNSView(_ view: Keys, context: Context) { view.store = store; view.focusField = focusField }
    static func dismantleNSView(_ view: Keys, coordinator: ()) { view.remove() }

    final class Keys: NSView {
        var store: AppStore?
        var focusField: () -> Void = {}
        private var monitor: Any?

        override var acceptsFirstResponder: Bool { true }
        override func hitTest(_ point: NSPoint) -> NSView? { nil }
        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            remove()
            guard window != nil else { return }
            monitor = NSEvent.addLocalMonitorForEvents(matching: .keyDown) { [weak self] event in
                guard let self else { return event }
                return MainActor.assumeIsolated { self.take(event) } ? nil : event
            }
        }

        func remove() {
            if let monitor { NSEvent.removeMonitor(monitor) }
            monitor = nil
        }

        private func take(_ event: NSEvent) -> Bool {
            guard let window, event.window === window, window.attachedSheet == nil, let store, !store.jumpShown else { return false }
            if window.firstResponder is NSText {
                // Escape leaves the field, and the letters answer again.
                if event.keyCode == 53 { window.makeFirstResponder(self); return true }
                store.questionTextTyped(at: event.timestamp)
                return false
            }
            // Command-Return is a card's Send; other shortcuts are the menu's.
            let sends = event.modifierFlags.contains(.command) && (event.keyCode == 36 || event.keyCode == 76)
            if sends || event.modifierFlags.isDisjoint(with: [.command, .control, .option]), store.holdsKeyAfterTyping(at: event.timestamp) { return true }
            guard event.modifierFlags.isDisjoint(with: [.command, .control, .option, .shift]) else { return false }
            let key: QuestionKeyPress
            switch event.keyCode {
            case 48: if !event.isARepeat { focusField() }; return true
            case 125: key = .skip
            case 36, 76: key = .enter
            default:
                switch event.charactersIgnoringModifiers?.lowercased() ?? "" {
                case "y": key = .yes
                case "n": key = .no
                case "s": key = .skip
                case "t": if !event.isARepeat { focusField() }; return true
                case let c where c.count == 1 && ("1"..."9").contains(c): key = .digit(Int(c)!)
                default: return false
                }
            }
            store.pressQuestionKey(key, began: event.timestamp, isRepeat: event.isARepeat)
            return true
        }
    }
}
