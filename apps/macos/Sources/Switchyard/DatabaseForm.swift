import AppKit
import SwiftUI
import SwitchyardKit

/// "Add database" and "Edit database": a sheet over the window, built as `ServerForm` is. What is offered and what is
/// sent is decided by `DatabaseDraft`.
struct DatabaseForm: View {
    @Environment(AppStore.self) private var store
    @Bindable var editor: DatabaseEditor
    @FocusState private var focused: Box?
    @State private var revealed = false
    @State private var anchor = WindowReader.Ref()
    @State private var sheet: NSWindow?
    @State private var fieldsHeight: CGFloat = 0

    /// The boxes that take the keyboard. A refusal about `aws` or `limits` goes to the first of their two.
    private enum Box: Hashable { case name, address, port, database, user, secret, profile, region, seconds, rows, hide }

    private var view: AgentServers { store.servers.of(editor.session) ?? AgentServers() }

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text(editor.draft.id == nil ? "Add database" : "Edit database").font(.headline).accessibilityAddTraits(.isHeader)
                .padding(.horizontal, 20)
            // The fields scroll in a small window, so that the buttons stay.
            ScrollView { fields.onGeometryChange(for: CGFloat.self) { $0.size.height } action: { fieldsHeight = $0 } }
                .frame(height: fieldsHeight == 0 ? nil : min(fieldsHeight, room))
            buttons.padding(.horizontal, 20)
        }
        .padding(.vertical, 20).frame(width: 480)
        .background(WindowReader(ref: anchor))
        .onAppear {
            if editor.draft.id == nil { focused = .name }
            Task { sheet = anchor.view?.window }
        }
        // "Show" was for what was typed before, not for what comes next.
        .onChange(of: editor.draft.auth) { revealed = false; forgetUndo() }
        .onChange(of: editor.saving) { _, saving in
            if !saving, let box = editor.refusedField.flatMap(box) { Task { focused = box } }
        }
        .onDisappear { forgetUndo() }
    }

    private var room: CGFloat { max(200, (sheet?.sheetParent?.contentLayoutRect.height ?? 600) - 130) }

    private var fields: some View {
        VStack(alignment: .leading, spacing: 12) {
            BoxedField(label: "Name", value: $editor.draft.name, key: Box.name, focus: $focused, error: refusal(.name)) {
                hint("The agent uses this name: yard query \(editor.draft.name.isEmpty ? "NAME" : CopyText.visible(editor.draft.name))")
            }
            picker("Kind", selection: $editor.draft.kind, choices: kinds, error: refusal(.protocolField))
            BoxedField(label: "Address", value: $editor.draft.address, key: Box.address, focus: $focused,
                       error: refusal(.address), monospaced: true)
            BoxedField(label: "Port", value: $editor.draft.port, prompt: editor.draft.portHint, key: Box.port, focus: $focused,
                       error: editor.draft.portProblem ?? refusal(.port))
            BoxedField(label: "Database", value: $editor.draft.database, key: Box.database, focus: $focused, error: refusal(.database))
            BoxedField(label: "User name", value: $editor.draft.user, key: Box.user, focus: $focused, error: refusal(.user))
            signIn
            if editor.draft.usesAws { aws } else { secret }
            picker("Reach it", selection: $editor.draft.through, choices: ways, error: refusal(.through))
            certificate
            limits
            BoxedField(label: "Hide columns", value: $editor.draft.hide, key: Box.hide, focus: $focused, error: refusal(.hide)) {
                hint("Separated by commas. A query can rename a column, so this is no barrier.")
            }
            howto
            if let refusal = editor.refusal, !shownBesideAField { ProblemLine(text: CopyText.visible(refusal)) }
        }
        // Room for the focus ring, which the scrolling would cut.
        .padding(.horizontal, 20).padding(.vertical, 4)
        .disabled(editor.saving)
    }

    /// What is saved stays in its picker, also when it is no longer offered.
    private func with(_ current: String, _ choices: [DatabaseDraft.Choice], label: String) -> [DatabaseDraft.Choice] {
        choices.contains { $0.id == current } ? choices : choices + [DatabaseDraft.Choice(id: current, label: CopyText.visible(label))]
    }

    private var kinds: [DatabaseDraft.Choice] {
        with(editor.draft.kind, view.offeredDatabaseProtocols.map { DatabaseDraft.Choice(id: $0, label: DatabaseDraft.kindWord($0)) },
             label: DatabaseDraft.kindWord(editor.draft.kind))
    }

    private var ways: [DatabaseDraft.Choice] {
        with(editor.draft.through, editor.draft.throughChoices(in: view.servers), label: editor.draft.through)
    }

    private func picker(_ label: String, selection: Binding<String>, choices: [DatabaseDraft.Choice], error: String?) -> some View {
        VStack(alignment: .leading, spacing: 5) {
            Text(label).font(.callout.weight(.medium)).accessibilityHidden(true)
            Picker(label, selection: selection) {
                ForEach(choices) { Text(verbatim: $0.label).tag($0.id) }
            }
            .labelsHidden().fixedSize()
            if let error { ProblemLine(text: CopyText.visible(error)) }
        }
    }

    private var signIn: some View {
        VStack(alignment: .leading, spacing: 5) {
            Text("Sign in with").font(.callout.weight(.medium)).accessibilityHidden(true)
            Picker("Sign in with", selection: $editor.draft.auth) {
                ForEach(with(editor.draft.auth, DatabaseDraft.signInWays(kind: editor.draft.kind), label: editor.draft.auth)) {
                    Text(verbatim: $0.label).tag($0.id)
                }
            }
            .pickerStyle(.segmented).labelsHidden().fixedSize()
            if let error = refusal(.auth) { ProblemLine(text: CopyText.visible(error)) }
        }
    }

    private var aws: some View {
        VStack(alignment: .leading, spacing: 5) {
            HStack(alignment: .top, spacing: 16) {
                BoxedField(label: "Profile", value: $editor.draft.profile, key: Box.profile, focus: $focused)
                BoxedField(label: "Region", value: $editor.draft.region, key: Box.region, focus: $focused)
            }
            if let error = refusal(.aws) { ProblemLine(text: CopyText.visible(error)) }
        }
    }

    /// The password: typed anew, or only said to be saved. Core never gives one back.
    @ViewBuilder private var secret: some View {
        if editor.draft.showsSaved {
            saved("Saved", note: keptIn) {
                Button("Replace") { editor.draft.replaceSecret() }.accessibilityLabel("Replace the password")
                Button("Forget") { editor.draft.forgetSecret() }.accessibilityLabel("Forget the password")
            }
        } else if editor.draft.showsSecretField {
            BoxedField(label: "Password", value: $editor.draft.secret, key: Box.secret, focus: $focused, revealed: $revealed,
                       error: refusal(.secret)) {
                VStack(alignment: .leading, spacing: 3) {
                    if editor.draft.isReplacing {
                        hint("Left empty, the saved password stays.")
                        Button("Keep the saved one") { editor.draft.keepSecret(); forgetUndo() }.controlSize(.small)
                    } else {
                        hint(keptIn)
                    }
                }
            }
        } else if editor.draft.forgets {
            saved("Forgotten when you save.") {
                Button("Keep") { editor.draft.keepSecret() }.accessibilityLabel("Keep the password")
            }
        }
    }

    private var keptIn: String { "Kept in \(CopyText.visible(view.secretStore)). The agent is not shown it." }

    private func saved(_ words: String, note: String? = nil, @ViewBuilder buttons: () -> some View) -> some View {
        VStack(alignment: .leading, spacing: 5) {
            Text("Password").font(.callout.weight(.medium))
            HStack(spacing: 8) {
                Text(words).foregroundStyle(Brand.quietInk).accessibilityLabel("Password: \(words)")
                Spacer(minLength: 8)
                buttons()
            }
            .controlSize(.small)
            if let note { hint(note) }
        }
    }

    private var certificate: some View {
        let offered = DatabaseDraft.certificateWays(through: editor.draft.through, signIn: editor.draft.auth)
        return VStack(alignment: .leading, spacing: 5) {
            picker("Certificate", selection: $editor.draft.certificate,
                   choices: with(editor.draft.certificate, offered, label: editor.draft.certificate), error: refusal(.tls))
            if editor.draft.certificate == "ca" {
                HStack(spacing: 8) {
                    Button("Choose…") { if let url = pickCaFile() { editor.draft.chooseCa(at: url) } }
                        .controlSize(.small).fixedSize().accessibilityLabel("Choose the CA file")
                    if let words = editor.draft.caWords {
                        Text(verbatim: words).font(.callout).textSelection(.enabled).fixedSize(horizontal: false, vertical: true)
                    }
                }
                if let problem = editor.draft.caProblem { ProblemLine(text: CopyText.visible(problem)) }
            }
        }
    }

    private var limits: some View {
        VStack(alignment: .leading, spacing: 5) {
            Text("Limits").font(.callout.weight(.medium))
            HStack(alignment: .bottom, spacing: 16) {
                BoxedField(label: "seconds", value: $editor.draft.seconds, key: Box.seconds, focus: $focused)
                BoxedField(label: "rows", value: $editor.draft.rows, key: Box.rows, focus: $focused)
            }
            // "seconds" and "rows" alone do not say of what: VoiceOver reads the group's name before them.
            .accessibilityElement(children: .contain).accessibilityLabel("Limits")
            if let error = editor.draft.limitsProblem ?? refusal(.limits) { ProblemLine(text: CopyText.visible(error)) }
            hint("Use a replica if you have one.")
        }
    }

    /// Core's text of how to make the login. Switchyard never runs it.
    @ViewBuilder private var howto: some View {
        if let text = view.databaseHowto?[editor.draft.kind] {
            VStack(alignment: .leading, spacing: 6) {
                Button("How to make a login that can only read") { editor.showsHowto.toggle() }.buttonStyle(.link)
                if editor.showsHowto {
                    Text(verbatim: text.components(separatedBy: "\n").map(CopyText.visible).joined(separator: "\n"))
                        .font(.system(size: 11.5, design: .monospaced)).textSelection(.enabled)
                        .fixedSize(horizontal: false, vertical: true)
                        .padding(8).frame(maxWidth: .infinity, alignment: .leading)
                        .background(RoundedRectangle(cornerRadius: 8).fill(.quinary))
                    Button("Copy") { NSPasteboard.general.clearContents(); NSPasteboard.general.setString(text, forType: .string) }
                        .controlSize(.small).accessibilityLabel("Copy how to make a login")
                }
            }
        }
    }

    /// Undo must not bring back a password that was cleared.
    private func forgetUndo() {
        let window = anchor.view?.window ?? sheet
        (window?.firstResponder as? NSTextView)?.undoManager?.removeAllActions()
        window?.undoManager?.removeAllActions()
    }

    private var buttons: some View {
        HStack(spacing: 8) {
            if editor.saving { ProgressView().controlSize(.small) }
            Spacer()
            Button("Cancel", role: .cancel) { store.servers.closeEditor() }.keyboardShortcut(.cancelAction)
            // A list that cannot be used now is saved and not tried.
            Button(view.usable ? "Save and try" : "Save") { Task { await store.servers.save(editor) } }
                .buttonStyle(SignalButtonStyle()).keyboardShortcut(.defaultAction).disabled(!editor.draft.complete || editor.saving)
        }
    }

    private func hint(_ words: String) -> some View {
        Text(verbatim: words).font(.caption).foregroundStyle(Brand.quietInk).fixedSize(horizontal: false, vertical: true)
    }

    private func refusal(_ field: ServerField) -> String? { editor.refusedField == field ? editor.refusal.map(CopyText.visible) : nil }

    private func box(_ field: ServerField) -> Box? {
        switch field {
        case .name: .name
        case .address: .address
        case .port: .port
        case .database: .database
        case .user: .user
        case .secret: .secret
        case .aws: .profile
        case .limits: .seconds
        case .hide: .hide
        case .protocolField, .auth, .keyFile, .through, .tls: nil
        }
    }

    private var shownBesideAField: Bool {
        switch editor.refusedField {
        case nil, .keyFile: false
        case .secret: editor.draft.showsSecretField
        case .aws: editor.draft.usesAws
        case .limits: editor.draft.limitsProblem == nil
        default: true
        }
    }

    private func pickCaFile() -> URL? {
        let panel = NSOpenPanel()
        panel.canChooseFiles = true
        panel.canChooseDirectories = false
        panel.message = "Choose the CA file"
        return panel.runModal() == .OK ? panel.url : nil
    }
}
