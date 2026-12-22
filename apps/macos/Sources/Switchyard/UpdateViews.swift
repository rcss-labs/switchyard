import AppKit
import SwiftUI
import SwitchyardKit

/// A quiet strip at the top of the main window. Everything it says is decided by `UpdatePresentation`.
struct UpdateBanner: View {
    @Environment(AppStore.self) private var store

    var body: some View {
        @Bindable var store = store
        let p = store.updatePresentation
        if p.kind != .none && p.kind != .restarting {
            HStack(alignment: .center, spacing: 10) {
                Image(systemName: symbol(p.kind)).foregroundStyle(tint(p.kind))
                VStack(alignment: .leading, spacing: 2) {
                    Text(p.title).font(.callout.weight(.medium))
                    if let detail = p.detail {
                        Text(detail).font(.caption).foregroundStyle(p.kind == .failed ? Color.red : Color.secondary)
                            .lineLimit(3).fixedSize(horizontal: false, vertical: true).textSelection(.enabled).help(detail)
                    }
                    if p.kind == .downloading {
                        if let percent = p.percent {
                            ProgressView(value: Double(percent), total: 100).frame(maxWidth: 260)
                                .accessibilityLabel("Download progress").accessibilityValue("\(percent) percent")
                        } else {
                            ProgressView().progressViewStyle(.linear).frame(maxWidth: 260).accessibilityLabel("Downloading")
                        }
                    }
                }
                Spacer(minLength: 12)
                buttons(p)
            }
            .padding(.horizontal, 12).padding(.vertical, 7)
            .background(tint(p.kind).opacity(0.10))
            .overlay(alignment: .bottom) { Divider() }
            .accessibilityElement(children: .contain)
            .accessibilityLabel("Update: \(p.title)")
            .sheet(isPresented: $store.showUpdateNotes) { WhatsNewSheet(presentation: p) }
        }
    }

    @ViewBuilder private func buttons(_ p: UpdatePresentation) -> some View {
        HStack(spacing: 8) {
            if p.kind == .blocked, let url = p.releaseURL {
                Link("Open Release Page", destination: url).font(.callout).accessibilityLabel("Open the release page in your browser")
            }
            if p.showsWhatsNew { Button("What's New") { store.showUpdateNotes = true }.accessibilityLabel("What's new in this version") }
            if p.showsLater { Button("Later") { store.dismissUpdate() }.accessibilityLabel("Hide this until the next version") }
            if p.showsUpdateNow {
                Button("Update Now") { Task { await store.installUpdate() } }
                    .buttonStyle(SignalButtonStyle(compact: true)).accessibilityLabel("Update Switchyard now")
            }
            if p.showsTryAgain {
                Button("Try Again") { Task { await store.installUpdate() } }
                    .buttonStyle(SignalButtonStyle(compact: true)).accessibilityLabel("Try the update again")
            }
            if p.showsRestart {
                Button("Restart Switchyard") { store.restartApp() }
                    .buttonStyle(SignalButtonStyle(compact: true)).accessibilityLabel("Restart Switchyard")
            }
        }
        .controlSize(.small)
        .disabled(!p.controlsEnabled)
    }

    private func symbol(_ kind: UpdatePresentation.Kind) -> String {
        switch kind {
        case .failed: return "exclamationmark.triangle.fill"
        case .blocked: return "info.circle.fill"
        case .restarting: return "arrow.triangle.2.circlepath"
        case .downloading: return "arrow.down.circle.fill"
        case .installing: return "lock.shield.fill"
        default: return "arrow.up.circle.fill"
        }
    }

    private func tint(_ kind: UpdatePresentation.Kind) -> Color {
        switch kind {
        case .failed: return .red
        case .blocked, .restarting: return .secondary
        default: return Brand.orangeText
        }
    }
}

/// Shown in place of the red "disconnected" strip while Core restarts to finish an update.
struct RestartingBanner: View {
    var body: some View {
        HStack(spacing: 10) {
            ProgressView().controlSize(.small)
            Text("Switchyard is restarting…").font(.callout.weight(.medium))
            Spacer()
        }
        .padding(.horizontal, 12).padding(.vertical, 7)
        .background(Color.secondary.opacity(0.10))
        .overlay(alignment: .bottom) { Divider() }
        .accessibilityElement(children: .combine)
        .accessibilityLabel("Switchyard is restarting")
    }
}

/// Release notes are untrusted text: rendered as Markdown with links switched off.
struct WhatsNewSheet: View {
    @Environment(\.dismiss) private var dismiss
    @Environment(AppStore.self) private var store
    let presentation: UpdatePresentation

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text("What's new in Switchyard \(store.updateStatus?.available?.version ?? "")").font(.title3.weight(.semibold))
            ScrollView {
                if let notes = presentation.notes {
                    MarkdownView(text: notes, allowLinks: false).padding(.trailing, 6)
                } else {
                    Text("This release has no notes.").foregroundStyle(.secondary).frame(maxWidth: .infinity, alignment: .leading)
                }
            }
            .frame(minHeight: 160, maxHeight: 360)
            HStack {
                if let url = presentation.releaseURL {
                    Link("Open Release Page", destination: url).accessibilityLabel("Open the release page in your browser")
                }
                Spacer()
                Button("Close") { dismiss() }.keyboardShortcut(.cancelAction)
            }
        }
        .padding(18)
        .frame(width: 520)
    }
}

/// Update row for the menu bar popover: shown only when there is something to say.
struct MenuBarUpdateRow: View {
    @Environment(AppStore.self) private var store
    @Environment(\.openWindow) private var openWindow

    var body: some View {
        let p = store.updatePresentation
        switch p.kind {
        case .none: EmptyView()
        default:
            VStack(alignment: .leading, spacing: 4) {
                Label(p.title, systemImage: "arrow.up.circle.fill").font(.callout.weight(.semibold)).foregroundStyle(Brand.orangeText)
                if let detail = p.detail { Text(detail).font(.caption).foregroundStyle(.secondary).lineLimit(2) }
                HStack {
                    if p.showsUpdateNow {
                        Button("Update Now") { Task { await store.installUpdate() } }
                            .buttonStyle(SignalButtonStyle(compact: true)).disabled(!p.controlsEnabled)
                            .accessibilityLabel("Update Switchyard now")
                    }
                    if p.showsTryAgain { Button("Try Again") { Task { await store.installUpdate() } }.accessibilityLabel("Try the update again") }
                    if p.showsRestart { Button("Restart Switchyard") { store.restartApp() }.accessibilityLabel("Restart Switchyard") }
                    Button("Open Switchyard") { NSApp.activate(); openWindow(id: "main") }.buttonStyle(.link)
                }.controlSize(.small)
            }
            Divider()
        }
    }
}

/// Current version, last check, and the same Update Now, for Settings > General.
struct UpdateSettingsSection: View {
    @Environment(AppStore.self) private var store
    @Binding var draft: CoreSettings
    @State private var showNotes = false

    var body: some View {
        if store.updatesSupported == true {
            let p = store.updatePresentation
            Section("Updates") {
                LabeledContent("Version") { Text(store.updateStatus?.currentVersion ?? store.appVersion ?? "unknown").monospacedDigit() }
                LabeledContent("Last checked") {
                    if let date = store.updateStatus?.lastChecked { Text(date, format: .relative(presentation: .named)) } else { Text("Not yet").foregroundStyle(.secondary) }
                }
                LabeledContent("Status") {
                    HStack(spacing: 8) {
                        Text(p.settingsSummary.isEmpty ? " " : p.settingsSummary)
                        if p.showsUpdateNow {
                            Button("Update Now") { Task { await store.installUpdate() } }
                                .buttonStyle(SignalButtonStyle(compact: true)).disabled(!p.controlsEnabled)
                                .accessibilityLabel("Update Switchyard now")
                        }
                        if p.showsTryAgain { Button("Try Again") { Task { await store.installUpdate() } }.accessibilityLabel("Try the update again") }
                        if p.showsRestart { Button("Restart Switchyard") { store.restartApp() }.accessibilityLabel("Restart Switchyard") }
                    }
                }
                if let error = store.updateStatus?.error, !error.isEmpty {
                    Text(error).font(.callout).foregroundStyle(.red).textSelection(.enabled)
                }
                if let blocker = store.updateStatus?.blocker, !blocker.isEmpty {
                    Text(blocker).font(.callout).foregroundStyle(.secondary).textSelection(.enabled)
                    if let url = p.releaseURL { Link("Open Release Page", destination: url) }
                }
                HStack {
                    Button("Check Now") { Task { await store.checkForUpdates() } }
                        .disabled(store.isCheckingForUpdates || store.connection != .connected || store.updateStatus?.phase == .downloading || store.updateStatus?.phase == .installing)
                        .accessibilityLabel("Check for updates now")
                    if store.isCheckingForUpdates { ProgressView().controlSize(.small) }
                    if p.showsWhatsNew { Button("What's New") { showNotes = true }.accessibilityLabel("What's new in this version") }
                }
                Toggle("Check for updates automatically", isOn: $draft.checkForUpdates)
                    .accessibilityHint("Saved with the other settings")
            }
            .sheet(isPresented: $showNotes) { WhatsNewSheet(presentation: p) }
        }
    }
}
