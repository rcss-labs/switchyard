import AppKit
import SwiftUI
import SwitchyardKit

/// "Add server" and "Edit": a sheet over the window. What is typed lives in its `ServerEditor` and goes with it.
struct ServerForm: View {
    @Environment(AppStore.self) private var store
    @Bindable var editor: ServerEditor
    /// nil for a connection saved in Settings: it is of this computer.
    let session: Session?
    @FocusState private var focused: ServerField?
    @State private var revealed = false
    /// The sheet's own window: the key window can be another by the time the form goes.
    @State private var anchor = WindowReader.Ref()
    @State private var sheet: NSWindow?
    @State private var fieldsHeight: CGFloat = 0

    private var view: AgentServers { store.servers.of(editor.session) ?? AgentServers() }
    private var remote: Bool { session.map { $0.host != localHostName } ?? false }
    private var rdp: Bool { editor.draft.proto == "rdp" }

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text(editor.draft.id == nil ? "Add server" : "Edit server").font(.headline).accessibilityAddTraits(.isHeader)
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
        // A refusal takes the keyboard to its field, once the fields can be used again.
        .onChange(of: editor.saving) { _, saving in
            if !saving, let field = editor.refusedField { Task { focused = field } }
        }
        .onDisappear { forgetUndo() }
    }

    /// The height the fields can have in the window the sheet is over, with the title and the buttons around them.
    private var room: CGFloat { max(200, (sheet?.sheetParent?.contentLayoutRect.height ?? 600) - 130) }

    private var fields: some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack(alignment: .top, spacing: 16) {
                BoxedField(label: "Name", value: $editor.draft.name, key: ServerField.name, focus: $focused, error: refusal(.name)) {
                    hint("The agent uses this name.")
                }
                protocolPicker
            }
            BoxedField(label: "Address", value: $editor.draft.address, prompt: "db1.example", key: ServerField.address, focus: $focused,
                       error: refusal(.address), monospaced: true) {
                hint(rdp ? "A host name or an IP address." : "A host name, an IP address, or a Host of your SSH configuration.")
            }
            BoxedField(label: "Port", value: $editor.draft.port, key: ServerField.port, focus: $focused,
                       error: editor.draft.portProblem ?? refusal(.port)) {
                hint(editor.draft.portHint)
            }
            BoxedField(label: "User name", value: $editor.draft.user, key: ServerField.user, focus: $focused, error: refusal(.user)) {
                hint(rdp ? "May be DOMAIN\\name." : "Empty: what your SSH configuration says, else your own.")
            }
            signIn
            if editor.draft.showsKeyFile { keyFile }
            secret
            if let refusal = editor.refusal, !shownBesideAField { ProblemLine(text: CopyText.visible(refusal)) }
        }
        // Room for the focus ring, which the scrolling would cut.
        .padding(.horizontal, 20).padding(.vertical, 4)
        .disabled(editor.saving)
    }

    private var protocolPicker: some View {
        // The word of the server being edited stays, so that the picker shows it.
        let known = view.offeredProtocols
        let offered = known.contains(editor.draft.proto) ? known : known + [editor.draft.proto]
        return VStack(alignment: .leading, spacing: 5) {
            Text("Protocol").font(.callout.weight(.medium)).accessibilityHidden(true)
            Picker("Protocol", selection: Binding(get: { editor.draft.proto }, set: { editor.draft.setProtocol($0) })) {
                ForEach(offered, id: \.self) { word in
                    Text(verbatim: word == "ssh" ? "SSH" : word == "rdp" ? "RDP" : CopyText.visible(word)).tag(word)
                }
            }
            .labelsHidden().fixedSize()
            if let error = refusal(.protocolField) { ProblemLine(text: CopyText.visible(error)) }
        }
    }

    private var signIn: some View {
        VStack(alignment: .leading, spacing: 5) {
            Text("Sign in with").font(.callout.weight(.medium)).accessibilityHidden(true)
            Picker("Sign in with", selection: $editor.draft.auth) {
                ForEach(editor.draft.authChoices) { Text($0.label).tag($0.id) }
            }
            .pickerStyle(.segmented).labelsHidden().fixedSize()
            if let error = refusal(.auth) { ProblemLine(text: CopyText.visible(error)) }
            if editor.draft.auth == "own" {
                hint(rdp ? "The RDP program asks for the password itself when you open the desktop."
                         : "The agent's computer logs in as ssh does in a terminal there: your configuration and ssh-agent.")
            }
        }
    }

    private var keyFile: some View {
        BoxedField(label: "Key file", value: $editor.draft.keyFile, prompt: "~/.ssh/id_ed25519", key: ServerField.keyFile, focus: $focused,
                   error: refusal(.keyFile), monospaced: true) {
            // A file of another computer cannot be chosen here.
            if remote {
                hint("The file is on \(CopyText.visible(view.computer)), where this agent runs.")
            } else {
                Button("Choose…") { if let path = pickKeyFile() { editor.draft.keyFile = path } }
                    .controlSize(.small).accessibilityLabel("Choose the key file")
            }
        }
    }

    /// The password or passphrase: typed anew, or only said to be saved. Core never gives one back.
    @ViewBuilder private var secret: some View {
        let label = editor.draft.secretLabel
        if editor.draft.showsSaved {
            saved(label, "Saved", note: keptIn) {
                Button("Replace") { editor.draft.replaceSecret() }.accessibilityLabel("Replace the \(label.lowercased())")
                Button("Forget") { editor.draft.forgetSecret() }.accessibilityLabel("Forget the \(label.lowercased())")
            }
        } else if editor.draft.showsSecretField {
            BoxedField(label: label, value: $editor.draft.secret, key: ServerField.secret, focus: $focused, revealed: $revealed,
                       error: refusal(.secret)) {
                VStack(alignment: .leading, spacing: 3) {
                    if editor.draft.isReplacing {
                        hint("Left empty, the saved \(label.lowercased()) stays.")
                        Button("Keep the saved one") { editor.draft.keepSecret(); forgetUndo() }.controlSize(.small)
                    } else {
                        hint((editor.draft.auth == "key_file" ? "Empty when the key has none, or your ssh-agent holds it. " : "") + keptIn)
                    }
                    if rdp, let program = view.rdpProgram, !program.takesPassword { hint("\(program.name) asks for the password itself.") }
                }
            }
        } else if editor.draft.forgets {
            saved(label, "Forgotten when you save.") {
                Button("Keep") { editor.draft.keepSecret() }.accessibilityLabel("Keep the \(label.lowercased())")
            }
        }
    }

    private var keptIn: String { "Kept in \(CopyText.visible(view.secretStore)). The agent is not shown it." }

    private func saved(_ label: String, _ words: String, note: String? = nil, @ViewBuilder buttons: () -> some View) -> some View {
        VStack(alignment: .leading, spacing: 5) {
            Text(label).font(.callout.weight(.medium))
            HStack(spacing: 8) {
                Text(words).foregroundStyle(Brand.quietInk).accessibilityLabel("\(label): \(words)")
                Spacer(minLength: 8)
                buttons()
            }
            .controlSize(.small)
            if let note { hint(note) }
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

    private var shownBesideAField: Bool {
        switch editor.refusedField {
        case nil: false
        case .keyFile: editor.draft.showsKeyFile
        case .secret: editor.draft.showsSecretField
        default: true
        }
    }

    private func pickKeyFile() -> String? {
        let panel = NSOpenPanel()
        panel.canChooseFiles = true
        panel.canChooseDirectories = false
        panel.showsHiddenFiles = true
        panel.resolvesAliases = false
        panel.message = "Choose the private key"
        panel.directoryURL = URL(fileURLWithPath: NSHomeDirectory() + "/.ssh")
        return panel.runModal() == .OK ? panel.url.map { ($0.path as NSString).abbreviatingWithTildeInPath } : nil
    }
}
