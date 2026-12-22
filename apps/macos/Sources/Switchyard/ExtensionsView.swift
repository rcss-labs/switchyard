import SwiftUI
import SwitchyardKit

extension Extension {
    /// Plain statement shown before anything that runs code is turned on or installed.
    var codeWarning: String? {
        guard !runsCode.isEmpty else { return nil }
        let parts = runsCode.map { $0.replacingOccurrences(of: "_", with: " ") }.joined(separator: ", ")
        return "\(name) includes \(parts). These run outside the agent's sandbox with your access, not the agent's."
    }
}


struct ExtensionsView: View {
    @Environment(AppStore.self) private var store

    private var items: [Extension] {
        store.extensions.filter { store.extensionFilter.matches($0) && (store.searchText.isEmpty || $0.name.lowercased().contains(store.searchText.lowercased())) }
    }

    var body: some View {
        VStack(spacing: 0) {
            Picker("Section", selection: Binding(get: { store.toolsSection }, set: { choose($0) })) {
                ForEach(ToolsSection.allCases) { Text($0.rawValue).tag($0) }
            }
            .pickerStyle(.segmented).labelsHidden().fixedSize().padding(.vertical, 8)
            if let note = OtherComputers.pageNote(store.hosts) { Text(note).font(.caption).foregroundStyle(.secondary).padding(.bottom, 6) }
            Divider()
            if store.toolsSection == .files { ToolFilesView() } else { list }
        }
        .navigationTitle("Skills & Plugins")
    }

    /// Leaving the files with unsaved edits asks first.
    private func choose(_ next: ToolsSection) {
        guard next != store.toolsSection else { return }
        if store.toolsSection == .files { store.toolFiles.askBeforeLeaving { store.toolsSection = next } } else { store.toolsSection = next }
    }

    private var list: some View {
        @Bindable var store = store
        return VStack(spacing: 0) {
            if !store.extensionWarnings.isEmpty {
                VStack(alignment: .leading, spacing: 2) {
                    ForEach(store.extensionWarnings, id: \.self) { Label($0, systemImage: "exclamationmark.triangle.fill").font(.callout).foregroundStyle(Brand.orangeText) }
                }
                .frame(maxWidth: .infinity, alignment: .leading).padding(.horizontal, 12).padding(.vertical, 6)
                .background(Brand.signalOrange.opacity(0.1))
                Divider()
            }
            HStack(spacing: 10) {
                Picker("CLI", selection: $store.extensionFilter.agent) {
                    Text("All CLIs").tag(AgentKind?.none)
                    ForEach(AgentKind.allCases, id: \.self) { Text($0.label).tag(AgentKind?.some($0)) }
                }.frame(width: 140)
                Picker("Kind", selection: $store.extensionFilter.kind) {
                    Text("Plugins and skills").tag(ExtensionKind?.none)
                    Text("Plugins").tag(ExtensionKind?.some(.plugin))
                    Text("Skills").tag(ExtensionKind?.some(.skill))
                }.frame(width: 170)
                Picker("Scope", selection: $store.extensionFilter.scope) {
                    Text("Any scope").tag(ExtensionScope?.none)
                    ForEach(ExtensionScope.allCases, id: \.self) { Text($0.rawValue.capitalized).tag(ExtensionScope?.some($0)) }
                }.frame(width: 130)
                TextField("Filter", text: $store.extensionFilter.text).textFieldStyle(.roundedBorder).frame(maxWidth: 200)
                Spacer()
                Button("Marketplaces…") { store.showMarketplacesSheet = true }
                Button("Install…") { store.showInstallSheet = true }.buttonStyle(SignalButtonStyle(compact: true))
            }
            .labelsHidden().controlSize(.small)
            .padding(.horizontal, 12).padding(.vertical, 6)
            .disabled(store.extensionsSupported == false)
            Divider()
            if store.extensionsSupported == false {
                EmptyState(title: "Skills and plugins are not available", symbol: "puzzlepiece.extension",
                           message: "This version of Switchyard Core does not manage skills and plugins yet. Update Core to use this screen.")
            } else if items.isEmpty {
                EmptyState(title: store.extensions.isEmpty ? "No skills or plugins" : "Nothing matches", symbol: "puzzlepiece.extension",
                           message: store.extensions.isEmpty ? "Install a plugin from a marketplace to get started." : "Change the filters to see more.")
            } else {
                HStack(spacing: 0) {
                    List(items, selection: $store.showSkillsSelection) { ExtensionRow(item: $0).tag($0.id as String?) }
                        .frame(minWidth: 320, idealWidth: 380, maxWidth: 460)
                    Divider()
                    Group {
                        if let id = store.showSkillsSelection, let item = store.extensions.first(where: { $0.id == id }) {
                            ExtensionDetailView(item: item)
                        } else {
                            EmptyState(title: "Select a skill or plugin", symbol: "puzzlepiece.extension")
                        }
                    }
                    .frame(minWidth: 380, maxWidth: .infinity)
                }
                .frame(maxHeight: .infinity)
            }
        }
        .sheet(isPresented: $store.showInstallSheet) { InstallPluginSheet() }
        .sheet(isPresented: $store.showMarketplacesSheet) { MarketplacesSheet() }
    }
}

private struct ExtensionRow: View {
    let item: Extension
    var body: some View {
        HStack(alignment: .top, spacing: 8) {
            Image(systemName: item.kind == .plugin ? "puzzlepiece.extension" : "wand.and.stars").foregroundStyle(.secondary).frame(width: 18).padding(.top, 2)
            VStack(alignment: .leading, spacing: 2) {
                Text(item.name).fontWeight(.medium).foregroundStyle(item.enabled ? .primary : .secondary)
                Text(item.description).font(.caption).foregroundStyle(.secondary).lineLimit(1)
                HStack(spacing: 4) {
                    Badge(text: item.agent.label)
                    Badge(text: item.scope.rawValue)
                    if let v = item.version { Badge(text: "v\(v)") }
                    if !item.runsCode.isEmpty { Badge(text: "runs code", systemImage: "exclamationmark.triangle") }
                    if !item.enabled { Badge(text: "off") }
                }
            }
        }
        .padding(.vertical, 2)
        .accessibilityElement(children: .combine)
    }
}

struct ExtensionDetailView: View {
    @Environment(AppStore.self) private var store
    let item: Extension
    @State private var confirmEnable = false
    @State private var confirmRemove = false
    @State private var confirmUpdate = false
    @State private var busy = false

    var body: some View {
        let client = store.client
        let id = item.id
        Remote(id: "ext-\(id)-\(item.enabled)-\(item.version ?? "")", load: { try await client.getExtension(id) }) { detail in
            ScrollView {
                VStack(alignment: .leading, spacing: 12) {
                    HStack(alignment: .firstTextBaseline) {
                        Text(item.name).font(.title2.weight(.semibold))
                        Badge(text: item.kind.rawValue.capitalized)
                        Badge(text: item.agent.label)
                        Badge(text: item.scope.rawValue)
                        Spacer()
                    }
                    Text(item.description).foregroundStyle(.secondary)
                    if let warning = item.codeWarning {
                        Label(warning, systemImage: "exclamationmark.triangle.fill").font(.callout).foregroundStyle(Brand.orangeText)
                            .padding(8).frame(maxWidth: .infinity, alignment: .leading)
                            .background(RoundedRectangle(cornerRadius: 6).fill(Brand.signalOrange.opacity(0.12)))
                    }
                    actions
                    Grid(alignment: .leading, horizontalSpacing: 14, verticalSpacing: 4) {
                        GridRow { Text("Version").foregroundStyle(.secondary); Text(item.version ?? "not versioned") }
                        GridRow { Text("Source").foregroundStyle(.secondary); Text(item.source ?? "local") }
                        GridRow { Text("Path").foregroundStyle(.secondary); Text(item.path).font(.system(.callout, design: .monospaced)).textSelection(.enabled) }
                        if let pid = item.pluginId {
                            GridRow {
                                Text("Part of").foregroundStyle(.secondary)
                                if let parent = store.extensions.first(where: { $0.id == pid }) { Text(parent.name).fontWeight(.medium) } else { Text(pid) }
                            }
                        }
                    }
                    if !detail.skills.isEmpty {
                        Text("Skills in this plugin").font(.headline)
                        ForEach(detail.skills) { s in Label(s.name, systemImage: "wand.and.stars").help(s.description) }
                    }
                    if !detail.files.isEmpty {
                        Text("Files").font(.headline)
                        VStack(alignment: .leading, spacing: 1) {
                            ForEach(detail.files, id: \.self) { Text($0).font(.system(.caption, design: .monospaced)).textSelection(.enabled) }
                        }
                    }
                    Divider()
                    MarkdownView(text: detail.markdown)
                }
                .padding(16)
            }
        }
        .confirmation(isPresented: $confirmEnable, title: enableTitle, message: enableMessage) {
            [ConfirmationButton(title: item.enabled ? "Turn off" : "Turn on", role: item.enabled ? .normal : .destructive) { Task { await toggle() } },
             ConfirmationButton(title: "Cancel", role: .cancel) {}]
        }
        .confirmation(isPresented: $confirmUpdate, title: "Update \(item.name)?", message: (item.codeWarning ?? "") + " A new version can change what runs. Needs Touch ID.") {
            let item = item
            return [ConfirmationButton(title: "Update") { Task { busy = true; _ = await store.updateExtension(item); busy = false } },
                    ConfirmationButton(title: "Cancel", role: .cancel) {}]
        }
        .confirmation(isPresented: $confirmRemove, title: "Remove \(item.name)?", message: "This also removes it for the \(item.agent.label) CLI outside Switchyard. Needs Touch ID.") {
            let item = item
            return [ConfirmationButton(title: "Remove", role: .destructive) { Task { busy = true; _ = await store.removeExtension(item); busy = false } },
                    ConfirmationButton(title: "Cancel", role: .cancel) {}]
        }
    }

    private var actions: some View {
        HStack {
            Button {
                if !item.enabled, item.codeWarning != nil { confirmEnable = true } else { Task { await toggle() } }
            } label: { Text(item.enabled ? "Turn off" : "Turn on") }
            .buttonStyle(item.enabled ? AnyButtonStyle(.bordered) : AnyButtonStyle(.signal))
            .disabled(!item.canToggle || busy)
            .help(item.canToggle ? "" : "The \(item.agent.label) CLI offers no way to switch this on or off.")
            if item.kind == .plugin {
                Button("Update") { if item.codeWarning != nil { confirmUpdate = true } else { Task { busy = true; _ = await store.updateExtension(item); busy = false } } }.disabled(busy)
            }
            Button("Remove", role: .destructive) { confirmRemove = true }.disabled(!item.canRemove || busy)
                .help(item.canRemove ? "" : "This cannot be removed here (it is built in or part of a plugin).")
            if busy { ProgressView().controlSize(.small) }
            Spacer()
            if !item.canToggle { Text("Cannot be switched on or off").font(.caption).foregroundStyle(.secondary) }
        }
    }

    private var enableTitle: String { "Turn on \(item.name)?" }
    private var enableMessage: String { (item.codeWarning ?? "") + " Needs Touch ID." }

    private func toggle() async {
        busy = true
        _ = await store.setExtensionEnabled(item, enabled: !item.enabled)
        busy = false
    }
}

/// Lets one button site pick either style without duplicating the label.
struct AnyButtonStyle: PrimitiveButtonStyle {
    enum Kind { case bordered, signal }
    let kind: Kind
    init(_ kind: Kind) { self.kind = kind }
    func makeBody(configuration: Configuration) -> some View {
        switch kind {
        case .bordered: Button(role: configuration.role, action: configuration.trigger) { configuration.label }.buttonStyle(.bordered)
        case .signal: Button(role: configuration.role, action: configuration.trigger) { configuration.label }.buttonStyle(SignalButtonStyle())
        }
    }
}
extension AnyButtonStyle { static var signal: AnyButtonStyle { .init(.signal) }; static var bordered: AnyButtonStyle { .init(.bordered) } }

struct InstallPluginSheet: View {
    @Environment(AppStore.self) private var store
    @Environment(\.dismiss) private var dismiss
    @State private var agent: AgentKind?
    @State private var query = ""
    @State private var installing = false
    @State private var available: [AvailablePlugin] = []
    private var chosen: AvailablePlugin? { available.first { $0.id == store.installCandidateId } }

    var body: some View {
        @Bindable var store = store
        VStack(alignment: .leading, spacing: 12) {
            Text("Install a plugin").font(.headline)
            HStack {
                Picker("CLI", selection: $agent) {
                    Text("All CLIs").tag(AgentKind?.none)
                    ForEach(AgentKind.allCases, id: \.self) { Text($0.label).tag(AgentKind?.some($0)) }
                }.labelsHidden().frame(width: 140)
                TextField("Search marketplaces", text: $query).textFieldStyle(.roundedBorder)
            }
            let client = store.client
            let a = agent, q = query
            Remote(id: "avail-\(a?.rawValue ?? "")-\(q)-\(store.extensions.count)", load: { try await client.availablePlugins(agent: a, query: q) }) { plugins in
                let _ = DispatchQueue.main.async { if available != plugins { available = plugins } }
                if plugins.isEmpty {
                    EmptyState(title: "No plugins found", symbol: "magnifyingglass", message: store.marketplaces.isEmpty ? "Add a marketplace first." : "Try another search.")
                } else {
                    List(plugins, selection: $store.installCandidateId) { p in
                        HStack {
                            VStack(alignment: .leading) {
                                Text(p.name).fontWeight(.medium)
                                Text(p.description).font(.caption).foregroundStyle(.secondary)
                            }
                            Spacer()
                            Badge(text: p.agent.label); Badge(text: p.marketplace)
                            if let v = p.version { Badge(text: "v\(v)") }
                            if p.installed { Badge(text: "installed", systemImage: "checkmark") }
                        }.tag(p.id as String?)
                    }
                }
            }
            .frame(height: 260)
            if let chosen, !chosen.installed, let warning = chosen.installWarning {
                Label(warning, systemImage: "exclamationmark.triangle.fill").font(.callout).foregroundStyle(Brand.orangeText)
            }
            HStack {
                Label("Installing needs Touch ID.", systemImage: "touchid").font(.caption).foregroundStyle(.secondary)
                Spacer()
                Button("Close") { dismiss() }.keyboardShortcut(.cancelAction)
                Button {
                    store.confirmInstall = true
                } label: { HStack { if installing { ProgressView().controlSize(.small) }; Text("Install") } }
                .buttonStyle(SignalButtonStyle()).disabled(chosen == nil || chosen?.installed == true || installing)
            }
        }
        .padding(20).frame(width: 640)
        .confirmation(isPresented: $store.confirmInstall, title: "Install \(chosen?.name ?? "plugin")?", message: (chosen?.installWarning.map { $0 + " " } ?? "") + "Needs Touch ID.") {
            let chosen = chosen
            return [ConfirmationButton(title: "Install") {
                        guard let chosen else { return }
                        Task { installing = true; if await store.installPlugin(chosen) { store.installCandidateId = nil; dismiss() }; installing = false }
                    },
                    ConfirmationButton(title: "Cancel", role: .cancel) {}]
        }
    }
}

struct MarketplacesSheet: View {
    @Environment(AppStore.self) private var store
    @Environment(\.dismiss) private var dismiss
    @State private var agent = AgentKind.claude
    @State private var source = ""
    @State private var adding = false

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text("Marketplaces").font(.headline)
            if store.marketplaces.isEmpty {
                EmptyState(title: "No marketplaces", symbol: "shippingbox", message: "Add one to browse and install plugins.").frame(height: 140)
            } else {
                List(store.marketplaces) { m in
                    HStack {
                        VStack(alignment: .leading) {
                            Text(m.name).fontWeight(.medium)
                            Text(m.source).font(.system(.caption, design: .monospaced)).foregroundStyle(.secondary)
                        }
                        Spacer()
                        Badge(text: m.agent.label)
                        Button("Remove", role: .destructive) { Task { _ = await store.removeMarketplace(m) } }
                    }
                }.frame(height: 180)
            }
            HStack {
                Picker("CLI", selection: $agent) { ForEach(AgentKind.allCases, id: \.self) { Text($0.label).tag($0) } }.labelsHidden().frame(width: 130)
                TextField("owner/repo or URL", text: $source).textFieldStyle(.roundedBorder).font(.system(.body, design: .monospaced))
                Button("Add") { Task { adding = true; if await store.addMarketplace(agent: agent, source: source) { source = "" }; adding = false } }
                    .disabled(source.trimmingCharacters(in: .whitespaces).isEmpty || adding)
            }
            HStack {
                Label("Changes need Touch ID.", systemImage: "touchid").font(.caption).foregroundStyle(.secondary)
                Spacer()
                Button("Done") { dismiss() }.keyboardShortcut(.defaultAction).buttonStyle(SignalButtonStyle())
            }
        }
        .padding(20).frame(width: 560)
    }
}
