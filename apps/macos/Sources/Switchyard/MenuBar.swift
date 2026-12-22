import SwiftUI
import SwitchyardKit

struct MenuBarLabel: View {
    /// The Switchyard mark in the menu bar's own color; a system symbol when run without the app bundle.
    private static let mark: Image = {
        guard let url = Bundle.main.url(forResource: "switchyard-mark", withExtension: "svg"), let image = NSImage(contentsOf: url) else {
            return Image(systemName: "tray")
        }
        image.size = NSSize(width: 16 * image.size.width / image.size.height, height: 16)
        image.isTemplate = true
        image.accessibilityDescription = "Switchyard"
        return Image(nsImage: image)
    }()
    @Environment(AppStore.self) private var store
    @Environment(\.openWindow) private var openWindow
    var body: some View {
        HStack(spacing: 3) {
            Self.mark
            if store.waitingCount > 0 { Text("\(store.waitingCount)") }
            if store.updatePresentation.kind == .available { Image(systemName: "arrow.up.circle.fill").accessibilityLabel("Update available") }
        }
        // Lets a notification click bring the window back even if it was closed.
        // It appears even when it is not in the menu bar. A background run never shows a window.
        .onAppear { if !BackgroundRun.isOn { store.onShowMainWindow = { NSApp.activate(); openWindow(id: "main") } } }
    }
}

/// Menu bar popover: how many agents wait on me, and pending approvals with Allow and Deny.
struct MenuBarView: View {
    @Environment(AppStore.self) private var store
    @Environment(\.openWindow) private var openWindow

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack {
                Text("Waiting on me").font(.headline)
                Spacer()
                CountBadge(count: store.waitingCount, highlighted: store.waitingCount > 0)
            }
            MenuBarUpdateRow()
            if case .disconnected = store.connection {
                Label("Core is offline. Counts are from the last connection.", systemImage: "bolt.slash.fill").font(.callout).foregroundStyle(.red)
            }
            let pending = store.pendingApprovals
            if pending.isEmpty && store.waitingCount == 0 {
                Text("Nothing is waiting.").foregroundStyle(.secondary)
            }
            ForEach(pending) { approval in
                VStack(alignment: .leading, spacing: 4) {
                    Text(store.session(approval.sessionId)?.name ?? approval.sessionId).font(.callout.weight(.semibold)).lineLimit(1)
                    Text("\(approval.capability.label): \(approval.detail)").font(.caption).foregroundStyle(.secondary).lineLimit(2)
                    if let warning = approval.warning { ApprovalWarning(text: warning) }
                    ApprovalFolderNote(choices: ApprovalChoices(approval))
                    if !approval.also.isEmpty {
                        Text("Also: " + approval.also.map { $0.capability.label }.joined(separator: ", ")).font(.caption).foregroundStyle(Brand.orangeText).lineLimit(2)
                    }
                    HStack {
                        // No room here for "Allow <name> for this session": that choice is on the card ("Open"). When only the whole folder
                        // can be allowed there is no one-file button here either.
                        let choices = ApprovalChoices(approval)
                        if choices.allowsOnce {
                            Button(choices.onceTitle) { Task { await store.decide(approvalId: approval.id, choice: choices.onceChoice) } }.buttonStyle(SignalButtonStyle(compact: true))
                        }
                        Button("Deny") { Task { await store.decide(approvalId: approval.id, decision: .deny) } }
                        Spacer()
                        Button("Open") { show(approval.sessionId, .approvals) }.buttonStyle(.link)
                    }.controlSize(.small)
                }
                Divider()
            }
            ForEach(store.sessions.filter { $0.state == .waitingOnMe && store.pendingApprovals(for: $0.id).isEmpty }) { s in
                Button { show(s.id, s.waitingReason == .planReady ? .plan : .terminal) } label: {
                    HStack { Text(s.name).lineLimit(1); Spacer(); Text(s.waitingReason?.label ?? "").foregroundStyle(.secondary) }
                }.buttonStyle(.plain)
            }
            Divider()
            HStack {
                Button("Open Switchyard") { NSApp.activate(); openWindow(id: "main") }
                Spacer()
                Button("Quit") { AppQuit.request() }
            }
        }
        .padding(12)
        .frame(width: 340)
    }

    private func show(_ id: String, _ tab: AgentTab) {
        store.open(agent: id, tab: tab)
        NSApp.activate()
        openWindow(id: "main")
    }
}
