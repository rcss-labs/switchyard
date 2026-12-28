import SwiftUI
import SwitchyardKit

/// The terminal area of an agent when terminals run in the app (docs/direct-terminal.md): the terminal when there is
/// one, otherwise the reason there is none, with the one thing the owner can do about it.
struct DirectTerminalPane: View {
    @Environment(AppStore.self) private var store
    @Environment(AppModel.self) private var model
    let session: Session
    /// The panel open over this area, if any.
    var panel: AgentPanel?
    /// Something lies over all of it, so it takes no keyboard.
    var covered = false
    var hosted: HostedTerminal?

    var body: some View {
        let terminal = model.terminals.existing(session.id)
        let state = DirectPaneState.of(session, in: store, model: model)
        if state == .terminal {
            // The keyboard may be in an open panel.
            if let terminal { TerminalPane(terminal: terminal, session: session, takesKeyboard: !covered && panel == nil && !store.questionOpen && store.questions.closedByItself != session.id, covered: covered, hosted: hosted) } else { Color.clear }
        } else {
            GeometryReader { area in
                content(state).padding(.trailing, AgentPanel.cardInset(for: panel, available: area.size.width, filled: store.panelFilled))
            }
        }
    }

    @ViewBuilder private func content(_ state: DirectPaneState) -> some View {
        switch state {
        case .terminal:
            EmptyView()
        case .elsewhere:
            card(icon: "macwindow.on.rectangle", text: DirectWording.elsewhere, button: DirectWording.bringHere) { model.terminals.start(session.id, takeOver: true) }
        case .interrupted:
            card(icon: "pause.circle", text: DirectWording.interrupted, button: DirectWording.continueLabel) { Task { await store.continueSession(session.id) } }
        case .asleep:
            card(icon: "moon.zzz", text: DirectWording.asleep, button: DirectWording.start) { store.wakeTerminal(session.id) }
        case .waiting:
            card(icon: "hourglass", text: DirectWording.waiting, button: nil) {}
        case .starting:
            StartingCard()
        case .coreTooOld:
            card(icon: "exclamationmark.triangle", text: DirectWording.coreTooOld, button: nil) {}
        case .idle:
            card(icon: "terminal", text: "This agent has no terminal.", button: nil) {}
        }
    }

    private func card(icon: String, text: String, button: String?, action: @escaping () -> Void) -> some View {
        PaneCard(icon: icon, text: text, button: button, action: action)
    }
}

extension DirectPaneState {
    /// What the terminal area shows for `session` now.
    @MainActor static func of(_ session: Session, in store: AppStore, model: AppModel) -> DirectPaneState {
        let terminal = model.terminals.existing(session.id)
        return .of(session, terminalLive: terminal.map { !$0.exited && $0.failure == nil } ?? false,
                   terminalExited: terminal?.exited ?? false, terminalFailed: terminal?.failure != nil,
                   queued: store.queuedTerminals.contains(session.id), coreOffers: !store.coreIsTooOld)
    }
}

/// "Starting…" with a spinner; when no launch comes within 10 seconds it says that others start first.
private struct StartingCard: View {
    @State private var slow = false
    var body: some View {
        Group {
            if slow { PaneCard(icon: "hourglass", text: DirectWording.waiting, button: nil, action: {}) }
            else { PaneCard(icon: nil, text: DirectWording.starting, button: nil, action: {}, spinner: true) }
        }
        .task { try? await Task.sleep(for: .seconds(10)); slow = true }
    }
}

/// Wraps at any width, in the middle of the pane; text that does not fit scrolls. The scroll view also keeps the
/// height of the text to itself: a page asks for what its text needs in the narrowest column, and would push the
/// window's content out under the toolbar.
struct PaneCard: View {
    let icon: String?
    let text: String
    let button: String?
    let action: () -> Void
    var spinner = false

    var body: some View {
        GeometryReader { pane in
            ScrollView {
                VStack(spacing: 12) {
                    if spinner { ProgressView().controlSize(.regular) }
                    if let icon { Image(systemName: icon).font(.largeTitle).foregroundStyle(Brand.signalOrange) }
                    Text(text).font(.headline).foregroundStyle(Brand.offWhite).multilineTextAlignment(.center)
                    if let button { Button(button, action: action).buttonStyle(SignalButtonStyle()) }
                }
                .padding(24)
                .frame(maxWidth: 420)
                .background(RoundedRectangle(cornerRadius: 10).fill(Brand.graphite))
                .padding(16)
                .frame(maxWidth: .infinity, minHeight: pane.size.height)
            }
            .scrollBounceBehavior(.basedOnSize)
        }
    }
}
