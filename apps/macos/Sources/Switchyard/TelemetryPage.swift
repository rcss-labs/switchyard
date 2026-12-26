import AppKit
import SwiftUI
import SwitchyardKit

/// Settings, Telemetry: what Switchyard sends to a collector of the owner. It edits the page's draft, which "Save"
/// sends. Core is asked for the status only while the page is shown.
struct TelemetryPage: View {
    @Environment(AppStore.self) private var store
    let model: TelemetryPageModel
    @Binding var draft: CoreSettings
    /// The window is not closed, hidden or in the Dock.
    @State private var visible = true

    private var telemetry: Binding<TelemetrySettings> {
        Binding(get: { TelemetryPageModel.draft(of: draft) }, set: { TelemetryPageModel.put($0, into: &draft) })
    }
    private var stored: TelemetrySettings { TelemetryPageModel.draft(of: store.settings) }
    private var connected: Bool { store.connection == .connected }

    var body: some View {
        SettingsColumn(heading: "Telemetry", sub: "Switchyard sends figures about your agents to a collector of yours. Nothing is sent to us.") {
            sending
            names
            tools
            actions
        }
        .task(id: "\(visible) \(connected) \(model.supported)") {
            if visible && connected { await store.reloadSettings(); await model.watch(store.client) }
        }
        .onChange(of: store.settings.telemetry) {
            model.saved()
            Task { await model.reload(store.client) }
        }
        .background(WindowShown { visible = $0 })
        .onDisappear { model.closePreview() }
        .sheet(isPresented: Binding(get: { model.preview != nil }, set: { if !$0 { model.closePreview() } })) {
            TelemetryPreviewSheet(model: model, unsaved: store.hasUnsaved(.telemetry))
        }
    }

    private var sending: some View {
        Section {
            Toggle("Send telemetry", isOn: telemetry.on)
            quiet("Every 60 seconds, to the address below.")
            VStack(alignment: .leading, spacing: 4) {
                Text("Address")
                TextField("Address", text: telemetry.endpoint, prompt: Text(TelemetrySettings().endpoint))
                    .labelsHidden().textFieldStyle(.roundedBorder).font(.system(.body, design: .monospaced))
                    .accessibilityLabel("Address of the collector")
                    .accessibilityIdentifier("telemetryAddress")
                if let refused = TelemetryPageModel.addressProblem(store.settingsDrafts.bar(.telemetry, stored: store.settings)) {
                    ProblemLine(text: refused).accessibilityIdentifier("telemetryAddressProblem")
                }
                quiet("A collector with Grafana on this computer: docs/telemetry.md")
            }
        }
    }

    private var names: some View {
        Section("Names") {
            quiet("Without them: times, states, models. Tokens and cost never carry a name: they are by tool and model.")
            Toggle("Names of agents", isOn: telemetry.names.agents)
            Toggle("Repositories", isOn: telemetry.names.repositories)
            Toggle("Computers", isOn: telemetry.names.hosts)
            Toggle("Custom tools and subagent types", isOn: telemetry.names.customTools)
        }
    }

    private var tools: some View {
        Section("The tools' own telemetry") {
            tool("claude", own: telemetry.own.claude, kept: stored.own.claude)
            tool("codex", own: telemetry.own.codex, kept: stored.own.codex)
            // A further tool: what was found, without an overrule.
            ForEach((model.status?.tools ?? []).filter { !["claude", "codex"].contains($0.agent) }, id: \.agent) { found in
                words(model.toolLines(found))
            }
            quiet("What a tool sends itself is left out, unless you choose otherwise. On hosts Switchyard could not look.")
        }
    }

    private func tool(_ agent: String, own: Binding<String>, kept: String) -> some View {
        let found = model.status?.tools.first { $0.agent == agent }
        let name = TelemetryPageModel.toolName(agent)
        return HStack(alignment: .firstTextBaseline, spacing: 8) {
            if let found { words(model.toolLines(found)) }
            else { Text(verbatim: name).frame(maxWidth: .infinity, alignment: .leading) }
            Picker("\(name): its own telemetry", selection: own) {
                ForEach(TelemetryPageModel.ownChoices(current: own.wrappedValue, stored: kept)) { Text(verbatim: $0.label).tag($0.word) }
            }
            .labelsHidden().fixedSize()
        }
    }

    private func words(_ lines: TelemetryToolLines) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(verbatim: lines.name)
            Text(verbatim: lines.says).font(.caption).foregroundStyle(Brand.quietInk)
                .textSelection(.enabled).fixedSize(horizontal: false, vertical: true)
            if let leaves = lines.leaves {
                Text(verbatim: leaves).font(.caption).fixedSize(horizontal: false, vertical: true)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private var actions: some View {
        Section {
            HStack(spacing: 8) {
                Button(model.testing ? "Testing…" : "Test") { Task { await model.test(store.client) } }
                    .disabled(model.testing || !connected)
                Button("Show what would be sent") { Task { await model.showPreview(store.client) } }
                    .disabled(!connected)
            }
            if store.hasUnsaved(.telemetry) { quiet(TelemetryPageModel.usesSaved) }
            if let answer = model.answer { plain(answer) }
            // No row before the first answer: an empty one would stand in the card.
            if model.status?.state.isEmpty == false {
                TimelineView(.everyMinute) { time in plain(model.statusLine(now: time.date), ink: Brand.quietInk) }
            }
            // One row, in the collector's words as plain text.
            if let problem = model.status?.problem {
                plain(CopyText.visible(problem), ink: model.status?.state == "ok" ? Brand.ink : Brand.problemInk)
            }
            if let error = model.statusError { ProblemLine(text: error) }
            if model.status?.withoutNames == true { quiet("The request was too large, so the names of agents were left out.") }
        }
    }

    private func plain(_ text: String, ink: Color = Brand.ink) -> some View {
        Text(verbatim: text).font(.callout).foregroundStyle(ink).textSelection(.enabled).fixedSize(horizontal: false, vertical: true)
    }

    private func quiet(_ text: String) -> some View {
        Text(text).font(.caption).foregroundStyle(Brand.quietInk).fixedSize(horizontal: false, vertical: true)
    }
}

/// The next request as text, to select and copy. Nothing was sent.
struct TelemetryPreviewSheet: View {
    let model: TelemetryPageModel
    /// The page holds something that is not saved, so this is not built from it.
    var unsaved = false
    @Environment(\.dismiss) private var dismiss

    private var built: TelemetryPreview? { if case .built(let preview) = model.preview { preview } else { nil } }

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text("What would be sent").font(.headline)
            switch model.preview {
            case .building?:
                HStack(spacing: 8) { ProgressView().controlSize(.small); Text("Building…").foregroundStyle(Brand.quietInk) }
            case .built(let preview)?:
                Text(verbatim: "Nothing was sent. This is the next request, to \(CopyText.visible(preview.path)) at your address:")
                    .fixedSize(horizontal: false, vertical: true)
                if unsaved { Text(TelemetryPageModel.usesSaved).font(.caption).foregroundStyle(Brand.quietInk) }
                // As it came: it is what would be sent.
                let shown = TelemetryPageModel.shownBody(preview.body)
                CodeEditor(text: .constant(shown.text), editable: false).accessibilityLabel("The request that would be sent")
                if shown.cut {
                    Text("Only the start is shown here. Copy takes all of it.").font(.caption).foregroundStyle(Brand.quietInk)
                }
            case .failed(let why)?:
                ProblemLine(text: why)
            case nil:
                EmptyView()
            }
            Spacer(minLength: 0)
            HStack {
                Spacer()
                Button("Copy") {
                    NSPasteboard.general.clearContents()
                    NSPasteboard.general.setString(built?.body ?? "", forType: .string)
                }
                .disabled(built == nil)
                Button("Close") { model.closePreview(); dismiss() }.keyboardShortcut(.cancelAction)
            }
        }
        .padding(20).frame(width: 640, height: 460)
    }
}
