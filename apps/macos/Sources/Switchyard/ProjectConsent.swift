import SwiftUI
import SwitchyardKit

/// Shown instead of the terminal when the repository has hooks, MCP servers or other settings that
/// would run outside the policy. Nothing starts until the owner chooses; no choice is the default.
struct ProjectConsentPane: View {
    @Environment(AppStore.self) private var store
    let session: Session
    @State private var confirmDiscard = false
    @State private var working = false

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 14) {
                Label(session.canTrustProjectSettings ? "This repository has settings that run outside the policy" : "This repository has settings that cannot be shown",
                      systemImage: "exclamationmark.triangle.fill")
                    .font(.title3.weight(.semibold)).foregroundStyle(Brand.orangeText)
                Text("These hooks, MCP servers and other project settings come from the repository. They run with your access, not inside the agent's sandbox, and Switchyard's policy does not check them.")
                    .foregroundStyle(.secondary)
                if !session.unreviewableFiles.isEmpty {
                    VStack(alignment: .leading, spacing: 4) {
                        Text("Cannot be shown").font(.headline)
                        ForEach(session.unreviewableFiles, id: \.self) { reason in
                            Text(reason).font(.system(.callout, design: .monospaced)).textSelection(.enabled)
                                .frame(maxWidth: .infinity, alignment: .leading)
                        }
                        Text("Because these files cannot be reviewed, trusting the project is not possible.").font(.callout).foregroundStyle(.secondary)
                    }
                    .padding(10).background(RoundedRectangle(cornerRadius: 6).fill(Brand.signalOrange.opacity(0.12)))
                }
                OutsidePolicyList(entries: session.outsidePolicy, emptyNote: "Core did not list them.")
                VStack(alignment: .leading, spacing: 10) {
                    if session.canTrustProjectSettings {
                        choice(title: "Allow and start", detail: "Run the repository's hooks, MCP servers and settings outside the policy.") {
                            Button("Allow and start") { Task { await run { await store.retry(session.id, trustProjectHooks: true) } } }
                        }
                    }
                    choice(title: "isolate", detail: "The repository's hooks, MCP servers and settings do not run. This also ignores its CLAUDE.md and skills.") {
                        Button(session.canTrustProjectSettings ? "Start without the repository's Claude settings" : "Run without the project's settings") {
                            Task { await run { await store.retry(session.id, isolateProject: true) } }
                        }
                    }
                    choice(title: "Discard", detail: "End this agent and remove its workspace.") {
                        Button("Discard", role: .destructive) { confirmDiscard = true }
                    }
                }
                .disabled(working)
            }
            .padding(20).frame(maxWidth: 720, alignment: .leading).frame(maxWidth: .infinity)
        }
        .confirmation(isPresented: $confirmDiscard, title: "Discard \"\(session.name)\"?", message: "The agent ends and its workspace is removed. This cannot be undone.") {
            let id = session.id
            return [ConfirmationButton(title: "Discard", role: .destructive) { Task { _ = await store.discard(id) } },
                    ConfirmationButton(title: "Cancel", role: .cancel) {}]
        }
    }

    private func run(_ work: () async -> Void) async { working = true; await work(); working = false }

    private func choice<B: View>(title: String, detail: String, @ViewBuilder button: () -> B) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 12) {
            button().controlSize(.regular).frame(minWidth: 260, alignment: .leading)
            Text(detail).font(.callout).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            Spacer(minLength: 0)
        }
    }
}

/// What the agent's sandbox does not cover, quiet but always visible when there is something to say.
struct KnownGapsNote: View {
    @Environment(AppStore.self) private var store
    let agent: AgentKind
    let host: String
    @State private var gaps: [String] = []

    var body: some View {
        // The loader sits on a real (zero-height) view: a task on an empty Group never runs.
        VStack(spacing: 0) {
            Color.clear.frame(height: 0)
                .task(id: "\(agent.rawValue)-\(host)") { gaps = await store.knownGaps(agent: agent, host: host == localHostName ? nil : host) }
            if !gaps.isEmpty {
                VStack(alignment: .leading, spacing: 4) {
                    Label("What the sandbox does not cover for \(agent.label)", systemImage: "info.circle").font(.caption.weight(.semibold))
                    ForEach(gaps, id: \.self) { Text($0).font(.caption).fixedSize(horizontal: false, vertical: true) }
                }
                .foregroundStyle(.secondary)
                .frame(maxWidth: .infinity, alignment: .leading)
            }
        }
    }
}

/// Entries of `Session.outside_policy`, each in full. A long value scrolls inside the list instead of
/// being cut off or pushing the choices out of view.
struct OutsidePolicyList: View {
    let entries: [String]
    var emptyNote: String? = nil

    var body: some View {
        if entries.isEmpty {
            if let emptyNote { Text(emptyNote).foregroundStyle(.secondary) }
        } else {
            ScrollView {
                VStack(alignment: .leading, spacing: 8) {
                    ForEach(Array(entries.enumerated()), id: \.offset) { _, raw in
                        let entry = OutsidePolicyEntry(raw: raw)
                        VStack(alignment: .leading, spacing: 2) {
                            Badge(text: entry.kind)
                            Text(entry.text).font(.system(.callout, design: .monospaced)).textSelection(.enabled)
                                .frame(maxWidth: .infinity, alignment: .leading)
                        }
                    }
                }
                .padding(10)
            }
            .frame(maxHeight: 240)
            .background(RoundedRectangle(cornerRadius: 6).fill(.quaternary))
        }
    }
}
