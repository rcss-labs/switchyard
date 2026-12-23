import SwiftUI
import SwitchyardKit

/// Loads something from Core for a screen and shows loading, error (with retry) and content.
struct Remote<Value: Sendable, Content: View>: View {
    let id: AnyHashable
    let load: @Sendable () async throws -> Value
    @ViewBuilder let content: (Value) -> Content
    @State private var phase: Phase = .loading
    private enum Phase { case loading, loaded(Value), failed(String) }

    var body: some View {
        Group {
            switch phase {
            case .loading: ProgressView().controlSize(.small).frame(maxWidth: .infinity, maxHeight: .infinity)
            case .loaded(let v): content(v)
            case .failed(let m):
                ContentUnavailableView {
                    Label("Could not load", systemImage: "exclamationmark.triangle")
                } description: { Text(m) } actions: {
                    Button("Try again") { Task { await reload() } }
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
        .task(id: id) { await reload() }
    }

    private func reload() async {
        do { phase = .loaded(try await load()) }
        catch { phase = .failed(error.localizedDescription) }
    }
}

struct EmptyState: View {
    let title: String
    let symbol: String
    var message: String?
    var body: some View {
        ContentUnavailableView {
            Label(title, systemImage: symbol)
        } description: { if let message { Text(message) } }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }
}

func pickFolder(message: String) -> String? {
    let panel = NSOpenPanel()
    panel.canChooseDirectories = true
    panel.canChooseFiles = false
    panel.canCreateDirectories = true
    panel.message = message
    return panel.runModal() == .OK ? panel.url?.path : nil
}

/// Picks a program file. Hidden folders such as ~/.local/bin are shown, and a symlink is kept as chosen:
/// ~/.local/bin/claude points to a new file with each update, so its target must not be stored.
func pickProgram(message: String) -> String? {
    let panel = NSOpenPanel()
    panel.canChooseFiles = true
    panel.canChooseDirectories = false
    panel.showsHiddenFiles = true
    panel.resolvesAliases = false
    panel.message = message
    let local = NSHomeDirectory() + "/.local/bin"
    if FileManager.default.fileExists(atPath: local) { panel.directoryURL = URL(fileURLWithPath: local) }
    return panel.runModal() == .OK ? panel.url?.path : nil
}
