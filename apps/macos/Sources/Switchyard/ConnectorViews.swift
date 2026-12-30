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
struct ProblemLine: View {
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
    /// AWS only: the choices the card shows, which "Connect" saves first, and whether they cannot be saved.
    var awsChoices: AwsSettings?
    var awsBlocked = false
    @ViewBuilder var options: Options

    var body: some View {
        Section {
            if store.connectorsSupported == false {
                Label("This version of Core cannot store tokens from the app yet. Set them with the yard command.", systemImage: "info.circle")
                    .font(.callout).foregroundStyle(Brand.quietInk)
            } else if let status = store.connector(service.rawValue) {
                ConnectorStateRow(service: service, status: status, awsChoices: awsChoices, awsBlocked: awsBlocked) { asked in disconnect = asked }
            } else {
                HStack(spacing: 8) { ProgressView().controlSize(.small); Text("Asking Core…").foregroundStyle(Brand.quietInk) }
            }
            if let draft, let source = service.source {
                Toggle("Show \(service.title) in the Inbox", isOn: draft.shows(source))
            }
            options
        } header: {
            Text(service.title)
        }
        .confirmation(disconnect, onEnded: { disconnect = nil })
    }

    @State private var disconnect: ConfirmationQuestion?
}

/// One card for the two Yumdrake logins, a line for each. Not shown for a Core that does not know them.
struct YumdrakeCardSection: View {
    @Environment(AppStore.self) private var store
    @Binding var draft: CoreSettings
    @State private var disconnect: ConfirmationQuestion?

    var body: some View {
        if store.connector(ConnectorService.yumdrake.rawValue) != nil {
            Section {
                ForEach([ConnectorService.yumdrake, .yumdrakeAgents]) { service in
                    if let status = store.connector(service.rawValue) {
                        ConnectorStateRow(service: service, status: status) { asked in disconnect = asked }
                    }
                }
                Toggle("Failed runs in the Inbox", isOn: $draft.shows(.yumdrake))
                // An older Core has no such setting: the choice is not shown, and nothing is saved for it.
                if draft.yumdrakeChoiceShown {
                    Picker("Whose failed runs", selection: Binding(get: { draft.yumdrakeEveryone ?? false }, set: { draft.yumdrakeEveryone = $0 })) {
                        Text("Only my failures").tag(false)
                        Text("Failures from all users").tag(true)
                    }
                    .pickerStyle(.segmented)
                    .disabled(!draft.yumdrakeChoiceEnabled)
                }
                Text(ConnectorCard.yumdrakeHelp).font(.caption).foregroundStyle(Brand.quietInk).fixedSize(horizontal: false, vertical: true)
            } header: {
                Text("Yumdrake")
            }
            .confirmation(disconnect, onEnded: { disconnect = nil })
        }
    }
}

private extension Binding where Value == CoreSettings {
    /// Whether a source is on. Changes `enabled_sources` and nothing else.
    @MainActor func shows(_ source: SourceKind) -> Binding<Bool> {
        Binding<Bool>(
            get: { wrappedValue.enabledSources.contains(source) },
            set: { on in
                wrappedValue.enabledSources.removeAll { $0 == source }
                if on { wrappedValue.enabledSources.append(source) }
            })
    }
}

/// Scrolls the page so that this view is seen. ScrollViewReader does not find rows inside a grouped Form.
private struct ScrollHere: NSViewRepresentable {
    let wanted: Bool
    let done: @MainActor () -> Void

    func makeNSView(context: Context) -> NSView { NSView() }

    func updateNSView(_ view: NSView, context: Context) {
        guard wanted else { return }
        Task { @MainActor in
            // After the page is laid out, which takes longer on a busy machine. SwiftUI also makes copies to
            // measure them; those never come into a window.
            for _ in 0..<10 {
                try? await Task.sleep(for: .milliseconds(300))
                if view.window != nil { break }
            }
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
    var awsChoices: AwsSettings?
    var awsBlocked = false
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
            if let info = card.info { ProblemLine(text: info, symbol: "info.circle", ink: Brand.quietInk) }
            if let missing = card.cliMissing {
                ProblemLine(text: missing)
                Link(destination: ConnectorCard.releasesPage) { Label(ConnectorCard.releasesTitle, systemImage: "arrow.up.right.square") }
                    .font(.callout).foregroundStyle(Brand.orangeText)
            }
        }
        // The Inbox and the notification send the owner here.
        .background(ScrollHere(wanted: store.focusedConnector == service) { store.focusedConnector = nil })
    }

    private func words(_ card: ConnectorCard) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 6) {
            Image(systemName: symbol(card.shape)).foregroundStyle(ink(card.shape)).accessibilityHidden(true)
            // No fixedSize here: the Credentials pane measures the card narrow, and would grow past the window.
            Text(card.line).fontWeight(.medium).textSelection(.enabled).lineLimit(4).help(card.line)
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("\(service.buttonName): \(card.line)")
    }

    private func buttons(_ card: ConnectorCard, checking: Bool) -> some View {
        HStack(spacing: 8) {
            ForEach(card.actions, id: \.self) { action in
                switch action {
                case .connect, .replaceToken:
                    Button(action.title) { store.openConnectorForm(service) }.buttonStyle(SignalButtonStyle(compact: true))
                        .accessibilityLabel("\(action.title) \(service.buttonName)")
                case .connectNow:
                    Button(action.title) { Task { await store.aws.connect(saving: awsChoices) } }.buttonStyle(SignalButtonStyle(compact: true))
                        .disabled(awsBlocked || store.aws.connecting || store.aws.profiles?.profiles.isEmpty != false)
                        .accessibilityLabel("\(action.title) \(service.buttonName)")
                case .checkAgain, .checkNow:
                    Button {
                        Task { if await store.aws.save(service == .aws ? awsChoices : nil) { await store.checkConnector(service) } }
                    } label: {
                        HStack(spacing: 5) { if checking { ProgressView().controlSize(.small) }; Text(checking ? "Checking…" : action.title) }
                    }
                    .disabled(checking || (service == .aws && awsBlocked))
                    .accessibilityLabel(checking ? "Checking \(service.buttonName)" : "\(action.title): \(service.buttonName)")
                case .edit:
                    Button(action.title) { store.openConnectorForm(service) }.accessibilityLabel("Edit \(service.buttonName)")
                case .disconnect:
                    Button(action.title) { ask(store.disconnectQuestion(service)) }.accessibilityLabel("Disconnect \(service.buttonName)")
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
            // Under its name, as in the KDE app: beside it a narrow page leaves the query too little room.
            Text("JQL").accessibilityHidden(true)
            HStack(alignment: .firstTextBaseline, spacing: 8) {
                TextField("JQL", text: $jql, axis: .vertical).font(.system(.body, design: .monospaced)).lineLimit(2...4).focused($focused)
                    .labelsHidden().textFieldStyle(.roundedBorder).multilineTextAlignment(.leading)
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

/// The one form of all services, as a sheet.
struct ConnectorFormView: View {
    @Environment(AppStore.self) private var store
    let model: ConnectorFormModel
    @State private var revealed = false
    @State private var agentsRevealed = false
    @State private var window = WindowReader.Ref()
    @FocusState private var focused: ConnectorField?

    var body: some View {
        @Bindable var model = model
        let service = model.form.service
        VStack(alignment: .leading, spacing: 18) {
            Text(model.form.title).font(.headline)
            if service.isYumdrake {
                BoxedField(label: "Server", value: $model.form.site, prompt: "https://yumdrake.example.com", key: ConnectorField.site,
                           focus: $focused, error: refusal(.site))
                yumdrakeToken(.token, "Your token", $model.form.token, $revealed, login: .yumdrake)
                yumdrakeToken(.agentsToken, "Agents' token", $model.form.agentsToken, $agentsRevealed, login: .yumdrakeAgents)
            } else {
                if service.fields.contains(.site) {
                    BoxedField(label: "Site", value: $model.form.site, prompt: "team.atlassian.net", key: ConnectorField.site,
                               focus: $focused, error: refusal(.site))
                    BoxedField(label: "Email", value: $model.form.email, prompt: "you@example.com", key: ConnectorField.email,
                               focus: $focused, error: refusal(.email))
                }
                BoxedField(label: "Token", value: $model.form.token, prompt: "Paste the token", key: ConnectorField.token, focus: $focused,
                           revealed: $revealed, showDisabled: model.checking, error: refusal(.token), monospaced: true) {
                    VStack(alignment: .leading, spacing: 3) {
                        if let hint = model.form.tokenHint { Text(hint).font(.caption).foregroundStyle(Brand.quietInk) }
                        if let page = model.form.tokenPage { tokenLink(service, page) }
                        Text(service.permissions).font(.caption).foregroundStyle(Brand.quietInk).fixedSize(horizontal: false, vertical: true)
                    }
                }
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
        .autocorrectionDisabled()
        .padding(20).frame(width: 520)
        .background(WindowReader(ref: window))
        .defaultFocus($focused, model.form.firstEmptyField)
        .task { focused = model.form.firstEmptyField }
        .onChange(of: focused) { old, _ in if old == .site { model.form.normalizeSite() } }
        .onChange(of: model.refusals) { select() }
        .onChange(of: model.finished) { _, finished in if finished { store.closeConnectorForm() } }
        .onDisappear { model.close() }
    }

    /// One of the two Yumdrake tokens. Each login works without the other.
    private func yumdrakeToken(_ field: ConnectorField, _ label: String, _ value: Binding<String>, _ revealed: Binding<Bool>,
                               login: ConnectorService) -> some View {
        BoxedField(label: label, value: value, prompt: "Paste the token", key: field,
                   focus: $focused, revealed: revealed, showDisabled: model.checking, error: refusal(field), monospaced: true) {
            VStack(alignment: .leading, spacing: 3) {
                if let hint = model.form.hint(for: field) { Text(hint).font(.caption).foregroundStyle(Brand.quietInk) }
                // Only once the address is one: the page is on that server.
                if let page = model.form.tokenPage { tokenLink(login, page) }
                Text(login.permissions).font(.caption).foregroundStyle(Brand.quietInk).fixedSize(horizontal: false, vertical: true)
            }
        }
    }

    private func tokenLink(_ service: ConnectorService, _ page: URL) -> some View {
        Link(destination: page) { Label(service.tokenPageTitle, systemImage: "arrow.up.right.square") }
            .font(.callout).foregroundStyle(Brand.orangeText)
    }

    private func refusal(_ field: ConnectorField) -> String? {
        if case .field(let refused, let words) = model.failure, refused == field { return words }
        return nil
    }

    /// The keyboard goes to what was refused, with its text selected: a paste replaces it. Asked of AppKit,
    /// because `focused` does not move from one field to another in every window.
    private func select() {
        guard case .field(let refused, _) = model.failure else { return }
        Task {
            // After the error is laid out under the field.
            try? await Task.sleep(for: .milliseconds(50))
            guard let content = window.view?.window?.contentView,
                  let index = model.form.service.fields.firstIndex(of: refused) else { return }
            // The form's fields, from the top, are those of the service.
            let fields = Self.textFields(in: content).sorted { $0.convert($0.bounds, to: nil).midY > $1.convert($1.bounds, to: nil).midY }
            if fields.indices.contains(index) { fields[index].selectText(nil) }
        }
    }

    private static func textFields(in view: NSView) -> [NSTextField] {
        if let field = view as? NSTextField, field.isEditable { return [field] }
        return view.subviews.flatMap(textFields)
    }
}

/// The rows at the top of the Inbox for sources that need the owner.
struct SourceProblemRows: View {
    @Environment(AppStore.self) private var store

    var body: some View {
        let problems = store.sourceProblems
        let logins = store.expiredAwsLogins
        if !problems.isEmpty || !logins.isEmpty {
            VStack(spacing: 6) {
                ForEach(logins) { login in
                    HStack(alignment: .firstTextBaseline, spacing: 8) {
                        Image(systemName: "exclamationmark.triangle.fill").foregroundStyle(Brand.problemInk).accessibilityHidden(true)
                        Text("\(Text(verbatim: AwsExpiredLogin.lead))\(Text(verbatim: login.command).font(.system(.callout, design: .monospaced)))")
                            .font(.callout).textSelection(.enabled)
                            .lineLimit(4).help(login.line)
                        Spacer(minLength: 8)
                        CopyCommandButton(command: login.command)
                    }
                }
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
