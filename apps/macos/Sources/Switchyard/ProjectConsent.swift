import SwiftUI
import SwitchyardKit

/// Shown instead of the terminal when the repository has hooks or MCP servers that would run
/// outside the policy. Nothing starts until the owner chooses; no choice is the default.
struct ProjectConsentPane: View {
    @Environment(AppStore.self) private var store
    let session: Session
    @State private var confirmDiscard = false
    @State private var working = false

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 14) {
                Label("This repository runs code outside the policy", systemImage: "exclamationmark.triangle.fill")
                    .font(.title3.weight(.semibold)).foregroundStyle(Brand.orangeText)
                Text("These hooks and MCP servers come from the repository. They run with your access, not inside the agent's sandbox, and Switchyard's policy does not check them.")
                    .foregroundStyle(.secondary)
                VStack(alignment: .leading, spacing: 6) {
                    ForEach(session.outsidePolicy, id: \.self) { entry in
                        Text(entry).font(.system(.callout, design: .monospaced)).textSelection(.enabled)
                            .frame(maxWidth: .infinity, alignment: .leading)
                    }
                    if session.outsidePolicy.isEmpty { Text("Core did not list them.").foregroundStyle(.secondary) }
                }
                .padding(10)
                .background(RoundedRectangle(cornerRadius: 6).fill(.quaternary))
                VStack(alignment: .leading, spacing: 10) {
                    choice(title: "Allow and start", detail: "Run the repository's hooks and MCP servers outside the policy.") {
                        Button("Allow and start") { Task { await run { await store.retry(session.id, trustProjectHooks: true) } } }
                    }
                    choice(title: "Start without the repository's Claude settings", detail: "Hooks and MCP servers do not run. This also ignores the repository's CLAUDE.md and skills.") {
                        Button("Start without the repository's Claude settings") { Task { await run { await store.retry(session.id, isolateProject: true) } } }
                    }
                    choice(title: "Discard", detail: "End this agent and remove its workspace.") {
                        Button("Discard", role: .destructive) { confirmDiscard = true }
                    }
                }
                .disabled(working)
            }
            .padding(20).frame(maxWidth: 720, alignment: .leading).frame(maxWidth: .infinity)
        }
        .confirmationDialog("Discard \"\(session.name)\"?", isPresented: $confirmDiscard, titleVisibility: .visible) {
            Button("Discard", role: .destructive) { Task { _ = await store.discard(session.id) } }
        } message: { Text("The agent ends and its workspace is removed. This cannot be undone.") }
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
