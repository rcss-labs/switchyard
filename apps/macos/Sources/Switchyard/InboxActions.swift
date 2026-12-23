import SwiftUI
import SwitchyardKit

// What the owner can change on an item: the buttons and the comment field (docs/api.md, "Changing an item").

/// One row of buttons: the agent, then what Core offers for this item, then Dismiss.
struct InboxActionBar: View {
    @Environment(AppStore.self) private var store
    let item: SourceItem
    let send: () -> Void

    private var actions: [ItemAction] { item.detail?.actions ?? [] }

    var body: some View {
        WrapLayout(spacing: 8) {
            if let sid = item.sessionId, store.session(sid) != nil {
                Button("Open agent") { store.open(agent: sid) }.buttonStyle(SignalButtonStyle())
            } else {
                Button("Send to agent") { send() }.buttonStyle(SignalButtonStyle()).disabled(store.connection != .connected)
            }
            ForEach(actions) { action in
                switch action.input {
                case .choice: ChoiceButton(item: item, action: action)
                case .person: PersonButton(item: item, action: action)
                case .none: PlainActionButton(item: item, action: action)
                case .text, .optionalText: EmptyView()
                }
            }
            // "Done" puts the item away too: two buttons for that would only make the owner ask which.
            if !actions.contains(where: { $0.id == "done" }) {
                Button("Dismiss") { Task { await store.dismiss(item) } }.buttonStyle(QuietButtonStyle()).disabled(item.dismissed)
            }
        }
    }
}

/// The secondary button of this row, in one height with the orange one.
struct QuietButtonStyle: ButtonStyle {
    var outlined = false
    @Environment(\.isEnabled) private var isEnabled
    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .font(.body.weight(.medium))
            .lineLimit(1)
            .padding(.horizontal, 12).padding(.vertical, 6)
            .background(RoundedRectangle(cornerRadius: 6).fill(Color.primary.opacity(configuration.isPressed ? 0.14 : 0.07)))
            .overlay(RoundedRectangle(cornerRadius: 6).strokeBorder(outlined ? Brand.signalOrange : .clear, lineWidth: 1.5))
            .opacity(isEnabled ? 1 : 0.45)
            .contentShape(Rectangle())
    }
}

/// The label of a button that opens a list, or says that the change is on its way.
private struct DropLabel: View {
    let text: String
    let saving: Bool
    var body: some View {
        HStack(spacing: 6) {
            if saving { ProgressView().controlSize(.small).scaleEffect(0.6).frame(width: 12, height: 12) }
            Text(saving ? "Saving…" : text)
            Image(systemName: "chevron.down").font(.system(size: 8, weight: .bold)).foregroundStyle(.secondary)
        }
    }
}

private struct PlainActionButton: View {
    @Environment(AppStore.self) private var store
    let item: SourceItem
    let action: ItemAction

    var body: some View {
        let saving = store.itemActions.sending[item.id] == action.id
        Button(saving ? "Saving…" : action.label) { Task { await store.itemActions.send(action, on: item.id) } }
            .buttonStyle(QuietButtonStyle())
            .disabled(!store.itemActions.canSend(action, on: item.id) || store.connection != .connected)
            .help(action.blocked ?? "")
    }
}

/// The status of a ticket: the button says what it is now, the list what it can become.
private struct ChoiceButton: View {
    @Environment(AppStore.self) private var store
    let item: SourceItem
    let action: ItemAction

    private var shown: Binding<Bool> {
        Binding(get: { store.itemActions.isOpen(action, on: item.id) }, set: { store.itemActions.setOpen($0, action, on: item.id) })
    }
    private var current: String { item.chips.first?.text ?? item.status }

    var body: some View {
        Button { shown.wrappedValue.toggle() } label: {
            DropLabel(text: current.isEmpty ? action.label : current, saving: store.itemActions.sending[item.id] == action.id)
        }
        .buttonStyle(QuietButtonStyle(outlined: true))
        .disabled(!store.itemActions.canSend(action, on: item.id) || store.connection != .connected)
        .help(action.blocked ?? "Change the status")
        .accessibilityLabel("\(action.label): \(current)")
        .popover(isPresented: shown, arrowEdge: .bottom) {
            VStack(alignment: .leading, spacing: 2) {
                ForEach(action.options, id: \.self) { option in
                    let chosen = option.label.caseInsensitiveCompare(current) == .orderedSame
                    ChoiceRow(text: option.label, chosen: chosen, opens: option.url.map { _ in ExternalLinks.openLabel(for: item.source) }) {
                        shown.wrappedValue = false
                        if let url = option.url {
                            if let url = ExternalLinks.safeURL(url, source: item.source, jiraBaseUrl: store.settings.jiraBaseUrl) { NSWorkspace.shared.open(url) }
                        } else if !chosen {
                            Task { await store.itemActions.send(action, value: option.value, on: item.id) }
                        }
                    }
                }
            }
            .padding(6)
            .frame(width: 230)
        }
    }
}

private struct ChoiceRow: View {
    let text: String
    var chosen = false
    /// "Open in Jira", for a choice that needs more than the app can ask for.
    var opens: String?
    let pick: () -> Void
    @State private var hovered = false

    var body: some View {
        Button(action: pick) {
            HStack(spacing: 8) {
                Text(text).lineLimit(1)
                Spacer(minLength: 8)
                if let opens {
                    Label(opens, systemImage: "arrow.up.right.square").font(.caption).opacity(0.7)
                }
                if chosen { Image(systemName: "checkmark").font(.system(size: 11, weight: .bold)) }
            }
            .padding(.horizontal, 10).padding(.vertical, 6)
            .foregroundStyle(chosen ? Brand.carbonBlack : Color.primary)
            .background(RoundedRectangle(cornerRadius: 5).fill(chosen ? Brand.signalOrange : Color.primary.opacity(hovered ? 0.09 : 0)))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .onHover { hovered = $0 }
        .accessibilityAddTraits(chosen ? .isSelected : [])
    }
}

private struct PersonButton: View {
    @Environment(AppStore.self) private var store
    let item: SourceItem
    let action: ItemAction

    private var shown: Binding<Bool> {
        Binding(get: { store.itemActions.isOpen(action, on: item.id) }, set: { store.itemActions.setOpen($0, action, on: item.id) })
    }

    var body: some View {
        Button { shown.wrappedValue.toggle() } label: {
            DropLabel(text: action.label, saving: store.itemActions.sending[item.id] == action.id)
        }
        .buttonStyle(QuietButtonStyle())
        .disabled(!store.itemActions.canSend(action, on: item.id) || store.connection != .connected)
        .help(action.blocked ?? "")
        .popover(isPresented: shown, arrowEdge: .bottom) {
            PersonPicker(item: item, action: action) { value in
                shown.wrappedValue = false
                Task { await store.itemActions.send(action, value: value, on: item.id) }
            }
        }
    }
}

private struct PersonPicker: View {
    @Environment(AppStore.self) private var store
    let item: SourceItem
    let action: ItemAction
    let pick: (String) -> Void
    @State private var query = ""
    @State private var found: [Person] = []
    @FocusState private var searching: Bool

    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            ForEach(action.options, id: \.self) { option in ChoiceRow(text: option.label) { pick(option.value) } }
            Divider().padding(.vertical, 4)
            TextField("Search by name", text: $query).textFieldStyle(.roundedBorder).focused($searching)
                .onSubmit { if let first = found.first { pick(first.id) } }
                .padding(.horizontal, 4).padding(.bottom, 2)
            ForEach(found) { person in ChoiceRow(text: person.name) { pick(person.id) } }
        }
        .padding(6)
        .frame(width: 240)
        .onAppear { searching = true }
        .task(id: query) {
            let typed = query.trimmingCharacters(in: .whitespaces)
            guard !typed.isEmpty else { found = []; return }
            // Asked when the typing pauses, not at every letter.
            try? await Task.sleep(for: .milliseconds(300))
            guard !Task.isCancelled else { return }
            found = await store.itemActions.people(item.id, query: typed)
        }
    }
}

/// Below the buttons: why something cannot be done, what went wrong, and the field for a comment.
struct InboxWriting: View {
    @Environment(AppStore.self) private var store
    let item: SourceItem

    private var actions: [ItemAction] { item.detail?.actions ?? [] }
    private var words: [ItemAction] { actions.filter { $0.input == .text || $0.input == .optionalText } }
    /// The one Command-Return sends and that is orange.
    private var main: ItemAction? { words.first { $0.id == "comment" || $0.id == "reply" } }
    private var drafter: String { (store.settings.defaultAgent ?? .claude) == .codex ? "Codex" : "Claude" }

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            ForEach(Array(Set(actions.compactMap(\.blocked))).sorted(), id: \.self) { reason in
                Label(reason, systemImage: "lock").font(.callout).foregroundStyle(.secondary).textSelection(.enabled)
                    .fixedSize(horizontal: false, vertical: true)
            }
            if let problem = store.itemActions.problems[item.id] { problemBox(problem) }
            if !words.isEmpty { field }
        }
    }

    private var field: some View {
        let id = item.id
        let text = Binding(get: { store.itemActions.text(id) }, set: { store.itemActions.setText($0, for: id) })
        let drafting = store.itemActions.drafting.contains(id)
        let saving = store.itemActions.sending[id]
        return VStack(alignment: .leading, spacing: 8) {
            Text(item.source == .slack ? "Your reply" : "Your comment").font(.caption.weight(.semibold)).foregroundStyle(.secondary)
            TextEditor(text: text)
                .font(.body)
                .scrollContentBackground(.hidden)
                .scrollIndicators(.never)
                .frame(minHeight: 40, maxHeight: 160)
                .fixedSize(horizontal: false, vertical: true)
                .followingDirection(of: text.wrappedValue)
                .padding(.horizontal, 4).padding(.vertical, 5)
                .background(RoundedRectangle(cornerRadius: 7).fill(Color(nsColor: .textBackgroundColor)))
                .overlay(RoundedRectangle(cornerRadius: 7).strokeBorder(Brand.fieldEdge))
                .accessibilityLabel(item.source == .slack ? "Your reply" : "Your comment")
            WrapLayout(spacing: 8) {
                Button { Task { await store.itemActions.draft(id) } } label: {
                    HStack(spacing: 6) {
                        if drafting { ProgressView().controlSize(.small).scaleEffect(0.6).frame(width: 12, height: 12) }
                        else { Image(systemName: "sparkles") }
                        Text(drafting ? "Drafting…" : "Draft with \(drafter)")
                    }
                }
                .buttonStyle(QuietButtonStyle())
                .disabled(drafting || store.connection != .connected)
                .help("Writes a comment into the field. Nothing is sent until you send it.")
                ForEach(words) { action in
                    let label = saving == action.id ? "Saving…" : action.label
                    Group {
                        if action.id == main?.id {
                            Button(label) { Task { await store.itemActions.send(action, on: id) } }
                                .buttonStyle(SignalButtonStyle())
                                .keyboardShortcut(.return, modifiers: .command)
                        } else {
                            Button(label) { Task { await store.itemActions.send(action, on: id) } }.buttonStyle(QuietButtonStyle())
                        }
                    }
                    .disabled(!store.itemActions.canSend(action, on: id) || store.connection != .connected)
                    .help(action.blocked ?? "")
                }
            }
            .frame(maxWidth: .infinity, alignment: .trailing)
        }
        .padding(12)
        .background(RoundedRectangle(cornerRadius: 10).fill(Color.primary.opacity(0.04)))
    }

    private func problemBox(_ problem: String) -> some View {
        HStack(alignment: .top, spacing: 8) {
            Image(systemName: "exclamationmark.triangle.fill").foregroundStyle(ItemTone.bad.ink)
            Text(problem).textSelection(.enabled).fixedSize(horizontal: false, vertical: true)
            Spacer(minLength: 8)
            Button { store.itemActions.dismissProblem(item.id) } label: { Image(systemName: "xmark") }
                .buttonStyle(.plain).foregroundStyle(.secondary).accessibilityLabel("Close")
        }
        .font(.callout)
        .padding(10)
        .background(RoundedRectangle(cornerRadius: 8).fill(ItemTone.bad.fill))
    }
}
