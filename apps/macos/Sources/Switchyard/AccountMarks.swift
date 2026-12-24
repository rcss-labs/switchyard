import SwiftUI
import SwitchyardKit

// What an agent works as: the small marks, the line of the new agent's sheet and the owner's names in Settings.

struct AccountChip: View {
    let part: AccountPart
    var body: some View {
        let colour = part.colour?.color
        Text(verbatim: part.text)
            .font(.caption.weight(colour == nil ? .regular : .semibold)).lineLimit(1).truncationMode(.middle)
            .padding(.horizontal, 6).padding(.vertical, 1.5)
            .background(RoundedRectangle(cornerRadius: 5).fill((colour ?? Color.primary).opacity(colour == nil ? 0.06 : 0.16)))
            .overlay { if let colour { RoundedRectangle(cornerRadius: 5).strokeBorder(colour.opacity(0.7)) } }
    }
}

struct AccountLine: View {
    static let height: CGFloat = 20
    let parts: [AccountPart]
    var body: some View {
        HStack(spacing: 6) { ForEach(parts) { AccountChip(part: $0) } }
            .accessibilityElement(children: .combine)
            .help(parts.map(\.text).joined(separator: "\n"))
    }
}

extension AppStore {
    func accountParts(of session: Session) -> [AccountPart] {
        guard accounts.supported, let account = accounts.account(of: session) else { return [] }
        return account.parts(settings.accountMarks ?? [])
    }
}

/// In the sheets that start agents: the same line, before the agent is there. AWS is asked only on the click.
struct AccountPreviewLine: View {
    @Environment(AppStore.self) private var store
    let repo: String?
    let host: String
    var lead = "This agent will work as"

    private var there: String? { host == localHostName ? nil : host }

    var body: some View {
        let model = store.accounts
        if model.supported {
            HStack(spacing: 8) {
                if let account = model.previewed(repo: repo, host: there) {
                    Text(verbatim: lead).font(.caption).foregroundStyle(.secondary).lineLimit(1).truncationMode(.middle).help(lead)
                    let parts = account.parts(store.settings.accountMarks ?? [])
                    if parts.isEmpty { Text("nothing it needs an account for").font(.caption).foregroundStyle(.secondary) }
                    else { AccountLine(parts: parts) }
                    if account.aws?.state == "not_asked" {
                        Button(model.isAskingPreview(repo: repo, host: there) ? "Asking AWS…" : "Ask AWS") { Task { await model.preview(repo: repo, host: there, askAws: true) } }
                            .controlSize(.small).disabled(model.isAskingPreview(repo: repo, host: there)).fixedSize()
                    }
                } else {
                    Text("Which account this agent will work as is not known yet.").font(.caption).foregroundStyle(.secondary).lineLimit(1)
                }
                Spacer(minLength: 0)
            }
            .frame(height: AccountLine.height)
            .task(id: "\(repo ?? "")\n\(host)\n\(store.connection == .connected)") { await model.preview(repo: repo, host: there) }
        }
    }
}

/// Settings, Agents: the question to AWS, the owner's names for accounts, and more tools for the list.
struct AccountSettings: View {
    @Environment(AppStore.self) private var store
    @Binding var draft: CoreSettings
    @State private var tools = ""
    @State private var kind = MarkKind.awsAccount
    @State private var value = ""
    @State private var name = ""
    @State private var colour = ProjectColor.pink

    private func kindWords(_ kind: MarkKind) -> String {
        switch kind { case .awsAccount: "AWS account"; case .kubeContext: "Kubernetes context"; case .githubLogin: "GitHub login" }
    }

    var body: some View {
        if store.accounts.supported, draft.askAwsIdentity != nil {
            Section("Accounts") {
                Toggle("Ask AWS which account an agent has", isOn: Binding(get: { draft.askAwsIdentity ?? true }, set: { draft.askAwsIdentity = $0 }))
                Text("One question when an agent starts or is continued, and only when it has AWS. It appears in that account's CloudTrail.")
                    .font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                ForEach(Array((draft.accountMarks ?? []).enumerated()), id: \.offset) { index, mark in
                    HStack {
                        AccountChip(part: AccountPart(id: "\(index)", text: CopyText.visible(mark.name), colour: mark.colour))
                        Text(verbatim: "\(kindWords(mark.kind)) \(CopyText.visible(mark.value))").font(.caption).foregroundStyle(.secondary).lineLimit(1).truncationMode(.middle)
                        Spacer()
                        Button("Remove") { draft.accountMarks?.remove(at: index) }.controlSize(.small)
                    }
                }
                Picker("Name a", selection: $kind) { ForEach(MarkKind.allCases) { Text(kindWords($0)).tag($0) } }
                TextField(kind == .awsAccount ? "Account number" : kind == .kubeContext ? "Context" : "Login", text: $value)
                TextField("Your name for it, for example production", text: $name)
                Picker("Colour", selection: $colour) { ForEach(ProjectColor.allCases) { Text($0.title).tag($0) } }
                Button("Add name") {
                    let mark = AccountMark(kind: kind, value: value.trimmingCharacters(in: .whitespaces), name: name.trimmingCharacters(in: .whitespaces), colour: colour)
                    draft.accountMarks = (draft.accountMarks ?? []).filter { !($0.kind == mark.kind && $0.value == mark.value) } + [mark]
                    value = ""; name = ""
                }
                .disabled(value.trimmingCharacters(in: .whitespaces).isEmpty || name.trimmingCharacters(in: .whitespaces).isEmpty)
            }
        }
        if store.toolbox.supported, draft.toolboxNames != nil {
            Section("Tools and versions") {
                TextField("More tools to look for", text: $tools)
                    .onAppear { tools = (draft.toolboxNames ?? []).joined(separator: " ") }
                    .onChange(of: tools) { _, text in draft.toolboxNames = names(text) }
                    .onChange(of: draft.toolboxNames) { _, new in if new != names(tools) { tools = (new ?? []).joined(separator: " ") } }
                Text("Names of programs, with spaces between them. No path and no arguments.").font(.caption).foregroundStyle(.secondary)
            }
        }
    }

    private func names(_ text: String) -> [String] { text.split { $0 == " " || $0 == "," }.map(String.init) }
}
