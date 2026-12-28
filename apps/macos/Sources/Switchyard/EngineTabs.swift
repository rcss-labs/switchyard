import SwiftUI
import SwitchyardKit

/// The engines of an agent, directly above the terminal: a tab for each in the order of first use, and "+".
/// Choosing a tab only looks at it; the terminal of the engine that works goes on as it is.
struct EngineTabBar: View {
    static let height: CGFloat = 32
    @Environment(AppStore.self) private var store
    let session: Session
    @State private var options: (id: String, list: [SwitchOption]) = ("", [])
    /// How often the app came to the front: an engine may have been installed or signed in meanwhile.
    @State private var activations = 0

    var body: some View {
        let engines = store.engineSwitch
        let looked = engines.looked(session)
        let plus = EngineSwitchModel.plus(session, options: options.id == session.id ? options.list : [])
        HStack(spacing: 4) {
            ForEach(EngineSwitchModel.tabs(session), id: \.agent) { tab in
                EngineTabButton(tab: tab, name: engines.name(tab.agent), selected: looked.map { $0 == tab.agent } ?? tab.working,
                                dot: session.state == .waitingOnMe ? AskPalette.of(session).accent : session.state.color,
                                state: session.state == .waitingOnMe ? AgentAsk.shortWords(for: session) : session.state.label) { engines.look(session, at: tab.agent) }
            }
            if !plus.isEmpty { plusMenu(options: plus) }
            Spacer(minLength: 0)
        }
        .padding(.horizontal, 8)
        .frame(maxWidth: .infinity, alignment: .leading)
        // One height in every state: the terminal below never changes its size.
        .frame(height: Self.height)
        .background(Color(nsColor: .windowBackgroundColor))
        .overlay(alignment: .bottom) { Divider() }
        // What Core says of an engine follows from these.
        .task(id: "\(session.id) \(session.agent.rawValue) \(session.engines.count) \(session.state.rawValue) \(session.limitStop != nil) \(store.connection == .connected) \(activations)") {
            let id = session.id
            // Without an answer the menu offers the engines as before, and Core refuses what cannot start.
            guard let list = try? await engines.options(id), !Task.isCancelled else { return }
            options = (id, list)
        }
        .onReceive(NotificationCenter.default.publisher(for: NSApplication.didBecomeActiveNotification)) { _ in activations += 1 }
        .sheet(item: sheet) { SwitchSheetView(sheet: $0) }
    }

    /// The open sheet, when it is for this agent.
    private var sheet: Binding<SwitchSheet?> {
        let engines = store.engineSwitch, id = session.id
        // What closes is the sheet that was shown, not one that was asked for since.
        let shown = engines.sheet?.token
        return Binding(get: { engines.sheet?.sessionId == id ? engines.sheet : nil },
                       set: { if $0 == nil, let shown { engines.dismiss(shown) } })
    }

    private func plusMenu(options: [SwitchOption]) -> some View {
        Menu {
            ContinueWithEngines(session: session, options: options)
        } label: {
            // A label, not a bare image: a menu's button takes its name from here.
            Label("Continue with another engine", systemImage: "plus").labelStyle(.iconOnly)
                .font(.system(size: 12, weight: .semibold)).foregroundStyle(.secondary)
                .frame(width: 26, height: 24).contentShape(Rectangle())
        }
        .menuStyle(.button)
        .buttonStyle(.plain)
        .menuIndicator(.hidden)
        .fixedSize()
        .help("Continue with another engine")
        .accessibilityLabel("Continue with another engine")
    }
}

/// The engines without a tab, as "Continue with …" entries. The same in "+" and in the agent's menu.
struct ContinueWithEngines: View {
    @Environment(AppStore.self) private var store
    let session: Session
    /// What Core says of each engine; before it has answered, every engine without a tab is offered.
    var options: [SwitchOption] = []

    var body: some View {
        ForEach(EngineSwitchModel.plus(session, options: options), id: \.agent) { option in
            Button { store.engineSwitch.ask(session.id, option.agent) } label: {
                Text("Continue with \(store.engineSwitch.name(option.agent))")
                // Why it cannot be chosen, or what to know when it is.
                if let note = option.available ? option.warning : option.reason { Text(verbatim: note) }
            }
            .disabled(!option.available || session.switching != nil)
        }
    }
}

/// The limit of the agent, and under it the engines it can go on with. The options are asked for when the line appears.
struct LimitLine: View {
    @Environment(AppStore.self) private var store
    let session: Session
    let stop: LimitStop
    @State private var options: (id: String, list: [SwitchOption]) = ("", [])

    var body: some View {
        let engines = store.engineSwitch
        let offers = EngineSwitchModel.limitOffers(session, options: options.id == session.id ? options.list : [], now: Date())
        let showsOffers = engines.shows(session) && EngineSwitchModel.offered(session) && session.switching == nil
        TimelineView(.everyMinute) { time in
            VStack(alignment: .leading, spacing: 4) {
                Label(stop.line(now: time.date), systemImage: "gauge.with.needle").font(.callout).foregroundStyle(ItemTone.attention.ink)
                if showsOffers, !offers.isEmpty {
                    HStack(spacing: 10) {
                        ForEach(offers, id: \.agent) { option in
                            Button("Continue with \(engines.name(option.agent))") { engines.ask(session.id, option.agent) }
                                .buttonStyle(SignalButtonStyle(compact: true)).fixedSize()
                            if option.limitReached, let reset = option.resetsAt, reset > time.date {
                                Text(verbatim: "New at \(LimitClock.text(reset, now: time.date))").font(.callout).foregroundStyle(ItemTone.attention.ink)
                            }
                        }
                    }
                    .font(.callout).controlSize(.small)
                }
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading).padding(.horizontal, 12).padding(.bottom, 4)
        .task(id: session.id) {
            let id = session.id
            guard let list = try? await engines.options(id), !Task.isCancelled else { return }
            options = (id, list)
        }
    }
}

/// A switch that is under way: what it waits for, and what the owner can do meanwhile. Other phases only say where it goes.
struct SwitchingBar: View {
    @Environment(AppStore.self) private var store
    let session: Session
    let switching: Switching

    var body: some View {
        let engines = store.engineSwitch
        let working = engines.name(session.agent), new = engines.name(switching.to)
        VStack(alignment: .leading, spacing: 6) {
            switch switching.phase {
            case .finishing:
                HStack(spacing: 8) {
                    Image(systemName: "hourglass").foregroundStyle(ItemTone.attention.ink)
                    Text(verbatim: "\(working) is finishing its task, then \(new) goes on.").fontWeight(.semibold)
                        .accessibilityElement(children: .ignore).accessibilityLabel("\(working) is finishing its task, then \(new) goes on.")
                    Spacer(minLength: 8)
                    Button("Switch now") { Task { _ = await store.run { try await engines.switchTo(session.id, agent: switching.to, when: .now) } } }
                    Button("Stay with \(working)") { Task { _ = await store.run { try await engines.cancel(session.id) } } }
                        .buttonStyle(SignalButtonStyle(compact: true))
                }
            case .asks:
                Text("Not all of the conversation could be read:").fontWeight(.semibold)
                GapList(gaps: switching.gaps)
                HStack(spacing: 8) {
                    Spacer(minLength: 8)
                    Button("Cancel") { Task { _ = await store.run { try await engines.cancel(session.id) } } }
                    Button("Continue anyway") { Task { _ = await store.run { try await engines.switchTo(session.id, agent: switching.to, acceptGaps: true) } } }
                        .buttonStyle(SignalButtonStyle(compact: true))
                }
            case .stopping, .reading, .starting:
                HStack(spacing: 8) {
                    Image(systemName: "arrow.triangle.2.circlepath").foregroundStyle(ItemTone.attention.ink)
                    Text(verbatim: "Switching to \(new)…").fontWeight(.semibold)
                        .accessibilityElement(children: .ignore).accessibilityLabel("Switching to \(new)…")
                }
            }
        }
        .font(.callout).controlSize(.small)
        .padding(.horizontal, 12).padding(.vertical, 6)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Color.orange.opacity(0.14))
        .overlay(alignment: .leading) { Rectangle().fill(Color.orange).frame(width: 3) }
    }
}

private struct EngineTabButton: View {
    let tab: EngineSwitchTab
    let name: String
    let selected: Bool
    /// The colour of the agent's state, shown by the engine that works.
    let dot: Color
    /// The agent's state in words, for the engine that works.
    let state: String
    let action: () -> Void
    @State private var hovered = false

    var body: some View {
        Button(action: action) {
            HStack(spacing: 5) {
                Text(verbatim: tab.paused ? "\(name) · paused" : name)
                    .font(.callout.weight(selected ? .semibold : .regular))
                if tab.working { Circle().fill(dot).frame(width: 7, height: 7) }
            }
            .foregroundStyle(selected ? AnyShapeStyle(Brand.orangeText) : AnyShapeStyle(.secondary))
            .padding(.horizontal, 10).frame(height: 24)
            .background(RoundedRectangle(cornerRadius: 7).fill(selected ? AnyShapeStyle(Brand.signalOrange.opacity(0.16)) : AnyShapeStyle(.quaternary.opacity(hovered ? 1 : 0))))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .onHover { hovered = $0 }
        .accessibilityLabel(tab.working ? name : "\(name), paused")
        .accessibilityValue(tab.working ? state : "")
        .accessibilityAddTraits(selected ? .isSelected : [])
    }
}

/// The conversation of a paused engine, laid over the terminal. It takes no typing.
struct PausedEngineView: View {
    /// Up to here every row is laid out, and the view opens exactly at the last message. Beyond it that takes too long
    /// (0.6 s for 600 messages, 3 s for 3000), and the stack is lazy.
    private static let eager = 300
    @Environment(AppStore.self) private var store
    let session: Session
    let agent: AgentKind
    @State private var read: PausedConversationModel?
    /// The folded commands and output that were opened.
    @State private var opened: Set<UInt32> = []

    private var tab: EngineTab? { session.engines.first { $0.agent == agent } }

    var body: some View {
        GeometryReader { area in
            VStack(spacing: 0) {
                conversation
                Divider()
                bar
            }
            .padding(.trailing, AgentPanel.cardInset(for: store.panel, available: area.size.width, filled: store.panelFilled))
        }
        .background(Color(nsColor: .textBackgroundColor))
        .contentShape(Rectangle())
        // Not the terminal's text cursor, which its view below would ask for.
        .pointerStyle(.default)
        .task(id: tab?.pausedAt) {
            let model = read ?? PausedConversationModel(engines: store.engineSwitch, id: session.id, agent: agent)
            read = model
            await model.load()
        }
        .onChange(of: store.connection == .connected) { _, connected in
            if connected { Task { await read?.connected() } }
        }
    }

    private var conversation: some View {
        ScrollViewReader { proxy in
            ScrollView {
                Group {
                    if (read?.messages.count ?? 0) > Self.eager {
                        LazyVStack(alignment: .leading, spacing: 12) { rows(proxy) }
                    } else {
                        VStack(alignment: .leading, spacing: 12) { rows(proxy) }
                    }
                }
                .padding(16)
                .frame(maxWidth: 860, alignment: .leading).frame(maxWidth: .infinity)
            }
            // The newest is what one comes to read. Only the first page changes the last message.
            .onChange(of: read?.messages.last?.n) { _, last in
                guard let last else { return }
                Task { await Task.yield(); proxy.scrollTo(last, anchor: .bottom) }
            }
        }
    }

    @ViewBuilder private func rows(_ proxy: ScrollViewProxy) -> some View {
        if let read {
            if let problem = read.problem {
                Label(problem, systemImage: "exclamationmark.triangle.fill").font(.callout).foregroundStyle(ItemTone.attention.ink)
            }
            if read.failed { Button("Try again") { Task { await read.load() } } }
            if read.loading { Text("Loading…").font(.callout).foregroundStyle(.secondary) }
            else if read.messages.isEmpty, read.problem == nil { Text("No messages to show.").font(.callout).foregroundStyle(.secondary) }
            if read.earlier { Button("Earlier") { Task { await loadEarlier(proxy) } } }
            ForEach(read.messages) { message in
                MessageRow(message: message, current: false, engine: store.engineSwitch.name(agent), open: folding(message)).id(message.n)
            }
        }
    }

    private var bar: some View {
        TimelineView(.everyMinute) { time in
            HStack(spacing: 8) {
                Image(systemName: "pause.circle").foregroundStyle(.secondary)
                Text(verbatim: "\(store.engineSwitch.name(agent)) is paused.").fontWeight(.semibold)
                if let reset = tab?.limitResetsAt, reset > time.date {
                    Text(verbatim: "New at \(LimitClock.text(reset, now: time.date))").foregroundStyle(ItemTone.attention.ink)
                }
                Spacer(minLength: 8)
                Button("Continue here") { store.engineSwitch.ask(session.id, agent) }
                    .buttonStyle(SignalButtonStyle(compact: true))
                    .disabled(!EngineSwitchModel.offered(session) || session.switching != nil)
            }
        }
        .font(.callout)
        .padding(.horizontal, 12).padding(.vertical, 8)
    }

    private func folding(_ message: ConversationMessage) -> Binding<Bool>? {
        guard message.kind == .command || message.kind == .output else { return nil }
        return Binding(get: { opened.contains(message.n) }, set: { if $0 { opened.insert(message.n) } else { opened.remove(message.n) } })
    }

    private func loadEarlier(_ proxy: ScrollViewProxy) async {
        guard let top = await read?.loadEarlier() else { return }
        // The one that was on top stays there.
        await Task.yield()
        proxy.scrollTo(top, anchor: .top)
    }
}

/// The same for every way to switch: a note for the new engine, and when the old one works, the choice of when.
struct SwitchSheetView: View {
    @Environment(AppStore.self) private var store
    /// What it was opened with; what it holds now is read from the model.
    let sheet: SwitchSheet

    var body: some View {
        let engines = store.engineSwitch
        let now = engines.sheet?.token == sheet.token ? engines.sheet ?? sheet : sheet
        let new = engines.name(now.agent)
        VStack(alignment: .leading, spacing: 12) {
            if let gaps = now.gaps {
                Text("Not all of the conversation could be read:").font(.headline)
                GapList(gaps: gaps).font(.callout)
            } else {
                if now.working, let session = store.session(now.sessionId) {
                    Text(verbatim: "\(engines.name(session.agent)) is working. Switching stops it in the middle of its turn.")
                        .font(.callout).fixedSize(horizontal: false, vertical: true)
                }
                Text(verbatim: "Anything to add for \(new)?").font(.headline)
                TextField("", text: remark, axis: .vertical)
                    .lineLimit(3...8).textFieldStyle(.roundedBorder)
                    .accessibilityLabel("Anything to add for \(new)?")
            }
            if now.saysWhereItGoes {
                Text(verbatim: "The conversation of this agent is given to \(new) and its provider.")
                    .font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            }
            if let problem = now.problem {
                Label(problem, systemImage: "exclamationmark.triangle.fill").font(.callout).foregroundStyle(ItemTone.attention.ink)
                    .fixedSize(horizontal: false, vertical: true)
            }
            HStack {
                if now.sending { ProgressView().controlSize(.small) }
                Spacer()
                Button("Cancel") { engines.dismiss(now.token) }.keyboardShortcut(.cancelAction).disabled(now.sending)
                buttons(now, new: new).disabled(now.sending)
            }
        }
        .padding(20).frame(width: 460)
        .background { SheetPresses(engines: engines) }
        .interactiveDismissDisabled(now.sending)
    }

    @ViewBuilder private func buttons(_ now: SwitchSheet, new: String) -> some View {
        let engines = store.engineSwitch
        if now.gaps != nil {
            Button("Continue anyway") { Task { await engines.continueAnyway(now.token) } }.buttonStyle(SignalButtonStyle())
        } else if now.working {
            // The one that stops nothing is the one Return takes.
            Button("Switch now") { Task { await engines.confirm(now.token, when: .now) } }
            Button("When it has finished") { Task { await engines.confirm(now.token, when: .finished) } }
                .buttonStyle(SignalButtonStyle()).keyboardShortcut(.defaultAction)
        } else {
            Button("Continue with \(new)") { Task { await engines.confirm(now.token) } }
                .buttonStyle(SignalButtonStyle()).keyboardShortcut(.defaultAction)
        }
    }

    private var remark: Binding<String> {
        let engines = store.engineSwitch, id = sheet.token
        return Binding(get: { engines.sheet?.remark ?? "" }, set: { if engines.sheet?.token == id { engines.sheet?.remark = $0 } })
    }
}

/// What could not be read, one line each. A long list scrolls.
private struct GapList: View {
    let gaps: [String]

    var body: some View {
        UpTo(height: 200) {
            ScrollView {
                VStack(alignment: .leading, spacing: 4) {
                    ForEach(Array(gaps.enumerated()), id: \.offset) { Text(verbatim: "• \($0.element)").textSelection(.enabled) }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
            }
            .scrollBounceBehavior(.basedOnSize)
        }
    }
}

/// What is held down on the sheet, as the question card knows it from the window. A sheet has a window of its own.
private struct SheetPresses: NSViewRepresentable {
    let engines: EngineSwitchModel

    func makeNSView(context: Context) -> Watch { Watch(engines: engines) }
    func updateNSView(_ view: Watch, context: Context) {}
    static func dismantleNSView(_ view: Watch, coordinator: ()) { view.stopWatching() }

    final class Watch: NSView {
        private let engines: EngineSwitchModel
        private var monitor: Any?
        init(engines: EngineSwitchModel) { self.engines = engines; super.init(frame: .zero) }
        required init?(coder: NSCoder) { fatalError("init(coder:) is not supported") }
        override func hitTest(_ point: NSPoint) -> NSView? { nil }

        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            stopWatching()
            guard window != nil else { return }
            monitor = NSEvent.addLocalMonitorForEvents(matching: [.leftMouseDown, .leftMouseUp, .keyDown, .keyUp]) { [weak self] event in
                // Monitors run on the main thread.
                nonisolated(unsafe) let seen = event
                MainActor.assumeIsolated { self?.note(seen) }
                return event
            }
        }

        private func note(_ event: NSEvent) {
            guard event.window === window else { return }
            let engines = engines
            switch event.type {
            case .leftMouseDown: engines.held = .init(began: event.timestamp, isRepeat: false)
            case .keyDown: engines.held = .init(began: event.isARepeat ? engines.held?.began ?? event.timestamp : event.timestamp, isRepeat: event.isARepeat)
            // Cleared after the event has reached its button.
            default: DispatchQueue.main.async { engines.held = nil }
            }
        }

        func stopWatching() {
            if let monitor { NSEvent.removeMonitor(monitor) }
            monitor = nil
            engines.held = nil
        }
    }
}
