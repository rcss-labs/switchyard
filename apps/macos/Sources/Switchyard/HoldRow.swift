import AppKit
import SwiftUI
import SwitchyardKit

/// The row above the Inbox for a meeting or a hold. The Kit chooses what it says.
struct HoldRow: View {
    @Environment(AppStore.self) private var store

    var body: some View {
        if store.calendar.supported || store.calendar.holdSupported {
            // Core sends no event for a minute that passed.
            TimelineView(.periodic(from: .now, by: 30)) { time in
                if let row = store.calendar.row(clock: max(time.date, Date())) { line(row) }
            }
            .fixedSize(horizontal: false, vertical: true)
        }
    }

    private func line(_ row: HoldRowText) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            Image(systemName: "calendar").foregroundStyle(Brand.quietInk).accessibilityHidden(true)
            // A title is a stranger's text: shown as it is.
            Text(verbatim: row.text).font(.callout).textSelection(.enabled).lineLimit(3).help(row.text)
            Spacer(minLength: 8)
            if let button = row.button {
                Button(button.title) { press(button) }.controlSize(.small).fixedSize()
            }
        }
        .padding(.horizontal, 12).padding(.vertical, 8)
        .background(Brand.signalOrange.opacity(0.1))
    }

    private func press(_ button: HoldRowText.Button) {
        switch button {
        case .release: Task { await store.calendar.release() }
        case .settings: store.openSettings(.sources)
        case .join(let url): NSWorkspace.shared.open(url)
        }
    }
}
