import SwiftUI
import SwitchyardKit

// Templates where an agent is started (docs/superpowers/specs/2026-12-23-tickets-and-templates-design.md, section 12).

extension AgentTemplate {
    /// "Claude · worktree".
    var line: String {
        let where_: String
        switch workspace {
        case .worktree: where_ = repoPath.map { "\(($0 as NSString).lastPathComponent) · worktree" } ?? "worktree"
        case .folder: where_ = repoPath.map { ($0 as NSString).lastPathComponent } ?? "folder"
        case .scratch: where_ = "scratch folder"
        }
        return "\(agent?.label ?? "Default agent") · \(where_)"
    }
}

/// The templates as cards, "Empty" first.
struct TemplateCards: View {
    let templates: [AgentTemplate]
    let selected: String?
    let pick: (AgentTemplate?) -> Void

    var body: some View {
        LazyVGrid(columns: Array(repeating: GridItem(.flexible(), spacing: 8, alignment: .topLeading), count: 3), alignment: .leading, spacing: 8) {
            card(name: "Empty", line: "Start from nothing", color: nil, chosen: selected == nil) { pick(nil) }
            ForEach(templates) { t in
                card(name: t.name, line: t.line, color: t.color, chosen: selected == t.id) { pick(t) }
            }
        }
    }

    private func card(name: String, line: String, color: ProjectColor?, chosen: Bool, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            HStack(alignment: .top, spacing: 8) {
                RoundedRectangle(cornerRadius: 3).fill(color?.color ?? Color.clear)
                    .overlay { if color == nil { RoundedRectangle(cornerRadius: 3).strokeBorder(.secondary, lineWidth: 1) } }
                    .frame(width: 10, height: 10).padding(.top, 3)
                VStack(alignment: .leading, spacing: 2) {
                    Text(name).fontWeight(.semibold).lineLimit(1)
                    Text(line).font(.caption).foregroundStyle(.secondary).lineLimit(1)
                }
                Spacer(minLength: 0)
            }
            .padding(.horizontal, 10).padding(.vertical, 8)
            .background(RoundedRectangle(cornerRadius: 9).fill(Color.primary.opacity(chosen ? 0.08 : 0.04)))
            .overlay(RoundedRectangle(cornerRadius: 9).strokeBorder(chosen ? Brand.signalOrange : Color.primary.opacity(0.1), lineWidth: chosen ? 2 : 1))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .help(name)
        .accessibilityAddTraits(chosen ? .isSelected : [])
    }
}

/// The first message as it will be sent, with what was filled in and what is still missing marked.
struct MessagePreview: View {
    let parts: [Blanks.Part]

    private var text: AttributedString {
        var out = AttributedString()
        for part in parts {
            switch part {
            case .text(let t): out += AttributedString(t)
            case .filled(let t):
                var piece = AttributedString(t)
                piece.backgroundColor = Brand.signalOrange.opacity(0.18)
                out += piece
            case .blank(let name):
                var piece = AttributedString("{\(name)}")
                piece.backgroundColor = Brand.signalOrange.opacity(0.35)
                piece.font = .body.weight(.semibold)
                out += piece
            }
        }
        return out
    }

    var body: some View {
        Text(text).textSelection(.enabled).fixedSize(horizontal: false, vertical: true)
            .followingDirection(of: parts.map { if case .text(let t) = $0 { t } else { "" } }.joined())
            .padding(10)
            .background(RoundedRectangle(cornerRadius: 8).fill(Color.primary.opacity(0.04)))
    }
}

/// One field for every blank that the ticket did not fill, then the message.
struct TemplateFillView: View {
    @Binding var fill: TemplateFill
    var previewHeight: CGFloat = 110

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            ForEach(fill.blanks, id: \.self) { blank in
                VStack(alignment: .leading, spacing: 3) {
                    Text(blank.prefix(1).uppercased() + blank.dropFirst()).font(.caption.weight(.semibold)).foregroundStyle(.secondary)
                    TextField("", text: Binding(get: { fill.values[blank] ?? "" }, set: { fill.values[blank] = $0 }),
                              prompt: Text("{\(blank)}"), axis: .vertical)
                        .lineLimit(1...4).textFieldStyle(.roundedBorder).labelsHidden()
                        .accessibilityLabel(blank)
                }
            }
            if !fill.template.firstPrompt.isEmpty {
                Text("First message").font(.caption.weight(.semibold)).foregroundStyle(.secondary)
                let preview = MessagePreview(parts: Blanks.parts(fill.template.firstPrompt, fill.filled))
                // As tall as its words, and it scrolls only when they are many.
                ViewThatFits(in: .vertical) {
                    preview
                    ScrollView { preview }
                }
                .frame(maxHeight: previewHeight).fixedSize(horizontal: false, vertical: true)
            }
        }
    }
}

/// Made-up values, to see how a message with blanks reads.
enum SampleBlanks {
    static let values = [
        "ticket": "DO-4755", "title": "Add alarm for NAT gateway port exhaustion", "link": "https://acme.atlassian.net/browse/DO-4755",
        "description": "Builds failed for 40 minutes before anybody noticed.", "pull request": "https://github.com/acme/infra/pull/231",
    ]
}

/// Every field of a template.
struct TemplateEditor: View {
    @Environment(AppStore.self) private var store
    @Binding var template: AgentTemplate

    private func optional(_ path: WritableKeyPath<AgentTemplate, String?>) -> Binding<String> {
        Binding(get: { template[keyPath: path] ?? "" }, set: { template[keyPath: path] = $0.isEmpty ? nil : $0 })
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            row("Name") { TextField("", text: $template.name, prompt: Text("Fix a ticket")).textFieldStyle(.roundedBorder).labelsHidden() }
            row("Colour") {
                HStack(spacing: 8) {
                    ForEach(ProjectColor.allCases) { color in
                        Button { template.color = color } label: {
                            Circle().fill(color.color).frame(width: 16, height: 16)
                                .overlay(Circle().strokeBorder(Color.primary, lineWidth: template.color == color ? 2 : 0).padding(-3))
                        }
                        .buttonStyle(.plain).help(color.title).accessibilityLabel(color.title)
                        .accessibilityAddTraits(template.color == color ? .isSelected : [])
                    }
                }
            }
            row("Agent") {
                Picker("Agent", selection: $template.agent) {
                    Text("Default").tag(AgentKind?.none)
                    ForEach(store.agentKinds.offered(keeping: template.agent), id: \.self) { Text(store.agentKinds.name(of: $0)).tag(AgentKind?.some($0)) }
                }.labelsHidden().fixedSize()
            }
            row("Computer") {
                let known = AgentHost.choices(store.hosts)
                Picker("Computer", selection: Binding(get: { template.host ?? localHostName }, set: { template.host = $0 == localHostName ? nil : $0 })) {
                    ForEach(known, id: \.self) { Text(verbatim: AgentHost.label($0)).tag($0) }
                    if let host = template.host, !known.contains(host) { Text(verbatim: "\(host) (not found)").tag(host) }
                }.labelsHidden().fixedSize()
            }
            row("Workspace") {
                Picker("Workspace", selection: $template.workspace) {
                    Text("Repo + worktree").tag(WorkspaceKind.worktree)
                    Text("Existing folder").tag(WorkspaceKind.folder)
                    Text("Scratch folder").tag(WorkspaceKind.scratch)
                }.pickerStyle(.segmented).labelsHidden().fixedSize()
            }
            if template.workspace == .worktree {
                row("Repository") {
                    HStack {
                        Picker("Repository", selection: optional(\.repoPath)) {
                            Text("Chosen when it starts").tag("")
                            ForEach(store.repos) { Text(($0.path as NSString).lastPathComponent).tag($0.path) }
                            if let path = template.repoPath, !store.repos.contains(where: { $0.path == path }) {
                                Text(verbatim: (path as NSString).lastPathComponent).tag(path)
                            }
                        }.labelsHidden().fixedSize().help(template.repoPath ?? "")
                        Button("Choose…") { if let p = pickFolder(message: "Choose a git repository") { template.repoPath = p } }.controlSize(.small)
                    }
                }
                row("Base branch") {
                    TextField("", text: optional(\.baseBranch), prompt: Text("the repository's default"))
                        .textFieldStyle(.roundedBorder).font(.body.monospaced()).labelsHidden().frame(maxWidth: 260)
                }
                row("Branch pattern") {
                    TextField("", text: optional(\.branchPattern), prompt: Text("fix/{ticket}-{title}"))
                        .textFieldStyle(.roundedBorder).font(.body.monospaced()).labelsHidden()
                }
            }
            if template.workspace == .folder {
                row("Folder") {
                    HStack {
                        TextField("", text: optional(\.repoPath)).textFieldStyle(.roundedBorder).font(.body.monospaced()).labelsHidden()
                        Button("Choose…") { if let p = pickFolder(message: "Choose the folder the agent works in") { template.repoPath = p } }.controlSize(.small)
                    }
                }
            }
            if store.settings.remoteControl != nil, template.agent != .codex {
                row("Remote control") {
                    Picker("Remote control", selection: $template.remoteControl) {
                        Text("As in Settings").tag(Bool?.none)
                        Text("On").tag(Bool?.some(true))
                        Text("Off").tag(Bool?.some(false))
                    }.labelsHidden().fixedSize()
                }
            }
            message
        }
    }

    private var message: some View {
        let blanks = Blanks.names(in: template.firstPrompt + "\n" + (template.branchPattern ?? ""))
        return VStack(alignment: .leading, spacing: 8) {
            Text("First message").font(.headline)
            TextEditor(text: $template.firstPrompt)
                .font(.body).scrollContentBackground(.hidden)
                .followingDirection(of: template.firstPrompt)
                .padding(6).frame(minHeight: 130, idealHeight: 150)
                .background(RoundedRectangle(cornerRadius: 8).fill(Color(nsColor: .textBackgroundColor)))
                .overlay(RoundedRectangle(cornerRadius: 8).strokeBorder(Brand.fieldEdge))
                .accessibilityLabel("First message")
            if blanks.isEmpty {
                Text("Write {a name} in braces to get a blank that is asked for at the start. {ticket}, {title}, {link}, {description} and {pull request} are filled from a ticket.")
                    .font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            } else {
                WrapLayout {
                    Text("Blanks").font(.caption.weight(.semibold)).foregroundStyle(.secondary).padding(.vertical, 2)
                    ForEach(blanks, id: \.self) { name in
                        Text(verbatim: name).font(.caption.weight(.semibold))
                            .padding(.horizontal, 8).padding(.vertical, 2)
                            .background(Capsule().fill(Brand.signalOrange.opacity(0.22)))
                    }
                }
            }
            if !template.firstPrompt.isEmpty {
                Text("Preview with sample values").font(.caption.weight(.semibold)).foregroundStyle(.secondary)
                MessagePreview(parts: Blanks.parts(template.firstPrompt, SampleBlanks.values))
            }
        }
    }

    private func row(_ label: String, @ViewBuilder _ content: () -> some View) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 12) {
            Text(label).foregroundStyle(.secondary).frame(width: 110, alignment: .trailing)
            content()
            Spacer(minLength: 0)
        }
    }
}

/// "Save as template": of an agent, or of what the New agent form says.
struct SaveTemplateSheet: View {
    @Environment(AppStore.self) private var store
    @Environment(\.dismiss) private var dismiss
    @State var template: AgentTemplate
    @State private var saving = false
    /// As it was proposed: what the owner changed of it is what would be lost.
    @State private var proposed: AgentTemplate?

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            Text("Save as template").font(.title3.weight(.semibold)).padding(16)
            Divider()
            ScrollView { TemplateEditor(template: $template).padding(16) }
            Divider()
            HStack {
                if let problem = store.templates.problem { Text(problem).font(.callout).foregroundStyle(.red).textSelection(.enabled) }
                Spacer()
                Button("Cancel") { dismiss() }.keyboardShortcut(.cancelAction)
                Button {
                    Task { saving = true; if await store.templates.write(template) != nil { dismiss() }; saving = false }
                } label: { Text(saving ? "Saving…" : "Save template") }
                .buttonStyle(SignalButtonStyle())
                .disabled(saving || template.name.trimmingCharacters(in: .whitespaces).isEmpty)
                .keyboardShortcut(.defaultAction)
            }
            .padding(12)
        }
        .frame(width: 620, height: 580)
        .countsAsUnsaved(proposed.map { $0 != template } == true ? "A template is not saved." : nil)
        .onAppear { proposed = template; store.templates.dismissProblem() }
    }
}

/// The middle of a sheet: as it is, or scrolling at a set height when it can grow past the smallest window.
struct SheetBody<Content: View>: View {
    let height: CGFloat?
    @ViewBuilder let content: Content
    var body: some View {
        if let height {
            ScrollView { VStack(alignment: .leading, spacing: 10) { content }.padding(2) }.frame(height: height)
        } else {
            content
        }
    }
}
