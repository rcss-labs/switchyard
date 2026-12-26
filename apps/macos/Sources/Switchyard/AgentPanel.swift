import SwiftUI
import SwitchyardKit

/// The thin strip on the right of the terminal: one icon for each panel.
struct AgentPanelStrip: View {
    static let width: CGFloat = 40
    @Environment(AppStore.self) private var store
    let session: Session

    var body: some View {
        VStack(spacing: 6) {
            ForEach(AgentPanel.allCases.filter { store.offers($0, session) }) { PanelIcon(panel: $0, needsOwner: $0 == .pull && store.pullNeedsOwner(session.id)) }
            Spacer(minLength: 0)
        }
        .padding(.vertical, 8)
        .frame(width: Self.width)
        .frame(maxHeight: .infinity)
        .background(Color(nsColor: .windowBackgroundColor))
        .overlay(alignment: .leading) { Hairline() }
    }
}

private struct PanelIcon: View {
    @Environment(AppStore.self) private var store
    let panel: AgentPanel
    var needsOwner = false
    @State private var hovered = false

    var body: some View {
        let open = store.panel == panel
        Button { store.toggle(panel) } label: {
            Image(systemName: panel.symbol)
                .font(.system(size: 15, weight: open ? .semibold : .regular))
                .foregroundStyle(open ? AnyShapeStyle(Brand.orangeText) : AnyShapeStyle(.secondary))
                .frame(width: 30, height: 30)
                .background(RoundedRectangle(cornerRadius: 7).fill(open ? AnyShapeStyle(Brand.signalOrange.opacity(0.16)) : AnyShapeStyle(.quaternary.opacity(hovered ? 1 : 0))))
                .overlay(alignment: .topTrailing) {
                    if needsOwner { Circle().fill(Brand.signalOrange).frame(width: 7, height: 7).padding(3) }
                }
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .onHover { hovered = $0 }
        .help(needsOwner ? "\(panel.title): it needs you" : panel.title)
        .accessibilityLabel(needsOwner ? "\(panel.title), needs you" : panel.title)
        .accessibilityAddTraits(open ? .isSelected : [])
    }
}

/// The open panel, laid over the right side of the terminal area: it covers the terminal and never pushes it.
struct AgentPanelOverlay: View {
    @Environment(AppStore.self) private var store
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    let session: Session

    var body: some View {
        GeometryReader { area in
            ZStack(alignment: .trailing) {
                if let panel = store.panel {
                    PanelCard(session: session, panel: panel, available: area.size.width)
                        .frame(width: AgentPanel.width(for: panel, available: area.size.width, filled: store.panelFilled))
                        .transition(.move(edge: .trailing))
                }
            }
            .frame(width: area.size.width, height: area.size.height, alignment: .trailing)
            // Sliding in, it comes out from behind the strip, and its shadow stays off the rows above.
            .clipped()
            .animation(reduceMotion ? nil : .snappy(duration: 0.22), value: store.panel)
            .animation(reduceMotion ? nil : .snappy(duration: 0.22), value: store.panelFilled)
        }
    }
}

private struct PanelCard: View {
    @Environment(AppStore.self) private var store
    @Environment(\.colorScheme) private var colorScheme
    let session: Session
    let panel: AgentPanel
    /// The width of the terminal area.
    let available: CGFloat

    var body: some View {
        VStack(spacing: 0) {
            HStack(spacing: 8) {
                Text(panel.title).font(.headline).accessibilityAddTraits(.isHeader)
                Spacer(minLength: 8)
                // Only where there is something left to fill.
                if panel == .workers, available > AgentPanel.width(for: panel, available: available) {
                    let title = store.panelFilled ? "Back to the side" : "Fill the terminal area"
                    Button { store.toggleFill() } label: {
                        Image(systemName: store.panelFilled ? "arrow.down.right.and.arrow.up.left" : "arrow.up.left.and.arrow.down.right")
                            .font(.system(size: 11, weight: .semibold)).foregroundStyle(.secondary)
                            .frame(width: 24, height: 24).contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .help(title)
                    .accessibilityLabel(title)
                }
                Button { store.closePanel() } label: {
                    Image(systemName: "xmark").font(.system(size: 11, weight: .semibold)).foregroundStyle(.secondary)
                        .frame(width: 24, height: 24).contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .help("Close")
                .accessibilityLabel("Close panel")
            }
            .padding(.leading, 16).padding(.trailing, 8).frame(height: 36)
            Divider()
            content.frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
        }
        .background {
            Rectangle().fill(Color(nsColor: .windowBackgroundColor))
                .shadow(color: .black.opacity(colorScheme == .dark ? 0.5 : 0.14), radius: 12, x: -3)
        }
        .overlay(alignment: .leading) { Hairline() }
        .contentShape(Rectangle())
        // Not the terminal's text cursor, which its view below would ask for.
        .pointerStyle(.default)
    }

    @ViewBuilder private var content: some View {
        switch panel {
        case .brief: BriefTab(session: session)
        case .diff: DiffTab(session: session)
        case .rules: RulesTab(session: session)
        case .info: InfoTab(session: session)
        case .workers: WorkersTab(session: session)
        case .pull: PullTab(session: session)
        case .files: FilesTab(session: session)
        case .environment: EnvironmentTab(session: session)
        case .servers: ServersTab(session: session)
        case .bundles: BundlesTab(session: session)
        }
    }
}

/// What closes the panel besides its buttons. It lies behind the terminal area, sees this window's clicks and
/// keys before their views do, and takes only one of them: Escape while the keyboard is in the panel.
struct PanelEvents: NSViewRepresentable {
    let store: AppStore
    var rest: KeyboardRest?

    func makeNSView(context: Context) -> PanelEventView {
        let view = PanelEventView(store: store)
        rest?.view = view
        return view
    }
    func updateNSView(_ view: PanelEventView, context: Context) {}
    static func dismantleNSView(_ view: PanelEventView, coordinator: ()) { view.stopWatching() }
}

/// Where the keyboard goes when typing must do nothing.
final class KeyboardRest { weak var view: NSView? }

/// The size of the terminal area. It also holds the keyboard for a panel whose clicked part takes none.
final class PanelEventView: NSView {
    private let store: AppStore
    private var monitor: Any?
    /// The last click was in the panel.
    private var clickedInPanel = false
    /// The button is down on the terminal area, outside the panel.
    private var pressedOutside = false

    init(store: AppStore) {
        self.store = store
        super.init(frame: .zero)
    }

    required init?(coder: NSCoder) { fatalError("init(coder:) is not supported") }

    override var acceptsFirstResponder: Bool { true }
    /// Keys that reach it do nothing, without the system's beep.
    override func keyDown(with event: NSEvent) {}
    override func hitTest(_ point: NSPoint) -> NSView? { nil }

    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        stopWatching()
        guard window != nil else { return }
        monitor = NSEvent.addLocalMonitorForEvents(matching: [.leftMouseDown, .leftMouseUp, .keyDown, .keyUp, .flagsChanged]) { [weak self] event in
            guard let self else { return event }
            // Monitors run on the main thread.
            nonisolated(unsafe) let seen = event
            return MainActor.assumeIsolated { self.sees(seen) } ? nil : event
        }
    }

    func stopWatching() {
        if let monitor { NSEvent.removeMonitor(monitor) }
        monitor = nil
    }

    /// True when the event is used up here.
    private func sees(_ event: NSEvent) -> Bool {
        guard let window, event.window === window else { clickedInPanel = false; return false }
        note(event)
        // The Cmd-K field is over everything and has its own keys.
        if store.jumpShown { return false }
        if event.type == .keyUp || event.type == .flagsChanged { return false }
        if store.questionOpen { return seesWithDropdown(event, in: window) }
        guard let panel = store.panel else { clickedInPanel = false; return false }
        if event.type == .leftMouseDown {
            let point = convert(event.locationInWindow, from: nil)
            clickedInPanel = bounds.contains(point) && point.x >= bounds.maxX - AgentPanel.width(for: panel, available: bounds.width, filled: store.panelFilled)
            if clickedInPanel {
                // Text and fields take the keyboard themselves; elsewhere in the panel it would stay in the terminal.
                DispatchQueue.main.async { [weak self] in
                    guard let self, let window = self.window, window.firstResponder is GhosttyTerminalView else { return }
                    window.makeFirstResponder(self)
                }
            }
            pressedOutside = !clickedInPanel && bounds.contains(point)
            return false
        }
        if event.type == .leftMouseUp {
            // The click goes on to what is there. Closing waits for it: a card moves back when the panel
            // goes, and its button must still be under the pointer when it is released.
            if pressedOutside { DispatchQueue.main.async { [store] in store.closePanel() } }
            pressedOutside = false
            return false
        }
        // Escape in the terminal is the agent's.
        guard event.keyCode == 53, event.modifierFlags.isDisjoint(with: [.command, .control, .option, .shift]),
              clickedInPanel, window.attachedSheet == nil, !(window.firstResponder is GhosttyTerminalView) else { return false }
        // The details of a box close first.
        if panel == .workers, store.workers.selected != nil { store.workers.select(nil) } else { store.closePanel() }
        return true
    }

    /// What is held down, for the dropdown's buttons.
    private func note(_ event: NSEvent) {
        let questions = store.questions
        switch event.type {
        case .leftMouseDown:
            questions.held = .init(began: event.timestamp, isRepeat: false)
        case .keyDown:
            questions.held = .init(began: event.isARepeat ? questions.held?.began ?? event.timestamp : event.timestamp, isRepeat: event.isARepeat)
        case .flagsChanged where event.modifierFlags.contains(.command):
            break
        default:
            // Cleared after the event has reached its button. A key let go while Command is down is not always
            // told, so letting Command go counts too.
            DispatchQueue.main.async { questions.held = nil }
        }
    }

    /// The orange dropdown hangs from the top of this area: a click below it closes it, and Escape while the
    /// keyboard is in it.
    private func seesWithDropdown(_ event: NSEvent, in window: NSWindow) -> Bool {
        let questions = store.questions
        switch event.type {
        case .leftMouseDown:
            let point = convert(event.locationInWindow, from: nil)
            let inside = bounds.contains(point) && point.y >= bounds.maxY - questions.dropdownHeight
            // A click on the bar above keeps the keyboard where it is; one beside the area takes it along.
            if inside { questions.keyboardInDropdown = true }
            else if point.x < bounds.minX || point.x > bounds.maxX { questions.keyboardInDropdown = false }
            pressedOutside = !inside && bounds.contains(point)
            return false
        case .leftMouseUp:
            if pressedOutside { DispatchQueue.main.async { [store] in store.closeQuestion() } }
            pressedOutside = false
            return false
        default:
            // Escape in the terminal is the agent's, and an input method's while it composes.
            guard event.keyCode == 53, event.modifierFlags.isDisjoint(with: [.command, .control, .option, .shift]),
                  questions.keyboardInDropdown, window.attachedSheet == nil, !(window.firstResponder is GhosttyTerminalView),
                  (window.firstResponder as? NSTextView)?.hasMarkedText() != true else { return false }
            store.closeQuestion()
            return true
        }
    }
}

private struct Hairline: View {
    var body: some View { Rectangle().fill(Color(nsColor: .separatorColor)).frame(width: 1) }
}
