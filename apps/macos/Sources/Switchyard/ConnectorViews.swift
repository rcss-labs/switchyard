import SwiftUI
import SwitchyardKit

extension Brand {
    static let okInk = ink(ConnectorPalette.ok)
    static let problemInk = ink(ConnectorPalette.problem)
    /// Secondary text that still reads at 4.5:1, which the system's secondary colour does not in light.
    static let quietInk = ink(ConnectorPalette.quiet)

    private static func ink(_ ink: ConnectorPalette.Ink) -> Color { dynamic(light: ink.light, dark: ink.dark) }
}

/// A line under a field or a card: a shape and words.
private struct ProblemLine: View {
    let text: String
    var symbol = "exclamationmark.triangle.fill"
    var ink = Brand.problemInk

    var body: some View {
        Label(text, systemImage: symbol).font(.callout).foregroundStyle(ink).textSelection(.enabled)
            .fixedSize(horizontal: false, vertical: true).frame(maxWidth: .infinity, alignment: .leading)
    }
}

/// The card of one service: whether it works, and what can be done about it. `options` are its own settings.
struct ConnectorCardSection<Options: View>: View {
    @Environment(AppStore.self) private var store
    let service: ConnectorService
    var draft: Binding<CoreSettings>?
    @ViewBuilder var options: Options

    var body: some View {
        Section {
            if store.connectorsSupported == false {
                Label("This version of Core cannot store tokens from the app yet. Set them with the yard command.", systemImage: "info.circle")
                    .font(.callout).foregroundStyle(Brand.quietInk)
            } else if let status = store.connector(service.rawValue) {
                ConnectorStateRow(service: service, status: status) { asked in disconnect = asked }
            } else {
                HStack(spacing: 8) { ProgressView().controlSize(.small); Text("Asking Core…").foregroundStyle(Brand.quietInk) }
            }
            if let draft, let source = service.source {
                Toggle("Show \(service.title) in the Inbox", isOn: Binding(
                    get: { draft.wrappedValue.enabledSources.contains(source) },
                    set: { on in
                        draft.wrappedValue.enabledSources.removeAll { $0 == source }
                        if on { draft.wrappedValue.enabledSources.append(source) }
                    }))
            }
            options
        } header: {
            Text(service.title)
        }
        .confirmation(disconnect, onEnded: { disconnect = nil })
    }

    @State private var disconnect: ConfirmationQuestion?
}

/// Scrolls the page so that this view is seen. ScrollViewReader does not find rows inside a grouped Form.
private struct ScrollHere: NSViewRepresentable {
    let wanted: Bool
    let done: @MainActor () -> Void

    func makeNSView(context: Context) -> NSView { NSView() }

    func updateNSView(_ view: NSView, context: Context) {
        guard wanted else { return }
        Task { @MainActor in
            // After the page is laid out.
            try? await Task.sleep(for: .milliseconds(300))
            // SwiftUI also makes copies to measure them; only the one on screen can scroll.
            guard view.window != nil else { return }
            // The page's scroll view is the outermost one: the form has one of its own, which cannot move.
            var page: NSScrollView?
            var above = view.superview
            while let next = above {
                page = (next as? NSScrollView) ?? page
                above = next.superview
            }
            if let document = page?.documentView {
                // With room above for the service's name, and as much of the card below as fits.
                let top = view.convert(view.bounds, to: document).insetBy(dx: 0, dy: -60)
                document.scrollToVisible(NSRect(x: top.minX, y: document.isFlipped ? top.minY : top.maxY - page!.contentSize.height,
                                                width: top.width, height: page!.contentSize.height))
            }
            done()
        }
    }
}

/// The shape, the words and the buttons of one state.
private struct ConnectorStateRow: View {
    @Environment(AppStore.self) private var store
    let service: ConnectorService
    let status: ConnectorStatus
    let ask: (ConfirmationQuestion) -> Void

    var body: some View {
        let card = ConnectorCard(service, status)
        let checking = store.checkingConnectors.contains(service.rawValue)
        // The buttons go under the words when a narrow card has no room for both.
        VStack(alignment: .leading, spacing: 8) {
            ViewThatFits(in: .horizontal) {
                HStack(alignment: .firstTextBaseline, spacing: 12) {
                    words(card).fixedSize()
                    Spacer(minLength: 0)
                    buttons(card, checking: checking)
                }
                VStack(alignment: .leading, spacing: 8) {
                    words(card)
                    HStack { Spacer(minLength: 0); buttons(card, checking: checking) }
                }
            }
            if let note = card.note { ProblemLine(text: note) }
        }
        // The Inbox and the notification send the owner here.
        .background(ScrollHere(wanted: store.focusedConnector == service) { store.focusedConnector = nil })
    }

    private func words(_ card: ConnectorCard) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 6) {
            Image(systemName: symbol(card.shape)).foregroundStyle(ink(card.shape)).accessibilityHidden(true)
            // No fixedSize here: the Credentials pane measures the card narrow, and would grow past the window.
            Text(card.words).fontWeight(.medium).textSelection(.enabled).lineLimit(4).help(card.words)
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("\(service.title): \(card.words)")
    }

    private func buttons(_ card: ConnectorCard, checking: Bool) -> some View {
        HStack(spacing: 8) {
            ForEach(card.actions, id: \.self) { action in
                switch action {
                case .connect, .replaceToken:
                    Button(action.title) { store.openConnectorForm(service) }.buttonStyle(SignalButtonStyle(compact: true))
                        .accessibilityLabel("\(action.title) \(service.title)")
                case .checkAgain, .checkNow:
                    Button { Task { await store.checkConnector(service) } } label: {
                        HStack(spacing: 5) { if checking { ProgressView().controlSize(.small) }; Text(checking ? "Checking…" : action.title) }
                    }
                    .disabled(checking)
                    .accessibilityLabel(checking ? "Checking \(service.title)" : "\(action.title): \(service.title)")
                case .edit:
                    Button(action.title) { store.openConnectorForm(service) }.accessibilityLabel("Edit \(service.title)")
                case .disconnect:
                    Button(action.title) { ask(store.disconnectQuestion(service)) }.accessibilityLabel("Disconnect \(service.title)")
                }
            }
        }
        .fixedSize()
        .disabled(store.connection != .connected)
    }

    private func symbol(_ shape: ConnectorCard.Shape) -> String {
        switch shape {
        case .empty: return "circle"
        case .filled: return "circle.fill"
        case .warning: return "exclamationmark.triangle.fill"
        }
    }

    private func ink(_ shape: ConnectorCard.Shape) -> Color {
        switch shape {
        case .empty: return Brand.quietInk
        case .filled: return Brand.okInk
        case .warning: return Brand.problemInk
        }
    }
}

/// Jira's query with its "Test" button.
struct JqlField: View {
    @Environment(AppStore.self) private var store
    @Binding var jql: String
    @FocusState private var focused: Bool

    /// An older Core cannot test a query.
    private var testable: Bool { store.connector("jira")?.state != nil }

    var body: some View {
        let test = store.jqlTest
        VStack(alignment: .leading, spacing: 6) {
            HStack(alignment: .firstTextBaseline, spacing: 8) {
                TextField("JQL", text: $jql, axis: .vertical).font(.system(.body, design: .monospaced)).lineLimit(2...4).focused($focused)
                if testable {
                    Button { Task { await test.run(jql) } } label: {
                        HStack(spacing: 5) { if test.running { ProgressView().controlSize(.small) }; Text("Test") }
                    }
                    .disabled(test.running || store.connector("jira")?.configured != true || store.connection != .connected)
                    .accessibilityLabel(test.running ? "Testing the query" : "Test the query")
                }
            }
            switch test.result {
            case .count(let words): ProblemLine(text: words, symbol: "checkmark.circle.fill", ink: Brand.okInk)
            case .failed(let words): ProblemLine(text: words)
            case nil: EmptyView()
            }
        }
        .onChange(of: jql) { _, _ in test.edited() }
        .onChange(of: focused) { _, now in if !now { jql = ConnectorInput.jql(jql) } }
        .onDisappear { test.edited() }
    }
}

/// A text field over a value that changes what is put into it (white space out of a token, the host of an address).
/// A field being edited keeps its own text, so the changed value is given back to it.
private struct CleanedField: View {
    let title: String
    @Binding var value: String
    let prompt: String
    let field: ConnectorField
    let focus: FocusState<ConnectorField?>.Binding
    var hidden = false
    @State private var text = ""

    init(_ title: String, value: Binding<String>, prompt: String, field: ConnectorField, focus: FocusState<ConnectorField?>.Binding, hidden: Bool = false) {
        self.title = title; _value = value; self.prompt = prompt; self.field = field; self.focus = focus; self.hidden = hidden
    }

    var body: some View {
        Group {
            // On the field itself: put on a view around it, the keyboard cannot be given to it from code.
            if hidden { SecureField(title, text: $text, prompt: Text(prompt)).focused(focus, equals: field) }
            else { TextField(title, text: $text, prompt: Text(prompt)).focused(focus, equals: field) }
        }
        .onAppear { text = value }
        .onChange(of: text) { _, new in
            value = new
            if text != value { text = value }
        }
        .onChange(of: value) { _, new in if text != new { text = new } }
        .onDisappear { text = "" }
    }
}

/// The one form of all services, as a sheet.
struct ConnectorFormView: View {
    @Environment(AppStore.self) private var store
    let model: ConnectorFormModel
    @State private var revealed = false
    @FocusState private var focused: ConnectorField?

    var body: some View {
        @Bindable var model = model
        let service = model.form.service
        VStack(alignment: .leading, spacing: 12) {
            Text(model.form.title).font(.headline)
            Form {
                if service.fields.contains(.site) {
                    field(.site) {
                        CleanedField("Site", value: $model.form.site, prompt: "team.atlassian.net", field: .site, focus: $focused)
                    }
                    field(.email) {
                        CleanedField("Email", value: $model.form.email, prompt: "you@example.com", field: .email, focus: $focused)
                    }
                }
                field(.token) {
                    VStack(alignment: .leading, spacing: 4) {
                        HStack {
                            CleanedField("Token", value: $model.form.token, prompt: "Paste the token", field: .token, focus: $focused, hidden: !revealed)
                            .font(.system(.body, design: .monospaced))
                            Button(revealed ? "Hide" : "Show") {
                                revealed.toggle()
                                Task { focused = .token }
                            }
                            .accessibilityLabel(revealed ? "Hide the token" : "Show the token")
                            .disabled(model.checking)
                        }
                        if let hint = model.form.tokenHint { Text(hint).font(.caption).foregroundStyle(Brand.quietInk) }
                    }
                }
            }
            .formStyle(.grouped).scrollDisabled(true).fixedSize(horizontal: false, vertical: true)
            .autocorrectionDisabled()
            VStack(alignment: .leading, spacing: 3) {
                Link(destination: service.tokenPage) { Label(service.tokenPageTitle, systemImage: "arrow.up.right.square") }
                    .foregroundStyle(Brand.orangeText)
                Text(service.permissions).font(.caption).foregroundStyle(Brand.quietInk).fixedSize(horizontal: false, vertical: true)
            }
            switch model.failure {
            case .unreachable(let words), .other(let words): ProblemLine(text: words)
            case .field, nil: EmptyView()
            }
            HStack {
                if model.offersUnchecked {
                    Button("Save without checking") { Task { await model.submit(unchecked: true) } }
                }
                Spacer()
                Button("Cancel") { store.closeConnectorForm() }.keyboardShortcut(.cancelAction)
                Button { Task { await model.submit() } } label: {
                    HStack(spacing: 6) {
                        if model.checking { ProgressView().controlSize(.small) }
                        Text(model.checking ? (model.form.checks ? "Checking…" : "Saving…") : model.form.submitTitle)
                    }
                }
                .buttonStyle(SignalButtonStyle()).keyboardShortcut(.defaultAction)
                .disabled(!model.form.canSubmit || model.checking || store.connection != .connected)
            }
        }
        .padding(20).frame(width: 520)
        .defaultFocus($focused, model.form.firstEmptyField)
        .task { focused = model.form.firstEmptyField }
        .onChange(of: focused) { old, _ in if old == .site { model.form.normalizeSite() } }
        .onChange(of: model.finished) { _, finished in if finished { store.closeConnectorForm() } }
        .onDisappear { model.close() }
    }

    /// A field with what was wrong with it underneath.
    private func field(_ which: ConnectorField, @ViewBuilder content: () -> some View) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            content()
            if case .field(let refused, let words) = model.failure, refused == which { ProblemLine(text: words) }
        }
    }
}

/// The rows at the top of the Inbox for sources that need the owner.
struct SourceProblemRows: View {
    @Environment(AppStore.self) private var store

    var body: some View {
        let problems = store.sourceProblems
        if !problems.isEmpty {
            VStack(spacing: 6) {
                ForEach(problems) { problem in
                    HStack(alignment: .firstTextBaseline, spacing: 8) {
                        Image(systemName: "exclamationmark.triangle.fill").foregroundStyle(Brand.problemInk).accessibilityHidden(true)
                        // A line limit and no fixedSize: measured narrow, that asks for a word per line.
                        Text(problem.line).font(.callout).textSelection(.enabled)
                            .lineLimit(3).help(problem.line)
                        Spacer(minLength: 8)
                        Button(problem.button) { show(problem.service) }.controlSize(.small).fixedSize()
                    }
                }
            }
            .padding(.horizontal, 12).padding(.vertical, 8)
            .background(Brand.signalOrange.opacity(0.1))
        }
    }

    private func show(_ service: ConnectorService) {
        store.focusedConnector = service
        store.route = .settings
    }
}
