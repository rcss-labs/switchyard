import AppKit
import SwiftUI
import SwitchyardKit

/// Cmd-K: one field over everything, to get to an agent, an inbox item, an action or a settings page.
struct JumpOverlay: View {
    @Environment(AppStore.self) private var store

    var body: some View {
        if store.jumpShown {
            ZStack(alignment: .top) {
                Color.black.opacity(0.28).contentShape(Rectangle()).onTapGesture { store.jumpShown = false }
                    .accessibilityLabel("Close")
                GeometryReader { area in
                    JumpPanel(maxHeight: area.size.height * 0.72)
                        .frame(width: min(560, area.size.width - 80))
                        .frame(maxWidth: .infinity)
                        .padding(.top, area.size.height * 0.12)
                }
            }
            .ignoresSafeArea()
        }
    }
}

private struct JumpPanel: View {
    @Environment(AppStore.self) private var store
    let maxHeight: CGFloat
    @State private var query = ""
    /// By its id: a list that changes must not move what Return will do.
    @State private var chosen: String?
    @State private var listHeight: CGFloat = 0

    var body: some View {
        let results = store.jumpResults(query)
        let selected = results.first { $0.id == chosen } ?? JumpSearch.preferred(results)
        VStack(spacing: 0) {
            HStack(spacing: 8) {
                Image(systemName: "magnifyingglass").foregroundStyle(.secondary)
                JumpField(text: $query,
                          move: { step in
                              guard !results.isEmpty else { return }
                              let at = results.firstIndex { $0.id == selected?.id } ?? 0
                              chosen = results[(at + step + results.count) % results.count].id
                          },
                          run: { if let selected { run(selected) } },
                          close: { store.jumpShown = false })
            }
            .padding(.horizontal, 14).padding(.vertical, 11)
            Divider()
            ScrollViewReader { scroll in
                ScrollView {
                    VStack(alignment: .leading, spacing: 1) {
                        if results.isEmpty { Text("Nothing matches.").foregroundStyle(.secondary).padding(12) }
                        ForEach(Array(results.enumerated()), id: \.element.id) { index, entry in
                            if index == 0 || results[index - 1].group != entry.group {
                                Text(entry.group.rawValue).font(.caption.weight(.semibold)).foregroundStyle(.secondary)
                                    .padding(.horizontal, 10).padding(.top, index == 0 ? 2 : 8).padding(.bottom, 2)
                                    .accessibilityAddTraits(.isHeader)
                            }
                            JumpRow(entry: entry, selected: entry.id == selected?.id) { run(entry) }.id(entry.id)
                        }
                    }
                    .padding(6)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { listHeight = $0 }
                }
                .frame(height: min(listHeight, maxHeight - 48))
                .onChange(of: chosen) { _, id in if let id { scroll.scrollTo(id) } }
            }
        }
        .background(RoundedRectangle(cornerRadius: 12).fill(Color(nsColor: .windowBackgroundColor)))
        .overlay(RoundedRectangle(cornerRadius: 12).strokeBorder(Color(nsColor: .separatorColor)))
        .shadow(color: .black.opacity(0.35), radius: 24, y: 10)
        .onChange(of: query) { _, _ in chosen = nil }
        .accessibilityElement(children: .contain)
        .accessibilityLabel("Jump to")
    }

    private func run(_ entry: JumpEntry) {
        if case .settings(let pane) = entry.action { UserDefaults.standard.set(pane, forKey: "settings.pane") }
        store.jump(entry.action)
    }
}

private struct JumpRow: View {
    let entry: JumpEntry
    let selected: Bool
    let run: () -> Void

    var body: some View {
        Button(action: run) {
            VStack(alignment: .leading, spacing: 2) {
                HStack(spacing: 7) {
                    if entry.group == .agents, let session = entry.session {
                        Circle().fill(selected ? Brand.carbonBlack : session.dotColor).frame(width: 7, height: 7)
                    }
                    Text(verbatim: entry.title).lineLimit(1).truncationMode(.middle)
                    Spacer(minLength: 8)
                    Text(verbatim: entry.detail).font(.callout).opacity(selected ? 1 : 0.6).lineLimit(1)
                }
                if let command = entry.command {
                    Text(verbatim: command).font(.system(.caption, design: .monospaced)).opacity(selected ? 1 : 0.6).lineLimit(3)
                }
            }
            .fontWeight(selected ? .semibold : .regular)
            .foregroundStyle(selected ? Brand.carbonBlack : .primary)
            .padding(.horizontal, 10).padding(.vertical, 5)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(RoundedRectangle(cornerRadius: 6).fill(selected ? Brand.signalOrange : .clear))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(selected ? .isSelected : [])
    }
}

/// An AppKit field: it must take the keyboard from the terminal, give it back, and get the arrows.
private struct JumpField: NSViewRepresentable {
    @Binding var text: String
    let move: (Int) -> Void
    let run: () -> Void
    let close: () -> Void
    @Environment(AppStore.self) private var store

    func makeCoordinator() -> Coordinator { Coordinator(self) }

    func makeNSView(context: Context) -> Field {
        let field = Field()
        field.isBordered = false
        field.drawsBackground = false
        field.focusRingType = .none
        field.font = .systemFont(ofSize: 18)
        field.placeholderString = "Jump to an agent, a ticket, an action…"
        field.setAccessibilityLabel("Jump to")
        field.delegate = context.coordinator
        field.store = store
        return field
    }

    func updateNSView(_ field: Field, context: Context) {
        context.coordinator.parent = self
        if field.stringValue != text { field.stringValue = text }
    }

    static func dismantleNSView(_ field: Field, coordinator: Coordinator) { field.giveBack() }

    final class Coordinator: NSObject, NSTextFieldDelegate {
        var parent: JumpField
        init(_ parent: JumpField) { self.parent = parent }
        func controlTextDidChange(_ note: Notification) { if let field = note.object as? NSTextField { parent.text = field.stringValue } }
        func control(_ control: NSControl, textView: NSTextView, doCommandBy selector: Selector) -> Bool {
            switch selector {
            case #selector(NSResponder.moveUp(_:)): parent.move(-1)
            case #selector(NSResponder.moveDown(_:)): parent.move(1)
            case #selector(NSResponder.insertNewline(_:)): if NSApp.currentEvent.map({ $0.type == .keyDown && $0.isARepeat }) != true { parent.run() }
            case #selector(NSResponder.cancelOperation(_:)): parent.close()
            default: return false
            }
            return true
        }
    }

    final class Field: NSTextField {
        var store: AppStore?
        private weak var before: NSResponder?
        private weak var home: NSWindow?
        private var shownRoute: Route?

        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            guard let window, home == nil else { return }
            home = window
            shownRoute = store?.route
            // A field editor belongs to its field, which is what gets the keyboard back.
            before = (window.firstResponder as? NSTextView).flatMap { $0.isFieldEditor ? $0.delegate as? NSResponder : $0 } ?? window.firstResponder
            DispatchQueue.main.async { [weak self] in if let self { self.window?.makeFirstResponder(self) } }
        }

        /// To where it was, unless the screen changed and took it along.
        func giveBack() {
            guard let window = home, let before = before as? NSView, store?.route == shownRoute, store?.showNewAgent != true else { return }
            DispatchQueue.main.async { if before.window === window { window.makeFirstResponder(before) } }
        }
    }
}
