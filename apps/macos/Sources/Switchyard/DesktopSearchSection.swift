import SwiftUI
import SwitchyardKit

/// Settings, General, "Desktop search": the same words as in the KDE and GNOME apps, with the Mac's two
/// lines. A switch is saved at once, not with the page's Save: off has to delete the items first.
struct DesktopSearchSection: View {
    @Environment(AppStore.self) private var store

    var body: some View {
        if store.launcherSupported {
            let names = store.settings.launcher.agents
            let items = names && store.settings.launcher.inbox
            Section("Desktop search") {
                Toggle("Find agents from the desktop's search",
                       isOn: Binding(get: { names }, set: { on in Task { await store.setSearchNames(on) } }))
                note("Their names, ticket keys, projects and branches show as you type. A name can be a ticket's title that somebody else wrote.")
                note("The names are stored in this Mac's search index. Apple says Apple Intelligence and Siri can use what is in it.")
                Toggle("Also Inbox items", isOn: Binding(get: { items }, set: { on in Task { await store.setSearchItems(on) } }))
                    .disabled(!names)
                note("Titles of tickets and messages from other people.")
                if let problem = store.launcherProblem {
                    Label(problem, systemImage: "exclamationmark.triangle.fill").font(.callout).foregroundStyle(Brand.problemInk)
                }
                note("Switch the whole search off in: System Settings, Spotlight")
            }
            .disabled(store.launcherSaving || store.connection != .connected)
        }
    }

    private func note(_ text: String) -> some View {
        Text(text).font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
    }
}
